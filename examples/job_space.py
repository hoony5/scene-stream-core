"""FS-53 owned POSIX scratch leases: opaque SHA-256 IDs, bounded manifest, safe GC.
No content hashing, transcript, argv, credentials, or automatic deletion elsewhere.
"""
import argparse
import contextlib
import hashlib
import itertools
import json
import os
import pathlib
import secrets
import shutil
import stat
import time

try:
    import fcntl
except ImportError:
    fcntl = None

KINDS = {"asr", "pcm", "tts", "task", "test"}
MAX_JOBS = 64
TTL = 900
_LAST_GC = {}


def private(path, directory):
    info = path.lstat()
    if info.st_uid != os.getuid() or info.st_mode & 0o077 or not (
        stat.S_ISDIR(info.st_mode) if directory else stat.S_ISREG(info.st_mode)
    ):
        raise ValueError("not an owned private job path")


def root_path(root=None):
    if fcntl is None:
        raise RuntimeError("POSIX lease adapter unavailable")
    # Short, user-specific namespace: Darwin Unix socket paths are limited.
    path = pathlib.Path(root or os.environ.get("SCENE_STREAM_JOB_ROOT") or
                        f"/tmp/scene-stream-jobs-{os.getuid()}")
    if not path.is_absolute() or not path.parent.is_dir():
        raise ValueError("absolute job root required")
    try:
        path.mkdir(mode=0o700)
    except FileExistsError:
        pass
    private(path, True)
    return path.resolve(strict=True)


def lock_file(path, create=False):
    flags = os.O_RDWR | os.O_NOFOLLOW | os.O_CLOEXEC
    if create:
        flags |= os.O_CREAT
    fd = os.open(path, flags, 0o600)
    try:
        info = os.fstat(fd)
        if info.st_uid != os.getuid() or info.st_mode & 0o077 or not stat.S_ISREG(info.st_mode):
            raise ValueError("unsafe lease")
        return fd
    except BaseException:
        os.close(fd)
        raise


@contextlib.contextmanager
def registry(root):
    fd = lock_file(root / ".registry.lock", True)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX)
        yield
    finally:
        os.close(fd)


def entries(root):
    with os.scandir(root) as it:
        rows=list(itertools.islice(it,129))
    if len(rows)>128:raise RuntimeError("job registry entry bound")
    return [root/row.name for row in rows]

def valid_id(value):
    return isinstance(value, str) and len(value) == 32 and all(c in "0123456789abcdef" for c in value)


def read_manifest(path):
    private(path, True)
    fd = os.open(path / "manifest.json", os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(fd, "rb") as file:
        info = os.fstat(file.fileno())
        if not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o077:
            raise ValueError("unsafe manifest")
        raw = file.read(2049)
    if len(raw) > 2048:
        raise ValueError("manifest bound")
    row = json.loads(raw)
    if (set(row) != {"version", "id", "sha256", "kind", "created", "expires", "owner_pid", "child_pid", "parent_id"}
        or row["version"] != 1 or row["id"] != path.name or not valid_id(row["id"])
        or not isinstance(row["sha256"], str) or len(row["sha256"]) != 64
        or row["sha256"][:32] != path.name or any(c not in "0123456789abcdef" for c in row["sha256"])
        or row["kind"] not in KINDS or type(row["created"]) is not int
        or type(row["expires"]) is not int or row["expires"] - row["created"] != TTL
        or (row["parent_id"] is not None and not valid_id(row["parent_id"]))
        or type(row["owner_pid"]) is not int
        or (row["child_pid"] is not None and (type(row["child_pid"]) is not int or row["child_pid"]<=0))):
        raise ValueError("manifest mismatch")
    return row


def pid_alive(pid):
    if pid is None:return False
    try: os.kill(pid,0);return True
    except ProcessLookupError:return False
    except PermissionError:return True

def remove_owned(path):
    if not shutil.rmtree.avoids_symlink_attacks:
        raise RuntimeError("safe recursive deletion unavailable")
    shutil.rmtree(path)


class Job:
    def __init__(self, kind, root=None, parent_id=None):
        if kind not in KINDS or (parent_id is not None and not valid_id(parent_id)):
            raise ValueError("job kind")
        self.root = root_path(root)
        self.fd = None
        self.closed = False
        now=time.monotonic()
        if now-_LAST_GC.get(str(self.root),-60)>=60:
            inspect_jobs(self.root,"gc")
            _LAST_GC[str(self.root)]=now
            if len(_LAST_GC)>16: _LAST_GC.pop(next(iter(_LAST_GC)))
        with registry(self.root):
            if shutil.disk_usage(self.root).free < 64*1024*1024:raise RuntimeError("scratch storage low")
            # Only count our ID-shaped directories; never delete unknown paths.
            if sum(valid_id(p.name) for p in entries(self.root)) >= MAX_JOBS:
                raise RuntimeError("job capacity; inspect/gc required")
            digest = hashlib.sha256(secrets.token_bytes(32)).hexdigest()
            self.id = digest[:32]
            self.path = self.root / self.id
            self.path.mkdir(mode=0o700)
            try:
                self.fd = lock_file(self.path / "lease.lock", True)
                fcntl.flock(self.fd, fcntl.LOCK_EX)
                now = int(time.time())
                row = dict(version=1, id=self.id, sha256=digest, kind=kind,
                           created=now, expires=now + TTL, owner_pid=os.getpid(), child_pid=None, parent_id=parent_id)
                fd = os.open(self.path / "manifest.json", os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600)
                with os.fdopen(fd, "w") as file:
                    json.dump(row, file, separators=(",", ":"))
                    file.flush()
                    os.fsync(file.fileno())
            except BaseException:
                if self.fd is not None:
                    os.close(self.fd)
                remove_owned(self.path)
                raise
    def attach_child(self,pid):
        if self.closed or type(pid) is not int or pid<=0:raise ValueError("child pid")
        row=read_manifest(self.path);row["child_pid"]=pid
        temp=self.path/".manifest-next"
        fd=os.open(temp,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW,0o600)
        try:
            with os.fdopen(fd,"w") as file:
                json.dump(row,file,separators=(",",":"));file.flush();os.fsync(file.fileno())
            os.replace(temp,self.path/"manifest.json")
        finally:temp.unlink(missing_ok=True)
    def __enter__(self):
        return self
    def __exit__(self, *_):
        self.close()
    def close(self):
        if self.closed:
            return
        # Callers must wait for children before close. Inherited fd pins the lease
        # on parent death; never explicitly unlock a shared description.
        try:
            row=read_manifest(self.path)
            if pid_alive(row["child_pid"]):raise RuntimeError("child still active; job preserved")
            remove_owned(self.path)
        finally:
            os.close(self.fd)
            self.closed = True


def inspect_jobs(root=None, action="list", target=None, now=None):
    base = root_path(root)
    if action not in ("list", "gc", "purge") or (action == "purge" and not valid_id(target)):
        raise ValueError("invalid job operation")
    now = int(time.time()) if now is None else now
    result = []
    with registry(base):
        # Bound enumeration; unknown entries are never deleted.
        paths = sorted((p for p in entries(base) if valid_id(p.name)), key=lambda p:p.name)
        for path in paths[:MAX_JOBS]:
            if target is not None and target != path.name:
                continue
            fd = None
            try:
                row = read_manifest(path)
                fd = lock_file(path / "lease.lock")
                try:
                    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                except BlockingIOError:
                    result.append(dict(id=row["id"], kind=row["kind"], parent_id=row["parent_id"], state="active", expires=row["expires"]))
                    continue
                if pid_alive(row["child_pid"]):
                    result.append(dict(id=row["id"],kind=row["kind"],parent_id=row["parent_id"],state="child_active",expires=row["expires"]));continue
                state = "expired" if now >= row["expires"] else "abandoned"
                if action == "purge" or action == "gc" and state == "expired":
                    remove_owned(path)
                    state = "removed"
                result.append(dict(id=row["id"], kind=row["kind"], parent_id=row["parent_id"], state=state, expires=row["expires"]))
            except (OSError, ValueError, RuntimeError, TypeError, KeyError):
                result.append(dict(id=path.name, state="unverified_preserved"))
            finally:
                if fd is not None:
                    os.close(fd)
    return result


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("action", choices=["list", "gc", "purge"])
    p.add_argument("id", nargs="?")
    p.add_argument("--root")
    args = p.parse_args()
    print(json.dumps(inspect_jobs(args.root, args.action, args.id)))

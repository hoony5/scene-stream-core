"""Resident, user-private contextual engine over a local Unix socket.
Planning only: no microphone, screen access, command/mission dispatch, or TCP.
"""
import argparse
import json
import os
import pathlib
import signal
import socket
import socketserver
import stat
import subprocess

class Engine:
    def __init__(self, args):
        command = [args.engine, "contextual", args.lexicon, args.profile, "--mission", "on", "--constraints", "on"]
        if args.inventory:
            command += ["--inventory", "on"]
        if args.workspace:
            command += ["--workspace", args.workspace]
        if args.mission_model:
            command += ["--mission-model", args.mission_model]
        self.proc = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.id = 1
        self.revision = 0

    def request(self, value):
        op = value.get("op")
        if op == "status" and set(value) == {"op"}:
            return {"state": "ready" if self.proc.poll() is None else "unavailable", "engine_pid": self.proc.pid, "id": self.id}
        if op == "cancel" and set(value) == {"op"}:
            req = {"cancel_preview": True}
        elif op == "judgment_diff" and set(value) in ({"op"}, {"op", "after"}):
            req = {"judgment_diff": {"after": value["after"]} if "after" in value else True}
        elif op == "explore" and set(value) == {"op", "query"} and isinstance(value["query"], dict):
            req = {"explore": value["query"]}
        elif op == "selection" and set(value) == {"op", "profile", "action", "candidates"}:
            req = {"selection": {k: v for k, v in value.items() if k != "op"}}
        elif op in ("preview", "final") and set(value) == {"op", "text"}:
            text = value["text"]
            if not isinstance(text, str) or len(text.encode()) > 4096:
                raise ValueError("text bound")
            if op == "preview":
                self.revision += 1
                req = {"preview": {"id": self.id, "revision": self.revision, "text": text}}
            else:
                req = {"id": self.id, "text": text}
        else:
            raise ValueError("planning operations only")
        self.proc.stdin.write(json.dumps(req, ensure_ascii=False).encode() + b"\n")
        self.proc.stdin.flush()
        line = self.proc.stdout.readline(262145)
        if not line or len(line) > 262144:
            raise RuntimeError("engine response unavailable")
        result = json.loads(line)
        if op in ("final", "cancel") and result.get("state") != "rejected":
            self.id += 1
            self.revision = 0
        return result

    def close(self):
        self.proc.stdin.close()
        try:
            self.proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.proc.wait()
        self.proc.stdout.close()

class Handler(socketserver.StreamRequestHandler):
    def handle(self):
        self.connection.settimeout(5)
        try:
            line = self.rfile.readline(16385)
            if not line.endswith(b"\n") or len(line) > 16384:
                raise ValueError("request bound")
            obj = json.loads(line)
            if not isinstance(obj, dict):
                raise ValueError("object required")
            result = self.server.engine.request(obj)
        except (OSError, ValueError, RuntimeError):
            result = {"state": "rejected"}
        try:
            self.wfile.write(json.dumps(result, ensure_ascii=False).encode() + b"\n")
        except OSError:
            pass

class Server(socketserver.UnixStreamServer):
    def service_actions(self):
        if self.engine.proc.poll() is not None:
            raise RuntimeError("engine exited")

def main():
    p = argparse.ArgumentParser()
    for k in ("engine", "lexicon", "profile", "socket"):
        p.add_argument("--" + k, required=True)
    p.add_argument("--mission-model")
    p.add_argument("--workspace")
    p.add_argument("--inventory",action="store_true")
    a = p.parse_args()
    path = pathlib.Path(a.socket)
    os.umask(0o077)
    parent = path.parent
    info = parent.stat()
    if info.st_uid != os.getuid() or info.st_mode & 0o077 or not parent.is_dir():
        raise ValueError("socket parent must be user-private")
    if path.exists() or path.is_symlink():
        info = path.lstat()
        if info.st_uid != os.getuid() or not stat.S_ISSOCK(info.st_mode):
            raise ValueError("socket path occupied")
        with socket.socket(socket.AF_UNIX) as probe:
            try:
                probe.connect(str(path))
            except ConnectionRefusedError:
                path.unlink()
            else:
                raise ValueError("resident engine already running")
    engine = Engine(a)
    def stop(*_):
        raise SystemExit(0)
    signal.signal(signal.SIGTERM, stop)
    try:
        with Server(str(path), Handler) as server:
            server.engine = engine
            os.chmod(path, 0o600)
            server.serve_forever()
    finally:
        engine.close()
        if path.exists() and stat.S_ISSOCK(path.lstat().st_mode):
            path.unlink()

if __name__ == "__main__":
    main()

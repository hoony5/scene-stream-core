"""Long-running real three-tool QA across bounded editor leases; one owned ASR server."""
import argparse
import json
import pathlib as P
import socket
import subprocess as S
import time

from fs57_resident_session import server_owner
from vscode_session_bench import Session, entry, run
from vscode_session_record import metrics, owner_tree


def main():
    p = argparse.ArgumentParser()
    for key in ("engine", "code", "git", "whisper", "model", "wav", "output", "server", "curl"):
        p.add_argument(key)
    p.add_argument("--cycles", type=int, default=2)
    p.add_argument("--interval", type=int, default=18, help="target seconds between missions")
    p.add_argument("--missions-per-lease", type=int, default=16)
    a = p.parse_args()
    if not (1 <= a.cycles <= 8 and 5 <= a.interval <= 30 and 1 <= a.missions_per_lease <= 16):
        p.error("bounded cycles/interval/missions required")
    for key in ("engine", "code", "git", "whisper", "model", "wav", "server", "curl"):
        setattr(a, key, str(P.Path(getattr(a, key)).resolve(strict=True)))
    root = P.Path(a.output).resolve()
    root.mkdir(mode=0o700, exist_ok=False)
    S.run([a.engine, "lexicon", "seed", str(root / "lex.db")], check=True, stdout=S.DEVNULL)
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    with (root / "server.log").open("wb") as log:
        server = S.Popen(
            [a.server, "-m", a.model, "-l", "ko", "-t", "4", "-nt",
             "--host", "127.0.0.1", "--port", str(port)],
            stdout=log, stderr=S.STDOUT,
        )
    try:
        for _ in range(300):
            if server.poll() is not None:
                raise RuntimeError("server lost")
            if server_owner(server.pid, port):
                break
            time.sleep(.1)
        else:
            raise TimeoutError("owned listener unavailable")
        started = time.monotonic()
        a.source = ["--wav", a.wav, "--resident-curl", a.curl, "--port", str(port), "--lang", "ko"]
        count = 0
        for cycle in range(a.cycles):
            editor = Session(root / f"e{cycle}", a.code,
                             [entry(i) for i in range(a.missions_per_lease)], idle_seconds=60)
            try:
                editor.start()
                for i in range(a.missions_per_lease):
                    t = time.monotonic()
                    if server.poll() is not None:
                        raise RuntimeError("server lost")
                    run(a, root / f"m{cycle}-{i}", str(editor.project), i)
                    count += 1
                    print(json.dumps(dict(
                        soak=True, count=count, cycle=cycle, elapsed=time.monotonic()-started,
                        server_pid=server.pid, server=metrics({server.pid}),
                        editor=metrics(owner_tree(editor.proc.pid, editor.root / "profile")),
                    )), flush=True)
                    time.sleep(max(0, a.interval - (time.monotonic() - t)))
            finally:
                editor.close()
        print(json.dumps(dict(completed=count, elapsed=time.monotonic()-started,
                              server_pid=server.pid)), flush=True)
    finally:
        if server.poll() is None:
            server.terminate()
            server.wait(timeout=10)


if __name__ == "__main__":
    main()

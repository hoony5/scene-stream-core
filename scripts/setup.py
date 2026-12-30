"""Build and verify a repository-local Scene Stream installation (FS-54)."""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

import stt_setup
import qwen_setup

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = "1 1,0,1,0,0,0,100,80 2,1,2,0,10,10,20,20\nP 1 2,1,2,0,30,10,20,20\n"


def run(engine, *args, input_text=None):
    result = subprocess.run([str(engine), *map(str, args)], input=input_text,
                            capture_output=True, text=True, encoding="utf-8", timeout=30)
    if result.returncode:
        # Never echo a connection string, process environment or server diagnostics.
        raise RuntimeError(f"Scene Stream {args[0]} failed (exit {result.returncode})")
    return result


def smoke(engine, backend):
    with tempfile.TemporaryDirectory(prefix="scene-stream-demo-") as directory:
        db = Path(directory) / "demo.sqlite" if backend == "sqlite" else "pg:env"
        if backend == "postgres" and not os.environ.get("SCENE_PG_DSN"):
            raise RuntimeError("Set SCENE_PG_DSN privately for a dedicated local database")
        result = run(engine, "record", db, input_text=FIXTURE)
        match = re.search(r"^recording_session=(\d+)$", result.stderr, re.M)
        if not match:
            raise RuntimeError("Missing recording receipt")
        session = match[1]
        def query(*args):
            return json.loads(run(engine, "query", db, *args).stdout)["rows"]
        sessions = query("sessions", "100")
        receipt = next(row for row in sessions if str(row["id"]) == session)
        node, = query("node", session, "0000000000000002")
        children = query("children", session, "0000000000000001", "", "10")
        changes = query("changes", session, "0", "10")
        if (receipt["committed"] != 3 or receipt["ended_ms"] is None
                or node["x"] != 30 or node["present"] != 1
                or len(children) != 1 or len(changes) != 3):
            raise RuntimeError("Recording/projection contract failed")
        return {"backend": backend, "input_batches": 2, "committed": receipt["committed"],
                "child_x": node["x"], "children": len(children), "events": len(changes),
                "closed": True, "result": "PASS"}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--backend", choices=("sqlite", "postgres"), default="sqlite")
    parser.add_argument("--demo", action="store_true", help="run a write/read demo; PG requires an explicitly authorized disposable database")
    parser.add_argument("--target-dir", type=Path, default=ROOT / "target", help="build and install directory (default: repository target)")
    parser.add_argument("--engine", type=Path, help="verify an existing binary instead of building; requires --demo or --stt-demo")
    parser.add_argument("--stt", choices=("none", "whisper", "qwen"), default="none", help="optional local STT (default: no model or download)")
    parser.add_argument("--stt-model", choices=(*stt_setup.MODELS, "q8"), default=None)
    parser.add_argument("--stt-download", action="store_true", help="explicitly permit pinned STT artifact downloads")
    parser.add_argument("--stt-demo", action="store_true", help="execute real Whisper and Rust assist using upstream sample")
    args = parser.parse_args()
    if args.stt == "none" and (args.stt_download or args.stt_demo or args.stt_model is not None):
        parser.error("STT options require --stt whisper or --stt qwen")
    if args.stt == "whisper" and args.stt_model == "q8":
        parser.error("Whisper models: tiny, base, small")
    if args.stt == "qwen" and args.stt_model not in (None, "q8"):
        parser.error("Qwen model: q8")
    if args.engine and not (args.demo or args.stt_demo):
        parser.error("--engine requires --demo or --stt-demo")
    if args.demo and args.backend == "postgres" and not os.environ.get("SCENE_PG_DSN"):
        parser.error("SCENE_PG_DSN is required for the PostgreSQL demo")
    if args.engine:
        engine = args.engine.resolve(strict=True)
    else:
        cargo = shutil.which("cargo") or str(Path.home() / ".cargo" / "bin" / ("cargo.exe" if os.name == "nt" else "cargo"))
        target = args.target_dir.resolve()
        command = [cargo, "build", "--release", "--locked", "--offline", "--target-dir", str(target)]
        if args.backend == "postgres":
            command.extend(["--features", "postgres-store"])
        subprocess.run(command, cwd=ROOT, check=True)
        name = "scene-stream.exe" if os.name == "nt" else "scene-stream"
        install_dir = target / "setup" / args.backend
        install_dir.mkdir(parents=True, exist_ok=True)
        engine = install_dir / name
        with tempfile.TemporaryDirectory(dir=install_dir) as t:
            staged = Path(t) / name
            shutil.copy2(target / "release" / name, staged)
            os.replace(staged, engine)
        print(f"Installed locally: {engine}")
    if args.demo:
        print(json.dumps(smoke(engine, args.backend), sort_keys=True))
    if args.stt != "none":
        receipt = (stt_setup.provision(args.target_dir, args.stt_model or "base", args.stt_download)
                   if args.stt == "whisper" else qwen_setup.provision(args.target_dir, args.stt_download))
        print(json.dumps(receipt, sort_keys=True))
        if args.stt_demo:
            print(json.dumps(stt_setup.demo(engine, receipt), sort_keys=True))


if __name__ == "__main__":
    main()

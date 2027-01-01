#!/usr/bin/env python3
"""Native fixture smoke test: synthetic WAV, never a physical mic or model-written action."""
import argparse
import json
import os
import pathlib
import statistics
import subprocess as sp
import tempfile
import time
import wave

ROOT = pathlib.Path(__file__).resolve().parents[1]
WIN = os.name == "nt"


def stop(p):
    if p and p.poll() is None:
        p.terminate()
        p.wait(timeout=10)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--wav", required=True)
    parser.add_argument("--whisper", required=True)
    parser.add_argument("--model", required=True)
    parser.add_argument("--repeats", type=int, default=3)
    args = parser.parse_args()
    exe = ROOT / ("target/release/scene-stream.exe" if WIN else "target/release/scene-stream")
    if WIN:
        from windows_native import EXE as bridge, PS
    else:
        bridge = ROOT / "target/scene-action"
    with tempfile.TemporaryDirectory() as tmp:
        t = pathlib.Path(tmp)
        if WIN:
            script = t / "fixture.ps1"
            script.write_text(PS)
            fixture_cmd = ["powershell.exe", "-NoProfile", "-STA", "-File", str(script)]
        else:
            fixture_cmd = [str(ROOT / "target/scene-command-fixture")]
        fixture = sp.Popen(fixture_cmd, stdout=sp.PIPE, stderr=sp.PIPE, text=True)
        probe = None
        try:
            assert fixture.stdout.readline().strip() == "ready"
            probe = sp.Popen([str(bridge), str(fixture.pid)], stdin=sp.PIPE,
                             stdout=sp.PIPE, text=True, encoding="utf-8")
            def count():
                probe.stdin.write('{"op":"observe"}\n')
                probe.stdin.flush()
                return len(json.loads(probe.stdout.readline())["objects"])
            expected = count()
            assert expected > 0
            opts = [str(ROOT / "config/runtime.json"), "--intents",
                    str(ROOT / "config/intent-ko.json"), "--ax", str(bridge),
                    str(fixture.pid), "--watch"]
            req = "화면 상태 알려줘"
            samples = {}
            for mode in ("baseline", "text", "wav", "silence", "unknown"):
                n = args.repeats if mode in ("baseline", "text", "wav") else 1
                for _ in range(n):
                    inp = None
                    if mode == "baseline":
                        cmd = [str(exe), "runtime", *opts]
                        inp = json.dumps({"id": 1, "text": req}) + "\n"
                        # Give the existing streaming runtime time to observe, as its caller must.
                        start = time.perf_counter()
                        p = sp.Popen(cmd, stdin=sp.PIPE, stdout=sp.PIPE, stderr=sp.PIPE,
                                     text=True, encoding="utf-8")
                        try:
                            first = json.loads(p.stdout.readline())
                            assert first.get("event") == "stream", first
                            out, err = p.communicate(inp, timeout=30)
                            assert p.returncode == 0, err
                        finally:
                            stop(p)
                        rows = [first] + [json.loads(x) for x in out.splitlines()]
                    else:
                        if mode in ("wav", "silence"):
                            path = pathlib.Path(args.wav).resolve()
                            if mode == "silence":
                                path = t / "silence.wav"
                                with wave.open(str(path), "wb") as f:
                                    f.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
                                    f.writeframes(bytes(32000))
                            source = ["--wav", str(path), "--whisper", str(pathlib.Path(args.whisper).absolute()),
                                      "--model", str(pathlib.Path(args.model).absolute()), "--lang", "ko"]
                        else:
                            source = ["--text", req if mode == "text" else "unregistered-qa-utterance"]
                        start = time.perf_counter()
                        p = sp.run([str(exe), "assist", *source, "--", *opts], capture_output=True,
                                   text=True, encoding="utf-8", timeout=105)
                        assert p.returncode == 0, p.stderr
                        rows = [json.loads(x) for x in p.stdout.splitlines()]
                    wall = (time.perf_counter() - start) * 1000
                    result = next(r for r in rows if r.get("id") == 1)
                    if mode in ("baseline", "text", "wav"):
                        assert result["state"] == "verified" and result["detail"]["nodes"] == expected, rows
                    else:
                        assert result["state"] != "verified", rows
                    assert count() == expected
                    sample = {"mode": mode, "wall_ms": round(wall, 2), "result": result,
                              "events": [r for r in rows if r.get("event", "").startswith("assist_")]}
                    samples.setdefault(mode, []).append(wall)
                    print(json.dumps(sample), flush=True)
            print(json.dumps({"summary": {k: {"n": len(v), "median_ms": statistics.median(v),
                                                 "max_ms": max(v)} for k, v in samples.items()}}), flush=True)
        finally:
            stop(probe)
            stop(fixture)


if __name__ == "__main__":
    main()

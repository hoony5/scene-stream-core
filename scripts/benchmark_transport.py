"""Paired full/patch metadata transport, with independent SQLite verification.

No screen capture, model inference, network or API calls. Timings include a
fresh CLI process, parsing, scene update, SQLite commit, and clean shutdown.
"""
import argparse
from contextlib import closing
import hashlib
import json
from pathlib import Path
import sqlite3
import statistics
import subprocess
import tempfile
import time


def fixture(nodes, frames, changed, patch):
    positions = [0] * nodes
    def row(i):
        return f"{i + 1},0,1,0,{positions[i]},0,10,10"
    lines = ["1 " + " ".join(row(i) for i in range(nodes))]
    for frame in range(1, frames + 1):
        ids = [(frame * changed + i) % nodes for i in range(changed)]
        for i in ids:
            positions[i] = frame
        lines.append(("P 1 " if patch else "1 ") + " ".join(row(i) for i in (ids if patch else range(nodes))))
    return ("\n".join(lines) + "\n").encode("ascii"), positions


def trial(engine, payload, expected, commits, db):
    start = time.perf_counter_ns()
    p = subprocess.run([str(engine), "record", str(db)], input=payload,
                       capture_output=True, timeout=90)
    elapsed = (time.perf_counter_ns() - start) / 1e6
    if p.returncode:
        raise RuntimeError(f"recorder failed: {p.returncode}")
    with closing(sqlite3.connect(db)) as c:
        session, = c.execute("SELECT committed, ended_ms IS NOT NULL FROM sessions").fetchall()
        actual = c.execute("SELECT node,x,present,y,w,h,role,flags FROM nodes ORDER BY node").fetchall()
        count, = c.execute("SELECT count(*) FROM events").fetchone()
        events = c.execute("SELECT seq,node,op,parent,role,x,y,w,h,flags FROM events ORDER BY seq").fetchall()
    oracle = [(f"{i+1:016x}", x, 1, 0, 10, 10, 1, 0) for i, x in enumerate(expected)]
    # Order within one update may differ between full and partial inputs. The
    # oracle checks exact final projection and durable event conservation.
    if actual != oracle or session != (commits, 1) or count != commits:
        raise RuntimeError("independent SQL projection/conservation failed")
    return {"wall_ms": round(elapsed, 3), "input_bytes": len(payload),
            "committed": count, "projection_sha256": hashlib.sha256(json.dumps(actual).encode()).hexdigest(),
            "event_multiset_sha256": hashlib.sha256(json.dumps(sorted(e[1:] for e in events)).encode()).hexdigest()}


def run(engine, nodes, frames, repeats):
    results = []
    with tempfile.TemporaryDirectory(prefix="scene-paired-") as tmp:
        for percent in (1, 10, 100):
            changed = max(1, nodes * percent // 100)
            payloads = {mode: fixture(nodes, frames, changed, mode == "patch") for mode in ("full", "patch")}
            rows = {"full": [], "patch": []}
            for rep in range(repeats):
                order = ("full", "patch") if rep % 2 == 0 else ("patch", "full")
                for mode in order:
                    payload, expected = payloads[mode]
                    rows[mode].append(trial(engine, payload, expected, nodes + frames * changed,
                                            Path(tmp) / f"{percent}-{rep}-{mode}.sqlite"))
                a, b = rows["full"][-1], rows["patch"][-1]
                if any(a[k] != b[k] for k in ("committed", "projection_sha256", "event_multiset_sha256")):
                    raise RuntimeError("paired event or projection mismatch")
            results.append({"change_percent": percent, "changed_nodes": changed, "runs": rows,
                            "payload_reduction_percent": round(100 * (1 - rows["patch"][0]["input_bytes"] / rows["full"][0]["input_bytes"]), 3),
                            "full_median_ms": round(statistics.median(r["wall_ms"] for r in rows["full"]), 3),
                            "patch_median_ms": round(statistics.median(r["wall_ms"] for r in rows["patch"]), 3)})
    return {"fixture": "synthetic scene metadata", "nodes": nodes, "frames_after_initial": frames,
            "repeats_per_mode": repeats, "measurement": "process-to-durable-close wall time; bytes of exact ASCII input",
            "model_calls": 0, "api_cost_measurement": False, "results": results}


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("engine", type=Path)
    p.add_argument("--nodes", type=int, default=1000)
    p.add_argument("--frames", type=int, default=60)
    p.add_argument("--repeats", type=int, default=4)
    p.add_argument("--output", type=Path, required=True)
    a = p.parse_args()
    if not (100 <= a.nodes <= 2000 and 1 <= a.frames <= 120 and 2 <= a.repeats <= 10):
        p.error("bounded synthetic test only")
    data = run(a.engine.resolve(strict=True), a.nodes, a.frames, a.repeats)
    with a.output.open("x", encoding="utf-8") as f:
        json.dump(data, f, indent=2)
        f.write("\n")
    for row in data["results"]:
        print(json.dumps({k: v for k, v in row.items() if k != "runs"}))

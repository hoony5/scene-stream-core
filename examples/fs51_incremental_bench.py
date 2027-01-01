"""Paired native CLI compatibility and final latency; synthetic bilingual text, no model."""
import json
import math
import pathlib
import statistics
import subprocess
import sys
import tempfile
import time

def call(p, x):
    p.stdin.write(json.dumps(x, ensure_ascii=False) + "\n")
    p.stdin.flush()
    return json.loads(p.stdout.readline())

def main():
    before, after = map(str, sys.argv[1:3])
    corpus = pathlib.Path(__file__).resolve().parents[1] / "tests/fixtures/free-language.tsv"
    texts = [t for line in corpus.read_text().splitlines() if line and not line.startswith("#") for t in line.split("\t")[1:]]
    rows = {"before": [], "after": []}
    with tempfile.TemporaryDirectory() as d:
        lex = d + "/lex.db"
        subprocess.run([before, "lexicon", "seed", lex], check=True, stdout=subprocess.DEVNULL)
        for run in range(3):
            results = {}
            for mode, engine in ([("before", before), ("after", after)] if run % 2 == 0 else [("after", after), ("before", before)]):
                with tempfile.TemporaryFile(mode="w+") as err:
                    p = subprocess.Popen(["/usr/bin/time", "-l", engine, "contextual", lex, f"{d}/{mode}-{run}.db"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=err, text=True)
                    timings, outputs = [], []
                    try:
                        for i, t in enumerate(texts * 6, 1):
                            preview = call(p, {"preview": {"id": i, "revision": 1, "text": t}})
                            assert preview.get("model_calls", 0) == 0
                            start = time.perf_counter_ns()
                            final = call(p, {"id": i, "text": t})
                            duration = (time.perf_counter_ns() - start) / 1e6
                            assert final.get("model_calls", 0) == 0
                            if i > len(texts):
                                timings.append(duration)
                                outputs.append(final)
                    finally:
                        p.stdin.close()
                        assert p.wait(timeout=10) == 0
                    err.seek(0)
                    rss = next(int(line.split()[0]) / 1048576 for line in err if "maximum resident set size" in line)
                results[mode] = outputs
                rows[mode].append((len(timings), statistics.median(timings), sorted(timings)[math.ceil(.95 * len(timings)) - 1], rss))
            assert results["before"] == results["after"], "final compatibility regression"
        for mode, data in rows.items():
            print(json.dumps(dict(mode=mode, n=sum(x[0] for x in data), p50_ms=statistics.median(x[1] for x in data), p95_ms=statistics.median(x[2] for x in data), peak_rss_mib=max(x[3] for x in data))))
        with subprocess.Popen([after, "contextual", lex, d + "/feed.db"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as p:
            call(p, {"judgment_diff": True})
            for i, t in enumerate(["tomorrow", "now"], 1):
                call(p, {"id": i, "text": f"i {t} in the browser open youtube for music"})
            delta = call(p, {"judgment_diff": {"after": 1}})
            full = call(p, {"judgment_diff": {"after": 0}})
            size = lambda x: len(json.dumps(x, separators=(",", ":"), ensure_ascii=False).encode())
            print(json.dumps(dict(delta_bytes=size(delta), snapshot_bytes=size(full), dirty=delta["dirty_mask"], recomputed=delta["recomputed_mask"])))
            p.stdin.close()
if __name__ == "__main__":
    main()

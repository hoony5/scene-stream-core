"""Paced stdin benchmark; synthetic semantic updates, not screen capture."""
import json
import pathlib
import re
import sqlite3
import subprocess
import tempfile
import time
import sys

BIN = pathlib.Path("target/release/scene-stream").resolve()
def run(hz, changed, record, directory, budget=None, seconds=2):
    db = directory / f"{hz}-{changed}-{record}-{budget}.sqlite"
    cmd = ["/usr/bin/time", "-l", str(BIN)]
    if record:
        cmd += [record, str(db)]
        if budget is not None:
            cmd += ["24",str(budget)]
    proc = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    def write(data):
        proc.stdin.write(data.encode())
        proc.stdin.flush()
    write("1 " + " ".join(f"{i},0,1,0,0,0,10,10" for i in range(1,1001)) + "\n")
    time.sleep(.1)
    ticks = seconds*hz
    start = time.perf_counter()
    misses = 0
    for tick in range(1,ticks+1):
        target = start + tick/hz
        time.sleep(max(0,target-time.perf_counter()))
        write("P 1 " + " ".join(f"{i},0,1,0,{tick},0,10,10" for i in range(1,changed+1))+"\n")
        misses += time.perf_counter() > target + 1/hz
    end_input = time.perf_counter()
    proc.stdin.close()
    proc.stdin = None
    out, stderr = proc.communicate(timeout=20)
    drain_ms = (time.perf_counter()-end_input)*1000
    text = out.decode()
    log = stderr.decode()
    assert proc.returncode==0, log
    expected = 1000+ticks*changed
    assert int(re.search(r"deltas=(\d+)",text)[1])==expected, text
    row = {"hz":hz,"changed":changed,"record":record,"deltas":expected,
           "input_deadline_misses":misses,"apply_p95_us":int(re.search(r"apply_p95_ns=(\d+)",text)[1])/1000,
           "max_rss_bytes":int(re.search(r"(\d+)\s+maximum resident set size",log)[1]),"drain_ms":round(drain_ms,2)}
    if record:
        with sqlite3.connect(db) as conn:
            assert conn.execute("select committed from sessions").fetchone()[0]==expected
            raw=conn.execute("select count(*) from events").fetchone()[0]
            motion_rows=conn.execute("select count(*) from motion").fetchone()[0]
            summarized,pruned,rollup_rows,rollups_pruned=conn.execute("select summarized,pruned,rollup_rows,rollups_pruned from sessions").fetchone()
            assert raw+summarized+pruned==expected
            assert motion_rows==rollup_rows-rollups_pruned
            assert summarized==(ticks*changed if record=="record-compact" else 0)
            if budget is None:
                assert pruned==0 and rollups_pruned==0
                assert (conn.execute("select coalesce(sum(count),0) from motion").fetchone()[0])==summarized
            else:
                assert raw+motion_rows<=budget
                assert rollups_pruned>0
            row.update(raw_rows=raw,motion_rows=motion_rows,summarized=summarized,pruned=pruned,rollups_pruned=rollups_pruned)
            assert conn.execute("select count(*) from nodes where present=1").fetchone()[0]==1000
            assert conn.execute("select sum(upserts+removes) from activity").fetchone()[0]==expected
            assert conn.execute("select count(*) from nodes where x=?",(ticks,)).fetchone()[0]==changed
        t=time.perf_counter()
        result=subprocess.check_output([str(BIN),"query",str(db),"changes","1","0","100"])
        assert len(json.loads(result)["rows"])==min(raw,100)
        row.update(db_bytes=db.stat().st_size,query_100_cli_ms=round((time.perf_counter()-t)*1000,2),
                   max_commit_us=int(re.search(r"max_commit_us: (\d+)",log)[1]),commits=int(re.search(r"commits: (\d+)",log)[1]))
    print(json.dumps(row),flush=True)
with tempfile.TemporaryDirectory(prefix="scene-memory-bench-") as temp:
    for hz,changed in [(60,1),(120,1),(240,1),(120,100),(240,100)]:
        for record in (("record","record-compact") if "--gc" in sys.argv else (False,"record")):
            run(hz,changed,record,pathlib.Path(temp))
    if "--gc" in sys.argv:
        run(240,100,"record-compact",pathlib.Path(temp),1100,6)

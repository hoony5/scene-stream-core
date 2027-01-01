"""Profile the actual selected DXGI fixture, runtime and compact SQLite store.

No sound devices or external windows. Report rate misses rather than hiding
them. The temporary database must pass independent SQL conservation checks.
"""
import contextlib
import json
import pathlib
import queue
import sqlite3
import subprocess as sp
import sys
import tempfile
import threading
import time

import capture_platform as m


def run(exe, seconds, hz, size=(1920,1080), hires=False):
    if not m.WIN or not 8 <= seconds <= 180 or hz not in (60, 120):
        raise ValueError("Windows DXGI; 8..180 seconds; 60 or 120 Hz")
    if size!=(1920,1080) and not hires: raise ValueError("explicit hires mode required")
    fixture = m.start_fixture(hz, source_hz=125 if hz == 120 else 60, size=size)
    reports, errors, reader = m.fixture_reports(fixture)
    p = None
    try:
        ready = queue.Queue()
        threading.Thread(target=m.collect, args=(fixture.stdout, ready), daemon=True).start()
        pid, hwnd = map(int, ready.get(timeout=15).split())
        assert pid == fixture.pid
        with tempfile.TemporaryDirectory() as t:
            db = pathlib.Path(t) / "scene.sqlite"
            p = m.start([str(exe), "runtime", "config/runtime.json", "--observe", str(pid),
                         "--capture", str(m.ROOT / "target/scene-capture-win.exe"), str(hwnd),
                         str(hz), "--db", str(db), "--profile"]+(["--capture-hires"] if hires else []), stdin=sp.PIPE)
            out, err = queue.Queue(), []
            threading.Thread(target=m.collect, args=(p.stdout, out), daemon=True).start()
            er = threading.Thread(target=lambda: err.extend(p.stderr.readlines()), daemon=True)
            er.start()
            start = next_send = time.monotonic()
            sent = late = lastrev = changed_total = durable = 0
            max_pending = None
            peak_wal = 0
            wal = db.with_name(db.name + "-wal")
            responses, events = {}, []

            def receive(line, during):
                nonlocal late, lastrev, changed_total, durable, max_pending
                v = json.loads(line)
                if v.get("event") == "capture":
                    assert v["scope"] == (pid << 32) + 2 and v["revision"] >= lastrev
                    lastrev = v["revision"]
                    if "durable_revision" in v:
                        assert durable <= v["durable_revision"] <= lastrev
                        durable=v["durable_revision"]; max_pending=max(max_pending or 0,lastrev-durable)
                    changed_total += v["changed"]
                    if during:
                        events.append(time.monotonic() - start)
                if "id" in v:
                    assert v["id"] not in responses and v["state"] == "verified"
                    responses[v["id"]] = v
                    late += not during

            while time.monotonic() - start < seconds:
                if time.monotonic() >= next_send:
                    with contextlib.suppress(FileNotFoundError):
                        peak_wal = max(peak_wal, wal.stat().st_size)
                    sent += 1
                    p.stdin.write(json.dumps(dict(id=sent, command="scene.stats", args={})) + "\n")
                    p.stdin.flush()
                    next_send += .5
                try:
                    line = out.get(timeout=.05)
                except queue.Empty:
                    continue
                assert line is not None, err
                receive(line, True)
            elapsed, peak = time.monotonic() - start, m.peak(p)
            p.stdin.close()
            p.wait(timeout=45)
            er.join(5)
            while (line := out.get(timeout=5)) is not None:
                receive(line, False)
            assert p.returncode == 0, err
            committed = int(next(l.split("=")[1] for l in err if l.startswith("runtime_committed=")))
            assert committed == lastrev == changed_total
            with contextlib.closing(sqlite3.connect(db)) as c:
                assert c.execute("pragma integrity_check").fetchone() == ("ok",)
                assert not c.execute("pragma foreign_key_check").fetchall()
                d, s, pr, rr, rp, end = c.execute("select committed,summarized,pruned,rollup_rows,rollups_pruned,ended_ms from sessions").fetchone()
                raw = c.execute("select count(*) from events").fetchone()[0]
                rollups = c.execute("select count(*) from motion").fetchone()[0]
                activity = c.execute("select sum(upserts+removes) from activity").fetchone()[0]
                assert d == committed == activity and raw == d-s-pr and rollups == rr-rp
                assert raw + rollups <= 100000 and end is not None
                assert c.execute("select w,h from nodes where role=250 and present=1").fetchall() == [size]
                edge=128 if hires else 64
                assert c.execute("select count(*) from nodes where role=251 and present=1").fetchone() == (((size[0]+edge-1)//edge)*((size[1]+edge-1)//edge),)
                assert c.execute("select count(*) from nodes n join events e on n.session=e.session and n.last_seq=e.seq where n.present=1 and (e.op!=1 or n.node!=e.node or n.flags!=e.flags or n.x!=e.x or n.y!=e.y or n.w!=e.w or n.h!=e.h)").fetchone() == (0,)
            m.stop(fixture)
            reader.join(3)
            assert not errors, errors
            prof = next(json.loads(l)["runtime"] for l in err if l.startswith("{") and "phase_profile" in l)
            bins = [sum(a <= x < a+10 for x in events) for a in range(2,int(elapsed)-9,10)]
            fps = sum(x >= 2 for x in events) / (elapsed-2)
            print(json.dumps(dict(exe=exe.name, seconds=round(elapsed,3), hz=hz,
                steady_fps=round(fps,2), frames=len(events), buckets=bins,
                rate_met=fps >= hz*.98 and all(n >= hz*10*.98 for n in bins),
                sent=sent, received=len(responses), late=late,
                max_receiver_age_ms=max((v["capture_observation"]["last_received_age_ms"] or 0 for v in responses.values()), default=0),
                peak_rss_kib=peak, committed=d, raw=raw, pruned=pr, summarized=s,
                rollups=rollups, activity=activity, integrity="ok", db_bytes=db.stat().st_size,
                sampled_peak_wal_bytes=peak_wal, size=size, tile_edge=edge, max_observed_pending_revisions=max_pending,
                source_reports=[line for _,line in reports[-3:]],
                profile=prof["frame_service"], pressure=prof["budget_pressure"])), flush=True)
    finally:
        m.stop(p)
        m.stop(fixture)


if __name__ == "__main__":
    run(pathlib.Path(sys.argv[1]).resolve(), int(sys.argv[2]), int(sys.argv[3]),tuple(map(int,sys.argv[4:6])) if len(sys.argv)==6 else (1920,1080),len(sys.argv)==6)

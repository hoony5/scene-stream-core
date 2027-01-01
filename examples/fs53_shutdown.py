"""Actual subprocess lifetime regression; no model inference."""
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import time

def main(engine, lexicon):
    with tempfile.TemporaryDirectory() as directory:
        d = pathlib.Path(directory)
        receipt = d / "pid"
        worker = d / "worker"
        worker.write_text("#!/usr/bin/env python3\nimport os, pathlib, sys, time\n"
                          + f"pathlib.Path({str(receipt)!r}).write_text(str(os.getpid()))\n"
                          + "sys.stdin.readline(); time.sleep(60)\n")
        worker.chmod(0o700)
        p = subprocess.Popen([engine, "contextual", lexicon, str(d/"profile.db"), "--mission","on",
                              "--mission-model",str(worker)], stdin=subprocess.PIPE,stdout=subprocess.PIPE,
                             text=True,env=dict(os.environ, SCENE_QWEN4_SPECULATE="1"))
        child = None
        try:
            for rev in (1,2):
                p.stdin.write(json.dumps({"preview":{"id":1,"revision":rev,"text":"create a dashboard"}})+"\n")
                p.stdin.flush()
                row=json.loads(p.stdout.readline())
            assert row["mission"]["speculative_model_calls"]==1, row
            deadline=time.monotonic()+5
            while not receipt.exists() and time.monotonic()<deadline:time.sleep(.01)
            child=int(receipt.read_text())
            start=time.monotonic()
            p.stdin.close()
            assert p.wait(timeout=2)==0
            elapsed=(time.monotonic()-start)*1000
            try:os.kill(child,0)
            except ProcessLookupError:pass
            else:raise AssertionError("worker survived engine exit")
            child=None
            print(json.dumps({"worker_reclaimed":True,"shutdown_ms":elapsed}))
        finally:
            if p.poll() is None:p.kill();p.wait()
            p.stdout.close()
            if child is not None:
                try:os.kill(child,9)
                except ProcessLookupError:pass
if __name__=="__main__":main(*sys.argv[1:])

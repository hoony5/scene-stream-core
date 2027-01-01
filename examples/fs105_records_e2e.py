"""Actual native queue, managed Host, and generated record runtime holdouts."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time

from development_bridge import ManagedDevelopment
from mission_runner import DefaultExecutor, GenerationExecutor
from voice_stream import Router

engine, harness, config, out = [Path(v).resolve() for v in sys.argv[1:5]]
out.mkdir(parents=True, exist_ok=False)
root = out / "artifacts"
root.mkdir()
(root / "scope.marker").write_bytes(b"scene-generation-v1\n")
os.environ["SCENE_DEV_PYTHON"] = sys.executable
os.environ["SCENE_DEV_NODE"] = shutil.which("node") or ""
cfg_data = json.loads(config.read_text(encoding="utf-8"))
cfg_data["provider"]["live"] = False
cfg_data["storage"]["path"] = str(out / "host.sqlite3")
cfg_data.pop("spec", None)
cfg = out / "config.json"
cfg.write_text(json.dumps(cfg_data), encoding="utf-8")
subprocess.run([str(engine), "lexicon", "seed", str(out / "lex.db")], check=True, capture_output=True)
router = Router(str(engine), str(out / "lex.db"), str(out / "profile.db"), mission=True,
                queue_db=out / "queue.db", generation=True)
managed = ManagedDevelopment(harness, hashlib.sha256(harness.read_bytes()).hexdigest(), cfg, root)
executor = DefaultExecutor(GenerationExecutor(engine, root), managed=managed)
holdouts = [
    ([{"op":"get","key":"missing"},{"op":"put","key":"b","value":-4},{"op":"put","key":"a","value":7},
      {"op":"count"},{"op":"remove","key":"b"},{"op":"get","key":"a"},{"op":"count"}],
     {"state":{"a":7},"results":[None,None,None,2,-4,7,1]}),
    ([{"op":"remove","key":"x"},{"op":"count"}], {"state":{},"results":[None,0]}),
    ([{"op":"put","key":"edge","value":100000},{"op":"put","key":"edge","value":-100000}],
     {"state":{"edge":-100000},"results":[None,100000]}),
]
bad = [[{"op":"put","key":"a","value":1},{"op":"remove","key":"!"}],
       [{"op":"get","key":"a\n"}], [{"op":"put","key":"a","value":1.25}]]
records = []
try:
    for text, lang in [
        ("create a python program to manage inventory records", "python"),
        ("자바스크립트로 기록을 관리하는 프로그램 만들어", "javascript"),
    ]:
        start = time.perf_counter()
        router.queue_input(text)
        plan = router.queue_next()["mission"]
        assert plan["state"] == "planned" and plan["delivery"]["model"] == "local", plan
        assert executor.operations(plan) == ["interface", "system", "feature"]
        result = executor(router, plan)
        assert result["terminal"] and result["managed_stages"] == ["interface", "system", "feature"], result
        assert result["tasks"][0]["state"] == "done" and result["managed_model_requests"] == 0, result
        dest = root / result["managed_run"]
        cmd = [sys.executable, str(dest / "app.py")] if lang == "python" else [os.environ["SCENE_DEV_NODE"], str(dest / "app.cjs")]
        for value, expected in holdouts:
            p = subprocess.run(cmd, input=json.dumps(value).encode(), capture_output=True, timeout=10)
            assert p.returncode == 0 and json.loads(p.stdout) == expected, (p.returncode, p.stdout, p.stderr)
        for value in bad:
            p = subprocess.run(cmd, input=json.dumps(value).encode(), capture_output=True, timeout=10)
            assert p.returncode != 0 and not p.stdout, p
        records.append({"language":lang,"elapsed_ms":(time.perf_counter()-start)*1000,
                        "positive_holdouts":len(holdouts),"negative_holdouts":len(bad),
                        "model_requests":0,"run":result["managed_run"]})
    router.queue_input("create a python program to persist records to a server")
    assert router.queue_next()["mission"]["state"] == "clarify"
    assert len(list(root.glob("scene-*"))) == 2
finally:
    router.close()
(out / "summary.json").write_text(json.dumps({"runs":records,"unsupported_clarified":True},indent=2),encoding="utf-8")
print(json.dumps(records))

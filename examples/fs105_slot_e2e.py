"""Live Codex slot selection only; evaluate generated result using known independent inputs."""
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
slot = out / "slot"
slot.mkdir()
(slot / "scope.marker").write_bytes(b"scene-semantic-slot-v1\n")
cli = Path(shutil.which("codex") or "").resolve(strict=True)
worker = [sys.executable, str(Path(__file__).resolve().with_name("codex_slot_worker.py")),
          str(cli),str(slot),hashlib.sha256(cli.read_bytes()).hexdigest()]
os.environ["SCENE_DEV_PYTHON"] = sys.executable
os.environ["SCENE_DEV_NODE"] = shutil.which("node") or ""
cfg_data=json.loads(config.read_text(encoding="utf-8"))
cfg_data["provider"]["live"]=False
cfg_data["storage"]["path"]=str(out/"host.sqlite3")
cfg_data.pop("spec",None)
cfg=out/"config.json"
cfg.write_text(json.dumps(cfg_data),encoding="utf-8")
subprocess.run([str(engine),"lexicon","seed",str(out/"lex.db")],check=True,capture_output=True)
router=Router(str(engine),str(out/"lex.db"),str(out/"profile.db"),mission=True,
              queue_db=out/"queue.db",generation=True,generation_slot_worker=worker)
managed=ManagedDevelopment(harness,hashlib.sha256(harness.read_bytes()).hexdigest(),cfg,root)
executor=DefaultExecutor(GenerationExecutor(engine,root),managed=managed)
records=[]
try:
    preview=router.preview("create a python program to determine how many values greater than 0")
    assert preview["mission"]["model_calls"]==0
    router.reset()
    for text,lang,expected,calls in [
        ("create a python program to sum values greater than 0","python",{"result":8},0),
        ("create a python program to determine how many values greater than 0","python",{"result":3},1),
        ("create a javascript program to calculate the combined amount of values greater than 0","javascript",{"result":8},1),
    ]:
        start=time.perf_counter()
        router.queue_input(text)
        plan=router.queue_next()["mission"]
        observed={"text":text,"state":plan["state"],"model_calls":plan["model_calls"]}
        records.append(observed)
        (out/"summary.json").write_text(json.dumps(records,indent=2),encoding="utf-8")
        assert plan["state"]=="planned" and plan["model_calls"]==calls,plan
        result=executor(router,plan)
        assert result["terminal"] and result["managed_model_requests"]==0 and result["tasks"][0]["state"]=="done",result
        dest=root/result["managed_run"]
        cmd=[sys.executable,str(dest/"app.py")] if lang=="python" else [os.environ["SCENE_DEV_NODE"],str(dest/"app.cjs")]
        p=subprocess.run(cmd,input=b"[-3,1,3,4]",capture_output=True,timeout=10)
        assert p.returncode==0 and json.loads(p.stdout)==expected,p
        observed.update({"elapsed_ms":(time.perf_counter()-start)*1000,"output":expected,"managed_model_requests":0})
    router.queue_input("create a python program to average values greater than 0")
    refused=router.queue_next()["mission"]
    assert refused["state"]=="clarify" and refused["model_calls"]==0
finally:
    router.close()
    (out/"summary.json").write_text(json.dumps(records,indent=2),encoding="utf-8")
usage=[json.loads(line) for line in (slot/"slot-usage.jsonl").read_text(encoding="utf-8").splitlines()]
assert len(usage)==2 and all(x["candidate_count"]==3 for x in usage),usage
assert json.loads((slot/"slot-closed.json").read_text())["reaped"] is True
print(json.dumps(records))

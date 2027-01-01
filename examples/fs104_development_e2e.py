"""Real native Scene queue + external managed host + emitted Python and Node programs."""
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
root=out/"artifacts";root.mkdir();(root/"scope.marker").write_bytes(b"scene-generation-v1\n")
os.environ["SCENE_DEV_PYTHON"]=sys.executable
os.environ["SCENE_DEV_NODE"]=shutil.which("node") or ""
local_cfg=json.loads(config.read_text(encoding="utf-8"));local_cfg["provider"]["live"]=False
local_cfg["storage"]["path"]=str(out/"host.sqlite3")
local_cfg.pop("spec",None)
cfg=out/"config.json";cfg.write_text(json.dumps(local_cfg),encoding="utf-8")
subprocess.run([str(engine),"lexicon","seed",str(out/"lex.db")],check=True,capture_output=True)
router=Router(str(engine),str(out/"lex.db"),str(out/"profile.db"),mission=True,queue_db=out/"queue.db",generation=True)
managed=ManagedDevelopment(harness,hashlib.sha256(harness.read_bytes()).hexdigest(),cfg,root)
executor=DefaultExecutor(GenerationExecutor(engine,root),managed=managed)
records=[]
try:
    for text,lang,expected in [
        ("create a python program to sum values greater than 0","python",{"result":8}),
        ("자바스크립트로 2보다 작은 값의 개수를 구하는 프로그램 만들어","javascript",{"result":2}),
    ]:
        start=time.perf_counter()
        router.queue_input(text)
        queued=router.queue_next();plan=queued["mission"]
        assert plan["state"]=="planned" and plan["delivery"]["model"]=="local",plan
        assert executor.operations(plan)==["interface","system","feature"]
        result=executor(router,plan)
        assert result["terminal"] and result["managed_stages"]==["interface","system","feature"],result
        assert result["tasks"][0]["state"]=="done" and result["managed_model_requests"]==0,result
        dest=root/result["managed_run"]
        command=[sys.executable,str(dest/"app.py")] if lang=="python" else [os.environ["SCENE_DEV_NODE"],str(dest/"app.cjs")]
        p=subprocess.run(command,input=b"[-3,1,3,4]",capture_output=True,timeout=10)
        assert p.returncode==0 and json.loads(p.stdout)==expected,(p.returncode,p.stdout)
        records.append({"text":text,"elapsed_ms":(time.perf_counter()-start)*1000,"result":result,"holdout_output":expected})
    # Unsupported generation remains a native clarification and cannot launch a model.
    router.queue_input("create a python program to average values greater than 0")
    refused=router.queue_next()["mission"]
    assert refused["state"]=="clarify",refused
    assert len(list(root.glob("scene-*")))==2
finally:
    router.close()
(out/"summary.json").write_text(json.dumps({"runs":records,"unsupported_clarified":True},indent=2),encoding="utf-8")
print(json.dumps([{"text":x["text"],"elapsed_ms":x["elapsed_ms"],"holdout_output":x["holdout_output"]} for x in records]))

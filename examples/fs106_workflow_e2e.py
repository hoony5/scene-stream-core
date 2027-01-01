"""FS-106 actual native queue + original managed Host + runtime contract holdouts."""
import concurrent.futures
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
def connect():
    return Router(str(engine), str(out / "lex.db"), str(out / "profile.db"), mission=True,
                  queue_db=out / "queue.db", generation=True)
router = connect()
managed = ManagedDevelopment(harness, hashlib.sha256(harness.read_bytes()).hexdigest(), cfg, root)
executor = DefaultExecutor(GenerationExecutor(engine, root), managed=managed)
runs=[]
def runtime(result, language, positives, negatives, start):
    assert result["terminal"] and result["tasks"][0]["state"] == "done", result
    assert result["managed_stages"] == ["interface","system","feature"] and result["managed_model_requests"] == 0, result
    dest = root / result["managed_run"]
    cmd = [sys.executable, str(dest/"app.py")] if language=="python" else [os.environ["SCENE_DEV_NODE"], str(dest/"app.cjs")]
    for value, expected in positives:
        p = subprocess.run(cmd,input=json.dumps(value).encode(),capture_output=True,timeout=10)
        assert p.returncode==0 and json.loads(p.stdout)==expected,(p.returncode,p.stdout,p.stderr)
    for value in negatives:
        p=subprocess.run(cmd,input=json.dumps(value).encode(),capture_output=True,timeout=10)
        assert p.returncode!=0 and not p.stdout,p
    runs.append({"language":language,"run":result["managed_run"],"positive":len(positives),"negative":len(negatives),
                 "model_requests":0,"elapsed_ms":(time.perf_counter()-start)*1000})
    return dest

def start_plan(text):
    router.queue_input(text)
    plan=router.queue_next()["mission"]
    assert plan["state"]=="planned" and plan["model_calls"]==0,plan
    assert executor.operations(plan)==["interface","system","feature"]
    return plan

def expect_rejected(call):
    try:call()
    except RuntimeError:return
    raise AssertionError("should reject")

try:
    start=time.perf_counter()
    plan=start_plan("create a python workflow for game flow")
    with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
        f=pool.submit(executor,router,plan)
        deadline=time.monotonic()+10
        while True:
            snap=router.event(op="input_status")
            if snap["active"] is not None:break
            assert not f.done() and time.monotonic()<deadline,"managed mission did not become active"
            time.sleep(.01)
        mission=snap["active"]["id"]
        q=router.queue_input("add search")
        bad=q["items"][-1]["id"]
        expect_rejected(lambda:router.event(op="input_steer",item=bad,mission=mission))
        router.event(op="input_remove",item=bad)
        q=router.queue_input("add transition running pause to finished")
        bad=q["items"][-1]["id"]
        expect_rejected(lambda:router.event(op="input_steer",item=bad,mission=mission))
        router.event(op="input_remove",item=bad)
        q=router.queue_input("add transition paused quit to finished")
        item=q["items"][-1]["id"]
        expect_rejected(lambda:router.event(op="input_steer",item=item,mission=mission+1))
        s=router.event(op="input_steer",item=item,mission=mission)
        assert s["active"]["cancel_requested"] is False and s["items"][0]["mode"]=="steer",s
        q2=router.queue_input("add transition idle quit to finished")
        item2=q2["items"][-1]["id"]
        expect_rejected(lambda:router.event(op="input_steer",item=item2,mission=mission))
        router.event(op="input_remove",item=item2)
        original=f.result(120)
    base=runtime(original,"python",[
        (["start","finish"],{"state":"finished","trace":["running","finished"]}),
        (["start","pause","resume","pause"],{"state":"paused","trace":["running","paused","running","paused"]})],
        [["start","pause","quit"],["finish"],["start",5]],start)
    before={x.name:hashlib.sha256(x.read_bytes()).hexdigest() for x in base.iterdir()}
    # Reopen the actual native SQLite queue before consuming the bound revision.
    router.close()
    router=connect()
    assert router.event(op="input_status")["items"][0]["mode"]=="steer"
    start=time.perf_counter()
    queued=router.queue_next()
    assert queued["refined_from"]==mission and queued["dequeued"]["text"]=="add transition paused quit to finished",queued
    refined=queued["mission"]
    assert refined["state"]=="planned" and refined["model_calls"]==0
    b=refined["tasks"][0]["generation"]["blueprint"]
    assert b["transitions"][-1]=={"from":"paused","event":"quit","to":"finished"}
    assert b["examples"][-1]=={"input":["start","pause","quit"],"expected":{"state":"finished","trace":["running","paused","finished"]}}
    revised=runtime(executor(router,refined),"python",[
        (["start","pause","quit"],{"state":"finished","trace":["running","paused","finished"]}),
        (["start","finish"],{"state":"finished","trace":["running","finished"]})],
        [["quit"],["start","quit"],["start","pause","quit","resume"]],start)
    assert base!=revised and before=={x.name:hashlib.sha256(x.read_bytes()).hexdigest() for x in base.iterdir()}

    for text, lang, positive, negative in [
        ("자바스크립트로 화면 전환 상태 머신 만들어","javascript",
         [(["open_settings","back","open_details"],{"state":"details","trace":["settings","home","details"]}),
          ([],{"state":"home","trace":[]})],[["back"],["open_details","open_settings"]]),
        ("create a javascript workflow for api lifecycle","javascript",
         [(["submit","reject"],{"state":"rejected","trace":["pending","rejected"]}),
          (["submit"],{"state":"pending","trace":["pending"]})],[["approve"],["submit","approve","reject"]]),
        ("create a python workflow for api lifecycle","python",
         [(["submit","approve"],{"state":"approved","trace":["pending","approved"]}),
          (["submit"],{"state":"pending","trace":["pending"]})],[["reject"],["submit","submit"]]),
    ]:
        start=time.perf_counter()
        p=start_plan(text)
        runtime(executor(router,p),lang,positive,negative,start)
    # No preset dependency: a custom graph carries its own independent contract.
    custom={"domain":"workflow","name":"order_state","language":"javascript","initial":"new",
            "states":["new","paid","shipped"],"transitions":[{"from":"new","event":"pay","to":"paid"},{"from":"paid","event":"ship","to":"shipped"}],
            "examples":[{"input":[],"expected":{"state":"new","trace":[]}},{"input":["pay","ship"],"expected":{"state":"shipped","trace":["paid","shipped"]}}]}
    start=time.perf_counter()
    p=start_plan("develop blueprint "+json.dumps(custom,separators=(",",":")))
    runtime(executor(router,p),"javascript",[
        (["pay"],{"state":"paid","trace":["paid"]}),([],{"state":"new","trace":[]})],
        [["ship"],["pay","pay"]],start)
    # Independent wrong oracle and nondeterministic graph must fail before publication.
    for invalid in ["oracle","edge","coverage"]:
        bad=json.loads(json.dumps(custom))
        if invalid=="oracle":bad["examples"][1]["expected"]["state"]="paid"
        if invalid=="edge":bad["transitions"].append({"from":"new","event":"pay","to":"shipped"})
        if invalid=="coverage":bad["examples"][1]={"input":["pay"],"expected":{"state":"paid","trace":["paid"]}}
        proc=subprocess.run([str(harness),"--config",str(cfg),"agent-flow-local-development"],
            input=json.dumps({"run":"bad-"+invalid,"blueprint":bad}).encode(),capture_output=True,timeout=30)
        assert proc.returncode!=0,(invalid,proc.stdout,proc.stderr)
    router.queue_input("create a python workflow for database persistence")
    assert router.queue_next()["mission"]["state"]=="clarify"
    assert len(list(root.glob("scene-*")))==len(runs)
finally:
    router.close()
summary={"runs":runs,"steer_restart_verified":True,"base_immutable":True,"invalid_blueprints_rejected":3,"unsafe_purpose_clarified":True}
(out/"summary.json").write_text(json.dumps(summary,indent=2),encoding="utf-8")
print(json.dumps(summary))

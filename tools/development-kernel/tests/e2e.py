"""Standalone emitter plus actual Python/Node holdout execution."""
import json
import pathlib
import shutil
import subprocess
import sys
import tempfile

root=pathlib.Path(__file__).resolve().parents[1]
binary=pathlib.Path(sys.argv[1]).resolve()
blueprint=json.loads((root/"example.json").read_text(encoding="utf-8"))
for lang in ("python","javascript"):
    blueprint["language"]=lang
    reply=json.loads(subprocess.run([str(binary)],input=json.dumps(blueprint).encode(),
                                     capture_output=True,timeout=10,check=True).stdout)
    assert reply["execution_authorized"] is False
    assert reply["managed_executor_attached"] is False
    assert reply["independent_qa"] is False
    assert reply["model_requests"]==0
    with tempfile.TemporaryDirectory() as temp:
        source=pathlib.Path(temp)/("app.py" if lang=="python" else "app.cjs")
        source.write_text(reply["artifacts"]["feature"]["source"],encoding="utf-8")
        runtime=sys.executable if lang=="python" else shutil.which("node")
        assert runtime
        p=subprocess.run([runtime,str(source)],input=b"[0,40,41]",capture_output=True,timeout=10,check=True)
        assert json.loads(p.stdout)=={"alarms":1,"total":66}
        p=subprocess.run([runtime,str(source)],input=b"[1.5]",capture_output=True,timeout=10)
        assert p.returncode!=0
records={"domain":"records","name":"inventory","examples":[
    {"input":[],"expected":{"state":{},"results":[]}},
    {"input":[{"op":"put","key":"a","value":8},{"op":"get","key":"a"}],"expected":{"state":{"a":8},"results":[None,8]}}]}
for lang in ("python","javascript"):
    records["language"]=lang
    reply=json.loads(subprocess.run([str(binary)],input=json.dumps(records).encode(),capture_output=True,timeout=10,check=True).stdout)
    assert reply["execution_authorized"] is False and reply["managed_executor_attached"] is False and reply["independent_qa"] is False
    assert reply["model_requests"]==0
    with tempfile.TemporaryDirectory() as temp:
        source=pathlib.Path(temp)/("app.py" if lang=="python" else "app.cjs")
        source.write_text(reply["artifacts"]["feature"]["source"],encoding="utf-8")
        runtime=sys.executable if lang=="python" else shutil.which("node")
        assert runtime
        operations=[{"op":"put","key":"b","value":-9},{"op":"count"},{"op":"remove","key":"b"},{"op":"get","key":"b"}]
        p=subprocess.run([runtime,str(source)],input=json.dumps(operations).encode(),capture_output=True,timeout=10,check=True)
        assert json.loads(p.stdout)=={"state":{},"results":[None,1,-9,None]}
        p=subprocess.run([runtime,str(source)],input=b'[{"op":"count","extra":2}]',capture_output=True,timeout=10)
        assert p.returncode!=0 and not p.stdout
workflow={"domain":"workflow","name":"approval","initial":"draft","states":["draft","pending","approved"],
          "transitions":[{"from":"draft","event":"submit","to":"pending"},{"from":"pending","event":"approve","to":"approved"}],
          "examples":[{"input":[],"expected":{"state":"draft","trace":[]}},{"input":["submit","approve"],"expected":{"state":"approved","trace":["pending","approved"]}}]}
for lang in ("python","javascript"):
    workflow["language"]=lang
    reply=json.loads(subprocess.run([str(binary)],input=json.dumps(workflow).encode(),capture_output=True,timeout=10,check=True).stdout)
    assert reply["execution_authorized"] is False and reply["managed_executor_attached"] is False and reply["independent_qa"] is False
    assert reply["model_requests"]==0
    with tempfile.TemporaryDirectory() as temp:
        source=pathlib.Path(temp)/("app.py" if lang=="python" else "app.cjs")
        source.write_text(reply["artifacts"]["feature"]["source"],encoding="utf-8")
        runtime=sys.executable if lang=="python" else shutil.which("node")
        p=subprocess.run([runtime,str(source)],input=b'["submit"]',capture_output=True,timeout=10,check=True)
        assert json.loads(p.stdout)=={"state":"pending","trace":["pending"]}
        p=subprocess.run([runtime,str(source)],input=b'["approve"]',capture_output=True,timeout=10)
        assert p.returncode!=0 and not p.stdout
print("6 standalone runtime holdouts and 6 invalid inputs passed")

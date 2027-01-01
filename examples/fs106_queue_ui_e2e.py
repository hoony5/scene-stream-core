"""Real Tk QueuePanel controls, native queue, actual Host; no foreground capture."""
import hashlib,json,os,shutil,subprocess,sys,time,tkinter as tk
from pathlib import Path
from voice_stream import Router
from voice_queue import QueuePanel
from mission_runner import DefaultExecutor,GenerationExecutor
from development_bridge import ManagedDevelopment

engine,harness,config,out=[Path(v).resolve() for v in sys.argv[1:5]]
out.mkdir(parents=True,exist_ok=False)
root=out/"artifacts";root.mkdir();(root/"scope.marker").write_bytes(b"scene-generation-v1\n")
os.environ["SCENE_DEV_PYTHON"]=sys.executable
os.environ["SCENE_DEV_NODE"]=shutil.which("node") or ""
cfg_data=json.loads(config.read_text(encoding="utf-8"))
cfg_data["provider"]["live"]=False;cfg_data["storage"]["path"]=str(out/"host.sqlite3");cfg_data.pop("spec",None)
cfg=out/"config.json";cfg.write_text(json.dumps(cfg_data),encoding="utf-8")
subprocess.run([str(engine),"lexicon","seed",str(out/"lex.db")],check=True,capture_output=True)
router=Router(str(engine),str(out/"lex.db"),str(out/"profile.db"),mission=True,queue_db=out/"queue.db",generation=True)
host=ManagedDevelopment(harness,hashlib.sha256(harness.read_bytes()).hexdigest(),cfg,root)
window=tk.Tk();window.withdraw()
panel=QueuePanel(window,router,executor=DefaultExecutor(GenerationExecutor(engine,root),managed=host))
def wait(pred,seconds=20):
    end=time.monotonic()+seconds
    while time.monotonic()<end:
        window.update()
        if pred():return
        time.sleep(.01)
    raise AssertionError((panel.message.get(),panel.snapshot))
def normal(widget):return str(widget["state"])=="normal"
try:
    # A custom workflow with multiple independent legal paths keeps actual Host
    # review active long enough to drive both controls without injected delay.
    cases=[{"input":[],"expected":{"state":"idle","trace":[]}}]
    for n in range(1,14):
        events=["start"]+["pause","resume"]*(n%5)+["finish"]
        trace=["running"]+["paused","running"]*(n%5)+["finished"]
        cases.append({"input":events,"expected":{"state":"finished","trace":trace}})
    b={"domain":"workflow","name":"game_flow","language":"python","initial":"idle","states":["idle","running","paused","finished"],
       "transitions":[{"from":"idle","event":"start","to":"running"},{"from":"running","event":"pause","to":"paused"},{"from":"paused","event":"resume","to":"running"},{"from":"running","event":"finish","to":"finished"}],"examples":cases}
    request="develop blueprint "+json.dumps(b,separators=(",",":"))
    assert len(request.encode())<=4096
    wait(lambda:normal(panel.add))
    panel.draft.set(request);panel.add.invoke()
    wait(lambda:panel.executing and panel.snapshot.get("active") is not None and normal(panel.add))
    panel.draft.set("add transition paused quit to finished");panel.add.invoke()
    wait(lambda:bool(panel.snapshot.get("items")) and not panel.busy)
    item=panel.snapshot["items"][0]
    panel.tree.selection_set(str(item["id"]));panel.controls()
    wait(lambda:normal(panel.steer))
    panel.steer.invoke()
    wait(lambda:panel.snapshot.get("items") and panel.snapshot["items"][0]["mode"]=="steer")
    wait(lambda:len(list(root.glob("scene-*")))==2 and not panel.executing and not panel.snapshot.get("active"),60)
    results=[]
    for d in root.glob("scene-*"):
        interface=json.loads((d/"interface.json").read_text())
        p=subprocess.run([sys.executable,str(d/"app.py")],input=b'["start","pause","quit"]',capture_output=True,timeout=10)
        revised=any(e["event"]=="quit" for e in interface["transitions"])
        if revised:assert p.returncode==0 and json.loads(p.stdout)=={"state":"finished","trace":["running","paused","finished"]}
        else:assert p.returncode!=0 and not p.stdout
        results.append(revised)
    assert sorted(results)==[False,True]
finally:
    panel.close();router.close();window.destroy()
summary={"native_tk_controls":True,"foreground_used":False,"queue_then_steer":True,"immutable_artifacts":2,"model_calls":0}
(out/"summary.json").write_text(json.dumps(summary,indent=2),encoding="utf-8")
print(json.dumps(summary))

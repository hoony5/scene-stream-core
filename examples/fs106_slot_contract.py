"""Synthetic slot-only fixture. Not a model accuracy or speed benchmark."""
import json
from pathlib import Path
import subprocess
import sys
from voice_stream import Router

if sys.argv[1]=="--fixture":
    path=Path(sys.argv[2])
    for line in sys.stdin:
        req=json.loads(line)
        assert set(req)=={"question","request","options"}
        assert req["question"]=="unresolved registered workflow purpose"
        assert req["options"]==["ui_navigation","api_lifecycle","game_flow","abstain"]
        with path.open("a",encoding="utf-8") as f:f.write(json.dumps(req)+"\n")
        choices={"screen switching":("ui_navigation",.99),"ambiguous":("game_flow",.84),
                 "unknown domain":("arbitrary_code",.99),"not a preset":("abstain",.99)}
        choice,p=choices[req["request"]]
        print(json.dumps({"choice":choice,"confidence":p}),flush=True)
    sys.exit(0)
engine,out=[Path(v).resolve() for v in sys.argv[1:3]]
out.mkdir(parents=True,exist_ok=False)
calls=out/"requests.jsonl"
subprocess.run([str(engine),"lexicon","seed",str(out/"lex.db")],check=True,capture_output=True)
router=Router(str(engine),str(out/"lex.db"),str(out/"profile.db"),mission=True,generation=True,
              generation_slot_worker=[sys.executable,str(Path(__file__).resolve()),"--fixture",str(calls)])
prefix="create a python workflow for "
checks=[]
try:
    v=router.preview(prefix+"screen switching")["mission"]
    assert v["model_calls"]==0 and not calls.exists()
    router.reset()
    for hint,state,n in [("ui navigation","planned",0),("screen switching","planned",1),
                         ("screen switching","planned",0),
                         ("ambiguous","clarify",1),("unknown domain","clarify",1),
                         ("not a preset","clarify",1),("database persistence","clarify",0)]:
        v=router.final(prefix+hint)["mission"]
        assert v["state"]==state and v["model_calls"]==n,v
        if hint=="screen switching":
            b=v["tasks"][0]["generation"]["blueprint"]
            assert b["name"]=="ui_navigation" and b["language"]=="python"
            assert v["generation_cache_hit"] is (n==0)
        checks.append({"hint":hint,"state":state,"calls":n})
        router.reset()
    v=router.final("create a rust workflow for screen switching")["mission"]
    assert v["state"]=="clarify" and v["model_calls"]==0
finally:
    router.close()
requests=[json.loads(line) for line in calls.read_text(encoding="utf-8").splitlines()]
assert len(requests)==4 and all("python" not in json.dumps(r) for r in requests)
print(json.dumps({"fixture":True,"checks":checks,"preview_calls":0,"invalid_language_calls":0,"fixture_requests":len(requests)}))

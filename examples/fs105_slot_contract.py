"""Deterministic synthetic worker contract checks (not a model benchmark)."""
import json
from pathlib import Path
import subprocess
import sys
from voice_stream import Router

if sys.argv[1] == "--fixture":
    path = Path(sys.argv[2])
    for line in sys.stdin:
        req = json.loads(line)
        assert set(req) == {"question","request","options"}
        assert req["question"] == "unresolved registered metric reduction"
        assert req["options"] == ["sum","count","abstain"]
        with path.open("a",encoding="utf-8") as f:
            f.write(json.dumps(req)+"\n")
        choice = {"determine how many":("count",0.99),
                  "uncertain term":("sum",0.84),
                  "unsupported choice":("delete",0.99),
                  "missing intent":("abstain",0.99)}[req["request"]]
        print(json.dumps({"choice":choice[0],"confidence":choice[1]}),flush=True)
    sys.exit(0)

engine,out = [Path(v).resolve() for v in sys.argv[1:3]]
out.mkdir(parents=True,exist_ok=False)
calls = out/"requests.jsonl"
subprocess.run([str(engine),"lexicon","seed",str(out/"lex.db")],check=True,capture_output=True)
router=Router(str(engine),str(out/"lex.db"),str(out/"profile.db"),mission=True,generation=True,
              generation_slot_worker=[sys.executable,str(Path(__file__).resolve()),"--fixture",str(calls)])
prefix="create a python program to "
suffix=" values greater than 249"
checks=[]
try:
    v=router.preview(prefix+"determine how many"+suffix)["mission"]
    assert v["model_calls"]==0 and not calls.exists()
    router.reset()
    for hint,state,n in [("sum","planned",0),("tally","planned",0),("average","clarify",0),
                         ("determine how many","planned",1),("uncertain term","clarify",1),
                         ("unsupported choice","clarify",1),("missing intent","clarify",1)]:
        v=router.final(prefix+hint+suffix)["mission"]
        assert v["state"]==state and v["model_calls"]==n,v
        if hint=="determine how many":
            b=v["tasks"][0]["generation"]["blueprint"]
            assert b["metrics"][0]["reduce"]=="count" and b["metrics"][0]["steps"]==[{"op":"greater_than","value":249}]
        checks.append({"hint":hint,"state":state,"calls":n})
        router.reset()
    v=router.final(prefix+"determine how many values greater than 1000000")["mission"]
    assert v["state"]=="clarify" and v["model_calls"]==0
finally:
    router.close()
requests=[json.loads(line) for line in calls.read_text(encoding="utf-8").splitlines()]
assert len(requests)==4 and all("249" not in json.dumps(v) for v in requests)
print(json.dumps({"fixture":True,"checks":checks,"invalid_threshold_calls":0,"preview_calls":0,"fixture_requests":len(requests)}))

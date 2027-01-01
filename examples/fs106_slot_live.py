"""Two actual Codex purpose choices and an exact-repeat cache check."""
import hashlib,json,os,shutil,subprocess,sys,time
from pathlib import Path
from voice_stream import Router
engine,out=[Path(v).resolve() for v in sys.argv[1:3]]
cache_only=sys.argv[3:]==["--cache-only"]
out.mkdir(parents=True,exist_ok=False)
slot=out/"slot";slot.mkdir()
(slot/"scope.marker").write_bytes(b"scene-semantic-slot-v1\n")
cli=Path(shutil.which("codex") or "").resolve(strict=True)
worker=[sys.executable,str(Path(__file__).resolve().with_name("codex_slot_worker.py")),str(cli),str(slot),hashlib.sha256(cli.read_bytes()).hexdigest()]
subprocess.run([str(engine),"lexicon","seed",str(out/"lex.db")],check=True,capture_output=True)
router=Router(str(engine),str(out/"lex.db"),str(out/"profile.db"),mission=True,generation=True,generation_slot_worker=worker)
checks=[]
cases=(
    [("create a python workflow for navigation between app screens","ui_navigation",1),
     ("create a python workflow for navigation between app screens","ui_navigation",0)]
    if cache_only else [
        ("create a python workflow for screen switching","ui_navigation",1),
        ("create a javascript workflow for play session states","game_flow",1),
        ("create a python workflow for screen switching","ui_navigation",0),
    ])
first_accepted=False
try:
    for prompt,expected,n in cases:
        if n==0 and not first_accepted:
            checks.append({"expected":expected,"state":"skipped","reason":"no accepted choice to cache","pass":False})
            continue
        start=time.perf_counter()
        v=router.final(prompt)["mission"]
        record={"expected":expected,"state":v["state"],"model_calls":v["model_calls"],"cache_hit":v.get("generation_cache_hit",False),"elapsed_ms":(time.perf_counter()-start)*1000}
        checks.append(record)
        if v["state"]=="planned":record["actual"]=v["tasks"][0]["generation"]["blueprint"]["name"]
        record["pass"]=record.get("actual")==expected and v["model_calls"]==n and record["cache_hit"] is (n==0)
        if len(checks)==1:first_accepted=record["pass"]
        (out/"summary.json").write_text(json.dumps(checks,indent=2),encoding="utf-8")
        router.reset()
finally:
    router.close()
usage=[json.loads(line) for line in (slot/"slot-usage.jsonl").read_text(encoding="utf-8").splitlines()]
assert len(usage)==(1 if cache_only else 2) and all(x["candidate_count"]==4 for x in usage)
assert json.loads((slot/"slot-closed.json").read_text())["reaped"] is True
print(json.dumps({"checks":checks,"usage":usage}))
assert all(c["pass"] for c in checks),checks

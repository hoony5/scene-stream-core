"""Prior actual Figma receipt replay -> live isolated VS Code edit via one assist ingress.
No live Figma mutation/post-read, no production project or permission expansion."""
import argparse
import json
import os
import pathlib
import re
import subprocess
import sys
import time

p=argparse.ArgumentParser()
for name in ("engine","code","receipt","wav","whisper","model","output"):
    p.add_argument(name,type=pathlib.Path)
p.add_argument("--lang",choices=("ko","en"),default="en")
a=p.parse_args()
repo=pathlib.Path(__file__).resolve().parents[1]
engine,code,receipt,wav,whisper,model=[getattr(a,n).resolve(strict=True) for n in ("engine","code","receipt","wav","whisper","model")]
out=a.output.absolute()
out.mkdir(exist_ok=False)
manifest=out/"manifest.json"
manifest.write_text(json.dumps({
    "program":sys.executable,"args":[str(repo/"examples/fs47_vscode_handoff.py"),"--worker",str(code),str(receipt),str(out/"replay")],
    "scope":"figma-receipt-replay-qa","required_chain":["figma.receipt","vscode.geometry.apply"],"bindings":[
        {"capability":["design","design_editor","figma","edit","login_screen","design_document"],"operation":"figma.receipt"},
        {"capability":["develop","code_editor","vscode","implement","login_screen","source_changes"],"operation":"vscode.geometry.apply"}
    ]}),encoding="utf-8")
lex=out/"lex.db"
subprocess.run([str(engine),"lexicon","seed",str(lex)],check=True,stdout=subprocess.DEVNULL)
start=time.perf_counter()
result=subprocess.run([str(engine),"assist","--wav",str(wav),"--whisper",str(whisper),"--model",str(model),"--lang",a.lang,"--tts-request","--",str(repo/"config/runtime.json"),"--lexicon",str(lex),"--context",str(out/"profile.db"),"--mission","on","--mission-executor",str(manifest)],capture_output=True,text=True,encoding="utf-8",timeout=90,env=dict(os.environ,PYTHONUTF8="1"))
ms=(time.perf_counter()-start)*1000
(out/"stdout.jsonl").write_text(result.stdout,encoding="utf-8")
(out/"stderr.txt").write_text(result.stderr,encoding="utf-8")
assert result.returncode==0,result.stderr
rows=[json.loads(line) for line in result.stdout.splitlines()]
reply=next(x for x in rows if x.get("id")==1 and "state" in x)
assert reply["state"]=="verified",reply.get("mission")
assert reply["detail"]["status"]["counts"]=={"blocked":0,"done":2,"failed":0,"running":0,"total":2}
project=out/"replay/project"
d=json.loads(receipt.read_text(encoding="utf-8-sig"))
assert json.loads((project/"design.json").read_text())==d
page=(project/"index.html").read_text()
frame=re.search(r'<main data-figma-node="([^"]+)" style="([^"]+)">',page)
assert frame and frame[1]==d["node"]
styles=dict(x.split(":",1) for x in frame[2].split(";"))
assert all(styles[k]==str(d["after"][k])+"px" for k in ("width","height","gap"))
children=re.findall(r'<div data-figma-node="([^"]+)" style="width:(\d+)px;height:(\d+)px"></div>',page)
assert children==[(c["id"],str(c["width"]),str(c["height"])) for c in d["before"]["children"]]
editor=json.loads((project/"editor-receipt.json").read_text())
print(json.dumps({"verified":True,"mode":"receipt_replay_no_live_figma","ms":ms,"editor":editor,"counts":reply["detail"]["status"]["counts"]}))

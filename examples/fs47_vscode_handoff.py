"""Isolated macOS/Windows Figma receipt -> actual VS Code edit via the mission scheduler.
A supplied receipt is prior connector evidence, not a fresh Figma operation.
Requires explicit operator-selected VS Code CLI, engine, receipt and NEW output root.
"""
import argparse,json,pathlib,re,subprocess,time,sys
from mission_runner import execute_registered
from voice_stream import Router

EXTENSION=r"""
const vscode=require('vscode'),fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict');
exports.run=async function(){
 const root=vscode.workspace.workspaceFolders[0].uri.fsPath;
 const d=JSON.parse(fs.readFileSync(path.join(root,'design.json'),'utf8'));
 const project=path.join(root,'index.html'),uri=vscode.Uri.file(project);
 const doc=await vscode.workspace.openTextDocument(uri),before=doc.getText(),edit=new vscode.WorkspaceEdit();
 for(const k of ['width','height','gap']){
  if(d.before[k]===d.after[k])continue;
  const old=k+':'+d.before[k]+'px',idx=before.indexOf(old);
  assert(idx>=0&&before.indexOf(old,idx+old.length)<0);
  edit.replace(uri,new vscode.Range(doc.positionAt(idx),doc.positionAt(idx+old.length)),k+':'+d.after[k]+'px');
 }
 const start=process.hrtime.bigint();
 assert(await vscode.workspace.applyEdit(edit));assert(await doc.save());
 fs.writeFileSync(path.join(root,'editor-receipt.json'),JSON.stringify({ms:Number(process.hrtime.bigint()-start)/1e6,rss_mib:process.memoryUsage().rss/1048576,vscode:vscode.version}));
};
"""

def validate(d):
 if d.get("schema")!="scene.figma.geometry.v1" or d.get("source")!="figma_actual_tool" or d.get("after_evidence")!="mutation_reply":
  raise ValueError("explicit Figma mutation receipt required")
 if not re.fullmatch(r"[A-Za-z0-9]{8,64}",d["file"]) or not re.fullmatch(r"[0-9]+:[0-9]+",d["node"]):
  raise ValueError("source identity")
 for geo in (d["before"],d["after"]):
  if any(type(geo.get(k)) is not int or not 0<=geo[k]<=4096 for k in ("width","height","gap")) or not geo["width"] or not geo["height"]:
   raise ValueError("bounded integral geometry required")
 children=d["before"]["children"]
 if not 1<=len(children)<=32 or len({x["id"] for x in children})!=len(children):raise ValueError("child identity")
 for child in children:
  if not re.fullmatch(r"[0-9]+:[0-9]+",child["id"]) or any(type(child.get(k)) is not int or not 1<=child[k]<=4096 for k in ("width","height")):
   raise ValueError("child geometry")
 if "children" in d["after"] and d["after"]["children"]!=children:
  raise ValueError("child geometry/identity changed; frame-only adapter cannot apply")
 if d["before"]["width"]==d["after"]["width"] and d["before"]["height"]==d["after"]["height"] and d["before"]["gap"]==d["after"]["gap"]:
  raise ValueError("no changed geometry")
 return d

def html(d,key):
 g=d[key]
 children="".join(f'<div data-figma-node="{x["id"]}" style="width:{x["width"]}px;height:{x["height"]}px"></div>' for x in d["before"]["children"])
 return f'<main data-figma-node="{d["node"]}" style="display:flex;flex-direction:column;width:{g["width"]}px;height:{g["height"]}px;gap:{g["gap"]}px">{children}</main>'

def fixture(code,receipt_path,output,timeout=90,verify_timeout=30):
 source=pathlib.Path(receipt_path).resolve(strict=True)
 if source.stat().st_size>32768:raise ValueError("receipt bound")
 d=validate(json.loads(source.read_text(encoding="utf-8-sig")))
 root=pathlib.Path(output).resolve();root.mkdir(parents=True,exist_ok=False)
 project=root/"project";project.mkdir();ext=root/"extension";ext.mkdir()
 (ext/"package.json").write_text(json.dumps({"name":"scene-fs47-qa","publisher":"scene-local","version":"0.0.1","engines":{"vscode":"^1.85.0"},"main":"./extension.js","activationEvents":[]}))
 (ext/"extension.js").write_text("exports.activate=()=>{};")
 (ext/"test.js").write_text(EXTENSION)
 path=project/"design.json";file=project/"index.html";receipt=project/"editor-receipt.json"
 def call(req):
  if req=={"id":1,"command":"figma.receipt","args":{}}:
   path.write_text(json.dumps(d));return {"state":"verified"}
  if req=={"id":2,"command":"vscode.geometry.apply","args":{},"allow_write":True}:
   if json.loads(path.read_text())!=d:raise ValueError("handoff mismatch")
   file.write_text(html(d,"before"))
   subprocess.run([code,"--new-window","--wait","--user-data-dir",str(root/"profile"),"--extensions-dir",str(root/"extensions"),"--disable-extensions",f"--extensionDevelopmentPath={ext}",f"--extensionTestsPath={ext/'test.js'}",str(project)],check=True,timeout=timeout,stdout=subprocess.DEVNULL)
   return {"state":"verified"}
  raise ValueError("unregistered handoff request")
 def verify_design(t,r):
  if validate(json.loads(path.read_text()))!=d:raise ValueError("receipt readback")
  return {"kind":"design_document","artifact_ref":str(path),"verification_evidence":"operator-supplied actual Figma receipt; connector post-read evidence remains external"}
 def verify_develop(t,r):
  deadline=time.monotonic()+verify_timeout
  while not receipt.exists() and time.monotonic()<deadline:time.sleep(.2)
  if not receipt.exists() or file.read_text()!=html(d,"after"):raise ValueError("editor readback")
  return {"kind":"source_changes","artifact_ref":str(file),"verification_evidence":"actual VS Code WorkspaceEdit/save; exact independent HTML readback"}
 registry={
  ("design","design_editor","figma","edit","login_screen","design_document"):({"id":1,"command":"figma.receipt","args":{}},verify_design,None),
  ("develop","code_editor","vscode","implement","login_screen","source_changes"):({"id":2,"command":"vscode.geometry.apply","args":{},"allow_write":True},verify_develop,None)
 }
 return d,root,project,registry,call

def main():
 p=argparse.ArgumentParser()
 for k in ("engine","code","receipt","output"):p.add_argument(k)
 p.add_argument("--utterance-file",help="explicit bounded final ASR transcript; no command interpolation")
 a=p.parse_args();engine=str(pathlib.Path(a.engine).resolve(strict=True));code=str(pathlib.Path(a.code).resolve(strict=True))
 d,root,project,registry,call=fixture(code,a.receipt,a.output)
 dictionary=str(root/"lexicon.db");subprocess.run([engine,"lexicon","seed",dictionary],check=True,stdout=subprocess.DEVNULL)
 router=Router(engine,dictionary,str(root/"context.db"),mission=True)
 try:
  utterance="update the login screen design in Figma then implement it in VS Code"
  if a.utterance_file:
   source=pathlib.Path(a.utterance_file).resolve(strict=True)
   if source.stat().st_size>4096:raise ValueError("utterance bound")
   utterance=source.read_text(encoding="utf-8-sig").strip()
  plan=router.final(utterance)["mission"]
  if plan.get("state")!="planned":raise ValueError("unresolved handoff: "+str(plan.get("state")))
  left,right=plan["tasks"]
  assert left["tool"]["provider"]=="figma" and right["tool"]["provider"]=="vscode"
  assert right["depends_on"]==[left["id"]] and right["inputs"][0]["artifact_id"]==left["artifact"]["id"] and plan["model_calls"]==0
  final=execute_registered(router,plan,registry,call);assert final["counts"]["done"]==2,final
  print(json.dumps({"file":d["file"],"node":d["node"],"counts":final["counts"],"model_calls":plan["model_calls"],"editor":json.loads((project/"editor-receipt.json").read_text()),"delivery":final["delivery"]},ensure_ascii=False))
 finally:router.close()

def worker(argv):
 p=argparse.ArgumentParser()
 for k in ("code","receipt","output"):p.add_argument(k)
 a=p.parse_args(argv)
 code=str(pathlib.Path(a.code).resolve(strict=True))
 _,_,_,registry,call=fixture(code,a.receipt,a.output,timeout=20,verify_timeout=5)
 operations={
  "figma.receipt":(1,registry[("design","design_editor","figma","edit","login_screen","design_document")]),
  "vscode.geometry.apply":(2,registry[("develop","code_editor","vscode","implement","login_screen","source_changes")])
 }
 for line in sys.stdin:
  try:
   q=json.loads(line)
   if set(q)!={"id","task","operation","test_outcome_required","no_deploy"} or q["test_outcome_required"] is not False or type(q["no_deploy"]) is not bool:
    raise ValueError("handoff request fields")
   task,(request,verify,_)=operations[q["operation"]]
   if q["task"]!=task or type(q["id"]) is not int:raise ValueError("handoff task identity")
   evidence=verify(None,call(request))
   print(json.dumps({"id":q["id"],"task":task,"operation":q["operation"],"evidence":evidence}),flush=True)
  except Exception:
   print('{"error":"handoff operation not verified"}',flush=True)
   break

if __name__=="__main__":
 if sys.argv[1:2]==["--worker"]:worker(sys.argv[2:])
 else:main()

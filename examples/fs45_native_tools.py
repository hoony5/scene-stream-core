"""Opt-in isolated real macOS FFmpeg + Node registered-command test.
Generic design editor only; never substitutes FFmpeg for Figma. No user assets.
"""
import argparse,difflib,json,pathlib,struct,zlib,subprocess,sys,time,threading,shutil
from voice_stream import Router
from mission_runner import execute,StatusTTS,bind_runtime_task

p=argparse.ArgumentParser()
for k in ("engine","dictionary","tts_binary","tts_model","transcript","output"):p.add_argument(k)
p.add_argument("--baseline-direct",action="store_true")
a=p.parse_args();root=pathlib.Path(a.output).resolve();root.mkdir(parents=True,exist_ok=False)
engine=str(pathlib.Path(a.engine).resolve());node=shutil.which("node");ffmpeg=shutil.which("ffmpeg")
if not node or not ffmpeg:raise RuntimeError("Node/FFmpeg unavailable")
# Small synthetic design asset, independent of implementation.
def chunk(k,data):return struct.pack(">I",len(data))+k+data+struct.pack(">I",zlib.crc32(k+data))
png=b"\x89PNG\r\n\x1a\n"+chunk(b"IHDR",struct.pack(">IIBBBBB",16,16,8,2,0,0,0))+chunk(b"IDAT",zlib.compress((b"\0"+b"\x18\x77\xaa"*16)*16))+chunk(b"IEND",b"")
(root/"input.png").write_bytes(png)
(root/"build.cjs").write_text("""const fs=require('node:fs');const g=JSON.parse(fs.readFileSync(process.argv[2]));fs.writeFileSync(process.argv[3],'<main><img src="design.png" width="'+g.width+'" height="'+g.height+'" alt="design"></main>');""")
(root/"test-template.cjs").write_text("""const assert=require('node:assert/strict'),fs=require('node:fs');const s=fs.readFileSync(process.argv[2],'utf8');assert.match(s,/width="80" height="40"/);assert.match(s,/src="design.png"/);""")
def path(mode="existing"):return {"type":"path","root":str(root),**({"mode":"new"} if mode=="new" else {})}
def arg(k):return {"param":k}
commands={
 "design.resize":{"op":"process","params":{"input":path(),"output":path("new")},"program":ffmpeg,"argv":["-v","error","-nostdin","-i",arg("input"),"-vf","scale=80:40","-frames:v","1","-threads","1",arg("output")]},
 "code.build":{"op":"process","params":{"script":path(),"graph":path(),"output":path("new")},"program":node,"argv":[arg("script"),arg("graph"),arg("output")]},
 "qa.prepare":{"op":"process","params":{"source":path(),"target":path("new")},"program":"/bin/cp","argv":[arg("source"),arg("target")]},
 "qa.run":{"op":"process","params":{"script":path(),"html":path()},"program":node,"argv":[arg("script"),arg("html")]},
}
cfg={"commands":commands,"allow":list(commands),"autonomous":[],"recipes":{},"ax_skills":[]}
# Keep existing registry metadata keys / schema, but no actual AX capabilities or broad commands.
base=json.loads(pathlib.Path("config/runtime.json").read_text())
base.update({k:v for k,v in cfg.items() if k!="ax_skills"})
config=root/"runtime.json";config.write_text(json.dumps(base))
class Client:
    def __init__(self):
        self.p=subprocess.Popen([engine,"runtime",str(config)],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True)
        self.lock=threading.Lock()
    def call(self,v):
        with self.lock:
            self.p.stdin.write(json.dumps(v)+"\n");self.p.stdin.flush();line=self.p.stdout.readline()
            if not line:raise RuntimeError("runtime disconnected")
            return json.loads(line)
    def close(self):
        self.p.stdin.close();assert self.p.wait(timeout=10)==0
clients=[Client(),Client()];router=Router(engine,a.dictionary,str(root/"context.db"),mission=True)
tts=StatusTTS(router,a.tts_binary,a.tts_model,root/"status")
timeline=[];guard=threading.Lock()
try:
 text=pathlib.Path(a.transcript).read_text().strip()
 plan=router.final(text)["mission"];assert plan["state"]=="planned",plan
 assert len(plan["tasks"])==4,plan
 design,code,prep,report=plan["tasks"]
 assert design["area"]=="design" and design["tool"]["provider"] is None and code["area"]=="develop" and code["depends_on"]==[1] and prep["lane"]=="prepare" and report["lane"]=="report",plan
 def verified_design(t,r):
    data=(root/"design.png").read_bytes()
    assert data[:8]==png[:8] and struct.unpack(">II",data[16:24])==(80,40)
    graph={"width":80,"height":40,"asset":"design.png"}
    (root/"design.json").write_text(json.dumps(graph))
    return {"kind":t["artifact"]["kind"],"artifact_ref":str(root/"design.json"),"verification_evidence":"FFmpeg output PNG IHDR verified 80x40"}
 def verified_code(t,r):
    assert (root/"index.html").read_text()=='<main><img src="design.png" width="80" height="40" alt="design"></main>'
    (root/"source.patch").write_text("".join(difflib.unified_diff([],[(root/"index.html").read_text()+"\n"],fromfile="/dev/null",tofile="index.html")))
    return {"kind":t["artifact"]["kind"],"artifact_ref":str(root/"source.patch"),"verification_evidence":"Node output independently matched HTML contract"}
 def verified_prep(t,r):
    assert (root/"test.cjs").read_bytes()==(root/"test-template.cjs").read_bytes()
    (root/"test-plan.json").write_text(json.dumps({"script":"test.cjs","target":"index.html","expected_dimensions":[80,40]}))
    return {"kind":t["artifact"]["kind"],"artifact_ref":str(root/"test-plan.json"),"verification_evidence":"test script copied and checked"}
 handlers={}
 for task,client,command,args,verify in [
  (design,clients[0],"design.resize",{"input":"input.png","output":"design.png"},verified_design),
  (code,clients[0],"code.build",{"script":"build.cjs","graph":"design.json","output":"index.html"},verified_code),
  (prep,clients[1],"qa.prepare",{"source":"test-template.cjs","target":"test.cjs"},verified_prep)]:
    req={"id":task["id"],"command":command,"args":args,"allow_write":True}
    if a.baseline_direct:
        def h(t,client=client,req=req,verify=verify):
            r=client.call(req)
            if r.get("state")!="verified":raise RuntimeError("runtime failure")
            return verify(t,r)
    else:h=bind_runtime_task(client.call,task,req,verify)
    def timed(t,h=h):
        start=time.monotonic_ns();result=h(t)
        with guard:timeline.append({"task":t["id"],"start":start,"end":time.monotonic_ns()})
        return result
    handlers[(task["area"],task["tool"]["class"],task["action"],task["artifact"]["kind"])]=timed
 started=time.monotonic_ns();state=execute(router,plan,handlers,tts);elapsed_ms=(time.monotonic_ns()-started)/1e6;assert state["counts"]["done"]==4,state
 result=clients[1].call({"id":99,"command":"qa.run","args":{"script":"test.cjs","html":"index.html"},"allow_write":True})
 assert result["state"]=="verified",result
 print(json.dumps({"text":text,"delivery":state["delivery"],"counts":state["counts"],"timeline":timeline,"elapsed_ms":elapsed_ms,"status_wavs":tts.n,"actual_test":result["state"]},ensure_ascii=False))
finally:
 tts.close();router.close()
 for c in clients:c.close()

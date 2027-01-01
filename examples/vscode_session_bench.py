"""Actual three-tool voice benchmark with an isolated task-owned editor session."""
import argparse, json, os, pathlib as P, socket, subprocess as S, sys, time
ROOT=P.Path(__file__).resolve().parents[1]
sys.path.insert(0,str(ROOT/"native/code"))
from vscode_session import Session, request
BEFORE="<!doctype html>\n<h1>Pending verification</h1>\n"
AFTER="<!doctype html>\n<h1>Verified: Git regression passed</h1>\n"
def dump(p,x):p.write_text(json.dumps(x),encoding="utf-8")
def entry(i):return dict(name=f"case-{i}.html",before=BEFORE,after=AFTER)
def worker(folder, code, git, shared, i, batch_count=0):
    session=None; base=folder; offset=i
    try:
        for line in sys.stdin:
            q=json.loads(line); t=time.perf_counter_ns()
            if set(q)!={"id","task","operation","test_outcome_required","no_deploy"} or q["test_outcome_required"] is not False or type(q["no_deploy"]) is not bool: raise ValueError("request")
            if batch_count:
                if shared=="-" or type(q["id"]) is not int or not 1<=q["id"]<=batch_count:
                    raise ValueError("batch scope")
                folder=base/f"mission-{q['id']}";i=offset+q["id"]-1
            op=q["operation"]
            if op=="git.compare" and q["task"]==1:
                a,b=folder/"expected.txt",folder/"observed.txt"
                if S.run([git,"diff","--no-index","--quiet","--",str(a),str(b)],timeout=5).returncode!=0 or a.read_bytes()!=b.read_bytes():raise RuntimeError("compare")
                with (folder/"report.json").open("x",encoding="utf-8") as f:json.dump({"outcome":"passed"},f)
                ev=dict(kind="test_report",artifact_ref="report.json",verification_evidence="Git exit and independent bytes")
            elif op=="document.create" and q["task"]==2:
                if json.loads((folder/"report.json").read_text())!={"outcome":"passed"}:raise RuntimeError("dependency")
                with (folder/"result.txt").open("xb") as f:f.write(b"Regression tests passed.\n")
                if (folder/"result.txt").read_bytes()!=b"Regression tests passed.\n":raise RuntimeError("readback")
                ev=dict(kind="document",artifact_ref="result.txt",verification_evidence="independent exact bytes")
            elif op=="vscode.edit" and q["task"]==3:
                if (folder/"result.txt").read_bytes()!=b"Regression tests passed.\n":raise RuntimeError("dependency")
                start=0
                if shared=="-":
                    session=Session(folder/"editor",code,[entry(i)])
                    start=session.start()
                    project=session.project
                else:project=P.Path(shared)
                result=request(project,"edit",entry(i)["name"])
                if session:session.close()
                dump(folder/"editor.json",dict(result,startup_ms=start))
                ev=dict(kind="source_changes",artifact_ref=str(project/entry(i)["name"]),verification_evidence="VS Code WorkspaceEdit/save and independent exact bytes")
            else:raise ValueError("unregistered")
            with (folder/"events.jsonl").open("a",encoding="utf-8") as f:f.write(json.dumps(dict(op=op,start=t,end=time.perf_counter_ns(),worker_pid=os.getpid()))+"\n")
            print(json.dumps({**{k:q[k] for k in ("id","task","operation")},"evidence":ev}),flush=True)
    except Exception as e:
        (folder/"error.txt").write_text(type(e).__name__+":"+str(e),encoding="utf-8")
        print('{"error":"operation not verified"}',flush=True)
    finally:
        if session:session.close()
def run(a,folder,shared,i):
    folder.mkdir()
    for name in ("expected.txt","observed.txt"):(folder/name).write_bytes(b"42\n")
    m=folder/"manifest.json"
    dump(m,dict(program=sys.executable,args=[str(P.Path(__file__).resolve()),"worker",str(folder),a.code,a.git,shared,str(i)],scope="three-tool-qa",required_chain=["git.compare","document.create","vscode.edit"],bindings=[
      dict(capability=["operate","qa_runner",None,"run","test_suite","test_report"],operation="git.compare"),
      dict(capability=["general","document_editor",None,"create","document","document"],operation="document.create"),
      dict(capability=["develop","code_editor","vscode","implement","website","source_changes"],operation="vscode.edit")]))
    t=time.perf_counter_ns()
    source=getattr(a,"source",None) or ["--wav",a.wav,"--whisper",a.whisper,"--model",a.model,"--lang","ko"]
    p=S.run([a.engine,"assist",*source,"--tts-request","--",str(ROOT/"config/runtime.json"),"--lexicon",str(folder.parent/"lex.db"),"--context",str(folder/"ctx.db"),"--mission","on","--mission-executor",str(m)],encoding="utf-8",capture_output=True,timeout=70,env=dict(os.environ,PYTHONUTF8="1"))
    ms=(time.perf_counter_ns()-t)/1e6
    (folder/"stdout.jsonl").write_text(p.stdout,encoding="utf-8");(folder/"stderr.txt").write_text(p.stderr,encoding="utf-8")
    rows=[json.loads(l) for l in p.stdout.splitlines()]
    r=next(x for x in rows if x.get("id")==1 and "state" in x)
    if p.returncode or r["state"]!="verified" or r["detail"]["status"]["counts"]!={"blocked":0,"done":3,"failed":0,"running":0,"total":3}:raise RuntimeError("mission not verified "+str(r)[:300])
    events=[json.loads(l) for l in (folder/"events.jsonl").read_text().splitlines()]
    timings={e["op"]:(e["end"]-e["start"])/1e6 for e in events}
    result=dict(mode="cold" if shared=="-" else "warm",i=i,e2e_ms=ms,operations_ms=timings,switch_ms=[(b["start"]-x["end"])/1e6 for x,b in zip(events,events[1:])],editor=json.loads((folder/"editor.json").read_text()),verified=True)
    result["input_ms"]=next(x["input_ms"] for x in rows if x.get("event")=="assist_input")
    result["runtime_ms"]=next(x["runtime_ms"] for x in rows if x.get("event")=="assist_end")
    print(json.dumps(result),flush=True);dump(folder/"timing.json",result)
    return result
def main():
    p=argparse.ArgumentParser()
    for k in ("engine","code","git","whisper","model","wav","output"):p.add_argument(k)
    p.add_argument("--count",type=int,default=5);a=p.parse_args()
    for k in ("engine","code","git","whisper","model","wav"):setattr(a,k,str(P.Path(getattr(a,k)).resolve(strict=True)))
    if not 1<=a.count<=30:raise ValueError("count")
    root=P.Path(a.output).resolve();root.mkdir(parents=True,exist_ok=False)
    S.run([a.engine,"lexicon","seed",str(root/"lex.db")],check=True,stdout=S.DEVNULL)
    for i in range(a.count):run(a,root/f"cold-{i}","-",i)
    warm=Session(root/"resident",a.code,[entry(i) for i in range(a.count+2)])
    try:
        print(json.dumps(dict(warm_start_ms=warm.start(),pid=warm.proc.pid)),flush=True)
        for i in range(a.count):run(a,root/f"warm-{i}",str(warm.project),i)
        try:request(warm.project,"edit",entry(0)["name"]);raise AssertionError("duplicate accepted")
        except RuntimeError:print('{"duplicate_rejected":true}',flush=True)
        probe=entry(a.count);file=warm.project/probe["name"]
        port=json.loads((warm.project/"ready.json").read_text())["port"]
        with socket.create_connection(("127.0.0.1",port),timeout=5) as conn:
            conn.sendall(json.dumps({"op":"edit","name":probe["name"],"token":"0"*64}).encode()+b"\n")
            with conn.makefile("rb") as stream:assert json.loads(stream.readline())=={"error":"operation not verified"}
        assert file.read_bytes()==BEFORE.encode()
        try:request(warm.project,"edit","../outside.html");raise AssertionError("scope escaped")
        except RuntimeError:pass
        file.write_bytes(b"stale preimage")
        try:request(warm.project,"edit",probe["name"]);raise AssertionError("stale accepted")
        except RuntimeError:pass
        assert file.read_bytes()==b"stale preimage"
        request(warm.project,"edit",entry(a.count+1)["name"])
        print('{"wrong_token_rejected":true,"path_escape_rejected":true,"stale_preimage_rejected":true,"subsequent_valid_edit":true}',flush=True)
    finally:warm.close()
if __name__=="__main__":
    if sys.argv[1]=="worker":worker(P.Path(sys.argv[2]),*sys.argv[3:5],sys.argv[5],int(sys.argv[6]),int(sys.argv[7]) if len(sys.argv)>7 else 0)
    else:main()

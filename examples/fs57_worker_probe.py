"""Actual fixed-chain worker reuse A/B, same local Rust runtime and isolated editor."""
import argparse,json,pathlib as P,subprocess as S,sys,time
from vscode_session_bench import Session, entry, dump, ROOT
TEXT="회귀 테스트 실행해. 그리고 문서 만들어줘. 그리고 VS 코드에서 웹 페이지 구현해줘."
def main():
    p=argparse.ArgumentParser()
    for k in ("engine","code","git","output"):p.add_argument(k)
    a=p.parse_args()
    for k in ("engine","code","git"):setattr(a,k,str(P.Path(getattr(a,k)).resolve(strict=True)))
    root=P.Path(a.output).resolve();root.mkdir(exist_ok=False)
    S.run([a.engine,"lexicon","seed",str(root/"lex.db")],check=True,stdout=S.DEVNULL)
    count=5
    editor=Session(root/"editor",a.code,[entry(i) for i in range(count*2+4)])
    try:
        editor.start()
        for mode,offset,n in (("restart",0,count),("reuse",count,count),("fault",count*2,2),("idle",count*2+2,2)):
            d=root/mode;d.mkdir()
            for i in range(1,n+2):
                f=d/f"mission-{i}";f.mkdir()
                (f/"expected.txt").write_bytes(b"42\n");(f/"observed.txt").write_bytes(b"43\n" if mode=="fault" and i==1 else b"42\n")
            manifest=d/"manifest.json"
            dump(manifest,dict(program=sys.executable,args=[str(ROOT/"examples/vscode_session_bench.py"),"worker",str(d),a.code,a.git,str(editor.project),str(offset),str(n)],scope="bounded-worker-qa",max_missions=n,reuse_worker=mode!="restart",idle_seconds=5 if mode=="idle" else 60,required_chain=["git.compare","document.create","vscode.edit"],bindings=[
                dict(capability=["operate","qa_runner",None,"run","test_suite","test_report"],operation="git.compare"),
                dict(capability=["general","document_editor",None,"create","document","document"],operation="document.create"),
                dict(capability=["develop","code_editor","vscode","implement","website","source_changes"],operation="vscode.edit")]))
            with (d/"stderr.log").open("wb") as log:
                proc=S.Popen([a.engine,"runtime",str(ROOT/"config/runtime.json"),"--lexicon",str(root/"lex.db"),"--context",str(d/"ctx.db"),"--mission","on","--mission-executor",str(manifest)],stdin=S.PIPE,stdout=S.PIPE,stderr=log,encoding="utf-8",bufsize=1)
                pids=set()
                try:
                    proc.stdin.write('{"id":0,"command":"scene.stats","args":{}}\n');proc.stdin.flush()
                    assert json.loads(proc.stdout.readline())["state"]=="rejected"
                    for i in range(1,n+2):
                        if mode=="idle" and i==2:time.sleep(6)
                        t=time.perf_counter()
                        proc.stdin.write(json.dumps(dict(id=i,text=TEXT),ensure_ascii=False)+"\n");proc.stdin.flush()
                        while True:
                            line=proc.stdout.readline()
                            if not line:raise RuntimeError("runtime exited")
                            row=json.loads(line)
                            if row.get("id")==i and "state" in row:break
                        ms=(time.perf_counter()-t)*1000
                        expected="unknown" if mode=="fault" and i==1 else "rejected" if mode=="fault" or (mode=="idle" and i>1) or i>n else "verified"
                        if row["state"]!=expected:raise RuntimeError(f"unexpected {mode} {i} {row['state']} != {expected}")
                        f=d/f"mission-{i}"
                        if expected=="verified":
                            assert row["detail"]["status"]["counts"]["done"]==3
                            assert (editor.project/entry(offset+i-1)["name"]).read_bytes()==entry(0)["after"].encode()
                            assert (f/"result.txt").read_bytes()==b"Regression tests passed.\n"
                            events=[json.loads(x) for x in (f/"events.jsonl").read_text().splitlines()];pids.update(x["worker_pid"] for x in events)
                        else:assert not (f/"result.txt").exists()
                        print(json.dumps(dict(mode=mode,id=i,state=expected,ms=ms)),flush=True)
                    if mode not in ("fault","idle"):
                        assert len(pids)==(n if mode=="restart" else 1)
                        print(json.dumps(dict(mode=mode,worker_pids=len(pids))),flush=True)
                finally:
                    proc.stdin.close()
                    try:proc.wait(timeout=10)
                    except S.TimeoutExpired:proc.terminate();proc.wait(timeout=5);raise
                    if proc.returncode:raise RuntimeError("runtime exit")
    finally:editor.close()
if __name__=="__main__":main()

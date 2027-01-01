"""Actual localhost model comparison; artificial always-model baseline vs exact-first routing."""
import json, os, pathlib, socket, subprocess, tempfile, time, statistics, urllib.request
ROOT=pathlib.Path(__file__).resolve().parents[1]
engine=str(ROOT/"target/release/scene-stream")
worker=str(ROOT/"examples/local_choice_worker.py")
model=os.environ.get("SCENE_CHOICE_MODEL",str(ROOT/"target/local-models/qwen2.5-0.5b-instruct-q4_k_m.gguf"))
cases=[
 ("show scene status",["scene.stats","scene.diff"],"scene.stats",False),
 ("read node",["scene.node","scene.stats"],"scene.node",False),
 ("read changes",["scene.diff","scene.node"],"scene.diff",False),
 ("화면 상태 조회",["scene.stats","scene.diff"],"scene.stats",False),
 ("객체 조회",["scene.node","scene.stats"],"scene.node",False),
 ("변경사항 조회",["scene.diff","scene.node"],"scene.diff",False),
 ("open youtube in browser",["browser.open","app.open"],"browser.open",True),
 ("open youtube in app",["terminal.open","app.open"],"app.open",True),
 ("use terminal for youtube",["terminal.open","browser.open"],"terminal.open",True),
 ("open youtube",["browser.open","app.open"],None,True),
 ("유튜브 실행",["browser.open","app.open"],None,True),
 ("브라우저에서 유튜브",["app.open","browser.open"],"browser.open",True),
]
def run():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    endpoint=f"http://127.0.0.1:{port}"
    env={**os.environ,"SCENE_CHOICE_ENDPOINT":endpoint}
    with tempfile.TemporaryDirectory(prefix="scene-choice-") as d, open(ROOT/"target/fs24-llama.log","w") as log:
        reg=pathlib.Path(d)/"registry.json"
        reg.write_text(json.dumps([dict(pattern=text,command=c) for text,options,wanted,amb in cases for c in options if amb or c==wanted],ensure_ascii=False))
        server=subprocess.Popen(["llama-server","-m",model,"--host","127.0.0.1","--port",str(port),"-c","2048","-t","4","-np","1"],stdout=log,stderr=log)
        try:
            for _ in range(150):
                if server.poll() is not None:raise RuntimeError("llama-server failed")
                try:
                    with urllib.request.urlopen(endpoint+"/health",timeout=1) as r:
                        if r.status==200:break
                except Exception:time.sleep(.2)
            else:raise TimeoutError("model load")
            # Warm the model on unrelated input, outside measured requests.
            subprocess.run([worker],env=env,input=json.dumps({"text":"test","candidates":[{"command":"a"},{"command":"b"}]})+"\n",text=True,stdout=subprocess.DEVNULL,check=True)
            for mode in ("always","gated","gated","always"):
                cmd=[worker] if mode=="always" else [engine,"intent",str(reg),"--intent-model",worker]
                p=subprocess.Popen(cmd,env=env,text=True,stdin=subprocess.PIPE,stdout=subprocess.PIPE)
                try:
                    rows=[]
                    for text,options,wanted,amb in cases:
                        message=json.dumps({"text":text,"candidates":[{"command":c,"args":{}} for c in options]},ensure_ascii=False) if mode=="always" else text
                        t=time.monotonic();p.stdin.write(message+"\n");p.stdin.flush()
                        v=json.loads(p.stdout.readline());ms=(time.monotonic()-t)*1000
                        if mode=="always":
                            i=v.get("index");actual=options[i] if type(i) is int and 0<=i<len(options) else None;calls=1
                        else:
                            actual=(v.get("request") or v.get("advice",{}).get("candidate") or {}).get("command");calls=v["model_calls"]
                            if amb:assert v.get("request") is None
                            else:assert calls==0
                        rss=int(subprocess.check_output(["ps","-o","rss=","-p",str(server.pid)],text=True).strip())
                        rows.append(dict(text=text,ambiguous=amb,wanted=wanted,choice=actual,correct=actual==wanted,ms=ms,calls=calls,rss=rss))
                    ms=sorted(x["ms"] for x in rows)
                    print(json.dumps(dict(mode=mode,n=len(rows),correct=sum(x["correct"] for x in rows),ambiguous_correct=sum(x["correct"] and x["ambiguous"] for x in rows),calls=sum(x["calls"] for x in rows),p50_ms=statistics.median(ms),p95_ms=ms[-1],wall_ms=sum(ms),peak_model_rss_kib=max(x["rss"] for x in rows),rows=rows),ensure_ascii=False),flush=True)
                finally:
                    p.stdin.close();p.wait(timeout=10)
        finally:
            server.terminate()
            try:server.wait(timeout=10)
            except subprocess.TimeoutExpired:server.kill();server.wait()
if __name__=="__main__":run()

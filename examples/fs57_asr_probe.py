"""Actual same-PCM ASR CPU/RSS and prefix experiment; never executes partial text."""
import argparse,json,os,pathlib as P,socket,subprocess as S,time,threading,wave,unicodedata,statistics
from fs57_resident_session import server_owner
from vscode_session_record import metrics

def measured(args):
    p=S.Popen(args,stdout=S.PIPE,stderr=S.PIPE)
    samples=[];done=threading.Event()
    def sample():
        while not done.is_set() and p.poll() is None:
            try:samples.append(metrics({p.pid}))
            except (OSError, RuntimeError, S.CalledProcessError):pass
            done.wait(.05)
    t=time.perf_counter();th=threading.Thread(target=sample,daemon=True);th.start()
    try:out,err=p.communicate(timeout=45)
    finally:
        done.set();th.join(timeout=2)
        if p.poll() is None:p.terminate();p.wait(timeout=5)
    if p.returncode!=0:raise RuntimeError("ASR failed")
    return out.decode("utf-8"),dict(ms=(time.perf_counter()-t)*1000,sampled_cpu_s=max((x["cpu_s"] for x in samples),default=0),sampled_rss_mib=max((x["rss_mib"] for x in samples),default=0),samples=len(samples))

def norm(t):return "".join(c for c in unicodedata.normalize("NFC",t).lower() if c.isalnum())
def distance(a,b):
    row=list(range(len(b)+1))
    for i,x in enumerate(a,1):
        nxt=[i]
        for j,y in enumerate(b,1):nxt.append(min(nxt[-1]+1,row[j]+1,row[j-1]+(x!=y)))
        row=nxt
    return row[-1]
def main():
    p=argparse.ArgumentParser()
    for k in ("cli","server","curl","model","wav","output"):p.add_argument(k)
    a=p.parse_args()
    for k in ("cli","server","curl","model","wav"):setattr(a,k,str(P.Path(getattr(a,k)).resolve(strict=True)))
    root=P.Path(a.output).resolve();root.mkdir(exist_ok=False)
    reference=norm("회귀 테스트 실행해. 그리고 문서 만들어줘. 그리고 VS 코드에서 웹 페이지 구현해줘.")
    base=[]
    for i in range(3):
        out,m=measured([a.cli,"-m",a.model,"-f",a.wav,"-l","ko","-t","4","-nt","-np"])
        base.append(norm(out));print(json.dumps(dict(mode="cli",i=i,cer=distance(reference,base[-1])/len(reference),**m)),flush=True)
    with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    with (root/"server.log").open("wb") as log:
        server=S.Popen([a.server,"-m",a.model,"-l","ko","-t","4","-nt","--host","127.0.0.1","--port",str(port)],stdout=log,stderr=S.STDOUT)
    try:
        for _ in range(300):
            if server.poll() is not None:raise RuntimeError("server exit")
            if server_owner(server.pid,port):break
            time.sleep(.1)
        else:raise TimeoutError("server ownership")
        def infer(wav):
            before=metrics({server.pid});out,m=measured([a.curl,"-q","--silent","--show-error","--fail","--noproxy","*","--proto","=http","--max-time","15","--form",f"file=@{wav};type=audio/wav","--form","response_format=json","--form","language=ko",f"http://127.0.0.1:{port}/inference"]);after=metrics({server.pid})
            text=norm(json.loads(out)["text"])
            return text,dict(ms=m["ms"],server_cpu_s=after["cpu_s"]-before["cpu_s"],server_rss_mib=after["rss_mib"],curl_cpu_s=m["sampled_cpu_s"])
        for i in range(3):
            text,m=infer(a.wav);print(json.dumps(dict(mode="resident",i=i,cer=distance(reference,text)/len(reference),matches_cli=text==base[i],**m)),flush=True)
        # Prefixes are only model observations, intentionally never routed to tools.
        with wave.open(a.wav,"rb") as w:
            params=w.getparams();audio=w.readframes(w.getnframes())
        for seconds in (2,4):
            path=root/f"prefix-{seconds}.wav"
            with wave.open(str(path),"wb") as w:
                w.setparams(params);w.writeframes(audio[:seconds*params.framerate*params.sampwidth*params.nchannels])
            text,m=infer(path);print(json.dumps(dict(mode="prefix",seconds=seconds,chars=len(text),matches_final=text==base[-1],**m)),flush=True)
    finally:
        if server.poll() is None:server.terminate();server.wait(timeout=10)
if __name__=="__main__":main()

"""Actual selected-window fixture only. No user screen, pixels saved, or input injection."""
import argparse
import json
import os
import pathlib
import queue
import subprocess as sp
import threading
import time
from capture_platform import peak

def main():
    p=argparse.ArgumentParser()
    for k in ("capture","fixture","image","bridge","policy","output"):p.add_argument(k)
    p.add_argument("--engine")
    p.add_argument("--seconds",type=int,default=5)
    a=p.parse_args()
    capture,fixture,image,bridge,policy,output=map(lambda x:str(pathlib.Path(x).resolve()),(a.capture,a.fixture,a.image,a.bridge,a.policy,a.output))
    out=pathlib.Path(output);out.mkdir(exist_ok=True)
    win=os.name=="nt"
    flags=sp.CREATE_NO_WINDOW if win else 0
    for hz in (60,120):
        for enabled in (False,True):
            args=["powershell.exe","-NoProfile","-STA","-File",fixture,"-Image",image] if win else [fixture,image]
            f=sp.Popen(args,stdout=sp.PIPE,text=True,creationflags=flags);p=None
            try:
                q=queue.Queue();threading.Thread(target=lambda:q.put(f.stdout.readline()),daemon=True).start()
                wid=int(q.get(timeout=15))
                args=[capture,str(f.pid),str(wid),str(hz)]
                if enabled:args += [bridge,policy,"6"]
                if a.engine:
                    args=[str(pathlib.Path(a.engine).resolve()),"runtime","config/runtime.json","--observe",str(f.pid),"--capture",capture,str(wid),str(hz)]
                    if enabled:args += ["--capture-vision",bridge,policy,"6"]
                p=sp.Popen(args,stdin=sp.PIPE,stdout=sp.PIPE,stderr=sp.PIPE,text=True,creationflags=flags)
                rows=[];errors=[]
                def read(pipe,output):
                    for line in pipe:output.append(line.strip())
                threads=[threading.Thread(target=read,args=(p.stdout,rows),daemon=True),threading.Thread(target=read,args=(p.stderr,errors),daemon=True)]
                for th in threads:th.start()
                start=time.monotonic();rss=0
                while time.monotonic()-start<a.seconds and p.poll() is None:
                    try:rss=max(rss,peak(p) if win else int(sp.check_output(["ps","-o","rss=","-p",str(p.pid)],text=True).strip()))
                    except (OSError,RuntimeError,ValueError,sp.CalledProcessError):pass
                    time.sleep(.1)
                elapsed=time.monotonic()-start
                if p.poll() is None:
                    if a.engine:p.stdin.close();p.wait(timeout=10)
                    else:p.terminate();p.wait(timeout=5)
                for th in threads:th.join(2)
                if a.engine:
                    data=[json.loads(r) for r in rows]
                    frames=[r for r in data if r.get("event")=="capture"]
                    proposals=[r for r in data if r.get("event")=="vision" and r.get("state")=="proposal"]
                    assert all(r["execution"]=="unbound" for r in proposals)
                    scored=[(r["intent"],*r["canvas"]) for r in proposals]
                    changed=sum(r["changed"]>0 for r in frames)
                    inference=[r["elapsed_us"] for r in proposals]
                else:
                    frames=[r for r in rows if not r.startswith("V ")]
                    proposals=[r.split() for r in rows if r.startswith("V ")]
                    scored=[(int(v[3]),int(v[5]),int(v[6])) for v in proposals]
                    changed=sum(len(x.split())>(2 if x.startswith("P ") else 1) for x in frames)
                    inference=[int(v[7]) for v in proposals]
                row=dict(hz=hz,vision=enabled,frames=len(frames),changed=changed,proposals=len(proposals),
                   key6_hits=sum(i==6 and abs(x-542)<=40 and abs(y-493)<=40 for i,x,y in scored),
                   peak_sampled_rss_mib=rss/1024,elapsed_s=elapsed,
                   inference_p95_ms=sorted(inference)[int((len(inference)-1)*.95)]/1000 if inference else None,
                   error=errors[-2:])
                print(json.dumps(row),flush=True);(out/f"live-{hz}-{enabled}.json").write_text(json.dumps(row))
            finally:
                if p and p.poll() is None:p.kill();p.wait()
                f.terminate();f.wait(timeout=5)
if __name__=="__main__":main()

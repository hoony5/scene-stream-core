"""Paired ASR ingress + real three-tool session. Explicit owned model server, no background deployment."""
import argparse, json, os, pathlib as P, socket, subprocess as S, sys, time
from vscode_session_bench import Session, entry, run, ROOT
from vscode_session_record import owner_tree, metrics

def server_owner(pid, port):
    if os.name=="nt":
        import psutil
        return any(x.status=="LISTEN" and x.laddr.ip=="127.0.0.1" and x.laddr.port==port for x in psutil.Process(pid).net_connections(kind="tcp"))
    result=S.run(["lsof","-nP","-a","-p",str(pid),f"-iTCP:{port}","-sTCP:LISTEN","-t"],capture_output=True,text=True)
    return result.returncode==0 and result.stdout.strip()==str(pid)

def main():
    p=argparse.ArgumentParser()
    for k in ("engine","code","git","whisper","model","wav","output","server","curl"):p.add_argument(k)
    p.add_argument("--count",type=int,default=5)
    p.add_argument("--soak",type=int,default=120,help="seconds; 10 distinct missions")
    a=p.parse_args()
    if not 1<=a.count<=9 or not 0<=a.soak<=300:raise ValueError("bound")
    for k in ("engine","code","git","whisper","model","wav","server","curl"):setattr(a,k,str(P.Path(getattr(a,k)).resolve(strict=True)))
    root=P.Path(a.output).resolve();root.mkdir(parents=True,exist_ok=False)
    S.run([a.engine,"lexicon","seed",str(root/"lex.db")],check=True,stdout=S.DEVNULL)
    session=Session(root/"editor",a.code,[entry(i) for i in range(2*a.count+10)],idle_seconds=60)
    server=None
    try:
        print(json.dumps(dict(editor_start_ms=session.start())),flush=True)
        for i in range(a.count):run(a,root/f"cli-{i}",str(session.project),i)
        with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
        with (root/"server.log").open("wb") as log:
            start=time.perf_counter()
            server=S.Popen([a.server,"-m",a.model,"-l","ko","-t","4","-nt","--host","127.0.0.1","--port",str(port)],stdout=log,stderr=S.STDOUT)
        while time.perf_counter()-start<30:
            if server.poll() is not None:raise RuntimeError("server exited")
            if server_owner(server.pid,port):break
            time.sleep(.1)
        else:raise TimeoutError("owned listener unavailable")
        print(json.dumps(dict(server_start_ms=(time.perf_counter()-start)*1000,server_pid=server.pid,server_sample=metrics({server.pid}))),flush=True)
        a.source=["--wav",a.wav,"--resident-curl",a.curl,"--port",str(port),"--lang","ko"]
        for i in range(a.count):run(a,root/f"res-{i}",str(session.project),a.count+i)
        started=time.perf_counter()
        for i in range(10 if a.soak else 0):
            if server.poll() is not None:raise RuntimeError("server lost")
            run(a,root/f"soak-{i}",str(session.project),2*a.count+i)
            print(json.dumps(dict(soak_i=i,elapsed_s=time.perf_counter()-started,server_sample=metrics({server.pid}),editor_sample=metrics(owner_tree(session.proc.pid,session.root/"profile")))),flush=True)
            if i<9:time.sleep(max(0,started+(i+1)*a.soak/9-time.perf_counter()))
        print(json.dumps(dict(soak_elapsed_s=time.perf_counter()-started,server_pid=server.pid)),flush=True)
    finally:
        if server and server.poll() is None:server.terminate();server.wait(timeout=10)
        session.close()
    # Real editor inactivity expiry: no mutation, no external editor touched.
    idle=Session(root/"expiry",a.code,[entry(0)],idle_seconds=5)
    try:
        idle.start();idle.proc.wait(timeout=15)
        assert idle.proc.returncode==0
        assert (idle.project/entry(0)["name"]).read_bytes()==entry(0)["before"].encode()
        print('{"idle_expired_without_edit":true}',flush=True)
    finally:idle.close()
if __name__=="__main__":main()

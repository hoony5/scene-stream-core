"""Record only the isolated editor window while a real voice mission runs.
Separate from benchmark timing; no desktop fallback."""
import argparse, ctypes as C, json, os, pathlib as P, subprocess as S, sys, time, threading
from vscode_session_bench import Session, entry, run, ROOT
def owner_tree(pid,profile):
    if os.name=="nt":
        import psutil
        root=psutil.Process(pid)
        return {p.pid for p in [root,*root.children(recursive=True)]}
    rows=[];owned={pid}
    for line in S.check_output(["ps","-axo","pid=,ppid=,command="],text=True).splitlines():
        p,pp,cmd=line.split(maxsplit=2);rows.append((int(p),int(pp)))
        if cmd.startswith("/Applications/Visual Studio Code.app/Contents/") and any(flag+str(profile)+" " in cmd+" " for flag in ("--user-data-dir ","--user-data-dir=")):owned.add(int(p))
    while True:
        added=owned|{p for p,pp in rows if pp in owned}
        if added==owned:return owned
        owned=added
def win_window(owners):
    from ctypes import wintypes as W
    u=C.windll.user32; found=[]
    callback=C.WINFUNCTYPE(W.BOOL,W.HWND,W.LPARAM)
    @callback
    def visit(hwnd,_):
        pid=W.DWORD();u.GetWindowThreadProcessId(hwnd,C.byref(pid))
        if pid.value in owners and u.IsWindowVisible(hwnd):
            title=C.create_unicode_buffer(512);u.GetWindowTextW(hwnd,title,512)
            if "switch-web-qa" in title.value:found.append((pid.value,hwnd))
        return True
    u.EnumWindows(visit,0)
    if len(found)!=1:raise RuntimeError("unique owned editor window unavailable")
    return found[0]
def metrics(owners):
    if os.name=="nt":
        import psutil
        rss=cpu=live=0
        for pid in owners:
            try:
                p=psutil.Process(pid);mem=p.memory_info().rss;ct=sum(p.cpu_times()[:2])
                rss+=mem;cpu+=ct;live+=1
            except psutil.NoSuchProcess:continue
        return dict(rss_mib=rss/1048576,cpu_s=cpu,processes=live)
    rows=S.check_output(["ps","-axo","pid=,rss=,time="],text=True).splitlines()
    selected=[r.split() for r in rows if int(r.split()[0]) in owners]
    def cpu(v):
        n=v.split(":");return sum(float(x)*60**i for i,x in enumerate(reversed(n)))
    return dict(rss_mib=sum(int(x[1]) for x in selected)/1024,cpu_s=sum(cpu(x[2]) for x in selected),processes=len(selected))
def main():
    p=argparse.ArgumentParser()
    for k in ("engine","code","git","whisper","model","wav","output","recorder"):p.add_argument(k)
    a=p.parse_args()
    for k in ("engine","code","git","whisper","model","wav","recorder"):setattr(a,k,str(P.Path(getattr(a,k)).resolve(strict=True)))
    root=P.Path(a.output).resolve();root.mkdir(parents=True,exist_ok=False)
    S.run([a.engine,"lexicon","seed",str(root/"lex.db")],check=True,stdout=S.DEVNULL)
    session=Session(root/"resident",a.code,[entry(i) for i in range(3)])
    capture=None; samples=[]; monitor=None; stop=threading.Event()
    try:
        print(json.dumps(dict(start_ms=session.start())),flush=True)
        owners=owner_tree(session.proc.pid,session.root/"profile")
        print(json.dumps(dict(idle=metrics(owners))),flush=True)
        # Select exactly one task-owned window. No screen or other apps.
        if os.name=="nt":
            pid,hwnd=win_window(owners)
            args=[a.recorder,str(pid),str(hwnd),"60",str(root/"frames"),"15"]
        else:args=[a.recorder,",".join(map(str,sorted(owners))),str(root/"frames"),"15"]
        with (root/"capture.log").open("wb") as log:
            capture=S.Popen(args,stdout=log,stderr=S.STDOUT)
        def sample():
            while not stop.is_set() and capture.poll() is None:
                try:samples.append(metrics({capture.pid}))
                except (OSError, S.CalledProcessError, RuntimeError):pass
                stop.wait(.2)
        monitor=threading.Thread(target=sample,daemon=True);monitor.start()
        time.sleep(1)
        for i in range(3):run(a,root/f"record-{i}",str(session.project),i)
        if capture.wait(timeout=20)!=0:raise RuntimeError("native recording failed; see capture.log")
        print(json.dumps(dict(after=metrics(owner_tree(session.proc.pid,session.root/"profile")),frames=len(list((root/"frames").iterdir())),
              capture_samples=len(samples),capture_peak_sampled_rss_mib=max((x["rss_mib"] for x in samples),default=None),
              capture_last_sampled_cpu_s=max((x["cpu_s"] for x in samples),default=None))),flush=True)
    finally:
        stop.set()
        if monitor:monitor.join(timeout=2)
        if capture and capture.poll() is None:capture.terminate();capture.wait(timeout=5)
        session.close()
if __name__=="__main__":main()

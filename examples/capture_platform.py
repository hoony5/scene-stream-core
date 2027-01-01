"""Selected, owned test window only. Logs tile metadata and timing, not pixels."""
import contextlib, ctypes, json, os, pathlib, queue, sqlite3, subprocess as sp, sys, tempfile, threading, time
ROOT=pathlib.Path(__file__).resolve().parents[1]
WIN=os.name=="nt"
FLAGS=sp.CREATE_NO_WINDOW if WIN else 0
def start(args, **kw):
    return sp.Popen(args,cwd=ROOT,stdout=sp.PIPE,stderr=sp.PIPE,text=True,bufsize=1,creationflags=FLAGS,**kw)
def stop(p):
    if p and p.poll() is None:
        p.terminate()
        p.wait(timeout=10)
def collect(pipe,q):
    for line in pipe:q.put(line)
    q.put(None)
def start_fixture(hz, source="dxgi", source_hz=None, size=None):
    if source_hz is not None and (not WIN or source not in ("dxgi","dxgi-pause","dxgi-resize")):
        raise ValueError("independent producer rate requires the Windows DXGI fixture")
    if size is not None and (not WIN or source!="dxgi" or size not in ((1920,1080),(2560,1440),(3840,2160))):raise ValueError("invalid DXGI test size")
    if not WIN:return start(["/usr/bin/python3","native/linux/capture-fixture.py"])
    if source=="wpf":return start(["powershell.exe","-NoProfile","-STA","-File","native/windows/capture-fixture.ps1"])
    if source not in ("dxgi","dxgi-pause","dxgi-resize"):raise ValueError("Windows fixture must be dxgi, dxgi-pause, dxgi-resize or wpf")
    exe=ROOT/"target/scene-capture-fixture-win.exe"
    if not exe.is_file():raise RuntimeError("Build the DXGI test source: native\\windows\\build-capture.cmd fixture")
    extra=[str(x) for x in size] if size else [source[5:]] if source!="dxgi" else []
    return start([str(exe),str(hz if source_hz is None else source_hz)]+extra)
def fixture_reports(fixture):
    reports=[];errors=[]
    def drain():
        for line in fixture.stderr:
            if line.startswith("source "):reports.append((time.monotonic(),line.strip()))
            elif len(errors)<20:errors.append(line.strip())
    reader=threading.Thread(target=drain,daemon=True);reader.start()
    return reports,errors,reader
def peak(p):
    if WIN:
        class Counters(ctypes.Structure):
            _fields_=[("cb",ctypes.c_ulong),("faults",ctypes.c_ulong)]+[(x,ctypes.c_size_t) for x in ("peak","working","quota_peak","quota","nonpaged_peak","nonpaged","page","page_peak")]
        c=Counters();c.cb=ctypes.sizeof(c)
        fn=ctypes.windll.psapi.GetProcessMemoryInfo
        fn.argtypes=[ctypes.c_void_p,ctypes.c_void_p,ctypes.c_ulong]
        if not fn(int(p._handle),ctypes.byref(c),c.cb):raise OSError("GetProcessMemoryInfo")
        return c.peak//1024
    for line in pathlib.Path(f"/proc/{p.pid}/status").read_text().splitlines():
        if line.startswith("VmHWM:"):return int(line.split()[1])
    raise RuntimeError("VmHWM missing")
def run(exe, seconds, mode, hz, source="dxgi", source_hz=None, size=None):
    if source=="dxgi-pause" and (not WIN or seconds<20 or mode!="verify"):
        raise ValueError("pause verification requires Windows, verify mode and at least 20 seconds")
    if source=="dxgi-resize":raise ValueError("resize requires runtime resync probe")
    fixture=start_fixture(hz,source,source_hz,size)
    reports,fixture_errors,reader=fixture_reports(fixture)
    p=None
    try:
        q=queue.Queue();threading.Thread(target=collect,args=(fixture.stdout,q),daemon=True).start()
        ready=q.get(timeout=15)
        if not ready:raise RuntimeError(fixture_errors)
        pid,wid=map(int,ready.split())
        assert pid==fixture.pid
        env=dict(os.environ,SCENE_CAPTURE_METRICS="1",SCENE_CAPTURE_BASELINE=str(int(mode=="baseline")),SCENE_CAPTURE_VERIFY=str(int(mode=="verify")))
        negative=sp.run([exe,str(pid+1),str(wid),str(hz)],env=env,capture_output=True,text=True,timeout=5)
        assert negative.returncode!=0 and not negative.stdout, negative
        p=start([exe,str(pid),str(wid),str(hz)],env=env)
        frames=[];metrics=[];errors=[];timestamps=[];root=[];t=time.monotonic()
        def readframes():
            try:
                for line in p.stdout:
                    ts=time.monotonic()-t;parts=line.split();offset=2 if parts[0]=="P" else 1
                    if not frames:root.extend(parts[1].split(","))
                    frames.append((int(parts[offset-1]),len(parts)-offset));timestamps.append(ts)
            except (ValueError,IndexError) as e:errors.append(str(e))
        def readmetrics():
            for line in p.stderr:
                if line.startswith("metric "):metrics.append(tuple(map(int,line.split()[1:])))
                else:errors.append(line.strip())
        a=threading.Thread(target=readframes,daemon=True);b=threading.Thread(target=readmetrics,daemon=True);a.start();b.start()
        while time.monotonic()-t<seconds:
            if p.poll() is not None:raise RuntimeError(f"capture exited {p.returncode}: {errors}")
            time.sleep(.05)
        elapsed=time.monotonic()-t;rss=peak(p);stop(p);a.join(3);b.join(3)
        stop(fixture);reader.join(3)
        assert not errors and (not WIN or not fixture_errors) and abs(len(frames)-len(metrics))<=1, (errors,fixture_errors,len(frames),len(metrics),reports)
        n=min(len(frames),len(metrics));assert n>10 and any(x[1]>0 for x in metrics[1:n]), (n,errors,reports)
        assert all(x[0]==i+1 for i,x in enumerate(metrics[:n]))
        scope=(pid<<32)+2
        for (frame_scope,changed),m in zip(frames[:n],metrics[:n]):
            assert frame_scope==scope and changed==m[1]
        def pct(i,p):
            a=sorted(x[i] for x in metrics[:n]);return a[int((len(a)-1)*p)]
        assert root and (size is None or tuple(map(int,root[-2:]))==size),root
        # Fixed startup exclusion; include complete untrimmed and steady counts.
        # Never report requested Hz as a measurement and never fabricate idle frames.
        warmup=2.0;steady=[s for s in timestamps[:n] if warmup<=s<elapsed]
        steady_seconds=max(0.0,elapsed-warmup)
        steady_fps=len(steady)/steady_seconds if steady_seconds else 0
        gaps=[b-a for a,b in zip([warmup]+steady,steady+[elapsed])] if steady_seconds else []
        bins=[sum(k<=s<k+10 for s in steady) for k in range(2,int(elapsed)-9,10)]
        rate_met=steady_fps>=hz*.98 and max(gaps,default=0)<=.25 and all(b>=hz*10*.95 for b in bins)
        recovery=None
        if source=="dxgi-pause":
            pause=[ts-t for ts,l in reports if l.startswith("source pause ")]
            resume=[ts-t for ts,l in reports if l.startswith("source resume ")]
            assert len(pause)==len(resume)==1 and 7<=resume[0]-pause[0]<=9, reports
            a,b=pause[0],resume[0];changed=[ts for ts,m in zip(timestamps[:n],metrics[:n]) if m[1]>0]
            during=sum(a+.5<ts<b-.5 for ts in changed)
            after=[ts for ts in changed if ts>=b]
            recovery=dict(pause_seconds=round(b-a,3),paused_changed=during,resumed_changed=len(after),resume_ms=round(1000*(after[0]-b),1) if after else None)
            assert during==0 and len(after)>100 and recovery["resume_ms"]<=1000,recovery
        print(json.dumps(dict(width=int(root[-2]),height=int(root[-1]),mode=mode,hz_requested=hz,source=source if WIN else "linux",producer_hz=(source_hz if source_hz is not None else hz) if WIN and source.startswith("dxgi") else None,seconds=round(elapsed,3),samples=n,fps=round(n/elapsed,2),startup_excluded_seconds=warmup,steady_samples=len(steady),steady_fps=round(steady_fps,2),steady_max_gap_ms=round(max(gaps,default=0)*1000,1),steady_10s_samples=bins,rate_met=rate_met,recovery=recovery,source_reports=[l for _,l in reports],changed_samples=sum(x[1]>0 for x in metrics[1:n]),diff_p50_us=pct(2,.5),diff_p95_us=pct(2,.95),diff_p99_us=pct(2,.99),adapter_p95_us=pct(3,.95),adapter_p99_us=pct(3,.99),peak_rss_kib=rss,oracle_verified=mode=="verify",wrong_pid_rejected=True)),flush=True)
        if WIN and source=="dxgi" and mode=="verify" and elapsed>=12:assert rate_met,"measured steady capture rate did not meet the declared target"
    finally:stop(p);stop(fixture)
def runtime(exe, engine, hz=120, seconds=8, source_hz=None, source="dxgi", size=None):
    if not 8<=seconds<=180:raise ValueError("runtime duration must be 8..180 seconds")
    if source in ("dxgi-pause","dxgi-resize") and seconds<20:raise ValueError("recovery probe needs 20 seconds")
    fixture=start_fixture(hz,source,source_hz,size)
    reports,fixture_errors,reader=fixture_reports(fixture)
    p=None
    try:
        ready=queue.Queue();threading.Thread(target=collect,args=(fixture.stdout,ready),daemon=True).start()
        pid,wid=map(int,ready.get(timeout=15).split())
        assert pid==fixture.pid
        with tempfile.TemporaryDirectory() as t:
            db=pathlib.Path(t)/"scene.sqlite"
            p=start([engine,"runtime","config/runtime.json","--observe",str(pid),"--capture",exe,str(wid),str(hz),"--db",str(db)],stdin=sp.PIPE)
            q=queue.Queue();threading.Thread(target=collect,args=(p.stdout,q),daemon=True).start()
            events=[];timestamps=[];received={};response_times={};resync=[];sent=0
            began=time.monotonic();end=began+seconds;next_send=began
            while time.monotonic()<end:
                if time.monotonic()>=next_send:
                    sent+=1
                    p.stdin.write(json.dumps(dict(id=sent,command="scene.stats",args={}))+"\n");p.stdin.flush();next_send+=.5
                try:line=q.get(timeout=.05)
                except queue.Empty:continue
                assert line is not None,p.stderr.read()
                v=json.loads(line)
                if v.get("event")=="capture":events.append(v);timestamps.append(time.monotonic()-began)
                if v.get("event")=="capture_resync":resync.append(v)
                if "id" in v:received[v["id"]]=v;response_times[v["id"]]=time.monotonic()
            elapsed=time.monotonic()-began
            p.stdin.close();p.wait(timeout=15);err=p.stderr.read();assert p.returncode==0,err
            assert len(events)>10 and all(v["scope"]==(pid<<32)+2 for v in events)
            assert any(v["changed"]>0 for v in events[1:])
            assert len(received)==sent and all(v["state"]=="verified" for v in received.values()),received
            with contextlib.closing(sqlite3.connect(db)) as c:
                rev=c.execute("select committed from sessions order by id desc limit 1").fetchone()[0]
                scopes=c.execute("select distinct scope from nodes").fetchall()
                root=c.execute("select w,h from nodes where role=250 and present=1").fetchall()
                tiles=c.execute("select count(*) from nodes where role=251 and present=1").fetchone()[0]
            assert rev>=events[-1]["revision"] and scopes==[(f"{(pid<<32)+2:016x}",)],(rev,scopes)
            stop(fixture);reader.join(3);assert not WIN or not fixture_errors,fixture_errors
            recovery=None
            if source=="dxgi-pause":
                pause=next(ts for ts,l in reports if l.startswith("source pause "));resume=next(ts for ts,l in reports if l.startswith("source resume "))
                idle=[received[i]["capture_observation"]["state"] for i,ts in response_times.items() if pause+.6<ts<resume-.5]
                recent=[received[i]["capture_observation"]["state"] for i,ts in response_times.items() if ts>resume+.5]
                assert idle and all(s=="idle_unknown" for s in idle) and "recently_received" in recent,(idle,recent)
                recovery=dict(idle_reads=len(idle),recent_reads=recent.count("recently_received"))
            if source=="dxgi-resize":
                assert resync and all(v["scope"]==(pid<<32)+2 for v in resync) and root==[(800,600)] and tiles==130,(resync,root,tiles)
                recovery=dict(resyncs=len(resync),root=root,tiles=tiles)
            if size:assert root==[size],root
            print(json.dumps(dict(runtime="PASS",hz_requested=hz,producer_hz=(source_hz if source_hz is not None else hz) if WIN else None,seconds=round(elapsed,3),frames=len(events),fps=round(len(events)/elapsed,2),steady_fps=round(sum(2<=ts<elapsed for ts in timestamps)/(elapsed-2),2),commands=sent,db_revision=rev,scope_count=len(scopes),root=root,recovery=recovery,source_reports=[l for _,l in reports])),flush=True)
    finally:stop(p);stop(fixture)
if __name__=="__main__":
    if sys.argv[1]=="runtime":runtime(sys.argv[2],sys.argv[3],int(sys.argv[4]) if len(sys.argv)>4 else 120,int(sys.argv[5]) if len(sys.argv)>5 else 8,int(sys.argv[6]) if len(sys.argv)>6 else None,sys.argv[7] if len(sys.argv)>7 else "dxgi",tuple(map(int,sys.argv[8:10])) if len(sys.argv)>8 else None)
    else:run(sys.argv[1],int(sys.argv[2]),sys.argv[3],int(sys.argv[4]),sys.argv[5] if len(sys.argv)>5 else "dxgi",int(sys.argv[6]) if len(sys.argv)>6 else None,tuple(map(int,sys.argv[7:9])) if len(sys.argv)>7 else None)

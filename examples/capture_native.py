"""Capture only our animated fixture window. No screenshot files, only tile change metadata."""
import json, pathlib, subprocess as sp, tempfile, threading, queue, time, sqlite3, sys, re
from command_native import ROOT,close
from runtime_native import config
def run(rate,seconds,overlap=True):
    fixture=sp.Popen(['target/scene-command-fixture','--capture-fixture'],cwd=ROOT,stdout=sp.PIPE,text=True);p=None
    try:
        assert fixture.stdout.readline().strip()=='ready';wid=int(fixture.stdout.readline());pid=fixture.pid
        with tempfile.TemporaryDirectory() as t:
            path=pathlib.Path(t);cfg=config(path);db=path/'capture.sqlite'
            command=['/usr/bin/time','-l','target/release/scene-stream','runtime',str(cfg),'--ax','target/scene-action-fs13',str(pid),'--watch','--capture','target/scene-capture',str(wid),str(rate),'--db',str(db)]
            if overlap: command.append('--overlap-reads')
            p=sp.Popen(command,cwd=ROOT,stdin=sp.PIPE,stdout=sp.PIPE,stderr=sp.PIPE,text=True,bufsize=1)
            q=queue.Queue()
            def reader():
                for line in p.stdout:q.put((time.monotonic(),json.loads(line)))
                q.put(None)
            threading.Thread(target=reader,daemon=True).start()
            events=[];commands={};sent={};start=time.monotonic();end=start+seconds;next_send=start
            while time.monotonic()<end:
                now=time.monotonic()
                if now>=next_send:
                    id=len(sent)+1;sent[id]=now;p.stdin.write(json.dumps(dict(id=id,command='fixture.read',args={}))+'\n');p.stdin.flush();next_send+=.5
                try:a=q.get(timeout=.05)
                except queue.Empty:continue
                if a is None:raise RuntimeError('capture pipeline stopped: '+p.stderr.read())
                stamp,v=a
                if v.get('event')=='capture':events.append((stamp,v))
                if 'id' in v:commands[v['id']]=v
            p.stdin.close();p.wait(timeout=20);err=p.stderr.read();assert p.returncode==0,err
            while not q.empty():
                a=q.get_nowait()
                if a is None:break
                stamp,v=a
                if v.get('event')=='capture':events.append((stamp,v))
                if 'id' in v:commands[v['id']]=v
            assert len(events)>5 and any(0<x['changed']<events[0][1]['changed'] for _,x in events[1:]),events[:3]
            assert all(x['scope']==(pid<<32)+2 for _,x in events);assert all(v['state']=='verified' and v['detail']['object']['number']==0 for v in commands.values()) and len(commands)==len(sent)
            with sqlite3.connect(db) as con:
                rev=con.execute('select committed from sessions order by id desc limit 1').fetchone()[0]
                scopes=con.execute('select distinct scope from nodes order by scope').fetchall();assert len(scopes)==2,scopes
            assert rev>=events[-1][1]['revision']
            rss=int(re.search(r'(\d+)\s+maximum resident set size',err).group(1))
            print(json.dumps(dict(rate_requested=rate,seconds=seconds,complete_frames=len(events),changed_frames=sum(x['changed']>0 for _,x in events),commands=len(commands),db_revision=rev,scopes=len(scopes),rss_bytes=rss,approx_received_fps=len(events)/seconds,raw_pixels_persisted=False)),flush=True)
    finally:close(p);close(fixture)
if __name__=='__main__':run(int(sys.argv[1]),int(sys.argv[2]),len(sys.argv)<4 or sys.argv[3]!='serial')

#!/usr/bin/env python3
"""Actual Mac host, paced metadata stream + real AX read commands, no LLM. Not display refresh measurement."""
import json,math,pathlib,queue,re,statistics,subprocess as sp,sys,tempfile,threading,time,sqlite3,os
from command_native import ROOT,close,ask
from runtime_native import config

def run(binary,bridge,hz,seconds,commands_per_second=2,overlap=False):
    fixture=sp.Popen(['target/scene-command-fixture'],cwd=ROOT,stdout=sp.PIPE,text=True);p=probe=None
    try:
        assert fixture.stdout.readline().strip()=='ready';time.sleep(.3);pid=fixture.pid;base=pid<<32;scope=base;node=base+(1<<31);frames=hz*seconds;commands=seconds*commands_per_second
        with tempfile.TemporaryDirectory(prefix='scene-sustained-') as t:
            root=pathlib.Path(t);cfg=config(root);db=root/'scene.sqlite';cmd=['/usr/bin/time','-l',binary,'runtime',str(cfg),'--ax',bridge,str(pid),'--db',str(db)]
            if overlap:cmd.append('--overlap-reads')
            p=sp.Popen(cmd,cwd=ROOT,stdin=sp.PIPE,stdout=sp.PIPE,stderr=sp.PIPE,text=True,bufsize=1)
            probe=sp.Popen(['target/scene-action',str(pid)],cwd=ROOT,stdin=sp.PIPE,stdout=sp.PIPE,text=True)
            known={o['identifier']:o for o in ask(probe,{'op':'observe'})['objects'] if o['identifier']};assert known['qa.slider']['number']==0
            # Warm up and initialize a stable synthetic scope with 101 distinct metadata nodes.
            n=100;init=' '.join(f'{node+j},0,1,0,0,0,1,1' for j in range(n));p.stdin.write(json.dumps({'stream':f'{scope} {init}'})+'\n');p.stdin.flush();initial=json.loads(p.stdout.readline());assert initial['changed']==n
            p.stdin.write(json.dumps({'id':1,'command':'fixture.read','args':{}})+'\n');p.stdin.flush();assert json.loads(p.stdout.readline())['state']=='verified'
            frame_send=[];frame_recv=[];command_send={};command_recv={};fail=[];lock=threading.Lock();finished=threading.Event();period=1/hz
            def reader():
                try:
                    for line in p.stdout:
                        a=json.loads(line);now=time.perf_counter()
                        if a.get('event')=='stream':frame_recv.append((now,a['changed'],a['revision']))
                        elif 'id' in a:command_recv[a['id']]=(now,a)
                        else:fail.append(a)
                except Exception as e:fail.append(str(e))
                finally:finished.set()
            th=threading.Thread(target=reader,daemon=True);th.start();start=time.perf_counter()+.2
            def send(x):
                with lock:p.stdin.write(json.dumps(x,separators=(',',':'))+'\n');p.stdin.flush()
            def tick():
                try:
                    for f in range(1,frames+1):
                        target=start+(f-1)*period;time.sleep(max(0,target-time.perf_counter()));frame_send.append((target,time.perf_counter()));nodes=' '.join(f'{node+j},0,1,0,{f},0,1,1' for j in range(10));send({'stream':f'P {scope} {nodes}'})
                except Exception as e:fail.append(str(e))
            def command():
                try:
                    for k in range(commands):
                        target=start+k/commands_per_second+.1;time.sleep(max(0,target-time.perf_counter()));i=k+2;command_send[i]=time.perf_counter();send({'id':i,'command':'fixture.read','args':{}})
                except Exception as e:fail.append(str(e))
            a=threading.Thread(target=tick);b=threading.Thread(target=command);a.start();b.start();a.join();b.join();send({'id':commands+2,'command':'scene.node','args':{'id':node}});p.stdin.close();p.wait(timeout=30);th.join(timeout=5);err=p.stderr.read();assert p.returncode==0,err
            assert not fail,fail;assert len(frame_recv)==frames,(len(frame_recv),frames);assert all(x[1]==10 for x in frame_recv);assert all(y[2]>x[2] for x,y in zip(frame_recv,frame_recv[1:]));assert len(command_recv)==commands+1
            assert all(command_recv[i][1]['state']=='verified' and command_recv[i][1]['detail']['object']['number']==0 for i in command_send);assert command_recv[commands+2][1]['detail']['node']['bounds'][0]==frames
            final_rev=command_recv[commands+2][1]['detail']['revision'];con=sqlite3.connect(db);row=con.execute('select committed from sessions order by id desc limit 1').fetchone();assert row[0]==final_rev,(row,final_rev);con.close()
            rss=int(re.search(r'(\d+)\s+maximum resident set size',err).group(1));delays=[(r[0]-s[0])*1000 for s,r in zip(frame_send,frame_recv)];send_late=[(s-t)*1000 for t,s in frame_send];c=[(command_recv[i][0]-t)*1000 for i,t in command_send.items()];overlap=sum(1 for (t,_),d in zip(frame_send,delays) if d>period*1000 and any(t<=command_recv[i][0] and t+d/1000>=v for i,v in command_send.items()));pct=lambda a,q:sorted(a)[math.ceil(q*len(a))-1]
            return dict(binary=binary,hz=hz,seconds=seconds,frames=frames,commands=commands,pass_frames=len(frame_recv),pass_commands=commands,frame_p50_ms=statistics.median(delays),frame_p95_ms=pct(delays,.95),frame_p99_ms=pct(delays,.99),frame_deadline_miss=sum(x>period*1000 for x in delays),producer_deadline_miss=sum(x>period*1000 for x in send_late),command_p50_ms=statistics.median(c) if c else None,command_p95_ms=pct(c,.95) if c else None,miss_overlaps_command=overlap,rss_bytes=rss,revision=final_rev,sqlite_committed=row[0],node_delta_count=frames*10,model_calls=0)
    finally:close(p);close(probe);close(fixture)
if __name__=='__main__':
    binary=sys.argv[1];bridge=sys.argv[2];seconds=int(sys.argv[3]);
    for hz in ([int(sys.argv[4])] if len(sys.argv)>4 else (60,120)):print(json.dumps(run(binary,bridge,hz,seconds,int(sys.argv[5]) if len(sys.argv)>5 else 2,len(sys.argv)>6 and sys.argv[6]=="overlap")),flush=True)

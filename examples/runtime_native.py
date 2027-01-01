#!/usr/bin/env python3
"""Actual macOS native fixture, preserved baseline vs runtime. No model or unrelated app access."""
import json, math, pathlib, queue, re, statistics as stats, subprocess as sp, sys, tempfile, threading, time, sqlite3
from command_native import ROOT,OPS,close,ask
BASE=sys.argv[1] if len(sys.argv)>1 else '/tmp/scene-stream-FS10-baseline-20261221'
BIN='target/release/scene-stream'
class Client:
    def __init__(self,cmd):
        self.p=sp.Popen(['/usr/bin/time','-l']+cmd,cwd=ROOT,stdin=sp.PIPE,stdout=sp.PIPE,stderr=sp.PIPE,text=True)
        self.q=queue.Queue();self.events=[]
        def reader():
            for line in self.p.stdout:self.q.put(json.loads(line))
            self.q.put(None)
        threading.Thread(target=reader,daemon=True).start()
    def send(self,v):
        self.p.stdin.write(json.dumps(v)+'\n');self.p.stdin.flush()
    def next(self,timeout=10):
        a=self.q.get(timeout=timeout)
        if a is None:raise RuntimeError('runtime EOF')
        return a
    def ask(self,v):
        self.send(v)
        while True:
            a=self.next()
            if 'event' in a:self.events.append(a)
            else:return a
    def wait_event(self,pred,timeout=5):
        deadline=time.monotonic()+timeout
        while True:
            for e in self.events:
                if pred(e):return e
            a=self.next(max(.001,deadline-time.monotonic()));self.events.append(a)
    def finish(self):
        self.p.stdin.close();self.p.wait(timeout=15);err=self.p.stderr.read();assert self.p.returncode==0,err
        return int(re.search(r'(\d+)\s+maximum resident set size',err).group(1)),err

def config(root,pid=None):
    d=json.loads((ROOT/'config/runtime.json').read_text());d['ax_skills']=json.loads((ROOT/'config/fixture-skills.json').read_text())
    for skill,_ in OPS:
        c={'op':'ax','params':{},'skill':skill}
        if skill=='fixture.update':c['params']={'value':{'type':'int','min':0,'max':100}};c['value']={'param':'value'}
        d['commands'][skill]=c
    d['commands']['file.size']={'op':'process','params':{'file':{'type':'path','root':str(root)}},'program':'/usr/bin/stat','argv':['-f','%z',{'param':'file'}]}
    d['commands']['file.create']={'op':'process','params':{'file':{'type':'path','root':str(root),'mode':'new'}},'program':'/usr/bin/touch','argv':[{'param':'file'}]}
    d['recipes']['file.inspect']={'params':{'file':{'type':'path','root':str(root)}},'steps':[{'command':'file.size','args':{'file':{'param':'file'}}},{'command':'scene.stats','args':{}}]}
    d['recipes']['ui.create-set-delete']={'params':{'value':{'type':'int','min':0,'max':100}},'steps':[{'command':'fixture.create','args':{}},{'command':'fixture.update','args':{'value':{'param':'value'}}},{'command':'fixture.delete','args':{}}]}
    d['allow']=list(d['commands']);d['autonomous']=['scene.stats']
    if pid:d['triggers']=[{'id':'ui-change','scope':(pid<<32)+1,'min_diff':1,'command':'scene.stats','args':{},'cooldown_ms':1,'max_fires':32}]
    p=root/'registry.json';p.write_text(json.dumps(d));return p

def native(mode):
    fixture=sp.Popen(['target/scene-command-fixture'],cwd=ROOT,stdout=sp.PIPE,text=True);client=probe=None
    try:
        assert fixture.stdout.readline().strip()=='ready';time.sleep(.3)
        with tempfile.TemporaryDirectory(prefix='scene-rt-bench-') as t:
            cfg=config(pathlib.Path(t));pid=str(fixture.pid)
            cmd=[BASE,'commands','config/fixture-skills.json','target/scene-action',pid] if mode=='baseline' else [BIN,'runtime',str(cfg),'--ax','target/scene-action',pid]
            client=Client(cmd);probe=sp.Popen(['target/scene-action',pid],cwd=ROOT,stdin=sp.PIPE,stdout=sp.PIPE,text=True)
            def state():
                known={o['identifier']:o for o in ask(probe,{'op':'observe'})['objects'] if o['identifier']};return (known['qa.slider']['number'],'qa.item' in known,known['qa.indicator']['enabled'])
            assert state()==(0,False,True)
            expected=[(0,False,True),(0,True,True),(42,True,True),(42,True,False),(42,False,False),(42,False,False),(42,False,False)]
            out=[]
            for i,(skill,intent) in enumerate(OPS,1):
                v={'id':i,'skill':skill,'after':[i-1] if i>1 else []} if mode=='baseline' else {'id':i,'command':skill,'args':{}}
                if intent in ('create','update','delete','execute','control'):v['allow_write']=True
                if intent=='update':
                    if mode=='baseline':v['value']=42
                    else:v['args']['value']=42
                t0=time.perf_counter_ns();res=client.ask(v);wall=(time.perf_counter_ns()-t0)/1000;actual=state();detail=res.get('detail',{});ok=res['state']=='verified' and detail.get('skill')==skill and detail.get('intent')==intent and actual==expected[i-1] and res['model_calls']==0
                if i in (2,3,4,5):ok=ok and detail.get('scene_diff',0)>0 and detail.get('semantic_diff') is True
                out.append({'ok':ok,'elapsed_us':res.get('runtime_elapsed_us',res['elapsed_us']),'wall_us':wall,'result':res,'actual':actual})
            rss,_=client.finish();return {'mode':mode,'rss':rss,'outcomes':out}
    finally:close(client.p if client else None);close(probe);close(fixture)

def standalone():
    with tempfile.TemporaryDirectory(prefix='scene-rt-standalone-') as t:
        root=pathlib.Path(t);cfg=config(root);path='space ; sample.txt';(root/path).write_bytes(b'1234567');client=Client([BIN,'runtime',str(cfg)]);i=0
        try:
            def call(command,args,write=False,recipe=False):
                nonlocal i;i+=1;return client.ask({'id':i,'recipe' if recipe else 'command':command,'args':args,'allow_write':write})
            assert call('file.size',{'file':path})['state']=='rejected'
            assert call('file.size',{'file':path},True)['detail']['stdout'].strip()=='7'
            assert call('file.size',{'file':'../outside'},True)['state']=='rejected'
            assert call('file.size',{'file':5},True)['state']=='rejected'
            (root/'escape').symlink_to('/etc/passwd');assert call('file.size',{'file':'escape'},True)['state']=='rejected'
            a=call('file.inspect',{'file':path},True,True);assert a['state']=='verified' and a['detail']['steps'][0]['result']['detail']['stdout'].strip()=='7'
            a=call('scene.stats',{});assert a['cache_hit'] is True;assert a['detail']['revision']==0
            assert call('file.create',{'file':'new ; item.txt'},True)['state']=='verified' and (root/'new ; item.txt').is_file()
            assert call('file.create',{'file':'new ; item.txt'},True)['state']=='rejected'
            client.finish();print(json.dumps({'standalone':'PASS','checks':9,'model_calls':0}),flush=True)
        finally:close(client.p)

def integrated():
    fixture=sp.Popen(['target/scene-command-fixture'],cwd=ROOT,stdout=sp.PIPE,text=True);client=probe=None
    try:
        assert fixture.stdout.readline().strip()=='ready';time.sleep(.3)
        with tempfile.TemporaryDirectory(prefix='scene-rt-integrated-') as t:
            root=pathlib.Path(t);pid=fixture.pid;cfg=config(root,pid);db=root/'scene.sqlite';scope=(pid<<32)+1
            client=Client([BIN,'runtime',str(cfg),'--ax','target/scene-action',str(pid),'--stream','target/scene-mac-runtime','--db',str(db),'--enable-triggers']);probe=sp.Popen(['target/scene-action',str(pid)],cwd=ROOT,stdin=sp.PIPE,stdout=sp.PIPE,text=True)
            first=client.wait_event(lambda e:e.get('scope')==scope and e.get('changed',0)>0);assert first['triggers'] and first['triggers'][0]['result']['state']=='verified'
            a=client.ask({'id':1,'command':'scene.stats','args':{}});q0=a['detail']['revision'];assert q0>=first['revision']
            a=client.ask({'id':2,'recipe':'ui.create-set-delete','args':{'value':37},'allow_write':True});assert a['state']=='verified' and len(a['detail']['steps'])==3
            known={o['identifier']:o for o in ask(probe,{'op':'observe'})['objects'] if o['identifier']};assert known['qa.slider']['number']==37 and 'qa.item' not in known
            # A separately executed create must produce an independently observed native event.
            a=client.ask({'id':3,'command':'scene.stats','args':{}});cut=a['detail']['revision'];a=client.ask({'id':4,'command':'fixture.create','args':{},'allow_write':True});assert a['state']=='verified'
            e=client.wait_event(lambda e:e.get('scope')==scope and e.get('changed',0)>0 and e.get('revision',0)>cut);assert e['triggers']
            a=client.ask({'id':5,'command':'scene.diff','args':{'since':q0}});assert a['state']=='verified' and a['detail']['events'];q=a['detail']['revision']
            rss,err=client.finish();assert 'runtime_committed=' in err
            with sqlite3.connect(db) as con:
                row=con.execute('select committed from sessions order by id desc limit 1').fetchone();assert row and row[0]>=q
            print(json.dumps({'integrated':'PASS','initial_revision':q0,'native_event':e,'query_revision':q,'committed_revision':row[0],'rss_bytes':rss}),flush=True)
    finally:close(client.p if client else None);close(probe);close(fixture)

def trigger_write():
    with tempfile.TemporaryDirectory(prefix='scene-rt-trigger-') as t:
        root=pathlib.Path(t);cfg=config(root);d=json.loads(cfg.read_text());scope=19<<32
        d['autonomous']=['file.create'];d['triggers']=[{'id':'once','scope':scope,'min_diff':1,'command':'file.create','args':{'file':'created by trigger'},'cooldown_ms':1,'max_fires':1}];cfg.write_text(json.dumps(d))
        for enable in (False,True):
            c=Client([BIN,'runtime',str(cfg),'--enable-triggers']+(['--enable-trigger-writes'] if enable else []))
            try:
                c.send({'stream':f'{scope} {scope},0,1,0,0,0,1,1'});e=c.next();assert bool(e['triggers'])==enable;assert (root/'created by trigger').exists()==enable
                if enable:assert e['triggers'][0]['result']['state']=='verified'
                c.send({'stream':f'P {scope} {scope},0,1,1,0,0,1,1'});assert c.next()['triggers']==[]
                c.finish()
            finally:close(c.p)
        print(json.dumps({'trigger_write':'PASS','default_denied':True,'explicit_one_shot':True}),flush=True)

def main():
    if '--baseline-only' in sys.argv:modes=['baseline']
    else:modes=['baseline','runtime']
    runs=[]
    for repeat in range(6):
        for mode in (modes if repeat%2==0 else list(reversed(modes))):
            a=native(mode);runs.append(a);print(json.dumps(a),flush=True)
    for mode in modes:
        a=[r for r in runs if r['mode']==mode];o=[v for r in a for v in r['outcomes']];p=lambda k:sorted(v[k] for v in o);n=len(o);print(json.dumps({'summary':mode,'pass':sum(v['ok'] for v in o),'total':n,'p50_us':stats.median(p('elapsed_us')),'p95_us':p('elapsed_us')[math.ceil(.95*n)-1],'wall_p50_us':stats.median(p('wall_us')),'wall_p95_us':p('wall_us')[math.ceil(.95*n)-1],'rss_median':stats.median(r['rss'] for r in a),'rss_max':max(r['rss'] for r in a)}),flush=True)
    assert all(v['ok'] for r in runs for v in r['outcomes'])
    if len(modes)>1:standalone();trigger_write();integrated()
if __name__=='__main__':main()

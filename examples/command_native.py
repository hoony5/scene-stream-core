#!/usr/bin/env python3
"""Mac-only native fixture benchmark. Scripted loopback oracle, NOT model inference."""
import json, math, pathlib, re, statistics, subprocess as sp, threading, time
from http.server import BaseHTTPRequestHandler, HTTPServer
ROOT=pathlib.Path(__file__).resolve().parents[1]
OPS=[('fixture.read','read'),('fixture.create','create'),('fixture.update','update'),('fixture.disable','execute'),('fixture.delete','delete'),('fixture.read','read'),('control.finish','control')]
LOOKUP=dict(OPS)
class Oracle(BaseHTTPRequestHandler):
    def do_POST(self):
        assert self.path=='/v1/systemone'
        req=json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        skill=req['state'].removeprefix('qa intent '); intent=LOOKUP[skill]
        q=req['questions']['q'];opts=list(q['criteria']);question=q['instructions']
        choice=('action' if intent in ('execute','control') else 'io') if question=='io or action' else intent if question=='intent' else skill if question=='registered skill' else 'accept'
        assert choice in opts and 2<=len(opts)<=4
        probs={o:(.99 if o==choice else .01/(len(opts)-1)) for o in opts}
        data=json.dumps({'answers':{'q':{'choice':choice,'probabilities':probs}}}).encode()
        self.send_response(200);self.send_header('Content-Length',str(len(data)));self.end_headers();self.wfile.write(data)
    def log_message(self,*a): pass

def close(p):
    if p and p.poll() is None:
        p.terminate()
        try:p.wait(timeout=5)
        except sp.TimeoutExpired:p.kill();p.wait()

def ask(p,v):
    p.stdin.write(json.dumps(v)+'\n');p.stdin.flush()
    line=p.stdout.readline()
    if not line:raise RuntimeError('worker disconnected')
    return json.loads(line)

def run(mode,url):
    fixture=sp.Popen(['target/scene-command-fixture'],cwd=ROOT,stdout=sp.PIPE,text=True)
    engine=probe=None
    try:
        assert fixture.stdout.readline().strip()=='ready';time.sleep(.3)
        cmd=['/usr/bin/time','-l','target/release/scene-stream','commands','config/fixture-skills.json','target/scene-action',str(fixture.pid)]
        if mode=='oracle':cmd+=['python3','examples/systemone_worker.py',url,'SCRIPTED_ORACLE']
        engine=sp.Popen(cmd,cwd=ROOT,stdin=sp.PIPE,stdout=sp.PIPE,stderr=sp.PIPE,text=True)
        probe=sp.Popen(['target/scene-action',str(fixture.pid)],cwd=ROOT,stdin=sp.PIPE,stdout=sp.PIPE,text=True)
        def state():
            objects=ask(probe,{'op':'observe'})['objects'];known={o['identifier']:o for o in objects if o['identifier']}
            return (known['qa.slider']['number'], 'qa.item' in known, known['qa.indicator']['enabled'])
        assert state()==(0,False,True)
        expected=[(0,False,True),(0,True,True),(42,True,True),(42,True,False),(42,False,False),(42,False,False),(42,False,False)]
        outcomes=[]
        for i,(skill,intent) in enumerate(OPS,1):
            v={'id':i,'after':[i-1] if i>1 else []}
            if mode=='direct':v['skill']=skill
            else:v['text']='qa intent '+skill;v['allow_skill']=skill
            if intent in ('create','update','delete','execute'):v['allow_write']=True
            if intent=='update':v['value']=42
            res=ask(engine,v);actual=state();detail=res.get('detail',{})
            ok=res['state']=='verified' and detail.get('skill')==skill and detail.get('intent')==intent and actual==expected[i-1]
            if i in (2,3,4,5):ok=ok and detail.get('scene_diff',0)>0 and detail.get('semantic_diff') is True
            outcomes.append({'ok':ok,'actual':actual,'result':res})
        engine.stdin.close();engine.wait(timeout=10);err=engine.stderr.read();assert engine.returncode==0,err
        rss=int(re.search(r'(\d+)\s+maximum resident set size',err).group(1))
        return {'mode':mode,'rss_bytes':rss,'outcomes':outcomes}
    finally:
        close(engine);close(probe);close(fixture)

def main():
    server=HTTPServer(('127.0.0.1',0),Oracle);threading.Thread(target=server.serve_forever,daemon=True).start()
    try:
        runs=[]
        for repeat in range(3):
            for mode in (('direct','oracle') if repeat%2==0 else ('oracle','direct')):
                r=run(mode,f'http://127.0.0.1:{server.server_port}');runs.append(r);print(json.dumps(r),flush=True)
        for mode in ('direct','oracle'):
            a=[r for r in runs if r['mode']==mode];o=[v for r in a for v in r['outcomes']];times=sorted(v['result']['elapsed_us'] for v in o)
            print(json.dumps({'summary':mode,'pass':sum(v['ok'] for v in o),'total':len(o),'p50_us':statistics.median(times),'p95_us':times[math.ceil(.95*len(times))-1],'rss_median_bytes':statistics.median(r['rss_bytes'] for r in a),'rss_max_bytes':max(r['rss_bytes'] for r in a),'model_calls':sum(v['result']['model_calls'] for v in o)}),flush=True)
        assert all(v['ok'] for r in runs for v in r['outcomes'])
    finally:server.shutdown();server.server_close()
if __name__=='__main__':main()

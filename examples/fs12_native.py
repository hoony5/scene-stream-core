#!/usr/bin/env python3
"""Real selected macOS fixture: unified native ID, workflow and sandbox boundaries."""
import json,pathlib,socket,subprocess as sp,tempfile,time,sqlite3
from command_native import ROOT,close,ask
from runtime_native import Client,config,standalone,trigger_write
BIN='target/release/scene-stream';BRIDGE='target/scene-action-fs12-clean'
def unified():
    fixture=sp.Popen(['target/scene-command-fixture'],cwd=ROOT,stdout=sp.PIPE,text=True);client=probe=None
    try:
        assert fixture.stdout.readline().strip()=='ready';time.sleep(.3);pid=fixture.pid;scope=(pid<<32)+1
        with tempfile.TemporaryDirectory(prefix='scene-fs12-watch-') as t:
            root=pathlib.Path(t);cfg=config(root,pid);d=json.loads(cfg.read_text());db=root/'scene.sqlite'
            d['recipes']['conditional']={'params':{'enabled':{'type':'bool'}},'steps':[{'id':'before','command':'scene.stats','args':{}},{'id':'set','command':'fixture.update','args':{'value':{'result':'before','pointer':'/detail/revision'}},'when':{'param':'enabled'},'repeat':2},{'id':'skipped','command':'fixture.delete','args':{},'when':False},{'id':'read','command':'fixture.read','args':{}}]};cfg.write_text(json.dumps(d))
            client=Client([BIN,'runtime',str(cfg),'--ax',BRIDGE,str(pid),'--watch','--db',str(db),'--enable-triggers']);probe=sp.Popen(['target/scene-action',str(pid)],cwd=ROOT,stdin=sp.PIPE,stdout=sp.PIPE,text=True)
            first=client.wait_event(lambda e:e.get('scope')==scope and e.get('changed',0)>0);assert first['triggers'];a=client.ask({'id':1,'command':'fixture.read','args':{}});oid=a['detail']['object']['id'];assert oid>>32==pid
            q=client.ask({'id':2,'command':'scene.node','args':{'id':oid}});assert q['detail']['node']['id']==oid;stats=client.ask({'id':3,'command':'scene.stats','args':{}});assert stats['detail']['nodes']==first['changed'];cut=stats['detail']['revision']
            known={o['identifier']:o for o in ask(probe,{'op':'observe'})['objects'] if o['identifier']};b=known['qa.create'];assert ask(probe,{'op':'press','id':b['id'],'role':b['role'],'identifier':b['identifier'],'enabled':True,'before':None,'number':None})['ok']
            e=client.wait_event(lambda e:e.get('scope')==scope and e.get('revision',0)>cut and e.get('changed',0)>0);assert e['triggers'];a=client.ask({'id':4,'recipe':'conditional','args':{'enabled':True},'allow_write':True});assert a['state']=='verified',a
            steps=a['detail']['steps'];assert len(steps)==5 and steps[3]['result']['state']=='skipped';assert steps[4]['result']['detail']['object']['id']==oid;expected=steps[0]['result']['detail']['revision'];assert steps[4]['result']['detail']['object']['number']==expected
            known={o['identifier']:o for o in ask(probe,{'op':'observe'})['objects'] if o['identifier']};assert known['qa.slider']['number']==expected and 'qa.item' in known
            final=client.ask({'id':5,'command':'scene.stats','args':{}});q=final['detail']['revision'];rss,err=client.finish();assert 'runtime_committed=' in err
            with sqlite3.connect(db) as con:
                rev=con.execute('select committed from sessions order by id desc limit 1').fetchone()[0];scopes=con.execute('select distinct scope from nodes').fetchall();assert rev>=q and len(scopes)==1,scopes
            print(json.dumps(dict(unified='PASS',initial_nodes=first['changed'],stream_changed=e['changed'],command_object_id=oid,scope=scope,sqlite_scope_count=len(scopes),workflow_steps=len(steps),verified_slider=expected,committed=rev,rss=rss)),flush=True)
    finally:close(client.p if client else None);close(probe);close(fixture)
def sandbox():
    with tempfile.TemporaryDirectory(prefix='scene-fs12-root-',dir='/tmp') as t, tempfile.TemporaryDirectory(prefix='scene-fs12-out-',dir='/tmp') as u:
        root=pathlib.Path(t);outside=pathlib.Path(u);(root/'allowed').write_text('ok');(outside/'sentinel').write_text('not secret');cfg=config(root);d=json.loads(cfg.read_text());server=socket.socket();server.bind(('127.0.0.1',0));server.listen(1);server.settimeout(.2)
        spec={'path':{'type':'path','root':str(root)}}
        for id,program,args in [('outside.write','/usr/bin/touch',[str(outside/'blocked')]),('outside.read','/bin/cat',[str(outside/'sentinel')]),('network','/usr/bin/nc',['-G','1','-z','127.0.0.1',str(server.getsockname()[1])]),('child','/usr/bin/env',['/usr/bin/touch',str(root/'blocked-child')])]:d['commands'][id]={'op':'process','params':spec,'program':program,'argv':args};d['allow'].append(id)
        cfg.write_text(json.dumps(d));c=Client([BIN,'runtime',str(cfg)])
        try:
            for i,id in enumerate(['outside.write','outside.read','network','child'],1):
                a=c.ask({'id':i,'command':id,'args':{'path':'allowed'},'allow_write':True});assert a['state']!='verified',(id,a)
            assert not (outside/'blocked').exists() and not (root/'blocked-child').exists();assert (outside/'sentinel').read_text()=='not secret'
            try:conn,_=server.accept();conn.close();raise AssertionError('network allowed')
            except TimeoutError:pass
            assert c.ask({'id':5,'command':'file.size','args':{'file':'allowed'},'allow_write':True})['detail']['stdout'].strip()=='2';c.finish();print(json.dumps({'sandbox':'PASS','negative_cases':4,'positive_cases':1}),flush=True)
        finally:server.close();close(c.p)
if __name__=='__main__':standalone();trigger_write();sandbox();unified()

import json, pathlib, subprocess as sp, tempfile, queue, threading, time, sqlite3
ROOT=pathlib.Path(__file__).resolve().parents[1]
EXE=ROOT/'native/windows/bin/Release/net10.0-windows/SceneBridge.exe'
PS=r"""
Add-Type -AssemblyName PresentationFramework
$w=New-Object Windows.Window
$w.Title='Scene Stream QA Fixture';$w.Width=360;$w.Height=200;$w.ShowActivated=$false
$p=New-Object Windows.Controls.StackPanel
$s=New-Object Windows.Controls.Slider;$s.Minimum=0;$s.Maximum=100;$s.Value=0
[Windows.Automation.AutomationProperties]::SetAutomationId($s,'qa.slider')
$b=New-Object Windows.Controls.Button;$b.Content='Create'
[Windows.Automation.AutomationProperties]::SetAutomationId($b,'qa.create')
$b.Add_Click({$i=New-Object Windows.Controls.Button;$i.Content='Item';[Windows.Automation.AutomationProperties]::SetAutomationId($i,'qa.item');$p.Children.Add($i)|Out-Null})
$p.Children.Add($s)|Out-Null;$p.Children.Add($b)|Out-Null;$w.Content=$p
$w.Add_Loaded({[Console]::WriteLine('ready')})
$w.ShowDialog()|Out-Null
"""
def start(args):
    return sp.Popen(args,stdin=sp.PIPE,stdout=sp.PIPE,stderr=sp.PIPE,text=True,bufsize=1,creationflags=sp.CREATE_NO_WINDOW)
def stop(p):
    if p and p.poll() is None:p.terminate();p.wait(timeout=10)
def main():
    with tempfile.TemporaryDirectory() as t:
        f=pathlib.Path(t)/'fixture.ps1';f.write_text(PS)
        fixture=start(['powershell.exe','-NoProfile','-STA','-File',str(f)]);p=None;probe=None
        try:
            assert fixture.stdout.readline().strip()=='ready'
            p=start([str(EXE),str(fixture.pid),'--watch'])
            probe=start([str(EXE),str(fixture.pid)])
            q=queue.Queue()
            def read():
                for line in p.stdout:q.put(json.loads(line))
                q.put(None)
            threading.Thread(target=read,daemon=True).start()
            def recv(pred):
                end=time.monotonic()+10
                while time.monotonic()<end:
                    v=q.get(timeout=max(.01,end-time.monotonic()));assert v is not None,p.stderr.read()
                    if pred(v):return v
                raise AssertionError('watch timeout')
            def ask(p,v):p.stdin.write(json.dumps(v)+'\n');p.stdin.flush();return json.loads(p.stdout.readline())
            def objects(v):return {r['identifier']:r for r in v['objects'] if r['identifier']}
            first=recv(lambda v:v.get('event')=='observation');o=objects(first);s=o['qa.slider'];assert s['number']==0 and s['set_number'] and s['id']>>32==fixture.pid
            x=objects(ask(probe,{'op':'observe'}))['qa.slider'];assert ask(probe,dict(op='number',id=x['id'],role=x['role'],identifier=x['identifier'],enabled=True,before=0,number=37))['ok']
            second=recv(lambda v:v.get('event')=='observation' and objects(v).get('qa.slider',{}).get('number')==37);assert objects(second)['qa.slider']['id']==s['id'] and second['seq']>first['seq']
            b=objects(ask(probe,{'op':'observe'}))['qa.create'];assert ask(probe,dict(op='press',id=b['id'],role=b['role'],identifier=b['identifier'],enabled=True,before=None,number=None))['ok']
            third=recv(lambda v:v.get('event')=='observation' and 'qa.item' in objects(v));assert third['seq']>second['seq'];assert objects(ask(probe,{'op':'observe'}))['qa.slider']['number']==37
            stop(p);p=None
            d=json.loads((ROOT/'config/runtime.json').read_text());d['ax_skills']=json.loads((ROOT/'config/fixture-skills.json').read_text())
            for c in ('fixture.read','fixture.update'):
                v=dict(op='ax',skill=c,params={})
                if c=='fixture.update':v.update(params={'value':{'type':'int','min':0,'max':100}},value={'param':'value'})
                d['commands'][c]=v;d['allow'].append(c)
            cfg=pathlib.Path(t)/'registry.json';cfg.write_text(json.dumps(d));db=pathlib.Path(t)/'scene.sqlite'
            p=start([str(ROOT/'target/release/scene-stream.exe'),'runtime',str(cfg),'--ax',str(EXE),str(fixture.pid),'--watch','--overlap-reads','--db',str(db)])
            def call(v):
                p.stdin.write(json.dumps(v)+'\n');p.stdin.flush()
                while True:
                    line=p.stdout.readline();assert line,p.stderr.read()
                    a=json.loads(line)
                    if a.get('id')==v['id']:return a
            a=call(dict(id=1,command='fixture.read',args={}));assert a['state']=='verified' and a['detail']['object']['number']==37
            oid=a['detail']['object']['id'];a=call(dict(id=2,command='fixture.update',args={'value':42},allow_write=True));assert a['state']=='verified',a
            a=call(dict(id=3,command='fixture.read',args={}));assert a['state']=='verified' and a['detail']['object']['number']==42 and a['detail']['object']['id']==oid
            a=call(dict(id=4,command='scene.node',args={'id':oid}));assert a['detail']['node']['id']==oid
            assert objects(ask(probe,{'op':'observe'}))['qa.slider']['number']==42
            p.stdin.close();p.wait(timeout=10);assert p.returncode==0,p.stderr.read()
            con=sqlite3.connect(db)
            try:assert con.execute('select count(distinct scope) from nodes').fetchone()[0]==1
            finally:con.close()
            print(json.dumps(dict(windows='PASS',observations=3,numeric=37,stable_id=True,created=True,rust_runtime=True,verified_final=42,scope=fixture.pid)))
        finally:stop(p);stop(probe);stop(fixture)
if __name__=='__main__':main()

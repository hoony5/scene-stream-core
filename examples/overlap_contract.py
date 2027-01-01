"""Fault-injection test (scripted delayed observation, not a native-provider benchmark)."""
import json,pathlib,subprocess as sp,tempfile,sqlite3
from command_native import ROOT
from runtime_native import config
def main():
    with tempfile.TemporaryDirectory() as t:
        root=pathlib.Path(t);cfg=config(root);db=root/'test.sqlite';worker=root/'worker'
        worker.write_text("""#!/usr/bin/env python3
import json,sys,time
for line in sys.stdin:
    assert json.loads(line)['op']=='observe'
    time.sleep(.08)
    print(json.dumps({'objects':[{'id':1,'parent':None,'role':'AXSlider','identifier':'qa.slider','bounds':[0,0,1,1],'enabled':True,'press':False,'number':7,'set_number':True}]}),flush=True)
""")
        worker.chmod(0o700);scope=7<<32;node=scope+123
        values=[{'stream':f'{scope} {node},0,1,0,0,0,1,1'},{'id':1,'command':'fixture.read','args':{}},{'stream':f'P {scope} {node},0,1,0,1,0,1,1'},{'id':2,'command':'fixture.read','args':{}},{'stream':f'P {scope} {node},0,1,0,2,0,1,1'},{'id':3,'command':'scene.node','args':{'id':node}}]
        cmd=['target/release/scene-stream','runtime',str(cfg),'--ax',str(worker),'7','--db',str(db),'--overlap-reads']
        p=sp.run(cmd,cwd=ROOT,input=''.join(json.dumps(v)+'\n' for v in values),capture_output=True,text=True,timeout=10)
        assert p.returncode==0,p.stderr;rows=[json.loads(s) for s in p.stdout.splitlines()]
        assert [x.get('id',0) for x in rows]==[0,0,1,0,2,3],rows
        assert all(x['state']=='verified' and x['detail']['object']['number']==7 for x in (rows[2],rows[4]))
        assert rows[-1]['detail']['node']['bounds'][0]==2
        con=sqlite3.connect(db)
        try:assert con.execute('select committed from sessions').fetchone()[0]==rows[-1]['detail']['revision']==4
        finally:con.close()
        print(json.dumps({'overlap_contract':'PASS','command_order':[1,2,3],'stream_frames':3,'final_revision':4,'scripted_delay_ms':80}))
if __name__=='__main__':main()

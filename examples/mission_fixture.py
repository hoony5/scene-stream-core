"""Explicit local fixture: concurrent checked JSON artifacts and real status WAV. No live tool dispatch."""
import pathlib,sys,tempfile,json,threading,time
import argparse
p=argparse.ArgumentParser();p.add_argument("engine");p.add_argument("dictionary");p.add_argument("tts_binary");p.add_argument("tts_model");p.add_argument("corpus");p.add_argument("output");a=p.parse_args()
root=pathlib.Path(__file__).resolve().parents[1];sys.path.insert(0,str(root/"examples"))
from voice_stream import Router
from mission_runner import StatusTTS,execute
out=pathlib.Path(a.output).resolve();out.mkdir(parents=True,exist_ok=True);lex=pathlib.Path(a.dictionary).resolve()
router=Router(str(pathlib.Path(a.engine).resolve()),str(lex),str(out/'runner.db'),mission=True)
tts=StatusTTS(router,a.tts_binary,a.tts_model,out/'status-audio')
barrier=threading.Barrier(2);timeline=[];lock=threading.Lock()
def handler(t):
    start=time.monotonic_ns()
    if t['id'] in (1,4):barrier.wait(timeout=5)
    p=out/f"fixture-{t['id']}.json";p.write_text(json.dumps(t,ensure_ascii=False));assert json.loads(p.read_text())==t
    with lock:timeline.append({'task':t['id'],'start':start,'end':time.monotonic_ns(),'lane':t['lane']})
    return {'kind':t['artifact']['kind'],'artifact_ref':str(p),'verification_evidence':'fixture JSON readback exact'}
try:
    text=next(json.loads(l)['text'] for l in open(a.corpus) if json.loads(l)['group']=='complex-ko')
    plan=router.final(text)['mission']
    handlers={(t['area'],t['tool']['class'],t['action'],t['artifact']['kind']):handler for t in plan['tasks'] if t['lane']!='report'}
    end=execute(router,plan,handlers,tts);assert end['terminal'] and end['counts']['done']==4,end
    first=next(x for x in timeline if x['task']==1);prep=next(x for x in timeline if x['task']==4)
    assert min(first['end'],prep['end'])>max(first['start'],prep['start'])
    print(json.dumps({'state':end,'timeline':timeline,'status_wavs':tts.n},ensure_ascii=False))
finally:tts.close();router.close()

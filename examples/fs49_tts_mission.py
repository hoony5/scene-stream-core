"""macOS offline, provider-neutral TTS -> ASR -> scene mission/voice gate QA.
No mic, speaker, network, or tool dispatch. Optional labeled JSONL corpus.
"""
import argparse,json,pathlib,re,statistics,subprocess,tempfile,time,unicodedata,wave
from voice_stream import Router
from voice_bench import distance
D=("develop","execute",[],"source_changes")
Q=("operate","execute",[],"test_report")
R=("operate","report",[],"status_report")
P=("operate","prepare",[],"test_plan")
G=("general","execute",[],"document")
A=("design","execute",[],"design_document")
CORPUS=[
 ("en","implement an API in code then run regression tests while reporting progress",[D,("operate","execute",[1],"test_report"),R]),
 ("ko","코드로 서비스 구현해 동시에 테스트 준비해",[D,P]),
 ("en","create a document then update it",[G,("general","execute",[1],"document")]),
 ("ko","문서 만들어줘 그리고 그거 수정해줘",[G,("general","execute",[1],"document")]),
 ("en","create a dashboard design then implement it in code while preparing tests",[A,("develop","execute",[1],"source_changes"),P]),
 ("ko","화면 디자인 만들어줘 그리고 그거 코드로 구현해",[A,("develop","execute",[1],"source_changes")]),
 ("en","run regression tests while reporting progress",[Q,R]),
 ("ko","회귀 테스트 실행해 동시에 진행 상황 보고해",[Q,R]),
]
def norm(s):return "".join(c for c in unicodedata.normalize("NFC",s).casefold() if c.isalnum())
def measured(args):
 start=time.perf_counter_ns()
 p=subprocess.run(["/usr/bin/time","-l",*map(str,args)],capture_output=True,text=True,timeout=120,check=True)
 rss=int(re.search(r"(\d+)\s+maximum resident set size",p.stderr)[1])/1048576
 return (time.perf_counter_ns()-start)/1e6,rss
def score(v,expected):
 m=v.get("mission",{});tasks=m.get("tasks",[])
 actual=[(t["area"],t["lane"],t["depends_on"],t["artifact"]["kind"]) for t in tasks]
 return m.get("state")=="planned" and actual==expected and m.get("model_calls")==0 and m.get("execution")=="unbound" and v.get("request") is None
def rejected(r,v):
 t=time.perf_counter_ns()
 try:r.call(v);ok=False
 except RuntimeError:ok=True
 return ok,(time.perf_counter_ns()-t)/1e6
def main():
 p=argparse.ArgumentParser()
 for k in ("before","after","dictionary","crispasr","tts_model","asr_model"):p.add_argument(k)
 p.add_argument("--corpus");a=p.parse_args()
 corpus=CORPUS if not a.corpus else [(v["lang"],v["text"],[tuple(x) for x in v["tasks"]]) for v in map(json.loads,pathlib.Path(a.corpus).read_text().splitlines())]
 assert 1<=len(corpus)<=64
 totals={mode:[] for mode in ("before","after")}
 with tempfile.TemporaryDirectory(prefix="scene-fs49-digital-") as td:
  root=pathlib.Path(td)
  for i,(lang,ref,expected) in enumerate(corpus):
   assert lang in ("ko","en") and 1<=len(ref.encode())<=4096
   raw=root/"tts.wav";wav=root/"pcm.wav";out=root/"asr"
   tts_ms,tts_rss=measured([a.crispasr,"--backend","supertonic","-m",a.tts_model,"--tts",ref,"-l",lang,"--voice","F2","--tts-steps","8","--tts-output",raw])
   subprocess.run(["ffmpeg","-v","error","-y","-i",str(raw),"-ar","16000","-ac","1","-c:a","pcm_s16le",str(wav)],check=True)
   with wave.open(str(wav),"rb") as f:duration_ms=f.getnframes()/16
   asr_ms,asr_rss=measured([a.crispasr,"-m",a.asr_model,"-f",wav,"-l",lang,"-t","4","--transcript-mode","verbatim","-otxt","-of",out,"-nt"])
   transcript=out.with_suffix(".txt").read_text().strip()
   modes=[]
   for mode,exe in (("before",a.before),("after",a.after)) if i%2==0 else (("after",a.after),("before",a.before)):
    r=Router(exe,a.dictionary,str(root/f"{mode}-{i}.db"),mission=True)
    try:
     r.event(op="capture_begin",token=1);r.event(op="capture_end",token=1)
     r.event(op="audio_begin",token=1)
     during,_=rejected(r,{"mission_event":{"op":"capture_begin","token":2}})
     r.event(op="audio_end",token=1);r.event(op="capture_begin",token=2)
     stale,stale_ms=rejected(r,{"id":1,"text":transcript,"capture_token":1})
     t=time.perf_counter_ns();v=r.call({"id":2,"text":transcript,"capture_token":2});ms=(time.perf_counter_ns()-t)/1e6
     r.event(op="capture_end",token=2)
     # Independent text-only positive control, fresh context.
     r.call({"context":None});control=r.call({"id":3,"text":ref})
     rss=int(subprocess.check_output(["ps","-o","rss=","-p",str(r.proc.pid)],text=True).strip())/1024
     row={"mode":mode,"correct":score(v,expected),"text_control":score(control,expected),"during_rejected":during,"stale_rejected":stale,"stale_ms":stale_ms,"route_ms":ms,"sampled_engine_rss_mib":rss}
     totals[mode].append(row);modes.append(row)
    finally:r.close()
   print(json.dumps({"case":i,"lang":lang,"reference":ref,"transcript":transcript,"cer_edits":distance(norm(ref),norm(transcript)),"cer_chars":len(norm(ref)),"audio_ms":duration_ms,"tts_ms":tts_ms,"tts_peak_rss_mib":tts_rss,"asr_ms":asr_ms,"asr_peak_rss_mib":asr_rss,"modes":modes},ensure_ascii=False),flush=True)
 for mode,rows in totals.items():
  print(json.dumps({"mode":mode,"n":len(rows),"correct":sum(r["correct"] for r in rows),"text_control":sum(r["text_control"] for r in rows),"during_rejected":sum(r["during_rejected"] for r in rows),"stale_rejected":sum(r["stale_rejected"] for r in rows),"route_p50_ms":statistics.median(r["route_ms"] for r in rows),"sampled_engine_peak_mib":max(r["sampled_engine_rss_mib"] for r in rows)}),flush=True)
 if not all(row[key] for rows in totals.values() for row in rows for key in ("correct","text_control","during_rejected","stale_rejected")):raise SystemExit(1)
if __name__=="__main__":main()

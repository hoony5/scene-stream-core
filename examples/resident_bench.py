"""Paired Mac file benchmark: fixed PCM inputs, same Base model, prompt switching and VAD."""
import json, pathlib, statistics, subprocess, tempfile, time, wave, array, sys
from voice_bench import CASES,HOLDOUT,distance,norm,ROOT
from voice_input import Speech

def run(db):
    engine=str(ROOT/"target/release/scene-stream")
    hints={c:subprocess.check_output([engine,"lexicon","glossary",db,"ko",c],text=True).strip() for c in ("scene","youtube","unknown")}
    model=ROOT/"target/whisper-models/ggml-base.bin"
    with tempfile.TemporaryDirectory(prefix="scene-resident-") as tmp:
        fixtures=[]
        for voice in ("Yuna","Minsu"):
            for i,(ref,cmd,args) in enumerate(CASES+HOLDOUT):
                a=pathlib.Path(tmp)/f"{voice}-{i}.aiff"; w=a.with_suffix(".wav")
                subprocess.run(["say","-v",voice,"-o",str(a),ref],check=True)
                subprocess.run(["ffmpeg","-loglevel","error","-y","-i",str(a),"-ar","16000","-ac","1","-c:a","pcm_s16le",str(w)],check=True)
                with wave.open(str(w),"rb") as f: data=f.readframes(f.getnframes())
                # Explicit padded speech fixture: identical samples in each mode.
                with wave.open(str(w),"wb") as f:
                    f.setparams((1,2,16000,0,"NONE","not compressed"));f.writeframes(b"\0"*48000+data+b"\0"*64000)
                fixtures.append((ref,cmd,args,w,"scene" if cmd else "youtube" if "유튜브" in ref else "unknown"))
        for i in range(4):
            w=pathlib.Path(tmp)/f"silence-{i}.wav"
            with wave.open(str(w),"wb") as f:
                f.setparams((1,2,16000,0,"NONE","not compressed"))
                noise=array.array("h",[10 if i==2 else -10]) # DC-only fixture
                f.writeframes((b"\0\0" if i<2 else noise.tobytes())*48000)
            fixtures.append(("",None,None,w,"unknown"))
        for mode in ("resident","digital"):
            rows=[]; start=time.monotonic()
            with Speech(model,digital_vad=mode=="digital") as s:
                s.transcribe(fixtures[0][3],prompt=hints["scene"])
                pid=s.proc.pid
                for ref,cmd,args,w,ctx in fixtures:
                    started=time.monotonic();text="";error=None
                    try:text,ms,duration=s.transcribe(w,prompt=hints[ctx])
                    except ValueError as e:error=str(e)
                    ms=(time.monotonic()-started)*1000
                    route=json.loads(subprocess.check_output([engine,"semantic",db],input=text+"\n",text=True))
                    r=route.get("request"); ok=(r is None if cmd is None else r is not None and r["command"]==cmd and r["args"]==args)
                    rss=int(subprocess.check_output(["ps","-o","rss=","-p",str(pid)],text=True).strip())
                    rows.append(dict(reference=ref,text=text,correct=ok,positive=cmd is not None,ms=ms,rss=rss,context=ctx,error=error,edits=distance(norm(ref),norm(text)),chars=len(norm(ref))))
                    assert s.proc.pid==pid and s.proc.poll() is None
            ms=sorted(x["ms"] for x in rows)
            print(json.dumps(dict(mode=mode,count=len(rows),positive_correct=sum(x["correct"] and x["positive"] for x in rows),negative_correct=sum(x["correct"] and not x["positive"] for x in rows),cer=sum(x["edits"] for x in rows)/sum(x["chars"] for x in rows),p50_ms=statistics.median(ms),p95_ms=ms[(95*len(ms)+99)//100-1],peak_rss_kib=max(x["rss"] for x in rows),startup_ms=s.startup_ms,wall_ms=(time.monotonic()-start)*1000,pid=pid,silence_blank=sum(not x["text"] and not x["reference"] for x in rows),errors=sum(x["error"] is not None for x in rows),rows=rows),ensure_ascii=False),flush=True)
        # Restart versus per-request replacement: same eight PCM files & exact context order.
        selected=fixtures[:4]+fixtures[4:8]
        for mode in ("restart","switch"):
            rows=[];pids=set()
            def one(s,fixture,start):
                ref,cmd,args,w,ctx=fixture
                text,_,_=s.transcribe(w,prompt=hints[ctx] if mode=="switch" else None)
                ms=(time.monotonic()-start)*1000
                pids.add(s.proc.pid)
                rss=int(subprocess.check_output(["ps","-o","rss=","-p",str(s.proc.pid)],text=True).strip())
                rows.append(dict(text=text,ms=ms,rss=rss,context=ctx))
            if mode=="restart":
                for f in selected:
                    t=time.monotonic()
                    with Speech(model,glossary=hints[f[4]]) as s:one(s,f,t)
            else:
                with Speech(model) as s:
                    for f in selected:one(s,f,time.monotonic())
            print(json.dumps(dict(mode=mode,count=len(rows),model_processes=len(pids),p50_ms=statistics.median(x["ms"] for x in rows),peak_rss_kib=max(x["rss"] for x in rows),rows=rows),ensure_ascii=False),flush=True)
if __name__=="__main__":run(sys.argv[1])

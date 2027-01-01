"""Paired synthetic TTS comparison: same WAVs, fixed model, no agent."""
import json, pathlib, statistics, subprocess, tempfile
from voice_bench import CASES, HOLDOUT, distance, norm, ROOT
from voice_input import Speech, DEFAULT_GLOSSARY

def run(db, direct=None):
    engine = str(ROOT/"target/release/scene-stream")
    prompt = subprocess.check_output([engine,"lexicon","glossary",db,"ko","scene"],text=True).strip()
    with tempfile.TemporaryDirectory(prefix="scene-context-") as tmp:
        fixtures=[]
        for voice in ("Yuna","Minsu"):
            for i,(reference,cmd,args) in enumerate(CASES+HOLDOUT):
                a=pathlib.Path(tmp)/f"{voice}-{i}.aiff"
                w=a.with_suffix(".wav")
                subprocess.run(["say","-v",voice,"-o",str(a),reference],check=True)
                subprocess.run(["ffmpeg","-loglevel","error","-y","-i",str(a),"-ar","16000","-ac","1","-c:a","pcm_s16le",str(w)],check=True)
                fixtures.append((reference,cmd,args,w,i>=len(CASES)))
        for mode,hint,backend in [("static",DEFAULT_GLOSSARY,Speech),("context",prompt,Speech)]+([("direct",prompt,direct)] if direct else []):
            results=[]
            with backend(ROOT/"target/whisper-models/ggml-base.bin",glossary=hint) as s:
                s.transcribe(fixtures[0][3]) # warmup, not included
                for reference,cmd,args,w,held in fixtures:
                    transcript,ms,_=s.transcribe(w)
                    route = subprocess.check_output([engine,"semantic" if mode!="static" else "intent",db if mode!="static" else str(ROOT/"config/intent-ko.json")],input=transcript+"\n",text=True)
                    req=json.loads(route).get("request")
                    ok=req is not None and req["command"]==cmd and req["args"]==args if cmd else req is None
                    rss=int(subprocess.check_output(["ps","-o","rss=","-p",str(s.proc.pid)],text=True).strip())
                    results.append(dict(holdout=held,positive=cmd is not None,correct=ok,reference=reference,transcript=transcript,ms=ms,rss=rss,edits=distance(norm(reference),norm(transcript)),chars=len(norm(reference))))
            for name,rows in (("all",results),("holdout",[r for r in results if r["holdout"]])):
                ms=sorted(r["ms"] for r in rows)
                print(json.dumps(dict(mode=mode,subset=name,count=len(rows),positive_correct=sum(r["correct"] and r["positive"] for r in rows),negative_correct=sum(r["correct"] and not r["positive"] for r in rows),cer=sum(r["edits"] for r in rows)/sum(r["chars"] for r in rows),p50_ms=statistics.median(ms),p95_ms=ms[(95*len(ms)+99)//100-1],sampled_peak_rss_kib=max(r["rss"] for r in rows),prompt_bytes=len(hint.encode()),rows=rows),ensure_ascii=False),flush=True)
if __name__=="__main__":
    import sys
    run(sys.argv[1])

"""Paired synthetic WAV benchmark, no microphone, no Siri or action dispatch."""
import json, pathlib, statistics, subprocess, tempfile, sys, time, threading, unicodedata, os
from voice_input import Speech
from voice_bench import distance
ROOT = pathlib.Path(__file__).resolve().parents[1]
CASES = {
    "ko": ("Yuna", ["유튜브를 브라우저에서 열어줘", "현재 화면 상태를 알려줘", "객체 사십이 번 조회해", "회의 자료를 내일 정리해", "프로그램을 검색해", "판교에서 마케팅 회의를 준비해"]),
    "en": ("Samantha", ["Open YouTube in the browser", "Show the current screen status", "Read object forty two", "Prepare meeting materials tomorrow", "Search for the application", "Review the marketing report"]),
}
def norm(s):
    return "".join(c for c in unicodedata.normalize("NFC", s).casefold() if c.isalnum())
def summary(rows, rss, startup):
    valid=[r for r in rows if r.get("text")]
    times=[r["ms"] for r in valid]
    return dict(count=len(rows), success=len(valid), cer=sum(distance(norm(r["ref"]),norm(r.get("text",""))) for r in rows)/sum(len(norm(r["ref"])) for r in rows), first_ms=times[0] if times else None, p50_ms=statistics.median(times) if times else None, max_ms=max(times) if times else None, sampled_rss_kib=max(rss,default=0),startup_ms=startup,rows=rows)
def sample(pid, rss, stop):
    while not stop.wait(.05):
        p=subprocess.run(["ps","-o","rss=","-p",str(pid)],capture_output=True,text=True)
        if p.stdout.strip().isdigit(): rss.append(int(p.stdout.strip()))
def main():
    model=sys.argv[1]; binary=sys.argv[2]
    with tempfile.TemporaryDirectory(prefix="scene-paired-") as tmp:
        for lang,(voice, refs) in CASES.items():
            wavs=[]
            for i, ref in enumerate(refs):
                a=pathlib.Path(tmp)/f"{lang}-{i}.aiff"; w=a.with_suffix(".wav")
                subprocess.run(["say","-v",voice,"-o",str(a),ref],check=True)
                subprocess.run(["ffmpeg","-loglevel","error","-y","-i",str(a),"-ar","16000","-ac","1","-c:a","pcm_s16le",str(w)],check=True)
                wavs.append(w)
            for backend in (("whisper","apple") if os.environ.get("SCENE_REVERSE") == "1" else ("apple","whisper")):
                rows=[]; rss=[]; stop=threading.Event(); start=time.monotonic()
                if backend=="apple":
                    p=subprocess.Popen([binary,lang,*map(str,wavs)],stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
                    t=threading.Thread(target=sample,args=(p.pid,rss,stop)); t.start()
                    try: out,err=p.communicate(timeout=120)
                    except subprocess.TimeoutExpired: p.kill(); out,err=p.communicate()
                    finally: stop.set(); t.join()
                    vals=[json.loads(line) for line in out.splitlines()]; startup=None
                    for i,ref in enumerate(refs): rows.append(dict(ref=ref,**(vals[i] if i<len(vals) else {"error":err.strip() or "no output"})))
                else:
                    with Speech(model,language=lang,glossary=None) as s:
                        startup=s.startup_ms; t=threading.Thread(target=sample,args=(s.proc.pid,rss,stop)); t.start()
                        try:
                            for ref,w in zip(refs,wavs):
                                try: text,ms,_=s.transcribe(w); rows.append(dict(ref=ref,text=text,ms=ms))
                                except Exception as e: rows.append(dict(ref=ref,error=str(e)))
                        finally: stop.set(); t.join()
                print(json.dumps(dict(lang=lang,backend=backend,total_ms=(time.monotonic()-start)*1000,**summary(rows,rss,startup)),ensure_ascii=False),flush=True)
if __name__=="__main__": main()

"""Synthetic Korean speech fixture; not a microphone/human benchmark."""
import json, pathlib, statistics, subprocess, tempfile, sys, os
from voice_input import Speech
ROOT=pathlib.Path(__file__).resolve().parents[1]
CASES=[
    ("화면 상태 알려줘", "scene.stats", {}),
    ("현재 화면 상태 알려줘", "scene.stats", {}),
    ("객체 42 조회", "scene.node", {"id":42}),
    ("변경사항 17 이후 조회", "scene.diff", {"since":17}),
    ("화면 상태 알려주지 마", None, None),
    ("유튜브 켜줘", None, None),
]
HOLDOUT=[
    ("노드 83 조회", "scene.node", {"id":83}),
    ("객체 105번 조회", "scene.node", {"id":105}),
    ("리비전 12 이후 변경사항 조회", "scene.diff", {"since":12}),
    ("화면 상태 조회", "scene.stats", {}),
    ("화면 상태 알려줘 말고 유튜브 켜줘", None, None),
    ("객체 42 삭제", None, None),
]
def norm(s):
    return "".join(c for c in s if not c.isspace() and c not in ".?!,")
def distance(a,b):
    row=list(range(len(b)+1))
    for i,x in enumerate(a,1):
        new=[i]
        for j,y in enumerate(b,1):
            new.append(min(row[j]+1,new[-1]+1,row[j-1]+(x!=y)))
        row=new
    return row[-1]
def run():
    with tempfile.TemporaryDirectory(prefix="scene-ko-fixture-") as d:
        files=[]
        for voice in ("Yuna","Minsu"):
            for i,(reference,command,args) in enumerate(HOLDOUT if os.environ.get("SCENE_SPEECH_HOLDOUT")=="1" else CASES):
                stem=pathlib.Path(d)/f"{voice}-{i}"
                a,w=stem.with_suffix(".aiff"),stem.with_suffix(".wav")
                subprocess.run(["say","-v",voice,"-o",str(a),reference],check=True)
                subprocess.run(["ffmpeg","-loglevel","error","-y","-i",str(a),"-ar","16000","-ac","1","-c:a","pcm_s16le",str(w)],check=True)
                files.append((voice,reference,command,args,w))
        for model in (sys.argv[1:] or ("tiny","base")):
            with Speech(ROOT/"target/whisper-models"/f"ggml-{model}.bin",glossary=os.environ.get("SCENE_SPEECH_GLOSSARY")) as s:
                times=[]; correct=0; edits=0; chars=0; rss=[]; rows=[]
                for voice,reference,expected,args,w in files:
                    text,ms,seconds=s.transcribe(w)
                    times.append(ms);eds=distance(norm(reference),norm(text));edits+=eds;chars+=len(norm(reference))
                    r=subprocess.run([str(ROOT/"target/release/scene-stream"),"intent",str(ROOT/"config/intent-ko.json")],input=text+"\n",text=True,capture_output=True,check=True)
                    parsed=json.loads(r.stdout)
                    request=parsed.get("request")
                    ok=(request is None if expected is None else request is not None and request["command"]==expected and request["args"]==args)
                    correct+=int(ok)
                    rss.append(int(subprocess.check_output(["ps","-o","rss=","-p",str(s.proc.pid)],text=True).strip()))
                    rows.append(dict(voice=voice,reference=reference,transcript=text,ms=round(ms,2),seconds=round(seconds,3),correct=ok,route=parsed["state"]))
                ordered=sorted(times)
                print(json.dumps(dict(model=model,count=len(files),correct=correct,cer=edits/chars,first_ms=round(times[0],2),p50_ms=round(statistics.median(times),2),p95_ms=round(ordered[-1],2),startup_ms=round(s.startup_ms,2),sampled_peak_rss_kib=max(rss),rows=rows),ensure_ascii=False),flush=True)
        with Speech(ROOT/"target/whisper-models/ggml-base.bin",translate=True) as s:
            text,ms,seconds=s.transcribe(files[0][-1])
            print(json.dumps(dict(translation_sample=text,ms=round(ms,2),seconds=seconds),ensure_ascii=False),flush=True)
if __name__=="__main__":run()

"""FS-40 paired paced PCM benchmark. Synthetic speech, never a microphone measurement."""
import json,pathlib,subprocess,sys,tempfile,threading,time,unicodedata,os
from voice_stream import Router,run,wav_chunks
from voice_bench import distance
CASES={"ko":[("Yuna","화면 상태 알려줘"),("Minsu","내일 맥에서 유튜브를 열어줘"),("Yuna","내가 지금 브라우저에서 유튜브 열어줘 음악 들으려고")],"en":[("Samantha","show scene status"),("Alex","tomorrow on mac open youtube"),("Samantha","open youtube in the browser now to listen to music for me")]}
HOLDOUT={"ko":[("Minsu","객체 사십이 번 조회해"),("Yuna","지금 브라우저에서 유튜브 열어줘"),("Minsu","내가 내일 앱에서 유튜브를 열어줘 음악을 들으려고")],"en":[("Samantha","read object forty two"),("Samantha","open youtube now in the browser"),("Samantha","i tomorrow in the app open youtube to listen to music")]}
# Independently labeled expected final axes. No defaults scored unless the utterance states them.
READ=["IO","Read"];EXEC=["Action","Execute"]
SCENE={"what.concept":"scene.stats","how":READ}
NODE={"what.concept":"scene.node","what.object_id":42,"how":READ}
YOUTUBE={"what.concept":"app.youtube","how":EXEC}
MAC={**YOUTUBE,"when.mode":"tomorrow","where.device":"macos"}
BROWSER={**YOUTUBE,"when.mode":"immediate","where.channel":"browser"}
MUSIC={**BROWSER,"why":"music","who.asserted_actor":"requester"}
APP={**YOUTUBE,"when.mode":"tomorrow","where.channel":"app","why":"music","who.asserted_actor":"requester"}
EXPECTED={}
for corpus,labels in [(CASES,[SCENE,MAC,MUSIC]),(HOLDOUT,[NODE,BROWSER,APP])]:
    for cases in corpus.values():
        for (_,ref),label in zip(cases,labels):EXPECTED[ref]=label

def score_axes(row):
    expected=EXPECTED[row["reference"]]; axes=row.get("judgment",{}).get("axes",{}); correct=0
    for key,value in expected.items():
        actual=axes
        for part in key.split("."):
            actual=actual.get(part) if isinstance(actual,dict) else None
        correct+=actual==value
    return {"axis_correct":correct,"axis_total":len(expected),"axes_exact":correct==len(expected)}

def norm(s):return "".join(c for c in unicodedata.normalize("NFC",s).casefold() if c.isalnum())
def monitor(pid,stop,rss,shared):
    while not stop.is_set():
        p=subprocess.run(["ps","-axo","pid=,rss=,comm="],capture_output=True,text=True)
        speech=0
        for line in p.stdout.splitlines():
            parts=line.split(maxsplit=2)
            if len(parts)!=3:continue
            ident,mem,name=parts
            if ident==str(pid):rss.append(int(mem))
            if name.endswith(("/localspeechrecognition","/com.apple.siri.embeddedspeech","/corespeechd")):speech+=int(mem)
        shared.append(speech);stop.wait(.1)
def main():
    engine,lexicon,apple,model=sys.argv[1:5]
    with tempfile.TemporaryDirectory(prefix="scene-fs40-") as td:
        d=pathlib.Path(td)
        for lang,cases in (HOLDOUT if os.environ.get("SCENE_HOLDOUT")=="1" else CASES).items():
            for i,(voice,ref) in enumerate(cases):
                a=d/f"{lang}-{i}.aiff";w=a.with_suffix(".wav")
                subprocess.run(["say","-v",voice,"-o",str(a),ref],check=True)
                subprocess.run(["ffmpeg","-loglevel","error","-y","-i",str(a),"-ar","16000","-ac","1","-c:a","pcm_s16le",str(w)],check=True)
                # Alternate backend order. Exact same bytes and 20ms pacing per pair.
                for backend in (("apple","whisper") if i%2==0 else ("whisper","apple")):
                    router=Router(engine,lexicon,str(d/f"{lang}-{i}-{backend}.db")); stop=threading.Event();rss=[];shared=[];threads=[];events=[]
                    def sample(pid):
                        t=threading.Thread(target=monitor,args=(pid,stop,rss,shared));threads.append(t);t.start()
                    try:
                        row=run(wav_chunks(w),lang,backend,apple,model,router,events.append,pace=True,sample=sample)
                        row.update(lang=lang,reference=ref,cer=distance(norm(ref),norm(row["text"]))/len(norm(ref)),edits=distance(norm(ref),norm(row["text"])),chars=len(norm(ref)),preview_model_calls=sum(e["judgment"]["model_calls"] for e in events),final_model_calls=row["judgment"].get("model_calls",0),pre_endpoint_partial=row["first_partial_ms"] is not None and row["first_partial_ms"]<row["audio_ms"],pre_endpoint_axis=row["first_axis_ms"] is not None and row["first_axis_ms"]<row["audio_ms"])
                    except Exception as e:row=dict(lang=lang,backend=backend,reference=ref,error=str(e))
                    finally:stop.set();[t.join() for t in threads];router.close()
                    row.update(score_axes(row));row.update(sampled_client_peak_kib=max(rss,default=0),sampled_related_services_peak_kib=max(shared,default=0));print(json.dumps(row,ensure_ascii=False),flush=True)
if __name__=="__main__":main()

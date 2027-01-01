"""FS-40: explicit bounded PCM stream -> independent local axis preview -> final plan.
No recording, Siri, network ASR or command execution. WAV replay uses the same PCM path.
"""
import argparse
import os
import json
import pathlib
import re
import subprocess
import threading
import time
import wave
import sys
from voice_input import Speech
from job_space import Job

FRAME = 640  # 20 ms, 16k mono PCM16
MAX_BYTES = 320000
STEP = 12800  # 400 ms, cumulative coalesced Whisper preview

def speech_text(text):
    # ASR word-final comma followed by whitespace/end is a punctuation token, not a word.
    # Preserve numeric punctuation, punctuation inside tokens, all explicit connectors and negation.
    return re.sub(r"(?<=[^\W\d_])[,，](?=\s|$)", "", text)

class Router:
    def __init__(self, engine, lexicon, profile, advisor=None, channels=None, mission=False, mission_model=None, queue_db=None, generation=False, ontology=None, feature_review=False, generation_slot_worker=None):
        args=[engine,"contextual",lexicon,profile]
        if advisor: args.extend(["--decision-model",advisor])
        if channels: args.extend(["--channels",channels])
        if mission: args.extend(["--mission","on","--constraints","on"])
        if mission_model: args.extend(["--mission-model",mission_model])
        if generation:
            if not mission:raise ValueError("generation requires mission")
            args.extend(["--generation","on"])
        if generation_slot_worker is not None:
            if not generation:raise ValueError("generation slot worker requires generation")
            args.extend(["--generation-slot-worker",json.dumps(generation_slot_worker)])
        if queue_db:
            if not mission:raise ValueError("queue database requires mission")
            args.extend(["--queue-db",str(queue_db)])
        self.ontology=ontology
        self.feature_review=feature_review
        if feature_review and (ontology is None or not generation or not mission):raise ValueError("feature review requires native generation")
        if ontology is not None and not mission:raise ValueError("ontology requires mission")
        self.mission=mission; self.speculate=bool(mission_model and os.environ.get("SCENE_QWEN4_SPECULATE")=="1"); self.lock=threading.Lock()
        self.proc=subprocess.Popen(args,stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True,encoding="utf-8",bufsize=1,env={**os.environ,"PYTHONUTF8":"1"}, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        self.id=1; self.rev=0
        if queue_db:
            try:self.id=self.event(op="input_status")["last_mission"]+1
            except BaseException:
                self.close();raise
    def call(self, req):
        with self.lock:
            self.proc.stdin.write(json.dumps(req,ensure_ascii=False)+"\n"); self.proc.stdin.flush()
            limit=131072 if req.get("mission_event",{}).get("op","").startswith("input_") else 65536
            line=self.proc.stdout.readline(limit+1)
        if not line or len(line)>limit: raise RuntimeError("semantic response missing/oversized")
        result=json.loads(line)
        if result.get("state")=="rejected": raise RuntimeError(str(result.get("reason", "semantic rejection")))
        return result
    def event(self, **event):
        return self.call({"mission_event":event})
    def preview(self,text,capture_token=None):
        self.rev+=1
        req={"preview":{"id":self.id,"revision":self.rev,"text":speech_text(text)}}
        if capture_token is not None:req["capture_token"]=capture_token
        result=self.call(req)
        if result.get("model_calls")!=0 or result.get("request") is not None: raise RuntimeError("preview authority violation")
        return result
    def reset(self):
        self.call({"cancel_preview":True}); self.id+=1; self.rev=0
    def final(self,text,capture_token=None):
        req={"id":self.id,"text":speech_text(text)}
        if capture_token is not None:req["capture_token"]=capture_token
        return self.call(req)
    def queue_input(self,text):
        return self.event(op="input_enqueue",text=text)
    def queue_next(self):
        self.id+=1; self.rev=0
        result=self.event(op="input_next",id=self.id)
        if self.ontology is not None:
            try:
                item=result["dequeued"];mission=result["mission"]
                tasks=mission.get("tasks",[])
                # Deterministic generation goes to the feature-spec gate.
                # Explicit personal communication maps retain their review.
                if self.feature_review and getattr(self.ontology,"work_pin",False) is None and mission.get("state")=="planned" and len(tasks)==1 and tasks[0].get("generation",{}).get("op") in ("create","add","remove"):
                    result["feature_review_pending"]=True
                    return result
                mission_id=mission.get("id")
                if type(mission_id) is int and mission_id>0:
                    source_ref=f"SCENE-INPUT-{item['id']}-MISSION-{mission_id}"
                elif mission.get("state")=="clarify":
                    source_ref=f"SCENE-INPUT-{item['id']}-CLARIFY-{self.id}"
                else:raise ValueError("missing finalized mission identity")
                result["ontology_review"]=self.ontology.review(item["text"],source_ref)
            except (OSError,ValueError,RuntimeError,KeyError,TypeError):
                result["ontology_review"]={"schema":"scene-stream.ontology-review.v1","status":"UNAVAILABLE","execution_authorized":False}
        return result
    def close(self):
        self.proc.stdin.close()
        try:self.proc.wait(timeout=5)
        except subprocess.TimeoutExpired:self.proc.kill();self.proc.wait()
        self.proc.stdout.close()

class Apple:
    def __init__(self,binary,lang,preview):
        self.proc=subprocess.Popen([binary,lang,"--stream"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,bufsize=0)
        self.preview=preview; self.final=None; self.error=None
        self.ready=threading.Event()
        self.reader=threading.Thread(target=self.read,daemon=True);self.reader.start()
        if not self.ready.wait(10) or self.error:
            self.abort(); raise RuntimeError("Apple Speech not ready")
    @property
    def pid(self): return self.proc.pid
    def read(self):
        try:
            while line:=self.proc.stdout.readline(32769):
                if len(line)>32768:raise ValueError("response bound")
                row=json.loads(line); kind=row["kind"]
                if kind=="ready" and not self.ready.is_set(): self.ready.set();continue
                if not self.ready.is_set() or self.final is not None: raise ValueError("invalid event order")
                text=row["text"]
                if not isinstance(text,str) or len(text.encode())>4096 or any(ord(c)<32 for c in text):raise ValueError("invalid transcript")
                if kind=="partial": self.preview(text)
                elif kind=="final" and text.strip():self.final=row
                else:raise ValueError("invalid event")
            if self.final is None:raise RuntimeError("no Apple final")
        except Exception as exc:self.error=exc
        finally:self.ready.set()
    def feed(self,chunk):
        if self.error:raise RuntimeError("Apple reader failed") from self.error
        if self.proc.stdin.write(chunk)!=len(chunk):raise RuntimeError("short PCM write")
    def finish(self,n):
        self.proc.stdin.close();self.reader.join(15)
        if self.reader.is_alive():raise TimeoutError("Apple result timeout")
        if self.proc.wait(timeout=5)!=0 or self.error or not self.final or self.final.get("samples")!=n//2:raise RuntimeError("Apple stream failed")
        self.proc.stdout.close();return self.final["text"]
    def abort(self):
        if self.proc.poll() is None:self.proc.kill()
        self.proc.wait();self.reader.join(5)
        self.proc.stdin.close();self.proc.stdout.close()
        if self.reader.is_alive():raise TimeoutError("Apple reader did not stop")

class Whisper:
    def __init__(self,model,lang,preview,repeat=False,job_parent=None):
        self.job_parent=job_parent
        self.speech=Speech(model,language=lang,glossary=None,job_parent=job_parent).__enter__()
        self.preview=preview; self.repeat=repeat; self.data=bytearray(); self.cv=threading.Condition(); self.end=False;self.cancelled=False
        self.error=None;self.final=None
        self.thread=threading.Thread(target=self.worker,daemon=True);self.thread.start()
    @property
    def pid(self):return self.speech.proc.pid
    def feed(self,chunk):
        with self.cv:
            if self.error:raise RuntimeError("Whisper worker failed") from self.error
            self.data.extend(chunk);self.cv.notify()
    def worker(self):
        last=0; old=None
        try:
            with Job("pcm",parent_id=self.job_parent) as job:
                path=job.path/"pcm.wav"
                while True:
                    with self.cv:
                        self.cv.wait_for(lambda:self.cancelled or self.end or len(self.data)-last>=STEP)
                        if self.cancelled:return
                        final=self.end; pcm=bytes(self.data);last=len(pcm)
                    with wave.open(str(path),"wb") as w:w.setparams((1,2,16000,0,"NONE",""));w.writeframes(pcm)
                    try:text,_,_=self.speech.transcribe(path)
                    except (ValueError,RuntimeError):
                        if final:raise
                        continue
                    if final:self.final=text;return
                    with self.cv:
                        superseded=self.end or self.cancelled
                    if not superseded and (text!=old or self.repeat):self.preview(text);old=text
        except Exception as exc:self.error=exc
    def finish(self,n):
        with self.cv:self.end=True;self.cv.notify()
        self.thread.join(35)
        if self.thread.is_alive() or self.error or not self.final or len(self.data)!=n:raise RuntimeError("Whisper stream failed")
        self.speech.__exit__();self.data.clear();return self.final
    def abort(self):
        with self.cv:self.cancelled=True;self.cv.notify()
        self.speech.__exit__();self.thread.join(5)
        if self.thread.is_alive():raise RuntimeError("Whisper worker did not stop")
        self.data.clear()

def run(chunks,lang,backend,binary,model,router,emit,pace=False,sample=None,*,playback=None):
    with Job("task") as job:
        result=_run(chunks,lang,backend,binary,model,router,emit,pace,sample,job.id,playback)
        result["job_id"]=job.id
        return result

def _run(chunks,lang,backend,binary,model,router,emit,pace,sample,job_id,playback=None):
    """Only EOF finalizes. The complete bounded PCM is retained for explicit fallback."""
    retained=bytearray(); nbytes=0; active=None; first=None; first_axis=None; last=None; repeated=False; updates=0; start=0; endpoint=0
    def preview(text):
        nonlocal first,first_axis,last,repeated,updates
        if not start:raise RuntimeError("partial before audio")
        elapsed=(time.monotonic()-start)*1000
        if text.strip() and first is None:first=elapsed
        if text==last:
            if not getattr(router,"speculate",False) or repeated:return
            repeated=True
        else:
            repeated=False
        last=text;updates+=1
        result=router.preview(text,capture_token=capture_token) if capture_token is not None else router.preview(text)
        if first_axis is None and any(v is not None for v in result.get("observed_delta",{}).values()):first_axis=(time.monotonic()-start)*1000
        emit({"kind":"partial","text":text,"ms":elapsed,"judgment":result})
    def create(kind):
        return Apple(binary,lang,preview) if kind=="apple" else Whisper(model,lang,preview,repeat=getattr(router,"speculate",False),job_parent=job_id)
    kind="apple" if backend in ("auto","apple") else "whisper"
    t=time.monotonic()
    capture_token=time.monotonic_ns() if router.mission else None
    capture_context=None
    if playback is not None:
        from owned_playback import OwnedPlayback
        if not isinstance(playback,OwnedPlayback) or capture_token is None:
            raise ValueError("explicit mission playback owner required")
    if capture_token is not None:
        gate=playback.begin_capture(router,capture_token) if playback is not None else router.event(op="capture_begin",token=capture_token)
        if isinstance(gate,dict):capture_context=gate.get("constraints")
    try:
        try:active=create(kind)
        except Exception:
            if backend!="auto":raise
            kind="whisper";active=create(kind)
        startup=(time.monotonic()-t)*1000
        if sample:sample(active.pid)
        start=time.monotonic()
        for chunk in chunks:
            if not chunk or len(chunk)>FRAME or len(chunk)%2 or nbytes+len(chunk)>MAX_BYTES:raise ValueError("invalid or oversized PCM")
            nbytes+=len(chunk)
            if backend=="auto" and kind=="apple":retained.extend(chunk)
            if pace:time.sleep(max(0,start+nbytes/32000-time.monotonic()))
            if active:
                try:active.feed(chunk)
                except Exception:
                    if backend!="auto" or kind!="apple":raise
                    active.abort();active=None
        if not nbytes:raise ValueError("empty utterance")
        endpoint=time.monotonic()
        try:
            if active is None:raise RuntimeError("Apple failed")
            text=active.finish(nbytes);active=None
        except Exception:
            if backend!="auto" or kind!="apple":raise
            if active:active.abort();active=None
            router.reset();emit({"kind":"reset","reason":"apple_failed"});kind="whisper"
            active=create(kind)
            for pos in range(0,len(retained),FRAME):active.feed(retained[pos:pos+FRAME])
            text=active.finish(nbytes);active=None
        final_ms=(time.monotonic()-endpoint)*1000
        result=router.final(text,capture_token=capture_token) if capture_token is not None else router.final(text)
        decision="plan" if result.get("mission",{}).get("state")=="planned" else {"resolved":"ready","sequence":"ready","unbound":"plan"}.get(result.get("state"),"clarify")
        return {"kind":"final","capture_context":capture_context,"backend":kind,"text":text,"judgment":result,"decision":decision,"first_partial_ms":first,"first_axis_ms":first_axis,"endpoint_final_ms":final_ms,"total_ms":(time.monotonic()-start)*1000,"startup_ms":startup,"audio_ms":nbytes/32,"updates":updates}
    except BaseException:
        if active:active.abort()
        router.reset()
        raise
    finally:
        if capture_token is not None:router.event(op="capture_end",token=capture_token)

def wav_chunks(path):
    with wave.open(str(path),"rb") as w:
        if (w.getnchannels(),w.getsampwidth(),w.getframerate(),w.getcomptype())!=(1,2,16000,"NONE") or not 0<w.getnframes()<=MAX_BYTES//2:raise ValueError("expected 0..10s mono PCM16 16kHz WAV")
        remaining=w.getnframes()*2
        while chunk:=w.readframes(FRAME//2):
            remaining-=len(chunk);yield chunk
        if remaining!=0:raise ValueError("truncated WAV")

def main():
    p=argparse.ArgumentParser();p.add_argument("--backend",choices=("auto","apple","whisper"),default="whisper");p.add_argument("--apple");p.add_argument("--model");p.add_argument("--engine",required=True);p.add_argument("--lexicon",required=True);p.add_argument("--profile",required=True);p.add_argument("--lang",choices=("ko","en"),default="ko");p.add_argument("--decision-model");p.add_argument("--channels");p.add_argument("--mission",action="store_true");p.add_argument("--mission-model");p.add_argument("--wav");a=p.parse_args()
    if a.backend in ("apple","auto") and not a.apple:p.error("Apple binary required for apple/auto")
    if a.backend in ("whisper","auto") and not a.model:p.error("Whisper model required for whisper/auto")
    r=Router(a.engine,a.lexicon,a.profile,a.decision_model,a.channels,a.mission,a.mission_model)
    def emit(row):print(json.dumps(row,ensure_ascii=False),flush=True)
    try:emit(run(wav_chunks(a.wav) if a.wav else iter(lambda:sys.stdin.buffer.read(FRAME),b""),a.lang,a.backend,a.apple,a.model,r,emit,pace=bool(a.wav)))
    finally:r.close()
if __name__=="__main__":main()

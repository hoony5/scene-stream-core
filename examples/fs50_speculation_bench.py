"""Paired resident mission clients, actual local TTS/ASR; HTTP latency fixture
unless an explicit existing Qwen endpoint is supplied. No physical microphone.
"""
import argparse
import json
import os
import pathlib
import statistics
import subprocess
import tempfile
import threading
import time
from http.server import HTTPServer, BaseHTTPRequestHandler
from fs49_tts_mission import measured, norm
from voice_bench import distance
from voice_stream import Router

CASES = [
    ("en", "create a dashboard then update it while preparing tests and reporting progress", False),
    ("ko", "대시보드 만들어줘 그리고 그거 수정해줘 동시에 테스트 준비해", False),
    ("en", "create a dashboard design then implement it in code while preparing tests and reporting progress", True),
    ("ko", "코드로 웹 페이지 구현해 그리고 그거 수정해줘 동시에 테스트 준비해 그리고 진행 상황 보고해", True),
]
class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *args): pass
    def do_POST(self):
        p = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.calls += 1
        time.sleep(.7)
        self.send_response(200)
        self.end_headers()
        self.wfile.write(json.dumps({"model":"Qwen4-fixture","choices":[{"message":{"content":'{"index":-1}'}}]}).encode())

def reject(router, request):
    try: router.call(request)
    except RuntimeError: return True
    return False

def replay(exe, dictionary, profile, rows, worker, enabled, lead):
    os.environ["SCENE_QWEN4_SPECULATE"] = "1" if enabled else "0"
    r = Router(exe, dictionary, str(profile), mission=True, mission_model=worker)
    results=[]
    try:
        for i,(lang, text, deterministic) in enumerate(rows):
            token=time.monotonic_ns()
            r.event(op="capture_begin",token=token)
            previews=[r.preview(text,token),r.preview(text,token)]
            assert all(p.get("request") is None and p["model_calls"]==0 for p in previews)
            assert reject(r,{"mission_event":{"op":"start","id":r.id}})
            assert all("advice" not in p["mission"] for p in previews)
            time.sleep(lead)
            t=time.perf_counter()
            v=r.final(text,token)
            elapsed=(time.perf_counter()-t)*1000
            r.event(op="capture_end",token=token)
            m=v["mission"]
            count=sum(p["mission"].get("speculative_model_calls",0) for p in previews)
            if deterministic:
                good=m["state"]=="planned" and m["model_calls"]==0 and count==0 and len(m["tasks"])==4 and m["execution"]=="unbound"
                assert [x["lane"] for x in m["tasks"]]==["execute","execute","prepare","report"]
                assert m["tasks"][1]["depends_on"]==[1]
            else:
                good=m["state"]=="clarify" and m.get("advice",{}).get("state")=="abstained" and not v.get("request") and (count+m["model_calls"]==1)
            assert good,(lang,text,m)
            rss=int(subprocess.check_output(["ps","-o","rss=","-p",str(r.proc.pid)],text=True).strip())/1024
            row={"lang":lang,"deterministic":deterministic,"correct":good,"final_ms":elapsed,"engine_rss_mib":rss,"preview_calls":count,"final_calls":m["model_calls"],"reused":m.get("speculative_reused",False),"pid":r.proc.pid}
            print(json.dumps(row),flush=True);results.append(row)
            r.reset()
    finally:r.close()
    return results

def verify_safety(exe, dictionary, profile, worker):
    os.environ["SCENE_QWEN4_SPECULATE"]="1"
    r=Router(exe,dictionary,str(profile),mission=True,mission_model=worker)
    try:
        # A previous pending plan cannot be started during a new capture.
        previous=r.final("create a document")["mission"]
        r.reset()
        token=time.monotonic_ns()
        r.event(op="capture_begin",token=token)
        assert reject(r,{"mission_event":{"op":"start","id":previous["id"]}})
        text="create a dashboard"
        r.preview(text,token)
        assert r.preview(text,token)["mission"]["speculative_model_calls"]==1
        # Changed determinate final is local even with in-flight advice.
        start=time.perf_counter()
        result=r.final("create a dashboard design",token)
        elapsed=(time.perf_counter()-start)*1000
        assert result["mission"]["state"]=="planned" and result["mission"]["model_calls"]==0
        r.event(op="capture_end",token=token)
        r.reset()
        # The old response cannot be reused after final/context/capture change.
        result=r.final("create a dashboard")["mission"]
        assert result["model_calls"]==1 and result["speculative_reused"] is False
        assert result["advice"]["state"]=="abstained"
        r.reset()
        # A longer utterance may append unrelated clauses, but the provider
        # receives only the same unresolved first clause; local final revalidates.
        r.preview("create a dashboard")
        assert r.preview("create a dashboard")["mission"]["speculative_model_calls"]==1
        r.preview("create a dashboard then update it")
        appended=r.final("create a dashboard then update it while preparing tests")["mission"]
        assert appended["speculative_reused"] is True and appended["model_calls"]==0
        assert appended["advice"]["state"]=="abstained"
        print(json.dumps({"safety":"changed determinate final, stale generation, previous start blocked, appended clause reuse","deterministic_final_ms":elapsed}),flush=True)
    finally:r.close()

def main():
    p=argparse.ArgumentParser()
    for k in ("before","after","dictionary","crispasr","tts_model","asr_model","output"):p.add_argument(k)
    p.add_argument("--lead",type=float,default=.9)
    a=p.parse_args()
    out=pathlib.Path(a.output);out.mkdir(exist_ok=True)
    server=HTTPServer(("127.0.0.1",0),Fixture);server.calls=0
    threading.Thread(target=server.serve_forever,daemon=True).start()
    os.environ.update(SCENE_CHOICE_ENDPOINT=f"http://127.0.0.1:{server.server_port}",SCENE_QWEN4_MODEL="Qwen4-fixture",SCENE_QWEN4_MAX_TOKENS="2048")
    try:
        rows=[]
        with tempfile.TemporaryDirectory() as td:
            root=pathlib.Path(td)
            for i,(lang,ref,det) in enumerate(CASES):
                raw=root/"raw.wav";wav=root/"pcm.wav";txt=root/"asr"
                measured([a.crispasr,"--backend","supertonic","-m",a.tts_model,"--tts",ref,"-l",lang,"--voice","F2","--tts-steps","8","--tts-output",raw])
                subprocess.run(["ffmpeg","-v","error","-y","-i",str(raw),"-ar","16000","-ac","1","-c:a","pcm_s16le",str(wav)],check=True)
                measured([a.crispasr,"-m",a.asr_model,"-f",wav,"-l",lang,"-t","4","--transcript-mode","verbatim","-otxt","-of",txt,"-nt"])
                text=txt.with_suffix(".txt").read_text().strip()
                rows.append((lang,text,det))
                (out/f"case-{i}.txt").write_text(text)
                print(json.dumps({"case":i,"reference":ref,"transcript":text,"edits":distance(norm(ref),norm(text)),"chars":len(norm(ref))},ensure_ascii=False),flush=True)
            (out/"rows.json").write_text(json.dumps(rows,ensure_ascii=False))
            worker=str(pathlib.Path(__file__).with_name("local_choice_worker.py").resolve())
            for mode,exe,enabled in (("before",a.before,False),("after",a.after,True)):
                print(json.dumps({"mode":mode}),flush=True)
                results=replay(exe,a.dictionary,root/f"{mode}.db",rows,worker,enabled,a.lead)
                print(json.dumps({"mode":mode,"n":len(results),"ambiguous_p50_ms":statistics.median(r["final_ms"] for r in results if not r["deterministic"]),"deterministic_p50_ms":statistics.median(r["final_ms"] for r in results if r["deterministic"]),"peak_sampled_engine_rss_mib":max(r["engine_rss_mib"] for r in results),"model_calls":sum(r["preview_calls"]+r["final_calls"] for r in results)}),flush=True)
            verify_safety(a.after,a.dictionary,root/"safety.db",worker)
        assert server.calls==7
    finally:server.shutdown();server.server_close()
if __name__=="__main__":main()

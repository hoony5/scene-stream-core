"""Delayed callback replay from the same actual neural TTS/Q5 transcripts.
FS44 voice adapter supplied untagged finals; FS45 tags the originating capture.
No microphone or acoustic echo claim.
"""
import argparse,json,re,subprocess,statistics,tempfile,time
p=argparse.ArgumentParser()
for key in ("before","after","dictionary","corpus"):p.add_argument(key)
a=p.parse_args();rows=[json.loads(l) for l in open(a.corpus)]
with tempfile.TemporaryDirectory() as d:
    for mode,exe in (("before",a.before),("after",a.after)):
        times=[];rejected=0;valid=0;rss=[]
        for run in range(3):
            with open(f"{d}/rss","w+") as err:
                proc=subprocess.Popen(["/usr/bin/time","-l",exe,"contextual",a.dictionary,f"{d}/{mode}-{run}.db","--mission","on"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=err,text=True)
                def call(v):
                    t=time.perf_counter_ns();proc.stdin.write(json.dumps(v,ensure_ascii=False)+"\n");proc.stdin.flush()
                    line=proc.stdout.readline()
                    if not line:raise RuntimeError("router disconnected")
                    return json.loads(line),(time.perf_counter_ns()-t)/1e6
                def event(op,token):
                    assert call({"mission_event":{"op":op,"token":token}})[0]["state"]!="rejected"
                try:
                    i=0
                    for _ in range(20):
                        for row in rows:
                            i+=1;token=2*i-1
                            event("capture_begin",token);event("capture_end",token)
                            event("audio_begin",i);event("audio_end",i)
                            event("capture_begin",token+1)
                            msg={"id":2*i-1,"text":row["text"]}
                            if mode=="after":msg["capture_token"]=token
                            v,ms=call(msg);times.append(ms);rejected+=v.get("state")=="rejected"
                            msg={"id":2*i,"text":row["text"]}
                            if mode=="after":msg["capture_token"]=token+1
                            v,_=call(msg);valid+=v.get("state")!="rejected"
                            event("capture_end",token+1)
                finally:
                    proc.stdin.close();assert proc.wait(timeout=10)==0
                    err.seek(0);rss.append(int(re.search(r"(\d+)\s+maximum resident set size",err.read())[1])/1048576)
        print(json.dumps({"mode":mode,"n":len(times),"stale_rejected":rejected,"valid_accepted":valid,"p50_ms":statistics.median(times),"p95_ms":sorted(times)[int(.95*len(times))-1],"rss_mib":statistics.median(rss)}),flush=True)

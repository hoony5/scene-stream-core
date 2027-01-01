"""Paired runtime scene focus replay on the four previous TTS follow-up transcripts.
Manual scope replay, not native app manipulation. Every final is timed, no model.
"""
import argparse,json,pathlib,re,subprocess,statistics,tempfile,time
p=argparse.ArgumentParser()
for key in ("before","after","dictionary","corpus"):p.add_argument(key)
a=p.parse_args()
rows=[json.loads(l) for l in open(a.corpus)]
cases=[]
for group in ("design-ko","dev-ko","design-en","dev-en"):
    r=[x for x in rows if x["group"]==group]
    assert len(r)==2
    cases.append((r[1]["text"],"design" if group.startswith("design") else "develop"))
root=7<<32;node=root+2;sibling=root+3
with tempfile.TemporaryDirectory() as d:
    for mode,exe in (("before",a.before),("after",a.after)):
        times=[];correct=0;rss=[]
        for rep in range(3):
            with open(f"{d}/rss","w+") as err:
                args=[exe,"runtime","config/runtime.json","--lexicon",a.dictionary,"--context",f"{d}/{mode}-{rep}.db"]
                if mode=="after":args+=["--mission","on"]
                proc=subprocess.Popen(["/usr/bin/time","-l"]+args,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=err,text=True)
                def call(v):
                    t=time.perf_counter_ns();proc.stdin.write(json.dumps(v,ensure_ascii=False)+"\n");proc.stdin.flush()
                    line=proc.stdout.readline()
                    if not line:raise RuntimeError("runtime disconnected")
                    return json.loads(line),(time.perf_counter_ns()-t)/1e6
                try:
                    rev=call({"stream":f"{root} {root},0,1,0,0,0,1,1 {node},{root},2,0,0,0,1,1 {sibling},{root},2,0,0,0,1,1"})[0]["revision"]
                    idx=0
                    for i in range(20):
                        for text,area in cases:
                            b,_=call({"mission_focus":{"node":node,"app":root,"revision":rev,"area":area,"kind":"website"}})
                            rev=call({"stream":f"P {root} {sibling},{root},2,0,{idx+1},0,1,1"})[0]["revision"]
                            idx+=1;v,ms=call({"id":idx,"text":text});times.append(ms)
                            task=v.get("mission",{}).get("tasks",[{}])[0]
                            actual=task.get("target",{}).get("scene",{})
                            correct+=int(b.get("state")=="mission_focus_bound" and task.get("area")==area and actual.get("node")==node and actual.get("app")==root and actual.get("revision")==rev and not v.get("request"))
                finally:
                    proc.stdin.close();assert proc.wait(timeout=10)==0
                    err.seek(0);rss.append(int(re.search(r"(\d+)\s+maximum resident set size",err.read())[1])/1048576)
        print(json.dumps({"mode":mode,"n":len(times),"correct":correct,"p50_ms":statistics.median(times),"p95_ms":sorted(times)[int(.95*len(times))-1],"rss_mib":statistics.median(rss)}),flush=True)

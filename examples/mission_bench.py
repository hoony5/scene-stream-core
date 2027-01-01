"""Paired FS-44 benchmark on recorded TTS->ASR JSONL, no model / external tool dispatch.
Corpus fields: group, lang, scope, ref, text, asr_ms (same audio/transcript for each build).
Gold contract is independent of the implementation: tool, identity, lanes, dependencies, prohibition.
"""
import argparse, collections, json, math, pathlib, re, statistics, subprocess, tempfile, time

def score(group, rows):
    out=[]
    for i,r in enumerate(rows):
        m=r.get("mission",{}); ts=m.get("tasks",[]); ok=False
        if group.startswith("control"):
            ok=(r.get("work_graph",{}).get("root",{}).get("op")=="parallel" or len(ts)==2 and all(t["lane"]=="execute" and not t["depends_on"] for t in ts))
        elif group.startswith(("design","dev")):
            area,tool,kind=("design","design_editor","design_document") if group.startswith("design") else ("develop","code_editor","source_changes")
            ok=(m.get("state")=="planned" and len(ts)==1 and ts[0]["area"]==area and ts[0]["tool"]["class"]==tool and ts[0]["artifact"]["kind"]==kind)
            if ok and i:
                prev=rows[i-1].get("mission",{}).get("tasks",[])
                ok=bool(prev) and ts[0]["target"]["subject_id"]==prev[0]["target"]["subject_id"] and ts[0]["action"]=="edit"
        elif group.startswith(("complex","handoff")):
            expected=["develop","develop"] if group.startswith("complex") else ["design","develop"]
            ex=[t for t in ts if t["lane"]=="execute"];prep=[t for t in ts if t["lane"]=="prepare"];rep=[t for t in ts if t["lane"]=="report"]
            ok=(m.get("state")=="planned" and len(ts)==4 and [t["area"] for t in ex]==expected and len(prep)==len(rep)==1 and ex[1]["depends_on"]==[ex[0]["id"]] and ex[0]["target"]["subject_id"]==ex[1]["target"]["subject_id"] and not prep[0]["depends_on"] and not rep[0]["depends_on"])
            if group.startswith("complex"):ok=ok and m["constraints"]["no_deploy"]
        elif group.startswith("ambiguous"):
            ok=m.get("state")=="clarify" and len(m.get("candidates",[]))==2 and not ts
        out.append(bool(ok))
    return out

def main():
    p=argparse.ArgumentParser();p.add_argument("before");p.add_argument("after");p.add_argument("dictionary");p.add_argument("corpus");p.add_argument("--repeats",type=int,default=20);a=p.parse_args()
    if not 1<=a.repeats<=100:raise ValueError("repeat bound")
    groups=collections.defaultdict(list)
    for l in open(a.corpus):
        r=json.loads(l);groups[r["group"]].append(r)
    assert sum(map(len,groups.values()))==16
    with tempfile.TemporaryDirectory(prefix="mission-bench-") as td:
        evidence={}
        for run in range(3):
            for which,exe in ([("before",a.before),("after",a.after)] if run%2==0 else [("after",a.after),("before",a.before)]):
                cmd=["/usr/bin/time","-l",exe,"contextual",a.dictionary,f"{td}/{which}-{run}.db"]+(["--mission","on"] if which=="after" else [])
                with open(f"{td}/{which}-{run}.rss","w+") as err:
                    proc=subprocess.Popen(cmd,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=err,text=True)
                    def call(v):
                        t=time.perf_counter_ns();proc.stdin.write(json.dumps(v,ensure_ascii=False)+"\n");proc.stdin.flush();line=proc.stdout.readline()
                        if not line:raise RuntimeError("router disconnected")
                        return json.loads(line),(time.perf_counter_ns()-t)/1e6
                    ids=0;times=[];results=[];all_correct=0
                    try:
                        for rep in range(a.repeats):
                            for g,items in groups.items():
                                call({"context":None})
                                if items[0]["scope"]:call({"context":{"domain":items[0]["scope"]}})
                                local=[]
                                for x in items:
                                    ids+=1;v,ms=call({"id":ids,"text":x["text"]});times.append(ms);local.append(v)
                                    assert not v.get("request") and v.get("model_calls",0)==0
                                scored=score(g,local);all_correct+=sum(scored)
                                if rep==0:results.extend({"group":g,"text":x["text"],"ok":ok,"state":v.get("mission",{}).get("state",v["state"])} for x,ok,v in zip(items,scored,local))
                    finally:proc.stdin.close();assert proc.wait(timeout=20)==0
                    err.seek(0);rss=int(re.search(r"(\d+)\s+maximum resident set size",err.read())[1])/1048576
                evidence.setdefault(which,[]).append({"correct":all_correct,"n":ids,"p50_ms":statistics.median(times),"p95_ms":sorted(times)[math.ceil(.95*len(times))-1],"rss_mib":rss,"examples":results})
        for k,runs in evidence.items():
            print(json.dumps({"mode":k,"correct":sum(x["correct"] for x in runs),"n":sum(x["n"] for x in runs),"p50_ms":statistics.median(x["p50_ms"] for x in runs),"p95_ms":statistics.median(x["p95_ms"] for x in runs),"rss_mib":statistics.median(x["rss_mib"] for x in runs),"examples":runs[0]["examples"]},ensure_ascii=False))
if __name__=="__main__":main()

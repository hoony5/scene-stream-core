#!/usr/bin/env python3
"""FS-38 paired local context replay. No remote model, no microphone."""
import argparse
import json
import math
import os
from pathlib import Path
import subprocess
import tempfile
import time

def q(values, pct):
    return round(sorted(values)[math.ceil(len(values)*pct)-1], 4)

def main():
    p=argparse.ArgumentParser()
    p.add_argument("before",type=Path)
    p.add_argument("after",type=Path)
    p.add_argument("--repeats",type=int,default=3)
    args=p.parse_args()
    root=Path(__file__).resolve().parents[1]
    before,after=args.before.resolve(),args.after.resolve()
    fixture=[line.split("\t") for line in (root/"tests/fixtures/what-context.tsv").read_text(encoding="utf-8-sig").splitlines() if line and not line.startswith("#")]
    assert len(fixture)==16 and 1<=args.repeats<=10
    with tempfile.TemporaryDirectory(prefix="scene-fs38-") as tmp:
        d=Path(tmp); db=d/"profile.db"; lex=d/"lex.db"
        subprocess.run([str(before),"lexicon","seed",str(lex)],check=True,capture_output=True)
        for scope,concept in sorted({(x[0],x[1]) for x in fixture}):
            canonical="access policy" if concept=="access" else concept
            subprocess.run([str(before),"context-profile",str(db),"entity",scope,"orbit-"+concept,scope+"."+concept,"project",canonical],check=True,capture_output=True)
        all_rows=[]
        for rep in range(args.repeats):
            for mode,exe in ([("before",before),("after",after)] if rep%2==0 else [("after",after),("before",before)]):
                folder=d/(mode+str(rep));folder.mkdir()
                cmd=[str(exe),"runtime",str(root/"config/runtime.json"),"--lexicon",str(lex),"--context",str(db)]
                # macOS time -l or Linux /proc VmHWM measures peak engine RSS; no provider or model worker.
                if os.uname().sysname=="Darwin":prefix=["/usr/bin/time","-l"]
                else:prefix=[]
                with (folder/"rss").open("w+") as stderr:
                    child=subprocess.Popen(prefix+cmd,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=stderr,text=True,encoding="utf-8")
                    def call(value):
                        t=time.perf_counter_ns()
                        child.stdin.write(json.dumps(value,ensure_ascii=False)+"\n");child.stdin.flush()
                        line=child.stdout.readline()
                        if not line:raise RuntimeError("runtime stopped")
                        return json.loads(line),(time.perf_counter_ns()-t)/1e6
                    rows=[]
                    r=(7<<32)+1;n=r+1;s=r+2;scope_id=7<<32
                    try:
                        result,_=call({"stream":f"{scope_id} {r},0,1,0,0,0,10,10 {n},{r},1,0,0,0,10,10 {s},{r},1,0,0,0,10,10"})
                        rev=result["revision"]
                        for i,(domain,focus,gd,gc,en,ko) in enumerate(fixture):
                            for j,txt in enumerate((en,ko)):
                                v,_=call({"context":{"domain":domain,"node":n,"revision":rev,"app":r,"entity":domain+"."+focus}})
                                assert v["state"]=="context_bound",v
                                event,diff=call({"stream":f"P {scope_id} {s},{r},1,0,{i*2+j+1},0,10,10"})
                                rev=event["revision"]
                                v,ms=call({"id":i*2+j+1,"text":txt})
                                what=v.get("axes",{}).get("what",{})
                                pred=[what.get("domain"),what.get("concept")] if isinstance(what,dict) and what.get("concept") else None
                                assert "request" not in v and v.get("model_calls",0)==0
                                rows.append({"gold":[gd,gc],"pred":pred,"ms":ms,"diff_ms":diff,"invalidated":bool(event.get("context_invalidated")),"lang":["en","ko"][j]})
                        if not prefix:
                            status=Path(f"/proc/{child.pid}/status").read_text()
                            rss=next(int(x.split()[1])/1024 for x in status.splitlines() if x.startswith("VmHWM:"))
                    finally:
                        child.stdin.close()
                        assert child.wait(timeout=30)==0
                    stderr.seek(0);report=stderr.read()
                    if os.uname().sysname=="Darwin":
                        rss=next(int(x.split()[0])/1048576 for x in report.splitlines() if "maximum resident set size" in x)

                all_rows.append((mode,rss,rows))
        for mode in ("before","after"):
            runs=[r for r in all_rows if r[0]==mode];rows=[x for _,_,items in runs for x in items]
            print(json.dumps({"mode":mode,"n":len(rows),"correct":sum(x["pred"]==x["gold"] for x in rows),"wrong":sum(x["pred"] is not None and x["pred"]!=x["gold"] for x in rows),"invalidated":sum(x["invalidated"] for x in rows),"p50_ms":q([x["ms"] for x in rows],.5),"p95_ms":q([x["ms"] for x in rows],.95),"diff_p50_ms":q([x["diff_ms"] for x in rows],.5),"diff_p95_ms":q([x["diff_ms"] for x in rows],.95),"peak_rss_mib":round(max(r[1] for r in runs),3),"model_calls":0}),flush=True)
if __name__=="__main__":main()

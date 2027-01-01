"""Paired real CLI voice gate/mission local resource overhead, not ASR hardware."""
import json
import math
import pathlib
import statistics
import subprocess
import sys
import tempfile
import time

def call(p,q):
    start=time.perf_counter_ns()
    p.stdin.write(json.dumps(q)+"\n");p.stdin.flush()
    return json.loads(p.stdout.readline()),(time.perf_counter_ns()-start)/1e6

def main():
    before,after,lex=sys.argv[1:]
    rows={"before":[],"after":[]}
    with tempfile.TemporaryDirectory() as d:
        for round_no in range(3):
            for mode,engine in ([("before",before),("after",after)] if round_no%2==0 else [("after",after),("before",before)]):
                args=[engine,"contextual",lex,str(pathlib.Path(d)/f"{mode}-{round_no}.db"),"--mission","on"]
                if mode=="after":args+=["--constraints","on"]
                with tempfile.TemporaryFile(mode="w+") as err:
                    p=subprocess.Popen(["/usr/bin/time","-l",*args],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=err,text=True)
                    gates,finals=[],[]
                    try:
                        for i in range(1,101):
                            g,ms=call(p,{"mission_event":{"op":"capture_begin","token":i}})
                            assert g["capturing"]
                            if mode=="after":
                                r=g["constraints"]["resources"]
                                assert r["memory_total_bytes"]>0 and r["scratch_available_bytes"]>0 and 1<=r["parallelism_limit"]<=4
                            f,lat=call(p,{"id":i,"text":"create a web page in VS Code and do not deploy","capture_token":i})
                            m=f["mission"];assert m["state"]=="planned" and m["constraints"]["no_deploy"] and m["model_calls"]==0
                            assert call(p,{"mission_event":{"op":"capture_end","token":i}})[0]["capturing"] is False
                            if i>10:gates.append(ms);finals.append(lat)
                    finally:
                        p.stdin.close();assert p.wait(timeout=10)==0
                    err.seek(0);rss=next(int(l.split()[0])/1048576 for l in err if "maximum resident set size" in l)
                rows[mode].append((gates,finals,rss))
        for mode,values in rows.items():
            percentile=lambda xs:sorted(xs)[math.ceil(.95*len(xs))-1]
            print(json.dumps(dict(mode=mode,n=sum(len(v[0]) for v in values),
                gate_p50_ms=statistics.median(statistics.median(v[0]) for v in values),
                gate_p95_ms=statistics.median(percentile(v[0]) for v in values),
                final_p50_ms=statistics.median(statistics.median(v[1]) for v in values),
                final_p95_ms=statistics.median(percentile(v[1]) for v in values),
                peak_rss_mib=max(v[2] for v in values))))
if __name__=="__main__":main()

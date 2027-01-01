"""Native metadata, real WebKit output replay and cache cost; no private metadata printed."""
import json
import statistics
import subprocess
import tempfile
import time
import sys


def call(p, q):
    start = time.perf_counter_ns()
    p.stdin.write(json.dumps({"explore": q})+"\n")
    p.stdin.flush()
    value = json.loads(p.stdout.readline())
    return value, (time.perf_counter_ns()-start)/1e6


def main():
    engine, lex, dom = sys.argv[1:]
    with tempfile.TemporaryDirectory() as root:
        p = subprocess.Popen([engine,"contextual",lex,root+"/profile.db","--inventory","on"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True)
        try:
            inv,_=call(p,{"op":"inventory"})
            assert inv["state"]=="inventory"
            basic=inv["snapshot"]["environment"]
            assert basic["os"]=="macos"
            defaults=inv["snapshot"]["defaults"]
            assert defaults["state"]=="defaults"
            native, cached=[],[]
            for i in range(30):
                operations=[("defaults",native),("inventory",cached)]
                if i%2: operations.reverse()
                for op,samples in operations:
                    out,ms=call(p,{"op":op})
                    samples.append(ms)
                    assert (out if op=="defaults" else out["snapshot"]["defaults"])==defaults
            f,_=call(p,{"op":"foreground"})
            verified=False
            if f["state"]=="foreground" and f["pid"] and f["generation"]:
                parent=subprocess.check_output(["/bin/ps","-p",str(f["pid"]),"-o","ppid="],text=True).strip()
                verified=int(parent)==f["parent_pid"] and f["generation"][0]>0
            raw=json.load(open(dom))
            for event in raw:
                result,_=call(p,event)
                assert result["state"]=="observed", result
            assert len(raw)==2 and len(raw[0]["changes"])==4 and len(raw[1]["changes"])==1
            assert result["changed"]==[4]
            rss=int(subprocess.check_output(["/bin/ps","-o","rss=","-p",str(p.pid)],text=True).strip())/1024
            print(json.dumps({"default_handlers_resolved":sum(defaults.get(k) is not None for k in ("http","https","mailto")),
                              "foreground_generation_with_parent_match":verified,"native_default_p50_ms":statistics.median(native),
                              "cached_default_p50_ms":statistics.median(cached),"samples_per_mode":30,
                              "post_native_query_rss_mib":rss,"dom_initial_objects":4,"dom_changed_objects":1,
                              "dom_old_rows_bytes":len(json.dumps(raw[0]["changes"],separators=(",",":"))),
                              "dom_delta_rows_bytes":len(json.dumps(raw[1]["changes"],separators=(",",":")))}))
        finally:
            p.stdin.close()
            p.wait(timeout=10)

if __name__=="__main__":
    main()

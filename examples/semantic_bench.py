"""Paired command route throughput, inclusive of process startup and JSON output."""
import json, subprocess, sys, statistics, re, time
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
engine=str(ROOT/"target/release/scene-stream")
db=sys.argv[1]
legacy=[engine,"intent",str(ROOT/"config/intent-ko.json")]
semantic=[engine,"semantic",db]
cases=[("화면 상태 알려줘","scene.stats",{}),("객체 42 조회","scene.node",{"id":42}),
       ("변경사항 17 이후 조회","scene.diff",{"since":17}),("객체 42 삭제",None,None),
       ("화면 상태 알려주지 마",None,None),("유튜브 켜줘",None,None)]
english=[("show scene status","scene.stats",{}),("read node 42","scene.node",{"id":42}),
         ("read changes since 17","scene.diff",{"since":17}),("delete node 42",None,None),
         ("do not show scene status",None,None),("open youtube",None,None)]
def check(cmd,cases):
    result=subprocess.check_output(cmd,input="\n".join(x[0] for x in cases)+"\n",text=True)
    good=0
    for line,(_,wanted,args) in zip(result.splitlines(),cases,strict=True):
        req=json.loads(line).get("request")
        good+=int(req is None if wanted is None else req is not None and req["command"]==wanted and req["args"]==args)
    return good
data=("\n".join(x[0] for x in cases)+"\n")*20000
for name,cmd in (("legacy",legacy),("semantic",semantic)):
    times=[]; rss=[]
    for _ in range(5):
        start=time.monotonic()
        r=subprocess.run(["/usr/bin/time","-l",*cmd],input=data,text=True,stdout=subprocess.DEVNULL,stderr=subprocess.PIPE,check=True)
        times.append((time.monotonic()-start)*1000)
        rss.append(int(re.search(r"(\d+)\s+maximum resident set size",r.stderr)[1]))
    print(json.dumps(dict(mode=name,n=120000,repetitions=5,p50_ms=statistics.median(times),max_ms=max(times),peak_rss_bytes=max(rss),ko_correct=check(cmd,cases),en_correct=check(cmd,english),ko_n=6,en_n=6)),flush=True)

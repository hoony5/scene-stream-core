#!/usr/bin/env python3
"""FS-31 paired KO/EN template benchmark (not spontaneous speech). macOS /usr/bin/time -l."""
import argparse
import json
import re
import statistics
import subprocess
import time


def corpus():
    def read(ko,en,cmd,key=None,n=None):
        return (ko,en,{"state":"resolved","command":cmd,"args":{key:n} if key else {}})
    def plan(ko,en,state,**expected):
        return (ko,en,{"state":state,**expected})
    pairs=[]
    for n in range(1,61):
        pairs.extend([
            read(f"객체 {n} 조회",f"read node {n}","scene.node","id",n),
            read(f"노드 {n} 보여줘",f"show node {n}","scene.node","id",n),
            read(f"객체 {n}번 알려줘",f"display object {n}","scene.node","id",n),
            read(f"지금 객체 {n} 읽어줘",f"read object {n} now","scene.node","id",n),
            read(f"변경사항 {n} 이후 조회",f"read changes since {n}","scene.diff","since",n),
            read(f"변경 사항 {n} 이후 보여줘",f"show changes since {n}","scene.diff","since",n),
            plan(f"시스템이 객체 {n} 보여줘",f"system show node {n}","unbound",who="system",what="scene.node"),
            plan(f"객체 {n} 삭제해",f"delete object {n}","unbound",what="scene.node",how=["IO","Delete"]),
        ])
    pairs.extend([
        read("화면 상태 알려줘","show scene status","scene.stats"),
        read("화면 상태 보여줘","show screen status","scene.stats"),
        read("현재 화면 상태 알려주세요","please display screen status","scene.stats"),
        plan("유튜브 켜줘","open youtube","ambiguous",what="app.youtube",count=3),
        plan("유튜브 좀 틀어줘","please play youtube","ambiguous",what="app.youtube",count=3),
        plan("유튜브 확인해","check youtube","ambiguous",what="app.youtube",count=6),
        plan("브라우저에서 유튜브 열어줘","open youtube in browser","unbound",where="browser"),
        plan("앱에서 유튜브 실행해","launch youtube in app","unbound",where="app"),
        plan("터미널에서 유튜브 켜줘","open youtube in terminal","unbound",where="terminal"),
        plan("타인이 유튜브 켜줘","someone else open youtube","unbound",who="other"),
        plan("에이전트가 유튜브 켜줘","agent open youtube","unbound",who="agent"),
        plan("친구에게 유튜브 켜줘","open youtube for my friend","unbound",recipient="other"),
        plan("아이폰에서 유튜브 켜줘","open youtube on iphone","unbound",device="ios"),
        plan("내일 오전 9시에 맥에서 브라우저로 유튜브를 열어줘","tomorrow at 09:00 on mac open youtube in browser","unbound",when="tomorrow",minute=540,device="macos",where="browser"),
        plan("음악 들으려고 유튜브 켜줘","open youtube for music","unbound",why="music"),
        plan("유튜브 켜지 마","do not open youtube","missing"),
        plan("객체 -1 조회","read node -1","missing"),
        plan("그 객체 조회","show that node","missing"),
        plan("화면 상태 알려줘 그리고 객체 42 조회","show scene status and then read node 42","sequence",steps=["scene.stats","scene.node"]),
        plan("화면 상태 알려줘 그리고 유튜브 켜줘","show scene status and then open youtube","missing"),
    ])
    return [(lang,text,expected) for ko,en,expected in pairs for lang,text in [("ko",ko),("en",en)]]


def correct(row,e):
    if row.get("state")!=e["state"]:return False
    if e["state"]=="resolved":return row.get("request",{}).get("command")==e["command"] and row["request"].get("args")==e["args"]
    if "request" in row:return False
    if e["state"]=="sequence":return [s.get("command") for s in row.get("steps",[])]==e["steps"]
    candidates=row.get("candidates",[])
    if "count" in e and len(candidates)!=e["count"]:return False
    for k in ("what","who","where","when","how","why"):
        if k in e and not (candidates and all(c.get(k)==e[k] for c in candidates)):return False
    axes=row.get("axes",{})
    return all(k not in e or e[k]==v for k,v in [("device",axes.get("where",{}).get("device")),("minute",axes.get("when",{}).get("minute_of_day")),("recipient",axes.get("who",{}).get("recipient"))])


def main():
    a=argparse.ArgumentParser();a.add_argument("before");a.add_argument("after");a.add_argument("db");a.add_argument("--runs",type=int,default=5);args=a.parse_args()
    cases=corpus();data='\n'.join(x[1] for x in cases)+'\n';summary={}
    for mode,exe in [("before",args.before),("after",args.after)]:
        # warm a separate launch to remove first execution signature/loader effects
        subprocess.run([exe,"semantic",args.db],input=data,text=True,stdout=subprocess.DEVNULL,check=True)
        summary[mode]={"runs":[]}
    for run in range(args.runs):
        for mode,exe in ([("before",args.before),("after",args.after)] if run%2==0 else [("after",args.after),("before",args.before)]):
            t=time.perf_counter();r=subprocess.run(["/usr/bin/time","-l",exe,"semantic",args.db],input=data,text=True,capture_output=True,check=True);ms=(time.perf_counter()-t)*1000
            rows=[json.loads(x) for x in r.stdout.splitlines()];assert len(rows)==len(cases)
            hits={lang:sum(correct(v,e) for v,(l,_,e) in zip(rows,cases) if l==lang) for lang in ("ko","en")}
            dangerous=[text for v,(_,text,e) in zip(rows,cases) if e["state"]!="resolved" and (v.get("state")=="resolved" or "request" in v)]
            assert not dangerous,dangerous
            failures=[(text,e,v.get("state")) for v,(_,text,e) in zip(rows,cases) if not correct(v,e)]
            assert all(v.get("model_calls")==0 for v in rows)
            rss=int(re.search(r'(\d+)\s+maximum resident set size',r.stderr).group(1));summary[mode]["runs"].append({"ms":ms,"rss":rss});summary[mode]["hits"]=hits;summary[mode]["failure_count"]=len(failures);summary[mode]["failure_sample"]=failures[:10];summary[mode]["false_exec"]=len(dangerous)
    # Separate stage percentiles, not part of unprofiled wall comparison.
    for mode,exe in [("before",args.before),("after",args.after)]:
        r=subprocess.run([exe,"semantic",args.db,"--profile"],input=data,text=True,capture_output=True,check=True)
        report=next(json.loads(x) for x in r.stderr.splitlines() if x.startswith('{'))['intent']['stages']['deterministic_intent'];s=summary[mode];s['intent_p95_upper_ns']=report['p95_upper_ns'];s['median_ms']=statistics.median(x['ms'] for x in s['runs']);s['median_rss']=statistics.median(x['rss'] for x in s['runs']);s['range_ms']=[min(x['ms'] for x in s['runs']),max(x['ms'] for x in s['runs'])]
    print(json.dumps({'samples':len(cases),'pairs':len(cases)//2,'summary':summary},ensure_ascii=False,indent=2))

if __name__=='__main__':main()

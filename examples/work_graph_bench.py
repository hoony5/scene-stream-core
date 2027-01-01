#!/usr/bin/env python3
"""FS-34 additional held-out phrases and explicit relational clauses, actual CLI."""
import argparse
import json
import re
import statistics
import subprocess
import time

# Separate from the original 25 remediation cases. Requested output is a plan, never execution.
CASES=[
("seq","plan requirements and then design roadmap","요구사항 기획해 그리고 로드맵 설계해","sequence"),
("parallel","run regression test in parallel with monitor performance service","회귀 테스트 실행해 동시에 서비스 성능 감시","parallel"),
("conditional","if tests pass then run build else retry test","테스트가 통과하면 빌드 실행해","condition"),
("repeat","repeat 4 times run test suite","테스트 스위트 실행해 4번 반복","repeat"),
("nested","design campaign and then run test in parallel with inspect code","캠페인 설계해 그리고 테스트 실행해 동시에 코드 탐색해","sequence"),
("until","run test until service responds","서비스가 응답할 때까지 테스트 실행해","repeat"),
("planning","convert rough notes into acceptance criteria","메모를 상세 수용 기준으로 바꿔줘","Think.Generate.Design"),
("marketing","improve revenue without increasing ad spend","광고비를 늘리지 말고 전환율을 올려줘","Think.Decide.Optimize"),
("qa","identify missing smoke tests","누락된 스모크 테스트 찾아줘","Think.Analyze.Extract"),
("security","find the cause of unauthorized request","무단 요청의 원인을 파악해","Think.Analyze.Cause"),
("development","reduce unnecessary allocations in render loop","렌더링 루프에서 불필요한 할당을 줄여줘","Think.Decide.Optimize"),
("daily","remind me to buy bread after work","회의 전에 자료 챙기라고 알려줘","Action.Prepare.Plan"),
("slang","review pr in pangyo","판교에서 피알 리뷰해","Think.Evaluate.Validate"),
("slang","merge repo in terminal","터미널에서 레포 머지해","IO.Update.Merge"),
("slang","retrieve roas","로아스 가져와","IO.Read.Collect"),
("slang","audit rbac","접근 권한 점검","Think.Evaluate.Validate"),
("slang","monitor performance api","에이피아이 성능 모니터링","Observe.Monitor.Performance"),
]
NEG=[
("repeat 0 times run test","테스트 실행해 0번 반복"),
("repeat 101 times run test","테스트 실행해 101번 반복"),
("if tests pass then run gibberish","테스트가 통과하면 알수없는 대상 실행"),
("run build in parallel with do not delete file","빌드 실행해 동시에 파일 삭제하지 마"),
("run build and then unknown nonsense","빌드 실행해 그리고 불명 문장"),
]
def main():
    p=argparse.ArgumentParser();p.add_argument("before");p.add_argument("after");p.add_argument("db");p.add_argument("--repeat",type=int,default=100);p.add_argument("--runs",type=int,default=5);a=p.parse_args()
    cases=[(d,l,t,e) for d,en,ko,e in CASES for l,t in (("en",en),("ko",ko))]
    cases += [("negative",l,t,None) for en,ko in NEG for l,t in (("en",en),("ko",ko))]
    data="\n".join(t for _,_,t,_ in cases)+"\n"
    def run(exe,n):
        t=time.perf_counter();r=subprocess.run(["/usr/bin/time","-l",exe,"semantic",a.db],input=data*n,text=True,capture_output=True,check=True)
        elapsed=(time.perf_counter()-t)*1000
        rows=[json.loads(x) for x in r.stdout.splitlines()];assert len(rows)==len(cases)*n
        return rows,elapsed,int(re.search(r"(\d+)\s+maximum resident set size",r.stderr)[1])
    def requests(v):
        if isinstance(v,dict):return "request" in v or any(requests(x) for x in v.values())
        if isinstance(v,list):return any(requests(x) for x in v)
        return False
    def assess(rows):
        ret={}
        for (domain,lang,text,expected),v in zip(cases,rows):
            assert not requests(v) and v["model_calls"]==0,(text,v)
            got=v.get("work_graph",{}).get("root",{}).get("op") or v.get("work",{}).get("type")
            ok=got==expected and (expected is not None or v["state"] in ("missing","conflict"))
            ret.setdefault(f"{domain}.{lang}",[]).append({"text":text,"expected":expected,"got":got,"ok":ok})
        return ret
    result={}
    for key,exe in [("before",a.before),("after",a.after)]:
        rows,_,_=run(exe,1);result[key]={"cases":assess(rows),"runs":[]}
    for i in range(a.runs):
        order=[("before",a.before),("after",a.after)];order=order if i%2==0 else order[::-1]
        for key,exe in order:
            rows,ms,rss=run(exe,a.repeat)
            assert not any(requests(v) or v["model_calls"] for v in rows)
            result[key]["runs"].append({"ms":ms,"rss_bytes":rss})
    for v in result.values():
        v["median_ms"]=statistics.median(x["ms"] for x in v["runs"])
        v["median_rss_bytes"]=statistics.median(x["rss_bytes"] for x in v["runs"])
    print(json.dumps({"cases":len(cases),"requests_per_run":len(cases)*a.repeat,"results":result},ensure_ascii=False,indent=2))
if __name__=="__main__":main()

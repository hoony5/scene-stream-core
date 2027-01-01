#!/usr/bin/env python3
"""FS-33 paired actual CLI measurement. Manual bilingual examples, not population accuracy."""
import argparse
import json
import re
import statistics
import subprocess
import time

# Independently labelled tasks. Some intentionally use wording not in the grammar.
CASES = [
("planning","design the product roadmap","제품 로드맵을 설계해","Think.Generate.Design"),
("planning","prioritize features","기능 우선순위 설정","Think.Decide.Priority"),
("planning","draft plan requirements","요구사항을 기획해줘","Think.Generate.Plan"),
("planning","compare proposals","제안서 비교해","Think.Evaluate.Compare"),
("planning","classify user story","사용자 스토리 분류해","Think.Analyze.Classify"),
("planning","propose alternatives feature","기능 대안 제안","Think.Generate.Alternative"),
("planning","edit specification","명세 수정해줘","IO.Update.Modify"),
("planning","decompose requirements","요구 조건 분해해","Think.Analyze.Decompose"),
("planning","turn the vague idea into measurable acceptance criteria","모호한 아이디어를 측정 가능한 완료 조건으로 바꿔줘","Think.Generate.Design"),
("planning","work out the objectives for next quarter","다음 분기 목표를 수립해 줘","Think.Generate.Plan"),
("marketing","forecast conversion rate","전환율 예측해줘","Think.Evaluate.Predict"),
("marketing","design advertising campaign","광고 캠페인 설계해","Think.Generate.Design"),
("marketing","categorize target customers","타깃 고객 분류해","Think.Analyze.Classify"),
("marketing","compare roi","투자수익률 비교","Think.Evaluate.Compare"),
("marketing","optimize ad campaign for conversion","전환율을 위해 광고 캠페인 최적화해","Think.Decide.Optimize"),
("marketing","track progress campaign","캠페인 진척 추적","Observe.Track.Progress"),
("marketing","retrieve market research","시장조사 가져와","IO.Read.Collect"),
("marketing","create campaign","광고 생성해","IO.Create.Generate"),
("marketing","find customer acquisition channels with low costs","획득 비용이 낮은 고객 유입 채널을 찾아줘","Think.Evaluate.Compare"),
("marketing","increase sales without increasing the advertising spend","광고비를 늘리지 말고 매출을 올려줘","Think.Decide.Optimize"),
("qa","run regression test","회귀 테스트 실행해줘","Action.Execute.Invoke"),
("qa","verify result test suite","테스트 스위트 결과 검증","Action.Verify.Result"),
("qa","classify defects","결함 분류해","Think.Analyze.Classify"),
("qa","find root cause bug","버그 근본 원인 분석","Think.Analyze.Cause"),
("qa","record test results","테스트 결과 기록해","IO.Create.Record"),
("qa","review release quality","릴리즈 품질 검토","Think.Evaluate.Validate"),
("qa","track status regression","회귀 상태 추적","Observe.Track.State"),
("qa","retry test cases","테스트 케이스 재시도","Action.Recover.Retry"),
("qa","reproduce the mobile crash after the second login","두 번째 로그인 후 앱이 꺼지는 현상 재현해","Action.Execute.Invoke"),
("qa","find out which tests we have missed","놓친 테스트가 무엇인지 찾아줘","Think.Analyze.Extract"),
("security","assess risk vulnerabilities","보안 취약점 위험 평가","Think.Evaluate.Risk"),
("security","detect anomalies security event","보안 이벤트 이상 탐지","Observe.Detect.Anomaly"),
("security","inspect access policy","접근 정책 탐색해","IO.Read.Explore"),
("security","monitor stability security incident","보안 사고 안정성 감시","Observe.Monitor.Stability"),
("security","check permission access rights","접근 권한 권한 확인","Action.Prepare.Authorize"),
("security","design threat model","위협 모델 설계해","Think.Generate.Design"),
("security","verify contract access policy","접근 정책 계약 검증","Action.Verify.Contract"),
("security","log incident","사고 기록해","IO.Create.Record"),
("security","review whether our authentication flow has gaps","인증 절차에 빈틈이 있는지 검토해","Think.Evaluate.Risk"),
("security","identify the causes of repeated unauthorized requests","반복되는 무단 요청의 원인을 파악해","Think.Analyze.Cause"),
("development","modify source code","소스 코드를 수정해줘","IO.Update.Modify"),
("development","run project build","프로젝트 빌드 실행해","Action.Execute.Invoke"),
("development","monitor performance server","서버 성능 모니터링","Observe.Monitor.Performance"),
("development","find root cause service","서비스 근본 원인 분석","Think.Analyze.Cause"),
("development","rollback repository","저장소 롤백","Action.Recover.Rollback"),
("development","merge code","코드 병합해","IO.Update.Merge"),
("development","verify state process","프로세스 상태 검증","Action.Verify.State"),
("development","optimize function","함수 최적화해","Think.Decide.Optimize"),
("development","avoid unnecessary copies in the rendering loop","렌더링 루프에서 불필요한 복사를 줄여줘","Think.Decide.Optimize"),
("development","prepare a release with the current branch once tests pass","테스트가 통과하면 현재 브랜치 릴리즈 준비해","Action.Prepare.Plan"),
("daily","register appointment","약속 등록해줘","IO.Create.Register"),
("daily","send email","이메일 발송해","Action.Execute.Transfer"),
("daily","search playlist","플레이리스트 검색","IO.Read.Search"),
("daily","delete document","문서 삭제해","IO.Delete.Remove"),
("daily","schedule calendar tomorrow","내일 일정 일정 예약","Action.Prepare.Plan"),
("daily","capture screen","화면 캡처","Observe.Capture.Screen"),
("daily","record audio","음성 녹음","Observe.Capture.Voice"),
("daily","stop music","음악 중단","Action.Recover.Stop"),
("daily","remind me to pick up my umbrella before leaving","나가기 전에 우산 챙기라고 알려줘","Action.Prepare.Plan"),
("daily","find a convenient time for everyone to meet this weekend","이번 주말에 모두 만날 만한 시간을 찾아줘","Think.Evaluate.Compare"),
]
NEGATIVE = [
("do not delete file","파일 삭제하지 마"),
("now tomorrow run build","지금 내일 빌드 실행"),
("system agent run build","시스템이 에이전트가 빌드 실행"),
("run build; delete file","빌드 실행; 파일 삭제"),
("run unknown project","미지의 프로젝트 실행"),
("send email and then delete file","메일 발송해 그리고 파일 삭제"),
]
AMBIGUOUS=[("check code","코드 확인해"),("check requirements","요구사항 확인해")]
def main():
    p=argparse.ArgumentParser()
    p.add_argument("before");p.add_argument("after");p.add_argument("db")
    p.add_argument("--runs",type=int,default=5);p.add_argument("--repeat",type=int,default=40)
    a=p.parse_args()
    cases=[(lang,domain,text,path) for domain,en,ko,path in CASES for lang,text in (("en",en),("ko",ko))]
    cases += [(lang,"negative",text,None) for en,ko in NEGATIVE for lang,text in (("en",en),("ko",ko))]
    cases += [(lang,"ambiguous",text,"ambiguous") for en,ko in AMBIGUOUS for lang,text in (("en",en),("ko",ko))]
    data="\n".join(x[2] for x in cases)+"\n"
    def run(exe, count):
        now=time.perf_counter()
        proc=subprocess.run(["/usr/bin/time","-l",exe,"semantic",a.db],input=data*count,text=True,capture_output=True,check=True)
        elapsed=(time.perf_counter()-now)*1000
        rows=[json.loads(x) for x in proc.stdout.splitlines()]
        assert len(rows)==len(cases)*count
        rss=int(re.search(r"(\d+)\s+maximum resident set size",proc.stderr)[1])
        return rows,elapsed,rss
    result={}
    for mode,exe in [("before",a.before),("after",a.after)]:
        rows,_,_=run(exe,1)
        counts={}
        misses=[]
        for (lang,domain,text,expected),row in zip(cases,rows):
            d=counts.setdefault(f"{domain}.{lang}",{"correct":0,"total":0,"unclassified":0})
            d["total"]+=1
            assert not row.get("request"),(text,row)
            assert row.get("model_calls")==0,(text,row)
            guess=row.get("work",{}).get("type")
            if expected is None:ok=not row.get("work") and row["state"] in ("conflict","missing")
            elif expected=="ambiguous":ok=row["state"]=="ambiguous" and 2<=len(row["candidates"])<=4
            else:ok=guess==expected and row["state"]=="unbound"
            d["correct"]+=ok;d["unclassified"]+=guess is None
            if not ok:misses.append({"lang":lang,"domain":domain,"text":text,"expected":expected,"got":guess,"state":row["state"]})
        result[mode]={"groups":counts,"misses":misses,"runs":[]}
    for i in range(a.runs):
        order=[("before",a.before),("after",a.after)]
        if i%2:order.reverse()
        for mode,exe in order:
            rows,ms,rss=run(exe,a.repeat)
            assert all(x.get("model_calls")==0 and not x.get("request") for x in rows)
            result[mode]["runs"].append({"ms":ms,"rss_bytes":rss})
    for group in result.values():
        group["median_ms"]=statistics.median(x["ms"] for x in group["runs"])
        group["median_rss_bytes"]=statistics.median(x["rss_bytes"] for x in group["runs"])
        group["max_rss_bytes"]=max(x["rss_bytes"] for x in group["runs"])
    print(json.dumps({"corpus_size":len(cases),"requests_per_run":len(cases)*a.repeat,"results":result},ensure_ascii=False,indent=2))
if __name__=="__main__":main()

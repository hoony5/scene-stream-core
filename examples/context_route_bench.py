"""Paired text-routing fixture; same utterances, new run receives explicit domain events.
No audio/model timing; profile aliases and named entities are artificial fixture data.
"""
import json, pathlib, re, statistics, subprocess, sys, tempfile, time
CASES=[
("development",[
 ("en","ship it branch","Action.Execute.Transfer"),("ko","브랜치 올려줘","Action.Execute.Transfer"),
 ("en","review project-raven","Think.Evaluate.Validate"),("ko","프로젝트레이븐 리뷰해","Think.Evaluate.Validate"),
 ("en","merge it","IO.Update.Merge"),("ko","그거 머지해","IO.Update.Merge"),
 ("en","polish repo","Think.Decide.Optimize"),("ko","레포 다듬어줘","Think.Decide.Optimize")]),
("marketing",[
 ("en","boost conversion rate","Think.Decide.Optimize"),("ko","전환율 올려줘","Think.Decide.Optimize"),
 ("en","review client-rose","Think.Evaluate.Validate"),("ko","고객사로즈 리뷰해","Think.Evaluate.Validate")]),
("qa",[
 ("en","give it a spin smoke test","Action.Execute.Invoke"),("ko","스모크 돌려봐","Action.Execute.Invoke")]),
("planning",[
 ("en","work it out requirements","Think.Generate.Plan"),("ko","요건 잡아줘","Think.Generate.Plan")]),
("security",[
 ("en","look for gaps access policy","Think.Evaluate.Risk"),("ko","접근 정책 털어봐","Think.Evaluate.Risk")]),
("daily",[
 ("en","send over message","Action.Execute.Transfer"),("ko","메시지 쏴줘","Action.Execute.Transfer"),
 ("en","read person-rose","IO.Read.Lookup"),("ko","로즈 조회해","IO.Read.Lookup"),
 ("en","read that person","IO.Read.Lookup"),("ko","저 사람 조회해","IO.Read.Lookup")]),
("development",[
 ("en","read it","missing"),("ko","그거 조회해","missing"),
 ("en","do not delete file","missing"),("ko","파일 삭제하지 마","missing"),
 ("en","check code","ambiguous"),("ko","코드 확인해","ambiguous"),
 ("en","review repo","Think.Evaluate.Validate"),("ko","레포 리뷰해","Think.Evaluate.Validate")]),
]
def main():
 before,after,db=sys.argv[1:4]
 with tempfile.TemporaryDirectory() as tmp:
    profile=str(pathlib.Path(tmp)/"profile.db")
    for args in [
      ["alias","development","polish","optimize"],["alias","development","다듬어줘","optimize"],
      ["entity","development","project-raven","project.raven","project","repository"],
      ["entity","development","프로젝트레이븐","project.raven","project","repository"],
      ["entity","marketing","client-rose","company.rose","company","audience"],
      ["entity","marketing","고객사로즈","company.rose","company","audience"],
      ["entity","daily","person-rose","person.rose","person","message"],
      ["entity","daily","로즈","person.rose","person","message"],
    ]:subprocess.run([after,"context-profile",profile,*args],check=True)
    cases=[x for _,group in CASES for x in group];repeat=100
    base="".join(s+"\n" for _,s,_ in cases)*repeat
    events=[];n=0
    for _ in range(repeat):
      for d,group in CASES:
        events.append({"context":{"domain":d}})
        for _,s,_ in group:
          n+=1;events.append({"id":n,"text":s})
    payload="".join(json.dumps(e,ensure_ascii=False)+"\n" for e in events)
    result={}
    for name,cmd,data in [("before",[before,"semantic",db],base),("after",[after,"contextual",db,profile],payload)]:
      runs=[]
      for _ in range(5):
        start=time.perf_counter()
        p=subprocess.run(["/usr/bin/time","-l",*cmd],input=data,text=True,capture_output=True,check=True)
        ms=(time.perf_counter()-start)*1000
        rows=[json.loads(s) for s in p.stdout.splitlines()]
        rows=[r for r in rows if r["state"]!="context_bound"]
        assert len(rows)==len(cases)*repeat
        runs.append({"ms":ms,"rss_bytes":int(re.search(r"(\d+)\s+maximum resident set size",p.stderr)[1])})
      errors=[];correct={"ko":0,"en":0}
      for (lang,s,expected),row in zip(cases,rows):
        got=row.get("work",{}).get("type",row["state"])
        if got==expected:correct[lang]+=1
        else:errors.append({"lang":lang,"text":s,"expected":expected,"got":got})
        assert "request" not in row and row["model_calls"]==0,row
      result[name]={"correct":correct,"errors":errors,"median_ms":statistics.median(x["ms"] for x in runs),"median_rss_bytes":statistics.median(x["rss_bytes"] for x in runs),"runs":runs}
    print(json.dumps({"cases":len(cases),"requests_per_run":len(cases)*repeat,"context_events":len(CASES)*repeat,"results":result},ensure_ascii=False,indent=2))
if __name__=="__main__":main()

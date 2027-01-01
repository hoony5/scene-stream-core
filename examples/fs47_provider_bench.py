"""macOS paired real CLI provider routing, no model, synthetic bilingual fixtures."""
import argparse,json,statistics,subprocess,tempfile,time,math
CASES=[
("create a web page in VS Code",["vscode"]),
("create a web page in Visual Studio Code",["vscode"]),
("VSCode에서 웹 페이지 만들어줘",["vscode"]),
("VS Code에서 웹 페이지 만들어줘",["vscode"]),
("VS 코드로 웹 페이지 만들어줘",["vscode"]),
("브이에스코드에서 웹 페이지 만들어줘",["vscode"]),
("update the login screen design in Figma then implement it in VS Code",["figma","vscode"]),
("create a web page in Figma",["figma"]),
("create a web page in code",[None]),
("implement a web page in Visual Studio",[None]),
("create a web page in VSCodeX",None),
("create a web page in Figma VSCode",None),
]
def main():
 p=argparse.ArgumentParser();p.add_argument("before");p.add_argument("after");a=p.parse_args()
 with tempfile.TemporaryDirectory() as td:
  lex=td+"/lex.db";subprocess.run([a.before,"lexicon","seed",lex],check=True,stdout=subprocess.DEVNULL)
  batches={"before":[],"after":[]}
  for run in range(3):
   for mode,engine in ([("before",a.before),("after",a.after)] if run%2==0 else [("after",a.after),("before",a.before)]):
    with tempfile.TemporaryFile(mode="w+") as err:
     proc=subprocess.Popen(["/usr/bin/time","-l",engine,"contextual",lex,f"{td}/{mode}-{run}.db","--mission","on"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True,stderr=err)
     times=[];correct=0
     try:
      for i in range(24*len(CASES)):
       text,want=CASES[i%len(CASES)]
       t=time.perf_counter_ns();proc.stdin.write(json.dumps({"id":i+1,"text":text},ensure_ascii=False)+"\n");proc.stdin.flush()
       m=json.loads(proc.stdout.readline())["mission"];times.append((time.perf_counter_ns()-t)/1e6)
       got=[t["tool"]["provider"] for t in m["tasks"]] if m["state"]=="planned" else None
       assert m["model_calls"]==0 and m["execution"]=="unbound"
       correct+=got==want
     finally:
      proc.stdin.close();assert proc.wait(timeout=10)==0
     err.seek(0);rss=next(int(l.split()[0])/1048576 for l in err if "maximum resident set size" in l)
    batches[mode].append((correct,len(times),statistics.median(times),sorted(times)[math.ceil(.95*len(times))-1],rss))
  for mode,rows in batches.items():
   print(json.dumps({"mode":mode,"correct":sum(x[0] for x in rows),"n":sum(x[1] for x in rows),"p50_ms":statistics.median(x[2] for x in rows),"p95_ms":statistics.median(x[3] for x in rows),"peak_rss_mib":max(x[4] for x in rows)}),flush=True)
   if mode=="after":assert all(x[0]==x[1] for x in rows)
if __name__=="__main__":main()

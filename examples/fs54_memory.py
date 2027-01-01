"""Paired actual local SQLite/PG record-compact, paced synthetic metadata; no production DB."""
import argparse
import json
import os
import pathlib
import re
import subprocess
import tempfile
import time

def run(engine,db,hz,env):
    n=1000;ticks=hz*3;changed=10
    p=subprocess.Popen(["/usr/bin/time","-l",engine,"record-compact",db,"24","100000"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,env=env)
    def send(line):p.stdin.write(line+"\n");p.stdin.flush()
    send("1 "+" ".join(f"{i},0,1,0,0,0,10,10" for i in range(1,n+1)))
    time.sleep(.2);start=time.monotonic();miss=0
    for tick in range(1,ticks+1):
        due=start+tick/hz;time.sleep(max(0,due-time.monotonic()))
        send("P 1 "+" ".join(f"{i},0,1,0,{tick},0,10,10" for i in range(1,changed+1)))
        miss+=time.monotonic()>due+1/hz
    drain=time.monotonic();p.stdin.close();p.stdin=None
    stdout,stderr=p.communicate(timeout=20);drain=(time.monotonic()-drain)*1000
    assert p.returncode==0,(stdout,stderr)
    session=re.search(r"recording_session=(\d+)",stderr)[1]
    def query(*args):
        return json.loads(subprocess.check_output([engine,"query",db,*args],env=env))["rows"]
    sess=next(s for s in query("sessions","100") if str(s["id"])==session)
    assert sess["committed"]==n+ticks*changed and sess["summarized"]==ticks*changed and sess["pruned"]==0
    rows=query("roots",session,"","1000")
    assert len(rows)==n and sum(row["x"]==ticks for row in rows)==changed
    act=query("activity",session,"0","","100")
    assert sum(r["upserts"] for r in act)==n+ticks*changed
    rss=int(re.search(r"(\d+)\s+maximum resident set size",stderr)[1])/1048576
    return dict(hz=hz,committed=sess["committed"],summarized=sess["summarized"],producer_misses=miss,apply_p95_us=int(re.search(r"apply_p95_ns=(\d+)",stdout)[1])/1000,max_commit_us=int(re.search(r"max_commit_us: (\d+)",stderr)[1]),drain_ms=drain,rss_mib=rss)

def main():
    p=argparse.ArgumentParser()
    for k in ("before","after","pg_engine","pg_bin"):p.add_argument(k)
    a=p.parse_args()
    pg=pathlib.Path(a.pg_bin).resolve()
    with tempfile.TemporaryDirectory(prefix="ssf54-db-",dir="/tmp") as d:
        root=pathlib.Path(d);data=root/"data"
        subprocess.run([pg/"initdb","-D",data,"-A","trust","--no-locale"],check=True,stdout=subprocess.DEVNULL)
        subprocess.run([pg/"pg_ctl","-D",data,"-l",root/"pg.log","-o",f"-k {d} -c listen_addresses='' -p 55454","start","-w"],check=True,stdout=subprocess.DEVNULL)
        try:
            env=dict(os.environ,SCENE_PG_DSN=f"host={d} port=55454 dbname=postgres")
            for hz in (60,120):
                for name,engine,db in [("before-sqlite",a.before,str(root/f"before-{hz}.db")),("after-sqlite",a.after,str(root/f"after-{hz}.db")),("postgres",a.pg_engine,"pg:env")]:
                    print(json.dumps(dict(mode=name,**run(str(pathlib.Path(engine).resolve()),db,hz,env))),flush=True)
        finally:subprocess.run([pg/"pg_ctl","-D",data,"stop","-m","fast","-w"],check=True,stdout=subprocess.DEVNULL)
if __name__=="__main__":main()

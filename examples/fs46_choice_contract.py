"""macOS paired mission protocol fixture, NOT live-model quality or inference timing."""
import argparse,json,os,statistics,subprocess,tempfile,threading,time
from http.server import BaseHTTPRequestHandler,HTTPServer

CASES=[('selected',0,'suggested'),('abstain',-1,'abstained'),('http503',None,'unavailable'),('wrong_model',0,'unavailable'),('bad_index',9,'unavailable')]
MODEL='Qwen4-fixture'
class Handler(BaseHTTPRequestHandler):
    def log_message(self,*args): pass
    def do_POST(self):
        outer=json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        assert self.path=='/v1/chat/completions' and outer['model']==MODEL
        name,index,_=self.server.case
        self.send_response(503 if name=='http503' else 200)
        self.end_headers()
        self.wfile.write(json.dumps({'model':'wrong' if name=='wrong_model' else MODEL,'choices':[{'message':{'content':json.dumps({'index':index})}}]}).encode())

def main():
    p=argparse.ArgumentParser();p.add_argument('before_engine');p.add_argument('before_worker');p.add_argument('after_engine');p.add_argument('after_worker');a=p.parse_args()
    server=HTTPServer(('127.0.0.1',0),Handler);threading.Thread(target=server.serve_forever,daemon=True).start()
    env={**os.environ,'SCENE_CHOICE_ENDPOINT':f'http://127.0.0.1:{server.server_port}','SCENE_QWEN4_MODEL':MODEL}
    try:
        with tempfile.TemporaryDirectory() as td:
            dictionary=f"{td}/dict.db"
            subprocess.run([a.before_engine,"lexicon","seed",dictionary],check=True,stdout=subprocess.DEVNULL)
            for mode,engine,worker in [('before',a.before_engine,a.before_worker),('after',a.after_engine,a.after_worker)]:
                cmd=['/usr/bin/time','-l',engine,'contextual',dictionary,f'{td}/{mode}.db','--mission','on','--mission-model',worker]
                with tempfile.TemporaryFile(mode='w+') as err:
                    proc=subprocess.Popen(cmd,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=err,text=True,env=env)
                    times=[];correct=0;counts={}
                    try:
                        for i in range(50):
                            server.case=CASES[i%len(CASES)];name,_,expected=server.case
                            t=time.perf_counter_ns();proc.stdin.write(json.dumps({'id':i+1,'text':['make a dashboard','대시보드 만들어줘'][(i//5)%2]})+'\n');proc.stdin.flush()
                            result=json.loads(proc.stdout.readline())['mission'];times.append((time.perf_counter_ns()-t)/1e6)
                            assert result['state']=='clarify' and result['execution']=='unbound' and result['model_calls']==1
                            actual=result['advice']['state'];correct+=actual==expected;counts[name]=actual
                    finally:
                        proc.stdin.close();rc=proc.wait(timeout=10)
                        if rc:err.seek(0);raise RuntimeError(err.read())
                    err.seek(0);rss=next(int(line.split()[0])/1048576 for line in err if 'maximum resident set size' in line)
                print(json.dumps({'mode':mode,'n':len(times),'correct':correct,'p50_ms':statistics.median(times),'p95_ms':sorted(times)[47],'max_engine_rss_mib':rss,'states':counts}),flush=True)
                if mode=='after':assert correct==50
    finally:server.shutdown();server.server_close()
if __name__=='__main__':main()

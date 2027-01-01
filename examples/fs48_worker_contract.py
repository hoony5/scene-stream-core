"""Local HTTP contract test, no live inference. Native and legacy payloads."""
import json,os,pathlib,subprocess,sys,threading
from http.server import HTTPServer,BaseHTTPRequestHandler
class Handler(BaseHTTPRequestHandler):
 def log_message(self,*args):pass
 def do_POST(self):
  v=json.loads(self.rfile.read(int(self.headers["Content-Length"])))
  n=self.server.n;self.server.n+=1
  mission=n<6
  try:
   assert v["messages"][0]["role"]=="user" and v["response_format"]["json_schema"]["schema"]["properties"]["index"]["enum"]==[-1,0,1]
   if mission:
    assert v["model"]=="Qwen4-fixture" and "cache_prompt" not in v and v["reasoning_effort"]=="off"
    assert v["max_tokens"]==self.server.cap
   else:assert v["cache_prompt"] is False and v["max_tokens"]==32 and "model" not in v
  except AssertionError:self.server.invalid+=1
  self.send_response(503 if n==2 else 200);self.end_headers()
  answers=[{"index":0},{"index":-1},{"index":0},{"index":0},{"index":0,"unexpected":True},{"index":2},{"index":1}]
  self.wfile.write(json.dumps({"model":"wrong" if n==3 else "Qwen4-fixture","choices":[{"message":{"content":json.dumps(answers[n])}}]}).encode())
def main():
 if len(sys.argv)!=2:raise SystemExit("usage: fs48_worker_contract.py TOKEN_CAP")
 server=HTTPServer(("127.0.0.1",0),Handler);server.cap=int(sys.argv[1]);server.n=server.invalid=0
 threading.Thread(target=server.serve_forever,daemon=True).start()
 try:
  worker=pathlib.Path(__file__).with_name("local_choice_worker.py")
  base={"text":"make a dashboard","candidates":[{"area":"design"},{"area":"develop"}]}
  requests=[{**base,"schema":"scene.tool_choice.v1"}]*6+[base]
  p=subprocess.run([sys.executable,str(worker)],input="".join(json.dumps(v)+"\n" for v in requests),text=True,capture_output=True,timeout=10,check=True,env={**os.environ,"SCENE_CHOICE_ENDPOINT":f"http://127.0.0.1:{server.server_port}","SCENE_QWEN4_MODEL":"Qwen4-fixture","SCENE_QWEN4_MAX_TOKENS":str(server.cap)})
  actual=[json.loads(x) for x in p.stdout.splitlines()]
  expected=[{"index":0},{"index":None}]+[{"unavailable":True}]*4+[{"index":1}]
  assert actual==expected and server.n==7 and server.invalid==0,(actual,server.n,server.invalid)
  print("7/7 request and response contracts")
 finally:server.shutdown();server.server_close()
if __name__=="__main__":main()

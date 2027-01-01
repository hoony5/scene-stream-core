"""FS-31: transport contract tests; no external traffic."""
import json
import os
import pathlib
import subprocess
import sys
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

WORKER=pathlib.Path(__file__).resolve().parents[1]/"examples"/"decision_worker.py"
AXES={"who":["requester","other"],"when":["immediate","later"],"where":["app","browser"],"what":["file","report"],"how":[["IO","Read","Lookup"],["Think","Evaluate","Validate"]],"why":["quality","cost"]}

class Handler(BaseHTTPRequestHandler):
    def do_POST(self):
        request=json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.requests.append(request)
        answers={}
        for axis,q in request["questions"].items():
            probs={i:0.0 for i in q["criteria"]}
            probs["0"]=1.0
            answers[axis]={"choice":"0","probabilities":probs}
        if self.server.bad=="partial":
            answers.pop(next(iter(answers)))
        if self.server.bad=="distribution":
            next(iter(answers.values()))["probabilities"]["0"]=False
        if self.server.bad=="extra":
            answers["unrequested"]={}
        data=json.dumps({"answers":answers}).encode()
        self.send_response(200);self.send_header("Content-Length",str(len(data)));self.end_headers();self.wfile.write(data)
    def log_message(self,*args):pass

class Transport(unittest.TestCase):
    def setUp(self):
        self.server=ThreadingHTTPServer(("127.0.0.1",0),Handler)
        self.server.requests=[];self.server.bad=None
        self.thread=threading.Thread(target=self.server.serve_forever,daemon=True);self.thread.start()
        self.env={**os.environ,"SCENE_CHOICE_ENDPOINT":f"http://127.0.0.1:{self.server.server_port}","SCENE_DECISION_KIND":"jev","SCENE_DECISION_PARALLEL":"2"}
    def tearDown(self):
        self.server.shutdown();self.server.server_close();self.thread.join()
    def call(self,mode,questions=AXES):
        env={**self.env,"SCENE_JEV_TRANSPORT":mode}
        p=subprocess.run([sys.executable,str(WORKER)],input=json.dumps({"text":"synthetic test","questions":questions})+"\n",text=True,capture_output=True,env=env,timeout=5)
        self.assertEqual(p.returncode,0,p.stderr)
        return json.loads(p.stdout)
    def test_batch_one_request_and_parallel_four_same_choices(self):
        safe={k:v for k,v in AXES.items() if k not in ("who","why")}
        a=self.call("batch",safe)
        self.assertEqual(len(self.server.requests),1)
        self.assertEqual(set(self.server.requests[0]["questions"]),set(safe))
        self.server.requests.clear()
        b=self.call("parallel",safe)
        self.assertEqual(len(self.server.requests),4)
        self.assertEqual(set(a["answers"]),set(safe))
        for k in safe:
            self.assertEqual(a["answers"][k]["index"],b["answers"][k]["index"])
            self.assertEqual(a["answers"][k]["confidence"],1)
    def test_actor_or_purpose_retains_independent_path(self):
        a=self.call("batch")
        self.assertEqual(len(self.server.requests),6)
        self.assertEqual(set(a["answers"]),set(AXES))
    def test_malformed_batch_fails_closed_no_retry(self):
        for error in ("partial","distribution","extra"):
            self.server.bad=error;self.server.requests.clear()
            self.assertIn("error",self.call("batch",{"how":AXES["how"],"where":AXES["where"]}))
            self.assertEqual(len(self.server.requests),1)
    def test_bounds_no_request(self):
        self.assertIn("error",self.call("batch",{"how":list(range(5))}))
        self.assertEqual(self.server.requests,[])
    def test_remote_requires_explicit_consent_endpoint_and_key(self):
        for endpoint,allow,key in [
            ("https://api.typesafe.ai","0","dummy"),
            ("https://example.invalid","1","dummy"),
            ("https://api.typesafe.ai","1",""),
            ("http://127.0.0.1:8080","1","dummy"),
        ]:
            env={**self.env,"SCENE_DECISION_KIND":"jev-remote","SCENE_CHOICE_ENDPOINT":endpoint,"SCENE_ALLOW_REMOTE_JEV":allow,"TYPE_SAFE_JEV":key}
            p=subprocess.run([sys.executable,str(WORKER)],input="",text=True,capture_output=True,env=env,timeout=3)
            self.assertNotEqual(p.returncode,0)
            self.assertNotIn("dummy",p.stderr)
if __name__=="__main__":unittest.main()

"""FS-93 explicit read-only Codex app-server transport for fixed synthetic work."""
import json
import queue
import subprocess
import threading
import time

class Resident:
    def __init__(self,cli,root,models):
        self.root=root;self.models=tuple(models);self.threads={};self.pending=[];self.serial=0;self.closed=False;self.poisoned=False
        self.q=queue.Queue(maxsize=256)
        self.log=(root/"resident-events.jsonl").open("xb")
        self.err=(root/"resident-stderr.log").open("xb")
        self.process=None;self.reader=None
        try:
            self.process=subprocess.Popen([str(cli),"app-server","--listen","stdio://","-c",'model_reasoning_effort="low"'],cwd=root,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=self.err,creationflags=getattr(subprocess,"CREATE_NO_WINDOW",0))
            self.reader=threading.Thread(target=self._pump,daemon=True);self.reader.start()
            self._call("initialize",{"clientInfo":{"name":"scene-stream","version":"1.0.0"}},time.monotonic()+15)
            self._send({"jsonrpc":"2.0","method":"initialized"})
        except BaseException:
            self.close();raise
    def _pump(self):
        try:
            while True:
                raw=self.process.stdout.readline(262145)
                if not raw or len(raw)>262144:self.q.put(None,timeout=2);break
                self.q.put(raw,timeout=2)
        except (OSError,queue.Full):pass
    def _send(self,v):
        self.process.stdin.write((json.dumps(v,separators=(",",":"))+"\n").encode());self.process.stdin.flush()
    def _receive(self,deadline):
        remain=deadline-time.monotonic()
        if remain<=0:raise TimeoutError("resident deadline")
        try:raw=self.q.get(timeout=remain)
        except queue.Empty:raise TimeoutError("resident deadline") from None
        if raw is None:raise RuntimeError("resident disconnected")
        if self.log.tell()+len(raw)>8*1024*1024:raise ValueError("resident log bound")
        self.log.write(raw);self.log.flush();v=json.loads(raw)
        if "method" in v and "id" in v:
            self._send({"jsonrpc":"2.0","id":v["id"],"error":{"code":-32601,"message":"no tool approval permitted"}})
            raise ValueError("unexpected server request")
        return v
    def _call(self,method,params,deadline):
        self.serial+=1;rid=self.serial
        self._send({"jsonrpc":"2.0","id":rid,"method":method,"params":params})
        while True:
            v=self._receive(deadline)
            if v.get("id")==rid:
                if "error" in v:raise RuntimeError("resident request failed")
                return v["result"]
            if "id" in v:raise ValueError("unexpected response")
            if len(self.pending)>=256:raise ValueError("resident pending bound")
            self.pending.append(v)
    def turn(self,model,prompt):
        if self.closed or self.poisoned or model not in self.models:raise ValueError("resident session unavailable")
        start=time.monotonic();deadline=start+85
        try:
            tid,count=self.threads.get(model,(None,0))
            reused=tid is not None and count<4
            if not reused:
                self.pending.clear()
                r=self._call("thread/start",{"model":model,"cwd":str(self.root),"approvalPolicy":"never","sandbox":"read-only","ephemeral":True},min(deadline,time.monotonic()+25))
                if r.get("model")!=model:raise ValueError("resident model mismatch")
                tid=r["thread"]["id"];count=0
            self.threads[model]=(tid,count+1)
            self.pending.clear()
            r=self._call("turn/start",{"threadId":tid,"input":[{"type":"text","text":prompt}],"effort":"low","approvalPolicy":"never"},min(deadline,time.monotonic()+30))
            turnid=r["turn"]["id"];usage=None;messages=[]
            while True:
                v=self.pending.pop(0) if self.pending else self._receive(deadline)
                p=v.get("params",{});m=v.get("method")
                if p.get("threadId")!=tid or p.get("turnId",p.get("turn",{}).get("id"))!=turnid:continue
                if m in ("item/started","item/completed"):
                    item=p["item"];kind=item["type"]
                    if kind not in ("userMessage","agentMessage","reasoning"):raise ValueError("unapproved resident tool action")
                    if kind=="agentMessage" and m=="item/completed":messages.append(item["text"])
                elif m=="thread/tokenUsage/updated":usage=p["tokenUsage"]["last"]
                elif m=="turn/completed":
                    if p["turn"]["status"]!="completed":raise RuntimeError("resident turn failed")
                    break
            if len(messages)!=1 or not isinstance(messages[0],str) or not 0<len(messages[0].encode())<=8192 or not isinstance(usage,dict):raise ValueError("resident receipt")
            keys={"input_tokens":"inputTokens","cached_input_tokens":"cachedInputTokens","output_tokens":"outputTokens"}
            u={k:usage.get(v) for k,v in keys.items()}
            if any(type(x) is not int or x<0 for x in u.values()) or u["cached_input_tokens"]>u["input_tokens"]:raise ValueError("resident usage")
            return messages[0],{"model":model,"usage":u,"total_seconds":round(time.monotonic()-start,3),"thread_reused":reused,"transport":"app-server"}
        except BaseException:
            self.poisoned=True;self.close();raise
    def close(self):
        if self.closed:return
        self.closed=True
        if self.process is not None:
            try:self.process.stdin.close()
            except OSError:pass
            try:self.process.wait(timeout=4)
            except subprocess.TimeoutExpired:
                self.process.terminate()
                try:self.process.wait(timeout=2)
                except subprocess.TimeoutExpired:self.process.kill();self.process.wait(timeout=2)
            if self.reader:self.reader.join(1)
            if not self.reader or not self.reader.is_alive():self.process.stdout.close()
        self.log.close();self.err.close()

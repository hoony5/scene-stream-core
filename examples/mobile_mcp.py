"""FS-19 candidate: local stdio MCP adapter, explicit device and app scope.
Discovery is safe to run without a connected device. No arbitrary tool execution.
"""
import argparse
import json
import os
import subprocess
import threading
import queue
import re
import time
from collections import Counter

class Mobile:
    def __init__(self,server):
        self.proc=subprocess.Popen([server],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,
                                   env={**os.environ,"MOBILEMCP_DISABLE_TELEMETRY":"1","DO_NOT_TRACK":"1"})
        self.q=queue.Queue(maxsize=4)
        self.seq=0
        def read():
            while True:
                line=self.proc.stdout.readline(1_000_001)
                if not line or len(line)>1_000_000:
                    self.q.put(None);return
                self.q.put(line)
        threading.Thread(target=read,daemon=True).start()
    def __enter__(self):
        try:
            self.rpc("initialize",{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"scene-stream","version":"0.1.0"}})
            self.send({"jsonrpc":"2.0","method":"notifications/initialized"})
            self.tools={t["name"] for t in self.rpc("tools/list",{})["tools"]}
            return self
        except BaseException:
            self.__exit__()
            raise
    def __exit__(self,*_):
        self.proc.terminate()
        try:self.proc.wait(timeout=3)
        except subprocess.TimeoutExpired:
            self.proc.kill();self.proc.wait()
    def send(self,message):
        self.proc.stdin.write(json.dumps(message).encode()+b"\n");self.proc.stdin.flush()
    def rpc(self,method,params):
        self.seq+=1
        self.send({"jsonrpc":"2.0","id":self.seq,"method":method,"params":params})
        for _ in range(16):
            line=self.q.get(timeout=25)
            if line is None:raise RuntimeError("MCP disconnected or oversized result")
            result=json.loads(line)
            if result.get("id")!=self.seq:
                if "id" in result:raise RuntimeError("unexpected MCP response")
                continue
            if "error" in result:raise RuntimeError("MCP request failed")
            return result["result"]
        raise RuntimeError("MCP notification limit")
    def tool(self,name,args):
        if name not in self.tools or name not in ("mobile_list_available_devices","mobile_get_foreground_app","mobile_list_elements_on_screen"):
            raise ValueError("unregistered mobile read")
        r=self.rpc("tools/call",{"name":name,"arguments":args})
        if r.get("isError"): raise RuntimeError("MCP tool error")
        content=r.get("content",[])
        if len(content)!=1 or content[0].get("type")!="text":raise ValueError("unexpected result format")
        return content[0]["text"]
    def elements(self,device,app):
        if not re.fullmatch(r"[A-Za-z0-9_.-]{1,160}",app):raise ValueError("app ID")
        def verify():
            current=self.tool("mobile_get_foreground_app",{"device":device})
            if f"({app})" not in current:raise RuntimeError("selected app is not foreground")
        verify()
        result=self.tool("mobile_list_elements_on_screen",{"device":device,"format":"json"})
        verify()
        prefix="Found these elements on screen: "
        if not result.startswith(prefix):raise ValueError("unexpected Mobile MCP element response")
        return json.loads(result[len(prefix):])
class Snapshot:
    """Flat observations only. MCP refs are snapshot-local, never stable IDs."""
    def __init__(self,scope):
        if not 2**32<=scope<2**63 or scope%(2**32):raise ValueError("scope must use a distinct nonzero high word")
        self.scope=scope;self.serial=1;self.live={}
    def line(self,elements):
        if not isinstance(elements,list) or len(elements)>2048:raise ValueError("element limit")
        keys=[tuple(v if isinstance(v,str) else "" for v in (e.get("type"),e.get("identifier"))) for e in elements]
        counts=Counter(k for k in keys if all(isinstance(v,str) and v for v in k))
        nodes=[f"{self.scope+1},0,0,0,0,0,0,0"]
        live={}
        for e,key in zip(elements,keys):
            stable=key if counts[key]==1 else None
            if stable in self.live:oid=self.live[stable]
            else:
                self.serial+=1
                if self.serial>=2**32:raise ValueError("node ID exhausted")
                oid=self.scope+self.serial
            if stable:live[stable]=oid
            rect=e["coordinates"]
            bounds=[rect[k] for k in ("x","y","width","height")]
            if any(type(v) is not int or not -2**31<=v<2**31 for v in bounds) or min(bounds[2:])<0:raise ValueError("invalid bounds")
            flags=sum(int(e.get(k)==v)*bit for k,v,bit in (("focused",True,1),("selected",True,2),("checked",True,4),("enabled",False,8)))
            nodes.append(",".join(map(str,[oid,self.scope+1,1,flags,*bounds])))
        self.live=live
        return str(self.scope)+" "+" ".join(nodes)

def main():
    p=argparse.ArgumentParser()
    p.add_argument("--server",required=True)
    p.add_argument("--device")
    p.add_argument("--app")
    p.add_argument("--scope",type=int,help="Explicit reserved scope for metadata stream")
    p.add_argument("--poll-ms",type=int,default=1000)
    p.add_argument("--samples",type=int,default=1)
    a=p.parse_args()
    if bool(a.device)!=bool(a.app):p.error("device and app required together")
    if a.scope is not None and (not a.device or not 250<=a.poll_ms<=60000 or not 1<=a.samples<=3600):p.error("bounded scope, device and polling required")
    with Mobile(a.server) as m:
        if a.device:
            if a.scope is None:
                p.error("device observation requires a reserved --scope; raw screen text is not output")
            snap=Snapshot(a.scope)
            for i in range(a.samples):
                print(snap.line(m.elements(a.device,a.app)),flush=True)
                if i+1<a.samples:time.sleep(a.poll_ms/1000)
        else:
            print(m.tool("mobile_list_available_devices",{}))
if __name__=="__main__":main()

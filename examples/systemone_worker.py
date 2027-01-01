#!/usr/bin/env python3
"""Persistent SystemOne adapter for local Kev/Plumb-compatible serving. No model installed by this script."""
import json,sys,urllib.request,urllib.parse,math
if len(sys.argv)!=3:
    raise SystemExit("systemone_worker.py http://127.0.0.1:PORT MODEL")
url=urllib.parse.urlsplit(sys.argv[1])
if url.scheme!="http" or url.hostname not in ("127.0.0.1","::1","localhost") or url.username or url.password or not url.port or url.path not in ("","/") or url.query or url.fragment:
    raise SystemExit("explicit loopback HTTP endpoint required")
class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self,*args,**kwargs): return None
opener=urllib.request.build_opener(urllib.request.ProxyHandler({}),NoRedirect())
for line in sys.stdin:
    try:
        item=json.loads(line);options=item["options"]
        if not 2<=len(options)<=4 or len(set(options))!=len(options):raise ValueError("candidate count")
        payload={"model":sys.argv[2],"state":item["request"],"questions":{"q":{"type":"choice","instructions":item["question"],"criteria":{k:None for k in options}}}}
        req=urllib.request.Request(sys.argv[1].rstrip("/")+"/v1/systemone",data=json.dumps(payload).encode(),headers={"Content-Type":"application/json","Authorization":"Bearer local"},method="POST")
        with opener.open(req,timeout=25) as response:
            raw=response.read(1_000_001)
        if len(raw)>1_000_000:raise ValueError("oversize")
        a=json.loads(raw)["answers"]["q"];choice=a["choice"];probs=a["probabilities"]
        if set(probs)!=set(options) or choice not in options or any(not isinstance(p,(int,float)) or not math.isfinite(p) or not 0<=p<=1 for p in probs.values()) or abs(sum(probs.values())-1)>0.02 or probs[choice]!=max(probs.values()):raise ValueError("invalid probability distribution")
        print(json.dumps({"choice":choice,"confidence":probs[choice]}),flush=True)
    except Exception as e:
        print(json.dumps({"error":type(e).__name__}),flush=True)

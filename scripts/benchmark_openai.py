"""Paired, synthetic OpenAI scene metadata selection benchmark (no actions).
Python standard library only; API use requires --live and OPENAI_API_KEY.
"""
import argparse
from contextlib import closing
from decimal import Decimal
import hashlib
import json
import os
from pathlib import Path
import random
import sqlite3
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

MODEL = "gpt-5.6-luna"
RATES = {"input": "0.20", "cached": "0.02", "output": "1.20", "cache_write": "0.25"}
PRICE_SOURCE = "https://developers.openai.com/api/docs/models/gpt-5.6-luna"
PRICE_DATE = "2026-12-30"
MAX_OUTPUT = 128
NODES = 120
DENSITIES = (1, 10, 100)
REPEATS = 4
SEED = 20261230
INSTRUCTIONS = (
    "Select exactly one of the four candidate IDs, using the named criterion. "
    "Rows are [id,x]. prior contains the previous x for each candidate. "
    "For full encoding use current rows. For patch encoding, omitted candidates "
    "retain their prior x; supplied rows replace x; no deletions or new nodes occur. "
    "Resolve ties by the smallest numeric ID. Return only the selected ID in the schema."
)

def dump(obj):
    return json.dumps(obj, separators=(",", ":"), sort_keys=True, ensure_ascii=True)

def make_case(density, rep):
    rng = random.Random(SEED + density * 100 + rep)
    prior = dict(enumerate(rng.sample(range(-500, 501), NODES), 1))
    changed = sorted(rng.sample(list(prior), max(1, NODES * density // 100)))
    current = prior.copy()
    for i in changed:
        current[i] += rng.choice([v for v in range(-60, 61) if v])
    select = [rng.choice(changed)]
    select += rng.sample([i for i in prior if i not in select], 3)
    candidates = sorted(select)
    criterion = ("largest signed increase in x", "smallest absolute distance of current x from target",
                 "largest current x", "largest signed increase in x")[rep]
    target = rng.randint(-400, 400)
    # Independent expected answer from the fixture, never from model output.
    if rep in (0, 3):
        key = lambda i: (-(current[i] - prior[i]), i)
    elif rep == 1:
        key = lambda i: (abs(current[i] - target), i)
    else:
        key = lambda i: (-current[i], i)
    expected = min(candidates, key=key)
    return prior, current, changed, candidates, criterion, target, expected

def engine_trace(engine, root, label, prior, current, changed, mode):
    def line(values, ids, prefix):
        return prefix + " ".join(f"{i},0,1,0,{values[i]},0,10,10" for i in ids)
    payload = (line(prior, sorted(prior), "1 ") + "\n" +
               line(current, sorted(prior) if mode == "full" else changed,
                    "1 " if mode == "full" else "P 1 ") + "\n").encode("ascii")
    db = root / (label + "-" + mode + ".sqlite")
    start = time.perf_counter()
    proc = subprocess.run([str(engine), "record", str(db)], input=payload,
                          capture_output=True, timeout=30)
    if proc.returncode:
        raise RuntimeError("scene recorder failed")
    with closing(sqlite3.connect(db)) as c:
        nodes = c.execute("SELECT node,x,present,y,w,h,role,flags FROM nodes ORDER BY node").fetchall()
        events = c.execute("SELECT node,x FROM events ORDER BY seq").fetchall()
        sessions = c.execute("SELECT committed,ended_ms IS NOT NULL FROM sessions").fetchall()
    expected_nodes = [(f"{i:016x}", x, 1, 0, 10, 10, 1, 0) for i, x in sorted(current.items())]
    initial = sorted((int(i, 16), x) for i, x in events[:NODES])
    updates = sorted((int(i, 16), x) for i, x in events[NODES:])
    if (nodes != expected_nodes or initial != sorted(prior.items()) or
        updates != [(i, current[i]) for i in changed] or
        sessions != [(NODES + len(changed), 1)]):
        raise RuntimeError("independent scene projection or event-conservation check failed")
    return {"current": [(int(n[0],16), n[1]) for n in nodes],
            "prior": initial, "updates": updates, "bytes": len(payload),
            "wall_ms": round((time.perf_counter()-start)*1000, 3),
            "projection_sha256": hashlib.sha256(dump(nodes).encode()).hexdigest()}

def make_request(trace, mode, candidates, criterion, target):
    prior = [[i,x] for i,x in trace["prior"] if i in candidates]
    rows = trace["current"] if mode == "full" else trace["updates"]
    data = {"encoding": mode, "candidate_ids": candidates, "criterion": criterion,
            "target": target, "prior": prior, "current": rows}
    return {"model": MODEL, "store": False, "service_tier": "default",
            "reasoning": {"effort": "none"}, "max_output_tokens": MAX_OUTPUT,
            "instructions": INSTRUCTIONS, "input": dump(data),
            "text": {"format": {"type": "json_schema", "name": "candidate",
                     "strict": True, "schema": {"type": "object",
                     "properties": {"selected_id": {"type": "integer", "enum": candidates}},
                     "required": ["selected_id"], "additionalProperties": False}}}}

def cost(usage):
    i, o = usage["input_tokens"], usage["output_tokens"]
    if type(i) is not int or type(o) is not int or i<0 or o<0:
        raise ValueError("invalid token usage")
    det = usage.get("input_tokens_details") or {}
    cached = det.get("cached_tokens", 0)
    writes = det.get("cache_write_tokens_details") or {}
    # No explicit cache writes requested; account for either documented duration if returned.
    written = sum(int(writes.get(k, 0)) for k in ("ttl_30m_tokens","ttl_12h_tokens"))
    if not (0 <= cached <= i and 0 <= written <= i-cached):
        raise ValueError("invalid token accounting")
    return (Decimal(i-cached-written)*Decimal(RATES["input"]) +
            Decimal(cached)*Decimal(RATES["cached"]) +
            Decimal(written)*Decimal(RATES["cache_write"]) +
            Decimal(o)*Decimal(RATES["output"]))/Decimal(1_000_000)

def invoke(request, expected):
    t = time.perf_counter()
    # No retries, no fallback, no external tool or action. Never log headers or raw errors.
    req = urllib.request.Request("https://api.openai.com/v1/responses",
        data=dump(request).encode(), headers={"Authorization":"Bearer "+os.environ["OPENAI_API_KEY"],
        "Content-Type":"application/json"}, method="POST")
    try:
        with urllib.request.urlopen(req, timeout=45) as f:
            raw = json.load(f)
    except urllib.error.HTTPError as exc:
        try:
            code = json.loads(exc.read()).get("error",{}).get("code")
        except (ValueError, OSError):
            code = None
        # Only a short API error code, not an account ID or server message.
        code = code if isinstance(code,str) and code.isascii() and code.replace("_","").isalnum() and len(code)<64 else None
        return {"status":"http_error","http_status":exc.code,"error_code":code,
                "success":False,"usage":None,"cost_usd":None,"wall_ms":round((time.perf_counter()-t)*1000,3)}
    except (OSError, ValueError) as exc:
        return {"status":"transport_or_decode_error","error_type":type(exc).__name__,
                "success":False,"usage":None,"cost_usd":None,"wall_ms":round((time.perf_counter()-t)*1000,3)}
    usage = raw.get("usage")
    try:
        measured_cost = str(cost(usage)) if usage is not None else None
    except (ValueError, TypeError, KeyError, ArithmeticError):
        usage, measured_cost = None, None
    selected = None
    try:
        parts = [p["text"] for item in raw.get("output",[]) if item.get("type")=="message"
                 for p in item.get("content",[]) if p.get("type")=="output_text"]
        value = json.loads("".join(parts))
        if isinstance(value,dict) and set(value)=={"selected_id"} and type(value["selected_id"]) is int:
            selected = value["selected_id"]
    except (ValueError, KeyError, TypeError):
        pass
    return {"status":raw.get("status"), "response_model":raw.get("model"),
            "success":raw.get("status")=="completed" and selected==expected and
                      raw.get("model")==MODEL,
            "selected_id":selected, "usage":usage,
            "cost_usd":measured_cost,
            "wall_ms":round((time.perf_counter()-t)*1000,3)}

def aggregate(rows):
    result={}
    for mode in ("full","patch"):
        r=[x for x in rows if x["mode"]==mode]
        measured=[x for x in r if x.get("usage") is not None]
        result[mode]={"attempted":len(r),"successes":sum(x["success"] for x in r),
          "usage_available":len(measured),
          "input_tokens":sum(x["usage"]["input_tokens"] for x in measured) if measured else None,
          "output_tokens":sum(x["usage"]["output_tokens"] for x in measured) if measured else None,
          "cached_tokens":sum((x["usage"].get("input_tokens_details") or {}).get("cached_tokens",0) for x in measured) if measured else None,
          "unmeasured_attempts":len(r)-len(measured),
          "estimated_cost_usd":str(sum((Decimal(x["cost_usd"]) for x in measured),Decimal(0))) if measured else None,
          "estimated_cost_per_success_usd":str(sum((Decimal(x["cost_usd"]) for x in measured),Decimal(0))/sum(x["success"] for x in r)) if r and len(measured)==len(r) and any(x["success"] for x in r) else None}
    return result

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("engine",type=Path)
    p.add_argument("--output",type=Path,required=True)
    p.add_argument("--live",action="store_true")
    a=p.parse_args()
    if a.live and not os.environ.get("OPENAI_API_KEY"):
        p.error("configure OPENAI_API_KEY in the process environment")
    engine=a.engine.resolve(strict=True)
    report={"model_requested":MODEL, "price_date":PRICE_DATE,"price_source":PRICE_SOURCE,
            "standard_usd_per_million":RATES,"seed":SEED,"nodes":NODES,
            "densities":DENSITIES,"pairs_planned":len(DENSITIES)*REPEATS,
            "max_output_tokens":MAX_OUTPUT,"live":a.live,"cases":[],"rows":[]}
    requests=[]
    with tempfile.TemporaryDirectory(prefix="scene-openai-") as folder:
        root=Path(folder)
        for density in DENSITIES:
            for rep in range(REPEATS):
                prior,current,changed,candidates,criterion,target,expected=make_case(density,rep)
                label=f"{density}-{rep}"
                trace={m:engine_trace(engine,root,label,prior,current,changed,m) for m in ("full","patch")}
                if trace["full"]["projection_sha256"]!=trace["patch"]["projection_sha256"]:
                    raise RuntimeError("paired projection mismatch")
                case={"case_id":label,"density_percent":density,"rep":rep,"candidate_ids":candidates,
                      "criterion":criterion,"target":target,"expected_id":expected,
                      "changed_nodes":len(changed),"projection_sha256":trace["full"]["projection_sha256"],
                      "engine_input_bytes":{m:trace[m]["bytes"] for m in trace}}
                case["serialized_request_bytes"]={}
                report["cases"].append(case)
                order=("full","patch") if rep%2==0 else ("patch","full")
                for mode in order:
                    req=make_request(trace[mode],mode,candidates,criterion,target)
                    case["serialized_request_bytes"][mode]=len(dump(req).encode())
                    requests.append((label,mode,req,expected))
    # Conservative local guard: ASCII serialized bytes + extra framing allowance, max output.
    # Not a provider spending cap. Abort before any call if the configured experiment grows.
    upper=sum((Decimal(len(dump(req).encode())+2048)*Decimal(RATES["cache_write"])+
               Decimal(MAX_OUTPUT)*Decimal(RATES["output"]))/Decimal(1_000_000)
              for _,_,req,_ in requests)
    report["conservative_planned_cost_usd"]=str(upper)
    if upper>Decimal("0.25"):
        raise RuntimeError("planned request budget exceeds $0.25 guard")
    report["planned_calls"]=len(requests)
    report["abort_reason"]=None
    # Record each attempt immediately; no overwrite of existing report.
    with a.output.open("x",encoding="utf-8") as f:
        def checkpoint():
            report["summary"]=aggregate(report["rows"])
            report["attempted_calls"]=len(report["rows"])
            report["summary_by_density"]={str(d):aggregate([x for x in report["rows"] if x["case_id"].startswith(str(d)+"-")]) for d in DENSITIES}
            report["pair_count_measured"]=sum(sum(x["case_id"]==c["case_id"] and x.get("usage") is not None for x in report["rows"])==2 for c in report["cases"])
            report["pair_count_complete"]=sum(sum(x["case_id"]==c["case_id"] for x in report["rows"])==2 for c in report["cases"])
            f.seek(0); json.dump(report,f,indent=2); f.write("\n"); f.truncate(); f.flush()
        checkpoint()
        if a.live:
            for label,mode,req,expected in requests:
                row={"case_id":label,"mode":mode,"request_bytes":len(dump(req).encode())}
                row.update(invoke(req,expected))
                report["rows"].append(row)
                checkpoint()
                print(label,mode,row["status"],"success",row["success"],flush=True)
                if row["usage"] is None or row.get("response_model")!=MODEL:
                    report["abort_reason"]="unmeasured request or unexpected model; no retry"
                    checkpoint()
                    break
    print(json.dumps(report["summary"]),flush=True)
    print("planned",report["planned_calls"],"attempted",report["attempted_calls"],"pairs",report["pair_count_complete"],"budget guard",upper,flush=True)
    return 2 if a.live and (report["abort_reason"] is not None or report["pair_count_measured"] != report["pairs_planned"]) else 0

if __name__=="__main__":
    raise SystemExit(main())

"""FS-102 opt-in local ontology semantic reference; never dispatches."""
import argparse
import hashlib
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile

from projection_binding import PinnedExecutable, unique_object

STATUSES = {"RESOLVED_CANDIDATE", "UNSUPPORTED", "AMBIGUOUS", "CONTEXT_MISMATCH", "UNBOUND"}


def canonical(value):
    # This bounded wire uses ASCII field names and string-valued context only.
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"), allow_nan=False).encode("utf-8")


def digest(value):
    return hashlib.sha256(canonical(value)).hexdigest()


def read_pin(path):
    p = pathlib.Path(path)
    if not p.is_absolute() or p.is_symlink() or not p.is_file() or p.stat().st_size > 4096:
        raise ValueError("absolute pin file required")
    return json.loads(p.read_text(encoding="utf-8-sig"), object_pairs_hook=unique_object)


def valid_pin(pin, work=False):
    keys = {"id", "version", "digest", "catalogDigest"} if not work else {"id", "version", "digest", "registryDigest", "styleDigest", "intentDigest"}
    if not isinstance(pin,dict) or set(pin)!=keys or any(not isinstance(v,str) or not v or len(v)>128 for v in pin.values()):
        raise ValueError("invalid ontology pin")
    if any(not re.fullmatch(r"[0-9a-f]{64}",v) for k,v in pin.items() if k.endswith("Digest") or k=="digest"):
        raise ValueError("invalid ontology digest")
    return dict(pin)


def review_input(text, ref, scope, context):
    if not isinstance(text,str) or not text.strip() or len(text.encode("utf-8"))>4096:
        raise ValueError("final input bound")
    if not isinstance(ref,str) or not re.fullmatch(r"[A-Za-z0-9_.:-]{1,128}",ref):
        raise ValueError("source reference")
    if not isinstance(context,dict) or len(context)>8 or any(not isinstance(k,str) or not k.isascii() or not isinstance(v,str) or not v or len(v.encode("utf-8"))>256 for k,v in context.items()):
        raise ValueError("explicit context bound")
    return {"text":text,"scope":scope,"source":{"kind":"user","ref":ref},"context":context}


def validate_review(value, rc, inp, registry, work_pin=None):
    schema = "agent-ontology.work-communication-interpretation.v1" if work_pin else "agent-ontology.communication-interpretation.v1"
    source = {**inp["source"],"digest":hashlib.sha256(inp["text"].encode("utf-8")).hexdigest()}
    fields={"schema","requestDigest","source","status","candidates","interpretationMethod",
            "rawRequestIncluded","userIntentVerified","bindingVerified","executionAuthorized"}
    fields.update({"pin","utteranceId","messages"} if work_pin else {"registry","message"})
    method="exact_personal_utterance_with_explicit_context" if work_pin else "exact_alias_with_explicit_context"
    if not isinstance(value,dict) or set(value)!=fields or value.get("schema")!=schema or value.get("interpretationMethod")!=method or value.get("requestDigest")!=digest(inp) or value.get("source")!=source:
        raise ValueError("ontology response identity mismatch")
    if value.get("pin" if work_pin else "registry")!=(work_pin or registry):
        raise ValueError("ontology response pin mismatch")
    if any(value.get(k) is not False for k in ("executionAuthorized","userIntentVerified","bindingVerified","rawRequestIncluded")):
        raise ValueError("ontology response authority violation")
    status=value.get("status")
    if not isinstance(status,str) or status not in STATUSES or rc!=(0 if status=="RESOLVED_CANDIDATE" else 2):
        raise ValueError("ontology outcome mismatch")
    candidates=value.get("candidates")
    if not isinstance(candidates,list) or len(candidates)>64 or any(not isinstance(x,dict) for x in candidates):
        raise ValueError("ontology candidates bound")
    messages=value.get("messages") if work_pin else ([value["message"]] if value.get("message") is not None else [])
    if not isinstance(messages,list) or (bool(messages)!=(status=="RESOLVED_CANDIDATE")):
        raise ValueError("ontology message mismatch")
    for msg in messages:
        if not isinstance(msg,dict) or msg.get("schema")!="agent-ontology.semantic-message.v1" or msg.get("authority")!="semantic_reference_only" or msg.get("scope")!=inp["scope"] or msg.get("registry")!=registry or msg.get("source")!=source or msg.get("executionAuthorized") is not False:
            raise ValueError("ontology message scope or authority mismatch")
    return {"schema":"scene-stream.ontology-review.v1","status":status,"interpretation":value,
            "execution_authorized":False,"model_requests":0}


class OntologyBridge(PinnedExecutable):
    def __init__(self, executable, sha256, registry, scratch, work_pin=None, namespace="scene.stream", scope_slice="development"):
        super().__init__(executable,sha256)
        self.registry=valid_pin(registry)
        self.work_pin=valid_pin(work_pin,True) if work_pin is not None else None
        if self.work_pin and self.work_pin["registryDigest"]!=self.registry["digest"]:
            raise ValueError("work-map registry mismatch")
        p=pathlib.Path(scratch)
        if not p.is_absolute() or p.is_symlink() or not p.is_dir():raise ValueError("absolute private scratch required")
        self.scratch=p.resolve(strict=True)
        self.verify_scratch()
        if not re.fullmatch(r"[a-z][a-z0-9.-]{0,79}",namespace) or not re.fullmatch(r"[A-Za-z0-9_.:-]{1,128}",scope_slice):
            raise ValueError("ontology scope")
        self.scope={"namespace":namespace,"slice":scope_slice}
        _, activation=self.invoke(["activation-status"])
        if activation.get("mode") not in ("REVIEW_ONLY","ACTIVE") or any(activation.get(k) is not False for k in ("executionAuthorized","productWritesAuthorized","providerCallsAuthorized")):
            raise ValueError("ontology review not admitted")
        _, description=self.invoke(["communication-catalog","--view","summary"])
        if description.get("pin")!=self.registry or description.get("executionAuthorized") is not False:
            raise ValueError("ontology registry changed")
        if self.work_pin:
            _, description=self.invoke(["communication-catalog","--view","work-map"],max_bytes=262144)
            if description.get("pin")!=self.work_pin or description.get("executionAuthorized") is not False:
                raise ValueError("ontology work-map changed")

    def verify_scratch(self):
        marker=self.scratch/"scope.marker"
        if self.scratch.is_symlink() or not marker.is_file() or marker.is_symlink() or marker.stat().st_size>64 or marker.read_bytes()!=b"scene-ontology-review-v1\n":
            raise ValueError("private scratch marker required")

    def invoke(self,args,max_bytes=65536,review=False):
        self.verify_binary()
        try:
            proc=subprocess.run([str(self.executable),*args],stdin=subprocess.DEVNULL,capture_output=True,timeout=5,
                                creationflags=getattr(subprocess,"CREATE_NO_WINDOW",0))
        except (OSError,subprocess.TimeoutExpired) as exc:
            raise RuntimeError("ontology review unavailable") from exc
        if proc.returncode not in ((0,2) if review else (0,)) or not 0<len(proc.stdout)<=max_bytes:
            raise RuntimeError("ontology review rejected")
        payload=json.loads(proc.stdout,object_pairs_hook=unique_object)
        if not isinstance(payload,dict):raise ValueError("ontology reply required")
        return proc.returncode,payload

    def review(self,text,source_ref,context=None):
        inp=review_input(text,source_ref,self.scope,{} if context is None else context)
        request={"schema":"agent-ontology.communication-request.v1","registry":self.registry,
                 "action":"work-interpret" if self.work_pin else "interpret",
                 "input":{"mapDigest":self.work_pin["digest"],"input":inp} if self.work_pin else inp}
        raw=canonical(request)
        if len(raw)>8192:raise ValueError("ontology request bound")
        # Explicit private parent; child is exited/reaped before temporary file cleanup.
        self.verify_scratch()
        with tempfile.TemporaryDirectory(prefix="review-",dir=self.scratch) as name:
            path=pathlib.Path(name)/"request.json"
            fd=os.open(path,os.O_WRONLY|os.O_CREAT|os.O_EXCL,0o600)
            with os.fdopen(fd,"wb") as stream:stream.write(raw)
            rc,value=self.invoke(["communication-review","--request",str(path),"--request-digest",hashlib.sha256(raw).hexdigest()],review=True)
        return validate_review(value,rc,inp,self.registry,self.work_pin)


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ontology",required=True)
    parser.add_argument("--sha256",required=True)
    parser.add_argument("--registry-pin",required=True)
    parser.add_argument("--scratch",required=True)
    parser.add_argument("--work-map-pin")
    parser.add_argument("--namespace",default="scene.stream")
    parser.add_argument("--slice",default="development")
    args=parser.parse_args()
    try:
        raw=sys.stdin.buffer.read(8193)
        if len(raw)>8192:raise ValueError("input bound")
        value=json.loads(raw,object_pairs_hook=unique_object)
        if not isinstance(value,dict) or not {"text","source_ref"}<=set(value) or set(value)-{"text","source_ref","context"}:
            raise ValueError("review request")
        review=OntologyBridge(args.ontology,args.sha256,read_pin(args.registry_pin),args.scratch,
                              read_pin(args.work_map_pin) if args.work_map_pin else None,args.namespace,args.slice)
        print(json.dumps(review.review(value["text"],value["source_ref"],value.get("context")),ensure_ascii=True,separators=(",",":")))
    except (OSError,ValueError,RuntimeError,RecursionError):
        print('{"error":"ontology_review_unavailable"}',file=sys.stderr)
        return 2
    return 0


if __name__=="__main__":
    raise SystemExit(main())

"""FS-44 explicit mission executor and local status TTS; no implicit tool discovery.
The embedding caller supplies authorized typed handlers. WAV rendering is opt-in.
No microphone/playback unless the caller explicitly supplies a playback function.
"""
import concurrent.futures
import json
import re
import pathlib
import queue
import subprocess
import threading
import time
import wave
import os
from job_space import Job
from owned_playback import OwnedPlayback

class StatusTTS:
    def __init__(self, router, binary, model, directory, playback=None):
        self.router=router
        self.binary=str(pathlib.Path(binary).resolve(strict=True))
        self.model=str(pathlib.Path(model).resolve(strict=True))
        self.directory=pathlib.Path(directory).resolve()
        self.directory.mkdir(parents=True,exist_ok=True)
        self.playback=playback
        self.job=Job("tts")
        self.published=None
        self.queue=queue.Queue(maxsize=1)
        self.last=None;self.error=None;self.n=0;self.skipped=0;self.closed=False
        self.worker=threading.Thread(target=self._work,daemon=True);self.worker.start()
    def submit(self,snapshot):
        text=snapshot.get("speech")
        if self.closed or not text:return
        if not isinstance(text,str) or len(text.encode())>512:raise ValueError("status text")
        try:self.queue.put_nowait(text)
        except queue.Full:
            try:self.queue.get_nowait();self.queue.task_done()
            except queue.Empty:pass
            self.queue.put_nowait(text)
    def _work(self):
        while True:
            text=self.queue.get()
            try:
                if text is None:return
                self.n+=1;path=self.job.path/"status.wav"
                path.unlink(missing_ok=True)
                process=subprocess.Popen([self.binary,"--backend","supertonic","-m",self.model,"--tts",text,"-l","ko","--voice","F2","--tts-steps","8","--tts-output",str(path)],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,pass_fds=(self.job.fd,))
                try:
                    self.job.attach_child(process.pid)
                    if process.wait(timeout=60)!=0:raise RuntimeError("TTS failed")
                finally:
                    if process.poll() is None:process.kill();process.wait()
                path.chmod(0o600)
                if path.stat().st_size>8*1024*1024:raise ValueError("status audio bound")
                with wave.open(str(path),"rb") as w:
                    if w.getnframes()<=0:raise ValueError("empty status audio")
                self.last=path
                if isinstance(self.playback, OwnedPlayback):
                    if self.playback.play(self.router,path) is None:self.skipped+=1
                elif self.playback is not None:
                    token=time.monotonic_ns()
                    try:self.router.event(op="audio_begin",token=token)
                    except RuntimeError:
                        # Active input wins. Keep the generated WAV rather than interrupting it.
                        self.skipped+=1
                    else:
                        try:self.playback(path)
                        finally:
                            time.sleep(.2) # bounded tail guard, not acoustic echo cancellation
                            self.router.event(op="audio_end",token=token)
            except Exception as e:self.error=type(e).__name__
            finally:self.queue.task_done()
    def drain(self):
        self.queue.join()
        if self.error or self.last is None:raise RuntimeError("status TTS unavailable")
        if self.published is None or self.published[0]!=self.n:
            # Only the explicitly requested terminal artifact is exported.
            dest=self.directory/f"status-{self.job.id}-{self.n}.wav"
            # Atomic no-overwrite publication on the same filesystem; no partial export.
            os.link(self.last,dest,follow_symlinks=False)
            self.published=(self.n,dest)
        return {"kind":"status_report","artifact_ref":str(self.published[1]),"verification_evidence":"nonempty WAV; no claim of acoustic playback"}
    def close(self):
        if not self.closed:
            self.closed=True;self.queue.join();self.queue.put(None);self.worker.join(65)
            if self.worker.is_alive():raise RuntimeError("TTS worker did not stop")
            self.job.close()

class CooperativeStop(RuntimeError):
    """Raised by a verified Rust checkpoint, not an external process kill."""


def execute(router,plan,handlers,reporter=None,*,task_handlers=None,cooperative_tasks=()):
    """Explicit call only. Handler keys are (area, tool_class, action, artifact_kind).
    A handler must return the artifact contract after verifying its own side effects.
    No unknown capability or model output is executed here.
    """
    if plan.get("state")!="planned" or plan.get("execution")!="unbound":raise ValueError("unbound plan required")
    tasks=plan["tasks"]
    if not 1<=len(tasks)<=8:raise ValueError("task bound")
    cooperative=frozenset(cooperative_tasks)
    if any(type(i) is not int for i in cooperative) or not cooperative.issubset(
            t["id"] for t in tasks if t["lane"]!="report"):
        raise ValueError("cooperative task identity")
    def key(t):return (t["area"],t["tool"]["class"],t["action"],t["artifact"]["kind"])
    def handler(t):return task_handlers.get(t["id"]) if task_handlers is not None else handlers.get(key(t))
    if any(t["lane"]!="report" and handler(t) is None for t in tasks):raise ValueError("unregistered capability")
    if any(t["lane"]=="report" for t in tasks) and reporter is None:raise ValueError("report adapter required")
    mid=plan["id"];state=router.event(op="start",id=mid);futures={};reports=[]
    actual=state["tasks"]
    if [{k:v for k,v in t.items() if k not in ("state","completion")} for t in actual]!=tasks:raise ValueError("plan mismatch")
    if any(t["lane"]!="report" and handler(t) is None for t in actual):raise ValueError("unregistered capability")
    def event(op,**kw):
        nonlocal state
        try:
            state=router.event(op=op,id=mid,revision=state["revision"],**kw)
        except RuntimeError as exc:
            # Claim has no external side effects. A PTT gate may temporarily
            # block it even without a revision advance; wait for finalized input.
            if op=="claim" and str(exc)=="utterance not finalized":
                state=router.event(op="status",id=mid)
                time.sleep(.05)
                return False
            # A capture may cancel pending work while a real handler is running.
            # Re-read only; never rerun an external handler or retry unchanged state.
            latest=router.event(op="status",id=mid)
            if latest["revision"]==state["revision"]:raise
            state=latest
            if op=="claim":
                if not any(t["state"]=="ready" for t in state["tasks"]):return False
            elif op not in ("complete","fail") or not any(
                t["id"]==kw["task"] and t["state"]=="running" for t in state["tasks"]
            ):raise
            state=router.event(op=op,id=mid,revision=state["revision"],**kw)
        if reporter:reporter.submit(state)
        return True
    def invoke(t):
        if t["id"] not in cooperative:
            return handler(t)(t)
        def checkpoint():
            reply=router.event(op="checkpoint",id=mid,task=t["id"])
            if (reply.get("state"),reply.get("id"),reply.get("task"))!=("mission_checkpoint",mid,t["id"]) or type(reply.get("cancel_requested")) is not bool:
                raise RuntimeError("unverified checkpoint")
            if reply["cancel_requested"]:
                raise CooperativeStop("cancelled at declared safe boundary")
        checkpoint() # before the first external effect
        return handler(t)(t,checkpoint)
    resource=plan.get("constraints",{}).get("system",{}).get("resources",{})
    limit=resource.get("parallelism_limit",4)
    if type(limit) is not int or not 1<=limit<=4:raise ValueError("parallelism limit")
    with concurrent.futures.ThreadPoolExecutor(max_workers=limit) as pool:
        while not state["terminal"]:
            ready=[t for t in state["tasks"] if t["state"]=="ready"]
            if ready:
                if not event("claim"):continue
                claimed={t["id"] for t in state["tasks"] if t["state"]=="running"}
                for t in ready:
                    if t["id"] not in claimed:continue
                    if t["lane"]=="report":reports.append(t["id"])
                    else:futures[pool.submit(invoke,t)]=t
            if futures:
                done,_=concurrent.futures.wait(futures,return_when=concurrent.futures.FIRST_COMPLETED)
                for f in done:
                    t=futures.pop(f)
                    try:
                        evidence=f.result()
                        event("complete",task=t["id"],evidence=evidence)
                    except CooperativeStop:
                        event("fail",task=t["id"],evidence={"reason":"cooperative stop at safe boundary; prior effects not rolled back"})
                    except Exception:
                        event("fail",task=t["id"],evidence={"reason":"handler or artifact validation failed"})
            elif reports and all(t["lane"]=="report" or t["state"] in ("done","failed","blocked") for t in state["tasks"]):
                for tid in reports:
                    try:evidence=reporter.drain();event("complete",task=tid,evidence=evidence)
                    except Exception:event("fail",task=tid,evidence={"reason":"status rendering failed"})
                reports.clear()
            elif not ready:raise RuntimeError("mission stalled")
    return state

def bind_runtime_task(call, approved_task, request, verify, scene_verify=None):
    """Bind one explicitly approved mission task to one existing runtime request.
    No model-provided commands or shell strings. The caller owns runtime registry,
    path/permission configuration and independent effect verification.
    """
    import copy
    target=copy.deepcopy(approved_task)
    request=copy.deepcopy(request)
    if not isinstance(request,dict) or not isinstance(request.get("id"),int) or not isinstance(request.get("command",request.get("recipe")),str):
        raise ValueError("explicit registered runtime request required")
    if set(request)-{"id","command","recipe","args","allow_write"} or ("command" in request)==("recipe" in request):
        raise ValueError("runtime request fields")
    if target.get("lane")=="report":raise ValueError("report requires status adapter")
    scene=target.get("target",{}).get("scene")
    if scene is not None and scene_verify is None:raise ValueError("scene-bound command requires live scene verifier")
    def handler(task):
        # Snapshot fields are scheduler observability, not extra permissions.
        actual={k:v for k,v in task.items() if k not in ("state","completion")}
        if actual!=target:raise ValueError("approved task identity mismatch")
        if scene is not None and scene_verify(copy.deepcopy(scene)) is not True:raise RuntimeError("scene binding no longer verified")
        result=call(copy.deepcopy(request))
        if result.get("state")!="verified":raise RuntimeError("runtime did not verify registered command")
        evidence=verify(task,result)
        if not isinstance(evidence,dict) or evidence.get("kind")!=target["artifact"]["kind"]:raise ValueError("artifact type mismatch")
        return evidence
    return handler


def capability(task):
    """Stable semantic capability identity; explicit providers never fall back."""
    key=(task["area"],task["tool"]["class"],task["tool"].get("provider"),task["action"],task["target"]["kind"],task["artifact"]["kind"])
    axes=task.get("axes")
    if axes is not None and (axes["where"]!={"tool":key[1],"provider":key[2]} or axes["what"]!={"subject_id":task["target"]["subject_id"],"kind":key[4]} or axes["how"]!={"action":key[3],"artifact":key[5]} or axes["when"]["dependencies"]!=task["depends_on"] or axes["who"]["authorization"]!="external_required"):raise ValueError("semantic axes mismatch")
    return key

def execute_registered(router, plan, registry, call, reporter=None):
    """Resolve every task against an operator-supplied capability registry.
    Registry values are (fixed runtime request, independent verifier, live scene verifier).
    Inputs from recognized speech are not interpolated into executable requests.
    Missing bindings fail before starting any task, including conditional branches.
    """
    handlers={}
    for task in plan["tasks"]:
        if task["lane"]=="report":continue
        binding=registry.get(capability(task))
        if binding is None:raise ValueError("unregistered exact tool/provider/target capability")
        if task["id"] in handlers:raise ValueError("duplicate task identity")
        request,verify,scene_verify=binding
        if not callable(verify):raise ValueError("independent verifier required")
        handlers[task["id"]]=bind_runtime_task(call,task,request,verify,scene_verify)
    return execute(router,plan,{},reporter,task_handlers=handlers)


class FixedScopeExecutor:
    """Opt-in bridge to the existing fixed-scope adapter JSONL contract.
    Rust still owns start/claim/checkpoint/receipt state. No transcript, path or
    generated command is passed to the adapter; only the approved operation.
    A lease is bounded; failed/unknown effects poison it and are never retried.
    """
    def __init__(self, manifest):
        path=pathlib.Path(manifest).resolve(strict=True)
        if path.stat().st_size>65536:raise ValueError("executor manifest bound")
        cfg=json.loads(path.read_text(encoding="utf-8-sig"))
        allowed={"program","args","scope","bindings","required_chain","max_missions","reuse_worker","idle_seconds","tool_evidence","inventory_db"}
        if not isinstance(cfg,dict) or set(cfg)-allowed or not {"program","args","scope","bindings"}<=set(cfg):
            raise ValueError("executor manifest fields")
        label=lambda x:isinstance(x,str) and re.fullmatch(r"[A-Za-z0-9._-]{1,80}",x) is not None
        program=pathlib.Path(cfg["program"])
        args=cfg["args"];self.limit=cfg.get("max_missions",1)
        if not program.is_absolute() or not program.is_file() or not label(cfg["scope"]):raise ValueError("executor program or scope")
        if not isinstance(args,list) or len(args)>16 or any(not isinstance(x,str) or len(x.encode())>2048 or any(ord(c)<32 for c in x) or x=="--watch" for x in args):
            raise ValueError("executor args")
        if type(self.limit) is not int or not 1<=self.limit<=32 or cfg.get("reuse_worker",False) is not False:
            raise ValueError("queue executor uses a fresh worker per mission; resident reuse unsupported")
        idle=cfg.get("idle_seconds",60)
        if type(idle) is not int or not 5<=idle<=600:raise ValueError("executor idle bound")
        self.command=[str(program.resolve(strict=True)),*args];self.scope=cfg["scope"]
        self.bindings={};ops=set()
        if not isinstance(cfg["bindings"],list) or not 1<=len(cfg["bindings"])<=32:raise ValueError("bindings bound")
        for b in cfg["bindings"]:
            if not isinstance(b,dict) or set(b)!={"capability","operation"}:raise ValueError("binding fields")
            k=b["capability"];op=b["operation"]
            if not isinstance(k,list) or len(k)!=6 or any(not label(x) for i,x in enumerate(k) if not(i==2 and x is None)) or not label(op) or k[3] not in {"run","create","edit","implement","read","inspect","verify","analyze"} or tuple(k) in self.bindings or op in ops:
                raise ValueError("invalid binding")
            self.bindings[tuple(k)]=op;ops.add(op)
        self.chain=cfg.get("required_chain")
        if self.chain is not None and (not isinstance(self.chain,list) or not 1<=len(self.chain)<=8 or any(x not in ops for x in self.chain) or len(set(self.chain))!=len(self.chain)):
            raise ValueError("required chain")
        self.attempts=0;self.poisoned=False
        self.catalog=None
        if "tool_evidence" in cfg:
            from capability_catalog import Catalog
            self.catalog=Catalog(cfg["tool_evidence"],self.command,ops,cfg.get("inventory_db"))
        elif "inventory_db" in cfg:raise ValueError("inventory requires explicit tool evidence")

    def operations(self,plan):
        if self.poisoned or self.attempts>=self.limit:raise ValueError("executor lease exhausted or poisoned")
        if plan.get("state")!="planned" or plan.get("execution")!="unbound" or not 1<=len(plan.get("tasks",[]))<=8:raise ValueError("unbound plan required")
        ops=[]
        for i,t in enumerate(plan["tasks"],1):
            if t["id"]!=i or t["lane"]!="execute" or "scene" in t["target"]:raise ValueError("unsupported task scope")
            op=self.bindings.get(capability(t))
            if not op or op in ops:raise ValueError("unregistered or repeated operation")
            ops.append(op)
        if self.chain is not None and (ops!=self.chain or any("guard" in t or t["depends_on"]!=([] if i==0 else [i]) for i,t in enumerate(plan["tasks"]))):
            raise ValueError("required chain mismatch")
        return ops

    def __call__(self,router,plan):
        ops=self.operations(plan)
        if self.catalog:
            for op in ops:self.catalog.verify(op)
        self.attempts+=1
        lock=threading.Lock()
        worker=None;read_thread=None
        replies=queue.Queue(maxsize=1)
        def reader(pipe):
            try:
                while True:
                    line=pipe.readline(65537)
                    if not line or len(line)>65536:
                        replies.put(None,timeout=1);break
                    replies.put(line,timeout=1)
            except (OSError,ValueError,queue.Full):pass
        def handler(task,checkpoint):
            nonlocal worker,read_thread
            with lock:
                checkpoint()
                if self.poisoned:raise RuntimeError("adapter poisoned")
                op=ops[task["id"]-1]
                request={"id":plan["id"],"task":task["id"],"operation":op,"test_outcome_required":any(x.get("guard",{}).get("task")==task["id"] for x in plan["tasks"]),"no_deploy":plan["constraints"]["no_deploy"]}
                try:
                    if self.catalog:self.catalog.verify(op)
                    if worker is None:
                        worker=subprocess.Popen(self.command,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,text=True,encoding="utf-8",bufsize=1,creationflags=getattr(subprocess,"CREATE_NO_WINDOW",0))
                        read_thread=threading.Thread(target=reader,args=(worker.stdout,),daemon=True);read_thread.start()
                    worker.stdin.write(json.dumps(request)+"\n");worker.stdin.flush()
                    line=replies.get(timeout=30)
                    result=json.loads(line) if line else {}
                    if set(result)!={"id","task","operation","evidence"} or any(result[k]!=request[k] for k in ("id","task","operation")) or not isinstance(result["evidence"],dict) or result["evidence"].get("kind")!=task["artifact"]["kind"]:
                        raise RuntimeError("adapter receipt mismatch")
                    return result["evidence"]
                except Exception:
                    self.poisoned=True
                    raise
        try:
            result=execute(router,plan,{},task_handlers={t["id"]:handler for t in plan["tasks"]},cooperative_tasks=tuple(t["id"] for t in plan["tasks"]))
            if not result["terminal"] or any((t.get("completion") or {}).get("reason")=="handler or artifact validation failed" for t in result["tasks"]):self.poisoned=True
            return result
        finally:
            if worker is not None:
                try:
                    worker.stdin.close()
                    worker.wait(timeout=3)
                except (OSError,subprocess.TimeoutExpired):
                    if worker.poll() is None:worker.kill();worker.wait()
                finally:
                    if read_thread:read_thread.join(2)
                    if not read_thread or not read_thread.is_alive():worker.stdout.close()


class GenerationExecutor:
    """FS-100 typed delta only. The approved root and engine are never inferred from speech."""
    def __init__(self,engine,root,feature_review=None):
        self.engine=pathlib.Path(engine).resolve(strict=True)
        self.feature_review=feature_review
        supplied=pathlib.Path(root)
        if not supplied.is_absolute() or supplied.is_symlink():raise ValueError("absolute owned generation scope required")
        self.root=supplied.resolve(strict=True)
        marker=self.root/"scope.marker"
        if marker.is_symlink() or marker.stat().st_size>64 or marker.read_bytes()!=b"scene-generation-v1\n":raise ValueError("generation scope marker required")
    def operations(self,plan):
        if plan.get("state")!="planned" or plan.get("execution")!="unbound" or plan.get("constraints",{}).get("no_deploy") is not True or len(plan.get("tasks",[]))!=1:raise ValueError("single generation delta required")
        task=plan["tasks"][0];key=capability(task);d=task.get("generation",{})
        if key[:3]!=("develop","code_editor","local_generator") or key[4:]!=("checklist","source_changes") or task["lane"]!="execute" or task["id"]!=1 or task["depends_on"] or task.get("guard") or d.get("op") not in ("create","add","remove") or key[3]!=("create" if d["op"]=="create" else "edit"):raise ValueError("unregistered generation delta")
        return [d["op"]]
    def current(self):
        dirs=sorted(self.root.glob("rev-[0-9][0-9]"))
        if not dirs:return None
        path=dirs[-1]/"contract.json"
        if path.stat().st_size>4096:raise ValueError("contract bound")
        return json.loads(path.read_bytes())
    def __call__(self,router,plan,*,harness=None):
        self.operations(plan)
        projection={}
        def handler(task,checkpoint):
            checkpoint();delta=task["generation"];old=self.current()
            if delta["op"]=="create":
                if old is not None:raise ValueError("existing generation project")
                expected=set(delta["features"]);rev=1
            else:
                if old is None:raise ValueError("project absent")
                expected=set(old["features"]);before=expected.copy()
                if delta["op"]=="add":expected.add(delta["feature"])
                else:expected.discard(delta["feature"])
                rev=old["revision"]+int(expected!=before)
            if self.feature_review is not None:
                reference=self.feature_review.review(expected,rev)
                projection["feature_reference"]=reference
                if harness is not None:projection["harness_projection"]=harness.project(plan,reference=reference)
                checkpoint()
                if self.current()!=old:raise ValueError("generation revision changed during reference review")
            p=subprocess.run([str(self.engine),"generate",str(self.root)],input=json.dumps(delta).encode(),capture_output=True,timeout=30,creationflags=getattr(subprocess,"CREATE_NO_WINDOW",0))
            if p.returncode or len(p.stdout)>4096:raise RuntimeError("generation failed")
            receipt=json.loads(p.stdout);actual=pathlib.Path(receipt["artifact_ref"]).resolve(strict=True)
            if actual!=self.root/f"rev-{rev:02}" or self.current()!={"revision":rev,"features":sorted(expected,key=("search","sort","filter").index)}:raise ValueError("independent revision contract mismatch")
            for name in ("index.html","app.py"):
                file=actual/name
                if not file.is_file() or not 0<file.stat().st_size<=32768:raise ValueError("generated artifact unavailable")
            if self.feature_review is not None:
                from feature_spec_bridge import verify_artifacts
                projection["source_observation"]=verify_artifacts(actual,expected,reference)
                receipt["verification_evidence"]+="; selected AST and HTML control IDs observed"
            return receipt
        result=execute(router,plan,{},task_handlers={1:handler},cooperative_tasks=(1,))
        return {**result,**projection}

class DefaultExecutor:
    """Default dispatch within explicitly approved scopes, never implicit authority."""
    def __init__(self, generation=None, fixed=None, harness=None, managed=None):
        self.generation=generation;self.fixed=fixed;self.harness=harness;self.managed=managed
    def select(self,plan):
        tasks=plan.get("tasks",[])
        if tasks and any(t.get("generation",{}).get("op")=="develop" for t in tasks):
            selected=self.managed
        else:selected=self.generation if tasks and all("generation" in t for t in tasks) else self.fixed
        if selected is None:raise ValueError("no approved capability for plan")
        return selected
    def operations(self,plan):return self.select(plan).operations(plan)
    def __call__(self,router,plan):
        selected=self.select(plan)
        if selected is self.managed:return selected(router,plan)
        if selected is self.generation and getattr(selected,"feature_review",None) is not None:
            return selected(router,plan,harness=self.harness)
        if self.harness is None:return selected(router,plan)
        selected.operations(plan)
        projection=self.harness.project(plan)
        result=selected(router,plan)
        return {**result,"harness_projection":projection}

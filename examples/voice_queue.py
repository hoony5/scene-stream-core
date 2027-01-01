"""FS-84: native Tk panel over the existing Rust mission session.
Embed QueuePanel(root, router) with the same Router used by mission_runner.
Explicit registered execution; finalized text input only.
No microphone or arbitrary tool activation.
"""
import argparse
import concurrent.futures
import queue
import sys
import time
import tkinter as tk
from tkinter import ttk, messagebox
from voice_stream import Router
from mission_runner import FixedScopeExecutor, GenerationExecutor, DefaultExecutor


class QueuePanel:
    def __init__(self, root, router, executor=None):
        self.root, self.router = root, router
        self.pool = concurrent.futures.ThreadPoolExecutor(max_workers=1)
        self.results = queue.Queue()
        self.executor=executor
        self.exec_pool=concurrent.futures.ThreadPoolExecutor(max_workers=1)
        self.exec_results=queue.Queue()
        self.executing=False
        self.auto_execute=tk.BooleanVar(value=executor is not None)
        self.busy = False
        self.closed = False
        self.snapshot = {}
        self.next_refresh = 0.0
        self.advance_pending = False
        self.auto_next = tk.BooleanVar(value=True)
        self.plan_value = None
        self.status = tk.StringVar(value="연결 중")
        self.count = tk.StringVar(value="0 / 8")
        self.message = tk.StringVar()
        self.draft = tk.StringVar()
        self.plan = tk.StringVar(value="아직 선택한 계획 없음")
        root.title("Scene Stream · 입력 대기열")
        root.minsize(480, 380)
        root.geometry("620x510")
        container = ttk.Frame(root, padding=16)
        container.pack(fill="both", expand=True)
        container.columnconfigure(0, weight=1); container.rowconfigure(3, weight=1)
        ttk.Label(container, text="입력 대기열", font=("Segoe UI", 17, "bold")).grid(row=0,column=0,sticky="w")
        ttk.Label(container, textvariable=self.status, wraplength=500).grid(row=1,column=0,sticky="w",pady=(4,16))
        head=ttk.Frame(container);head.grid(row=2,column=0,sticky="ew",pady=(0,4))
        ttk.Label(head,text="대기 중인 입력").pack(side="left")
        ttk.Label(head,textvariable=self.count).pack(side="right")
        ttk.Checkbutton(head,text="\uc644\ub8cc \ud6c4 \ub2e4\uc74c \uacc4\ud68d",variable=self.auto_next).pack(side="right",padx=(0,12))
        listbox=ttk.Frame(container);listbox.grid(row=3,column=0,sticky="nsew")
        self.tree=ttk.Treeview(listbox,columns=("mode","text"),show="headings",selectmode="browse",height=6)
        self.tree.heading("mode",text="처리 방식");self.tree.column("mode",width=100,minwidth=80,stretch=False)
        self.tree.heading("text",text="입력");self.tree.column("text",width=390,minwidth=150)
        scroll=ttk.Scrollbar(listbox,orient="vertical",command=self.tree.yview);self.tree.configure(yscrollcommand=scroll.set)
        scroll.pack(side="right",fill="y");self.tree.pack(side="left",fill="both",expand=True)
        self.tree.bind("<<TreeviewSelect>>",lambda _:self.controls())
        actions=ttk.Frame(container);actions.grid(row=4,column=0,sticky="ew",pady=(8,16))
        self.steer=ttk.Button(actions,text="선택 항목 Steer",command=self.steer_selected);self.steer.pack(side="left",padx=(0,8))
        self.remove=ttk.Button(actions,text="대기열에서 제거",command=self.remove_selected);self.remove.pack(side="left")
        self.next=ttk.Button(actions,text="다음 계획",command=lambda:self.submit(self.router.queue_next));self.next.pack(side="right")
        form=ttk.Frame(container);form.grid(row=5,column=0,sticky="ew");form.columnconfigure(0,weight=1)
        ttk.Label(form,text="추가 입력 (음성 최종 결과 또는 텍스트)").grid(row=0,column=0,sticky="w",columnspan=3,pady=(0,4))
        self.entry=ttk.Entry(form,textvariable=self.draft);self.entry.grid(row=1,column=0,sticky="ew",ipady=5)
        self.entry.bind("<Return>",lambda _:self.enqueue())
        self.add=ttk.Button(form,text="대기열 추가",command=self.enqueue);self.add.grid(row=1,column=1,padx=(8,0),ipady=4)
        ttk.Label(container,textvariable=self.message,wraplength=500).grid(row=6,column=0,sticky="w",pady=(8,0))
        bottom=ttk.Frame(container);bottom.grid(row=7,column=0,sticky="ew",pady=(12,0));bottom.columnconfigure(0,weight=1)
        ttk.Label(bottom,textvariable=self.plan,wraplength=400).grid(row=0,column=0,sticky="w")
        self.discard=ttk.Button(bottom,text="계획 취소",command=self.discard_plan);self.discard.grid(row=0,column=1,sticky="e")
        self.run_button=None
        if executor:
            self.run_button=ttk.Button(bottom,text="실행 승인",command=self.run_plan)
            self.run_button.grid(row=1,column=1,sticky="e",pady=(6,0))
            ttk.Checkbutton(bottom,text="등록된 작업 자동 실행",variable=self.auto_execute).grid(row=1,column=0,sticky="w",pady=(6,0))
        self.submit(lambda:router.event(op="input_status"));self.root.after(80,self.poll)

    def controls(self):
        selected=self.tree.selection();active=self.snapshot.get("active")
        pending=self.snapshot.get("pending_plan");items=self.snapshot.get("items",[])
        selected_item=next((x for x in items if selected and str(x["id"])==selected[0]),None)
        enabled=lambda widget,ok:widget.configure(state="normal" if ok and not self.busy else "disabled")
        enabled(self.add,len(items)<self.snapshot.get("capacity",8));enabled(self.remove,selected_item is not None)
        enabled(self.steer,selected_item is not None and selected_item["mode"]=="queue" and active is not None and not active["cancel_requested"])
        enabled(self.next,bool(items) and not self.executing and active is None and pending is None and not self.snapshot.get("recovery") and not self.snapshot.get("capturing") and not self.snapshot.get("speaking"))
        recovery=self.snapshot.get("recovery")
        self.discard.configure(text="확인 후 복구 항목 제거" if recovery else "계획 취소")
        enabled(self.discard,not self.executing and (pending is not None or recovery is not None))
        if self.run_button:
            enabled(self.run_button,not self.executing and self.plan_value is not None and pending==self.plan_value["id"] and not self.snapshot.get("capturing") and not self.snapshot.get("speaking"))
    def submit(self, fn, accepted=None, quiet=False):
        if self.busy or self.closed:return
        self.busy=True;self.controls()
        if not quiet:self.message.set("처리 중…")
        def work():
            try:self.results.put((fn(),None,accepted,quiet))
            except Exception as exc:self.results.put((None,str(exc),accepted,quiet))
        self.pool.submit(work)

    def enqueue(self):
        text=self.draft.get().strip()
        if not text:return
        self.submit(lambda:self.router.queue_input(text),lambda: self.draft.set("") if self.draft.get().strip()==text else None)

    def steer_selected(self):
        ids=self.tree.selection();active=self.snapshot.get("active")
        if ids and active:self.submit(lambda:self.router.event(op="input_steer",item=int(ids[0]),mission=active["id"]))

    def remove_selected(self):
        ids=self.tree.selection()
        if ids:self.submit(lambda:self.router.event(op="input_remove",item=int(ids[0])))

    def discard_plan(self):
        recovery=self.snapshot.get("recovery")
        if recovery:
            if messagebox.askyesno("복구 확인","이전 작업의 실제 실행 결과를 확인했습니까? 자동 재실행하지 않고 복구 항목을 제거합니다."):
                self.submit(lambda:self.router.event(op="input_resolve_recovery",item=recovery["id"]))
            return
        ident=self.snapshot.get("pending_plan")
        if ident is not None:self.submit(lambda:self.router.event(op="input_discard_plan",id=ident))

    def run_plan(self):
        if self.closed or self.executing or self.executor is None or self.plan_value is None or self.snapshot.get("pending_plan")!=self.plan_value["id"]:return
        plan=self.plan_value
        try:self.executor.operations(plan)
        except ValueError as exc:
            self.message.set(str(exc));self.auto_execute.set(False);return
        self.executing=True;self.controls()
        self.message.set("등록된 실행기 작업 중")
        def work():
            try:self.exec_results.put((self.executor(self.router,plan),None))
            except Exception as exc:self.exec_results.put((None,str(exc)))
        self.exec_pool.submit(work)

    def update(self, result):
        if "rejected_text" in result:
            self.draft.set(result["rejected_text"]);self.message.set(result["reason"]);return
        old=self.snapshot
        self.snapshot=result
        if old.get("active") and not result["active"] and result["items"]:
            self.advance_pending=True
        if old.get("items")!=result["items"]:
            selected=self.tree.selection();self.tree.delete(*self.tree.get_children())
            for item in result["items"]:
                self.tree.insert("","end",iid=str(item["id"]),values=("Steer" if item["mode"]=="steer" else "\ub300\uae30",item["text"]))
            if selected and self.tree.exists(selected[0]):self.tree.selection_set(selected[0])
        self.count.set(f'{len(result["items"])} / {result["capacity"]}')
        active=result["active"]
        if result.get("recovery"):
            self.status.set("이전 작업 결과 확인 필요 · "+result["recovery"]["text"][:80])
        elif active:
            counts=active["counts"];self.status.set(f'작업 #{active["id"]} · {counts["done"]}/{counts["total"]} 완료 · '+("안전 중단 대기" if active["cancel_requested"] else "진행 중"))
        elif result["pending_plan"] is not None:self.status.set("새 계획 · 실행 승인 대기")
        else:self.status.set("실행 중인 작업 없음")
        if "mission" in result:
            plan=result["mission"];self.plan_value=plan if plan.get("state")=="planned" else None;text=result["dequeued"]["text"]
            review=result.get("ontology_review")
            suffix="계획 생성됨 (미실행)" if plan.get("state")=="planned" else "확인 필요"
            if review is not None:
                status=review.get("status","UNAVAILABLE")
                if status not in ("RESOLVED_CANDIDATE","UNSUPPORTED"):
                    self.plan_value=None;suffix="온톨로지 확인 필요"
                suffix+=f" / Ontology {status}"
            if result.get("feature_review_pending"):suffix+=" / Feature review pending"
            self.plan.set(f'{text[:80]} / '+suffix)
        elif result["pending_plan"] is None and old.get("pending_plan") is not None:self.plan_value=None;self.plan.set("\uc544\uc9c1 \uc120\ud0dd\ud55c \uacc4\ud68d \uc5c6\uc74c")

    def poll(self):
        if self.closed:return
        try:result,error=self.exec_results.get_nowait()
        except queue.Empty:pass
        else:
            self.executing=False
            if error:
                self.message.set(error);self.auto_execute.set(False)
            elif result["terminal"]:
                self.message.set(f'실행 종료 · 완료 {result["counts"]["done"]} / 실패 {result["counts"]["failed"]}')
                self.advance_pending=True
                self.plan_value=None
            self.next_refresh=0
        try:result,error,accepted,quiet=self.results.get_nowait()
        except queue.Empty:pass
        else:
            self.busy=False
            if error:self.message.set(error)
            else:
                if not quiet:self.message.set("")
                self.update(result)
                if accepted:accepted()
            self.controls()
        self.controls()
        if self.run_button and self.auto_execute.get() and str(self.run_button["state"])=="normal":self.run_plan()
        if not self.busy and self.auto_next.get() and (self.executor is not None or self.advance_pending) and str(self.next["state"])=="normal":
            self.advance_pending=False;self.submit(self.router.queue_next)
        if not self.busy and time.monotonic()>=self.next_refresh:
            self.next_refresh=time.monotonic()+0.7
            self.submit(lambda:self.router.event(op="input_status"),quiet=True)
        self.root.after(80,self.poll)

    def close(self):
        self.closed=True
        self.exec_pool.shutdown(wait=True)
        self.pool.shutdown(wait=True)


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engine",required=True);parser.add_argument("--lexicon",required=True);parser.add_argument("--profile",required=True)
    parser.add_argument("--queue-db",help="explicit private SQLite queue file; stores final input text")
    parser.add_argument("--generation-root",help="explicit approved generation scope with scope.marker");parser.add_argument("--executor-manifest")
    parser.add_argument("--managed-development",help="operator-pinned actual lightweight-harness executable")
    parser.add_argument("--managed-development-sha256");parser.add_argument("--managed-development-config")
    parser.add_argument("--generation-slot-codex",help="optional pinned Codex executable for unresolved registered generation slots only")
    parser.add_argument("--generation-slot-sha256");parser.add_argument("--generation-slot-root")
    parser.add_argument("--mission-model")
    parser.add_argument("--portable-harness",help="optional absolute public harness executable")
    parser.add_argument("--portable-sha256",help="operator-pinned executable digest")
    parser.add_argument("--ontology",help="optional absolute local ontology-native executable")
    parser.add_argument("--ontology-sha256");parser.add_argument("--ontology-registry-pin")
    parser.add_argument("--ontology-scratch");parser.add_argument("--ontology-work-map-pin")
    parser.add_argument("--ontology-namespace",default="scene.stream");parser.add_argument("--ontology-slice",default="development")
    parser.add_argument("--feature-template",help="enable native checklist feature review with exact ontology template")
    parser.add_argument("--feature-template-sha256");parser.add_argument("--feature-source-sha256")
    a=parser.parse_args()
    ontology=None
    settings=(a.ontology,a.ontology_sha256,a.ontology_registry_pin,a.ontology_scratch)
    if any(settings) or a.ontology_work_map_pin:
        if not all(settings):parser.error("ontology executable, SHA, registry pin and private scratch required")
        from ontology_bridge import OntologyBridge,read_pin
        ontology=OntologyBridge(a.ontology,a.ontology_sha256,read_pin(a.ontology_registry_pin),a.ontology_scratch,
                                read_pin(a.ontology_work_map_pin) if a.ontology_work_map_pin else None,a.ontology_namespace,a.ontology_slice)
    if bool(a.portable_harness)!=bool(a.portable_sha256):parser.error("portable harness and SHA-256 must be specified together")
    if a.portable_harness and not (a.executor_manifest or a.generation_root):parser.error("portable harness requires an explicitly approved executor scope")
    harness=None
    if a.portable_harness:
        from harness_bridge import PortableHarness
        harness=PortableHarness(a.portable_harness,a.portable_sha256)
    feature_review=None
    if any((a.feature_template,a.feature_template_sha256,a.feature_source_sha256)):
        if not all((ontology,a.feature_template,a.feature_template_sha256,a.feature_source_sha256,a.generation_root)):
            parser.error("feature review requires ontology, pinned template, pinned FS-100 source and owned generation root")
        from pathlib import Path
        from feature_spec_bridge import FeatureReview
        feature_review=FeatureReview(ontology,a.feature_template,a.feature_template_sha256,Path(__file__).resolve().parents[1]/"formal/SPEC.md",a.feature_source_sha256)
    managed=None
    if any((a.managed_development,a.managed_development_sha256,a.managed_development_config)):
        if not all((a.managed_development,a.managed_development_sha256,a.managed_development_config,a.generation_root)):
            parser.error("managed executable, SHA, local config and owned generation root required")
        from development_bridge import ManagedDevelopment
        managed=ManagedDevelopment(a.managed_development,a.managed_development_sha256,a.managed_development_config,a.generation_root)
    fixed=FixedScopeExecutor(a.executor_manifest) if a.executor_manifest else None;generator=GenerationExecutor(a.engine,a.generation_root,feature_review) if a.generation_root else None;executor=DefaultExecutor(generator,fixed,harness,managed) if generator or fixed or managed else None

    slot_worker=None
    if any((a.generation_slot_codex,a.generation_slot_sha256,a.generation_slot_root)):
        if not all((managed,a.generation_slot_codex,a.generation_slot_sha256,a.generation_slot_root)):
            parser.error("managed development, pinned Codex and owned advisory scope required")
        from pathlib import Path
        slot_worker=[sys.executable,str(Path(__file__).resolve().with_name("codex_slot_worker.py")),a.generation_slot_codex,a.generation_slot_root,a.generation_slot_sha256]
    router=Router(a.engine,a.lexicon,a.profile,mission=True,mission_model=a.mission_model,queue_db=a.queue_db,generation=generator is not None,ontology=ontology,feature_review=feature_review is not None,generation_slot_worker=slot_worker)
    root=tk.Tk();panel=QueuePanel(root,router,executor=executor)
    try:root.mainloop()
    finally:panel.close();router.close()


if __name__=="__main__":main()

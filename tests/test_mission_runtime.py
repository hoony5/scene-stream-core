import pathlib,sys,unittest
sys.path.insert(0,str(pathlib.Path(__file__).resolve().parents[1]/"examples"))
from mission_runner import bind_runtime_task

class BoundRuntime(unittest.TestCase):
    def test_identity_and_permission(self):
        task={"id":1,"lane":"execute","area":"develop","tool":{"class":"code_editor","provider":None},"target":{"subject_id":17,"kind":"website"},"artifact":{"kind":"source_changes"}}
        calls=[]
        def call(v):calls.append(v);return {"state":"verified"}
        h=bind_runtime_task(call,task,{"id":1,"command":"approved","args":{},"allow_write":True},lambda t,r:{"kind":"source_changes","artifact_ref":"fixture","verification_evidence":"checked"})
        with self.assertRaises(ValueError):h(dict(task,target={"subject_id":18,"kind":"website"}))
        self.assertEqual(calls,[])
        self.assertEqual(h(dict(task,state="running"))["kind"],"source_changes")
        self.assertEqual(len(calls),1)
        h=bind_runtime_task(lambda v:{"state":"rejected"},task,{"id":1,"command":"approved","args":{}},lambda *_:self.fail("verify must not run"))
        with self.assertRaises(RuntimeError):h(task)

    def test_scene_bound_rechecks_before_effect(self):
        scene={"node":42,"app":30,"revision":7,"binding":1}
        task={"id":1,"lane":"execute","target":{"scene":scene},"artifact":{"kind":"source_changes"}}
        req={"id":1,"command":"approved","args":{},"allow_write":True}
        def forbidden(v):self.fail("stale scene must not execute")
        with self.assertRaises(ValueError):bind_runtime_task(forbidden,task,req,lambda *_:None)
        h=bind_runtime_task(forbidden,task,req,lambda *_:None,scene_verify=lambda _:False)
        with self.assertRaises(RuntimeError):h(task)

    def test_registry_exact_provider_preflight(self):
        from mission_runner import execute_registered,capability
        class Unstarted:
            def event(self,**kwargs):raise AssertionError("must not start")
        task={"id":1,"lane":"execute","area":"develop","tool":{"class":"code_editor","provider":"vscode"},"action":"edit","target":{"kind":"source_code"},"artifact":{"kind":"source_changes"}}
        binding=({"id":1,"command":"approved","args":{}},lambda *_:None,None)
        wrong=dict(task,tool={"class":"code_editor","provider":None})
        with self.assertRaises(ValueError):execute_registered(Unstarted(),{"tasks":[task]},{capability(wrong):binding},lambda _:None)

class LiveCancellation(unittest.TestCase):
    def test_receipt_survives_capture_cancel_without_reexecution(self):
        import concurrent.futures
        import os
        import subprocess
        import tempfile
        import threading
        from mission_runner import execute
        from voice_stream import Router
        root=pathlib.Path(__file__).resolve().parents[1]
        default=root/"target"/"release"/("scene-stream.exe" if os.name=="nt" else "scene-stream")
        binary=pathlib.Path(os.environ.get("SCENE_STREAM_TEST_BIN",str(default))).resolve()
        if not binary.is_file():self.skipTest("build release engine to verify actual cancellation")
        with tempfile.TemporaryDirectory() as td:
            work=pathlib.Path(td);lex=work/"lex.db"
            subprocess.run([str(binary),"lexicon","seed",str(lex)],check=True,stdout=subprocess.DEVNULL)
            router=Router(str(binary),str(lex),str(work/"profile.db"),mission=True)
            started=threading.Event();release=threading.Event();calls=[]
            def running(task):
                calls.append(task["id"])
                subprocess.run(["git","init","-q",str(work/"repo")],check=True)
                started.set()
                if not release.wait(10):raise RuntimeError("test deadline")
                return {"kind":"test_report","artifact_ref":"repo","verification_evidence":"actual git init"}
            def pending(task):
                calls.append(task["id"]);(work/"unexpected").touch()
                return {"kind":"document","artifact_ref":"unexpected","verification_evidence":"file exists"}
            try:
                plan=router.call({"id":1,"text":"run regression tests then create a document"})["mission"]
                with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
                    f=pool.submit(execute,router,plan,{},task_handlers={1:running,2:pending})
                    try:
                        self.assertTrue(started.wait(10))
                        router.event(op="capture_begin",token=1)
                        cancel=router.call({"id":2,"text":"지금 하던 작업을 중단해 줘.","capture_token":1})
                        router.event(op="capture_end",token=1)
                        self.assertEqual(cancel["state"],"cancel_requested")
                    finally:release.set()
                    final=f.result(10)
                self.assertEqual(calls,[1])
                self.assertFalse((work/"unexpected").exists())
                self.assertEqual([t["state"] for t in final["tasks"]],["done","failed"])
                self.assertTrue((work/"repo"/".git").is_dir())
            finally:router.close()

    def test_cooperative_boundary_stops_next_effect(self):
        import concurrent.futures, os, subprocess, tempfile, threading
        from mission_runner import execute
        from voice_stream import Router
        root=pathlib.Path(__file__).resolve().parents[1]
        default=root/"target"/"release"/("scene-stream.exe" if os.name=="nt" else "scene-stream")
        binary=pathlib.Path(os.environ.get("SCENE_STREAM_TEST_BIN",str(default))).resolve()
        if not binary.is_file():self.skipTest("build release engine to verify actual cancellation")
        with tempfile.TemporaryDirectory() as td:
            work=pathlib.Path(td);lex=work/"lex.db"
            subprocess.run([str(binary),"lexicon","seed",str(lex)],check=True,stdout=subprocess.DEVNULL)
            router=Router(str(binary),str(lex),str(work/"profile.db"),mission=True)
            started=threading.Event();release=threading.Event()
            def running(task,checkpoint):
                subprocess.run(["git","init","-q",str(work/"repo")],check=True)
                started.set()
                if not release.wait(10):raise RuntimeError("test deadline")
                checkpoint()
                (work/"second-effect").touch()
                return {"kind":"test_report","artifact_ref":"repo","verification_evidence":"actual git"}
            def pending(task):
                (work/"unexpected").touch()
                return {"kind":"document","artifact_ref":"unexpected","verification_evidence":"file exists"}
            try:
                plan=router.call({"id":1,"text":"run regression tests then create a document"})["mission"]
                with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
                    f=pool.submit(execute,router,plan,{},task_handlers={1:running,2:pending},cooperative_tasks=(1,))
                    try:
                        self.assertTrue(started.wait(10))
                        router.event(op="capture_begin",token=1)
                        cancel=router.call({"id":2,"text":"지금 하던 작업을 중단해 줘.","capture_token":1})
                        router.event(op="capture_end",token=1)
                        self.assertEqual(cancel["state"],"cancel_requested")
                    finally:release.set()
                    final=f.result(10)
                self.assertTrue((work/"repo"/".git").is_dir())
                self.assertFalse((work/"second-effect").exists())
                self.assertFalse((work/"unexpected").exists())
                self.assertEqual([t["state"] for t in final["tasks"]],["failed","blocked"])
                self.assertEqual(final["counts"]["failed"],2)
                self.assertIn("prior effects not rolled back",str(final["tasks"][0]["completion"]))
            finally:router.close()

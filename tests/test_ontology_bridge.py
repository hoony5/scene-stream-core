import hashlib
import os
import pathlib
import sys
import tempfile
import unittest

sys.path.insert(0,str(pathlib.Path(__file__).resolve().parents[1]/"examples"))
from ontology_bridge import OntologyBridge,digest,read_pin,review_input,validate_review

PIN={"id":"AO-COMMUNICATION","version":"1","digest":"a"*64,"catalogDigest":"b"*64}
SCOPE={"namespace":"scene.stream","slice":"development"}


class OntologyContract(unittest.TestCase):
    def test_input_bounds(self):
        for value in ("", " "*3, "a"*4097):
            with self.assertRaises(ValueError):review_input(value,"INPUT-1",SCOPE,{})
        with self.assertRaises(ValueError):review_input("next","INPUT-1",SCOPE,{"surface":False})

    def test_identity_and_authority(self):
        inp=review_input("next","INPUT-1",SCOPE,{})
        v={"schema":"agent-ontology.communication-interpretation.v1","registry":PIN,
           "requestDigest":digest(inp),"source":{"kind":"user","ref":"INPUT-1","digest":hashlib.sha256(b"next").hexdigest()},
           "status":"UNSUPPORTED","candidates":[],"message":None,
           "interpretationMethod":"exact_alias_with_explicit_context","rawRequestIncluded":False,
           "executionAuthorized":False,"userIntentVerified":False,"bindingVerified":False}
        self.assertEqual(validate_review(v,2,inp,PIN)["status"],"UNSUPPORTED")
        for field,val in (("executionAuthorized",True),("requestDigest","0"*64),("rawRequestIncluded",True),("text","private"),("status",[])):
            with self.subTest(field=field),self.assertRaises(ValueError):
                validate_review({**v,field:val},2,inp,PIN)
        with self.assertRaises(ValueError):validate_review(v,0,inp,PIN)


class RealNativeOntology(unittest.TestCase):
    def setUp(self):
        path=os.environ.get("SCENE_ONTOLOGY")
        sha=os.environ.get("SCENE_ONTOLOGY_SHA")
        pin=os.environ.get("SCENE_ONTOLOGY_PIN")
        work=os.environ.get("SCENE_ONTOLOGY_WORK_PIN")
        root=os.environ.get("SCENE_ONTOLOGY_SCRATCH")
        if not all((path,sha,pin,work,root)):self.skipTest("explicit native test binary, pins and scratch required")
        self.temp=tempfile.TemporaryDirectory(dir=root)
        self.addCleanup(self.temp.cleanup)
        self.scratch=pathlib.Path(self.temp.name)
        (self.scratch/"scope.marker").write_bytes(b"scene-ontology-review-v1\n")
        self.bridge=OntologyBridge(path,sha,read_pin(pin),self.scratch)
        self.work=OntologyBridge(path,sha,read_pin(pin),self.scratch,read_pin(work))

    def test_generic_context_and_negation(self):
        text="\ub2e4\uc74c\uc73c\ub85c \ub118\uaca8"
        ambiguous=self.bridge.review(text,"INPUT-1")
        self.assertEqual(ambiguous["status"],"AMBIGUOUS")
        self.assertEqual(len(ambiguous["interpretation"]["candidates"]),3)
        resolved=self.bridge.review(text,"INPUT-2",{"surface":"navigation","targetRef":"TASK-1"})
        self.assertEqual(resolved["status"],"RESOLVED_CANDIDATE")
        self.assertEqual(resolved["interpretation"]["message"]["meaning"]["operation"],"navigate.next")
        self.assertFalse(resolved["execution_authorized"])
        self.assertEqual(self.bridge.review("\ub2e4\uc74c\uc73c\ub85c \ub118\uae30\uc9c0 \ub9c8","INPUT-3")["status"],"UNSUPPORTED")
        self.assertEqual(self.bridge.review("create checklist with search","INPUT-4")["status"],"UNSUPPORTED")
        self.assertEqual([x.name for x in self.scratch.iterdir()],["scope.marker"])

    def test_existing_personal_map_and_binding(self):
        text="\uacc4\uc18d"
        u=self.work.review(text,"INPUT-5")
        self.assertEqual(u["status"],"UNBOUND")
        self.assertEqual(set(u["interpretation"]["candidates"][0]["missing"]),{"targetRef","workRef"})
        r=self.work.review(text,"INPUT-6",{"targetRef":"TASK-1","workRef":"WORK-1"})
        self.assertEqual(r["status"],"RESOLVED_CANDIDATE")
        self.assertEqual(r["interpretation"]["messages"][0]["meaning"]["operation"],"task.resume")
        self.assertEqual(r["model_requests"],0)

    def test_pin_and_marker_failure(self):
        with self.assertRaises(ValueError):
            OntologyBridge(self.bridge.executable,"0"*64,self.bridge.registry,self.scratch)
        with self.assertRaises(ValueError):
            OntologyBridge(self.bridge.executable,self.bridge.sha256,{**self.bridge.registry,"digest":"0"*64},self.scratch)
        (self.scratch/"scope.marker").write_bytes(b"wrong")
        with self.assertRaises(ValueError):self.bridge.review("next","INPUT-7")


if __name__=="__main__":unittest.main()

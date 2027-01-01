import hashlib
import itertools
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import unittest

ROOT=pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0,str(ROOT/"examples"))
from feature_spec_bridge import FeatureReview,candidate,verify_artifacts
from ontology_bridge import OntologyBridge,read_pin
from harness_bridge import PortableHarness
from voice_stream import Router


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


class SourceBinding(unittest.TestCase):
    def test_actual_parser_rejects_missing_or_extra_controls_and_feature_declaration(self):
        with tempfile.TemporaryDirectory() as name:
            p=pathlib.Path(name)
            (p/"app.py").write_text("FEATURES={'search'}")
            (p/"index.html").write_text("<form id=add><input id=item><input id=search></form><ul id=items></ul>")
            result=verify_artifacts(p,{"search"})
            self.assertEqual(set(result["artifact_sha256"]),{"app.py","index.html"})
            self.assertEqual(result["feature_id"],"FEAT-CHECKLIST")
            self.assertEqual(result["python_assignment"]["observed_features"],["search"])
            self.assertEqual(result["html_control_ids"],["search"])
            with self.assertRaises(ValueError):verify_artifacts(p,{"sort"})
            (p/"index.html").write_text("<form id=add><input id=item><input id=search><input id=search></form><ul id=items></ul>")
            with self.assertRaises(ValueError):verify_artifacts(p,{"search"})


class NativeFeatureReview(unittest.TestCase):
    def setUp(self):
        keys=("SCENE_ONTOLOGY","SCENE_ONTOLOGY_PIN","SCENE_FEATURE_TEMPLATE",
              "SCENE_PORTABLE_HARNESS","SCENE_STREAM_TEST_BIN","SCENE_ONTOLOGY_SCRATCH")
        if not all(os.environ.get(k) for k in keys):self.skipTest("explicit native test identities required")
        native,pin,template,harness,engine,root=map(lambda k:pathlib.Path(os.environ[k]),keys)
        self.temp=tempfile.TemporaryDirectory(dir=root)
        self.addCleanup(self.temp.cleanup)
        self.scratch=pathlib.Path(self.temp.name)
        (self.scratch/"scope.marker").write_bytes(b"scene-ontology-review-v1\n")
        self.ontology=OntologyBridge(native,sha(native),read_pin(pin),self.scratch)
        source=ROOT/"formal/SPEC.md"
        self.review=FeatureReview(self.ontology,template,sha(template),source,sha(source))
        self.harness=PortableHarness(harness,sha(harness))
        self.engine=engine

    def test_all_eight_capability_sets_native_reference_and_no_extra_source(self):
        combos=list(itertools.chain.from_iterable(itertools.combinations(("search","sort","filter"),n) for n in range(4)))
        pins=[]
        for c in combos:
            r=self.review.review(set(c),1)
            self.assertEqual(r["status"],"reference_ready")
            self.assertEqual(set(r),{"status","review_sha256"})
            pins.append(r["review_sha256"])
        self.assertEqual(len(set(pins)),8)
        self.assertEqual([p.name for p in self.scratch.iterdir()],["scope.marker"])
        with self.assertRaises(ValueError):self.review.review({"unknown"},1)

    def test_stable_id_delta_and_pinned_source_drift(self):
        c1,_=candidate({"search"},1,self.review.library,self.review.source_sha)
        c2,_=candidate({"sort","search"},2,self.review.library,self.review.source_sha)
        a={r["id"]:r["digest"] for r in c1["records"]}
        b={r["id"]:r["digest"] for r in c2["records"]}
        self.assertEqual(set(a),set(b))
        self.assertEqual({k for k in a if a[k]!=b[k]},{"REQ-CHECKLIST","FEAT-CHECKLIST","AC-CHECKLIST"})
        self.assertEqual(c1["relations"],c2["relations"])
        self.review.source_sha="0"*64
        with self.assertRaises(ValueError):self.review.review({"search"},1)

    def test_actual_native_generator_parser_and_independent_cli_cases(self):
        # Independently declared input and expected behavior, not the generator's output.
        rows=[{"text":"Zulu","done":False},{"text":"alpha","done":True},{"text":"Atlas","done":False}]
        for i,features in enumerate((set(),{"search"},{"sort"},{"filter"},{"search","filter","sort"})):
            scope=self.scratch/f"generation-{i}"
            scope.mkdir()
            (scope/"scope.marker").write_bytes(b"scene-generation-v1\n")
            self.review.review(features,1)
            r=subprocess.run([str(self.engine),"generate",str(scope)],input=json.dumps({"op":"create","features":sorted(features)}).encode(),capture_output=True,timeout=10,check=True)
            artifact=pathlib.Path(json.loads(r.stdout)["artifact_ref"])
            self.assertEqual(artifact,scope/"rev-01")
            verify_artifacts(artifact,features)
            for name,field,value,expected in (("search","query","al",[rows[1]]),("sort","sort",True,[rows[1],rows[2],rows[0]]),("filter","filter","open",[rows[0],rows[2]])):
                run=subprocess.run([sys.executable,"-I","-S",str(artifact/"app.py")],input=json.dumps({"items":rows,field:value}).encode(),capture_output=True,timeout=5)
                if name in features:self.assertEqual(json.loads(run.stdout),expected)
                else:self.assertNotEqual(run.returncode,0)

    def test_public_reference_boundary_rejects_hold_and_checks_real_order(self):
        plan={"id":1,"state":"planned","execution":"unbound","tasks":[{"id":2,"depends_on":[1]},{"id":1,"depends_on":[]}]}
        reference=self.review.review({"search"},1)
        self.assertEqual(self.harness.project(plan,reference=reference)["order"],[1,2])
        with self.assertRaises(ValueError):self.harness.project(plan,reference={**reference,"status":"hold"})

    def test_native_queue_routes_known_generation_without_duplicate_review(self):
        lex=self.scratch/"lex.db"
        subprocess.run([str(self.engine),"lexicon","seed",str(lex)],check=True,capture_output=True)
        calls=[]
        original=self.ontology.review
        def counted(*args,**kwargs):
            calls.append(args[0]);return original(*args,**kwargs)
        self.ontology.review=counted
        def run(text, name, bridge):
            router=Router(str(self.engine),str(lex),str(self.scratch/(name+"-profile.db")),mission=True,generation=True,ontology=bridge,feature_review=True)
            try:
                router.queue_input(text)
                return router.queue_next()
            finally:router.close()
        known=run("create checklist with search","known",self.ontology)
        self.assertTrue(known["feature_review_pending"])
        self.assertFalse(calls)
        unknown=run("next","non-generation",self.ontology)
        self.assertNotIn("feature_review_pending",unknown)
        self.assertEqual(len(calls),1)
        self.assertNotEqual(unknown["ontology_review"]["status"],"UNAVAILABLE")
        self.assertFalse(unknown["ontology_review"]["execution_authorized"])
        # An explicitly selected existing personal map is not bypassed.
        work=os.environ.get("SCENE_ONTOLOGY_WORK_PIN")
        if not work:self.fail("explicit personal map pin required for routing regression")
        bridge=OntologyBridge(self.ontology.executable,self.ontology.sha256,self.ontology.registry,self.scratch,read_pin(work))
        original_personal=bridge.review
        def counted_personal(*a,**kw):
            calls.append(a[0]);return original_personal(*a,**kw)
        bridge.review=counted_personal
        personal=run("create checklist with search","personal",bridge)
        self.assertNotIn("feature_review_pending",personal)
        self.assertEqual(len(calls),2)


if __name__=="__main__":unittest.main()

import os
import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1] / "examples"))
from harness_bridge import PORTABLE_REVISION, PortableHarness, plan_graph, verify_projection


def plan(deps):
    return {"state":"planned", "execution":"unbound", "id":11,
            "text":"private-input-not-for-harness",
            "tasks":[{"id":ident, "depends_on":parents, "target":{"path":"private-path"},
                      "axes":{"why":"private-purpose"}} for ident,parents in deps]}


def envelope(order):
    return {"schema":"agent-flow-portable/v1", "source_revision":PORTABLE_REVISION,
            "execution_authorized":False, "managed_executor_attached":False,
            "independent_qa":False, "model_requests":0, "result":order}


class PortableContract(unittest.TestCase):
    def test_minimal_graph(self):
        self.assertEqual(plan_graph(plan([(1,[]),(2,[1])])),(11,{"1":[],"2":["1"]}))

    def test_bad_input_is_rejected(self):
        for deps in ([(True,[])],[(1,[]),(1,[])],[(1,[2])],[(1,[1])],[(1,[False])],[(1,[]),(2,[1,1])],[]):
            with self.subTest(deps=deps), self.assertRaises(ValueError):
                plan_graph(plan(deps))

    def test_reply_requires_valid_topology_and_zero_authority(self):
        graph={"1":[],"2":["1"],"3":[]}
        self.assertEqual(verify_projection(envelope(["3","1","2"]),graph),[3,1,2])
        for order in (["2","1","3"],["1","2","2"],["1","2"],["1","2","3","4"],[1,2,3]):
            with self.subTest(order=order), self.assertRaises(ValueError):
                verify_projection(envelope(order),graph)
        for field, value in (("model_requests",False),("execution_authorized",True),
                             ("independent_qa",True),("managed_executor_attached",True),
                             ("source_revision","unexpected")):
            with self.subTest(field=field), self.assertRaises(ValueError):
                verify_projection({**envelope(["1","2","3"]),field:value},graph)


class RealPublicHarness(unittest.TestCase):
    def setUp(self):
        path=os.environ.get("SCENE_PORTABLE_HARNESS")
        sha=os.environ.get("SCENE_PORTABLE_SHA256")
        if not path or not sha:self.skipTest("explicit pinned public binary required")
        self.harness=PortableHarness(path,sha)

    def test_actual_public_dag(self):
        result=self.harness.project(plan([(1,[]),(2,[1]),(3,[]),(4,[2,3])]))
        order=result["order"]
        self.assertEqual(set(order),{1,2,3,4})
        for a,b in [(1,2),(2,4),(3,4)]:self.assertLess(order.index(a),order.index(b))
        self.assertFalse(result["execution_authorized"])
        self.assertEqual(result["model_requests"],0)

    def test_real_cycle_rejection_and_bad_pin(self):
        with self.assertRaises(RuntimeError):
            self.harness.project(plan([(1,[2]),(2,[1])]))
        with self.assertRaises(ValueError):
            PortableHarness(self.harness.executable,"0"*64)


if __name__=="__main__":unittest.main()

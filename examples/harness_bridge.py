"""FS-101 optional bridge to the public portable harness (projection only)."""
import argparse
import json
import subprocess
import sys
from projection_binding import PinnedExecutable, unique_object

PORTABLE_REVISION = "56656b880aeb52aec5bf530788ade02da5fa9ff1"
MAX_PLAN_BYTES = 262144


def plan_graph(plan):
    """Send the minimum possible graph; no transcript, capability or path."""
    if not isinstance(plan, dict) or plan.get("state") != "planned" or plan.get("execution") != "unbound":
        raise ValueError("finalized unbound mission required")
    mission = plan.get("id")
    tasks = plan.get("tasks")
    if type(mission) is not int or mission <= 0 or not isinstance(tasks, list) or not 1 <= len(tasks) <= 8:
        raise ValueError("mission/task bound")
    graph = {}
    for task in tasks:
        if not isinstance(task, dict):
            raise ValueError("invalid task")
        ident, deps = task.get("id"), task.get("depends_on")
        if type(ident) is not int or not 1 <= ident <= 8 or str(ident) in graph:
            raise ValueError("invalid or duplicate task ID")
        if not isinstance(deps, list) or len(deps) > 7 or any(type(d) is not int or not 1 <= d <= 8 or d == ident for d in deps) or len(set(deps)) != len(deps):
            raise ValueError("invalid dependency IDs")
        graph[str(ident)] = list(map(str, deps))
    if any(d not in graph for deps in graph.values() for d in deps):
        raise ValueError("unbound dependency")
    return mission, graph


def verify_projection(reply, graph):
    expected = {
        "schema": "agent-flow-portable/v1", "source_revision": PORTABLE_REVISION,
        "execution_authorized": False, "managed_executor_attached": False,
        "independent_qa": False, "model_requests": 0,
    }
    if not isinstance(reply, dict) or set(reply) != set(expected) | {"result"} or any(
        type(reply[k]) is not type(v) or reply[k] != v for k, v in expected.items()
    ):
        raise ValueError("incompatible portable harness envelope")
    order = reply["result"]
    if not isinstance(order, list) or any(not isinstance(i, str) for i in order) or len(order) != len(graph) or set(order) != set(graph):
        raise ValueError("invalid portable harness order")
    seen = set()
    for task in order:
        if not set(graph[task]).issubset(seen):
            raise ValueError("portable harness dependency violation")
        seen.add(task)
    return list(map(int, order))


class PortableHarness(PinnedExecutable):
    """Operator-pinned offline executable. No default discovery or fallback."""
    def project(self, plan, reference=None):
        mission, graph = plan_graph(plan)
        self.verify_binary()
        data={"op":"ballistic","request":{"op":"order","dependencies":graph}}
        if reference is not None:
            if not isinstance(reference,dict) or set(reference)!={"status","review_sha256"} or reference["status"]!="reference_ready":
                raise ValueError("feature reference receipt required")
            data={"op":"ontology_order","reference":reference,"dependencies":graph}
        request = json.dumps(data, separators=(",",":")).encode("ascii")
        try:
            result = subprocess.run([str(self.executable), "agent-flow-core"], input=request, capture_output=True,
                                    timeout=5, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        except (OSError, subprocess.TimeoutExpired) as exc:
            raise RuntimeError("portable harness unavailable") from exc
        if result.returncode != 0 or not 0 < len(result.stdout) <= 8192:
            raise RuntimeError("portable harness rejected graph")
        reply = json.loads(result.stdout, object_pairs_hook=unique_object)
        if reference is not None:
            bound=reply.get("result")
            if not isinstance(bound,dict) or set(bound)!={"order","review_sha256","reference_verified_by_harness"} or bound["review_sha256"]!=reference["review_sha256"] or bound["reference_verified_by_harness"] is not False:
                raise ValueError("feature reference binding mismatch")
            reply={**reply,"result":bound["order"]}
        order = verify_projection(reply, graph)
        return {"schema":"scene-stream.harness-handoff.v1", "mission_id":mission, "order":order,
                "source_revision":PORTABLE_REVISION, "request_bytes":len(request),
                "execution_authorized":False, "managed_executor_attached":False,
                "independent_qa":False, "model_requests":0,
                **({"review_sha256":reference["review_sha256"]} if reference is not None else {})}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--harness", required=True)
    parser.add_argument("--sha256", required=True)
    args = parser.parse_args()
    try:
        data = sys.stdin.buffer.read(MAX_PLAN_BYTES + 1)
        if len(data) > MAX_PLAN_BYTES:
            raise ValueError("plan input bound")
        plan = json.loads(data, object_pairs_hook=unique_object)
        print(json.dumps(PortableHarness(args.harness,args.sha256).project(plan), separators=(",",":")))
    except (OSError, ValueError, RuntimeError, RecursionError):
        print('{"error":"harness_handoff_rejected"}', file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

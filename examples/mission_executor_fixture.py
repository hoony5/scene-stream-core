"""Actual fixed-scope Git/file adapter for QA only. Never point at user data."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys

p = argparse.ArgumentParser()
p.add_argument("root", type=Path)
p.add_argument("git", type=Path)
p.add_argument("--fail-response", action="store_true")
a = p.parse_args()
root = a.root.resolve(strict=True)
assert root.is_dir() and a.git.is_absolute() and a.git.is_file()
assert (root / "qa-scope.marker").read_bytes() == b"scene-mission-qa-v1\n"
(root / "adapter-started").open("xb").close()


def fixed(name):
    path = root / name
    if path.is_symlink() or path.resolve().parent != root:
        raise ValueError("fixture path escape")
    return path


def execute(request):
    if set(request) != {"id", "task", "operation", "test_outcome_required", "no_deploy"}:
        raise ValueError("request fields")
    if type(request["test_outcome_required"]) is not bool or type(request["no_deploy"]) is not bool:
        raise ValueError("request flags")
    op = request["operation"]
    if op == "qa.compare":
        x = subprocess.run([str(a.git), "diff", "--no-index", "--quiet", "--", str(fixed("expected.txt")), str(fixed("observed.txt"))], timeout=5)
        if x.returncode not in (0, 1):
            raise RuntimeError("git compare failed")
        result = "passed" if x.returncode == 0 else "failed"
        if (fixed("expected.txt").read_bytes() == fixed("observed.txt").read_bytes()) != (result == "passed"):
            raise RuntimeError("independent compare mismatch")
        target = fixed("report.json")
        with target.open("x", encoding="utf-8") as f:
            json.dump({"exit": x.returncode, "outcome": result}, f)
        evidence = {"kind": "test_report", "artifact_ref": target.name, "verification_evidence": "git exit and independent byte comparison agree"}
        if request["test_outcome_required"]:
            evidence["test_outcome"] = result
    elif op in ("doc.create", "doc.edit"):
        target = fixed("created.txt" if op == "doc.create" else "existing.txt")
        if op == "doc.edit" and target.read_bytes() != b"original\n":
            raise RuntimeError("unexpected original content")
        with target.open("xb" if op == "doc.create" else "wb") as f:
            f.write(b"verified report\n")
        content = target.read_bytes()
        if content != b"verified report\n":
            raise RuntimeError("readback mismatch")
        evidence = {"kind": "document", "artifact_ref": target.name, "verification_evidence": "readback sha256:" + hashlib.sha256(content).hexdigest()}
    else:
        raise ValueError("unregistered operation")
    return {**{k: request[k] for k in ("id", "task", "operation")}, "evidence": evidence}


for line in sys.stdin:
    try:
        response = execute(json.loads(line))
        if a.fail_response:
            response["task"] = 999
        print(json.dumps(response), flush=True)
    except Exception:
        print('{"error":"fixture operation failed"}', flush=True)

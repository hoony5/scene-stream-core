"""Operator-owned standalone Queue/Steer session for registered development."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from copy import deepcopy
import hashlib
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile

from development_adapter_review import ADAPTER_ARTIFACTS
from development_intake import development_blueprint, encoded
from development_workflow_review import CLI_INVALID_INPUTS, SOURCE_NAMES, digest, program_cases, verify_program
from projection_binding import unique_object
from voice_stream import Router


SCHEMA = "development.standalone-session/v1"
OPERATIONS = {
    "status": (), "enqueue": ("text",), "next": (), "begin": ("mission",),
    "steer": ("item", "mission"), "remove": ("item",), "discard": ("mission",),
    "verify": ("mission",), "resolve": ("item",),
}


def own_path(path, directory=False):
    info = path.lstat()
    expected = stat.S_ISDIR if directory else stat.S_ISREG
    if not expected(info.st_mode) or path.is_symlink() or path.is_junction():
        raise ValueError("session path must be an owned regular file or directory")
    return path


def read(path):
    path = own_path(path)
    with path.open("rb") as stream:
        data = stream.read(2_000_001)
    if len(data) > 2_000_000:
        raise ValueError("session evidence exceeds bound")
    return json.loads(data, object_pairs_hook=unique_object)


def publish(path, value):
    with tempfile.NamedTemporaryFile(prefix=".checkpoint-", dir=path.parent, delete=False) as output:
        temporary = Path(output.name)
        try:
            output.write(encoded(value) + b"\n")
            output.flush()
            os.fsync(output.fileno())
            output.close()
            os.link(temporary, path)
        finally:
            temporary.unlink(missing_ok=True)


@contextmanager
def session_lock(scope):
    lease = scope / "session.lock"
    if os.path.lexists(lease):
        own_path(lease)
    with lease.open("a+b") as lock:
        if lock.tell() == 0:
            lock.write(b"\0")
            lock.flush()
        lock.seek(0)
        if os.name == "nt":
            import msvcrt
            msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
        else:
            import fcntl
            fcntl.flock(lock.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        yield


def previous_contract(revision):
    base = deepcopy(revision)
    if not base["transitions"] or not base["examples"]:
        return None
    edge = base["transitions"].pop()
    base["examples"].pop()
    if any((item["from"], item["event"]) == (edge["from"], edge["event"])
           for item in base["transitions"]):
        return None
    return base


class Session:
    def __init__(self, router, scope, engine, kernel, emit, plan_request, runtimes, adapters, worker):
        self.router = router
        self.scope = scope
        self.engine = engine
        self.kernel = kernel
        self.emit = emit
        self.plan_request = plan_request
        self.runtimes = runtimes
        self.adapters = adapters
        self.worker = worker
        self.current = None

    def directory(self, mission):
        if type(mission) is not int or mission < 1:
            raise ValueError("mission ID must be positive")
        return self.scope / f"mission-{mission}"

    def runtime_identity(self, blueprint):
        domain = blueprint.get("domain", "metrics")
        runtime = (self.runtimes.identity(blueprint["language"]) if domain in CLI_INVALID_INPUTS
                   else self.adapters.identity(domain))
        if runtime is None:
            return None
        return {**runtime, "engine_sha256": digest(self.engine),
                "kernel_sha256": digest(self.kernel), "session_sha256": digest(Path(__file__))}

    def eligible_prior(self, parent, revision, identity, rejection):
        if parent is None:
            return {}
        try:
            folder = own_path(self.directory(parent), directory=True)
            receipt_path = folder / "review.json"
            receipt = read(receipt_path)
            accepted = read(folder / "accepted.json")
            if accepted != {"mission": parent, "receipt_sha256": digest(receipt_path)}:
                return {}
            if receipt["schema"] != SCHEMA or receipt["mission"] != parent or receipt["runtime"] != identity:
                return {}
            baseline = read(folder / "blueprint.json")
            if baseline != previous_contract(revision):
                return {}
            expected = self.emit(self.kernel, baseline)["artifacts"]
            if read(folder / "interface.json") != expected["interface"] or read(folder / "system.json") != expected["system"]:
                return {}
            source = own_path(folder / SOURCE_NAMES[baseline["language"]])
            expected_sha = hashlib.sha256(expected["feature"]["source"].encode()).hexdigest()
            if digest(source) != expected_sha or receipt["source_sha256"] != expected_sha:
                return {}
            if receipt["blueprint_sha256"] != digest(folder / "blueprint.json"):
                return {}
            old_cases = program_cases(baseline)
            observed = receipt["observations"]
            if len(observed) != len(old_cases):
                return {}
            for row, (value, output) in zip(observed, old_cases, strict=True):
                expected_exit = rejection if output is None else 0
                if (encoded(row["input"]) != encoded(value) or row["actual"] != output
                        or row["exit_code"] != expected_exit):
                    return {}
            fresh = encoded(revision["examples"][-1]["input"])
            return {encoded(row["input"]): row for row in observed
                    if row["input"] != [] and encoded(row["input"]) != fresh}
        except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError):
            return {}

    def review(self, folder, mission, parent, blueprint, emission, identity):
        artifacts = emission["artifacts"]
        language = blueprint["language"]
        domain = blueprint.get("domain", "metrics")
        runtime = domain in CLI_INVALID_INPUTS
        entry, name = ("stdin_json_stdout_json", SOURCE_NAMES[language]) if runtime else ADAPTER_ARTIFACTS[domain]
        if (artifacts["feature"]["language"] != language or artifacts["system"]["language"] != language
                or artifacts["system"]["entry"] != entry or artifacts["system"]["deployment"] is not False):
            raise ValueError("standalone output does not match the registered artifact")
        source = folder / name
        source.write_bytes(artifacts["feature"]["source"].encode())
        publish(folder / "blueprint.json", blueprint)
        publish(folder / "interface.json", artifacts["interface"])
        publish(folder / "system.json", artifacts["system"])
        if identity is None:
            return name, None

        source_sha = digest(source)
        review_details = {}
        if runtime:
            rejection = 2 if language == "csharp" else 1
            cases = program_cases(blueprint)
            reused = self.eligible_prior(parent, blueprint, identity, rejection) if domain == "workflow" else {}
            command = self.runtimes.prepare(language, source, folder)
            observations = verify_program(command, folder, cases, reused, rejection)
            reused_count = sum(encoded(value) in reused for value, _ in cases)
        else:
            observations, review_details = self.adapters.review(domain, source, blueprint)
            reused_count = 0
        if digest(source) != source_sha:
            raise ValueError("reviewed source changed before publication")
        if self.runtime_identity(blueprint) != identity:
            raise ValueError("runtime binding changed during verification")
        recorded = {"schema": SCHEMA, "mission": mission, "refined_from": parent, "runtime": identity,
                    "source_sha256": source_sha, "blueprint_sha256": digest(folder / "blueprint.json"),
                    "executed": len(observations) - reused_count, "reused": reused_count,
                    "observations": observations, **review_details}
        publish(folder / "review.json", recorded)
        return name, recorded

    def plan(self):
        selected = self.router.queue_next()
        plan = selected["mission"]
        mission = plan.get("id")
        if plan["state"] != "planned":
            return {"item": selected["dequeued"]["id"], "state": "clarify",
                    "reason": plan.get("reason", "unbound development request"), "model_requests": 0}
        try:
            if plan.get("model_calls") != 0:
                raise ValueError("unexpected model request")
            blueprint = development_blueprint(plan)
            domain = blueprint.get("domain", "metrics")
            if domain in CLI_INVALID_INPUTS:
                if blueprint["language"] not in self.runtimes.executables:
                    raise ValueError("operator runtime is missing for the requested language")
            elif domain not in ADAPTER_ARTIFACTS:
                raise ValueError("unregistered session domain")
        except (ValueError, KeyError, TypeError):
            self.router.event(op="input_discard_plan", id=mission)
            raise
        parent = plan.get("refined_from")
        self.current = {"mission": mission, "refined_from": parent, "blueprint": blueprint}
        return {"item": selected["dequeued"]["id"], "mission": mission,
                "refined_from": parent, "state": "planned", "model_requests": 0}

    def begin(self, mission):
        current = self.current
        if current is None or mission != current["mission"] or "generation" in current:
            raise ValueError("no matching pending mission")
        blueprint = current["blueprint"]
        started = self.router.event(op="start", id=mission)
        claim = self.router.event(op="claim", id=mission, revision=started["revision"])
        if claim["tasks"][0]["state"] != "running":
            raise ValueError("native queue did not claim this task")

        def build():
            identity = self.runtime_identity(blueprint)
            emission = self.emit(self.kernel, blueprint)
            return emission, identity

        current["generation"] = self.worker.submit(build)
        return {"mission": mission, "state": "generating"}

    def clear(self):
        current, self.current = self.current, None
        if current is not None and "staging" in current:
            current["staging"].cleanup()

    def stop(self, mission, revision, state, reason):
        finished = self.router.event(op="fail", id=mission, revision=revision, task=1, evidence={"reason": reason})
        if not finished["terminal"]:
            raise ValueError("native queue rejected the terminal task state")
        self.clear()
        return {"mission": mission, "state": state, "reason": reason, "model_requests": 0}

    def verify(self, mission):
        current = self.current
        if current is None or mission != current["mission"] or "generation" not in current:
            raise ValueError("no matching active mission")
        active = self.router.event(op="input_status")["active"]
        if active is None or active["id"] != mission:
            raise ValueError("active mission changed")
        running = current.get("review", current["generation"])
        if active["cancel_requested"]:
            if not running.done():
                return {"mission": mission, "state": "cancelling"}
            return self.stop(mission, active["revision"], "cancelled", "cooperative stop before publication")

        try:
            if not current["generation"].done():
                return {"mission": mission, "state": "generating"}
            if "review" not in current:
                emission, identity = current["generation"].result()
                current["staging"] = tempfile.TemporaryDirectory(prefix=".mission-", dir=self.scope)
                folder = Path(current["staging"].name) / "artifacts"
                folder.mkdir(mode=0o700)
                current["review"] = self.worker.submit(self.review, folder, mission, current["refined_from"],
                                                       current["blueprint"], emission, identity)
                return {"mission": mission, "state": "verifying"}
            if not current["review"].done():
                return {"mission": mission, "state": "verifying"}
            name, result = current["review"].result()
            folder = Path(current["staging"].name) / "artifacts"
            destination = self.directory(mission)
            if os.path.lexists(destination):
                raise ValueError("session output already exists")
            check = self.router.event(op="checkpoint", id=mission, task=1)
            if check["cancel_requested"]:
                active = self.router.event(op="input_status")["active"]
                return self.stop(mission, active["revision"], "cancelled", "cooperative stop before publication")
            os.rename(folder, destination)
        except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError):
            return self.stop(mission, active["revision"], "failed", "registered development or review failed")

        source, receipt = destination / name, destination / "review.json"
        evidence = (f"{receipt} SHA256 {digest(receipt)}" if result is not None
                    else f"registered source only; SHA256 {digest(source)}")
        finished = self.router.event(
            op="complete", id=mission, revision=active["revision"], task=1,
            evidence={"kind": "source_changes", "artifact_ref": str(source), "verification_evidence": evidence},
        )
        if not finished["terminal"] or finished["tasks"][0]["state"] != "done":
            raise ValueError("native queue rejected development completion")
        self.clear()
        response = {"mission": mission, "source": str(source), "interface": str(destination / "interface.json"),
                    "system": str(destination / "system.json"), "model_requests": 0}
        if result is None:
            return {**response, "state": "generated", "execution_authorized": False}
        publish(destination / "accepted.json", {"mission": mission, "receipt_sha256": digest(receipt)})
        return {**response, "state": "verified", "review": str(receipt),
                "executed": result["executed"], "reused": result["reused"]}

    def handle(self, data):
        operation = data.get("op") if isinstance(data, dict) else None
        if not isinstance(operation, str) or operation not in OPERATIONS:
            raise ValueError("unknown standalone session operation")
        fields = OPERATIONS[operation]
        if set(data) != {"op", *fields}:
            raise ValueError("standalone session operation fields do not match")
        if operation == "enqueue":
            return self.router.queue_input(data["text"])
        values = {name: data[name] for name in fields}
        if any(type(value) is not int or value < 1 for value in values.values()):
            raise ValueError("queue IDs must be positive integers")
        if operation == "status":
            return self.router.event(op="input_status")
        if operation == "next":
            return self.plan()
        if operation == "begin":
            return self.begin(data["mission"])
        if operation == "verify":
            return self.verify(data["mission"])
        if operation == "discard":
            result = self.router.event(op="input_discard_plan", id=data["mission"])
            self.current = None
            return result
        if operation == "steer":
            status = self.router.event(op="input_status")
            item = next((entry for entry in status["items"] if entry["id"] == values["item"]), None)
            active = status["active"]
            if item is None or item["mode"] != "queue":
                raise ValueError("unknown or already steered input")
            if active is None or active["id"] != values["mission"] or active["cancel_requested"]:
                raise ValueError("active mission changed or already stopping")
            if not item["text"].startswith("add transition "):
                with tempfile.TemporaryDirectory(prefix=".steer-", dir=self.scope) as scratch:
                    plan = self.plan_request(self.engine, item["text"], Path(scratch))
                    blueprint = development_blueprint(plan)
                    domain = blueprint.get("domain", "metrics")
                    if (domain not in ADAPTER_ARTIFACTS
                            and (domain not in CLI_INVALID_INPUTS or blueprint["language"] not in self.runtimes.executables)):
                        raise ValueError("Steer requires a registered domain and its configured runtime")
            return self.router.event(op="input_steer", **values)
        return self.router.event(op={"remove": "input_remove",
                                     "resolve": "input_resolve_recovery"}[operation], **values)


def serve(scope, prefix, binaries, emit, run, plan_request, runtimes, adapters):
    scope.mkdir(mode=0o700, exist_ok=True)
    scope = own_path(scope.absolute(), directory=True).resolve(strict=True)
    if os.name != "nt" and scope.stat().st_mode & 0o077:
        raise ValueError("session directory must be private to the operator")
    engine, kernel = binaries(prefix)
    marker = scope / "scope.json"
    if not os.path.lexists(marker) and any(path.name != "session.lock" for path in scope.iterdir()):
        raise ValueError("standalone session requires an empty directory")
    owner = {"schema": SCHEMA, "prefix": str(prefix.resolve(strict=True))}
    with session_lock(scope):
        if not os.path.lexists(marker):
            if {path.name for path in scope.iterdir()} != {"session.lock"}:
                raise ValueError("standalone session requires an empty directory")
            publish(marker, owner)
        if read(marker) != owner:
            raise ValueError("standalone session belongs to another installation")
        lexicon = scope / "lexicon.db"
        if not os.path.lexists(lexicon):
            run([engine, "lexicon", "seed", lexicon])
        for path in (lexicon, scope / "profile.db", scope / "queue.db"):
            if os.path.lexists(path):
                own_path(path)
        router = Router(str(engine), str(lexicon), str(scope / "profile.db"),
                        mission=True, generation=True, queue_db=scope / "queue.db")
        session = None
        try:
            with ThreadPoolExecutor(max_workers=1) as worker:
                session = Session(router, scope, engine, kernel, emit, plan_request, runtimes, adapters, worker)
                while raw := sys.stdin.buffer.readline(8193):
                    if len(raw) > 8192 or not raw.endswith(b"\n"):
                        raise ValueError("standalone session request exceeds the line bound")
                    try:
                        reply = {"ok": True, **session.handle(json.loads(raw, object_pairs_hook=unique_object))}
                    except (ValueError, RuntimeError) as error:
                        reply = {"ok": False, "error": str(error)}
                    except (OSError, KeyError, TypeError, subprocess.SubprocessError) as error:
                        reply = {"ok": False, "error": f"session operation failed ({type(error).__name__})"}
                    sys.stdout.buffer.write(encoded(reply) + b"\n")
                    sys.stdout.buffer.flush()
        finally:
            try:
                if session is not None:
                    session.clear()
            finally:
                router.close()

"""Local runtime reviews for the registered non-CLI development artifacts."""
import json
import os
from pathlib import Path
import re
import tempfile

from development_workflow_review import INVALID_INPUTS, digest, runtime_process, verify_program
from projection_binding import unique_object


ADAPTER_ARTIFACTS = {
    "rest_api": ("http_json", "app.py"),
    "workflow_ui": ("browser_html", "index.html"),
    "postgres_database": ("postgresql_19_migration", "schema.sql"),
    "package_release": ("stdin_json_stdout_json", "app.py"),
}
PG_CHECKS = (
    "insert_default", "read", "update", "invalid_status", "blank_title",
    "long_title", "duplicate_key", "rollback",
)
REST_VALIDATOR = r"""
from contextlib import closing
from http.client import HTTPConnection
import json
import runpy
import sys
from threading import Thread

with runpy.run_path(sys.argv[1])["make_server"]() as server:
    if server.server_address[0] != "127.0.0.1":
        raise ValueError("registered API must bind to loopback")
    worker = Thread(target=server.handle_request, daemon=True)
    worker.start()
    with closing(HTTPConnection("127.0.0.1", server.server_port, timeout=3)) as client:
        client.request("POST", "/evaluations", body=sys.stdin.buffer.read(8193),
                       headers={"Content-Type": "application/json"})
        response = client.getresponse()
        body = response.read(16385)
        if len(body) > 16384 or response.getheader("Content-Type") != "application/json":
            raise ValueError("invalid API response envelope")
        if response.status == 400 and json.loads(body) == {"error": "invalid_evaluation"}:
            sys.exit(2)
        if response.status != 200:
            raise ValueError("unexpected API status")
        sys.stdout.buffer.write(body)
"""
UI_VALIDATOR = r"""
const {readFileSync} = require('node:fs');
const vm = require('node:vm');
const html = readFileSync(process.argv[1], 'utf8');
const engines = [...html.matchAll(/<script id="workflow-engine">([\s\S]*?)<\/script>/g)];
if (engines.length !== 1) throw new Error('expected one workflow engine');
const eventInput = JSON.parse(readFileSync(0, 'utf8'));
const context = vm.createContext({eventInput}, {codeGeneration: {strings: false, wasm: false}});
try {
    const result = vm.runInContext(engines[0][1] + '\ncompute(eventInput)', context, {timeout: 500});
    process.stdout.write(JSON.stringify(result));
} catch (error) {
    if (!['invalid event', 'invalid events'].includes(error.message)) throw error;
    process.exitCode = 2;
}
"""


def operator_path(name):
    path = Path(os.environ.get(name, ""))
    if not path.is_absolute() or not path.is_file():
        raise ValueError(f"{name} requires an absolute regular file")
    return path.resolve(strict=True)


class AdapterReviews:
    def __init__(self, selected, runtimes):
        self.selected = frozenset(selected)
        self.runtimes = runtimes
        if "workflow_ui" in self.selected and "javascript" not in runtimes.executables:
            raise ValueError("workflow UI review requires --node-runtime")
        if "postgres_database" in self.selected:
            self.pg_script = operator_path("SCENE_DEV_PG_REVIEW")
            self.pg_sha = os.environ.get("SCENE_DEV_PG_REVIEW_SHA256", "")
            self.pg_image = os.environ.get("SCENE_DEV_PG_IMAGE", "")
            self.pg_governance = operator_path("SCENE_DEV_PG_GOVERNANCE")
            self.pg_governance_sha = digest(self.pg_governance)
            if not re.fullmatch(r"sha256:[0-9a-f]{64}", self.pg_image):
                raise ValueError("PostgreSQL review requires an exact image ID")
            self.check_postgres_binding()

    def check_postgres_binding(self):
        if digest(self.pg_script) != self.pg_sha:
            raise ValueError("PostgreSQL reviewer SHA-256 does not match the approved pin")
        if digest(self.pg_governance) != self.pg_governance_sha:
            raise ValueError("PostgreSQL governance tool changed during the session")

    def identity(self, domain):
        if domain not in self.selected:
            return None
        language = "javascript" if domain == "workflow_ui" else "python"
        result = {**self.runtimes.identity(language), "adapter": domain,
                  "adapter_reviewer_sha256": digest(Path(__file__))}
        if domain == "postgres_database":
            self.check_postgres_binding()
            result.update(image=self.pg_image, postgres_reviewer_sha256=self.pg_sha,
                          governance_sha256=self.pg_governance_sha)
        return result

    def review(self, domain, source, blueprint):
        python = self.runtimes.executables["python"]
        if domain == "postgres_database":
            return self.postgres(python, source, blueprint)
        if domain == "package_release":
            return self.pypi(python, source)
        if domain == "rest_api":
            command = [python, "-I", "-c", REST_VALIDATOR, source]
        else:
            command = [self.runtimes.executables["javascript"], "-e", UI_VALIDATOR, source]
        cases = [(example["input"], example["expected"]) for example in blueprint["examples"]]
        cases.extend((value, None) for value in INVALID_INPUTS)
        return verify_program(command, source.parent, cases, {}, 2), {}

    def postgres(self, python, source, blueprint):
        self.check_postgres_binding()
        reviewed = source.read_bytes()
        with tempfile.TemporaryDirectory(prefix=".postgres-review-", dir=source.parent) as scratch:
            path = Path(scratch) / "schema.sql"
            path.write_bytes(reviewed)
            result = runtime_process(
                [python, "-I", self.pg_script, path, blueprint["name"], blueprint["title_limit"]],
                Path(scratch), timeout=75, extra_env={
                    "SCENE_DEV_PG_IMAGE": self.pg_image,
                    "SCENE_DEV_PG_GOVERNANCE": str(self.pg_governance),
                    "PATH": os.environ.get("PATH", os.defpath),
                },
            )
            if path.is_symlink() or not path.is_file() or path.read_bytes() != reviewed:
                raise ValueError("PostgreSQL review input changed before receipt acceptance")
        if result.returncode or not 0 < len(result.stdout) <= 4096:
            raise ValueError("isolated PostgreSQL review failed")
        report = json.loads(result.stdout, object_pairs_hook=unique_object)
        if not isinstance(report, dict):
            raise ValueError("invalid PostgreSQL reviewer response")
        version = report.get("server_version_num")
        checks = report.get("checks")
        if (type(version) is not int or version // 10000 != 19
                or not isinstance(checks, dict) or set(checks) != set(PG_CHECKS)
                or any(ok is not True for ok in checks.values())):
            raise ValueError("PostgreSQL reviewer did not confirm all PostgreSQL 19 checks")
        self.check_postgres_binding()
        if source.read_bytes() != reviewed:
            raise ValueError("reviewed migration changed before publication")
        return [{"input": name, "actual": True, "exit_code": 0} for name in PG_CHECKS], {
            "server_version_num": version,
        }

    def pypi(self, python, source):
        command = [python, "-I", source]
        sample = {"project": "sampleproject", "version": "4.0.0"}
        disabled = runtime_process(command, source.parent, sample)
        if disabled.returncode != 4 or disabled.stdout:
            raise ValueError("package lookup ran without explicit fetch authorization")
        cases = [
            (sample, {**sample, "requires_python": ">=3.9"}),
            ({"project": "packaging", "version": "24.2"},
             {"project": "packaging", "version": "24.2", "requires_python": ">=3.8"}),
            ({"project": "invalid name", "version": "24.2"}, None),
            ({"project": "packaging", "version": "latest"}, None),
            ({"project": "packaging", "version": "24.2", "destination": "unregistered"}, None),
        ]
        observations = verify_program([*command, "--fetch"], source.parent, cases, {}, 2)
        missing = {"project": "sampleproject", "version": "99999999.0"}
        not_found = runtime_process([*command, "--fetch"], source.parent, missing)
        if not_found.returncode != 3 or not_found.stdout:
            raise ValueError("package lookup did not report the missing release")
        observations.extend((
            {"input": sample, "actual": None, "exit_code": 4, "fetch": False},
            {"input": missing, "actual": None, "exit_code": 3, "fetch": True},
        ))
        return observations, {"origin": "https://pypi.org", "method": "GET"}

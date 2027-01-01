"""Generate standalone source from one natural-language request on stdin."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from development_adapter_review import ADAPTER_ARTIFACTS, AdapterReviews
from development_intake import development_blueprint, encoded
from projection_binding import unique_object


NO_CONSOLE = getattr(subprocess, "CREATE_NO_WINDOW", 0)
MAX_REQUEST_BYTES = 4096


def run(argv, data=None):
    result = subprocess.run(
        [str(part) for part in argv], input=data, capture_output=True, check=True,
        timeout=30, creationflags=NO_CONSOLE,
    )
    return result.stdout


def native_plan(engine, request, workspace):
    lexicon = workspace / "lexicon.db"
    profile = workspace / "profile.db"
    run([engine, "lexicon", "seed", lexicon])
    events = (
        {"mission_event": {"op": "input_enqueue", "text": request}},
        {"mission_event": {"op": "input_next", "id": 1}},
    )
    raw = run(
        [engine, "contextual", lexicon, profile, "--mission", "on", "--constraints", "on",
         "--generation", "on"],
        b"".join(encoded(event) + b"\n" for event in events),
    )
    if len(raw) > 262144:
        raise ValueError("native planning response exceeds bound")
    enqueue, planned = (json.loads(line, object_pairs_hook=unique_object) for line in raw.splitlines())
    if enqueue.get("state") == "rejected" or planned.get("state") == "rejected":
        raise ValueError("native development intake rejected")
    plan = planned["mission"]
    if plan.get("model_calls") != 0:
        raise ValueError("unexpected standalone model request")
    return plan


def installed_binaries(prefix):
    suffix = ".exe" if os.name == "nt" else ""
    binaries = prefix.resolve(strict=True) / "bin"
    return binaries / ("scene-stream" + suffix), binaries / ("boiled-development-kernel" + suffix)


def emit_blueprint(kernel, blueprint):
    raw = run([kernel], encoded(blueprint))
    if len(raw) > 2_000_000:
        raise ValueError("standalone response exceeds bound")
    result = json.loads(raw, object_pairs_hook=unique_object)
    if (result.get("schema") != "development.standalone/v1"
        or result.get("execution_authorized") is not False
        or result.get("managed_executor_attached") is not False
        or result.get("independent_qa") is not False
        or result.get("model_requests") != 0
        or set(result.get("artifacts", {})) != {"interface", "system", "feature"}):
        raise ValueError("standalone artifact contract mismatch")
    return result


def emit_source(prefix, request):
    engine, kernel = installed_binaries(prefix)
    with tempfile.TemporaryDirectory(prefix="scene-standalone-development-") as scratch:
        plan = native_plan(engine, request, Path(scratch))
        if plan.get("state") == "clarify":
            raise ValueError(plan["reason"])
        return emit_blueprint(kernel, development_blueprint(plan))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("prefix", type=Path, help="installation directory containing both executables")
    parser.add_argument("--session-root", type=Path, help="private session directory for registered development")
    parser.add_argument("--node-runtime", type=Path, help="operator-selected Node executable for session QA")
    parser.add_argument("--dotnet-sdk", type=Path, help="operator-selected .NET SDK version directory")
    parser.add_argument("--dotnet-framework", help="operator-selected .NET 10 patch runtime version")
    parser.add_argument("--verify-domain", action="append", choices=ADAPTER_ARTIFACTS, default=[],
                        help="enable runtime review for one registered specialized domain; repeat as needed")
    args = parser.parse_args()
    try:
        if args.session_root is not None:
            from development_session import serve
            from development_workflow_review import WorkflowRuntimes

            runtimes = WorkflowRuntimes(args.node_runtime, args.dotnet_sdk, args.dotnet_framework)
            adapters = AdapterReviews(args.verify_domain, runtimes)
            serve(args.session_root, args.prefix, installed_binaries, emit_blueprint, run, native_plan, runtimes, adapters)
            return 0
        if args.verify_domain or any(option is not None for option in (args.node_runtime, args.dotnet_sdk, args.dotnet_framework)):
            raise ValueError("runtime options require --session-root")
        line = sys.stdin.buffer.read(MAX_REQUEST_BYTES + 3)
        request = line.removesuffix(b"\n").removesuffix(b"\r")
        if not 0 < len(request) <= MAX_REQUEST_BYTES or b"\n" in request or b"\r" in request:
            raise ValueError("provide one nonempty UTF-8 request of at most 4096 bytes")
        sys.stdout.buffer.write(encoded(emit_source(args.prefix, request.decode("utf-8"))) + b"\n")
    except ValueError as error:
        print(str(error), file=sys.stderr)
        return 2
    except (OSError, KeyError, TypeError, AttributeError, subprocess.SubprocessError) as error:
        print(f"Standalone development request could not be completed ({type(error).__name__}).",
              file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())

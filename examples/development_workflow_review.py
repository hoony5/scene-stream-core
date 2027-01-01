"""Run the registered local workflow checks with operator-configured runtimes."""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys

from development_intake import encoded
from projection_binding import unique_object


SOURCE_NAMES = {"python": "app.py", "javascript": "app.cjs", "csharp": "Program.cs"}
INVALID_INPUTS = ({}, [True], [1], ["!"], ["!"] * 129)
CLI_INVALID_INPUTS = {
    "workflow": INVALID_INPUTS,
    "metrics": ({"bad": 1}, [100001], ["1"], [True], [1.5], [0] * 1001),
    "records": (
        {}, [{"op": "unknown"}], [{"op": "put", "key": "x", "value": True}],
        [{"op": "put", "key": "x", "value": 100001}], [{"op": "get", "key": "__proto__"}],
        [{"op": "count", "extra": 1}], [{"op": "put", "key": "x", "value": 1}, {"op": "get"}],
        [{"op": "count"}] * 1001,
    ),
    "grid_game": ({}, [True], ["jump"], ["north"] * 65),
}
NO_CONSOLE = getattr(subprocess, "CREATE_NO_WINDOW", 0)
RUNTIME_ENV = {
    key: value for key, value in os.environ.items()
    if key.casefold() in {
        "systemroot", "systemdrive", "windir", "home", "userprofile", "appdata",
        "localappdata", "tmp", "temp", "tmpdir", "ld_library_path", "dotnet_root",
    }
}
RUNTIME_ENV.update(PYTHONUTF8="1", DOTNET_CLI_TELEMETRY_OPTOUT="1",
                   DOTNET_MULTILEVEL_LOOKUP="0")


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def executable(path):
    path = path.resolve(strict=True)
    if not path.is_file():
        raise ValueError("runtime executable required")
    return path


def runtime_process(command, directory, value=None, timeout=20, *, extra_env=None):
    return subprocess.run(
        tuple(map(str, command)), cwd=directory, env={**RUNTIME_ENV, "DOTNET_CLI_HOME": str(directory), **(extra_env or {})},
        input=encoded(value) if value is not None else b"",
        capture_output=True, timeout=timeout, creationflags=NO_CONSOLE,
    )


def program_cases(blueprint):
    domain = blueprint.get("domain", "metrics")
    examples = [(item["input"], item["expected"]) for item in blueprint["examples"]]
    invalid = list(CLI_INVALID_INPUTS[domain])
    if domain == "grid_game":
        for moves, outcome in examples:
            if outcome["status"] != "running" and len(moves) < 64:
                invalid.append([*moves, "north"])
                break
    return examples + [(value, None) for value in invalid]


class WorkflowRuntimes:
    def __init__(self, node, dotnet_sdk, framework):
        self.executables = {"python": executable(Path(sys.executable))}
        self.csharp = None
        if node is not None:
            self.executables["javascript"] = executable(node)
        if (dotnet_sdk is None) != (framework is None):
            raise ValueError("C# requires both a .NET SDK directory and runtime version")
        if dotnet_sdk is not None:
            if not re.fullmatch(r"10\.0\.[0-9]{1,4}", framework):
                raise ValueError("a .NET 10 runtime version is required")
            sdk = dotnet_sdk.resolve(strict=True)
            if sdk.parent.name != "sdk":
                raise ValueError(".NET SDK path must be a version under the sdk directory")
            dotnet_root = sdk.parents[1]
            host = executable(dotnet_root / ("dotnet.exe" if os.name == "nt" else "dotnet"))
            roslyn = sdk / "Roslyn/bincore"
            compiler = executable(roslyn / "csc.dll")
            pack = dotnet_root / "packs/Microsoft.NETCore.App.Ref" / framework / "ref/net10.0"
            references = sorted(pack.glob("*.dll"))
            shared = dotnet_root / "shared/Microsoft.NETCore.App" / framework
            hostfxr = dotnet_root / "host/fxr" / framework
            if not references or not shared.is_dir() or not hostfxr.is_dir():
                raise ValueError("the configured .NET reference pack, runtime and host must exist")
            dependencies = sorted(path for directory in (roslyn, shared, hostfxr)
                                  for path in directory.iterdir() if path.is_file())
            self.executables["csharp"] = host
            self.csharp = (compiler, references, framework, dependencies)

    def identity(self, language):
        tool = self.executables.get(language)
        if tool is None:
            raise ValueError("operator runtime is missing for the requested language")
        result = {"executable": str(tool), "sha256": digest(tool), "reviewer_sha256": digest(Path(__file__))}
        if language == "python":
            import _json
            result.update(version=sys.version, json_sha256=digest(Path(json.__file__)))
            if getattr(_json, "__file__", None):
                result["json_extension_sha256"] = digest(Path(_json.__file__))
        if language == "csharp":
            compiler, references, framework, dependencies = self.csharp
            pins = [(str(path), digest(path)) for path in [compiler, *references, *dependencies]]
            result.update(framework=framework, compiler_inputs_sha256=hashlib.sha256(encoded(pins)).hexdigest())
        return result

    def prepare(self, language, artifact, directory):
        tool = self.executables[language]
        if language == "python":
            return [tool, "-I", artifact]
        if language == "javascript":
            return [tool, artifact]
        compiler, references, framework, _ = self.csharp
        target = directory / "Program.dll"
        config = {"runtimeOptions": {"tfm": "net10.0", "rollForward": "Disable",
                  "framework": {"name": "Microsoft.NETCore.App", "version": framework}}}
        (directory / "Program.runtimeconfig.json").write_bytes(encoded(config))
        args = [tool, compiler, "/nologo", "/noconfig", "/nostdlib+", "/target:exe",
                "/langversion:14.0", "/warnaserror+", f"/out:{target}", artifact.name]
        args.extend(f"/reference:{reference}" for reference in references)
        result = runtime_process(args, directory, timeout=45)
        if result.returncode or not target.is_file():
            raise ValueError("generated C# compilation failed")
        return [tool, "exec", "--fx-version", framework, target]


def verify_program(command, directory, cases, previous, rejection):
    observations = []
    for value, expected in cases:
        key = encoded(value)
        if key in previous:
            observations.append(previous[key])
            continue
        result = runtime_process(command, directory, value)
        if expected is None:
            if result.returncode != rejection or result.stdout:
                raise ValueError("registered program rejection check failed")
            actual = None
        else:
            if result.returncode:
                raise ValueError("registered program runtime failed")
            actual = json.loads(result.stdout, object_pairs_hook=unique_object)
            if actual != expected:
                raise ValueError("registered program output check failed")
        observations.append({"input": value, "actual": actual, "exit_code": result.returncode})
    return observations

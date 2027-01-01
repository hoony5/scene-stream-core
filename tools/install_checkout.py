"""Install both source candidate CLIs into a new user-selected prefix."""
import argparse
from contextlib import ExitStack
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

REPO = Path(__file__).resolve().parents[1]
KERNEL = REPO / "tools/development-kernel"
NO_CONSOLE = getattr(subprocess, "CREATE_NO_WINDOW", 0)


def run(args, *, stdin=None, capture=False):
    streams = {"capture_output": capture}
    if os.name == "nt" and not capture:
        streams = {"stdout": sys.stdout, "stderr": sys.stderr}
    completed = subprocess.run(
        [str(arg) for arg in args], cwd=REPO, input=stdin, check=True,
        creationflags=NO_CONSOLE, **streams,
    )
    return completed.stdout


def windows_build_directory(prefix):
    # MSVC's linker can reject long paths to Cargo's intermediate executables.
    if configured := os.environ.get("CARGO_TARGET_DIR"):
        directory = (REPO / configured).resolve()
        if directory.is_relative_to(prefix.resolve()):
            raise ValueError("CARGO_TARGET_DIR must be outside the new installation prefix")
        directory.mkdir(parents=True, exist_ok=True)
        return tempfile.TemporaryDirectory(prefix="scene-build-", dir=directory)
    default = Path(tempfile.gettempdir()).resolve()
    local_app_data = os.environ.get("LOCALAPPDATA")
    if local_app_data:
        user_temp = Path(local_app_data) / "Temp"
        if user_temp.is_absolute() and user_temp.is_dir():
            user_temp = user_temp.resolve()
            if (user_temp.drive.casefold() == default.drive.casefold()
                and len(str(user_temp)) < len(str(default))):
                try:
                    return tempfile.TemporaryDirectory(prefix="scene-build-", dir=user_temp)
                except PermissionError:
                    pass
    return tempfile.TemporaryDirectory(prefix="scene-build-", dir=default)


def move_staged_entry(source, destination):
    if os.name == "nt":
        # A newly checked executable can be briefly held open by Windows.
        for delay in (0.05, 0.1, 0.2, 0.4, 0.8):
            try:
                source.rename(destination)
                return
            except PermissionError as error:
                if error.winerror not in (5, 32, 33) or os.path.lexists(destination):
                    raise
                time.sleep(delay)
    source.rename(destination)


def verify_install(prefix):
    suffix = ".exe" if os.name == "nt" else ""
    engine = prefix / "bin" / ("scene-stream" + suffix)
    kernel = prefix / "bin" / ("boiled-development-kernel" + suffix)
    with tempfile.TemporaryDirectory(prefix="scene-stream-install-") as name:
        scratch = Path(name)
        database = scratch / "lexicon.db"
        run([engine, "lexicon", "seed", database])
        if not database.is_file() or not database.stat().st_size:
            raise RuntimeError("installed Scene Stream did not produce a lexicon database")
        blueprint = {
            "name": "install_smoke", "language": "python",
            "metrics": [{"name": "total", "steps": [], "reduce": "sum"}],
            "examples": [{"input": [], "expected": {"total": 0}},
                         {"input": [1, 2], "expected": {"total": 3}}],
        }
        artifact = json.loads(run([kernel], stdin=json.dumps(blueprint).encode(), capture=True))
        if artifact["execution_authorized"] or artifact["model_requests"] != 0:
            raise RuntimeError("standalone kernel returned unexpected execution authority")
        program = scratch / "app.py"
        program.write_text(artifact["artifacts"]["feature"]["source"], encoding="utf-8")
        observed = run([sys.executable, "-I", program], stdin=b"[-4, 7, 8]", capture=True)
        if json.loads(observed) != {"total": 11}:
            raise RuntimeError("installed kernel failed the independent runtime check")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("prefix", type=Path, help="new installation directory")
    args = parser.parse_args()
    prefix = args.prefix.absolute()
    if prefix.exists() or prefix.is_symlink():
        parser.error("the installation directory already exists")
    with ExitStack() as temporary:
        workspace = Path(temporary.enter_context(
            tempfile.TemporaryDirectory(prefix=".scene-stream-install-", dir=prefix.parent)
        ))
        staging = workspace / "prefix"
        target = workspace / "target"
        if os.name == "nt":
            target = Path(temporary.enter_context(windows_build_directory(prefix)))
        for crate in (REPO, KERNEL):
            run(["cargo", "install", "--locked", "--path", crate, "--root", staging,
                 "--target-dir", target])
        verify_install(staging)
        try:
            prefix.mkdir(exist_ok=False)
        except FileExistsError:
            parser.error("the installation directory already exists")
        moved = []
        try:
            for entry in sorted(staging.iterdir(), key=lambda item: item.name == "bin"):
                move_staged_entry(entry, prefix / entry.name)
                moved.append(entry.name)
        except BaseException:
            for entry in reversed(moved):
                move_staged_entry(prefix / entry, staging / entry)
            prefix.rmdir()
            raise
    print(f"Installed and checked both CLIs in {prefix / 'bin'}")


if __name__ == "__main__":
    main()

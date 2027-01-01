"""Opt-in, task-owned reusable VS Code session; no attachment to user editors."""
import json
import os
from pathlib import Path
import secrets
import sys
import socket
import subprocess
import time

class Session:
    def __init__(self, root, code, entries, idle_seconds=60):
        if type(idle_seconds) is not int or not 5 <= idle_seconds <= 600:
            raise ValueError("editor idle lease")
        self.root = Path(root).resolve()
        if sys.platform=="darwin" and len(os.fsencode(self.root/"profile"))>85:
            raise ValueError("use a short isolated session path on macOS")
        self.root.mkdir(mode=0o700, parents=True, exist_ok=False)
        self.project = self.root / "switch-web-qa"
        self.project.mkdir()
        ext = self.root / "extension"
        ext.mkdir()
        self.token = secrets.token_hex(32)
        self.entries = {e["name"]: e for e in entries}
        if not 1 <= len(entries) <= 32 or len(self.entries) != len(entries):
            raise ValueError("entry count")
        import re
        for e in entries:
            if not re.fullmatch(r"[a-z0-9-]{1,40}\.html", e["name"]):
                raise ValueError("entry identity")
            (self.project / e["name"]).write_bytes(e["before"].encode())
        config = self.project / "session.json"
        with os.fdopen(os.open(config, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w", encoding="utf-8") as f:
            json.dump({"token": self.token, "entries": entries, "idle_seconds": idle_seconds}, f)
        (ext / "package.json").write_text(json.dumps({"name":"scene-owned-session","publisher":"scene-local","version":"0.0.1","engines":{"vscode":"^1.85.0"},"main":"./extension.js","activationEvents":[]}), encoding="utf-8")
        (ext / "extension.js").write_text("exports.activate=()=>{};",encoding="utf-8")
        (ext / "test.js").write_bytes(Path(__file__).with_suffix(".cjs").read_bytes())
        settings=self.root/"profile"/"User"
        settings.mkdir(parents=True)
        (settings/"settings.json").write_text(json.dumps({"workbench.startupEditor":"none","workbench.welcomePage.walkthroughs.openOnInstall":False,"chat.disableAIFeatures":True,"telemetry.telemetryLevel":"off"}),encoding="utf-8")
        self.proc = None
        self.code = str(Path(code).resolve(strict=True))
    def start(self):
        if self.proc is not None: raise ValueError("already started")
        start = time.perf_counter()
        log=(self.root/"editor-start.log").open("wb")
        self.proc = subprocess.Popen([self.code,"--new-window","--wait","--skip-welcome","--skip-release-notes","--user-data-dir",str(self.root/"profile"),"--extensions-dir",str(self.root/"extensions"),"--disable-extensions",f"--extensionDevelopmentPath={self.root/'extension'}",f"--extensionTestsPath={self.root/'extension'/'test.js'}",str(self.project)],stdout=log,stderr=subprocess.STDOUT)
        log.close()
        try:
            while time.perf_counter()-start < 25:
                if self.proc.poll() is not None: raise RuntimeError("editor exited")
                ready = self.project/"ready.json"
                if ready.exists():
                    try: json.loads(ready.read_text(encoding="utf-8")); return (time.perf_counter()-start)*1000
                    except json.JSONDecodeError: pass
                time.sleep(.025)
            raise TimeoutError("editor startup")
        except BaseException:
            self.proc.terminate()
            self.proc.wait(timeout=5)
            raise
    def close(self):
        if self.proc and self.proc.poll() is None:
            try:
                if request(self.project, "close") != {"closed":True}: raise RuntimeError("close")
                self.proc.wait(timeout=10)
                if self.proc.returncode: raise RuntimeError("editor exit")
            except BaseException:
                # Only the explicitly created process; never kill installed/user sessions.
                if self.proc.poll() is None:
                    self.proc.terminate()
                    self.proc.wait(timeout=5)
                raise

def request(project, operation, name=None):
    project=Path(project).resolve(strict=True)
    config=json.loads((project/"session.json").read_text(encoding="utf-8"))
    ready=json.loads((project/"ready.json").read_text(encoding="utf-8"))
    port=ready["port"]
    if type(port) is not int or not 1<=port<=65535: raise ValueError("port")
    q={"token":config["token"],"op":operation}
    if name is not None: q["name"]=name
    with socket.create_connection(("127.0.0.1",port),timeout=5) as s:
        s.sendall(json.dumps(q).encode()+b"\n")
        with s.makefile("rb") as f: line=f.readline(4097)
    if len(line)>4096 or not line.endswith(b"\n"): raise RuntimeError("response framing")
    result=json.loads(line)
    if "error" in result: raise RuntimeError("operation not verified")
    if operation=="edit":
        entry=next(e for e in config["entries"] if e["name"]==name)
        file=project/name
        if result.get("name")!=name or file.is_symlink() or file.resolve().parent!=project or file.read_bytes()!=entry["after"].encode(): raise RuntimeError("independent readback")
    return result

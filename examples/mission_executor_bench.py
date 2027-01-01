"""FS-55: compare unbound ingress and verify actual fixed-scope Git/file effects.
WAV replay is digital TTS/ASR, not microphone or speaker testing."""
import argparse
import ctypes
import json
import os
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

p = argparse.ArgumentParser()
for key in ("before", "after", "whisper", "model", "wav_dir"):
    p.add_argument(key, type=Path)
p.add_argument("--reply-events", type=Path, help="save distinct actual TTS requests to a new UTF-8 JSONL file")
a = p.parse_args()
reply_events = {}
root = Path(__file__).resolve().parents[1]
before, after, whisper, model, wav_dir = [getattr(a, k).resolve(strict=True) for k in ("before", "after", "whisper", "model", "wav_dir")]
git = shutil.which("git")
assert git
win = os.name == "nt"
text = "회귀 테스트 실행하고 통과하면 문서 만들어줘 아니면 문서 수정해줘"
bindings = [
    {"capability": ["operate", "qa_runner", None, "run", "test_suite", "test_report"], "operation": "qa.compare"},
    {"capability": ["general", "document_editor", None, "create", "document", "document"], "operation": "doc.create"},
    {"capability": ["general", "document_editor", None, "edit", "document", "document"], "operation": "doc.edit"},
]
env = dict(os.environ, PYTHONUTF8="1")


def measured(args):
    if not win:
        args = ["/usr/bin/time", "-l", *args]
    start = time.perf_counter()
    proc = subprocess.Popen(list(map(str, args)), stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8", env=env, cwd=root)
    out, err = proc.communicate(timeout=120)
    ms = (time.perf_counter() - start)*1000
    if win:
        class PMC(ctypes.Structure):
            _fields_ = [("cb", ctypes.c_ulong), ("PageFaultCount", ctypes.c_ulong)] + [(x, ctypes.c_size_t) for x in ("PeakWorkingSetSize", "WorkingSetSize", "QuotaPeakPagedPoolUsage", "QuotaPagedPoolUsage", "QuotaPeakNonPagedPoolUsage", "QuotaNonPagedPoolUsage", "PagefileUsage", "PeakPagefileUsage")]
        m = PMC()
        m.cb = ctypes.sizeof(m)
        rss = m.PeakWorkingSetSize/1048576 if ctypes.windll.psapi.GetProcessMemoryInfo(ctypes.c_void_p(int(proc._handle)), ctypes.byref(m), m.cb) else None
    else:
        match = re.search(r"(\d+)\s+maximum resident set size", err)
        rss = int(match[1])/1048576 if match else None
    assert proc.returncode == 0, (proc.returncode, err[-1000:])
    rows = [json.loads(line) for line in out.splitlines()]
    reply = next(x for x in rows if x.get("id") == 1 and "state" in x)
    return reply, ms, rss, rows


with tempfile.TemporaryDirectory(prefix="scene-executor-bench-") as temp:
    work = Path(temp)
    lex = work/"lex.db"
    subprocess.run([str(after), "lexicon", "seed", str(lex)], check=True, stdout=subprocess.DEVNULL)
    def ingress(exe, folder, audio=None, manifest=None, sentence=text):
        args = [exe, "assist"]
        if audio:
            args += ["--wav", audio, "--whisper", whisper, "--model", model, "--lang", "ko"]
        else:
            args += ["--text", sentence]
        args += ["--tts-request", "--", root/"config/runtime.json", "--lexicon", lex, "--context", folder/"profile.db", "--mission", "on"]
        if manifest:
            args += ["--mission-executor", manifest]
        return measured(args)

    def fixture(name, passed, mode="normal"):
        folder = work/name
        folder.mkdir()
        (folder/"qa-scope.marker").write_bytes(b"scene-mission-qa-v1\n")
        (folder/"expected.txt").write_bytes(b"42\n")
        (folder/"observed.txt").write_bytes(b"42\n" if passed else b"43\n")
        (folder/"existing.txt").write_bytes(b"original\n")
        args = [str(root/"examples/mission_executor_fixture.py"), str(folder), git]
        if mode == "bad_response":
            args += ["--fail-response"]
        manifest = folder/"manifest.json"
        manifest.write_text(json.dumps({"program":sys.executable, "args":args, "scope":"isolated-qa", "bindings":bindings[:-1] if mode=="unregistered" else bindings}), encoding="utf-8")
        return folder, manifest

    def check(folder, reply, expected):
        created = (folder/"created.txt").exists()
        edited = (folder/"existing.txt").read_bytes() != b"original\n"
        started = (folder/"adapter-started").exists()
        report = (folder/"report.json").exists()
        state = reply["state"]
        if expected == "rejected":
            return state == "rejected" and not any((started, report, created, edited))
        if expected == "bad_response":
            return state == "unknown" and started and report and not created and not edited
        counts = reply.get("detail",{}).get("status",{}).get("counts",{})
        if not report or json.loads((folder/"report.json").read_text()) != {"exit": 0 if (folder/"expected.txt").read_bytes() == (folder/"observed.txt").read_bytes() else 1, "outcome": "passed" if (folder/"expected.txt").read_bytes() == (folder/"observed.txt").read_bytes() else "failed"}:
            return False
        if created and (folder/"created.txt").read_bytes() != b"verified report\n":
            return False
        if (folder/"existing.txt").read_bytes() != (b"verified report\n" if expected[1] else b"original\n"):
            return False
        return state == "verified" and started and counts.get("failed")==0 and counts.get("done")==1+sum(expected) and (created, edited)==expected

    paired = {"before":[], "after":[]}
    for i in range(12):
        replies = {}
        for name, exe in ([("before",before),("after",after)] if i%2==0 else [("after",after),("before",before)]):
            folder = work/f"default-{i}-{name}"
            folder.mkdir()
            reply, ms, rss, _ = ingress(exe,folder)
            replies[name] = reply
            paired[name].append((ms,rss))
        assert replies["before"]["mission"] == replies["after"]["mission"] and replies["after"]["state"] == "unbound"
    for name, rows in paired.items():
        print(json.dumps({"mode":name,"n":len(rows),"median_ms":statistics.median(x[0] for x in rows),"max_rss_mib":max((x[1] for x in rows if x[1] is not None),default=None)}),flush=True)
    errors = 0
    for i in range(8):
        mode = ("normal","normal","unregistered","bad_response")[i%4]
        passed = i%2==0
        folder, manifest = fixture(f"text-{i}",passed,mode)
        reply, ms, rss, rows = ingress(after,folder,manifest=manifest)
        expected = (passed,not passed) if mode=="normal" else ("rejected" if mode=="unregistered" else "bad_response")
        ok = check(folder,reply,expected)
        errors += not ok
        print(json.dumps({"test":f"text-{i}","mode":mode,"ok":ok,"state":reply["state"],"ms":ms,"rss_mib":rss}),flush=True)
    for name,passed,expected in [("B01",True,(True,True)),("B01",False,(False,False)),("B02",True,(True,False)),("B02",False,(False,True)),("B03",True,(False,True)),("B03",False,(True,False))]:
        folder, manifest = fixture(f"audio-{name}-{passed}",passed)
        reply, ms, rss, rows = ingress(after,folder,audio=wav_dir/(name+".wav"),manifest=manifest)
        ok = check(folder,reply,expected)
        errors += not ok
        event = next((x for x in rows if x.get("event")=="assist_tts_request"),None)
        tts = event.get("text") if event else None
        if ok and event:
            reply_events[tts] = event
        print(json.dumps({"test":name,"actual_test_passed":passed,"ok":ok,"state":reply["state"],"ms":ms,"rss_mib":rss,"tts":tts}),flush=True)
    if a.reply_events and not errors:
        with a.reply_events.open("x",encoding="utf-8") as f:
            for event in reply_events.values():
                f.write(json.dumps(event,ensure_ascii=False)+"\n")
    print(json.dumps({"total":14,"failed":errors}),flush=True)
    if errors:
        raise SystemExit(1)

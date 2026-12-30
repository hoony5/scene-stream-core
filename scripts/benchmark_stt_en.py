"""FS-119: English synthetic file-input benchmark, no API or execution authority."""
import argparse
import hashlib
import json
import platform
import re
import statistics
import subprocess
import tempfile
import time
import wave
from pathlib import Path

from stt_setup import digest, provision

def words(text):
    return re.findall(r"[a-z]+", text.lower())

def distance(a, b):
    row = list(range(len(b)+1))
    for i, x in enumerate(a, 1):
        new = [i]
        for j, y in enumerate(b, 1):
            new.append(min(new[-1]+1, row[j]+1, row[j-1]+(x != y)))
        row = new
    return row[-1]

def run(command, timeout):
    start = time.perf_counter()
    proc = subprocess.run([str(x) for x in command], capture_output=True, timeout=timeout)
    return proc, round((time.perf_counter()-start)*1000, 2)

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--target-dir", type=Path, required=True)
    p.add_argument("--engine", type=Path, required=True)
    p.add_argument("--fixtures", type=Path, required=True)
    p.add_argument("--model", choices=("tiny","base","small"), default="base")
    p.add_argument("--output", type=Path, required=True)
    a = p.parse_args()
    if a.output.exists():
        p.error("use a new output file")
    receipt = provision(a.target_dir, a.model, False)
    manifest = json.loads((a.fixtures/"manifest.json").read_text(encoding="utf-8"))
    rows = []
    with tempfile.TemporaryDirectory(prefix="scene-stt-en-") as td:
        cfg=Path(td)/"runtime.json"
        cfg.write_text(json.dumps({"commands":{"stats":{"op":"scene.stats","params":{}}},
            "recipes":{},"triggers":[],"allow":[],"autonomous":[]}),encoding="utf-8")
        for fixture in manifest["fixtures"]:
            name = fixture["file"]
            if Path(name).name != name:
                raise ValueError("fixture filename must be a leaf")
            wav = a.fixtures/name
            if digest(wav) != fixture["sha256"]:
                raise ValueError("fixture digest mismatch")
            with wave.open(str(wav), "rb") as f:
                if (f.getnchannels(),f.getsampwidth(),f.getframerate()) != (1,2,16000):
                    raise ValueError("invalid WAV format")
                duration = f.getnframes()/16000
            if not 0 < duration <= 10:
                raise ValueError("fixture outside Rust ingress bound")
            row = {**fixture,"audio_seconds":duration,"cli_ms":None,"assist_ms":None,
                   "transcript":None,"word_errors":None,"char_errors":None,"ingress_pass":False}
            ref=words(fixture["reference"])
            row.update(reference_words=len(ref),reference_chars=len("".join(ref)))
            try:
                proc, row["cli_ms"] = run([receipt["executable"],"-m",receipt["model_path"],"-f",wav,
                    "-l","en","-t","4","-nt","-np"],90)
                if proc.returncode:
                    row["error"]="cli_exit_"+str(proc.returncode)
                else:
                    row["transcript"]=proc.stdout.decode("utf-8").strip()
                    hyp=words(row["transcript"])
                    row["word_errors"]=distance(ref,hyp)
                    row["char_errors"]=distance("".join(ref),"".join(hyp))
                proc, row["assist_ms"]=run([a.engine,"assist","--wav",wav,"--whisper",receipt["executable"],
                    "--model",receipt["model_path"],"--lang","en","--",cfg],120)
                if not proc.returncode:
                    events=[json.loads(line) for line in proc.stdout.decode("utf-8").splitlines() if line.startswith("{")]
                    ingress=next((e for e in events if e.get("event")=="assist_input"),{})
                    end=next((e for e in events if e.get("event")=="assist_end"),{})
                    row["ingress_pass"]=(ingress.get("backend")=="local_whisper_cli" and ingress.get("audio_ms",0)>0
                        and ingress.get("voice")=="final" and end.get("session_closed") is True)
                if not row["ingress_pass"]:
                    row["assist_error"]="ingress_or_session_contract_failed"
            except (subprocess.TimeoutExpired, UnicodeError, ValueError, OSError) as e:
                row["error"]=type(e).__name__
            rows.append(row)
    measured=[r for r in rows if r["word_errors"] is not None]
    def summarize(rs):
        n=sum(r["reference_words"] for r in rs)
        c=sum(r["reference_chars"] for r in rs)
        return {"measured":len(rs),"word_errors":sum(r["word_errors"] for r in rs),"reference_words":n,
                "wer_pct":round(100*sum(r["word_errors"] for r in rs)/n,2) if n else None,
                "char_errors":sum(r["char_errors"] for r in rs),"reference_chars":c,
                "cer_pct":round(100*sum(r["char_errors"] for r in rs)/c,2) if c else None,
                "exact_matches":sum(r["word_errors"]==0 for r in rs),
                "cli_p50_ms":statistics.median(r["cli_ms"] for r in rs) if rs else None}
    report={"scope":"synthetic English Windows SAPI file input; no human speech or model/API task measurement",
        "platform":platform.system(),"arch":platform.machine(),"python":platform.python_version(),
        "model":a.model,"source_rev":receipt["source_rev"],"model_rev":receipt["model_rev"],
        "model_sha256":receipt["model_sha256"],"engine_sha256":digest(a.engine),
        "voice":manifest["voice"],"culture":manifest["culture"],"threads":4,
        "planned":len(rows),"ingress_pass":sum(r["ingress_pass"] for r in rows),
        "aggregate":summarize(measured),"by_rate":{str(rate):summarize([r for r in measured if r["rate"]==rate])
            for rate in sorted({r["rate"] for r in rows})},"rows":rows}
    with a.output.open("x",encoding="utf-8") as out:
        json.dump(report,out,indent=2,ensure_ascii=True)
        out.write("\n")
    print(json.dumps({k:v for k,v in report.items() if k!="rows"}))
    return 0 if len(measured)==len(rows) and report["ingress_pass"]==len(rows) else 2

if __name__=="__main__":
    raise SystemExit(main())

"""Opt-in, offline personal-use OmniVoice status bank. Run on an approved GPU."""
import argparse
import json
import os
import re
import sys
from pathlib import Path
import tempfile
import time

def requests(stream):
    """A trusted local Rust stdout pipe, not an arbitrary narration/command API."""
    count = 0
    while line := stream.readline(65537):
        if len(line) > 65536:
            raise ValueError("request line bound")
        event = json.loads(line)
        if not isinstance(event, dict) or event.get("event") != "assist_tts_request":
            continue
        state, text = event.get("state"), event.get("text")
        if not isinstance(state, str) or not isinstance(text, str):
            raise ValueError("request schema")
        if state == "verified":
            valid = text == "요청을 완료했습니다." or re.fullmatch(r"현재 화면에서 객체 [0-9]{1,20}개를 확인했습니다\.|화면 객체 [0-9]{1,20}개 중 [0-9]{1,20}개를 조회했습니다\.|조회 [0-9]{1,20}건을 완료했습니다\.|변경 기록 [0-9]{1,20}건을 조회했습니다\.|작업 [1-8]개를 검증 완료했습니다\. 조건에 따라 [0-7]개는 실행하지 않았습니다\.", text)
        else:
            valid = state != "no_speech" and text == "명령을 확인할 수 없습니다."
        if not valid or count >= 32:
            raise ValueError("request text/count bound")
        count += 1
        yield f"reply-{count:02d}", text


def main():
    p = argparse.ArgumentParser()
    p.add_argument("model", type=Path)
    p.add_argument("output", type=Path)
    p.add_argument("--requests", action="store_true", help="read up to 32 bounded Rust result events from stdin")
    p.add_argument("--reuse-identical", action="store_true", help="reuse the immediately preceding exact narration waveform (format-checked, not speech-verified)")
    p.add_argument("--device", choices=("cuda", "mps"), default="cuda", help="explicit GPU backend; no fallback")
    a = p.parse_args()
    if a.reuse_identical and not a.requests:
        p.error("reuse requires --requests")
    model = a.model.resolve(strict=True)
    out = a.output.absolute()
    if not model.is_dir() or out.exists() or not out.parent.is_dir():
        raise ValueError("existing model and new output directory required")
    os.environ["HF_HUB_OFFLINE"] = "1"
    os.environ["TRANSFORMERS_OFFLINE"] = "1"
    import torch
    import soundfile as sf
    from omnivoice import OmniVoice
    if a.device == "cuda":
        admitted = torch.cuda.is_available() and torch.cuda.mem_get_info()[0] >= 5 * 1024**3
        device, synchronize = "cuda:0", torch.cuda.synchronize
    else:
        admitted = (sys.platform == "darwin" and torch.backends.mps.is_available()
                    and torch.mps.recommended_max_memory() - torch.mps.driver_allocated_memory() >= 5 * 1024**3)
        device, synchronize = "mps", torch.mps.synchronize
    if not admitted:
        raise RuntimeError("GPU memory admission denied; no automatic fallback")
    start = time.perf_counter()
    engine = OmniVoice.from_pretrained(str(model), device_map=device, dtype=torch.float16)
    synchronize()
    print(json.dumps({"load_ms": (time.perf_counter()-start)*1000}), flush=True)
    jobs = requests(sys.stdin.buffer) if a.requests else (
        ("verified", "요청을 완료했습니다."), ("unverified", "명령을 확인할 수 없습니다.")
    )
    with tempfile.TemporaryDirectory(prefix=".scene-status-", dir=out.parent) as tmp:
        bank = Path(tmp) / "bank"
        bank.mkdir()
        previous = None
        for key, text in jobs:
            start = time.perf_counter()
            path = bank / (key + ".wav")
            reused = a.reuse_identical and previous is not None and previous[0] == text
            if reused:
                with path.open("xb") as f:
                    f.write(previous[1])
                expected_frames = previous[2]
            else:
                audio = engine.generate(text=text, instruct="female, young adult")[0]
                synchronize()
                if not 0 < len(audio) <= 240000:
                    raise ValueError("status duration bound")
                expected_frames = len(audio)
                sf.write(path, audio, 24000, subtype="PCM_16")
            info = sf.info(path)
            if info.samplerate != 24000 or info.channels != 1 or info.frames != expected_frames or info.subtype != "PCM_16":
                raise ValueError("unexpected generated audio format")
            if a.reuse_identical and not reused:
                previous = (text, path.read_bytes(), expected_frames)
            if a.requests:
                # New directory ownership is reserved before publishing the first reply.
                if key == "reply-01":
                    out.mkdir()
                os.link(path, out / path.name)
                path.unlink()
            print(json.dumps({"state": key, "reused": bool(reused), "generation_ms": (time.perf_counter()-start)*1000,
                              "audio_ms": info.frames/24, "path": str(out / (key + ".wav"))}), flush=True)
        # Reserve exclusively; never replace an existing bank.
        if not a.requests:
            out.mkdir()
            for path in bank.iterdir():
                os.link(path, out / path.name)
    print(json.dumps({"status_bank": str(out) if out.exists() else None}), flush=True)

if __name__ == "__main__":
    main()

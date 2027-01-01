"""FS-15 opt-in local speech adapter. Explicit WAV files only; no mic or auto execution."""
import argparse
import http.client
import io
import json
from pathlib import Path
import socket
import subprocess
import time
import uuid
import wave
from job_space import Job

DEFAULT_GLOSSARY = "객체, 노드, 변경사항, 리비전, 조회, 화면 상태, 유튜브."

class UnixHTTP(http.client.HTTPConnection):
    def __init__(self, path):
        super().__init__("localhost", timeout=30)
        self.path = path
    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(self.timeout)
        self.sock.connect(self.path)

class Speech:
    def __init__(self, model, translate=False, glossary=None, language="ko", digital_vad=False, job_parent=None):
        self.model = str(Path(model).resolve(strict=True))
        self.translate = translate
        self.glossary = glossary
        if language not in ("ko", "en"): raise ValueError("unsupported language")
        self.language = language
        self.prompt_cache = {}
        self.digital_vad = digital_vad
        self.job_parent=job_parent
    def __enter__(self):
        self.temp = Job("asr",parent_id=self.job_parent)
        self.path = str(self.temp.path / "asr.sock")
        self.started = time.monotonic()
        self.proc = None
        try:
            self.proc = subprocess.Popen(
                ["whisper-server", "-m", self.model, "-l", self.language, "-t", "4",
                 "-nt", "--host", self.path] + (["-tr"] if self.translate else [])
                + (["--prompt", self.glossary] if self.glossary else []),
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, pass_fds=(self.temp.fd,))
            self.temp.attach_child(self.proc.pid)
            until = time.monotonic() + 45
            while time.monotonic() < until:
                if self.proc.poll() is not None:
                    raise RuntimeError("whisper-server exited at startup")
                try:
                    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
                        s.connect(self.path)
                    self.startup_ms = (time.monotonic()-self.started)*1000
                    return self
                except OSError:
                    time.sleep(.05)
            raise TimeoutError("speech server startup")
        except BaseException:
            self.__exit__()
            raise
    def __exit__(self, *_):
        if self.proc is not None and self.proc.poll() is None:
            self.proc.terminate()
            try: self.proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait(timeout=5)
        self.temp.close()
    def transcribe(self, wav, *, prompt=None, language=None):
        language = language or self.language
        if language not in ("ko", "en"): raise ValueError("unsupported language")
        if prompt is not None and (len(prompt.encode()) > 256 or any(ord(c)<32 for c in prompt)):
            raise ValueError("invalid prompt")
        p = Path(wav)
        if not p.is_file() or p.stat().st_size > 2_000_000:
            raise ValueError("WAV file must be at most 2 MB")
        started=time.monotonic()
        with p.open("rb") as f: wav_bytes=f.read(2_000_001)
        if len(wav_bytes)>2_000_000:raise ValueError("WAV file too large")
        with wave.open(io.BytesIO(wav_bytes), "rb") as w:
            if (w.getnchannels(),w.getsampwidth(),w.getframerate(),w.getcomptype()) != (1,2,16000,"NONE") or not 0 < w.getnframes() <= 960000:
                raise ValueError("expected 16kHz mono PCM16 WAV, 0..60 seconds")
            frames=w.getnframes()
            duration = frames/16000
            pcm=w.readframes(w.getnframes()) if self.digital_vad else None
        if pcm is not None:
            if len(pcm)!=frames*2:raise ValueError("truncated PCM")
            if pcm == pcm[:2]*(len(pcm)//2):
                return "",(time.monotonic()-started)*1000,duration
        boundary = uuid.uuid4().hex
        fields = {"response_format": "json", "language": language}
        if prompt is not None: fields["prompt"] = prompt
        body = (f'--{boundary}\r\nContent-Disposition: form-data; name="file"; filename="input.wav"\r\nContent-Type: audio/wav\r\n\r\n'.encode()
                + wav_bytes + b"\r\n"
                + b"".join(f'--{boundary}\r\nContent-Disposition: form-data; name="{k}"\r\n\r\n{v}\r\n'.encode() for k,v in fields.items())
                + f"--{boundary}--\r\n".encode())
        c = UnixHTTP(self.path)
        try:
            c.request("POST","/inference",body,{"Content-Type":f"multipart/form-data; boundary={boundary}"})
            r = c.getresponse()
            raw = r.read(65537)
            if r.status != 200 or len(raw)>65536:
                raise RuntimeError("speech inference failed")
            text = json.loads(raw)["text"].strip()
            if not text or len(text.encode())>4096 or any(ord(ch)<32 for ch in text):
                raise ValueError("empty or invalid transcript")
            return text, (time.monotonic()-started)*1000, duration
        finally:
            c.close()

def main():
    p = argparse.ArgumentParser()
    p.add_argument("--model", required=True)
    p.add_argument("--apple-transcriber", help="Opt-in native macOS speech-to-text binary; falls back to Whisper on failure")
    p.add_argument("--translate", action="store_true", help="English preview only; not an executable Korean envelope")
    p.add_argument("--glossary", default=None,
                   help="Public domain vocabulary; empty string disables it")
    p.add_argument("--lexicon", help="Trusted local SQLite dictionary")
    p.add_argument("--context", default="unknown")
    p.add_argument("--lang", choices=("ko","en"), default="ko")
    p.add_argument("--engine", default=str(Path(__file__).resolve().parents[1]/"target/release/scene-stream"))
    p.add_argument("--digital-vad",action="store_true",help="Skip constant PCM only; preserve every nonconstant waveform")
    p.add_argument("--requests", action="store_true", help="Read bounded JSONL {id,wav,context,lang} from stdin")
    p.add_argument("wav", nargs="*")
    a = p.parse_args()
    if a.lexicon and a.glossary is not None:
        p.error("--glossary and --lexicon are mutually exclusive")
    glossary = (subprocess.check_output([a.engine,"lexicon","glossary",a.lexicon,a.lang,a.context],text=True,timeout=5).strip()
                if a.lexicon else a.glossary if a.glossary is not None else DEFAULT_GLOSSARY if a.lang == "ko" else "")
    if a.requests == bool(a.wav) or (a.requests and not a.lexicon):
        p.error("provide WAV files or --requests with --lexicon")
    if a.apple_transcriber:
        if a.requests or a.translate or a.digital_vad or a.lexicon or a.glossary is not None:
            p.error("Apple batch transcription supports explicit WAV files without translation, glossary or VAD")
        if len(a.wav)>32: p.error("Apple batch limit: 32 files")
        import sys
        try:
            for f in a.wav:
                with wave.open(f,"rb") as w:
                    if (w.getnchannels(),w.getsampwidth(),w.getframerate(),w.getcomptype()) != (1,2,16000,"NONE") or not 0 < w.getnframes() <= 960000:
                        raise ValueError("invalid WAV")
            raw=subprocess.check_output([a.apple_transcriber,a.lang,*a.wav],timeout=30*len(a.wav),stderr=subprocess.DEVNULL)
            rows=[json.loads(line) for line in raw.splitlines()]
            if len(rows)!=len(a.wav) or any(not isinstance(r.get("text"),str) or not r["text"].strip() or len(r["text"].encode())>4096 or any(ord(c)<32 for c in r["text"]) for r in rows):
                raise ValueError("invalid Apple output")
        except (OSError,subprocess.SubprocessError,ValueError,wave.Error):
            print("Apple transcription unavailable; using Whisper",file=sys.stderr)
        else:
            for i,r in enumerate(rows,1): print(json.dumps({"id":i,"text":r["text"]},ensure_ascii=False),flush=True)
            return
    with Speech(a.model, a.translate, glossary, a.lang,a.digital_vad) as s:
        if a.requests:
            import sys
            while line := sys.stdin.buffer.readline(8193):
                if len(line)>8192: raise ValueError("request too long")
                v=json.loads(line)
                if set(v)!={"id","wav","context","lang"} or type(v["id"]) is not int or not 0<=v["id"]<2**64 or not isinstance(v["wav"],str) or not isinstance(v["context"],str) or len(v["context"])>64 or v["lang"] not in ("ko","en"):
                    raise ValueError("invalid request")
                key=(v["lang"],v["context"])
                if key not in s.prompt_cache:
                    if len(s.prompt_cache)>=32: s.prompt_cache.clear()
                    s.prompt_cache[key]=subprocess.check_output([a.engine,"lexicon","glossary",a.lexicon,*key],text=True,timeout=5).strip()
                text,_,_=s.transcribe(v["wav"],prompt=s.prompt_cache[key],language=v["lang"])
                print(json.dumps({"id":v["id"],"translation" if a.translate else "text":text} if text else {"id":v["id"],"state":"no_speech"},ensure_ascii=False),flush=True)
        else:
            for i,f in enumerate(a.wav,1):
                text,_,_=s.transcribe(f)
                print(json.dumps({"id":i,"translation" if a.translate else "text":text} if text else {"id":i,"state":"no_speech"},ensure_ascii=False),flush=True)

if __name__ == "__main__":
    main()

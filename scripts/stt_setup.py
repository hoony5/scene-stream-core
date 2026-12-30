"""FS-119: explicitly provision pinned, locally built Whisper STT. No system installs."""
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import tarfile
import tempfile
import time
import urllib.request
import wave

SOURCE_REV = "96ec4d9823e9d0211944172da35f9f29134af990"
MODEL_REV = "5359861c739e955e79d9a303bcbc70fb988958b1"
SOURCE = ("https://codeload.github.com/ggml-org/whisper.cpp/tar.gz/" + SOURCE_REV,
          10070481, "4d46e659151f31535b3947e322a58b0c604d3cbe93dfb284294e989a19d25ad7")
MODELS = {
    "tiny": (77691713, "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21"),
    "base": (147951465, "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe"),
    "small": (487601967, "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b"),
}
OPENAI_LICENSE = (
    "https://raw.githubusercontent.com/openai/whisper/86098128c0b4f24f0e2aa2994de830614b474227/LICENSE",
    1063, "b5d65a59060e68c4ff940e1eddfa6f94b2d68fdf58ed7f4dd57721c997e35e9d")
MODEL_CARD = ("https://huggingface.co/ggerganov/whisper.cpp/raw/" + MODEL_REV + "/README.md",
              3196, "21fd967098804f33fc84e803fb0e5ab7666d71801f4027cf28a65e7af09c1758")
BLOCK = 1024 * 1024


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(BLOCK), b""):
            h.update(block)
    return h.hexdigest()


def checked(path, size, sha):
    return (not path.is_symlink() and path.is_file()
            and path.stat().st_size == size and digest(path) == sha)


def artifact(cache, name, spec, download):
    url, size, sha = spec
    dest = cache / name
    if checked(dest, size, sha):
        return dest
    if dest.exists() or dest.is_symlink():
        raise RuntimeError("STT cached artifact failed integrity check: " + name)
    if not download:
        raise RuntimeError("Missing pinned STT artifact: " + name + "; explicitly pass --stt-download")
    with tempfile.TemporaryDirectory(dir=cache) as temp:
        staged = Path(temp) / name
        req = urllib.request.Request(url, headers={"User-Agent": "scene-stream-stt/1"})
        with urllib.request.urlopen(req, timeout=60) as response, staged.open("xb") as output:
            if not response.geturl().startswith("https://"):
                raise RuntimeError("Non-HTTPS redirect")
            count = 0
            deadline = time.monotonic() + 900
            while True:
                block = response.read(BLOCK)
                if not block:
                    break
                count += len(block)
                if count > size or time.monotonic() > deadline:
                    raise RuntimeError("STT download size/time bound")
                output.write(block)
        if not checked(staged, size, sha):
            raise RuntimeError("STT downloaded artifact failed integrity check: " + name)
        os.replace(staged, dest)
    return dest


def extract(archive, target):
    # The pinned upstream archive contains only ordinary directories/files.
    # Reject traversal, links, absolute paths, duplicate files and excessive expansion.
    prefix = "whisper.cpp-" + SOURCE_REV
    with tarfile.open(archive, "r:gz") as tar:
        total = 0
        for member in tar:
            parts = member.name.split("/")
            if (not parts or parts[0] != prefix
                    or any(p in ("", ".", "..") or ":" in p or "\\" in p for p in parts)):
                raise RuntimeError("Unsafe STT archive path")
            path = target.joinpath(*parts)
            if member.isdir():
                path.mkdir(parents=True, exist_ok=True)
            elif member.isfile():
                total += member.size
                if total > 128 * BLOCK:
                    raise RuntimeError("STT archive expansion bound")
                path.parent.mkdir(parents=True, exist_ok=True)
                with tar.extractfile(member) as source, path.open("xb") as output:
                    shutil.copyfileobj(source, output)
            else:
                raise RuntimeError("Unsupported STT archive entry")
    return target / prefix


def run(command, timeout=1200):
    subprocess.run([str(x) for x in command], check=True, timeout=timeout)


def engine_install(root, cache, download):
    cmake = shutil.which("cmake")
    exe = "whisper-cli.exe" if os.name == "nt" else "whisper-cli"
    key = "whisper-" + SOURCE_REV + "-" + platform.system().lower() + "-" + platform.machine().lower() + "-cpu"
    install = root / key
    if install.exists():
        metadata = json.loads((install / "build.json").read_text(encoding="utf-8"))
        binary = install / exe
        if (metadata.get("source") != SOURCE_REV or not binary.is_file()
                or binary.is_symlink() or digest(binary) != metadata.get("binary_sha256")
                or not (install / "LICENSE").is_file() or not (install / "jfk.wav").is_file()):
            raise RuntimeError("STT local build receipt failed; use a fresh target directory")
        return install, binary
    if cmake is None:
        raise RuntimeError("CMake and a native C/C++ toolchain are required for Whisper")
    archive = artifact(cache, "whisper-" + SOURCE_REV + ".tar.gz", SOURCE, download)
    with tempfile.TemporaryDirectory(dir=root) as temp:
        temp = Path(temp)
        source = extract(archive, temp)
        build = temp / "build"
        run([cmake, "-S", source, "-B", build, "-DCMAKE_BUILD_TYPE=Release",
             "-DBUILD_SHARED_LIBS=OFF", "-DWHISPER_BUILD_TESTS=OFF",
             "-DWHISPER_BUILD_EXAMPLES=ON", "-DGGML_NATIVE=OFF", "-DGGML_METAL=OFF",
             "-DGGML_OPENMP=OFF", "-DGGML_BLAS=OFF", "-DWHISPER_CURL=OFF"])
        run([cmake, "--build", build, "--config", "Release", "--target", "whisper-cli",
             "--parallel", "4"])
        found = [p for p in build.rglob(exe) if p.is_file()]
        if len(found) != 1:
            raise RuntimeError("Expected one native Whisper executable")
        staged = temp / "install"
        staged.mkdir()
        binary = staged / exe
        shutil.copy2(found[0], binary)
        shutil.copy2(source / "LICENSE", staged / "LICENSE")
        shutil.copy2(source / "samples" / "jfk.wav", staged / "jfk.wav")
        run([binary, "--help"], timeout=30)
        (staged / "build.json").write_text(json.dumps({
            "source": SOURCE_REV, "binary_sha256": digest(binary),
            "platform": platform.system(), "architecture": platform.machine(),
            "backend": "cpu"}, indent=2) + "\n", encoding="utf-8")
        staged.rename(install)
    return install, install / exe


def provision(target, model, download):
    if platform.system() not in ("Darwin", "Linux", "Windows"):
        raise RuntimeError("Unsupported STT platform")
    root = target.resolve() / "stt"
    cache = root / "artifacts"
    cache.mkdir(parents=True, exist_ok=True)
    name = "ggml-" + model + ".bin"
    model_path = artifact(cache, name, (
        "https://huggingface.co/ggerganov/whisper.cpp/resolve/" + MODEL_REV + "/" + name,
        *MODELS[model]), download)
    artifact(cache, "openai-whisper-LICENSE", OPENAI_LICENSE, download)
    artifact(cache, "whisper-model-card.md", MODEL_CARD, download)
    install, binary = engine_install(root, cache, download)
    return {"stt": "whisper", "model": model, "executable": str(binary),
            "model_path": str(model_path), "sample": str(install / "jfk.wav"),
            "source_rev": SOURCE_REV, "model_rev": MODEL_REV,
            "model_sha256": MODELS[model][1], "backend": "cpu"}


def demo(engine, receipt):
    # Upstream public JFK fixture; trim to the Rust ingress 10-second bound.
    # Direct CLI text is independently checked, then actual Rust assist is run.
    with tempfile.TemporaryDirectory(prefix="scene-stt-demo-") as temp:
        temp = Path(temp)
        wav = temp / "fixture.wav"
        with wave.open(receipt["sample"], "rb") as source:
            if (source.getnchannels(), source.getsampwidth(), source.getframerate()) != (1, 2, 16000):
                raise RuntimeError("Unexpected upstream audio format")
            with wave.open(str(wav), "wb") as out:
                out.setparams(source.getparams())
                out.writeframes(source.readframes(16000 * 10))
        started = time.monotonic()
        if receipt["stt"] == "qwen":
            with wave.open(str(wav), "rb") as audio:
                raw = audio.readframes(audio.getnframes())
            proc = subprocess.run([receipt["executable"], "asr", receipt["model_path"], "en"],
                                  input=raw, capture_output=True, timeout=90, check=True)
            transcript = proc.stdout.decode("utf-8")
            flag, backend = "--audio-cpp", "local_audio_cpp"
        else:
            proc = subprocess.run([receipt["executable"], "-m", receipt["model_path"],
                                   "-f", str(wav), "-l", "en", "-t", "4", "-nt", "-np"],
                                  capture_output=True, text=True, encoding="utf-8", timeout=90, check=True)
            transcript = proc.stdout
            flag, backend = "--whisper", "local_whisper_cli"
        cli_ms = round((time.monotonic() - started) * 1000, 2)
        normalized = " ".join(re.findall("[a-z]+", transcript.lower()))
        if "ask not what your country can do for you" not in normalized:
            raise RuntimeError("Independent JFK phrase check failed")
        config = temp / "runtime.json"
        config.write_text(json.dumps({"commands": {"stats": {"op": "scene.stats", "params": {}}},
                                     "recipes": {}, "triggers": [], "allow": [], "autonomous": []}),
                          encoding="utf-8")
        proc = subprocess.run([str(engine), "assist", "--wav", str(wav), flag,
                               receipt["executable"], "--model", receipt["model_path"], "--lang", "en",
                               "--", str(config)], capture_output=True, text=True,
                              encoding="utf-8", timeout=120, check=True)
        events = [json.loads(line) for line in proc.stdout.splitlines() if line.startswith("{")]
        ingress = next(x for x in events if x.get("event") == "assist_input")
        end = next(x for x in events if x.get("event") == "assist_end")
        if (ingress["backend"] != backend or ingress["audio_ms"] <= 0
                or ingress["voice"] != "final" or not end["session_closed"]):
            raise RuntimeError("Rust assist smoke failed")
        return {"stt_demo": "PASS", "platform": platform.system(), "arch": platform.machine(),
                "stt": receipt["stt"], "model": receipt["model"], "language": "en", "phrase_check": True,
                "audio_ms": ingress["audio_ms"], "cli_ms": cli_ms,
                "assist_input_ms": round(ingress["input_ms"], 2), "session_closed": True}

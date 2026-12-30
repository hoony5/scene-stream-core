"""FS-119: opt-in Windows Qwen3-ASR worker using the pinned audio.cpp C ABI."""
import json
import os
from pathlib import Path
import platform
import shutil
import stat
import tarfile
import tempfile
import zipfile

from stt_setup import artifact, digest, run, SOURCE, SOURCE_REV, BLOCK

REPO = Path(__file__).resolve().parents[1]
MODEL_REV = "0dc9c9307387635eb7731ae879671026c6994824"
MODEL_NAME = "qwen3-asr-0.6b-q8_0.gguf"
MODEL = ("https://huggingface.co/audio-cpp/audio.cpp-gguf/resolve/" + MODEL_REV
         + "/Qwen3-ASR-0.6B-GGUF/" + MODEL_NAME, 1151279968,
         "5c53bbb9a6b2ade85c16c290c560658ca18b78a23c323378528f1f945683fcbe")
AUDIO = (
    "https://github.com/0xShug0/audio.cpp/releases/download/v0.9.9/audio-v0.9.9-lib-windows-x64-cpu-portable.zip",
    20238460, "c840d7ec02983597be12f9362af2d3552f7353795788d3b5504f2059496e7fe8")
QWEN_LICENSE = (
    "https://raw.githubusercontent.com/QwenLM/Qwen3-ASR/7c6daf77a2421100f5fb066495372c00129d39ff/LICENSE",
    11343, "a44a6081c73ad75f0255bb2bb5cab74ef1829565a895a24e53a4f11290ab7655")
MODEL_CARD = (
    "https://huggingface.co/audio-cpp/audio.cpp-gguf/raw/" + MODEL_REV + "/README.md",
    17328, "f96355ee187e55ae0b96d0ae6c2b77c201f7647d0e00d7eedd370d8f3740c11e")


def extract_zip(archive, root):
    with zipfile.ZipFile(archive) as z:
        total = 0
        for entry in z.infolist():
            parts = entry.filename.rstrip("/").split("/")
            if (not parts or any(p in ("", ".", "..") or ":" in p or "\\" in p for p in parts)
                    or stat.S_ISLNK(entry.external_attr >> 16)):
                raise RuntimeError("Unsafe audio.cpp archive entry")
            dest = root.joinpath(*parts)
            if entry.is_dir():
                dest.mkdir(parents=True, exist_ok=True)
                continue
            total += entry.file_size
            if total > 256 * BLOCK:
                raise RuntimeError("audio.cpp archive expansion bound")
            dest.parent.mkdir(parents=True, exist_ok=True)
            with z.open(entry) as src, dest.open("xb") as out:
                shutil.copyfileobj(src, out)


def provision(target, download):
    if os.name != "nt" or platform.machine().lower() not in ("amd64", "x86_64"):
        raise RuntimeError("Qwen/audio.cpp worker is currently Windows x64 only")
    root = target.resolve() / "stt"
    cache = root / "artifacts"
    cache.mkdir(parents=True, exist_ok=True)
    model = artifact(cache, MODEL_NAME, MODEL, download)
    archive = artifact(cache, "audio-v0.9.9-lib-windows-x64-cpu-portable.zip", AUDIO, download)
    artifact(cache, "qwen3-asr-LICENSE", QWEN_LICENSE, download)
    artifact(cache, "audio-cpp-model-card.md", MODEL_CARD, download)
    sample_tar = artifact(cache, "whisper-" + SOURCE_REV + ".tar.gz", SOURCE, download)
    install = root / "qwen-audio-v0.9.9-windows-amd64-cpu"
    native = REPO / "native" / "windows"
    source = digest(native / "Audio.cpp")
    cmake_src = digest(native / "CMakeLists.txt")
    if install.exists():
        meta = json.loads((install / "build.json").read_text(encoding="utf-8"))
        if (meta["source_sha256"] != source or meta["cmake_sha256"] != cmake_src
                or meta["audio_sha256"] != AUDIO[2]):
            raise RuntimeError("Qwen worker receipt changed; use a fresh target")
        for name, sha in meta["files"].items():
            if Path(name).name != name or not (install / name).is_file() or digest(install / name) != sha:
                raise RuntimeError("Qwen worker artifact failed integrity check")
    else:
        cmake = shutil.which("cmake")
        if cmake is None:
            raise RuntimeError("CMake and MSVC x64 required")
        with tempfile.TemporaryDirectory(dir=root) as temp:
            temp = Path(temp)
            vendor = temp / "vendor"
            vendor.mkdir()
            extract_zip(archive, vendor)
            if not (vendor / "include" / "audiocpp.h").is_file() or not (vendor / "libs" / "audiocpp.lib").is_file():
                raise RuntimeError("Unexpected audio.cpp C API archive layout")
            build = temp / "build"
            run([cmake, "-S", native, "-B", build, "-A", "x64",
                 "-DAUDIOCPP_ROOT=" + str(vendor)])
            run([cmake, "--build", build, "--config", "Release", "--parallel", "4"])
            found = list(build.rglob("scene-audio-win.exe"))
            if len(found) != 1:
                raise RuntimeError("Expected one Qwen worker")
            staged = temp / "install"
            staged.mkdir()
            shutil.copy2(found[0], staged / found[0].name)
            for dll in (vendor / "libs").glob("*.dll"):
                shutil.copy2(dll, staged / dll.name)
            shutil.copy2(vendor / "LICENSE", staged / "LICENSE")
            with tarfile.open(sample_tar, "r:gz") as tar:
                with tar.extractfile("whisper.cpp-" + SOURCE_REV + "/samples/jfk.wav") as src:
                    with (staged / "jfk.wav").open("xb") as dest:
                        shutil.copyfileobj(src, dest)
            meta = {"source_sha256": source, "cmake_sha256": cmake_src, "audio_sha256": AUDIO[2],
                    "files": {p.name: digest(p) for p in staged.iterdir()}}
            (staged / "build.json").write_text(json.dumps(meta, indent=2) + "\n", encoding="utf-8")
            staged.rename(install)
    return {"stt": "qwen", "model": "q8", "executable": str(install / "scene-audio-win.exe"),
            "model_path": str(model), "sample": str(install / "jfk.wav"),
            "source_rev": "audio.cpp-v0.9.9", "model_rev": MODEL_REV,
            "model_sha256": MODEL[2], "backend": "cpu"}

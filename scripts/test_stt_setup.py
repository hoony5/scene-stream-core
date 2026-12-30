"""Independent FS-119 installer boundary tests; no network or model weights."""
import hashlib
import io
from pathlib import Path
import tarfile
import tempfile
import unittest
import zipfile
import qwen_setup as qwen
from unittest.mock import patch

import stt_setup as stt


class FakeResponse(io.BytesIO):
    def geturl(self):
        return "https://example.invalid/pinned"


class InstallerTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    def spec(self, data):
        return "https://example.invalid/pinned", len(data), hashlib.sha256(data).hexdigest()

    def test_explicit_download_only(self):
        with patch.object(stt.urllib.request, "urlopen") as call:
            with self.assertRaises(RuntimeError):
                stt.artifact(self.root, "model", self.spec(b"valid"), False)
            call.assert_not_called()

    def test_valid_download_and_offline_reuse(self):
        spec = self.spec(b"valid")
        with patch.object(stt.urllib.request, "urlopen", return_value=FakeResponse(b"valid")):
            path = stt.artifact(self.root, "model", spec, True)
        with patch.object(stt.urllib.request, "urlopen") as call:
            self.assertEqual(stt.artifact(self.root, "model", spec, False), path)
            call.assert_not_called()
        self.assertEqual(path.read_bytes(), b"valid")

    def test_corrupt_or_oversized_download_not_published(self):
        for value in (b"wrong", b"valid+"):
            with patch.object(stt.urllib.request, "urlopen", return_value=FakeResponse(value)):
                with self.assertRaises(RuntimeError):
                    stt.artifact(self.root, "model", self.spec(b"valid"), True)
            self.assertFalse((self.root / "model").exists())
            self.assertEqual(list(self.root.iterdir()), [])

    def test_corrupt_cache_not_replaced_or_downloaded(self):
        path = self.root / "model"
        path.write_bytes(b"wrong")
        with patch.object(stt.urllib.request, "urlopen") as call:
            with self.assertRaises(RuntimeError):
                stt.artifact(self.root, "model", self.spec(b"valid"), True)
            call.assert_not_called()
        self.assertEqual(path.read_bytes(), b"wrong")

    def tar(self, name, kind=tarfile.REGTYPE):
        archive = self.root / "src.tar.gz"
        with tarfile.open(archive, "w:gz") as f:
            entry = tarfile.TarInfo(name)
            entry.type = kind
            entry.size = 1 if kind == tarfile.REGTYPE else 0
            f.addfile(entry, io.BytesIO(b"x") if entry.size else None)
        return archive

    def test_extract_regular_file(self):
        prefix = "whisper.cpp-" + stt.SOURCE_REV
        archive = self.tar(prefix + "/nested/file")
        self.assertEqual((stt.extract(archive, self.root / "out") / "nested/file").read_bytes(), b"x")

    def test_extract_traversal_and_symlink_rejected(self):
        prefix = "whisper.cpp-" + stt.SOURCE_REV
        for name, kind in [(prefix + "/../escape", tarfile.REGTYPE),
                           (prefix + "/C:/escape", tarfile.REGTYPE),
                           (prefix + "/link", tarfile.SYMTYPE)]:
            with self.assertRaises(RuntimeError):
                stt.extract(self.tar(name, kind), self.root / "out")
        self.assertFalse((self.root / "escape").exists())

    def test_qwen_zip_regular_file(self):
        archive = self.root / "audio.zip"
        with zipfile.ZipFile(archive, "w") as z:
            z.writestr("include/header.h", b"abc")
        qwen.extract_zip(archive, self.root / "out")
        self.assertEqual((self.root / "out/include/header.h").read_bytes(), b"abc")

    def test_qwen_zip_rejects_unsafe_entries(self):
        for name in ("../escape", "C:/escape", "dir/../escape", "dir\\\\file"):
            archive = self.root / "audio.zip"
            with zipfile.ZipFile(archive, "w") as z:
                z.writestr(name, b"x")
            with self.assertRaises(RuntimeError):
                qwen.extract_zip(archive, self.root / "out")
        self.assertFalse((self.root / "escape").exists())


if __name__ == "__main__":
    unittest.main()

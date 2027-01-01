"""Operator-pinned local executable and strict JSON helpers."""
import hashlib
import pathlib
import re

def unique_object(pairs):
    obj = {}
    for key, value in pairs:
        if key in obj:
            raise ValueError("duplicate JSON key")
        obj[key] = value
    return obj


class PinnedExecutable:
    """Operator-pinned local executable. No default discovery or fallback."""
    def __init__(self, executable, sha256):
        supplied = pathlib.Path(executable)
        if not supplied.is_absolute() or supplied.is_symlink():
            raise ValueError("absolute trusted executable required")
        self.executable = supplied.resolve(strict=True)
        if not isinstance(sha256, str) or not re.fullmatch(r"[0-9a-f]{64}", sha256):
            raise ValueError("exact executable SHA-256 required")
        self.sha256 = sha256
        self.verify_binary()

    def verify_binary(self):
        p = self.executable
        if p.is_symlink() or not p.is_file() or not 0 < p.stat().st_size <= 128 * 1024 * 1024:
            raise ValueError("invalid local executable")
        with p.open("rb") as stream:
            actual = hashlib.file_digest(stream, "sha256").hexdigest()
        if actual != self.sha256:
            raise ValueError("local executable pin changed")

"""Verify explicitly acquired upstream files and create local replay inputs. No network."""
import argparse
import hashlib
import json
import pathlib
import subprocess
import sys

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("upstream", type=pathlib.Path)
    args = p.parse_args()
    root = args.upstream.resolve(strict=True)
    manifest = json.loads((pathlib.Path(__file__).resolve().parents[1] / "native/vision_bridge/upstream.json").read_text())
    for name, digest in manifest["sha256"].items():
        path = root / name
        if not path.is_file() or hashlib.sha256(path.read_bytes()).hexdigest() != digest:
            raise SystemExit(f"upstream integrity mismatch: {name}")
    from PIL import Image
    for i in range(6):
        path = root / "examples" / f"frame{i}.png"
        with Image.open(path) as im:
            if im.size != (1440, 900):
                raise SystemExit("unexpected fixture size")
            path.with_suffix(".bgrx").write_bytes(im.convert("RGB").tobytes("raw", "BGRX"))
    subprocess.run([sys.executable, "-B", str(root / "native/pack.py"), "build"], cwd=root, check=True)

if __name__ == "__main__":
    main()

"""Reproduce the source candidate's Cargo license inventory (all features)."""
import json
import pathlib
import subprocess

ROOT=pathlib.Path(__file__).resolve().parents[1]
manifests={"scene-all-features":"Cargo.toml","vision":"native/vision_bridge/Cargo.toml",
           "mobile":"native/mobile/bridge/Cargo.toml","standalone":"tools/development-kernel/Cargo.toml"}
rows={}
first=set()
counts={}
for scope,manifest in manifests.items():
    data=json.loads(subprocess.check_output(["cargo","metadata","--locked","--all-features",
                                            "--format-version","1","--manifest-path",str(ROOT/manifest)],cwd=ROOT))
    counts[scope]=len(data["packages"])
    for package in data["packages"]:
        source=package["source"]
        if source is None:
            first.add(package["name"])
            continue
        if not source.startswith("registry+") or not package["license"]:
            raise RuntimeError(f"dependency requires review: {package['name']}")
        key=(package["name"],package["version"],package["license"],source)
        rows.setdefault(key,set()).add(scope)
lines=["name\tversion\tdeclared_license\tregistry\tmanifests"]
for key,scopes in sorted(rows.items()):
    lines.append("\t".join((*key,",".join(sorted(scopes)))))
(ROOT/"DEPENDENCIES.tsv").write_text("\n".join(lines)+"\n",encoding="utf-8",newline="\n")
print(json.dumps({"manifests":counts,"third_party_unique":len(rows),
                  "first_party_review":sorted(first)}))

#!/bin/sh
# Distinguish finite runtime validation from proof acceptance. No fallback success.
set -eu
root="$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)"
case "${1:-all}" in
  rust) cd "$root"; cargo test; exit;;
  antt|rattle|all) ;;
  *) echo 'usage: formal/check.sh rust|antt|rattle|all' >&2; exit 2;;
esac
mode="${1:-all}"
if [ "$mode" = all ]; then (cd "$root"; cargo test); fi
: "${RATTLE_ROOT:?Set RATTLE_ROOT to trusted upstream checkout at pinned commit}"
pin=3237c1496bb7566637d2bacf51c67d8c984d4e56
RATTLE_ROOT="$(CDPATH= cd -- "$RATTLE_ROOT" && pwd)"
actual="$(git -C "$RATTLE_ROOT" rev-parse HEAD)"
[ "$actual" = "$pin" ] || { echo "Unreviewed Rattle revision: $actual" >&2; exit 2; }
[ -z "$(git -C "$RATTLE_ROOT" status --porcelain --untracked-files=no)" ] || { echo "Modified upstream checkout rejected" >&2; exit 2; }
if [ "$mode" != rattle ]; then
  antt="${ANTT_BIN:-$RATTLE_ROOT/antt/target/release/antt}"
  [ -x "$antt" ] || { echo "BLOCKED: AnTT checker unavailable: $antt" >&2; exit 2; }
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT HUP INT TERM
  cp -R "$root/formal/antt/src" "$tmp/src"
  python3 - "$RATTLE_ROOT/antt" "$tmp" <<'PY'
import json,sys,pathlib
base=pathlib.Path(sys.argv[1]).resolve()
pathlib.Path(sys.argv[2],"antt-project.json").write_text(json.dumps({"name":"scene_spec","mounts":{"std":str(base/"lib"),"native":str(base/"lib/native")},"native-extensions":["nat"]}))
PY
  (cd "$tmp"; ANTT_CACHE_DIR="$tmp/cache" "$antt" check --no-cache src)
fi
if [ "$mode" != antt ]; then
  [ "$(uname -s)" = Linux ] && [ "$(uname -m)" = x86_64 ] || { echo "BLOCKED: Rattle proof build designated x86_64 Linux" >&2; exit 2; }
  command -v bazel >/dev/null || { echo "BLOCKED: Bazel unavailable" >&2; exit 2; }
  (cd "$root/formal/rattle"; bazel build --override_module="rattle=$RATTLE_ROOT/rattle" //:scene_contracts)
fi

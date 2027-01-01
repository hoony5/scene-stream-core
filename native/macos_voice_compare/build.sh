#!/bin/bash
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"
app="$root/target/SceneVoiceCompare.app"
lib="$root/target/mobile-rust/release/libscene_mobile.a"
CARGO_TARGET_DIR="$root/target/mobile-rust" cargo build --release --locked --manifest-path native/mobile/bridge/Cargo.toml
test -f target/fs16-lexicon.db
test -f target/whisper-models/ggml-base.bin
mkdir -p "$app/Contents/MacOS"
cat >"$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>SceneVoiceCompare</string>
<key>CFBundleIdentifier</key><string>com.hoony5.scene-stream.voice-compare</string>
<key>CFBundleName</key><string>Scene Voice Compare</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>1</string>
<key>NSMicrophoneUsageDescription</key><string>Compare Scene Stream with Siri using one user-initiated, temporary acoustic test. No microphone audio is stored.</string>
</dict></plist>
PLIST
prefix="$(brew --prefix)"
clang++ -std=c++17 -O2 -fobjc-arc -Wall -Wextra -Wno-unused-parameter \
  -mmacosx-version-min=26.5 \
  -I native/mobile -I "$prefix/include" native/macos_voice_compare/Compare.mm \
  native/mobile/whisper_local.cpp "$lib" -L "$prefix/lib" \
  -lwhisper -lggml -lggml-base -framework Cocoa -framework AVFoundation \
  -framework Security -framework CoreFoundation \
  -o "$app/Contents/MacOS/SceneVoiceCompare"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
echo "$app"

# Normal user-owned application data location; no Desktop permission required.
if [[ "$#" -gt 0 && "$1" == "--install" ]]; then
  dest="$HOME/Library/Application Support/SceneStreamVoiceCompare"
  mkdir -p "$dest/whisper-models"
  cp -c target/fs16-lexicon.db "$dest/fs16-lexicon.db" 2>/dev/null || cp target/fs16-lexicon.db "$dest/fs16-lexicon.db"
  cp -c target/whisper-models/ggml-base.bin "$dest/whisper-models/ggml-base.bin" 2>/dev/null || cp target/whisper-models/ggml-base.bin "$dest/whisper-models/ggml-base.bin"
  ditto "$app" "$dest/SceneVoiceCompare.app"
  codesign --verify --strict "$dest/SceneVoiceCompare.app"
  echo "$dest/SceneVoiceCompare.app"
fi

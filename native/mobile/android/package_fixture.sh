#!/bin/sh
set -eu
root="$(CDPATH= cd -- "$(dirname -- "$0")/../../.." && pwd)"
: "${ANDROID_HOME:=$HOME/Library/Android/sdk}"
tools="$ANDROID_HOME/build-tools/35.0.0"
[ -x "$tools/aapt2" ] || tools="$ANDROID_HOME/build-tools/36.0.0"
jar="$ANDROID_HOME/platforms/android-35/android.jar"
out="$root/target/mobile-apk";mkdir -p "$out/classes" "$out/assets" "$out/lib/arm64-v8a" "$out/dex"
cp "$root/target/fs16-lexicon.db" "$out/assets/lexicon.db"
cp "$root/target/whisper-models/ggml-base.bin" "$out/assets/model.bin"
cp "$root/target/fs25-speech.f32" "$out/assets/speech.f32"
cp "$root/target/mobile-android-build/libscene_mobile_fixture.so" "$out/lib/arm64-v8a/"
javac -source 8 -target 8 -bootclasspath "$jar" -d "$out/classes" "$root/native/mobile/android/src/com/boiled/scenefixture/MainActivity.java"
"$tools/d8" --lib "$jar" --min-api 26 --output "$out/dex" "$out/classes/com/boiled/scenefixture/"*.class
"$tools/aapt2" link -I "$jar" --manifest "$root/native/mobile/android/AndroidManifest.xml" -A "$out/assets" -0 bin -o "$out/unsigned.apk"
cp "$out/dex/classes.dex" "$out/classes.dex"
(cd "$out"; zip -q -0 unsigned.apk classes.dex lib/arm64-v8a/libscene_mobile_fixture.so)
"$tools/zipalign" -f 4 "$out/unsigned.apk" "$out/aligned.apk"
if [ ! -f "$out/fixture.keystore" ]; then
 keytool -genkeypair -storetype PKCS12 -keystore "$out/fixture.keystore" -storepass scene-fixture -keypass scene-fixture -alias fixture -keyalg RSA -keysize 2048 -validity 30 -dname "CN=Local Scene Fixture" >/dev/null
fi
"$tools/apksigner" sign --ks "$out/fixture.keystore" --ks-pass pass:scene-fixture --key-pass pass:scene-fixture --out "$out/scene-fixture.apk" "$out/aligned.apk"
"$tools/apksigner" verify "$out/scene-fixture.apk"

#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
sdk="$ANDROID_HOME"
tools="$sdk/build-tools/35.0.0"
jar="$sdk/platforms/android-35/android.jar"
mkdir -p build/classes build/dex
javac -source 8 -target 8 -classpath "$jar" -d build/classes Main.java
"$tools/d8" --min-api 26 --lib "$jar" --output build/dex build/classes/org/bloodanything/preview/*.class
"$tools/aapt" package -f -M AndroidManifest.xml -I "$jar" -A assets -F build/raw.apk
(cd build/dex && "$tools/aapt" add ../raw.apk classes.dex)
"$tools/zipalign" -f 4 build/raw.apk build/aligned.apk
if [[ ! -e build/debug.jks ]]; then
  keytool -genkeypair -keystore build/debug.jks -alias preview -keyalg RSA -keysize 2048 -validity 30 -storepass android -keypass android -dname "CN=Local Preview"
fi
"$tools/apksigner" sign --ks build/debug.jks --ks-pass pass:android --out build/preview.apk build/aligned.apk
"$tools/apksigner" verify build/preview.apk

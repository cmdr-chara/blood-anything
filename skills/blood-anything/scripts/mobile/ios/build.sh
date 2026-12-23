#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
app=build/Preview.app
mkdir -p "$app"
cp index.html "$app/"
xcrun --sdk iphonesimulator swiftc -parse-as-library -swift-version 5 -target "$(uname -m)-apple-ios16.0-simulator" -sdk "$(xcrun --sdk iphonesimulator --show-sdk-path)" Preview.swift -o "$app/Preview"
python3 - "$app" <<'PY'
import plistlib,sys
from pathlib import Path
with (Path(sys.argv[1])/"Info.plist").open("wb") as stream:
    plistlib.dump(dict(CFBundleIdentifier="org.bloodanything.preview",CFBundleExecutable="Preview",
        CFBundleName="Preview",CFBundleVersion="1",CFBundleShortVersionString="1.0",
        CFBundlePackageType="APPL",MinimumOSVersion="16.0",UILaunchScreen={},UIDeviceFamily=[1,2]),stream)
PY
codesign --force --sign - "$app"

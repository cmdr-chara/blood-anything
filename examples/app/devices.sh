#!/usr/bin/env bash
# Run only on a fresh CI emulator or simulator.
set -euo pipefail
cd "$1"
case "$2" in
android)
  cat ../smoke.html >> assets/index.html
  bash build.sh
  sdk="$ANDROID_HOME"
  export PATH="$sdk/emulator:$sdk/platform-tools:$sdk/cmdline-tools/latest/bin:$PATH"
  image='system-images;android-35;google_apis;x86_64'
  sdkmanager "$image" emulator
  export ANDROID_AVD_HOME="$RUNNER_TEMP/preview-avds"
  mkdir -p "$ANDROID_AVD_HOME"
  profile="$ANDROID_AVD_HOME/testdesk.avd"
  echo no | avdmanager create avd --name testdesk --package "$image" --device pixel_6 --path "$profile"
  test -s "$profile/config.ini"
  # Some command-line tools default to the XDG directory while the emulator uses ~/.android.
  if [[ ! -s "$ANDROID_AVD_HOME/testdesk.ini" ]]; then
    printf 'avd.ini.encoding=UTF-8\npath=%s\ntarget=android-35\n' "$profile" > "$ANDROID_AVD_HOME/testdesk.ini"
  fi
  emulator -list-avds | grep -Fx testdesk
  sudo setfacl -m u:"$USER":rw /dev/kvm
  emulator -avd testdesk -no-window -no-audio -no-snapshot -gpu swiftshader_indirect -no-boot-anim -no-metrics > /tmp/desk-emulator.log 2>&1 &
  pid=$!
  trap 'tail -20 /tmp/desk-emulator.log; kill "$pid" || true' EXIT
  for i in {1..120}; do
    kill -0 "$pid"
    if [[ "$(adb shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" == 1 ]]; then break; fi
    sleep 2
  done
  adb install build/preview.apk
  adb shell am start -n org.bloodanything.preview/.Main
  for i in {1..60}; do
    if adb logcat -d -s BloodPreview:I | grep BA_PASS; then exit 0; fi
    sleep 1
  done
  adb logcat -d -s AndroidRuntime:E chromium:E
  exit 1
  ;;
ios)
  cat ../smoke.html >> index.html
  bash build.sh
  id=$(xcrun simctl list devices available -j | python3 -c 'import json,sys; print(next(device["udid"] for runtime,available in json.load(sys.stdin)["devices"].items() if "iOS" in runtime for device in available if device["name"].startswith("iPhone")))')
  xcrun simctl bootstatus "$id" -b
  xcrun simctl install "$id" build/Preview.app
  xcrun simctl launch "$id" org.bloodanything.preview
  dir=$(xcrun simctl get_app_container "$id" org.bloodanything.preview data)
  for i in {1..60}; do
    if [[ -f "$dir/Documents/preview.ok" ]]; then echo BA_PASS; exit 0; fi
    sleep 1
  done
  exit 1
  ;;
*) exit 2 ;;
esac

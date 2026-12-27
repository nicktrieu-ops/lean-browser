#!/usr/bin/env bash
# Ends the process of the pages in LeanBrowser on the connected Android device, as a crash does, and
# checks that the app opens again. Needs `adb root`, and the app in front.
set -euo pipefail
app=dev.leanbrowser.app
sleep 20 # The app does not start again for a crash in its first 30 seconds.
before=$(adb shell pidof $app)
adb logcat -c
# Other apps' pages have processes with this name too, and can do without them.
adb shell 'kill -9 $(pgrep -f "[w]ebview:sandboxed_process")'
sleep 15
adb logcat -d | grep -E "LeanBrowser|AndroidRuntime|FATAL|ActivityManager.*$app" | tail -30 || true
after=$(adb shell pidof $app || true)
front=$(adb shell dumpsys window | grep -m1 -oE 'mCurrentFocus=.*' || true)
echo "Process $before, now ${after:-none}. In front: $front"
if [ -z "$after" ] || [ "$after" = "$before" ] || [[ "$front" != *"$app/"* ]]; then
  echo "FAIL: the app did not open again"
  exit 1
fi
echo "PASS: the app opened again"

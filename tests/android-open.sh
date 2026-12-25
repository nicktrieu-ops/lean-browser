#!/usr/bin/env bash
# Opens LeanBrowser on the connected Android device and types an address into its address bar.
set -euo pipefail
url=$1
adb shell am start -W -n dev.leanbrowser.app/.MainActivity
for _ in $(seq 20); do
  sleep 2
  # The first text field on screen is the address bar.
  bounds=$(adb exec-out uiautomator dump /dev/tty 2>/dev/null | tr '>' '\n' |
    grep 'class="android.widget.EditText"' | head -1 |
    sed -nE 's/.*bounds="\[([0-9]+),([0-9]+)\]\[([0-9]+),([0-9]+)\]".*/\1 \2 \3 \4/p' || true)
  [ -n "$bounds" ] && break
done
[ -n "$bounds" ] || { echo "Address bar not found"; adb logcat -d | tail -200; exit 1; }
read -r left top right bottom <<<"$bounds"
adb shell input tap $(((left + right) / 2)) $(((top + bottom) / 2))
sleep 2
adb shell input text "$url"
adb shell input keyevent KEYCODE_ENTER

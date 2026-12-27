#!/usr/bin/env bash
# Opens LeanBrowser on the connected Android device and types an address into its address bar.
# SMOKE_VPN_FILE is a vpn.json to give the app first, which needs `adb root`.
# With SMOKE_NEW_WINDOW=1, Android first replaces the app's window, as when the font size changes.
set -euo pipefail
url=$1
app=dev.leanbrowser.app
adb shell am force-stop $app
# Without this the app opens its last page again, and that would pass before the window is replaced.
if [ -n "${SMOKE_NEW_WINDOW:-}" ]; then adb shell pm clear $app; fi
if [ -n "${SMOKE_VPN_FILE:-}" ]; then
  data=/data/data/$app
  adb push "$SMOKE_VPN_FILE" $data/vpn.json
  adb shell "chown \$(stat -c %u:%g $data) $data/vpn.json && restorecon $data/vpn.json"
fi
adb shell am start -W -n $app/.MainActivity
sleep 10
if [ -n "${SMOKE_NEW_WINDOW:-}" ]; then
  adb logcat -c
  for scale in 1.15 1.0; do
    adb shell settings put system font_scale $scale
    sleep 8
  done
  if ! adb logcat -d | grep "The app has a new window"; then
    echo "FAIL: Android did not replace the app's window"
    exit 1
  fi
fi

# The page is a web view, which Android's UI tools often see as empty, so this goes by position:
# the middle of the address bar is 218 x 66 density-independent pixels below the status bar.
density=$(adb shell wm density | grep -oE '[0-9]+' | tail -1)
x=$((218 * density / 160))
# On a slow emulator the app may take a while to listen, and until then taps are lost. The keyboard
# shows that the address bar has it. Another window can also be in front, such as Android's "System UI
# isn't responding", which Enter closes. The same message about this app is a failure.
for _ in $(seq 24); do
  front=$(adb shell dumpsys window | grep -m1 -oE 'mCurrentFocus=.*' || true)
  case "$front" in
    *"Not Responding: $app"*)
      echo "FAIL: the app hangs: $front"
      exit 1 ;;
    *"$app/"* | *null* | "") ;;
    *)
      # The first Enter only leaves touch mode, and a tap goes back to it, so the box needs two
      # in a row, with no tap until it is gone.
      echo "Another window is in front, pressing Enter twice: $front"
      adb shell input keyevent KEYCODE_ENTER
      adb shell input keyevent KEYCODE_ENTER
      sleep 3
      continue ;;
  esac
  # Measured each time, because right after Android starts the status bar can still change its height.
  status_bar=$(adb shell dumpsys window | grep -m1 -oE 'type=statusBars frame=\[0,0\]\[[0-9]+,[0-9]+\]' |
    sed -E 's/.*,([0-9]+)\]$/\1/' || true)
  y=$((66 * density / 160 + ${status_bar:-0}))
  echo "density $density, status bar ${status_bar:-not found}, tapping $x,$y"
  adb shell input tap $x $y
  sleep 3
  if adb shell dumpsys input_method | grep 'mInputShown=true' >/dev/null; then
    break
  fi
  echo "No keyboard yet, tapping again. In front: ${front:-unknown}"
done
adb shell input text "$url"
adb shell input keyevent KEYCODE_ENTER
sleep 20
echo "In front after 20 seconds:"
adb shell dumpsys window | grep -E 'mCurrentFocus|mInputMethodTarget' || true
adb logcat -d | grep -iE 'leanbrowser|RustStdout|chromium|FATAL|AndroidRuntime' | tail -40 || true

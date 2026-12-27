#!/usr/bin/env bash
# Ends the process of the page that is open in LeanBrowser on the connected Android device, and checks
# that the app stays open. Needs `adb root`.
set -euo pipefail
app=dev.leanbrowser.app
before=$(adb shell pidof $app)
# The interface has a process like this too, which started before the page's.
pages=$(adb shell ps -A -o PID,NAME | grep sandboxed_process | sort -n || true)
echo "app $before, web processes:"
echo "$pages"
[ "$(wc -l <<<"$pages")" -ge 2 ] || { echo "FAIL: the page has no process of its own"; exit 1; }
adb shell kill -9 "$(tail -1 <<<"$pages" | awk '{print $1}')"
sleep 5
adb logcat -d | grep -E "LeanBrowser|AndroidRuntime|FATAL" | tail -20 || true
after=$(adb shell pidof $app || true)
[ "$after" = "$before" ] || { echo "FAIL: the app ended: $before, now ${after:-none}"; exit 1; }
adb logcat -d | grep "The page's process ended" >/dev/null || { echo "FAIL: the page's process did not end"; exit 1; }
echo "PASS: the app outlives its page"

#!/usr/bin/env bash
# Checks whether the phone app has shown a Google ad, by its log.
#   tests/ad-check.sh shown|absent <command that prints the log>
set -euo pipefail
expected=$1
shift
# The app tries again 1 and then 3 minutes after Google has no ad.
reasons=
tries=0
while [ $((tries += 1)) -le 12 ] || [ $SECONDS -lt 270 ]; do
  log=$("$@")
  if grep "AdMob ad shown" <<<"$log"; then
    [ "$expected" = shown ] && echo "PASS: the app shows a Google ad" && exit
    echo "FAIL: the app shows a Google ad"
    exit 1
  fi
  if [ "$expected" = absent ]; then
    echo "PASS: no Google ad"
    exit
  fi
  reasons+=$(grep -iE "no AdMob ad" <<<"$log" || true)$'\n'
  sleep 5
done
echo "FAIL: no Google ad after $SECONDS seconds"
sort -u <<<"$reasons"
grep -E "LeanBrowser|AdMob|Ads( |:|$)" <<<"$log" | tail -40 || true
exit 1

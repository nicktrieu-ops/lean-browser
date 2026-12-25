#!/usr/bin/env bash
# Checks whether the phone app has shown a Google ad, by its log.
#   tests/ad-check.sh shown|absent <command that prints the log>
set -euo pipefail
expected=$1
shift
for _ in $(seq 12); do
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
  sleep 5
done
echo "FAIL: no Google ad after a minute"
grep -E "LeanBrowser|AdMob|Ads( |:|$)" <<<"$log" | tail -40 || true
exit 1

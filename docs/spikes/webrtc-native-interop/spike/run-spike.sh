#!/bin/bash
# Re-run the original three Chromium-offers sessions.
# The answerer addendum is run-answerer.sh and run-b2b.sh.
set -u
cd /tmp/wrtc-spike-mesh
BIN=./target/release/spike
CHROMIUM=${CHROMIUM:-/usr/bin/chromium}

run_one() {
  local name=$1 port=$2 max_msg=$3 buffer=$4 urlq=$5
  local udd=/tmp/wrtc-spike-mesh/chr-$name
  rm -rf "$udd" run-$name.out run-$name.err chr-$name.log
  echo "===== RUN $name port=$port max_msg=$max_msg buffer=$buffer ====="
  SPIKE_MAX_MSG=$max_msg SPIKE_BUFFER=$buffer "$BIN" www "$port" > "run-$name.out" 2> "run-$name.err" &
  local sp=$!
  local i
  for i in $(seq 1 100); do
    if grep -q LISTEN "run-$name.err" 2>/dev/null; then break; fi
    if ! kill -0 $sp 2>/dev/null; then echo "spike died"; cat run-$name.err; return 1; fi
    sleep 0.05
  done
  local url="http://127.0.0.1:${port}/${urlq}"
  "$CHROMIUM" --headless=new --no-sandbox --disable-gpu \
    --disable-features=WebRtcHideLocalIpsWithMdns \
    --disable-background-timer-throttling --disable-renderer-backgrounding \
    --allow-loopback-in-peer-connection \
    --user-data-dir="$udd" \
    "$url" > "chr-$name.log" 2>&1 &
  local cp=$!
  local t=0
  while kill -0 $sp 2>/dev/null && [ $t -lt 220 ]; do
    sleep 1
    t=$((t+1))
  done
  kill $cp 2>/dev/null || true
  kill $sp 2>/dev/null || true
  wait $sp 2>/dev/null || true
  wait $cp 2>/dev/null || true
  echo "---- $name result ----"
  cat "run-$name.out"
  echo
  echo "---- $name stderr (filtered) ----"
  grep -E 'LISTEN|OFFER|ANSWER|CHANNEL|ICE|CONNECTED|CMD|PROBE|BULK|TX |LOG |rtc exited|error' "run-$name.err" | head -120
  echo
}

run_one diag 8099 262144 131072 ''
run_one fixed 8100 262144 $((16*1024*1024)) ''
run_one munge 8101 1048576 $((16*1024*1024)) '?mms=1048576'
echo ALL_RUNS_DONE

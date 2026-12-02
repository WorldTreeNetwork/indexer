#!/bin/bash
# Two headless Chromium pages. One offers, one answers, both munge to 1048576.
set -u
cd /tmp/wrtc-spike-mesh
BIN=./target/release/spike
CHROMIUM=${CHROMIUM:-/usr/bin/chromium}
port=8121
rm -rf chr-b2b-offer chr-b2b-answer run-b2b.out run-b2b.err chr-b2b-offer.log chr-b2b-answer.log
echo "===== RUN b2b port=$port ====="
SPIKE_EXPECT=2 SPIKE_MAX_MSG=1048576 SPIKE_BUFFER=$((16 * 1024 * 1024)) \
  "$BIN" www "$port" > run-b2b.out 2> run-b2b.err &
sp=$!
for _i in $(seq 1 100); do
  if grep -q LISTEN run-b2b.err 2>/dev/null; then break; fi
  if ! kill -0 $sp 2>/dev/null; then
    echo SPIKE_DIED
    cat run-b2b.err
    exit 1
  fi
  sleep 0.05
done
flags=(--headless=new --no-sandbox --disable-gpu
  --disable-features=WebRtcHideLocalIpsWithMdns
  --disable-background-timer-throttling --disable-renderer-backgrounding
  --allow-loopback-in-peer-connection)
"$CHROMIUM" "${flags[@]}" --user-data-dir=/tmp/wrtc-spike-mesh/chr-b2b-answer \
  "http://127.0.0.1:${port}/?role=b2b-answer&mms=1048576" > chr-b2b-answer.log 2>&1 &
ca=$!
"$CHROMIUM" "${flags[@]}" --user-data-dir=/tmp/wrtc-spike-mesh/chr-b2b-offer \
  "http://127.0.0.1:${port}/?role=b2b-offer&mms=1048576" > chr-b2b-offer.log 2>&1 &
co=$!
t=0
while kill -0 $sp 2>/dev/null && [ $t -lt 220 ]; do
  sleep 1
  t=$((t + 1))
done
kill $ca $co 2>/dev/null || true
wait $sp 2>/dev/null || true
wait $ca $co 2>/dev/null || true
echo "---- b2b result ----"
cat run-b2b.out
echo
echo "---- b2b stderr ----"
grep -E 'LISTEN|LOG |error|CHANNEL|ICE|CONNECTED' run-b2b.err | head -80
echo B2B_DONE

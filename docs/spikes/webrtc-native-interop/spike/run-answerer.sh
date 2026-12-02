#!/bin/bash
# Chromium answers a native str0m offer. One session.
set -u
cd /tmp/wrtc-spike-mesh
BIN=./target/release/spike
CHROMIUM=${CHROMIUM:-/usr/bin/chromium}
name=answer
port=8120
udd=/tmp/wrtc-spike-mesh/chr-answer
rm -rf "$udd" run-answer.out run-answer.err chr-answer.log
echo "===== RUN answer port=$port native offers, chromium answers ====="
SPIKE_MAX_MSG=1048576 SPIKE_BUFFER=$((16 * 1024 * 1024)) \
  "$BIN" www "$port" > run-answer.out 2> run-answer.err &
sp=$!
for _i in $(seq 1 100); do
  if grep -q LISTEN run-answer.err 2>/dev/null; then break; fi
  if ! kill -0 $sp 2>/dev/null; then
    echo SPIKE_DIED
    cat run-answer.err
    exit 1
  fi
  sleep 0.05
done
url="http://127.0.0.1:${port}/?role=answer&mms=1048576"
"$CHROMIUM" --headless=new --no-sandbox --disable-gpu \
  --disable-features=WebRtcHideLocalIpsWithMdns \
  --disable-background-timer-throttling --disable-renderer-backgrounding \
  --allow-loopback-in-peer-connection \
  --user-data-dir="$udd" \
  "$url" > chr-answer.log 2>&1 &
cp=$!
t=0
while kill -0 $sp 2>/dev/null && [ $t -lt 220 ]; do
  sleep 1
  t=$((t + 1))
done
kill $cp 2>/dev/null || true
wait $sp 2>/dev/null || true
wait $cp 2>/dev/null || true
echo "---- answer result ----"
cat run-answer.out
echo
echo "---- answer stderr ----"
grep -E 'LISTEN|NATIVE_|OFFER|ANSWER|CHANNEL|ICE|CONNECTED|CMD|PROBE|BULK|TX |LOG |rtc exited|error|accept' run-answer.err | head -180
echo ANSWERER_DONE

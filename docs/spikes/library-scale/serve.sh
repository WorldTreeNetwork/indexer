#!/usr/bin/env bash
# Start the real index-server on the mirrored catalogue inside a transient user unit
# limited to the production VM's shape: 4 CPUs of time, 8 GiB, no swap, four physical cores.
# serve.sh WORK BINARY [extra index-server serve flags...]
set -eu
W=$1; BIN=$2; shift 2
KEY=e762acb0882b36489dc43856061643c67b137291eb8edc381fc6ff860f146772
exec systemd-run --user --unit=libtrial --collect --quiet \
  -p CPUQuota=400% -p MemoryMax=8G -p MemorySwapMax=0 \
  -p StandardOutput=append:"$W/logs/server.log" -p StandardError=append:"$W/logs/server.log" \
  taskset -c 0,2,4,6 "$BIN" serve --data "$W/data" --publisher-key "$KEY" \
  --http 127.0.0.1:18097 --tracker-udp 127.0.0.1:16969 --mesh-disable --reload-secs 60 "$@"

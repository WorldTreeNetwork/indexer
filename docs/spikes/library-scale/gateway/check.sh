#!/usr/bin/env bash
# Compare library-unavailable and title responses direct and through the gateway.
# Usage: check.sh WORKDIR SERVER_BINARY ; expects the gateway already listening on 127.0.0.1:18443.
set -u
G=$1; BIN=$2
KEY=$(grep -oE "[0-9a-f]{64}" "$G/fixture.txt" | head -1)
R=(--resolve catalog.worldtree.network:18443:127.0.0.1 -k)
ORIGIN=(-H "Origin: https://openstacks.worldtree.network")
U='v1/search?mode=library&q=jazz&year=1979&language=en'
"$BIN" serve --data "$G/data" --publisher-key "$KEY" --http 127.0.0.1:18197 --tracker-udp 127.0.0.1:16970 \
  --mesh-disable --trusted-proxy 127.0.0.1/32 --forwarded-for-scope connection > "$G/server-nolib.log" 2>&1 &
server=$!
sleep 3
echo "direct library status: $(curl -s -D "$G/direct.hdr" -o "$G/direct.body" "${ORIGIN[@]}" "http://127.0.0.1:18197/$U" -w '%{http_code}')"
echo "gateway library status: $(curl -s "${R[@]}" --http1.1 -D "$G/gw.hdr" -o "$G/gw.body" "${ORIGIN[@]}" "https://catalog.worldtree.network:18443/$U" -w '%{http_code}')"
cat "$G/gw.hdr"; cat "$G/gw.body"; echo
cmp "$G/direct.body" "$G/gw.body" && echo BODY_IDENTICAL
diff <(grep -vi '^date' "$G/direct.hdr") <(grep -vi '^date' "$G/gw.hdr") && echo HEADERS_IDENTICAL
echo "keep-alive, library 503 then title 200 on one client connection:"
curl -s "${R[@]}" --http1.1 "${ORIGIN[@]}" -o /dev/null -w '%{http_code} conn=%{num_connects}\n' "https://catalog.worldtree.network:18443/$U" \
  --next -s "${R[@]}" --http1.1 "${ORIGIN[@]}" -o "$G/title.body" -w '%{http_code} conn=%{num_connects}\n' "https://catalog.worldtree.network:18443/v1/search?q=jazz&limit=10"
python3 -c "import json,sys;d=json.load(open(sys.argv[1]));print('title records',len(d['records']),'total',d['total'],'ranked',d['ranked'])" "$G/title.body"
echo "CORS preflight through gateway: $(curl -s "${R[@]}" --http1.1 -X OPTIONS "${ORIGIN[@]}" -H 'Access-Control-Request-Method: GET' -o /dev/null -w '%{http_code}' "https://catalog.worldtree.network:18443/$U")"
kill $server; wait $server 2>/dev/null
echo "backend stopped:"
curl -s "${R[@]}" --http1.1 "${ORIGIN[@]}" -i "https://catalog.worldtree.network:18443/$U" | head -8

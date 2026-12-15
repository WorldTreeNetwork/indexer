#!/usr/bin/env python3
"""Recording forward proxy for the Archive scrape endpoint.

The real crawler talks to this on localhost; each request is forwarded once,
unchanged, to archive.org. The raw body is kept gzip-compressed and a line of
request metadata is appended to requests.jsonl. No retry and no caching here:
retry policy stays with the crawler under test.
"""
import gzip, hashlib, http.client, http.server, json, sys, time
from pathlib import Path

OUT = Path(sys.argv[1]); PORT = int(sys.argv[2])
RAW = OUT / "raw"; RAW.mkdir(parents=True, exist_ok=True)
LOG = (OUT / "requests.jsonl").open("a")
state = {"n": sum(1 for _ in (OUT / "requests.jsonl").open()), "conn": None}


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *a):
        pass

    def do_GET(self):
        headers = {k: v for k, v in self.headers.items() if k.lower() in ("user-agent", "cache-control", "pragma")}
        started = time.time(); t0 = time.monotonic()
        record = {"n": state["n"], "at": started, "path": self.path}
        try:
            if state["conn"] is None:
                state["conn"] = http.client.HTTPSConnection("archive.org", timeout=115)
            state["conn"].request("GET", self.path, headers=headers)
            r = state["conn"].getresponse(); first = time.monotonic() - t0
            body = r.read()
            record.update(status=r.status, first_byte_s=round(first, 3), elapsed_s=round(time.monotonic() - t0, 3),
                          bytes=len(body), sha256=hashlib.sha256(body).hexdigest(),
                          retry_after=r.getheader("Retry-After"), content_encoding=r.getheader("Content-Encoding"))
            (RAW / f"{state['n']:06}.json.gz").write_bytes(gzip.compress(body, 6))
            self.send_response(r.status)
            self.send_header("Content-Type", r.getheader("Content-Type") or "application/json")
            if r.getheader("Retry-After"):
                self.send_header("Retry-After", r.getheader("Retry-After"))
            self.send_header("Content-Length", str(len(body)))
            self.end_headers(); self.wfile.write(body)
        except Exception as e:  # surface as a transport failure the crawler will retry
            record.update(error=repr(e), elapsed_s=round(time.monotonic() - t0, 3))
            try:
                state["conn"].close()
            except Exception:
                pass
            state["conn"] = None
            self.close_connection = True
            try:
                self.send_response(502); self.send_header("Content-Length", "0"); self.end_headers()
            except Exception:
                pass
        state["n"] += 1
        LOG.write(json.dumps(record) + "\n"); LOG.flush()


http.server.HTTPServer(("127.0.0.1", PORT), Handler).serve_forever()

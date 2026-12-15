#!/usr/bin/env python3
"""Open-loop paced HTTP load. Latency is measured from each request's scheduled
send time, so a slow server cannot hide queueing by slowing the client down.

load.py BASE QUERIES OUT SECONDS name=rate ...   (rate in requests/s per stream)
"""
import http.client, json, queue, sys, threading, time, urllib.parse

base, queries_file, out, seconds = sys.argv[1], sys.argv[2], sys.argv[3], float(sys.argv[4])
rates = dict((a.split("=")[0], float(a.split("=")[1])) for a in sys.argv[5:])
host = urllib.parse.urlsplit(base).netloc
streams = {}
for line in open(queries_file):
    q = json.loads(line); streams.setdefault(q["stream"], []).append(q)
work = queue.Queue(); results = []; lock = threading.Lock(); local = threading.local()
headers = {}
if len(base.split("#")) > 1:
    headers["Host"] = base.split("#")[1]


def worker():
    while True:
        item = work.get()
        if item is None:
            return
        due, q = item
        record = {"stream": q["stream"], "class": q["class"], "due": due}
        try:
            if not hasattr(local, "c"):
                local.c = http.client.HTTPConnection(host, timeout=120)
            local.c.request("GET", q["path"], headers=headers)
            r = local.c.getresponse(); body = r.read(); record["status"] = r.status
            try:
                d = json.loads(body)
                record.update(valid=isinstance(d.get("records"), list), n=len(d.get("records") or []), total=d.get("total"),
                              truncated=d.get("truncated"), mode=d.get("mode"), ranked=d.get("ranked"), error=d.get("error"), reason=d.get("reason"))
            except ValueError:
                record["valid"] = False
        except Exception as e:
            record["transport"] = repr(e)[:120]
            try:
                local.c.close()
            except Exception:
                pass
            if hasattr(local, "c"):
                del local.c
        record["latency_ms"] = (time.time() - due) * 1000
        with lock:
            results.append(record)


threads = [threading.Thread(target=worker, daemon=True) for _ in range(64)]
[t.start() for t in threads]
start = time.time() + 0.5; schedule = []
for name, rate in rates.items():
    n = int(seconds * rate)
    for i in range(n):
        schedule.append((start + i / rate, streams[name][i % len(streams[name])]))
schedule.sort(key=lambda x: x[0])
for due, q in schedule:
    delay = due - time.time()
    if delay > 0:
        time.sleep(delay)
    work.put((due, q))
[work.put(None) for _ in threads]; [t.join(180) for t in threads]
with open(out, "w") as f:
    for r in results:
        f.write(json.dumps(r) + "\n")
print(f"{len(results)}/{len(schedule)} responses written to {out}")

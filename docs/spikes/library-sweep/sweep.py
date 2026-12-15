#!/usr/bin/env python3
"""Drive the real `index-crawler library` over a seeded equal-probability day sample.

Population frame: Archive items with a torrent (btih:*). Each calendar day of
`addeddate` in [2001-01-01, 2026-11-30] is drawn with equal probability
without replacement, and every item added that day is taken, in both
projections. Two whole media strata are also swept end to end to exercise deep
cursor pagination and give a complete identifier range to compare with the
signed catalogue.
"""
import datetime, json, random, subprocess, sys, time
from pathlib import Path

base = Path(__file__).resolve().parent; work = base / "work"
crawler = base.parents[2] / "target/release/index-crawler"
port = int(sys.argv[1]); days_wanted = int(sys.argv[2]); phase = sys.argv[3]
first = datetime.date(2001, 1, 1); span = (datetime.date(2026, 11, 30) - first).days + 1
rng = random.Random(20261215)
days = sorted(first + datetime.timedelta(days=i) for i in rng.sample(range(span), days_wanted))
jobs = []
if phase == "days":
    for d in days:
        for projection in ("short", "prose"):
            jobs.append((f"day-{d}-{projection}", f"btih:* AND addeddate:[{d} TO {d}]", projection))
elif phase == "strata":
    for medium in ("etree", "software"):
        for projection in ("short", "prose"):
            jobs.append((f"stratum-{medium}-{projection}", f"btih:* AND mediatype:{medium}", projection))
log = (work / "runs.jsonl").open("a")
done = {json.loads(l)["label"] for l in (work / "runs.jsonl").open() if json.loads(l)["exit"] == 0}
for label, query, projection in jobs:
    if label in done:
        continue
    command = [str(crawler), "library", "--library", str(work / "sweeps" / label), "--query", query,
               "--scrape-url", f"http://127.0.0.1:{port}/services/search/v1/scrape"]
    if projection == "prose":
        command.append("--prose")
    t0 = time.monotonic(); r = subprocess.run(command, capture_output=True, text=True)
    log.write(json.dumps({"label": label, "query": query, "projection": projection, "exit": r.returncode,
                          "elapsed_s": round(time.monotonic() - t0, 3), "stdout": r.stdout.strip(),
                          "stderr": r.stderr.strip()[-2000:], "at": time.time()}) + "\n"); log.flush()
    print(label, r.returncode, r.stdout.strip() or r.stderr.strip()[-300:], flush=True)

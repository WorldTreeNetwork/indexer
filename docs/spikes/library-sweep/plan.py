#!/usr/bin/env python3
"""Map recorded requests to sweep labels and summarize acquisition cost per projection."""
import collections, json, re, sys, urllib.parse
from pathlib import Path

work = Path(__file__).resolve().parent / "work"
plan = []; cost = collections.defaultdict(lambda: collections.defaultdict(float)); errors = []
for line in (work / "requests.jsonl").open():
    r = json.loads(line); q = urllib.parse.parse_qs(urllib.parse.urlsplit(r["path"]).query)
    query = q["q"][0]; projection = "prose" if "description" in q["fields"][0].split(",") else "short"
    if "trial" in sys.argv[1:] and r["n"] < 2:
        continue
    m = re.search(r"addeddate:\[(\S+) TO", query); s = re.search(r"mediatype:(\w+)", query)
    label = f"day-{m.group(1)}" if m else f"stratum-{s.group(1)}"
    kind = "days" if m else label
    if r.get("status") != 200:
        errors.append({k: r.get(k) for k in ("n", "status", "error", "elapsed_s")}); continue
    if r["n"] >= 2:
        plan.append(f"{r['n']}\t{label}-{projection}\t{projection}")
        c = cost[f"{kind}/{projection}"]; c["requests"] += 1; c["bytes"] += r["bytes"]; c["seconds"] += r["elapsed_s"]
        c["first_byte_seconds"] += r["first_byte_s"]; c["max_bytes"] = max(c["max_bytes"], r["bytes"]); c["max_seconds"] = max(c["max_seconds"], r["elapsed_s"])
        if r["bytes"] > 2_000_000:
            c["full_pages"] += 1; c["full_page_seconds"] += r["elapsed_s"]; c["full_page_bytes"] += r["bytes"]
(work / "plan.tsv").write_text("\n".join(plan) + "\n")
print(json.dumps({"accepted_requests": len(plan), "failed_requests": errors, "cost": cost}, indent=1))

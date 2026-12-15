#!/usr/bin/env python3
"""Summarize load.py output. Useful = HTTP 200, valid JSON, no truncation, at least one record."""
import collections, json, sys


def q(v, p):
    v = sorted(v); return round(v[min(len(v) - 1, int(len(v) * p))], 1) if v else None


out = {}
for path in sys.argv[1:]:
    rows = [json.loads(l) for l in open(path)]
    groups = collections.defaultdict(list)
    for r in rows:
        groups[r["stream"]].append(r); groups[r["stream"] + "/" + r["class"]].append(r)
    summary = {}
    for name, rs in sorted(groups.items()):
        useful = [r for r in rs if r.get("status") == 200 and r.get("valid") and not r.get("truncated") and r.get("n", 0) > 0]
        ok_empty = [r for r in rs if r.get("status") == 200 and r.get("valid") and not r.get("truncated") and r.get("n", 0) == 0]
        lat = [r["latency_ms"] for r in rs if r.get("status") == 200 and r.get("valid") and not r.get("truncated")]
        summary[name] = {"sent": len(rs), "useful": len(useful), "valid_empty": len(ok_empty),
                         "status": dict(collections.Counter(str(r.get("status", "transport")) for r in rs)),
                         "truncated": dict(collections.Counter(str(r.get("truncated")) for r in rs if r.get("truncated"))),
                         "reasons": dict(collections.Counter(str(r.get("reason")) for r in rs if r.get("reason"))),
                         "ok_ms": {"p50": q(lat, .5), "p95": q(lat, .95), "p99": q(lat, .99), "max": q(lat, 1.0)},
                         "all_ms_p99": q([r["latency_ms"] for r in rs], .99)}
    out[path] = summary
print(json.dumps(out, indent=1))

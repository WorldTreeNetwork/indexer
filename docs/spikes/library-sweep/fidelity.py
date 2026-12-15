#!/usr/bin/env python3
"""Compare scrape projection fields with the per-item metadata API for a seeded random sample.

fidelity.py N  — one request per second, generic User-Agent, 30 s timeout, no retry.
Raw metadata responses are kept under work/metadata/.
"""
import gzip, json, random, sys, time, urllib.request
from pathlib import Path

work = Path(__file__).resolve().parent / "work"; out = work / "metadata"; out.mkdir(exist_ok=True)
n = int(sys.argv[1]); rng = random.Random(1215)
ids = [l.split("\t")[0] for l in (work / "ids.tsv").open() if l.rstrip().split("\t")[5].startswith("day-")]
chosen = set(rng.sample(ids, n))
scrape = {}
for line in (work / "plan.tsv").open():
    num, label, projection = line.rstrip().split("\t")
    if projection != "prose" or not label.startswith("day-"):
        continue
    for item in json.loads(gzip.open(work / "raw" / f"{int(num):06}.json.gz").read())["items"]:
        if item.get("identifier") in chosen:
            scrape[item["identifier"]] = item
listed = lambda v: [] if v is None else ([str(x) for x in v] if isinstance(v, list) else [str(v)])
FIELDS = ["creator", "subject", "date", "language", "description"]
result = {"sampled": len(scrape), "fetched": 0, "errors": 0, "gone": 0, "btih_equal": 0, "btih_differs": 0, "btih_missing_in_metadata": 0,
          "fields": {f: {"equal": 0, "both_absent": 0, "scrape_absent_only": 0, "metadata_absent_only": 0, "differs": 0, "differs_only_by_split_or_date_form": 0} for f in FIELDS}, "examples": []}
for identifier, item in sorted(scrape.items()):
    path = out / (identifier.replace("/", "_") + ".json")
    if not path.exists():
        try:
            req = urllib.request.Request("https://archive.org/metadata/" + urllib.request.quote(identifier), headers={"User-Agent": "index-crawler/0.1"})
            path.write_bytes(urllib.request.urlopen(req, timeout=30).read())
        except Exception as e:
            result["errors"] += 1; continue
        time.sleep(1)
    doc = json.loads(path.read_bytes()); result["fetched"] += 1
    meta = doc.get("metadata")
    if not meta:
        result["gone"] += 1; continue
    torrent = [f.get("btih") for f in doc.get("files", []) if f.get("btih")]
    if not torrent:
        result["btih_missing_in_metadata"] += 1
    elif item.get("btih", "").lower() in [t.lower() for t in torrent]:
        result["btih_equal"] += 1
    else:
        result["btih_differs"] += 1
    for f in FIELDS:
        a, b = listed(item.get(f)), listed(meta.get(f)); r = result["fields"][f]
        if not a and not b:
            r["both_absent"] += 1
        elif a == b:
            r["equal"] += 1
        elif not a:
            r["scrape_absent_only"] += 1
        elif not b:
            r["metadata_absent_only"] += 1
        else:
            split = lambda v: sorted(x.strip() for s in v for x in s.split(";") if x.strip())
            if split(a) == split(b) or (f == "date" and a[0][:len(b[0])] == b[0]) or (f == "description" and "\n".join(a) == "\n".join(b)):
                r["differs_only_by_split_or_date_form"] += 1
            else:
                r["differs"] += 1
                if len(result["examples"]) < 12:
                    result["examples"].append({"id": identifier, "field": f, "scrape": [x[:160] for x in a[:3]], "metadata": [x[:160] for x in b[:3]]})
print(json.dumps(result, indent=1, ensure_ascii=False))

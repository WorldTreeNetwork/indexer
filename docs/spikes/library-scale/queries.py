#!/usr/bin/env python3
"""Build a fixed query mix from sampled documents of the trial corpus.

Each query is derived from one real catalogue title joined with the metadata row
the trial index holds for it, so strict matches exist by construction. Broad
single-word queries exercise long postings and facet collection.
queries.py SAMPLE OUT [prose]
"""
import json, random, re, sys, urllib.parse

sample, out = sys.argv[1], sys.argv[2]; prose = len(sys.argv) > 3
rng = random.Random(26); docs = [json.loads(l) for l in open(sample)]
rng.shuffle(docs)
tok = lambda s: [t for t in re.findall(r"[^\W_]+", s.lower()) if len(t) >= 3]
BROAD = ["the", "music", "live", "radio", "book", "news", "history", "and", "2020", "report", "john", "world"]
ENGLISH = {"eng", "english", "en"}


def path(q, mode, **kw):
    p = {"q": q, "limit": "10"}; p.update(kw)
    if mode == "library":
        p["mode"] = "library"
    return "/v1/search?" + urllib.parse.urlencode(p)


def year(d):
    v = d["date"]["values"]
    return v[0][:4] if len(v) == 1 and re.fullmatch(r"\d{4}(-\d\d(-\d\d(T\d\d:\d\d:\d\dZ)?)?)?", v[0]) else None


rows = []
for d in docs:
    t = tok(d["title"])
    if len(t) < 2:
        continue
    a, b = rng.sample(t, 2)
    rows.append(("title", "title-2tok", path(f"{a} {b}", "title")))
    rows.append(("library", "title-2tok", path(f"{a} {b}", "library")))
    c = [x for v in d["creator"]["values"] for x in tok(v)]
    if c:
        rows.append(("library", "creator-title", path(f"{c[-1]} {a}", "library")))
    s = [tok(v) for v in d["subject"]["values"] if tok(v)]
    if s:
        rows.append(("library", "subject", path(" ".join(rng.choice(s)[:2]), "library")))
    y = year(d)
    if y:
        rows.append(("library", "title-year", path(f"{a} {y}", "library")))
        lang = "en" if any(v.lower() in ENGLISH for v in d["language"]["values"]) else None
        if lang:
            rows.append(("library", "filtered-facets", path(a, "library", language=lang, year=f"{max(1, int(y) - 10)}-{int(y) + 10}", facets="language,year")))
    if prose and d["description"]["values"]:
        w = tok(d["description"]["values"][0])
        if len(w) >= 6:
            i = rng.randrange(len(w) - 2)
            rows.append(("library", "description", path(" ".join(w[i:i + 3]), "library")))
    if rng.random() < 0.15:
        rows.append(("library", "exact", path(d["identifier"], "library")))
        rows.append(("title", "exact", path(d["identifier"], "title")))
    if rng.random() < 0.1:
        rows.append(("title", "typed", path(a, "title", type=d["mediatype"])))
for w in BROAD:
    for _ in range(40):
        rows.append(("library", "broad", path(w, "library")))
        rows.append(("title", "broad", path(w, "title")))
    for _ in range(20):
        rows.append(("library", "broad-facets", path(w, "library", facets="language,year")))
rng.shuffle(rows)
with open(out, "w") as f:
    for stream, cls, p in rows:
        f.write(json.dumps({"stream": stream, "class": cls, "path": p}) + "\n")
import collections
print(collections.Counter((s, c) for s, c, _ in rows))

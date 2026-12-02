#!/usr/bin/env python3
"""Polite probe of archive.org scrape cache identity. One request at a time."""

import json
import time
import urllib.error
import urllib.parse
import urllib.request
from datetime import datetime, timezone
from pathlib import Path

UA = "index-crawler/0.1 (metadata-only; operator contact unset)"
BASE = "https://archive.org/services/search/v1/scrape"
OUT = Path("/tmp/ia-stale")
OUT.mkdir(parents=True, exist_ok=True)
GAP = 2.5

QM = "collection:nasa AND mediatype:movies"
QA = "collection:nasa AND mediatype:audio"
QI = "collection:nasa AND mediatype:image"
QD = "collection:nasa AND oai_updatedate:[2020-01-01 TO *]"
F1 = "identifier,mediatype"
F1R = "mediatype,identifier"
F2 = "identifier,oai_updatedate"
F2R = "oai_updatedate,identifier"
FCUR = "identifier,collection,mediatype"
F3 = "identifier,addeddate"
F3R = "addeddate,identifier"
F4 = "identifier,publicdate"
FERR = "identifier,title"
FERR2 = "identifier,title,btih"

state = {}
n = 0


def now():
    return datetime.now(timezone.utc).strftime("%H:%M:%S")


def summarize(body: bytes):
    try:
        doc = json.loads(body)
    except Exception:
        text = body[:400].decode("utf-8", "replace").replace("\n", " ")
        return {"kind": "nonjson", "len": len(body), "head": text}
    items = doc.get("items") or []
    ids = []
    for item in items[:3]:
        if isinstance(item, dict):
            ids.append(item.get("identifier"))
    first = items[0] if items and isinstance(items[0], dict) else {}
    return {
        "kind": "json",
        "total": doc.get("total"),
        "count": doc.get("count"),
        "n": len(items),
        "first": first.get("identifier"),
        "mediatype": first.get("mediatype"),
        "collection": first.get("collection"),
        "oai": first.get("oai_updatedate"),
        "added": first.get("addeddate"),
        "public": first.get("publicdate"),
        "ids": ids,
        "cursor": bool(doc.get("cursor")),
        "cursor_val": doc.get("cursor") if isinstance(doc.get("cursor"), str) else None,
        "keys": sorted(doc.keys()),
    }


def request(label, q, fields, count=100, cursor=None, extra=None, param_order="fields-q-count"):
    global n
    n += 1
    time.sleep(GAP)
    pairs = {
        "fields": fields,
        "q": q,
        "count": str(count),
    }
    if cursor:
        pairs["cursor"] = cursor
    if param_order == "fields-q-count":
        order = ["fields", "q", "count"]
    elif param_order == "q-count-fields":
        order = ["q", "count", "fields"]
    else:
        order = ["fields", "q", "count"]
    if cursor:
        order.append("cursor")
    seq = [(k, pairs[k]) for k in order]
    if extra:
        seq.extend(extra)
    url = BASE + "?" + urllib.parse.urlencode(seq)
    req = urllib.request.Request(
        url,
        headers={
            "User-Agent": UA,
            "Cache-Control": "no-cache",
            "Pragma": "no-cache",
            "Accept": "application/json",
        },
        method="GET",
    )
    t0 = time.time()
    try:
        with urllib.request.urlopen(req, timeout=90) as resp:
            body = resp.read()
            status = resp.status
            headers = {k: v for k, v in resp.headers.items()}
    except urllib.error.HTTPError as err:
        body = err.read()
        status = err.code
        headers = {k: v for k, v in err.headers.items()}
    except Exception as err:
        print(f"{now()} #{n} {label} EXC {err}", flush=True)
        return None
    elapsed = time.time() - t0
    (OUT / f"{n:02d}-{label}.body").write_bytes(body)
    (OUT / f"{n:02d}-{label}.hdr").write_text(json.dumps(headers, indent=2), encoding="utf-8")
    (OUT / f"{n:02d}-{label}.url").write_text(url, encoding="utf-8")
    info = summarize(body)
    interesting = {
        k: headers.get(k)
        for k in (
            "Cache-Control",
            "Age",
            "X-Cache",
            "X-Cache-Status",
            "CF-Cache-Status",
            "Via",
            "Server",
            "Content-Type",
            "Warning",
        )
        if headers.get(k)
    }
    line = {
        "n": n,
        "t": now(),
        "label": label,
        "status": status,
        "ms": int(elapsed * 1000),
        "headers": interesting,
        "info": {k: v for k, v in info.items() if k != "cursor_val"},
    }
    print(json.dumps(line), flush=True)
    if info.get("kind") == "json" and info.get("cursor_val"):
        state[label] = info["cursor_val"]
    state["last_" + label] = info
    return info


def main():
    print("start", now(), flush=True)
    request("movies-f1", QM, F1)
    request("audio-f1-same-fields", QA, F1)
    request("audio-f1-reordered", QA, F1R)
    request("image-f1-same-as-first", QI, F1)
    request("image-f1-reordered", QI, F1R)

    request("movies-f2", QM, F2)
    request("audio-f2-same-fields", QA, F2)
    request("audio-f2-reordered", QA, F2R)

    request("movies-f1-count200", QM, F1, count=200)
    request("audio-f1-count200", QA, F1, count=200)

    request("movies-fcur", QM, FCUR)
    cursor = state.get("movies-fcur")
    request("audio-fcur-nocursor", QA, FCUR)
    if cursor:
        request("movies-fcur-page2", QM, FCUR, cursor=cursor)
        request("audio-fcur-with-movies-cursor", QA, FCUR, cursor=cursor)
    else:
        print("NO_CURSOR movies-fcur", flush=True)

    request("movies-f4", QM, F4)
    request("audio-f4-param-order", QA, F4, param_order="q-count-fields")
    request("audio-f4-fields-first", QA, F4)

    request("movies-f3", QM, F3)
    request("movies-f3-repeat", QM, F3)
    request("movies-f3-reordered", QM, F3R)

    request("err-underscore", "collection:nasa", FERR, extra=[("_", "x")])
    request("err-count101", "collection:nasa", FERR2, count=101)

    # Date filter with a fields string not used above, then the same fields on another query.
    request("date-fresh", QD, "oai_updatedate,mediatype,identifier")
    request("movies-after-date-same-fields", QM, "oai_updatedate,mediatype,identifier")

    print("sleep 60", now(), flush=True)
    time.sleep(60)
    request("ttl60-audio-f2", QA, F2)
    print("sleep 120", now(), flush=True)
    time.sleep(120)
    request("ttl180-audio-f2", QA, F2)
    print("done", now(), "requests", n, flush=True)


if __name__ == "__main__":
    main()

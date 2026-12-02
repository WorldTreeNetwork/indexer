#!/usr/bin/env python3
"""Follow-up: cold pagination, cursor with a new fields string, unknown and repeated fields."""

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
QM = "collection:nasa AND mediatype:movies"
GAP = 2.5
n = 26


def now():
    return datetime.now(timezone.utc).strftime("%H:%M:%S")


def one(label, q, fields, count=100, cursor=None):
    global n
    n += 1
    time.sleep(GAP)
    seq = [("fields", fields), ("q", q), ("count", str(count))]
    if cursor:
        seq.append(("cursor", cursor))
    url = BASE + "?" + urllib.parse.urlencode(seq)
    req = urllib.request.Request(
        url,
        headers={
            "User-Agent": UA,
            "Cache-Control": "no-cache",
            "Pragma": "no-cache",
            "Accept": "application/json",
        },
    )
    t0 = time.time()
    try:
        with urllib.request.urlopen(req, timeout=90) as resp:
            body = resp.read()
            status = resp.status
    except urllib.error.HTTPError as err:
        body = err.read()
        status = err.code
    (OUT / f"{n:02d}-{label}.body").write_bytes(body)
    (OUT / f"{n:02d}-{label}.url").write_text(url, encoding="utf-8")
    try:
        doc = json.loads(body)
    except Exception:
        print(json.dumps({"n": n, "t": now(), "label": label, "status": status, "head": body[:300].decode("utf-8", "replace")}), flush=True)
        return None
    items = doc.get("items") or []
    first = items[0].get("identifier") if items else None
    last = items[-1].get("identifier") if items else None
    info = {
        "n": n,
        "t": now(),
        "label": label,
        "status": status,
        "ms": int((time.time() - t0) * 1000),
        "total": doc.get("total"),
        "count": doc.get("count"),
        "nitems": len(items),
        "first": first,
        "last": last,
        "mediatype": (items[0].get("mediatype") if items else None),
        "keys": sorted(doc.keys()),
        "error": doc.get("error"),
        "has_cursor": bool(doc.get("cursor")),
        "has_previous": "previous" in doc,
    }
    print(json.dumps(info), flush=True)
    return doc


def main():
    fields = "title,identifier,mediatype"
    page1 = one("cold-page1", QM, fields)
    cursor = page1.get("cursor") if page1 else None
    page2 = one("cold-page2-same-fields", QM, fields, cursor=cursor)
    # A fields string that has not been used, with the page-1 cursor.
    one("page2-new-fields", QM, "mediatype,title,identifier", cursor=cursor)
    one("unknown-field", "collection:nasa", "identifier,mediatype,nosuchfieldzzz")
    one("repeat-field-movies", QM, "identifier,mediatype,identifier")
    one("repeat-field-audio", "collection:nasa AND mediatype:audio", "identifier,mediatype,identifier")
    print("done", now(), flush=True)


if __name__ == "__main__":
    main()

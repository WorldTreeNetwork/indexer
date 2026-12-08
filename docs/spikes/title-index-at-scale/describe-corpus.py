#!/usr/bin/env python3
"""Record partition counts and estimate the title distribution from 1/64 rows."""
import argparse
from collections import Counter
import json
from pathlib import Path
import re

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("work", type=Path)
args = parser.parse_args()

parts = []
words = Counter()
title_chars = []
title_words = []
mediatypes = Counter()
empty = 0
files = sorted((int(path.stem[1:]), path) for path in args.work.glob("s[0-9]*.jsonl"))
for seq, path in files:
    count = 0
    with path.open("rb") as source:
        for count, line in enumerate(source, 1):
            if (count + seq) % 64:
                continue
            row = json.loads(line)
            title = row.get("title") or ""
            tokens = re.findall(r"[^\W_]+", title.lower())
            words.update(set(tokens))
            title_chars.append(len(title))
            title_words.append(len(tokens))
            mediatypes[row.get("mediatype") or "unknown"] += 1
            empty += not title
    parts.append({"seq": seq, "file": path.name, "count": count})
assert parts, "no corpus files"
(args.work / "corpus.json").write_text(json.dumps(parts))

def percentiles(values):
    values.sort()
    return {str(p): values[(len(values) * p + 99) // 100 - 1] for p in (50, 90, 99)}

print(json.dumps({
    "documents": sum(part["count"] for part in parts),
    "partitions": [{"seq": part["seq"], "count": part["count"]} for part in parts],
    "sample": len(title_chars),
    "empty_titles": empty,
    "title_characters": percentiles(title_chars),
    "title_tokens": percentiles(title_words),
    "mediatypes": mediatypes,
    "top_title_token_document_frequencies": words.most_common(30),
}, indent=2))

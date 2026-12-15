#!/usr/bin/env python3
"""Mirror every chunk of the public signed catalogue. Four persistent HTTPS workers, resumable.

Reads only the public endpoint a catalogue reader uses; honours 429/5xx Retry-After.
"""
import concurrent.futures, email.utils, http.client, sys, threading, time
from pathlib import Path

HOST = "catalog.worldtree.network"
HEADERS = {"User-Agent": "Catalogue Research Benchmark/1.0"}
SIZE = 262_144
local = threading.local()


def fetch(root, cache):
    destination = cache / root
    if destination.exists() and destination.stat().st_size == SIZE:
        return 0
    for attempt in range(8):
        if not hasattr(local, "connection"):
            local.connection = http.client.HTTPSConnection(HOST, timeout=60)
        retry_after = None
        try:
            local.connection.request("GET", f"/chunks/{root}", headers=HEADERS)
            response = local.connection.getresponse()
            content = response.read()
            if response.status == 200 and len(content) == SIZE:
                temporary = destination.with_suffix(".part")
                temporary.write_bytes(content)
                temporary.replace(destination)
                return 1
            if response.status not in (200, 429, 500, 502, 503, 504):
                raise RuntimeError(f"{root}: HTTP {response.status}")
            retry_after = response.getheader("Retry-After")
            delay = max(60 if response.status == 429 else 2, 2 ** attempt)
            problem = f"HTTP {response.status}, {len(content)} bytes"
        except (OSError, http.client.HTTPException) as error:
            delay = max(2, 2 ** attempt)
            problem = str(error)
        local.connection.close()
        del local.connection
        if retry_after:
            wait = (int(retry_after) if retry_after.isdecimal()
                    else email.utils.parsedate_to_datetime(retry_after).timestamp() - time.time())
            delay = max(delay, wait)
        print(f"{root}: {problem}, retry in {delay:.0f}s", flush=True)
        time.sleep(delay)
    raise RuntimeError(f"{root}: retries exhausted")


def main():
    work = Path(sys.argv[1])
    cache = work / "chunks"
    roots = sorted(set((work / "roots.txt").read_text().split()))
    start = time.perf_counter()
    fetched = 0
    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as executor:
        for i, n in enumerate(executor.map(lambda r: fetch(r, cache), roots), 1):
            fetched += n
            if i % 2000 == 0 or i == len(roots):
                print(f"{i}/{len(roots)} present, {fetched} fetched, {time.perf_counter() - start:.0f}s", flush=True)


if __name__ == "__main__":
    main()

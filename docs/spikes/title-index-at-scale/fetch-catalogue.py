#!/usr/bin/env python3
"""Cache signed catalogue manifest and selected chunks with six persistent HTTPS workers."""
import argparse
import concurrent.futures
import email.utils
import http.client
from pathlib import Path
import subprocess
import threading
import time

HOST = "catalog.worldtree.network"
HEADERS = {"User-Agent": "Catalogue Research Benchmark/1.0"}
local = threading.local()


def fetch(path, destination, size=None):
    if destination.exists() and (size is None or destination.stat().st_size == size):
        return
    for attempt in range(6):
        if not hasattr(local, "connection"):
            local.connection = http.client.HTTPSConnection(HOST, timeout=60)
        retry_after = None
        try:
            local.connection.request("GET", path, headers=HEADERS)
            response = local.connection.getresponse()
            content = response.read()
            if response.status == 200 and (size is None or len(content) == size):
                temporary = destination.with_suffix(".part")
                temporary.write_bytes(content)
                temporary.replace(destination)
                return
            if response.status not in (200, 429, 500, 502, 503, 504):
                raise RuntimeError(f"{path}: HTTP {response.status}")
            retry_after = response.getheader("Retry-After")
            delay = max(60 if response.status == 429 else 2, 2 ** attempt)
            problem = f"HTTP {response.status}, {len(content)} bytes"
        except (OSError, http.client.HTTPException) as error:
            delay = max(2, 2 ** attempt)
            problem = str(error)
        local.connection.close()
        if attempt == 5:
            raise RuntimeError(f"{path}: {problem}")
        if retry_after:
            retry_delay = (int(retry_after) if retry_after.isdecimal()
                           else email.utils.parsedate_to_datetime(retry_after).timestamp()
                           - time.time())
            delay = max(delay, retry_delay)
        print(f"{path}: {problem}, retry in {delay:.0f}s", flush=True)
        time.sleep(delay)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reader", type=Path)
    parser.add_argument("work", type=Path)
    parser.add_argument("--target", type=int, default=11_000_000)
    args = parser.parse_args()
    args.work.mkdir(exist_ok=True)
    cache = args.work / "chunks"
    cache.mkdir(exist_ok=True)
    fetch("/manifest", args.work / "manifest.ixsm")
    for phase in ("directories", "chunks"):
        start = time.perf_counter()
        roots = subprocess.check_output(
            [args.reader, phase, args.work, str(args.target)], text=True
        ).splitlines()
        print(f"{phase}: {len(roots)} roots", flush=True)
        with concurrent.futures.ThreadPoolExecutor(max_workers=6) as executor:
            for i, _ in enumerate(executor.map(
                lambda root: fetch(f"/chunks/{root}", cache / root, 262_144),
                roots,
            ), 1):
                if i % 250 == 0 or i == len(roots):
                    print(f"{phase}: {i}/{len(roots)} cached", flush=True)
        print(f"{phase}: {time.perf_counter() - start:.2f}s", flush=True)
    start = time.perf_counter()
    subprocess.run([args.reader, "extract", args.work, str(args.target)], check=True)
    print(f"extract: {time.perf_counter() - start:.2f}s", flush=True)


if __name__ == "__main__":
    main()

#!/bin/sh
# Re-run the polite probes. They contact archive.org. One request at a time.
python3 "$(dirname "$0")/probe.py"
python3 "$(dirname "$0")/follow.py"

#!/bin/sh
set -eu
cd "$(dirname "$0")/../../.."
python3 docs/spikes/library-feed/sample.py --offline
# Explicit public reacquisition (8 sequential requests): omit --offline.

#!/usr/bin/env python3
"""Sample the trial unit's cgroup and its directories every two seconds.

Memory and CPU come from the unit's own cgroup v2 files, so they are the
figures the kernel enforces the limits against. Disk is both the sum of file
lengths and allocated 512-byte blocks under each watched directory.
"""
import json, os, sys, time
from pathlib import Path

unit, out, phase_file = sys.argv[1], sys.argv[2], sys.argv[3]
watched = sys.argv[4:]
cg = Path(f"/sys/fs/cgroup/user.slice/user-{os.getuid()}.slice/user@{os.getuid()}.service/app.slice/{unit}.service")


def kv(name, keys=None):
    try:
        d = dict(l.split()[:2] for l in (cg / name).read_text().splitlines() if l.strip())
        return {k: int(v) for k, v in d.items() if keys is None or k in keys}
    except OSError:
        return {}


def one(name):
    try:
        return int((cg / name).read_text())
    except (OSError, ValueError):
        return None


def tree(path):
    logical = allocated = files = 0
    stack = [path]
    while stack:
        try:
            with os.scandir(stack.pop()) as it:
                for e in it:
                    try:
                        if e.is_dir(follow_symlinks=False):
                            stack.append(e.path)
                        else:
                            s = e.stat(follow_symlinks=False); logical += s.st_size; allocated += s.st_blocks * 512; files += 1
                    except OSError:
                        pass
        except OSError:
            pass
    return {"logical": logical, "allocated": allocated, "files": files}


with open(out, "a") as f:
    while True:
        row = {"t": time.time(), "phase": Path(phase_file).read_text().strip() if os.path.exists(phase_file) else "",
               "mem_current": one("memory.current"), "mem_peak": one("memory.peak"),
               "mem": kv("memory.stat", {"anon", "file", "pgmajfault", "workingset_refault_file"}),
               "mem_events": kv("memory.events"), "cpu": kv("cpu.stat", {"usage_usec", "nr_throttled", "throttled_usec"}),
               "disk": {w: tree(w) for w in watched}, "generations": {w: sorted(os.listdir(w)) for w in watched if os.path.isdir(w) and w.endswith("index")},
               "loadavg": os.getloadavg()[0]}
        f.write(json.dumps(row) + "\n"); f.flush()
        time.sleep(2)

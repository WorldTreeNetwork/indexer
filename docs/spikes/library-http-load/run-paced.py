import os, resource, glob
# Build first; execute the unique integration-test binary, independent of hash.
binaries=[p for p in glob.glob('target/debug/deps/library_release_load-*') if os.path.isfile(p) and os.access(p,os.X_OK)]
assert len(binaries)==1, binaries
cpus=sorted(os.sched_getaffinity(0))[:2]
os.sched_setaffinity(0,cpus)
resource.setrlimit(resource.RLIMIT_AS,(8*1024**3,8*1024**3))
os.execv(binaries[0],['library_release_load','paced_http_load','--ignored','--nocapture'])

"""Run bounded child and report Linux resource accounting without GNU time."""
import json, pathlib, resource, subprocess, sys, time
base=pathlib.Path(__file__).resolve().parent
work=base/'work'/str(time.time_ns()); work.mkdir(parents=True)
start=time.monotonic()
command=[str(base/'bench/target/release/library-capacity'),str(base.parent/'library-feed/capacity-corpus.jsonl'),str(work),'40000']
result=subprocess.run(command,timeout=300)
r=resource.getrusage(resource.RUSAGE_CHILDREN)
print(json.dumps({'exit_code':result.returncode,'elapsed_seconds':time.monotonic()-start,'max_rss_kib':r.ru_maxrss,'user_seconds':r.ru_utime,'system_seconds':r.ru_stime,'major_faults':r.ru_majflt,'minor_faults':r.ru_minflt}),file=sys.stderr)
sys.exit(result.returncode)

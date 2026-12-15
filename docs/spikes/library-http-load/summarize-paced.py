import json, math, re, collections
from pathlib import Path
root=Path(__file__).resolve().parent
def stats(rows,elapsed):
 times=sorted(rows)
 return {'n':len(times),'per_second':len(times)/elapsed,'p50_p95_p99_ms':[times[min(len(times)-1,math.ceil(p*len(times))-1)] for p in [.5,.95,.99]] if times else []}
old=json.loads((root/'requests.json').read_text()); elapsed=float(re.search(r'elapsed_s=([0-9.]+)',(root/'run.log').read_text())[1])
control={m:stats([r[1]/1000 for r in old if r[0]==m and r[2]==200 and r[3] is None],elapsed) for m in ['title','library']}
control['caveat']='Untruncated HTTP-200 candidates only: historical tuples did not retain body validity. Malformed JSON became null and cannot be excluded retrospectively; these are NOT verified successful-only statistics.'
(root/'control-candidates.json').write_text(json.dumps(control,indent=2))
p=json.loads((root/'paced-v1.json').read_text());out={'elapsed_s':p['elapsed_s'],'refresh_ms':p['refresh_ms'],'rollback_ms':p['rollback_ms']}
for mode in ['title','library']:
 for query in ['owl dusk','topic7']:
  rows=[r for r in p['rows'] if r[0]==mode and r[1]==query]
  out[mode+'/'+query]={'successful':stats([r[2]/1000 for r in rows if r[3]==200 and r[5] and r[6]],p['elapsed_s']),'outcomes':dict(collections.Counter(str((r[3],r[4],r[5],r[6])) for r in rows)),'first_ms':rows[0][2]/1000}
out['peak_disk_bytes_sampled']=max(r['disk_bytes'] for r in p['resources'])
out['peak_VmHWM_KiB_sampled']=max(int(re.search(r'VmHWM:\s+(\d+)',r['status'])[1]) for r in p['resources'])
out['admission']=[p['concurrent_default'],p['queue_default']]
(root/'paced-summary.json').write_text(json.dumps(out,indent=2))
print(json.dumps(out,indent=2))

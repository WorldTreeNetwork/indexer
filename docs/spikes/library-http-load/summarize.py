import json, collections, math
rows=json.load(open('docs/spikes/library-http-load/requests.json'))
result={}
for mode in ['title','library']:
 r=[x for x in rows if x[0]==mode]; times=sorted(x[1]/1000 for x in r)
 result[mode]={'requests':len(r),'requests_per_60s':len(r)/60,'latency_ms':{str(p):times[min(len(times)-1,math.ceil(p*len(times))-1)] for p in [.5,.95,.99]},'status':dict(collections.Counter(str(x[2]) for x in r)),'truncated':dict(collections.Counter(str(x[3]) for x in r)),'first_ms':r[0][1]/1000}
print(json.dumps(result,indent=2))

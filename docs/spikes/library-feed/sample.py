"""Bounded public scrape probe; one request at a time, no retries, 16 MiB cap."""
import argparse, collections, datetime, hashlib, json, pathlib, re, time, urllib.parse, urllib.request
P = pathlib.Path(__file__).resolve().parent
FIELDS = ['identifier','title','mediatype','creator','subject','date','language','description']
MEDIA = ['texts','audio','movies','software']
p = argparse.ArgumentParser(); p.add_argument('--offline',action='store_true'); args=p.parse_args()
results=[]
for medium in MEDIA:
    for projection in ['short','prose']:
        name=f'{medium}-{projection}'; raw=P/(name+'.json'); meta=P/(name+'.request.json')
        if not args.offline:
            query=f'mediatype:{medium} AND btih:*'
            fields=FIELDS[:-1] if projection=='short' else FIELDS
            token='c'+hashlib.sha256((query+projection+'library-feed-v1').encode()).hexdigest()[:16]
            url='https://archive.org/services/search/v1/scrape?'+urllib.parse.urlencode({'q':query,'count':100,'fields':','.join(fields+[token])})
            record={'url':url,'at':datetime.datetime.now(datetime.timezone.utc).isoformat()}; start=time.monotonic()
            try:
                req=urllib.request.Request(url,headers={'User-Agent':'WorldTree-library-feed-research/1.0','Cache-Control':'no-cache','Pragma':'no-cache'})
                with urllib.request.urlopen(req,timeout=30) as r:
                    body=r.read(16*1024*1024+1); record.update(status=r.status,headers=dict(r.headers))
                if len(body)>16*1024*1024: raise ValueError('response cap exceeded')
                raw.write_bytes(body)
            except Exception as e: record['error']=str(e)
            record['elapsed_seconds']=time.monotonic()-start; meta.write_text(json.dumps(record,indent=2)); time.sleep(1)
        record=json.loads(meta.read_text()); result={'sample':name,'request':record}
        if 'error' not in record:
            body=raw.read_bytes(); data=json.loads(body); items=data.get('items',[])
            result.update(bytes=len(body),sha256=hashlib.sha256(body).hexdigest(),items=len(items),cursor_present=bool(data.get('cursor')),fields={})
            result['wrong_medium']=sum(x.get('mediatype')!=medium for x in items)
            for field in FIELDS[3:]:
                vals=[x.get(field) for x in items]; present=[v for v in vals if v not in (None,'',[])]
                result['fields'][field]={'present':len(present),'missing':len(vals)-len(present),'multivalued':sum(isinstance(v,list) and len(v)>1 for v in present)}
            dates=[str(x.get('date','')) for x in items]
            result['year']={'single_year':sum(len(set(re.findall(r'(?<!\d)(?:1\d{3}|20\d{2})(?!\d)',v)))==1 for v in dates),'ambiguous_or_unparsed':sum(bool(v) and len(set(re.findall(r'(?<!\d)(?:1\d{3}|20\d{2})(?!\d)',v)))!=1 for v in dates)}
            descriptions=[str(x.get('description','')) for x in items]
            result['description']={'over_4096_utf8':sum(len(v.encode())>4096 for v in descriptions),'max_utf8_bytes':max(map(lambda v:len(v.encode()),descriptions),default=0)}
        results.append(result)
(P/'summary.json').write_text(json.dumps(results,indent=2)+'\n')
print(json.dumps([{k:v for k,v in r.items() if k not in ('request','fields')} for r in results],indent=2))
# Offline checks also guard accidental query replay and projection mismatch.
for medium in MEDIA:
    short=json.loads((P/(medium+'-short.json')).read_text())['items']
    prose=json.loads((P/(medium+'-prose.json')).read_text())['items']
    assert len(short)==len(prose)==100
    assert [x['identifier'] for x in short]==[x['identifier'] for x in prose]
    assert all(x['mediatype']==medium for x in prose)
    assert len({x['identifier'] for x in prose})==100
corpus=[]
for medium in MEDIA:
    for item in json.loads((P/(medium+'-prose.json')).read_text())['items']:
        row=dict(item)
        value=row.get('description','')
        if isinstance(value,list): value=' '.join(map(str,value))
        encoded=str(value).encode()
        row['description']=encoded[:4096].decode('utf-8',errors='ignore')
        row['description_clipped']=len(encoded)>4096
        corpus.append(row)
(P/'capacity-corpus.jsonl').write_text(''.join(json.dumps(x,ensure_ascii=False)+'\n' for x in corpus))
print('PASS: 400 unique paired rows, media membership, 4096-byte description corpus')

"""Read-only reconciliation of retained local evidence; no servers or network."""
import json
import re
from collections import Counter
from pathlib import Path

root = Path(__file__).resolve().parents[3]
release = root / 'docs/spikes/library-release'
load = root / 'docs/spikes/library-http-load'
server = (release / 'server-tests.log').read_text()
results = re.findall(r'test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored;', server)
assert tuple(sum(int(row[i]) for row in results) for i in range(3)) == (66, 0, 1)
assert 'Tests  38 passed (38)' in (release / 'frontend-tests.log').read_text()
assert '1 passed; 0 failed' in (release / 'ui-tests.log').read_text()
assert 'finished in 11.03s' in (release / 'ui-tests.log').read_text()
raw = json.loads((load / 'requests.json').read_text())
assert len(raw) == 285199
assert Counter(row[0] for row in raw) == {'title': 182623, 'library': 102576}
assert Counter(row[3] for row in raw) == {'busy': 282537, None: 2662}
assert all(row[2] == 200 for row in raw)
paced = json.loads((load / 'paced-v1.json').read_text())
summary = json.loads((load / 'paced-summary.json').read_text())
assert len(paced['rows']) == 1044
assert all(row[3:] == [200, None, True, True] for row in paced['rows'])
counts = Counter(f'{row[0]}/{row[1]}' for row in paced['rows'])
assert counts == {'title/owl dusk': 262, 'title/topic7': 260,
                  'library/owl dusk': 262, 'library/topic7': 260}
for key, n in counts.items():
    assert summary[key]['successful']['n'] == n
assert paced['elapsed_s'] == summary['elapsed_s'] == 65.110637598
assert paced['refresh_ms'] == summary['refresh_ms'] == 4388
assert paced['rollback_ms'] == summary['rollback_ms'] == 482
assert summary['peak_disk_bytes_sampled'] == 17331407
assert summary['peak_VmHWM_KiB_sampled'] == 70384
assert summary['admission'] == [2, 8]
a = {r['identifier'] for r in paced['page0']['records']}
b = {r['identifier'] for r in paced['page1']['records']}
assert len(a) == len(b) == 10 and not a & b
assert paced['old_identity']['truncated'] == 'generation'
assert not paced['old_identity']['records']
assert paced['page0']['library']['page_identity'] == paced['restored']['library']['page_identity']
assert paced['budget']['truncated'] == 'budget'
assert paced['budget']['total'] == 0 and not paced['budget']['records']
for p in [release / 'ui-tests.log', load / 'run.log', load / 'paced-run.log']:
    data = p.read_bytes()
    assert data.endswith(b'\n') and not data.endswith(b'\n\n'), p
print('PASS retained totals: 66 server + 38 frontend + 1 UI; overload 285199/282537 busy; paced 1044 useful, paging/refresh/rollback/budget assertions consistent')

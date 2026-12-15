# Preparation evidence (no implementation)

## Language source and reuse
Pinned iso-codes mirror commit 0fa2d0bfa4a5e7e35c10dc26a892f359f42f22a4. The source JSON is byte-identical to installed iso-codes 4.20.1-1 at /usr/share/iso-codes/json/iso_639-2.json: SHA-256 0e9c25b3860cec74ce9367b0434c538caac4a3128a4c91c5fc7824fdc648d479. It has 487 records, 183 alpha-2 entries and 20 bibliographic aliases. Details/immutable URLs/digests are in evidence/language-provenance.json. Library of Congress confirms bibliographic and terminology codes are synonyms: https://www.loc.gov/standards/iso639-2/php/English_list.php . Its downloadable pipe-format list is https://www.loc.gov/standards/iso639-2/ISO-639-2_utf-8.txt ; browser fetch worked, direct Python fetch returned403. No assumption that all LOC website content is public domain was used.

Pinned upstream REUSE.toml explicitly labels data/*json copyright 2016 Dr. Tobias Quathamer and LGPL-2.1-or-later. Original attribution/license/source bytes are retained in evidence. Act must carry those notices, license and source with the vendored data, label derived data separately from MIT Rust code, and document transformations/provide the original source. Redistribution permission is conditional on those terms; no relicensing of the table as MIT. No product data or Rust code was changed during preparation. Source files are review evidence only until act.

Alias simulation of the pinned source plus scc->sr found no conflicting aliases. Exact counts and measured feed classifications accompany this evidence; no population coverage inferred. Prefix/decorated/delimited values remain unmapped.

## Tantivy 0.27.0 mechanism
Read local registry sources: collector/mod.rs lines173ff exposes Collector::collect_segment returning Result; query/weight.rs line74 exposes Weight::scorer; fastfield/readers.rs lines176/195 provides u64/str columns; tantivy-columnar column/mod.rs line135 provides optional/multivalued values_for_doc; StrColumn::term_ords exposes all language ordinals. A collector can iterate scorer documents, respect alive_bitset, update a shared per-pass count and stop with a reserved sentinel error after N. Optional numeric reads must use values_for_doc, not a zero default. Multi-segment/thread early-stop behavior remains an act test obligation, not an empirical result.

## Cost boundary
Decision11 authorizes a provisional runtime limit of1,000,000 matched documents per tier. H2 is not a prerequisite claim: source inspection cannot establish latency or host fit. Local broad-query measurements and threshold boundary tests are owed during act; .11 owns representative host/load, cold cache, upgrade/rollback outage and sustained behavior. The threshold does not bound postings traversal or impose an OS CPU/time quota.

# Lookup chunks are checked once per snapshot

`Index` used to copy and re-hash a 256 KiB chunk on every cache miss, and to drop the whole cache when it filled. A miss of a chunk this index has already checked now returns the pack mmap (`PackSource::stable_chunk` → `Pack::raw`) and does not hash again. The cache drops the oldest entry instead of clearing. The id of a checked stable chunk is kept for the life of the index, which is one snapshot. A failed check is not remembered.

A pack rewritten in place after its first successful check is not detected by lookups until the next manifest adoption. Packs are immutable once renamed into place, and HTTP whole-chunk serving already works this way. A lookup answer is not re-checked by the client.

The 8-core sweep in `sweep/sweep.md` was not re-run. Local stand-in, one process, release build: 8000 records, one segment, 49 chunks of 256 KiB, lookup cache of 4, 4000 uniform `Index::get` calls. `source_reads` still counts cache misses.

| | pass 1 | pass 2 |
| --- | --- | --- |
| before | 3456/s, 3801 reads, 1.157 s | 3453/s, 3800 reads, 1.158 s |
| after | 15938/s, 3685 reads, 0.251 s | 16540/s, 3685 reads, 0.242 s |

Pass 2 does not fall further because all 49 chunks are checked during pass 1. On the old path pass 2 stayed as slow as pass 1, because every miss hashed again.

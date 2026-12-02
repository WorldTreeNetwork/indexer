1. Pin byte-preserving HTTP decoding for 20-byte hashes and peer IDs, required numbers, duplicate fields, and bounded POST bodies.
2. Pin announce events, peer identity, address trust, self-exclusion, family selection, and scrape counter semantics across both transports.
3. Pin UDP packet lengths, network byte order, transaction echoes, IPv6 strides, and malformed-packet responses.
4. Refuse UDP amplification without source-bound, expiring connection validation and bounded replies.
5. Pin positive and negative membership caching, snapshot-generation invalidation, and explicit-registration lifetime.
6. Refuse a cheap-lookup claim: get_by_infohash materializes and sorts all visible matches after prefix scans and shadow checks.
7. Pin blocking-pool admission, retained permits, lookup budgets, and handling of concurrent misses without holding peer locks across I/O.
8. Pin hard total swarm/peer/cache/in-flight limits, expiry, eviction, and counter behavior when capacity is exhausted.
9. Pin listener startup failure, shutdown, test-address discovery, and explicit Torznab tracker precedence without guessing public URLs.
10. Tradeoff: bounded cached membership can keep announces cheap, but reload correctness and cold-miss cost need an explicit policy.

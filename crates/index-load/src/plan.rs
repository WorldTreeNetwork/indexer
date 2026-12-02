//! Pass thresholds and load shape. Numbers and sentences here match
//! `docs/load/thresholds.md`. Do not edit them after the counting run.

/// Base records in the default index.
pub const DEFAULT_RECORDS: u64 = 2_000_000;
/// Entries per base segment, so the default index has several segments.
pub const DEFAULT_SEGMENT_ENTRIES: u64 = 500_000;
/// Updating delta installed before the server starts.
pub const DEFAULT_DELTA: u64 = 100_000;
/// Successor delta packed before the mixed window and installed at its midpoint.
pub const DEFAULT_SUCCESSOR: u64 = 50_000;
/// Seconds each scenario is scheduled for.
pub const DEFAULT_WINDOW_SECS: u64 = 12;
/// Fixed seed. Decimal 1592728097.
pub const DEFAULT_SEED: u64 = 0x5EED_7A21;
/// Identifier stride of both deltas.
pub const STRIDE: u64 = 20;
/// Announce/scrape hashes warmed before those scenarios.
pub const HOT_ANNOUNCE: u64 = 32;
/// Skewed lookups draw this many leading records 90% of the time.
pub const SKEW_HOT: u64 = 1024;
/// Open-loop tasks. Enough that a healthy server is not worker-starved.
pub const WORKERS: usize = 64;
/// Tokio worker threads on the generator, matching its 4 pinned CPUs.
pub const GENERATOR_THREADS: usize = 4;
pub const REQUEST_TIMEOUT_SECS: u64 = 5;
pub const SERVER_CPUS: &[usize] = &[0, 1, 2, 3, 4, 5, 6, 7];
pub const GENERATOR_CPUS: &[usize] = &[8, 9, 10, 11];
/// Manifest `created_unix` of the genesis manifest. Later manifests add 1, 2, 3.
pub const CREATED_UNIX: u64 = 1_700_000_000;
/// Fixed test key byte. Not an operator key.
pub const TEST_KEY_BYTE: u8 = 0xA5;
pub const FULL_INDEX_RECORDS: u64 = 129_357_278;
/// FACT 8 stored-bytes figure, for the report to sit beside the measurement.
pub const SPIKE_BYTES_PER_RECORD: f64 = 139.0;

pub const ABUSE_IDLE: usize = 200;
pub const ABUSE_SLOW: usize = 40;
pub const ABUSE_FLOOD: usize = 2_000;
pub const ABUSE_UDP: usize = 500;
pub const ABUSE_HOLD_SECS: u64 = 8;
pub const ABUSE_HEADER_BYTES: usize = 256 * 1024;
/// Idle, slow, and unknown-announce flood.
pub const ABUSE_RSS_CONN_KIB: u64 = 128 * 1024;
/// Oversized header and bad UDP connection ids.
pub const ABUSE_RSS_SMALL_KIB: u64 = 64 * 1024;

/// Reload p99 bar, microseconds.
pub const RELOAD_P99_US: u64 = 500_000;
/// The reload window lasts at least this long after SIGHUP.
pub const RELOAD_FLOOR_US: u64 = 1_000_000;

pub const RELOAD_WHY: &str = "Adoption rebuilds the index and probes every segment; requests scheduled from SIGHUP until the new sequence is visible, or one second if that is later, stay under 500 ms with no errors.";

/// Round-robin mix over each 100 requests. Sums to 100.
pub const MIX: &[(&str, u8)] = &[
    ("item-hit-uniform", 40),
    ("item-hit-skewed", 15),
    ("infohash-hit-uniform", 10),
    ("chunk-range", 10),
    ("torznab-rare", 10),
    ("manifest", 5),
    ("http-announce", 5),
    ("udp-announce", 5),
];

pub struct Scenario {
    pub id: &'static str,
    pub offered_rps: u64,
    pub pass_rps: u64,
    pub pass_p99_us: u64,
    pub why: &'static str,
}

pub const SCENARIOS: &[Scenario] = &[
    Scenario {
        id: "item-hit-uniform",
        offered_rps: 50,
        pass_rps: 47,
        pass_p99_us: 100_000,
        why: "A small public mirror should still answer identifier lookups when clients are spread over the whole catalog and the chunk cache cannot help; 50 per second is a busy mirror, and 100 ms is still an interactive page.",
    },
    Scenario {
        id: "item-hit-skewed",
        offered_rps: 100,
        pass_rps: 95,
        pass_p99_us: 20_000,
        why: "Repeat lookups of a handful of popular items are the common case and should hit a warm cache; 100 per second with a 20 ms tail is that crowd.",
    },
    Scenario {
        id: "item-miss",
        offered_rps: 20,
        pass_rps: 19,
        pass_p99_us: 50_000,
        why: "Unknown identifiers are a trickle of 404s from bad links and probes; 20 per second at 50 ms is enough for a small mirror.",
    },
    Scenario {
        id: "infohash-hit-uniform",
        offered_rps: 30,
        pass_rps: 28,
        pass_p99_us: 100_000,
        why: "Magnet clients resolve infohashes scattered across the catalog; 30 per second at 100 ms covers a small mirror.",
    },
    Scenario {
        id: "infohash-hit-skewed",
        offered_rps: 50,
        pass_rps: 47,
        pass_p99_us: 30_000,
        why: "A few active swarms are resolved over and over; 50 per second at 30 ms is that hot set.",
    },
    Scenario {
        id: "infohash-miss",
        offered_rps: 20,
        pass_rps: 19,
        pass_p99_us: 50_000,
        why: "Hashes this index does not carry should 404 quickly; 20 per second at 50 ms matches the identifier-miss budget.",
    },
    Scenario {
        id: "chunk-whole",
        offered_rps: 40,
        pass_rps: 38,
        pass_p99_us: 50_000,
        why: "Forty full 256 KiB chunks per second is about 10 MB/s, a modest piece rate for a small mirror, with a 50 ms tail.",
    },
    Scenario {
        id: "chunk-range",
        offered_rps: 40,
        pass_rps: 38,
        pass_p99_us: 30_000,
        why: "Ranged reads of 4 KiB are the cheap path of those same clients; 40 per second should stay under 30 ms.",
    },
    Scenario {
        id: "manifest",
        offered_rps: 5,
        pass_rps: 4,
        pass_p99_us: 30_000,
        why: "Clients refresh the manifest occasionally; 5 per second at 30 ms is plenty for a small mirror.",
    },
    Scenario {
        id: "torznab-common",
        offered_rps: 5,
        pass_rps: 4,
        pass_p99_us: 250_000,
        why: "A common title word is what a Torznab app sends while someone searches; 5 per second with a quarter-second tail is a small mirror's search box.",
    },
    Scenario {
        id: "torznab-rare",
        offered_rps: 5,
        pass_rps: 4,
        pass_p99_us: 250_000,
        why: "A rare token is one title, and a small mirror still has to answer it; the same 5 per second and quarter-second tail is the budget.",
    },
    Scenario {
        id: "http-announce",
        offered_rps: 10,
        pass_rps: 9,
        pass_p99_us: 50_000,
        why: "After a swarm is known, HTTP announces are tiny; 10 per second at 50 ms covers the peers of a small mirror, on the hot path rather than the 32-per-second membership cap.",
    },
    Scenario {
        id: "http-scrape",
        offered_rps: 10,
        pass_rps: 9,
        pass_p99_us: 50_000,
        why: "Scrapes are read-only table reads; 10 per second at 50 ms is the same small peer population asking for counts.",
    },
    Scenario {
        id: "udp-announce",
        offered_rps: 20,
        pass_rps: 19,
        pass_p99_us: 30_000,
        why: "A UDP announce including a fresh BEP 15 connect is the usual tracker client; 20 per second at 30 ms is a small mirror's UDP load on the hot set.",
    },
    Scenario {
        id: "mixed",
        offered_rps: 40,
        pass_rps: 38,
        pass_p99_us: 150_000,
        why: "A small mirror's real hour is this mix rather than one endpoint; 40 requests per second with a 150 ms tail is the bar for the whole window, reload included.",
    },
];

#[cfg(test)]
pub fn scenario(id: &str) -> &'static Scenario {
    SCENARIOS
        .iter()
        .find(|s| s.id == id)
        .expect("known scenario")
}

pub fn mix_id(slot: u64) -> &'static str {
    let mut bucket = (slot % 100) as u8;
    for (id, n) in MIX {
        if bucket < *n {
            return id;
        }
        bucket -= n;
    }
    MIX[0].0
}

/// Median time from scheduled to send exceeds half of p99, and the server
/// used under half of its 8 pinned cores.
pub fn generator_was_limit(queue_p50_us: u64, p99_us: u64, server_cores: f64) -> bool {
    p99_us > 0 && queue_p50_us > p99_us / 2 && server_cores < 4.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mix_sums_to_100_and_covers_a_cycle() {
        let sum: u8 = MIX.iter().map(|(_, n)| *n).sum();
        assert_eq!(sum, 100);
        let mut counts = std::collections::BTreeMap::new();
        for slot in 0..100 {
            *counts.entry(mix_id(slot)).or_insert(0u8) += 1;
        }
        for (id, n) in MIX {
            assert_eq!(counts.get(id).copied(), Some(*n), "{id}");
        }
    }

    #[test]
    fn bars_are_the_rounded_down_95_percent() {
        for s in SCENARIOS {
            let floor = (s.offered_rps * 95) / 100;
            assert_eq!(s.pass_rps, floor, "{}", s.id);
            assert!(s.pass_p99_us >= 1_000, "{}", s.id);
            assert!(!s.why.is_empty(), "{}", s.id);
        }
    }

    #[test]
    fn thresholds_doc_quotes_every_bar_and_sentence() {
        let doc = include_str!("../../../docs/load/thresholds.md");
        for s in SCENARIOS {
            let row = format!(
                "| {} | {} | {} | {} | {} |",
                s.id,
                s.offered_rps,
                s.pass_rps,
                s.pass_p99_us / 1000,
                s.why
            );
            assert!(doc.contains(&row), "missing row {row}");
        }
        assert!(doc.contains(RELOAD_WHY));
        assert!(doc.contains("abuse-idle connections 200 hold 8 rss-mib 128"));
        assert!(doc.contains("abuse-slow connections 40 hold 8 rss-mib 128"));
        assert!(doc.contains("abuse-oversized header-kib 256 rss-mib 64"));
        assert!(doc.contains("abuse-flood announces 2000 rss-mib 128"));
        assert!(doc.contains("abuse-udp-bad packets 500 rss-mib 64"));
        assert!(doc.contains("records 2000000"));
        assert!(doc.contains("segment-entries 500000"));
        assert!(doc.contains("delta-records 100000"));
        assert!(doc.contains("successor-records 50000"));
        assert!(doc.contains("window-secs 12"));
        assert!(doc.contains("129,357,278"));
        assert!(doc.contains(&format!("{:#x}", DEFAULT_SEED)));
    }
}

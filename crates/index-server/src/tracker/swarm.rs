//! One peer entry is one endpoint: source address plus announced port.
//! The table lock is the only lock, and it is never held across a lookup.

use std::collections::HashMap;
use std::net::IpAddr;

use super::TrackerConfig;

pub type InfoHash = [u8; 20];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Started,
    Completed,
    Stopped,
}

#[derive(Clone, Copy, Debug)]
pub struct AnnounceIn {
    pub infohash: InfoHash,
    pub peer_id: [u8; 20],
    pub ip: IpAddr,
    pub port: u16,
    pub uploaded: u64,
    pub downloaded: u64,
    pub left: u64,
    pub event: Event,
    pub numwant: usize,
    pub family: Family,
}

#[derive(Clone, Copy, Debug)]
pub enum Family {
    Both,
    V4,
    V6,
}

#[derive(Clone, Debug)]
pub struct PeerOut {
    pub ip: IpAddr,
    pub port: u16,
    pub peer_id: [u8; 20],
}

#[derive(Clone, Debug)]
pub struct View {
    pub complete: u32,
    pub incomplete: u32,
    pub downloaded: u32,
    pub interval: u64,
    pub min_interval: u64,
    pub peers: Vec<PeerOut>,
}

#[derive(Clone, Debug)]
pub enum Outcome {
    Peers(View),
    Failure(&'static str),
}

#[derive(Clone, Copy, Debug)]
pub struct ScrapeSlot {
    pub complete: u32,
    pub downloaded: u32,
    pub incomplete: u32,
}

impl ScrapeSlot {
    fn zeros() -> Self {
        ScrapeSlot {
            complete: 0,
            downloaded: 0,
            incomplete: 0,
        }
    }
}

pub enum Begin {
    Done(Outcome),
    Lookup,
}

#[derive(Clone)]
struct Entry {
    peer_id: [u8; 20],
    uploaded: u64,
    downloaded: u64,
    left: u64,
    last_ms: u64,
}

struct Swarm {
    /// `None` means stale against the published snapshot.
    sequence: Option<u64>,
    downloaded: u32,
    entries: HashMap<(IpAddr, u16), Entry>,
}

struct Negative {
    sequence: u64,
    expires_ms: u64,
}

pub struct Table {
    swarms: HashMap<InfoHash, Swarm>,
    peers_total: usize,
    by_ip: HashMap<IpAddr, usize>,
    negative: HashMap<InfoHash, Negative>,
    extra: std::collections::HashSet<InfoHash>,
}

impl Table {
    pub fn new() -> Self {
        Table {
            swarms: HashMap::new(),
            peers_total: 0,
            by_ip: HashMap::new(),
            negative: HashMap::new(),
            extra: std::collections::HashSet::new(),
        }
    }

    pub fn register(
        &mut self,
        hash: InfoHash,
        max_extra: usize,
    ) -> Result<(), super::ExtraCapFull> {
        if self.extra.contains(&hash) {
            self.negative.remove(&hash);
            return Ok(());
        }
        if self.extra.len() >= max_extra {
            return Err(super::ExtraCapFull);
        }
        self.extra.insert(hash);
        self.negative.remove(&hash);
        Ok(())
    }

    pub fn unregister(&mut self, hash: &InfoHash) {
        self.extra.remove(hash);
        if let Some(sw) = self.swarms.get_mut(hash) {
            sw.sequence = None;
        }
    }

    pub fn scrape(&self, hash: &InfoHash, now: u64, life_ms: u64) -> ScrapeSlot {
        let Some(sw) = self.swarms.get(hash) else {
            return ScrapeSlot::zeros();
        };
        let (complete, incomplete) = counts(sw, now, life_ms);
        ScrapeSlot {
            complete,
            downloaded: sw.downloaded,
            incomplete,
        }
    }

    pub fn sweep(&mut self, now: u64, life_ms: u64) {
        let hashes: Vec<InfoHash> = self.swarms.keys().copied().collect();
        for hash in hashes {
            self.expire(&hash, now, life_ms);
        }
        self.negative.retain(|_, n| n.expires_ms > now);
    }

    /// Hot announce, or a signal that a membership lookup is required.
    /// A cold result does not mutate the table.
    pub fn begin(&mut self, a: &AnnounceIn, seq: u64, now: u64, cfg: &TrackerConfig) -> Begin {
        // A refusal belongs to the snapshot that produced it. A different
        // sequence drops it before this announce decides anything.
        if self
            .negative
            .get(&a.infohash)
            .is_some_and(|n| n.sequence != seq)
        {
            self.negative.remove(&a.infohash);
        }
        let life = cfg.life_ms();
        let extra = self.extra.contains(&a.infohash);
        let validated = self.swarms.get(&a.infohash).and_then(|s| s.sequence) == Some(seq);
        if extra || validated {
            self.expire(&a.infohash, now, life);
            return Begin::Done(self.admit(a, seq, now, cfg));
        }
        if self.negative_hit(&a.infohash, seq, now) {
            return Begin::Done(Outcome::Failure("unregistered torrent"));
        }
        Begin::Lookup
    }

    pub fn apply(
        &mut self,
        a: &AnnounceIn,
        looked_up: u64,
        published: u64,
        found: Result<bool, ()>,
        now: u64,
        cfg: &TrackerConfig,
    ) -> Outcome {
        if published != looked_up {
            return Outcome::Failure("retry later");
        }
        match found {
            Err(()) => Outcome::Failure("retry later"),
            Ok(true) => {
                self.negative.remove(&a.infohash);
                self.expire(&a.infohash, now, cfg.life_ms());
                self.admit(a, looked_up, now, cfg)
            }
            Ok(false) => {
                if self.extra.contains(&a.infohash) {
                    return Outcome::Failure("retry later");
                }
                self.drop_swarm(&a.infohash);
                self.remember_negative(&a.infohash, looked_up, now, cfg);
                Outcome::Failure("unregistered torrent")
            }
        }
    }

    fn negative_hit(&self, hash: &InfoHash, seq: u64, now: u64) -> bool {
        self.negative
            .get(hash)
            .is_some_and(|n| n.sequence == seq && n.expires_ms > now)
    }

    fn remember_negative(&mut self, hash: &InfoHash, seq: u64, now: u64, cfg: &TrackerConfig) {
        if cfg.negative_cache == 0 {
            return;
        }
        if self.negative.len() >= cfg.negative_cache && !self.negative.contains_key(hash) {
            if let Some(old) = self
                .negative
                .iter()
                .min_by_key(|(_, n)| n.expires_ms)
                .map(|(h, _)| *h)
            {
                self.negative.remove(&old);
            }
        }
        self.negative.insert(
            *hash,
            Negative {
                sequence: seq,
                expires_ms: now.saturating_add(cfg.negative_ttl.as_millis() as u64),
            },
        );
    }

    fn admit(&mut self, a: &AnnounceIn, seq: u64, now: u64, cfg: &TrackerConfig) -> Outcome {
        let key = (a.ip, a.port);
        if a.event == Event::Stopped {
            if let Some(sw) = self.swarms.get_mut(&a.infohash) {
                if sw.entries.contains_key(&key) {
                    self.remove_entry(&a.infohash, key, false);
                }
                if let Some(sw) = self.swarms.get_mut(&a.infohash) {
                    sw.sequence = Some(seq);
                }
            }
            return Outcome::Peers(self.view(a, now, cfg));
        }

        if self
            .swarms
            .get(&a.infohash)
            .is_some_and(|s| s.entries.contains_key(&key))
        {
            let sw = self.swarms.get_mut(&a.infohash).expect("swarm");
            let e = sw.entries.get_mut(&key).expect("entry");
            e.peer_id = a.peer_id;
            e.uploaded = a.uploaded;
            e.downloaded = a.downloaded;
            e.left = a.left;
            e.last_ms = now;
            if a.event == Event::Completed {
                sw.downloaded = sw.downloaded.saturating_add(1);
            }
            sw.sequence = Some(seq);
            return Outcome::Peers(self.view(a, now, cfg));
        }

        if cfg.max_peers_per_ip == 0
            || cfg.max_peers_per_swarm == 0
            || cfg.max_peers_total == 0
            || (!self.swarms.contains_key(&a.infohash) && cfg.max_swarms == 0)
        {
            return Outcome::Failure("retry later");
        }
        if self.by_ip.get(&a.ip).copied().unwrap_or(0) >= cfg.max_peers_per_ip {
            return Outcome::Failure("retry later");
        }

        if !self.swarms.contains_key(&a.infohash) && self.swarms.len() >= cfg.max_swarms {
            self.evict_swarm(None);
        }
        self.swarms.entry(a.infohash).or_insert_with(|| Swarm {
            sequence: Some(seq),
            downloaded: 0,
            entries: HashMap::new(),
        });
        if self.swarms[&a.infohash].entries.len() >= cfg.max_peers_per_swarm {
            self.evict_in_swarm(&a.infohash);
        }
        if self.peers_total >= cfg.max_peers_total {
            self.evict_global();
        }
        // Caps can be zero after eviction only if the table was empty and the
        // cap is zero, which already returned. Eviction frees one slot.
        let sw = self.swarms.get_mut(&a.infohash).expect("swarm created");
        sw.sequence = Some(seq);
        sw.entries.insert(
            key,
            Entry {
                peer_id: a.peer_id,
                uploaded: a.uploaded,
                downloaded: a.downloaded,
                left: a.left,
                last_ms: now,
            },
        );
        self.peers_total += 1;
        *self.by_ip.entry(a.ip).or_insert(0) += 1;
        if a.event == Event::Completed {
            sw.downloaded = sw.downloaded.saturating_add(1);
        }
        Outcome::Peers(self.view(a, now, cfg))
    }

    fn view(&self, a: &AnnounceIn, now: u64, cfg: &TrackerConfig) -> View {
        let life = cfg.life_ms();
        let (complete, incomplete, downloaded, peers) = match self.swarms.get(&a.infohash) {
            Some(sw) => {
                let (c, i) = counts(sw, now, life);
                let mut peers: Vec<PeerOut> = sw
                    .entries
                    .iter()
                    .filter(|(_, e)| now.saturating_sub(e.last_ms) < life && e.peer_id != a.peer_id)
                    .filter(|((ip, _), _)| match a.family {
                        Family::Both => true,
                        Family::V4 => ip.is_ipv4(),
                        Family::V6 => ip.is_ipv6(),
                    })
                    .map(|((ip, port), e)| PeerOut {
                        ip: *ip,
                        port: *port,
                        peer_id: e.peer_id,
                    })
                    .collect();
                peers.sort_by(|x, y| {
                    x.peer_id
                        .cmp(&y.peer_id)
                        .then(x.ip.cmp(&y.ip))
                        .then(x.port.cmp(&y.port))
                });
                if a.numwant < peers.len() {
                    peers.truncate(a.numwant);
                }
                (c, i, sw.downloaded, peers)
            }
            None => (0, 0, 0, Vec::new()),
        };
        View {
            complete,
            incomplete,
            downloaded,
            interval: cfg.interval_secs,
            min_interval: cfg.min_interval_secs,
            peers,
        }
    }

    fn expire(&mut self, hash: &InfoHash, now: u64, life_ms: u64) {
        let Some(sw) = self.swarms.get(hash) else {
            return;
        };
        let dead: Vec<(IpAddr, u16)> = sw
            .entries
            .iter()
            .filter(|(_, e)| now.saturating_sub(e.last_ms) >= life_ms)
            .map(|(k, _)| *k)
            .collect();
        for k in dead {
            self.remove_entry(hash, k, false);
        }
    }

    fn remove_entry(&mut self, hash: &InfoHash, key: (IpAddr, u16), drop_if_empty: bool) {
        let Some(sw) = self.swarms.get_mut(hash) else {
            return;
        };
        if sw.entries.remove(&key).is_none() {
            return;
        }
        self.peers_total = self.peers_total.saturating_sub(1);
        if let Some(n) = self.by_ip.get_mut(&key.0) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                self.by_ip.remove(&key.0);
            }
        }
        if drop_if_empty && self.swarms.get(hash).is_some_and(|s| s.entries.is_empty()) {
            self.swarms.remove(hash);
        }
    }

    fn drop_swarm(&mut self, hash: &InfoHash) {
        let Some(sw) = self.swarms.remove(hash) else {
            return;
        };
        for (ip, _) in sw.entries.keys() {
            if let Some(n) = self.by_ip.get_mut(ip) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    self.by_ip.remove(ip);
                }
            }
        }
        self.peers_total = self.peers_total.saturating_sub(sw.entries.len());
    }

    fn evict_in_swarm(&mut self, hash: &InfoHash) {
        let Some(key) = self.swarms.get(hash).and_then(|sw| {
            sw.entries
                .iter()
                .min_by(|(ka, ea), (kb, eb)| {
                    ea.last_ms
                        .cmp(&eb.last_ms)
                        .then(ea.peer_id.cmp(&eb.peer_id))
                        .then(ka.cmp(kb))
                })
                .map(|(k, _)| *k)
        }) else {
            return;
        };
        self.remove_entry(hash, key, false);
    }

    fn evict_global(&mut self) {
        let oldest = self.swarms.iter().flat_map(|(hash, sw)| {
            sw.entries
                .iter()
                .map(move |(k, e)| (*hash, *k, e.last_ms, e.peer_id))
        });
        let Some((hash, key, _, _)) = oldest.min_by(|a, b| {
            a.2.cmp(&b.2)
                .then(a.0.cmp(&b.0))
                .then(a.3.cmp(&b.3))
                .then(a.1.cmp(&b.1))
        }) else {
            return;
        };
        self.remove_entry(&hash, key, true);
    }

    fn evict_swarm(&mut self, keep: Option<InfoHash>) {
        let Some(hash) = self
            .swarms
            .iter()
            .filter(|(h, _)| Some(**h) != keep)
            .min_by(|(ha, a), (hb, b)| activity(a).cmp(&activity(b)).then(ha.cmp(hb)))
            .map(|(h, _)| *h)
        else {
            return;
        };
        self.drop_swarm(&hash);
    }
}

fn activity(sw: &Swarm) -> u64 {
    sw.entries.values().map(|e| e.last_ms).max().unwrap_or(0)
}

fn counts(sw: &Swarm, now: u64, life_ms: u64) -> (u32, u32) {
    let mut complete = 0u32;
    let mut incomplete = 0u32;
    for e in sw.entries.values() {
        if now.saturating_sub(e.last_ms) >= life_ms {
            continue;
        }
        if e.left == 0 {
            complete = complete.saturating_add(1);
        } else {
            incomplete = incomplete.saturating_add(1);
        }
    }
    (complete, incomplete)
}

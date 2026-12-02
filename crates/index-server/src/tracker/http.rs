//! HTTP announce and scrape (BEP 3 / 23 / 7). The query string is the whole
//! input; a POST body is ignored. Peer addresses are not logged.

use std::net::{IpAddr, SocketAddr};

use axum::extract::{ConnectInfo, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;

use super::bencode::Value;
use super::swarm::{AnnounceIn, Event, Family, Outcome, PeerOut, View};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/announce", get(announce).post(announce))
        .route("/scrape", get(scrape).post(scrape))
}

async fn announce(
    State(st): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: axum::extract::Request,
) -> Response {
    let q = req.uri().query().unwrap_or("");
    if q.len() > 4096 {
        return failure("invalid request");
    }
    let parsed = match parse_query(q) {
        Ok(v) => v,
        Err(()) => return failure("invalid request"),
    };
    let input = match announce_from(
        &parsed,
        peer,
        req.headers(),
        st.tracker().cfg.trust_forwarded_for,
    ) {
        Ok(v) => v,
        Err(()) => return failure("invalid request"),
    };
    let source = super::membership::socket_ip(peer);
    match st.tracker().announce(&st, input, source).await {
        Outcome::Peers(v) => ok(announce_body(&v, compact_mode(&parsed))),
        Outcome::Failure(reason) => failure(reason),
    }
}

async fn scrape(
    State(st): State<AppState>,
    ConnectInfo(_peer): ConnectInfo<SocketAddr>,
    req: axum::extract::Request,
) -> Response {
    let q = req.uri().query().unwrap_or("");
    if q.len() > 4096 {
        return failure("invalid request");
    }
    let parsed = match parse_query(q) {
        Ok(v) => v,
        Err(()) => return failure("invalid request"),
    };
    let hashes = match scrape_hashes(&parsed) {
        Ok(v) => v,
        Err(()) => return failure("invalid request"),
    };
    let slots = st.tracker().scrape(&hashes);
    let mut files = Vec::new();
    for (hash, slot) in hashes.into_iter().zip(slots) {
        files.push((
            hash.to_vec(),
            Value::dict(vec![
                ("complete", Value::Int(i64::from(slot.complete))),
                ("downloaded", Value::Int(i64::from(slot.downloaded))),
                ("incomplete", Value::Int(i64::from(slot.incomplete))),
            ]),
        ));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut map = std::collections::BTreeMap::new();
    for (k, v) in files {
        map.insert(k, v);
    }
    ok(Value::dict(vec![("files", Value::Dict(map))]).encode())
}

fn compact_mode(q: &Query) -> bool {
    match q.get(b"compact") {
        None => true,
        Some(v) => v.as_slice() != b"0",
    }
}

fn announce_body(v: &View, compact: bool) -> Vec<u8> {
    let mut pairs = vec![
        ("complete", Value::Int(i64::from(v.complete))),
        ("incomplete", Value::Int(i64::from(v.incomplete))),
        ("interval", Value::Int(v.interval as i64)),
        ("min interval", Value::Int(v.min_interval as i64)),
    ];
    if compact {
        pairs.push(("peers", Value::Bytes(compact_peers(&v.peers, true))));
        pairs.push(("peers6", Value::Bytes(compact_peers(&v.peers, false))));
    } else {
        let list = v
            .peers
            .iter()
            .map(|p| {
                Value::dict(vec![
                    ("ip", Value::str(&p.ip.to_string())),
                    ("peer id", Value::Bytes(p.peer_id.to_vec())),
                    ("port", Value::Int(i64::from(p.port))),
                ])
            })
            .collect();
        pairs.push(("peers", Value::List(list)));
    }
    Value::dict(pairs).encode()
}

fn compact_peers(peers: &[PeerOut], v4: bool) -> Vec<u8> {
    let mut o = Vec::new();
    for p in peers {
        match (v4, p.ip) {
            (true, IpAddr::V4(ip)) => {
                o.extend(ip.octets());
                o.extend(p.port.to_be_bytes());
            }
            (false, IpAddr::V6(ip)) => {
                o.extend(ip.octets());
                o.extend(p.port.to_be_bytes());
            }
            _ => {}
        }
    }
    o
}

struct Field {
    key: Vec<u8>,
    value: Vec<u8>,
}

struct Query {
    fields: Vec<Field>,
}

impl Query {
    fn get(&self, key: &[u8]) -> Option<&Vec<u8>> {
        self.fields.iter().find(|f| f.key == key).map(|f| &f.value)
    }

    fn count(&self, key: &[u8]) -> usize {
        self.fields.iter().filter(|f| f.key == key).count()
    }

    fn values(&self, key: &[u8]) -> Vec<&Vec<u8>> {
        self.fields
            .iter()
            .filter(|f| f.key == key)
            .map(|f| &f.value)
            .collect()
    }
}

fn parse_query(q: &str) -> Result<Query, ()> {
    let mut fields = Vec::new();
    if q.is_empty() {
        return Ok(Query { fields });
    }
    for part in q.split('&') {
        if part.is_empty() {
            continue;
        }
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        fields.push(Field {
            key: pct(k)?,
            value: pct(v)?,
        });
    }
    Ok(Query { fields })
}

fn pct(s: &str) -> Result<Vec<u8>, ()> {
    let b = s.as_bytes();
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => {
                o.push(b' ');
                i += 1;
            }
            b'%' => {
                if i + 2 >= b.len() {
                    return Err(());
                }
                let h = from_hex(b[i + 1]).ok_or(())?;
                let l = from_hex(b[i + 2]).ok_or(())?;
                o.push((h << 4) | l);
                i += 3;
            }
            c => {
                o.push(c);
                i += 1;
            }
        }
    }
    Ok(o)
}

fn from_hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn announce_from(
    q: &Query,
    peer: SocketAddr,
    headers: &HeaderMap,
    trust_forwarded: bool,
) -> Result<AnnounceIn, ()> {
    for key in [
        "peer_id",
        "port",
        "uploaded",
        "downloaded",
        "left",
        "event",
        "compact",
        "numwant",
        "ip",
        "info_hash",
    ] {
        if q.count(key.as_bytes()) > 1 {
            return Err(());
        }
    }
    let infohash = twenty(q.get(b"info_hash").ok_or(())?)?;
    let peer_id = twenty(q.get(b"peer_id").ok_or(())?)?;
    let port = parse_port(q.get(b"port").ok_or(())?)?;
    let uploaded = parse_u64(q.get(b"uploaded").ok_or(())?)?;
    let downloaded = parse_u64(q.get(b"downloaded").ok_or(())?)?;
    let left = parse_u64(q.get(b"left").ok_or(())?)?;
    let event = match q.get(b"event") {
        None => Event::None,
        Some(v) => match v.as_slice() {
            b"started" => Event::Started,
            b"completed" => Event::Completed,
            b"stopped" => Event::Stopped,
            _ => return Err(()),
        },
    };
    if let Some(c) = q.get(b"compact") {
        if c.as_slice() != b"0" && c.as_slice() != b"1" {
            return Err(());
        }
    }
    let numwant = match q.get(b"numwant") {
        None => 50,
        Some(v) => parse_numwant(v)?,
    };
    let ip = source_ip(peer, headers, trust_forwarded);
    Ok(AnnounceIn {
        infohash,
        peer_id,
        ip,
        port,
        uploaded,
        downloaded,
        left,
        event,
        numwant,
        family: Family::Both,
    })
}

fn scrape_hashes(q: &Query) -> Result<Vec<[u8; 20]>, ()> {
    let raw = q.values(b"info_hash");
    if raw.is_empty() {
        return Err(());
    }
    let mut out = Vec::new();
    for v in raw {
        let h = twenty(v)?;
        if !out.contains(&h) {
            out.push(h);
        }
    }
    if out.is_empty() || out.len() > 74 {
        Err(())
    } else {
        Ok(out)
    }
}

fn twenty(v: &[u8]) -> Result<[u8; 20], ()> {
    v.try_into().map_err(|_| ())
}

fn parse_u64(v: &[u8]) -> Result<u64, ()> {
    if v.is_empty() || v.iter().any(|c| !c.is_ascii_digit()) {
        return Err(());
    }
    std::str::from_utf8(v)
        .map_err(|_| ())?
        .parse()
        .map_err(|_| ())
}

fn parse_port(v: &[u8]) -> Result<u16, ()> {
    let n = parse_u64(v)?;
    if (1..=65535).contains(&n) {
        Ok(n as u16)
    } else {
        Err(())
    }
}

fn parse_numwant(v: &[u8]) -> Result<usize, ()> {
    let s = std::str::from_utf8(v).map_err(|_| ())?;
    if s.is_empty() {
        return Err(());
    }
    let n: i64 = s.parse().map_err(|_| ())?;
    if n < 0 {
        Ok(50)
    } else {
        Ok((n as usize).min(50))
    }
}

fn source_ip(peer: SocketAddr, headers: &HeaderMap, trust: bool) -> IpAddr {
    let socket = match peer.ip() {
        IpAddr::V6(v) => v.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v)),
        v4 => v4,
    };
    if !trust {
        return socket;
    }
    let Some(raw) = headers.get("x-forwarded-for") else {
        return socket;
    };
    let Ok(text) = raw.to_str() else {
        return socket;
    };
    for part in text.split(',') {
        let p = part.trim().trim_matches(|c| c == '[' || c == ']');
        if let Ok(ip) = p.parse::<IpAddr>() {
            return match ip {
                IpAddr::V6(v) => v.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v)),
                v4 => v4,
            };
        }
    }
    socket
}

fn ok(body: Vec<u8>) -> Response {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/octet-stream")],
        body,
    )
        .into_response()
}

fn failure(reason: &str) -> Response {
    ok(Value::dict(vec![("failure reason", Value::str(reason))]).encode())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn plus_is_space_and_bad_percent_is_rejected() {
        assert_eq!(pct("a+b").unwrap(), b"a b");
        assert_eq!(pct("%41+").unwrap(), b"A ");
        assert!(pct("%").is_err());
        assert!(pct("%a").is_err());
        assert!(pct("%zz").is_err());
        assert!(pct("%0g").is_err());
    }

    #[test]
    fn forwarded_for_uses_the_first_parseable_address() {
        let sock = SocketAddr::from((Ipv4Addr::LOCALHOST, 9));
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            axum::http::HeaderValue::from_static("203.0.113.9, 198.51.100.1"),
        );
        assert_eq!(
            source_ip(sock, &headers, false),
            IpAddr::from(Ipv4Addr::LOCALHOST)
        );
        assert_eq!(
            source_ip(sock, &headers, true),
            IpAddr::from([203, 0, 113, 9])
        );
        headers.insert(
            "x-forwarded-for",
            axum::http::HeaderValue::from_static("nope, [2001:db8::1]"),
        );
        assert_eq!(
            source_ip(sock, &headers, true),
            "2001:db8::1".parse::<IpAddr>().unwrap()
        );
        let mapped = SocketAddr::new(
            IpAddr::V6(Ipv4Addr::new(198, 51, 100, 4).to_ipv6_mapped()),
            9,
        );
        assert_eq!(
            source_ip(mapped, &HeaderMap::new(), false),
            IpAddr::from([198, 51, 100, 4])
        );
    }
}

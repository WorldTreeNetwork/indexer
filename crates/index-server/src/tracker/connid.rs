//! Stateless BEP 15 connection ids. HMAC-SHA1, first 8 bytes, bound to the
//! UDP source after IPv4-mapped addresses are stored as IPv4.

use std::net::{IpAddr, SocketAddr};

use sha1::{Digest, Sha1};

pub fn accept(secret: &[u8; 32], src: SocketAddr, presented: &[u8; 8], now_secs: u64) -> bool {
    let bucket = now_secs / 60;
    (0..3).any(|ago| {
        let b = bucket.saturating_sub(ago);
        issued(secret, src, b) == *presented
    })
}

/// Connection id for the current two-minute bucket, bound to `src`.
pub fn mint(secret: &[u8; 32], src: SocketAddr, now_secs: u64) -> [u8; 8] {
    issued(secret, src, now_secs / 60)
}

fn issued(secret: &[u8; 32], src: SocketAddr, bucket: u64) -> [u8; 8] {
    let (ip, port) = normalize(src);
    let mut msg = Vec::with_capacity(24);
    match ip {
        IpAddr::V4(v) => msg.extend(v.octets()),
        IpAddr::V6(v) => msg.extend(v.octets()),
    }
    msg.extend(port.to_be_bytes());
    msg.extend((bucket as u32).to_be_bytes());
    msg.push(match ip {
        IpAddr::V4(_) => 4,
        IpAddr::V6(_) => 6,
    });
    let mac = hmac_sha1(secret, &msg);
    let mut id = [0u8; 8];
    id.copy_from_slice(&mac[..8]);
    id
}

pub fn normalize(src: SocketAddr) -> (IpAddr, u16) {
    let ip = match src.ip() {
        IpAddr::V6(v) => v.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v)),
        v4 => v4,
    };
    (ip, src.port())
}

fn hmac_sha1(key: &[u8], msg: &[u8]) -> [u8; 20] {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        let d = Sha1::digest(key);
        k[..d.len()].copy_from_slice(&d);
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; BLOCK];
    let mut opad = [0x5cu8; BLOCK];
    for i in 0..BLOCK {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let mut inner = Sha1::new();
    inner.update(ipad);
    inner.update(msg);
    let inner = inner.finalize();
    let mut outer = Sha1::new();
    outer.update(opad);
    outer.update(inner);
    let out = outer.finalize();
    let mut mac = [0u8; 20];
    mac.copy_from_slice(&out);
    mac
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

    #[test]
    fn mapped_address_and_source_binding() {
        let secret = [7u8; 32];
        let mapped = SocketAddr::new(
            IpAddr::V6(Ipv4Addr::new(203, 0, 113, 9).to_ipv6_mapped()),
            40000,
        );
        let (ip, port) = normalize(mapped);
        assert_eq!(ip, IpAddr::V4(Ipv4Addr::new(203, 0, 113, 9)));
        assert_eq!(port, 40000);
        let now = 1_700_000_000u64;
        let id = mint(&secret, mapped, now);
        assert!(accept(&secret, mapped, &id, now));
        assert!(accept(&secret, mapped, &id, now + 120));
        assert!(!accept(&secret, mapped, &id, now + 240));
        let other_port = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 9)), 40001);
        assert!(!accept(&secret, other_port, &id, now));
        let v6 = SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 1);
        assert!(normalize(v6).0.is_ipv6());
    }
}

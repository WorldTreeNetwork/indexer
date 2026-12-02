//! Connection ids and the QUIC private-address check.
//!
//! Ids on the wire are lowercase hex. Uppercase is rejected by the hub.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// Server-assigned signalling connection id (16 bytes).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConnId(pub [u8; 16]);

impl ConnId {
    pub fn hex(self) -> String {
        encode(&self.0)
    }

    pub fn parse(s: &str) -> Option<Self> {
        decode(s).map(ConnId)
    }

    /// Big-endian unsigned value. The swarm window starts at `this % n`.
    pub fn as_u128(self) -> u128 {
        u128::from_be_bytes(self.0)
    }
}

impl fmt::Display for ConnId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.hex())
    }
}

impl fmt::Debug for ConnId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.hex())
    }
}

pub fn encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0xf) as usize] as char);
    }
    s
}

/// Lowercase hex of exactly `N` bytes. Uppercase and any other length are `None`.
pub fn decode<const N: usize>(s: &str) -> Option<[u8; N]> {
    if s.len() != N * 2 {
        return None;
    }
    let b = s.as_bytes();
    let mut out = [0u8; N];
    for i in 0..N {
        out[i] = (nibble(b[i * 2])? << 4) | nibble(b[i * 2 + 1])?;
    }
    Some(out)
}

fn nibble(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

/// Host addresses the server rewrites to the observed TCP source address.
///
/// Loopback, RFC 1918, link-local, unspecified, CGNAT `100.64.0.0/10`, and
/// IPv6 ULA `fc00::/7`. A server-reflexive address is not in this set.
pub fn is_private_host(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            v.is_loopback()
                || v.is_private()
                || v.is_link_local()
                || v.is_unspecified()
                || is_cgnat(v)
        }
        IpAddr::V6(v) => v.is_loopback() || v.is_unspecified() || is_ula(v) || is_v6_link_local(v),
    }
}

fn is_cgnat(v: Ipv4Addr) -> bool {
    let o = v.octets();
    o[0] == 100 && (o[1] & 0xc0) == 0x40
}

fn is_ula(v: Ipv6Addr) -> bool {
    (v.octets()[0] & 0xfe) == 0xfc
}

fn is_v6_link_local(v: Ipv6Addr) -> bool {
    v.octets()[0] == 0xfe && (v.octets()[1] & 0xc0) == 0x80
}

/// Replace a private host IP with `source`, keeping the port. A public address
/// is returned unchanged. Neither address is logged.
pub fn rewrite_quic_addr(addr: SocketAddr, source: IpAddr) -> SocketAddr {
    if is_private_host(addr.ip()) {
        SocketAddr::new(source, addr.port())
    } else {
        addr
    }
}

/// Operating-system randomness. The wasm peer draws its own from
/// `crypto.getRandomValues`; this function is the native path, including the
/// id the server assigns.
#[cfg(not(target_arch = "wasm32"))]
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).expect("os randomness");
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uppercase_hex_is_rejected() {
        assert!(ConnId::parse("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA").is_none());
        assert!(ConnId::parse("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").is_some());
    }

    #[test]
    fn cgnat_and_ula_are_private_and_public_is_not() {
        assert!(is_private_host("100.64.0.1".parse().unwrap()));
        assert!(is_private_host("100.127.255.255".parse().unwrap()));
        assert!(!is_private_host("100.63.0.1".parse().unwrap()));
        assert!(!is_private_host("100.128.0.1".parse().unwrap()));
        assert!(is_private_host("fd00::1".parse().unwrap()));
        assert!(is_private_host("fc00::1".parse().unwrap()));
        assert!(!is_private_host("2001:db8::1".parse().unwrap()));
        assert!(is_private_host("fe80::1".parse().unwrap()));
        assert!(is_private_host("169.254.1.1".parse().unwrap()));
        assert!(!is_private_host("8.8.8.8".parse().unwrap()));
    }
}

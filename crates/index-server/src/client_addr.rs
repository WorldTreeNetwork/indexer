//! Client address behind a trusted reverse proxy.
//!
//! The header is read only when the TCP peer is inside a trusted CIDR.
//! This module does not know about HTTP types. Callers join
//! `X-Forwarded-For` and pass the text.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::str::FromStr;
use std::sync::{Arc, OnceLock};

/// One `<ip>/<prefix>` allowlist entry. Host bits are cleared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cidr {
    network: IpAddr,
    prefix: u8,
}

/// Why `--trusted-proxy` refused to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CidrParseError {
    message: String,
}

impl std::fmt::Display for CidrParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CidrParseError {}

impl FromStr for Cidr {
    type Err = CidrParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim();
        let Some((addr, prefix_text)) = s.split_once('/') else {
            return Err(err("trusted proxy must be <ip>/<prefix>"));
        };
        if addr.is_empty() || prefix_text.is_empty() {
            return Err(err("trusted proxy must be <ip>/<prefix>"));
        }
        let ip: IpAddr = addr
            .parse()
            .map_err(|_| err("trusted proxy address is not an IP"))?;
        let ip = fold(ip);
        if !prefix_text.bytes().all(|b| b.is_ascii_digit()) {
            return Err(err("trusted proxy prefix is not a number"));
        }
        let prefix: u32 = prefix_text
            .parse()
            .map_err(|_| err("trusted proxy prefix is not a number"))?;
        let max: u32 = if ip.is_ipv4() { 32 } else { 128 };
        if prefix > max {
            return Err(err(format!("trusted proxy prefix is past {max}")));
        }
        let prefix = prefix as u8;
        Ok(Cidr {
            network: mask_host(ip, prefix),
            prefix,
        })
    }
}

impl Cidr {
    pub fn contains(&self, ip: IpAddr) -> bool {
        let ip = fold(ip);
        match (self.network, ip) {
            (IpAddr::V4(network), IpAddr::V4(addr)) => {
                u32::from(network) == (u32::from(addr) & v4_mask(self.prefix))
            }
            (IpAddr::V6(network), IpAddr::V6(addr)) => {
                u128::from(network) == (u128::from(addr) & v6_mask(self.prefix))
            }
            _ => false,
        }
    }
}

/// Repeatable `--trusted-proxy`. Empty means the header is ignored.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrustedProxies {
    cidrs: Vec<Cidr>,
}

impl TrustedProxies {
    pub fn from_cidrs(cidrs: Vec<Cidr>) -> Self {
        Self { cidrs }
    }

    pub fn is_empty(&self) -> bool {
        self.cidrs.is_empty()
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        let ip = fold(ip);
        self.cidrs.iter().any(|cidr| cidr.contains(ip))
    }
}

impl FromStr for TrustedProxies {
    type Err = CidrParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim();
        if s.is_empty() {
            return Ok(TrustedProxies::default());
        }
        let mut cidrs = Vec::new();
        for part in s.split(',') {
            cidrs.push(part.trim().parse()?);
        }
        Ok(TrustedProxies::from_cidrs(cidrs))
    }
}

/// Join `X-Forwarded-For` field values in order. An empty iterator means
/// the header is absent. A `None` item is a field that is not text, which
/// the walk treats as a token that does not parse.
pub fn join_forwarded<'a, I>(fields: I) -> Option<String>
where
    I: IntoIterator<Item = Option<&'a str>>,
{
    let mut saw = false;
    let mut out = String::new();
    for field in fields {
        saw = true;
        if !out.is_empty() {
            out.push(',');
        }
        match field {
            Some(text) => out.push_str(text),
            None => out.push('?'),
        }
    }
    saw.then_some(out)
}

/// The address to store. `forwarded` is the joined header, or `None` when
/// the header is absent.
pub fn client_ip(peer: SocketAddr, forwarded: Option<&str>, trusted: &TrustedProxies) -> IpAddr {
    let socket = fold(peer.ip());
    if trusted.is_empty() || !trusted.contains(socket) {
        return socket;
    }
    let Some(header) = forwarded else {
        return socket;
    };
    for part in header.split(',').rev() {
        let Some(ip) = parse_token(part.trim()) else {
            return socket;
        };
        if trusted.contains(ip) {
            continue;
        }
        return ip;
    }
    socket
}

/// How far one `X-Forwarded-For` walk applies.
///
/// `request` walks each request. `connection` walks the first parsed
/// request and reuses that address. An accepted PROXY header ignores both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum ForwardedForScope {
    /// Walk `X-Forwarded-For` on the request being served.
    #[default]
    Request,
    /// Latch the first parsed request's walk for the rest of the connection.
    Connection,
}

impl std::fmt::Display for ForwardedForScope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Request => "request",
            Self::Connection => "connection",
        })
    }
}

/// TCP peer plus whether a PROXY header on this connection supplied the address.
///
/// Not `Copy`: the latch cell is shared by every clone axum puts on a request.
#[derive(Clone, Debug)]
pub struct ObservedPeer {
    pub socket: SocketAddr,
    /// Set when a trusted peer's PROXY header was accepted, including a
    /// no-address header (`UNKNOWN`, `LOCAL`, `UNSPEC`).
    pub proxy_header: bool,
    /// Filled by the first `connection`-scope walk. PROXY and `request` leave it empty.
    latch: Arc<OnceLock<IpAddr>>,
}

impl PartialEq for ObservedPeer {
    fn eq(&self, other: &Self) -> bool {
        self.socket == other.socket
            && self.proxy_header == other.proxy_header
            && Arc::ptr_eq(&self.latch, &other.latch)
    }
}

impl Eq for ObservedPeer {}

impl ObservedPeer {
    pub fn new(socket: SocketAddr, proxy_header: bool) -> Self {
        Self {
            socket,
            proxy_header,
            latch: Arc::new(OnceLock::new()),
        }
    }
}

/// Address to store. An accepted PROXY header is the whole answer:
/// `X-Forwarded-For` is ignored for every request on that connection.
///
/// `connection` stores the first walk on `peer` and returns it afterwards.
/// `request` does not write the cell.
pub fn observed_client(
    peer: &ObservedPeer,
    forwarded: Option<&str>,
    trusted: &TrustedProxies,
    scope: ForwardedForScope,
) -> IpAddr {
    if peer.proxy_header {
        return fold(peer.socket.ip());
    }
    match scope {
        ForwardedForScope::Request => client_ip(peer.socket, forwarded, trusted),
        ForwardedForScope::Connection => *peer
            .latch
            .get_or_init(|| client_ip(peer.socket, forwarded, trusted)),
    }
}

/// Flags flattened into `cli::ServeArgs`.
#[derive(clap::Args, Debug, Clone, Default)]
pub struct ClientAddrArgs {
    /// CIDR of a reverse proxy allowed to set `X-Forwarded-For` (repeatable).
    #[arg(long = "trusted-proxy", value_name = "CIDR")]
    pub trusted_proxy: Vec<Cidr>,
    /// Read a PROXY protocol header from a trusted peer. Off by default.
    #[arg(long = "proxy-protocol", default_value_t = false)]
    pub proxy_protocol: bool,
    /// `request` walks each header. `connection` latches the first parsed request.
    #[arg(
        long = "forwarded-for-scope",
        value_enum,
        default_value_t = ForwardedForScope::Request
    )]
    pub forwarded_for_scope: ForwardedForScope,
}

fn err(message: impl Into<String>) -> CidrParseError {
    CidrParseError {
        message: message.into(),
    }
}

pub(crate) fn fold(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .map(IpAddr::V4)
            .unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    }
}

fn mask_host(ip: IpAddr, prefix: u8) -> IpAddr {
    match ip {
        IpAddr::V4(addr) => IpAddr::V4(Ipv4Addr::from(u32::from(addr) & v4_mask(prefix))),
        IpAddr::V6(addr) => IpAddr::V6(Ipv6Addr::from(u128::from(addr) & v6_mask(prefix))),
    }
}

fn v4_mask(prefix: u8) -> u32 {
    if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    }
}

fn v6_mask(prefix: u8) -> u128 {
    if prefix == 0 {
        0
    } else {
        u128::MAX << (128 - prefix)
    }
}

/// A token parses as an IP, `[ip]`, `ipv4:port`, or `[ipv6]:port`.
/// The port is not part of the address. Anything else, including an
/// empty token, does not parse.
fn parse_token(token: &str) -> Option<IpAddr> {
    if token.is_empty() {
        return None;
    }
    if let Ok(ip) = token.parse::<IpAddr>() {
        return Some(fold(ip));
    }
    if let Some(inner) = token
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    {
        if inner.contains('[') || inner.contains(']') {
            return None;
        }
        return inner.parse::<IpAddr>().ok().map(fold);
    }
    if let Some((host, port)) = token.rsplit_once(':') {
        if !host.contains(':') && host.parse::<Ipv4Addr>().is_ok() && port_ok(port) {
            return host.parse::<Ipv4Addr>().ok().map(IpAddr::V4);
        }
    }
    let rest = token.strip_prefix('[')?;
    let (host, port) = rest.rsplit_once("]:")?;
    if host.contains('[') || host.contains(']') || !port_ok(port) {
        return None;
    }
    let ip: IpAddr = host.parse().ok()?;
    if !ip.is_ipv6() {
        return None;
    }
    Some(fold(ip))
}

fn port_ok(port: &str) -> bool {
    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    matches!(port.parse::<u32>(), Ok(n) if n <= 65535)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    fn proxies(cidrs: &[&str]) -> TrustedProxies {
        TrustedProxies::from_cidrs(cidrs.iter().map(|s| s.parse().unwrap()).collect())
    }

    fn v4(sock: [u8; 4]) -> SocketAddr {
        SocketAddr::from((Ipv4Addr::from(sock), 9))
    }

    #[test]
    fn cidr_masks_host_bits_and_stays_in_family() {
        let cidr: Cidr = "10.1.2.3/8".parse().unwrap();
        assert_eq!(cidr.network, IpAddr::from([10, 0, 0, 0]));
        assert!(cidr.contains(IpAddr::from([10, 9, 9, 9])));
        assert!(!cidr.contains(IpAddr::from([11, 0, 0, 0])));
        assert!(!cidr.contains("2001:db8::1".parse().unwrap()));
        let v6: Cidr = "2001:db8:1:2::/64".parse().unwrap();
        assert!(v6.contains("2001:db8:1:2::9".parse().unwrap()));
        assert!(!v6.contains("2001:db8:1:3::9".parse().unwrap()));
        assert!(!v6.contains(IpAddr::from([10, 0, 0, 1])));
        assert!("0.0.0.0/0"
            .parse::<Cidr>()
            .unwrap()
            .contains(IpAddr::from([8, 8, 8, 8])));
        assert!("::/0"
            .parse::<Cidr>()
            .unwrap()
            .contains("2001:db8::1".parse().unwrap()));
        assert!("::ffff:192.0.2.1/32"
            .parse::<Cidr>()
            .unwrap()
            .contains(IpAddr::from([192, 0, 2, 1])));
    }

    #[test]
    fn cidr_refuses_a_non_cidr() {
        assert!("10.0.0.1".parse::<Cidr>().is_err());
        assert!("10.0.0.1/33".parse::<Cidr>().is_err());
        assert!("::1/129".parse::<Cidr>().is_err());
        assert!("nope/32".parse::<Cidr>().is_err());
        assert!("/32".parse::<Cidr>().is_err());
        assert!("10.0.0.1/".parse::<Cidr>().is_err());
        assert!("10.0.0.1/32abc".parse::<Cidr>().is_err());
    }

    #[test]
    fn header_is_ignored_without_a_trusted_peer() {
        let sock = v4([127, 0, 0, 1]);
        let header = Some("203.0.113.9");
        assert_eq!(
            client_ip(sock, header, &TrustedProxies::default()),
            IpAddr::from([127, 0, 0, 1])
        );
        assert_eq!(
            client_ip(sock, header, &proxies(&["10.0.0.0/8"])),
            IpAddr::from([127, 0, 0, 1])
        );
        assert_eq!(
            client_ip(sock, None, &proxies(&["127.0.0.1/32"])),
            IpAddr::from([127, 0, 0, 1])
        );
    }

    #[test]
    fn rightmost_untrusted_address_is_the_client() {
        let sock = v4([127, 0, 0, 1]);
        let trusted = proxies(&["127.0.0.1/32", "198.51.100.1/32", "10.0.0.0/8"]);
        assert_eq!(
            client_ip(sock, Some("203.0.113.9, 198.51.100.1"), &trusted),
            IpAddr::from([203, 0, 113, 9])
        );
        assert_eq!(
            client_ip(sock, Some("203.0.113.9, 10.0.0.1, 198.51.100.1"), &trusted),
            IpAddr::from([203, 0, 113, 9])
        );
        assert_eq!(
            client_ip(sock, Some("10.0.0.1, 10.0.0.2"), &trusted),
            IpAddr::from([127, 0, 0, 1]),
            "a header of only trusted addresses falls back"
        );
    }

    #[test]
    fn an_unparseable_token_stops_the_walk() {
        let sock = v4([127, 0, 0, 1]);
        let trusted = proxies(&["127.0.0.1/32", "198.51.100.0/24"]);
        let socket = IpAddr::from([127, 0, 0, 1]);
        assert_eq!(
            client_ip(sock, Some("203.0.113.66, not-an-address"), &trusted),
            socket
        );
        assert_eq!(
            client_ip(sock, Some("203.0.113.66, junk, 198.51.100.1"), &trusted),
            socket,
            "junk between the client and a trusted hop is not skipped"
        );
        assert_eq!(client_ip(sock, Some("203.0.113.66, "), &trusted), socket);
        assert_eq!(client_ip(sock, Some("203.0.113.66,"), &trusted), socket);
        assert_eq!(client_ip(sock, Some(""), &trusted), socket);
        assert_eq!(
            client_ip(sock, Some("203.0.113.66, fe80::1%eth0"), &trusted),
            socket
        );
        let joined = join_forwarded([Some("203.0.113.9"), None]);
        assert_eq!(client_ip(sock, joined.as_deref(), &trusted), socket);
        assert!(join_forwarded(std::iter::empty::<Option<&str>>()).is_none());
    }

    #[test]
    fn port_forms_parse_and_a_bad_port_stops() {
        let sock = v4([127, 0, 0, 1]);
        let trusted = proxies(&["127.0.0.1/32"]);
        let socket = IpAddr::from([127, 0, 0, 1]);
        assert_eq!(
            client_ip(sock, Some("203.0.113.9:51234"), &trusted),
            IpAddr::from([203, 0, 113, 9])
        );
        assert_eq!(
            client_ip(sock, Some("203.0.113.66, 23.93.161.1:51234"), &trusted),
            IpAddr::from([23, 93, 161, 1])
        );
        assert_eq!(
            client_ip(sock, Some("[2001:db8::1]:51234"), &trusted),
            "2001:db8::1".parse::<IpAddr>().unwrap()
        );
        assert_eq!(
            client_ip(sock, Some("[2001:db8::1]"), &trusted),
            "2001:db8::1".parse::<IpAddr>().unwrap()
        );
        assert_eq!(
            client_ip(sock, Some("203.0.113.9:0"), &trusted),
            IpAddr::from([203, 0, 113, 9])
        );
        for bad in [
            "203.0.113.9:",
            "203.0.113.9:abc",
            "203.0.113.9:65536",
            "[203.0.113.9]:80",
        ] {
            assert_eq!(client_ip(sock, Some(bad), &trusted), socket, "{bad}");
        }
    }

    #[test]
    fn mapped_sockets_and_header_addresses_fold_to_ipv4() {
        let mapped = SocketAddr::new(
            IpAddr::V6(Ipv4Addr::new(198, 51, 100, 4).to_ipv6_mapped()),
            9,
        );
        assert_eq!(
            client_ip(mapped, Some("203.0.113.9"), &TrustedProxies::default()),
            IpAddr::from([198, 51, 100, 4])
        );
        let trusted = proxies(&["198.51.100.4/32"]);
        let header = Some("::ffff:203.0.113.8");
        assert_eq!(
            client_ip(mapped, header, &trusted),
            IpAddr::from([203, 0, 113, 8])
        );
    }

    #[test]
    fn two_header_fields_are_one_list() {
        let sock = v4([10, 0, 0, 1]);
        let trusted = proxies(&["10.0.0.0/8", "198.51.100.1/32"]);
        let joined = join_forwarded([Some("203.0.113.9"), Some(" 198.51.100.1 ")]);
        assert_eq!(
            client_ip(sock, joined.as_deref(), &trusted),
            IpAddr::from([203, 0, 113, 9])
        );
    }

    #[derive(Parser)]
    struct Probe {
        #[command(flatten)]
        addr: ClientAddrArgs,
    }

    #[test]
    fn flag_is_repeatable_and_a_non_cidr_refuses_to_parse() {
        let ok = Probe::try_parse_from([
            "probe",
            "--trusted-proxy",
            "127.0.0.1/32",
            "--trusted-proxy",
            "10.0.0.0/8",
        ])
        .unwrap();
        assert_eq!(ok.addr.trusted_proxy.len(), 2);
        assert!(
            TrustedProxies::from_cidrs(ok.addr.trusted_proxy).contains(IpAddr::from([10, 1, 2, 3]))
        );
        let defaults = Probe::try_parse_from(["probe"]).unwrap();
        assert!(defaults.addr.trusted_proxy.is_empty());
        assert!(!defaults.addr.proxy_protocol);
        assert_eq!(
            defaults.addr.forwarded_for_scope,
            ForwardedForScope::Request
        );
        assert!(
            Probe::try_parse_from(["probe", "--proxy-protocol"])
                .unwrap()
                .addr
                .proxy_protocol
        );
        assert_eq!(
            Probe::try_parse_from(["probe", "--forwarded-for-scope", "connection"])
                .unwrap()
                .addr
                .forwarded_for_scope,
            ForwardedForScope::Connection
        );
        assert!(Probe::try_parse_from(["probe", "--trusted-proxy", "127.0.0.1"]).is_err());
        assert!(Probe::try_parse_from(["probe", "--forwarded-for-scope", "nope"]).is_err());
    }

    #[test]
    fn an_accepted_proxy_header_ignores_forwarded_for() {
        let trusted = proxies(&["127.0.0.1/32", "203.0.113.9/32"]);
        let peer = ObservedPeer::new(
            SocketAddr::from((Ipv4Addr::new(203, 0, 113, 9), 51000)),
            true,
        );
        assert_eq!(
            observed_client(
                &peer,
                Some("198.51.100.8"),
                &trusted,
                ForwardedForScope::Connection
            ),
            IpAddr::from([203, 0, 113, 9])
        );
        let mapped = ObservedPeer::new(
            SocketAddr::new(
                IpAddr::V6(Ipv4Addr::new(203, 0, 113, 8).to_ipv6_mapped()),
                9,
            ),
            true,
        );
        assert_eq!(
            observed_client(
                &mapped,
                Some("198.51.100.8"),
                &trusted,
                ForwardedForScope::Request
            ),
            IpAddr::from([203, 0, 113, 8])
        );
        let plain = ObservedPeer::new(v4([127, 0, 0, 1]), false);
        // The socket is trusted and this hop is not, so the header is the client.
        assert_eq!(
            observed_client(
                &plain,
                Some("198.51.100.8"),
                &trusted,
                ForwardedForScope::Request
            ),
            IpAddr::from([198, 51, 100, 8])
        );
    }

    #[test]
    fn connection_scope_reuses_the_first_walk_and_request_does_not() {
        let trusted = proxies(&["127.0.0.1/32"]);
        let peer = ObservedPeer::new(v4([127, 0, 0, 1]), false);
        let first = IpAddr::from([203, 0, 113, 9]);
        assert_eq!(
            observed_client(
                &peer,
                Some("203.0.113.9"),
                &trusted,
                ForwardedForScope::Connection
            ),
            first
        );
        assert_eq!(
            observed_client(
                &peer,
                Some("198.51.100.8"),
                &trusted,
                ForwardedForScope::Connection
            ),
            first,
            "a later header does not replace the latch"
        );
        assert_eq!(
            observed_client(&peer, None, &trusted, ForwardedForScope::Connection),
            first
        );

        let each = ObservedPeer::new(v4([127, 0, 0, 1]), false);
        assert_eq!(
            observed_client(
                &each,
                Some("203.0.113.9"),
                &trusted,
                ForwardedForScope::Request
            ),
            first
        );
        assert_eq!(
            observed_client(
                &each,
                Some("198.51.100.8"),
                &trusted,
                ForwardedForScope::Request
            ),
            IpAddr::from([198, 51, 100, 8])
        );

        let socket = ObservedPeer::new(v4([127, 0, 0, 1]), false);
        let sock = IpAddr::from([127, 0, 0, 1]);
        assert_eq!(
            observed_client(&socket, None, &trusted, ForwardedForScope::Connection),
            sock
        );
        assert_eq!(
            observed_client(
                &socket,
                Some("203.0.113.9"),
                &trusted,
                ForwardedForScope::Connection
            ),
            sock,
            "a missing first header latches the socket"
        );
    }
}

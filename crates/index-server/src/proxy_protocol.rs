//! PROXY protocol v1 and v2, read once at the start of a connection.
//!
//! No axum or hyper types. v2 TLV bytes are skipped, not parsed.

use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use tokio::net::TcpStream;

/// v1 line, including the trailing CRLF.
pub(crate) const V1_MAX: usize = 107;
/// v2 address block. A larger declared length is refused before that body is read.
pub(crate) const V2_ADDR_MAX: usize = 2048;
pub(crate) const HEADER_TIMEOUT: Duration = Duration::from_secs(5);

const V2_SIG: &[u8; 12] = b"\r\n\r\n\0\r\nQUIT\n";
const V1_MARK: &[u8] = b"PROXY ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Header {
    Tcp { ip: IpAddr, port: u16 },
    NoAddress,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeaderError {
    Malformed,
    TooLong,
    Closed,
    Timeout,
}

/// One header. `buf` is exactly the header bytes, or a v2 prefix whose
/// declared length is above [`V2_ADDR_MAX`] (the body is not required).
/// The listener reads a socket; this entry is for tests.
#[cfg(test)]
pub(crate) fn parse_header(buf: &[u8]) -> Result<Header, HeaderError> {
    if buf.first() == Some(&b'\r') {
        parse_v2_bytes(buf)
    } else {
        parse_v1(buf)
    }
}

/// Read one header. Bytes after it stay on the socket for HTTP.
/// A declared v2 length above [`V2_ADDR_MAX`] returns before that body is read.
pub(crate) async fn read_proxy_header(
    stream: &TcpStream,
    timeout: Duration,
) -> Result<Header, HeaderError> {
    match tokio::time::timeout(timeout, read_header(stream)).await {
        Ok(result) => result,
        Err(_) => Err(HeaderError::Timeout),
    }
}

/// How many refusals to put in the one warning this second, if any.
/// The count is every refusal since the window was created.
#[derive(Debug, Default)]
pub(crate) struct RefusalWindow {
    total: u64,
    last_log_ms: Option<u64>,
}

pub(crate) fn note_refusal(window: &mut RefusalWindow, now_ms: u64) -> Option<u64> {
    window.total = window.total.saturating_add(1);
    let due = match window.last_log_ms {
        None => true,
        Some(prev) => now_ms.saturating_sub(prev) >= 1000,
    };
    if due {
        window.last_log_ms = Some(now_ms);
        Some(window.total)
    } else {
        None
    }
}

fn parse_v1(line: &[u8]) -> Result<Header, HeaderError> {
    if line.len() > V1_MAX {
        return Err(HeaderError::TooLong);
    }
    if !line.ends_with(b"\r\n") {
        return Err(HeaderError::Malformed);
    }
    let text = std::str::from_utf8(&line[..line.len() - 2]).map_err(|_| HeaderError::Malformed)?;
    if text == "PROXY UNKNOWN" || text.starts_with("PROXY UNKNOWN ") {
        return Ok(Header::NoAddress);
    }
    let fields: Vec<&str> = text.split(' ').collect();
    if fields.len() != 6 || fields[0] != "PROXY" {
        return Err(HeaderError::Malformed);
    }
    let port = parse_port(fields[4])?;
    let _dst_port = parse_port(fields[5])?;
    let ip = match fields[1] {
        "TCP4" => {
            let src = parse_v4(fields[2])?;
            let _dst = parse_v4(fields[3])?;
            IpAddr::V4(src)
        }
        "TCP6" => {
            let src = parse_v6(fields[2])?;
            let _dst = parse_v6(fields[3])?;
            IpAddr::V6(src)
        }
        _ => return Err(HeaderError::Malformed),
    };
    Ok(Header::Tcp {
        ip: crate::client_addr::fold(ip),
        port,
    })
}

#[cfg(test)]
fn parse_v2_bytes(buf: &[u8]) -> Result<Header, HeaderError> {
    if buf.len() < 16 || &buf[..12] != V2_SIG {
        return Err(HeaderError::Malformed);
    }
    let len = u16::from_be_bytes([buf[14], buf[15]]) as usize;
    if len > V2_ADDR_MAX {
        return Err(HeaderError::TooLong);
    }
    if buf.len() < 16 + len {
        return Err(HeaderError::Malformed);
    }
    parse_v2(buf[12], buf[13], &buf[16..16 + len])
}

fn parse_v2(ver_cmd: u8, family: u8, addr: &[u8]) -> Result<Header, HeaderError> {
    let version = ver_cmd >> 4;
    let command = ver_cmd & 0x0f;
    if version != 0x2 {
        return Err(HeaderError::Malformed);
    }
    match command {
        0x0 => Ok(Header::NoAddress),
        0x1 => parse_proxy_family(family, addr),
        _ => Err(HeaderError::Malformed),
    }
}

fn parse_proxy_family(family: u8, addr: &[u8]) -> Result<Header, HeaderError> {
    match family {
        0x00 => Ok(Header::NoAddress),
        0x11 => parse_tcp4(addr),
        0x21 => parse_tcp6(addr),
        _ => Err(HeaderError::Malformed),
    }
}

fn parse_tcp4(addr: &[u8]) -> Result<Header, HeaderError> {
    if addr.len() < 12 {
        return Err(HeaderError::Malformed);
    }
    let ip = IpAddr::V4(Ipv4Addr::new(addr[0], addr[1], addr[2], addr[3]));
    let port = u16::from_be_bytes([addr[8], addr[9]]);
    Ok(Header::Tcp { ip, port })
}

fn parse_tcp6(addr: &[u8]) -> Result<Header, HeaderError> {
    if addr.len() < 36 {
        return Err(HeaderError::Malformed);
    }
    let mut octets = [0u8; 16];
    octets.copy_from_slice(&addr[..16]);
    let ip = crate::client_addr::fold(IpAddr::V6(Ipv6Addr::from(octets)));
    let port = u16::from_be_bytes([addr[32], addr[33]]);
    Ok(Header::Tcp { ip, port })
}

fn parse_port(text: &str) -> Result<u16, HeaderError> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(HeaderError::Malformed);
    }
    let n: u32 = text.parse().map_err(|_| HeaderError::Malformed)?;
    u16::try_from(n).map_err(|_| HeaderError::Malformed)
}

fn parse_v4(text: &str) -> Result<Ipv4Addr, HeaderError> {
    text.parse().map_err(|_| HeaderError::Malformed)
}

fn parse_v6(text: &str) -> Result<Ipv6Addr, HeaderError> {
    text.parse().map_err(|_| HeaderError::Malformed)
}

async fn read_header(stream: &TcpStream) -> Result<Header, HeaderError> {
    let first = read_one(stream).await?;
    if first == b'\r' {
        read_v2(stream, first).await
    } else {
        read_v1(stream, first).await
    }
}

async fn read_v2(stream: &TcpStream, first: u8) -> Result<Header, HeaderError> {
    let mut prefix = [0u8; 16];
    prefix[0] = first;
    read_exact(stream, &mut prefix[1..]).await?;
    if &prefix[..12] != V2_SIG {
        return Err(HeaderError::Malformed);
    }
    let len = u16::from_be_bytes([prefix[14], prefix[15]]) as usize;
    if len > V2_ADDR_MAX {
        return Err(HeaderError::TooLong);
    }
    let mut addr = vec![0u8; len];
    if len > 0 {
        read_exact(stream, &mut addr).await?;
    }
    parse_v2(prefix[12], prefix[13], &addr)
}

async fn read_v1(stream: &TcpStream, first: u8) -> Result<Header, HeaderError> {
    let mut line = Vec::with_capacity(V1_MAX);
    line.push(first);
    loop {
        if line.len() <= V1_MARK.len() && line.as_slice() != &V1_MARK[..line.len()] {
            return Err(HeaderError::Malformed);
        }
        if line.ends_with(b"\r\n") {
            return parse_v1(&line);
        }
        if line.len() >= V1_MAX {
            return Err(HeaderError::TooLong);
        }
        line.push(read_one(stream).await?);
    }
}

async fn read_one(stream: &TcpStream) -> Result<u8, HeaderError> {
    let mut buf = [0u8; 1];
    read_exact(stream, &mut buf).await?;
    Ok(buf[0])
}

async fn read_exact(stream: &TcpStream, buf: &mut [u8]) -> Result<(), HeaderError> {
    let mut filled = 0;
    while filled < buf.len() {
        stream.readable().await.map_err(|_| HeaderError::Closed)?;
        match stream.try_read(&mut buf[filled..]) {
            Ok(0) => return Err(HeaderError::Closed),
            Ok(n) => filled += n,
            Err(err) if err.kind() == ErrorKind::WouldBlock => continue,
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return Err(HeaderError::Closed),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    fn v2(ver_cmd: u8, family: u8, addr: &[u8]) -> Vec<u8> {
        let mut out = b"\r\n\r\n\0\r\nQUIT\n".to_vec();
        out.push(ver_cmd);
        out.push(family);
        out.extend_from_slice(&(u16::try_from(addr.len()).unwrap()).to_be_bytes());
        out.extend_from_slice(addr);
        out
    }

    fn tcp4(src: [u8; 4], sport: u16, extra: &[u8]) -> Vec<u8> {
        let mut addr = Vec::new();
        addr.extend_from_slice(&src);
        addr.extend_from_slice(&[192, 0, 2, 1]);
        addr.extend_from_slice(&sport.to_be_bytes());
        addr.extend_from_slice(&80u16.to_be_bytes());
        addr.extend_from_slice(extra);
        addr
    }

    fn tcp6(src: Ipv6Addr, sport: u16) -> Vec<u8> {
        let mut addr = vec![0u8; 36];
        addr[..16].copy_from_slice(&src.octets());
        addr[32..34].copy_from_slice(&sport.to_be_bytes());
        addr
    }

    #[test]
    fn v1_tcp_unknown_and_rejects() {
        let line = b"PROXY TCP4 203.0.113.9 192.0.2.1 51000 8097\r\n";
        assert_eq!(
            parse_header(line).unwrap(),
            Header::Tcp {
                ip: IpAddr::from([203, 0, 113, 9]),
                port: 51000,
            }
        );
        let v6 = b"PROXY TCP6 2001:db8::1 2001:db8::2 51000 80\r\n";
        assert_eq!(
            parse_header(v6).unwrap(),
            Header::Tcp {
                ip: "2001:db8::1".parse().unwrap(),
                port: 51000,
            }
        );
        assert_eq!(
            parse_header(b"PROXY UNKNOWN\r\n").unwrap(),
            Header::NoAddress
        );
        assert_eq!(
            parse_header(b"PROXY UNKNOWN health check\r\n").unwrap(),
            Header::NoAddress
        );
        let mut capped = b"PROXY UNKNOWN ".to_vec();
        capped.extend(std::iter::repeat_n(b'h', 91));
        capped.extend(b"\r\n");
        assert_eq!(capped.len(), 107);
        assert_eq!(parse_header(&capped).unwrap(), Header::NoAddress);
        assert!(matches!(
            parse_header(b"PROXY TCP4 203.0.113.9 192.0.2.1 51000\r\n"),
            Err(HeaderError::Malformed)
        ));
        assert!(matches!(
            parse_header(b"PROXY TCP4 203.0.113.9 192.0.2.1 99999 80\r\n"),
            Err(HeaderError::Malformed)
        ));
        assert!(matches!(
            parse_header(b"PROXY TCP 203.0.113.9 192.0.2.1 1 2\r\n"),
            Err(HeaderError::Malformed)
        ));
        let mut over = capped.clone();
        over.push(b'x');
        assert_eq!(parse_header(&over), Err(HeaderError::TooLong));
    }

    #[test]
    fn v2_families_tlvs_and_the_length_cap() {
        let got = parse_header(&v2(
            0x21,
            0x11,
            &tcp4([203, 0, 113, 9], 51000, &[0x01, 0x00, 0x01, 0xff]),
        ))
        .unwrap();
        assert_eq!(
            got,
            Header::Tcp {
                ip: IpAddr::from([203, 0, 113, 9]),
                port: 51000,
            }
        );
        let mapped = Ipv4Addr::new(203, 0, 113, 8).to_ipv6_mapped();
        assert_eq!(
            parse_header(&v2(0x21, 0x21, &tcp6(mapped, 42000))).unwrap(),
            Header::Tcp {
                ip: IpAddr::from([203, 0, 113, 8]),
                port: 42000,
            }
        );
        assert_eq!(
            parse_header(&v2(0x20, 0x11, &tcp4([10, 0, 0, 1], 1, &[]))).unwrap(),
            Header::NoAddress
        );
        assert_eq!(
            parse_header(&v2(0x21, 0x00, &[1, 2, 3, 4, 5])).unwrap(),
            Header::NoAddress
        );
        assert_eq!(
            parse_header(&v2(0x21, 0x12, &tcp4([203, 0, 113, 9], 1, &[]))),
            Err(HeaderError::Malformed)
        );
        assert_eq!(
            parse_header(&v2(0x21, 0x31, &[0u8; 8])),
            Err(HeaderError::Malformed)
        );
        assert_eq!(
            parse_header(&v2(0x21, 0x11, &[0u8; 11])),
            Err(HeaderError::Malformed)
        );
        assert_eq!(
            parse_header(&v2(0x11, 0x11, &tcp4([203, 0, 113, 9], 1, &[]))),
            Err(HeaderError::Malformed)
        );
        let mut over = b"\r\n\r\n\0\r\nQUIT\n".to_vec();
        over.push(0x21);
        over.push(0x11);
        over.extend_from_slice(&2049u16.to_be_bytes());
        assert_eq!(over.len(), 16);
        assert_eq!(parse_header(&over), Err(HeaderError::TooLong));
    }

    #[test]
    fn refusal_gate_logs_once_per_second() {
        let mut window = RefusalWindow::default();
        assert_eq!(note_refusal(&mut window, 0), Some(1));
        assert_eq!(note_refusal(&mut window, 0), None);
        assert_eq!(note_refusal(&mut window, 999), None);
        assert_eq!(note_refusal(&mut window, 1000), Some(4));
        assert_eq!(note_refusal(&mut window, 1000), None);
        assert_eq!(note_refusal(&mut window, 1999), None);
        assert_eq!(note_refusal(&mut window, 2000), Some(7));
    }

    async fn write_all(stream: &TcpStream, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            stream.writable().await.unwrap();
            match stream.try_write(bytes) {
                Ok(0) => panic!("write closed"),
                Ok(n) => bytes = &bytes[n..],
                Err(err) if err.kind() == ErrorKind::WouldBlock => continue,
                Err(err) => panic!("{err}"),
            }
        }
    }

    async fn read_some(stream: &TcpStream) -> Vec<u8> {
        let mut out = Vec::new();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while out.is_empty() {
            assert!(std::time::Instant::now() < deadline, "no bytes");
            stream.readable().await.unwrap();
            let mut tmp = [0u8; 64];
            match stream.try_read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&tmp[..n]),
                Err(err) if err.kind() == ErrorKind::WouldBlock => continue,
                Err(err) => panic!("{err}"),
            }
        }
        out
    }

    #[tokio::test]
    async fn a_valid_header_leaves_the_http_bytes() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let client = tokio::spawn(async move {
            let stream = TcpStream::connect(addr).await.unwrap();
            let mut bytes = b"PROXY TCP4 203.0.113.9 192.0.2.1 51000 80\r\n".to_vec();
            bytes.extend(b"GET /x HTTP/1.1\r\n\r\n");
            write_all(&stream, &bytes).await;
            stream
        });
        let (server, _) = listener.accept().await.unwrap();
        let header = read_proxy_header(&server, Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(
            header,
            Header::Tcp {
                ip: IpAddr::from([203, 0, 113, 9]),
                port: 51000,
            }
        );
        assert_eq!(read_some(&server).await, b"GET /x HTTP/1.1\r\n\r\n");
        client.await.unwrap();
    }

    #[tokio::test]
    async fn an_oversize_v2_length_does_not_read_the_body() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let client = tokio::spawn(async move {
            let stream = TcpStream::connect(addr).await.unwrap();
            let mut bytes = b"\r\n\r\n\0\r\nQUIT\n".to_vec();
            bytes.push(0x21);
            bytes.push(0x11);
            bytes.extend_from_slice(&2049u16.to_be_bytes());
            bytes.extend(b"HELLO");
            write_all(&stream, &bytes).await;
            stream
        });
        let (server, _) = listener.accept().await.unwrap();
        let err = read_proxy_header(&server, Duration::from_secs(2))
            .await
            .unwrap_err();
        assert_eq!(err, HeaderError::TooLong);
        assert_eq!(read_some(&server).await, b"HELLO");
        client.await.unwrap();
    }

    #[tokio::test]
    async fn a_v1_line_without_crlf_stops_at_107() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let client = tokio::spawn(async move {
            let stream = TcpStream::connect(addr).await.unwrap();
            let mut bytes = b"PROXY ".to_vec();
            bytes.extend(std::iter::repeat_n(b'x', 101));
            bytes.extend(b"OK");
            write_all(&stream, &bytes).await;
            stream
        });
        let (server, _) = listener.accept().await.unwrap();
        let err = read_proxy_header(&server, Duration::from_secs(2))
            .await
            .unwrap_err();
        assert_eq!(err, HeaderError::TooLong);
        assert_eq!(read_some(&server).await, b"OK");
        client.await.unwrap();
    }

    #[tokio::test]
    async fn header_read_times_out_and_an_early_close_is_closed() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let _hold = TcpStream::connect(addr).await.unwrap();
        let (server, _) = listener.accept().await.unwrap();
        let err = read_proxy_header(&server, Duration::from_millis(50))
            .await
            .unwrap_err();
        assert_eq!(err, HeaderError::Timeout);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let client = TcpStream::connect(addr).await.unwrap();
        let (server, _) = listener.accept().await.unwrap();
        drop(client);
        let err = read_proxy_header(&server, Duration::from_secs(2))
            .await
            .unwrap_err();
        assert_eq!(err, HeaderError::Closed);
    }
}

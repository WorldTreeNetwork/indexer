//! Per-connection X-Forwarded-For latch, and the first-head close behind it.

mod common;

use std::io::ErrorKind;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use common::{live, record, CS};
use index_server::client_addr::{ForwardedForScope, TrustedProxies};
use index_server::testing::{test_key, Fixture};
use index_server::{start, Config, RunningServer};
use tokio::net::TcpStream;

const ALPHA: [u8; 20] = [1u8; 20];

async fn boot(edit: impl FnOnce(&mut Config)) -> (tempfile::TempDir, RunningServer) {
    let dir = tempfile::tempdir().unwrap();
    let records = vec![record("alpha", 1, "Alpha"), record("bravo", 2, "Bravo")];
    let fixture = Fixture::create(dir.path(), test_key(4), CS, 1000, live(records)).unwrap();
    let mut cfg = Config {
        reload_interval: None,
        reload_on_sighup: false,
        ..Config::new(&fixture.dir, fixture.public_key())
    };
    edit(&mut cfg);
    let server = start(cfg).await.unwrap();
    (dir, server)
}

fn trust(cfg: &mut Config, scope: ForwardedForScope) {
    cfg.forwarded_for_scope = scope;
    cfg.tracker.trusted_proxies = TrustedProxies::from_cidrs(vec!["127.0.0.1/32".parse().unwrap()]);
}

fn enc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("%{b:02X}")).collect()
}

fn announce(hash: &[u8; 20], peer: &[u8; 20], port: u16, extra: &str) -> String {
    format!(
        "/announce?info_hash={}&peer_id={}&port={port}&uploaded=0&downloaded=0&left=1&event=started{extra}",
        enc(hash),
        enc(peer)
    )
}

fn request(path: &str, extra: &str) -> Vec<u8> {
    format!("GET {path} HTTP/1.1\r\nHost: catalog\r\nConnection: keep-alive\r\n{extra}\r\n")
        .into_bytes()
}

fn xff(ip: &str) -> String {
    format!("X-Forwarded-For: {ip}\r\n")
}

struct Resp {
    status: u16,
    body: Vec<u8>,
}

struct Conn {
    stream: TcpStream,
    buf: Vec<u8>,
}

impl Conn {
    async fn connect(addr: SocketAddr) -> Self {
        let stream = TcpStream::connect(addr).await.unwrap();
        stream.set_nodelay(true).unwrap();
        Self {
            stream,
            buf: Vec::new(),
        }
    }

    async fn write_all(&self, mut bytes: &[u8]) -> bool {
        while !bytes.is_empty() {
            if self.stream.writable().await.is_err() {
                return false;
            }
            match self.stream.try_write(bytes) {
                Ok(0) => return false,
                Ok(n) => bytes = &bytes[n..],
                Err(err) if err.kind() == ErrorKind::WouldBlock => continue,
                Err(_) => return false,
            }
        }
        true
    }

    async fn fill(&mut self, deadline: Instant) -> bool {
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                panic!(
                    "read timeout, have {} bytes: {}",
                    self.buf.len(),
                    String::from_utf8_lossy(&self.buf)
                );
            }
            if tokio::time::timeout(left, self.stream.readable())
                .await
                .is_err()
            {
                panic!(
                    "read timeout, have {} bytes: {}",
                    self.buf.len(),
                    String::from_utf8_lossy(&self.buf)
                );
            }
            let mut tmp = [0u8; 2048];
            match self.stream.try_read(&mut tmp) {
                Ok(0) => return false,
                Ok(n) => {
                    self.buf.extend_from_slice(&tmp[..n]);
                    return true;
                }
                Err(err) if err.kind() == ErrorKind::WouldBlock => continue,
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(err)
                    if matches!(
                        err.kind(),
                        ErrorKind::ConnectionReset
                            | ErrorKind::ConnectionAborted
                            | ErrorKind::BrokenPipe
                    ) =>
                {
                    return false;
                }
                Err(err) => panic!("read: {err}"),
            }
        }
    }

    fn header_end(&self) -> Option<usize> {
        self.buf.windows(4).position(|w| w == b"\r\n\r\n")
    }

    async fn read_response(&mut self) -> Resp {
        let deadline = Instant::now() + Duration::from_secs(3);
        let end = loop {
            if let Some(end) = self.header_end() {
                break end;
            }
            assert!(self.fill(deadline).await, "eof before http headers");
        };
        let header = String::from_utf8_lossy(&self.buf[..end]).into_owned();
        let status: u16 = header.split_whitespace().nth(1).unwrap().parse().unwrap();
        let len = header
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().unwrap())
            })
            .unwrap_or(0);
        let start = end + 4;
        while self.buf.len() < start + len {
            assert!(self.fill(deadline).await, "eof in body");
        }
        let body = self.buf[start..start + len].to_vec();
        self.buf.drain(..start + len);
        Resp { status, body }
    }

    /// Connection closed, and nothing that arrived is an HTTP status line.
    async fn expect_closed_without_http(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while self.fill(deadline).await {
            assert!(
                !self.buf.windows(5).any(|w| w == b"HTTP/"),
                "response: {}",
                String::from_utf8_lossy(&self.buf)
            );
        }
        assert!(
            !self.buf.windows(5).any(|w| w == b"HTTP/"),
            "response: {}",
            String::from_utf8_lossy(&self.buf)
        );
    }

    async fn frame(&mut self) -> Option<(u8, Vec<u8>)> {
        let deadline = Instant::now() + Duration::from_secs(2);
        while self.buf.len() < 2 {
            if !self.fill(deadline).await {
                return None;
            }
        }
        let opcode = self.buf[0] & 0x0f;
        assert_eq!(self.buf[1] & 0x80, 0, "server frame is unmasked");
        let len = (self.buf[1] & 0x7f) as usize;
        assert!(len < 126, "test frames are small");
        while self.buf.len() < 2 + len {
            assert!(self.fill(deadline).await, "eof in websocket frame");
        }
        let payload = self.buf[2..2 + len].to_vec();
        self.buf.drain(..2 + len);
        Some((opcode, payload))
    }
}

fn has(body: &[u8], text: &str) -> bool {
    body.windows(text.len()).any(|w| w == text.as_bytes())
}

fn ws_upgrade(extra: &str) -> Vec<u8> {
    format!(
        "GET /mesh/v1 HTTP/1.1\r\n\
Host: catalog\r\n\
Upgrade: websocket\r\n\
Connection: Upgrade\r\n\
Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
Sec-WebSocket-Version: 13\r\n\
{extra}\r\n"
    )
    .into_bytes()
}

#[tokio::test(flavor = "multi_thread")]
async fn connection_scope_reuses_the_first_address() {
    let (_dir, server) = boot(|cfg| trust(cfg, ForwardedForScope::Connection)).await;
    let addr = server.http_addr();
    let mut conn = Conn::connect(addr).await;
    let mut bytes = request(
        &announce(&ALPHA, &[0x11; 20], 7101, ""),
        &xff("203.0.113.9"),
    );
    bytes.extend(request(
        &announce(&ALPHA, &[0x12; 20], 7102, "&compact=0"),
        &xff("198.51.100.8"),
    ));
    assert!(conn.write_all(&bytes).await);
    let _first = conn.read_response().await;
    let second = conn.read_response().await;
    assert!(
        has(&second.body, "203.0.113.9"),
        "first peer missing: {}",
        String::from_utf8_lossy(&second.body)
    );
    assert!(
        !has(&second.body, "198.51.100.8"),
        "second header was stored: {}",
        String::from_utf8_lossy(&second.body)
    );

    let mut look = Conn::connect(addr).await;
    assert!(
        look.write_all(&request(
            &announce(&ALPHA, &[0x13; 20], 7103, "&compact=0"),
            &xff("198.51.100.7"),
        ))
        .await
    );
    let seen = look.read_response().await;
    assert!(
        has(&seen.body, "203.0.113.9"),
        "{}",
        String::from_utf8_lossy(&seen.body)
    );
    assert!(
        !has(&seen.body, "198.51.100.8"),
        "latched connection stored the later header: {}",
        String::from_utf8_lossy(&seen.body)
    );
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn request_scope_reads_each_header() {
    let (_dir, server) = boot(|cfg| trust(cfg, ForwardedForScope::Request)).await;
    let addr = server.http_addr();
    let mut conn = Conn::connect(addr).await;
    let mut bytes = request(
        &announce(&ALPHA, &[0x21; 20], 7111, ""),
        &xff("203.0.113.9"),
    );
    bytes.extend(request(
        &announce(&ALPHA, &[0x22; 20], 7112, ""),
        &xff("198.51.100.8"),
    ));
    assert!(conn.write_all(&bytes).await);
    let _first = conn.read_response().await;
    let _second = conn.read_response().await;

    let mut look = Conn::connect(addr).await;
    assert!(
        look.write_all(&request(
            &announce(&ALPHA, &[0x23; 20], 7113, "&compact=0"),
            &xff("198.51.100.7"),
        ))
        .await
    );
    let seen = look.read_response().await;
    let body = String::from_utf8_lossy(&seen.body);
    assert!(body.contains("203.0.113.9"), "{body}");
    assert!(body.contains("198.51.100.8"), "{body}");
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_first_header_latches_the_socket() {
    let (_dir, server) = boot(|cfg| trust(cfg, ForwardedForScope::Connection)).await;
    let addr = server.http_addr();
    let mut conn = Conn::connect(addr).await;
    assert!(conn.write_all(&request("/not-a-route", "")).await);
    let missed = conn.read_response().await;
    assert_eq!(
        missed.status,
        404,
        "{}",
        String::from_utf8_lossy(&missed.body)
    );
    assert!(
        conn.write_all(&request(
            &announce(&ALPHA, &[0x31; 20], 7201, ""),
            &xff("203.0.113.9"),
        ))
        .await
    );
    let _stored = conn.read_response().await;

    let mut look = Conn::connect(addr).await;
    assert!(
        look.write_all(&request(
            &announce(&ALPHA, &[0x32; 20], 7202, "&compact=0"),
            &xff("198.51.100.7"),
        ))
        .await
    );
    let seen = look.read_response().await;
    let body = String::from_utf8_lossy(&seen.body);
    assert!(body.contains("127.0.0.1"), "{body}");
    assert!(!body.contains("203.0.113.9"), "{body}");
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_latch_is_the_first_parsed_request() {
    let (_dir, server) = boot(|cfg| trust(cfg, ForwardedForScope::Connection)).await;
    let addr = server.http_addr();
    let mut conn = Conn::connect(addr).await;
    assert!(
        conn.write_all(&request("/not-a-route", &xff("203.0.113.9")))
            .await
    );
    let missed = conn.read_response().await;
    assert_eq!(missed.status, 404);
    assert!(
        conn.write_all(&request(
            &announce(&ALPHA, &[0x41; 20], 7211, ""),
            &xff("198.51.100.8"),
        ))
        .await
    );
    let _stored = conn.read_response().await;

    let mut look = Conn::connect(addr).await;
    assert!(
        look.write_all(&request(
            &announce(&ALPHA, &[0x42; 20], 7212, "&compact=0"),
            &xff("198.51.100.7"),
        ))
        .await
    );
    let seen = look.read_response().await;
    let body = String::from_utf8_lossy(&seen.body);
    assert!(body.contains("203.0.113.9"), "{body}");
    assert!(!body.contains("198.51.100.8"), "{body}");
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn both_announces_share_the_latched_membership_bucket() {
    let (_dir, server) = boot(|cfg| {
        trust(cfg, ForwardedForScope::Connection);
        cfg.tracker.membership_per_sec = 64;
        cfg.tracker.membership_per_source_per_sec = 1;
    })
    .await;
    let addr = server.http_addr();
    let mut conn = Conn::connect(addr).await;
    let mut bytes = request(
        &announce(&[0xE6; 20], &[0x51; 20], 7301, ""),
        &xff("203.0.113.9"),
    );
    let mut second_hash = [0xE6; 20];
    second_hash[19] = 2;
    bytes.extend(request(
        &announce(&second_hash, &[0x52; 20], 7302, ""),
        &xff("198.51.100.8"),
    ));
    assert!(conn.write_all(&bytes).await);
    let first = conn.read_response().await;
    assert!(
        has(&first.body, "unregistered torrent"),
        "{}",
        String::from_utf8_lossy(&first.body)
    );
    let second = conn.read_response().await;
    assert!(
        has(&second.body, "retry later"),
        "later header opened a second bucket: {}",
        String::from_utf8_lossy(&second.body)
    );

    let mut other = Conn::connect(addr).await;
    let mut third_hash = [0xE6; 20];
    third_hash[19] = 3;
    assert!(
        other
            .write_all(&request(
                &announce(&third_hash, &[0x53; 20], 7303, ""),
                &xff("198.51.100.8"),
            ))
            .await
    );
    let third = other.read_response().await;
    assert!(
        has(&third.body, "unregistered torrent"),
        "other address shared the latch bucket: {}",
        String::from_utf8_lossy(&third.body)
    );
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_later_header_does_not_change_the_mesh_identity() {
    let (_dir, server) = boot(|cfg| {
        trust(cfg, ForwardedForScope::Connection);
        cfg.mesh.per_ip = 1;
    })
    .await;
    let addr = server.http_addr();

    let mut first = Conn::connect(addr).await;
    assert!(
        first
            .write_all(&request("/not-a-route", &xff("203.0.113.9")))
            .await
    );
    let missed = first.read_response().await;
    assert_eq!(missed.status, 404);
    assert!(first.write_all(&ws_upgrade(&xff("198.51.100.8"))).await);
    let opened = first.read_response().await;
    assert_eq!(
        opened.status,
        101,
        "{}",
        String::from_utf8_lossy(&first.buf)
    );
    let (_opcode, payload) = first.frame().await.expect("welcome");
    assert!(
        String::from_utf8_lossy(&payload).contains("welcome"),
        "{}",
        String::from_utf8_lossy(&payload)
    );

    let mut same = Conn::connect(addr).await;
    assert!(same.write_all(&ws_upgrade(&xff("203.0.113.9"))).await);
    let opened = same.read_response().await;
    assert_eq!(opened.status, 101);
    match same.frame().await {
        None => {}
        Some((opcode, payload)) => {
            let text = String::from_utf8_lossy(&payload);
            assert!(
                opcode != 1 || !text.contains("welcome"),
                "same latched address took a second mesh slot: {text}"
            );
        }
    }

    let mut other = Conn::connect(addr).await;
    assert!(other.write_all(&ws_upgrade(&xff("198.51.100.8"))).await);
    let opened = other.read_response().await;
    assert_eq!(opened.status, 101);
    let (_opcode, payload) = other.frame().await.expect("other address welcome");
    assert!(String::from_utf8_lossy(&payload).contains("welcome"));
    drop(first);
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_first_head_the_proxy_did_not_stamp_stores_nothing() {
    let (_dir, server) = boot(|cfg| trust(cfg, ForwardedForScope::Connection)).await;
    let mut conn = Conn::connect(server.http_addr()).await;
    let bytes = b"GET /announce?info_hash=aa&peer_id=bb&port=1111 HTTP/1.1\r\nHost: x\r\nX-Pad: a\nX-Forwarded-For: 203.0.113.66\n\nGET /nope HTTP/1.1\r\nHost: x\r\nX-Forwarded-For: 45.76.77.97\r\n\r\n";
    let _ = conn.write_all(bytes).await;
    conn.expect_closed_without_http().await;
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_head_that_begins_with_crlf_is_closed() {
    let (_dir, server) = boot(|cfg| trust(cfg, ForwardedForScope::Connection)).await;
    let addr = server.http_addr();
    let mut conn = Conn::connect(addr).await;
    let mut bytes = b"\r\n\r\n".to_vec();
    bytes.extend(request(
        &announce(&ALPHA, &[0x61; 20], 7401, ""),
        &xff("203.0.113.50"),
    ));
    let _ = conn.write_all(&bytes).await;
    conn.expect_closed_without_http().await;

    let mut look = Conn::connect(addr).await;
    assert!(
        look.write_all(&request(
            &announce(&ALPHA, &[0x62; 20], 7402, "&compact=0"),
            "",
        ))
        .await
    );
    let seen = look.read_response().await;
    assert!(
        !has(&seen.body, "203.0.113.50"),
        "empty head was served: {}",
        String::from_utf8_lossy(&seen.body)
    );
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn request_scope_does_not_refuse_a_bare_lf_head() {
    let (_dir, server) = boot(|cfg| trust(cfg, ForwardedForScope::Request)).await;
    let mut conn = Conn::connect(server.http_addr()).await;
    let bytes = b"GET /announce?info_hash=aa&peer_id=bb&port=1111 HTTP/1.1\r\nHost: x\r\nX-Pad: a\nX-Forwarded-For: 203.0.113.66\n\n";
    assert!(conn.write_all(bytes).await);
    let resp = conn.read_response().await;
    assert_eq!(resp.status, 200, "{}", String::from_utf8_lossy(&resp.body));
    assert!(
        has(&resp.body, "invalid request") || has(&resp.body, "failure reason"),
        "{}",
        String::from_utf8_lossy(&resp.body)
    );
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn connection_scope_with_no_trusted_cidr_keeps_the_socket() {
    let (_dir, server) = boot(|cfg| {
        cfg.forwarded_for_scope = ForwardedForScope::Connection;
    })
    .await;
    let addr = server.http_addr();
    let mut conn = Conn::connect(addr).await;
    assert!(
        conn.write_all(&request(
            &announce(&ALPHA, &[0x71; 20], 7501, ""),
            &xff("203.0.113.9"),
        ))
        .await
    );
    let _stored = conn.read_response().await;
    let mut look = Conn::connect(addr).await;
    assert!(
        look.write_all(&request(
            &announce(&ALPHA, &[0x72; 20], 7502, "&compact=0"),
            "",
        ))
        .await
    );
    let seen = look.read_response().await;
    let body = String::from_utf8_lossy(&seen.body);
    assert!(body.contains("127.0.0.1"), "{body}");
    assert!(!body.contains("203.0.113.9"), "{body}");

    let mut bare = Conn::connect(addr).await;
    let bytes = b"GET /announce?info_hash=aa&peer_id=bb&port=1111 HTTP/1.1\r\nHost: x\r\nX-Pad: a\nX-Forwarded-For: 203.0.113.66\n\n";
    assert!(bare.write_all(bytes).await);
    let resp = bare.read_response().await;
    assert_eq!(
        resp.status,
        200,
        "empty trusted list must not pre-read: {}",
        String::from_utf8_lossy(&resp.body)
    );
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stalled_trusted_peer_does_not_block_another_announce() {
    let (_dir, server) = boot(|cfg| trust(cfg, ForwardedForScope::Connection)).await;
    let addr = server.http_addr();
    let _stalled = Conn::connect(addr).await;
    let started = Instant::now();
    let mut ready = Conn::connect(addr).await;
    assert!(
        ready
            .write_all(&request(
                &announce(&ALPHA, &[0x81; 20], 7601, ""),
                &xff("203.0.113.9"),
            ))
            .await
    );
    let resp = ready.read_response().await;
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "first-head read blocked accept for {:?}",
        started.elapsed()
    );
    assert!(
        !has(&resp.body, "failure reason"),
        "{}",
        String::from_utf8_lossy(&resp.body)
    );
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_head_of_8192_bytes_without_a_terminator_is_closed() {
    let (_dir, server) = boot(|cfg| trust(cfg, ForwardedForScope::Connection)).await;
    let mut conn = Conn::connect(server.http_addr()).await;
    let _ = conn.write_all(&vec![b'A'; 8192]).await;
    conn.expect_closed_without_http().await;
    server.shutdown().await.unwrap();
}

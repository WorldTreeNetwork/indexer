//! Spike webrtc-native-interop, native side.
//!
//!   spike <www-dir> <port>
//!
//! Env:
//!   SPIKE_MAX_MSG   local a=max-message-size (default 262144)
//!   SPIKE_BUFFER    str0m SCTP buffered-amount cap in bytes (default 16 MiB)
//!
//! The 0.26 default cap is 128 KiB and `Channel::write` refuses any message
//! larger than the free space, so a 256 KiB payload never leaves the peer
//! unless this cap is raised.

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    native::main()
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
    use std::os::fd::AsRawFd;
    use std::path::PathBuf;
    use std::sync::{mpsc, Arc, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};

    use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
    use str0m::channel::ChannelId;
    use str0m::net::{Protocol, Receive, Transmit};
    use str0m::{Candidate, Event, Input, Output, Rtc, RtcConfig, RtcError};

    extern "C" {
        fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
        fn setsockopt(fd: i32, level: i32, opt: i32, val: *const i32, len: u32) -> i32;
    }

    #[repr(C)]
    struct PollFd {
        fd: i32,
        events: i16,
        revents: i16,
    }

    const POLLIN: i16 = 0x1;
    const POLLOUT: i16 = 0x4;

    pub fn main() {
        str0m::crypto::from_feature_flags().install_process_default();
        let mut args = std::env::args().skip(1);
        let www = PathBuf::from(args.next().expect("www dir"));
        let port: u16 = args.next().expect("port").parse().unwrap();
        let max_msg: u32 = std::env::var("SPIKE_MAX_MSG")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(256 * 1024);
        let buffer: usize = std::env::var("SPIKE_BUFFER")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(16 * 1024 * 1024);
        let l = TcpListener::bind(("127.0.0.1", port)).unwrap();
        eprintln!(
            "LISTEN http://{}/ max_msg={max_msg} buffer={buffer}",
            l.local_addr().unwrap()
        );
        let (done_tx, done_rx) = mpsc::channel::<String>();
        let (off_tx, off_rx) = mpsc::channel::<OffererCmd>();
        thread::spawn(move || offerer_thread(off_rx, max_msg, buffer));
        let relay = Arc::new(Mutex::new(Relay {
            offer: None,
            answer: None,
        }));
        thread::spawn(move || {
            for s in l.incoming() {
                let (www, done_tx, off_tx, relay) = (
                    www.clone(),
                    done_tx.clone(),
                    off_tx.clone(),
                    relay.clone(),
                );
                thread::spawn(move || {
                    http(s.unwrap(), &www, &done_tx, max_msg, buffer, &off_tx, &relay)
                });
            }
        });
        let expect: usize = std::env::var("SPIKE_EXPECT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1);
        let deadline = Instant::now() + Duration::from_secs(240);
        for _ in 0..expect {
            let left = deadline.saturating_duration_since(Instant::now());
            let result = done_rx
                .recv_timeout(left)
                .unwrap_or_else(|_| "TIMEOUT".into());
            println!("BROWSER_RESULT {result}");
        }
    }

    struct Relay {
        offer: Option<String>,
        answer: Option<String>,
    }

    enum OffererCmd {
        Start(mpsc::Sender<String>),
        Answer(String, mpsc::Sender<String>),
    }

    fn offerer_thread(rx: mpsc::Receiver<OffererCmd>, max_msg: u32, buffer: usize) {
        let Ok(cmd) = rx.recv() else {
            return;
        };
        let OffererCmd::Start(reply) = cmd else {
            return;
        };
        let mut rtc = RtcConfig::new()
            .set_sctp_max_message_size(max_msg)
            .set_sctp_max_buffered_amount(buffer)
            .build(Instant::now());
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        tune(&socket);
        let addr = socket.local_addr().unwrap();
        rtc.add_local_candidate(Candidate::host(addr, "udp").unwrap())
            .expect("host candidate");
        let pending: SdpPendingOffer = {
            let mut api = rtc.sdp_api();
            let _cid = api.add_channel("mesh".into());
            match api.apply() {
                Some((offer, pending)) => {
                    let j = serde_json::to_string(&offer).unwrap();
                    eprintln!("NATIVE_OFFER mms={}", mms_of(&j));
                    let _ = reply.send(j);
                    pending
                }
                None => {
                    let _ = reply.send(r#"{"error":"no offer"}"#.into());
                    return;
                }
            }
        };
        let (body, areply) = match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(OffererCmd::Answer(body, areply)) => (body, areply),
            Ok(OffererCmd::Start(_)) => {
                eprintln!("native offerer: unexpected second start");
                return;
            }
            Err(e) => {
                eprintln!("native offerer: no answer ({e})");
                return;
            }
        };
        let answer: SdpAnswer = match serde_json::from_str(&body) {
            Ok(a) => a,
            Err(e) => {
                let _ = areply.send(format!(r#"{{"error":"answer json {e}"}}"#));
                return;
            }
        };
        eprintln!("NATIVE_GOT_ANSWER mms={}", mms_of(&body));
        if let Err(e) = rtc.sdp_api().accept_answer(pending, answer) {
            eprintln!("accept answer: {e:?}");
            let _ = areply.send(format!(r#"{{"error":"accept {e:?}"}}"#));
            return;
        }
        let _ = areply.send("ok".into());
        if let Err(e) = run(rtc, socket) {
            eprintln!("rtc exited: {e}");
        }
    }

    fn http(
        mut s: TcpStream,
        www: &PathBuf,
        done: &mpsc::Sender<String>,
        max_msg: u32,
        buffer: usize,
        offerer: &mpsc::Sender<OffererCmd>,
        relay: &Arc<Mutex<Relay>>,
    ) {
        let mut r = BufReader::new(s.try_clone().unwrap());
        let mut line = String::new();
        if r.read_line(&mut line).is_err() {
            return;
        }
        let mut parts = line.split_whitespace();
        let (method, path) = (
            parts.next().unwrap_or("").to_string(),
            parts.next().unwrap_or("/").to_string(),
        );
        eprintln!("HTTP {method} {path}");
        let mut len = 0usize;
        loop {
            let mut h = String::new();
            if r.read_line(&mut h).is_err() {
                return;
            }
            if h.trim().is_empty() {
                break;
            }
            if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                len = v.trim().parse().unwrap_or(0);
            }
        }
        let mut body = vec![0; len];
        if len > 0 && r.read_exact(&mut body).is_err() {
            return;
        }
        let (ctype, out): (&str, Vec<u8>) = match (method.as_str(), path.as_str()) {
            ("GET", p) => {
                let p = p.split('?').next().unwrap_or("/");
                if p == "/b2b/offer" || p == "/b2b/answer" {
                    let guard = relay.lock().unwrap();
                    let body = if p == "/b2b/offer" {
                        guard.offer.clone()
                    } else {
                        guard.answer.clone()
                    }
                    .unwrap_or_else(|| "{}".into());
                    ("application/json", body.into_bytes())
                } else {
                let p = if p == "/" { "/index.html" } else { p };
                let f = www.join(p.trim_start_matches('/'));
                let ct = if p.ends_with(".wasm") {
                    "application/wasm"
                } else if p.ends_with(".js") {
                    "text/javascript"
                } else {
                    "text/html"
                };
                (ct, std::fs::read(f).unwrap_or_default())
                }
            }
            ("POST", "/offer") => {
                let offer: SdpOffer = match serde_json::from_slice(&body) {
                    Ok(o) => o,
                    Err(e) => {
                        eprintln!("offer json: {e}");
                        return;
                    }
                };
                let offer_sdp = String::from_utf8_lossy(&body).to_string();
                eprintln!("OFFER mms={}", mms_of(&offer_sdp));
                let mut rtc = RtcConfig::new()
                    .set_sctp_max_message_size(max_msg)
                    .set_sctp_max_buffered_amount(buffer)
                    .build(Instant::now());
                let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
                tune(&socket);
                let addr = socket.local_addr().unwrap();
                rtc.add_local_candidate(Candidate::host(addr, "udp").unwrap())
                    .unwrap();
                let answer = match rtc.sdp_api().accept_offer(offer) {
                    Ok(a) => a,
                    Err(e) => {
                        eprintln!("accept offer: {e:?}");
                        return;
                    }
                };
                let j = serde_json::to_vec(&answer).unwrap();
                eprintln!("ANSWER mms={}", mms_of(&String::from_utf8_lossy(&j)));
                thread::spawn(move || {
                    if let Err(e) = run(rtc, socket) {
                        eprintln!("rtc exited: {e}");
                    }
                });
                ("application/json", j)
            }
            ("POST", "/native-offer") => {
                let (tx, rx) = mpsc::channel();
                if offerer.send(OffererCmd::Start(tx)).is_err() {
                    ("application/json", br#"{"error":"offerer down"}"#.to_vec())
                } else {
                    match rx.recv_timeout(Duration::from_secs(20)) {
                        Ok(j) => ("application/json", j.into_bytes()),
                        Err(_) => ("application/json", br#"{"error":"offerer timeout"}"#.to_vec()),
                    }
                }
            }
            ("POST", "/native-answer") => {
                let body = String::from_utf8_lossy(&body).into_owned();
                let (tx, rx) = mpsc::channel();
                if offerer.send(OffererCmd::Answer(body, tx)).is_err() {
                    ("application/json", br#"{"error":"offerer down"}"#.to_vec())
                } else {
                    match rx.recv_timeout(Duration::from_secs(20)) {
                        Ok(j) => ("text/plain", j.into_bytes()),
                        Err(_) => ("text/plain", br#"{"error":"answer timeout"}"#.to_vec()),
                    }
                }
            }
            ("POST", "/b2b/offer") => {
                relay.lock().unwrap().offer = Some(String::from_utf8_lossy(&body).into_owned());
                ("text/plain", b"ok".to_vec())
            }
            ("POST", "/b2b/answer") => {
                relay.lock().unwrap().answer = Some(String::from_utf8_lossy(&body).into_owned());
                ("text/plain", b"ok".to_vec())
            }
            ("POST", "/log") => {
                eprintln!("LOG {}", String::from_utf8_lossy(&body));
                ("text/plain", b"ok".to_vec())
            }
            ("POST", "/result") => {
                let _ = done.send(String::from_utf8_lossy(&body).into_owned());
                ("text/plain", b"ok".to_vec())
            }
            _ => ("text/plain", Vec::new()),
        };
        let _ = write!(
            s,
            "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
            out.len()
        );
        let _ = s.write_all(&out);
    }

    fn mms_of(sdp: &str) -> String {
        sdp.split("max-message-size:")
            .nth(1)
            .map(|x| x.chars().take_while(|c| c.is_ascii_digit()).collect())
            .unwrap_or_else(|| "-".into())
    }

    fn tune(sock: &UdpSocket) {
        sock.set_nonblocking(true).unwrap();
        let n: i32 = 8 * 1024 * 1024;
        unsafe {
            setsockopt(sock.as_raw_fd(), 1, 7, &n, 4);
            setsockopt(sock.as_raw_fd(), 1, 8, &n, 4);
        }
    }

    #[derive(Clone)]
    enum Job {
        Idle,
        ProbeDown { size: usize, stage: u8, since: Instant },
        BulkDown { next: u64, n: u64, size: usize, t0: Option<Instant> },
        ProbeUp { size: usize },
        BulkUp {
            got: u64,
            n: u64,
            size: usize,
            t0: Option<Instant>,
            ok: bool,
        },
    }

    struct State {
        ch: Option<ChannelId>,
        job: Job,
        out_text: Option<String>,
        payload: Vec<u8>,
        deadline: Instant,
    }

    fn run(mut rtc: Rtc, socket: UdpSocket) -> Result<(), String> {
        let mut buf = vec![0u8; 2000];
        let mut pending: Option<Transmit> = None;
        let mut st = State {
            ch: None,
            job: Job::Idle,
            out_text: None,
            payload: Vec::new(),
            deadline: Instant::now() + Duration::from_secs(200),
        };
        loop {
            if Instant::now() > st.deadline {
                return Err("rtc deadline".into());
            }
            let timeout = drain(&mut rtc, &socket, &mut pending, &mut st)?;
            // A WouldBlock transmit is still inside the drain. Do not mutate
            // str0m again until that packet has left and poll_output is finished.
            if pending.is_some() {
                wait(&socket, true, 5);
                continue;
            }
            if try_one_write(&mut rtc, &mut st)? {
                continue;
            }
            match socket.recv_from(&mut buf) {
                Ok((n, source)) => {
                    feed(&mut rtc, &socket, &buf[..n], source)?;
                    continue;
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(e) => return Err(e.to_string()),
            }
            let now = Instant::now();
            let job_hot = !matches!(st.job, Job::Idle) || st.out_text.is_some();
            if now >= timeout || (job_hot && timeout.saturating_duration_since(now) > Duration::from_millis(5))
            {
                if job_hot && now < timeout {
                    // Let SCTP acks move the buffer; don't sleep the full ICE timer.
                    wait(&socket, false, 5);
                    if let Ok((n, source)) = socket.recv_from(&mut buf) {
                        feed(&mut rtc, &socket, &buf[..n], source)?;
                        continue;
                    }
                }
                rtc.handle_input(Input::Timeout(Instant::now()))
                    .map_err(|e| e.to_string())?;
                continue;
            }
            let wait_ms = timeout
                .saturating_duration_since(now)
                .as_millis()
                .min(5_000) as i32;
            wait(&socket, false, wait_ms.max(1));
        }
    }

    fn feed(rtc: &mut Rtc, socket: &UdpSocket, bytes: &[u8], source: SocketAddr) -> Result<(), String> {
        rtc.handle_input(
            Input::Receive(
                Instant::now(),
                Receive {
                    proto: Protocol::Udp,
                    source,
                    destination: socket.local_addr().unwrap(),
                    contents: bytes.try_into().map_err(|_| "datagram parse".to_string())?,
                },
            ),
        )
        .map_err(|e| e.to_string())
    }

    fn drain(
        rtc: &mut Rtc,
        socket: &UdpSocket,
        pending: &mut Option<Transmit>,
        st: &mut State,
    ) -> Result<Instant, String> {
        loop {
            if let Some(t) = pending.take() {
                match socket.send_to(&t.contents, t.destination) {
                    Ok(_) => {}
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        *pending = Some(t);
                        return Ok(Instant::now());
                    }
                    Err(e) => return Err(e.to_string()),
                }
            }
            match rtc.poll_output().map_err(|e| e.to_string())? {
                Output::Timeout(t) => return Ok(t),
                Output::Transmit(t) => match socket.send_to(&t.contents, t.destination) {
                    Ok(_) => {}
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        *pending = Some(t);
                        return Ok(Instant::now());
                    }
                    Err(e) => return Err(e.to_string()),
                },
                Output::Event(e) => on_event(rtc, e, st),
            }
        }
    }

    fn on_event(rtc: &mut Rtc, e: Event, st: &mut State) {
        match e {
            Event::IceConnectionStateChange(s) => eprintln!("ICE {s:?}"),
            Event::Connected => eprintln!("CONNECTED"),
            Event::ChannelOpen(id, label) => {
                let cfg = rtc.channel(id).and_then(|c| c.config().cloned());
                eprintln!("CHANNEL_OPEN {label} {cfg:?}");
                st.ch = Some(id);
                st.out_text = Some(format!("cfg {cfg:?}"));
            }
            Event::ChannelClose(id) => {
                eprintln!("CHANNEL_CLOSE {id:?}");
                if st.ch == Some(id) {
                    st.ch = None;
                }
            }
            Event::ChannelData(d) => {
                if d.binary {
                    on_bin(st, &d.data);
                } else {
                    let cmd = String::from_utf8_lossy(&d.data).to_string();
                    eprintln!("CMD {cmd}");
                    on_cmd(st, &cmd);
                }
            }
            _ => {}
        }
    }

    fn on_cmd(st: &mut State, cmd: &str) {
        let w: Vec<&str> = cmd.split_whitespace().collect();
        if w.is_empty() {
            return;
        }
        match w[0] {
            "ping" => st.out_text = Some("pong".into()),
            "probe-down" => {
                let size: usize = w[1].parse().unwrap_or(0);
                st.payload.clear();
                st.job = Job::ProbeDown {
                    size,
                    stage: 0,
                    since: Instant::now(),
                };
            }
            "probe-up" => {
                let size: usize = w[1].parse().unwrap_or(0);
                st.job = Job::ProbeUp { size };
            }
            "probe-up-abort" => {
                let size = w.get(1).copied().unwrap_or("0");
                st.job = Job::Idle;
                st.out_text = Some(format!("probe-up {size} fail send"));
            }
            "bulk-down" => {
                let n: u64 = w[1].parse().unwrap_or(0);
                let size: usize = w[2].parse().unwrap_or(0);
                st.payload.resize(size, 0xA5);
                st.job = Job::BulkDown {
                    next: 0,
                    n,
                    size,
                    t0: None,
                };
            }
            "bulk-up" => {
                let n: u64 = w[1].parse().unwrap_or(0);
                let size: usize = w[2].parse().unwrap_or(0);
                st.job = Job::BulkUp {
                    got: 0,
                    n,
                    size,
                    t0: None,
                    ok: true,
                };
            }
            _ => eprintln!("unknown cmd {cmd}"),
        }
    }

    fn on_bin(st: &mut State, data: &[u8]) {
        let job = std::mem::replace(&mut st.job, Job::Idle);
        st.job = match job {
            Job::ProbeUp { size } => {
                let status = if data.len() == size { "ok" } else { "bad" };
                st.out_text = Some(format!("probe-up {size} {status} {}", data.len()));
                eprintln!("PROBE-UP {size} {status} len={}", data.len());
                Job::Idle
            }
            Job::BulkUp {
                mut got,
                n,
                size,
                mut t0,
                mut ok,
            } => {
                let seq = data.get(..8).map(|h| u64::from_le_bytes(h.try_into().unwrap()));
                ok &= seq == Some(got) && data.len() == size;
                if t0.is_none() {
                    t0 = Some(Instant::now());
                }
                got += 1;
                if got == n {
                    let ms = t0.unwrap().elapsed().as_secs_f64() * 1000.0;
                    let bytes = got * size as u64;
                    st.out_text = Some(format!("bulk-up {ms:.1} {ok} {bytes}"));
                    eprintln!("BULK-UP done ms={ms:.1} ok={ok} bytes={bytes}");
                    Job::Idle
                } else {
                    Job::BulkUp { got, n, size, t0, ok }
                }
            }
            other => {
                eprintln!("unexpected binary len={} during other job", data.len());
                other
            }
        };
    }

    /// One mutation, or false when nothing was written.
    fn try_one_write(rtc: &mut Rtc, st: &mut State) -> Result<bool, String> {
        let Some(id) = st.ch else {
            return Ok(false);
        };
        if let Some(text) = st.out_text.clone() {
            let wrote = write_text(rtc, id, &text)?;
            if wrote {
                eprintln!("TX {text}");
                st.out_text = None;
                return Ok(true);
            }
            return Ok(false);
        }
        let job = std::mem::replace(&mut st.job, Job::Idle);
        match job {
            Job::Idle => Ok(false),
            Job::ProbeUp { .. } | Job::BulkUp { .. } => {
                st.job = job;
                Ok(false)
            }
            Job::ProbeDown { size, stage, since } => {
                if stage == 0 {
                    if size > 16 * 1024 * 1024 {
                        st.out_text = Some(format!("probe-down {size} fail oversized"));
                        return Ok(false);
                    }
                    st.payload.resize(size, 0xA5);
                    if size >= 8 {
                        st.payload[..8].copy_from_slice(&0u64.to_le_bytes());
                    }
                    match write_bin(rtc, id, &st.payload) {
                        Ok(Some(true)) => {
                            eprintln!("PROBE-DOWN queued {size}");
                            st.job = Job::ProbeDown { size, stage: 1, since };
                            Ok(true)
                        }
                        Ok(Some(false)) => {
                            st.job = Job::ProbeDown { size, stage: 0, since };
                            if since.elapsed() > Duration::from_secs(2) {
                                st.out_text = Some(format!("probe-down {size} fail blocked"));
                                st.job = Job::Idle;
                            }
                            Ok(false)
                        }
                        Ok(None) => Ok(false),
                        Err(e) => {
                            eprintln!("PROBE-DOWN {size} err {e}");
                            st.out_text = Some(format!("probe-down {size} fail {e}"));
                            Ok(false)
                        }
                    }
                } else {
                    st.out_text = Some(format!("probe-down {size} ok"));
                    Ok(false)
                }
            }
            Job::BulkDown { mut next, n, size, mut t0 } => {
                if next == n {
                    let ms = t0.map(|t| t.elapsed().as_secs_f64() * 1000.0).unwrap_or(0.0);
                    st.out_text = Some(format!("bulk-down-done {ms:.1} {n}"));
                    eprintln!("BULK-DOWN done ms={ms:.1} n={n}");
                    return Ok(false);
                }
                if st.payload.len() != size {
                    st.payload.resize(size, 0xA5);
                }
                st.payload[..8].copy_from_slice(&next.to_le_bytes());
                match write_bin(rtc, id, &st.payload) {
                    Ok(Some(true)) => {
                        if t0.is_none() {
                            t0 = Some(Instant::now());
                        }
                        next += 1;
                        st.job = Job::BulkDown { next, n, size, t0 };
                        Ok(true)
                    }
                    Ok(Some(false)) | Ok(None) => {
                        st.job = Job::BulkDown { next, n, size, t0 };
                        Ok(false)
                    }
                    Err(e) => {
                        st.out_text = Some(format!("bulk-down-fail {e}"));
                        eprintln!("BULK-DOWN fail {e}");
                        Ok(false)
                    }
                }
            }
        }
    }

    fn write_text(rtc: &mut Rtc, id: ChannelId, text: &str) -> Result<bool, String> {
        let Some(mut c) = rtc.channel(id) else {
            return Ok(false);
        };
        c.write(false, text.as_bytes()).map_err(|e: RtcError| e.to_string())
    }

    fn write_bin(rtc: &mut Rtc, id: ChannelId, payload: &[u8]) -> Result<Option<bool>, String> {
        let Some(mut c) = rtc.channel(id) else {
            return Ok(None);
        };
        c.write(true, payload)
            .map(Some)
            .map_err(|e: RtcError| e.to_string())
    }

    fn wait(socket: &UdpSocket, write: bool, timeout_ms: i32) {
        let mut fd = PollFd {
            fd: socket.as_raw_fd(),
            events: if write { POLLIN | POLLOUT } else { POLLIN },
            revents: 0,
        };
        unsafe {
            poll(&mut fd, 1, timeout_ms);
        }
    }
}

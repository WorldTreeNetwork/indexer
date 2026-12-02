//! Native WebRTC. One `Rtc` per signalling session, owned by the peer task.
//!
//! Host candidates go in before the offer or answer is built. A STUN binding
//! runs only when welcome listed a server. The socket is non-blocking with a
//! reader thread; `Rtc` is never touched off this task.

use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context};
use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::channel::ChannelId;
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc, RtcConfig};
use tokio::sync::mpsc;

use super::Ev;
use crate::ids::ConnId;
use mesh_core::SessionId;

const SCTP_BUFFER: usize = 8 * 1024 * 1024;
const MAX_MESSAGE: u32 = 1_048_576;

pub enum RtcEvt {
    Open,
    Data(Vec<u8>),
    Closed,
    Ice(String),
}

enum Role {
    Offer,
    Answer,
}

pub struct Link {
    pub id: u64,
    pub remote: ConnId,
    pub session: [u8; 16],
    pub local_sdp: String,
    pub remote_sdp: String,
    pub sdp_sent: bool,
    pub channel: Option<ChannelId>,
    pub mesh: Option<SessionId>,
    pub born: Instant,
    rtc: Rtc,
    role: Role,
    pending: Option<SdpPendingOffer>,
    socket: Arc<UdpSocket>,
    stop: Arc<AtomicBool>,
    pending_tx: Option<(Vec<u8>, SocketAddr)>,
    queued: Vec<(SocketAddr, Vec<u8>)>,
    timeout: Option<Instant>,
    ice_out: Vec<String>,
    gathered: bool,
    /// Host address advertised beside loopback. The socket binds `0.0.0.0`,
    /// so `local_addr` is not a candidate and cannot be the ICE destination.
    lan: Option<Ipv4Addr>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Link {
    pub fn offer(
        id: u64,
        remote: ConnId,
        session: [u8; 16],
        stun: &[String],
        ev_tx: mpsc::UnboundedSender<Ev>,
    ) -> anyhow::Result<Self> {
        let (socket, candidates, lan) = prepare(stun)?;
        let stop = spawn_reader(id, Arc::clone(&socket), ev_tx);
        let mut rtc = rtc_config().build(Instant::now());
        for c in candidates {
            let _ = rtc.add_local_candidate(c);
        }
        let (sdp, pending) = {
            let mut api = rtc.sdp_api();
            api.add_channel("mesh".into());
            api.apply().context("no webrtc offer")?
        };
        let local_sdp = sdp.to_sdp_string();
        let mut link = Self::blank(id, remote, session, rtc, socket, stop, Role::Offer);
        link.lan = lan;
        link.local_sdp = local_sdp;
        link.pending = Some(pending);
        link.gathered = true;
        link.drain()?;
        Ok(link)
    }

    pub fn answer(
        id: u64,
        remote: ConnId,
        session: [u8; 16],
        stun: &[String],
        offer_sdp: &str,
        ev_tx: mpsc::UnboundedSender<Ev>,
    ) -> anyhow::Result<Self> {
        let (socket, candidates, lan) = prepare(stun)?;
        let stop = spawn_reader(id, Arc::clone(&socket), ev_tx);
        let mut rtc = rtc_config().build(Instant::now());
        for c in candidates {
            let _ = rtc.add_local_candidate(c);
        }
        let offer = SdpOffer::from_sdp_string(offer_sdp).map_err(|e| anyhow!("offer sdp: {e}"))?;
        let answer = rtc
            .sdp_api()
            .accept_offer(offer)
            .map_err(|e| anyhow!("accept offer: {e:?}"))?;
        let mut link = Self::blank(id, remote, session, rtc, socket, stop, Role::Answer);
        link.lan = lan;
        link.local_sdp = answer.to_sdp_string();
        link.remote_sdp = offer_sdp.to_string();
        link.sdp_sent = true;
        link.gathered = true;
        link.drain()?;
        Ok(link)
    }

    pub fn accept_answer(&mut self, sdp: &str) -> anyhow::Result<()> {
        let answer = SdpAnswer::from_sdp_string(sdp).map_err(|e| anyhow!("answer sdp: {e}"))?;
        let pending = self.pending.take().context("no pending offer")?;
        self.rtc
            .sdp_api()
            .accept_answer(pending, answer)
            .map_err(|e| anyhow!("accept answer: {e:?}"))?;
        self.remote_sdp = sdp.to_string();
        let _ = self.drain();
        Ok(())
    }

    pub fn add_ice(&mut self, cand: &str) -> anyhow::Result<()> {
        // The channel is already up on the candidates in the SDP. A later
        // trickle is a second copy (Chromium appends ufrag and network-cost)
        // or an address that lost the nomination. Adding it makes str0m
        // form a new pair and reset the SCTP channel.
        if self.channel.is_some() {
            return Ok(());
        }
        let line = cand.trim().strip_prefix("a=").unwrap_or(cand.trim());
        if line.is_empty() || !line.contains(' ') {
            return Ok(());
        }
        if self.remote_sdp.contains(line)
            || crate::candidate::candidate_in_sdp(&self.remote_sdp, line)
        {
            return Ok(());
        }
        let c = Candidate::from_sdp_string(line).map_err(|e| anyhow!("ice: {e}"))?;
        self.rtc.add_remote_candidate(c);
        let _ = self.drain();
        Ok(())
    }

    pub fn feed(&mut self, from: SocketAddr, bytes: &[u8]) -> anyhow::Result<Vec<RtcEvt>> {
        self.flush_pending()?;
        if self.pending_tx.is_some() {
            self.queued.push((from, bytes.to_vec()));
            return Ok(Vec::new());
        }
        self.ingest(from, bytes)
    }

    pub fn poll(&mut self) -> anyhow::Result<Vec<RtcEvt>> {
        self.flush_pending()?;
        if self.pending_tx.is_some() {
            return Ok(self.flush_ice());
        }
        let mut evs = Vec::new();
        if self.timeout.is_some_and(|t| Instant::now() >= t) {
            self.rtc
                .handle_input(Input::Timeout(Instant::now()))
                .map_err(|e| anyhow!("rtc timeout: {e:?}"))?;
            self.timeout = None;
            evs.extend(self.drain()?);
        }
        let queued = std::mem::take(&mut self.queued);
        for (from, bytes) in queued {
            evs.extend(self.ingest(from, &bytes)?);
            if self.pending_tx.is_some() {
                break;
            }
        }
        evs.extend(self.flush_ice());
        Ok(evs)
    }

    /// The offer SDP, once. An answer is sent by the caller from `local_sdp`.
    pub fn take_sdp(&mut self) -> Option<String> {
        if self.sdp_sent || !self.gathered || !matches!(self.role, Role::Offer) {
            return None;
        }
        if self.local_sdp.is_empty() {
            return None;
        }
        self.sdp_sent = true;
        Some(self.local_sdp.clone())
    }

    pub fn can_send(&mut self, limit: usize) -> bool {
        let Some(id) = self.channel else {
            return false;
        };
        let Some(mut ch) = self.rtc.channel(id) else {
            return false;
        };
        ch.buffered_amount().saturating_add(limit) <= SCTP_BUFFER
    }

    /// `Err` means the channel refused a message that was already pulled.
    pub fn write(&mut self, bytes: &[u8]) -> Result<Vec<RtcEvt>, ()> {
        let Some(id) = self.channel else {
            return Err(());
        };
        let accepted = {
            let Some(mut ch) = self.rtc.channel(id) else {
                return Err(());
            };
            match ch.write(true, bytes) {
                Ok(true) => true,
                Ok(false) | Err(_) => return Err(()),
            }
        };
        if !accepted {
            return Err(());
        }
        self.drain().map_err(|_| ())
    }

    fn blank(
        id: u64,
        remote: ConnId,
        session: [u8; 16],
        rtc: Rtc,
        socket: Arc<UdpSocket>,
        stop: Arc<AtomicBool>,
        role: Role,
    ) -> Self {
        Link {
            id,
            remote,
            session,
            local_sdp: String::new(),
            remote_sdp: String::new(),
            sdp_sent: false,
            channel: None,
            mesh: None,
            born: Instant::now(),
            rtc,
            role,
            pending: None,
            socket,
            stop,
            pending_tx: None,
            queued: Vec::new(),
            timeout: None,
            ice_out: Vec::new(),
            gathered: false,
            lan: None,
        }
    }

    /// `local_addr` on a `0.0.0.0` socket is not the address the peer sent to.
    /// str0m matches the datagram to a host candidate, so loopback stays
    /// `127.0.0.1` and any other source uses the LAN candidate.
    fn recv_destination(&self, from: SocketAddr) -> anyhow::Result<SocketAddr> {
        let bound = self.socket.local_addr().context("local addr")?;
        let ip = match bound.ip() {
            IpAddr::V4(v) if v.is_unspecified() => match from.ip() {
                IpAddr::V4(src) if src.is_loopback() => IpAddr::V4(Ipv4Addr::LOCALHOST),
                _ => self
                    .lan
                    .map(IpAddr::V4)
                    .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST)),
            },
            other => other,
        };
        Ok(SocketAddr::new(ip, bound.port()))
    }

    fn ingest(&mut self, from: SocketAddr, bytes: &[u8]) -> anyhow::Result<Vec<RtcEvt>> {
        let local = self.recv_destination(from)?;
        let recv = Receive::new(Protocol::Udp, from, local, bytes)
            .map_err(|e| anyhow!("datagram: {e}"))?;
        self.rtc
            .handle_input(Input::Receive(Instant::now(), recv))
            .map_err(|e| anyhow!("rtc input: {e:?}"))?;
        self.drain()
    }

    fn flush_pending(&mut self) -> anyhow::Result<()> {
        if let Some((bytes, dest)) = self.pending_tx.take() {
            match self.socket.send_to(&bytes, dest) {
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    self.pending_tx = Some((bytes, dest));
                }
                Err(e) => return Err(anyhow!(e)),
            }
        }
        Ok(())
    }

    fn drain(&mut self) -> anyhow::Result<Vec<RtcEvt>> {
        let mut evs = Vec::new();
        if self.pending_tx.is_some() {
            return Ok(evs);
        }
        loop {
            match self
                .rtc
                .poll_output()
                .map_err(|e| anyhow!("rtc poll: {e:?}"))?
            {
                Output::Timeout(t) => {
                    self.timeout = Some(t);
                    break;
                }
                Output::Transmit(t) => {
                    let bytes = t.contents.to_vec();
                    let dest = t.destination;
                    match self.socket.send_to(&bytes, dest) {
                        Ok(_) => {}
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            self.pending_tx = Some((bytes, dest));
                            break;
                        }
                        Err(e) => return Err(anyhow!(e)),
                    }
                }
                Output::Event(e) => {
                    if let Some(ev) = self.take_event(e) {
                        evs.push(ev);
                    }
                }
            }
        }
        Ok(evs)
    }

    fn take_event(&mut self, e: Event) -> Option<RtcEvt> {
        match e {
            Event::ChannelOpen(id, _) => {
                self.channel = Some(id);
                Some(RtcEvt::Open)
            }
            Event::ChannelData(d) if d.binary => Some(RtcEvt::Data(d.data)),
            Event::ChannelClose(_) => {
                tracing::debug!("webrtc channel close");
                Some(RtcEvt::Closed)
            }
            Event::Closed => {
                tracing::debug!("webrtc pc closed");
                Some(RtcEvt::Closed)
            }
            _ => None,
        }
    }

    fn flush_ice(&mut self) -> Vec<RtcEvt> {
        if !self.sdp_sent {
            return Vec::new();
        }
        self.ice_out.drain(..).map(RtcEvt::Ice).collect()
    }
}

fn rtc_config() -> RtcConfig {
    RtcConfig::new()
        .set_sctp_max_message_size(MAX_MESSAGE)
        .set_sctp_max_buffered_amount(SCTP_BUFFER)
}

fn prepare(stun: &[String]) -> anyhow::Result<(Arc<UdpSocket>, Vec<Candidate>, Option<Ipv4Addr>)> {
    let socket =
        UdpSocket::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0))).context("udp bind")?;
    let port = socket.local_addr().context("udp addr")?.port();
    let loopback = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let lan_addr = lan_ip();
    let lan = lan_addr.map(|ip| SocketAddr::from((ip, port)));
    let mut candidates = Vec::new();
    if let Ok(c) = Candidate::host(loopback, "udp") {
        candidates.push(c);
    }
    if let Some(addr) = lan {
        if let Ok(c) = Candidate::host(addr, "udp") {
            candidates.push(c);
        }
    }
    let base = lan.unwrap_or(loopback);
    if let Some(mapped) = stun_binding(&socket, stun) {
        if let Ok(c) = Candidate::server_reflexive(mapped, base, "udp") {
            candidates.push(c);
        }
    }
    socket.set_nonblocking(true).context("nonblocking")?;
    tune(&socket);
    Ok((Arc::new(socket), candidates, lan_addr))
}

fn spawn_reader(
    id: u64,
    socket: Arc<UdpSocket>,
    ev_tx: mpsc::UnboundedSender<Ev>,
) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 2000];
        while !flag.load(Ordering::Relaxed) {
            match socket.recv_from(&mut buf) {
                Ok((n, from)) => {
                    if ev_tx
                        .send(Ev::Udp {
                            link: id,
                            from,
                            bytes: buf[..n].to_vec(),
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(_) => break,
            }
        }
    });
    stop
}

fn lan_ip() -> Option<Ipv4Addr> {
    let s = UdpSocket::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0))).ok()?;
    s.connect(SocketAddr::from((Ipv4Addr::new(8, 8, 8, 8), 80)))
        .ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(v) if !v.is_unspecified() && !v.is_loopback() => Some(v),
        _ => None,
    }
}

/// One binding request to the first welcome STUN server that answers.
/// No packet is sent when the list is empty.
fn stun_binding(socket: &UdpSocket, stun: &[String]) -> Option<SocketAddr> {
    let server = stun.iter().find_map(|s| parse_stun(s))?;
    let mut txid = [0u8; 12];
    if getrandom::getrandom(&mut txid).is_err() {
        return None;
    }
    let mut req = [0u8; 20];
    req[0] = 0x00;
    req[1] = 0x01;
    req[4] = 0x21;
    req[5] = 0x12;
    req[6] = 0xA4;
    req[7] = 0x42;
    req[8..].copy_from_slice(&txid);
    socket.send_to(&req, server).ok()?;
    socket
        .set_read_timeout(Some(Duration::from_millis(200)))
        .ok()?;
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut buf = [0u8; 512];
    let mut mapped = None;
    while Instant::now() < deadline {
        match socket.recv_from(&mut buf) {
            Ok((n, _)) => {
                if let Some(addr) = parse_xor_mapped(&buf[..n], &txid) {
                    mapped = Some(addr);
                    break;
                }
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {}
            Err(_) => break,
        }
    }
    let _ = socket.set_read_timeout(None);
    mapped
}

fn parse_stun(s: &str) -> Option<SocketAddr> {
    let s = s.trim().strip_prefix("stun:")?;
    if let Ok(addr) = s.parse() {
        return Some(addr);
    }
    format!("{s}:3478").parse().ok()
}

fn parse_xor_mapped(buf: &[u8], txid: &[u8; 12]) -> Option<SocketAddr> {
    if buf.len() < 20 || buf[0] != 0x01 || buf[1] != 0x01 {
        return None;
    }
    if &buf[8..20] != txid {
        return None;
    }
    let mut i = 20;
    while i + 4 <= buf.len() {
        let typ = u16::from_be_bytes([buf[i], buf[i + 1]]);
        let len = u16::from_be_bytes([buf[i + 2], buf[i + 3]]) as usize;
        let val = i + 4;
        let next = val + len;
        if next > buf.len() {
            return None;
        }
        if typ == 0x0020 && len >= 8 {
            let family = buf[val + 1];
            let xport = u16::from_be_bytes([buf[val + 2], buf[val + 3]]);
            let port = xport ^ 0x2112;
            if family == 0x01 && len >= 8 {
                let raw =
                    u32::from_be_bytes([buf[val + 4], buf[val + 5], buf[val + 6], buf[val + 7]]);
                let ip = Ipv4Addr::from(raw ^ 0x2112_A442);
                return Some(SocketAddr::from((ip, port)));
            }
        }
        i = next + (4 - next % 4) % 4;
    }
    None
}

fn tune(sock: &UdpSocket) {
    let n: i32 = 4 * 1024 * 1024;
    let fd = std::os::fd::AsRawFd::as_raw_fd(sock);
    unsafe {
        setsockopt(fd, 1, 7, &n as *const i32 as *const u8, 4);
        setsockopt(fd, 1, 8, &n as *const i32 as *const u8, 4);
    }
}

extern "C" {
    fn setsockopt(fd: i32, level: i32, opt: i32, val: *const u8, len: u32) -> i32;
}

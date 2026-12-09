//! HTTP accept path.
//!
//! Flag off delegates to axum's `TcpListener` accept and wraps the peer
//! with `proxy_header = false`. Flag on keeps one accept task and a budget
//! of 128 sockets that are accepted but not yet handed to hyper. A trusted
//! peer's header is read on its own task inside that budget.

use std::future::Future;
use std::io::ErrorKind;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::Poll;

use anyhow::{anyhow, Context, Result};
use axum::extract::connect_info::Connected;
use axum::serve::{IncomingStream, Listener};
use axum::Router;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch, OwnedSemaphorePermit, Semaphore};
use tokio::task::{JoinError, JoinHandle, JoinSet};
use tokio::time::{Duration, Sleep};

use crate::client_addr::{ObservedPeer, TrustedProxies};
use crate::proxy_protocol::{
    note_refusal, read_proxy_header, Header, RefusalWindow, HEADER_TIMEOUT,
};

/// Sockets accepted but not yet handed to hyper, including a header read.
pub(crate) const ACCEPT_BUDGET: usize = 128;

/// First-head cap under `connection` scope. Counts the head only.
const FIRST_HEAD_MAX: usize = 8192;

struct Ready {
    stream: TcpStream,
    peer: ObservedPeer,
    _permit: OwnedSemaphorePermit,
}

/// Flag-off listener. `accept` is axum's, then the peer is wrapped.
///
/// `check_first_head` is `connection` scope with a non-empty trusted list.
/// The check runs when hyper first reads the socket, on that connection's
/// task, and only for a peer inside the trusted list.
pub(crate) struct DirectListener {
    inner: TcpListener,
    trusted: TrustedProxies,
    check_first_head: bool,
    refusals: Arc<Mutex<RefusalWindow>>,
}

impl DirectListener {
    pub(crate) fn new(inner: TcpListener, trusted: TrustedProxies, check_first_head: bool) -> Self {
        Self {
            inner,
            trusted,
            check_first_head,
            refusals: Arc::new(Mutex::new(RefusalWindow::default())),
        }
    }
}

impl Listener for DirectListener {
    type Io = ConnIo;
    type Addr = ObservedPeer;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        let (io, addr) = <TcpListener as Listener>::accept(&mut self.inner).await;
        let stream = if self.check_first_head && self.trusted.contains(addr.ip()) {
            ConnIo::checked(io, Arc::clone(&self.refusals))
        } else {
            ConnIo::plain(io)
        };
        (stream, ObservedPeer::new(addr, false))
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        Ok(ObservedPeer::new(self.inner.local_addr()?, false))
    }
}

/// Flag-on listener. `accept` waits for a connection the accept task already
/// finished with. A closed queue waits here; the accept task's return is
/// what fails the HTTP task.
pub(crate) struct QueueListener {
    rx: mpsc::Receiver<Ready>,
    local: SocketAddr,
}

impl Listener for QueueListener {
    type Io = TcpStream;
    type Addr = ObservedPeer;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.rx.recv().await {
            Some(ready) => (ready.stream, ready.peer),
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        Ok(ObservedPeer::new(self.local, false))
    }
}

impl Connected<IncomingStream<'_, DirectListener>> for ObservedPeer {
    fn connect_info(stream: IncomingStream<'_, DirectListener>) -> Self {
        stream.remote_addr().clone()
    }
}

impl Connected<IncomingStream<'_, QueueListener>> for ObservedPeer {
    fn connect_info(stream: IncomingStream<'_, QueueListener>) -> Self {
        stream.remote_addr().clone()
    }
}

/// When `accept` returns `Ok` (shutdown), `serve` is still awaited so
/// in-flight requests finish. An accept error does not wait.
pub(crate) async fn supervise(
    accept: impl Future<Output = Result<()>>,
    serve: impl Future<Output = Result<()>>,
) -> Result<()> {
    tokio::pin!(accept);
    tokio::pin!(serve);
    tokio::select! {
        result = &mut accept => {
            result?;
        }
        result = &mut serve => return result,
    }
    serve.await
}

pub(crate) fn accept_task_result(joined: Result<Result<()>, JoinError>) -> Result<()> {
    match joined {
        Ok(result) => result,
        Err(err) => Err(anyhow!("proxy accept task ended: {err}")),
    }
}

struct AbortOnDrop(Option<JoinHandle<Result<()>>>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            handle.abort();
        }
    }
}

pub(crate) async fn serve_proxied(
    listener: TcpListener,
    app: Router,
    trusted: TrustedProxies,
    stop: watch::Receiver<bool>,
) -> Result<()> {
    let local = listener.local_addr().context("proxy listener address")?;
    let (tx, rx) = mpsc::channel(ACCEPT_BUDGET);
    let queue = QueueListener { rx, local };
    let refusals = Arc::new(Mutex::new(RefusalWindow::default()));
    let stop_accept = stop.clone();
    let handle = tokio::spawn(async move {
        AcceptLoop {
            listener,
            tx,
            trusted,
            stop: stop_accept,
            refusals,
            budget: Arc::new(Semaphore::new(ACCEPT_BUDGET)),
            headers: JoinSet::new(),
            dead_tx: None,
            dead_rx: None,
        }
        .run()
        .await
    });
    let mut stop_serve = stop;
    let serve = async move {
        axum::serve(
            queue,
            app.into_make_service_with_connect_info::<ObservedPeer>(),
        )
        .with_graceful_shutdown(async move {
            let _ = stop_serve.wait_for(|flag| *flag).await;
        })
        .await
        .map_err(|err| anyhow!("HTTP serve ended: {err}"))
    };
    let accept = async move {
        let mut guard = AbortOnDrop(Some(handle));
        let joined = guard.0.as_mut().expect("accept task").await;
        guard.0.take();
        accept_task_result(joined)
    };
    supervise(accept, serve).await
}

struct AcceptLoop {
    listener: TcpListener,
    tx: mpsc::Sender<Ready>,
    trusted: TrustedProxies,
    stop: watch::Receiver<bool>,
    refusals: Arc<Mutex<RefusalWindow>>,
    budget: Arc<Semaphore>,
    headers: JoinSet<()>,
    dead_tx: Option<mpsc::UnboundedSender<()>>,
    dead_rx: Option<mpsc::UnboundedReceiver<()>>,
}

impl AcceptLoop {
    async fn run(mut self) -> Result<()> {
        let (dead_tx, dead_rx) = mpsc::unbounded_channel();
        self.dead_tx = Some(dead_tx);
        self.dead_rx = Some(dead_rx);
        let budget = Arc::clone(&self.budget);
        loop {
            self.reap();
            let wake = tokio::select! {
                biased;
                _ = self.stop.wait_for(|flag| *flag) => Wake::Stop,
                _ = recv_dead(self.dead_rx.as_mut().expect("dead channel")) => Wake::Dead,
                permit = budget.clone().acquire_owned() => Wake::Permit(permit),
            };
            match wake {
                Wake::Stop => return self.shutdown(),
                Wake::Dead => return self.finish_dead(),
                Wake::Permit(Ok(permit)) => match self.accept_one(permit).await {
                    Ok(true) => {}
                    Ok(false) => return self.shutdown(),
                    Err(err) => return self.fail(err),
                },
                Wake::Permit(Err(_)) => {
                    return self.fail(anyhow!("proxy accept budget closed"));
                }
            }
        }
    }

    fn reap(&mut self) {
        while let Some(joined) = self.headers.try_join_next() {
            if let Err(err) = joined {
                if !err.is_cancelled() {
                    tracing::error!("proxy header task ended: {err}");
                }
            }
        }
    }

    fn shutdown(&mut self) -> Result<()> {
        self.headers.abort_all();
        Ok(())
    }

    fn fail(&mut self, err: anyhow::Error) -> Result<()> {
        self.headers.abort_all();
        Err(err)
    }

    fn finish_dead(&mut self) -> Result<()> {
        if *self.stop.borrow() {
            self.shutdown()
        } else {
            self.fail(anyhow!("proxy accept queue closed"))
        }
    }

    fn queue_closed(&self) -> Result<bool> {
        if *self.stop.borrow() {
            Ok(false)
        } else {
            Err(anyhow!("proxy accept queue closed"))
        }
    }

    async fn accept_one(&mut self, permit: OwnedSemaphorePermit) -> Result<bool> {
        let wake = tokio::select! {
            biased;
            _ = self.stop.wait_for(|flag| *flag) => AcceptWake::Stop,
            _ = recv_dead(self.dead_rx.as_mut().expect("dead channel")) => AcceptWake::Dead,
            accepted = TcpListener::accept(&self.listener) => AcceptWake::Accepted(accepted),
        };
        let accepted = match wake {
            AcceptWake::Stop => return Ok(false),
            AcceptWake::Dead => return self.queue_closed(),
            AcceptWake::Accepted(accepted) => accepted,
        };
        let (stream, addr) = match accepted {
            Ok(pair) => pair,
            Err(err) if is_connection_error(&err) => return Ok(true),
            Err(err) => {
                tracing::error!("accept error: {err}");
                tokio::select! {
                    biased;
                    _ = self.stop.wait_for(|flag| *flag) => return Ok(false),
                    _ = tokio::time::sleep(Duration::from_secs(1)) => return Ok(true),
                }
            }
        };
        if *self.stop.borrow() {
            return Ok(false);
        }
        if !self.trusted.contains(addr.ip()) {
            return self
                .enqueue(Ready {
                    stream,
                    peer: ObservedPeer::new(addr, false),
                    _permit: permit,
                })
                .await;
        }
        self.spawn_header(stream, addr, permit);
        Ok(true)
    }

    fn spawn_header(&mut self, stream: TcpStream, addr: SocketAddr, permit: OwnedSemaphorePermit) {
        let tx = self.tx.clone();
        let stop = self.stop.clone();
        let refusals = Arc::clone(&self.refusals);
        let dead = self.dead_tx.clone().expect("dead channel");
        self.headers.spawn(async move {
            match read_proxy_header(&stream, HEADER_TIMEOUT).await {
                Ok(header) => {
                    let peer = match header {
                        Header::Tcp { ip, port } => {
                            ObservedPeer::new(SocketAddr::new(ip, port), true)
                        }
                        Header::NoAddress => ObservedPeer::new(addr, true),
                    };
                    if tx
                        .send(Ready {
                            stream,
                            peer,
                            _permit: permit,
                        })
                        .await
                        .is_err()
                        && !*stop.borrow()
                    {
                        let _ = dead.send(());
                    }
                }
                Err(_) => record_refusal(&refusals),
            }
        });
    }

    async fn enqueue(&mut self, ready: Ready) -> Result<bool> {
        let wake = tokio::select! {
            biased;
            _ = self.stop.wait_for(|flag| *flag) => SendWake::Stop,
            _ = recv_dead(self.dead_rx.as_mut().expect("dead channel")) => SendWake::Dead,
            sent = self.tx.send(ready) => SendWake::Sent(sent),
        };
        match wake {
            SendWake::Stop => Ok(false),
            SendWake::Dead => self.queue_closed(),
            SendWake::Sent(Ok(())) => Ok(true),
            SendWake::Sent(Err(_)) => self.queue_closed(),
        }
    }
}

enum AcceptWake {
    Stop,
    Dead,
    Accepted(std::io::Result<(TcpStream, SocketAddr)>),
}

enum SendWake {
    Stop,
    Dead,
    Sent(Result<(), mpsc::error::SendError<Ready>>),
}

enum Wake {
    Stop,
    Dead,
    Permit(Result<OwnedSemaphorePermit, tokio::sync::AcquireError>),
}

async fn recv_dead(rx: &mut mpsc::UnboundedReceiver<()>) {
    let _ = rx.recv().await;
}

fn record_refusal(refusals: &Mutex<RefusalWindow>) {
    if let Some(count) = note_window(refusals) {
        tracing::warn!(refusals = count, "proxy protocol header refused");
    }
}

fn record_head_refusal(refusals: &Mutex<RefusalWindow>) {
    if let Some(count) = note_window(refusals) {
        tracing::warn!(refusals = count, "forwarded-for first head refused");
    }
}

fn note_window(refusals: &Mutex<RefusalWindow>) -> Option<u64> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0);
    let mut window = refusals.lock().unwrap_or_else(|err| err.into_inner());
    note_refusal(&mut window, now)
}

/// Bytes hyper will read. `Check` validates the first head before any of
/// them are delivered. A refusal returns an error and drops later writes,
/// so the client gets no HTTP response.
pub(crate) struct ConnIo {
    inner: TcpStream,
    prefix: Vec<u8>,
    head: Vec<u8>,
    mode: IoMode,
    deadline: Option<Pin<Box<Sleep>>>,
    refusals: Option<Arc<Mutex<RefusalWindow>>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum IoMode {
    Check,
    Pass,
    Closed,
}

enum HeadScan {
    NeedMore,
    Done,
    Bad,
}

impl ConnIo {
    fn plain(inner: TcpStream) -> Self {
        Self {
            inner,
            prefix: Vec::new(),
            head: Vec::new(),
            mode: IoMode::Pass,
            deadline: None,
            refusals: None,
        }
    }

    fn checked(inner: TcpStream, refusals: Arc<Mutex<RefusalWindow>>) -> Self {
        Self::checked_for(inner, refusals, HEADER_TIMEOUT)
    }

    fn checked_for(
        inner: TcpStream,
        refusals: Arc<Mutex<RefusalWindow>>,
        timeout: Duration,
    ) -> Self {
        Self {
            inner,
            prefix: Vec::new(),
            head: Vec::new(),
            mode: IoMode::Check,
            deadline: Some(Box::pin(tokio::time::sleep(timeout))),
            refusals: Some(refusals),
        }
    }

    fn refuse(&mut self) {
        self.mode = IoMode::Closed;
        self.deadline = None;
        self.head.clear();
        self.prefix.clear();
        if let Some(refusals) = self.refusals.as_ref() {
            record_head_refusal(refusals);
        }
    }
}

/// `Done` means `buf` begins with one CRLF head of at most [`FIRST_HEAD_MAX`]
/// bytes and may continue with body bytes, which the caller replays.
/// A head that begins with `\r\n` is `Bad`: hyper would skip that empty
/// line and parse a later request this read did not check.
fn scan_first_head(buf: &[u8]) -> HeadScan {
    if buf.len() >= 2 && buf[0] == b'\r' && buf[1] == b'\n' {
        return HeadScan::Bad;
    }
    let mut i = 0;
    while i < buf.len() && i < FIRST_HEAD_MAX {
        if buf[i] == b'\n' {
            return HeadScan::Bad;
        }
        if buf[i] != b'\r' {
            i += 1;
            continue;
        }
        if i + 1 >= buf.len() {
            return if buf.len() >= FIRST_HEAD_MAX {
                HeadScan::Bad
            } else {
                HeadScan::NeedMore
            };
        }
        if buf[i + 1] != b'\n' {
            return HeadScan::Bad;
        }
        if i + 2 >= buf.len() {
            return if buf.len() >= FIRST_HEAD_MAX {
                HeadScan::Bad
            } else {
                HeadScan::NeedMore
            };
        }
        if buf[i + 2] != b'\r' {
            i += 2;
            continue;
        }
        if i + 3 >= buf.len() {
            return if buf.len() >= FIRST_HEAD_MAX {
                HeadScan::Bad
            } else {
                HeadScan::NeedMore
            };
        }
        if buf[i + 3] != b'\n' {
            return HeadScan::Bad;
        }
        return if i + 4 <= FIRST_HEAD_MAX {
            HeadScan::Done
        } else {
            HeadScan::Bad
        };
    }
    if buf.len() >= FIRST_HEAD_MAX {
        HeadScan::Bad
    } else {
        HeadScan::NeedMore
    }
}

impl AsyncRead for ConnIo {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        loop {
            if self.mode == IoMode::Closed {
                return Poll::Ready(Err(std::io::Error::new(
                    ErrorKind::ConnectionAborted,
                    "first head refused",
                )));
            }
            if self.mode == IoMode::Pass {
                if !self.prefix.is_empty() {
                    let n = buf.remaining().min(self.prefix.len());
                    buf.put_slice(&self.prefix[..n]);
                    self.prefix.drain(..n);
                    return Poll::Ready(Ok(()));
                }
                return Pin::new(&mut self.inner).poll_read(cx, buf);
            }
            if let Some(deadline) = self.deadline.as_mut() {
                if deadline.as_mut().poll(cx).is_ready() {
                    self.refuse();
                    return Poll::Ready(Err(std::io::Error::new(
                        ErrorKind::TimedOut,
                        "first head timed out",
                    )));
                }
            }
            let mut tmp = [0u8; 2048];
            let mut read = ReadBuf::new(&mut tmp);
            match Pin::new(&mut self.inner).poll_read(cx, &mut read) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Err(err)) => {
                    self.refuse();
                    return Poll::Ready(Err(err));
                }
                Poll::Ready(Ok(())) => {
                    let filled = read.filled();
                    if filled.is_empty() {
                        self.refuse();
                        return Poll::Ready(Err(std::io::Error::new(
                            ErrorKind::UnexpectedEof,
                            "first head closed",
                        )));
                    }
                    self.head.extend_from_slice(filled);
                    match scan_first_head(&self.head) {
                        HeadScan::NeedMore => {}
                        HeadScan::Bad => {
                            self.refuse();
                            return Poll::Ready(Err(std::io::Error::new(
                                ErrorKind::InvalidData,
                                "first head refused",
                            )));
                        }
                        HeadScan::Done => {
                            self.prefix = std::mem::take(&mut self.head);
                            self.mode = IoMode::Pass;
                            self.deadline = None;
                        }
                    }
                }
            }
        }
    }
}

impl AsyncWrite for ConnIo {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        if self.mode == IoMode::Closed {
            return Poll::Ready(Err(std::io::Error::new(
                ErrorKind::BrokenPipe,
                "first head refused",
            )));
        }
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> Poll<std::io::Result<()>> {
        if self.mode == IoMode::Closed {
            return Poll::Ready(Err(std::io::Error::new(
                ErrorKind::BrokenPipe,
                "first head refused",
            )));
        }
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> Poll<std::io::Result<()>> {
        if self.mode == IoMode::Closed {
            return Poll::Ready(Err(std::io::Error::new(
                ErrorKind::BrokenPipe,
                "first head refused",
            )));
        }
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

fn is_connection_error(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        ErrorKind::ConnectionRefused | ErrorKind::ConnectionAborted | ErrorKind::ConnectionReset
    )
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use super::*;

    async fn panic_accept() -> Result<()> {
        panic!("accept panic");
    }

    #[tokio::test]
    async fn accept_error_fails_while_serve_is_pending() {
        let result = tokio::time::timeout(
            Duration::from_secs(2),
            supervise(
                async { Err(anyhow!("accept down")) },
                std::future::pending(),
            ),
        )
        .await
        .expect("serve stayed pending");
        let err = result.unwrap_err();
        assert!(err.to_string().contains("accept down"), "{err}");
    }

    #[tokio::test]
    async fn shutdown_waits_for_the_serve_future() {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let started = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&started);
        let serve = async move {
            flag.store(true, Ordering::SeqCst);
            rx.await.map_err(|_| anyhow!("serve dropped"))?;
            Ok(())
        };
        let task = tokio::spawn(supervise(async { Ok(()) }, serve));
        while !started.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
        assert!(!task.is_finished(), "shutdown must keep the serve future");
        tx.send(()).unwrap();
        task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn a_panicked_accept_task_fails_the_http_task() {
        let handle = tokio::spawn(panic_accept());
        let err = accept_task_result(handle.await).unwrap_err();
        assert!(err.to_string().contains("proxy accept task ended"), "{err}");
    }

    #[test]
    fn first_head_scan_matches_the_framing_rule() {
        let ok = b"GET /announce HTTP/1.1\r\nHost: x\r\n\r\n";
        assert!(matches!(scan_first_head(ok), HeadScan::Done));
        let mut with_body = ok.to_vec();
        with_body.extend_from_slice(&[b'\n'; 100]);
        assert!(
            matches!(scan_first_head(&with_body), HeadScan::Done),
            "bytes past the terminator are body, not a second head"
        );
        assert!(matches!(scan_first_head(b"GET"), HeadScan::NeedMore));
        assert!(matches!(scan_first_head(b"\r"), HeadScan::NeedMore));
        assert!(matches!(
            scan_first_head(b"GET / HTTP/1.1\nHost: x\r\n\r\n"),
            HeadScan::Bad
        ));
        assert!(matches!(
            scan_first_head(b"GET / HTTP/1.1\r\nHost: x\rX\r\n\r\n"),
            HeadScan::Bad
        ));
        assert!(matches!(scan_first_head(b"\r\n\r\n"), HeadScan::Bad));
        assert!(matches!(
            scan_first_head(b"\r\nGET / HTTP/1.1\r\nHost: x\r\n\r\n"),
            HeadScan::Bad
        ));
        let bare = b"GET /announce?info_hash=aa&peer_id=bb&port=1111 HTTP/1.1\r\nHost: x\r\nX-Pad: a\nX-Forwarded-For: 203.0.113.66\n\n";
        assert!(matches!(scan_first_head(bare), HeadScan::Bad));
        assert!(matches!(
            scan_first_head(&vec![b'A'; FIRST_HEAD_MAX]),
            HeadScan::Bad
        ));
        assert!(matches!(
            scan_first_head(&vec![b'A'; FIRST_HEAD_MAX - 1]),
            HeadScan::NeedMore
        ));
        let mut exact = vec![b'A'; FIRST_HEAD_MAX - 4];
        exact.extend_from_slice(b"\r\n\r\n");
        assert_eq!(exact.len(), FIRST_HEAD_MAX);
        assert!(matches!(scan_first_head(&exact), HeadScan::Done));
        let mut over = vec![b'A'; FIRST_HEAD_MAX - 3];
        over.extend_from_slice(b"\r\n\r\n");
        assert!(matches!(scan_first_head(&over), HeadScan::Bad));
    }

    #[tokio::test]
    async fn an_unfinished_first_head_times_out() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (client, accepted) = tokio::join!(TcpStream::connect(addr), listener.accept());
        let _client = client.unwrap();
        let (server, _) = accepted.unwrap();
        let refusals = Arc::new(Mutex::new(RefusalWindow::default()));
        let mut io = ConnIo::checked_for(server, Arc::clone(&refusals), Duration::from_millis(50));
        let mut buf = [0u8; 8];
        use tokio::io::AsyncReadExt;
        let err = io.read(&mut buf).await.unwrap_err();
        assert_eq!(err.kind(), ErrorKind::TimedOut, "{err}");
        let again = {
            let mut window = refusals.lock().unwrap();
            note_refusal(&mut window, 0)
        };
        assert!(again.is_none(), "the timeout already logged this second");
    }
}

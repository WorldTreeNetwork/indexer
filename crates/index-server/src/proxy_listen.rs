//! HTTP accept path.
//!
//! Flag off delegates to axum's `TcpListener` accept and wraps the peer
//! with `proxy_header = false`. Flag on keeps one accept task and a budget
//! of 128 sockets that are accepted but not yet handed to hyper. A trusted
//! peer's header is read on its own task inside that budget.

use std::future::Future;
use std::io::ErrorKind;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, Context, Result};
use axum::extract::connect_info::Connected;
use axum::serve::{IncomingStream, Listener};
use axum::Router;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch, OwnedSemaphorePermit, Semaphore};
use tokio::task::{JoinError, JoinHandle, JoinSet};
use tokio::time::Duration;

use crate::client_addr::{ObservedPeer, TrustedProxies};
use crate::proxy_protocol::{
    note_refusal, read_proxy_header, Header, RefusalWindow, HEADER_TIMEOUT,
};

/// Sockets accepted but not yet handed to hyper, including a header read.
pub(crate) const ACCEPT_BUDGET: usize = 128;

struct Ready {
    stream: TcpStream,
    peer: ObservedPeer,
    _permit: OwnedSemaphorePermit,
}

/// Flag-off listener. `accept` is axum's, then the peer is wrapped.
pub(crate) struct DirectListener {
    inner: TcpListener,
}

impl DirectListener {
    pub(crate) fn new(inner: TcpListener) -> Self {
        Self { inner }
    }
}

impl Listener for DirectListener {
    type Io = TcpStream;
    type Addr = ObservedPeer;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        let (io, addr) = <TcpListener as Listener>::accept(&mut self.inner).await;
        (
            io,
            ObservedPeer {
                socket: addr,
                proxy_header: false,
            },
        )
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        Ok(ObservedPeer {
            socket: self.inner.local_addr()?,
            proxy_header: false,
        })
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
        Ok(ObservedPeer {
            socket: self.local,
            proxy_header: false,
        })
    }
}

impl Connected<IncomingStream<'_, DirectListener>> for ObservedPeer {
    fn connect_info(stream: IncomingStream<'_, DirectListener>) -> Self {
        *stream.remote_addr()
    }
}

impl Connected<IncomingStream<'_, QueueListener>> for ObservedPeer {
    fn connect_info(stream: IncomingStream<'_, QueueListener>) -> Self {
        *stream.remote_addr()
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
                    peer: ObservedPeer {
                        socket: addr,
                        proxy_header: false,
                    },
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
                        Header::Tcp { ip, port } => ObservedPeer {
                            socket: SocketAddr::new(ip, port),
                            proxy_header: true,
                        },
                        Header::NoAddress => ObservedPeer {
                            socket: addr,
                            proxy_header: true,
                        },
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
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0);
    let count = {
        let mut window = refusals.lock().unwrap_or_else(|err| err.into_inner());
        note_refusal(&mut window, now)
    };
    if let Some(count) = count {
        tracing::warn!(refusals = count, "proxy protocol header refused");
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
}

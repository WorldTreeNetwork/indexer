//! Native mesh peer. One current-thread runtime owns every `Rtc`.

use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::{anyhow, Context};
use clap::Parser;
use index_format::VerifyingKey;
use mesh_transport::native::{self, Opts};
use tokio::runtime::Builder;
use tokio::sync::watch;
use tokio::task::LocalSet;

#[derive(Parser, Debug)]
#[command(name = "mesh-peer", about = "Native mesh peer for the index server")]
struct Args {
    /// `http://host:port` of index-server. Signalling is `ws://` on `/mesh/v1`.
    #[arg(long)]
    server: String,
    /// Publisher Ed25519 public key, 64 lowercase hex digits.
    #[arg(long)]
    publisher_key: String,
    /// `all` wants every chunk at Urgent, so the HTTP seed runs for chunks no peer has.
    #[arg(long)]
    want: Option<String>,
    /// `offer` (default) or `answer`. `answer` never sends an offer.
    #[arg(long, default_value = "offer")]
    dial: String,
    /// Serve the demo directory on `--demo-http` when set.
    #[arg(long)]
    demo_dir: Option<PathBuf>,
    #[arg(long, default_value = "127.0.0.1:8081")]
    demo_http: SocketAddr,
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    let args = Args::parse();
    if let Some(dir) = &args.demo_dir {
        serve_demo(dir.clone(), args.demo_http);
    }
    let key = parse_key(&args.publisher_key)?;
    let offer = args.dial != "answer";
    let want_all = args.want.as_deref() == Some("all");
    let rt = Builder::new_current_thread()
        .enable_all()
        .build()
        .context("runtime")?;
    let local = LocalSet::new();
    rt.block_on(local.run_until(async move {
        let (tx, rx) = watch::channel(false);
        tokio::spawn(async move {
            let _ = tokio::signal::ctrl_c().await;
            let _ = tx.send(true);
        });
        let opts = Opts {
            server: args.server,
            key,
            offer,
            hold: None,
            want_background: Vec::new(),
            want_urgent: Vec::new(),
            want_all_urgent: want_all,
            live: None,
        };
        let report = native::run(opts, rx).await?;
        tracing::info!(
            chunks_up = report.chunks_up,
            chunks_down = report.chunks_down,
            held = report.held.len(),
            "mesh peer stopped"
        );
        Ok(())
    }))
}

fn parse_key(s: &str) -> anyhow::Result<VerifyingKey> {
    let bytes = mesh_transport::ids::decode::<32>(s.trim())
        .ok_or_else(|| anyhow!("publisher key must be 64 lowercase hex digits"))?;
    VerifyingKey::from_bytes(&bytes).map_err(|e| anyhow!("publisher key: {e}"))
}

fn serve_demo(dir: PathBuf, addr: SocketAddr) {
    std::thread::spawn(move || {
        let Ok(listener) = std::net::TcpListener::bind(addr) else {
            return;
        };
        tracing::info!(%addr, "demo http");
        for conn in listener.incoming() {
            let Ok(mut stream) = conn else { continue };
            let dir = dir.clone();
            std::thread::spawn(move || {
                let _ = write_file(&mut stream, &dir);
            });
        }
    });
}

fn write_file(stream: &mut std::net::TcpStream, dir: &std::path::Path) -> std::io::Result<()> {
    use std::io::{Read, Write};
    let mut buf = [0u8; 2048];
    let n = stream.read(&mut buf)?;
    let req = String::from_utf8_lossy(&buf[..n]);
    let path = req.split_whitespace().nth(1).unwrap_or("/");
    let rel = path.split('?').next().unwrap_or("/");
    let rel = if rel == "/" { "index.html" } else { rel.trim_start_matches('/') };
    let file = dir.join(rel);
    let body = std::fs::read(&file).unwrap_or_default();
    let ctype = if rel.ends_with(".wasm") {
        "application/wasm"
    } else if rel.ends_with(".js") {
        "text/javascript"
    } else {
        "text/html"
    };
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(&body)?;
    Ok(())
}

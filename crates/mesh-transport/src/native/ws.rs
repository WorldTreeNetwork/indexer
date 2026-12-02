//! WebSocket client for `GET /mesh/v1`. Text frames only. No TLS in this peer.

use anyhow::{anyhow, Context};
use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{protocol::WebSocketConfig, Message},
};

use super::Ev;

pub enum Out {
    Text(String),
    #[allow(dead_code)]
    Pong(Vec<u8>),
}

/// `http://host:port` becomes `ws://host:port/mesh/v1`. `https` is rejected:
/// this binary has no TLS, and a public page would use `wss` behind a proxy.
pub fn mesh_url(server: &str) -> anyhow::Result<String> {
    let base = server.trim().trim_end_matches('/');
    if base.starts_with("https://") || base.starts_with("wss://") {
        return Err(anyhow!(
            "this peer speaks ws://; https signalling needs a reverse proxy"
        ));
    }
    if let Some(rest) = base.strip_prefix("http://") {
        return Ok(format!("ws://{rest}/mesh/v1"));
    }
    if let Some(rest) = base.strip_prefix("ws://") {
        if rest.ends_with("/mesh/v1") {
            return Ok(base.to_string());
        }
        return Ok(format!("ws://{rest}/mesh/v1"));
    }
    Err(anyhow!("server url must start with http://"))
}

pub async fn run(
    url: String,
    ev: mpsc::UnboundedSender<Ev>,
    mut out_rx: mpsc::UnboundedReceiver<Out>,
) -> anyhow::Result<()> {
    let config = WebSocketConfig::default()
        .max_message_size(Some(65536))
        .max_frame_size(Some(65536));
    let (mut ws, _) = connect_async_with_config(&url, Some(config), false)
        .await
        .with_context(|| format!("signalling connect {url}"))?;
    loop {
        tokio::select! {
            biased;
            out = out_rx.recv() => {
                match out {
                    Some(Out::Text(t)) => {
                        ws.send(Message::Text(t.into())).await.context("signalling send")?;
                    }
                    Some(Out::Pong(p)) => {
                        ws.send(Message::Pong(p.into())).await.context("pong")?;
                    }
                    None => return Ok(()),
                }
            }
            msg = ws.next() => {
                match msg {
                    Some(Ok(Message::Text(t))) => {
                        if ev.send(Ev::Sig(t.to_string())).is_err() {
                            return Ok(());
                        }
                    }
                    Some(Ok(Message::Ping(p))) => {
                        ws.send(Message::Pong(p)).await.context("pong")?;
                    }
                    Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(Message::Frame(_))) => {}
                    Some(Ok(Message::Binary(_))) | Some(Ok(Message::Close(_))) | None => {
                        return Err(anyhow!("signalling closed"));
                    }
                    Some(Err(e)) => return Err(anyhow!("signalling: {e}")),
                }
            }
        }
    }
}

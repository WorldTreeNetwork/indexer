//! `GET /mesh/v1` against a running index-server.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use index_format::Entry;
use index_server::testing::{synthetic_records, test_key, Fixture};
use index_server::{start, Config};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{protocol::WebSocketConfig, Message},
};

fn live(records: Vec<index_format::Record>) -> Vec<Entry> {
    records.into_iter().map(Entry::Live).collect()
}

#[tokio::test]
async fn welcome_then_swarm_for_the_served_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let key = test_key(9);
    let fixture = Fixture::create(
        dir.path(),
        key.clone(),
        16 * 1024,
        1000,
        live(synthetic_records(40)),
    )
    .unwrap();
    let server = start(Config::new(dir.path(), key.verifying_key()))
        .await
        .unwrap();
    let url = format!("ws://{}/mesh/v1", server.http_addr());
    let config = WebSocketConfig::default()
        .max_message_size(Some(65536))
        .max_frame_size(Some(65536));
    let (mut ws, _) = connect_async_with_config(&url, Some(config), false)
        .await
        .unwrap();
    let welcome = next_text(&mut ws).await;
    let welcome: serde_json::Value = serde_json::from_str(&welcome).unwrap();
    assert_eq!(welcome["t"], "welcome");
    assert_eq!(welcome["id"].as_str().unwrap().len(), 32);
    assert!(welcome["stun"].as_array().unwrap().is_empty());

    let join = serde_json::json!({
        "t": "join",
        "manifests": [mesh_transport::ids::encode(&fixture.signed.id())],
        "transports": ["webrtc", "other"],
    });
    ws.send(Message::Text(join.to_string().into())).await.unwrap();
    let swarm = next_text(&mut ws).await;
    let swarm: serde_json::Value = serde_json::from_str(&swarm).unwrap();
    assert_eq!(swarm["t"], "swarm");
    assert_eq!(
        swarm["manifest"].as_str().unwrap(),
        mesh_transport::ids::encode(&fixture.signed.id())
    );
    assert!(swarm["peers"].as_array().unwrap().is_empty());
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn mesh_disable_is_404() {
    let dir = tempfile::tempdir().unwrap();
    let key = test_key(8);
    Fixture::create(
        dir.path(),
        key.clone(),
        16 * 1024,
        1000,
        live(synthetic_records(4)),
    )
    .unwrap();
    let mut cfg = Config::new(dir.path(), key.verifying_key());
    cfg.mesh.enabled = false;
    let server = start(cfg).await.unwrap();
    let mut stream = TcpStream::connect(server.http_addr()).await.unwrap();
    stream
        .write_all(b"GET /mesh/v1 HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    let text = String::from_utf8_lossy(&buf);
    assert!(
        text.starts_with("HTTP/1.1 404"),
        "disabled mesh should 404, got {text}"
    );
    server.shutdown().await.unwrap();
}

async fn next_text(
    ws: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> String {
    let msg = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .expect("timeout")
        .unwrap()
        .unwrap();
    match msg {
        Message::Text(t) => t.to_string(),
        other => panic!("expected text, got {other:?}"),
    }
}

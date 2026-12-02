//! Capped HTTP fetches for the manifest and the seed of last resort.
//!
//! A body longer than `max` is a failed fetch. The extra bytes are not kept.

use anyhow::Context;
use futures_util::StreamExt;

pub async fn get_capped(
    client: &reqwest::Client,
    url: &str,
    max: usize,
) -> anyhow::Result<(Option<u64>, Result<Vec<u8>, ()>)> {
    let resp = client.get(url).send().await.context("get")?;
    let cl = resp.content_length();
    if !resp.status().is_success() || cl.is_some_and(|n| n > max as u64) {
        return Ok((cl, Err(())));
    }
    let mut body = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = match chunk {
            Ok(c) => c,
            Err(_) => return Ok((cl, Err(()))),
        };
        if body.len().saturating_add(chunk.len()) > max {
            return Ok((cl, Err(())));
        }
        body.extend_from_slice(&chunk);
    }
    Ok((cl, Ok(body)))
}

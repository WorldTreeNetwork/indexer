//! Scrape HTTP client, page parsing, and identifier-order checks.
//!
//! `total` is accepted as part of the JSON shape when present and is never
//! read for a decision.

use anyhow::{bail, Context, Result};
use serde_json::Value;

use crate::records::hex_val;

pub const CACHE_CONTROL: &str = "no-cache";
pub const PRAGMA: &str = "no-cache";
const FIELDS: &str =
    "identifier,btih,title,item_size,mediatype,collection,oai_updatedate,publicdate,addeddate";

/// What the crawl asks the transport to send.
pub struct ScrapeRequest<'a> {
    pub url: &'a str,
    pub user_agent: &'a str,
    pub cache_control: &'a str,
    pub pragma: &'a str,
}

#[derive(Clone, Debug)]
pub struct ScrapeResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

pub trait ScrapeTransport {
    fn get(&mut self, request: &ScrapeRequest) -> Result<ScrapeResponse>;
}

/// Blocking reqwest client. Tests do not use this; they implement the trait.
pub struct ReqwestTransport {
    client: reqwest::blocking::Client,
}

impl ReqwestTransport {
    pub fn new() -> Result<Self> {
        let client = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(120))
            .connect_timeout(std::time::Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::limited(5))
            .build()
            .context("building the HTTP client")?;
        Ok(Self { client })
    }
}

impl ScrapeTransport for ReqwestTransport {
    fn get(&mut self, request: &ScrapeRequest) -> Result<ScrapeResponse> {
        let ua = reqwest::header::HeaderValue::from_str(request.user_agent)
            .context("User-Agent is not a valid header value")?;
        let response = self
            .client
            .get(request.url)
            .header(reqwest::header::USER_AGENT, ua)
            .header(reqwest::header::CACHE_CONTROL, request.cache_control)
            .header(reqwest::header::PRAGMA, request.pragma)
            .send()
            .with_context(|| format!("scrape request failed for {}", request.url))?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
            .collect();
        let body = response.bytes().context("reading the scrape body")?.to_vec();
        Ok(ScrapeResponse { status, headers, body })
    }
}

pub fn scrape_url(base: &str, query: &str, page_size: u32, cursor: Option<&str>) -> String {
    let count = page_size.to_string();
    let mut pairs = vec![("fields", FIELDS), ("q", query), ("count", count.as_str())];
    if let Some(cursor) = cursor {
        pairs.push(("cursor", cursor));
    }
    let mut out = String::from(base);
    let mut first = !base.contains('?');
    for (k, v) in pairs {
        out.push(if first { '?' } else { '&' });
        first = false;
        push_encoded(&mut out, k);
        out.push('=');
        push_encoded(&mut out, v);
    }
    out
}

fn push_encoded(out: &mut String, s: &str) {
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
}

#[derive(Debug)]
pub struct ParsedPage {
    pub items: Vec<Value>,
    /// `None` when the response has no cursor. That is the end of results.
    pub cursor: Option<String>,
}

pub fn parse_page(body: &[u8]) -> Result<ParsedPage> {
    let value: Value = serde_json::from_slice(body).context("scrape body is not JSON")?;
    let Some(obj) = value.as_object() else {
        bail!("scrape body is not an object");
    };
    // Present or absent, `total` is not consulted.
    let _total = obj.get("total");
    let items = obj.get("items").and_then(Value::as_array).context("scrape body has no items array")?.clone();
    let count = obj.get("count").and_then(json_count).context("scrape body has no count")?;
    if count != items.len() {
        bail!("scrape count {count} does not match {} items", items.len());
    }
    let cursor = match obj.get("cursor") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => bail!("scrape cursor is not a string"),
    };
    Ok(ParsedPage { items, cursor })
}

fn json_count(v: &Value) -> Option<usize> {
    v.as_u64().and_then(|n| usize::try_from(n).ok())
}

/// Delay-seconds form of `Retry-After`. An HTTP-date is ignored so the
/// caller falls back to exponential backoff.
pub fn retry_after_secs(headers: &[(String, String)]) -> Option<u64> {
    let (_, value) = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("retry-after"))?;
    value.trim().parse().ok()
}

/// Check identifier order. Returns the page's last non-empty identifier.
///
/// An empty item list with no cursor is a finished empty result (`Ok(None)`).
/// Anything else that cannot be ordered is an error and must not be spooled.
pub fn check_order(items: &[Value], prev_last: Option<&str>, cursor: Option<&str>) -> Result<Option<String>> {
    if items.is_empty() {
        if cursor.is_some() {
            bail!("empty page still has a cursor");
        }
        return Ok(None);
    }
    let mut first: Option<&str> = None;
    let mut last: Option<&str> = None;
    let mut prev: Option<&str> = None;
    for item in items {
        let id = item.get("identifier").and_then(Value::as_str).unwrap_or("");
        if id.is_empty() {
            continue;
        }
        if first.is_none() {
            first = Some(id);
        }
        if let Some(p) = prev {
            if id.as_bytes() <= p.as_bytes() {
                bail!("identifiers are not strictly ascending at {id}");
            }
        }
        prev = Some(id);
        last = Some(id);
    }
    let Some(first) = first else {
        bail!("page has no identifiers");
    };
    if let Some(prev_last) = prev_last {
        if first.as_bytes() <= prev_last.as_bytes() {
            bail!("page does not advance past {prev_last} (first identifier is {first})");
        }
    }
    let Some(last) = last else {
        bail!("page has no identifiers");
    };
    if let Some(cursor) = cursor {
        let sorter = decode_cursor(cursor).context("cursor does not decode to an identifierSorter")?;
        if sorter != last {
            bail!("cursor does not name the last identifier {last}");
        }
    }
    Ok(Some(last.to_string()))
}

pub fn decode_cursor(cursor: &str) -> Option<String> {
    let bytes = b64_decode(cursor)?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let sorter = value.as_array()?.first()?.get("identifierSorter")?.as_str()?;
    if sorter.is_empty() {
        None
    } else {
        Some(sorter.to_string())
    }
}

pub fn encode_cursor(last_id: &str) -> String {
    let json = serde_json::to_vec(&serde_json::json!([{ "identifierSorter": last_id }])).expect("cursor json");
    b64_encode(&json)
}

fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let bytes: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace() && *b != b'=').collect();
    if bytes.is_empty() {
        return Some(Vec::new());
    }
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for b in bytes {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

fn b64_encode(data: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        let n = (u32::from(data[i]) << 16) | (u32::from(data[i + 1]) << 8) | u32::from(data[i + 2]);
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(T[((n >> 6) & 63) as usize] as char);
        out.push(T[(n & 63) as usize] as char);
        i += 3;
    }
    let rest = data.len() - i;
    if rest == 1 {
        let n = u32::from(data[i]) << 16;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push('=');
        out.push('=');
    } else if rest == 2 {
        let n = (u32::from(data[i]) << 16) | (u32::from(data[i + 1]) << 8);
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(T[((n >> 6) & 63) as usize] as char);
        out.push('=');
    }
    out
}

/// Exponential backoff used for 429, 5xx, connection loss, and a rejected page.
/// `step` 0 is one second. The delay caps at 300 seconds.
pub fn backoff_delay(step: u32) -> std::time::Duration {
    let shift = step.min(8);
    let secs = (1u64 << shift).min(300);
    std::time::Duration::from_secs(secs)
}

/// Percent-decode a query parameter. Used by tests and the refresh detector.
pub fn query_param(url: &str, key: &str) -> Option<String> {
    let q = url.split_once('?')?.1;
    for pair in q.split('&') {
        let (k, v) = pair.split_once('=')?;
        if percent_decode(k) == key {
            return Some(percent_decode(v));
        }
    }
    None
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(hi), Some(lo)) = (hex_val(b[i + 1]), hex_val(b[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cursor_round_trip_and_url_safe_alphabet() {
        let c = encode_cursor("000486f");
        assert_eq!(decode_cursor(&c).as_deref(), Some("000486f"));
        let url_safe = c.replace('+', "-").replace('/', "_");
        assert_eq!(decode_cursor(&url_safe).as_deref(), Some("000486f"));
    }

    #[test]
    fn order_rejects_a_replay_and_a_duplicate() {
        let page = vec![json!({"identifier": "a"}), json!({"identifier": "b"})];
        assert_eq!(check_order(&page, None, Some(&encode_cursor("b"))).unwrap().as_deref(), Some("b"));
        let err = check_order(&page, Some("b"), Some(&encode_cursor("b"))).unwrap_err();
        assert!(err.to_string().contains("does not advance"), "{err}");
        let dup = vec![json!({"identifier": "a"}), json!({"identifier": "a"})];
        let err = check_order(&dup, None, None).unwrap_err();
        assert!(err.to_string().contains("strictly ascending"), "{err}");
    }

    #[test]
    fn empty_page_without_cursor_is_the_end() {
        assert!(check_order(&[], None, None).unwrap().is_none());
        assert!(check_order(&[], Some("a"), None).unwrap().is_none());
    }

    #[test]
    fn missing_identifier_does_not_fail_order() {
        let page = vec![
            json!({"identifier": "a"}),
            json!({"title": "no id"}),
            json!({"identifier": ""}),
            json!({"identifier": "c"}),
        ];
        assert_eq!(check_order(&page, None, Some(&encode_cursor("c"))).unwrap().as_deref(), Some("c"));
    }

    #[test]
    fn total_is_not_required_and_not_read() {
        let body = br#"{"items":[{"identifier":"a"}],"count":1}"#;
        let page = parse_page(body).unwrap();
        assert!(page.cursor.is_none());
        assert_eq!(page.items.len(), 1);
        let with_total = br#"{"items":[],"count":0,"total":1}"#;
        let page = parse_page(with_total).unwrap();
        assert!(page.items.is_empty());
        assert!(page.cursor.is_none());
    }
}

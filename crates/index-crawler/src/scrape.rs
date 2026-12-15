//! Scrape HTTP client, page parsing, identifier order, and query membership.
//!
//! Each request's `fields` list carries a token of the query, the page
//! index, and the attempt. The scrape service can replay a body when that
//! string and `count` are reused, and it ignores `q` and `cursor` for that
//! lookup. `total` is accepted as part of the JSON shape when present and
//! is never read for a decision.

use anyhow::{bail, Context, Result};
use serde_json::Value;

use crate::records::{hex_val, parse_timestamp, unix_to_date};

pub const CACHE_CONTROL: &str = "no-cache";
pub const PRAGMA: &str = "no-cache";

const FIELD_NAMES: &[&str] = &[
    "identifier",
    "btih",
    "title",
    "item_size",
    "mediatype",
    "collection",
    "oai_updatedate",
    "publicdate",
    "addeddate",
];

/// Canonical fields plus a token of `query`, `page`, and `attempt`.
///
/// The same inputs always produce the same string, so a resumed attempt 0
/// repeats it. A later rejection attempt does not.
pub fn fields_header(query: &str, page: u32, attempt: u32) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    hash = mix(hash, query.as_bytes());
    hash = mix(hash, &page.to_le_bytes());
    hash = mix(hash, &attempt.to_le_bytes());
    let mut out = FIELD_NAMES.join(",");
    out.push_str(&format!(",c{hash:016x}"));
    out
}

fn mix(hash: u64, bytes: &[u8]) -> u64 {
    fnv(fnv(hash, &(bytes.len() as u64).to_le_bytes()), bytes)
}

fn fnv(mut hash: u64, bytes: &[u8]) -> u64 {
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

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
        let body = response
            .bytes()
            .context("reading the scrape body")?
            .to_vec();
        Ok(ScrapeResponse {
            status,
            headers,
            body,
        })
    }
}

pub fn scrape_url(
    base: &str,
    query: &str,
    page_size: u32,
    cursor: Option<&str>,
    fields: &str,
) -> String {
    let count = page_size.to_string();
    let mut pairs = vec![("fields", fields), ("q", query), ("count", count.as_str())];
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
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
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
    let items = obj
        .get("items")
        .and_then(Value::as_array)
        .context("scrape body has no items array")?
        .clone();
    let count = obj
        .get("count")
        .and_then(json_count)
        .context("scrape body has no count")?;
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
    let (_, value) = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("retry-after"))?;
    value.trim().parse().ok()
}

/// Check identifier order. Returns the page's last non-empty identifier.
///
/// An empty item list with no cursor is a finished empty result (`Ok(None)`).
/// Anything else that cannot be ordered is an error and must not be spooled.
pub fn check_order(
    items: &[Value],
    prev_last: Option<&str>,
    cursor: Option<&str>,
) -> Result<Option<String>> {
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
        let sorter =
            decode_cursor(cursor).context("cursor does not decode to an identifierSorter")?;
        if sorter != last {
            bail!("cursor does not name the last identifier {last}");
        }
    }
    Ok(Some(last.to_string()))
}

pub fn decode_cursor(cursor: &str) -> Option<String> {
    let bytes = b64_decode(cursor)?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let sorter = value
        .as_array()?
        .first()?
        .get("identifierSorter")?
        .as_str()?;
    if sorter.is_empty() {
        None
    } else {
        Some(sorter.to_string())
    }
}

pub fn encode_cursor(last_id: &str) -> String {
    let json = serde_json::to_vec(&serde_json::json!([{ "identifierSorter": last_id }]))
        .expect("cursor json");
    b64_encode(&json)
}

fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let bytes: Vec<u8> = s
        .bytes()
        .filter(|b| !b.is_ascii_whitespace() && *b != b'=')
        .collect();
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

/// Reject a page whose items contradict a checkable clause of `query`.
///
/// An empty item list is not a contradiction. `*:*` has no checkable clause.
/// A date clause matches when any parsed value of that field falls on a UTC
/// day inside the inclusive range, even if the list also contains earlier days.
pub fn check_page(items: &[Value], query: &str) -> Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    let checks = plan_query(query);
    for item in items {
        if let Some(clause) = failing_clause(item, &checks) {
            let id = item
                .get("identifier")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("(no identifier)");
            bail!("page does not match the query: item {id} fails {clause}");
        }
    }
    Ok(())
}

enum Check {
    Eq {
        display: String,
        field: String,
        value: String,
    },
    Date {
        display: String,
        field: String,
        start: Option<String>,
        end: Option<String>,
    },
}

fn plan_query(query: &str) -> Vec<Check> {
    let mut checks = Vec::new();
    for clause in split_and(query) {
        let clause = clause.trim();
        if clause.is_empty() || clause == "*:*" || clause == "*" {
            continue;
        }
        if clause.starts_with('-') || clause.starts_with("NOT ") {
            continue;
        }
        if clause.contains(" OR ") || clause.contains('(') || clause.contains(')') {
            continue;
        }
        if let Some(check) = parse_check(clause) {
            checks.push(check);
        }
    }
    checks
}

/// Split on ` AND ` only outside parentheses and quotes.
fn split_and(query: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut depth = 0i32;
    let mut quote = false;
    let mut chars = query.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if quote {
            if c == '\\' {
                chars.next();
            } else if c == '"' {
                quote = false;
            }
            continue;
        }
        match c {
            '"' => quote = true,
            '(' => depth += 1,
            ')' => depth -= 1,
            ' ' if depth == 0 && query[i..].starts_with(" AND ") => {
                out.push(&query[start..i]);
                for _ in 0..4 {
                    chars.next();
                }
                start = i + " AND ".len();
            }
            _ => {}
        }
    }
    out.push(&query[start..]);
    out
}

fn parse_check(clause: &str) -> Option<Check> {
    let (field, value) = clause.split_once(':')?;
    match field {
        "mediatype" | "collection" | "identifier" => {
            if !is_token(value) {
                return None;
            }
            Some(Check::Eq {
                display: clause.to_string(),
                field: field.to_string(),
                value: value.to_string(),
            })
        }
        "oai_updatedate" | "publicdate" | "addeddate" => {
            let inner = value.strip_prefix('[')?.strip_suffix(']')?;
            let (lo, hi) = inner.split_once(" TO ")?;
            Some(Check::Date {
                display: clause.to_string(),
                field: field.to_string(),
                start: bound(lo)?,
                end: bound(hi)?,
            })
        }
        _ => None,
    }
}

fn bound(s: &str) -> Option<Option<String>> {
    if s == "*" {
        Some(None)
    } else if is_day(s) {
        Some(Some(s.to_string()))
    } else {
        None
    }
}

fn is_day(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

fn is_token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.' | b':'))
}

fn failing_clause<'a>(item: &Value, checks: &'a [Check]) -> Option<&'a str> {
    for check in checks {
        let ok = match check {
            Check::Eq { field, value, .. } => field_has(item, field, value),
            Check::Date {
                field, start, end, ..
            } => item
                .get(field.as_str())
                .is_some_and(|v| any_day_in_range(v, start.as_deref(), end.as_deref())),
        };
        if !ok {
            return Some(match check {
                Check::Eq { display, .. } | Check::Date { display, .. } => display.as_str(),
            });
        }
    }
    None
}

fn field_has(item: &Value, field: &str, want: &str) -> bool {
    match item.get(field) {
        Some(Value::String(s)) => s == want,
        Some(Value::Array(items)) => items.iter().any(|v| v.as_str() == Some(want)),
        _ => false,
    }
}

fn any_day_in_range(v: &Value, start: Option<&str>, end: Option<&str>) -> bool {
    let values: Vec<&str> = match v {
        Value::String(s) => vec![s.as_str()],
        Value::Array(items) => items.iter().filter_map(Value::as_str).collect(),
        _ => return false,
    };
    values.into_iter().any(|s| day_in_range(s, start, end))
}

fn day_in_range(s: &str, start: Option<&str>, end: Option<&str>) -> bool {
    let Some(unix) = parse_timestamp(s) else {
        return false;
    };
    let day = unix_to_date(unix);
    if start.is_some_and(|lo| day.as_str() < lo) {
        return false;
    }
    if end.is_some_and(|hi| day.as_str() > hi) {
        return false;
    }
    true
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
        assert_eq!(
            check_order(&page, None, Some(&encode_cursor("b")))
                .unwrap()
                .as_deref(),
            Some("b")
        );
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
        assert_eq!(
            check_order(&page, None, Some(&encode_cursor("c")))
                .unwrap()
                .as_deref(),
            Some("c")
        );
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
    #[test]
    fn fields_header_is_stable_and_changes_with_each_input() {
        let base = fields_header("*:*", 0, 0);
        assert_eq!(base, fields_header("*:*", 0, 0));
        assert_ne!(base, fields_header("*:*", 1, 0));
        assert_ne!(base, fields_header("*:*", 0, 1));
        assert_ne!(base, fields_header("collection:nasa", 0, 0));
        const CANON: &str = "identifier,btih,title,item_size,mediatype,collection,oai_updatedate,publicdate,addeddate";
        assert!(base.starts_with(CANON), "{base}");
        let token = &base[CANON.len() + 1..];
        assert_eq!(token.len(), 17, "{token}");
        assert!(
            token.starts_with('c') && token[1..].bytes().all(|b| b.is_ascii_hexdigit()),
            "{token}"
        );
        let url = scrape_url(
            "https://archive.org/services/search/v1/scrape",
            "*:*",
            10_000,
            Some("abc"),
            &base,
        );
        assert_eq!(query_param(&url, "fields").as_deref(), Some(base.as_str()));
        assert_eq!(query_param(&url, "count").as_deref(), Some("10000"));
        assert_eq!(query_param(&url, "q").as_deref(), Some("*:*"));
        assert_eq!(query_param(&url, "cursor").as_deref(), Some("abc"));
    }

    #[test]
    fn date_list_matches_when_any_day_is_inside() {
        let both = json!({"identifier":"00-042-154","oai_updatedate":["2009-08-26T00:00:00Z","2023-02-23T00:00:00Z"]});
        assert!(check_page(&[both], "oai_updatedate:[2020-01-01 TO *]").is_ok());
        let only = json!({"identifier":"old","oai_updatedate":["2009-08-26T00:00:00Z"]});
        let err = check_page(&[only], "oai_updatedate:[2020-01-01 TO *]").unwrap_err();
        assert!(err.to_string().contains("does not match"), "{err}");
        assert!(
            err.to_string().contains("oai_updatedate:[2020-01-01 TO *]"),
            "{err}"
        );
        let missing = json!({"identifier":"bare","mediatype":"movies"});
        assert!(check_page(&[missing], "oai_updatedate:[2020-01-01 TO *]").is_err());
    }

    #[test]
    fn inclusive_day_range_and_a_string_date() {
        let q = "addeddate:[2010-01-01 TO 2010-12-31]";
        let inside = json!({"identifier":"a","addeddate":"2010-06-01T12:00:00Z"});
        assert!(check_page(&[inside], q).is_ok());
        for day in ["2010-01-01", "2010-12-31"] {
            let item = json!({"identifier":"edge","addeddate":[format!("{day}T00:00:00Z")]});
            assert!(check_page(&[item], q).is_ok(), "{day}");
        }
        for day in ["2009-12-31", "2011-01-01"] {
            let item = json!({"identifier":"out","addeddate":[format!("{day}T00:00:00Z")]});
            assert!(check_page(&[item], q).is_err(), "{day}");
        }
        let public = json!({"identifier":"p","publicdate":"2020-05-01T00:00:00Z"});
        assert!(check_page(&[public], "publicdate:[2020-01-01 TO *]").is_ok());
    }

    #[test]
    fn collection_mediatype_and_identifier_must_match() {
        let ok =
            json!({"identifier":"wanted","mediatype":"movies","collection":["nasa","opensource"]});
        assert!(check_page(
            &[ok],
            "collection:nasa AND mediatype:movies AND identifier:wanted"
        )
        .is_ok());
        let bad = json!({"identifier":"b","mediatype":"movies","collection":["prelinger"]});
        let err = check_page(&[bad], "collection:nasa AND mediatype:movies").unwrap_err();
        assert!(err.to_string().contains("does not match"), "{err}");
        assert!(err.to_string().contains("collection:nasa"), "{err}");
        let other = json!({"identifier":"wanted","mediatype":"audio"});
        assert!(check_page(&[other], "identifier:other").is_err());
    }

    #[test]
    fn or_parentheses_and_negatives_are_not_false_rejects() {
        let audio = json!({"identifier":"a","mediatype":"audio","collection":"nasa"});
        assert!(check_page(
            std::slice::from_ref(&audio),
            "mediatype:movies OR mediatype:audio"
        )
        .is_ok());
        assert!(check_page(
            std::slice::from_ref(&audio),
            "collection:nasa AND -mediatype:movies"
        )
        .is_ok());
        assert!(check_page(
            std::slice::from_ref(&audio),
            "collection:nasa AND NOT mediatype:movies"
        )
        .is_ok());
        assert!(check_page(std::slice::from_ref(&audio), "*:*").is_ok());
        assert!(check_page(&[], "mediatype:movies").is_ok());
        let old =
            json!({"identifier":"a","mediatype":"audio","oai_updatedate":["2009-08-26T00:00:00Z"]});
        let q = "(mediatype:movies OR mediatype:audio) AND oai_updatedate:[2020-01-01 TO *]";
        let err = check_page(&[old], q).unwrap_err();
        assert!(
            err.to_string().contains("oai_updatedate:[2020-01-01 TO *]"),
            "{err}"
        );
        assert!(check_page(&[audio], "collection:prelinger AND -mediatype:movies").is_err());
    }
}

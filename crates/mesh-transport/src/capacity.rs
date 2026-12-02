//! `a=max-message-size` as mesh-core's transport capacity.
//!
//! The number is read from the description as received. A missing line counts
//! as 65536 (RFC 8841). A value of 0 means unlimited and drops out of the
//! minimum. The ceiling is 1 MiB.

/// Ceiling passed to `open_session`, in bytes.
pub const ADVERTISED_MAX: usize = 1_048_576;
/// RFC 8841 default when the SDP line is absent.
pub const MISSING_MMS: u64 = 65_536;
/// Below this, the channel is closed and `open_session` is not called.
pub const MIN_CAPACITY: usize = 16 * 1024;

/// The advertised value, if the line is present. `None` means the line is absent.
pub fn parse_max_message_size(sdp: &str) -> Option<u64> {
    let key = "a=max-message-size:";
    let i = sdp.find(key)?;
    let rest = &sdp[i + key.len()..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse().ok()
}

/// Rewrite `a=max-message-size` to 1048576. Inserts the line when it is absent.
///
/// The browser does this to its own offer, or to its own answer, before
/// `setLocalDescription`. It does not rewrite a description it received.
pub fn munge_max_message_size(sdp: &str) -> String {
    const KEY: &str = "a=max-message-size:";
    const VALUE: &str = "1048576";
    if let Some(i) = sdp.find(KEY) {
        let num_at = i + KEY.len();
        let digits = sdp[num_at..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .count();
        let mut out = String::with_capacity(sdp.len() + 4);
        out.push_str(&sdp[..num_at]);
        out.push_str(VALUE);
        out.push_str(&sdp[num_at + digits..]);
        out
    } else {
        let mut out = sdp.to_string();
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(KEY);
        out.push_str(VALUE);
        out.push('\n');
        out
    }
}

/// `min(local, remote, 1 MiB)` with the missing and zero rules.
pub fn transport_capacity(local_sdp: &str, remote_sdp: &str) -> usize {
    let mut cap = ADVERTISED_MAX as u64;
    for sdp in [local_sdp, remote_sdp] {
        match parse_max_message_size(sdp) {
            None => cap = cap.min(MISSING_MMS),
            Some(0) => {}
            Some(n) => cap = cap.min(n),
        }
    }
    cap as usize
}

/// `false` when the channel must be closed instead of opening a mesh session.
pub fn capacity_admitted(cap: usize) -> bool {
    cap >= MIN_CAPACITY
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(n: u64) -> String {
        format!("v=0\r\na=max-message-size:{n}\r\n")
    }

    #[test]
    fn negotiated_ceiling_and_the_262144_path() {
        assert_eq!(
            transport_capacity(&line(1_048_576), &line(1_048_576)),
            1_048_576
        );
        assert_eq!(
            transport_capacity(&line(1_048_576), &line(262_144)),
            262_144
        );
    }

    #[test]
    fn zero_is_unlimited_and_missing_is_65536() {
        assert_eq!(transport_capacity(&line(1_048_576), &line(0)), 1_048_576);
        assert_eq!(transport_capacity(&line(1_048_576), "v=0\r\n"), 65_536);
        assert_eq!(transport_capacity(&line(0), &line(0)), 1_048_576);
    }

    #[test]
    fn munge_replaces_the_browser_default_and_inserts_when_absent() {
        let raw = line(262_144);
        let munged = munge_max_message_size(&raw);
        assert_eq!(parse_max_message_size(&munged), Some(1_048_576));
        assert!(munged.contains("\r\n"), "the line ending stays");
        let bare = "v=0\n";
        let inserted = munge_max_message_size(bare);
        assert_eq!(parse_max_message_size(&inserted), Some(1_048_576));
    }

    #[test]
    fn below_16kib_is_not_admitted() {
        assert!(!capacity_admitted(transport_capacity(
            &line(8000),
            &line(1_048_576)
        )));
        assert!(capacity_admitted(16 * 1024));
    }
}

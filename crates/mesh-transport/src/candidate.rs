#![cfg_attr(
    not(any(feature = "native-peer", target_arch = "wasm32")),
    allow(dead_code)
)]

//! ICE candidate lines already carried in an SDP.
//!
//! Chromium's trickle string adds `ufrag`, `generation`, and `network-cost`
//! that the `a=candidate` line in the SDP does not have. Comparing the whole
//! string misses a candidate that was already applied with the offer or answer.

/// `ip` and `port` of one candidate attribute, when the line is well formed.
pub(crate) fn candidate_addr_port(cand: &str) -> Option<(&str, &str)> {
    let line = cand.trim().strip_prefix("a=").unwrap_or(cand.trim());
    let rest = line.strip_prefix("candidate:").unwrap_or(line);
    let mut fields = rest.split_whitespace();
    let _foundation = fields.next()?;
    let _component = fields.next()?;
    let _proto = fields.next()?;
    let _priority = fields.next()?;
    let addr = fields.next()?;
    let port = fields.next()?;
    if port.bytes().all(|b| b.is_ascii_digit()) {
        Some((addr, port))
    } else {
        None
    }
}

/// True when `sdp` already has an `a=candidate` line for this address and port.
pub(crate) fn candidate_in_sdp(sdp: &str, cand: &str) -> bool {
    let Some((addr, port)) = candidate_addr_port(cand) else {
        return false;
    };
    sdp.split("a=candidate:").skip(1).any(|rest| {
        let mut fields = rest.split_whitespace();
        let _foundation = fields.next();
        let _component = fields.next();
        let _proto = fields.next();
        let _priority = fields.next();
        fields.next() == Some(addr) && fields.next() == Some(port)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SDP: &str = "v=0\r\na=candidate:1 1 udp 2122260223 127.0.0.1 54321 typ host\r\n";

    #[test]
    fn trickle_with_extra_tokens_is_already_in_the_sdp() {
        let trickle = "candidate:1 1 udp 2122260223 127.0.0.1 54321 typ host generation 0 ufrag abcd network-cost 999";
        assert!(candidate_in_sdp(SDP, trickle));
        assert!(candidate_in_sdp(SDP, &format!("a={trickle}")));
    }

    #[test]
    fn a_different_port_is_not_the_same_candidate() {
        let trickle = "candidate:1 1 udp 2122260223 127.0.0.1 9 typ host";
        assert!(!candidate_in_sdp(SDP, trickle));
    }
}

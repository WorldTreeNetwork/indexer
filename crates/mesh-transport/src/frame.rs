//! QUIC message framing: a big-endian u32 length, then that many bytes.
//!
//! The length is checked against `max_recv` before any body buffer is
//! allocated. A length of zero is the same refusal.

/// Why a frame was refused. The reader has not allocated a body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameError {
    /// A length of zero.
    Zero,
    /// Longer than the session `max_recv`.
    Oversize { len: usize },
}

/// Incremental reader. `body_capacity` stays 0 until a legal length is known.
#[derive(Debug)]
pub struct FrameReader {
    max_recv: usize,
    hdr: [u8; 4],
    hdr_len: usize,
    body: Vec<u8>,
    /// Remaining body bytes. Zero means the header is still being read.
    body_left: usize,
}

impl FrameReader {
    pub fn new(max_recv: usize) -> Self {
        FrameReader {
            max_recv,
            hdr: [0; 4],
            hdr_len: 0,
            body: Vec::new(),
            body_left: 0,
        }
    }

    /// Capacity of the body buffer. The 4-byte header does not count.
    pub fn body_capacity(&self) -> usize {
        self.body.capacity()
    }

    /// Push bytes. Completes zero or more messages.
    ///
    /// On `Err` the body buffer has not grown for the rejected length.
    pub fn push(&mut self, input: &[u8]) -> Result<Vec<Vec<u8>>, FrameError> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < input.len() {
            if self.body_left == 0 {
                let take = (4 - self.hdr_len).min(input.len() - i);
                self.hdr[self.hdr_len..self.hdr_len + take].copy_from_slice(&input[i..i + take]);
                self.hdr_len += take;
                i += take;
                if self.hdr_len < 4 {
                    break;
                }
                let n = u32::from_be_bytes(self.hdr) as usize;
                self.hdr_len = 0;
                if n == 0 {
                    return Err(FrameError::Zero);
                }
                if n > self.max_recv {
                    return Err(FrameError::Oversize { len: n });
                }
                self.body = Vec::with_capacity(n);
                self.body_left = n;
            } else {
                let take = self.body_left.min(input.len() - i);
                self.body.extend_from_slice(&input[i..i + take]);
                self.body_left -= take;
                i += take;
                if self.body_left == 0 {
                    out.push(std::mem::take(&mut self.body));
                }
            }
        }
        Ok(out)
    }
}

/// Encode one message. A zero-length payload is a legal frame only for tests
/// of the reader; production never sends one.
pub fn encode(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + payload.len());
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversize_and_zero_allocate_nothing() {
        let max = 1024 * 1024;
        let mut r = FrameReader::new(max);
        let mut big = (max as u32 + 1).to_be_bytes().to_vec();
        big.extend_from_slice(&[0u8; 8]);
        assert_eq!(r.push(&big), Err(FrameError::Oversize { len: max + 1 }));
        assert_eq!(
            r.body_capacity(),
            0,
            "rejected before the body buffer exists"
        );

        let mut z = FrameReader::new(max);
        assert_eq!(z.push(&0u32.to_be_bytes()), Err(FrameError::Zero));
        assert_eq!(z.body_capacity(), 0);
    }

    #[test]
    fn a_split_header_round_trips() {
        let msg = b"hello mesh";
        let frame = encode(msg);
        let mut r = FrameReader::new(1024);
        assert!(r.push(&frame[..2]).unwrap().is_empty());
        assert_eq!(r.body_capacity(), 0, "header bytes are not a body");
        let got = r.push(&frame[2..]).unwrap();
        assert_eq!(got, vec![msg.to_vec()]);
    }
}

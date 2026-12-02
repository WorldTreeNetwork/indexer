//! Streaming v1 bencode. One output buffer, reserved to the encoded size.
//! The tracker's `Value` tree is not used.

use bytes::Bytes;
use index_format::TorrentFile;
use sha1::{Digest, Sha1};

pub(crate) struct EncodeIn<'a> {
    pub files: &'a [TorrentFile],
    pub manifest: &'a [u8],
    pub piece_length: u64,
    pub name: &'a str,
    pub announce: &'a [String],
    pub webseed: Option<&'a str>,
}

pub(crate) struct Encoded {
    pub metainfo: Bytes,
    pub infohash: [u8; 20],
    /// One line, including the trailing newline.
    pub magnet: String,
}

pub(crate) fn encode(input: &EncodeIn<'_>) -> Result<Encoded, String> {
    if input.piece_length == 0 {
        return Err("piece length is 0".into());
    }
    for f in input.files {
        if f.length != input.piece_length {
            return Err(format!(
                "torrent file {} length {} is not the piece length {}",
                f.path, f.length, input.piece_length
            ));
        }
    }

    let manifest_pieces = piece_count(input.manifest.len() as u64, input.piece_length);
    let pieces_len = (input.files.len() + manifest_pieces) * 20;
    let mut files_len = file_dict_len(index_format::MANIFEST_PATH, input.manifest.len() as u64);
    for f in input.files {
        files_len += file_dict_len(&f.path, f.length);
    }
    let files_val = 2 + files_len; // l … e
    let info_len = 2 // d e
        + key_len("files")
        + files_val
        + key_len("name")
        + bstr_len(input.name.len())
        + key_len("piece length")
        + int_len(input.piece_length)
        + key_len("pieces")
        + bstr_len(pieces_len);

    let mut total = 1; // d
    if !input.announce.is_empty() {
        total += key_len("announce") + bstr_len(input.announce[0].len());
        total += key_len("announce-list") + 2; // ll
        for url in input.announce {
            total += bstr_len(url.len());
        }
        total += 2; // ee
    }
    total += key_len("info") + info_len;
    if let Some(url) = input.webseed {
        total += key_len("url-list") + 1 + bstr_len(url.len()) + 1;
    }
    total += 1; // e

    let mut buf = Vec::new();
    buf.reserve_exact(total);
    buf.push(b'd');
    if !input.announce.is_empty() {
        push_str(&mut buf, "announce");
        push_str(&mut buf, &input.announce[0]);
        push_str(&mut buf, "announce-list");
        buf.push(b'l');
        buf.push(b'l');
        for url in input.announce {
            push_str(&mut buf, url);
        }
        buf.push(b'e');
        buf.push(b'e');
    }
    push_str(&mut buf, "info");
    let info_at = buf.len();
    buf.push(b'd');
    push_str(&mut buf, "files");
    buf.push(b'l');
    for f in input.files {
        push_file(&mut buf, &f.path, f.length);
    }
    push_file(
        &mut buf,
        index_format::MANIFEST_PATH,
        input.manifest.len() as u64,
    );
    buf.push(b'e');
    push_str(&mut buf, "name");
    push_str(&mut buf, input.name);
    push_str(&mut buf, "piece length");
    push_int(&mut buf, input.piece_length);
    push_str(&mut buf, "pieces");
    push_pieces(
        &mut buf,
        input.files,
        input.manifest,
        input.piece_length,
        pieces_len,
    );
    buf.push(b'e');
    let info = buf.len() - info_at;
    if info != info_len {
        return Err(format!("info dict is {info} bytes, computed {info_len}"));
    }
    if let Some(url) = input.webseed {
        push_str(&mut buf, "url-list");
        buf.push(b'l');
        push_str(&mut buf, url);
        buf.push(b'e');
    }
    buf.push(b'e');
    if buf.len() != total {
        return Err(format!("metainfo is {} bytes, computed {total}", buf.len()));
    }

    let infohash: [u8; 20] = Sha1::digest(&buf[info_at..info_at + info_len]).into();
    let magnet = magnet_line(&infohash, input.name, input.announce, input.webseed);
    Ok(Encoded {
        metainfo: Bytes::from(buf),
        infohash,
        magnet,
    })
}

fn piece_count(len: u64, piece: u64) -> usize {
    len.div_ceil(piece) as usize
}

fn dec_len(n: usize) -> usize {
    if n == 0 {
        1
    } else {
        (n as u64).ilog10() as usize + 1
    }
}

fn bstr_len(n: usize) -> usize {
    dec_len(n) + 1 + n
}

fn int_len(n: u64) -> usize {
    let digits = if n == 0 { 1 } else { n.ilog10() as usize + 1 };
    2 + digits
}

fn key_len(key: &str) -> usize {
    bstr_len(key.len())
}

fn file_dict_len(path: &str, length: u64) -> usize {
    let mut path_list = 2; // l e
    for c in path.split('/') {
        path_list += bstr_len(c.len());
    }
    2 + key_len("length") + int_len(length) + key_len("path") + path_list
}

fn push_str(buf: &mut Vec<u8>, s: &str) {
    buf.extend_from_slice(s.len().to_string().as_bytes());
    buf.push(b':');
    buf.extend_from_slice(s.as_bytes());
}

fn push_int(buf: &mut Vec<u8>, n: u64) {
    buf.push(b'i');
    buf.extend_from_slice(n.to_string().as_bytes());
    buf.push(b'e');
}

fn push_file(buf: &mut Vec<u8>, path: &str, length: u64) {
    buf.push(b'd');
    push_str(buf, "length");
    push_int(buf, length);
    push_str(buf, "path");
    buf.push(b'l');
    for c in path.split('/') {
        push_str(buf, c);
    }
    buf.push(b'e');
    buf.push(b'e');
}

/// BEP 3 hashes a short final piece as itself. The slice is not zero-padded.
fn push_pieces(
    buf: &mut Vec<u8>,
    files: &[TorrentFile],
    manifest: &[u8],
    piece_length: u64,
    pieces_len: usize,
) {
    buf.extend_from_slice(pieces_len.to_string().as_bytes());
    buf.push(b':');
    let at = buf.len();
    for f in files {
        buf.extend_from_slice(&f.sha1);
    }
    let piece = piece_length as usize;
    let mut off = 0;
    while off < manifest.len() {
        let end = (off + piece).min(manifest.len());
        let dig: [u8; 20] = Sha1::digest(&manifest[off..end]).into();
        buf.extend_from_slice(&dig);
        off = end;
    }
    if buf.len() - at != pieces_len {
        // The size was reserved from this same count. A mismatch is a bug.
        debug_assert_eq!(buf.len() - at, pieces_len);
    }
}

fn magnet_line(
    infohash: &[u8; 20],
    name: &str,
    announce: &[String],
    webseed: Option<&str>,
) -> String {
    let mut s = format!(
        "magnet:?xt=urn:btih:{}&dn={}",
        hex_bytes(infohash),
        pct(name)
    );
    for url in announce {
        s.push_str("&tr=");
        s.push_str(&pct(url));
    }
    if let Some(url) = webseed {
        s.push_str("&ws=");
        s.push_str(&pct(url));
    }
    s.push('\n');
    s
}

fn hex_bytes(b: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for &x in b {
        s.push(H[(x >> 4) as usize] as char);
        s.push(H[(x & 15) as usize] as char);
    }
    s
}

/// RFC 3986 unreserved characters stay raw.
fn pct(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use index_format::ChunkId;

    fn file(seq: u64, index: usize, length: u64) -> TorrentFile {
        TorrentFile {
            path: format!("s{seq:020}/c{index:010}"),
            length,
            pieces_root: ChunkId([0; 32]),
            sha1: [0x11; 20],
        }
    }

    #[test]
    fn metainfo_size_at_75000_pieces() {
        const PIECE: u64 = 262_144;
        let name = format!("index-{}", "0".repeat(64));
        assert_eq!(name.len(), 70);
        let mut files = Vec::with_capacity(75_000);
        for i in 0..75_000 {
            files.push(file(1, i, PIECE));
        }
        let manifest = vec![0u8; 8_000_000];
        let announce = vec!["http://index.example/announce".to_string()];
        let webseed = "http://127.0.0.1:8080/webseed/";
        let enc = encode(&EncodeIn {
            files: &files,
            manifest: &manifest,
            piece_length: PIECE,
            name: &name,
            announce: &announce,
            webseed: Some(webseed),
        })
        .unwrap();
        let meta = enc.metainfo.as_ref();
        assert_eq!(meta.len(), 6_300_940);
        let info = dict_value(meta, b"info");
        assert_eq!(info.len(), 6_300_793);
        assert_eq!(
            dict_keys(meta),
            vec!["announce", "announce-list", "info", "url-list"]
        );
        assert_eq!(
            dict_keys(info),
            vec!["files", "name", "piece length", "pieces"]
        );
        assert_eq!(string_at(info, b"pieces").len(), 1_500_620);
        for needle in [
            &b"d6:lengthi262144e4:pathl21:s0000000000000000000111:c0000000000ee"[..],
            &b"d6:lengthi8000000e4:pathl14:~manifest.ixsmee"[..],
            &b"8:announce29:http://index.example/announce"[..],
            &b"13:announce-listll29:http://index.example/announceee"[..],
            &b"8:url-listl30:http://127.0.0.1:8080/webseed/e"[..],
        ] {
            assert!(
                meta.windows(needle.len()).any(|w| w == needle),
                "missing {}",
                String::from_utf8_lossy(needle)
            );
        }
        assert_eq!(enc.infohash.len(), 20);
        assert!(enc.magnet.starts_with("magnet:?xt=urn:btih:"));
        assert!(enc.magnet.contains(&format!("&dn={name}&")));
        assert!(enc
            .magnet
            .contains("&tr=http%3A%2F%2Findex.example%2Fannounce"));
        assert!(enc
            .magnet
            .contains("&ws=http%3A%2F%2F127.0.0.1%3A8080%2Fwebseed%2F\n"));
        assert_eq!(enc.magnet.matches('\n').count(), 1);
        assert!(Sha1::digest(meta).as_slice() != enc.infohash);
        assert_eq!(
            Sha1::digest(info).as_slice(),
            enc.infohash.as_slice(),
            "infohash is the SHA-1 of the info dict"
        );
    }

    #[test]
    fn short_manifest_piece_is_not_padded() {
        let manifest = b"abcdefghijklmnopQRST";
        let enc = encode(&EncodeIn {
            files: &[],
            manifest,
            piece_length: 16,
            name: "index-abc",
            announce: &[],
            webseed: None,
        })
        .unwrap();
        let info = dict_value(&enc.metainfo, b"info");
        let pieces = string_at(info, b"pieces");
        assert_eq!(pieces.len(), 40);
        assert_eq!(&pieces[..20], Sha1::digest(&manifest[..16]).as_slice());
        assert_eq!(&pieces[20..], Sha1::digest(&manifest[16..]).as_slice());
        assert_eq!(dict_keys(&enc.metainfo), vec!["info"]);
        assert_eq!(
            dict_keys(info),
            vec!["files", "name", "piece length", "pieces"]
        );
        assert!(!enc.magnet.contains("&tr="));
        assert!(!enc.magnet.contains("&ws="));
        assert_eq!(Sha1::digest(info).as_slice(), enc.infohash);
    }

    #[test]
    fn urls_outside_info_do_not_change_the_infohash() {
        let manifest = b"abcdefghijklmnopQRST";
        let base = EncodeIn {
            files: &[],
            manifest,
            piece_length: 16,
            name: "n",
            announce: &[],
            webseed: None,
        };
        let a = encode(&base).unwrap();
        let announce = vec!["http://ex.ample/a?b=1&c=2".to_string()];
        let b = encode(&EncodeIn {
            announce: &announce,
            webseed: Some("https://index.example/webseed/"),
            ..base
        })
        .unwrap();
        assert_eq!(a.infohash, b.infohash);
        assert_ne!(a.metainfo, b.metainfo);
        assert!(b
            .magnet
            .contains("&tr=http%3A%2F%2Fex.ample%2Fa%3Fb%3D1%26c%3D2"));
        assert!(b
            .magnet
            .contains("&ws=https%3A%2F%2Findex.example%2Fwebseed%2F\n"));
    }

    #[test]
    fn misaligned_file_is_rejected() {
        let files = [file(1, 0, 15)];
        let err = match encode(&EncodeIn {
            files: &files,
            manifest: b"abcd",
            piece_length: 16,
            name: "n",
            announce: &[],
            webseed: None,
        }) {
            Err(e) => e,
            Ok(_) => panic!("misaligned file was encoded"),
        };
        assert!(err.contains("piece length"), "{err}");
    }

    fn dict_value<'a>(buf: &'a [u8], want: &[u8]) -> &'a [u8] {
        assert_eq!(buf[0], b'd');
        let mut i = 1;
        while buf[i] != b'e' {
            let key = read_bytes(buf, &mut i);
            let start = i;
            skip(buf, &mut i);
            if key == want {
                return &buf[start..i];
            }
        }
        panic!("missing {}", String::from_utf8_lossy(want));
    }

    fn dict_keys(buf: &[u8]) -> Vec<&str> {
        assert_eq!(buf[0], b'd');
        let mut i = 1;
        let mut keys = Vec::new();
        while buf[i] != b'e' {
            let key = read_bytes(buf, &mut i);
            keys.push(std::str::from_utf8(key).unwrap());
            skip(buf, &mut i);
        }
        keys
    }

    fn string_at<'a>(dict: &'a [u8], want: &[u8]) -> &'a [u8] {
        assert_eq!(dict[0], b'd');
        let mut i = 1;
        while dict[i] != b'e' {
            let key = read_bytes(dict, &mut i);
            if key == want {
                return read_bytes(dict, &mut i);
            }
            skip(dict, &mut i);
        }
        panic!("missing {}", String::from_utf8_lossy(want));
    }

    fn read_bytes<'a>(buf: &'a [u8], i: &mut usize) -> &'a [u8] {
        let mut n = 0usize;
        while buf[*i] != b':' {
            n = n * 10 + usize::from(buf[*i] - b'0');
            *i += 1;
        }
        *i += 1;
        let s = &buf[*i..*i + n];
        *i += n;
        s
    }

    fn skip(buf: &[u8], i: &mut usize) {
        match buf[*i] {
            b'i' => {
                *i += 1;
                while buf[*i] != b'e' {
                    *i += 1;
                }
                *i += 1;
            }
            b'l' => {
                *i += 1;
                while buf[*i] != b'e' {
                    skip(buf, i);
                }
                *i += 1;
            }
            b'd' => {
                *i += 1;
                while buf[*i] != b'e' {
                    skip(buf, i);
                    skip(buf, i);
                }
                *i += 1;
            }
            b'0'..=b'9' => {
                let _ = read_bytes(buf, i);
            }
            other => panic!("bad bencode {other} at {i}"),
        }
    }
}

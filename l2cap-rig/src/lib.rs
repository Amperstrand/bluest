//! What the two programs of the rig agree on: a header, a byte stream, a hash.
//!
//! The pump sends `MAGIC` (8 bytes) then the payload length as a little-endian
//! `u64`, then exactly that many payload bytes — a fixed stream both sides can
//! generate ([`payload_byte`]). The sink reads the header, then exactly that
//! many bytes, hashing what *arrived*, and answers
//! with one line: `OK <length> <hash>`, or `SHORT <got> <hash>` if the channel
//! ended first. The pump compares the hash with the one over the bytes it
//! *sent*: a link that drops bytes shows as a mismatch, a link that stalls as
//! a timeout.

#![forbid(unsafe_code)]

pub const MAGIC: &[u8; 8] = b"L2CAPRG1";
pub const HEADER_LEN: usize = 16;

/// The payload byte at `index`: a fixed xorshift64* stream, so both sides
/// compute the same bytes without exchanging them.
pub fn payload_byte(index: u64) -> u8 {
    let mut x = index
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(0x2545_F491_4F6C_DD1D);
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    x as u8
}

/// FNV-1a over 64 bits — no dependency, and enough to tell "the same bytes" from "not".
#[derive(Clone, Copy)]
pub struct Fnv1a(u64);

impl Fnv1a {
    pub fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    pub fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01B3);
        }
    }

    pub fn finish(&self) -> u64 {
        self.0
    }
}

impl Default for Fnv1a {
    fn default() -> Self {
        Self::new()
    }
}

pub fn header(payload_len: u64) -> [u8; HEADER_LEN] {
    let mut h = [0u8; HEADER_LEN];
    h[..8].copy_from_slice(MAGIC);
    h[8..].copy_from_slice(&payload_len.to_le_bytes());
    h
}

/// The length a header names, or `None` if it is not this rig's header.
pub fn header_len(bytes: &[u8]) -> Option<u64> {
    if bytes.len() < HEADER_LEN || &bytes[..8] != MAGIC {
        return None;
    }
    let mut len = [0u8; 8];
    len.copy_from_slice(&bytes[8..16]);
    Some(u64::from_le_bytes(len))
}

/// `--name value` and `--name=value`, from a list of `--flag value` arguments.
pub fn arg(args: &[String], name: &str) -> Option<String> {
    let long = format!("--{name}=");
    if let Some(v) = args.iter().find_map(|a| a.strip_prefix(&long)) {
        return Some(v.to_string());
    }
    let flag = format!("--{name}");
    args.iter()
        .position(|a| a == &flag)
        .and_then(|i| args.get(i + 1))
        .filter(|v| !v.starts_with("--"))
        .cloned()
}

/// A decimal number, or hexadecimal with a `0x` prefix — PSMs are written in
/// hex by convention (`0x80`–`0xff` is the LE range), and a parser that knew
/// only decimal refused `--psm 0x81` the first time the sink was run.
pub fn parse_u64(text: &str) -> Option<u64> {
    let text = text.trim();
    match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

pub fn arg_u64(args: &[String], name: &str, default: u64) -> Result<u64, String> {
    match arg(args, name) {
        None => Ok(default),
        Some(v) => parse_u64(&v).ok_or_else(|| format!("--{name}: not a number: {v}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_names_its_length_and_nothing_else_does() {
        let h = header(4 * 1024 * 1024 + 1);
        assert_eq!(header_len(&h), Some(4 * 1024 * 1024 + 1));
        assert_eq!(header_len(b"L2CAPRG1"), None);
        assert_eq!(header_len(b"NOTTHIS!\0\0\0\0\0\0\0\0"), None);
    }

    #[test]
    fn the_stream_is_deterministic_and_the_hash_discerns() {
        assert_eq!(payload_byte(0), payload_byte(0));
        assert_ne!(payload_byte(0), payload_byte(1));
        let mut a = Fnv1a::new();
        let mut b = Fnv1a::new();
        a.write(&[1, 2, 3]);
        b.write(&[1, 2, 4]);
        assert_ne!(a.finish(), b.finish());
    }

    #[test]
    fn a_dropped_byte_changes_the_hash() {
        let payload: Vec<u8> = (0..100_000u64).map(payload_byte).collect();
        let mut whole = Fnv1a::new();
        whole.write(&payload);
        let mut less = Fnv1a::new();
        less.write(&payload[..50_000]);
        less.write(&payload[50_001..]);
        assert_ne!(whole.finish(), less.finish());
    }

    #[test]
    fn arguments_in_both_forms() {
        let args: Vec<String> = ["--psm", "0x81", "--chunk=512", "positional"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(arg(&args, "psm").as_deref(), Some("0x81"));
        assert_eq!(arg(&args, "chunk").as_deref(), Some("512"));
        assert_eq!(arg(&args, "name"), None);
    }

    #[test]
    fn numbers_in_decimal_and_in_hexadecimal() {
        assert_eq!(parse_u64("129"), Some(129));
        assert_eq!(parse_u64("0x81"), Some(0x81));
        assert_eq!(parse_u64("0X81"), Some(0x81));
        assert_eq!(parse_u64(" 4096 "), Some(4096));
        assert_eq!(parse_u64("four"), None);
        assert_eq!(parse_u64("0x"), None);
        assert_eq!(parse_u64("-1"), None);
        let args: Vec<String> = ["--psm", "0x81"].iter().map(|s| s.to_string()).collect();
        assert_eq!(arg_u64(&args, "psm", 1), Ok(0x81));
        assert_eq!(arg_u64(&args, "chunk", 512), Ok(512));
    }
}

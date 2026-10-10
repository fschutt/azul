//! Voucher codes (D57, §13.4): 128 random bits as base32 with a checksum, grouped for typing and
//! printing, also encoded in a QR code. Turso stores only the code's hash (`vouchers.code_hash`).

use crate::{b32, random_bytes};

/// Alphabet of RFC 4648 base32, lowercase; codes are compared case-insensitively and without separators.
const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// Generates a new code: `AZ-xxxxx-xxxxx-xxxxx-xxxxx-xxxxx-xxx` (26 base32 chars + 2 check chars).
pub fn generate() -> String {
    let mut raw = [0u8; 16];
    random_bytes(&mut raw);
    encode(&raw)
}

pub fn encode(raw: &[u8; 16]) -> String {
    let body = b32(raw);
    let check = checksum(&body);
    let full: String = format!("{body}{check}");
    // base32 and its checksum are ASCII, so the lossy form is the text itself
    let groups: Vec<String> = full
        .as_bytes()
        .chunks(5)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect();
    format!("AZ-{}", groups.join("-")).to_ascii_uppercase()
}

fn checksum(body: &str) -> String {
    let h = blake3::hash(body.as_bytes());
    let b = h.as_bytes();
    let idx1 = (b[0] as usize) % 32;
    let idx2 = (b[1] as usize) % 32;
    format!("{}{}", ALPHABET[idx1] as char, ALPHABET[idx2] as char)
}

/// Normalizes a typed or scanned code (`az-abcde-...`, with or without dashes, any case) and checks it.
pub fn normalize(input: &str) -> Option<String> {
    let s: String = input
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let s = s.strip_prefix("az").unwrap_or(&s);
    if s.len() != 28 {
        return None;
    }
    let (body, check) = s.split_at(26);
    if !body.bytes().all(|b| ALPHABET.contains(&b)) || checksum(body) != check {
        return None;
    }
    Some(format!("AZ{}", s).to_ascii_uppercase())
}

/// The hash stored in Turso (hex BLAKE3 of the normalized code), never the code.
pub fn hash(normalized: &str) -> String {
    blake3::hash(format!("azlin-voucher-v1:{normalized}").as_bytes())
        .to_hex()
        .to_string()
}

/// The phase-0 test vouchers (§13.4 mock rules).
pub const TEST_ONE_MONTH: &str = "AZLIN-TEST-1M";
pub const TEST_EUR10: &str = "AZLIN-TEST-EUR10";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let code = generate();
        assert!(code.starts_with("AZ-"));
        let n = normalize(&code).unwrap();
        assert_eq!(normalize(&code.to_lowercase()).unwrap(), n);
        assert_eq!(normalize(&code.replace('-', " ")).unwrap(), n);
        let mut bad = code.clone();
        let last = bad.pop().unwrap();
        bad.push(if last == 'A' { 'B' } else { 'A' });
        assert!(normalize(&bad).is_none());
        assert_eq!(hash(&n).len(), 64);
    }
}

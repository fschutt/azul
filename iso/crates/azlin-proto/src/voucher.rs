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
    // the printed `AZ-` is two letters more than a code's 28; a code typed without it may
    // itself begin with "az" (about 1 in 1024), so the prefix is taken off only when it is there
    // (TESTREVIEW27 voucher.rs:72: stripped from a 28-letter code, that code was refused)
    let s = match s.len() {
        28 => s.as_str(),
        30 => s.strip_prefix("az")?,
        _ => return None,
    };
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

    /// TESTREVIEW27 (voucher.rs:72): what is not the code is refused - a changed body letter, a
    /// letter too few or too many, letters outside the alphabet - and a code typed without its
    /// `AZ-` reads as the code, also one whose body itself begins with "az", which the prefix's
    /// removal refused before.
    #[test]
    fn a_code_is_read_whole_or_not_at_all() {
        // a fixed code: whether a changed letter happens to keep the checksum (1 in 1024) is
        // then the same at every run, never a flaky test
        let code = encode(&[0x3C; 16]);
        let n = normalize(&code).expect("a code");
        let bare: String = code
            .trim_start_matches("AZ-")
            .chars()
            .filter(|c| *c != '-')
            .collect();
        assert_eq!(bare.len(), 28);
        assert_eq!(normalize(&bare), Some(n.clone()), "without its AZ-");
        // a body letter changed (the check letters stay)
        let mut changed: Vec<char> = bare.chars().collect();
        changed[3] = if changed[3] == 'A' { 'B' } else { 'A' };
        let changed: String = changed.into_iter().collect();
        assert_eq!(normalize(&changed), None, "a body letter changed");
        assert_eq!(normalize(&bare[..27]), None, "27 letters");
        assert_eq!(normalize(&format!("{bare}A")), None, "29 letters");
        for outside in ['0', '1', '8', '9'] {
            let mut odd: Vec<char> = bare.chars().collect();
            odd[0] = outside;
            let odd: String = odd.into_iter().collect();
            assert_eq!(normalize(&odd), None, "{outside} is not in the alphabet");
        }
        // a code whose body begins with "az" (raw bits 00000 11001 ...)
        let mut raw = [0x5Au8; 16];
        raw[0] = 0x06;
        raw[1] = 0x40;
        let az = encode(&raw);
        assert!(az.starts_with("AZ-AZ"), "{az}");
        let az_n = normalize(&az).expect("the printed code");
        let az_bare: String = az
            .trim_start_matches("AZ-")
            .chars()
            .filter(|c| *c != '-')
            .collect();
        assert!(az_bare.starts_with("AZ"), "{az_bare}");
        assert_eq!(
            normalize(&az_bare),
            Some(az_n.clone()),
            "typed without its AZ-"
        );
        assert_eq!(normalize(&az_bare.to_lowercase()), Some(az_n));
    }
}

//! Hexadecimal and base64url, the two texts the container uses (ids and hashes in the manifest, the
//! etag). Small and strict: a text that is not exactly these digits is no value.

/// Lower-case hexadecimal.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    out
}

fn nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

/// The bytes of exactly `N * 2` lower-case hexadecimal digits.
#[must_use]
pub fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let digits = text.as_bytes();
    if digits.len() != N * 2 {
        return None;
    }
    let mut out = [0u8; N];
    for (slot, pair) in out.iter_mut().zip(digits.as_chunks::<2>().0) {
        *slot = (nibble(pair[0])? << 4) | nibble(pair[1])?;
    }
    Some(out)
}

/// The bytes of lower-case hexadecimal digits of any even number: a public key of a suite, whose size the caller checks.
#[must_use]
pub fn unhex_vec(text: &str) -> Option<Vec<u8>> {
    let digits = text.as_bytes();
    if !digits.len().is_multiple_of(2) {
        return None;
    }
    digits.as_chunks::<2>().0.iter().map(|pair| Some((nibble(pair[0])? << 4) | nibble(pair[1])?)).collect()
}

/// base64url without padding (RFC 4648, section 5).
#[must_use]
pub fn base64url(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).copied().map_or(0, u32::from);
        let b2 = chunk.get(2).copied().map_or(0, u32::from);
        let word = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(DIGITS[((word >> 18) & 63) as usize]));
        out.push(char::from(DIGITS[((word >> 12) & 63) as usize]));
        if chunk.len() > 1 {
            out.push(char::from(DIGITS[((word >> 6) & 63) as usize]));
        }
        if chunk.len() > 2 {
            out.push(char::from(DIGITS[(word & 63) as usize]));
        }
    }
    out
}

/// Standard base64 with padding (RFC 4648, section 4): the form of a hash in a content security policy (`'sha256-...'`).
#[must_use]
pub fn base64_std(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).copied().map_or(0, u32::from);
        let b2 = chunk.get(2).copied().map_or(0, u32::from);
        let word = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(DIGITS[((word >> 18) & 63) as usize]));
        out.push(char::from(DIGITS[((word >> 12) & 63) as usize]));
        out.push(if chunk.len() > 1 { char::from(DIGITS[((word >> 6) & 63) as usize]) } else { '=' });
        out.push(if chunk.len() > 2 { char::from(DIGITS[(word & 63) as usize]) } else { '=' });
    }
    out
}

#[cfg(test)]
#[path = "text_test.rs"]
mod tests;

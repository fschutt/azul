//! The little of DER that this program reads: the two dates and the names of a certificate, so that
//! `azproxy status` can say how many days one has left and for which hosts it is. Nothing here checks a signature or a chain: that is
//! the TLS provider's work at the handshake. A certificate that this reader cannot read is refused when it is stored, so a
//! certificate that is stored always has dates.
//!
//! The reader takes definite lengths of up to four bytes and the tags of one byte, and nothing else. Every element is
//! a slice of the input, so a length that points past the end is `None`, never a panic.

/// The most names that are read from one certificate.
pub const MAX_NAMES: usize = 100;

/// `subjectAltName` (2.5.29.17).
static OID_SUBJECT_ALT_NAME: [u8; 3] = [0x55, 0x1D, 0x11];

/// One element: its tag, its content and what follows it.
fn element(bytes: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = bytes.split_first()?;
    if tag & 0x1f == 0x1f {
        return None;
    }
    let (&first, rest) = rest.split_first()?;
    let (length, rest) = if first < 0x80 {
        (usize::from(first), rest)
    } else {
        let count = usize::from(first & 0x7f);
        if count == 0 || count > 4 || rest.len() < count {
            return None;
        }
        let length = rest[..count].iter().fold(0usize, |length, byte| (length << 8) | usize::from(*byte));
        (length, &rest[count..])
    };
    if rest.len() < length {
        return None;
    }
    Some((tag, &rest[..length], &rest[length..]))
}

/// The element that must have `tag`: its content and what follows it.
fn expect(bytes: &[u8], tag: u8) -> Option<(&[u8], &[u8])> {
    let (found, content, rest) = element(bytes)?;
    (found == tag).then_some((content, rest))
}

/// Days since 1970-01-01 of a date of the proleptic Gregorian calendar.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// A `UTCTime` (`YYMMDDHHMMSSZ`) or a `GeneralizedTime` (`YYYYMMDDHHMMSSZ`) as seconds since 1970.
fn time(tag: u8, text: &[u8]) -> Option<u64> {
    let wanted = match tag {
        0x17 => 13,
        0x18 => 15,
        _ => return None,
    };
    if text.len() != wanted || text[wanted - 1] != b'Z' || !text[..wanted - 1].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let number = |from: usize, to: usize| -> Option<i64> { std::str::from_utf8(&text[from..to]).ok()?.parse().ok() };
    let (year, at) = if tag == 0x17 {
        let short = number(0, 2)?;
        (if short < 50 { 2000 + short } else { 1900 + short }, 2)
    } else {
        (number(0, 4)?, 4)
    };
    let (month, day, hour, minute, second) = (number(at, at + 2)?, number(at + 2, at + 4)?, number(at + 4, at + 6)?, number(at + 6, at + 8)?, number(at + 8, at + 10)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second.min(59);
    u64::try_from(seconds).ok()
}

/// What a certificate says about itself that this program shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    /// Seconds since 1970.
    pub not_before: u64,
    /// Seconds since 1970.
    pub not_after: u64,
    /// The DNS names of the `subjectAltName`, lower case, at most [`MAX_NAMES`].
    pub names: Vec<String>,
    /// The public key, as the bytes of the `subjectPublicKey` bit string (32 bytes for Ed25519, the point for ECDSA, the
    /// `RSAPublicKey` for RSA). The TLS code checks that the key of a certificate signs.
    pub public_key: Vec<u8>,
}

/// The names of a `subjectAltName` extension: the `dNSName` entries.
fn dns_names(value: &[u8]) -> Vec<String> {
    let Some((mut names, _)) = expect(value, 0x30) else { return Vec::new() };
    let mut found = Vec::new();
    while let Some((tag, content, rest)) = element(names) {
        names = rest;
        if tag == 0x82 && found.len() < MAX_NAMES && !content.is_empty() && content.iter().all(|byte| byte.is_ascii_graphic()) {
            found.push(String::from_utf8_lossy(content).to_ascii_lowercase());
        }
    }
    found
}

/// The dates and the DNS names of a certificate, or `None` when it is not a certificate this reader can read.
#[must_use]
pub fn facts(certificate: &[u8]) -> Option<Facts> {
    let (certificate, _) = expect(certificate, 0x30)?;
    let (tbs, _) = expect(certificate, 0x30)?;
    let mut rest = tbs;
    if let Some((0xA0, _, after)) = element(rest) {
        rest = after;
    }
    let (_serial, rest) = expect(rest, 0x02)?;
    let (_algorithm, rest) = expect(rest, 0x30)?;
    let (_issuer, rest) = expect(rest, 0x30)?;
    let (validity, rest) = expect(rest, 0x30)?;
    let (not_before_tag, not_before, validity) = element(validity)?;
    let (not_after_tag, not_after, _) = element(validity)?;
    let (_subject, rest) = expect(rest, 0x30)?;
    let (key, mut rest) = expect(rest, 0x30)?;
    let (_key_algorithm, key) = expect(key, 0x30)?;
    let (bits, _) = expect(key, 0x03)?;
    let (&unused, public_key) = bits.split_first()?;
    if unused != 0 || public_key.is_empty() {
        return None;
    }
    let mut names = Vec::new();
    while let Some((tag, content, after)) = element(rest) {
        rest = after;
        if tag != 0xA3 {
            continue;
        }
        let (mut extensions, _) = expect(content, 0x30)?;
        while let Some((0x30, extension, after)) = element(extensions) {
            extensions = after;
            let (oid, extension) = expect(extension, 0x06)?;
            if oid != OID_SUBJECT_ALT_NAME {
                continue;
            }
            let extension = match element(extension) {
                Some((0x01, _, after)) => after,
                _ => extension,
            };
            let (value, _) = expect(extension, 0x04)?;
            names = dns_names(value);
        }
    }
    Some(Facts { not_before: time(not_before_tag, not_before)?, not_after: time(not_after_tag, not_after)?, names, public_key: public_key.to_vec() })
}

#[cfg(test)]
#[path = "der_test.rs"]
mod tests;

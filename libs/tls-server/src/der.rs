//! The little of DER that this program reads: the two dates and the names of a certificate, so that
//! a program can say how many days one has left and for which hosts it is. Nothing here checks a signature or a chain: that is
//! the TLS provider's work at the handshake. A certificate that this reader cannot read is refused when it is stored, so a
//! certificate that is stored always has dates.
//!
//! The reader takes definite lengths of up to four bytes and the tags of one byte, and nothing else. Every element is
//! a slice of the input, so a length that points past the end is `None`, never a panic.

/// The most names that are read from one certificate.
pub const MAX_NAMES: usize = 100;

use std::net::IpAddr;

/// `subjectAltName` (2.5.29.17).
static OID_SUBJECT_ALT_NAME: [u8; 3] = [0x55, 0x1D, 0x11];
/// `authorityKeyIdentifier` (2.5.29.35).
static OID_AUTHORITY_KEY_IDENTIFIER: [u8; 3] = [0x55, 0x1D, 0x23];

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
    /// The addresses of the `subjectAltName`, at most [`MAX_NAMES`].
    pub addresses: Vec<IpAddr>,
    /// The public key, as the bytes of the `subjectPublicKey` bit string (32 bytes for Ed25519, the point for ECDSA, the
    /// `RSAPublicKey` for RSA). The TLS code checks that the key of a certificate signs.
    pub public_key: Vec<u8>,
    /// The serial number: the content octets of the DER INTEGER as the certificate has them, with the zero byte that keeps a number whose
    /// first bit is set positive (RFC 9773 names the certificate by these bytes: `00 87 65 43 21` is `AIdlQyE`).
    pub serial: Vec<u8>,
    /// The `keyIdentifier` of the `authorityKeyIdentifier` extension, when the certificate has one.
    pub authority_key: Option<Vec<u8>>,
    /// Whether the certificate names itself as its issuer: nobody but its own key vouches for it.
    pub self_issued: bool,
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

/// The addresses of a `subjectAltName` extension: the `iPAddress` entries (4 or 16 bytes).
fn addresses(value: &[u8]) -> Vec<IpAddr> {
    let Some((mut names, _)) = expect(value, 0x30) else { return Vec::new() };
    let mut found = Vec::new();
    while let Some((tag, content, rest)) = element(names) {
        names = rest;
        if tag != 0x87 || found.len() >= MAX_NAMES {
            continue;
        }
        if let Ok(four) = <[u8; 4]>::try_from(content) {
            found.push(IpAddr::from(four));
        } else if let Ok(sixteen) = <[u8; 16]>::try_from(content) {
            found.push(IpAddr::from(sixteen));
        }
    }
    found
}

/// The dates and the names of a certificate, or `None` when it is not a certificate this reader can read.
#[must_use]
pub fn facts(certificate: &[u8]) -> Option<Facts> {
    let (certificate, _) = expect(certificate, 0x30)?;
    let (tbs, _) = expect(certificate, 0x30)?;
    let mut rest = tbs;
    if let Some((0xA0, _, after)) = element(rest) {
        rest = after;
    }
    let (serial, rest) = expect(rest, 0x02)?;
    let (_algorithm, rest) = expect(rest, 0x30)?;
    let (issuer, rest) = expect(rest, 0x30)?;
    let (validity, rest) = expect(rest, 0x30)?;
    let (not_before_tag, not_before, validity) = element(validity)?;
    let (not_after_tag, not_after, _) = element(validity)?;
    let (subject, rest) = expect(rest, 0x30)?;
    let (key, mut rest) = expect(rest, 0x30)?;
    let (_key_algorithm, key) = expect(key, 0x30)?;
    let (bits, _) = expect(key, 0x03)?;
    let (&unused, public_key) = bits.split_first()?;
    if unused != 0 || public_key.is_empty() {
        return None;
    }
    let mut names = Vec::new();
    let mut named_addresses = Vec::new();
    let mut authority_key = None;
    while let Some((tag, content, after)) = element(rest) {
        rest = after;
        if tag != 0xA3 {
            continue;
        }
        let (mut extensions, _) = expect(content, 0x30)?;
        while let Some((0x30, extension, after)) = element(extensions) {
            extensions = after;
            let (oid, extension) = expect(extension, 0x06)?;
            if oid != OID_SUBJECT_ALT_NAME && oid != OID_AUTHORITY_KEY_IDENTIFIER {
                continue;
            }
            let extension = match element(extension) {
                Some((0x01, _, after)) => after,
                _ => extension,
            };
            let (value, _) = expect(extension, 0x04)?;
            if oid == OID_SUBJECT_ALT_NAME {
                names = dns_names(value);
                named_addresses = addresses(value);
            } else if let Some((identifier, _)) = expect(value, 0x30) {
                // `[0] keyIdentifier` is the first member, when there is one; the other members are not read.
                if let Some((0x80, key, _)) = element(identifier) {
                    authority_key = Some(key.to_vec());
                }
            }
        }
    }
    Some(Facts { not_before: time(not_before_tag, not_before)?, not_after: time(not_after_tag, not_after)?, names, addresses: named_addresses, public_key: public_key.to_vec(), serial: serial.to_vec(), authority_key, self_issued: issuer == subject })
}

/// `organizationName` (2.5.4.10) and `commonName` (2.5.4.3): the two that name an issuer to a person.
static OID_ORGANIZATION: [u8; 3] = [0x55, 0x04, 0x0A];
static OID_COMMON_NAME: [u8; 3] = [0x55, 0x04, 0x03];

/// The text of the attribute `wanted` of a name.
fn attribute(name: &[u8], wanted: &[u8]) -> Option<String> {
    let mut sets = name;
    while let Some((0x31, set, after)) = element(sets) {
        sets = after;
        let (pair, _) = expect(set, 0x30)?;
        let (oid, value) = expect(pair, 0x06)?;
        let (_, text, _) = element(value)?;
        if oid == wanted {
            let text: String = String::from_utf8_lossy(text).chars().filter(|c| !c.is_control()).take(64).collect();
            return Some(text.trim().to_string()).filter(|text| !text.is_empty());
        }
    }
    None
}

/// Who issued a certificate, as it says itself (the organization, else the common name; plain text of at most 64 characters), and
/// whether it is its own issuer. The words prove nothing: the chain does, and that is the work of the TLS code.
#[must_use]
pub fn issuer(certificate: &[u8]) -> Option<(String, bool)> {
    let (certificate, _) = expect(certificate, 0x30)?;
    let (tbs, _) = expect(certificate, 0x30)?;
    let mut rest = tbs;
    if let Some((0xA0, _, after)) = element(rest) {
        rest = after;
    }
    let (_serial, rest) = expect(rest, 0x02)?;
    let (_algorithm, rest) = expect(rest, 0x30)?;
    let (issuer, rest) = expect(rest, 0x30)?;
    let (_validity, rest) = expect(rest, 0x30)?;
    let (subject, _) = expect(rest, 0x30)?;
    let name = attribute(issuer, &OID_ORGANIZATION).or_else(|| attribute(issuer, &OID_COMMON_NAME)).unwrap_or_default();
    Some((name, issuer == subject))
}

/// The year, the month and the day (proleptic Gregorian calendar) of seconds since 1970.
fn civil(seconds: u64) -> (i64, i64, i64) {
    let days = i64::try_from(seconds / 86_400).unwrap_or(i64::MAX / 2);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_part = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_part + 2) / 5 + 1;
    let month = if month_part < 10 { month_part + 3 } else { month_part - 9 };
    (year_of_era + era * 400 + i64::from(month <= 2), month, day)
}

/// Seconds since 1970 as `2026-02-01 11:20 UTC`.
#[must_use]
pub fn utc_text(seconds: u64) -> String {
    let (year, month, day) = civil(seconds);
    let rest = seconds % 86_400;
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02} UTC", rest / 3600, rest % 3600 / 60)
}

/// Seconds since 1970 as the text of a `UTCTime` (`YYMMDDHHMMSSZ`), which ends with the year 2049; `None` after it.
#[must_use]
pub fn utc_time(seconds: u64) -> Option<String> {
    let (year, month, day) = civil(seconds);
    let rest = seconds % 86_400;
    (year < 2050).then(|| format!("{:02}{month:02}{day:02}{:02}{:02}{:02}Z", year % 100, rest / 3600, rest % 3600 / 60, rest % 60))
}

/// A time of RFC 3339 (`2026-12-15T04:05:06Z`, a fraction of a second and an offset `+01:00` allowed) as seconds since 1970; `None` for
/// anything else. What an ACME server writes for a window of renewal.
#[must_use]
pub fn rfc3339(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20 || !text.is_ascii() || bytes[4] != b'-' || bytes[7] != b'-' || !matches!(bytes[10], b'T' | b't' | b' ') || bytes[13] != b':' || bytes[16] != b':' {
        return None;
    }
    let number = |from: usize, to: usize| -> Option<i64> { text.get(from..to).filter(|digits| digits.bytes().all(|byte| byte.is_ascii_digit())).and_then(|digits| digits.parse().ok()) };
    let (year, month, day, hour, minute, second) = (number(0, 4)?, number(5, 7)?, number(8, 10)?, number(11, 13)?, number(14, 16)?, number(17, 19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let mut at = 19;
    if bytes[at] == b'.' {
        at += 1;
        let digits = bytes[at..].iter().take_while(|byte| byte.is_ascii_digit()).count();
        if digits == 0 {
            return None;
        }
        at += digits;
    }
    let offset = match bytes.get(at)? {
        b'Z' | b'z' if at + 1 == bytes.len() => 0,
        sign @ (b'+' | b'-') if at + 6 == bytes.len() && bytes[at + 3] == b':' => {
            let (hours, minutes) = (number(at + 1, at + 3)?, number(at + 4, at + 6)?);
            if hours > 23 || minutes > 59 {
                return None;
            }
            let seconds = hours * 3600 + minutes * 60;
            if *sign == b'+' {
                -seconds
            } else {
                seconds
            }
        }
        _ => return None,
    };
    let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second.min(59) + offset;
    u64::try_from(seconds).ok()
}

#[cfg(test)]
#[path = "der_test.rs"]
mod tests;

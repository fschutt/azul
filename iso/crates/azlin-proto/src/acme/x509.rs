//! What the ACME code reads from an X.509 certificate: its validity and its public key. The node
//! checks the whole chain with webpki before serving it; the token server needs only these two to
//! know when to renew and that the CA certified the key the node asked for.

use crate::der::{expect, tlv, whole};

/// `notBefore` and `notAfter` of a DER certificate, unix seconds (UTCTime and GeneralizedTime).
pub fn validity(der: &[u8]) -> Option<(i64, i64)> {
    let validity = tbs_field(der, 3)?;
    let (_, validity) = expect(validity, 0x30)?;
    let (before_len, _) = tlv(validity)?;
    let time = |b: &[u8]| -> Option<i64> {
        let tag = *b.first()?;
        let (_, value) = tlv(b)?;
        parse_time(tag, std::str::from_utf8(value).ok()?)
    };
    Some((time(validity)?, time(validity.get(before_len..)?)?))
}

/// The SubjectPublicKeyInfo of a DER certificate, whole (what a CSR's [`super::csr::Csr::spki`]
/// is compared with).
pub fn spki(der: &[u8]) -> Option<Vec<u8>> {
    let field = tbs_field(der, 5)?;
    if field.first() != Some(&0x30) {
        return None;
    }
    whole(field).map(<[u8]>::to_vec)
}

/// The tbsCertificate's fields from the `n`th on, the optional `[0]` version not counted:
/// 0 serial, 1 signature, 2 issuer, 3 validity, 4 subject, 5 subjectPublicKeyInfo.
fn tbs_field(der: &[u8], n: usize) -> Option<&[u8]> {
    let (_, cert) = expect(der, 0x30)?; // Certificate
    let (_, tbs) = expect(cert, 0x30)?; // tbsCertificate
    let mut rest = tbs;
    if rest.first() == Some(&0xa0) {
        let (len, _) = tlv(rest)?;
        rest = rest.get(len..)?;
    }
    for _ in 0..n {
        let (len, _) = tlv(rest)?;
        rest = rest.get(len..)?;
    }
    Some(rest)
}

/// An X.509 `Time`: UTCTime (`YYMMDDHHMMSSZ`, years 1950-2049) or GeneralizedTime
/// (`YYYYMMDDHHMMSSZ`).
pub fn parse_time(tag: u8, s: &str) -> Option<i64> {
    let s = s.strip_suffix('Z')?;
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (year, rest) = match (tag, s.len()) {
        (0x17, 12) => {
            let yy: i64 = s.get(..2)?.parse().ok()?;
            (if yy >= 50 { 1900 + yy } else { 2000 + yy }, s.get(2..)?)
        }
        (0x18, 14) => (s.get(..4)?.parse().ok()?, s.get(4..)?),
        _ => return None,
    };
    let two = |i: usize| -> Option<i64> { rest.get(i..i + 2)?.parse().ok() };
    let (month, day) = (two(0)?, two(2)?);
    let (hour, minute, second) = (two(4)?, two(6)?, two(8)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 {
        return None;
    }
    let days = crate::time::days_from_civil(year, month as u32, day as u32);
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

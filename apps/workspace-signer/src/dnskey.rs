//! The public key in DNS, in the form of the Domain Connect specification: TXT records under
//! `<key name>.<syncPubKeyDomain>` (`_dcpubkeyv1.azlin.io`), one per part of the key, each
//!
//! ```text
//! p=<part number, from 1>,a=<algorithm, RS256>,d=<a piece of the base64 of the key>
//! ```
//!
//! The data is the base64 of a `SubjectPublicKeyInfo` (a bare public key, not a certificate, even
//! where the specification says "x509"). A piece is at most [`CHUNK`] characters, so that a record
//! stays under the 255 bytes of one TXT string. The `a=` field is always written: the specification
//! lets it default to RS256, but the debug tool of the project refuses a record without it.
//!
//! [`parse`] is what a provider (and the provider simulator of the testbeds) does with the records
//! it finds: strict about the part numbers, the algorithm and the size, because a provider that is
//! lenient here verifies a signature against a half key.

use std::collections::BTreeMap;

use crate::rs256::{base64_decode, base64_encode, Algorithm, KeyError, PublicKey};

/// The characters of the key in one record.
pub const CHUNK: usize = 150;
/// The most parts (and records) a key may have: a 4096-bit key needs 5.
pub const MAX_PARTS: usize = 8;

/// Why the records are not a key. The text is for the operator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DnsKeyError {
    /// No record at all.
    NoRecords,
    /// More records than [`MAX_PARTS`].
    TooManyParts,
    /// A record is not `p=..,a=..,d=..` (its position in the list is named).
    Malformed { record: usize },
    /// Two records have the same part number.
    DuplicatePart { part: u32 },
    /// The parts do not run from 1 without a gap.
    MissingPart { part: u32 },
    /// The algorithm is not one this code knows.
    Algorithm { name: String },
    /// The parts name different algorithms.
    MixedAlgorithms,
    /// The data is not base64, or not a public key, or of a size that is refused.
    Key(KeyError),
}

impl std::fmt::Display for DnsKeyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DnsKeyError::NoRecords => write!(f, "there is no key record"),
            DnsKeyError::TooManyParts => write!(f, "the key has more than {MAX_PARTS} parts"),
            DnsKeyError::Malformed { record } => write!(f, "record {record} is not of the form p=1,a=RS256,d=..."),
            DnsKeyError::DuplicatePart { part } => write!(f, "the part {part} is there twice"),
            DnsKeyError::MissingPart { part } => write!(f, "the part {part} is missing"),
            DnsKeyError::Algorithm { name } => write!(f, "the algorithm {name:?} is not known"),
            DnsKeyError::MixedAlgorithms => write!(f, "the parts name different algorithms"),
            DnsKeyError::Key(why) => write!(f, "the key is not usable: {why}"),
        }
    }
}

impl std::error::Error for DnsKeyError {}

/// The records of `key`, in order, as the text of each TXT record.
///
/// # Errors
///
/// The key could not be written.
pub fn records(key: &PublicKey, algorithm: Algorithm) -> Result<Vec<String>, KeyError> {
    let text = base64_encode(&key.to_spki_der()?);
    let bytes = text.as_bytes();
    Ok(bytes
        .chunks(CHUNK)
        .enumerate()
        .map(|(n, piece)| format!("p={},a={},d={}", n + 1, algorithm.dns_id(), String::from_utf8_lossy(piece)))
        .collect())
}

/// The key the records hold.
///
/// # Errors
///
/// See [`DnsKeyError`].
pub fn parse(records: &[String]) -> Result<(PublicKey, Algorithm), DnsKeyError> {
    if records.is_empty() {
        return Err(DnsKeyError::NoRecords);
    }
    if records.len() > MAX_PARTS {
        return Err(DnsKeyError::TooManyParts);
    }
    let mut parts: BTreeMap<u32, String> = BTreeMap::new();
    let mut algorithm: Option<Algorithm> = None;
    for (index, record) in records.iter().enumerate() {
        let position = index + 1;
        let mut part: Option<u32> = None;
        let mut data: Option<&str> = None;
        let mut named: Option<&str> = None;
        for field in record.trim().trim_matches('"').split(',') {
            let Some((name, value)) = field.split_once('=') else {
                return Err(DnsKeyError::Malformed { record: position });
            };
            match name.trim() {
                "p" => part = value.trim().parse().ok(),
                "a" => named = Some(value.trim()),
                "d" => data = Some(value.trim()),
                _ => {}
            }
        }
        let (Some(part), Some(data)) = (part, data) else {
            return Err(DnsKeyError::Malformed { record: position });
        };
        // `a=` may be left out: the specification's default is RS256.
        let this = match named {
            None => Algorithm::RsaSha256,
            Some(name) => Algorithm::from_dns_id(name).ok_or_else(|| DnsKeyError::Algorithm { name: name.chars().take(32).collect() })?,
        };
        match algorithm {
            None => algorithm = Some(this),
            Some(before) if before != this => return Err(DnsKeyError::MixedAlgorithms),
            Some(_) => {}
        }
        if parts.insert(part, data.to_string()).is_some() {
            return Err(DnsKeyError::DuplicatePart { part });
        }
    }
    let mut joined = String::new();
    for expected in 1..=u32::try_from(parts.len()).unwrap_or(u32::MAX) {
        match parts.get(&expected) {
            Some(piece) => joined.push_str(piece),
            None => return Err(DnsKeyError::MissingPart { part: expected }),
        }
    }
    let der = base64_decode(&joined).ok_or(DnsKeyError::Key(KeyError::Unreadable))?;
    let key = PublicKey::from_spki_der(&der).map_err(DnsKeyError::Key)?;
    Ok((key, algorithm.unwrap_or(Algorithm::RsaSha256)))
}

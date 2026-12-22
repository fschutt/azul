//! What the owner of a drive sees of the links it made ("My links"): beside the sealed list of a share
//! (`.azlin/shares/<id>.azs`, which only the link opens) lies a RECORD (`.azlin/shares/<id>.own`), sealed with the
//! drive's key. Every device of the drive reads it, and nobody else: the bucket holds ciphertext.
//!
//! ```text
//!   bytes  0  24  AZX header: kind File, format version 1, suite 3, key id = the share's id
//!         24  24  nonce (random)
//!         48   *  XChaCha20-Poly1305(the record), then its 16-byte tag
//!   key = BLAKE3 derive_key(RECORD_CONTEXT, drive key)
//!   aad = the 24 header bytes || "AZS1 owner record v1" || the share's id (16 bytes)
//! ```
//!
//! What stands in a record is the caller's. It holds the whole link, so that it can be copied again. That gives
//! nothing away: whoever has the drive's key reads every file anyway.

// panic = "abort" in every shipped profile, and this module reads bytes other people wrote: no
// unwrap, expect, panic, todo or unreachable in its shipped code (ARCH28 RF50).
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unreachable, clippy::todo, clippy::unimplemented)
)]

use azul_crypto::{
    aead::{aead_open_with_nonce, aead_seal_with_nonce, AeadAlg},
    header::{Header, Kind, HEADER_BYTES},
    registry::SUITE_STRONG_1024,
};

use crate::{
    crypto::{random_bytes, share::SHARES_PREFIX, CryptoError, DriveKey, KeyId, Zeroizing, NONCE_LEN, TAG_LEN},
    encrypted::EncryptedDrive,
    limits::Limit,
    ops::list_all,
    Drive, DriveError,
};

const RECORD_CONTEXT: &str = "Azlin 2026-12-22 drive key: own records of links";
const LABEL: &[u8] = b"AZS1 owner record v1";
const VERSION: u8 = 1;
/// The largest record: a link has some thousand bytes, and a path at most a thousand.
pub const RECORD_MAX: usize = 1 << 20;
const RECORD_LIMIT: Limit = Limit::new("the record of a link", RECORD_MAX as u64 + 1024);

/// `.azlin/shares/<id hex>.own`.
#[must_use]
pub fn record_key(share: &KeyId) -> String {
    format!("{SHARES_PREFIX}{}.own", share.to_hex())
}

fn share_of(key: &str) -> Option<KeyId> {
    KeyId::from_hex(key.strip_prefix(SHARES_PREFIX)?.strip_suffix(".own")?)
}

fn aad(header: &[u8], share: &KeyId) -> Vec<u8> {
    [header, LABEL, &share.0].concat()
}

fn seal(key: &DriveKey, share: &KeyId, record: &[u8]) -> Result<Vec<u8>, CryptoError> {
    if record.len() > RECORD_MAX {
        return Err(CryptoError::Damaged(String::from("the record of a link is too long")));
    }
    let header = Header::new(Kind::File, VERSION, SUITE_STRONG_1024, azul_crypto::KeyId(share.0)).to_bytes();
    let mut nonce = [0u8; NONCE_LEN];
    random_bytes(&mut nonce)?;
    let sealing = key.derive(RECORD_CONTEXT);
    let sealed = aead_seal_with_nonce(AeadAlg::XChaCha20Poly1305, &sealing[..], &nonce, &aad(&header, share), record)
        .map_err(|_| CryptoError::Damaged(String::from("the cipher refused to seal the record of a link")))?;
    Ok([&header[..], &nonce, &sealed].concat())
}

fn open(key: &DriveKey, share: &KeyId, bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    let damaged = |why: &str| CryptoError::Damaged(format!("the record of a link: {why}"));
    let (header, rest) = bytes.split_at_checked(HEADER_BYTES).ok_or_else(|| damaged("it is cut"))?;
    let (nonce, sealed) = rest.split_at_checked(NONCE_LEN).filter(|(_, s)| s.len() >= TAG_LEN).ok_or_else(|| damaged("it is cut"))?;
    Header::from_bytes(header)
        .map_err(|e| damaged(&e.to_string()))?
        .accepted(Kind::File, VERSION, &[SUITE_STRONG_1024])
        .map_err(|e| CryptoError::Unsupported(format!("the record of a link: {e}")))?;
    let sealing = key.derive(RECORD_CONTEXT);
    aead_open_with_nonce(AeadAlg::XChaCha20Poly1305, &sealing[..], nonce, &aad(header, share), sealed)
        .map_err(|_| CryptoError::WrongKey)
}

/// The shares that have a record in `bucket`.
///
/// # Errors
///
/// What the bucket says.
pub fn records_of(bucket: &dyn Drive) -> Result<Vec<KeyId>, DriveError> {
    Ok(list_all(bucket, SHARES_PREFIX)?.iter().filter_map(|object| share_of(&object.key)).collect())
}

/// Keeps `record` for the share `id` of the drive.
///
/// # Errors
///
/// What the bucket says.
pub fn keep<D: Drive>(drive: &EncryptedDrive<D>, id: &KeyId, record: &[u8]) -> Result<(), DriveError> {
    let at = record_key(id);
    let sealed = seal(&drive.drive_key, id, record).map_err(|e| e.for_key(&at))?;
    drive.inner().put(&at, &sealed)
}

/// The record of the share `id`. `None` when there is none, or one that cannot be read (of an older key, damaged, or
/// too long): it names nothing any more.
///
/// # Errors
///
/// What the bucket says.
pub fn one<D: Drive>(drive: &EncryptedDrive<D>, id: &KeyId) -> Result<Option<Zeroizing<Vec<u8>>>, DriveError> {
    match RECORD_LIMIT.read_from(drive.inner(), &record_key(id)) {
        Ok(bytes) => Ok(open(&drive.drive_key, id, &bytes).ok()),
        // `NotFound`: another device ended the link just now.
        Err(DriveError::NotFound { .. } | DriveError::Corrupt { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The records of the drive's shares, in no order, without those that cannot be read ([`one`]).
///
/// # Errors
///
/// What the bucket says.
pub fn all<D: Drive>(drive: &EncryptedDrive<D>) -> Result<Vec<(KeyId, Zeroizing<Vec<u8>>)>, DriveError> {
    let mut out = Vec::new();
    for id in records_of(drive.inner())? {
        out.extend(one(drive, &id)?.map(|record| (id, record)));
    }
    Ok(out)
}

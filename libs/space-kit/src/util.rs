//! The small helpers of the crate: errors, text forms of bytes, sealing under a symmetric key, and
//! records on a drive.

use azul_crypto::{
    aead::{aead_open, aead_seal, AeadAlg},
    limits::Limits,
    rng::{OsRng, Rng},
};
use azul_storage::{Drive, DriveError, Limit, Precondition};
use base64::{engine::general_purpose::STANDARD_NO_PAD, Engine as _};
use zeroize::Zeroizing;

/// The result of every call of the crate. The error is the storage engine's, so an app shows and
/// sorts it as it does any other error of a drive.
pub type Result<T> = std::result::Result<T, DriveError>;

/// The largest signed entry or record of this crate that is read: 64 KiB.
pub(crate) const RECORD_LIMIT: Limit = Limit::new("a record of a space", 64 * 1024);

pub(crate) fn denied(message: impl Into<String>) -> DriveError {
    DriveError::Denied { message: message.into() }
}

pub(crate) fn invalid(message: impl Into<String>) -> DriveError {
    DriveError::InvalidConfig(message.into())
}

pub(crate) fn corrupt(key: &str, reason: impl Into<String>) -> DriveError {
    DriveError::Corrupt { key: key.to_string(), reason: reason.into() }
}

pub(crate) fn missing(key: impl Into<String>) -> DriveError {
    DriveError::NotFound { key: key.into() }
}

pub(crate) fn conflict(key: impl Into<String>) -> DriveError {
    DriveError::Conflict { key: key.into() }
}

/// An error of azlin-crypto while `what` was made or opened.
pub(crate) fn crypto(what: &str) -> impl Fn(azul_crypto::CryptoError) -> DriveError + '_ {
    move |e| corrupt(what, e.to_string())
}

/// Whether an error is about the drive and not about the one record that was read: it may be gone the
/// next time, and what it stopped has to be said.
///
/// `NotArrived` is about one record. Example: a held file is sealed under the first key of the space, and the file
/// with the older keys is still on its way. The other held files are shown, and this one follows when its key is there.
pub(crate) fn of_the_drive(e: &DriveError) -> bool {
    match e {
        DriveError::Transport(_) | DriveError::Io(_) | DriveError::Service(_) | DriveError::Cancelled => true,
        DriveError::InvalidKey { .. }
        | DriveError::NotFound { .. }
        | DriveError::InvalidRange { .. }
        | DriveError::Denied { .. }
        | DriveError::Locked { .. }
        | DriveError::KeyRefused { .. }
        | DriveError::Protocol(_)
        | DriveError::Unsupported(_)
        | DriveError::InvalidConfig(_)
        | DriveError::Conflict { .. }
        | DriveError::NotArrived { .. }
        | DriveError::Corrupt { .. } => false,
    }
}

/// Seconds since 1970.
pub(crate) fn now() -> u64 {
    #[cfg(test)]
    if let Some(at) = TEST_NOW.with(std::cell::Cell::get) {
        return at;
    }
    azul_storage::time::now_unix()
}

#[cfg(test)]
thread_local! {
    static TEST_NOW: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// While a test holds this, [`now`] says the time of the test, on the thread of the test: the data of 22 December 2026 is looked at on the 28th, whatever
/// the day is. The drive below and its dates go on with the clock of the computer.
#[cfg(test)]
pub(crate) struct ClockAt(());

#[cfg(test)]
impl ClockAt {
    pub(crate) fn set(at: u64) -> ClockAt {
        TEST_NOW.with(|now| now.set(Some(at)));
        ClockAt(())
    }
}

#[cfg(test)]
impl Drop for ClockAt {
    fn drop(&mut self) {
        TEST_NOW.with(|now| now.set(None));
    }
}

pub(crate) fn b64(bytes: &[u8]) -> String {
    STANDARD_NO_PAD.encode(bytes)
}

pub(crate) fn unb64(what: &str, text: &str) -> Result<Vec<u8>> {
    STANDARD_NO_PAD.decode(text).map_err(|_| corrupt(what, "it is not base64"))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// `N` bytes from exactly `2 * N` lower-case hex digits.
pub(crate) fn unhex<const N: usize>(what: &str, text: &str) -> Result<[u8; N]> {
    let bad = || corrupt(what, format!("it is not {N} bytes in hex"));
    if text.len() != N * 2 || !text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(bad());
    }
    let mut out = [0u8; N];
    for (i, byte) in out.iter_mut().enumerate() {
        let pair = text.get(i * 2..i * 2 + 2).ok_or_else(bad)?;
        *byte = u8::from_str_radix(pair, 16).map_err(|_| bad())?;
    }
    Ok(out)
}

pub(crate) fn random<const N: usize>() -> Result<[u8; N]> {
    let mut out = [0u8; N];
    OsRng.fill(&mut out).map_err(|e| DriveError::Io(format!("no random bytes: {e}")))?;
    Ok(out)
}

/// `plain` sealed under the 32-byte `key` (XChaCha20-Poly1305, a random nonce in front), bound to
/// `ad`.
pub(crate) fn seal(what: &str, key: &[u8; 32], ad: &[u8], plain: &[u8]) -> Result<Vec<u8>> {
    aead_seal(AeadAlg::XChaCha20Poly1305, key, ad, plain, &Limits::default(), &mut OsRng)
        .map_err(crypto(what))
}

/// The inverse of [`seal`].
pub(crate) fn unseal(what: &str, key: &[u8; 32], ad: &[u8], sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    aead_open(AeadAlg::XChaCha20Poly1305, key, ad, sealed, &Limits::default()).map_err(crypto(what))
}

/// 32 bytes out of an opened value.
pub(crate) fn key32(what: &str, bytes: &[u8]) -> Result<Zeroizing<[u8; 32]>> {
    let key: [u8; 32] = bytes.try_into().map_err(|_| corrupt(what, "it does not hold a key of 32 bytes"))?;
    Ok(Zeroizing::new(key))
}

/// The bytes at `key`, `None` when there is no such object.
pub(crate) fn read(drive: &dyn Drive, key: &str, limit: Limit) -> Result<Option<Vec<u8>>> {
    match drive.get_limited(key, limit) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(DriveError::NotFound { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Writes `bytes` at `key` when nothing is there. `false` when something is.
pub(crate) fn create(drive: &dyn Drive, key: &str, bytes: &[u8]) -> Result<bool> {
    match drive.put_if(key, bytes, &Precondition::Absent) {
        Ok(_) => Ok(true),
        Err(DriveError::Conflict { .. }) => Ok(false),
        Err(e) => Err(e),
    }
}

/// How often a record is read again and written again while other devices change it.
const UPDATE_ATTEMPTS: usize = 32;

/// Changes the record at `key`: reads it, lets `change` make the new bytes, and writes them only
/// when the record is still the one that was read. `change` runs again when it is not.
pub(crate) fn update<T>(
    drive: &dyn Drive,
    key: &str,
    limit: Limit,
    mut change: impl FnMut(&[u8]) -> Result<(Vec<u8>, T)>,
) -> Result<T> {
    for _ in 0..UPDATE_ATTEMPTS {
        // The tag is read before the bytes: a change between the two reads makes the write below
        // fail, never overwrite.
        let tag = drive
            .head(key)?
            .etag
            .ok_or_else(|| DriveError::Unsupported(String::from("this drive has no entity tags, and a shared record needs them")))?;
        let bytes = drive.get_limited(key, limit)?;
        let (new, out) = change(&bytes)?;
        match drive.put_if(key, &new, &Precondition::Matches(tag)) {
            Ok(_) => return Ok(out),
            Err(DriveError::Conflict { .. }) => {}
            Err(e) => return Err(e),
        }
    }
    Err(conflict(format!("{key} (it kept changing)")))
}

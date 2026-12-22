//! Incoming mail from the drive's own mail server: `azdrive deliver` seals each message to the
//! drive's hybrid drop key (X25519 and ML-KEM-1024, `azlin-drop` suite 5) and `azdrive sync` uploads it
//! to `.azlin/drop/<name>`. A device of the drive opens it here, files it into the encrypted mail
//! folders and deletes the drop. The server never holds the secret half.
//!
//! This is the sibling of [`super::drops`] (AZD1, the Cloudflare Worker's drops). Both live in the
//! same `.azlin/drop/` folder: a drop starts with `AZX` (this module) or `AZD1` (that one), and
//! each opener leaves the other's alone.
//!
//! - The hybrid drop key is one key pair per drive. The public half goes into the server's
//!   `drop.json` ([`public_record`]); the secret half stays in the bucket sealed under a key
//!   derived from the drive key, `.azlin/keys/_drop-hybrid.key` ([`azlin_drop::KeyFile`]). The name
//!   starts with `_`, which no member id can.
//! - A drive-key change makes a NEW pair ([`rotate`], a step of `drops::rotate_drop_key`): the old
//!   pair is kept, sealed under the new drive key, for the drops the server sealed before it had the
//!   new public half ([`MAX_PREVIOUS`] of them). The server is given the new public half from
//!   [`public_record`].
//! - A file that is sealed under ANOTHER drive key is never written over: this device's key was
//!   replaced, and what it would write goes over the key the newer key sealed (`KeyRefused`).
//! - The context of a drop is `drop:<name>` (32 lowercase hex digits), so a drop moved to another
//!   name does not open. The drive's id is the context of the key file.

pub use azlin_drop::DropPublicRecord;
use azlin_drop::{keyfile::KeyFile, plain, DropError, DropSecret};
use zeroize::Zeroizing;

use super::{
    drops::{is_drop_key, permitted, DropFolder, Dropped, IngestReport, DROP_PREFIX, MAX_DROP_LEN},
    keystate::Permit,
    random::OsEntropy,
    CryptoError, DriveKey, KeyId,
};
use crate::{ops::list_all, Drive, DriveError};

/// The hybrid drop key's file in the bucket.
pub const HYBRID_DROP_KEY_FILE: &str = azlin_drop::handover::DROP_KEY_OBJECT;
/// The hybrid drop key before the last key change, and so on: [`previous_file`].
pub const PREVIOUS_HYBRID_DROP_KEY_FILE: &str = ".azlin/keys/_drop-hybrid-previous.key";
/// How many hybrid drop keys from before key changes a drive keeps.
pub const MAX_PREVIOUS: usize = 8;
/// The suites a device opens drops of.
pub const ACCEPTED_SUITES: [u16; 1] = [azlin_drop::SUITE_HYBRID_1024];
/// BLAKE3 `derive_key` context of the key that seals the hybrid drop key in the bucket.
pub const WRAP_CONTEXT: &str = "Azlin 2026-12-09 drive key: hybrid drop key wrapping";

/// The file of the `n`th hybrid drop key before the current one (from 1; the newest first).
#[must_use]
pub fn previous_file(n: usize) -> String {
    if n <= 1 {
        PREVIOUS_HYBRID_DROP_KEY_FILE.to_string()
    } else {
        format!(".azlin/keys/_drop-hybrid-previous-{n}.key")
    }
}

/// What a hybrid drop key file is to the drive key a device holds.
pub(crate) enum Found {
    /// A file this device's drive key opens.
    Key(DropSecret),
    /// A file sealed under ANOTHER drive key (its id): not this device's to read or to write over.
    OtherKey(KeyId),
    /// A file that names this device's drive key and does not open with it.
    Damaged,
    /// No file, or what is there is no hybrid drop key file.
    Nothing,
}

fn refused(e: &DropError, at: &str) -> DriveError {
    DriveError::Corrupt {
        key: at.to_string(),
        reason: format!("the hybrid drop key file is refused ({})", e.code()),
    }
}

/// The key file's reason as a drive error about `at`: a newer version or an unknown suite is
/// `Unsupported` (nothing writes over it), anything else that does not parse is no key file.
fn unreadable(e: &DropError, at: &str) -> Option<DriveError> {
    match e {
        DropError::UnknownSuite(_) | DropError::BadRecord("key file version") => Some(
            CryptoError::Unsupported(format!("the hybrid drop key file ({})", e.code()))
                .for_key(at),
        ),
        _ => None,
    }
}

fn wrapping_key(drive_key: &DriveKey) -> Zeroizing<[u8; 32]> {
    drive_key.derive(WRAP_CONTEXT)
}

/// `secret` sealed under `drive_key` for the drive `drive`.
fn seal(drive_key: &DriveKey, drive: &str, secret: &DropSecret) -> Result<KeyFile, DriveError> {
    KeyFile::seal(
        secret,
        &drive_key.id().0,
        &wrapping_key(drive_key),
        drive.as_bytes(),
        &mut OsEntropy,
    )
    .map_err(|e| refused(&e, HYBRID_DROP_KEY_FILE))
}

/// The key file `at` as a device that holds `drive_key` reads it. A read that failed is its error,
/// never `Nothing`.
pub(crate) fn file_at(
    bucket: &dyn Drive,
    at: &str,
    drive_key: &DriveKey,
    drive: &str,
) -> Result<Found, DriveError> {
    let bytes = match crate::limits::named::KEY_FILE.read_from(bucket, at) {
        Ok(bytes) => bytes,
        Err(DriveError::NotFound { .. } | DriveError::Corrupt { .. }) => return Ok(Found::Nothing),
        Err(e) => return Err(e),
    };
    let file = match KeyFile::parse(&bytes) {
        Ok(file) => file,
        Err(e) => return unreadable(&e, at).map_or(Ok(Found::Nothing), Err),
    };
    if file.wrapped_by() != drive_key.id().0 {
        return Ok(Found::OtherKey(KeyId(file.wrapped_by())));
    }
    match file.open(&wrapping_key(drive_key), drive.as_bytes()) {
        Ok(secret) => Ok(Found::Key(secret)),
        Err(_) => Ok(Found::Damaged),
    }
}

fn another_key(drive: &str, found: &KeyId, held: &DriveKey) -> DriveError {
    DriveError::KeyRefused {
        drive: drive.to_string(),
        reason: format!(
            "the drive's hybrid drop key is sealed under another drive key than this device holds \
             (the file's key is {found}, this device holds {})",
            held.id()
        ),
    }
}

fn damaged(at: &str) -> DriveError {
    DriveError::Corrupt {
        key: at.to_string(),
        reason: String::from(
            "the hybrid drop key file names this drive's key and does not open with it",
        ),
    }
}

/// What the bucket's hybrid drop key file is to `drive_key`, as the key permit's fact: `None` for no
/// file, `OtherKey` for one sealed under another drive key. A damaged file or a read that failed is
/// its error.
pub(crate) fn fact(
    bucket: &dyn Drive,
    drive_key: &DriveKey,
    drive: &str,
) -> Result<Option<super::keystate::DropFile>, DriveError> {
    use super::keystate::DropFile;
    match file_at(bucket, HYBRID_DROP_KEY_FILE, drive_key, drive)? {
        Found::Key(_) => Ok(Some(DropFile::Opens)),
        Found::OtherKey(_) => Ok(Some(DropFile::OtherKey)),
        Found::Damaged => Err(damaged(HYBRID_DROP_KEY_FILE)),
        Found::Nothing => Ok(None),
    }
}

/// The drive's hybrid drop key, opened with its drive key; `None` when the bucket holds none.
///
/// A file sealed under ANOTHER drive key is `KeyRefused` and a damaged one `Corrupt`, as for
/// [`super::drops::load_drop_key`]: the mail waits in the bucket and nothing is deleted.
pub fn load_key(
    bucket: &dyn Drive,
    drive_key: &DriveKey,
    drive: &str,
) -> Result<Option<DropSecret>, DriveError> {
    match file_at(bucket, HYBRID_DROP_KEY_FILE, drive_key, drive)? {
        Found::Key(secret) => Ok(Some(secret)),
        Found::Nothing => Ok(None),
        Found::OtherKey(found) => Err(another_key(drive, &found, drive_key)),
        Found::Damaged => Err(damaged(HYBRID_DROP_KEY_FILE)),
    }
}

/// The hybrid drop keys from before the drive's key changes that `drive_key` opens, the newest
/// first (at most [`MAX_PREVIOUS`]).
pub fn load_previous_keys(
    bucket: &dyn Drive,
    drive_key: &DriveKey,
    drive: &str,
) -> Result<Vec<DropSecret>, DriveError> {
    let mut keys = Vec::new();
    for n in 1..=MAX_PREVIOUS {
        if let Found::Key(secret) = file_at(bucket, &previous_file(n), drive_key, drive)? {
            keys.push(secret);
        }
    }
    Ok(keys)
}

/// The public half of the drive's hybrid drop key as `drop.json` of the mail server holds it;
/// `None` when the drive has none.
pub fn public_record(
    bucket: &dyn Drive,
    drive_key: &DriveKey,
    drive: &str,
) -> Result<Option<DropPublicRecord>, DriveError> {
    let Some(secret) = load_key(bucket, drive_key, drive)? else {
        return Ok(None);
    };
    let public = secret
        .public()
        .map_err(|e| refused(&e, HYBRID_DROP_KEY_FILE))?;
    Ok(Some(DropPublicRecord::of(&public)))
}

/// The key id of the public half of `secret`.
fn id_of(secret: &DropSecret) -> Option<[u8; 16]> {
    secret.public().ok().map(|public| public.key_id())
}

fn new_pair() -> Result<DropSecret, DriveError> {
    DropSecret::generate(&mut OsEntropy)
        .map(|(secret, _public)| secret)
        .map_err(|e| refused(&e, HYBRID_DROP_KEY_FILE))
}

/// Turns the mail server's drops on for an encrypted drive: the drive's hybrid drop key (the
/// bucket's, else a new one sealed under `drive_key` into the bucket). Returns its public half for
/// the server's `drop.json`.
///
/// A file that `drive_key` cannot open is never written over: `KeyRefused` for one sealed under
/// another drive key, `Corrupt` for one that names this key and does not open. A new key is written
/// only where nothing is, conditionally, so a device that did this at the same moment wins.
///
/// `permit` is the key permit's `DropKey` for `drive` ([`super::device::drop_key_permit`]).
///
/// # Errors
///
/// A permit that does not fit (`Denied`), the refusals above, the bucket's.
pub fn enable(
    permit: &Permit,
    bucket: &dyn Drive,
    drive_key: &DriveKey,
    drive: &str,
) -> Result<DropPublicRecord, DriveError> {
    permitted(permit, drive_key, drive)?;
    let record_of = |secret: &DropSecret| {
        secret
            .public()
            .map(|public| DropPublicRecord::of(&public))
            .map_err(|e| refused(&e, HYBRID_DROP_KEY_FILE))
    };
    match file_at(bucket, HYBRID_DROP_KEY_FILE, drive_key, drive)? {
        Found::Key(secret) => record_of(&secret),
        Found::OtherKey(found) => Err(another_key(drive, &found, drive_key)),
        Found::Damaged => Err(damaged(HYBRID_DROP_KEY_FILE)),
        Found::Nothing => {
            let secret = new_pair()?;
            let file = seal(drive_key, drive, &secret)?;
            match super::device::put_new(bucket, HYBRID_DROP_KEY_FILE, &file.to_bytes()) {
                Ok(()) => record_of(&secret),
                // Something is there now: another device's key stands, or a file that is none goes.
                Err(DriveError::Conflict { .. }) => {
                    match file_at(bucket, HYBRID_DROP_KEY_FILE, drive_key, drive)? {
                        Found::Key(first) => record_of(&first),
                        Found::OtherKey(found) => Err(another_key(drive, &found, drive_key)),
                        Found::Damaged => Err(damaged(HYBRID_DROP_KEY_FILE)),
                        Found::Nothing => {
                            bucket.put(HYBRID_DROP_KEY_FILE, &file.to_bytes())?;
                            record_of(&secret)
                        }
                    }
                }
                Err(e) => Err(e),
            }
        }
    }
}

/// Turns the mail server's drops off: the hybrid drop key leaves the bucket (drops still there stay
/// unopened). A file of another drive key is not this device's to delete (`KeyRefused`).
///
/// # Errors
///
/// As [`enable`].
pub fn disable(
    permit: &Permit,
    bucket: &dyn Drive,
    drive_key: &DriveKey,
    drive: &str,
) -> Result<(), DriveError> {
    permitted(permit, drive_key, drive)?;
    match file_at(bucket, HYBRID_DROP_KEY_FILE, drive_key, drive)? {
        Found::OtherKey(found) => return Err(another_key(drive, &found, drive_key)),
        Found::Damaged => return Err(damaged(HYBRID_DROP_KEY_FILE)),
        Found::Key(_) | Found::Nothing => {}
    }
    match bucket.delete(HYBRID_DROP_KEY_FILE) {
        Ok(()) | Err(DriveError::NotFound { .. }) => Ok(()),
        Err(e) => Err(e),
    }
}

/// The key of the previous-key file `at` when `drive_key` opens it.
fn previous_at(
    bucket: &dyn Drive,
    at: &str,
    drive_key: &DriveKey,
    drive: &str,
) -> Result<Option<DropSecret>, DriveError> {
    Ok(match file_at(bucket, at, drive_key, drive)? {
        Found::Key(secret) => Some(secret),
        Found::OtherKey(_) | Found::Damaged | Found::Nothing => None,
    })
}

/// A key change's step: the drive's hybrid drop key (opened with `old`, if there is one) is kept as
/// the previous one sealed with `new` - the ones before it with it, up to [`MAX_PREVIOUS`] - and a
/// new pair takes its place. Run again after a stop at any point: the files are written oldest
/// first, so no key is overwritten before its successor is in place, a key found twice (sealed with
/// `old` and with `new`) is kept once, and `HYBRID_DROP_KEY_FILE` is the LAST file put.
///
/// A file that neither key opens is left as it is: the rotation does not stop on it and does not
/// write over it. Returns whether the drive has a hybrid drop key after the step.
pub(crate) fn rotate(
    bucket: &dyn Drive,
    old: &DriveKey,
    new: &DriveKey,
    drive: &str,
) -> Result<bool, DriveError> {
    // Done already (a resumed change): the file is `new`'s only once its predecessors are written.
    if let Found::Key(_) = file_at(bucket, HYBRID_DROP_KEY_FILE, new, drive)? {
        return Ok(true);
    }
    let Found::Key(current) = file_at(bucket, HYBRID_DROP_KEY_FILE, old, drive)? else {
        return Ok(false);
    };
    let mut history = vec![current];
    for n in 1..=MAX_PREVIOUS {
        let file = previous_file(n);
        let found = match previous_at(bucket, &file, old, drive)? {
            Some(key) => Some(key),
            None => previous_at(bucket, &file, new, drive)?,
        };
        if let Some(key) = found {
            if !history.iter().any(|kept| id_of(kept) == id_of(&key)) {
                history.push(key);
            }
        }
    }
    history.truncate(MAX_PREVIOUS);
    for (n, key) in history.iter().enumerate().rev() {
        let file = previous_file(n + 1);
        bucket.put(&file, &seal(new, drive, key)?.to_bytes())?;
    }
    let fresh = new_pair()?;
    bucket.put(HYBRID_DROP_KEY_FILE, &seal(new, drive, &fresh)?.to_bytes())?;
    Ok(true)
}

/// Forgets the previous hybrid drop keys (the server seals to the new one, the old drops are in).
pub fn forget_previous(bucket: &dyn Drive) -> Result<(), DriveError> {
    for n in 1..=MAX_PREVIOUS {
        match bucket.delete(&previous_file(n)) {
            Ok(()) | Err(DriveError::NotFound { .. }) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// The first bytes of a sealed drop of this module.
const MAGIC: &[u8] = b"AZX";

/// What the opened plaintext of a drop is, as the device's `Dropped`.
fn dropped_of(opened: &[u8]) -> Result<Dropped, DropError> {
    let (meta, message) = plain::decode(opened)?;
    Ok(Dropped {
        received: meta.received,
        folder: match meta.folder {
            azlin_drop::Folder::Inbox => DropFolder::Inbox,
            azlin_drop::Folder::Spam => DropFolder::Spam,
        },
        raw: Zeroizing::new(message.to_vec()),
        keywords: meta.keywords,
        mailbox: meta.mailbox,
        place: meta.place,
    })
}

/// The context a drop's name is sealed under: `drop:<name>`.
#[must_use]
pub fn context_of(name: &str) -> Vec<u8> {
    format!("drop:{name}").into_bytes()
}

/// Opens every hybrid drop in `bucket` (the drive's plain bucket) with `secret`, hands each to
/// `deliver` (which files the message into the encrypted drive) and deletes it once `deliver`
/// returned. An error of `deliver` or of the bucket stops the run: the drops not yet deleted are
/// ingested again the next time, so `deliver` must be idempotent (the mail's stable names are).
/// Drops of another format (AZD1) are not touched and not reported; drops sealed to another key
/// (`wrong-key`: an older one, see [`load_previous_keys`]), damaged or too big stay and are reported.
///
/// # Errors
///
/// The bucket's, and `deliver`'s.
pub fn ingest(
    bucket: &dyn Drive,
    secret: &DropSecret,
    deliver: &mut dyn FnMut(&Dropped) -> Result<(), DriveError>,
) -> Result<IngestReport, DriveError> {
    let mut report = IngestReport::default();
    for object in list_all(bucket, DROP_PREFIX)? {
        if !is_drop_key(&object.key) {
            continue;
        }
        let name = object
            .key
            .strip_prefix(DROP_PREFIX)
            .unwrap_or_default()
            .to_string();
        if object.size > MAX_DROP_LEN {
            report
                .left
                .push((object.key, String::from("bigger than a message can be")));
            continue;
        }
        let bytes = match bucket.get_limited(
            &object.key,
            crate::Limit::new("a drop of incoming mail", MAX_DROP_LEN),
        ) {
            Ok(bytes) => bytes,
            Err(DriveError::NotFound { .. }) => continue, // another device took it
            Err(e) => return Err(e),
        };
        if !bytes.starts_with(MAGIC) {
            continue; // an AZD1 drop: the other opener's
        }
        let opened = match azlin_drop::open(secret, &ACCEPTED_SUITES, &context_of(&name), &bytes) {
            Ok(opened) => opened,
            Err(e) => {
                report.left.push((object.key, e.code()));
                continue;
            }
        };
        let dropped = match dropped_of(&opened) {
            Ok(dropped) => dropped,
            Err(e) => {
                report.left.push((object.key, e.code()));
                continue;
            }
        };
        deliver(&dropped)?;
        match bucket.delete(&object.key) {
            Ok(()) | Err(DriveError::NotFound { .. }) => {}
            Err(e) => return Err(e),
        }
        report.delivered += 1;
    }
    Ok(report)
}

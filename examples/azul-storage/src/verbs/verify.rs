//! `verify`: reads a sealed backup to the end, opens every chunk, compares the trailer's size and
//! SHA-256 with what was read, and checks that the object's name and the envelope agree.
//!
//! The name check is what catches an older backup put under today's name: the set and the time
//! in the envelope are sealed with the key, so a writer of the bucket cannot change them.

use std::io;

use azlin_drop::{stream::StreamMeta, DropSecret};
use serde::Serialize;

use super::{
    retention::parse_name,
    stream::get_stream,
    Control, OpsError, OpsErrorKind,
};
use crate::{key::last_segment, Drive};

/// What a verify found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct VerifyReport {
    /// The key that was read.
    pub path: String,
    /// Every chunk opened, the trailer matched, and the name does not disagree with the envelope.
    pub ok: bool,
    /// The plain bytes.
    pub bytes: u64,
    /// The bytes of the object.
    pub stored: u64,
    /// SHA-256 of the plain bytes, from the trailer.
    pub sha256: String,
    /// The key the object is sealed to.
    pub key_id: String,
    /// What the envelope records.
    pub meta: StreamMeta,
    /// Whether the set and the time in the name are the ones in the envelope; `None` when the name
    /// is not a backup name.
    pub name_matches: Option<bool>,
    /// What is wrong, in words. Empty when `ok`.
    pub problems: Vec<String>,
}

/// Reads and checks the sealed object under `key`.
///
/// # Errors
///
/// `NotFound`, `Denied` (the secret does not open it), `Integrity` for a stream that does not check
/// out, `Usage` for an object that is not a sealed stream, `Cancelled`, and what the drive answers.
pub fn verify(
    drive: &dyn Drive,
    key: &str,
    secret: &DropSecret,
    control: &Control<'_>,
) -> Result<VerifyReport, OpsError> {
    let report = get_stream(drive, key, &mut io::sink(), Some(secret), false, &[], control)?;
    let (Some(meta), Some(sha256), Some(key_id)) = (report.meta, report.sha256, report.key_id) else {
        return Err(OpsError::new(
            OpsErrorKind::Usage,
            format!("verify: \"{key}\" is not a sealed backup stream"),
        ));
    };
    let mut problems = Vec::new();
    let name_matches = parse_name(key).map(|name| {
        let same_set = last_segment(&name.set) == meta.set;
        let same_time = name.created == meta.created;
        if !same_set {
            problems.push(format!(
                "the name says the set is \"{}\" and the sealed record says \"{}\"",
                last_segment(&name.set),
                meta.set
            ));
        }
        if !same_time {
            problems.push(format!(
                "the name says the time is {} and the sealed record says {}: an older backup may have been put under a newer name",
                name.created, meta.created
            ));
        }
        same_set && same_time
    });
    Ok(VerifyReport {
        path: key.to_string(),
        ok: problems.is_empty(),
        bytes: report.bytes,
        stored: report.stored,
        sha256,
        key_id,
        meta,
        name_matches,
        problems,
    })
}

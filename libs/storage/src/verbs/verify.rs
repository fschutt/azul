//! `verify`: reads a sealed backup to the end, opens every chunk, compares the trailer's size and
//! SHA-256 with what was read, and checks that the object's name and the envelope agree.
//!
//! The name check is what catches an older backup put under today's name: the set and the time
//! in the envelope are sealed with the key, so a writer of the bucket cannot change them.
//!
//! What was checked is read again later, for example by `pg_restore`. The storage can answer that
//! second read with another object. So a good backup comes with a [`Checked`], and the second read
//! goes through it.

use azlin_drop::{stream::StreamMeta, DropSecret};
use serde::Serialize;

use super::{
    retention::parse_name,
    stream::{check_stream, Checked},
    Control, OpsError,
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

/// What came out of a check in which every chunk opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verified {
    /// It is the backup that its name says. `checked` reads it again.
    Sound { report: VerifyReport, checked: Box<Checked> },
    /// It is another backup than its name says, and `report` says how. There is no way from here to a
    /// second read.
    WrongName { report: VerifyReport },
}

impl Verified {
    /// What was found, also when the name is wrong.
    #[must_use]
    pub fn report(&self) -> &VerifyReport {
        match self {
            Verified::Sound { report, .. } | Verified::WrongName { report } => report,
        }
    }
}

/// Reads and checks the sealed object under `key`.
///
/// # Errors
///
/// `NotFound`, `Denied` (the secret does not open it), `Integrity` for an object that is not sealed
/// and for a stream that does not check out, `Cancelled`, and what the drive answers.
pub fn verify(
    drive: &dyn Drive,
    key: &str,
    secret: &DropSecret,
    control: &Control<'_>,
) -> Result<Verified, OpsError> {
    let checked = check_stream(drive, key, secret, control)?;
    let opened = checked.opened();
    let meta = opened.meta.clone();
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
    let report = VerifyReport {
        path: key.to_string(),
        ok: problems.is_empty(),
        bytes: opened.bytes,
        stored: opened.stored,
        sha256: opened.sha256.clone(),
        key_id: opened.key_id.clone(),
        meta,
        name_matches,
        problems,
    };
    if report.ok {
        Ok(Verified::Sound { report, checked: Box::new(checked) })
    } else {
        Ok(Verified::WrongName { report })
    }
}

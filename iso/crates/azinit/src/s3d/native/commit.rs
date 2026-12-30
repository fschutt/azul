//! What becomes of bytes that are on the disks when they get their name: the answers of the metadata group to a commit.
//! [`super::allowed::objects`] asks for it, for packs and for heads.
//!
//! The metadata group compares the condition and puts the object there in
//! one step, so of two devices that expect the same version one gets it, and the other hears of it.

use azlin_regbase::LeaderTime;
use azlin_wire::ids::ObjectVersion;

use super::answer::Refused;

/// The version of an object, and when it came to be, by the clock of the leader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version {
    pub number: ObjectVersion,
    pub time: LeaderTime,
}

/// What the metadata group says to a commit. In every case but the first the upload is over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Counts(Version),
    /// Something else is there than the condition says.
    NotMet,
    /// The account has no room for it.
    Full,
    /// It does not know the upload: it was ended before.
    NoUpload,
    /// The right of the one who asked had ended, or never reached there. This is what he hears.
    NoRight(Refused),
}

/// What became of a commit whose answer nobody heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    Counted(Version),
    /// It did not count, and it never will.
    Never,
}

/// The version that a row has.
///
/// # Errors
/// It has the number 0, which the metadata group never gives.
pub fn version_of(number: u64, time: i64) -> Result<Version, Refused> {
    let Some(number) = ObjectVersion::new(number) else {
        log::error!(target: "azlin::native", "azlin/1: an object has the version 0");
        return Err(Refused::NotReadable);
    };
    let time = LeaderTime::from_secs(u64::try_from(time).unwrap_or(0));
    Ok(Version { number, time })
}

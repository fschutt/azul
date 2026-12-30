//! What becomes of bytes that are on the disks when they get their name: the answers of the metadata group to a commit.
//! [`super::allowed::objects`] asks for it.
//!
//! The group looks whether the name is taken and puts the object there in one step. So of two devices that send the same
//! name one gets it, and the other hears whose bytes are there.

use azlin_content::PackName;
use azlin_regbase::LeaderTime;
use azlin_wire::ids::Again;

use super::answer::Refused;

/// What the metadata group says to a commit. In every case but the first the upload is over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// The object is there since `time`. `Already`: somebody had sent the same bytes under this name before, perhaps the
    /// same client whose answer got lost.
    Counts { again: Again, time: LeaderTime },
    /// The name has other bytes.
    OtherBytes(PackName),
    /// Somebody deleted the object, and it can still come back. It does not become a second one: whoever wants it asks
    /// for `object_restore`.
    Hidden,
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
    /// The object is there since this time.
    Counted(LeaderTime),
    /// It did not count, and it never will.
    Never,
}

/// The time in a row of the metadata. A time before 1970 is the beginning of time.
#[must_use]
pub fn time_of(seconds: i64) -> LeaderTime {
    LeaderTime::from_secs(u64::try_from(seconds).unwrap_or(0))
}

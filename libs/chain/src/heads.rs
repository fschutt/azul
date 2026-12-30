//! The two heads that the metadata group signs (planning/architecture.md section 5.9): how far the log of a
//! team goes, and how far the member list and the files of a space go.
//!
//! They are two types, because each says something that has no meaning for the other. The head of a team
//! says who is in the team now ([`TeamHead::state`]), the head of a space says which entry its files are at
//! ([`SpaceHead::log`]).

use core::num::NonZeroU64;

use azlin_regbase::Place;
use azlin_seams::{AccountId, Hash48, RestoreEpoch, SpaceId, Stamp};

/// The head of the log of a team.
///
/// In the signed text the fields have the numbers 1 to 6: the account, the number, the hash and the restore
/// of the place, the state, the time.
///
/// Implements planning/architecture.md section 5.9 (a device wraps a key only after it holds a head that the
/// metadata group signed at most 10 minutes before).
///
/// Caller: `Signed`, `DocumentVerifier::verify_team_head`; the answers of `team_log_get` and `member_get`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TeamHead {
    /// The account that the log belongs to.
    pub account: AccountId,
    /// The newest entry, and the newest restore of the metadata.
    pub place: Place,
    /// The root of the SHA-384 tree over the rows of now: the members, the devices and the groups as they
    /// are after the newest entry. Somebody who may not read the log gets one row and its way to this root.
    /// Example: a guest checks that the device of his host is still in the team.
    pub state: Hash48,
    /// The leader's time when it was signed.
    pub signed: Stamp,
}

/// The head of a space: of its member list and of its files.
///
/// In the signed text the fields have the numbers 1 to 7: the account, the space, the number, the hash and
/// the restore of the place, the files, the time.
///
/// Implements planning/architecture.md section 5.9 and section 5.13 (a head never goes backwards).
///
/// Caller: `Signed`, `DocumentVerifier::verify_space_head`; the answers of `space_chain_get` and `head_get`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SpaceHead {
    /// The account that the space belongs to.
    pub account: AccountId,
    /// The space.
    pub space: SpaceId,
    /// The newest entry of the member list, and the newest restore of the metadata.
    pub place: Place,
    /// How far the files are.
    pub log: SpaceLog,
    /// The leader's time when it was signed.
    pub signed: Stamp,
}

/// How far the files of a space are.
///
/// `restores` is a number of this space and not of the metadata: it counts a restore of this one space too.
///
/// Implements planning/architecture.md section 5.13 (a head never goes backwards; the only way back is a
/// restore).
///
/// Caller: `SpaceHead`; the client, before it says "there is nothing yet".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SpaceLog {
    /// There is no entry. A new laptop begins with an empty folder only when a fresh signed head says so,
    /// because the word of one server could hide the files.
    Never {
        /// The number that the next entry gets. It is above 1 for a space that a restore set back to
        /// empty: the numbers go on.
        next: NonZeroU64,
        /// The newest restore of the space, 0 for none.
        restores: RestoreEpoch,
    },
    /// This is the newest entry.
    At {
        /// The entry.
        entry: LastEntry,
        /// The newest restore of the space, 0 for none.
        restores: RestoreEpoch,
    },
}

/// The newest entry of the files of a space.
///
/// Implements planning/architecture.md section 5.13 (the head of a space).
///
/// Caller: `SpaceLog::At`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LastEntry {
    /// The number that stands in the entry.
    pub number: NonZeroU64,
    /// The hash of the opened entry.
    pub hash: Hash48,
}

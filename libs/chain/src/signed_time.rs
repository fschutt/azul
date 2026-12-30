//! A time that a device can believe (planning/architecture.md section 2.4 and section 5.9 "at most 10
//! minutes before").
//!
//! An example. The battery of a laptop was empty and its clock is two days behind. A server shows it a head
//! of the day before yesterday, and by the laptop's own clock that one is fresh. So a device decides nothing
//! by the clock on its wall. It draws 32 random bytes and asks. The metadata group puts the questions of
//! that moment into a tree and signs the time together with the root. The device finds its own bytes in the
//! tree, so the answer was made after its question.

use azlin_merkle::{LeafIndex, TreeSize};
use azlin_regbase::MetaGroupId;
use azlin_seams::{Hash48, Stamp};

use crate::signed::Signed;

/// The most hashes on the way from a question to the root: a million questions in one signature.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front).
///
/// Caller: the check of a `TimeAnswer`, and its reader in libs/wire.
pub const TIME_PATH_MOST: usize = 20;

/// What a device sends when it asks for the time: 32 bytes that it has just drawn.
///
/// Implements planning/architecture.md section 2.4 (time is the leader's stamp).
///
/// Caller: the client, with `ping`; the metadata group, which puts it into the tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TimeQuestion([u8; TimeQuestion::LEN]);

impl TimeQuestion {
    /// The number of bytes.
    pub const LEN: usize = 32;

    /// The question with these bytes.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; TimeQuestion::LEN]) -> TimeQuestion {
        TimeQuestion(bytes)
    }

    /// The bytes of the question.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; TimeQuestion::LEN] {
        &self.0
    }
}

/// The time, as a metadata group signs it for everybody who asked at that moment.
///
/// In the signed text the fields have the numbers 1 to 4, in the order that they have here.
///
/// Implements planning/architecture.md section 2.4 (time is the leader's stamp).
///
/// Caller: `TimeAnswer`, `DocumentVerifier::verify_time`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SignedTime {
    /// The metadata group that says it.
    pub group: MetaGroupId,
    /// The leader's time.
    pub time: Stamp,
    /// How many questions the tree has.
    pub rows: TreeSize,
    /// The root of the SHA-384 tree over the questions.
    pub root: Hash48,
}

/// What one device gets: the signed time, and the way from its question to the root.
///
/// Implements planning/architecture.md section 2.4.
///
/// Caller: the answer to `ping`; the client, which checks it against its [`TimeQuestion`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimeAnswer {
    /// The signed time.
    pub time: Signed<SignedTime>,
    /// The place of the question in the tree.
    pub place: LeafIndex,
    /// The hashes beside the way from the question to the root, at most [`TIME_PATH_MOST`].
    pub path: Vec<Hash48>,
}

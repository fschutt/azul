//! Why an answer to `member_get` is not taken.

use azlin_chain::{NotFresh, PinVerdict, Signed, TeamHead};
use azlin_regbase::Place;
use azlin_seams::{ChainSeq, DeviceId, Hash48, MemberId};
use azlin_teamlog::rows::NoRow;

/// Two heads of one team that cannot both be right, each with the signature of the metadata group. Whoever has
/// both can show them to everybody, so they are kept.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: `NoProof::Lie`, `OwnRoot::Lie`; the window that tells it to the person and to the managers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedLie {
    /// The one that was known.
    pub known: Signed<TeamHead>,
    /// The one that came now.
    pub came: Signed<TeamHead>,
}

/// Why an answer is not taken. After every one of these the asker knows what he knew before, and "not known"
/// stays "not known": none of them says that somebody does not belong to the team.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: `Account::take`.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoProof {
    /// The head is of another account than the one that was asked about.
    #[error("the head is of another account")]
    OtherAccount,
    /// The head names a key that is not known here as one of the metadata group of this account, or nobody here knows
    /// which group has the account. That is no lie of anybody: a guest often has no map with that group yet, and a
    /// group has a new key from time to time. The program gets the map and asks again.
    #[error("the key of the metadata group that keeps this account is not known here")]
    KeyNotKnown,
    /// The metadata group did not sign the head.
    #[error("the signature of the head does not hold")]
    HeadNotSigned,
    /// What this device remembers of the log refuses the head: it is older, or of another history.
    #[error("the head does not go on from the one that is remembered: {0:?}")]
    Head(PinVerdict),
    /// The head was signed too long ago, or in a time to come. An old one can hide a removal.
    #[error("the head is not of now: {0}")]
    NotFresh(NotFresh),
    /// Something that somebody signed names a later place of this log. The storage answers with an older one.
    #[error("the head is at place {}, and an entry has named place {}", shown.seq, named.seq)]
    TooEarly {
        /// The place that was named.
        named: Place,
        /// The place of the head.
        shown: Place,
    },
    /// Two signed heads of the same place and the same second with two roots.
    #[error("the metadata group has signed two different teams for one place")]
    Lie(Box<SignedLie>),
    /// A row does not lead to the signed root.
    #[error("a row is not shown: {0}")]
    Row(#[from] NoRow),
    /// The bytes at this position of the answer are no entry of a team log.
    #[error("the entry number {number} of the answer cannot be read")]
    NotAnEntry {
        /// Its position in the answer.
        number: usize,
    },
    /// The entries do not come in the order of their places, or one is behind the head.
    #[error("the entry at place {place} does not belong into this answer")]
    OutOfOrder {
        /// Its place.
        place: ChainSeq,
    },
    /// The first entry of the log is not the one that the invitation or the grant has named. It is another
    /// account, whatever its number says.
    #[error("the log begins with another entry than the one that was named")]
    AnotherAccount {
        /// The hash of the entry that came.
        came: Hash48,
    },
    /// Two entries for one place, or two that do not follow each other. The log has two histories.
    #[error("there are two histories of the log at place {place}")]
    TwoHistories {
        /// The place.
        place: ChainSeq,
    },
    /// The signature of the entry does not hold.
    #[error("the signature of the entry at place {place} does not hold")]
    BadSignature {
        /// Its place.
        place: ChainSeq,
    },
    /// Nobody has shown who signed the entry, or how he stood when he did.
    #[error("nobody has shown who signed the entry at place {place}")]
    SignerNotShown {
        /// Its place.
        place: ChainSeq,
    },
    /// Whoever signed the entry was out by then. Example: an administrator was let go, still has his old
    /// laptop, and lets somebody in with it.
    #[error("the entry at place {place} was signed by somebody who was out")]
    SignerWasOut {
        /// The place of the entry.
        place: ChainSeq,
    },
    /// Whoever signed the entry had no right to it, as far as this answer shows it. It is no proof of a lie: an
    /// order can wait, so a right can end later than the entry says that ended it.
    #[error("whoever signed the entry at place {place} had no right to it")]
    NoRight {
        /// Its place.
        place: ChainSeq,
    },
    /// The entry does not fit what stood before it. Example: it lets in a member who is there already.
    #[error("the entry at place {place} does not fit the ones before it")]
    DoesNotFit {
        /// Its place.
        place: ChainSeq,
    },
    /// There is a row of this member and no entry that brought him in. This is how it looks when the storage
    /// has made him up.
    #[error("nobody has brought in the member {0}")]
    NobodyBroughtInMember(MemberId),
    /// There is a row of this device and no entry that brought it in.
    #[error("nobody has brought in the device {0}")]
    NobodyBroughtInDevice(DeviceId),
    /// The row of this device says another member or another key than the entry that brought it in.
    #[error("the row of the device {0} is not the one that was signed")]
    AnotherDevice(DeviceId),
    /// The row of this member does not go with the entries: he is an app there and a person here, or he is out
    /// and nobody knows since when.
    #[error("the row of the member {0} is not the one that was signed")]
    AnotherMember(MemberId),
    /// The row names a key for this member that no device of his has made, an older one than the one that is known, or it says
    /// that something may be sealed again to a key that was due to be replaced.
    #[error("the row of the member {0} names another key than the one that he has signed")]
    AnotherKey(MemberId),
    /// A signed entry brought in the one who was asked for, and there is no row of him. A row is never taken
    /// away: whoever leaves is shown as out.
    #[error("somebody whom an entry brought in has no row")]
    RowIsGone,
    /// The row says less than an older one about when somebody was out: that somebody who was removed is there again, that he
    /// was out since another place, or it leaves out a time in which he was suspended. A number is never given a second time,
    /// so whoever was removed does not come back under it. Whoever was suspended does, and his row keeps from when to when.
    #[error("somebody who was out is shown as if he had been there")]
    CameBack,
    /// This device cannot read its own copy of the log, so it cannot say whether an entry fits it.
    #[error("the log that this device has read cannot be read again")]
    OwnLogNotRead,
    /// The answer shows somebody else than the one that was asked for.
    #[error("the answer is not about the one that was asked for")]
    NotAsked,
}

/// What to do with a refused answer.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: the client, after `Account::take`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhoIsWrong {
    /// Nobody has to be. The answer was slow, or the node is behind. Ask again, also another node.
    AskAgain,
    /// The answer cannot come from an honest storage. Tell the person, keep what came, and take no more answers
    /// about this account.
    TheStorage,
}

impl NoProof {
    /// See [`WhoIsWrong`].
    #[must_use]
    pub fn who_is_wrong(&self) -> WhoIsWrong {
        match self {
            NoProof::NotFresh(_)
            | NoProof::KeyNotKnown
            | NoProof::OwnLogNotRead
            | NoProof::TooEarly { .. }
            | NoProof::SignerNotShown { .. }
            | NoProof::NoRight { .. }
            | NoProof::NotAsked => WhoIsWrong::AskAgain,
            NoProof::Head(verdict) => match verdict {
                PinVerdict::Fork(_)
                | PinVerdict::FilesFork(_)
                | PinVerdict::BadSignature
                | PinVerdict::OtherList => WhoIsWrong::TheStorage,
                // Another node can be behind, and a restore is announced with a record of its own.
                PinVerdict::Advanced
                | PinVerdict::FilesAdvanced
                | PinVerdict::OlderFiles { .. }
                | PinVerdict::Unchanged
                | PinVerdict::RefusedOlder { .. }
                | PinVerdict::Refused(_)
                | PinVerdict::Full => WhoIsWrong::AskAgain,
            },
            NoProof::OtherAccount
            | NoProof::HeadNotSigned
            | NoProof::Lie(_)
            | NoProof::Row(_)
            | NoProof::NotAnEntry { .. }
            | NoProof::OutOfOrder { .. }
            | NoProof::AnotherAccount { .. }
            | NoProof::TwoHistories { .. }
            | NoProof::BadSignature { .. }
            | NoProof::SignerWasOut { .. }
            | NoProof::DoesNotFit { .. }
            | NoProof::NobodyBroughtInMember(_)
            | NoProof::NobodyBroughtInDevice(_)
            | NoProof::AnotherDevice(_)
            | NoProof::AnotherMember(_)
            | NoProof::AnotherKey(_)
            | NoProof::RowIsGone
            | NoProof::CameBack => WhoIsWrong::TheStorage,
        }
    }
}

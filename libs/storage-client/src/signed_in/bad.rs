//! Why a list that came from a server is not taken.

use std::collections::BTreeSet;

use azlin_guest_proof::NoProof;
use azlin_regbase::Place;
use azlin_seams::{AccountId, ChainSeq, RestoreEpoch, SpaceId, Stamp};
use azlin_spaces::{SpaceRefusal, ToAsk};
use azlin_teamlog::Refusal;

/// Which list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum List {
    /// The log of the team.
    Team,
    /// The member list of this space.
    Space(SpaceId),
}

/// Why an entry is not taken.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum WhyNot {
    /// Its bytes are no entry, or they stand at another place than the server says.
    #[error("it is no entry of this list")]
    NoEntry,
    #[error(transparent)]
    Team(#[from] Refusal),
    #[error(transparent)]
    Space(#[from] SpaceRefusal),
}

/// Why this device does not go by a list that a server has shown. What it knew before stays as it is.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BadList {
    /// The list ends before a place that this device has seen. Somebody took entries away, or shows the list of last
    /// month. A removal can be among what is missing, so nothing is written and nobody gets a key.
    #[error("the server shows an older list than the one that this device has seen: it ends before entry {}", .known.seq)]
    EndsBefore {
        /// The place that this device remembers.
        known: Place,
        /// The last entry that was shown. `None`: there is none.
        shown: Option<ChainSeq>,
    },
    /// Another entry stands at a place that this device has seen, or the signed head names another one than the list
    /// has. Two people are shown two different lists.
    #[error("the list has another entry {at} than the one that this device has seen")]
    TwoHistories { at: ChainSeq },
    /// The signed head names a later entry than the last one that came, and the server says that there are no more.
    #[error(
        "the server leaves out entries: the list goes up to {head}, and the entries end before it"
    )]
    LeavesOut { head: ChainSeq },
    /// An entry does not hold. The servers have checked each one when it came in, so this one never was in the list.
    #[error("entry {at} of the list does not count: {why}")]
    Entry { at: ChainSeq, why: WhyNot },
    /// The signed head lies ahead of the time that the servers have signed for this device. Whoever signs with the key of
    /// the servers wants a wait to be over that is not.
    #[error("the signed head is from {} (seconds since 1970), and it is {} now", .signed.as_secs(), .now.as_secs())]
    HeadAhead { signed: Stamp, now: Stamp },
    /// The entries give another team than the one that the metadata group has signed, although their times are the signed
    /// ones. A guest reads no entries of this team and goes by the signed one. Example: the servers show him that Bob's
    /// laptop is still in the team, and every member finds that here.
    #[error(
        "the entries up to number {at} give another team than the one that the servers have signed"
    )]
    AnotherTeam { at: ChainSeq },
    /// The entries are those of a signed head, and one of them has another time than under it. It is the head that came
    /// with the list, or the last one that this device has seen. Example: Bob's laptop was taken out today, and the
    /// server says last month. Then all that Bob has written since would count for nobody.
    #[error(
        "the server gives an entry up to number {at} another time than the one that was signed"
    )]
    OtherTimes { at: ChainSeq },
    /// The newest signed head that a server has is an old one. An answer can be held up on its way, or somebody shows the
    /// list of last night, in which the stolen phone still counts. Nobody can say which.
    #[error("the newest signed head that the server gives is from {} (seconds since 1970), and it is {} now: it may keep entries back", .signed.as_secs(), .now.as_secs())]
    HeadOld { signed: Stamp, now: Stamp },
    /// The storage was set back to a copy, and this device has not read the signed notice of it. Until then it cannot
    /// say which entries were lost.
    #[error("the storage was set back to a copy (number {restores}), and this device has not read the notice of it yet")]
    SetBack { restores: RestoreEpoch },
    /// The servers say that the storage was set back to a copy, and nobody shows the word of the operator for it, or it
    /// does not say what is left of this list. Whoever has broken into the servers could take a removal back in this way.
    #[error("the servers say that the storage was set back to a copy (number {restores}), and the operator has not signed what is left of this list")]
    NotAnnounced { restores: RestoreEpoch },
    /// An entry goes by something that this device does not have: a later entry of the team log, or the log of a guest's
    /// company. That says nothing bad about anybody.
    #[error("entry {at} of the list names something that this device has not read yet")]
    NotReadSoFar { at: ChainSeq },
    /// An entry goes by the team of another account, whose log this device may not read. Somebody has to ask the servers about
    /// these people first. The entries before it are taken, and the rest is given to the list once more afterwards. Whoever
    /// reads with [`read_space`](super::read_space) never sees this.
    #[error("entry {at} of the list goes by the team of another account, and nobody has asked about it yet")]
    AskFirst {
        at: ChainSeq,
        who: BTreeSet<ToAsk>,
        /// What it is when the servers say no more about them. Example: an entry names Anna's own laptop, and the
        /// signature is not from it. A guest could have a device with the same number, so somebody asks. When no guest
        /// has one, it is an alarm.
        otherwise: Box<BadList>,
    },
    /// What a server has shown of the team of another account cannot come from an honest one. Example: a device that no
    /// entry of that team has brought in.
    #[error("what the server shows of the team of {account} does not hold: {why}")]
    NoProof {
        account: AccountId,
        why: Box<NoProof>,
    },
}

impl BadList {
    /// Whether the person has to hear of it. The others are over when this device has read more.
    #[must_use]
    pub const fn is_alarm(&self) -> bool {
        match self {
            BadList::EndsBefore { .. }
            | BadList::TwoHistories { .. }
            | BadList::LeavesOut { .. }
            | BadList::Entry { .. }
            | BadList::HeadAhead { .. }
            | BadList::AnotherTeam { .. }
            | BadList::OtherTimes { .. }
            | BadList::NotAnnounced { .. }
            | BadList::NoProof { .. } => true,
            BadList::HeadOld { .. }
            | BadList::SetBack { .. }
            | BadList::NotReadSoFar { .. }
            | BadList::AskFirst { .. } => false,
        }
    }
}

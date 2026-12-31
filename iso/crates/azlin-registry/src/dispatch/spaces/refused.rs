//! Why a change of a member list is not taken, in the words in which it goes back to whoever asked.

use azlin_chain::ChainRefusal;
use azlin_seams::{ChainSeq, Hash48};
use azlin_spaces::SpaceRefusal;
use azlin_wire::head::Header as _;
use azlin_wire::refuse::{
    BadRequest, Conflict, Forbidden, LogNames, Lost, Missing, NotFound, QuotaExceeded, QuotaLine,
    Refusal as WireRefusal, RetryAfter, RightPlaces, WhyBad, WhyForbidden, WhyWait,
};
use azlin_wire::values::{Amount, Setting, Wait};
use azlin_wire::verbs::KeyOf;

use super::keys::KeyRefused;
use super::sealed::Unsound;
use super::sent::NotAnEntry;
use crate::apply::{Code, Refusal, TimeNotAgreed};
use crate::check::{AccountSays, Places};
use crate::dispatch::sync::refused::HeadIs;
use crate::dispatch::sync::shares::{SpacesFull, SPACES_OF_ALL, SPACES_OF_ONE};
use crate::dispatch::sync::NoSync;

/// Why a change is not taken. Nothing of it was written.
///
/// This goes back to the server that somebody asked, and to the person from there. So it says what he can do next, and not which of sixty
/// rules it was: the device has asked the same rules before it signed, and knows more words for it.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    #[error(transparent)]
    NotAnEntry(#[from] NotAnEntry),
    #[error("the entry belongs to another space than the message")]
    OtherSpace,
    #[error("an entry of this kind does not come with this message")]
    OtherMessage,
    /// The number of a new space or of a new file request is random. When it is taken, the device takes another one.
    #[error("another space or file request has this number")]
    NumberTaken,
    #[error("there is no such space")]
    NoSpace,
    /// The list has gone on. The device reads it and signs its change once more.
    #[error("the newest entry of the list is {seq}")]
    NotNewest { seq: ChainSeq, hash: Hash48 },
    /// The change does not fit to what the two lists say now, and it was made by older ones. The device reads both up to here and tries again.
    #[error("the change was made before the newest entries of the lists")]
    ReadOn(Places),
    #[error("nobody of another account is let in yet")]
    OtherAccount,
    /// Other accounts have nobody whose space the owner himself may not see.
    #[error("a private space needs a family account")]
    NotAFamily,
    /// Whoever made this space, or all people of the account together, have made as many as they can.
    #[error(transparent)]
    SpacesFull(#[from] SpacesFull),
    #[error("the log of the team has no entry")]
    NoTeam,
    /// The table with the places of the guests comes with the first guest, and there is none yet.
    #[error("a table of guests is not stored yet")]
    TablesNotTaken,
    /// These logs went on since somebody asked how far they go. The device asks for a new table and makes its entry once more.
    #[error("the new key does not name the ends of these logs")]
    Ends(LogNames),
    #[error("the account: {}", .0.reason())]
    Account(AccountSays),
    #[error(transparent)]
    List(#[from] ListSays),
    /// The new key names an entry of the files after which honest work would be lost, or one that the log does not have. The device reads the
    /// files up to this head and makes its key once more.
    #[error("the new key has to name a later entry of the files")]
    NamesOldFiles(HeadIs),
    #[error("somebody of whom the lists here do not know moved the head of the space")]
    WriterNotKnown,
    /// The change would have to wait, and a wait that begins now could end hours too early: the time of the servers may be behind, and it jumps
    /// as soon as they know it again.
    #[error(transparent)]
    TimeNotAgreed(#[from] TimeNotAgreed),
    #[error(transparent)]
    Key(#[from] KeyRefused),
}

/// What the rules of a member list say against a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ListSays {
    #[error("no member list can have this entry")]
    NoEntry,
    #[error("the signature does not count, or the device is not active")]
    Signature,
    #[error("whoever signed it may not do this")]
    Role,
    #[error("more administrators have to sign it")]
    Quorum,
    #[error("it needs a passkey of the person")]
    NoPasskey,
    #[error("a rule of the account forbids it")]
    Policy,
    #[error("nobody has this number, or he is not active")]
    NoSuchPerson,
    #[error("the space has to keep a manager who can work")]
    LastManager,
    #[error("the space has as many of them as it may have")]
    Full,
    #[error("the space is archived")]
    Archived,
    /// Something could not be read here. Another try may do.
    #[error("not known at the moment")]
    NotKnown,
}

impl Refusal for Refused {
    fn code(&self) -> Code {
        self.told().0.status()
    }

    fn reason(&self) -> &'static str {
        match self {
            Refused::NotAnEntry(_) => "no_entry",
            Refused::OtherSpace => "other_space",
            Refused::OtherMessage => "other_message",
            Refused::NumberTaken => "number_taken",
            Refused::NoSpace => "no_space",
            Refused::NotNewest { .. } => "not_the_newest_entry",
            Refused::ReadOn(_) => "read_the_lists_again",
            Refused::OtherAccount => "other_account",
            Refused::NotAFamily => "not_a_family",
            Refused::SpacesFull(SpacesFull::OfOne) => "all_spaces_of_this_person_made",
            Refused::SpacesFull(SpacesFull::OfAll) => "all_spaces_of_the_account_made",
            Refused::NoTeam => "no_team_log",
            Refused::TablesNotTaken => "tables_not_taken",
            Refused::Ends(_) => "ends_of_logs",
            Refused::Account(says) => says.reason(),
            Refused::NamesOldFiles(_) => "names_old_files",
            Refused::WriterNotKnown => "writer_not_known",
            Refused::TimeNotAgreed(why) => why.reason(),
            Refused::Key(_) => "wrapped_key",
            Refused::List(says) => match says {
                ListSays::NoEntry => "no_entry_of_a_list",
                ListSays::Signature => "entry_signature",
                ListSays::Role => "role",
                ListSays::Quorum => "quorum",
                ListSays::NoPasskey => "no_passkey",
                ListSays::Policy => "policy",
                ListSays::NoSuchPerson => "no_such_person",
                ListSays::LastManager => "last_manager",
                ListSays::Full => "list_is_full",
                ListSays::Archived => "space_archived",
                ListSays::NotKnown => "not_known",
            },
        }
    }

    fn spent_nothing(&self) -> bool {
        true
    }
}

/// What a client waits before it asks again when something could not be read here: a second.
const A_MOMENT: Wait = match Wait::new(1_000) {
    Some(wait) => wait,
    None => panic!("a second is a wait that the protocol has"),
};

/// What a client waits before it asks again when the servers are not sure of the time. They ask the time servers again by themselves.
pub(crate) const A_MINUTE: Wait = match Wait::new(60_000) {
    Some(wait) => wait,
    None => panic!("a minute is a wait that the protocol has"),
};

impl Refused {
    /// The refusal of the protocol, and its body.
    #[must_use]
    pub fn told(&self) -> (WireRefusal, Vec<u8>) {
        let conflict = |with| WireRefusal::from(Conflict { with });
        let missing = |what| WireRefusal::from(NotFound { what });
        let forbidden = |why| WireRefusal::from(Forbidden { why });
        let wrong = || {
            WireRefusal::from(BadRequest {
                why: WhyBad::NotAllowed,
            })
        };
        let later = |wait, why| WireRefusal::from(RetryAfter { wait, why });
        let plain = match self {
            // The program that asked has a fault: it asks the same rules before it sends something. The number of a new space or of a file request is
            // random, so nobody meets one that is taken by accident.
            Refused::NotAnEntry(_)
            | Refused::OtherSpace
            | Refused::OtherMessage
            | Refused::NumberTaken
            | Refused::Key(
                KeyRefused::NotNeeded { .. }
                | KeyRefused::OfSomethingElse { .. }
                | KeyRefused::NoPublicKey(_)
                | KeyRefused::NobodyOpens { .. }
                | KeyRefused::NotAnyMore(_),
            )
            | Refused::List(ListSays::NoEntry) => wrong(),
            Refused::Key(KeyRefused::NotThere { space, place, .. }) => conflict(Lost::NoWrap {
                of: KeyOf::Space { space: *space },
                place: *place,
            }),
            Refused::Key(KeyRefused::Envelope(Unsound { epoch, why })) => {
                WireRefusal::from(BadRequest {
                    why: WhyBad::Wrap {
                        epoch: *epoch,
                        why: *why,
                    },
                })
            }
            Refused::NoSpace => missing(Missing::Space),
            Refused::NotNewest { seq, hash } => conflict(Lost::Entry {
                seq: *seq,
                hash: *hash,
            }),
            Refused::ReadOn(places) => match places.team {
                Some(team) => conflict(Lost::Right {
                    places: RightPlaces {
                        team,
                        space: places.space.map_or(Setting::Unset, Setting::Is),
                    },
                }),
                None => wrong(),
            },
            Refused::Ends(logs) => match logs.encode() {
                Ok(names) => return (conflict(Lost::Ends), names),
                // It is made here with at least one name and at most as many as fit.
                Err(_) => later(A_MOMENT, WhyWait::Node),
            },
            Refused::NamesOldFiles(head) => {
                return (
                    conflict(Lost::Head { head: head.now() }),
                    head.value.clone(),
                );
            }
            Refused::NoTeam | Refused::List(ListSays::NoSuchPerson) => missing(Missing::Person),
            // One place says what a closed or an unpaid account answers, for the files and for the lists.
            Refused::Account(says) => return NoSync::Account(*says).told(),
            Refused::NotAFamily => forbidden(WhyForbidden::Plan),
            Refused::SpacesFull(full) => {
                let (line, most) = match full {
                    SpacesFull::OfOne => (QuotaLine::SpacesOfOne, SPACES_OF_ONE),
                    SpacesFull::OfAll => (QuotaLine::Spaces, SPACES_OF_ALL),
                };
                let limit = Amount::of(u64::from(most));
                WireRefusal::from(QuotaExceeded {
                    line,
                    used: limit,
                    limit,
                })
            }
            Refused::TablesNotTaken => forbidden(WhyForbidden::NotYet),
            Refused::List(ListSays::Signature) => forbidden(WhyForbidden::EntrySignature),
            Refused::List(ListSays::Role) => forbidden(WhyForbidden::Role),
            Refused::List(ListSays::Quorum) => forbidden(WhyForbidden::Quorum),
            Refused::List(ListSays::NoPasskey) => forbidden(WhyForbidden::NoPerson),
            Refused::OtherAccount
            | Refused::List(ListSays::Policy | ListSays::LastManager | ListSays::Full) => {
                forbidden(WhyForbidden::Policy)
            }
            Refused::List(ListSays::Archived) => forbidden(WhyForbidden::ReadOnly),
            Refused::WriterNotKnown | Refused::List(ListSays::NotKnown) => {
                later(A_MOMENT, WhyWait::Node)
            }
            Refused::TimeNotAgreed(_) => later(A_MINUTE, WhyWait::Time),
        };
        (plain, Vec::new())
    }
}

/// What a refusal of the rules means for whoever sent the change. `places` is how far the two lists go here.
pub(super) fn by_the_rules(why: &SpaceRefusal, places: Places) -> Refused {
    let says = match why {
        // The device reads the lists again and signs once more.
        SpaceRefusal::RootExists
        | SpaceRefusal::NoSuchGrant
        | SpaceRefusal::NoSuchRequest
        | SpaceRefusal::RequestHasEnded
        | SpaceRefusal::DoesNotWait
        | SpaceRefusal::AnotherEnd
        | SpaceRefusal::KeyHasNotEnded { .. }
        | SpaceRefusal::EpochNotNext { .. }
        | SpaceRefusal::EntryBeforeTheLastKey { .. }
        | SpaceRefusal::TeamLogNotRead { .. }
        | SpaceRefusal::AnotherTeamLog { .. }
        | SpaceRefusal::TeamLogLost { .. }
        | SpaceRefusal::TakenOutAfterThePlace { .. } => return Refused::ReadOn(places),
        SpaceRefusal::Chain(ChainRefusal::Corrupt) => ListSays::NoEntry,
        SpaceRefusal::Chain(_) => return Refused::ReadOn(places),
        SpaceRefusal::TooBig(_)
        | SpaceRefusal::FactsOfAnotherDevice
        | SpaceRefusal::CapabilityCannotManage
        | SpaceRefusal::CapabilityPaidByOwner
        | SpaceRefusal::CapNeedsWriteRole
        | SpaceRefusal::CapIsZero
        | SpaceRefusal::KeyIdReused
        | SpaceRefusal::AnotherRequestKey
        | SpaceRefusal::ClearingNeedsAnApp
        | SpaceRefusal::GuestOfAnotherAccount
        | SpaceRefusal::ExternalIsInternal
        // A device says these two, about a list that a server shows it.
        | SpaceRefusal::AfterHead { .. }
        | SpaceRefusal::StampedBeforeHead(_)
        | SpaceRefusal::AnotherTable => ListSays::NoEntry,
        SpaceRefusal::BadSignature
        | SpaceRefusal::SignerUnknown
        | SpaceRefusal::OnlyClassicKey
        | SpaceRefusal::SignerNotActive
        | SpaceRefusal::MemberNotActive => ListSays::Signature,
        SpaceRefusal::WrongAccount
        | SpaceRefusal::NotAManager { .. }
        | SpaceRefusal::AppMayOnlyRekey { .. }
        | SpaceRefusal::CreateNotAllowed { .. }
        | SpaceRefusal::ManagesTooShortly
        | SpaceRefusal::MayNotStop => ListSays::Role,
        SpaceRefusal::QuorumShort { .. } => ListSays::Quorum,
        SpaceRefusal::NeedsAPasskey { .. } => ListSays::NoPasskey,
        SpaceRefusal::AuditLevelNone
        | SpaceRefusal::ExternalSharingForbidden
        | SpaceRefusal::RequestOverThePolicy => ListSays::Policy,
        SpaceRefusal::FirstManagerUnknown
        | SpaceRefusal::GranteeNotAMember
        | SpaceRefusal::GranteeGroupUnknown
        | SpaceRefusal::GuestNotAMember => ListSays::NoSuchPerson,
        SpaceRefusal::LastManager => ListSays::LastManager,
        SpaceRefusal::TooManyGrants
        | SpaceRefusal::TooManyCapabilities
        | SpaceRefusal::TooManyRequests
        | SpaceRefusal::TooManyEnds
        | SpaceRefusal::TooManyWait
        | SpaceRefusal::EpochExhausted => ListSays::Full,
        SpaceRefusal::Archived => ListSays::Archived,
        SpaceRefusal::KeyUnavailable
        | SpaceRefusal::PasskeysNotKnown
        | SpaceRefusal::TeamLogUnreadable
        | SpaceRefusal::GuestLogNotRead { .. } => ListSays::NotKnown,
    };
    Refused::List(says)
}

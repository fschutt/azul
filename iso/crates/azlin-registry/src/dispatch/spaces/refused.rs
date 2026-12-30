//! Why a change of a member list is not taken, in the words in which it goes back to whoever asked.

use azlin_chain::ChainRefusal;
use azlin_seams::{ChainSeq, Hash48};
use azlin_spaces::SpaceRefusal;
use azlin_wire::refuse::LogNames;

use super::keys::KeyRefused;
use super::sent::NotAnEntry;
use crate::apply::{Code, Refusal};
use crate::check::{AccountSays, Places};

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
    /// The number of a new space is random. When it is taken, the device takes another one.
    #[error("this number of a space is taken")]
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
    /// The new key names an entry of the files after which honest work would be lost, or one that the log does not have.
    #[error("the new key has to name a later entry of the files")]
    NamesOldFiles,
    #[error("somebody of whom the lists here do not know moved the head of the space")]
    WriterNotKnown,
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
        match self {
            Refused::NotAnEntry(_)
            | Refused::OtherSpace
            | Refused::OtherMessage
            | Refused::TablesNotTaken
            | Refused::Key(_) => Code::BadRequest,
            Refused::OtherAccount | Refused::NotAFamily => Code::Forbidden,
            Refused::NoSpace | Refused::NoTeam => Code::NotFound,
            Refused::NumberTaken
            | Refused::NotNewest { .. }
            | Refused::ReadOn(_)
            | Refused::Ends(_)
            | Refused::NamesOldFiles => Code::Conflict,
            Refused::Account(says) => says.code(),
            Refused::WriterNotKnown => Code::RetryAfter,
            Refused::List(says) => match says {
                ListSays::NoEntry => Code::BadRequest,
                ListSays::Signature
                | ListSays::Role
                | ListSays::Quorum
                | ListSays::NoPasskey
                | ListSays::Policy
                | ListSays::LastManager
                | ListSays::Full
                | ListSays::Archived => Code::Forbidden,
                ListSays::NoSuchPerson => Code::NotFound,
                ListSays::NotKnown => Code::RetryAfter,
            },
        }
    }

    fn reason(&self) -> &'static str {
        match self {
            Refused::NotAnEntry(_) => "no_entry",
            Refused::OtherSpace => "other_space",
            Refused::OtherMessage => "other_message",
            Refused::NumberTaken => "space_number_taken",
            Refused::NoSpace => "no_space",
            Refused::NotNewest { .. } => "not_the_newest_entry",
            Refused::ReadOn(_) => "read_the_lists_again",
            Refused::OtherAccount => "other_account",
            Refused::NotAFamily => "not_a_family",
            Refused::NoTeam => "no_team_log",
            Refused::TablesNotTaken => "tables_not_taken",
            Refused::Ends(_) => "ends_of_logs",
            Refused::Account(says) => says.reason(),
            Refused::NamesOldFiles => "names_old_files",
            Refused::WriterNotKnown => "writer_not_known",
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

/// What a refusal of the rules means for whoever sent the change. `places` is how far the two lists go here.
pub(super) fn told(why: &SpaceRefusal, places: Places) -> Refused {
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
        | SpaceRefusal::AfterHead { .. }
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

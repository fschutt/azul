//! Why a change of the team log does not stand in the log.
//!
//! The reasons are short words and no sentences: every device has the rules of the log itself (`libs/teamlog`) and works out the whole
//! sentence from its own copy. Example: the server says `role_too_new`, and the app says "Bob is an admin since Monday, so he can do
//! this from next Monday on".

use azlin_regbase::{DeviceId, MemberId};
use azlin_seams::{AccountKind, ChainSeq, Hash48};
use azlin_teamlog as log;
use azlin_teamlog::{BadChange, DeviceState};
use azlin_wire::verbs::WrapPlace;

use super::keys::KeyRefused;
use crate::account::AccountRefusal;
use crate::apply::{Code, Refusal, TimeNotAgreed};
use crate::check::{AccountSays, NoRow, Which};

/// Why a change does not stand in the log. Nothing of it was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotAdded {
    /// There is no such account, and nobody has paid for one.
    NoAccount,
    /// The invitation to open an account gives this one nothing.
    Invitation(InvitationSays),
    /// The account does not take one of the entries now. Example: nobody has paid, and somebody new is to come in.
    Account(AccountSays),
    /// The account cannot be deleted now. Example: it is banned.
    Deletion(AccountRefusal),
    /// The bytes are no entry of a team log.
    NoEntry,
    /// The entry belongs to the log of another account.
    OtherAccount,
    /// The message says something else than its entries. Example: it came as the first one of a new account, and it gives somebody a role.
    NotWhatItSays,
    /// Somebody was faster, and this is the newest entry now. The device reads the new ones and signs again.
    NotNewest {
        /// The number of the newest entry.
        seq: ChainSeq,
        /// Its hash.
        hash: Hash48,
    },
    /// The log has no entry yet, and this is not the first one.
    NotBegun,
    /// Another device has this id, or this device was taken out before.
    DeviceTaken(DeviceId),
    /// A wrapped key belongs to no entry of the change.
    Key(KeyRefused),
    /// Somebody has a new key, or new ways back, and one who needs the key gets no wrap of it: a device, a way back, or the company that may
    /// open his files. Or the account begins, and its first owner gets no wrap of the key of the names in the log.
    LeftOut { member: MemberId, place: WrapPlace },
    /// The entries do not belong together.
    Together(Apart),
    /// The rules of the team log do not allow an entry.
    Rules(RuleSays),
    /// An entry would wait, and the servers cannot agree how late it is. Example: they come up again after a power cut and reach no time server.
    /// The time in the log stands still then, and it jumps when they know it again. A new device that begins its two days in between would be
    /// in too early.
    TimeNotAgreed,
    /// The account is one of this kind, and its first entry has softer rules. The app draws it again.
    SofterRules { kind: AccountKind },
}

impl From<TimeNotAgreed> for NotAdded {
    fn from(TimeNotAgreed: TimeNotAgreed) -> NotAdded {
        NotAdded::TimeNotAgreed
    }
}

variants_in_bytes! { NotAdded {
    1 => NoAccount,
    2 => Account(why),
    3 => Deletion(why),
    4 => NoEntry,
    5 => OtherAccount,
    6 => NotWhatItSays,
    7 => NotNewest { seq, hash },
    8 => NotBegun,
    9 => DeviceTaken(device),
    10 => Key(why),
    11 => Together(why),
    12 => Rules(why),
    13 => Invitation(why),
    14 => LeftOut { member, place },
    15 => TimeNotAgreed,
    16 => SofterRules { kind },
} }

impl Refusal for NotAdded {
    fn code(&self) -> Code {
        match self {
            NotAdded::NoAccount => NoRow::Missing(Which::Account).code(),
            NotAdded::Invitation(why) => why.code(),
            NotAdded::Account(why) => why.code(),
            NotAdded::Deletion(why) => why.code(),
            NotAdded::NotNewest { .. } => Code::Conflict,
            NotAdded::DeviceTaken(_) | NotAdded::Together(_) => Code::Forbidden,
            NotAdded::NoEntry
            | NotAdded::LeftOut { .. }
            | NotAdded::OtherAccount
            | NotAdded::NotWhatItSays
            | NotAdded::SofterRules { .. }
            | NotAdded::NotBegun => Code::BadRequest,
            NotAdded::Key(why) => match why {
                // The device reads the log again, wraps the newest keys, and sends once more.
                KeyRefused::NotNewest | KeyRefused::Due | KeyRefused::NoClaim => Code::Conflict,
                KeyRefused::NotOfTheTeam
                | KeyRefused::NoEntry
                | KeyRefused::SaysAnother
                | KeyRefused::Unusable
                | KeyRefused::NoteWithoutHash
                | KeyRefused::HashWithoutNote
                | KeyRefused::OtherNote => Code::BadRequest,
            },
            NotAdded::Rules(why) => why.code(),
            NotAdded::TimeNotAgreed => TimeNotAgreed.code(),
        }
    }

    fn reason(&self) -> &'static str {
        match self {
            NotAdded::NoAccount => NoRow::Missing(Which::Account).reason(),
            NotAdded::Invitation(why) => why.reason(),
            NotAdded::Account(why) => why.reason(),
            NotAdded::Deletion(why) => why.reason(),
            NotAdded::NoEntry => "not_an_entry",
            NotAdded::OtherAccount => "entry_of_another_account",
            NotAdded::NotWhatItSays => "not_what_it_says",
            NotAdded::NotNewest { .. } => "not_the_next_entry",
            NotAdded::NotBegun => "no_team_log",
            NotAdded::DeviceTaken(_) => "device_id_taken",
            NotAdded::Key(why) => why.as_str(),
            NotAdded::LeftOut { .. } => "key_leaves_somebody_out",
            NotAdded::Together(why) => why.as_str(),
            NotAdded::Rules(why) => why.as_str(),
            NotAdded::TimeNotAgreed => TimeNotAgreed.reason(),
            NotAdded::SofterRules { .. } => "rules_softer_than_the_kind",
        }
    }

    fn spent_nothing(&self) -> bool {
        true
    }
}

/// Why an invitation opens no account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvitationSays {
    /// No paper lies under the hash of this secret. It was never signed, or its last day is over.
    Unknown,
    /// Somebody has opened an account with it.
    Used,
    /// The paper does not count. Example: the key that signed it was revoked.
    DoesNotCount(AccountRefusal),
}

variants_in_bytes! { InvitationSays {
    1 => Unknown,
    2 => Used,
    3 => DoesNotCount(why),
} }

impl InvitationSays {
    fn code(self) -> Code {
        match self {
            InvitationSays::Unknown => Code::NotFound,
            InvitationSays::Used => Code::Forbidden,
            InvitationSays::DoesNotCount(why) => why.code(),
        }
    }

    fn reason(self) -> &'static str {
        match self {
            InvitationSays::Unknown => "invitation_unknown",
            InvitationSays::Used => "invitation_used",
            InvitationSays::DoesNotCount(why) => why.reason(),
        }
    }
}

closed_enum! {
    /// Why the entries of a change do not belong together ([`BadChange`]).
    Apart, "refusal of a change of the team", {
        /// It has no entry, or more than four.
        Count = 1 => "wrong_number_of_entries",
        /// Somebody new comes without his ways back in.
        NoWayBackIn = 2 => "no_way_back_in",
        /// A device takes another one of its person out and makes no new key.
        LockWithoutNewKey = 3 => "lock_without_new_key",
        /// A device that goes makes the next key.
        NewKeyFromTheOneWhoGoes = 4 => "new_key_from_the_one_who_goes",
        /// It names somebody, and the sealed name is not beside it.
        WithoutItsNames = 5 => "names_missing",
    }
}

impl From<BadChange> for NotAdded {
    fn from(why: BadChange) -> NotAdded {
        NotAdded::Together(match why {
            BadChange::Empty | BadChange::TooMany => Apart::Count,
            BadChange::NoWayBackIn => Apart::NoWayBackIn,
            BadChange::LockWithoutNewKey => Apart::LockWithoutNewKey,
            BadChange::NewKeyFromTheOneWhoGoes => Apart::NewKeyFromTheOneWhoGoes,
            BadChange::WithoutItsNames => Apart::WithoutItsNames,
        })
    }
}

closed_enum! {
    /// Which rule of the team log an entry breaks ([`log::Refusal`]).
    RuleSays, "refusal of the rules of the team log", {
        /// It does not continue the log, or it names another number of restores than the account has.
        NotInPlace = 1 => "entry_not_in_place",
        /// The clock of the device that signed is more than ten minutes ahead.
        SignedAhead = 2 => "clock_of_the_device_ahead",
        /// A signature does not hold.
        BadSignature = 3 => "bad_signature",
        /// Nobody knows the signer.
        SignerUnknown = 4 => "signer_unknown",
        /// The signer waits still, or the person has been suspended.
        SignerNotActive = 5 => "signer_not_active",
        /// The signer was taken out.
        SignerRevoked = 6 => "signer_revoked",
        /// The role of the signer does not allow it.
        Role = 7 => "role_does_not_allow",
        /// It is about somebody for whom the signer is not responsible.
        OutOfScope = 8 => "out_of_scope",
        /// More people have to sign.
        QuorumShort = 9 => "quorum_short",
        /// The passkey does not hold.
        Passkey = 10 => "bad_passkey",
        /// A finger, a face or a PIN is missing.
        PersonMissing = 11 => "passkey_missing",
        /// The number of the account was made from another key.
        NotItsNumber = 12 => "account_number_of_another_key",
        /// The signer has his role for less than seven days.
        RoleTooNew = 13 => "role_too_new",
        /// It is the only device, and there is no way back in without it.
        LastDevice = 14 => "last_device",
        /// Somebody has said no to this device.
        KeyWasRefused = 15 => "device_was_refused",
        /// Another order of this kind waits.
        AnotherOneWaits = 16 => "another_one_waits",
        /// The account is deleted.
        AccountDeleted = 17 => "account_deleted",
        /// The rules of the account forbid it.
        Policy = 18 => "policy_forbids",
        /// The account would have no owner.
        LastOwner = 19 => "last_owner",
        /// A group would lie in itself.
        GroupCycle = 20 => "group_in_itself",
        /// The key that signs for the account may not do this, or not any more.
        Delegation = 21 => "delegation_does_not_cover",
        /// The invitation does not hold.
        Invitation = 22 => "bad_invitation",
        /// The member's own device has to say yes too.
        ConsentMissing = 23 => "consent_missing",
        /// The one whom it is about does not exist.
        NobodyThere = 24 => "nobody_there",
        /// The entry says something that cannot be.
        Invalid = 25 => "entry_makes_no_sense",
        /// Somebody who stands higher has stopped an order of this way back, so for 30 days it signs only a stop.
        WayIsBarred = 26 => "way_back_is_barred",
        /// Since the order was signed, somebody has changed what it is about. Everybody signs again.
        ChangedSince = 27 => "changed_since_it_was_signed",
        /// The order was signed more than a day ago. Everybody signs again.
        OrderTooOld = 28 => "order_too_old",
        /// The order stands in the log already, because the device of another signer was faster. That is no fault.
        CountedAlready = 29 => "order_counted_already",
        /// The order was signed for another log, or before the storage came back from a copy.
        OrderOfAnotherLog = 30 => "order_of_another_log",
    }
}

impl From<&log::Refusal> for RuleSays {
    fn from(why: &log::Refusal) -> RuleSays {
        use log::Refusal as Why;
        match why {
            Why::Chain(_) | Why::EpochNotAnnounced { .. } => RuleSays::NotInPlace,
            // Only a device says these two, about a head that a server gave it. Here no entry is held against a head.
            Why::StampedAhead { .. } | Why::StampedBeforeHead(_) => RuleSays::NotInPlace,
            Why::SignedAhead { .. } => RuleSays::SignedAhead,
            Why::BadSignature => RuleSays::BadSignature,
            Why::SignerUnknown => RuleSays::SignerUnknown,
            Why::SignerNotActive { state } => match state {
                DeviceState::Revoked => RuleSays::SignerRevoked,
                DeviceState::Pending { .. } | DeviceState::Active => RuleSays::SignerNotActive,
            },
            Why::MemberNotActive { state } => match state {
                log::MemberState::Removed => RuleSays::SignerRevoked,
                log::MemberState::Invited
                | log::MemberState::Pending
                | log::MemberState::Active
                | log::MemberState::Suspended => RuleSays::SignerNotActive,
            },
            Why::RoleMaySignNo { .. } => RuleSays::Role,
            Why::OutOfScope { .. } => RuleSays::OutOfScope,
            Why::QuorumShort { .. } => RuleSays::QuorumShort,
            Why::Passkey(_) => RuleSays::Passkey,
            Why::NotItsNumber => RuleSays::NotItsNumber,
            Why::AssertionMissing => RuleSays::PersonMissing,
            Why::TooNewInTheRole { .. } => RuleSays::RoleTooNew,
            Why::LastDevice => RuleSays::LastDevice,
            Why::KeyRefused => RuleSays::KeyWasRefused,
            Why::WayIsBarred { .. } => RuleSays::WayIsBarred,
            Why::AnotherOneWaits => RuleSays::AnotherOneWaits,
            Why::ChangedSince { .. } => RuleSays::ChangedSince,
            Why::OrderTooOld => RuleSays::OrderTooOld,
            Why::CountedAlready { .. } => RuleSays::CountedAlready,
            Why::NotOfThisLog => RuleSays::OrderOfAnotherLog,
            Why::AccountDeleted => RuleSays::AccountDeleted,
            Why::PolicyForbids(_) => RuleSays::Policy,
            Why::LastOwner => RuleSays::LastOwner,
            Why::GroupCycle => RuleSays::GroupCycle,
            Why::DelegationDoesNotCover { .. } | Why::DelegationExpired => RuleSays::Delegation,
            Why::InviteInvalid => RuleSays::Invitation,
            Why::ConsentMissing => RuleSays::ConsentMissing,
            Why::SubjectUnknown => RuleSays::NobodyThere,
            Why::UnknownOp | Why::Invalid(_) => RuleSays::Invalid,
        }
    }
}

impl RuleSays {
    /// Whether to read the log again, or to tell somebody.
    fn code(self) -> Code {
        match self {
            // With the newest entries in its hand the device finds out which one it was, or that its order counts by now.
            RuleSays::NotInPlace
            | RuleSays::AnotherOneWaits
            | RuleSays::ChangedSince
            | RuleSays::CountedAlready
            | RuleSays::OrderOfAnotherLog => Code::Conflict,
            RuleSays::SignerRevoked => Code::Revoked,
            RuleSays::NobodyThere => Code::NotFound,
            RuleSays::SignedAhead
            | RuleSays::BadSignature
            | RuleSays::NotItsNumber
            | RuleSays::Invalid => Code::BadRequest,
            RuleSays::SignerUnknown
            | RuleSays::SignerNotActive
            | RuleSays::Role
            | RuleSays::OutOfScope
            | RuleSays::QuorumShort
            | RuleSays::Passkey
            | RuleSays::PersonMissing
            | RuleSays::RoleTooNew
            | RuleSays::LastDevice
            | RuleSays::KeyWasRefused
            | RuleSays::WayIsBarred
            | RuleSays::AccountDeleted
            | RuleSays::Policy
            | RuleSays::LastOwner
            | RuleSays::GroupCycle
            | RuleSays::Delegation
            | RuleSays::Invitation
            | RuleSays::OrderTooOld
            | RuleSays::ConsentMissing => Code::Forbidden,
        }
    }
}

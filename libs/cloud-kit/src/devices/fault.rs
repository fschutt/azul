//! Why a step with the account did not come to its end.

use std::fmt;

use azlin_chain::RestoreRefusal;
use azlin_client::{
    enroll::{
        BadNote, InvitationStands, NoAnswer, NoEntry, NoGroupOrder, NoHelp, NoInvitation, NoKeys,
        NoLock, NoPasskey, NoPersonKey, NotComing, NotLetIn, NotOrdered, NotWelcome, NotWithdrawn,
        PersonStands,
    },
    new_keys::{NoNewKey, NotKept},
    signed_in::{BadList, List, NoSpace, NotRead},
    NoTime, NotDone,
};
use azlin_seams::{AccountKind, Stamp};
use azlin_session::{Ended, NotTaken, Refused, Said};
use azul_storage::{keyring::KeyringError, DriveError};

use crate::error::CloudError;

/// Why a step with the account did not come to its end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// There is no account in this folder.
    NoAccount,
    /// An account was begun in this folder, and nobody knows whether the servers have it. [`SignUp::begin`](super::SignUp::begin) goes on
    /// with it.
    HalfOpened,
    /// There is an account in this folder already.
    HasAccount,
    /// Another program of this computer has the folder open.
    InUse,
    /// The servers do not take this computer any more. Only a person helps, by letting it in anew.
    SignedOut(Ended),
    /// This computer was let in, and it has to wait until this time. Meanwhile the others can still say no.
    Waits { until: Option<Stamp> },
    /// The servers give no credential, for another reason: the account is closed, or this program is too old.
    NoCredential(Refused),
    /// A server gave a credential that this computer does not take.
    BadCredential(NotTaken),
    /// Another program of this computer asks for a credential and does not come to an end.
    Busy,
    /// The storage did not do it, or gave no answer.
    NoAnswer(NotDone),
    /// The storage does not say what time it is.
    NoTime(NoTime),
    /// A signed list came, and this computer does not go by it. [`Fault::is_alarm`] says whether a person has to hear of it.
    BadList { list: List, why: BadList },
    /// The key of the person is not here.
    NoPersonKey(NoPersonKey),
    /// The first entry of the new account could not be made.
    NotOpened(NoEntry),
    /// The storage opens this account only as one of the kind `wants`. Its rules are softer than those that the person has chosen, so she
    /// decides. When she takes it, [`SignUp::begin`](super::SignUp::begin) with this kind goes on with the same account and the same paper.
    ///
    /// Example: she wants an account for her company, in which two administrators sign what is important. The storage says that hers is one of a
    /// family.
    OtherKind {
        chosen: AccountKind,
        wants: AccountKind,
    },
    /// The storage says that it was set back to a copy, and the operator has not signed that.
    NoRestore(RestoreRefusal),
    /// The list of the passkeys of this person stays as it is.
    Passkey(NoPasskey),
    /// This is no order that somebody here gives or signs. Example: a rule cannot have this value.
    NoOrder(NotOrdered),
    /// The devices of somebody else stay as they are.
    NoHelp(NoHelp),
    /// The groups stay as they are.
    NoGroup(NoGroupOrder),
    /// The new computer was not let in.
    NotLetIn(NotLetIn),
    /// The computers were not taken out.
    NotTakenOut(NoLock),
    /// There is no new space.
    NoSpace(NoSpace),
    /// This computer knows no space of the account. Another one opened the account, so this one makes none either: there can be one that it has
    /// not heard of.
    NoSpaceKnown,
    /// The paper does not bring this computer into the account.
    Paper(NotByPaper),
    /// Nobody comes into the account with this invitation, or not now.
    Invitation(NotByInvitation),
    /// The next key of a space or of a group could not be made or given to somebody.
    NoNewKey(NoNewKey),
    /// The new keys of this computer could not be made.
    NoKeys(NoKeys),
    /// The code of this computer is too old. It begins anew with another one.
    CodeTooOld,
    /// The line names another account than the one that the servers have for this computer.
    OtherAccount,
    /// The note that the other computer has left for this one is held back, or it is not the one that was signed. The servers can show an
    /// old state of the storage, so this computer does not go on.
    BadNote(BadNote),
    /// A server said that it took the change, and the change is not in the signed log.
    NotConfirmed,
    /// The others were faster each time. Nothing was changed.
    TooManyTries,
    /// The files of a space on this computer.
    Drive(DriveError),
    /// This computer keeps its secrets in a plain file, and nobody allowed that for keys.
    PlainSecrets(&'static str),
    /// The keychain of this computer does not give a key or does not take one. It may only want to ask the person first.
    Keychain(KeyringError),
    /// The folder or the system of this computer.
    Computer(String),
}

/// Why the code of a paper does not bring a computer in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotByPaper {
    /// The account does not know this code. There is a newer paper or there are newer cards, or these belong to another account.
    NotKnown,
    /// A paper or cards that one device made alone count only after some weeks: whoever has stolen the device could have made them.
    TooNew { until: Stamp },
    /// While this computer waited, somebody who may do so has said that it is not the person's.
    SaidNo,
    /// Somebody who stands above the person has stopped what this paper or these cards had begun. They bring nobody in before this time. She gets a new
    /// paper together with the one who has stopped it ([`azlin_client::enroll::NewSet`]).
    Barred { until: Stamp },
}

impl fmt::Display for NotByPaper {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            NotByPaper::NotKnown => {
                "the account does not know this paper or these cards; newer ones were made since, or they belong to another account"
            }
            NotByPaper::TooNew { .. } => "the paper or the cards do not count yet",
            NotByPaper::SaidNo => "somebody in the account has said no to this computer",
            NotByPaper::Barred { .. } => {
                "somebody in the account has stopped this paper or these cards; they bring nobody in for thirty days"
            }
        })
    }
}

/// Why somebody does not come in with an invitation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotByInvitation {
    /// The line that somebody got is no invitation that this program reads.
    Line(NoInvitation),
    /// The text that was pasted is another one, or a part of it is missing.
    Text(NoAnswer),
    /// This computer does not sign for the answer of whoever was invited.
    NotWelcome(NotWelcome),
    /// The invitation cannot be taken back any more.
    NotOpen(InvitationStands),
    /// The text that lets somebody in is not for this person, or it names a company of which her invitation said nothing.
    NotComing(NotComing),
    /// Another invitation into the same account was begun in this folder.
    Another,
    /// Somebody has changed the account since the text was made that lets her in. For the same answer she gets a new text.
    TooOld,
    /// The storage was set back to a copy since the text was made. The entry that has invited her can be lost with that, so she needs a new
    /// invitation.
    BeforeTheRestore,
    /// The servers know this computer, and the signed log does not have this person in it as she is here.
    NotIn(PersonStands),
}

impl NotByInvitation {
    /// Whether somebody may be trying to deceive this computer.
    const fn is_alarm(&self) -> bool {
        match self {
            // Somebody wants to open her files, or was in under her number before she was.
            NotByInvitation::NotComing(NotComing::OtherCompany)
            | NotByInvitation::NotIn(PersonStands::OtherKeys) => true,
            NotByInvitation::Line(_)
            | NotByInvitation::Text(_)
            | NotByInvitation::NotWelcome(_)
            | NotByInvitation::NotOpen(_)
            | NotByInvitation::NotComing(NotComing::OtherPerson | NotComing::Entry(_))
            | NotByInvitation::Another
            | NotByInvitation::TooOld
            | NotByInvitation::BeforeTheRestore
            | NotByInvitation::NotIn(
                PersonStands::In { .. } | PersonStands::NotThere | PersonStands::Out,
            ) => false,
        }
    }
}

impl fmt::Display for NotByInvitation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotByInvitation::Line(why) => why.fmt(f),
            NotByInvitation::Text(why) => why.fmt(f),
            NotByInvitation::NotWelcome(why) => why.fmt(f),
            NotByInvitation::NotOpen(InvitationStands::Joined) => f.write_str("this person has come into the account by now"),
            NotByInvitation::NotOpen(InvitationStands::NotThere | InvitationStands::Open | InvitationStands::Out) => {
                f.write_str("this invitation is not open")
            }
            NotByInvitation::NotComing(why) => why.fmt(f),
            NotByInvitation::Another => f.write_str("another invitation into this account was begun on this computer; give that one up first"),
            NotByInvitation::TooOld => f.write_str(
                "somebody has changed the account since this text was made; send your answer once more and ask for a new text, the six words stay the \
                 same",
            ),
            NotByInvitation::BeforeTheRestore => f.write_str(
                "the storage was set back to an older copy since this text was made; please ask whoever has invited you for a new invitation",
            ),
            NotByInvitation::NotIn(PersonStands::OtherKeys) => {
                f.write_str("somebody else has come into the account with this invitation; tell whoever has invited you")
            }
            NotByInvitation::NotIn(PersonStands::In { .. } | PersonStands::NotThere | PersonStands::Out) => {
                f.write_str("the account does not have you in its list")
            }
        }
    }
}

impl From<NotByInvitation> for Fault {
    fn from(why: NotByInvitation) -> Fault {
        Fault::Invitation(why)
    }
}

impl From<NotWithdrawn> for Fault {
    fn from(why: NotWithdrawn) -> Fault {
        match why {
            NotWithdrawn::NotOpen(stands) => NotByInvitation::NotOpen(stands).into(),
            NotWithdrawn::Entry(why) => why.into(),
        }
    }
}

impl Fault {
    /// Whether somebody may be trying to deceive this computer. A person has to hear of it, also when a later try goes well.
    #[must_use]
    pub fn is_alarm(&self) -> bool {
        match self {
            Fault::BadList { why, .. } => why.is_alarm(),
            Fault::Invitation(why) => why.is_alarm(),
            Fault::BadNote(_)
            | Fault::NotConfirmed
            | Fault::NoRestore(_)
            | Fault::BadCredential(NotTaken::OtherHistory | NotTaken::ForSomebodyElse) => true,
            Fault::NoAccount
            | Fault::HalfOpened
            | Fault::HasAccount
            | Fault::InUse
            | Fault::SignedOut(_)
            | Fault::Waits { .. }
            | Fault::NoCredential(_)
            | Fault::BadCredential(
                NotTaken::Unreadable
                | NotTaken::NotGivenOut(_)
                | NotTaken::Older
                | NotTaken::OlderList
                | NotTaken::GivenUp,
            )
            | Fault::Busy
            | Fault::NoAnswer(_)
            | Fault::NoTime(_)
            | Fault::NoPersonKey(_)
            | Fault::NotOpened(_)
            | Fault::OtherKind { .. }
            | Fault::Passkey(_)
            | Fault::NoOrder(_)
            | Fault::NoHelp(_)
            | Fault::NoGroup(_)
            | Fault::NotLetIn(_)
            | Fault::NotTakenOut(_)
            | Fault::NoSpace(_)
            | Fault::NoSpaceKnown
            | Fault::Paper(_)
            | Fault::NoNewKey(_)
            | Fault::NoKeys(_)
            | Fault::CodeTooOld
            | Fault::OtherAccount
            | Fault::TooManyTries
            | Fault::Drive(_)
            | Fault::PlainSecrets(_)
            | Fault::Keychain(_)
            | Fault::Computer(_) => false,
        }
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fault::NoAccount => f.write_str("there is no account on this computer"),
            Fault::HalfOpened => {
                f.write_str("the new account of this computer is not open yet; open it once more")
            }
            Fault::HasAccount => f.write_str("there is an account on this computer already"),
            Fault::InUse => f.write_str("another program has this account open"),
            Fault::SignedOut(Ended::NotKnown | Ended::TakenOut) => {
                f.write_str("this computer is signed out; let it in again from another one")
            }
            Fault::Waits { .. } => f.write_str("this computer was let in and has to wait"),
            Fault::NoCredential(Refused::Closed(_)) => f.write_str("the account is closed"),
            Fault::NoCredential(Refused::Update { .. }) => {
                f.write_str("this program is too old for the account")
            }
            Fault::NoCredential(Refused::SignInAtTheCompany) => {
                f.write_str("sign in at your company first")
            }
            Fault::NoCredential(
                Refused::SignInAgain(_) | Refused::NotYet { .. } | Refused::AppEnded,
            ) => f.write_str("the storage does not let this computer in"),
            Fault::BadCredential(why) => why.fmt(f),
            Fault::Busy => f.write_str("another program of this computer is signing in"),
            Fault::NoAnswer(why) => why.fmt(f),
            Fault::NoTime(why) => why.fmt(f),
            Fault::BadList {
                list: List::Team,
                why,
            } => write!(f, "the list of the team: {why}"),
            Fault::BadList {
                list: List::Space(_),
                why,
            } => write!(f, "the list of the members: {why}"),
            Fault::NoPersonKey(why) => why.fmt(f),
            Fault::NotOpened(why) => why.fmt(f),
            Fault::OtherKind { chosen, wants } => write!(
                f,
                "the storage opens this account only as {}, and you have chosen {}; its rules are softer, so nothing was opened",
                a_kind(*wants),
                a_kind(*chosen)
            ),
            Fault::NoRestore(why) => write!(
                f,
                "the storage says that it was set back to an older copy, and its operator has not signed that: {why}"
            ),
            Fault::Passkey(why) => why.fmt(f),
            Fault::NoOrder(why) => why.fmt(f),
            Fault::NoHelp(why) => why.fmt(f),
            Fault::NoGroup(why) => why.fmt(f),
            Fault::NotLetIn(why) => why.fmt(f),
            Fault::NotTakenOut(why) => why.fmt(f),
            Fault::NoSpace(why) => why.fmt(f),
            Fault::NoSpaceKnown => f.write_str(
                "this computer does not know yet where the files of the account are; open the account on another computer of yours, or try it again \
                 later",
            ),
            Fault::Paper(why) => why.fmt(f),
            Fault::Invitation(why) => why.fmt(f),
            Fault::NoNewKey(why) => why.fmt(f),
            Fault::NoKeys(why) => why.fmt(f),
            Fault::CodeTooOld => {
                f.write_str("the code of this computer is too old; show a new one")
            }
            Fault::OtherAccount => f.write_str("this line is for another account"),
            Fault::BadNote(why) => write!(f, "the note from your other computer: {why}"),
            Fault::NotConfirmed => {
                f.write_str("the storage says that it is done, and it is not in the signed list")
            }
            Fault::TooManyTries => f.write_str(
                "other devices were changing the account at the same time; try it again",
            ),
            Fault::Drive(why) => why.fmt(f),
            Fault::PlainSecrets(why) => f.write_str(why),
            Fault::Keychain(why) => why.fmt(f),
            Fault::Computer(why) => f.write_str(why),
        }
    }
}

/// The kind of an account in a sentence.
const fn a_kind(kind: AccountKind) -> &'static str {
    match kind {
        AccountKind::Personal => "one of a single person",
        AccountKind::Family => "one of a family",
        AccountKind::Team => "one of a team",
        AccountKind::Business => "one of a company",
    }
}

impl std::error::Error for Fault {}

impl From<NotDone> for Fault {
    fn from(why: NotDone) -> Fault {
        Fault::NoAnswer(why)
    }
}

impl From<NotRead> for Fault {
    fn from(why: NotRead) -> Fault {
        match why {
            NotRead::Asked(why) => Fault::NoAnswer(why),
            NotRead::List { list, why } => Fault::BadList { list, why },
            NotRead::Disk(why) => Fault::NoAnswer(NotDone::Disk(why)),
            NotRead::Person(why) => Fault::NoPersonKey(why),
            NotRead::Time(why) => Fault::NoTime(why),
        }
    }
}

impl From<Refused> for Fault {
    fn from(why: Refused) -> Fault {
        match why {
            Refused::SignInAgain(ended) => Fault::SignedOut(ended),
            Refused::NotYet {
                until: Said::This(until),
            } => Fault::Waits { until: Some(until) },
            Refused::NotYet {
                until: Said::Nothing,
            } => Fault::Waits { until: None },
            Refused::Closed(_)
            | Refused::Update { .. }
            | Refused::SignInAtTheCompany
            | Refused::AppEnded => Fault::NoCredential(why),
        }
    }
}

impl From<NotTaken> for Fault {
    fn from(why: NotTaken) -> Fault {
        Fault::BadCredential(why)
    }
}

impl From<NoKeys> for Fault {
    fn from(why: NoKeys) -> Fault {
        Fault::NoKeys(why)
    }
}

impl From<NoEntry> for Fault {
    fn from(why: NoEntry) -> Fault {
        Fault::NotOpened(why)
    }
}

impl From<NoPasskey> for Fault {
    fn from(why: NoPasskey) -> Fault {
        match why {
            NoPasskey::Entry(why) => why.into(),
            why @ (NoPasskey::TooMany
            | NoPasskey::AnotherWaits { .. }
            | NoPasskey::NoChange
            | NoPasskey::Unusable(_)) => Fault::Passkey(why),
        }
    }
}

impl From<NotOrdered> for Fault {
    fn from(why: NotOrdered) -> Fault {
        match why {
            NotOrdered::Entry(why) => why.into(),
            why @ (NotOrdered::Outside(_)
            | NotOrdered::TooNew(_)
            | NotOrdered::Empty
            | NotOrdered::NotAnOrder
            | NotOrdered::Text(_)
            | NotOrdered::OtherOrder
            | NotOrdered::OtherNote
            | NotOrdered::SignedAlready
            | NotOrdered::EnoughSigned
            | NotOrdered::DoesNotCount) => Fault::NoOrder(why),
        }
    }
}

impl From<NoHelp> for Fault {
    fn from(why: NoHelp) -> Fault {
        match why {
            NoHelp::Entry(why) => why.into(),
            why @ (NoHelp::Yourself | NoHelp::NoneThere | NoHelp::Keys) => Fault::NoHelp(why),
        }
    }
}

impl From<NoGroupOrder> for Fault {
    fn from(why: NoGroupOrder) -> Fault {
        match why {
            NoGroupOrder::Key(NoNewKey::Team(why)) => why.into(),
            NoGroupOrder::Key(why) => Fault::NoNewKey(why),
            why @ (NoGroupOrder::NoKeyOfNames
            | NoGroupOrder::Name(_)
            | NoGroupOrder::Nobody
            | NoGroupOrder::NoSuchGroup
            | NoGroupOrder::Entropy(_)) => Fault::NoGroup(why),
        }
    }
}

impl From<BadNote> for Fault {
    fn from(why: BadNote) -> Fault {
        Fault::BadNote(why)
    }
}

impl From<NoTime> for Fault {
    fn from(why: NoTime) -> Fault {
        Fault::NoTime(why)
    }
}

impl From<NotLetIn> for Fault {
    fn from(why: NotLetIn) -> Fault {
        Fault::NotLetIn(why)
    }
}

impl From<NoLock> for Fault {
    fn from(why: NoLock) -> Fault {
        Fault::NotTakenOut(why)
    }
}

impl From<NotKept> for Fault {
    fn from(why: NotKept) -> Fault {
        match why {
            NotKept::Key(why) => Fault::NoNewKey(why),
            NotKept::Asked(why) => Fault::NoAnswer(why),
        }
    }
}

impl From<NoSpace> for Fault {
    fn from(why: NoSpace) -> Fault {
        Fault::NoSpace(why)
    }
}

impl From<CloudError> for Fault {
    fn from(why: CloudError) -> Fault {
        Fault::Computer(why.to_string())
    }
}

/// The runtime of the storage crate could not be started.
impl From<DriveError> for Fault {
    fn from(why: DriveError) -> Fault {
        Fault::Computer(why.to_string())
    }
}

/// For the drive above, which decides by the kind of the error. With [`DriveError::Transport`] it goes on with the copy of this computer and
/// tries again later. With [`DriveError::Denied`] it stops and tells the person.
impl From<Fault> for DriveError {
    fn from(why: Fault) -> DriveError {
        let says = why.to_string();
        match why {
            Fault::NoAnswer(NotDone::Stopped) => DriveError::Cancelled,
            Fault::Drive(why) => why,
            Fault::NoAnswer(_)
            | Fault::NoTime(_)
            | Fault::Busy
            | Fault::InUse
            | Fault::TooManyTries
            | Fault::NoPersonKey(NoPersonKey::NotGiven)
            | Fault::NotOpened(NoEntry::LogOld) => DriveError::Transport(says),
            Fault::BadList { ref why, .. } if !why.is_alarm() => DriveError::Transport(says),
            Fault::Computer(_) | Fault::Keychain(_) => DriveError::Io(says),
            Fault::BadList { .. }
            | Fault::NoAccount
            | Fault::HalfOpened
            | Fault::HasAccount
            | Fault::SignedOut(_)
            | Fault::Waits { .. }
            | Fault::NoCredential(_)
            | Fault::BadCredential(_)
            | Fault::NoPersonKey(_)
            | Fault::NotOpened(_)
            | Fault::OtherKind { .. }
            | Fault::NoRestore(_)
            | Fault::Passkey(_)
            | Fault::NoOrder(_)
            | Fault::NoHelp(_)
            | Fault::NoGroup(_)
            | Fault::NotLetIn(_)
            | Fault::NotTakenOut(_)
            | Fault::NoSpace(_)
            | Fault::NoSpaceKnown
            | Fault::Paper(_)
            | Fault::Invitation(_)
            | Fault::NoNewKey(_)
            | Fault::NoKeys(_)
            | Fault::CodeTooOld
            | Fault::OtherAccount
            | Fault::BadNote(_)
            | Fault::NotConfirmed
            | Fault::PlainSecrets(_) => DriveError::Denied { message: says },
        }
    }
}

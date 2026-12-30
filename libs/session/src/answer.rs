//! What the answer to a question for a new credential means for the program.

use azlin_creds::{AccountNotice, OwnDevice};
use azlin_regbase::{ClientVersion, LeaderTime, RefusalWord};

use crate::{issuers::NotGivenOut, keep::KeepFault};

/// The server has answered.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Answered {
    /// There is a new credential.
    Renewed {
        /// What the person has to hear about the account, for example that its paid time ends soon. The
        /// program has the texts. `None` takes away the line that an earlier answer has brought.
        notice: Option<AccountNotice>,
        /// The devices of this person, for the list in the settings. When one of them has a day in
        /// `twice_on`, show the person a line: "Maybe somebody else has a copy of this computer's key."
        /// It says "maybe", because the device can also have come back from a backup. The person takes it
        /// out and lets it in again. An app and a recovery way get no list.
        own: Vec<OwnDevice>,
        /// Whether the next start of the program finds it.
        saved: Saved,
    },
    /// The server says no. The old credential is still there and good until its end.
    Refused(Refused),
    /// The servers have already answered a later question of this device, so this one counts no more.
    /// Example: the laptop asks, and the program is started again before the answer comes. It begins to
    /// count at 1 again, and the servers are at 1 already.
    ///
    /// Ask again at once, with the same [`Turn`](crate::Turn): the next question has a higher number than
    /// the one that the server has named. Ask another server, so that none can keep this device busy with
    /// this answer. And count the questions: after three such answers in a row, stop and say that the
    /// servers give no answer. A program that knows only one server would ask it for ever otherwise.
    AskAgain,
}

/// Whether a new credential is written down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Saved {
    /// It is.
    Yes,
    /// Only this run of the program has it. Nothing is lost by it: after the next start the program asks
    /// once more.
    No(KeepFault),
}

/// Why there is no new credential, by what the program does about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Refused {
    /// Only a person helps, by signing in again.
    SignInAgain(Ended),
    /// The device is new, and its wait is not over. Ask again then.
    NotYet {
        /// When that is, by the clock of the servers.
        until: Said<LeaderTime>,
    },
    /// The account is closed. Asking again changes nothing until its owner has cleared that up.
    Closed(Closed),
    /// This version of the program is too old for the account.
    Update {
        /// The oldest one that may ask.
        at_least: Said<ClientVersion>,
    },
    /// The company wants its own sign-in, and there was none, or it is too long ago.
    SignInAtTheCompany,
    /// An app that speaks for itself: its time is over, or somebody has stopped it.
    AppEnded,
}

/// Why a person has to sign in again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// The server does not know the key. A device hears this too when somebody has taken it out, so do not
    /// tell the person that it never belonged to the account.
    NotKnown,
    /// Somebody has taken this device or this member out.
    TakenOut,
}

/// Why an account is closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closed {
    /// It is locked or archived.
    Locked,
    /// It is banned.
    Banned,
}

/// Something that a server may leave out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Said<T> {
    /// It has said it.
    This(T),
    /// It has not.
    Nothing,
}

impl<T> From<Option<T>> for Said<T> {
    fn from(said: Option<T>) -> Said<T> {
        said.map_or(Said::Nothing, Said::This)
    }
}

impl Refused {
    /// What a word of the server means, with the two facts that may stand beside it.
    pub(crate) fn of(
        word: RefusalWord,
        until: Option<LeaderTime>,
        at_least: Option<ClientVersion>,
    ) -> Refused {
        match word {
            RefusalWord::Unauthorized => Refused::SignInAgain(Ended::NotKnown),
            RefusalWord::CredentialsRevoked => Refused::SignInAgain(Ended::TakenOut),
            RefusalWord::DevicePending => Refused::NotYet {
                until: until.into(),
            },
            RefusalWord::AccountLocked => Refused::Closed(Closed::Locked),
            RefusalWord::AccountBanned => Refused::Closed(Closed::Banned),
            RefusalWord::ClientTooOld => Refused::Update {
                at_least: at_least.into(),
            },
            RefusalWord::SsoRequired | RefusalWord::SsoStale => Refused::SignInAtTheCompany,
            RefusalWord::AppExpired | RefusalWord::AppNotActive => Refused::AppEnded,
        }
    }
}

/// The answer is not used. The device is as it was before the question.
///
/// At [`NotTaken::GivenUp`] a later question is still on its way, so wait for its answer. In all other cases
/// the fault is the server's, and the next question goes to another one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotTaken {
    /// The credential cannot be read, or it has ended before it began.
    #[error("the server sent a credential that cannot be read")]
    Unreadable,
    /// The credential is one for another account, device, app or key. With it this program would
    /// speak as somebody else, and store its files with them.
    #[error("the server sent the credential of somebody else")]
    ForSomebodyElse,
    /// The keys of this storage have not given out the credential, as far as this device knows them. Either the
    /// server has made it up, or the list of the servers on this device is an old one. Get the newest list
    /// before the next question.
    #[error(transparent)]
    NotGivenOut(#[from] NotGivenOut),
    /// The credential names another entry of the team log than the one before it, under the same number.
    /// Then the log has two histories, and one of them is false. The person has to hear that.
    #[error("the server knows another history of this team")]
    OtherHistory,
    /// The credential is from an earlier time than the one that this device has. A server has kept it back,
    /// and gives it out now.
    #[error("the server sent an older credential than the one of this device")]
    Older,
    /// The credential was given out by servers that knew fewer entries of the team log than this device
    /// does. With it the device would take their old list for the present one.
    #[error("the server sent a credential from an older list of this team")]
    OlderList,
    /// It is the answer to a question that was given up. This device has asked again since, and the servers
    /// count the credential in this answer as lost.
    #[error("this is the answer to a question that was given up")]
    GivenUp,
}

#[cfg(test)]
#[path = "answer_test.rs"]
mod tests;

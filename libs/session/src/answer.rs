//! What the answer to a question for a new credential means for the program.

use azlin_regbase::{ClientVersion, LeaderTime, RefusalWord, SmallText};

use crate::keep::KeepFault;

/// The server has answered.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Answered {
    /// There is a new credential.
    Renewed {
        /// What the server wants the person to hear, for example that the account ends soon. The program
        /// has the texts, and leaves out a word that it does not know.
        notices: Vec<SmallText>,
        /// Whether the next start of the program finds it.
        saved: Saved,
    },
    /// The server says no. The old credential is still there and good until its end.
    Refused(Refused),
}

/// Whether a new credential is written down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Saved {
    /// It is.
    Yes,
    /// Only this run of the program has it. That happens to somebody with a key alone, and nothing is lost
    /// by it: after the next start the program asks once more.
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
    /// The server does not know the key or the token. A device with a key hears this too when somebody has
    /// taken it out, so do not tell the person that it never belonged to the account.
    NotKnown,
    /// Somebody has taken this device or this member out.
    TakenOut,
    /// The token was used a second time. This crate does not do that, so somebody else may have a
    /// copy of it: tell the person.
    TokenUsedTwice,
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
            RefusalWord::TokenReuse => Refused::SignInAgain(Ended::TokenUsedTwice),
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

/// The server says yes, and what it sends is not used. The device is as it was before the question.
/// The fault is the server's or the disk's, so the next question goes to another server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotTaken {
    /// The credential cannot be read, or it has ended before it began.
    #[error("the server sent a credential that cannot be read")]
    Unreadable,
    /// The credential is one for another account, device, app or key. With it this program would
    /// speak as somebody else, and store its files with them.
    #[error("the server sent the credential of somebody else")]
    ForSomebodyElse,
    /// The credential names another entry of the team log than the one before it, under the same number.
    /// Then the log has two histories, and one of them is false. The person has to hear that.
    #[error("the server knows another history of this team")]
    OtherHistory,
    /// The server has spent the token and sends no new one.
    #[error("the server sent no new token")]
    NoToken,
    /// The new token cannot be written down. It is not used: after a start without it the device
    /// would show the old one, and that looks like a thief.
    #[error(transparent)]
    NotKept(#[from] KeepFault),
}

#[cfg(test)]
#[path = "answer_test.rs"]
mod tests;

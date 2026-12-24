//! Why a server did not do something, in the words of the window. azproxy has a sentence for a terminal ([`Answer::trouble`]), and that one is
//! English: here each cause has its own words, and only a failure without a cause that this program knows brings the sentence of the server.

use azproxy::outcome::{Answer, Cause, Left, Net, Reason, Sent};
use azworkspace_core::words::Words;

/// The most characters of a sentence of a server.
const MOST: usize = 300;

/// The words for a cause; `None` for one that only the server can explain.
const fn cause(cause: &Cause) -> Option<&'static str> {
    Some(match cause {
        Cause::Net(Net::Unreachable | Net::NoLink) => "azworkspace-answer-unreachable",
        Cause::Net(Net::TimedOut | Net::LinkLost | Net::AskingEnded) => "azworkspace-answer-silent",
        Cause::Net(Net::Unreadable) => "azworkspace-answer-unreadable",
        Cause::PinBudget => "azworkspace-pages-backend-pin-budget",
        Cause::MemoryFull => "azworkspace-pages-backend-memory-full",
        Cause::Unsupported | Cause::TooOld => "azworkspace-answer-old",
        Cause::NeedsDatabase => "azworkspace-answer-needs-database",
        Cause::NoSite => "azworkspace-answer-no-site",
        Cause::VersionMissing => "azworkspace-answer-no-version",
        Cause::NoServer => "azworkspace-answer-no-server",
        Cause::Preparing => "azworkspace-answer-preparing",
        Cause::NotYet => "azworkspace-answer-not-yet",
        Cause::NotSeen => "azworkspace-answer-not-seen",
        Cause::SecretUnset(_) => "azworkspace-answer-secret-unset",
        Cause::AppStarts => "azworkspace-answer-app-starts",
        Cause::AppDown => "azworkspace-answer-app-down",
        Cause::NotSetUp => "azworkspace-answer-not-set-up",
        Cause::NotHeldBack => "azworkspace-answer-not-held-back",
        Cause::NotForIt => "azworkspace-answer-not-for-it",
        Cause::NoDatabase => "azworkspace-answer-no-database",
        Cause::DatabaseCheck => "azworkspace-answer-database",
        Cause::StatementsFail => "azworkspace-answer-statements",
        Cause::StatementsUnasked => "azworkspace-answer-statements-unasked",
        Cause::SecretsStay => "azworkspace-answer-secrets",
        Cause::LogBroken => "azworkspace-answer-log",
        Cause::Busy => "azworkspace-answer-busy",
        Cause::AccessUnsure => "azworkspace-pages-backend-access-unsure",
        Cause::AccessMissing => "azworkspace-pages-backend-access-missing",
        Cause::MailRefused => "azworkspace-answer-mail-refused",
        Cause::Stranger => "azworkspace-answer-stranger",
        // What ended the work in the middle stands in the sentence of the server only: a full disk, a file that cannot be read.
        Cause::HalfApplied | Cause::Unlisted(_) => return None,
    })
}

/// Why a row is not done, and what is said before the sentence of a server; `None` for a row that is done.
fn state<T>(answer: &Answer<T>) -> Option<(&'static str, &Reason)> {
    match answer {
        Answer::Done(_) => None,
        Answer::Partly { left, .. } => left.first().map(|part| match part {
            Left::Undone(reason) => ("azworkspace-answer-failed", reason),
            Left::Open(reason) => ("azworkspace-answer-not-known", reason),
        }),
        Answer::Refused(reason) => Some(("azworkspace-answer-refused", reason)),
        Answer::Failed(reason) => Some(("azworkspace-answer-failed", reason)),
        Answer::NoAnswer { sent: Sent::No, reason } => Some(("azworkspace-answer-unreached", reason)),
        Answer::NoAnswer { sent: Sent::Maybe, reason } | Answer::NotKnown(reason) => Some(("azworkspace-answer-not-known", reason)),
        Answer::NotAsked(reason) => Some(("azworkspace-answer-not-asked", reason)),
    }
}

/// What is wrong with a row, as words of its own; `None` when all of it is done.
pub(crate) fn trouble<T>(answer: &Answer<T>) -> Option<Words> {
    let (state, reason) = state(answer)?;
    Some(cause(&reason.why).map_or_else(|| Words::new(state).arg("why", theirs(reason)), Words::new))
}

/// The same for the end of a sentence that says already that it is not done (`{ $why }`): the key of the words, which
/// [`crate::ws_look::say`] says in the language of the window, or the sentence of the server.
pub(crate) fn why<T>(answer: &Answer<T>) -> Option<String> {
    let (_, reason) = state(answer)?;
    Some(cause(&reason.why).map_or_else(|| theirs(reason), str::to_string))
}

fn theirs(reason: &Reason) -> String {
    reason.text.chars().take(MOST).collect()
}

#[cfg(test)]
#[path = "ws_answer_test.rs"]
mod ws_answer_test;

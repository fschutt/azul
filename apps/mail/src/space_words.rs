//! Why an account on Azlin servers does not open, in the words of the window.
//!
//! What happens often has a sentence of its own, for example that the computer is offline. The other reasons come in the words of the kit behind it,
//! which are English.

use azcloud_kit::devices::{Fault, Refused};
use azmail_core::space_account::NotOpened;
use azul_appkit::phrase::Phrase;

use crate::{azlin_sync::drive_error, sync::SyncError, ui_space::day_of};

fn because(key: &str, why: &Fault) -> Phrase {
    Phrase::new(key).arg("why", why.to_string())
}

/// `otherwise` is the sentence for a reason that has none of its own. It says `{ $why }`.
pub(crate) fn why_not(why: &Fault, otherwise: &str) -> Phrase {
    if why.is_alarm() {
        return because("azmail-space-alarm", why);
    }
    match why {
        Fault::NoAnswer(answer) if !answer.is_final() => Phrase::new("azmail-space-offline"),
        Fault::NoTime(_) => Phrase::new("azmail-space-offline"),
        Fault::InUse => Phrase::new("azmail-space-in-use"),
        Fault::SignedOut(_) => Phrase::new("azmail-space-signed-out"),
        Fault::NoAccount | Fault::HalfOpened => Phrase::new("azmail-space-connect-first"),
        Fault::NoSpaceKnown => Phrase::new("azmail-space-no-files"),
        Fault::Waits { until: Some(until) } => Phrase::new("azmail-space-counts-from").arg("when", day_of(until.as_secs())),
        Fault::Waits { until: None } => Phrase::new("azmail-space-counts-later"),
        Fault::NoCredential(Refused::Closed(_)) => Phrase::new("azmail-space-is-closed"),
        Fault::NoCredential(Refused::Update { .. }) => Phrase::new("azmail-space-update"),
        Fault::NoCredential(Refused::SignInAtTheCompany) => Phrase::new("azmail-space-company"),
        _another_fault => because(otherwise, why),
    }
}

/// Why Send / Receive does not open the account.
pub(crate) fn not_open(why: NotOpened) -> SyncError {
    let why = match why {
        NotOpened::Drive(why) => return drive_error(why),
        NotOpened::Fault(why) => why,
    };
    let says = why_not(&why, "azmail-space-not-open");
    match why {
        Fault::SignedOut(_) | Fault::NoAccount | Fault::HalfOpened => SyncError::NotInAccount(says),
        _another_fault => SyncError::Refused(says),
    }
}

#[cfg(test)]
#[path = "space_words_test.rs"]
mod tests;

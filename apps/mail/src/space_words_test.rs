use azcloud_kit::devices::{Closed, Ended};
use azul_appkit::l10n::{set_locale, t_phrase};
use azul_storage::DriveError;

use super::*;

const OTHERWISE: &str = "azmail-space-not-open";

/// A person who reads German gets a German sentence for what happens often. A key without a text would be shown as it is.
#[test]
fn what_happens_often_is_said_in_the_language_of_the_window() {
    let _words = crate::l10n::in_english();
    for (why, english, german) in [
        (Fault::InUse, "Another AzMail", "Ein anderes AzMail"),
        (Fault::SignedOut(Ended::TakenOut), "signed out", "abgemeldet"),
        (Fault::NoAccount, "Connect this device", "Verbinden Sie zuerst"),
        (Fault::NoSpaceKnown, "where the files", "wo die Dateien"),
        (Fault::Waits { until: None }, "let in", "hinzugefügt"),
        (Fault::NoCredential(Refused::Closed(Closed::Locked)), "is closed", "geschlossen"),
        (Fault::NoCredential(Refused::SignInAtTheCompany), "your company", "Ihrem Unternehmen"),
    ] {
        let phrase = why_not(&why, OTHERWISE);
        assert_ne!(phrase.key, OTHERWISE, "{why}");
        for (language, words) in [("en-US", english), ("de-DE", german)] {
            let _language = set_locale(language);
            let said = t_phrase(&phrase);
            assert!(said.contains(words), "{language}: {said}");
        }
    }
    let rare = why_not(&Fault::NotConfirmed, OTHERWISE);
    assert_eq!(rare.key, OTHERWISE);
    assert!(t_phrase(&rare).contains(&Fault::NotConfirmed.to_string()));
}

/// A device that is out has to be connected again, and the page of the account opens for that. For a storage that is offline it stays closed.
#[test]
fn only_a_device_that_is_not_in_the_account_opens_its_page() {
    let out = not_open(NotOpened::Fault(Fault::SignedOut(Ended::TakenOut)));
    assert!(matches!(out, SyncError::NotInAccount(_)), "{out:?}");
    let busy = not_open(NotOpened::Fault(Fault::InUse));
    assert!(matches!(busy, SyncError::Refused(_)), "{busy:?}");
    let offline = not_open(NotOpened::Drive(DriveError::Transport(String::from("no network"))));
    assert!(matches!(offline, SyncError::Connect(_)), "{offline:?}");
}

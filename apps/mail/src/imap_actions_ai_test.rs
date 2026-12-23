//! What the window says of the on-device sorting.

use crate::{ai_run::Outcome, imap_actions::imap_sentences, sync::SyncReport, told::Told};

#[test]
fn the_window_says_what_the_on_device_sorting_did_and_why_it_did_not_run() {
    let _words = crate::l10n::in_english();
    let left_alone = SyncReport { ai: Some(Outcome { looked_at: 9, ..Outcome::default() }), ..SyncReport::default() };
    assert!(imap_sentences(&left_alone).is_empty(), "mail looked at and left alone is not news");
    let done = SyncReport { ai: Some(Outcome { looked_at: 9, labelled: 2, categorised: 1, suggested: 3 }), ..SyncReport::default() };
    assert_eq!(imap_sentences(&done), [Told::News(String::from("On-device sorting: 2 labeled, 1 sorted into a category, 3 suggested."))]);
    let broken = SyncReport { ai_problem: Some(String::from("not a rules file")), ..SyncReport::default() };
    assert_eq!(imap_sentences(&broken), [Told::Problem(String::from("The on-device sorting did not run: not a rules file"))]);
}

#[test]
fn the_german_window_says_it_in_german() {
    let _words = azul_appkit::l10n::keep_in(&crate::l10n::sources(), "de-DE");
    let done = SyncReport { ai: Some(Outcome { looked_at: 9, labelled: 2, categorised: 1, suggested: 3 }), ..SyncReport::default() };
    assert_eq!(imap_sentences(&done), [Told::News(String::from("Sortierung auf diesem Gerät: 2 beschriftet, 1 in eine Kategorie sortiert, 3 vorgeschlagen."))]);
}

//! The words and the place of the transcript's button. What is built from them is looked at by the scenario files (`e2e/meet_transcribe.json`).

use super::*;

use crate::ui::{bar_controls, with_transcribe, BarControl};

#[test]
fn the_button_stands_before_leave_in_a_call_and_nowhere_else() {
    assert_eq!(with_transcribe(bar_controls(false, true, false), false), bar_controls(false, true, false));
    assert_eq!(
        with_transcribe(bar_controls(false, true, false), true),
        vec![BarControl::Mic, BarControl::Camera, BarControl::Deafen, BarControl::View, BarControl::Transcribe, BarControl::Leave]
    );
    // A call that is no room's has no Leave: the button ends the bar.
    assert_eq!(with_transcribe(bar_controls(false, false, false), true).last(), Some(&BarControl::Transcribe));
    // The control of the landed list is not in it: the bar's own list is unchanged.
    assert!(!bar_controls(true, true, true).contains(&BarControl::Transcribe));
}

#[test]
fn the_button_says_what_it_does_now_in_both_languages() {
    let _words = crate::l10n::in_english();
    assert_eq!(button_words(false), "Transcribe");
    assert_eq!(button_words(true), "Stop transcribing");
    let _language = azul_appkit::l10n::set_locale("de-DE");
    assert_eq!(button_words(false), "Mitschreiben");
    assert_eq!(button_words(true), "Mitschrift beenden");
    let _language = azul_appkit::l10n::set_locale("en-US");
}

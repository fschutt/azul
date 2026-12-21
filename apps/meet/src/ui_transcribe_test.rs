//! The words of the transcript's button. What is built from them is looked at by the scenario files (`e2e/meet_transcribe.json`).

use super::*;

#[test]
fn the_button_says_what_it_does_now_in_both_languages() {
    let _words = crate::l10n::in_english();
    assert_eq!(button_words(false), "Turn on captions");
    assert_eq!(button_words(true), "Turn off captions");
    let _language = azul_appkit::l10n::set_locale("de-DE");
    assert_eq!(button_words(false), "Untertitel einschalten");
    assert_eq!(button_words(true), "Untertitel ausschalten");
    let _language = azul_appkit::l10n::set_locale("en-US");
}

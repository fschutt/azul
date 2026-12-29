//! What the output of a program may do with the clipboard (OSC 52).

use azul::callbacks::RefAny;

use super::*;

/// A window with the first tab shown and `output` in a tab behind it.
fn window_with(output: &[u8]) -> AppState {
    let mut st = AppState::new(RefAny::new(0u8), true);
    st.open_tab();
    st.open_tab();
    st.tabs[1].session = Session::replay(output, START_GRID, 100);
    st.select_tab(0);
    st
}

/// "secret" in base64, asked for by the output.
const ASKS: &[u8] = b"\x1b]52;c;c2VjcmV0\x07";

#[test]
fn output_that_wants_the_clipboard_is_refused_and_the_window_says_so() {
    let _words = crate::l10n::in_english();
    let mut st = window_with(ASKS);
    assert_eq!(st.note_copies(), OutputCopy::Refused);
    assert_eq!(st.notice, azul_appkit::l10n::t("azterm-copy-refused"));
    // dismissed, it stays away until the output asks again
    st.notice.clear();
    assert_eq!(st.note_copies(), OutputCopy::NotAsked);
    assert!(st.notice.is_empty());
}

#[test]
fn the_window_that_was_told_so_lets_it_copy_and_a_new_one_does_not() {
    let _words = crate::l10n::in_english();
    let mut st = window_with(ASKS);
    st.switch_output_copies();
    assert_eq!(st.note_copies(), OutputCopy::Allowed(String::from("secret")));
    assert!(st.notice.is_empty());
    assert_eq!(window_with(ASKS).note_copies(), OutputCopy::Refused);
}

//! The save state and what it says; the status line's facts.

use super::*;

#[test]
fn a_failed_write_outranks_a_waiting_one_and_a_waiting_one_outranks_reading() {
    assert_eq!(save_state_of(true, 2, 5, 1), SaveState::Failed(2));
    assert_eq!(save_state_of(true, 0, 3, 0), SaveState::Saving(3));
    assert_eq!(save_state_of(true, 0, 0, 2), SaveState::Saving(1), "a file job counts as one write");
    assert_eq!(save_state_of(false, 0, 0, 0), SaveState::Reading);
    assert_eq!(save_state_of(true, 0, 0, 0), SaveState::Saved);
}

#[test]
fn the_pie_is_full_and_green_when_saved_half_while_busy_and_red_when_failing() {
    assert_eq!(save_pie(SaveState::Saved), (1.0, PieTone::Good));
    assert_eq!(save_pie(SaveState::Saving(1)), (0.5, PieTone::Busy));
    assert_eq!(save_pie(SaveState::Reading), (0.5, PieTone::Busy));
    assert_eq!(save_pie(SaveState::Failed(1)), (1.0, PieTone::Danger));
}

#[test]
fn a_save_state_says_itself_in_words() {
    let _words = crate::l10n::in_english();
    assert_eq!(save_text(SaveState::Saved), "Saved");
    assert_eq!(save_text(SaveState::Reading), "Reading...");
    assert_eq!(save_text(SaveState::Saving(3)), "Saving 3...");
    assert_eq!(save_text(SaveState::Failed(2)), "2 not saved - retry");
}

#[test]
fn a_phone_has_no_standing_status_line_and_speaks_only_while_a_write_fails() {
    assert!(is_silent(true, SaveState::Saved));
    assert!(is_silent(true, SaveState::Saving(2)));
    assert!(is_silent(true, SaveState::Reading));
    assert!(!is_silent(true, SaveState::Failed(1)));
    for state in [SaveState::Saved, SaveState::Failed(1)] {
        assert!(!is_silent(false, state), "a desktop keeps its status line");
    }
}

#[test]
fn the_status_line_keeps_words_only_for_what_the_icon_cannot_say() {
    let _words = crate::l10n::in_english();
    assert_eq!(save_words(SaveState::Saved), None);
    assert_eq!(save_words(SaveState::Saving(3)), None);
    assert_eq!(save_words(SaveState::Reading), Some("Reading...".to_string()));
    assert_eq!(save_words(SaveState::Failed(2)), Some("2 not saved - retry".to_string()));
}

#[test]
fn the_icon_shows_the_save_state_and_none_while_the_files_are_read() {
    assert_eq!(sync_of(SaveState::Saved), Some(DocSync::Saved));
    assert_eq!(sync_of(SaveState::Saving(1)), Some(DocSync::Saving));
    assert_eq!(sync_of(SaveState::Failed(1)), Some(DocSync::Failed));
    assert_eq!(sync_of(SaveState::Reading), None);
}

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
    crate::l10n::in_english();
    assert_eq!(save_text(SaveState::Saved), "Saved");
    assert_eq!(save_text(SaveState::Reading), "Reading...");
    assert_eq!(save_text(SaveState::Saving(3)), "Saving 3...");
    assert_eq!(save_text(SaveState::Failed(2)), "2 not saved - retry");
}

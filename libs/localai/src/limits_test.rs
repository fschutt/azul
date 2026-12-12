use crate::limits::{cap, cap_chars, ram_fits, Limits};

#[test]
fn a_value_under_the_ceiling_is_left_alone_and_no_note_is_made() {
    assert_eq!(cap("ai-limit-questions", 5, 32), (5, None));
}

#[test]
fn a_value_over_the_ceiling_is_cut_and_the_note_says_how_much() {
    let (used, note) = cap("ai-limit-questions", 100, 32);
    assert_eq!(used, 32);
    let note = note.expect("a note");
    assert_eq!((note.key, note.asked, note.used), ("ai-limit-questions", 100, 32));
}

#[test]
fn text_is_cut_at_a_character_boundary_not_in_the_middle_of_a_letter() {
    let (text, note) = cap_chars("ai-limit-mail", "äöüß-abc", 4);
    assert_eq!(text, "äöüß");
    assert_eq!(note.map(|n| n.asked), Some(8));
    assert_eq!(cap_chars("ai-limit-mail", "kurz", 10), ("kurz", None));
}

#[test]
fn the_scale_is_one_to_eight_and_the_trained_sizes_do_not_move() {
    assert_eq!(Limits::scaled(0), Limits::scaled(1));
    assert_eq!(Limits::scaled(99), Limits::scaled(8));
    assert_eq!(Limits::scaled(8).mail_chars, Limits::DEFAULT.mail_chars * 8);
    assert_eq!(Limits::scaled(8).kev_state_tokens, 384);
}

#[test]
fn a_model_that_does_not_fit_in_the_free_memory_gets_a_note() {
    assert!(ram_fits(900, 4000).is_none());
    let note = ram_fits(3200, 3000).expect("too large");
    assert_eq!((note.key, note.asked, note.used), ("ai-limit-ram", 3200, 2250));
    assert!(ram_fits(100, 0).is_some());
}

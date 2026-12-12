//! What is printed and what the file is called: the choice on a state with the sample book, no
//! render.

use super::*;
use crate::ui::ui_test::{empty_app, sample_app};

#[test]
fn the_card_of_the_selected_contact_is_printed_into_a_file_named_after_it() {
    let _words = crate::l10n::in_english();
    let mut app = sample_app();
    let first = app.view()[0];
    app.selected = Some(app.book[first].uid.clone());
    let (name, _) = document(&app, false).expect("a card");
    assert!(name.ends_with(".pdf"));
    let stem = name.trim_end_matches(".pdf");
    assert!(stem.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'), "{name}");
    assert!(!stem.starts_with('-') && !stem.ends_with('-'), "{name}");
}

#[test]
fn without_a_selected_contact_there_is_no_card() {
    let _words = crate::l10n::in_english();
    let mut app = sample_app();
    app.selected = None;
    assert!(document(&app, false).is_none());
}

#[test]
fn the_list_is_printed_into_a_file_of_the_time_and_an_empty_list_is_not_printed() {
    let _words = crate::l10n::in_english();
    let app = sample_app();
    let (name, _) = document(&app, true).expect("a list");
    assert!(name.starts_with("contacts-") && name.ends_with(".pdf"), "{name}");
    assert!(document(&empty_app(), true).is_none());
}

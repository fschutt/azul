//! What the main view is, said to the place: the plain mapping, no window.

use super::*;
use crate::ui::{ui_test::empty_app, Form};

#[test]
fn the_list_is_the_card_screen_and_each_view_is_its_own() {
    let mut app = empty_app();
    assert_eq!(screen_of(&app.reading), Screen::Card);
    app.reading = Reading::Edit(Form::new(None));
    assert_eq!(screen_of(&app.reading), Screen::Edit { new: true });
    let existing = crate::contact::Contact { uid: "a".into(), given: "Anna".into(), ..crate::contact::Contact::default() };
    app.reading = Reading::Edit(Form::new(Some(&existing)));
    assert_eq!(screen_of(&app.reading), Screen::Edit { new: false });
}

#[test]
fn the_words_of_the_place_are_the_windows_in_english() {
    crate::l10n::in_english();
    let w = words();
    assert_eq!(w.contacts, "Contacts");
    assert_eq!(w.all, "All contacts");
    assert_eq!(w.duplicates, "Possible duplicates");
    assert_eq!(w.new_contact, "New contact");
}

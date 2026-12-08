//! What the main view is, said to the place, and the two upper rows of the Home band: the plain mapping, no window.

use super::*;
use crate::ui::ui_test::empty_app;

#[test]
fn the_list_is_the_card_screen_and_each_view_is_its_own() {
    let mut app = empty_app();
    assert_eq!(screen_of(&app.reading), Screen::Card);
    app.reading = Reading::edit(None);
    assert_eq!(screen_of(&app.reading), Screen::Edit { new: true });
    let existing = crate::contact::Contact { uid: "a".into(), given: "Anna".into(), ..crate::contact::Contact::default() };
    app.reading = Reading::edit(Some(&existing));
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

#[test]
fn over_the_list_a_selected_contact_is_the_big_row_under_the_shown_list_and_its_count() {
    let place = nav::Place { parent: "Contacts".into(), name: "Favorites".into() };
    assert_eq!(rows_of(&place, Some("Anna Berg"), 12), ("Favorites \u{b7} 12".to_string(), "Anna Berg".to_string()));
}

#[test]
fn with_no_contact_or_over_a_screen_the_rows_are_the_places_parent_and_name() {
    let place = nav::Place { parent: "Contacts".into(), name: "Edit contact".into() };
    assert_eq!(rows_of(&place, None, 12), ("Contacts".to_string(), "Edit contact".to_string()));
}

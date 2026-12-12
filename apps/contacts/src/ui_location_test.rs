//! What the main view is, said to the place, and the lines of the Home band: the plain mapping, no window.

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
    let _words = crate::l10n::in_english();
    let w = words();
    assert_eq!(w.contacts, "Contacts");
    assert_eq!(w.all, "All contacts");
    assert_eq!(w.duplicates, "Possible duplicates");
    assert_eq!(w.new_contact, "New contact");
}

/// A contact with the given name parts, nothing else.
fn named(prefix: &str, given: &str, additional: &str, family: &str, suffix: &str) -> Contact {
    Contact {
        prefix: prefix.into(),
        given: given.into(),
        additional: additional.into(),
        family: family.into(),
        suffix: suffix.into(),
        ..Contact::default()
    }
}

#[test]
fn a_contact_with_both_names_has_the_first_small_over_the_last_big() {
    assert_eq!(names_of(&named("", "Amelie", "", "Becker-Lindqvist", "")), (Some("Amelie".to_string()), "Becker-Lindqvist".to_string()));
}

#[test]
fn the_prefix_and_the_additional_names_stay_with_the_first_name_and_the_suffix_with_the_last() {
    assert_eq!(names_of(&named("Dr.", "Anna", "Maria", "Berg", "Jr.")), (Some("Dr. Anna Maria".to_string()), "Berg Jr.".to_string()));
}

#[test]
fn a_contact_with_one_name_part_or_none_has_one_big_line_and_no_small_one() {
    let _words = crate::l10n::in_english();
    assert_eq!(names_of(&named("", "Cher", "", "", "")), (None, "Cher".to_string()));
    assert_eq!(names_of(&named("Dr.", "", "", "Berg", "")), (None, "Dr. Berg".to_string()));
    let company = Contact { org: "Northwind".into(), ..Contact::default() };
    assert_eq!(names_of(&company), (None, "Northwind".to_string()));
    assert_eq!(names_of(&Contact::default()), (None, "(no name)".to_string()));
}

#[test]
fn with_a_contact_selected_the_lines_are_its_names_and_without_one_the_big_line_is_the_places_name() {
    let place = nav::Place { parent: "Contacts".into(), name: "Favorites".into() };
    let anna = named("", "Anna", "", "Berg", "");
    assert_eq!(lines_of(&place, Some(&anna)), (Some("Anna".to_string()), "Berg".to_string()));
    assert_eq!(lines_of(&place, None), (None, "Favorites".to_string()));
    let screen = nav::Place { parent: "Contacts".into(), name: "Edit contact".into() };
    assert_eq!(lines_of(&screen, None), (None, "Edit contact".to_string()));
}

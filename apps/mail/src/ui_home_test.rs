//! The Home band: the four buttons and what the two upper rows say.

use super::*;

#[test]
fn the_grid_holds_four_buttons_of_known_commands() {
    assert_eq!(GRID.len(), 4);
    let actions: Vec<Action> = GRID.iter().map(|&(_, _, action)| action).collect();
    assert_eq!(actions, [Action::NewMail, Action::Reply, Action::Archive, Action::Delete]);
}

#[test]
fn every_button_has_an_icon_and_a_name_of_the_resources() {
    let english = include_str!("../resources/en.ftl");
    let german = include_str!("../resources/de.ftl");
    for (icon, name, _) in GRID.iter() {
        assert!(!icon.is_empty(), "the button {name} has no icon");
        let key = format!("{name} =");
        assert!(english.lines().any(|line| line.starts_with(&key)), "en.ftl has no {name}");
        assert!(german.lines().any(|line| line.starts_with(&key)), "de.ftl has no {name}");
    }
}

#[test]
fn the_buttons_of_the_grid_are_one_per_command() {
    for (i, (_, _, first)) in GRID.iter().enumerate() {
        for (_, _, second) in GRID.iter().skip(i + 1) {
            assert_ne!(first, second, "two buttons run the same command");
        }
    }
}

#[test]
fn the_big_line_is_the_subject_of_the_open_message_else_the_folder() {
    assert_eq!(big_line(Some("Offer for Q4"), "Inbox"), "Offer for Q4");
    assert_eq!(big_line(Some("  Offer for Q4  "), "Inbox"), "Offer for Q4");
    assert_eq!(big_line(None, "Inbox"), "Inbox");
    assert_eq!(big_line(Some(""), "Inbox"), "Inbox", "a message with no subject says the folder");
    assert_eq!(big_line(Some("   "), "Sent Items"), "Sent Items");
}

#[test]
fn row_1_names_the_folder_and_the_place_of_the_open_message() {
    let _words = crate::l10n::in_english();
    assert_eq!(where_text(Some("ada@example.org"), "Inbox", Some((3, 16))), "Inbox - 3 of 16");
    assert_eq!(where_text(None, "Inbox", Some((1, 12))), "Inbox - 1 of 12");
    assert_eq!(where_text(Some("ada@example.org"), "Inbox", Some((0, 16))), "ada@example.org", "places count from 1");
    assert_eq!(where_text(Some("ada@example.org"), "Inbox", Some((17, 16))), "ada@example.org", "a place past the end is none");
}

#[test]
fn row_1_names_the_mailbox_while_row_2_is_the_folder() {
    assert_eq!(where_text(Some("ada@example.org"), "Inbox", None), "ada@example.org");
    assert_eq!(where_text(None, "Inbox", None), "Inbox", "with no mailbox the folder is all there is");
}

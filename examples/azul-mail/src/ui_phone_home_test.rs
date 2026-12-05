//! A phone's Home band: which command a tool runs and what the big line says.

use super::*;

#[test]
fn every_tool_runs_its_command() {
    assert_eq!(action_of(TOOL_NEW), Some(Action::NewMail));
    assert_eq!(action_of(TOOL_REPLY), Some(Action::Reply));
    assert_eq!(action_of(TOOL_FORWARD), Some(Action::Forward));
    assert_eq!(action_of(TOOL_ARCHIVE), Some(Action::Archive));
    assert_eq!(action_of(TOOL_DELETE), Some(Action::Delete));
}

#[test]
fn an_id_that_is_no_tool_runs_nothing() {
    assert_eq!(action_of(""), None);
    assert_eq!(action_of("Reply"), None, "ids are case sensitive");
    assert_eq!(action_of("reply-all"), None);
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
fn only_a_search_filters_the_list_a_command_or_nothing_does_not() {
    assert_eq!(search_of("garden"), "garden");
    assert_eq!(search_of("/reply"), "");
    assert_eq!(search_of("  /archive now"), "");
    assert_eq!(search_of(""), "");
    assert_eq!(search_of("   "), "");
}

#[test]
fn the_context_line_names_the_place_of_the_open_message() {
    assert_eq!(with_position("ada@example.org / Inbox", Some((3, 16))), "ada@example.org / Inbox - 3 of 16");
    assert_eq!(with_position("ada@example.org / Inbox", None), "ada@example.org / Inbox");
    assert_eq!(with_position("Inbox", Some((0, 16))), "Inbox", "places count from 1");
    assert_eq!(with_position("Inbox", Some((17, 16))), "Inbox", "a place past the end is none");
}

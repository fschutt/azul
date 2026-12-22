//! A phone's message window: what its tools stand for and when the Cc and Bcc rows show.

use azul_appkit::{flow::Quick, text_ribbon::BAR};

use super::*;

#[test]
fn every_tool_of_the_two_bars_stands_for_one_action() {
    let tools = [
        (TOOL_BACK, ComposeAction::Back),
        (TOOL_ATTACH, ComposeAction::AttachFile),
        (TOOL_SAVE, ComposeAction::Save),
        (TOOL_DISCARD, ComposeAction::Discard),
        (TOOL_SEND, ComposeAction::Send),
        ("undo", ComposeAction::Text(Quick::Undo)),
        ("bold", ComposeAction::Text(Quick::Bold)),
        (TOOL_LINK, ComposeAction::ToggleLink),
        (TOOL_RECIPIENTS, ComposeAction::ToggleRecipients),
    ];
    for (id, action) in tools {
        assert_eq!(action_of(id), Some(action), "{id}");
    }
}

#[test]
fn an_id_that_is_no_tool_does_nothing() {
    assert_eq!(action_of(""), None);
    assert_eq!(action_of("Send"), None, "ids are case sensitive");
    assert_eq!(action_of("Bold"), None, "ids are case sensitive");
}

#[test]
fn the_tool_ids_are_all_different() {
    let ids = [
        TOOL_BACK,
        TOOL_ATTACH,
        TOOL_SAVE,
        TOOL_DISCARD,
        TOOL_SEND,
        TOOL_LINK,
        TOOL_RECIPIENTS,
    ];
    assert!(BAR.iter().all(|tool| !ids.contains(&tool.slash())), "a tool of the kit has the id of one of ours");
    let mut sorted = ids.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), ids.len());
}

#[test]
fn cc_and_bcc_show_when_asked_for_or_when_one_holds_a_recipient() {
    assert!(!shows_more_recipients(false, "", "", "", ""), "a new message shows To only");
    assert!(shows_more_recipients(true, "", "", "", ""), "asked for");
    assert!(shows_more_recipients(false, "ben@example.org", "", "", ""), "a reply to all keeps its Cc");
    assert!(shows_more_recipients(false, "", "ben@example.org", "", ""), "a Bcc is never hidden");
    assert!(shows_more_recipients(false, "", "", "be", ""), "a typed start is not lost");
    assert!(!shows_more_recipients(false, "  ", "", "\t", " "), "blank is nothing");
}

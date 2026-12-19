use super::*;

#[test]
fn the_footer_has_nothing_to_say_while_no_meeting_link_waits() {
    assert_eq!(link_note(0, 0, false), None);
    assert_eq!(link_note(0, 0, true), None, "a failed try with nothing left to send says nothing");
}

#[test]
fn the_footer_names_the_state_of_the_links_that_wait() {
    assert_eq!(link_note(3, 0, false), Some(LinkNote::Waiting(3)));
    assert_eq!(link_note(3, 0, true), Some(LinkNote::Unreached(3)));
    assert_eq!(link_note(3, 2, false), Some(LinkNote::Sending(2)), "a send under way comes first");
    assert_eq!(link_note(3, 2, true), Some(LinkNote::Sending(2)));
}

//! When the pages of a document are laid out: at once where the page layout is on screen, after a rest where the text flows.

use super::{is_due, QUIET_TICKS};

#[test]
fn pages_are_due_at_once_where_they_are_shown_and_after_a_rest_where_the_text_flows() {
    assert!(!is_due(false, false, 99), "pages that are current are never due");
    assert!(!is_due(true, false, 0));
    assert!(!is_due(false, true, 0), "typing in the flow does not lay the pages out");
    assert!(!is_due(false, true, QUIET_TICKS - 1));
    assert!(is_due(false, true, QUIET_TICKS), "a rest of the text makes them due");
    assert!(is_due(true, true, 0), "the page layout on screen follows the text at once");
}

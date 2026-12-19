//! The frame's footer: it exists only while the app has something to say.

use std::path::PathBuf;

use super::*;
use crate::args::Args;

fn state() -> AppState {
    let _words = crate::l10n::in_english();
    AppState::new(Args::default(), PathBuf::from("data"))
}

#[test]
fn with_no_job_and_no_message_the_footer_is_a_node_with_no_child() {
    let st = state();
    let footer = status_bar(&RefAny::new(()), &st);
    assert!(footer.children.as_ref().is_empty(), "no bar at the foot of the window");
}

#[test]
fn a_message_makes_the_footer_a_bar() {
    let mut st = state();
    st.message = "Saved".to_string();
    let footer = status_bar(&RefAny::new(()), &st);
    assert!(!footer.children.as_ref().is_empty(), "the bar stands while the app has something to say");
}

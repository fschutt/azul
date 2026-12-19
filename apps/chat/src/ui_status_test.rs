use azul_appkit::args::AppArgs;

use super::*;

/// The footer of a window that starts with `notice`.
fn footer_with(notice: &str) -> Dom {
    let mut app = ChatApp::new(RefAny::new(()), &AppArgs::default());
    app.notice = notice.to_string();
    let facts = Facts::of(&app);
    footer(&app, &RefAny::new(()), &facts)
}

#[test]
fn with_no_notice_no_bar_stands_at_the_foot() {
    assert!(footer_with("").children.as_slice().is_empty(), "an empty node, so the window ends with its pane");
}

#[test]
fn a_notice_is_the_bar_while_it_stands() {
    assert!(!footer_with("The message could not be written").children.as_slice().is_empty());
}

//! When the footer speaks.

use super::*;
use crate::ui::ui_test::sample_app;

/// The footer of a window with the sample book and `notice`.
fn footer_with(notice: &str) -> Dom {
    let mut app = sample_app();
    app.notice = notice.to_string();
    let facts = Facts::of(&app);
    footer(&app, &RefAny::new(0u8), &facts)
}

#[test]
fn with_no_notice_no_bar_stands_at_the_foot_whatever_the_book_holds() {
    assert!(footer_with("").children.as_slice().is_empty(), "an empty node: the sample's count and duplicates are not said here");
}

#[test]
fn a_notice_is_the_bar_while_it_stands() {
    assert!(!footer_with("Exported to exports/Anna.vcf").children.as_slice().is_empty());
}

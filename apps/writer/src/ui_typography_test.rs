//! The typography: its CSS for every option, the options set from their controls within their bounds, and the drawer only while
//! it is open.

use std::path::PathBuf;

use super::*;

#[test]
fn the_default_typography_is_one_column_line_by_line_without_hyphens_or_indent() {
    let css = Typography::default().css();
    assert!(css.contains("line-height: 1.15;") && css.contains("hyphens: manual;") && css.contains("text-wrap: wrap;"), "{css}");
    assert!(!css.contains("column-count") && !css.contains("text-indent") && !css.contains("padding-right"), "{css}");
}

#[test]
fn every_option_is_said_in_the_css_of_the_text() {
    let t = Typography { columns: 2, side_notes: true, whole_paragraph: true, hyphenation: true, first_indent_mm: 5.0, spacing: 3 };
    let css = t.css();
    for part in ["line-height: 2;", "hyphens: auto;", "text-wrap: pretty;", "text-indent: 5.0mm;", "column-count: 2;", "padding-right: 25%;"] {
        assert!(css.contains(part), "{part} in {css}");
    }
}

#[test]
fn a_control_sets_its_option_within_its_bounds() {
    let mut t = Typography::default();
    set(&mut t, Setting::Columns, 2.0);
    assert_eq!(t.columns, 3);
    set(&mut t, Setting::Columns, 9.0);
    assert_eq!(t.columns, 3, "never more than three");
    set(&mut t, Setting::Indent, 99.0);
    assert_eq!(t.first_indent_mm, INDENT_MAX_MM);
    set(&mut t, Setting::Indent, f32::NAN);
    assert_eq!(t.first_indent_mm, 0.0, "a number that is none is no indent");
    set(&mut t, Setting::Spacing, 7.0);
    assert_eq!(t.spacing, LINE_SPACINGS.len() - 1);
    set(&mut t, Setting::Hyphenation, 1.0);
    assert!(t.hyphenation);
}

#[test]
fn the_drawer_is_there_only_while_it_is_open() {
    let _words = crate::l10n::in_english();
    let mut st = AppState::new(RefAny::new(()), PathBuf::from("data"), false);
    let app = RefAny::new(());
    assert!(pane(&st, &app).is_none());
    st.typography_open = true;
    assert!(pane(&st, &app).is_some());
}

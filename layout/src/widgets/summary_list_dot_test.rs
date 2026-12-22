//! A summary list with the unread dot: no glyph column, a small dot in the margin of an unread row, a name and a
//! tooltip that the app gives a row. The glyph column is the default.

use azul_css::props::property::CssPropertyType;

use super::*;
use crate::widgets::themes::{theme_blocks::checks, theme_checks, UiTheme};

const SLOT: &str = "__azul-native-summary-list-dot-slot";
const DOT: &str = "__azul-native-summary-list-unread-dot";
const GLYPH: &str = "__azul-native-summary-list-icon";
const DATE: &str = "__azul-native-summary-list-date";

fn rows() -> SummaryRowVec {
    SummaryRowVec::from_vec(vec![
        SummaryRow::create_group(AzString::from("Last week")),
        SummaryRow::create(11, AzString::from("Alice"), AzString::from("Invoice"))
            .with_icon(AzString::from("mail"))
            .with_date(AzString::from("Sat 6"))
            .with_unread(true),
        SummaryRow::create(12, AzString::from("Bob"), AzString::from("Lunch?"))
            .with_icon(AzString::from("drafts"))
            .with_date(AzString::from("Fri 5")),
    ])
}

fn message_rows(dom: &Dom) -> Vec<&Dom> {
    theme_checks::find_all(dom, ROW_CLASS_NAME)
}

#[test]
fn the_dot_is_off_by_default_and_has_a_setter() {
    assert!(!SummaryList::create(rows()).unread_dot, "every list keeps its glyph column");
    assert!(SummaryList::create(rows()).with_unread_dot(true).unread_dot);
    let mut list = SummaryList::create(rows());
    list.set_unread_dot(true);
    assert!(list.unread_dot);
    list.set_unread_dot(false);
    assert!(!list.unread_dot);
}

#[test]
fn a_row_has_no_name_and_no_tooltip_of_its_own_until_the_app_gives_one() {
    let row = SummaryRow::create(1, AzString::from("Alice"), AzString::from("Invoice"));
    assert!(row.accessible_name.as_str().is_empty() && row.tooltip.as_str().is_empty());
    let row = row
        .with_accessible_name(AzString::from("unread, Alice, Invoice, Saturday 6"))
        .with_tooltip(AzString::from("Saturday, 6 December 2026, 14:03"));
    assert_eq!(row.accessible_name.as_str(), "unread, Alice, Invoice, Saturday 6");
    assert_eq!(row.tooltip.as_str(), "Saturday, 6 December 2026, 14:03");
}

#[test]
fn a_list_without_the_dot_has_the_glyph_column_on_every_row_and_no_dot() {
    for theme in checks::BOTH {
        let dom = SummaryList::create(rows()).with_theme(theme).with_header(false).dom();
        assert_eq!(theme_checks::find_all(&dom, GLYPH).len(), 2, "{}: the two messages", theme.name());
        assert!(theme_checks::find(&dom, SLOT).is_none(), "{}: no slot", theme.name());
        assert!(theme_checks::find(&dom, DOT).is_none(), "{}: no dot", theme.name());
    }
}

/// The icon of a row has its place in a list with the dot, too: behind the sender's name.
#[test]
fn a_list_with_the_dot_shows_the_icon_of_a_row_behind_the_name() {
    let mark = "__azul-native-summary-list-sender-mark";
    for theme in checks::BOTH {
        let list = |rows: Vec<SummaryRow>| {
            SummaryList::create(SummaryRowVec::from_vec(rows)).with_theme(theme).with_header(false).with_unread_dot(true).dom()
        };
        let news = || SummaryRow::create(1, AzString::from("News"), AzString::from("Offers"));
        let dom = list(vec![news().with_icon(AzString::from("check_circle")), news()]);
        let marks = theme_checks::find_all(&dom, mark);
        assert_eq!(marks.len(), 1, "{}: the row with an icon, not the one without", theme.name());
        let sender = theme_checks::find(&dom, "__azul-native-summary-list-sender").expect("the line of the name");
        assert_eq!(sender.children.as_ref().len(), 2, "{}: the name and the mark", theme.name());
        // A list with the glyph column shows it there, and not a second time.
        let dom = SummaryList::create(rows()).with_theme(theme).with_header(false).dom();
        assert!(theme_checks::find(&dom, mark).is_none(), "{}", theme.name());
    }
}

#[test]
fn a_list_with_the_dot_has_a_dot_in_the_unread_row_only_and_no_glyph_column() {
    for theme in checks::BOTH {
        let dom = SummaryList::create(rows()).with_theme(theme).with_header(false).with_unread_dot(true).dom();
        assert!(theme_checks::find(&dom, GLYPH).is_none(), "{}: the rows' glyphs are not drawn", theme.name());
        assert_eq!(
            theme_checks::find_all(&dom, SLOT).len(),
            2,
            "{}: every message keeps the slot, so that the text starts in one place",
            theme.name()
        );
        assert_eq!(theme_checks::find_all(&dom, DOT).len(), 1, "{}: one unread row, one dot", theme.name());
        let messages = message_rows(&dom);
        assert_eq!(messages.len(), 2);
        assert!(theme_checks::find(messages[0], DOT).is_some(), "{}: Alice is unread", theme.name());
        assert!(theme_checks::find(messages[1], DOT).is_none(), "{}: Bob is read", theme.name());
        assert!(theme_checks::find(messages[1], SLOT).is_some(), "{}: and has the slot", theme.name());
    }
}

#[test]
fn the_dot_is_painted_in_the_themes_accent_and_round() {
    for theme in checks::BOTH {
        let dom = SummaryList::create(rows()).with_theme(theme).with_header(false).with_unread_dot(true).dom();
        let dot = theme_checks::find(&dom, DOT).expect("a dot");
        let declares = |types: &[CssPropertyType]| {
            dot.root.style.iter_inline_properties().any(|(property, _)| types.contains(&property.get_type()))
        };
        assert!(declares(&[CssPropertyType::BorderTopLeftRadius]), "{}: round corners", theme.name());
        assert!(
            declares(&[CssPropertyType::BackgroundContent, CssPropertyType::BackgroundColor]),
            "{}: a fill",
            theme.name()
        );
    }
}

#[test]
fn a_flagged_row_of_a_list_with_no_mark_wears_the_flag_as_a_glyph() {
    let flagged = SummaryRowVec::from_vec(vec![
        SummaryRow::create(1, AzString::from("Alice"), AzString::from("Invoice")).with_flagged(true),
        SummaryRow::create(2, AzString::from("Bob"), AzString::from("Lunch?")),
    ]);
    let dom = SummaryList::create(flagged.clone())
        .with_theme(UiTheme::Flora)
        .with_header(false)
        .with_unread_dot(true)
        .with_mark(SummaryListMark::None)
        .dom();
    let messages = message_rows(&dom);
    assert!(theme_checks::find(messages[0], "__azul-native-summary-list-flagged").is_some());
    assert!(theme_checks::find(messages[1], "__azul-native-summary-list-flagged").is_none());
    // A list that has the flag button does not draw it twice, and a list with the glyph column keeps its old look.
    for list in [
        SummaryList::create(flagged.clone()).with_unread_dot(true),
        SummaryList::create(flagged).with_mark(SummaryListMark::None),
    ] {
        let dom = list.with_theme(UiTheme::Flora).with_header(false).dom();
        assert!(theme_checks::find(&dom, "__azul-native-summary-list-flagged").is_none());
    }
}

#[test]
fn the_row_is_named_as_the_app_says_and_by_the_list_when_the_app_says_nothing() {
    let named = SummaryRowVec::from_vec(vec![
        SummaryRow::create(1, AzString::from("Alice"), AzString::from("Invoice"))
            .with_accessible_name(AzString::from("unread, Alice, Invoice, Saturday 6")),
        SummaryRow::create(2, AzString::from("Bob"), AzString::from("Lunch?")),
    ]);
    let dom = SummaryList::create(named).with_theme(UiTheme::Flora).with_header(false).dom();
    let messages = message_rows(&dom);
    let name = |row: &Dom| {
        row.root
            .get_accessibility_info()
            .and_then(|i| i.accessibility_name.as_ref().map(|n| n.as_str().to_string()))
    };
    assert_eq!(name(messages[0]).as_deref(), Some("unread, Alice, Invoice, Saturday 6"));
    assert_eq!(name(messages[1]).as_deref(), Some("Bob: Lunch?"));
}

#[test]
fn a_tooltip_is_on_the_date_of_the_row_that_has_one_and_nowhere_else() {
    let dated = SummaryRowVec::from_vec(vec![
        SummaryRow::create(1, AzString::from("Alice"), AzString::from("Invoice"))
            .with_date(AzString::from("Sat 6"))
            .with_tooltip(AzString::from("Saturday, 6 December 2026, 14:03")),
        SummaryRow::create(2, AzString::from("Bob"), AzString::from("Lunch?")).with_date(AzString::from("Fri 5")),
    ]);
    let dom = SummaryList::create(dated).with_theme(UiTheme::Flora).with_header(false).dom();
    let messages = message_rows(&dom);
    let events = |row: &Dom| -> Vec<EventFilter> {
        let date = theme_checks::find(row, DATE).expect("the date");
        date.root.get_callbacks().as_ref().iter().map(|c| c.event).collect()
    };
    assert_eq!(
        events(messages[0]),
        [
            EventFilter::Hover(HoverEventFilter::MouseEnter),
            EventFilter::Hover(HoverEventFilter::MouseLeave)
        ],
        "the tooltip shows while the pointer rests on the date and goes when it leaves"
    );
    assert!(events(messages[1]).is_empty(), "a row without a tooltip has no hover handlers");
}

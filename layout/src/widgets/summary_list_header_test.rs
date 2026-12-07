//! A summary list without its header: the rows only, for a phone whose search is the command line
//! at its foot. The header (the search row and the sort header) is the default.

use azul_core::dom::NodeType;

use super::*;
use crate::widgets::themes::{theme_blocks::checks, theme_checks, UiTheme};

fn rows() -> SummaryRowVec {
    SummaryRowVec::from_vec(vec![
        SummaryRow::create_group(AzString::from("Today")),
        SummaryRow::create(11, AzString::from("Alice"), AzString::from("Invoice")),
        SummaryRow::create(12, AzString::from("Bob"), AzString::from("Lunch?")),
    ])
}

#[test]
fn the_header_is_on_by_default_and_has_a_setter() {
    let list = SummaryList::create(rows());
    assert!(list.header, "every list keeps its search row and its sort header");
    assert!(!list.with_header(false).header);
    let mut list = SummaryList::create(rows());
    list.set_header(false);
    assert!(!list.header);
    list.set_header(true);
    assert!(list.header);
}

#[test]
fn a_list_with_its_header_has_the_toolbar_the_sort_header_and_the_rows() {
    for theme in checks::BOTH {
        let dom = SummaryList::create(rows()).with_theme(theme).dom();
        let parts = dom.children.as_ref();
        assert_eq!(parts.len(), 3, "{}: toolbar, sort, rows", theme.name());
        assert!(theme_checks::has_class(&parts[0], "__azul-native-summary-list-toolbar"));
        assert!(theme_checks::has_class(&parts[2], "__azul-native-summary-list-rows"));
    }
}

#[test]
fn a_list_without_its_header_is_its_rows_only() {
    for theme in checks::BOTH {
        let dom = SummaryList::create(rows()).with_theme(theme).with_header(false).dom();
        let parts = dom.children.as_ref();
        assert_eq!(parts.len(), 1, "{}: the rows box and nothing over it", theme.name());
        assert!(theme_checks::has_class(&parts[0], "__azul-native-summary-list-rows"));
        assert!(
            theme_checks::find(&dom, "__azul-native-summary-list-toolbar").is_none(),
            "{}: no search row",
            theme.name()
        );
        assert!(
            theme_checks::find(&dom, "__azul-native-summary-list-sort").is_none(),
            "{}: no sort header",
            theme.name()
        );
    }
}

#[test]
fn the_rows_of_a_list_without_its_header_are_all_there() {
    let dom = SummaryList::create(rows()).with_theme(UiTheme::Flat).with_header(false).dom();
    let mut texts = Vec::new();
    collect(&dom, &mut texts);
    for text in ["Today", "Alice", "Invoice", "Bob", "Lunch?"] {
        assert!(texts.iter().any(|t| t == text), "{text} in {texts:?}");
    }
}

fn collect(node: &Dom, out: &mut Vec<String>) {
    if let NodeType::Text(s) = node.root.get_node_type() {
        if !s.as_ref().as_str().is_empty() {
            out.push(s.as_ref().as_str().to_string());
        }
    }
    for child in node.children.as_ref() {
        collect(child, out);
    }
}

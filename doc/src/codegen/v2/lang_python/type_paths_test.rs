//! The table of `Name::` rewrites made once per run (`TypePaths`) gives the text that `replace_type_paths` gives over the same ordered list,
//! for every body the tests build from a small set of pieces, with a name twice in the list and with a list that has a name of another
//! shape.

use super::*;

/// Every text of up to `longest` pieces.
fn texts(pieces: &[&str], longest: usize) -> Vec<String> {
    let mut all = vec![String::new()];
    let mut layer = vec![String::new()];
    for _ in 0..longest {
        let mut next = Vec::new();
        for text in &layer {
            for piece in pieces {
                next.push(format!("{text}{piece}"));
            }
        }
        all.extend(next.iter().cloned());
        layer = next;
    }
    all
}

fn list(entries: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut ordered: Vec<(String, String)> =
        entries.iter().map(|(name, path)| (format!("{name}::"), format!("{path}::"))).collect();
    ordered.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
    ordered
}

#[test]
fn the_table_gives_the_text_of_the_list_walk_for_every_body() {
    let ordered = list(&[
        ("Dom", "azul_core::dom::Dom"),
        ("DomId", "azul_core::dom::DomId"),
        ("DomIdVec", "azul_core::dom::DomIdVec"),
        ("Dom", "azul_core::second::Dom"),
        ("U32Vec", "azul_css::U32Vec"),
    ]);
    let table = TypePaths::from_ordered(ordered.clone());
    assert!(table.by_name.is_some(), "plain names fill the table");
    let pieces = ["Dom", "DomId", "DomIdVec", "U32Vec", "::", ":", "x", "_", "(", " ", "9", "\u{e9}", "{"];
    for body in texts(&pieces, 4) {
        assert_eq!(table.replace(&body), replace_type_paths(&body, &ordered), "{body:?}");
    }
}

#[test]
fn a_name_twice_in_the_list_is_rewritten_with_the_first_path_of_the_list() {
    let ordered = list(&[("Dom", "first::Dom"), ("Dom", "second::Dom")]);
    let table = TypePaths::from_ordered(ordered.clone());
    assert_eq!(table.replace("unsafe { Dom::new() }"), "unsafe { first::Dom::new() }");
    assert_eq!(table.replace("unsafe { Dom::new() }"), replace_type_paths("unsafe { Dom::new() }", &ordered));
}

#[test]
fn only_a_name_that_no_identifier_character_or_colon_precedes_is_rewritten() {
    let table = TypePaths::from_ordered(list(&[("Dom", "azul_core::dom::Dom")]));
    assert_eq!(table.replace("Dom::new()"), "azul_core::dom::Dom::new()");
    assert_eq!(table.replace("x(Dom::new(), Dom::id())"), "x(azul_core::dom::Dom::new(), azul_core::dom::Dom::id())");
    assert_eq!(table.replace("DomId::new()"), "DomId::new()");
    assert_eq!(table.replace("a_Dom::new()"), "a_Dom::new()");
    assert_eq!(table.replace("azul_core::dom::Dom::new()"), "azul_core::dom::Dom::new()");
    assert_eq!(table.replace("Dom { x }"), "Dom { x }");
    assert_eq!(table.replace("na\u{ef}ve Dom::new()"), "na\u{ef}ve azul_core::dom::Dom::new()");
}

#[test]
fn a_list_with_a_name_that_is_not_an_identifier_is_walked_as_a_list() {
    let ordered = list(&[("Dom", "azul_core::dom::Dom"), ("Odd-Name", "x::Odd")]);
    let table = TypePaths::from_ordered(ordered.clone());
    assert!(table.by_name.is_none());
    for body in ["Dom::new() Odd-Name::go()", "x Odd-Name::y", "Dom::a"] {
        assert_eq!(table.replace(body), replace_type_paths(body, &ordered), "{body}");
    }
}

//! The band's editing lines: line 1 says the name of the selection (a defined name, the label of the row of one cell, else the address),
//! and the card lists the references of a formula with their colors, names and values.

use super::*;
use crate::{
    engine::{CellArea, DefinedName, SheetInfo},
    worker::{CellView, Snapshot},
};

fn sheets() -> Vec<SheetInfo> {
    vec![SheetInfo { name: String::from("Budget"), color: None, hidden: false }]
}

fn cell(row: i32, column: i32, shown: &str, kind: ValueKind) -> CellView {
    CellView { row, column, formatted: shown.to_string(), input: shown.to_string(), kind, style: 0 }
}

fn cache() -> ViewCache {
    ViewCache::of(Snapshot {
        cells: vec![
            cell(3, 1, "Rent", ValueKind::Text),
            cell(3, 2, "1,250.00", ValueKind::Number),
            cell(4, 1, "A label that is far too long to be a name", ValueKind::Text),
            cell(4, 2, "412.30", ValueKind::Number),
            cell(5, 2, "99.00", ValueKind::Number),
        ],
        ..Snapshot::default()
    })
}

fn name(name: &str, formula: &str) -> DefinedName {
    DefinedName { name: name.to_string(), scope: None, formula: formula.to_string() }
}

#[test]
fn line_one_says_the_defined_name_of_exactly_the_selection() {
    let names = [name("Rates", "Budget!$B$3:$B$12")];
    let range = CellArea::spanning(0, 3, 2, 12, 2);
    assert_eq!(selection_name(range, &names, &sheets(), None), "Rates");
    let part = CellArea::spanning(0, 3, 2, 5, 2);
    assert_eq!(selection_name(part, &names, &sheets(), None), "B3:B5", "part of a named range is not the named range");
    assert_eq!(defined_name_of(&names, &sheets(), range).map(|n| n.name.as_str()), Some("Rates"));
}

#[test]
fn line_one_says_the_label_of_the_row_of_one_cell_and_the_address_otherwise() {
    let cache = cache();
    let b3 = CellArea::cell(crate::engine::CellAddr::new(0, 3, 2));
    assert_eq!(row_label(&cache, b3).as_deref(), Some("Rent"));
    assert_eq!(selection_name(b3, &[], &sheets(), row_label(&cache, b3)), "Rent");
    let a3 = CellArea::cell(crate::engine::CellAddr::new(0, 3, 1));
    assert_eq!(row_label(&cache, a3), None, "a cell in column A has no label to the left of it");
    assert_eq!(selection_name(a3, &[], &sheets(), row_label(&cache, a3)), "A3");
    let b4 = CellArea::cell(crate::engine::CellAddr::new(0, 4, 2));
    assert_eq!(row_label(&cache, b4), None, "a long text is no name");
    let b5 = CellArea::cell(crate::engine::CellAddr::new(0, 5, 2));
    assert_eq!(row_label(&cache, b5), None, "no text at the left");
    let range = CellArea::spanning(0, 3, 2, 12, 2);
    assert_eq!(row_label(&cache, range), None, "a range has no row");
    assert_eq!(selection_name(range, &[], &sheets(), None), "B3:B12");
}

#[test]
fn a_defined_name_is_found_by_its_words_in_any_case() {
    let names = [name("GrowthRate", "Budget!$C$2")];
    let found = named_target(&names, &sheets(), 0, " growthrate ");
    assert_eq!(found.map(|(sheet, range)| (sheet, range.first.row, range.first.column)), Some((0, 1, 2)));
    assert!(named_target(&names, &sheets(), 0, "Rent").is_none());
    let local = [DefinedName { name: String::from("Mine"), scope: Some(1), formula: String::from("Budget!$A$1") }];
    assert!(named_target(&local, &sheets(), 0, "Mine").is_none(), "a name of another sheet");
}

#[test]
fn the_card_colors_each_reference_once_and_lists_its_name_or_address_and_value() {
    let _words = crate::l10n::in_english();
    let names = [name("Rent", "Budget!$B$3")];
    let card = card_of("=B3*2+B4+B3", 0, &cache(), &names, &sheets()).expect("a formula with references");
    let said: Vec<(String, Option<usize>)> = card.segments.iter().map(|s| (s.text.clone(), s.color)).collect();
    assert_eq!(
        said,
        vec![
            (String::from("="), None),
            (String::from("B3"), Some(0)),
            (String::from("*2+"), None),
            (String::from("B4"), Some(1)),
            (String::from("+"), None),
            (String::from("B3"), Some(0)),
        ],
        "the same reference has the same color"
    );
    assert_eq!(card.lines.len(), 2, "one line per reference, however often it is written");
    assert_eq!((card.lines[0].name.as_str(), card.lines[0].value.as_str(), card.lines[0].color), ("Rent", "1,250.00", 0));
    assert_eq!((card.lines[1].name.as_str(), card.lines[1].value.as_str(), card.lines[1].color), ("B4", "412.30", 1));
    assert_eq!(card.more, 0);
}

#[test]
fn a_range_says_how_many_cells_hold_something_and_a_cell_of_another_sheet_has_no_value() {
    let _words = crate::l10n::in_english();
    let card = card_of("=SUM(B3:B12)+Other!C3", 0, &cache(), &[], &sheets()).expect("references");
    assert_eq!(card.lines[0].name, "B3:B12");
    assert_eq!(card.lines[0].value, "Count: 3");
    assert_eq!((card.lines[1].name.as_str(), card.lines[1].value.as_str()), ("C3", ""));
}

#[test]
fn a_text_with_no_reference_has_no_card_and_the_card_is_held_to_its_lines() {
    assert_eq!(card_of("=1+2", 0, &cache(), &[], &sheets()), None);
    assert_eq!(card_of("B3", 0, &cache(), &[], &sheets()), None);
    let long: String = (1..=12).fold(String::from("="), |text, n| format!("{text}+A{n}"));
    let card = card_of(&long, 0, &cache(), &[], &sheets()).expect("references");
    assert_eq!((card.lines.len(), card.more), (MAX_LINES, 12 - MAX_LINES));
    assert!(card.lines.iter().all(|l| l.color < COLORS.len()));
    assert!(card.segments.iter().filter_map(|s| s.color).all(|c| c < COLORS.len()), "the colors come round");
}

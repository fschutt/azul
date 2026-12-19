//! A grid without headers carries the address of its selection in a small label at the corner of the selection, where the fill handle
//! is. With the headers on, the headers say it and no label is drawn. The label covers no text of the row next to the selection: under a
//! number it moves to the selection's left corner.

use azul_core::dom::{Dom, IdOrClass};

use super::*;
use crate::widgets::themes::UiTheme;

fn range(first: (u32, u32), last: (u32, u32)) -> CellGridRange {
    CellGridRange {
        first: CellGridCellRef { row: first.0, column: first.1 },
        last: CellGridCellRef { row: last.0, column: last.1 },
    }
}

/// Whether a node of the tree carries the class `name`.
fn has_class_anywhere(dom: &Dom, name: &str) -> bool {
    let here = dom.root.get_ids_and_classes().as_ref().iter().any(|c| matches!(c, IdOrClass::Class(c) if c.as_str() == name));
    here || dom.children.as_ref().iter().any(|child| has_class_anywhere(child, name))
}

#[test]
fn a_cell_is_named_by_its_address_and_a_range_by_its_two_corners() {
    assert_eq!(address_text(&range((2, 1), (2, 1))), "B3");
    assert_eq!(address_text(&range((2, 1), (8, 3))), "B3:D9");
    assert_eq!(address_text(&range((0, 0), (0, 0))), "A1");
}

#[test]
fn a_longer_address_gets_a_wider_label() {
    assert!(address_width("B3:D9") > address_width("B3"));
    assert!(address_width("A1") > 0.0);
}

#[test]
fn without_headers_the_selection_carries_its_address_and_with_headers_it_does_not() {
    for (name, theme) in [("flat", UiTheme::Flat), ("flora", UiTheme::Flora)] {
        let bare = CellGrid::create(20, 10).with_theme(theme).with_show_headers(false).dom();
        assert!(has_class_anywhere(&bare, ADDRESS_CLASS_NAME), "{name}: no headers, the label");
        let headed = CellGrid::create(20, 10).with_theme(theme).dom();
        assert!(!has_class_anywhere(&headed, ADDRESS_CLASS_NAME), "{name}: headers on, no label");
    }
}

/// Column A text ("Rent"), columns B and C numbers, rows 1 to 5; the rest empty.
extern "C" fn budget(_: RefAny, cell: CellGridCellRef) -> CellGridCell {
    match (cell.row, cell.column) {
        (0..=4, 0) => CellGridCell::create(AzString::from("Rent"), CellGridCellKind::Text),
        (0..=4, 1..=2) => CellGridCell::create(AzString::from("1,250.00"), CellGridCellKind::Number),
        _ => CellGridCell::empty(),
    }
}

fn side_at(first: (u32, u32), last: (u32, u32), above: bool) -> AddressSide {
    let view = CellGridView::create().with_active(CellGridCellRef { row: first.0, column: first.1 });
    let view = CellGridView { ranges: CellGridRangeVec::from_vec(alloc::vec![range(first, last)]), ..view };
    let grid = CellGrid::create(20, 10)
        .with_viewport(400.0, 200.0)
        .with_show_headers(false)
        .with_data_source(RefAny::new(()), budget as CellGridDataSourceCallbackType)
        .with_view(view);
    address_side(&resolve(grid), above)
}

#[test]
fn under_a_number_the_label_stands_at_the_selections_left_corner() {
    assert_eq!(side_at((1, 1), (1, 1), false), AddressSide::Left, "B2: 1,250.00 under it");
    assert_eq!(side_at((1, 1), (1, 2), false), AddressSide::Left, "B2:C2: numbers under both corners");
}

#[test]
fn under_a_text_or_an_empty_cell_the_label_stands_at_the_right_corner() {
    assert_eq!(side_at((1, 0), (1, 0), false), AddressSide::Right, "A2: Rent under it, at the left");
    assert_eq!(side_at((4, 1), (4, 1), false), AddressSide::Right, "B5: nothing under it");
    assert_eq!(side_at((1, 0), (1, 1), false), AddressSide::Right, "A2:B2: a text under the left corner");
}

#[test]
fn over_the_selection_the_row_above_decides() {
    assert_eq!(side_at((2, 1), (2, 1), true), AddressSide::Left, "B3: a number over it");
    assert_eq!(side_at((0, 1), (0, 1), true), AddressSide::Right, "B1: no row over it");
}

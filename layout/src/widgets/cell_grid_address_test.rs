//! A grid without headers carries the address of its selection in a small label at the corner of the selection, where the fill handle
//! is. With the headers on, the headers say it and no label is drawn.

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

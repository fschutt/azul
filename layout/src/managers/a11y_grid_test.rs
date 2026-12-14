//! What the screen-reader bridge says of a grid that takes several rows: the grid is multiselectable, a selected row says "selected",
//! and a node that is not selected says nothing of it.

use azul_core::dom::FormattingContext;

use super::*;
use crate::solver3::geometry::PackedBoxProps;

fn a_box() -> LayoutNodeHot {
    LayoutNodeHot {
        box_props: PackedBoxProps::default(),
        dom_node_id: Some(NodeId::new(0)),
        used_size: Some(LogicalSize::new(100.0, 50.0)),
        formatting_context: FormattingContext::Block {
            establishes_new_context: false,
        },
        parent: None,
    }
}

/// The node the bridge builds for a DOM node of `role` that carries `states`.
fn built(role: AccessibilityRole, states: Vec<AccessibilityState>) -> Node {
    let info = AccessibilityInfo {
        states: states.into(),
        ..AccessibilityInfo::named(AzString::from_const_str("Orders"), role)
    };
    A11yManager::build_node(
        &NodeData::create_node(NodeType::Div),
        &a_box(),
        None,
        Some(&info),
        1.0,
    )
}

#[test]
fn a_grid_that_takes_several_rows_says_so() {
    let grid = built(AccessibilityRole::Grid, vec![AccessibilityState::Multiselectable]);
    assert_eq!(grid.role(), Role::Grid);
    assert!(grid.is_multiselectable());

    let single = built(AccessibilityRole::Grid, Vec::new());
    assert!(!single.is_multiselectable(), "a grid that does not say so takes one row at most");
}

#[test]
fn a_row_that_can_be_selected_says_whether_it_is() {
    let selected = built(AccessibilityRole::Row, vec![AccessibilityState::Selected]);
    assert_eq!(selected.is_selected(), Some(true));

    let not_selected = built(AccessibilityRole::Row, vec![AccessibilityState::Unselected]);
    assert_eq!(not_selected.is_selected(), Some(false), "heard as \"not selected\"");

    let both = built(AccessibilityRole::Row, vec![AccessibilityState::Unselected, AccessibilityState::Selected]);
    assert_eq!(both.is_selected(), Some(true), "selected wins, whichever comes first");
    let both = built(AccessibilityRole::Row, vec![AccessibilityState::Selected, AccessibilityState::Unselected]);
    assert_eq!(both.is_selected(), Some(true));
}

#[test]
fn a_node_that_cannot_be_selected_says_nothing_of_it() {
    let row = built(AccessibilityRole::Row, Vec::new());
    assert_eq!(row.is_selected(), None);
    let cell = built(AccessibilityRole::GridCell, vec![AccessibilityState::Focusable]);
    assert_eq!(cell.is_selected(), None);
}

#[test]
fn a_box_is_ticked_unticked_or_mixed() {
    let toggled = |state| built(AccessibilityRole::CheckButton, vec![state]).toggled();
    assert_eq!(toggled(AccessibilityState::CheckedTrue), Some(accesskit::Toggled::True));
    assert_eq!(toggled(AccessibilityState::CheckedFalse), Some(accesskit::Toggled::False));
    assert_eq!(
        toggled(AccessibilityState::CheckedMixed),
        Some(accesskit::Toggled::Mixed),
        "the header's box when some rows are ticked: `aria-checked=\"mixed\"`"
    );
    assert_eq!(built(AccessibilityRole::CheckButton, Vec::new()).toggled(), None);
}

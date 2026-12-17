//! The bubble of a marker at a cell's corner: where it is and what a press on it is, its name for a screen reader and the key that
//! opens it, and the fill handle that stands at the same corner when the cell is the active one.

use azul_core::{
    a11y::AccessibilityRole,
    dom::{Dom, NodeId},
    styled_dom::StyledDom,
};

use super::{fixtures::small, *};
use crate::widgets::themes::UiTheme;

fn at(row: u32, column: u32) -> CellGridCellRef {
    CellGridCellRef::create(row, column)
}

fn marked(cell: CellGridCellRef) -> CellGrid {
    small().with_theme(UiTheme::Flat).with_markers(CellGridRangeVec::from_vec(vec![CellGridRange::create(cell)]))
}

fn nodes_with(styled: &StyledDom, class: &str) -> Vec<NodeId> {
    styled
        .node_data
        .as_ref()
        .iter()
        .enumerate()
        .filter(|(_, nd)| nd.get_ids_and_classes().as_ref().iter().any(|c| matches!(c, Class(s) if s.as_str() == class)))
        .map(|(i, _)| NodeId::new(i))
        .collect()
}

#[test]
fn a_marker_is_a_bubble_at_the_bottom_right_corner_of_its_cell_and_a_press_on_it_is_not_a_press_on_the_cell() {
    let marker = CellGridRange::create(at(1, 1));
    let grid = marked(at(1, 1));
    let styled = StyledDom::create_from_dom(grid.clone().dom());
    assert_eq!(nodes_with(&styled, MARKER_CLASS_NAME).len(), 1);
    let without = StyledDom::create_from_dom(small().with_theme(UiTheme::Flat).dom());
    assert!(nodes_with(&without, MARKER_CLASS_NAME).is_empty());
    let mut laid = grid.clone();
    let geo = lay_out(&mut laid);
    let (cx, cy) = marker_centre(&geo, &marker).expect("the cell is in view");
    assert_eq!(marker_at(&grid, &geo, cx, cy), Some(CellGridRange::create(marker.first)));
    assert_eq!(marker_at(&grid, &geo, cx + 30.0, cy), None, "beside the bubble");
    assert_eq!(marker_at(&grid, &geo, cx - 30.0, cy - 10.0), None, "the cell itself is not the bubble");
    let below = CellGridRange::create(at(900, 1));
    let off = small().with_markers(CellGridRangeVec::from_vec(vec![below]));
    let mut laid = off.clone();
    let geo = lay_out(&mut laid);
    assert_eq!(marker_centre(&geo, &below), None, "a cell out of view has no bubble");
}

#[test]
fn the_reach_of_a_bubble_is_at_least_its_own_radius_and_a_finger_wide_on_a_touch_platform() {
    let radius = MARKER_PX as f32 / 2.0;
    assert!(marker_reach_px() > radius, "a little beyond the bubble");
    if crate::widgets::sidebar_layout::TOUCH_PLATFORM {
        assert!(marker_reach_px() * 2.0 >= 44.0, "a finger");
    }
}

#[test]
fn a_bubble_is_a_named_button_for_a_screen_reader_and_not_a_tab_stop_of_its_own() {
    let styled = StyledDom::create_from_dom(marked(at(1, 1)).dom());
    let bubble = nodes_with(&styled, MARKER_CLASS_NAME)[0];
    let data = &styled.node_data.as_ref()[bubble.index()];
    let info = data.get_accessibility_info().expect("an accessible name");
    assert_eq!(info.role, AccessibilityRole::PushButton);
    assert_eq!(info.accessibility_name.as_ref().map(|n| n.as_str()), Some("azul-grid-marker-open"), "a key of the engine's words");
    assert_eq!(info.description.as_ref().map(|d| d.as_str()), Some("B2"), "the cell it hangs on");
    assert_eq!(data.get_tab_index(), Some(azul_core::dom::TabIndex::NoKeyboardFocus), "the grid is the one Tab stop");
}

#[test]
fn the_grid_says_how_to_open_the_bubble_while_the_active_cell_has_one() {
    let description = |dom: &Dom| dom.root.get_accessibility_info().expect("a role").description.as_ref().map(|d| d.as_str().to_string());
    let on_it = marked(at(1, 1)).with_view(CellGridView::create().with_active(at(1, 1))).dom();
    assert_eq!(description(&on_it).as_deref(), Some("azul-grid-marker-hint"));
    let elsewhere = marked(at(1, 1)).with_view(CellGridView::create().with_active(at(3, 0))).dom();
    assert_eq!(description(&elsewhere), None, "another cell is active: no description");
    assert_eq!(description(&small().with_theme(UiTheme::Flat).dom()), None, "a grid without bubbles carries no word about them");
}

#[test]
fn the_marker_of_a_cell_is_found_by_its_cell() {
    let grid = marked(at(1, 1));
    assert_eq!(marker_on(&grid, at(1, 1)), Some(CellGridRange::create(at(1, 1))));
    assert_eq!(marker_on(&grid, at(1, 2)), None);
}

#[test]
fn the_fill_handle_of_the_active_cell_stands_over_its_bubble_and_a_press_there_is_the_handles() {
    let grid = marked(at(1, 1)).with_view(CellGridView::create().with_active(at(1, 1)));
    let mut laid = grid.clone();
    let geo = lay_out(&mut laid);
    let (bx, by) = marker_centre(&geo, &CellGridRange::create(at(1, 1))).expect("in view");
    let handle = fill_handle_at(&grid, &geo).expect("a handle on the active cell");
    assert_eq!(handle, (bx, by), "the same corner");
    assert_eq!(hit_test(&geo, Some(handle), bx, by), Hit::FillHandle, "the press there goes to the handle first");
    // drawn after the bubble, so the handle is the one in sight
    let styled = StyledDom::create_from_dom(grid.dom());
    let bubble = nodes_with(&styled, MARKER_CLASS_NAME)[0];
    let fill = nodes_with(&styled, FILL_HANDLE_CLASS_NAME)[0];
    assert!(fill.index() > bubble.index(), "the handle after the bubble");
    // a cell that is not the active one keeps its bubble to itself
    let other = marked(at(2, 2)).with_view(CellGridView::create().with_active(at(1, 1)));
    let mut laid = other.clone();
    let geo = lay_out(&mut laid);
    let (bx, by) = marker_centre(&geo, &CellGridRange::create(at(2, 2))).expect("in view");
    assert_ne!(hit_test(&geo, fill_handle_at(&other, &geo), bx, by), Hit::FillHandle);
}

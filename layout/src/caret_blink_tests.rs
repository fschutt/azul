//! The caret blink is a patch of the display list, not a rebuild of it.
//!
//! The blink flipped the caret's alpha by regenerating the whole window's display
//! list every ~530 ms (`regenerate_display_list_for_dom`: every item of the DOM, a
//! fresh `Arc`) for a frame that changes one rect: a focused text field in an
//! idle window kept the editor rebuilding a 38 000-item list twice a second. The
//! caret items of a list are recorded when it is built
//! (`DisplayList::carets`), and the blink shows or hides them in place
//! (`LayoutWindow::apply_caret_visibility_in_place`).

use std::sync::Arc;

use azul_core::{
    dom::{Dom, DomId, DomNodeId, NodeId},
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::{NodeHierarchyItemId, StyledDom},
};
use rust_fontconfig::FcFontCache;

use crate::{
    callbacks::ExternalSystemCallbacks, solver3::display_list::DisplayListItem,
    window::LayoutWindow, window_state::FullWindowState,
};

/// `body(0) > p(1) > ["Name: "(2), span[contenteditable](3) > "Ada"(4)]`
const SPAN: usize = 3;

fn dnid(n: usize) -> DomNodeId {
    DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(n))),
    }
}

/// A window whose span is focused and holds the caret.
fn window_with_a_caret() -> LayoutWindow {
    let mut span = Dom::create_span()
        .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("Ada"));
    span.set_contenteditable(true);
    let page = Dom::create_body().with_child(
        Dom::create_p()
            .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("Name: "))
            .with_child(span),
    );
    window_editing(page, SPAN)
}

/// A window with a field a person types in: `body(0) > div[contenteditable](1) > "Ada"(2)`.
fn window_with_a_field() -> LayoutWindow {
    let mut field = Dom::create_div()
        .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("Ada"));
    field.set_contenteditable(true);
    window_editing(Dom::create_body().with_child(field), 1)
}

/// A window that shows `dom`, with the caret in its node `edited`.
fn window_editing(mut dom: Dom, edited: usize) -> LayoutWindow {
    let (css, _) = azul_css::parser2::new_from_str(
        "* { margin: 0; padding: 0; } body { font-size: 14px; width: 400px; }",
    );
    let styled = StyledDom::create(&mut dom, css);
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(400.0, 300.0);
    lw.current_window_state = ws.clone();
    lw.layout_and_generate_display_list(
        styled,
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .unwrap();
    let _ = lw.handle_focus_change_for_cursor_blink(Some(dnid(edited)), &ws);
    lw.focus_manager.set_focused_node(Some(dnid(edited)));
    assert!(lw.finalize_pending_focus_changes(), "premise: an editing session opened");
    lw.regenerate_display_list_for_dom(DomId::ROOT_ID);
    lw
}

fn caret_alpha(lw: &LayoutWindow) -> Option<u8> {
    lw.get_layout_result(&DomId::ROOT_ID)?
        .display_list
        .items
        .iter()
        .rev()
        .find_map(|item| match item {
            DisplayListItem::CursorRect { color, .. } => Some(color.a),
            _ => None,
        })
}

#[test]
fn the_list_records_its_caret() {
    let lw = window_with_a_caret();
    let dl = &lw.get_layout_result(&DomId::ROOT_ID).unwrap().display_list;
    assert_eq!(dl.carets.len(), 1, "one caret, recorded when the list was built");
    let (index, shown) = dl.carets[0];
    assert!(matches!(dl.items[index], DisplayListItem::CursorRect { .. }));
    assert!(shown.a > 0, "the colour it has while it shows");
}

#[test]
fn the_blink_shows_and_hides_the_caret_with_no_display_list_rebuild() {
    let mut lw = window_with_a_caret();
    assert!(caret_alpha(&lw).is_some_and(|a| a > 0), "premise: the caret shows");
    lw.frame_report.reset_counters();
    let before = Arc::clone(&lw.get_layout_result(&DomId::ROOT_ID).unwrap().display_list);

    // The off phase: what `ToggleCursorVisibility` does to the blink state, and
    // the one call it makes after.
    lw.text_edit_manager.blink.set_visibility(false);
    assert_eq!(
        lw.apply_caret_visibility_in_place(DomId::ROOT_ID),
        Some(true),
        "the list is patched"
    );
    assert_eq!(caret_alpha(&lw), Some(0), "the caret is hidden");
    assert_eq!(lw.frame_report.dl_rebuilds, 0, "and nothing was rebuilt");
    let patched = Arc::clone(&lw.get_layout_result(&DomId::ROOT_ID).unwrap().display_list);
    assert!(
        !Arc::ptr_eq(&before, &patched),
        "a patched list is a new one: the renderer is owed it"
    );
    assert_eq!(
        patched.items.len(),
        before.items.len(),
        "the item count is the same in both phases: the damage diff is a caret-sized rect"
    );

    // The on phase.
    lw.text_edit_manager.blink.set_visibility(true);
    assert_eq!(lw.apply_caret_visibility_in_place(DomId::ROOT_ID), Some(true));
    assert!(caret_alpha(&lw).is_some_and(|a| a > 0), "the caret shows again");
    assert_eq!(lw.frame_report.dl_rebuilds, 0);

    // The phase it already shows: nothing to patch, nothing new.
    let same = Arc::clone(&lw.get_layout_result(&DomId::ROOT_ID).unwrap().display_list);
    assert_eq!(lw.apply_caret_visibility_in_place(DomId::ROOT_ID), Some(false));
    assert!(Arc::ptr_eq(
        &same,
        &lw.get_layout_result(&DomId::ROOT_ID).unwrap().display_list
    ));
}

/// A list that has no caret it knows of cannot be patched: the caller rebuilds.
#[test]
fn a_list_without_a_recorded_caret_is_left_to_a_rebuild() {
    let mut lw = window_with_a_caret();
    if let Some(r) = lw.layout_results
        .get_mut(&DomId::ROOT_ID) { Arc::make_mut(&mut r.display_list).carets.clear() }
    assert_eq!(lw.apply_caret_visibility_in_place(DomId::ROOT_ID), None);

    // A caret item the table does not know (spliced in from elsewhere): the same.
    let mut lw = window_with_a_caret();
    if let Some(r) = lw.layout_results.get_mut(&DomId::ROOT_ID) {
        let dl = Arc::make_mut(&mut r.display_list);
        let at = dl.items.len();
        dl.insert_item(
            at,
            DisplayListItem::CursorRect {
                bounds: azul_core::geom::LogicalRect::zero().into(),
                color: azul_css::props::basic::ColorU::WHITE,
            },
            None,
        );
    }
    lw.text_edit_manager.blink.set_visibility(false);
    assert_eq!(lw.apply_caret_visibility_in_place(DomId::ROOT_ID), None);
}

/// A rebuild after a patch paints the phase the blink is in, and records the
/// caret again.
#[test]
fn a_list_built_after_the_blink_hid_the_caret_hides_it_too() {
    let mut lw = window_with_a_caret();
    lw.text_edit_manager.blink.set_visibility(false);
    let _ = lw.apply_caret_visibility_in_place(DomId::ROOT_ID);
    lw.regenerate_display_list_for_dom(DomId::ROOT_ID);
    assert_eq!(caret_alpha(&lw), Some(0));
    assert_eq!(lw.get_layout_result(&DomId::ROOT_ID).unwrap().display_list.carets.len(), 1);
}

/// The x of the caret as the window's list paints it.
fn painted_caret_x(lw: &LayoutWindow) -> Option<f32> {
    lw.get_layout_result(&DomId::ROOT_ID)?
        .display_list
        .items
        .iter()
        .rev()
        .find_map(|item| match item {
            DisplayListItem::CursorRect { bounds, .. } => Some(bounds.0.origin.x),
            _ => None,
        })
}

/// Type `text` into a window whose caret glides, and let the frame after it be built.
fn type_with_a_glide(lw: &mut LayoutWindow, text: &str) {
    lw.set_system_animations(true);
    lw.regenerate_display_list_for_dom(DomId::ROOT_ID);
    let _ = lw.record_text_input(text);
    let landed = lw.apply_pending_text_and_reveal();
    assert!(!landed.changeset.dirty_nodes.is_empty(), "premise: the text landed");
    lw.regenerate_display_list_for_dom(DomId::ROOT_ID);
    assert!(lw.text_edit_manager.tween.is_active(), "premise: the caret glides");
}

/// The driver of the glide asks for a caret that SHOWS already: that is a step of the glide, not
/// "nothing to patch". It was answered as nothing, and the caret stood one character behind the
/// typing until something else built the list.
#[test]
fn a_glide_steps_until_the_caret_stands_behind_the_typed_text() {
    azul_core::task::reset_test_clock();
    azul_core::task::freeze_test_clock();
    let mut lw = window_with_a_field();
    let before = painted_caret_x(&lw).expect("a caret");
    type_with_a_glide(&mut lw, "x");
    let target = lw.get_focused_cursor_rect().expect("the caret of the text").origin.x;
    assert!(target > before + 1.0, "premise: the caret of the text moved");

    assert_eq!(lw.apply_caret_visibility_in_place(DomId::ROOT_ID), None);
    for _ in 0..8 {
        let _ = azul_core::task::advance_test_clock_ms(16);
        let _ = lw.refresh_carets();
    }
    let (painted, gliding) = (painted_caret_x(&lw), lw.text_edit_manager.tween.is_active());
    azul_core::task::reset_test_clock();

    assert!(!gliding, "the glide ends, and with it its timer");
    assert!((painted.expect("a caret") - target).abs() < 0.5, "at {painted:?}, the text has it at {target}");
}

/// A list of the middle of a glide is not kept as the list of the DOM: a pass that is served the
/// kept list took the caret's place on the way for its target.
#[test]
fn the_kept_list_has_the_caret_where_the_text_has_it() {
    azul_core::task::reset_test_clock();
    azul_core::task::freeze_test_clock();
    let mut lw = window_with_a_field();
    type_with_a_glide(&mut lw, "x");
    let _ = azul_core::task::advance_test_clock_ms(16);
    let _ = lw.refresh_carets();
    let target = lw.get_focused_cursor_rect().expect("the caret of the text").origin.x;
    let painted = painted_caret_x(&lw).expect("a caret");
    let kept = lw.layout_cache.cached_display_list.as_ref().and_then(|cached| {
        cached.5.items.iter().rev().find_map(|item| match item {
            DisplayListItem::CursorRect { bounds, .. } => Some(bounds.0.origin.x),
            _ => None,
        })
    });
    azul_core::task::reset_test_clock();
    assert!((painted - target).abs() > 0.5, "premise: the caret is on its way");
    let kept = kept.expect("the solver keeps the list of the window's DOM");
    assert!((kept - target).abs() < 0.5, "kept at {kept}, the text has it at {target}");
}

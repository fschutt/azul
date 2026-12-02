//! The accessibility tree holds ONE unit, physical pixels, whatever the density was when a node was built.
//!
//! A window lays out first at the density it was made with (1.0 before the shell knows the real one) and again at the
//! density the system reports (2.625 on a Pixel 8). WP-E1's audit of `AzReader` on the Android emulator found the nodes of
//! the first layout in dp and the nodes built later in px in the one tree (E16): a screen reader's focus rectangles 2.6
//! times too small. A node that is the same node at another density is another node: its bounds are the box times the
//! density, in every pass.
#![cfg(feature = "a11y")]

use azul_core::{
    dom::{AccessibilityInfo, AccessibilityRole, Dom, TabIndex},
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::StyledDom,
};
use azul_css::AzString;
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    managers::a11y::window_bounds_of,
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

/// 2.625 dp per px, a Pixel 8's density (420 dpi, `density / 160`): the engine's dpi is `scale * 96`.
const PIXEL_DPI: u32 = 252;
const PIXEL_SCALE: f64 = 2.625;

/// A layout made at `dpi`, in the order every shell has it: the layout is made with the window state the system reported, and
/// the layout window's own copy of it follows AFTER the layout call returns (`incremental_relayout`, `regenerate_layout`).
/// The tree returned is the one the layout's own accessibility pass published: nothing here asks for a second pass.
fn lay_out_at(lw: &mut LayoutWindow, mut dom: Dom, dpi: u32) -> accesskit::TreeUpdate {
    let styled_dom = StyledDom::create(&mut dom, azul_css::css::Css::empty());
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(400.0, 300.0);
    ws.size.dpi = dpi;
    let mut dbg = Some(Vec::new());
    lw.layout_and_generate_display_list(
        styled_dom,
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut dbg,
    )
    .unwrap();
    lw.current_window_state = ws;
    lw.a11y_manager.full_tree()
}

/// A named button with a fixed box (the toolbar's 48 x 48 dp buttons).
fn button(name: &str, id: &str) -> Dom {
    Dom::create_div()
        .with_id(id.into())
        .with_css("width: 48px; height: 48px;")
        .with_tab_index(TabIndex::Auto)
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::PushButton,
            accessibility_name: Some(AzString::from(name)).into(),
            ..AccessibilityInfo::default()
        })
}

/// The window-space bounds (physical px) of the button named `name`: `[x0, y0, x1, y1]`.
fn bounds_of(update: &accesskit::TreeUpdate, name: &str) -> [f64; 4] {
    let (id, _) = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == accesskit::Role::Button && n.label() == Some(name))
        .unwrap_or_else(|| panic!("the tree has no button named {name:?}"));
    let r = window_bounds_of(update, *id).unwrap_or_else(|| panic!("{name:?} has no bounds"));
    [r.x0, r.y0, r.x1, r.y1]
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.6
}

fn assert_scaled(at_one: [f64; 4], at_scale: [f64; 4], what: &str) {
    for (i, (one, scaled)) in at_one.iter().zip(at_scale).enumerate() {
        assert!(
            close(one * PIXEL_SCALE, scaled),
            "{what}: coordinate {i} is {one} at the density 1.0 and {scaled} at {PIXEL_SCALE}: {at_one:?} -> {at_scale:?}"
        );
    }
}

/// WP-E1's E16: the FIRST layout of a window made with the density the system reported (2.625) was published at the density the
/// layout window's copy of the state still had (1.0, the default: the shell syncs it after the layout returns), so the whole tree
/// was in dp until a second layout repaired it. A static screen has no second layout.
#[test]
fn the_first_layout_is_published_at_the_density_it_was_made_with() {
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    let tree = lay_out_at(&mut lw, Dom::create_body().with_child(button("Menu", "menu")), PIXEL_DPI);
    let menu = bounds_of(&tree, "Menu");
    assert!(
        close(menu[2] - menu[0], 48.0 * PIXEL_SCALE),
        "the 48 dp button of the first layout is {} px wide, not {} (dp): {menu:?}",
        48.0 * PIXEL_SCALE,
        menu[2] - menu[0]
    );
}

#[test]
fn a_node_of_the_first_layout_is_in_physical_pixels_after_the_density_changed() {
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    let first = lay_out_at(&mut lw, Dom::create_body().with_child(button("Menu", "menu")), 96);
    let menu_at_one = bounds_of(&first, "Menu");
    assert!(close(menu_at_one[2] - menu_at_one[0], 48.0), "premise: 48 px wide at the density 1.0: {menu_at_one:?}");

    // the system reports the real density: the same window lays out again, with a node more
    let second = lay_out_at(
        &mut lw,
        Dom::create_body()
            .with_child(button("Menu", "menu"))
            .with_child(button("Add a Book", "add")),
        PIXEL_DPI,
    );
    assert_scaled(menu_at_one, bounds_of(&second, "Menu"), "the node of the first layout");
    let add = bounds_of(&second, "Add a Book");
    assert!(
        close(add[2] - add[0], 48.0 * PIXEL_SCALE),
        "the node built later is 48 dp = {} px wide: {add:?}",
        48.0 * PIXEL_SCALE
    );
}

#[test]
fn the_same_dom_laid_out_again_at_another_density_is_scaled_in_every_node() {
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    let dom = || {
        Dom::create_body()
            .with_child(button("Menu", "menu"))
            .with_child(button("Add a Book", "add"))
    };
    let first = lay_out_at(&mut lw, dom(), 96);
    let menu = bounds_of(&first, "Menu");
    let add = bounds_of(&first, "Add a Book");
    let second = lay_out_at(&mut lw, dom(), PIXEL_DPI);
    assert_scaled(menu, bounds_of(&second, "Menu"), "Menu");
    assert_scaled(add, bounds_of(&second, "Add a Book"), "Add a Book");
    // and back: the density is a property of the pass, not of the node
    let third = lay_out_at(&mut lw, dom(), 96);
    assert_scaled(bounds_of(&third, "Menu"), bounds_of(&second, "Menu"), "Menu, back at 1.0");
}

/// The density changes and NOTHING else does: no layout runs, the shell only reports the real density and asks for the tree
/// again (`update_a11y_tree`). The retained nodes must not keep the bounds of the density they were built at.
#[test]
fn a_density_change_with_no_layout_republishes_every_node_in_the_new_unit() {
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    let first = lay_out_at(&mut lw, Dom::create_body().with_child(button("Menu", "menu")), 96);
    let menu = bounds_of(&first, "Menu");

    lw.current_window_state.size.dpi = PIXEL_DPI;
    lw.update_a11y_tree();
    let second = lw.a11y_manager.full_tree();
    assert_scaled(menu, bounds_of(&second, "Menu"), "the retained node");
}

/// A control smaller than the touch floor is reported at its OWN size. The touch hit-slop of the hit tester (`hit_slop.rs`) grows
/// where a finger listens to 48 dp round a small control and leaves its look alone; the grown box is not in the tree (it would overlap
/// the boxes of the neighbours). A screen reader activates a node by its action (the node is asked to click), not by the point of a
/// touch, so the activation does not need the slop; the focus rectangle it draws is the control's own.
#[test]
fn a_control_smaller_than_the_touch_floor_is_reported_at_its_own_size() {
    let small = |dpi: u32| {
        let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
        let dom = Dom::create_body().with_child(
            Dom::create_div()
                .with_css("width: 28px; height: 28px;")
                .with_tab_index(TabIndex::Auto)
                .with_accessibility_info(AccessibilityInfo {
                    role: AccessibilityRole::PushButton,
                    accessibility_name: Some(AzString::from("Small")).into(),
                    ..AccessibilityInfo::default()
                }),
        );
        bounds_of(&lay_out_at(&mut lw, dom, dpi), "Small")
    };
    let at_one = small(96);
    assert!(close(at_one[2] - at_one[0], 28.0) && close(at_one[3] - at_one[1], 28.0), "28 x 28 dp at the density 1.0: {at_one:?}");
    let at_pixel = small(PIXEL_DPI);
    assert_scaled(at_one, at_pixel, "the 28 dp control");
    assert!(
        close(at_pixel[2] - at_pixel[0], 28.0 * PIXEL_SCALE),
        "28 dp = {} px on a Pixel 8, not the 48 dp = {} px of its hit box: {at_pixel:?}",
        28.0 * PIXEL_SCALE,
        48.0 * PIXEL_SCALE
    );
}

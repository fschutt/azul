//! The initials of an avatar stay inside its circle at every system text size.
//!
//! The circle is a box of a fixed diameter that clips what overflows it, and the initials' font size is the system's text size times the design's:
//! at 2.0 the initials of a medium avatar (16 px in a 40 px circle) were 32 px and cut at the circle's edge (WP-B's pictures of AzContacts' rows).
//! The initials of an avatar are pinned to the size the circle was made for (`INITIALS_TEXT_SCALE_CAP_CSS`); the layout answers it here, in both
//! themes, for each size, at 1.0, 1.3 and 2.0.

use std::sync::Arc;

use azul_core::{
    dom::{DomId, DomNodeId, NodeId},
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::{NodeHierarchyItemId, StyledDom},
};
use azul_css::system::defaults;
use rust_fontconfig::FcFontCache;

use super::*;
use crate::{
    callbacks::ExternalSystemCallbacks, widgets::themes::UiTheme, window::LayoutWindow,
    window_state::FullWindowState,
};

const SCALES: [f32; 3] = [1.0, 1.3, 2.0];
const THEMES: [UiTheme; 2] = [UiTheme::Flat, UiTheme::Flora];

/// The `(circle, initials)` sizes `(width, height)` of an avatar of `size` showing "AB" in a phone's window at the system text size `scale`.
fn boxes(theme: UiTheme, size: AvatarSize, scale: f32) -> ((f32, f32), (f32, f32)) {
    let mut style = defaults::android_material_light();
    style.preferences.set_text_scale(scale);
    let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a layout window");
    lw.set_system_style(Arc::new(style));
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(411.0, 914.0);
    lw.current_window_state = ws.clone();
    let dom = Dom::create_body()
        .with_css("margin: 0; display: flex; flex-direction: column;")
        .with_child(Avatar::create(AzString::from("AB")).with_size(size).with_theme(theme).dom());
    lw.layout_and_generate_display_list(
        StyledDom::create_from_dom(dom),
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("layout");
    let lr = &lw.layout_results[&DomId::ROOT_ID];
    let measure = |class: &str| {
        let node = (0..lr.styled_dom.node_data.as_ref().len())
            .map(NodeId::new)
            .find(|n| {
                lr.styled_dom.node_data.as_container()[*n]
                    .get_ids_and_classes()
                    .iter()
                    .any(|c| matches!(c.as_class(), Some(s) if s == class))
            })
            .unwrap_or_else(|| panic!("a node of class {class}"));
        let rect = lw
            .get_node_layout_rect(DomNodeId {
                dom: DomId::ROOT_ID,
                node: NodeHierarchyItemId::from_crate_internal(Some(node)),
            })
            .expect("the node is laid out");
        (rect.size.width, rect.size.height)
    };
    (measure("__azul-native-avatar"), measure("__azul-native-avatar-initials"))
}

#[test]
fn the_initials_are_inside_their_circle_at_every_text_size_in_every_theme() {
    for theme in THEMES {
        for size in [AvatarSize::Small, AvatarSize::Medium, AvatarSize::Large] {
            for scale in SCALES {
                let ((circle_w, circle_h), (text_w, text_h)) = boxes(theme, size, scale);
                if text_w <= 0.0 {
                    // a machine without a system font lays the initials out as nothing: nothing to hold
                    assert!(
                        std::env::var_os("AZ_REQUIRE_TEST_FONTS").is_none(),
                        "AZ_REQUIRE_TEST_FONTS=1 but the initials made no room: no system font?"
                    );
                    eprintln!("skipped: the initials made no room: no system font on this machine");
                    return;
                }
                let diameter = size.diameter() as f32;
                assert!(
                    (circle_w - diameter).abs() < 0.5 && (circle_h - diameter).abs() < 0.5,
                    "{theme:?} {size:?} at {scale}: the circle is {circle_w} x {circle_h}, made for {diameter}"
                );
                assert!(
                    text_w <= circle_w + 0.5 && text_h <= circle_h + 0.5,
                    "{theme:?} {size:?} at {scale}: the initials are {text_w} x {text_h} in a circle of {circle_w} x {circle_h}"
                );
            }
        }
    }
}

#[test]
fn the_initials_do_not_grow_with_the_system_text_size() {
    for theme in THEMES {
        let (_, (normal, _)) = boxes(theme, AvatarSize::Medium, 1.0);
        let (_, (large, _)) = boxes(theme, AvatarSize::Medium, 2.0);
        if normal <= 0.0 {
            return;
        }
        assert!(
            (large - normal).abs() < 0.5,
            "{theme:?}: the initials are {normal} wide at 1.0 and {large} at 2.0: they are pinned to the circle's size"
        );
    }
}

#[test]
fn an_avatar_with_an_image_carries_no_pin_it_has_no_text() {
    let image = ImageRef::null_image(2, 2, azul_core::resources::RawImageFormat::RGBA8, Vec::new());
    let dom = Avatar::create(AzString::from("AB")).with_image(image).dom();
    assert!(
        dom.root.style.rules.as_ref().iter().all(|r| r
            .declarations
            .as_ref()
            .iter()
            .all(|d| !matches!(d, azul_css::css::CssDeclaration::CustomProperty(_)))),
        "an image avatar has no initials to pin"
    );
}

#[test]
fn an_avatar_with_initials_pins_them() {
    let dom = Avatar::create(AzString::from("AB")).dom();
    assert!(
        dom.root.style.rules.as_ref().iter().any(|r| r
            .declarations
            .as_ref()
            .iter()
            .any(|d| matches!(d, azul_css::css::CssDeclaration::CustomProperty(_)))),
        "the initials' text scale is pinned by a custom property on the circle"
    );
}

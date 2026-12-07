//! The box of a glyph's thumbnail follows the user's text size, as the glyph in it does.
//!
//! A thumbnail was a box of `icon_size` px, and the glyph in it a font size of `icon_size` px that the engine multiplies by the system's text
//! size: at 2.0 the glyph was twice its box and covered the label under it (AzDrive's sizes picture, E85). The box of a glyph is
//! `icon_size` times the text size now (the box takes the glyph's font size and is as many em of it), a picture keeps its px box, and the badge
//! keeps to the box's corner at every size. The layout answers it here, in both themes, at 1.0, 1.3, 2.0 and 3.0.

use std::sync::Arc;

use azul_core::{
    dom::{DomId, DomNodeId, NodeId},
    geom::LogicalSize,
    resources::{RawImageFormat, RendererResources},
    styled_dom::{NodeHierarchyItemId, StyledDom},
};
use azul_css::system::defaults;
use rust_fontconfig::FcFontCache;

use super::*;
use crate::{
    callbacks::ExternalSystemCallbacks, solver3::getters::get_element_font_size, widgets::themes::UiTheme,
    window::LayoutWindow, window_state::FullWindowState,
};

const SCALES: [f32; 4] = [1.0, 1.3, 2.0, 3.0];
const THEMES: [UiTheme; 2] = [UiTheme::Flat, UiTheme::Flora];
/// The size of the icons the grid is built with, px.
const ICON: f32 = 48.0;

/// Item 0 shows a glyph, item 1 a picture, item 2 a glyph with a badge.
extern "C" fn items(_data: RefAny, index: usize) -> IconGridItem {
    let item = IconGridItem::create(AzString::from(format!("Item {index}")), AzString::from("image"));
    match index {
        1 => item.with_image(ImageRef::null_image(2, 2, RawImageFormat::RGBA8, Vec::new())),
        2 => item.with_badge(AzString::from("cloud_done")),
        _ => item,
    }
}

/// What the layout of a thumbnail answers: its box, the font size of what is in it, and where the badge (if there is one) ends.
struct Thumb {
    width: f32,
    height: f32,
    inner_font: f32,
    right: f32,
    badge_right: Option<f32>,
}

/// The three thumbnails of the grid in a window at the system text size `scale`.
fn thumbs(theme: UiTheme, scale: f32) -> Vec<Thumb> {
    let mut style = defaults::android_material_light();
    style.preferences.set_text_scale(scale);
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    lw.set_system_style(Arc::new(style));
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(900.0, 700.0);
    lw.current_window_state = ws.clone();
    // cells wide and high enough for the glyph at the largest text size: the box, not the cell, is what is asked
    let grid = IconGrid::create(3, 880.0, 680.0)
        .with_cell_size(280.0, 320.0, ICON)
        .with_data_source(RefAny::new(()), items as IconGridDataSourceCallbackType)
        .with_theme(theme);
    let dom = Dom::create_body().with_css("margin: 0;").with_child(grid.dom());
    lw.layout_and_generate_display_list(
        StyledDom::create_from_dom(dom),
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("layout");
    let styled = &lw.layout_results[&DomId::ROOT_ID].styled_dom;
    let rect_of = |node: NodeId| {
        lw.get_node_layout_rect(DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(node)),
        })
        .expect("the node is laid out")
    };
    let with_class = |class: &str| -> Vec<NodeId> {
        (0..styled.node_data.as_ref().len())
            .map(NodeId::new)
            .filter(|n| {
                styled.node_data.as_container()[*n]
                    .get_ids_and_classes()
                    .iter()
                    .any(|c| matches!(c.as_class(), Some(s) if s == class))
            })
            .collect()
    };
    let badges = with_class(BADGE_CLASS);
    assert_eq!(badges.len(), 1, "the one badge");
    with_class(THUMB_CLASS)
        .into_iter()
        .enumerate()
        .map(|(index, thumb)| {
            let rect = rect_of(thumb);
            let inner = styled.node_hierarchy.as_container()[thumb].first_child_id(thumb).expect("a glyph or a picture in the thumbnail");
            let badge_right = (index == 2).then(|| {
                let badge = rect_of(badges[0]);
                badge.origin.x + badge.size.width
            });
            Thumb {
                width: rect.size.width,
                height: rect.size.height,
                inner_font: get_element_font_size(styled, inner, &styled.get_styled_node_state(&inner)),
                right: rect.origin.x + rect.size.width,
                badge_right,
            }
        })
        .collect()
}

#[test]
fn the_box_of_a_glyph_is_as_big_as_the_glyph_at_every_text_size_in_every_theme() {
    for theme in THEMES {
        for scale in SCALES {
            let thumbs = thumbs(theme, scale);
            assert_eq!(thumbs.len(), 3, "three thumbnails");
            for index in [0, 2] {
                let thumb = &thumbs[index];
                let expected = ICON * scale;
                assert!(
                    (thumb.width - expected).abs() < 0.5 && (thumb.height - expected).abs() < 0.5,
                    "{theme:?} at {scale}: the glyph's box of item {index} is {} x {}, {ICON} px times the text size is {expected}",
                    thumb.width,
                    thumb.height
                );
                assert!(
                    (thumb.inner_font - thumb.width).abs() < 0.5,
                    "{theme:?} at {scale}: the glyph of item {index} is {} px in a box of {}",
                    thumb.inner_font,
                    thumb.width
                );
            }
        }
    }
}

#[test]
fn the_box_of_a_picture_stays_the_size_it_was_given_at_every_text_size() {
    for theme in THEMES {
        for scale in SCALES {
            let thumb = &thumbs(theme, scale)[1];
            assert!(
                (thumb.width - ICON).abs() < 0.5 && (thumb.height - ICON).abs() < 0.5,
                "{theme:?} at {scale}: the picture's box is {} x {}, not {ICON} px",
                thumb.width,
                thumb.height
            );
        }
    }
}

#[test]
fn the_badge_keeps_to_the_corner_of_the_box_at_every_text_size() {
    for theme in THEMES {
        for scale in SCALES {
            let thumb = &thumbs(theme, scale)[2];
            let badge_right = thumb.badge_right.expect("the badge of item 2");
            assert!(
                (badge_right - thumb.right).abs() < 0.5,
                "{theme:?} at {scale}: the badge ends at {badge_right}, its box at {}",
                thumb.right
            );
        }
    }
}

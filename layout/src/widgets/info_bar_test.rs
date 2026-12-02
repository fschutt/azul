//! The action of an info bar is inside the bar at every system text size.
//!
//! WP-B's pictures of AzTasks' reminder banner at the system text size 2.0 in a 411 dp window show the action ('Show') past the bar's right edge,
//! with the text above it wrapped. The parts of the strip wrap now: where the glyph, the text and the action do not fit in a row, the action goes
//! under the text. The layout answers it here, in both themes, with a short and a long text, at 1.0, 1.3 and 2.0.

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
const WINDOW_WIDTH: f32 = 411.0;

/// The `(left, right)` edges of the bar and of its action when the bar says `text` with an action 'Show' in a window of the phone's width at the
/// system text size `scale`.
fn edges(theme: UiTheme, text: &str, scale: f32) -> ((f32, f32), (f32, f32)) {
    let mut style = defaults::android_material_light();
    style.preferences.set_text_scale(scale);
    let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a layout window");
    lw.set_system_style(Arc::new(style));
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(WINDOW_WIDTH, 914.0);
    lw.current_window_state = ws.clone();
    let dom = Dom::create_body()
        .with_css("margin: 0; display: flex; flex-direction: column;")
        .with_child(
            InfoBar::create(AzString::from(text))
                .with_icon(AzString::from("info"))
                .with_action(AzString::from("Show"))
                .with_theme(theme)
                .dom(),
        );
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
        (rect.origin.x, rect.origin.x + rect.size.width)
    };
    (measure("__azul-native-info-bar"), measure("__azul-native-info-bar-action"))
}

#[test]
fn the_action_is_inside_the_bar_at_every_text_size_in_every_theme() {
    let long = "Reminder: Call the dentist. Reminder: Call the dentist about the appointment next week";
    for theme in THEMES {
        for text in ["Call the dentist", long] {
            for scale in SCALES {
                let ((bar_left, bar_right), (action_left, action_right)) = edges(theme, text, scale);
                assert!(
                    bar_right <= WINDOW_WIDTH + 0.5,
                    "{theme:?} {scale}: the bar ends at {bar_right}, past the window of {WINDOW_WIDTH}"
                );
                assert!(
                    action_left >= bar_left - 0.5 && action_right <= bar_right + 0.5,
                    "{theme:?} {scale}, \"{text}\": the action spans {action_left}..{action_right} and the bar {bar_left}..{bar_right}"
                );
            }
        }
    }
}

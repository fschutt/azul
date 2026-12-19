#![cfg(feature = "text_layout")]
//! A stepper in a block parent: the line that leaves one step's circle and the line that enters the next
//! step's circle are one line, with no gap at the edge of the cells between them, in every look.

use azul_core::{
    app_theme::ThemeScope,
    dom::{Dom, DomId, DomNodeId, NodeId},
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::NodeHierarchyItemId,
    window::{DarkLightMode, OptionDarkLightMode},
};
use azul_css::AzString;
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    widgets::stepper::Stepper,
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

const STAGE: f32 = 480.0;
const MARGIN: f32 = 8.0;

/// `(x, y, width, height)` of every node that carries `class`, in document order.
fn rects_of(lw: &LayoutWindow, class: &str) -> Vec<(f32, f32, f32, f32)> {
    let result = lw.get_layout_result(&DomId::ROOT_ID).expect("laid out");
    let nodes = result.styled_dom.node_data.as_container();
    (0..nodes.internal.len())
        .filter(|i| nodes.internal[*i].has_class(class))
        .filter_map(|i| {
            let id = DomNodeId {
                dom: DomId::ROOT_ID,
                node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(i))),
            };
            lw.get_node_layout_rect(id)
        })
        .map(|r| (r.origin.x, r.origin.y, r.size.width, r.size.height))
        .collect()
}

fn stand(theme: &str, widget: impl Fn() -> Dom) -> LayoutWindow {
    let widget = {
        let _scope = ThemeScope::enter(AzString::from(theme));
        widget()
    };
    let page = Dom::create_body()
        .with_css(&format!("margin: 0; padding: {MARGIN}px; background: system:window-background;"))
        .with_child(
            Dom::create_div()
                .with_css(&format!("position: relative; width: {STAGE}px;"))
                .with_child(widget),
        );
    let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a layout window");
    lw.app_theme = AzString::from(theme);
    lw.mode = OptionDarkLightMode::Some(DarkLightMode::Light);
    let mut ws = FullWindowState { mode: DarkLightMode::Light, ..FullWindowState::default() };
    ws.size.dimensions = LogicalSize::new(STAGE + 2.0 * MARGIN, 400.0);
    lw.current_window_state = ws.clone();
    let styled = lw.style_user_dom_for(page, &ws);
    lw.layout_and_generate_display_list(
        styled,
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the stage lays out");
    lw
}

fn stepper() -> Dom {
    Stepper::create(
        vec![AzString::from("Cart"), AzString::from("Shipping"), AzString::from("Payment"), AzString::from("Review")].into(),
    )
    .with_current_step(1)
    .dom()
}

#[test]
fn the_connectors_of_two_neighbouring_steps_meet_at_the_edge_of_their_cells() {
    for theme in ["flora", "flat"] {
        let lw = stand(theme, stepper);
        // In document order: the left and the right half-line of step 0, then of step 1, and so on.
        let lines = rects_of(&lw, "__azul-native-stepper-connector");
        let cells = rects_of(&lw, "__azul-native-stepper-step");
        assert_eq!((lines.len(), cells.len()), (8, 4), "{theme}");
        for step in 0..3 {
            let (right, next_left) = (lines[2 * step + 1], lines[2 * step + 2]);
            let end = right.0 + right.2;
            assert!(
                (end - next_left.0).abs() < 0.01,
                "{theme}: the line of step {step} ends at x {end}, the next one starts at x {}",
                next_left.0
            );
            let cell_end = cells[step].0 + cells[step].2;
            assert!((end - cell_end).abs() < 0.01, "{theme}: the line reaches the edge of its cell at x {cell_end}, it ends at {end}");
        }
    }
}

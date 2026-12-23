//! A card fades into its hover look (`.card:hover` declares the animation) and snaps back: the new state's
//! `animation` governs, as in CSS. The last step of the fade writes the colour and the opacity into the card's
//! style row, which is the row of the card at rest. When the pointer went on, to the next card or onto empty
//! ground, the card at rest was painted from that row and stayed lit.

use azul_core::{
    dom::{Dom, DomId, NodeId},
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::{HoverChange, StyledDom},
};
use azul_css::props::basic::color::ColorU;
use azul_layout::{
    callbacks::ExternalSystemCallbacks, solver3::getters, window::LayoutWindow, window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

const CSS: &str = "
    .card { width: 100px; height: 20px; border: 1px solid #cccccc; opacity: 0.5; }
    .card:hover { border-color: #0066ff; opacity: 1; animation: border-top-color 150ms linear, opacity 150ms linear; }
";
const AT_REST: ColorU = ColorU { r: 0xcc, g: 0xcc, b: 0xcc, a: 0xff };
const LIT: ColorU = ColorU { r: 0, g: 0x66, b: 0xff, a: 0xff };

fn window() -> LayoutWindow {
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(400.0, 200.0);
    lw.current_window_state = ws.clone();
    let card = || Dom::create_div().with_class("card".into());
    let mut dom = Dom::create_body().with_children(vec![card(), card()].into());
    lw.layout_and_generate_display_list(
        StyledDom::create(&mut dom, azul_css::parser2::new_from_str(CSS).0),
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("layout");
    lw
}

/// The pointer goes from `left` to `entered`, as the shell applies it.
fn pointer(lw: &mut LayoutWindow, left: Option<NodeId>, entered: Option<NodeId>) {
    let before = lw.node_states(DomId::ROOT_ID, left.into_iter().chain(entered));
    let hover = HoverChange {
        left_nodes: left.into_iter().collect(),
        entered_nodes: entered.into_iter().collect(),
    };
    let styled = &mut lw.layout_results.get_mut(&DomId::ROOT_ID).expect("laid out").styled_dom;
    let restyled = styled.restyle_on_state_change(None, Some(hover), None);
    let _ = lw.seed_state_change_transitions(DomId::ROOT_ID, &before, &restyled.changed_nodes);
}

/// The top border and the opacity the next drawing list gives `card`.
fn look(lw: &LayoutWindow, card: NodeId) -> (ColorU, u32) {
    let styled = &lw.layout_results[&DomId::ROOT_ID].styled_dom;
    let state = styled.styled_nodes.as_container()[card].styled_node_state;
    let top = getters::get_border_info(styled, card, &state).colors.top;
    let top = top.and_then(|c| c.get_property().copied()).expect("a border colour").inner;
    // (A row keeps the opacity in 254 steps.)
    (top, (getters::get_opacity(styled, card, &state) * 10.0).round() as u32)
}

/// The pointer leaves after the fade, and in the middle of it: the new state declares no animation, so the card snaps.
#[test]
fn a_card_is_at_rest_again_when_the_pointer_has_left_it() {
    let (first, second) = (NodeId::new(1), NodeId::new(2));
    for next in [Some(second), None] {
        let mut lw = window();
        assert_eq!(look(&lw, first), (AT_REST, 5), "harness: at rest");
        pointer(&mut lw, None, Some(first));
        assert!(!lw.css_transitions.is_empty(), "harness: the card fades");
        for _ in 0..3 {
            let _ = lw.tick_animations(0.02);
        }
        pointer(&mut lw, Some(first), next);
        let _ = lw.tick_animations(0.02);
        assert_eq!(look(&lw, first), (AT_REST, 5), "in the middle of the fade the pointer went to {next:?}");
        assert!(lw.css_transitions.iter().all(|fade| fade.node != first), "its fade is over");

        let mut lw = window();
        pointer(&mut lw, None, Some(first));
        for _ in 0..12 {
            let _ = lw.tick_animations(0.02);
        }
        assert!(lw.css_transitions.is_empty(), "harness: the fade is over");
        assert_eq!(look(&lw, first), (LIT, 10), "lit under the pointer, after the fade too");

        pointer(&mut lw, Some(first), next);
        assert_eq!(look(&lw, first), (AT_REST, 5), "the pointer went to {next:?}");
    }
}

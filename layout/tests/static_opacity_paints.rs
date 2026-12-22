//! A statically transparent element paints nothing.
//!
//! The Tooltip widget once hid its tip with an inline `opacity: 0`. The tip
//! painted permanently: no `PushOpacity` group was emitted around it, so the
//! display list drew it fully opaque over the layout below it (AzWidgets' "I am
//! a tooltip!" under "Hover me"). Today the tip is not laid out at all.

use azul_core::{
    dom::Dom,
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::StyledDom,
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks, solver3::display_list::DisplayListItem,
    window::LayoutWindow, window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

fn display_list(dom: Dom) -> Vec<DisplayListItem> {
    let styled = StyledDom::create_from_dom(dom);
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(400.0, 300.0);
    lw.current_window_state = ws.clone();
    let rr = RendererResources::default();
    let sc = ExternalSystemCallbacks::rust_internal();
    let mut dbg = Some(Vec::new());
    lw.layout_and_generate_display_list(styled, &ws, &rr, &sc, &mut dbg)
        .unwrap();
    lw.get_layout_result(&azul_core::dom::DomId::ROOT_ID)
        .unwrap()
        .display_list
        .items
        .clone()
}

fn opacities(dom: Dom) -> Vec<f32> {
    display_list(dom)
        .iter()
        .filter_map(|i| match i {
            DisplayListItem::PushOpacity { opacity, .. } => Some(*opacity),
            _ => None,
        })
        .collect()
}

/// Control: an inline `opacity: 0` on a plain div is wrapped in an opacity
/// group of 0.
#[test]
fn an_inline_opacity_zero_div_is_wrapped_in_an_opacity_group() {
    let dom = Dom::create_body().with_child(
        Dom::create_div()
            .with_css("opacity: 0; width: 50px; height: 20px; background-color: red;"),
    );
    let ops = opacities(dom);
    assert!(ops.contains(&0.0), "PushOpacity(0) expected, got {ops:?}");
}

/// The same div, absolutely positioned inside a relative parent (the
/// tooltip's shape).
#[test]
fn an_absolutely_positioned_opacity_zero_div_is_wrapped_in_an_opacity_group() {
    let dom = Dom::create_body().with_child(
        Dom::create_div().with_css("position: relative;").with_child(
            Dom::create_div().with_css(
                "position: absolute; opacity: 0; width: 50px; height: 20px; background-color: \
                 red;",
            ),
        ),
    );
    let ops = opacities(dom);
    assert!(ops.contains(&0.0), "PushOpacity(0) expected, got {ops:?}");
}

/// The widget case: the page draws the button and nothing of its tip, which
/// has a window of its own.
#[test]
fn a_tooltip_tip_is_no_part_of_the_page() {
    let button = || azul_layout::widgets::button::Button::create("Hover me".into()).dom();
    let texts = |dom: Dom| {
        display_list(Dom::create_body().with_child(dom))
            .iter()
            .filter(|i| matches!(i, DisplayListItem::Text { .. }))
            .count()
    };
    let alone = texts(button());
    assert!(alone > 0, "the button has a label");
    let with_tip = azul_layout::widgets::tooltip::Tooltip::new(button(), "I am a tooltip!".into());
    assert_eq!(texts(with_tip.dom()), alone);
}

//! A `VirtualView`'s content is under the cap of the user's text size its host is under (`--azul-text-scale-max`).
//!
//! The chrome that must not grow with the text size - a sidebar, a tab strip - caps it for its subtree, and a view is a virtualized part of
//! its host's document: a cap inherits like the font size does. The content is a `StyledDom` of its own that sees no ancestor of its host, so
//! it multiplied every size it resolves by the window's whole text scale: a host capped at 2 in a window at 3.0 drew its view's 20 px text at
//! 60 px, not 40, and the items the view's callback measures were as tall as the uncapped text. The window now hands the host's cap to the
//! root of the content (`LayoutWindow::carry_text_scale_cap`), the content that is built for the view and the items it measures alike.

use std::sync::{
    atomic::{AtomicU32, Ordering},
    Arc,
};

use azul_core::{
    callbacks::{VirtualViewCallback, VirtualViewCallbackInfo, VirtualViewReturn},
    dom::{Dom, NodeId},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    refany::RefAny,
    resources::RendererResources,
};
use azul_css::system::defaults;
use rust_fontconfig::FcFontCache;

use crate::{
    callbacks::ExternalSystemCallbacks, solver3::getters::get_element_font_size,
    window::LayoutWindow, window_state::FullWindowState,
};

/// What the view's callback builds: a box with `css`; and the height it measures for an item of `5em` of 20 px.
struct Content {
    css: &'static str,
    measured: Arc<AtomicU32>,
}

extern "C" fn content(mut data: RefAny, info: VirtualViewCallbackInfo) -> VirtualViewReturn {
    let (css, measured) = data
        .downcast_ref::<Content>()
        .map(|content| (content.css, Arc::clone(&content.measured)))
        .expect("the view's data");
    let item = info.measure_dom(
        Dom::create_div().with_css("font-size: 20px; height: 5em;"),
        LogicalSize::new(100.0, 1000.0),
    );
    measured.store(item.height.to_bits(), Ordering::SeqCst);
    let window = LogicalRect::new(LogicalPosition::zero(), LogicalSize::new(300.0, 300.0));
    VirtualViewReturn::with_dom(Dom::create_div().with_css(css), window, window)
}

/// A layout window at the system text size `scale` with the box the page fills, and the window state it lays out in.
fn window(scale: f32) -> (LayoutWindow, FullWindowState) {
    let mut style = defaults::android_material_light();
    style.preferences.set_text_scale(scale);
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    lw.set_system_style(Arc::new(style));
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(300.0, 300.0);
    lw.current_window_state = ws.clone();
    (lw, ws)
}

/// The page: a body in the style `body_css`, and the view of `data` filling it.
fn page(body_css: &str, data: &RefAny) -> Dom {
    Dom::create_body().with_css(body_css).with_child(
        Dom::create_virtual_view(data.clone(), VirtualViewCallback::create(content))
            .with_css("position: absolute; left: 0px; top: 0px; width: 300px; height: 300px;"),
    )
}

/// One pass of the window over `dom`, as the shells run it for a DOM their layout callback has just produced.
fn lay_out(lw: &mut LayoutWindow, ws: &FullWindowState, dom: Dom) {
    let styled = lw.style_user_dom(dom);
    lw.layout_new_generation(
        styled,
        ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the page lays out");
}

/// The font size, in px, the root of the content of the page's view resolves.
fn hosted_root_font(lw: &LayoutWindow) -> f32 {
    let (host, view) = *lw
        .virtual_view_manager
        .all_view_keys()
        .first()
        .expect("the page holds a view");
    let child = lw
        .virtual_view_manager
        .get_nested_dom_id(host, view)
        .expect("the view's child DOM");
    let hosted = &lw.layout_results[&child].styled_dom;
    let root = NodeId::new(0);
    get_element_font_size(hosted, root, &hosted.get_styled_node_state(&root))
}

/// The font size, in px, the root of the view's content resolves, and the height its callback measured for the item, in a window at the
/// system text size `scale` whose body has the style `body_css` (the one place a test puts a cap on an ancestor of the host).
fn laid_out(body_css: &str, content_css: &'static str, scale: f32) -> (f32, f32) {
    let (mut lw, ws) = window(scale);
    let measured = Arc::new(AtomicU32::new(0));
    let data = RefAny::new(Content {
        css: content_css,
        measured: Arc::clone(&measured),
    });
    lay_out(&mut lw, &ws, page(body_css, &data));
    (hosted_root_font(&lw), f32::from_bits(measured.load(Ordering::SeqCst)))
}

/// The cap of the host holds the view's text at the size the host's own text has: 20 px at a cap of 2 is 40, not the 60 of the window's 3.0, for
/// the content's root and for the item the callback measures (5 em of that text).
#[test]
fn a_view_in_a_capped_host_is_capped_too() {
    let (font, item) = laid_out("margin: 0px; --azul-text-scale-max: 2;", "font-size: 20px;", 3.0);
    assert_eq!(font, 40.0, "the content's text: 20 px at a cap of 2");
    assert!((item - 200.0).abs() < 0.5, "the measured item: 5 em of 40 px, not of 60 px (300): {item}");
}

/// A host under no cap changes nothing: the view follows the window.
#[test]
fn a_view_in_an_uncapped_host_follows_the_window() {
    let (font, item) = laid_out("margin: 0px;", "font-size: 20px;", 3.0);
    assert_eq!(font, 60.0, "the content's text: 20 px at the window's 3.0");
    assert!((item - 300.0).abs() < 0.5, "the measured item: 5 em of 60 px: {item}");
}

/// What the content declares itself beats what it inherits: a root with a cap of its own keeps it.
#[test]
fn a_view_that_declares_its_own_cap_keeps_it() {
    let (font, _) = laid_out("margin: 0px; --azul-text-scale-max: 2;", "font-size: 20px; --azul-text-scale-max: 1;", 3.0);
    assert_eq!(font, 20.0, "the content's own cap of 1 holds its 20 px");
}

/// A cap that changes above a view the relayout keeps reaches its content: the host node is the same, so the view is not rendered again, and
/// what its root declared when it was built must not outlive the cap it was declared for.
#[test]
fn a_view_the_relayout_keeps_follows_a_change_of_its_hosts_cap() {
    let (mut lw, ws) = window(3.0);
    let data = RefAny::new(Content {
        css: "font-size: 20px;",
        measured: Arc::new(AtomicU32::new(0)),
    });
    lay_out(&mut lw, &ws, page("margin: 0px; --azul-text-scale-max: 2;", &data));
    assert_eq!(hosted_root_font(&lw), 40.0, "harness: 20 px at a cap of 2");
    lay_out(&mut lw, &ws, page("margin: 0px; --azul-text-scale-max: 1.3;", &data));
    let font = hosted_root_font(&lw);
    assert!((font - 26.0).abs() < 0.01, "the cap of the host is 1.3 now: 20 px is 26 px, not {font}");
}

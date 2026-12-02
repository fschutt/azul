//! Regression test verifying that a compositor decoration-mode change rebuilds the window DOM and
//! inserts or removes the CSD titlebar in the same `regenerate_layout` pass.
//!
//! A decoration flip changes only window flags while the app's DOM stays byte-identical, so the
//! pre-cascade DOM fingerprint check must account for decoration changes to avoid missing or
//! duplicating the titlebar. Shared across all backends via `shell2::common::layout::regenerate_layout`.

use std::{cell::RefCell, sync::Arc};

use azul::desktop::shell2::{common::event::PlatformWindow, headless::HeadlessWindow};
use azul_core::{
    callbacks::{LayoutCallback, LayoutCallbackInfo},
    dom::{Dom, DomId},
    icon::{IconProviderHandle, SharedIconProvider},
    refany::RefAny,
    resources::AppConfig,
    window::WindowDecorations,
};
use azul_layout::window_state::WindowCreateOptions;
use rust_fontconfig::FcFontCache;

/// The class the CSD titlebar's root carries
/// (`azul_layout::widgets::titlebar::Titlebar::dom_with_buttons`).
const CSD_TITLEBAR_CLASS: &str = "csd-titlebar";

struct AppState;

/// Layout callback returning an identical DOM across passes to exercise the pre-cascade skip check.
extern "C" fn constant_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    Dom::create_div().with_child(Dom::create_div())
}

fn make_window(decorations: WindowDecorations) -> HeadlessWindow {
    let fc_cache = Arc::new(FcFontCache::default());
    let app_data = Arc::new(RefCell::new(RefAny::new(AppState)));
    let icon_provider = SharedIconProvider::from_handle(IconProviderHandle::default());

    let mut options = WindowCreateOptions::default();
    options.window_state.size.dimensions = azul_core::geom::LogicalSize {
        width: 800.0,
        height: 600.0,
    };
    options.window_state.flags.decorations = decorations;
    options.window_state.flags.has_decorations = true;
    let cb: extern "C" fn(RefAny, LayoutCallbackInfo) -> Dom = constant_layout;
    options.window_state.layout_callback = LayoutCallback::create(cb);

    HeadlessWindow::new(
        options,
        app_data,
        azul::desktop::shell2::common::event::SharedUndoManager::new(),
        AppConfig::default(),
        icon_provider,
        fc_cache,
        None,
    )
    .expect("HeadlessWindow construction must succeed")
}

/// Node count + "is there a titlebar in it" for the window's root DOM.
fn root_dom_shape(window: &HeadlessWindow) -> (usize, bool) {
    let layout_window = window
        .common
        .layout_window
        .as_ref()
        .expect("the window has a LayoutWindow after regenerate_layout");
    let styled_dom = &layout_window
        .layout_results
        .get(&DomId::ROOT_ID)
        .expect("the root DOM was laid out")
        .styled_dom;
    let nodes = styled_dom.node_data.as_ref();
    let has_titlebar = nodes.iter().any(|nd| nd.has_class(CSD_TITLEBAR_CLASS));
    (nodes.len(), has_titlebar)
}

#[test]
fn a_refused_server_side_decoration_grows_the_titlebar_in_the_same_pass() {
    // Initially server-decorated, so the DOM contains no CSD titlebar.
    let mut window = make_window(WindowDecorations::Normal);
    window.regenerate_layout().expect("initial regenerate_layout");

    let (nodes_before, titlebar_before) = root_dom_shape(&window);
    assert!(
        !titlebar_before,
        "a server-decorated window must not carry a CSD titlebar"
    );

    // Compositor switches to client-side decorations while `constant_layout` returns the same DOM;
    // only the window flags changed.
    window.simulate_decoration_change(WindowDecorations::None, true);
    window
        .regenerate_layout()
        .expect("post-decoration-change regenerate_layout");

    let (nodes_after, titlebar_after) = root_dom_shape(&window);
    assert!(
        titlebar_after,
        "the decoration flip alone must rebuild the DOM with the CSD titlebar in it — a window \
         whose compositor refuses server-side decorations is otherwise a bare, uncloseable \
         rectangle until some unrelated rebuild happens to reshape the tree"
    );
    assert!(
        nodes_after > nodes_before,
        "the injected titlebar adds nodes ({nodes_before} -> {nodes_after})"
    );
}

#[test]
fn dropping_the_decoration_flip_drops_the_titlebar_again() {
    // The mirror image: a CSD window handed real server-side decorations must
    // lose its software titlebar, or it draws a second, fake one under the
    // compositor's.
    let mut window = make_window(WindowDecorations::None);
    window.regenerate_layout().expect("initial regenerate_layout");

    let (_, titlebar_before) = root_dom_shape(&window);
    assert!(
        titlebar_before,
        "frameless + has_decorations is the full-CSD case: the titlebar is ours to draw"
    );

    window.simulate_decoration_change(WindowDecorations::Normal, true);
    window
        .regenerate_layout()
        .expect("post-decoration-change regenerate_layout");

    let (_, titlebar_after) = root_dom_shape(&window);
    assert!(
        !titlebar_after,
        "the compositor draws the frame now — ours must go, in this pass"
    );
}

#[test]
fn an_unchanged_decoration_mode_still_takes_the_skip() {
    // Unchanged DOM and unchanged decoration flags must still hit the `LayoutUnchanged` fast path.
    use azul::desktop::shell2::common::layout::LayoutRegenerateResult;

    let mut window = make_window(WindowDecorations::Normal);
    // Warm up the way `leak_regression.rs` does, so the caches the skip needs
    // (fingerprints, the retained StyledDom) are populated and the measured
    // pass is a genuine steady-state one.
    for _ in 0..3 {
        window.regenerate_layout().expect("warmup regenerate_layout");
    }

    let result = window
        .regenerate_layout_inner()
        .expect("steady-state regenerate_layout");
    assert_eq!(
        result,
        LayoutRegenerateResult::LayoutUnchanged,
        "an identical DOM under unchanged decoration flags must still skip the rebuild"
    );
}

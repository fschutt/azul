//! Regression test verifying that a mounted DOM produces a non-uniform framebuffer on the headless CPU path.
//!
//! Guards the compositor-independent present pipeline (`cpu_backend.render_frame` ->
//! `cpu_backend.last_frame`) against silent blank-frame regressions (e.g., dropped redraw requests,
//! stale regeneration flags, or ignored `Update::RefreshDom`), though it does not cover GPU or
//! native window-system presentation.

use std::{cell::RefCell, sync::Arc};

use azul::desktop::shell2::{common::PlatformWindow, headless::HeadlessWindow};
use azul_core::{
    callbacks::{LayoutCallback, LayoutCallbackInfo},
    dom::{Dom, NodeData},
    icon::{IconProviderHandle, SharedIconProvider},
    refany::RefAny,
    resources::AppConfig,
};
use azul_layout::window_state::WindowCreateOptions;
use rust_fontconfig::FcFontCache;

/// A body with one opaque child, so a correct render cannot produce a uniformly
/// blank framebuffer.
extern "C" fn layout_solid_block(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let mut block = NodeData::create_div();
    block.set_style(azul_css::css::Css::from_string(
        "* { width: 80px; height: 40px; background: #ff0000; }".into(),
    ));
    Dom::create_body().with_child(Dom::create_from_data(block))
}

fn make_window(cb: extern "C" fn(RefAny, LayoutCallbackInfo) -> Dom) -> HeadlessWindow {
    let mut options = WindowCreateOptions::default();
    options.window_state.layout_callback = LayoutCallback {
        cb,
        ctx: azul_core::refany::OptionRefAny::None,
    };
    HeadlessWindow::new(
        options,
        Arc::new(RefCell::new(RefAny::new(()))),
        azul::desktop::shell2::common::event::SharedUndoManager::new(),
        AppConfig::default(),
        SharedIconProvider::from_handle(IconProviderHandle::default()),
        Arc::new(FcFontCache::default()),
        None,
    )
    .expect("HeadlessWindow construction must succeed")
}

/// A DOM with visible content must produce a framebuffer.
#[test]
fn a_mounted_dom_reaches_the_framebuffer() {
    let mut window = make_window(layout_solid_block);
    window
        .regenerate_layout()
        .expect("regenerate_layout must succeed");

    assert!(
        window.cpu_backend.last_frame.is_some(),
        "no frame was produced at all — regenerate_layout completed but nothing reached \
         cpu_backend.last_frame, so there is no present path to speak of",
    );
}

/// Verifies that the rendered framebuffer is not uniformly one color (separating actual DOM
/// rendering from a cleared buffer).
#[test]
fn the_framebuffer_is_not_uniformly_blank() {
    let mut window = make_window(layout_solid_block);
    window
        .regenerate_layout()
        .expect("regenerate_layout must succeed");

    let frame = window
        .cpu_backend
        .last_frame
        .as_ref()
        .expect("no frame produced — see a_mounted_dom_reaches_the_framebuffer");

    let data = frame.data();
    assert!(
        !data.is_empty(),
        "the framebuffer has zero bytes, so the window rendered at a degenerate size",
    );

    // Compare whole RGBA pixels rather than raw bytes so a solid color is recognized uniformly.
    let first = data.chunks_exact(4).next().unwrap_or(&[0, 0, 0, 0]);
    let varied = data.chunks_exact(4).any(|px| px != first);

    assert!(
        varied,
        "every pixel is identical ({first:?}) — the DOM declared an 80x40 opaque block and none \
         of it reached the framebuffer. This is the blank-window class: the frame exists, the \
         content does not.",
    );
}

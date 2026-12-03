//! A rebuild of an UNCHANGED page costs little (the test counts what it does): the reconciliation's
//! restyle diff compared every one of the ~200 CSS property types of every
//! matched node, old against new, through the full cascade lookup - for a
//! PDF page of a few thousand words that was the bulk of every rebuild
//! (AzPdf, AzMaps' label tiles: "performance is horrible").

use azul_core::{
    dom::{Dom, DomId},
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::StyledDom,
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks, window::LayoutWindow, window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

/// A page of `lines` x `words` absolutely placed words, as AzPdf builds one.
fn page(lines: usize, words: usize) -> StyledDom {
    let mut page = Dom::create_div().with_css("position: relative; width: 800px; height: 1100px;");
    for l in 0..lines {
        for w in 0..words {
            page = page.with_child(
                Dom::create_span_with_text(format!("word{l}x{w}").as_str()).with_css(&format!(
                    "position: absolute; left: {}px; top: {}px; font-size: 11px;",
                    w * 60,
                    l * 14
                )),
            );
        }
    }
    StyledDom::create_from_dom(Dom::create_body().with_css("margin: 0;").with_child(page))
}

/// The work of a rebuild is counted, not timed (timings are the machine's): an unchanged page matches every
/// node of the old tree with its counterpart, mounts none, unmounts none and restyles none, however many
/// rebuilds follow.
#[test]
fn a_rebuild_of_an_unchanged_page_matches_every_node_and_restyles_none() {
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(900.0, 1200.0);
    lw.current_window_state = ws.clone();
    lw.layout_and_generate_display_list(
        page(60, 12),
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the page lays out");
    for round in 0..3 {
        let mut next = page(60, 12);
        let pending =
            lw.begin_reconciliation(DomId::ROOT_ID, &mut next, azul_core::task::Instant::now());
        assert!(
            pending.node_moves.len() >= 60 * 12,
            "round {round}: only {} nodes of the unchanged page found their counterpart",
            pending.node_moves.len()
        );
        assert!(
            pending.mounted.is_empty() && pending.unmounted.is_empty(),
            "round {round}: an unchanged page mounted {} nodes and unmounted {}",
            pending.mounted.len(),
            pending.unmounted.len()
        );
        assert!(
            pending.restyled.is_empty(),
            "round {round}: an unchanged page restyled {} nodes",
            pending.restyled.len()
        );
        lw.layout_new_generation(
            next,
            &ws,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut None,
        )
        .expect("the next page lays out");
        lw.finish_reconciliation(DomId::ROOT_ID, &pending);
    }
}

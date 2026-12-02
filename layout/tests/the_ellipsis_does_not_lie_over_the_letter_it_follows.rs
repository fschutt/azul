//! The ellipsis of `text-overflow: ellipsis` follows the letters that stay; it does not lie over one of them.
//!
//! The cut was made at the end of the last kept letter's ADVANCE, and what it hides is what starts at or past
//! that edge. The line puts the next letter at that advance plus the kerning of the pair plus the
//! letter-spacing. A pair kerned (or a text spaced) closer put the next letter left of the edge: it was not
//! hidden, and the ellipsis was painted over it. AzShow's phone header, a bold title in a box too narrow for
//! it, read "Handed over by the sy" with the first two dots of the ellipsis drawn over the y.
//!
//! Every box width in the sweep puts the cut at another letter of the title, so the sweep meets whatever pairs
//! the face kerns. A negative `letter-spacing` makes every pair a close one, whatever the face.
//!
//! The check: the letters that stay end (where the layout puts the letter after them) at or before the
//! ellipsis. The painted glyphs of the same title in a box wide enough for all of it give those places.
//!
//! Not compiled by the author (house rule).

use azul_core::{
    dom::{Dom, DomId},
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::StyledDom,
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    solver3::display_list::DisplayListItem,
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

const TITLE: &str = "Handed over by the system";
/// A box wider than the title in every variant: nothing is cut in it.
const WIDE: f32 = 700.0;
const LINE: &str = "white-space: nowrap; overflow: hidden;";
/// The box widths of the sweep: the cut falls at another letter of the title in each.
const WIDTHS: [f32; 19] = [
    60.0, 70.0, 80.0, 90.0, 100.0, 110.0, 120.0, 130.0, 140.0, 150.0, 160.0, 170.0, 180.0, 190.0,
    200.0, 210.0, 220.0, 230.0, 240.0,
];

/// One painted glyph: its glyph id and where its pen starts (x, baseline y).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Painted {
    id: u32,
    x: f32,
    y: f32,
}

/// The glyphs painted for the title in a `<p>` `width` wide with `css`, in list order.
fn painted(width: f32, css: &str) -> Vec<Painted> {
    let dom = Dom::create_body().with_css("margin: 0px;").with_child(
        Dom::create_p()
            .with_css(&format!("margin: 0px; width: {width}px; {css}"))
            .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(TITLE)),
    );
    let styled = StyledDom::create_from_dom(dom);
    let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a layout window");
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(WIDE + 100.0, 200.0);
    lw.current_window_state = ws.clone();
    let mut debug = None;
    lw.layout_and_generate_display_list(
        styled,
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut debug,
    )
    .expect("the page lays out");
    let dl = lw
        .get_layout_result(&DomId::ROOT_ID)
        .expect("the root DOM is laid out")
        .display_list
        .clone();
    dl.items
        .iter()
        .filter_map(|item| match item {
            DisplayListItem::Text { glyphs, .. } => Some(glyphs.iter().map(|g| Painted {
                id: g.index,
                x: g.point.x,
                y: g.point.y,
            })),
            _ => None,
        })
        .flatten()
        .collect()
}

/// For every box width of a sweep that cuts the title: no glyph that stays reaches past where the ellipsis
/// starts. `css` is the title's style (size, weight, spacing).
fn assert_no_letter_lies_under_the_ellipsis(css: &str) {
    let whole = painted(WIDE, &format!("{LINE} {css} text-overflow: clip;"));
    assert!(whole.len() >= TITLE.len() - 3, "the whole title is painted: {whole:?}");
    let mut cut_boxes = 0;
    for width in WIDTHS {
        let ellipsed = painted(width, &format!("{LINE} {css} text-overflow: ellipsis;"));
        // The glyphs painted as in the box that holds all of the title are the ones that stay.
        let kept = whole
            .iter()
            .zip(&ellipsed)
            .take_while(|(w, e)| w.id == e.id && (w.x - e.x).abs() < 0.01 && (w.y - e.y).abs() < 0.01)
            .count();
        if kept == whole.len() {
            continue;
        }
        cut_boxes += 1;
        let ellipsis = &ellipsed[kept..];
        assert!(kept > 0 && !ellipsis.is_empty(), "width {width}: a cut line: {ellipsed:?}");
        let starts = ellipsis[0].x;
        for i in 0..kept {
            // Where the layout puts the glyph after glyph `i` is where glyph `i` ends.
            let ends = whole[i + 1].x;
            assert!(
                ends <= starts + 0.1,
                "width {width} ({css}): glyph {i} {:?} ends at {ends} but the ellipsis starts at {starts}; \
                 the first glyph the cut hides is painted: stays {:?}, ellipsis {ellipsis:?}",
                whole[i],
                &ellipsed[..kept],
            );
        }
        assert!(
            ellipsis.iter().all(|g| (g.y - ellipsed[kept - 1].y).abs() < 0.5),
            "width {width}: the ellipsis stands on the line's baseline: {ellipsis:?}"
        );
    }
    assert!(
        cut_boxes >= 8,
        "the sweep cuts the title in most boxes ({css}): {cut_boxes} of {}",
        WIDTHS.len()
    );
}

#[test]
fn a_bold_title_in_a_narrow_box_keeps_no_letter_under_its_ellipsis() {
    // AzShow's phone header: the face's own kerning, a bold run (synthetic where the face has no bold cut).
    assert_no_letter_lies_under_the_ellipsis("font-family: serif; font-size: 26px; font-weight: 700;");
}

#[test]
fn a_bold_title_spaced_closer_keeps_no_letter_under_its_ellipsis() {
    assert_no_letter_lies_under_the_ellipsis(
        "font-family: serif; font-size: 26px; font-weight: 700; letter-spacing: -1.5px;",
    );
}

#[test]
fn a_regular_title_spaced_closer_keeps_no_letter_under_its_ellipsis() {
    assert_no_letter_lies_under_the_ellipsis("font-size: 14px; letter-spacing: -1px;");
}

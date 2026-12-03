//! Where `text-overflow: ellipsis` and `line-clamp` cut a line of text the layout has kerned or spaced
//! (`ellipsis_cuts`, `line_clamp_cut`): at the pen the layout puts the next item at.
//!
//! The width of a cluster is its advance alone (`ShapedItem::bounds`), but the line moves the pen on by the
//! advance, the kerning of the cluster's glyphs and the letter-spacing (`position_one_line`, the measure
//! `get_item_measure_with_spacing`). A cut made at the end of the advance stood right of the next item
//! wherever a pair was kerned (or the text spaced) closer: the next item, the first one the cut hides, began
//! left of the edge, was not hidden, and was painted under the ellipsis (AzShow's phone header, a bold title:
//! "Handed over by the sy" with the first two dots of the ellipsis over the y).
//!
//! The lines here are made of clusters with zero font metrics, so every glyph of a line stands on its `y`
//! and every number is exact. What the real pipeline paints for a real face is
//! `layout/tests/the_ellipsis_does_not_lie_over_the_letter_it_follows.rs`.

use super::*;
use crate::text3::{
    cache::{
        BidiDirection, BidiLevel, ClusterFlags, GlyphKind, GraphemeClusterId, LayoutFontMetrics,
        Point, ShapedCluster, ShapedGlyph, Spacing, StyleProperties,
    },
    script::Script,
};

/// The width of the ellipsis every test cuts for.
const ELLIPSIS: f32 = 12.0;
/// The end edge of the box every test cuts at.
const END: f32 = 50.0;
/// The baseline of the line: its items' `y` (zero font metrics put the baseline on it).
const BASELINE: f32 = 4.0;

/// One cluster of one glyph: `advance` wide, its glyph kerned by `kerning` (positive = more room to the next
/// one), its text spaced by `spacing` (`letter-spacing`).
fn cluster(advance: f32, kerning: f32, spacing: f32) -> ShapedItem {
    let style = StyleProperties {
        letter_spacing: Spacing::PxF(spacing),
        ..StyleProperties::default()
    };
    ShapedItem::Cluster(ShapedCluster {
        flags: ClusterFlags::classify("a"),
        source_text: Arc::from("a"),
        source_byte_len: 1,
        source_cluster_id: GraphemeClusterId {
            source_run: 0,
            start_byte_in_run: 0,
        },
        source_content_index: azul_core::selection::ContentIndex {
            run_index: 0,
            item_index: 0,
        },
        source_node_id: None,
        glyphs: [ShapedGlyph {
            kind: GlyphKind::Character,
            glyph_id: 1,
            cluster_offset: 0,
            advance,
            kerning,
            offset: Point { x: 0.0, y: 0.0 },
            vertical_advance: 0.0,
            vertical_offset: Point { x: 0.0, y: 0.0 },
            script: Script::Latin,
            font_hash: 0xE111_1105,
            font_metrics: LayoutFontMetrics {
                ascent: 0.0,
                descent: 0.0,
                line_gap: 0.0,
                units_per_em: 0,
                x_height: None,
                cap_height: None,
                browser_ascent_boost: false,
            },
        }]
        .into_iter()
        .collect(),
        advance,
        direction: BidiDirection::Ltr,
        bidi_level: BidiLevel::paragraph(BidiDirection::Ltr),
        style: Arc::new(style),
        marker_position_outside: None,
        is_first_fragment: true,
        is_last_fragment: true,
    })
}

/// A line of `count` clusters, each `advance` wide with `kerning` on its glyph and `spacing` after it, placed
/// as `position_one_line` places them: each starts where the pen stands after the one before.
fn line_of(count: usize, advance: f32, kerning: f32, spacing: f32) -> Vec<PositionedItem> {
    let mut pen = 0.0;
    (0..count)
        .map(|_| {
            let item = PositionedItem {
                item: cluster(advance, kerning, spacing),
                position: Point { x: pen, y: BASELINE },
                line_index: 0,
            };
            pen += advance + kerning + spacing;
            item
        })
        .collect()
}

/// The cut of a line that runs past `END`, checked against where the items stand: the ellipsis starts where
/// the first item it hides starts (`first_hidden`), what stays ends there, and the glyph of the first hidden
/// item is one the cut hides.
fn assert_cut_at_the_next_item(cut: &EllipsisCut, items: &[PositionedItem], first_hidden: usize) {
    let next = items[first_hidden].position.x;
    assert_eq!(
        cut.x, next,
        "the ellipsis starts where the layout puts item {first_hidden}: {cut:?}"
    );
    assert!(
        cut.hides(next, cut.baseline),
        "the first hidden item stands at {next} and is hidden by the cut at {}",
        cut.x
    );
    let last_kept = items[first_hidden - 1].position.x;
    assert!(
        !cut.hides(last_kept, cut.baseline),
        "the last kept item stands at {last_kept} and stays"
    );
}

#[test]
fn a_pair_kerned_closer_puts_the_cut_where_the_next_letter_starts() {
    // Ten letters 10 wide, each pair kerned 2 closer: the line puts them 8 apart (0, 8, 16, ..). What ends
    // by 38 stays: items 0..=3, whose pens end at 8, 16, 24 and 32. Item 4 starts at 32. A cut at the end
    // of item 3's ADVANCE stood at 34, and item 4, at 32, was not hidden.
    let items = line_of(10, 10.0, -2.0, 0.0);
    let cuts = ellipsis_cuts(&items, END, ELLIPSIS);
    assert_eq!(cuts.len(), 1, "{cuts:?}");
    assert_cut_at_the_next_item(&cuts[0], &items, 4);
    assert_eq!(cuts[0].x, 32.0);
    assert_eq!(cuts[0].baseline, BASELINE);
}

#[test]
fn text_spaced_closer_puts_the_cut_where_the_next_letter_starts() {
    // The same line with no kerning and `letter-spacing: -2px`: the line moves the pen by the spacing too.
    let items = line_of(10, 10.0, 0.0, -2.0);
    let cuts = ellipsis_cuts(&items, END, ELLIPSIS);
    assert_eq!(cuts.len(), 1, "{cuts:?}");
    assert_cut_at_the_next_item(&cuts[0], &items, 4);
}

#[test]
fn kerning_and_spacing_add_up_to_the_distance_between_two_letters() {
    // 10 wide, 1 kerned closer, 3 spaced further: 12 between the starts (0, 12, 24, 36, 48, ..). What ends
    // by 38 stays: items 0..=2 (pens end at 12, 24, 36); the ellipsis starts at 36 and ends at 48, inside the
    // box. The trailing spacing of the last kept letter is part of what stays.
    let items = line_of(10, 10.0, -1.0, 3.0);
    let cuts = ellipsis_cuts(&items, END, ELLIPSIS);
    assert_eq!(cuts.len(), 1, "{cuts:?}");
    assert_cut_at_the_next_item(&cuts[0], &items, 3);
    assert!(
        cuts[0].x + ELLIPSIS <= END,
        "the ellipsis ends inside the box: {:?}",
        cuts[0]
    );
}

#[test]
fn a_line_that_only_the_spacing_pushes_past_the_box_is_cut() {
    // Four letters 10 wide, spaced 4 apart: they start at 0, 14, 28 and 42. The advance of the last one ends
    // at 52, inside a box 54 wide, but the pen the layout moved by the spacing ends at 56: the line runs
    // past the box, and the cut by the advances alone saw a line that fits.
    let items = line_of(4, 10.0, 0.0, 4.0);
    let cuts = ellipsis_cuts(&items, 54.0, ELLIPSIS);
    assert_eq!(cuts.len(), 1, "the line's pen runs past the box: {cuts:?}");
    // What ends by 54 - 12 = 42 stays: items 0..=2 (their pens end at 14, 28 and 42); item 3 starts at 42.
    assert_cut_at_the_next_item(&cuts[0], &items, 3);
}

#[test]
fn a_line_kerned_to_fit_its_box_is_not_cut() {
    // Ten letters 10 wide, each pair 2 closer: they start at 0, 8, .., 72 and the pen ends at 80. The advance
    // of the last one ends at 82, past a box 80 wide, and a cut by the advances alone cut a line that fits.
    let items = line_of(10, 10.0, -2.0, 0.0);
    assert!(
        ellipsis_cuts(&items, 80.0, ELLIPSIS).is_empty(),
        "a line whose pen ends inside the box keeps everything"
    );
}

#[test]
fn a_line_clamped_after_a_kerned_pair_is_cut_where_the_next_letter_starts() {
    let items = line_of(10, 10.0, -2.0, 0.0);
    let cut = line_clamp_cut(&items, END, ELLIPSIS).expect("a line to cut");
    assert_cut_at_the_next_item(&cut, &items, 4);
}

#[test]
fn a_line_of_plain_advances_is_cut_as_before() {
    // No kerning, no spacing: the pen after an item is the end of its advance, and the cut is where it was.
    let items = line_of(10, 10.0, 0.0, 0.0);
    let cuts = ellipsis_cuts(&items, END, ELLIPSIS);
    assert_eq!(cuts.len(), 1, "{cuts:?}");
    assert_cut_at_the_next_item(&cuts[0], &items, 3);
    assert_eq!(cuts[0].x, 30.0, "what ends by 38 stays: three letters");
}

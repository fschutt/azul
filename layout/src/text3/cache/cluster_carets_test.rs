//! A ligature is several letters in one drawn cluster. The carets at it are named so that the text
//! side reads them right, a caret can stand between its letters, and the sparse and the dense layout
//! give the same ones.

use std::sync::Arc;

use azul_core::{
    geom::LogicalPosition,
    selection::{CursorAffinity, GraphemeClusterId, SelectionRange, TextCursor},
};

use super::super::*;
use crate::text3::{
    dense::DenseText,
    edit::cursor_byte_offset_in_run,
    selection::{select_paragraph_at_cursor, select_word_at_cursor},
};

/// `text` as one line, drawn as `clusters`: the text of each and its width, in reading order.
fn line(text: &str, clusters: &[(&str, f32)], direction: BidiDirection) -> UnifiedLayout {
    let source: Arc<str> = Arc::from(text);
    let style = Arc::new(StyleProperties::default());
    let metrics = LayoutFontMetrics {
        ascent: 800.0,
        descent: -200.0,
        line_gap: 0.0,
        units_per_em: 1000,
        x_height: None,
        cap_height: None,
        browser_ascent_boost: false,
    };
    let width: f32 = clusters.iter().map(|(_, advance)| advance).sum();
    let (mut byte, mut pen) = (0_u32, 0.0_f32);
    let mut items = Vec::new();
    for (part, advance) in clusters {
        let x = if direction.is_rtl() { width - pen - advance } else { pen };
        let id = GraphemeClusterId { source_run: 0, start_byte_in_run: byte };
        items.push(PositionedItem {
            item: ShapedItem::Cluster(ShapedCluster {
                source_text: Arc::clone(&source),
                source_byte_len: u16::try_from(part.len()).expect("short"),
                source_cluster_id: id,
                source_content_index: ContentIndex { run_index: 0, item_index: byte },
                source_node_id: None,
                glyphs: smallvec::smallvec![ShapedGlyph {
                    kind: GlyphKind::Character,
                    glyph_id: 42,
                    cluster_offset: 0,
                    advance: *advance,
                    kerning: 0.0,
                    offset: Point { x: 0.0, y: 0.0 },
                    vertical_advance: 0.0,
                    vertical_offset: Point { x: 0.0, y: 0.0 },
                    script: crate::text3::script::Script::Latin,
                    font_hash: 1,
                    font_metrics: metrics,
                }],
                flags: ClusterFlags::classify(part),
                advance: *advance,
                direction,
                bidi_level: BidiLevel::paragraph(direction),
                style: Arc::clone(&style),
                marker_position_outside: None,
                is_first_fragment: true,
                is_last_fragment: true,
            }),
            position: Point { x, y: 0.0 },
            line_index: 0,
        });
        byte += u32::try_from(part.len()).expect("short");
        pen += advance;
    }
    assert_eq!(byte as usize, text.len(), "the clusters are the text");
    if direction.is_rtl() {
        items.reverse();
    }
    UnifiedLayout { items, overflow: OverflowInfo::default() }
}

/// "aff b" with "ff" in one picture, 16 wide.
fn aff_b() -> UnifiedLayout {
    line("aff b", &[("a", 10.0), ("ff", 16.0), (" ", 6.0), ("b", 10.0)], BidiDirection::Ltr)
}

fn caret(byte: u32, affinity: CursorAffinity) -> TextCursor {
    TextCursor {
        cluster_id: GraphemeClusterId { source_run: 0, start_byte_in_run: byte },
        affinity,
    }
}

const LEAD: CursorAffinity = CursorAffinity::Leading;
const TRAIL: CursorAffinity = CursorAffinity::Trailing;

fn x_of(layout: &UnifiedLayout, cursor: &TextCursor) -> f32 {
    layout.get_cursor_rect(cursor).expect("a caret").origin.x
}

/// "off" ended behind its first "f": Ctrl+A and Backspace left the other one.
#[test]
fn the_end_of_a_text_that_ends_in_a_ligature_is_behind_its_last_letter() {
    for (text, clusters) in [
        ("off", &[("o", 10.0), ("ff", 16.0)][..]),
        ("Schiff", &[("S", 9.0), ("c", 9.0), ("h", 9.0), ("iff", 20.0)]),
    ] {
        let layout = line(text, clusters, BidiDirection::Ltr);
        let dense = DenseText::from_unified(&layout);
        let start = layout.get_first_cluster_cursor().expect("a start");
        let ends = [
            layout.end_cursor(),
            dense.last_cluster_cursor(),
            Some(layout.move_cursor_to_line_end(start, &mut None)),
            Some(dense.move_cursor_to_line_end(start)),
            Some(layout.move_cursor_to_next_word(start, &mut None)),
            Some(dense.move_cursor_to_next_word(start)),
            select_word_at_cursor(&start, &layout).map(|r| r.end),
            select_paragraph_at_cursor(&start, &layout).map(|r| r.end),
            layout.hittest_cursor(LogicalPosition::new(500.0, 5.0)),
            dense.hittest_cursor(Point { x: 500.0, y: 5.0 }),
        ];
        for (way, end) in ends.into_iter().enumerate() {
            let end = end.expect("an end");
            assert_eq!(cursor_byte_offset_in_run(text, &end), text.len(), "{text}, way {way}: {end:?}");
        }
    }
}

/// The arrows stop at every letter, each at its share of the picture's width.
#[test]
fn the_arrows_step_through_a_ligature_letter_by_letter() {
    let layout = aff_b();
    let dense = DenseText::from_unified(&layout);
    assert_eq!(layout.grapheme_stops(), dense.grapheme_stops());
    let mut at = layout.get_first_cluster_cursor().expect("a start");
    let mut seen = vec![x_of(&layout, &at)];
    for _ in 0..5 {
        let next = layout.move_cursor_right(at, &mut None);
        assert_eq!(next, dense.move_cursor_right(at));
        assert_eq!(layout.move_cursor_left(next, &mut None), at, "and back");
        assert_eq!(dense.move_cursor_left(next), at, "and back");
        at = next;
        seen.push(x_of(&layout, &at));
    }
    assert_eq!(seen, [0.0, 10.0, 18.0, 26.0, 32.0, 42.0]);
}

/// A caret the text side made at a letter inside of the picture is one the layout knows.
#[test]
fn a_word_step_from_the_middle_of_a_ligature_takes_the_word() {
    let layout = aff_b();
    let dense = DenseText::from_unified(&layout);
    let inside = caret(2, LEAD);
    for (back, forward) in [
        (
            layout.move_cursor_to_prev_word(inside, &mut None),
            layout.move_cursor_to_next_word(inside, &mut None),
        ),
        (dense.move_cursor_to_prev_word(inside), dense.move_cursor_to_next_word(inside)),
    ] {
        assert_eq!((back, forward), (caret(0, LEAD), caret(4, LEAD)));
    }
    let word = select_word_at_cursor(&inside, &layout).expect("a word");
    assert_eq!((word.start, word.end), (caret(0, LEAD), caret(2, TRAIL)));
}

/// A click in the picture lands between the letters nearest to it.
#[test]
fn a_click_on_a_ligature_lands_at_the_nearest_letter() {
    let ltr = aff_b();
    let rtl = line("aff b", &[("a", 10.0), ("ff", 16.0), (" ", 6.0), ("b", 10.0)], BidiDirection::Rtl);
    let dense = [DenseText::from_unified(&ltr), DenseText::from_unified(&rtl)];
    for (x, byte) in [(11.0, 1), (13.9, 1), (14.1, 2), (21.9, 2), (22.1, 3), (25.0, 3)] {
        // The right-to-left line is the mirror image, 42 wide.
        for (layout, dense, x) in [(&ltr, &dense[0], x), (&rtl, &dense[1], 42.0 - x)] {
            let hit = layout.hittest_cursor(LogicalPosition::new(x, 5.0)).expect("a hit");
            assert_eq!(cursor_byte_offset_in_run("aff b", &hit), byte, "at {x}");
            assert_eq!(dense.hittest_cursor(Point { x, y: 5.0 }), Some(hit), "at {x}");
        }
    }
    assert_eq!(x_of(&rtl, &caret(2, LEAD)), 42.0 - 18.0);
}

/// The highlight covers the letters that are selected, not the whole picture.
#[test]
fn a_selection_inside_of_a_ligature_is_painted_over_its_letters() {
    let layout = aff_b();
    let painted = |start, end| {
        layout
            .get_selection_rects(&SelectionRange { start, end })
            .iter()
            .map(|r| (r.origin.x, r.size.width))
            .collect::<Vec<_>>()
    };
    assert_eq!(painted(caret(0, LEAD), caret(2, LEAD)), [(0.0, 18.0)]);
    assert_eq!(painted(caret(2, LEAD), caret(2, TRAIL)), [(18.0, 8.0)]);
    assert_eq!(painted(caret(0, LEAD), caret(2, TRAIL)), [(0.0, 26.0)]);
}

/// `cluster` as one the layout put in itself, `advance` wide: a hyphen at the end of a line, a kashida.
fn made_up(cluster: &ShapedItem, text: &str, advance: f32) -> ShapedItem {
    let mut cluster = cluster.as_cluster().expect("a letter").clone();
    cluster.source_cluster_id = GraphemeClusterId { source_run: u32::MAX, start_byte_in_run: u32::MAX };
    cluster.source_text = Arc::from(text);
    cluster.source_byte_len = u16::try_from(text.len()).expect("short");
    cluster.flags = ClusterFlags::classify(text);
    cluster.advance = advance;
    cluster.glyphs[0].kind = GlyphKind::Hyphen;
    cluster.glyphs[0].advance = advance;
    ShapedItem::Cluster(cluster)
}

const BROKEN: &str = "xx abcdef";

/// [`BROKEN`] on two lines: "xx abc" with a hyphen behind it, from 56 to 60, and "def".
fn broken_word() -> UnifiedLayout {
    let mut layout = line(
        BROKEN,
        &[
            ("x", 10.0),
            ("x", 10.0),
            (" ", 6.0),
            ("a", 10.0),
            ("b", 10.0),
            ("c", 10.0),
            ("d", 10.0),
            ("e", 10.0),
            ("f", 10.0),
        ],
        BidiDirection::Ltr,
    );
    let height = layout.items[0].item.bounds().height;
    assert!(height > 5.0, "premise: a line has a height");
    for item in &mut layout.items[6..] {
        item.line_index = 1;
        item.position = Point { x: item.position.x - 56.0, y: height };
    }
    let hyphen = made_up(&layout.items[5].item, "-", 4.0);
    layout
        .items
        .insert(6, PositionedItem { item: hyphen, position: Point { x: 56.0, y: 0.0 }, line_index: 0 });
    layout
}

/// End on a line that breaks inside a word set the caret behind the hyphen drawn there, which is in no
/// text: what was typed next was lost, and so was a click behind such a line.
#[test]
fn no_way_to_a_caret_ends_at_the_hyphen_of_a_broken_line() {
    let layout = broken_word();
    let dense = DenseText::from_unified(&layout);
    let first_line_end = caret(5, TRAIL);
    for from in [caret(0, LEAD), caret(4, LEAD), first_line_end] {
        assert_eq!(layout.move_cursor_to_line_end(from, &mut None), first_line_end, "{from:?}");
        assert_eq!(dense.move_cursor_to_line_end(from), first_line_end, "{from:?}");
    }
    assert_eq!(cursor_byte_offset_in_run(BROKEN, &first_line_end), "xx abc".len());
    for x in [57.0, 59.0, 500.0] {
        assert_eq!(layout.hittest_cursor(LogicalPosition::new(x, 5.0)), Some(first_line_end), "at {x}");
        assert_eq!(dense.hittest_cursor(Point { x, y: 5.0 }), Some(first_line_end), "at {x}");
    }
    let below = caret(8, TRAIL);
    assert_eq!(layout.move_cursor_up(below, &mut Some(59.0), &mut None), first_line_end);
    assert_eq!(dense.move_cursor_up(below, &mut Some(59.0)), first_line_end);
    let stops = layout.grapheme_stops();
    assert_eq!(stops.len(), BROKEN.len());
    assert_eq!(stops, dense.grapheme_stops());
}

/// Ctrl+A on a text with a broken word ended at its hyphen, so nothing was copied or replaced.
#[test]
fn the_end_of_a_text_is_its_last_letter_and_not_a_hyphen_of_the_layout() {
    let layout = broken_word();
    let dense = DenseText::from_unified(&layout);
    let (start, end) = (caret(0, LEAD), caret(8, TRAIL));
    assert_eq!((layout.get_first_cluster_cursor(), layout.end_cursor()), (Some(start), Some(end)));
    assert_eq!((dense.first_cluster_cursor(), dense.last_cluster_cursor()), (Some(start), Some(end)));
    let all = select_paragraph_at_cursor(&caret(4, LEAD), &layout).expect("a paragraph");
    assert_eq!((all.start, all.end), (start, end));
    assert_eq!(layout.get_selection_rects(&all).len(), 2, "both lines are painted");
}

/// The hyphen of a broken line is no punctuation of the text: a step by words went into the middle of
/// the word.
#[test]
fn a_word_step_goes_over_the_hyphen_of_a_broken_line() {
    let layout = broken_word();
    let dense = DenseText::from_unified(&layout);
    let (word, end) = (caret(3, LEAD), caret(8, TRAIL));
    assert_eq!(layout.move_cursor_to_next_word(word, &mut None), end);
    assert_eq!(dense.move_cursor_to_next_word(word), end);
    assert_eq!(layout.move_cursor_to_prev_word(end, &mut None), word);
    assert_eq!(dense.move_cursor_to_prev_word(end), word);
}

/// What the layout puts between two letters to stretch their word is selected with them.
#[test]
fn a_selection_has_no_gap_where_the_layout_stretched_a_word() {
    let mut layout = line("ab", &[("a", 10.0), ("b", 10.0)], BidiDirection::Ltr);
    layout.items[1].position.x = 16.0;
    let stretch = made_up(&layout.items[0].item, "\u{640}", 6.0);
    layout
        .items
        .insert(1, PositionedItem { item: stretch, position: Point { x: 10.0, y: 0.0 }, line_index: 0 });
    let painted: Vec<(f32, f32)> = layout
        .get_selection_rects(&SelectionRange { start: caret(0, LEAD), end: caret(1, TRAIL) })
        .iter()
        .map(|r| (r.origin.x, r.size.width))
        .collect();
    assert_eq!(painted, [(0.0, 26.0)]);
}

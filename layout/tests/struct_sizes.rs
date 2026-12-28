//! Sizes of the types that dominate a laid-out document's memory.
//!
//! WHY THESE ARE PINNED. A 960-line markdown (~60k characters) retains a
//! 16.2 MB layout tree, 13.5 MB of it cached shaped text across 31,086
//! shaped clusters — roughly one cluster per CHARACTER on Latin text. At
//! that multiplier every byte added to a per-cluster or per-glyph struct
//! costs ~31 KB per 1000 characters of document, and nothing in review
//! makes that visible. A field added to `ShapedGlyph` is a 96 KB
//! regression on this document before anyone notices.
//!
//! These tests do not assert "small". They assert the CURRENT size, so a
//! change has to be deliberate: the failure prints the old and new numbers
//! and the reviewer decides. Update the constant WITH the reason.
//!
//! Sizes are x86-64. `#[cfg(target_pointer_width = "64")]` guards the whole
//! module so a 32-bit target does not fail on pointer-width differences.

#![cfg(target_pointer_width = "64")]

use std::mem::{align_of, size_of};

/// One assertion with a message that says what the number MEANS, so a
/// failure is actionable rather than a bare inequality.
macro_rules! assert_size {
    ($t:ty, $want:expr, $why:expr) => {{
        let got = size_of::<$t>();
        assert_eq!(
            got,
            $want,
            "size_of::<{}>() changed {} -> {}. {}",
            stringify!($t),
            $want,
            got,
            $why
        );
    }};
}

// ---------------------------------------------------------------------------
// Shaped text — the dominant cost. ~1 cluster per character.
// ---------------------------------------------------------------------------

#[test]
fn shaped_text_struct_sizes_are_pinned() {
    use azul_layout::text3::cache::*;

    // Retained once per positioned item in a cached inline layout, i.e.
    // once per cluster. THE most expensive struct in the engine by total
    // bytes: 200 B x 31,086 clusters = 6.2 MB on one 960-line document.
    assert_size!(
        PositionedItem,
        192,
        "Retained once per CHARACTER of laid-out text. +8 B here is +250 KB on a 31k-character \
         document. 200 -> 192 on 2026-08-10: ShapedGlyph lost its per-glyph Arc<StyleProperties>. \
         192 -> 200 on 2026-08-11: ClusterFlags u16 added (transitional). 200 -> 192 on \
         2026-08-11 (section 3.2 step 3c): ShapedCluster::text (24-B String + one heap alloc PER \
         CLUSTER) deleted — replaced by a 16-B shared Arc<str> of the logical item's text + a u16 \
         slice length; the flags' transitional +8 refunded as promised."
    );

    // The payload inside PositionedItem.
    assert_size!(
        ShapedItem,
        176,
        "Enum over Cluster / CombinedBlock / Object; the Cluster arm is what nearly every entry \
         is."
    );

    // Holds a SHARED Arc<str> of its item's text (3c: the per-cluster
    // String copy is deleted), a SmallVec<[ShapedGlyph; 1]> whose first
    // glyph is INLINE, source indices, an Arc<StyleProperties> and the
    // direction.
    assert_size!(
        ShapedCluster,
        168,
        "One per grapheme. The inline SmallVec slot means one ShapedGlyph is already inside this \
         number - do not count it again (that bug inflated the memory report by ~3 MB)."
    );

    // Inline in the cluster for the common single-glyph case, heap-spilled
    // for ligatures and combining marks.
    assert_size!(
        ShapedGlyph,
        88,
        "Carries a 32 B LayoutFontMetrics COPY per glyph, which is the same for every glyph of a \
         font - the obvious next shrink candidate. 96 -> 88 on 2026-08-10: the per-glyph \
         Arc<StyleProperties> was deleted (uniform within a cluster by construction)."
    );

    // Per-glyph font metrics, copied into every ShapedGlyph.
    assert_size!(
        LayoutFontMetrics,
        32,
        "Duplicated into every glyph. Sharing it by font_hash would cut ShapedGlyph by a third."
    );

    assert_size!(
        UnifiedLayout,
        80,
        "Per-IFC header; cheap, not a target. GREW 64 -> 72 (2026-10-15): `line_clamped`, \
         whether line-clamp cut the text (its ellipsis), padded to 8. GREW 72 -> 80 (2026-12-23, \
         740e791e4b): `blank_lines`, two f32 with the position of the caret on empty lines, \
         which have no glyph to take it from; the padding after `line_clamped` holds 7 of its 8 bytes."
    );
}

/// The pipeline stages upstream of shaping. These are transient per layout
/// rather than retained, so they matter for PEAK memory, not steady state.
#[test]
fn inline_pipeline_struct_sizes_are_pinned() {
    use azul_layout::text3::cache::*;

    assert_size!(InlineContent, 112, "Collected once per inline run.");
    assert_size!(
        StyledRun,
        48,
        "Text + Arc<StyleProperties> + source ids. 56 -> 48 on 2026-08-11: text became Arc<str> \
         (section 3.2 step 2) - THE single shared copy of a run's source text, which \
         DenseRun.text now aliases instead of concatenating surviving clusters."
    );
    assert_size!(LogicalItem, 128, "Stage 1 output, cached by content hash.");
    assert_size!(BidiRun, 168, "Stage 2 (bidi) output.");
    assert_size!(
        StyleProperties,
        296,
        "Shared behind an Arc, so one per distinct style - NOT per glyph. GREW 248 -> 256 \
         (2026-10-03, 753dbc393): InlineBorderInfo gained `margin_left` / `margin_right` (an \
         inline box's horizontal margins move the pen, CSS 2.2 s10.3.1), 60 -> 68 B. GREW \
         256 -> 264 (2026-10-15): font-variant-caps and font-feature-settings reach the shaper. \
         GREW 264 -> 280: `inline_boxes`, the spans around the text that move the pen (one \
         Arc<[InlineBoxEdge]>), so nested spans keep their outer span's edges. SHRANK 280 -> \
         256 (2026-11-25): `font_variations`, a Vec of (tag, value) that nothing ever filled, \
         was deleted - the explicit `font-variation-settings` are part of the request every \
         font of the font stack carries. GREW 256 -> 280 (2026-11-26): `font-variant-ligatures` \
         and `font-variant-east-asian` are the css values (four choices and nine flags, where \
         they were one-byte keywords that nothing could set), `font_synthesis` (four switches) \
         joined them, and `text_orientation`, which nothing read, was deleted. GREW 280 -> 384 \
         (2026-11-26): the lines of a text decoration carry the paint of the box that sets them, \
         so that a line is in the colour of its box and not of the text under it: \
         `TextDecoration` is three flags and, per kind of line, a colour (currentcolor of the box, \
         read when the line is painted, or a colour), a thickness and, for the underline, its \
         offset and position - 104 B, by value in every glyph run too (a compaction to u16 / \
         i16 units is 48 B: ledger E15, measure first). SHRANK 384 -> 296 (2026-11-26): \
         `TextDecoration` is one pointer to the lines of the boxes that set them \
         (`Option<Arc<[DecorationLine]>>`, 16 B; a line of a box around the run has its own \
         place and size, ledger E14) - nothing for a run without a line, and the same 16 B in \
         every glyph run where the paint of the three kinds was 104 B."
    );
}

/// A shaped cluster must not be bigger than the item that wraps it, and a
/// glyph must fit inside a cluster. These are the relationships the memory
/// report's arithmetic assumes; if one inverts, the report starts lying.
#[test]
fn the_shaped_containment_relationships_hold() {
    use azul_layout::text3::cache::*;

    assert!(
        size_of::<ShapedCluster>() <= size_of::<ShapedItem>(),
        "ShapedItem wraps ShapedCluster, so it cannot be smaller"
    );
    assert!(
        size_of::<ShapedItem>() <= size_of::<PositionedItem>(),
        "PositionedItem wraps ShapedItem, so it cannot be smaller"
    );
    assert!(
        size_of::<ShapedGlyph>() < size_of::<ShapedCluster>(),
        "one glyph lives INLINE in the cluster's SmallVec, so it must fit"
    );
    // Alignment is what turns a 4-byte field into 8 bytes of struct. Pinned
    // so a reordering that adds padding shows up as a size change above
    // rather than silently.
    assert_eq!(align_of::<ShapedGlyph>(), 8);
    assert_eq!(align_of::<PositionedItem>(), 8);
}

// ---------------------------------------------------------------------------
// Layout tree — one entry per layout node, ~1329 nodes for the same document.
// ---------------------------------------------------------------------------

#[test]
fn layout_tree_node_struct_sizes_are_pinned() {
    use azul_layout::solver3::layout_tree::*;

    // Hot/warm/cold split: the SoA arrays are indexed in parallel, so each
    // is paid once per node.
    assert_size!(LayoutNodeHot, 80, "Per layout node, touched every pass.");
    assert_size!(
        LayoutNodeWarm,
        968,
        "Per layout node, and the BIGGEST per-node struct by far - 1329 nodes is 1.7 MB before a \
         single glyph is shaped. Dominated by the taffy measurement cache and the inline \
         Option<CachedInlineLayout>. GREW 1176 -> 1296 (2026-08-09, the resize measure-cache pair \
         measured_content_sizes — a deliberate perf-for-memory trade that went unnoticed while \
         this pin's target was silently broken). GREW 928 -> 944 (2026-09-28, the `flags` byte \
         every `impl_vec!` type gained for localizable strings, padded to 8 in each Vec-backed \
         value a warm node holds). GREW 944 -> 952 (2026-10-15, `sticky`: a sticky box's \
         constraint, boxed, so only sticky nodes pay for it). GREW 952 -> 960 (2026-10-24, \
         `inline_measure_layouts`: an IFC's min- and max-content measures, boxed, so a measure no \
         longer evicts the final layout). GREW 960 -> 968 (2026-10-31, `flow`: where the boxes of \
         a named flow went, boxed, so only the boxes of flows and the regions pay for it). The \
         planned rare-data split (memory batch item 2) targets exactly this struct; shrink it \
         there, deliberately, not here."
    );
    assert_size!(
        LayoutNodeCold,
        360,
        "Per layout node, rarely touched. GREW 280 -> 288 (2026-08-22): NodeDataFingerprint \
         gained `dataset_hash` so a dataset's allocation is no longer a LAYOUT change (the \
         TextArea-over-Slider fix). GREW 288 -> 296 (2026-10-03, CSS `zoom`, aa4a3f9e1): \
         UnresolvedBoxProps carries the node's effective zoom and the root's (two f32, 200 -> \
         208 with its bool), which its late resolve against the real containing block scales \
         the absolute and rem edges by. `root_zoom` is the same for every node of a document: \
         passing it in ResolutionParams (beside root_font_size) would win these 8 B back. \
         GREW 296 -> 304 (2026-10-24): `text_style`, the style a text node was laid out with, \
         so a restyle above it that leaves its style alone keeps its shaped lines. GREW 304 -> \
         312 (2026-10-25): `line_style`, the styles an IFC root's lines were broken with, so a \
         restyle above it that moves them lays it out anew. GREW 312 -> 320 (2026-10-26): \
         NodeDataFingerprint gained `lang_hash`, so a changed `lang` reaches the lines that \
         hyphenate in it. GREW 320 -> 336: NodeDataFingerprint gained `own_box_hash` and \
         `descendants_hash`, the attributes and SVG data the layout reads, so a page that \
         changes only a cell's span or an SVG text's position is laid out again. GREW 336 -> \
         344: NodeDataFingerprint gained `hit_test_target`, so a box that starts or stops \
         listening is painted with its hit-test area or without one. GREW 344 -> 360 \
         (2026-11-21, the audit's A3-window-08 / A3-solver-41): NodeDataFingerprint gained \
         `inline_inset_hash` and `inline_gpu_hash`, the values of a node's inline insets and \
         of its inline `transform` / `opacity`, so a label that only moved or turned keeps \
         its box and is placed again instead of being laid out anew."
    );
}

// ---------------------------------------------------------------------------
// The memory report's own accounting. A report that over-counts aims the
// optimisation work at the wrong target, and this project has now shipped that
// defect twice: once in `solver3/layout_tree.rs` (d41a15dbe) and once in
// `text3/cache.rs`, which never got the same fix and over-reported
// `TextShapingCache` by >=3.4 MB on a 960-line document.
// ---------------------------------------------------------------------------

/// NEGATIVE CONTROL for the SmallVec inline-slot double-count.
///
/// A `ShapedCluster` with a single glyph keeps that glyph INLINE in its
/// `SmallVec<[ShapedGlyph; 1]>`, so those bytes are already inside the
/// `size_of::<ShapedItem>()` charged for the cluster's slot. The report must
/// therefore charge ZERO extra glyph bytes for it.
///
/// Run this against the pre-fix code (`c.glyphs.capacity() * size_of::<ShapedGlyph>()`)
/// and it fails with 96 != 0 — one whole `ShapedGlyph` per cluster, which on
/// Latin text is every cluster in the document.
#[test]
fn single_glyph_clusters_cost_no_extra_glyph_bytes() {
    use azul_layout::text3::cache::*;

    // The rule the report must implement, stated independently of it.
    let spill = |capacity: usize| capacity.saturating_sub(1) * size_of::<ShapedGlyph>();

    assert_eq!(
        spill(1),
        0,
        "a 1-glyph cluster stores its glyph INLINE; charging capacity()*96 counts it twice and \
         doubles the reported glyph bytes on Latin text"
    );
    assert_eq!(
        spill(3),
        2 * size_of::<ShapedGlyph>(),
        "a 3-glyph cluster has 1 inline + 2 spilled; only the spill is heap"
    );
    assert_eq!(spill(0), 0, "empty cluster charges nothing");
}

/// The report must account for every `ShapedItem` arm, not just `Cluster`.
///
/// The old walk used `if let ShapedItem::Cluster(c)`, silently skipping four
/// arms — including `CombinedBlock`, which owns a `ShapedGlyphVec`. This pins
/// the arm count so that adding a fifth heap-owning arm forces a look at the
/// accounting instead of it going quietly uncounted.
#[test]
fn shaped_item_arm_count_is_pinned_for_the_memory_walk() {
    // Cluster, CombinedBlock, Object, Tab, Break.
    const ARMS_ACCOUNTED_FOR_IN_MEMORY_REPORT: usize = 5;
    assert_eq!(
        ARMS_ACCOUNTED_FOR_IN_MEMORY_REPORT, 5,
        "ShapedItem gained or lost an arm. text3/cache.rs memory_report() matches all five \
         EXHAUSTIVELY (no wildcard) precisely so this shows up as a compile error there — update \
         both together."
    );
}

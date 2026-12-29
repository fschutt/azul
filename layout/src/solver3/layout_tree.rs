//! Layout tree construction from a styled DOM, including anonymous box generation
use std::{
    cell::Cell,
    collections::BTreeMap,
    hash::{Hash, Hasher},
    sync::Arc,
};

use azul_core::{
    diff::NodeDataFingerprint,
    spaces::{ContentInset, Inclusivity},
};

use crate::{settings::DenseTextMode, text3::cache::UnifiedConstraints};

/// Unique identifier for an Inline Formatting Context (IFC).
///
/// An IFC represents a region where inline content (text, inline-blocks, images)
/// is laid out together. One IFC can contain content from multiple DOM nodes
/// (e.g., `<p>Hello <span>world</span>!</p>` is one IFC with 3 text runs).
///
/// The ID is issued by the layout pass ([`IfcIdSequence`], a slot of
/// `PassMemo`): each pass counts from 0 in its own sequence. This ensures:
/// - IDs are unique within a layout pass
/// - The same logical IFC gets the same ID across frames (for selection stability)
/// - Passes running at the same time (windows, threads, tests) can't collide:
///   they share no counter
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct IfcId(pub u32);

/// The [`IfcId`]s of one layout pass, in the order its inline formatting contexts
/// are collected. A new sequence - a new pass's - starts at 0.
///
/// This was a process-global `AtomicU32` once: two `layout_document` calls
/// running concurrently (the `Sync` layout bound permits this) shared that single
/// counter, so their IFC IDs interleaved and collided. A thread-local counter
/// reset by each pass was the next step, and still shared by every pass that
/// ran on the thread and by whoever forgot to reset it. A pass is
/// single-threaded (`LayoutContext` holds non-`Sync` `RefCell` caches), so a
/// plain cell in the pass's own memo is all the sequence needs.
#[derive(Debug, Default)]
pub struct IfcIdSequence {
    /// The ID the next IFC gets.
    next: Cell<u32>,
}

impl IfcIdSequence {
    /// The next ID of the pass. Wraps instead of overflowing: a pass with 2^32
    /// inline formatting contexts is not a thing, but an overflow panic in the middle
    /// of layout is.
    #[must_use]
    pub fn issue(&self) -> IfcId {
        let id = self.next.get();
        self.next.set(id.wrapping_add(1));
        IfcId(id)
    }
}

/// Tracks a layout node's membership in an Inline Formatting Context.
///
/// Text nodes don't store their own `inline_layout_result` - instead, they
/// participate in their parent's IFC. This struct provides the link from
/// a text node back to its IFC's layout data.
///
/// # Architecture
///
/// ```text
/// DOM:  <p>Hello <span>world</span>!</p>
///
/// Layout Tree:
/// ├── LayoutNode (p) - IFC root
/// │   └── inline_layout_result: Some(UnifiedLayout)
/// │   └── ifc_id: IfcId(5)
/// │
/// ├── LayoutNode (::text "Hello ")
/// │   └── ifc_membership: Some(IfcMembership { ifc_id: 5, run_index: 0 })
/// │
/// ├── LayoutNode (span)
/// │   └── ifc_membership: Some(IfcMembership { ifc_id: 5, run_index: 1 })
/// │   └── LayoutNode (::text "world")
/// │       └── ifc_membership: Some(IfcMembership { ifc_id: 5, run_index: 1 })
/// │
/// └── LayoutNode (::text "!")
///     └── ifc_membership: Some(IfcMembership { ifc_id: 5, run_index: 2 })
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IfcMembership {
    /// The IFC ID this node's content was laid out in.
    pub ifc_id: IfcId,
    /// The index of the IFC root `LayoutNode` in the layout tree.
    /// Used to quickly find the node with `inline_layout_result`.
    pub ifc_root_layout_index: usize,
    /// Which run index within the IFC corresponds to this node's text.
    /// Maps to `ContentIndex::run_index` in the shaped items.
    pub run_index: u32,
}

use azul_core::{
    dom::{FormattingContext, NodeData, NodeId, NodeType},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    styled_dom::StyledDom,
};
use azul_css::{
    corety::LayoutDebugMessage,
    css::CssPropertyValue,
    hash::GetHash,
    props::{
        basic::{
            pixel::DEFAULT_FONT_SIZE, PhysicalSize, PixelValue, PropertyContext, ResolutionContext,
        },
        layout::{
            LayoutDisplay, LayoutFloat, LayoutHeight, LayoutMaxHeight, LayoutMaxWidth,
            LayoutMinHeight, LayoutMinWidth, LayoutOverflow, LayoutPosition, LayoutWidth,
            LayoutWritingMode,
        },
        property::{CssProperty, CssPropertyType},
        style::{StyleTextAlign, StyleWhiteSpace},
    },
};
use taffy::{Cache as TaffyCache, Layout, LayoutInput, LayoutOutput};

#[cfg(feature = "text_layout")]
use crate::text3;
use crate::{
    debug_log,
    font::parsed::ParsedFont,
    font_traits::{FontLoaderTrait, ParsedFontTrait, UnifiedLayout},
    solver3::{
        geometry::{BoxProps, IntrinsicSizes, PositionedRectangle},
        getters::{
            get_css_height, get_css_max_height, get_css_max_width, get_css_min_height,
            get_css_min_width, get_css_width, get_direction_property as get_direction,
            get_display_property, get_float, get_overflow_x, get_overflow_y, get_position,
            get_text_align, get_text_orientation_property as get_text_orientation,
            get_white_space_property, get_writing_mode, MultiValue,
        },
        scrollbar::ScrollbarRequirements,
        LayoutContext, Result,
    },
    text3::cache::AvailableSpace,
};

/// Represents the invalidation state of a layout node.
///
/// The states are ordered by severity, allowing for easy "upgrading" of the dirty state.
/// A node marked for `Layout` does not also need to be marked for `Paint`.
///
/// Because this enum derives `PartialOrd` and `Ord`, you can directly compare variants:
///
/// - `DirtyFlag::Layout > DirtyFlag::Paint` is `true`
/// - `DirtyFlag::Paint >= DirtyFlag::None` is `true`
/// - `DirtyFlag::Paint < DirtyFlag::Layout` is `true`
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum DirtyFlag {
    /// The node's layout is valid and no repaint is needed. This is the "clean" state.
    #[default]
    None,
    /// The node's geometry is valid, but its appearance (e.g., color) has changed.
    /// Requires a display list update only.
    Paint,
    /// The node's geometry (size or position) is invalid.
    /// Requires a full layout pass and a display list update.
    Layout,
}

/// A hash that represents the content and style of a node PLUS all of its descendants.
/// If two `SubtreeHashes` are equal, their entire subtrees are considered identical for layout
/// purposes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct SubtreeHash(pub u64);

/// Cached inline layout result with the constraints used to compute it.
///
/// This structure solves a fundamental architectural problem: inline layouts
/// (text wrapping, inline-block positioning) depend on the available width.
/// Different layout phases may compute the layout with different widths:
///
/// 1. **Min-content measurement**: width = `MinContent` (effectively 0)
/// 2. **Max-content measurement**: width = `MaxContent` (effectively infinite)
/// Cached output of `collect_and_measure_inline_content` (see
/// `LayoutNodeWarm::inline_content_cache`).
///
/// **This memo has a second output that is not in it.** The call it stands for
/// does not only collect: it lays out every atomic inline-level child, and that
/// layout is written to the TREE. So the struct is only reusable while those
/// children are still laid out in the tree being worked on — true for repeat
/// visits within one pass (min-content, max-content, definite), false the first
/// time an IFC root is visited in a rebuilt tree.
///
/// The `subtree_fingerprint` cannot see this; it describes content, not whether
/// anything has been laid out. `layout_ifc` therefore checks the second
/// precondition itself, at the point of use — see
/// `atomic_inline_children_are_laid_out` in `fc.rs`. Reuse without that check
/// leaves the child at 0x0 while the `InlineShape` here still carries its
/// measured size, so text flows around a box that paints and hit-tests as
/// nothing.
#[derive(Debug, Clone)]
pub struct CachedInlineContent {
    /// The collected inline content (text runs, atomics, markers). Shared:
    /// every visit of the IFC that reuses the collection takes it, and a
    /// deep clone per visit (flex probes visit each IFC several times) was
    /// a share of a 300-contact list's layout.
    pub content: Arc<Vec<crate::text3::cache::InlineContent>>,
    /// `ContentIndex` -> child layout-node index, as collection built it.
    pub child_map:
        Arc<std::collections::HashMap<crate::text3::cache::ContentIndex, usize>>,
    /// Validity key: the fingerprints of the IFC root and its descendants,
    /// folded in tree order. Anything that changes text, style or structure
    /// changes a fingerprint, so an equal key means an identical collection.
    pub subtree_fingerprint: u64,
    /// Hash of `content` alone, computed ONCE when the collection is (re)built.
    ///
    /// The per-visit "current content hash" used to re-hash the full inline
    /// content on EVERY `layout_ifc` entry — 2 292 hashes × ~12.7 µs ≈ 29 ms
    /// per resize relayout on big.md, hashing bytes that by definition had not
    /// changed (an equal `subtree_fingerprint` is what admitted the cached
    /// collection in the first place). Visits now fold only the seven
    /// constraint-level container properties on top of this base.
    pub content_hash_base: u64,
    /// What the collection's atomic inlines (`InlineShape`s) were measured
    /// against: the IFC root's content box and its width type
    /// (`fc::atomic_inline_containing_block`). `None` when it holds none.
    ///
    /// The subtree fingerprint does not see it: a viewport resize keeps the
    /// tree, and with it a `width: 25%` image's measurement from the old
    /// width. A collection with atomics is reused only against the same box.
    pub atomics_measured_against:
        Option<(LogicalSize, AvailableSpace)>,
}

/// 3. **Final layout**: width = `Definite(actual_column_width)`
///
/// Without tracking which constraints were used, a cached result from phase 1
/// would incorrectly be reused in phase 3, causing text to wrap at the wrong
/// positions (the root cause of table cell width bugs).
///
/// By storing the constraints alongside the result, we can:
/// - Invalidate the cache when constraints change
/// - Keep multiple cached results for different constraint types if needed
/// - Ensure the final render always uses a layout computed with correct widths
#[derive(Debug, Clone)]
pub struct CachedInlineLayout {
    /// The computed inline layout.
    ///
    /// (d6h RETIREMENT) Under `AZ_DENSE_TEXT=1`, when the dense view is
    /// retained AND covers every item (pure clusters), this holds a
    /// SHARED EMPTY sentinel instead of the real thing — the ~192 B/item
    /// sparse retention is the campaign's target. Every production
    /// reader is dense-first by d1-d6h; `verify` mode retains BOTH and
    /// A/B-asserts; flag-off is unchanged. `overflow` (below) carries
    /// the one field the sentinel loses.
    pub layout: Arc<UnifiedLayout>,
    /// (d6h) The real layout's overflow info, captured at store time —
    /// the incremental-relayout guard reads it after the sentinel swap.
    pub overflow: crate::text3::cache::OverflowInfo,
    /// The available width constraint used to compute this layout.
    /// This is the key for cache validity checking.
    /// +spec:writing-modes:1dcba2 - "available width" (CSS2.1) = auto size in inline axis
    pub available_width: AvailableSpace,
    /// Whether this layout was computed with float exclusions.
    /// Float-aware layouts should not be overwritten by non-float layouts.
    pub has_floats: bool,
    /// The full constraints used to compute this layout.
    /// Used for quick relayout after text edits without rebuilding from CSS.
    pub constraints: Option<UnifiedConstraints>,
    /// Glyph runs derived from `layout` at STORE time (a pure function of
    /// it — see `get_glyph_runs_simple`). The display-list generator used to
    /// re-derive these on EVERY paint of every IFC (the run-grouping walk was
    /// the bulk of `dl_inline_text`'s 6.8 ms/resize on big.md); computing them
    /// once alongside the layout makes every later paint a lookup. Rides
    /// the cache reuse for free — a reused layout is a reused run list.
    ///
    /// (#25) Stored COMPACT — 8 B/glyph instead of the 20 B `GlyphInstance`
    /// (y and size are per-run-uniform in the simple-run contract; deviants
    /// ride the exception table). Paint expands into the same offset Vec it
    /// always built; `AZ_DENSE_TEXT=verify` roundtrip-gates the encoding.
    ///
    /// A layout stored by a MEASURE ([`Self::new_measure_with_constraints`])
    /// makes them when they are first read ([`GlyphRunList`]): most measures
    /// are never painted.
    pub glyph_runs: Arc<GlyphRunList>,
    /// §3.2 step (d5): the ONE cache-stable Arc the display list carries
    /// as its `TextLayout` payload. `TextPayload{dense,sparse}` when the
    /// dense view is retained, else the `layout` Arc itself (identical
    /// to the pre-d5 payload). Built at store time so damage `ptr_eq`
    /// stays stable across paints.
    pub payload: Arc<dyn std::any::Any + Send + Sync>,
    /// §3.2 step (d1): the dense view of `layout`, retained when
    /// `AZ_DENSE_TEXT` is active (`glyph_runs` derive from THIS instance).
    /// Readers migrate from `layout` onto it one by one; the sparse form
    /// retires when the last reader has moved (plan §10.4).
    pub dense: Option<Arc<crate::text3::dense::DenseText>>,
    /// Hash of the `InlineContent` this layout was shaped from and of the
    /// container styles its lines were broken with
    /// (`UnifiedConstraints::hash_line_inputs`). The Phase 2d fast-path reuse
    /// in fc.rs checks the width on its own; without this, a same-width
    /// `RefreshDom` whose text CHANGED would reuse the stale shaped layout
    /// (#11 stale display list). 0 = unknown ⇒ never fast-path-reuse.
    pub inline_content_hash: u64,
    /// What the lines measure, kept for a RETIRED layout (`layout` is the
    /// empty sentinel) from the layout it was stored from: what the reuse
    /// exit of `layout_ifc` reads off the lines, so that it need not expand
    /// the dense view again on every reuse ([`Self::materialized`]). `None`
    /// for a layout that is not retired, and for a retired one whose
    /// expansion could measure differently (`Self::retired_metrics_of`).
    pub retired_metrics: Option<RetiredLayoutMetrics>,
}

/// The paint runs of a stored inline layout
/// ([`CachedInlineLayout::glyph_runs`]): a list made when the layout was
/// stored, or one made from the layout's dense view when it is first read.
/// It dereferences to the runs, which is where a deferred list is made: a
/// reader paints from it as from a list made at store time, and a layout no
/// one paints (a min- or max-content measure) never makes its runs.
#[derive(Debug)]
pub struct GlyphRunList {
    /// The dense view a deferred list is made from. `None` for a list made
    /// at store time.
    deferred_from: Option<Arc<crate::text3::dense::DenseText>>,
    runs: std::sync::OnceLock<Vec<crate::text3::glyphs::CompactGlyphRun>>,
}

impl GlyphRunList {
    /// A list of runs made already.
    #[must_use]
    pub fn made(runs: Vec<crate::text3::glyphs::CompactGlyphRun>) -> Self {
        let cell = std::sync::OnceLock::new();
        // A new cell is empty: it takes the runs.
        let _unused = cell.set(runs);
        Self {
            deferred_from: None,
            runs: cell,
        }
    }

    /// A list made from `dense` when it is first read: the runs
    /// `compute_glyph_runs` makes of a layout whose runs come from its
    /// dense view alone (`AZ_DENSE_TEXT` on, no combined block).
    const fn deferred(dense: Arc<crate::text3::dense::DenseText>) -> Self {
        Self {
            deferred_from: Some(dense),
            runs: std::sync::OnceLock::new(),
        }
    }

    /// The runs if they were made: what the list holds in memory.
    #[must_use]
    pub fn made_runs(&self) -> Option<&Vec<crate::text3::glyphs::CompactGlyphRun>> {
        self.runs.get()
    }
}

impl core::ops::Deref for GlyphRunList {
    type Target = [crate::text3::glyphs::CompactGlyphRun];

    fn deref(&self) -> &Self::Target {
        self.runs.get_or_init(|| {
            #[cfg(test)]
            GLYPH_RUNS_BUILT_ON_READ.with(|n| n.set(n.get() + 1));
            // `made` fills the cell, so only a deferred list gets here.
            self.deferred_from.as_deref().map_or_else(Vec::new, |dense| {
                // A deferred list is only made under `DenseTextMode::On`: nothing to verify.
                compact_glyph_runs(crate::text3::dense::get_glyph_runs_simple_dense(dense), false)
            })
        })
    }
}

/// How often the paint runs of an inline layout were built on this thread:
/// when a layout was stored (`compute_glyph_runs`), and when a deferred list
/// was first read (`audit_tests::a3_solver::ifc`: a measure builds none when
/// it is stored).
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static GLYPH_RUNS_BUILT_AT_STORE: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    pub(crate) static GLYPH_RUNS_BUILT_ON_READ: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// The measures of a retired inline layout's lines
/// ([`CachedInlineLayout::retired_metrics`]): what `UnifiedLayout::bounds`
/// and `UnifiedLayout::last_baseline` say of the layout its dense view
/// expands to.
#[derive(Debug, Clone, Copy)]
pub struct RetiredLayoutMetrics {
    /// `UnifiedLayout::bounds()`.
    pub bounds: crate::text3::cache::Rect,
    /// `UnifiedLayout::last_baseline()`.
    pub last_baseline: Option<f32>,
}

/// Whether two faces' metrics are the same to the bit. Not `==`: `0.0` and
/// `-0.0` are equal and compute different line metrics.
fn same_font_metrics_bits(
    a: &crate::text3::cache::LayoutFontMetrics,
    b: &crate::text3::cache::LayoutFontMetrics,
) -> bool {
    let bits = |m: &crate::text3::cache::LayoutFontMetrics| {
        let crate::text3::cache::LayoutFontMetrics {
            ascent,
            descent,
            line_gap,
            units_per_em,
            x_height,
            cap_height,
            browser_ascent_boost,
        } = *m;
        (
            ascent.to_bits(),
            descent.to_bits(),
            line_gap.to_bits(),
            units_per_em,
            x_height.map(f32::to_bits),
            cap_height.map(f32::to_bits),
            browser_ascent_boost,
        )
    };
    bits(a) == bits(b)
}

/// §3.2 step (d5): the display list's `TextLayout` payload when the dense
/// view is retained — BOTH forms behind one cache-stable Arc, so
/// `TextLayout` damage diffing (`Arc::ptr_eq`) keeps firing exactly as
/// before. Downcasters try this first and fall back to a bare
/// `UnifiedLayout` payload (the flag-off path). The `sparse` half is
/// what current consumers read; it empties at the d6 retirement, which
/// is when the consumers move onto `dense`.
#[derive(Debug)]
pub struct TextPayload {
    pub dense: Arc<crate::text3::dense::DenseText>,
    pub sparse: Arc<UnifiedLayout>,
}

/// §3.2 flip step (a): the paint-run computation, routed by the [`DenseTextMode`] of the pass
/// (`SolverSettings::dense_text`, `AZ_DENSE_TEXT` in the environment).
///
/// - `Off` — the sparse reference walker.
/// - `On` — build [`crate::text3::dense::DenseText`] and walk THAT
///   (`get_glyph_runs_simple_dense`), the compact model's first production consumer. The
///   default: (d7) the dense model is the stored form in production, the retirement (d6h)
///   plateaued at 65.2 MB heap vs 73.6 flag-off on the 960-line corpus, with the full battery
///   + flag-on corpus + flag-on reftests green.
/// - `Verify` — dense path PLUS an A/B assert against the reference, both forms retained; the
///   e2e corpus run with this set is the flip proof over real layouts.
///
/// Layouts containing combined blocks (tate-chu-yoko) fall back to the
/// reference under the flag: the dense model keeps atomics on the sparse
/// side by design and the twin would silently DROP their glyphs.
fn compute_glyph_runs(
    layout: &UnifiedLayout,
    mode: DenseTextMode,
) -> (
    Vec<crate::text3::glyphs::SimpleGlyphRun>,
    Option<Arc<crate::text3::dense::DenseText>>,
) {
    #[cfg(test)]
    GLYPH_RUNS_BUILT_AT_STORE.with(|n| n.set(n.get() + 1));
    compute_glyph_runs_with_mode(layout, mode)
}

/// #25: converts the transient builder output into the stored compact form.
/// With `verify` (`DenseTextMode::Verify`) every run is roundtripped and compared
/// BIT-EXACTLY against its original — the same proof obligation the dense
/// campaign carried: the stored form must be an encoding, never a rewrite.
fn compact_glyph_runs(
    runs: Vec<crate::text3::glyphs::SimpleGlyphRun>,
    verify: bool,
) -> Vec<crate::text3::glyphs::CompactGlyphRun> {
    runs.into_iter()
        .map(|r| {
            if verify {
                let compact = crate::text3::glyphs::CompactGlyphRun::from(r.clone());
                assert!(
                    crate::text3::glyphs::simple_runs_bit_equal(&compact.expand(), &r),
                    "#25 compact glyph-run roundtrip diverged from the original"
                );
                compact
            } else {
                crate::text3::glyphs::CompactGlyphRun::from(r)
            }
        })
        .collect()
}

/// Testable core of [`compute_glyph_runs`] — `mode` injected so the d1
/// retention pin can exercise the dense path.
fn compute_glyph_runs_with_mode(
    layout: &UnifiedLayout,
    mode: DenseTextMode,
) -> (
    Vec<crate::text3::glyphs::SimpleGlyphRun>,
    Option<Arc<crate::text3::dense::DenseText>>,
) {
    use crate::text3::cache::ShapedItem;
    if mode == DenseTextMode::Off
        || layout
            .items
            .iter()
            .any(|it| matches!(it.item, ShapedItem::CombinedBlock { .. }))
    {
        return (crate::text3::glyphs::get_glyph_runs_simple(layout), None);
    }
    // §3.2 step (d1): the dense view is RETAINED on the cache entry, not
    // rebuilt-and-dropped per walk — the readers migrate onto it one by
    // one, and the sparse `layout` retires when the last one has.
    let dense = crate::text3::dense::DenseText::from_unified(layout);
    let ours = crate::text3::dense::get_glyph_runs_simple_dense(&dense);
    if mode == DenseTextMode::Verify {
        let reference = crate::text3::glyphs::get_glyph_runs_simple(layout);
        assert_eq!(
            reference.len(),
            ours.len(),
            "AZ_DENSE_TEXT=verify: run count diverged"
        );
        for (i, (r, o)) in reference.iter().zip(ours.iter()).enumerate() {
            assert!(
                r.color == o.color
                    && r.background_color == o.background_color
                    && r.background_content == o.background_content
                    && r.border == o.border
                    && r.font_hash == o.font_hash
                    && (r.font_size_px - o.font_size_px).abs() < 0.01
                    && r.text_decoration == o.text_decoration
                    && r.source_node_id == o.source_node_id
                    && r.glyphs.len() == o.glyphs.len()
                    && r.glyphs.iter().zip(o.glyphs.iter()).all(|(a, b)| {
                        a.index == b.index
                            && (a.point.x - b.point.x).abs() < 0.01
                            && (a.point.y - b.point.y).abs() < 0.01
                    }),
                "AZ_DENSE_TEXT=verify: run {i} diverged from the reference\n  color {:?}/{:?} bg \
                 {:?}/{:?} font_hash {:?}/{:?} size {}/{} deco {:?}/{:?} node {:?}/{:?}\n  glyph \
                 count {} vs {}\n  ref glyphs {:?}\n  our glyphs {:?}",
                r.color,
                o.color,
                r.background_color,
                o.background_color,
                r.font_hash,
                o.font_hash,
                r.font_size_px,
                o.font_size_px,
                r.text_decoration,
                o.text_decoration,
                r.source_node_id,
                o.source_node_id,
                r.glyphs.len(),
                o.glyphs.len(),
                r.glyphs
                    .iter()
                    .map(|g| (g.index, g.point.x, g.point.y))
                    .collect::<Vec<_>>(),
                o.glyphs
                    .iter()
                    .map(|g| (g.index, g.point.x, g.point.y))
                    .collect::<Vec<_>>(),
            );
        }
    }
    (ours, Some(Arc::new(dense)))
}

impl CachedInlineLayout {
    /// Creates a new cached inline layout, stored as a pass without settings stores it
    /// ([`DenseTextMode::On`]): what a test or a host that lays nothing out through a pass
    /// wants. A pass stores under its own mode ([`Self::new_in`]).
    #[must_use]
    pub fn new(
        layout: Arc<UnifiedLayout>,
        available_width: AvailableSpace,
        has_floats: bool,
    ) -> Self {
        Self::new_in(DenseTextMode::default(), layout, available_width, has_floats)
    }

    /// [`Self::new`] stored under `mode` (`SolverSettings::dense_text` of the pass).
    #[must_use]
    pub fn new_in(
        mode: DenseTextMode,
        layout: Arc<UnifiedLayout>,
        available_width: AvailableSpace,
        has_floats: bool,
    ) -> Self {
        let (runs, dense) = compute_glyph_runs(&layout, mode);
        let glyph_runs = Arc::new(GlyphRunList::made(compact_glyph_runs(
            runs,
            mode == DenseTextMode::Verify,
        )));
        let retired_metrics = Self::retired_metrics_of(&layout, dense.as_deref(), mode);
        let (layout, overflow) = Self::retire_sparse(layout, dense.as_deref(), mode);
        // Payload built from the STORED form — under the retirement the
        // sparse half is the sentinel and consumers expand from dense.
        let payload = Self::build_payload(&layout, dense.as_ref());
        Self {
            layout,
            overflow,
            available_width,
            has_floats,
            constraints: None,
            payload,
            glyph_runs,
            dense,
            inline_content_hash: 0,
            retired_metrics,
        }
    }

    /// Creates a new cached inline layout with full constraints, stored under the default mode
    /// ([`Self::new`]); a pass stores under its own ([`Self::new_with_constraints_in`]).
    #[must_use]
    pub fn new_with_constraints(
        layout: Arc<UnifiedLayout>,
        available_width: AvailableSpace,
        has_floats: bool,
        constraints: UnifiedConstraints,
    ) -> Self {
        Self::new_with_constraints_in(
            DenseTextMode::default(),
            layout,
            available_width,
            has_floats,
            constraints,
        )
    }

    /// [`Self::new_with_constraints`] stored under `mode` (`SolverSettings::dense_text` of the
    /// pass).
    #[must_use]
    pub fn new_with_constraints_in(
        mode: DenseTextMode,
        layout: Arc<UnifiedLayout>,
        available_width: AvailableSpace,
        has_floats: bool,
        constraints: UnifiedConstraints,
    ) -> Self {
        let (runs, dense) = compute_glyph_runs(&layout, mode);
        let glyph_runs = Arc::new(GlyphRunList::made(compact_glyph_runs(
            runs,
            mode == DenseTextMode::Verify,
        )));
        let retired_metrics = Self::retired_metrics_of(&layout, dense.as_deref(), mode);
        let (layout, overflow) = Self::retire_sparse(layout, dense.as_deref(), mode);
        // Payload built from the STORED form — under the retirement the
        // sparse half is the sentinel and consumers expand from dense.
        let payload = Self::build_payload(&layout, dense.as_ref());
        Self {
            layout,
            overflow,
            available_width,
            has_floats,
            constraints: Some(constraints),
            payload,
            glyph_runs,
            dense,
            inline_content_hash: 0,
            retired_metrics,
        }
    }

    /// [`Self::new_with_constraints`] for a layout stored by a MEASURE (a
    /// visit of `layout_ifc` at a min- or max-content width): the same entry,
    /// its paint runs made when they are first read and not now
    /// ([`GlyphRunList`]).
    ///
    /// A measure answers how wide and how tall the content is. Its lines are
    /// painted only where they are still the IFC's final layout when the
    /// display list is made; a table cell's are dropped from that slot right
    /// after the measure, a flex item's are replaced by its definite layout,
    /// and the copy in the measure slot (`InlineMeasureLayouts`) is read by
    /// `layout_ifc` alone. Every one of them had the run-grouping walk and
    /// the compaction done for it.
    ///
    /// Deferred only where the runs come from the dense view alone
    /// (`compute_glyph_runs_with_mode`: [`DenseTextMode::On`] - not off, not
    /// verify - and no combined block). There `new_with_constraints` builds
    /// the dense view, makes the runs from it and keeps both; this builds the
    /// same dense view and hands it to the list. Everything else of the
    /// entry is made by the same code from the same values.
    ///
    /// Stored under the default mode; a pass stores under its own
    /// ([`Self::new_measure_with_constraints_in`]).
    #[must_use]
    pub fn new_measure_with_constraints(
        layout: Arc<UnifiedLayout>,
        available_width: AvailableSpace,
        has_floats: bool,
        constraints: UnifiedConstraints,
    ) -> Self {
        Self::new_measure_with_constraints_in(
            DenseTextMode::default(),
            layout,
            available_width,
            has_floats,
            constraints,
        )
    }

    /// [`Self::new_measure_with_constraints`] stored under `mode` (`SolverSettings::dense_text`
    /// of the pass).
    #[must_use]
    pub fn new_measure_with_constraints_in(
        mode: DenseTextMode,
        layout: Arc<UnifiedLayout>,
        available_width: AvailableSpace,
        has_floats: bool,
        constraints: UnifiedConstraints,
    ) -> Self {
        use crate::text3::cache::ShapedItem;
        if mode != DenseTextMode::On
            || layout
                .items
                .iter()
                .any(|it| matches!(it.item, ShapedItem::CombinedBlock { .. }))
        {
            return Self::new_with_constraints_in(
                mode,
                layout,
                available_width,
                has_floats,
                constraints,
            );
        }
        let dense = Arc::new(crate::text3::dense::DenseText::from_unified(&layout));
        let glyph_runs = Arc::new(GlyphRunList::deferred(Arc::clone(&dense)));
        let dense = Some(dense);
        let retired_metrics = Self::retired_metrics_of(&layout, dense.as_deref(), mode);
        let (layout, overflow) = Self::retire_sparse(layout, dense.as_deref(), mode);
        let payload = Self::build_payload(&layout, dense.as_ref());
        Self {
            layout,
            overflow,
            available_width,
            has_floats,
            constraints: Some(constraints),
            payload,
            glyph_runs,
            dense,
            inline_content_hash: 0,
            retired_metrics,
        }
    }

    /// The measures of `layout`'s lines ([`RetiredLayoutMetrics`]) when
    /// `layout` is about to be retired into `dense` ([`Self::retire_sparse`],
    /// under the same condition) AND the layout `dense` expands to
    /// (`DenseText::to_unified_items`, what [`Self::materialized`] returns
    /// for a retired layout) measures as `layout` does, to the bit.
    ///
    /// `UnifiedLayout::bounds` and `last_baseline` read, of every item: its
    /// position, and for a cluster its advance, whether it has glyphs, its
    /// glyphs' font metrics and its style's font size and line height. The
    /// expansion gives item `i` the `i`-th cluster's `x` and advance (copies
    /// of the item's), the style of its run (the item's own `Arc`: a run is
    /// split where the `Arc` changes), as many glyphs as the item has, and
    /// two things of its RUN: its `y` (the run is split only where it moves
    /// by more than 0.001) and, for every glyph, the font metrics of the
    /// run's first glyph. Those two are compared here; where they differ the
    /// measures are not kept and a reuse expands as before.
    fn retired_metrics_of(
        layout: &UnifiedLayout,
        dense: Option<&crate::text3::dense::DenseText>,
        mode: DenseTextMode,
    ) -> Option<RetiredLayoutMetrics> {
        use crate::text3::cache::ShapedItem;
        let dense = dense?;
        if mode != DenseTextMode::On
            || layout.items.is_empty()
            || dense.clusters.len() != layout.items.len()
        {
            return None;
        }
        // The runs list the clusters in order, and with as many clusters as
        // items every item is a cluster: the `i`-th cluster is item `i`'s.
        let mut next = 0usize;
        for run in &dense.runs {
            for ci in run.clusters.clone() {
                if ci as usize != next {
                    return None;
                }
                let item = layout.items.get(next)?;
                let ShapedItem::Cluster(cluster) = &item.item else {
                    return None;
                };
                if item.position.y.to_bits() != run.y.to_bits()
                    || cluster
                        .glyphs
                        .iter()
                        .any(|g| !same_font_metrics_bits(&g.font_metrics, &run.font_metrics))
                {
                    return None;
                }
                next += 1;
            }
        }
        if next != layout.items.len() {
            return None;
        }
        Some(RetiredLayoutMetrics {
            bounds: layout.bounds(),
            last_baseline: layout.last_baseline(),
        })
    }

    /// (d6h) The stored layout, MATERIALIZED if it is the retirement
    /// sentinel: dense expands (exact by the d6h expansion gate) into a
    /// transient sparse copy. The universal accessor for readers that
    /// measure or walk content; flag-off / verify / non-pure entries
    /// return the stored Arc untouched.
    #[must_use]
    pub fn materialized(&self) -> Arc<UnifiedLayout> {
        if self.layout.items.is_empty() {
            if let Some(d) = self.dense.as_deref() {
                if !d.clusters.is_empty() {
                    return Arc::new(UnifiedLayout {
                        items: d.to_unified_items(),
                        overflow: self.overflow.clone(),
                    });
                }
            }
        }
        self.layout.clone()
    }

    /// (d6h) THE RETIREMENT: under `AZ_DENSE_TEXT=1`, a pure-cluster
    /// layout whose dense view is retained stores a SHARED EMPTY
    /// sentinel in `layout` — the per-item sparse retention (the
    /// campaign's ~192 B/cluster target) drops here. The real overflow
    /// info is captured first (`materialized` reads it).
    /// `verify` mode (2) retains BOTH so every dense-first arm keeps
    /// A/B-asserting; flag-off (0) is byte-for-byte unchanged.
    fn retire_sparse(
        layout: Arc<UnifiedLayout>,
        dense: Option<&crate::text3::dense::DenseText>,
        mode: DenseTextMode,
    ) -> (Arc<UnifiedLayout>, crate::text3::cache::OverflowInfo) {
        let overflow = layout.overflow.clone();
        // Empty layouts are skipped: nothing to save, and the identity
        // swap would be pure Arc churn (unit fixtures rely on ptr_eq).
        let fully_covered = !layout.items.is_empty()
            && dense.is_some_and(|d| d.clusters.len() == layout.items.len());
        if mode == DenseTextMode::On && fully_covered {
            // KEPT: one shared, immutable empty layout (a constant), made on first use.
            static EMPTY: std::sync::OnceLock<Arc<UnifiedLayout>> = std::sync::OnceLock::new();
            let sentinel = EMPTY
                .get_or_init(|| {
                    Arc::new(UnifiedLayout {
                        items: Vec::new(),
                        overflow: crate::text3::cache::OverflowInfo::default(),
                    })
                })
                .clone();
            return (sentinel, overflow);
        }
        (layout, overflow)
    }

    /// (d5) The cache-stable DL payload — see the `payload` field.
    fn build_payload(
        layout: &Arc<UnifiedLayout>,
        dense: Option<&Arc<crate::text3::dense::DenseText>>,
    ) -> Arc<dyn std::any::Any + Send + Sync> {
        if let Some(d) = dense {
            Arc::new(TextPayload {
                dense: d.clone(),
                sparse: layout.clone(),
            })
        } else {
            let shared: Arc<dyn std::any::Any + Send + Sync> = layout.clone();
            shared
        }
    }

    /// Checks if this cached layout is valid for the given constraints.
    ///
    /// A cached layout is valid if:
    /// 1. The available width matches (definite widths must be equal, or both are the same
    ///    indefinite type)
    /// 2. OR the new request doesn't have floats but the cached one does (keep float-aware layout)
    ///
    /// The second condition preserves float-aware layouts, which are more "correct" than
    /// non-float layouts and shouldn't be overwritten.
    #[must_use]
    pub fn is_valid_for(&self, new_width: AvailableSpace, new_has_floats: bool) -> bool {
        // A cached layout with NO floats must not be reused when the new request DOES
        // have floats: the line boxes have to re-wrap around the float exclusions.
        // Without this, the two-pass IFC path (no-float sizing pass, then float-aware
        // re-layout) reuses the pass-1 no-float line breaks and text ignores the float
        // entirely (#19). Mirrors should_replace_with()'s gain-float branch so the two
        // stay consistent.
        if new_has_floats && !self.has_floats {
            return false;
        }

        // If we have a float-aware layout and the new request doesn't have floats,
        // keep the float-aware layout (it's more accurate)
        if self.has_floats && !new_has_floats {
            // But only if the width constraint type matches
            return self.width_constraint_matches(new_width);
        }

        // Otherwise, require exact width match
        self.width_constraint_matches(new_width)
    }

    /// Tolerance for comparing definite layout widths (in logical pixels).
    /// Sub-pixel differences below this threshold are treated as identical
    /// to avoid unnecessary relayout from floating-point rounding.
    const LAYOUT_WIDTH_EPSILON: f32 = 0.1;

    /// Checks if the width constraint matches.
    #[allow(clippy::match_same_arms)] // enum/value mapping/dispatch table: one arm per input
                                      // variant (or cross-type bindings that can't merge)
    fn width_constraint_matches(&self, new_width: AvailableSpace) -> bool {
        match (self.available_width, new_width) {
            // Definite widths must match within a small epsilon
            (AvailableSpace::Definite(old), AvailableSpace::Definite(new)) => {
                (old - new).abs() < Self::LAYOUT_WIDTH_EPSILON
            }
            // MinContent matches MinContent
            (AvailableSpace::MinContent, AvailableSpace::MinContent) => true,
            // MaxContent matches MaxContent
            (AvailableSpace::MaxContent, AvailableSpace::MaxContent) => true,
            // Different constraint types don't match
            _ => false,
        }
    }

    /// Determines if this cached layout should be replaced by a new layout.
    ///
    /// Returns true if the new layout should replace this one.
    #[must_use]
    pub fn should_replace_with(&self, new_width: AvailableSpace, new_has_floats: bool) -> bool {
        // Always replace if we gain float information
        if new_has_floats && !self.has_floats {
            return true;
        }

        // Replace if width constraint changed
        !self.width_constraint_matches(new_width)
    }

    /// Returns a reference to the inner `UnifiedLayout`.
    ///
    /// This is a convenience method for code that only needs the layout data
    /// and doesn't care about the caching metadata.
    #[inline]
    #[must_use]
    pub const fn get_layout(&self) -> &Arc<UnifiedLayout> {
        &self.layout
    }

    /// Returns a clone of the inner Arc<UnifiedLayout>.
    ///
    /// This is useful for APIs that need to return an owned reference
    /// to the layout without exposing the caching metadata.
    #[inline]
    #[must_use]
    pub fn clone_layout(&self) -> Arc<UnifiedLayout> {
        self.layout.clone()
    }
}

/// An IFC root's layouts at the min-content and the max-content width, kept
/// beside its final layout (`LayoutNodeWarm::inline_layout_result`).
///
/// Flex, grid and table containers measure their items' content at min- and
/// max-content width before they lay the items out at their final width, and
/// they measure again in every pass that lays the container out anew. Each
/// measure is a layout of the item's text. If the final layout were the only
/// slot, every measure would take its place, and the final layout would then
/// flow the text again. A measure is kept here instead: asked again with the
/// same content it flows nothing, and the final layout - the one painted and
/// hit-tested - never holds a measure while a definite layout exists.
///
/// The measures are valid under the final layout's rules: the width
/// constraint (`CachedInlineLayout::is_valid_for`) and the inline content
/// hash. A layout of other content stored for the IFC drops the measures of
/// the old content, so content and style changes invalidate all slots.
#[derive(Debug, Clone, Default)]
pub struct InlineMeasureLayouts {
    /// The layout at the min-content width, where every soft wrap
    /// opportunity is taken. Read and written by `layout_ifc`.
    pub min_content: Option<CachedInlineLayout>,
    /// The layout at the max-content width, where none is taken. Read and
    /// written by `layout_ifc`.
    pub max_content: Option<CachedInlineLayout>,
    /// The lines a JOURNALED measure flowed at a definite width that is not
    /// the final layout's (A3-solver-17c). Such a measure - a flex container
    /// asking "how tall at this width?" of an item whose final layout is
    /// current - is taken back when it is done, the final layout with it
    /// (`taffy_bridge::MeasureJournal`); its lines are kept here
    /// (`taffy_bridge::keep_inline_answers`), so that the next visit at that
    /// width - the same question asked another way, or the final layout the
    /// container then gives the item - flows nothing: `layout_ifc` makes them
    /// the final layout when a visit at their width finds the final layout
    /// at another. At most one, the last; a final layout stored for the IFC
    /// at a definite width drops it.
    pub definite: Option<CachedInlineLayout>,
}

impl InlineMeasureLayouts {
    /// The kept layout for a measure at `width`. A definite width has none:
    /// only the final layout answers it.
    #[must_use]
    pub const fn get(&self, width: AvailableSpace) -> Option<&CachedInlineLayout> {
        match width {
            AvailableSpace::MinContent => self.min_content.as_ref(),
            AvailableSpace::MaxContent => self.max_content.as_ref(),
            AvailableSpace::Definite(_) => None,
        }
    }

    /// Keeps `layout` in the slot of its width. A layout at a definite width
    /// is not a measure and is not kept.
    pub fn keep(&mut self, layout: CachedInlineLayout) {
        match layout.available_width {
            AvailableSpace::MinContent => self.min_content = Some(layout),
            AvailableSpace::MaxContent => self.max_content = Some(layout),
            AvailableSpace::Definite(_) => {}
        }
    }

    /// Drops the measures of any content other than `content_hash`.
    pub fn retain_content(&mut self, content_hash: u64) {
        for slot in [&mut self.min_content, &mut self.max_content, &mut self.definite] {
            if slot
                .as_ref()
                .is_some_and(|kept| kept.inline_content_hash != content_hash)
            {
                *slot = None;
            }
        }
    }

    /// Whether no measure is kept.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.min_content.is_none() && self.max_content.is_none() && self.definite.is_none()
    }

    /// The kept measures.
    pub fn layouts(&self) -> impl Iterator<Item = &CachedInlineLayout> {
        self.min_content
            .iter()
            .chain(self.max_content.iter())
            .chain(self.definite.iter())
    }
}

/// A layout tree node representing the CSS box model.
///
/// ## Memory Layout Optimization (`#[repr(C)]`)
///
/// Fields are ordered by access frequency (hottest first) to maximize CPU
/// cache line utilization during tree traversal. With `#[repr(C)]`, the
/// compiler preserves this ordering. The 6 hottest fields (~140 bytes)
/// occupy the first 2-3 cache lines (64 bytes each), which are loaded
/// first by the hardware prefetcher.
///
/// | Tier   | Fields                                  | ~Bytes | Accesses |
/// |--------|-----------------------------------------|--------|----------|
/// | HOT    | `box_props`, `dom_node_id`, children,       |  ~140  |  410+    |
/// |        | `used_size`, `formatting_context`, parent    |        |          |
/// | WARM   | `intrinsic_sizes..computed_style`          |  ~220  |  ~80     |
/// | COLD   | `dirty_flag..is_anonymous`                 |  ~190  |  ~20     |
///
/// Note: An absolute position is a final paint-time value and shouldn't be
/// cached on the node itself, as it can change even if the node's
/// layout is clean (e.g., if a sibling changes size). We will calculate
/// it in a separate map.
#[derive(Debug, Clone)]
#[repr(C)]
pub struct LayoutNode {
    // ── HOT tier: accessed on every node in every layout pass ────────────
    // These fields should fit in the first 2-3 cache lines (~128-192 bytes).
    /// The resolved box model properties (margin, border, padding)
    /// in logical pixels. Cached after first resolution.
    /// (148 accesses — hottest field)
    pub box_props: BoxProps,
    /// Reference back to the original DOM node (None for anonymous boxes)
    /// (111 accesses)
    pub dom_node_id: Option<NodeId>,
    /// Children indices in the layout tree
    /// (53 accesses)
    pub children: Vec<usize>,
    /// The size used during the last layout pass.
    /// (43 accesses)
    pub used_size: Option<LogicalSize>,
    /// The formatting context this node establishes or participates in.
    /// (30 accesses)
    pub formatting_context: FormattingContext,
    /// Parent index (None for root)
    /// (25 accesses)
    pub parent: Option<usize>,

    // ── WARM tier: frequently accessed but not on every node ─────────────
    /// Cached intrinsic sizes (min-content, max-content, etc.)
    /// (16 accesses — sizing pass only)
    pub intrinsic_sizes: Option<IntrinsicSizes>,
    // +spec:display-property:af3a89 - alignment baseline for inline-level boxes
    /// The baseline of this box, if applicable, measured from its content-box top edge.
    /// (14 accesses — IFC/table alignment)
    pub baseline: Option<f32>,
    /// Cached inline layout result with the constraints used to compute it.
    ///
    /// This field stores both the computed layout AND the constraints (available width,
    /// float state) under which it was computed. This is essential for correctness:
    ///
    /// - Table cells are measured multiple times with different widths
    /// - Min-content/max-content intrinsic sizing uses special constraint values
    /// - The final layout must use the actual available width, not a measurement width
    ///
    /// By tracking the constraints, we avoid the bug where a min-content measurement
    /// (with width=0) would be incorrectly reused for final rendering.
    /// (13 accesses — IFC roots / table cells)
    /// BOXED (rare-data split, 2026-08-11): populated only on IFC roots /
    /// table cells; the 296-B inline Option was paid by EVERY node.
    pub inline_layout_result: Option<Box<CachedInlineLayout>>,
    /// See [`LayoutNodeWarm::inline_measure_layouts`].
    pub inline_measure_layouts: Option<Box<InlineMeasureLayouts>>,
    /// See [`LayoutNodeWarm::inline_content_cache`]. BOXED likewise (88 B).
    pub inline_content_cache: Option<Box<CachedInlineContent>>,
    /// Cached scrollbar information (calculated during layout)
    /// Used to determine if scrollbars appeared/disappeared requiring reflow
    /// (12 accesses — scrollable containers only)
    pub scrollbar_info: Option<ScrollbarRequirements>,
    /// The position of this node *relative to its parent's content box*.
    /// (9 accesses — positioning pass)
    pub relative_position: Option<LogicalPosition>,
    /// The actual content size (children overflow size) for scrollable containers.
    /// This is the size of all content that might need to be scrolled, which can
    /// be larger than `used_size` when content overflows the container.
    /// (7 accesses — scrollable containers)
    pub overflow_content_size: Option<LogicalSize>,
    /// Cache for Taffy layout computations for this node.
    /// (6 accesses — Taffy bridge)
    pub taffy_cache: TaffyCache,
    /// Pure min-content / max-content measure results from the taffy bridge
    /// (`(min, max)` outer sizes), keyed by NOTHING — a pure content
    /// measurement is viewport-independent, so it stays valid until the
    /// node's content changes. Invalidated wherever `taffy_cache` is
    /// (the intrinsic-dirty ancestor closure). WHY separate from
    /// `taffy_cache`: taffy's slot classes collide under the flex
    /// algorithm's candidate-width probing (Definite(0)/Definite(w1)/…
    /// share a slot and evict each other within one pass), so min/max
    /// entries did not survive to the NEXT pass — 312 full min/max-content
    /// subtree re-layouts per steady resize on big.md, each re-breaking
    /// every IFC line in the subtree AND evicting the Definite entry of
    /// the single-slot IFC cache on the way (the 429 `text_layout_flow`
    /// calls). (2 accesses — Taffy bridge measure path)
    pub measured_content_sizes: (Option<LayoutOutput>, Option<LayoutOutput>),
    /// Pre-computed CSS properties needed during layout.
    /// Computed once during layout tree build to avoid repeated style lookups.
    /// (5 accesses — cache.rs only)
    pub computed_style: ComputedLayoutStyle,
    /// Pseudo-element type (`::marker`, `::before`, `::after`) if this node is a pseudo-element
    /// (5 accesses — pseudo-elements only)
    pub pseudo_element: Option<PseudoElement>,
    /// Escaped top margin (CSS 2.1 margin collapsing)
    /// If this BFC's first child's top margin "escaped" the BFC, this contains
    /// the collapsed margin that should be applied by the parent.
    /// (4 accesses — BFC margin collapsing)
    pub escaped_top_margin: Option<f32>,
    /// Escaped bottom margin (CSS 2.1 margin collapsing)\
    /// If this BFC's last child's bottom margin "escaped" the BFC, this contains
    /// the collapsed margin that should be applied by the parent.
    /// (4 accesses)
    pub escaped_bottom_margin: Option<f32>,
    /// Parent's formatting context (needed to determine if stretch applies)
    /// (4 accesses — flex/grid children)
    pub parent_formatting_context: Option<FormattingContext>,
    /// If this node participates in an IFC (is inline content like text),
    /// stores the reference back to the IFC root and the run index.
    /// This allows text nodes to find their layout data in the parent's IFC.
    /// (3 accesses — text nodes only)
    pub ifc_membership: Option<IfcMembership>,
    /// The layout tree index of this node's containing block.
    /// - For abs-pos elements: nearest positioned (non-static) ancestor
    /// - For fixed elements: root / None (viewport)
    /// - For normal-flow: parent (None = implicit) Used for clip exemption: abs-pos elements whose
    ///   containing block is above an overflow clipper should not be clipped.
    pub containing_block_index: Option<usize>,

    // ── COLD tier: construction / reconciliation / debugging only ────────
    /// Type of anonymous box (if applicable)
    /// (2 accesses)
    pub anonymous_type: Option<AnonymousBoxType>,
    /// O3-render: when this node is one PART of a structural-split PREVIEW,
    /// the flat byte range of the source node's inline content this part
    /// displays (`u32::MAX` end = to the end). The IFC build slices its
    /// collected content by this range. `None` = the node shows everything
    /// (the universal case outside previews).
    pub preview_byte_range: Option<(u32, u32)>,
    /// Multi-field fingerprint of this node's data (style, text, etc.)
    /// for granular change detection during reconciliation.
    /// (2 accesses — reconciliation only)
    pub node_data_fingerprint: NodeDataFingerprint,
    /// A hash of this node's data and all of its descendants. Used for
    /// fast reconciliation.
    /// (9 accesses — all in cache.rs reconciliation)
    pub subtree_hash: SubtreeHash,
    /// Dirty flags to track what needs recalculation.
    /// (7 accesses — reconciliation setup)
    pub dirty_flag: DirtyFlag,
    /// Unresolved box model properties (raw CSS values).
    /// These are resolved lazily during layout when containing block is known.
    /// (1 access — initial resolution only)
    pub unresolved_box_props: crate::solver3::geometry::UnresolvedBoxProps,
    /// If this node is an IFC root, stores the IFC ID.
    /// Used to identify which IFC this node's `inline_layout_result` belongs to.
    /// (1 access — IFC creation only)
    pub ifc_id: Option<IfcId>,
    /// A text node: the style its runs were laid out with, read when a
    /// restyle above it asked ([`TextStyleKey`]). `None` until then.
    pub text_style: Option<Arc<TextStyleKey>>,
    /// An IFC root: the styles its lines were last broken with
    /// ([`crate::solver3::fc::LineStyle`], written by `layout_ifc`). The
    /// reconcile compares them under a restyle above the root; `None` for a
    /// node never laid out as one.
    pub line_style: Option<Arc<crate::solver3::fc::LineStyle>>,
}

/// Pre-computed CSS properties needed during layout.
///
/// This struct stores resolved CSS values that are frequently accessed during
/// layout calculations. By computing these once during layout tree construction,
/// we avoid O(n * m) style lookups where n = nodes and m = layout passes.
///
/// All values are resolved to their final form (no 'inherit', 'initial', etc.)
#[derive(Debug, Clone, Default)]
pub struct ComputedLayoutStyle {
    /// CSS `display` property
    pub display: LayoutDisplay,
    /// CSS `position` property
    pub position: LayoutPosition,
    /// CSS `float` property
    pub float: LayoutFloat,
    /// CSS `overflow-x` property
    pub overflow_x: LayoutOverflow,
    /// CSS `overflow-y` property
    pub overflow_y: LayoutOverflow,
    /// CSS `writing-mode` property
    pub writing_mode: azul_css::props::layout::LayoutWritingMode,
    /// CSS `direction` property (ltr/rtl)
    pub direction: azul_css::props::style::StyleDirection,
    /// CSS `text-orientation` property (for vertical writing modes)
    pub text_orientation: azul_css::props::style::effects::StyleTextOrientation,
    /// CSS `width` property (None = auto)
    pub width: Option<azul_css::props::layout::LayoutWidth>,
    /// CSS `height` property (None = auto)
    pub height: Option<azul_css::props::layout::LayoutHeight>,
    /// CSS `min-width` property
    pub min_width: Option<azul_css::props::layout::LayoutMinWidth>,
    /// CSS `min-height` property
    pub min_height: Option<azul_css::props::layout::LayoutMinHeight>,
    /// CSS `max-width` property
    pub max_width: Option<azul_css::props::layout::LayoutMaxWidth>,
    /// CSS `max-height` property
    pub max_height: Option<azul_css::props::layout::LayoutMaxHeight>,
    /// CSS `text-align` property
    pub text_align: StyleTextAlign,
}

// Note: LayoutNode methods that cross hot/warm/cold boundaries have been
// moved to LayoutTree methods (resolve_box_props, get_content_size).

/// CSS pseudo-elements that can be generated
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PseudoElement {
    /// `::marker` pseudo-element for list items
    Marker,
    /// `::before` pseudo-element
    Before,
    /// `::after` pseudo-element
    After,
}

// +spec:display-property:b7f4bf - anonymous inline/block boxes are both called "anonymous boxes"
/// Types of anonymous boxes that can be generated
// +spec:display-property:ae4f16 - anonymous boxes are treated as descendants alongside
// pseudo-elements
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnonymousBoxType {
    /// Anonymous block box wrapping inline content
    InlineWrapper,
    /// O3-render: the SECOND (or later) part of a structural-split preview —
    /// a box with a real `dom_node_id` (the split node, via the
    /// `dom_to_layout` multimap) that displays a byte-slice of its content.
    /// Exists only between recording a split and the app's re-render.
    SplitPreviewPart,
    /// Anonymous box for a list item marker (bullet or number)
    /// DEPRECATED: Use `PseudoElement::Marker` instead
    ListItemMarker,
    /// Anonymous table wrapper
    TableWrapper,
    /// Anonymous table row group (tbody)
    TableRowGroup,
    /// Anonymous table row
    TableRow,
    /// Anonymous table cell
    TableCell,
}

// =============================================================================
// SoA (struct-of-arrays) layout node split for cache performance
// =============================================================================

/// Hot layout node fields — accessed on every node in every layout pass.
///
/// Stored in a separate `Vec` for cache locality. At ~100 bytes per node,
/// 1000 nodes fit in ~100 KB (L2 cache), vs ~550 KB with the monolithic struct.
// ~100B per-node hot type stored/moved in Vecs across every layout pass; kept
// non-Copy on purpose so it isn't silently bulk-copied (Copy would mask the
// cost and churn the many `.clone()` call sites).
#[allow(missing_copy_implementations)]
#[derive(Debug, Clone)]
pub struct LayoutNodeHot {
    /// The resolved box model properties (margin, border, padding)
    /// Stored in packed i16×10 encoding to reduce cache footprint.
    /// Use `box_props.unpack()` to get f32 `ResolvedBoxProps` for computation.
    pub box_props: crate::solver3::geometry::PackedBoxProps,
    /// Reference back to the original DOM node (None for anonymous boxes)
    pub dom_node_id: Option<NodeId>,
    /// The size used during the last layout pass.
    pub used_size: Option<LogicalSize>,
    /// The formatting context this node establishes or participates in.
    pub formatting_context: FormattingContext,
    /// Parent index (None for root)
    pub parent: Option<usize>,
}

/// Warm layout node fields — accessed frequently but not on every node.
///
/// Stored in a separate `Vec`. These fields are accessed during specific
/// layout phases (sizing, IFC, table alignment) but not during the main
/// constraint-solving loop.
#[derive(Debug, Clone, Default)]
pub struct LayoutNodeWarm {
    /// Cached intrinsic sizes (min-content, max-content, etc.)
    pub intrinsic_sizes: Option<IntrinsicSizes>,
    /// The baseline of this box, measured from its content-box top edge.
    pub baseline: Option<f32>,
    /// Cached inline layout result with the constraints used to compute it.
    /// BOXED (rare-data split, 2026-08-11): only IFC roots populate this,
    /// but the 296-B inline Option was paid by EVERY node. 8 B here now.
    pub inline_layout_result: Option<Box<CachedInlineLayout>>,
    /// The IFC root's layouts at min- and max-content width, kept beside
    /// `inline_layout_result` so that a container measuring the IFC again
    /// flows no text and never replaces its final layout
    /// ([`InlineMeasureLayouts`]). Written and read by `layout_ifc`, carried
    /// with the final layout through reconciles. BOXED: only IFC roots that
    /// a container measures hold one.
    pub inline_measure_layouts: Option<Box<InlineMeasureLayouts>>,
    /// Cached result of `collect_and_measure_inline_content` for this IFC
    /// root, valid while the subtree's fingerprints are unchanged.
    ///
    /// Collection resolves the FULL cascade (`get_style_properties`) for
    /// every text run and inline span. That ran on every layout — even one
    /// that went on to reuse the cached line layout — and measured 2 ms per
    /// IFC, 32 ms per pagination: the single largest remaining cost after
    /// the line-breaker and font-signature fixes.
    /// BOXED (rare-data split): IFC roots only; was 88 B inline per node.
    pub inline_content_cache: Option<Box<CachedInlineContent>>,
    /// Cached scrollbar information
    pub scrollbar_info: Option<ScrollbarRequirements>,
    /// The position relative to parent's content box.
    pub relative_position: Option<LogicalPosition>,
    /// The actual content size for scrollable containers.
    pub overflow_content_size: Option<LogicalSize>,
    /// Cache for Taffy layout computations.
    pub taffy_cache: TaffyCache,
    /// Pure min/max-content measure results — see the facade field's doc.
    pub measured_content_sizes: (Option<LayoutOutput>, Option<LayoutOutput>),
    /// Pre-computed CSS properties needed during layout.
    pub computed_style: ComputedLayoutStyle,
    /// Pseudo-element type if this node is a pseudo-element
    pub pseudo_element: Option<PseudoElement>,
    /// Escaped top margin (CSS 2.1 margin collapsing)
    pub escaped_top_margin: Option<f32>,
    /// Escaped bottom margin (CSS 2.1 margin collapsing)
    pub escaped_bottom_margin: Option<f32>,
    /// Parent's formatting context
    pub parent_formatting_context: Option<FormattingContext>,
    /// IFC membership for text nodes
    pub ifc_membership: Option<IfcMembership>,
    /// Containing block index for clip exemption
    pub containing_block_index: Option<usize>,
    /// For a `position: sticky` box, what a scroll after the layout pass
    /// needs to move it without a relayout (`positioning::StickyConstraint`,
    /// written by the sticky step of every pass, read per frame by
    /// `GpuStateManager::update_scrollbar_transforms`). BOXED: rare data,
    /// `None` on every other node.
    pub sticky: Option<Box<crate::solver3::positioning::StickyConstraint>>,
    /// Where the boxes of named flows went (CSS Regions): on a box of a
    /// flow its parts in its regions, on a region what it shows, on the root
    /// the document's reports. Written by `regions::lay_out_named_flows`
    /// after every pass. BOXED: rare data, `None` on every other node.
    pub flow: Option<Box<crate::solver3::regions::FlowData>>,
}

/// The style a text node's runs are shaped and painted with: its own computed
/// style (what it inherits included), the decorations the boxes around it
/// propagate to it, and the styles of the inline boxes it sits in (their
/// edges move its pen). Two equal keys lay the text out alike, so a restyle
/// above a text node that leaves its key alone keeps the node and its shaped
/// lines (`cache::reconcile_node`): hovering a toolbar no longer shapes every
/// label in it again.
#[derive(Debug, Clone, PartialEq)]
pub struct TextStyleKey {
    own: Arc<crate::text3::cache::StyleProperties>,
    decoration: crate::text3::cache::TextDecoration,
    inline_boxes: Vec<Arc<crate::text3::cache::StyleProperties>>,
}

impl TextStyleKey {
    /// The key of the text node `dom_id` under the cascade of `styled_dom`.
    #[must_use]
    pub fn of(
        styled_dom: &StyledDom,
        dom_id: NodeId,
        styles: &mut crate::solver3::getters::StyleCache,
        system_style: Option<&Arc<azul_css::system::SystemStyle>>,
        viewport: PhysicalSize,
    ) -> Self {
        use crate::solver3::getters::{
            get_display_property, get_style_properties_cached, is_inline_box_display,
            propagated_text_decoration,
        };
        let hierarchy = styled_dom.node_hierarchy.as_container();
        let parent = hierarchy
            .get(dom_id)
            .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id);
        let mut inline_boxes = Vec::new();
        let mut node = parent;
        while let Some(id) = node {
            if !is_inline_box_display(get_display_property(styled_dom, Some(id)).unwrap_or_default())
            {
                break;
            }
            inline_boxes.push(get_style_properties_cached(
                styles,
                styled_dom,
                id,
                system_style,
                viewport,
            ));
            node = hierarchy
                .get(id)
                .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id);
        }
        Self {
            own: get_style_properties_cached(styles, styled_dom, dom_id, system_style, viewport),
            decoration: parent
                .map_or_default(|p| propagated_text_decoration(styled_dom, p, viewport)),
            inline_boxes,
        }
    }
}

/// Cold layout node fields — construction / reconciliation / debugging only.
///
/// Stored in a separate `Vec`. These fields are rarely accessed during layout;
/// mostly used during tree construction, reconciliation, and dirty tracking.
#[derive(Debug, Clone, Default)]
pub struct LayoutNodeCold {
    /// Type of anonymous box (if applicable)
    pub anonymous_type: Option<AnonymousBoxType>,
    /// O3-render: when this node is one PART of a structural-split PREVIEW,
    /// the flat byte range of the source node's inline content this part
    /// displays (`u32::MAX` end = to the end). The IFC build slices its
    /// collected content by this range. `None` = the node shows everything
    /// (the universal case outside previews).
    pub preview_byte_range: Option<(u32, u32)>,
    /// Multi-field fingerprint for granular change detection.
    pub node_data_fingerprint: NodeDataFingerprint,
    /// Hash of this node's data + all descendants.
    pub subtree_hash: SubtreeHash,
    /// Dirty flags for recalculation tracking.
    pub dirty_flag: DirtyFlag,
    /// Unresolved box model properties (raw CSS values).
    pub unresolved_box_props: crate::solver3::geometry::UnresolvedBoxProps,
    /// IFC ID if this node is an IFC root.
    pub ifc_id: Option<IfcId>,
    /// A text node: the style its runs were laid out with ([`TextStyleKey`]).
    pub text_style: Option<Arc<TextStyleKey>>,
    /// An IFC root: the styles its lines were last broken with
    /// ([`crate::solver3::fc::LineStyle`]), written by `layout_ifc`, read by
    /// the reconcile (`cache::reconcile_node`) to tell when a restyle above
    /// the root moved them.
    pub line_style: Option<Arc<crate::solver3::fc::LineStyle>>,
}

impl LayoutNode {
    /// Split this full layout node into hot/warm/cold components.
    /// Used during `LayoutTreeBuilder::build()` to create the `SoA` layout.
    #[must_use]
    pub fn split(self) -> (LayoutNodeHot, LayoutNodeWarm, LayoutNodeCold) {
        (
            LayoutNodeHot {
                box_props: crate::solver3::geometry::PackedBoxProps::pack(&self.box_props),
                dom_node_id: self.dom_node_id,
                used_size: self.used_size,
                formatting_context: self.formatting_context,
                parent: self.parent,
            },
            LayoutNodeWarm {
                intrinsic_sizes: self.intrinsic_sizes,
                baseline: self.baseline,
                inline_layout_result: self.inline_layout_result,
                inline_measure_layouts: self.inline_measure_layouts,
                inline_content_cache: self.inline_content_cache,
                scrollbar_info: self.scrollbar_info,
                relative_position: self.relative_position,
                overflow_content_size: self.overflow_content_size,
                taffy_cache: self.taffy_cache,
                measured_content_sizes: self.measured_content_sizes,
                computed_style: self.computed_style,
                pseudo_element: self.pseudo_element,
                escaped_top_margin: self.escaped_top_margin,
                escaped_bottom_margin: self.escaped_bottom_margin,
                parent_formatting_context: self.parent_formatting_context,
                ifc_membership: self.ifc_membership,
                containing_block_index: self.containing_block_index,
                // Written by the sticky step of the pass that lays the node out.
                sticky: None,
                // Written by the named-flow step of the pass.
                flow: None,
            },
            LayoutNodeCold {
                anonymous_type: self.anonymous_type,
                preview_byte_range: self.preview_byte_range,
                node_data_fingerprint: self.node_data_fingerprint,
                subtree_hash: self.subtree_hash,
                dirty_flag: self.dirty_flag,
                unresolved_box_props: self.unresolved_box_props,
                ifc_id: self.ifc_id,
                text_style: self.text_style,
                line_style: self.line_style,
            },
        )
    }
}

/// How far [`LayoutTree::get_ifc_root_layout_index`] walks up looking for the
/// box that owns an inline descendant's layout. Inline nesting is shallow in
/// practice; the bound only stops a malformed tree from spinning.
const IFC_ANCESTOR_WALK_LIMIT: usize = 64;

/// A position in the LAYOUT tree — distinct from a DOM [`NodeId`] BY TYPE.
///
/// The layout tree interleaves anonymous boxes and splits during
/// construction, so layout indices and DOM indices diverge for any real DOM.
/// Conflating them (`node_id.index()` used as a layout index) froze CPU-path
/// scrolling once (`build_scroll_offset_map`) and is exactly the mistake this
/// newtype turns into a compile error: the ONLY sanctioned ways to obtain a
/// `LayoutNodeId` from a DOM node are [`LayoutTree::dom_to_layout`] and the
/// scroll-id tables. Solver-interior code that produces indices locally wraps
/// them with [`LayoutNodeId::new`] — an explicit, greppable assertion that
/// the value really is a layout index.
///
/// The raw `SoA` vectors (`nodes`, `warm`, `cold`, `children_arena`) stay
/// `usize`-indexed for interior arithmetic; the typed boundary is the
/// accessor surface (`get`/`warm`/`cold`/`get_content_size`/...), which is
/// what map-derived consumer code calls.
#[repr(transparent)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LayoutNodeId(pub usize);

impl LayoutNodeId {
    #[inline]
    #[must_use]
    pub const fn new(index: usize) -> Self {
        Self(index)
    }
    /// The raw vector index. Greppable by design: every `.index()` is a
    /// deliberate exit from the typed space.
    #[inline]
    #[must_use]
    pub const fn index(self) -> usize {
        self.0
    }
}

impl core::fmt::Display for LayoutNodeId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "L{}", self.0)
    }
}

/// The boxes of every DOM node: [`LayoutTree::dom_to_layout`].
///
/// A table indexed by the DOM node's index (DOM node ids are dense, `0..` the
/// DOM's node count). A node has no entry (`display: none`, a text run its
/// parent's line holds), ONE box - nearly every node - which lies in the table
/// itself, or a list of its own: several boxes (a list item and its
/// `::marker`, the parts of a split preview) in the order they were made.
///
/// It was a `BTreeMap<NodeId, Vec<LayoutNodeId>>`: one heap list per DOM node
/// and a tree node for every few of them, allocated by every reconciling pass
/// and freed with the tree of the pass before (A3-solver-25b). The methods
/// have the map's names and answer what the map answered - [`Self::get`] and
/// `boxes[&node]` the node's boxes as a slice, the iterators in node order -
/// with one difference: an iterator hands a key out by value (`NodeId`), the
/// table holds none to lend.
#[derive(Debug, Clone, Default)]
pub struct DomBoxes {
    /// Per DOM node index: the node's boxes.
    slots: Vec<DomBoxSlot>,
    /// The lists of the nodes that hold none or more than one box.
    lists: Vec<Vec<LayoutNodeId>>,
    /// How many nodes have an entry.
    len: usize,
}

/// One DOM node's entry in [`DomBoxes`].
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum DomBoxSlot {
    /// No entry for the node.
    Vacant,
    /// The node's one box.
    One(LayoutNodeId),
    /// The node's boxes are `DomBoxes::lists[n]`.
    Listed(u32),
}

impl DomBoxes {
    /// A table without an entry (and without an allocation).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            slots: Vec::new(),
            lists: Vec::new(),
            len: 0,
        }
    }

    /// Room for the entries of a DOM of `dom_nodes` nodes: the one allocation
    /// of a table whose nodes have a box each.
    pub fn reserve_nodes(&mut self, dom_nodes: usize) {
        self.slots
            .reserve(dom_nodes.saturating_sub(self.slots.len()));
    }

    /// The boxes of `node`, in the order they were made; `None` for a node
    /// without an entry.
    #[must_use]
    pub fn get(&self, node: &NodeId) -> Option<&[LayoutNodeId]> {
        match self.slots.get(node.index())? {
            DomBoxSlot::Vacant => None,
            DomBoxSlot::One(only) => Some(core::slice::from_ref(only)),
            DomBoxSlot::Listed(list) => self.lists.get(*list as usize).map(Vec::as_slice),
        }
    }

    /// Does `node` have an entry?
    #[must_use]
    pub fn contains_key(&self, node: &NodeId) -> bool {
        self.slots
            .get(node.index())
            .is_some_and(|slot| *slot != DomBoxSlot::Vacant)
    }

    /// How many nodes have an entry.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Has no node an entry?
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Adds `layout` to the boxes of `node`, behind the ones it has: the
    /// map's `entry(node).or_default().push(layout)`.
    pub fn push(&mut self, node: NodeId, layout: LayoutNodeId) {
        let index = node.index();
        if index >= self.slots.len() {
            self.slots.resize(index + 1, DomBoxSlot::Vacant);
        }
        let slot = self.slots[index];
        match slot {
            DomBoxSlot::Vacant => {
                self.slots[index] = DomBoxSlot::One(layout);
                self.len += 1;
            }
            DomBoxSlot::One(first) => {
                let list = self.new_list(vec![first, layout]);
                self.slots[index] = DomBoxSlot::Listed(list);
            }
            DomBoxSlot::Listed(list) => {
                if let Some(boxes) = self.lists.get_mut(list as usize) {
                    boxes.push(layout);
                }
            }
        }
    }

    /// Makes `boxes` the boxes of `node`, in place of the ones it has: the
    /// map's `insert`. An empty list is an entry too (`get` answers an empty
    /// slice for it).
    pub fn insert(&mut self, node: NodeId, boxes: Vec<LayoutNodeId>) {
        let index = node.index();
        if index >= self.slots.len() {
            self.slots.resize(index + 1, DomBoxSlot::Vacant);
        }
        let before = self.slots[index];
        let slot = if boxes.len() == 1 {
            DomBoxSlot::One(boxes[0])
        } else {
            match before {
                // The node's own list is written over. (A list no slot names
                // any more stays where it is: the others' numbers must hold.)
                DomBoxSlot::Listed(list) if (list as usize) < self.lists.len() => {
                    self.lists[list as usize] = boxes;
                    DomBoxSlot::Listed(list)
                }
                _ => DomBoxSlot::Listed(self.new_list(boxes)),
            }
        };
        self.slots[index] = slot;
        if before == DomBoxSlot::Vacant {
            self.len += 1;
        }
    }

    fn new_list(&mut self, boxes: Vec<LayoutNodeId>) -> u32 {
        let list = u32::try_from(self.lists.len()).unwrap_or(u32::MAX);
        self.lists.push(boxes);
        list
    }

    /// Every node with an entry and its boxes, in node order.
    #[must_use]
    pub const fn iter(&self) -> DomBoxesIter<'_> {
        DomBoxesIter {
            boxes: self,
            next: 0,
        }
    }

    /// Every node with an entry, in node order.
    pub fn keys(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.iter().map(|(node, _)| node)
    }

    /// The boxes of every node with an entry, in node order.
    pub fn values(&self) -> impl Iterator<Item = &[LayoutNodeId]> + '_ {
        self.iter().map(|(_, boxes)| boxes)
    }

    /// The entry of the highest node that has one.
    #[must_use]
    pub fn last_key_value(&self) -> Option<(NodeId, &[LayoutNodeId])> {
        (0..self.slots.len()).rev().find_map(|index| {
            let node = NodeId::new(index);
            self.get(&node).map(|boxes| (node, boxes))
        })
    }

    /// Approximate heap bytes of the table and its lists.
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        self.slots.capacity() * size_of::<DomBoxSlot>()
            + self.lists.capacity() * size_of::<Vec<LayoutNodeId>>()
            + self
                .lists
                .iter()
                .map(|list| list.capacity() * size_of::<LayoutNodeId>())
                .sum::<usize>()
    }

    /// How many lists the table allocated beside itself (one per node that
    /// holds none or more than one box): what a test reads.
    #[must_use]
    pub const fn list_count(&self) -> usize {
        self.lists.len()
    }

    /// How many nodes the table has room for without growing: what a test
    /// compares to see that building a tree did not regrow it.
    #[cfg(test)]
    pub(crate) fn slot_capacity(&self) -> usize {
        self.slots.capacity()
    }
}

/// [`DomBoxes::iter`].
#[derive(Debug, Clone)]
pub struct DomBoxesIter<'a> {
    boxes: &'a DomBoxes,
    next: usize,
}

impl<'a> Iterator for DomBoxesIter<'a> {
    type Item = (NodeId, &'a [LayoutNodeId]);

    fn next(&mut self) -> Option<Self::Item> {
        let table: &'a DomBoxes = self.boxes;
        while self.next < table.slots.len() {
            let node = NodeId::new(self.next);
            self.next += 1;
            if let Some(boxes) = table.get(&node) {
                return Some((node, boxes));
            }
        }
        None
    }
}

impl<'a> IntoIterator for &'a DomBoxes {
    type IntoIter = DomBoxesIter<'a>;
    type Item = (NodeId, &'a [LayoutNodeId]);

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl core::ops::Index<&NodeId> for DomBoxes {
    type Output = [LayoutNodeId];

    /// The boxes of `node`. Panics for a node without an entry, as the map did.
    fn index(&self, node: &NodeId) -> &[LayoutNodeId] {
        self.get(node).expect("the DOM node has no box")
    }
}

/// Two tables are equal when the same nodes have the same boxes in the same
/// order, however the lists are numbered.
impl PartialEq for DomBoxes {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && self.iter().eq(other.iter())
    }
}

impl FromIterator<(NodeId, Vec<LayoutNodeId>)> for DomBoxes {
    fn from_iter<I: IntoIterator<Item = (NodeId, Vec<LayoutNodeId>)>>(entries: I) -> Self {
        let mut boxes = Self::new();
        for (node, of_node) in entries {
            boxes.insert(node, of_node);
        }
        boxes
    }
}

impl From<BTreeMap<NodeId, Vec<LayoutNodeId>>> for DomBoxes {
    fn from(map: BTreeMap<NodeId, Vec<LayoutNodeId>>) -> Self {
        map.into_iter().collect()
    }
}

/// The complete layout tree structure.
///
/// Uses a struct-of-arrays (`SoA`) layout for cache performance:
/// - `nodes` (hot): accessed on every node in every layout pass
/// - `warm`: accessed during specific layout phases
/// - `cold`: construction / reconciliation only
#[derive(Debug, Clone)]
pub struct LayoutTree {
    /// Hot layout data — box props, parent, `used_size`, formatting context
    pub nodes: Vec<LayoutNodeHot>,
    /// Warm layout data — intrinsic sizes, baseline, inline layout, etc.
    pub warm: Vec<LayoutNodeWarm>,
    /// Cold layout data — dirty flags, fingerprints, reconciliation data
    pub cold: Vec<LayoutNodeCold>,
    /// Root node index
    pub root: usize,
    /// Mapping from DOM node IDs to layout node indices: a dense table
    /// ([`DomBoxes`]) with the lookups of the map it was.
    // No hash map: std HashMap's RandomState hasher needs an RNG seed that
    // isn't available in the remill-lifted wasm (no getrandom), so inserts
    // silently no-op there — dom_to_layout came back empty (node mapping lost,
    // get_node_size/position returned None → 0-rects). The table is
    // deterministic and needs no hasher (M12.7).
    pub dom_to_layout: DomBoxes,
    /// Flat arena holding all children indices contiguously.
    pub children_arena: Vec<usize>,
    /// Per-node (start, len) into `children_arena`. Indexed by node index.
    pub children_offsets: Vec<(u32, u32)>,
    /// Per-node bit: this node or any descendant establishes a shrink-to-fit
    /// (STF) context whose sizing algorithm reads children's intrinsic sizes
    /// (flex/grid/table/inline-block containers, floats, or abspos elements).
    ///
    /// If `subtree_needs_intrinsic[i]` is false AND no ancestor of `i` is STF
    /// either, the intrinsic sizing pass can skip the entire subtree — nothing
    /// will ever read those values. This is the static-DOM optimization from
    /// §58 Win #3 (the "safely re-enabled Fix C").
    ///
    /// Computed once at tree build time in `generate_layout_tree`. An empty
    /// vec means "assume every subtree needs intrinsics" (safe fallback for
    /// code paths that construct `LayoutTree` without going through the
    /// builder — currently none, but preserves the invariant for tests).
    pub subtree_needs_intrinsic: Vec<bool>,
}

/// Approximate per-field heap-byte breakdown of a [`LayoutTree`].
#[derive(Copy, Debug, Clone, Default)]
pub struct LayoutTreeMemoryReport {
    pub node_count: usize,
    pub hot_bytes: usize,
    pub warm_bytes: usize,
    pub warm_inline_layout_bytes: usize,
    /// Shaped clusters retained across the whole tree. A cluster is one
    /// grapheme, so on Latin text this is roughly the CHARACTER COUNT of
    /// everything laid out — the number that explains `warm.inline`.
    pub shaped_cluster_count: usize,
    /// Shaped glyphs retained. Differs from the cluster count only for
    /// ligatures and combining marks.
    pub shaped_glyph_count: usize,
    /// Bytes of per-cluster heap `String` (each cluster owns a copy of its
    /// own text). Called out separately because it is pure duplication of
    /// text the DOM already holds.
    pub shaped_cluster_text_bytes: usize,
    /// Distinct `Arc<StyleProperties>` allocations the retained glyphs point
    /// at, by pointer identity.
    ///
    /// A document has a handful of distinct text styles (body, headings,
    /// code), so a healthy number here is single digits no matter how many
    /// glyphs there are. A count that tracks the GLYPH count means the
    /// sharing predicate has silently stopped sharing — Stylo hit exactly
    /// this, ending up with 109k `ComputedValues` where 2,200 were expected
    /// because one pseudo-element rule defeated the predicate. At 248 B per
    /// `StyleProperties` that failure is invisible and expensive.
    pub distinct_glyph_style_arcs: usize,
    /// Paint-run cache (`CachedInlineLayout::glyph_runs`): heap bytes of the
    /// retained `Vec<SimpleGlyphRun>` lists, each distinct Arc counted once
    /// (a reused layout shares them). This is the store-time derivation that
    /// makes every paint a lookup — the retained cost of that trade.
    pub glyph_run_bytes: usize,
    /// Distinct `SimpleGlyphRun`s behind `glyph_run_bytes`.
    pub glyph_run_count: usize,
    /// Total `GlyphInstance`s retained across those runs (the 20 B/each bulk).
    pub glyph_instance_count: usize,
    pub warm_taffy_cache_bytes: usize,
    pub cold_bytes: usize,
    pub dom_to_layout_bytes: usize,
    pub children_arena_bytes: usize,
    pub children_offsets_bytes: usize,
}

impl LayoutTreeMemoryReport {
    #[must_use]
    pub const fn total_bytes(&self) -> usize {
        self.hot_bytes
            + self.warm_bytes
            + self.warm_inline_layout_bytes
            + self.glyph_run_bytes
            + self.warm_taffy_cache_bytes
            + self.cold_bytes
            + self.dom_to_layout_bytes
            + self.children_arena_bytes
            + self.children_offsets_bytes
    }
}

/// Iterator over a node's ancestor chain — see [`LayoutTree::ancestor_chain`].
///
/// Yields layout indices child-first (nearest ancestor first).
#[derive(Debug)]
pub struct AncestorChain<'a> {
    nodes: &'a [LayoutNodeHot],
    cursor: Option<usize>,
    budget: usize,
}

impl Iterator for AncestorChain<'_> {
    type Item = LayoutNodeId;

    fn next(&mut self) -> Option<Self::Item> {
        if self.budget == 0 {
            return None;
        }
        let idx = self.cursor?;
        self.budget -= 1;
        self.cursor = self.nodes.get(idx).and_then(|n| n.parent);
        Some(LayoutNodeId::new(idx))
    }
}

#[cfg(test)]
impl LayoutTree {
    /// One unsized box per DOM node of `styled_dom` at layout index = node
    /// index, parented like the DOM: the STRUCTURE a
    /// `solver3::scroll_chain::ScrollChain` walks, for unit fixtures that
    /// need no real layout (no font, no geometry - every `used_size` is
    /// `None`, no warm or cold data).
    pub(crate) fn mirroring_dom(styled_dom: &StyledDom) -> Self {
        let hierarchy = styled_dom.node_hierarchy.as_container();
        let count = styled_dom.node_data.as_container().len();
        let mut dom_to_layout = DomBoxes::new();
        dom_to_layout.reserve_nodes(count);
        let mut nodes: Vec<LayoutNodeHot> = Vec::with_capacity(count);
        for i in 0..count {
            let node = NodeId::new(i);
            dom_to_layout.push(node, LayoutNodeId::new(i));
            nodes.push(LayoutNodeHot {
                box_props: crate::solver3::geometry::PackedBoxProps::default(),
                dom_node_id: Some(node),
                used_size: None,
                formatting_context: FormattingContext::Block {
                    establishes_new_context: false,
                },
                parent: hierarchy
                    .get(node)
                    .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id)
                    .map(|p| p.index()),
            });
        }
        Self {
            nodes,
            warm: Vec::new(),
            cold: Vec::new(),
            root: 0,
            dom_to_layout,
            children_arena: Vec::new(),
            children_offsets: Vec::new(),
            subtree_needs_intrinsic: Vec::new(),
        }
    }
}

impl LayoutTree {
    /// Approximate heap bytes retained by this `LayoutTree`.
    #[must_use]
    pub fn memory_report(&self) -> LayoutTreeMemoryReport {
        let mut report = LayoutTreeMemoryReport {
            node_count: self.nodes.len(),
            hot_bytes: self.nodes.capacity() * size_of::<LayoutNodeHot>(),
            warm_bytes: self.warm.capacity() * size_of::<LayoutNodeWarm>(),
            cold_bytes: self.cold.capacity() * size_of::<LayoutNodeCold>(),
            children_arena_bytes: self.children_arena.capacity() * size_of::<usize>(),
            children_offsets_bytes: self.children_offsets.capacity() * size_of::<(u32, u32)>(),
            dom_to_layout_bytes: 0,
            warm_inline_layout_bytes: 0,
            shaped_cluster_count: 0,
            shaped_glyph_count: 0,
            shaped_cluster_text_bytes: 0,
            distinct_glyph_style_arcs: 0,
            glyph_run_bytes: 0,
            glyph_run_count: 0,
            glyph_instance_count: 0,
            warm_taffy_cache_bytes: 0,
        };
        // The table's slots, and the lists of the nodes with several boxes.
        report.dom_to_layout_bytes = self.dom_to_layout.heap_bytes();
        // Inline layout data lives behind Arc — count Arc heap-shares once
        // per node that has a cached layout. Counted conservatively.
        let mut text_arcs: alloc::collections::BTreeSet<usize> =
            alloc::collections::BTreeSet::new();
        let mut style_arcs: alloc::collections::BTreeSet<usize> =
            alloc::collections::BTreeSet::new();
        let mut run_arcs: alloc::collections::BTreeSet<usize> = alloc::collections::BTreeSet::new();
        for w in &self.warm {
            // The final layout and the min-/max-content measures kept beside it.
            let inline_layouts = w.inline_layout_result.as_deref().into_iter().chain(
                w.inline_measure_layouts
                    .as_deref()
                    .into_iter()
                    .flat_map(InlineMeasureLayouts::layouts),
            );
            for cached in inline_layouts {
                // The layout's own allocation (the final layout's Box, a
                // measure's slot in its box): `warm_bytes` above does NOT
                // include it. This also covers the INLINE
                // `Option<UnifiedConstraints>`.
                report.warm_inline_layout_bytes += size_of::<CachedInlineLayout>();
                // Heap Vecs hanging off the inline constraints.
                if let Some(c) = &cached.constraints {
                    report.warm_inline_layout_bytes += c.shape_boundaries.capacity()
                        * size_of::<crate::text3::cache::ShapeBoundary>()
                        + c.shape_exclusions.capacity()
                            * size_of::<crate::text3::cache::Exclusion>();
                }
                // The payload Arc: when it is a TextPayload wrapper, that
                // allocation holds two Arc CLONES of buffers counted
                // elsewhere — only its own header is new bytes. When it is
                // the layout Arc itself (flag-off), nothing new to count.
                if cached.payload.downcast_ref::<TextPayload>().is_some() {
                    report.warm_inline_layout_bytes += size_of::<TextPayload>();
                }
                // Paint-run cache — its own report line (see the field doc).
                // Distinct Arcs only: a reused layout clones the Arc.
                // Runs not made yet (a measure's no one painted) hold nothing.
                if run_arcs.insert(Arc::as_ptr(&cached.glyph_runs).cast::<u8>() as usize) {
                    let made = cached.glyph_runs.made_runs();
                    report.glyph_run_bytes += made.map_or(0, Vec::capacity)
                        * size_of::<crate::text3::glyphs::CompactGlyphRun>();
                    for run in made.into_iter().flatten() {
                        report.glyph_run_bytes += run.glyphs.retained_bytes()
                            + run.background_content.capacity()
                                * size_of::<azul_css::props::style::StyleBackgroundContent>();
                        report.glyph_run_count += 1;
                        report.glyph_instance_count += run.glyphs.len();
                    }
                }
                // Arc<UnifiedLayout> — count the UnifiedLayout header + its items.
                report.warm_inline_layout_bytes += size_of::<UnifiedLayout>();
                report.warm_inline_layout_bytes += cached.layout.items.capacity()
                    * size_of::<crate::text3::cache::PositionedItem>();
                // (d1): the retained dense view, when AZ_DENSE_TEXT keeps it.
                // Counted per-field so the sparse-vs-dense split is honest
                // during the reader migration (both alive = the transitional
                // cost; the sparse side retires at the end of (d)).
                if let Some(d) = &cached.dense {
                    use crate::text3::dense as dn;
                    report.warm_inline_layout_bytes += size_of::<dn::DenseText>()
                        + d.clusters.capacity() * size_of::<dn::ClusterCompact>()
                        + d.runs.capacity() * size_of::<dn::DenseRun>()
                        + d.lines.capacity() * size_of::<dn::LineRecord>()
                        + d.details.capacity() * size_of::<dn::ClusterDetail>()
                        + d.detail_glyphs.capacity() * size_of::<dn::DetailGlyph>();
                }
                // Glyphs and per-cluster text.
                //
                // ONLY the SPILLED glyphs are counted here. `glyphs` is a
                // `SmallVec<[ShapedGlyph; 1]>`, so its first element lives
                // INSIDE the ShapedCluster — which is already counted as part
                // of `PositionedItem` above. Multiplying `capacity()` (which
                // includes the inline slot) by `size_of::<ShapedGlyph>()`
                // double-counted one 96-byte glyph for EVERY cluster: on a
                // 31k-cluster document that inflated the report by ~3 MB, and
                // a memory report that over-reports sends the optimisation
                // work at the wrong target.
                for item in &cached.layout.items {
                    if let crate::text3::cache::ShapedItem::Cluster(c) = &item.item {
                        let spilled = c.glyphs.capacity().saturating_sub(1);
                        report.warm_inline_layout_bytes +=
                            spilled * size_of::<crate::text3::cache::ShapedGlyph>();
                        // 3c: per-cluster text is a SHARED Arc slice now —
                        // attribute each distinct source Arc's buffer ONCE.
                        if text_arcs.insert(Arc::as_ptr(&c.source_text).cast::<u8>() as usize) {
                            report.warm_inline_layout_bytes += c.source_text.len();
                            report.shaped_cluster_text_bytes += c.source_text.len();
                        }
                        report.shaped_cluster_count += 1;
                        report.shaped_glyph_count += c.glyphs.len();
                        style_arcs.insert(Arc::as_ptr(&c.style) as usize);
                    }
                }
            }
            // Taffy cache — each slot is an Option, ~50 B empty
            report.warm_taffy_cache_bytes += size_of::<TaffyCache>();
        }
        report.distinct_glyph_style_arcs = style_arcs.len();
        report
    }

    /// Returns the children of node `index` as a contiguous slice from the arena.
    #[inline]
    #[must_use]
    pub fn children(&self, index: usize) -> &[usize] {
        if let Some(&(start, len)) = self.children_offsets.get(index) {
            &self.children_arena[(start as usize)..((start as usize) + (len as usize))]
        } else {
            &[]
        }
    }

    /// Get hot layout data for a node (`box_props`, `dom_node_id`, `used_size`, etc.)
    #[inline]
    #[must_use]
    pub fn get(&self, index: LayoutNodeId) -> Option<&LayoutNodeHot> {
        self.nodes.get(index.index())
    }

    /// The left/top step from a node's BORDER box (what `calculated_positions`
    /// and `used_size` describe) to its CONTENT box (what inline layout, and
    /// therefore every caret/selection/hit-test coordinate, is measured in).
    ///
    /// THE single source of `padding.left + border.left` / `padding.top +
    /// border.top` for the pointer pipeline. The display-list builder already
    /// went through `BorderBoxRect::to_content_box` for painting; the two
    /// hit-test producers each open-coded (or, on the `WebRender` side, simply
    /// omitted) this term, which is exactly how they came to disagree.
    ///
    /// An unknown index yields [`ContentInset::ZERO`], matching the
    /// "unpadded, unbordered" default rather than skewing the point.
    #[inline]
    #[must_use]
    pub fn content_inset(&self, index: LayoutNodeId) -> ContentInset {
        self.get(index).map_or(ContentInset::ZERO, |node| {
            let bp = node.box_props.unpack();
            ContentInset::new(
                bp.padding.left + bp.border.left,
                bp.padding.top + bp.border.top,
            )
        })
    }

    /// THE ancestor walk: `index` (only when `inclusivity` says so) followed by
    /// every parent up to the root.
    ///
    /// Five separate hand-rolled versions of this loop used to exist, and each
    /// encoded "does this include the node itself?" in its starting value —
    /// `let mut cursor = Some(idx)` vs `let mut cur = node.parent`. That is
    /// invisible at the call site, which is how `accumulated_scroll_for_node`
    /// (self-inclusive) and [`node_rect_to_screen`] (ancestors-only) came to
    /// look like the same helper under two names, and how the auto-scroll
    /// timer ended up unable to target the caret's own scroll box. Taking
    /// [`Inclusivity`] as an argument forces every call site to say which it
    /// means.
    ///
    /// [`node_rect_to_screen`]: crate::headless::node_rect_to_screen
    ///
    /// The walk is bounded by `nodes.len()`: no acyclic path can be longer, so
    /// a malformed (cyclic) `parent` chain terminates instead of spinning,
    /// while a legitimately deep tree is never truncated.
    #[inline]
    #[must_use]
    pub fn ancestor_chain(
        &self,
        index: LayoutNodeId,
        inclusivity: Inclusivity,
    ) -> AncestorChain<'_> {
        let start = if inclusivity.includes_self() {
            Some(index.index())
        } else {
            self.nodes.get(index.index()).and_then(|n| n.parent)
        };
        AncestorChain {
            nodes: &self.nodes,
            cursor: start,
            budget: self.nodes.len(),
        }
    }

    /// Get mutable hot layout data for a node.
    #[inline]
    pub fn get_mut(&mut self, index: LayoutNodeId) -> Option<&mut LayoutNodeHot> {
        self.nodes.get_mut(index.index())
    }

    /// Get warm layout data for a node (`intrinsic_sizes`, baseline, `inline_layout`, etc.)
    #[inline]
    #[must_use]
    pub fn warm(&self, index: LayoutNodeId) -> Option<&LayoutNodeWarm> {
        self.warm.get(index.index())
    }

    /// Get mutable warm layout data for a node.
    #[inline]
    pub fn warm_mut(&mut self, index: LayoutNodeId) -> Option<&mut LayoutNodeWarm> {
        self.warm.get_mut(index.index())
    }

    /// Get cold layout data for a node (`dirty_flag`, `subtree_hash`, fingerprint, etc.)
    #[inline]
    #[must_use]
    pub fn cold(&self, index: LayoutNodeId) -> Option<&LayoutNodeCold> {
        self.cold.get(index.index())
    }

    /// Get mutable cold layout data for a node.
    #[inline]
    pub fn cold_mut(&mut self, index: LayoutNodeId) -> Option<&mut LayoutNodeCold> {
        self.cold.get_mut(index.index())
    }

    fn root_node(&self) -> &LayoutNodeHot {
        &self.nodes[self.root]
    }

    /// Reconstruct a full `LayoutNode` from the split hot/warm/cold arrays.
    ///
    /// Used when passing node data to `LayoutTreeBuilder::clone_node_from_old()`.
    #[must_use]
    pub fn get_full_node(&self, index: usize) -> Option<LayoutNode> {
        self.full_node(index, true)
    }

    /// [`Self::get_full_node`] with no children listed: the node as
    /// [`LayoutTreeBuilder::adopt_node_from_old`] takes it, which gives it
    /// the children the new tree has and would drop the copied list.
    #[must_use]
    pub fn get_full_node_without_children(&self, index: usize) -> Option<LayoutNode> {
        self.full_node(index, false)
    }

    /// The node at `index` put together from the hot / warm / cold arrays,
    /// with its children listed (`with_children`) or with none.
    fn full_node(&self, index: usize, with_children: bool) -> Option<LayoutNode> {
        let hot = self.nodes.get(index)?;
        let warm = self.warm.get(index).cloned().unwrap_or_default();
        let cold = self.cold.get(index).cloned().unwrap_or_default();
        let children = if with_children {
            self.children(index).to_vec()
        } else {
            Vec::new()
        };
        Some(LayoutNode {
            box_props: hot.box_props.unpack(),
            dom_node_id: hot.dom_node_id,
            children,
            used_size: hot.used_size,
            formatting_context: hot.formatting_context,
            parent: hot.parent,
            intrinsic_sizes: warm.intrinsic_sizes,
            baseline: warm.baseline,
            inline_layout_result: warm.inline_layout_result,
            inline_measure_layouts: warm.inline_measure_layouts,
            inline_content_cache: warm.inline_content_cache,
            scrollbar_info: warm.scrollbar_info,
            relative_position: warm.relative_position,
            overflow_content_size: warm.overflow_content_size,
            taffy_cache: warm.taffy_cache,
            measured_content_sizes: warm.measured_content_sizes,
            computed_style: warm.computed_style,
            pseudo_element: warm.pseudo_element,
            escaped_top_margin: warm.escaped_top_margin,
            escaped_bottom_margin: warm.escaped_bottom_margin,
            parent_formatting_context: warm.parent_formatting_context,
            ifc_membership: warm.ifc_membership,
            containing_block_index: warm.containing_block_index,
            anonymous_type: cold.anonymous_type,
            preview_byte_range: cold.preview_byte_range,
            node_data_fingerprint: cold.node_data_fingerprint,
            subtree_hash: cold.subtree_hash,
            dirty_flag: cold.dirty_flag,
            unresolved_box_props: cold.unresolved_box_props,
            ifc_id: cold.ifc_id,
            text_style: cold.text_style,
            line_style: cold.line_style,
        })
    }

    /// Forgets the text styles ([`TextStyleKey`]) of `node_index` and every
    /// node below it: a pass that restyled them without a reconcile (a frame
    /// of a tween, a resize under `vw` fonts) may have laid their text out
    /// with another style, so the next restyle above them rebuilds it.
    pub(crate) fn forget_text_styles_below(&mut self, node_index: usize) {
        let mut stack = alloc::vec![node_index];
        while let Some(idx) = stack.pop() {
            if let Some(cold) = self.cold.get_mut(idx) {
                cold.text_style = None;
            }
            stack.extend_from_slice(self.children(idx));
        }
    }

    /// Reads the margins, borders, paddings and layout style of the box
    /// `node_index` from the cascade again, as a box built fresh gets them.
    /// The retained tree of a pass that skips the reconcile (a frame of a
    /// layout-property tween) still holds what the OLD cascade said; the
    /// boxes its css dirt names are restyled with this before they are laid
    /// out, or an animated margin would not move.
    pub(crate) fn restyle_node(
        &mut self,
        styled_dom: &StyledDom,
        node_index: usize,
        debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
        viewport_size: LogicalSize,
    ) {
        let Some((dom_id, is_root)) = self
            .nodes
            .get(node_index)
            .and_then(|n| Some((n.dom_node_id?, n.parent.is_none())))
        else {
            return;
        };
        // An anonymous box or a pseudo element shares its DOM node with
        // another box; only the element's own box is restyled here.
        if self
            .warm
            .get(node_index)
            .is_some_and(|w| w.pseudo_element.is_some())
        {
            return;
        }
        let collected = collect_box_props(styled_dom, dom_id, debug_messages, viewport_size);
        if let Some(hot) = self.nodes.get_mut(node_index) {
            hot.box_props = crate::solver3::geometry::PackedBoxProps::pack(&collected.resolved);
        }
        if let Some(cold) = self.cold.get_mut(node_index) {
            cold.unresolved_box_props = collected.unresolved;
        }
        if let Some(warm) = self.warm.get_mut(node_index) {
            let mut style = compute_layout_style(styled_dom, dom_id);
            if is_root {
                // The viewport's overflow, as `create_node_from_dom` reads it.
                use azul_css::props::layout::LayoutOverflow;
                if style.overflow_x == LayoutOverflow::Visible {
                    style.overflow_x = LayoutOverflow::Auto;
                } else if style.overflow_x == LayoutOverflow::Clip {
                    style.overflow_x = LayoutOverflow::Hidden;
                }
                if style.overflow_y == LayoutOverflow::Visible {
                    style.overflow_y = LayoutOverflow::Auto;
                } else if style.overflow_y == LayoutOverflow::Clip {
                    style.overflow_y = LayoutOverflow::Hidden;
                }
            }
            warm.computed_style = style;
        }
    }

    /// Re-resolve box properties for a node with the actual containing block size.
    pub(crate) fn resolve_box_props(
        &mut self,
        node_index: usize,
        containing_block: LogicalSize,
        viewport_size: LogicalSize,
        element_font_size: f32,
        root_font_size: f32,
    ) {
        let params = crate::solver3::geometry::ResolutionParams {
            containing_block,
            viewport_size,
            element_font_size,
            root_font_size,
        };
        if let (Some(hot), Some(cold)) = (self.nodes.get_mut(node_index), self.cold.get(node_index))
        {
            hot.box_props = crate::solver3::geometry::PackedBoxProps::pack(
                &cold.unresolved_box_props.resolve(&params),
            );
        }
    }

    /// Marks a node and its ancestors as dirty with the given flag.
    pub fn mark_dirty(&mut self, start_index: usize, flag: DirtyFlag) {
        if flag == DirtyFlag::None {
            return;
        }

        let mut current_index = Some(start_index);
        while let Some(index) = current_index {
            let Some(cold) = self.cold.get_mut(index) else {
                break;
            };
            if cold.dirty_flag >= flag {
                break;
            }
            cold.dirty_flag = flag;
            current_index = self.nodes.get(index).and_then(|n| n.parent);
        }
    }

    /// Marks a node and its entire subtree of descendants with the given dirty flag.
    fn mark_subtree_dirty(&mut self, start_index: usize, flag: DirtyFlag) {
        if flag == DirtyFlag::None {
            return;
        }

        let mut stack = vec![start_index];
        while let Some(index) = stack.pop() {
            let children = self.children(index).to_vec();
            if let Some(cold) = self.cold.get_mut(index) {
                if cold.dirty_flag < flag {
                    cold.dirty_flag = flag;
                }
                stack.extend_from_slice(&children);
            }
        }
    }

    /// Resets the dirty flags of all nodes in the tree to `None` after layout is complete.
    fn clear_all_dirty_flags(&mut self) {
        for cold in &mut self.cold {
            cold.dirty_flag = DirtyFlag::None;
        }
    }

    /// Get inline layout for a node, navigating through IFC membership if needed.
    /// (d4) The dense view for a node, resolved through the SAME IFC
    /// membership walk as [`Self::get_inline_layout_for_node`]. `None`
    /// when no dense view is retained (flag off) or the node has no IFC.
    #[must_use]
    pub fn get_dense_for_node(
        &self,
        layout_index: usize,
    ) -> Option<&Arc<crate::text3::dense::DenseText>> {
        let warm = self.warm.get(layout_index)?;
        if let Some(cached) = &warm.inline_layout_result {
            return cached.dense.as_ref();
        }
        if let Some(ifc_membership) = &warm.ifc_membership {
            let ifc_root_warm = self.warm.get(ifc_membership.ifc_root_layout_index)?;
            if let Some(cached) = &ifc_root_warm.inline_layout_result {
                return cached.dense.as_ref();
            }
        }
        None
    }

    /// (d6h) The stored inline layout for a node, MATERIALIZED when it
    /// is the retirement sentinel: dense expands (exact by the d6h
    /// expansion gate) into a transient copy for geometry readers —
    /// the caret and selection painters. Flag-off / verify / non-pure
    /// layouts return the stored Arc untouched.
    #[must_use]
    pub fn materialized_inline_layout_for_node(
        &self,
        layout_index: usize,
    ) -> Option<Arc<UnifiedLayout>> {
        let warm = self.warm(LayoutNodeId::new(layout_index))?;
        let cached = warm.inline_layout_result.as_ref()?;
        if cached.layout.items.is_empty() {
            if let Some(d) = cached.dense.as_deref() {
                if !d.clusters.is_empty() {
                    return Some(Arc::new(UnifiedLayout {
                        items: d.to_unified_items(),
                        overflow: cached.overflow.clone(),
                    }));
                }
            }
        }
        Some(cached.layout.clone())
    }

    #[must_use]
    /// The node's CACHED inline layout - both representations - walking IFC
    /// membership exactly as [`Self::get_inline_layout_for_node`] does.
    ///
    /// That sibling hands back only the SPARSE `UnifiedLayout`, which under
    /// the default dense path is the shared empty retirement sentinel. A
    /// caller that needs actual clusters has to materialise from the dense
    /// side, and it cannot do that without the cache entry itself.
    pub fn get_cached_inline_layout_for_node(
        &self,
        layout_index: usize,
    ) -> Option<&CachedInlineLayout> {
        let warm = self.warm.get(layout_index)?;
        if let Some(cached) = &warm.inline_layout_result {
            return Some(cached);
        }
        let ifc_membership = warm.ifc_membership.as_ref()?;
        let ifc_root_warm = self.warm.get(ifc_membership.ifc_root_layout_index)?;
        ifc_root_warm.inline_layout_result.as_deref()
    }

    #[must_use]
    pub fn get_inline_layout_for_node(&self, layout_index: usize) -> Option<&Arc<UnifiedLayout>> {
        let warm = self.warm.get(layout_index)?;

        // First, check if this node has its own inline_layout_result (it's an IFC root)
        if let Some(cached) = &warm.inline_layout_result {
            return Some(cached.get_layout());
        }

        // For text nodes, check if they have ifc_membership pointing to the IFC root
        if let Some(ifc_membership) = &warm.ifc_membership {
            let ifc_root_warm = self.warm.get(ifc_membership.ifc_root_layout_index)?;
            if let Some(cached) = &ifc_root_warm.inline_layout_result {
                return Some(cached.get_layout());
            }
        }

        None
    }

    /// Return the layout index of the IFC root that owns `layout_index`'s inline content.
    /// If the node IS an IFC root (has its own `inline_layout_result`) or has no
    /// `ifc_membership`, returns `layout_index` unchanged. Inline text nodes never get
    /// their own box position (it stays the `f32::MIN` sentinel) — their geometry lives
    /// in the IFC root's content box, so selection/inline painting must anchor to the
    /// IFC root's position, not the text node's. See `get_inline_layout_for_node`.
    #[must_use]
    pub fn get_ifc_root_layout_index(&self, layout_index: usize) -> usize {
        if let Some(warm) = self.warm.get(layout_index) {
            if warm.inline_layout_result.is_none() {
                if let Some(ifc_membership) = &warm.ifc_membership {
                    return ifc_membership.ifc_root_layout_index;
                }
                // No membership recorded. `ifc_membership` is only ever
                // assigned to text nodes the IFC root's own walk collected
                // directly; `collect_inline_span_recursive` assigns none, so
                // anything under a `<span>` carries nothing and ownership used
                // to resolve to the text node ITSELF. That is why the caret in
                // `p > span > text` was never painted, and why keyboard focus
                // into any editable containing a span produced a session whose
                // caret never appeared.
                //
                // The nearest ancestor that OWNS inline layout is the IFC root
                // by definition, so walk up to it. Nodes outside any IFC have
                // no such ancestor and fall through to the identity below.
                let mut cursor = layout_index;
                for _ in 0..IFC_ANCESTOR_WALK_LIMIT {
                    let Some(parent) = self.nodes.get(cursor).and_then(|n| n.parent) else {
                        break;
                    };
                    match self.warm.get(parent) {
                        Some(w) if w.inline_layout_result.is_some() => return parent,
                        Some(_) => cursor = parent,
                        None => break,
                    }
                }
            }
        }
        layout_index
    }

    /// The IFC root whose inline layout holds `layout_index`'s content - THE
    /// ownership rule every text-block resolution goes through
    /// ([`Self::text_block_at`], `LayoutWindow::text_block_of`):
    ///
    /// - the node itself, when it owns an inline layout (a paragraph, a list item, an
    ///   `inline-block`, an anonymous block box);
    /// - else its recorded IFC membership (a text node the root collected directly);
    /// - else, for an INLINE-level box (text under a `<span>`, the `<b>` itself), the nearest
    ///   layout ancestor that owns an inline layout. The walk only passes through inline-level
    ///   boxes: a block, an inline-block or a flex item is never part of an ancestor's inline
    ///   content, so it answers `None` instead of borrowing the ancestor's.
    ///
    /// `None` also for a block container that owns no inline layout of its own -
    /// an editing host whose text sits in paragraphs - and for anything outside
    /// an IFC.
    #[must_use]
    pub fn owning_ifc_root(&self, layout_index: usize) -> Option<usize> {
        let owns_ifc = |i: usize| {
            self.warm
                .get(i)
                .is_some_and(|w| w.inline_layout_result.is_some())
        };
        if owns_ifc(layout_index) {
            return Some(layout_index);
        }
        let member_of = self
            .warm
            .get(layout_index)
            .and_then(|w| w.ifc_membership.as_ref())
            .map(|m| m.ifc_root_layout_index);
        if let Some(root) = member_of.filter(|&root| owns_ifc(root)) {
            return Some(root);
        }
        let mut cursor = layout_index;
        for _ in 0..IFC_ANCESTOR_WALK_LIMIT {
            let node = self.nodes.get(cursor)?;
            if !matches!(node.formatting_context, FormattingContext::Inline) {
                return None;
            }
            let parent = node.parent?;
            if owns_ifc(parent) {
                return Some(parent);
            }
            cursor = parent;
        }
        None
    }

    /// How the text block whose IFC root is at `ifc_root` is NAMED: its
    /// element, or - for an anonymous block box, which has none - the element
    /// holding it and the first DOM node inside it. `None` when `ifc_root`
    /// owns no inline layout, or is a pseudo-element's box.
    #[must_use]
    pub fn text_block_key_at(&self, ifc_root: usize) -> Option<azul_core::selection::TextBlockKey> {
        use azul_core::selection::TextBlockKey;

        let warm = self.warm.get(ifc_root)?;
        if warm.inline_layout_result.is_none() || warm.pseudo_element.is_some() {
            return None;
        }
        if let Some(element) = self.nodes.get(ifc_root)?.dom_node_id {
            return Some(TextBlockKey::Element(element));
        }
        let parent = self
            .ancestor_chain(LayoutNodeId::new(ifc_root), Inclusivity::AncestorsOnly)
            .find_map(|i| self.nodes.get(i.index()).and_then(|n| n.dom_node_id))?;
        let first_child = self.first_dom_node_below(ifc_root)?;
        Some(TextBlockKey::Anonymous {
            parent,
            first_child,
        })
    }

    /// THE place a [`TextBlock`](azul_core::selection::TextBlock) is minted:
    /// the text block of `dom` whose IFC root is at `ifc_root`
    /// ([`Self::text_block_key_at`]).
    #[must_use]
    pub fn text_block_at(
        &self,
        dom: azul_core::dom::DomId,
        ifc_root: usize,
    ) -> Option<azul_core::selection::TextBlock> {
        self.text_block_key_at(ifc_root)
            .map(|key| azul_core::selection::TextBlock::from_resolved(dom, key))
    }

    /// The layout index of the IFC root of the text block named `key` - the
    /// inverse of [`Self::text_block_key_at`]. `None` when this tree has no
    /// such block (it was unmounted, or is not laid out yet).
    #[must_use]
    pub fn text_block_root(&self, key: azul_core::selection::TextBlockKey) -> Option<usize> {
        use azul_core::selection::TextBlockKey;

        match key {
            TextBlockKey::Element(element) => self
                .dom_to_layout
                .get(&element)?
                .iter()
                .map(|idx| idx.index())
                .find(|&idx| self.text_block_key_at(idx) == Some(key)),
            // The first node of an anonymous block's run is a DIRECT child of
            // the block's box: the run's nodes are what the box was built from.
            TextBlockKey::Anonymous { first_child, .. } => {
                self.dom_to_layout.get(&first_child)?.iter().find_map(|idx| {
                    let parent = self.nodes.get(idx.index())?.parent?;
                    (self.text_block_key_at(parent) == Some(key)).then_some(parent)
                })
            }
        }
    }

    /// The first DOM node strictly below `index` in pre-order, skipping
    /// pseudo-element boxes (a `::marker` names its list item, not content).
    fn first_dom_node_below(&self, index: usize) -> Option<NodeId> {
        let mut stack: Vec<usize> = self.children(index).iter().rev().copied().collect();
        let mut budget = self.nodes.len();
        while let Some(i) = stack.pop() {
            if budget == 0 {
                return None;
            }
            budget -= 1;
            let is_pseudo = self.warm.get(i).is_some_and(|w| w.pseudo_element.is_some());
            if !is_pseudo {
                if let Some(n) = self.nodes.get(i).and_then(|n| n.dom_node_id) {
                    return Some(n);
                }
            }
            stack.extend(self.children(i).iter().rev().copied());
        }
        None
    }

    /// Get the content size of a node (for scrollbar calculations).
    #[must_use]
    pub fn get_content_size(&self, index: LayoutNodeId) -> LogicalSize {
        let Some(warm) = self.warm.get(index.index()) else {
            return LogicalSize::default();
        };

        if let Some(content_size) = warm.overflow_content_size {
            return content_size;
        }

        let Some(hot) = self.nodes.get(index.index()) else {
            return LogicalSize::default();
        };

        let mut content_size = hot.used_size.unwrap_or_default();

        if let Some(ref cached_layout) = warm.inline_layout_result {
            let text_layout = &cached_layout.layout;
            let mut max_x: f32 = 0.0;
            let mut max_y: f32 = 0.0;
            for positioned_item in &text_layout.items {
                let item_bounds = positioned_item.item.bounds();
                max_x = max_x.max(positioned_item.position.x + item_bounds.width);
                max_y = max_y.max(positioned_item.position.y + item_bounds.height);
            }
            content_size.width = content_size.width.max(max_x);
            content_size.height = content_size.height.max(max_y);
        }

        content_size
    }

    /// What a scroll container's bar has to reach: its content, and - for
    /// the VIEWPORT's scroller (`is_viewport`, see
    /// [`crate::solver3::scrollbar::is_viewport_scroller`]) - the root's
    /// margin box as well ([`crate::solver3::scrollbar::viewport_scroll_extent`]).
    ///
    /// Any other scroll container's extent is measured in its PADDING box,
    /// the box its scrollport is (CSS Overflow 3 §2.2): its in-flow
    /// children's margin boxes and its END padding after them
    /// ([`Self::in_flow_scrollable_extent`]). The content size alone is a
    /// content-box extent in most formatting contexts, and measured against
    /// the padding box it fell `padding-top + padding-bottom` short - a
    /// scroll box could never be scrolled far enough to show its own bottom
    /// padding, and a flex item's bottom margin was missing on top of that.
    ///
    /// A pure function of THIS layout. The painted thumb used to read the
    /// extent the `ScrollManager` held instead, which is what the PREVIOUS
    /// layout published - or nothing, on a window's first pass - so a
    /// relayout and a fresh window of the same size painted two different
    /// thumbs. Registration, painting and the GPU thumb offset all read this.
    #[must_use]
    pub fn scroll_extent(&self, index: LayoutNodeId, is_viewport: bool) -> LogicalSize {
        let content = self.get_content_size(index);
        if !is_viewport {
            let Some(flow) = self.in_flow_scrollable_extent(index) else {
                return content;
            };
            // What reaches out of a child has the leading padding before it and none after it.
            let padding = self
                .get(index)
                .map_or_default(|node| node.box_props.unpack().padding);
            return LogicalSize {
                width: flow.width.max(padding.left + content.width),
                height: flow.height.max(padding.top + content.height),
            };
        }
        self.nodes.get(index.index()).map_or(content, |node| {
            crate::solver3::scrollbar::viewport_scroll_extent(
                content,
                node.used_size.unwrap_or_default(),
                &node.box_props.unpack().margin,
            )
        })
    }

    /// The part of a scroll container's scrollable overflow its in-flow BOX
    /// children span, in its PADDING box (CSS Overflow 3 §2.2): every child's
    /// margin box, offset by the container's leading padding, and the
    /// container's inline-end and block-end padding after the furthest one.
    ///
    /// `None` for a box without laid-out in-flow box children, and for an
    /// inline formatting context root: its extent is its TEXT's
    /// ([`Self::get_content_size`]), and a text field's scroll range is
    /// sized by the caret reveal's own rule (`CARET_SCROLL_GUTTER_PX`).
    /// Out-of-flow children are left out: their boxes are no in-flow
    /// content, so no end padding follows them.
    fn in_flow_scrollable_extent(&self, index: LayoutNodeId) -> Option<LogicalSize> {
        let i = index.index();
        let node = self.nodes.get(i)?;
        if self
            .warm
            .get(i)
            .is_some_and(|w| w.inline_layout_result.is_some())
        {
            return None;
        }
        let mut right: Option<f32> = None;
        let mut bottom: Option<f32> = None;
        for &child in self.children(i) {
            let (Some(hot), Some(warm)) = (self.nodes.get(child), self.warm.get(child)) else {
                continue;
            };
            if matches!(
                warm.computed_style.position,
                LayoutPosition::Absolute | LayoutPosition::Fixed
            ) {
                continue;
            }
            let (Some(pos), Some(size)) = (warm.relative_position, hot.used_size) else {
                continue;
            };
            let margin = hot.box_props.unpack().margin;
            let child_right = pos.x + size.width + margin.right;
            let child_bottom = pos.y + size.height + margin.bottom;
            right = Some(right.map_or(child_right, |r| r.max(child_right)));
            bottom = Some(bottom.map_or(child_bottom, |b| b.max(child_bottom)));
        }
        let (right, bottom) = (right?, bottom?);
        let padding = node.box_props.unpack().padding;
        Some(LogicalSize {
            width: (padding.left + right + padding.right).max(0.0),
            height: (padding.top + bottom + padding.bottom).max(0.0),
        })
    }
}

/// Generate layout tree from styled DOM with proper anonymous box generation
/// # Errors
///
/// Returns a `LayoutError` if the layout tree cannot be built.
pub fn generate_layout_tree<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
) -> Result<LayoutTree> {
    let _flows = crate::solver3::regions::NamedFlowScope::enter(ctx.styled_dom);
    let mut builder = LayoutTreeBuilder::new(ctx.viewport_size);
    let root_id = ctx
        .styled_dom
        .root
        .into_crate_internal()
        .unwrap_or(NodeId::ZERO);
    let root_index = builder.process_node(ctx.styled_dom, root_id, None, ctx.debug_messages)?;
    builder.apply_split_previews(ctx.content_overlay, ctx.styled_dom);
    let mut layout_tree = builder.build(root_index);

    // Pre-compute the STF (shrink-to-fit) subtree bitmap. This is static-DOM
    // information: whether a subtree establishes any shrink-to-fit context
    // depends only on the DOM structure + formatting context, both of which
    // are frozen from here until the next layout-tree rebuild. The intrinsic
    // sizing pass reads this to skip subtrees whose intrinsics are never
    // consumed (§58 Win #3).
    layout_tree.subtree_needs_intrinsic =
        compute_subtree_needs_intrinsic(ctx.styled_dom, &layout_tree);

    debug_log!(
        ctx,
        "Generated layout tree with {} nodes (incl. anonymous)",
        layout_tree.nodes.len()
    );

    Ok(layout_tree)
}

/// Returns true if `(dom_node_id, fc)` establishes a formatting context whose
/// sizing algorithm reads children's intrinsic sizes. Covers:
/// - flex containers (flex item sizing uses child min/max-content),
/// - grid containers (grid-track sizing likewise),
/// - tables and table cells,
/// - inline-block (its own width may be shrink-to-fit),
/// - floats and abspos elements (their `auto` width resolves to shrink-to-fit).
///
/// A `FormattingContext::Block` with a definite CSS width is NOT shrink-to-fit —
/// its inner layout gets the width top-down, so descendant intrinsics don't
/// feed back up. That's the path Fix C short-circuits.
pub(crate) fn is_shrink_to_fit_context(
    styled_dom: &StyledDom,
    dom_node_id: Option<NodeId>,
    fc: FormattingContext,
) -> bool {
    use azul_css::props::layout::{LayoutFloat, LayoutPosition};

    use crate::solver3::{
        getters::{get_float, MultiValue},
        positioning::get_position_type,
    };

    match fc {
        FormattingContext::Flex
        | FormattingContext::Grid
        | FormattingContext::Table
        | FormattingContext::InlineBlock => return true,
        _ => {}
    }
    let Some(dom_id) = dom_node_id else {
        return false;
    };
    let node_state = &styled_dom.styled_nodes.as_container()[dom_id].styled_node_state;
    let float_val = match get_float(styled_dom, dom_id, node_state) {
        MultiValue::Exact(v) => v,
        _ => LayoutFloat::None,
    };
    if float_val != LayoutFloat::None {
        return true;
    }
    let pos = get_position_type(styled_dom, Some(dom_id));
    if pos == LayoutPosition::Absolute || pos == LayoutPosition::Fixed {
        // Abspos only becomes shrink-to-fit when width is `auto`.
        // Being conservative: treat as STF whenever abspos so we still
        // compute intrinsics for the auto-width case. Misses no work.
        return true;
    }
    // A box sized by an intrinsic-size keyword (`width: min-content /
    // max-content / fit-content`, css-sizing-3 3.2) reads its own min- and
    // max-content: without them the static-DOM short-circuit of the
    // intrinsic pass handed it zeros.
    matches!(
        get_css_width(styled_dom, dom_id, node_state),
        MultiValue::Exact(
            azul_css::props::layout::LayoutWidth::MinContent
                | azul_css::props::layout::LayoutWidth::MaxContent
                | azul_css::props::layout::LayoutWidth::FitContent(_)
        )
    )
}

/// Per-node bitmap of "this node or any descendant establishes a shrink-to-fit
/// context." Post-order walk: `out[i] = self_stf(i) || any(out[child_of_i])`.
/// Layout tree nodes are built top-down (pre-order), so iterating from the end
/// visits children before parents.
fn compute_subtree_needs_intrinsic(styled_dom: &StyledDom, tree: &LayoutTree) -> Vec<bool> {
    let n = tree.nodes.len();
    let mut out = vec![false; n];
    for idx in (0..n).rev() {
        let hot = &tree.nodes[idx];
        let self_stf =
            is_shrink_to_fit_context(styled_dom, hot.dom_node_id, hot.formatting_context);
        let mut any = self_stf;
        if !any {
            for &child in tree.children(idx) {
                if out.get(child).copied().unwrap_or(false) {
                    any = true;
                    break;
                }
            }
        }
        out[idx] = any;
    }
    out
}

/// How many node fingerprints [`LayoutTreeBuilder::create_node_from_dom`]
/// computed itself on this thread (`audit_tests::a3_solver`: none for the nodes
/// the reconcile creates, which hands over the one it computed).
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static BUILDER_FINGERPRINTS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// How many old nodes [`LayoutTreeBuilder::clone_node_from_old`] cloned on this
/// thread (`audit_tests::a3_solver::ifc`: none once the reconcile hands its
/// copy of a clean node over with [`LayoutTreeBuilder::adopt_node_from_old`]).
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static BUILDER_NODE_CLONES: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// Incrementally builds a [`LayoutTree`] from a [`StyledDom`].
///
/// Usage: create via [`LayoutTreeBuilder::new`], call [`process_node`](Self::process_node)
/// on the root DOM node, then call [`build`](Self::build) to produce the final
/// SoA-split `LayoutTree`. During `process_node`, anonymous boxes are generated
/// as required by CSS 2.2 §9.2.1.1 (inline wrappers) and §17.2.1 (table fixup).
#[derive(Debug)]
pub struct LayoutTreeBuilder {
    nodes: Vec<LayoutNode>,
    /// As [`LayoutTree::dom_to_layout`] has it, so that `build` hands the
    /// table over as it is (it made a second map from this one, entry by
    /// entry: A3-solver-25).
    dom_to_layout: DomBoxes,
    viewport_size: LogicalSize,
}

impl LayoutTreeBuilder {
    #[must_use]
    pub const fn new(viewport_size: LogicalSize) -> Self {
        Self {
            nodes: Vec::new(),
            dom_to_layout: DomBoxes::new(),
            viewport_size,
        }
    }

    #[must_use]
    pub fn get(&self, index: usize) -> Option<&LayoutNode> {
        self.nodes.get(index)
    }

    pub fn get_mut(&mut self, index: usize) -> Option<&mut LayoutNode> {
        self.nodes.get_mut(index)
    }

    // +spec:display-property:2188b7 - builds box tree: each element's principal box is child of
    // nearest ancestor's principal box, with anonymous boxes for tables/inline wrapping
    /// Main entry point for recursively building the layout tree.
    /// This function dispatches to specialized handlers based on the node's
    /// `display` property to correctly generate anonymous boxes.
    #[allow(clippy::too_many_lines, clippy::cognitive_complexity)] // large but cohesive:
                                                                   // single-purpose
                                                                   // layout/render/parse routine
                                                                   // (one branch per case)
    fn process_node(
        &mut self,
        styled_dom: &StyledDom,
        dom_id: NodeId,
        parent_idx: Option<usize>,
        debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
    ) -> Result<usize> {
        let node_data = &styled_dom.node_data.as_container()[dom_id];
        let node_idx = self.create_node_from_dom(styled_dom, dom_id, parent_idx, debug_messages);
        let raw_display = get_display_type(styled_dom, dom_id);

        // +spec:display-property:042f56 - replaced elements with layout-internal display use inline
        // CSS Display 3 §2.4: "When the display property of a replaced element computes to
        // one of the layout-internal values, it is handled as having a used value of inline."
        let raw_display = if raw_display.is_layout_internal() && is_replaced_element(node_data) {
            LayoutDisplay::Inline
        } else {
            raw_display
        };

        // +spec:display-property:0b40af - display/position/float interaction per CSS 2.2 §9.7
        // +spec:display-property:ba53ba - float!=none or position!=static causes display to
        // blockify +spec:positioning:69468c - absolute/fixed blockifies the box, float
        // computes to none +spec:table-layout:cfc60a - CSS 2.2 §9.7: display/position/float
        // interaction Blockification rules (CSS Display 3 §2.7 / §2.8):
        // 1. Root element → blockify
        // 2. position:absolute or position:fixed → float computes to 'none', blockify
        // 3. float is not 'none' → blockify
        // 4. Flex/Grid children → blockify
        let node_position = self
            .nodes
            .get(node_idx)
            .map_or_default(|n| n.computed_style.position);
        let node_float = self
            .nodes
            .get(node_idx)
            .map_or_default(|n| n.computed_style.float);
        let is_absolute_or_fixed = matches!(
            node_position,
            LayoutPosition::Absolute | LayoutPosition::Fixed
        );
        let is_floated = node_float != LayoutFloat::None;
        let is_root = parent_idx.is_none();

        // Per CSS 2.2 §9.7: if position is absolute or fixed, float computes to 'none'
        if is_absolute_or_fixed && is_floated {
            if let Some(node) = self.nodes.get_mut(node_idx) {
                node.computed_style.float = LayoutFloat::None;
            }
        }

        let is_flex_grid_child = parent_idx
            .and_then(|p| {
                self.nodes.get(p).map(|n| {
                    matches!(
                        n.formatting_context,
                        FormattingContext::Flex | FormattingContext::Grid
                    )
                })
            })
            .unwrap_or(false);

        let display_type = crate::solver3::getters::get_computed_display(
            raw_display,
            is_absolute_or_fixed,
            is_floated,
            is_root,
            is_flex_grid_child,
        );

        // If blockification changed the display type, update the node's formatting context
        if display_type != raw_display {
            if let Some(node) = self.nodes.get_mut(node_idx) {
                node.computed_style.display = display_type;
                node.formatting_context =
                    determine_formatting_context_for_display(styled_dom, dom_id, display_type);
            }
        }

        // Compute containing block index for abs-pos clip exemption
        if is_absolute_or_fixed {
            let cb_index = if matches!(node_position, LayoutPosition::Fixed) {
                // Fixed elements: containing block is the root (viewport)
                None
            } else {
                // Absolute elements: containing block is nearest positioned ancestor
                let mut ancestor = parent_idx;
                loop {
                    match ancestor {
                        Some(idx) => {
                            let pos = self
                                .nodes
                                .get(idx)
                                .map_or_default(|n| n.computed_style.position);
                            if pos.is_positioned() {
                                break Some(idx);
                            }
                            ancestor = self.nodes.get(idx).and_then(|n| n.parent);
                        }
                        None => break None, // root
                    }
                }
            };
            if let Some(node) = self.nodes.get_mut(node_idx) {
                node.containing_block_index = cb_index;
            }
        }

        if parent_idx.is_none() {
            if let Some(node) = self.nodes.get_mut(node_idx) {
                if let FormattingContext::Block {
                    ref mut establishes_new_context,
                } = node.formatting_context
                {
                    *establishes_new_context = true;
                }
            }
        }

        // +spec:display-property:1f4039 - list-item generates ::marker pseudo-element + principal
        // box +spec:display-property:2bb592 - list-item generates ::marker pseudo-element
        // with list-style content +spec:display-property:3b507e - list-item generates
        // ::marker pseudo-element +spec:display-property:a48f00 - additional boxes (marker,
        // table wrapper) placed w.r.t. principal box +spec:display-property:998063 -
        // list-item generates principal block box + marker box If this is a list-item,
        // inject a ::marker pseudo-element as its first child +spec:display-property:a42905
        // - list-item generates ::marker pseudo-element with list-style content, principal box
        // outer=block inner=flow
        if matches!(
            display_type,
            LayoutDisplay::ListItem | LayoutDisplay::InlineBlockListItem
        ) {
            self.create_marker_pseudo_element(styled_dom, dom_id, node_idx);
        }

        // +spec:display-contents:376f2e - display:contents removes principal box, children render
        // normally +spec:display-contents:3c7066 - display:contents strips element from
        // formatting tree, hoists children +spec:display-contents:3f4884 - replaced
        // elements / form controls not specially handled yet (spec note: use display:none instead)
        // +spec:display-contents:4f9129 - semantic container role preserved: children promoted but
        // DOM structure unchanged +spec:display-contents:7558e8 - display:contents is
        // rendering-time only; DOM relationships unaffected +spec:display-contents:a079e3 -
        // display:contents generates no box; children promoted to nearest non-contents ancestor
        // (writing-mode parent lookup skips these) +spec:display-contents:e202d5 -
        // display:contents removes principal box, children render as normal
        // +spec:display-contents:6bbdf4 - display:contents preserves semantic container role
        // (visibility context) +spec:display-property:d7a8de - display:none/contents
        // elements generate no box; anonymous box generation ignores them
        // +spec:display-property:dc2132 - display:none and display:contents control box generation
        // display:contents - element generates no box; promote children to parent
        // +spec:display-contents:61992e - element itself generates no boxes, children promoted to
        // parent +spec:display-contents:af8feb - treated as if replaced in element tree by
        // its contents +spec:display-contents:353e71 - display:contents box generation
        // behavior +spec:display-contents:b0a76b - display:contents generates no box;
        // children promoted to parent +spec:display-property:e370af - display:contents
        // generates no box; children promoted to parent
        //
        // +spec:display-contents:852a59 - display:contents computes to display:none for replaced
        // elements +spec:display-contents:4a524e - display:contents computes to
        // display:none on replaced elements +spec:replaced-elements:af1e68 -
        // display:contents on replaced elements has no effect (element renders normally)
        // Per CSS Display 3 §2.5 / Appendix B: replaced elements (img, canvas, embed, object,
        // audio, iframe, video, input, textarea, select, br, wbr, meter, progress)
        // and similar cannot be "un-boxed" — display:contents becomes display:none.
        if display_type == LayoutDisplay::Contents && is_replaced_element(node_data) {
            // Treat as display:none — remove node from parent and skip children
            if let Some(parent) = parent_idx {
                if let Some(p) = self.nodes.get_mut(parent) {
                    p.children.retain(|&c| c != node_idx);
                }
            }
            if let Some(node) = self.nodes.get_mut(node_idx) {
                node.computed_style.display = LayoutDisplay::None;
                node.formatting_context = FormattingContext::None;
            }
            return Ok(node_idx);
        }

        if display_type == LayoutDisplay::Contents {
            // Remove the node we just created — it shouldn't generate a box
            if let Some(parent) = parent_idx {
                if let Some(p) = self.nodes.get_mut(parent) {
                    p.children.retain(|&c| c != node_idx);
                }
            }
            // Process children as if they belong to the parent (or root if no parent)
            let effective_parent = parent_idx.unwrap_or(node_idx);
            for child_dom_id in layout_children(styled_dom, dom_id) {
                self.process_node(
                    styled_dom,
                    child_dom_id,
                    Some(effective_parent),
                    debug_messages,
                )?;
            }
            return Ok(node_idx);
        }

        match display_type {
            // A table cell is a block container like the others (CSS 2.2
            // 17.4): loose text beside a block child (`<td>Label<div>..</div>`,
            // Outlook's `<td>text<p class=MsoNormal>`) goes into an anonymous
            // block box. Built by the catch-all below, the cell's text node sat
            // bare next to the block and had no line box - and the reconciled
            // tree (`cache::reconcile_recursive`), which wraps every block
            // container's inline runs, disagreed with the fresh one.
            LayoutDisplay::Block
            | LayoutDisplay::InlineBlock
            | LayoutDisplay::InlineBlockListItem
            | LayoutDisplay::FlowRoot
            | LayoutDisplay::ListItem
            | LayoutDisplay::TableCell => {
                self.process_block_children(styled_dom, dom_id, node_idx, debug_messages)?;
            }
            // +spec:table-layout:d52e09 - display:table/inline-table cause element to behave like a
            // table element +spec:table-layout:360da0 - table display values cause
            // table formatting behavior
            LayoutDisplay::Table | LayoutDisplay::InlineTable => {
                self.process_table_children(styled_dom, dom_id, node_idx, debug_messages)?;
            }
            LayoutDisplay::TableRowGroup
            | LayoutDisplay::TableHeaderGroup
            | LayoutDisplay::TableFooterGroup => {
                self.process_table_row_group_children(
                    styled_dom,
                    dom_id,
                    node_idx,
                    debug_messages,
                )?;
            }
            LayoutDisplay::TableRow => {
                self.process_table_row_children(styled_dom, dom_id, node_idx, debug_messages)?;
            }
            LayoutDisplay::TableColumn => {
                // +spec:table-layout:77974f - Stage 1: all children of table-column treated as
                // display:none +spec:table-layout:c8dc69 - Stage 1: remove
                // irrelevant boxes from table-column CSS 2.2 §17.2.1: "All child
                // boxes of a 'table-column' parent are treated as if they had
                // 'display: none'." - skip all children.
            }
            LayoutDisplay::TableColumnGroup => {
                // CSS 2.2 §17.2.1: "If a child C of a 'table-column-group' parent is not
                // a 'table-column' box, then it is treated as if it had 'display: none'."
                for child_dom_id in layout_children(styled_dom, dom_id) {
                    let child_display = get_display_type(styled_dom, child_dom_id);
                    if child_display == LayoutDisplay::TableColumn {
                        self.process_node(
                            styled_dom,
                            child_dom_id,
                            Some(node_idx),
                            debug_messages,
                        )?;
                    }
                    // Non-table-column children are suppressed (treated as display:none)
                }
            }
            // Inline, TableCell, etc., have their children processed as part of their
            // formatting context layout and don't require anonymous box generation at this stage.
            // of table-internal display values is handled via blockify_flex_item_if_table_internal
            _ => {
                // +spec:display-contents:34008d - display:none elements generate no boxes; excluded
                // from formatting structure +spec:display-property:1f38b2 -
                // display:none creates no box at all, filter from layout tree
                // +spec:display-property:eb53f7 - display:none suppresses box generation;
                // visibility:hidden boxes still affect layout Filter out display:
                // none children - they don't participate in layout
                // +spec:display-property:d1600a - display:none suppresses box generation;
                // visibility:hidden boxes still affect layout ALSO filter out
                // whitespace-only text nodes for Flex/Grid/etc containers
                // to prevent them from becoming unwanted anonymous items.
                let children: Vec<NodeId> = layout_children(styled_dom, dom_id)
                    .into_iter()
                    // +spec:display-property:9f02c6 - display:none elements generate no boxes
                    .filter(|&child_id| {
                        // +spec:display-property:3b507e - display:none excludes subtree from box tree
                        if get_display_type(styled_dom, child_id) == LayoutDisplay::None {
                            return false;
                        }
                        // Check for whitespace-only text
                        let node_data = &styled_dom.node_data.as_container()[child_id];
                        if let NodeType::Text(text) = node_data.get_node_type() {
                            // Skip if text is empty or just whitespace
                            return !text.as_str().trim().is_empty();
                        }
                        true
                    })
                    .collect();

                let is_flex_or_grid = matches!(
                    display_type,
                    LayoutDisplay::Flex
                        | LayoutDisplay::InlineFlex
                        | LayoutDisplay::Grid
                        | LayoutDisplay::InlineGrid
                );

                for child_dom_id in children {
                    // +spec:display-property:934c84 - table wrapper box generation:
                    // display:table/inline-table generates a principal block container (table
                    // wrapper box) that establishes BFC and contains the table box + caption boxes
                    // +spec:width-calculation:59d456 - table wrapper box is block-level,
                    // establishes BFC (CSS 2.2 §17.4) the table wrapper box
                    // becomes the flex item; align-self applies to the wrapper,
                    // flex longhands apply to the inner table box, caption contents
                    // contribute to wrapper min/max-content sizes
                    let child_display = get_display_type(styled_dom, child_dom_id);
                    if is_flex_or_grid && child_display.creates_table_context() {
                        let wrapper_idx = self.create_anonymous_node(
                            node_idx,
                            AnonymousBoxType::TableWrapper,
                            FormattingContext::Block {
                                establishes_new_context: true,
                            },
                        );
                        self.process_node(
                            styled_dom,
                            child_dom_id,
                            Some(wrapper_idx),
                            debug_messages,
                        )?;
                    } else {
                        let child_idx = self.process_node(
                            styled_dom,
                            child_dom_id,
                            Some(node_idx),
                            debug_messages,
                        )?;
                        // table-internal flex items are blockified, preventing anonymous table
                        // box generation (e.g. two display:table-cell flex items become two
                        // separate display:block flex items)
                        if is_flex_or_grid {
                            blockify_flex_item_if_table_internal(&mut self.nodes, child_idx);
                        }
                    }
                }
            }
        }
        Ok(node_idx)
    }

    // +spec:display-property:5572e7 - Anonymous block boxes: wrap inline runs when block container
    // has mixed block/inline children +spec:display-property:090043 - Anonymous block box
    // properties inherited from enclosing non-anonymous box; non-inherited props get initial values
    // +spec:display-property:7b9f7a - Block-level vs inline-level classification and anonymous
    // block box creation +spec:display-property:078fe5 - Anonymous block boxes wrapping inline
    // content in mixed block/inline contexts +spec:display-property:8d8ef3 - block container
    // anonymous box generation: wraps inline runs in anonymous block boxes to ensure block
    // containers contain only block-level or only inline-level boxes +spec:display-property:
    // 1fe2be - inline box construction with anonymous text interspersed with inline elements
    // +spec:display-property:be80e3 - Anonymous inline boxes: text in block containers treated as
    // anonymous inlines, whitespace-only runs collapsed
    /// Handles children of a block-level element, creating anonymous block
    /// wrappers for consecutive runs of inline-level children if necessary.
    // +spec:display-property:b73c50 - blockify inline content by wrapping in anonymous block
    // containers
    fn process_block_children(
        &mut self,
        styled_dom: &StyledDom,
        parent_dom_id: NodeId,
        parent_idx: usize,
        debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
    ) -> Result<()> {
        // Filter out display: none children - they don't participate in layout
        // ... and an inline box holding a block is split around it (CSS 2.2
        // s9.2.1.1): its children take its place.
        let children: Vec<NodeId> = split_inlines_around_blocks(
            styled_dom,
            layout_children(styled_dom, parent_dom_id)
                .into_iter()
                .filter(|&child_id| get_display_type(styled_dom, child_id) != LayoutDisplay::None)
                .collect(),
        );

        // Debug: log which children we found
        if let Some(msgs) = debug_messages.as_mut() {
            msgs.push(LayoutDebugMessage::info(format!(
                "[process_block_children] DOM node {} has {} children: {:?}",
                parent_dom_id.index(),
                children.len(),
                children.iter().map(NodeId::index).collect::<Vec<_>>()
            )));
        }

        // CSS 2.2 s9.2.1.1: only in-flow block-level children split the
        // inline content (`in_flow_block_level_mask`).
        let block_level = in_flow_block_level_mask(styled_dom, &children);
        // A region holds block-level boxes only: the inline content of its
        // flow goes into anonymous blocks, which can break across regions.
        let has_block_child = block_level.iter().any(|&b| b)
            || crate::solver3::regions::is_region(styled_dom, parent_dom_id);

        if let Some(msgs) = debug_messages.as_mut() {
            msgs.push(LayoutDebugMessage::info(format!(
                "[process_block_children] has_block_child={}, children display types: {:?}",
                has_block_child,
                children
                    .iter()
                    .zip(&block_level)
                    .map(|(c, is_block)| {
                        let dt = get_display_type(styled_dom, *c);
                        format!("{}:{:?}(block={})", c.index(), dt, is_block)
                    })
                    .collect::<Vec<_>>()
            )));
        }

        if !has_block_child {
            // All children are inline, no anonymous boxes needed.
            if let Some(msgs) = debug_messages.as_mut() {
                msgs.push(LayoutDebugMessage::info(format!(
                    "[process_block_children] All inline, processing {} children directly",
                    children.len()
                )));
            }
            for child_id in children {
                self.process_node(styled_dom, child_id, Some(parent_idx), debug_messages)?;
            }
            return Ok(());
        }

        // Mixed block and inline content requires anonymous wrappers.
        let mut inline_run = Vec::new();

        for (child_id, is_block) in children.into_iter().zip(block_level) {
            if is_block {
                // +spec:display-contents:02a534 - contiguous text sequences with no text don't
                // generate boxes End the current inline run — but skip if all nodes
                // are whitespace-only text. +spec:display-property:7d1570 -
                // whitespace-only text that would be collapsed does not generate anonymous inline
                // boxes +spec:white-space-processing:b32f69 - whitespace-only
                // inline runs between blocks don't generate anonymous inline boxes
                // CSS 2.1 §9.2.2.1: "White space content that would subsequently be collapsed
                // away according to the 'white-space' property does not generate any anonymous
                // inline boxes."
                if !inline_run.is_empty() {
                    self.flush_inline_run(styled_dom, parent_idx, &mut inline_run, debug_messages)?;
                }
                // Process the block-level child directly
                if let Some(msgs) = debug_messages.as_mut() {
                    msgs.push(LayoutDebugMessage::info(format!(
                        "[process_block_children] Processing block child DOM {}",
                        child_id.index()
                    )));
                }
                self.process_node(styled_dom, child_id, Some(parent_idx), debug_messages)?;
            } else {
                inline_run.push(child_id);
            }
        }
        // Process any remaining inline children at the end — skip if all whitespace
        if !inline_run.is_empty() {
            self.flush_inline_run(styled_dom, parent_idx, &mut inline_run, debug_messages)?;
        }

        Ok(())
    }

    // +spec:table-layout:6bb84e - Anonymous table object generation (stages 1-3: remove irrelevant
    // boxes, generate missing child wrappers, generate missing parents) +spec:table-layout:
    // 77974f - Stage 2: generate missing child wrappers for table/inline-table
    // +spec:table-layout:c8dc69 - Stage 2: wrap non-proper children in anonymous table-row
    // +spec:display-property:6f8f13 - anonymous table object generation (§17.2.1): suppress
    // table-column/table-column-group children, wrap non-proper children in anonymous rows/cells
    fn process_table_level_children(
        &mut self,
        styled_dom: &StyledDom,
        parent_dom_id: NodeId,
        parent_idx: usize,
        is_expected_child: fn(LayoutDisplay) -> bool,
        anon_type: AnonymousBoxType,
        anon_fc: FormattingContext,
        debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
    ) -> Result<()> {
        let parent_display = get_display_type(styled_dom, parent_dom_id);
        let mut non_matching_children = Vec::new();

        // CSS 2.2 17.2.1 rule 1: whitespace between table-internal boxes is
        // irrelevant, beside inline content it is kept (the reconciler's rule).
        for child_id in table_relevant_children(
            styled_dom,
            parent_display,
            layout_children(styled_dom, parent_dom_id),
        ) {
            let child_display = get_display_type(styled_dom, child_id);

            if is_expected_child(child_display) {
                if !non_matching_children.is_empty() {
                    let anon_idx = self.create_anonymous_node(parent_idx, anon_type, anon_fc);
                    self.process_anonymous_table_box_children(
                        styled_dom,
                        &non_matching_children,
                        anon_type,
                        anon_idx,
                        debug_messages,
                    )?;
                    non_matching_children.clear();
                }
                self.process_node(styled_dom, child_id, Some(parent_idx), debug_messages)?;
            } else {
                non_matching_children.push(child_id);
            }
        }

        if !non_matching_children.is_empty() {
            let anon_idx = self.create_anonymous_node(parent_idx, anon_type, anon_fc);
            self.process_anonymous_table_box_children(
                styled_dom,
                &non_matching_children,
                anon_type,
                anon_idx,
                debug_messages,
            )?;
        }

        Ok(())
    }

    /// The children of an anonymous table box made by
    /// [`Self::process_table_level_children`] (CSS 2.2 17.2.1 rule 2), as
    /// the reconciler (`cache::reconcile_table_children`) builds them: in an
    /// anonymous ROW the cells as they are and every run of other boxes in an
    /// anonymous cell; in an anonymous CELL, a block container, the
    /// block-level children as they are and every inline run in an anonymous
    /// inline wrapper.
    fn process_anonymous_table_box_children(
        &mut self,
        styled_dom: &StyledDom,
        children: &[NodeId],
        anon_type: AnonymousBoxType,
        anon_idx: usize,
        debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
    ) -> Result<()> {
        if anon_type == AnonymousBoxType::TableRow {
            let mut non_cells: Vec<NodeId> = Vec::new();
            for &child_id in children {
                if get_display_type(styled_dom, child_id) == LayoutDisplay::TableCell {
                    if !non_cells.is_empty() {
                        let cell_idx = self.create_anonymous_node(
                            anon_idx,
                            AnonymousBoxType::TableCell,
                            FormattingContext::TableCell,
                        );
                        self.process_anonymous_table_box_children(
                            styled_dom,
                            &non_cells,
                            AnonymousBoxType::TableCell,
                            cell_idx,
                            debug_messages,
                        )?;
                        non_cells.clear();
                    }
                    self.process_node(styled_dom, child_id, Some(anon_idx), debug_messages)?;
                } else {
                    non_cells.push(child_id);
                }
            }
            if !non_cells.is_empty() {
                let cell_idx = self.create_anonymous_node(
                    anon_idx,
                    AnonymousBoxType::TableCell,
                    FormattingContext::TableCell,
                );
                self.process_anonymous_table_box_children(
                    styled_dom,
                    &non_cells,
                    AnonymousBoxType::TableCell,
                    cell_idx,
                    debug_messages,
                )?;
            }
            return Ok(());
        }
        let mut inline_run: Vec<NodeId> = Vec::new();
        let children = split_inlines_around_blocks(styled_dom, children.to_vec());
        let block_level = in_flow_block_level_mask(styled_dom, &children);
        for (&child_id, is_block) in children.iter().zip(block_level) {
            if is_block {
                self.flush_inline_run(styled_dom, anon_idx, &mut inline_run, debug_messages)?;
                self.process_node(styled_dom, child_id, Some(anon_idx), debug_messages)?;
            } else {
                inline_run.push(child_id);
            }
        }
        self.flush_inline_run(styled_dom, anon_idx, &mut inline_run, debug_messages)
    }

    fn process_table_children(
        &mut self,
        styled_dom: &StyledDom,
        parent_dom_id: NodeId,
        parent_idx: usize,
        debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
    ) -> Result<()> {
        self.process_table_level_children(
            styled_dom,
            parent_dom_id,
            parent_idx,
            is_proper_table_child,
            AnonymousBoxType::TableRow,
            FormattingContext::TableRow,
            debug_messages,
        )
    }

    fn process_table_row_group_children(
        &mut self,
        styled_dom: &StyledDom,
        parent_dom_id: NodeId,
        parent_idx: usize,
        debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
    ) -> Result<()> {
        self.process_table_level_children(
            styled_dom,
            parent_dom_id,
            parent_idx,
            |d| d == LayoutDisplay::TableRow,
            AnonymousBoxType::TableRow,
            FormattingContext::TableRow,
            debug_messages,
        )
    }

    fn process_table_row_children(
        &mut self,
        styled_dom: &StyledDom,
        parent_dom_id: NodeId,
        parent_idx: usize,
        debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
    ) -> Result<()> {
        self.process_table_level_children(
            styled_dom,
            parent_dom_id,
            parent_idx,
            |d| d == LayoutDisplay::TableCell,
            AnonymousBoxType::TableCell,
            // A cell the grid (`fc::analyze_table_row`) counts as one.
            FormattingContext::TableCell,
            debug_messages,
        )
    }
    // +spec:display-property:7d1570 - whitespace-only text that would be collapsed does not
    // generate anonymous inline boxes +spec:white-space-processing:b32f69 - whitespace-only
    // inline runs between blocks don't generate anonymous inline boxes
    fn flush_inline_run(
        &mut self,
        styled_dom: &StyledDom,
        parent_idx: usize,
        inline_run: &mut Vec<NodeId>,
        debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
    ) -> Result<()> {
        let all_whitespace = inline_run
            .iter()
            .all(|id| is_whitespace_only_text(styled_dom, *id));
        if all_whitespace {
            if let Some(msgs) = debug_messages.as_mut() {
                msgs.push(LayoutDebugMessage::info(format!(
                    "[process_block_children] Skipping whitespace-only inline run: {:?}",
                    inline_run
                        .iter()
                        .map(|c: &NodeId| c.index())
                        .collect::<Vec<_>>()
                )));
            }
            inline_run.clear();
        } else {
            if let Some(msgs) = debug_messages.as_mut() {
                msgs.push(LayoutDebugMessage::info(format!(
                    "[process_block_children] Creating anon wrapper for inline run: {:?}",
                    inline_run
                        .iter()
                        .map(|c: &NodeId| c.index())
                        .collect::<Vec<_>>()
                )));
            }
            // CSS 2.2 s 9.2.2.1 / s 9.4.2: this anonymous block box contains
            // nothing but inline-level boxes, so it establishes an INLINE
            // formatting context. `reconcile_recursive` (cache.rs) has always
            // built the same box as `FormattingContext::Inline`; this one said
            // `Block { establishes_new_context: true }`, so the same markup laid
            // out one way on a fresh tree and another on a reconciled one — an
            // atomic inline under it was placed as a block child by one and on a
            // line box by the other, and the two disagreed about its height.
            let anon_idx = self.create_anonymous_node(
                parent_idx,
                AnonymousBoxType::InlineWrapper,
                FormattingContext::Inline,
            );
            for inline_child_id in inline_run.drain(..) {
                self.process_node(styled_dom, inline_child_id, Some(anon_idx), debug_messages)?;
            }
        }
        Ok(())
    }

    // +spec:display-property:52f497 - anonymous inline boxes inherit inheritable properties from
    // block parent; non-inherited properties use initial values (dom_node_id: None +
    // BoxProps::default())
    /// CSS 2.2 Section 17.2.1 - Anonymous box generation:
    /// "In this process, inline-level boxes are wrapped in anonymous boxes as needed
    /// to satisfy the constraints of the table model."
    // +spec:display-property:ee83bf - Anonymous box generation: boxes not associated with elements,
    // inheriting through box tree parentage
    /// Helper to create an anonymous node in the tree.
    /// Anonymous boxes don't have a corresponding DOM node and are used to enforce
    /// the CSS box model structure (e.g., wrapping inline content in blocks,
    /// or creating missing table structural elements).
    // +spec:display-property:6ff51a - anonymous block boxes have no styles (box_props default), so
    // parent element properties still apply to its content
    pub fn create_anonymous_node(
        &mut self,
        parent: usize,
        anon_type: AnonymousBoxType,
        fc: FormattingContext,
    ) -> usize {
        let index = self.nodes.len();

        // +spec:display-property:e67146 - Anonymous boxes inherit from enclosing non-anonymous box;
        // non-inherited props use initial values
        let parent_fc = self.nodes.get(parent).map(|n| n.formatting_context);

        self.nodes.push(LayoutNode {
            // ── HOT ──
            box_props: BoxProps::default(),
            dom_node_id: None,
            children: Vec::new(),
            used_size: None,
            formatting_context: fc,
            parent: Some(parent),
            // ── WARM ──
            intrinsic_sizes: None,
            baseline: None,
            inline_layout_result: None,
            inline_measure_layouts: None,
            inline_content_cache: None,
            scrollbar_info: None,
            relative_position: None,
            overflow_content_size: None,
            taffy_cache: TaffyCache::new(),
            measured_content_sizes: (None, None),
            computed_style: ComputedLayoutStyle::default(),
            pseudo_element: None,
            escaped_top_margin: None,
            escaped_bottom_margin: None,
            parent_formatting_context: parent_fc,
            ifc_membership: None,
            containing_block_index: None,
            // ── COLD ──
            anonymous_type: Some(anon_type),
            preview_byte_range: None,
            node_data_fingerprint: NodeDataFingerprint::default(),
            subtree_hash: SubtreeHash(0),
            dirty_flag: DirtyFlag::Layout,
            unresolved_box_props: crate::solver3::geometry::UnresolvedBoxProps::default(),
            ifc_id: None,
            text_style: None,
            line_style: None,
        });

        self.nodes[parent].children.push(index);
        index
    }

    /// Creates a `::marker` pseudo-element as the first child of a list-item.
    ///
    /// Per CSS Lists Module Level 3, Section 3.1:
    /// "For elements with display: list-item, user agents must generate a
    /// `::marker` pseudo-element as the first child of the principal box."
    ///
    /// The `::marker` references the same DOM node as its parent list-item,
    /// but is marked as a pseudo-element for proper counter resolution and styling.
    ///
    /// A marker with no content generates no box (CSS Lists 3 s3.1: its
    /// `content: normal` computes from `list-style-image`, which azul does
    /// not support, and `list-style-type`): `list-style-type: none` - the
    /// `RichTextEditor`'s check items - gets none, and `None` is returned.
    /// The type is the item's own computed (inherited) value.
    pub fn create_marker_pseudo_element(
        &mut self,
        styled_dom: &StyledDom,
        list_item_dom_id: NodeId,
        list_item_idx: usize,
    ) -> Option<usize> {
        if crate::solver3::getters::get_list_style_type(styled_dom, Some(list_item_dom_id))
            == azul_css::props::style::lists::StyleListStyleType::None
        {
            return None;
        }
        let index = self.nodes.len();

        // The marker references the same DOM node as the list-item
        // This is important for style resolution (the marker inherits from the list-item)
        let parent_fc = self.nodes.get(list_item_idx).map(|n| n.formatting_context);
        self.nodes.push(LayoutNode {
            // ── HOT ──
            box_props: BoxProps::default(),
            dom_node_id: Some(list_item_dom_id),
            children: Vec::new(),
            used_size: None,
            formatting_context: FormattingContext::Inline,
            parent: Some(list_item_idx),
            // ── WARM ──
            intrinsic_sizes: None,
            baseline: None,
            inline_layout_result: None,
            inline_measure_layouts: None,
            inline_content_cache: None,
            scrollbar_info: None,
            relative_position: None,
            overflow_content_size: None,
            taffy_cache: TaffyCache::new(),
            measured_content_sizes: (None, None),
            computed_style: ComputedLayoutStyle::default(),
            pseudo_element: Some(PseudoElement::Marker),
            escaped_top_margin: None,
            escaped_bottom_margin: None,
            parent_formatting_context: parent_fc,
            ifc_membership: None,
            containing_block_index: None,
            // ── COLD ──
            anonymous_type: None,
            preview_byte_range: None,
            node_data_fingerprint: NodeDataFingerprint::default(),
            subtree_hash: SubtreeHash(0),
            dirty_flag: DirtyFlag::Layout,
            unresolved_box_props: crate::solver3::geometry::UnresolvedBoxProps::default(),
            ifc_id: None,
            text_style: None,
            line_style: None,
        });

        // Insert as FIRST child (per spec)
        self.nodes[list_item_idx].children.insert(0, index);

        // Register with DOM mapping for counter resolution
        self.dom_to_layout
            .push(list_item_dom_id, LayoutNodeId::new(index));

        Some(index)
    }

    // M12.7: returns `usize`, NOT `Result<usize>` — this fn has no error path
    // (always `Ok(index)`). The `Result` forced callers to use `?`, whose lifted
    // discriminant decode mis-reads the Ok as Err (the rc=5 root cause: reconcile
    // reaches this fn but returns Err before its own Ok). Dropping the Result
    // removes that mis-lifting `?`.
    /// Apply CSS Display 3 §2.7/§2.8 blockification to a freshly-created node:
    /// a flex/grid item (or root / abs-pos / floated box) whose specified display
    /// is inline-level computes to its block-level equivalent.
    ///
    /// `process_node` (the full tree build) does this inline, but the INCREMENTAL
    /// tree builder (`cache.rs` reconcile → `create_node_from_dom`) bypassed it.
    /// Without it, a replaced inline flex item — e.g. an `<img>` canvas with
    /// `flex-grow: 1` (`AzulPaint`) — stayed inline, so its flex-grow was ignored
    /// and it was laid out 300×0 (the replaced-element default width, 0 height).
    /// Must be called AFTER the node is created and AFTER its parent's
    /// formatting context is known (the build is top-down, so the parent exists).
    pub fn blockify_node_display(
        &mut self,
        styled_dom: &StyledDom,
        dom_id: NodeId,
        node_idx: usize,
        parent_idx: Option<usize>,
    ) {
        let (position, float) = self
            .nodes
            .get(node_idx)
            .map_or_default(|n| (n.computed_style.position, n.computed_style.float));
        let (display_type, blockified) =
            self.display_of_a_child(styled_dom, dom_id, position, float, parent_idx);
        if blockified {
            if let Some(node) = self.nodes.get_mut(node_idx) {
                node.computed_style.display = display_type;
                node.formatting_context =
                    determine_formatting_context_for_display(styled_dom, dom_id, display_type);
            }
        }
    }

    /// The display type that the box of `dom_id` gets under the node `parent_idx`, and whether the place makes a block
    /// of it: an `<img>` is inline in a paragraph and a block in a flex container.
    fn display_of_a_child(
        &self,
        styled_dom: &StyledDom,
        dom_id: NodeId,
        position: LayoutPosition,
        float: LayoutFloat,
        parent_idx: Option<usize>,
    ) -> (LayoutDisplay, bool) {
        let node_data = &styled_dom.node_data.as_container()[dom_id];
        // CSS Display 3 §2.4: a replaced element with a layout-internal display
        // value uses 'inline' — so it's inline-level and thus blockifiable.
        let raw_display = {
            let d = get_display_type(styled_dom, dom_id);
            if d.is_layout_internal() && is_replaced_element(node_data) {
                LayoutDisplay::Inline
            } else {
                d
            }
        };
        let is_absolute_or_fixed =
            matches!(position, LayoutPosition::Absolute | LayoutPosition::Fixed);
        let is_floated = float != LayoutFloat::None;
        let is_root = parent_idx.is_none();
        let is_flex_grid_child = parent_idx.and_then(|p| self.nodes.get(p)).is_some_and(|n| {
            matches!(
                n.formatting_context,
                FormattingContext::Flex | FormattingContext::Grid
            )
        });
        let display_type = crate::solver3::getters::get_computed_display(
            raw_display,
            is_absolute_or_fixed,
            is_floated,
            is_root,
            is_flex_grid_child,
        );
        (display_type, display_type != raw_display)
    }

    /// Whether what a kept box holds NOW makes another kind of box of it: a row with only words in it is laid out as
    /// lines, and with a block beside the words as a stack of blocks.
    ///
    /// `was` and `style` are of the old box, whose own style did not change. The new kind is worked out as for a box
    /// that is made now ([`Self::create_node_from_dom`], [`Self::blockify_node_display`]). Every other kind (flex,
    /// table, inline-block) follows from the box's own style alone.
    pub(crate) fn holds_another_kind_of_content(
        &self,
        styled_dom: &StyledDom,
        dom_id: NodeId,
        parent_idx: Option<usize>,
        was: FormattingContext,
        style: &ComputedLayoutStyle,
    ) -> bool {
        let (display, blockified) =
            self.display_of_a_child(styled_dom, dom_id, style.position, style.float, parent_idx);
        if !matches!(display, LayoutDisplay::Block | LayoutDisplay::ListItem) {
            return false;
        }
        let now = if blockified {
            determine_formatting_context_for_display(styled_dom, dom_id, display)
        } else {
            determine_formatting_context(styled_dom, dom_id)
        };
        matches!(
            (was, now),
            (FormattingContext::Inline, FormattingContext::Block { .. })
                | (FormattingContext::Block { .. }, FormattingContext::Inline)
        )
    }

    /// Room for `additional` more nodes, so that building a tree of a known
    /// size does not regrow (and copy) the node buffer on the way.
    pub fn reserve_nodes(&mut self, additional: usize) {
        self.nodes.reserve(additional);
        // The reconcile asks for the DOM's node count and a margin for
        // anonymous boxes: room for every DOM node's entry in one allocation.
        self.dom_to_layout.reserve_nodes(additional);
    }

    pub fn create_node_from_dom(
        &mut self,
        styled_dom: &StyledDom,
        dom_id: NodeId,
        parent: Option<usize>,
        debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
    ) -> usize {
        self.create_node_from_dom_fingerprinted(styled_dom, dom_id, parent, debug_messages, None)
    }

    /// [`Self::create_node_from_dom`] for a caller that has the node's
    /// fingerprint already: `fingerprint` must be
    /// `NodeDataFingerprint::compute` of this DOM node and its state in
    /// `styled_dom` (the reconcile computes it to compare the node with its
    /// old box, just before it creates the new one). `None` computes it here.
    #[allow(clippy::cast_possible_truncation)] // bounded layout/render numeric cast
    pub fn create_node_from_dom_fingerprinted(
        &mut self,
        styled_dom: &StyledDom,
        dom_id: NodeId,
        parent: Option<usize>,
        debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
        fingerprint: Option<NodeDataFingerprint>,
    ) -> usize {
        let index = self.nodes.len();
        // as IT sees it). If this is 0 but build() sees 0 nodes, the push is lost
        // between here and build (builder &mut threading); if garbage, len mis-reads.
        {
            let _ = (0xCE00_0000u32 | (index as u32 & 0xffff));
        }
        let parent_fc = parent.and_then(|p| self.nodes.get(p).map(|n| n.formatting_context));
        // this is reached but step A is NOT, collect_box_props diverges; if this is
        // NOT reached, the parent Option discriminant mis-lifts (None→Some garbage).
        {
            let _ = (0xCD00_0001u32 | (u32::from(parent_fc.is_some()) << 8));
        }
        let collected = collect_box_props(styled_dom, dom_id, debug_messages, self.viewport_size);
        {
            let _ = (0xCA00_0001u32);
        }
        self.nodes.push(LayoutNode {
            // ── HOT ──
            box_props: collected.resolved,
            dom_node_id: Some(dom_id),
            children: Vec::new(),
            used_size: None,
            formatting_context: determine_formatting_context(styled_dom, dom_id),
            parent,
            // ── WARM ──
            intrinsic_sizes: None,
            baseline: None,
            inline_layout_result: None,
            inline_measure_layouts: None,
            inline_content_cache: None,
            scrollbar_info: None,
            relative_position: None,
            overflow_content_size: None,
            taffy_cache: TaffyCache::new(),
            measured_content_sizes: (None, None),
            // +spec:overflow:8f9f7e - viewport overflow propagation: visible→auto, clip→hidden
            computed_style: {
                let mut style = compute_layout_style(styled_dom, dom_id);
                if parent.is_none() {
                    // CSS Overflow 3 §3.3: If visible is applied to the viewport,
                    // it must be interpreted as auto. If clip is applied to the
                    // viewport, it must be interpreted as hidden.
                    use azul_css::props::layout::LayoutOverflow;
                    if style.overflow_x == LayoutOverflow::Visible {
                        style.overflow_x = LayoutOverflow::Auto;
                    } else if style.overflow_x == LayoutOverflow::Clip {
                        style.overflow_x = LayoutOverflow::Hidden;
                    }
                    if style.overflow_y == LayoutOverflow::Visible {
                        style.overflow_y = LayoutOverflow::Auto;
                    } else if style.overflow_y == LayoutOverflow::Clip {
                        style.overflow_y = LayoutOverflow::Hidden;
                    }
                }
                style
            },
            pseudo_element: None,
            escaped_top_margin: None,
            escaped_bottom_margin: None,
            parent_formatting_context: parent_fc,
            ifc_membership: None,
            containing_block_index: None,
            // ── COLD ──
            anonymous_type: None,
            preview_byte_range: None,
            node_data_fingerprint: fingerprint.unwrap_or_else(|| {
                #[cfg(test)]
                BUILDER_FINGERPRINTS.with(|n| n.set(n.get() + 1));
                NodeDataFingerprint::compute(
                    &styled_dom.node_data.as_container()[dom_id],
                    styled_dom
                        .styled_nodes
                        .as_container()
                        .get(dom_id)
                        .map(|n| &n.styled_node_state),
                )
            }),
            subtree_hash: SubtreeHash(0),
            dirty_flag: DirtyFlag::Layout,
            unresolved_box_props: collected.unresolved,
            ifc_id: None,
            text_style: None,
            line_style: None,
        });
        {
            let _ = (0xCB00_0001u32 | ((self.nodes.len() as u32 & 0xff) << 8));
        }
        if let Some(p) = parent {
            self.nodes[p].children.push(index);
        }
        self.dom_to_layout
            .push(dom_id, LayoutNodeId::new(index));
        // DEBUG (2026-06-02 children-None tree-build): count create_node_from_dom
        // calls @0x40500 + record each dom_id into a 14-slot ring @0x40504. REVERT
        // before commit. Runs only in lifted wasm (server lifts, never runs natively).
        unsafe {
            let c = crate::az_mark_read(0x40500);
            crate::az_mark(0x60500_u32, (c.wrapping_add(1)));
            if (c as usize) < 14 {
                crate::az_mark(
                    (0x40504 + (c as usize) * 4) as u32,
                    (0xDD00_0000 | (dom_id.index() as u32 & 0xffff)),
                );
            }
        }
        index
    }

    /// O3-render: materialize pending SPLIT previews as layout nodes — the
    /// "fake structural edit" becomes VISIBLE. For each recorded split whose
    /// node is an IFC leaf (no layout children; the `<p>text…</p>` shape),
    /// the node becomes part 1 (content byte range `[0, at)`), and a SECOND
    /// node with the SAME `dom_node_id` (the `dom_to_layout` multimap seat)
    /// and `AnonymousBoxType::SplitPreviewPart` shows `[at, ∞)` — a real
    /// layout identity like any anonymous box, NO DOM mutation, no stale
    /// `NodeIds`. Runs as a post-pass just before `build()` on BOTH tree-build
    /// paths (full + reconcile).
    ///
    /// v1 renders text-byte splits; element-children splits stay
    /// recorded-only (the child-routing per part is the staged follow-up).
    pub fn apply_split_previews(
        &mut self,
        overlay: Option<&crate::overlay::ContentOverlay>,
        styled_dom: &StyledDom,
    ) {
        let Some(overlay) = overlay else { return };
        let pending = overlay.pending_structure(styled_dom.dom_id);
        if pending.is_empty() {
            return;
        }
        let node_data = styled_dom.node_data.as_container();
        let hierarchy = styled_dom.node_hierarchy.as_container();

        for entry in pending {
            let (node, at) = match &entry.preview {
                crate::overlay::StructuralPreview::Split { node, at, .. } => (node, at),
                crate::overlay::StructuralPreview::Remove { parent, start, end }
                | crate::overlay::StructuralPreview::Replace {
                    parent, start, end, ..
                } => {
                    // Removal side renders NOW: the range's layout children
                    // detach from the tree (unreachable from the root, so
                    // never positioned nor painted). Replace's PENDING
                    // content is the staged follow-up — it needs the styled
                    // materialization of a raw `Dom` fragment; until then a
                    // Replace previews as its removal half.
                    self.apply_range_suppression_preview(
                        *parent,
                        *start,
                        *end,
                        &ordinal_map(&hierarchy, *parent),
                    );
                    continue;
                }
                crate::overlay::StructuralPreview::Merge { first, second } => {
                    // Backspace-at-start UX: `second` disappears from its
                    // parent, its layout children move (subtrees wholesale)
                    // onto the END of `first` — the inverse mechanics of the
                    // element split above.
                    self.apply_merge_preview(*first, *second);
                    continue;
                }
                crate::overlay::StructuralPreview::Insert { .. } => {
                    // Staged: rendering a pending `Dom` needs a styled
                    // sub-mount (fragment styling against the retained author
                    // css). Resolvers already expose it (children_for_node);
                    // the box tree does not materialize it yet.
                    continue;
                }
            };
            let Some(indices) = self.dom_to_layout.get(node) else {
                continue;
            };
            if indices.len() != 1 {
                continue; // already split (or exotic mapping)
            }
            let idx = indices[0].index();

            // Child-boundary split (no text byte): a container splits BETWEEN
            // its children — a `<ul>` between `<li>`s, a section between
            // paragraphs. Children before `at.child_index` stay in part 1;
            // the rest MOVE (wholesale, subtrees intact) to the preview part.
            let Some(byte) = at.text_byte.into_option() else {
                // Child-boundary split: layout children route to a part by
                // their DOM position.
                self.apply_element_split_preview(
                    idx,
                    *node,
                    at.child_index,
                    &ordinal_map(&hierarchy, *node),
                );
                continue;
            };
            // v1 gate: plain-text IFC roots — every layout child must be
            // text-backed (or anonymous inline machinery). Element children
            // need per-part routing (the staged follow-up).
            let all_text_children = self.nodes[idx].children.iter().all(|&c| {
                self.nodes.get(c).is_none_or(|n| {
                    n.dom_node_id.is_none_or(|d| {
                        node_data
                            .get(d)
                            .is_some_and(|nd| matches!(nd.get_node_type(), NodeType::Text(_)))
                    })
                })
            });
            if !all_text_children {
                continue;
            }

            // Flat byte offset of the split within the node's concatenated
            // direct-text content (the same flattening fc collects).
            let mut flat_at: u32 = 0;
            let mut child = hierarchy.get(*node).and_then(|h| h.first_child_id(*node));
            let mut i: u32 = 0;
            while let Some(c) = child {
                if i == at.child_index {
                    break;
                }
                if let Some(nd) = node_data.get(c) {
                    if let NodeType::Text(t) = nd.get_node_type() {
                        flat_at += u32::try_from(t.as_str().len()).unwrap_or(u32::MAX);
                    }
                }
                i += 1;
                child = hierarchy
                    .get(c)
                    .and_then(azul_core::styled_dom::NodeHierarchyItem::next_sibling_id);
            }
            flat_at += byte;

            self.nodes[idx].preview_byte_range = Some((0, flat_at));
            self.nodes[idx].inline_layout_result = None;
            self.nodes[idx].inline_measure_layouts = None;
            self.nodes[idx].dirty_flag = DirtyFlag::Layout;

            let part2_idx = self.nodes.len();
            let mut part2 = self.nodes[idx].clone();
            part2.children = Vec::new();
            part2.preview_byte_range = Some((flat_at, u32::MAX));
            part2.anonymous_type = Some(AnonymousBoxType::SplitPreviewPart);
            part2.inline_layout_result = None;
            part2.inline_measure_layouts = None;
            part2.taffy_cache = TaffyCache::new();
            part2.measured_content_sizes = (None, None);
            part2.dirty_flag = DirtyFlag::Layout;
            let parent = part2.parent;
            self.nodes.push(part2);
            if let Some(p) = parent {
                let pos = self.nodes[p]
                    .children
                    .iter()
                    .position(|&c| c == idx)
                    .map_or(self.nodes[p].children.len(), |i| i + 1);
                self.nodes[p].children.insert(pos, part2_idx);
                self.nodes[p].dirty_flag = DirtyFlag::Layout;
            }
            self.dom_to_layout
                .push(*node, LayoutNodeId::new(part2_idx));
        }
    }

    /// Child-boundary split preview: partition `idx`'s layout children by DOM
    /// ordinal — `< split_index` stays, the rest MOVE to a fresh
    /// `SplitPreviewPart` sibling that shares `dom_node`'s id (the anon-box
    /// model: rendering knows, callbacks stay blind). Subtrees move
    /// wholesale; nothing is byte-sliced.
    ///
    /// Anonymous wrappers (mixed inline/block content puts inline runs inside
    /// anonymous blocks, so layout children are NOT 1:1 with DOM children)
    /// route through their wrapped runs' ordinals: a wrapper wholly on one
    /// side moves wholesale; a wrapper STRADDLING the split point splits
    /// itself — its second half becomes a fresh anonymous wrapper inside the
    /// preview part, mirroring how the builder would have wrapped the
    /// post-apply trees.
    fn apply_element_split_preview(
        &mut self,
        idx: usize,
        dom_node: NodeId,
        split_index: u32,
        ordinal_of: &BTreeMap<NodeId, u32>,
    ) {
        let children = self.nodes[idx].children.clone();
        let mut keep: Vec<usize> = Vec::new();
        let mut moved: Vec<usize> = Vec::new();
        for c in children {
            if let Some(d) = self.nodes[c].dom_node_id {
                // A layout child mapping to something that is NOT a direct
                // DOM child (unexpected) degrades to "stays" — part 1 keeps
                // rendering it rather than dropping content from a preview.
                match ordinal_of.get(&d) {
                    Some(&o) if o >= split_index => moved.push(c),
                    _ => keep.push(c),
                }
                continue;
            }
            // Anonymous wrapper: side = the ordinal span of its wrapped runs.
            match self.wrapper_ordinal_span(c, ordinal_of) {
                Some((_, hi)) if hi < split_index => keep.push(c),
                Some((lo, _)) if lo >= split_index => moved.push(c),
                Some(_) => {
                    // Straddling: the wrapper itself splits at the boundary.
                    keep.push(c);
                    if let Some(second) = self.split_anonymous_wrapper(c, split_index, ordinal_of) {
                        moved.push(second);
                    }
                }
                // Empty / opaque wrapper (no mapped runs): keep in part 1.
                None => keep.push(c),
            }
        }
        if moved.is_empty() {
            return; // split at/after the end: nothing to preview
        }

        self.nodes[idx].children = keep;
        self.nodes[idx].inline_layout_result = None;
        self.nodes[idx].inline_measure_layouts = None;
        self.nodes[idx].dirty_flag = DirtyFlag::Layout;

        let part2_idx = self.nodes.len();
        let mut part2 = self.nodes[idx].clone();
        part2.children.clone_from(&moved);
        part2.anonymous_type = Some(AnonymousBoxType::SplitPreviewPart);
        part2.inline_layout_result = None;
        part2.inline_measure_layouts = None;
        part2.taffy_cache = TaffyCache::new();
        part2.measured_content_sizes = (None, None);
        part2.dirty_flag = DirtyFlag::Layout;
        let parent = part2.parent;
        self.nodes.push(part2);

        for &m in &moved {
            self.nodes[m].parent = Some(part2_idx);
            self.nodes[m].dirty_flag = DirtyFlag::Layout;
        }
        if let Some(p) = parent {
            let pos = self.nodes[p]
                .children
                .iter()
                .position(|&c| c == idx)
                .map_or(self.nodes[p].children.len(), |i| i + 1);
            self.nodes[p].children.insert(pos, part2_idx);
            self.nodes[p].dirty_flag = DirtyFlag::Layout;
        }
        self.dom_to_layout
            .push(dom_node, LayoutNodeId::new(part2_idx));
    }

    /// The min/max DOM ordinal among an anonymous wrapper's DIRECT layout
    /// children that map to real DOM children of the node being edited.
    /// `None` = the wrapper wraps nothing addressable (empty, or generated
    /// content only).
    fn wrapper_ordinal_span(
        &self,
        wrapper: usize,
        ordinal_of: &BTreeMap<NodeId, u32>,
    ) -> Option<(u32, u32)> {
        let mut span: Option<(u32, u32)> = None;
        for &c in &self.nodes[wrapper].children {
            let Some(o) = self.nodes[c]
                .dom_node_id
                .and_then(|d| ordinal_of.get(&d).copied())
            else {
                continue;
            };
            span = Some(match span {
                None => (o, o),
                Some((lo, hi)) => (lo.min(o), hi.max(o)),
            });
        }
        span
    }

    /// Split a straddling anonymous wrapper at `split_index`: runs with
    /// ordinal `>= split_index` move into a NEW wrapper of the same shape
    /// (returned; the caller seats it in the preview part). Runs that map to
    /// nothing stay in the first half. Returns `None` when nothing moves.
    fn split_anonymous_wrapper(
        &mut self,
        wrapper: usize,
        split_index: u32,
        ordinal_of: &BTreeMap<NodeId, u32>,
    ) -> Option<usize> {
        let children = core::mem::take(&mut self.nodes[wrapper].children);
        let (keep, moved): (Vec<usize>, Vec<usize>) = children.into_iter().partition(|&c| {
            self.nodes[c]
                .dom_node_id
                .and_then(|d| ordinal_of.get(&d).copied())
                .is_none_or(|o| o < split_index)
        });
        self.nodes[wrapper].children = keep;
        self.nodes[wrapper].inline_layout_result = None;
        self.nodes[wrapper].inline_measure_layouts = None;
        self.nodes[wrapper].taffy_cache = TaffyCache::new();
        self.nodes[wrapper].measured_content_sizes = (None, None);
        self.nodes[wrapper].dirty_flag = DirtyFlag::Layout;
        if moved.is_empty() {
            return None;
        }

        let second_idx = self.nodes.len();
        let mut second = self.nodes[wrapper].clone();
        second.children = moved;
        second.inline_layout_result = None;
        second.inline_measure_layouts = None;
        second.taffy_cache = TaffyCache::new();
        second.measured_content_sizes = (None, None);
        second.dirty_flag = DirtyFlag::Layout;
        self.nodes.push(second);
        let moved_children = self.nodes[second_idx].children.clone();
        for m in moved_children {
            self.nodes[m].parent = Some(second_idx);
            self.nodes[m].dirty_flag = DirtyFlag::Layout;
        }
        // The caller re-parents `second_idx` into the preview part; anonymous
        // wrappers have no dom_node_id, so dom_to_layout needs no entry.
        Some(second_idx)
    }

    /// Remove/Replace preview: detach the layout children of `parent_dom`
    /// whose DOM ordinal falls in `[start, end)`. Detached subtrees stay in
    /// the node arena but are unreachable from the root — never positioned,
    /// never painted (the same fate as any orphaned builder node).
    ///
    /// Anonymous wrappers route through their wrapped runs: wholly inside the
    /// range → the wrapper detaches; straddling → only the wrapper's in-range
    /// runs detach (the wrapper stays for the survivors).
    fn apply_range_suppression_preview(
        &mut self,
        parent_dom: NodeId,
        start: u32,
        end: u32,
        ordinal_of: &BTreeMap<NodeId, u32>,
    ) {
        let Some(indices) = self.dom_to_layout.get(&parent_dom) else {
            return;
        };
        if indices.len() != 1 {
            return; // exotic mapping (already part-split); one preview at a time
        }
        let idx = indices[0].index();
        let children = self.nodes[idx].children.clone();
        let mut kept: Vec<usize> = Vec::new();
        let mut changed = false;
        for c in children {
            if let Some(d) = self.nodes[c].dom_node_id {
                let in_range = ordinal_of.get(&d).is_some_and(|&o| o >= start && o < end);
                if in_range {
                    changed = true;
                } else {
                    kept.push(c);
                }
                continue;
            }
            match self.wrapper_ordinal_span(c, ordinal_of) {
                Some((lo, hi)) if lo >= start && hi < end => changed = true, // wholly removed
                Some((lo, hi)) if hi >= start && lo < end => {
                    // Straddling: filter the wrapper's own runs in place.
                    let before = self.nodes[c].children.len();
                    let nodes = &self.nodes;
                    let survivors: Vec<usize> = self.nodes[c]
                        .children
                        .iter()
                        .copied()
                        .filter(|&r| {
                            nodes[r]
                                .dom_node_id
                                .and_then(|d| ordinal_of.get(&d).copied())
                                .is_none_or(|o| o < start || o >= end)
                        })
                        .collect();
                    if survivors.len() != before {
                        self.nodes[c].children = survivors;
                        self.nodes[c].inline_layout_result = None;
                        self.nodes[c].inline_measure_layouts = None;
                        self.nodes[c].taffy_cache = TaffyCache::new();
                        self.nodes[c].measured_content_sizes = (None, None);
                        self.nodes[c].dirty_flag = DirtyFlag::Layout;
                        changed = true;
                    }
                    kept.push(c);
                }
                _ => kept.push(c), // wholly outside, or opaque: keep
            }
        }
        if changed {
            self.nodes[idx].children = kept;
            self.nodes[idx].inline_layout_result = None;
            self.nodes[idx].inline_measure_layouts = None;
            self.nodes[idx].dirty_flag = DirtyFlag::Layout;
        }
    }

    /// Merge preview: `second_dom` disappears from its parent; its layout
    /// children move (subtrees wholesale) onto the END of `first_dom`.
    fn apply_merge_preview(&mut self, first_dom: NodeId, second_dom: NodeId) {
        // Unmapped or exotic multi-part mappings are staged.
        let ((Some(&[first_idx]), Some(&[second_idx]))) = (
            self.dom_to_layout.get(&first_dom),
            self.dom_to_layout.get(&second_dom),
        ) else {
            return;
        };
        let (first_idx, second_idx) = (first_idx.index(), second_idx.index());

        let moved = core::mem::take(&mut self.nodes[second_idx].children);
        for &m in &moved {
            self.nodes[m].parent = Some(first_idx);
            self.nodes[m].dirty_flag = DirtyFlag::Layout;
        }
        self.nodes[first_idx].children.extend(moved);
        self.nodes[first_idx].inline_layout_result = None;
        self.nodes[first_idx].inline_measure_layouts = None;
        self.nodes[first_idx].dirty_flag = DirtyFlag::Layout;

        // Detach `second` itself from its parent (unreachable = unpainted).
        if let Some(p) = self.nodes[second_idx].parent {
            self.nodes[p].children.retain(|&c| c != second_idx);
            self.nodes[p].dirty_flag = DirtyFlag::Layout;
        }
    }

    /// Reuse an old node's cached layout under a NEW DOM identity.
    ///
    /// `new_dom_id` is what the node IS; the clone only carries what it
    /// COSTS (used size, taffy cache and flex measurements, inline layout
    /// result). Reconciliation matches an old child to a new one by DOM id
    /// where it can, but falls back to POSITION when the id is absent from
    /// the old child list — and
    /// a positional match pairs nodes with different ids. Copying the old
    /// id through then produced a layout node claiming to be a DOM node
    /// that has moved, or (when the DOM shrank) one that no longer exists:
    /// `compute_counters` panicked indexing `node_data[52]` on a 37-node
    /// `StyledDom`, and every quieter consumer — style lookups, node rects,
    /// damage attribution — silently read a DIFFERENT node's data.
    ///
    /// Passing `None` keeps the node anonymous (no DOM identity), which is
    /// correct for pure layout wrappers.
    pub fn clone_node_from_old(
        &mut self,
        old_node: &LayoutNode,
        parent: Option<usize>,
        new_dom_id: Option<NodeId>,
    ) -> usize {
        #[cfg(test)]
        BUILDER_NODE_CLONES.with(|n| n.set(n.get() + 1));
        self.adopt_node_from_old(old_node.clone(), parent, new_dom_id)
    }

    /// [`Self::clone_node_from_old`] for an old node the caller owns and
    /// needs no more: the node is moved into the new tree, not cloned into
    /// it. A node read out of the old tree for this
    /// ([`LayoutTree::get_full_node_without_children`]) is a copy already;
    /// cloning that copy again copied every box, map and list it holds a
    /// second time, for every clean node of every reconcile.
    pub fn adopt_node_from_old(
        &mut self,
        old_node: LayoutNode,
        parent: Option<usize>,
        new_dom_id: Option<NodeId>,
    ) -> usize {
        let index = self.nodes.len();
        let mut new_node = old_node;
        new_node.parent = parent;
        new_node.parent_formatting_context =
            parent.and_then(|p| self.nodes.get(p).map(|n| n.formatting_context));
        new_node.children = Vec::new();
        new_node.dirty_flag = DirtyFlag::None;
        // The flex measurements (`taffy_cache`, `measured_content_sizes`)
        // SURVIVE the clone, like every other cache it carries.
        //
        // They are a function of the node's subtree and of the inputs they
        // are keyed by - nothing else - and everything that can change them
        // without changing their key is invalidated elsewhere: a changed
        // subtree puts its node in `intrinsic_dirty` and `layout_document`
        // clears the caches of that node and of every ancestor (Step 1.2), a
        // restyle under which INHERITED values may have moved clears them in
        // `reconcile_recursive` (the clone is under a restyled node), and a
        // memoised FINAL layout is served only while its subtree still holds
        // what it wrote (`NodeCache::final_layout_current`).
        //
        // Clearing them here made every relayout - every animation frame,
        // every restyle, every RefreshDom - lay out every flex item of the
        // window again, because every clean node IS a clone: the AzWidgets
        // switch knob's 16 px slide re-flowed 2853 text runs and laid out
        // 12181 flex items per frame (157-309 ms) for a box inside a 36x20
        // track (layout/tests/a_one_box_slide_does_not_re_lay_out_the_page.rs).
        //
        // The clear was added for a ribbon tab that kept a label 1.5 px low
        // after a switch (deac0bebb, "measured beside old siblings"): a final
        // layout served from the cache after a MEASURE of the same tab had
        // re-placed its children. That memo-with-side-effects is guarded at
        // its point of use since c60844cab (`final_layout_current`), and a
        // measure hands the node's size back (`compute_non_flex_layout`);
        // `switching_tabs_does_not_shift_the_other_tabs_text` (dll headless
        // tests) stays the negative control.
        new_node.dom_node_id = new_dom_id;
        self.nodes.push(new_node);
        if let Some(p) = parent {
            self.nodes[p].children.push(index);
        }
        if let Some(dom_id) = new_dom_id {
            self.dom_to_layout
                .push(dom_id, LayoutNodeId::new(index));
        }
        index
    }

    #[allow(clippy::cast_possible_truncation)] // bounded layout/render numeric cast
    #[must_use]
    pub fn build(self, root_idx: usize) -> LayoutTree {
        let nodes = self.nodes;
        let node_count = nodes.len();

        // Flatten per-node children Vecs into a single contiguous arena.
        let total_children: usize = nodes.iter().map(|n| n.children.len()).sum();
        let mut arena = Vec::with_capacity(total_children);
        let mut offsets = Vec::with_capacity(node_count);

        // Split monolithic LayoutNodes into hot/warm/cold SoA arrays
        let mut hot_nodes = Vec::with_capacity(node_count);
        let mut warm_nodes = Vec::with_capacity(node_count);
        let mut cold_nodes = Vec::with_capacity(node_count);

        for node in nodes {
            // Flatten children into arena first
            let start = arena.len() as u32;
            let len = node.children.len() as u32;
            arena.extend_from_slice(&node.children);
            offsets.push((start, len));

            // Split into hot/warm/cold
            let (hot, warm, cold) = node.split();
            hot_nodes.push(hot);
            warm_nodes.push(warm);
            cold_nodes.push(cold);
        }

        // discriminant). If len>0 but calculate_intrinsic_recursive's
        // `tree.get(root).ok_or(InvalidTree)?` still errors, that `?`/null-check
        // mis-discriminates Some→None. If len==0, build's input was empty.
        // if build>0 but get_node_size sees 0, the tree.clone() (hashbrown) drops the map.

        LayoutTree {
            nodes: hot_nodes,
            warm: warm_nodes,
            cold: cold_nodes,
            root: root_idx,
            dom_to_layout: self.dom_to_layout,
            children_arena: arena,
            children_offsets: offsets,
            // Populated by `generate_layout_tree` after the tree is built,
            // since the computation needs styled_dom for float/position lookup.
            subtree_needs_intrinsic: Vec::new(),
        }
    }
}

/// DOM ordinal per direct child of `parent` — the coordinate structural
/// previews use to route layout children (`NodePosition.child_index` space).
fn ordinal_map(
    hierarchy: &azul_core::id::NodeDataContainerRef<'_, azul_core::styled_dom::NodeHierarchyItem>,
    parent: NodeId,
) -> BTreeMap<NodeId, u32> {
    let mut ordinal_of = BTreeMap::new();
    let mut c = hierarchy.get(parent).and_then(|h| h.first_child_id(parent));
    let mut ord: u32 = 0;
    while let Some(cc) = c {
        ordinal_of.insert(cc, ord);
        ord += 1;
        c = hierarchy
            .get(cc)
            .and_then(azul_core::styled_dom::NodeHierarchyItem::next_sibling_id);
    }
    ordinal_of
}

// +spec:display-property:697082 - outer display type determines principal box's role in flow layout
// (block vs inline) +spec:display-property:0d251b - Block-level elements: display 'block',
// 'list-item', 'table' generate block-level boxes +spec:display-property:9464be - block-level vs
// block container distinction: not all block-level boxes are block containers (e.g. replaced
// elements, flex containers)
#[must_use]
pub fn is_block_level(styled_dom: &StyledDom, node_id: NodeId) -> bool {
    // The table-internal boxes are here for what the callers ask - "may this
    // child be wrapped in an anonymous inline box?" - not because CSS calls
    // them block-level: a table's `<colgroup>` / `<col>` were missing, so the
    // reconciler (`cache::reconcile_recursive`) saw a table's [colgroup, tr]
    // as mixed content and wrapped the column group in an anonymous inline
    // box under the table, where the table grid never found it (no box, no
    // column widths from `<col>`).
    matches!(
        get_display_type(styled_dom, node_id),
        LayoutDisplay::Block
            | LayoutDisplay::FlowRoot
            | LayoutDisplay::Flex
            | LayoutDisplay::Grid
            | LayoutDisplay::Table
            | LayoutDisplay::TableCaption
            | LayoutDisplay::TableRow
            | LayoutDisplay::TableRowGroup
            | LayoutDisplay::TableHeaderGroup
            | LayoutDisplay::TableFooterGroup
            | LayoutDisplay::TableColumnGroup
            | LayoutDisplay::TableColumn
            | LayoutDisplay::TableCell
            | LayoutDisplay::ListItem
    )
}

/// Whether a DOM node is taken out of the flow by its `position`
/// (`absolute` / `fixed`, CSS 2.2 s9.6). Text nodes and `display: none`
/// nodes never are.
#[must_use]
pub(crate) fn is_out_of_flow_positioned(styled_dom: &StyledDom, node_id: NodeId) -> bool {
    let node_data_container = styled_dom.node_data.as_container();
    let Some(node_data) = node_data_container.get(node_id) else {
        return false;
    };
    if matches!(node_data.get_node_type(), NodeType::Text(_))
        || get_display_type(styled_dom, node_id) == LayoutDisplay::None
    {
        return false;
    }
    styled_dom
        .styled_nodes
        .as_container()
        .get(node_id)
        .is_some_and(|n| {
            get_position(styled_dom, node_id, &n.styled_node_state).is_absolute_or_fixed()
        })
}

/// For each of a block container's `children` (in order): whether it is
/// placed as a block-level box of the container (`true`) or goes into the
/// container's inline content (`false`) - THE rule every builder of
/// anonymous block boxes follows (the fresh tree's `process_block_children`
/// and anonymous table cells, the reconciler's `reconcile_recursive` and
/// `reconcile_table_children`, and `has_only_inline_children`).
///
/// CSS 2.2 s9.2.1.1: only IN-FLOW block-level boxes make a block container
/// wrap its inline content in anonymous block boxes. An absolutely
/// positioned box is out of flow: `<li>text<div style="position: absolute">`
/// stays ONE line (the `RichTextEditor`'s check item was two - WRITER6 N1).
/// Such a box goes with the inline content around it (as in Blink, where an
/// out-of-flow child joins its parent's current inline run); only where
/// there is none - between two blocks, or beside nothing but collapsible
/// white space - it stays a direct child of the container, so it never
/// makes an anonymous block of white space.
#[must_use]
pub(crate) fn in_flow_block_level_mask(styled_dom: &StyledDom, children: &[NodeId]) -> Vec<bool> {
    let out_of_flow: Vec<bool> = children
        .iter()
        .map(|&c| is_out_of_flow_positioned(styled_dom, c))
        .collect();
    let mut mask: Vec<bool> = children
        .iter()
        .zip(&out_of_flow)
        .map(|(&c, &oof)| !oof && is_block_level(styled_dom, c))
        .collect();
    // Each stretch between two in-flow block-level children is one inline
    // run: its out-of-flow block boxes join it only if it has content.
    let mut start = 0;
    for end in 0..=children.len() {
        if end < children.len() && !mask[end] {
            continue;
        }
        let has_inline_content = (start..end).any(|k| {
            !out_of_flow[k]
                && get_display_type(styled_dom, children[k]) != LayoutDisplay::None
                && !is_whitespace_only_text(styled_dom, children[k])
        });
        if !has_inline_content {
            for k in start..end {
                if out_of_flow[k] && is_block_level(styled_dom, children[k]) {
                    mask[k] = true;
                }
            }
        }
        start = end + 1;
    }
    mask
}

/// Whether a DOM node is floated (`float` not `none`).
fn is_floated(styled_dom: &StyledDom, node_id: NodeId) -> bool {
    styled_dom
        .styled_nodes
        .as_container()
        .get(node_id)
        .is_some_and(|n| !get_float(styled_dom, node_id, &n.styled_node_state).is_none())
}

/// CSS 2.2 s9.2.1.1 block-in-inline: whether `node_id` is an inline box (an
/// element with `display: inline`, not replaced, in flow, not floated) that
/// holds an in-flow block-level box - as a child, or inside another such
/// inline box (`<a href><img style="display: block"></a>`, every linked
/// picture of a newsletter; `<span><a><div>..</div></a></span>`).
#[must_use]
pub(crate) fn inline_holds_a_block(styled_dom: &StyledDom, node_id: NodeId) -> bool {
    let node_data_container = styled_dom.node_data.as_container();
    let Some(node_data) = node_data_container.get(node_id) else {
        return false;
    };
    if matches!(node_data.get_node_type(), NodeType::Text(_))
        || is_replaced_element(node_data)
        || !crate::solver3::getters::is_inline_box_display(get_display_type(styled_dom, node_id))
        || is_out_of_flow_positioned(styled_dom, node_id)
        || is_floated(styled_dom, node_id)
    {
        return false;
    }
    layout_children(styled_dom, node_id)
        .into_iter()
        .any(|child| {
            get_display_type(styled_dom, child) != LayoutDisplay::None
                && ((is_block_level(styled_dom, child)
                    && !is_out_of_flow_positioned(styled_dom, child)
                    && !is_floated(styled_dom, child))
                    || inline_holds_a_block(styled_dom, child))
        })
}

/// Whether the inline box `a`, broken around the blocks it holds (CSS 2.2
/// s9.2.1.1, [`split_inlines_around_blocks`]), goes on BEFORE and AFTER its
/// part that holds `node`: true where one of its in-flow blocks lies before
/// (after) `node` in document order. Its start edge (margin, border,
/// padding) belongs on its first part only, its end edge on its last.
/// `(false, false)` for an inline box that holds no block.
#[must_use]
pub(crate) fn inline_box_split_around(
    styled_dom: &StyledDom,
    a: NodeId,
    node: NodeId,
) -> (bool, bool) {
    if !inline_holds_a_block(styled_dom, a) {
        return (false, false);
    }
    let hierarchy = styled_dom.node_hierarchy.as_container();
    let (mut before, mut after) = (false, false);
    let mut stack: Vec<NodeId> = a.az_children(&hierarchy).collect();
    while let Some(n) = stack.pop() {
        if n == node {
            continue;
        }
        let splits = get_display_type(styled_dom, n) != LayoutDisplay::None
            && is_block_level(styled_dom, n)
            && !is_out_of_flow_positioned(styled_dom, n)
            && !is_floated(styled_dom, n);
        if splits {
            if n.index() < node.index() {
                before = true;
            } else {
                after = true;
            }
            // What the block holds is its own flow.
            continue;
        }
        stack.extend(n.az_children(&hierarchy));
    }
    (before, after)
}

/// A block container's `children` (in order, `display: none` already gone)
/// with every inline box that holds a block ([`inline_holds_a_block`])
/// replaced by its own children, recursively - the boxes the container's box
/// tree is built from, by the fresh tree (`process_block_children`, anonymous
/// table cells) and the reconciler (`reconcile_recursive`,
/// `reconcile_table_children`) alike.
///
/// CSS 2.2 s9.2.1.1: such an inline box "is broken around the block-level
/// box": the inline content before and after it goes into anonymous block
/// boxes (`in_flow_block_level_mask` then makes them), the block becomes
/// their sibling. The inline box keeps no layout box of its own here: its
/// style reaches the content around the block through the cascade (colour,
/// font, text decoration), its edges move the pen of its parts and its
/// background and border are painted around them by the display list, the
/// start edge on the first part and the end edge on the last
/// ([`inline_box_split_around`]).
#[must_use]
pub(crate) fn split_inlines_around_blocks(
    styled_dom: &StyledDom,
    children: Vec<NodeId>,
) -> Vec<NodeId> {
    fn push_split(styled_dom: &StyledDom, node_id: NodeId, out: &mut Vec<NodeId>) {
        if inline_holds_a_block(styled_dom, node_id) {
            for child in layout_children(styled_dom, node_id) {
                if get_display_type(styled_dom, child) != LayoutDisplay::None {
                    push_split(styled_dom, child, out);
                }
            }
        } else {
            out.push(node_id);
        }
    }
    if !children
        .iter()
        .any(|&child| inline_holds_a_block(styled_dom, child))
    {
        return children;
    }
    let mut out = Vec::with_capacity(children.len());
    for child in children {
        push_split(styled_dom, child, &mut out);
    }
    out
}

// +spec:display-property:23f111 - Inline-level elements: inline, inline-block, inline-table,
// inline-flex, inline-grid
/// Checks if a node is inline-level (including text nodes).
/// According to CSS spec, inline-level content includes:
///
/// - Elements with display: inline, inline-block, inline-table, inline-flex, inline-grid
/// - Text nodes
/// - Generated content
fn is_inline_level(styled_dom: &StyledDom, node_id: NodeId) -> bool {
    // Text nodes are always inline-level
    let node_data = &styled_dom.node_data.as_container()[node_id];
    if matches!(node_data.get_node_type(), NodeType::Text(_)) {
        return true;
    }

    // Check the display property. `inline list-item` is an inline box that is a list item: the
    // items of a list that are all of it are inline content of the list's one line, where they
    // were missing here and made the list a container of blocks (each item a line of its own).
    matches!(
        get_display_type(styled_dom, node_id),
        LayoutDisplay::Inline
            | LayoutDisplay::InlineListItem
            | LayoutDisplay::InlineBlock
            | LayoutDisplay::InlineBlockListItem
            | LayoutDisplay::InlineTable
            | LayoutDisplay::InlineFlex
            | LayoutDisplay::InlineGrid
    )
}

// +spec:display-property:c2520b - Block containers with only inline-level children establish IFC;
// mixed content gets anonymous block wrappers
/// Checks if a block container has only inline-level children.
/// According to CSS 2.2 Section 9.4.2: "An inline formatting context is established
/// by a block container box that contains no block-level boxes."
// +spec:display-property:75d642 - block container with only inline-level content establishes IFC
// +spec:display-property:c188d6 - IFC: all inline content within a containing block flows together
// as continuous text
pub(crate) fn has_only_inline_children(styled_dom: &StyledDom, node_id: NodeId) -> bool {
    let hierarchy = styled_dom.node_hierarchy.as_container();
    let Some(node_hier) = hierarchy.get(node_id) else {
        return false;
    };

    // Collect the children (sibling walk)
    let mut children = Vec::new();
    let mut current_child = node_hier.first_child_id(node_id);
    while let Some(child_id) = current_child {
        children.push(child_id);
        current_child = hierarchy
            .get(child_id)
            .and_then(azul_core::styled_dom::NodeHierarchyItem::next_sibling_id);
    }

    // A region establishes a block formatting context of the block-level
    // boxes of its flow (CSS Regions 1), and a child that went into a flow
    // is no child here.
    if crate::solver3::regions::document_has_named_flows(styled_dom) {
        if crate::solver3::regions::is_region(styled_dom, node_id) {
            return false;
        }
        children = crate::solver3::regions::flow_children(styled_dom, node_id, children);
    }

    // A `display: none` child generates no box (CSS 2.1 9.2.4: "The element
    // and its content generates no boxes at all"): it is no child here, as
    // it is none for `process_block_children`. Counted as "not inline", a
    // hidden child beside a paragraph's text (a `::before` with `content:
    // none`, a footnote mark that is turned off) made the paragraph a
    // container of blocks, its text an anonymous block inside it.
    children.retain(|&child| get_display_type(styled_dom, child) != LayoutDisplay::None);

    // If there are no children, it's not an IFC (it's empty)
    if children.is_empty() {
        return false;
    }

    // Every child inline-level - or an out-of-flow box that goes with the
    // inline content (`in_flow_block_level_mask`: CSS 2.2 s9.2.1.1, an
    // absolutely positioned child does not make its parent a block
    // container of blocks).
    // An inline box that holds a block is split around it (CSS 2.2
    // s9.2.1.1, `split_inlines_around_blocks`): its container is a block
    // container of anonymous blocks and that block.
    let mask = in_flow_block_level_mask(styled_dom, &children);
    children.iter().zip(mask).all(|(&child_id, block_level)| {
        !block_level
            && !inline_holds_a_block(styled_dom, child_id)
            && (is_inline_level(styled_dom, child_id)
                || is_out_of_flow_positioned(styled_dom, child_id))
    })
}

/// Pre-computes all CSS properties needed during layout for a single node.
///
/// This is called once per node during layout tree construction, avoiding
/// repeated style lookups during the actual layout pass (O(n) vs O(n²)).
fn compute_layout_style(styled_dom: &StyledDom, dom_id: NodeId) -> ComputedLayoutStyle {
    let styled_node_state = styled_dom
        .styled_nodes
        .as_container()
        .get(dom_id)
        .map_or_default(|n| n.styled_node_state);

    // Get display property
    let display = match get_display_property(styled_dom, Some(dom_id)) {
        MultiValue::Exact(d) => d,
        MultiValue::Auto | MultiValue::Initial | MultiValue::Inherit => LayoutDisplay::Block,
    };

    // Get position property
    let position = get_position(styled_dom, dom_id, &styled_node_state).unwrap_or_default();

    // Get float property
    let float = get_float(styled_dom, dom_id, &styled_node_state).unwrap_or_default();

    // Get overflow properties
    // +spec:overflow:48890c - overflow:hidden treated as overflow:clip on replaced elements
    let is_replaced = styled_dom.node_data.as_container()[dom_id].is_sized_replaced_node();
    let overflow_x = {
        let v = get_overflow_x(styled_dom, dom_id, &styled_node_state).unwrap_or_default();
        if is_replaced && v == LayoutOverflow::Hidden {
            LayoutOverflow::Clip
        } else {
            v
        }
    };
    let overflow_y = {
        let v = get_overflow_y(styled_dom, dom_id, &styled_node_state).unwrap_or_default();
        if is_replaced && v == LayoutOverflow::Hidden {
            LayoutOverflow::Clip
        } else {
            v
        }
    };

    // Get writing mode, direction, and text-orientation
    // +spec:writing-modes:2af307 - Propagate used writing-mode from <body> to <html> root
    let writing_mode = {
        let own_wm = get_writing_mode(styled_dom, dom_id, &styled_node_state).unwrap_or_default();
        let nd = &styled_dom.node_data.as_container()[dom_id];
        if matches!(nd.node_type, NodeType::Html) {
            // If root <html>, propagate writing-mode from first <body> child
            styled_dom
                .node_hierarchy
                .as_container()
                .get(dom_id)
                .and_then(|node| node.first_child_id(dom_id))
                .and_then(|child_id| {
                    let child_data = &styled_dom.node_data.as_container()[child_id];
                    if matches!(child_data.node_type, NodeType::Body) {
                        let child_state =
                            &styled_dom.styled_nodes.as_container()[child_id].styled_node_state;
                        Some(
                            get_writing_mode(styled_dom, child_id, child_state).unwrap_or_default(),
                        )
                    } else {
                        None
                    }
                })
                .unwrap_or(own_wm)
        } else {
            own_wm
        }
    };
    let direction = get_direction(styled_dom, dom_id, &styled_node_state).unwrap_or_default();
    let text_orientation =
        get_text_orientation(styled_dom, dom_id, &styled_node_state).unwrap_or_default();

    // Get text-align
    let text_align = get_text_align(styled_dom, dom_id, &styled_node_state).unwrap_or_default();

    // Get explicit width/height (None = auto)
    let width = match get_css_width(styled_dom, dom_id, &styled_node_state) {
        MultiValue::Exact(w) => Some(w),
        _ => None,
    };
    let height = match get_css_height(styled_dom, dom_id, &styled_node_state) {
        MultiValue::Exact(h) => Some(h),
        _ => None,
    };

    // Get min/max constraints
    let min_width = match get_css_min_width(styled_dom, dom_id, &styled_node_state) {
        MultiValue::Exact(v) => Some(v),
        _ => None,
    };
    let min_height = match get_css_min_height(styled_dom, dom_id, &styled_node_state) {
        MultiValue::Exact(v) => Some(v),
        _ => None,
    };
    let max_width = match get_css_max_width(styled_dom, dom_id, &styled_node_state) {
        MultiValue::Exact(v) => Some(v),
        _ => None,
    };
    let max_height = match get_css_max_height(styled_dom, dom_id, &styled_node_state) {
        MultiValue::Exact(v) => Some(v),
        _ => None,
    };

    ComputedLayoutStyle {
        display,
        position,
        float,
        overflow_x,
        overflow_y,
        writing_mode,
        direction,
        text_orientation,
        width,
        height,
        min_width,
        min_height,
        max_width,
        max_height,
        text_align,
    }
}

// hash_node_data() removed — replaced by NodeDataFingerprint::compute()

/// Helper function to get element's computed font-size
pub(crate) fn get_element_font_size(styled_dom: &StyledDom, dom_id: NodeId) -> f32 {
    {
        let _ = (0xC3_000001u32);
    } // 2-arg wrapper entered
    let node_state = styled_dom
        .styled_nodes
        .as_container()
        .get(dom_id)
        .map(|n| &n.styled_node_state)
        .copied()
        .unwrap_or_default();
    {
        let _ = (0xC3_000002u32);
    } // after node_state (clone); next = 3-arg call

    crate::solver3::getters::get_element_font_size(styled_dom, dom_id, &node_state)
}

/// Helper function to get parent's computed font-size
fn get_parent_font_size(styled_dom: &StyledDom, dom_id: NodeId) -> f32 {
    styled_dom
        .node_hierarchy
        .as_container()
        .get(dom_id)
        .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id)
        .map_or(DEFAULT_FONT_SIZE, |parent_id| {
            get_element_font_size(styled_dom, parent_id)
        })
}

/// Helper function to get root element's font-size
pub(crate) fn get_root_font_size(styled_dom: &StyledDom) -> f32 {
    // Root is always NodeId(0) in Azul
    get_element_font_size(styled_dom, NodeId::new(0))
}

/// Create a `ResolutionContext` for a given node
fn create_resolution_context(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    containing_block_size: Option<PhysicalSize>,
    viewport_size: LogicalSize,
) -> ResolutionContext {
    {
        let _ = (0xC1_000001u32);
    } // create_resolution_context entered
    let element_font_size = get_element_font_size(styled_dom, dom_id);
    {
        let _ = (0xC1_000002u32);
    } // after get_element_font_size
    let parent_font_size = get_parent_font_size(styled_dom, dom_id);
    {
        let _ = (0xC1_000003u32);
    } // after get_parent_font_size
    let root_font_size = get_root_font_size(styled_dom);
    {
        let _ = (0xC1_000004u32);
    } // after get_root_font_size

    ResolutionContext {
        vertical_writing_mode: false,
        element_font_size,
        parent_font_size,
        root_font_size,
        // +spec:box-model:ec6466 - percentage margins/padding resolve to 0 when containing block is
        // unknown (intrinsic sizing), breaking cyclic dependencies per css-sizing-3 §5.2.1
        containing_block_size: containing_block_size.unwrap_or(PhysicalSize::new(0.0, 0.0)),
        element_size: None, // Not yet laid out
        viewport_size: PhysicalSize::new(viewport_size.width, viewport_size.height),
    }
}

/// Result of collecting box properties from the styled DOM.
struct CollectedBoxProps {
    unresolved: crate::solver3::geometry::UnresolvedBoxProps,
    resolved: BoxProps,
}

/// Collects box properties from the styled DOM and returns both unresolved and resolved forms.
///
/// The unresolved form stores the raw CSS values for later re-resolution when
/// the containing block size is known. The resolved form is an initial resolution
/// using `viewport_size` for viewport-relative units.
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine
                                 // (one branch per case)
fn collect_box_props(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
    viewport_size: LogicalSize,
) -> CollectedBoxProps {
    use azul_css::props::style::border::BorderStyle;

    use crate::solver3::geometry::{UnresolvedBoxProps, UnresolvedEdge, UnresolvedMargin};
    #[allow(clippy::wildcard_imports)]
    // widget/render module pulls in the css property/value types it builds with
    use crate::solver3::getters::*;
    // before create_node step A is the diverging call.
    {
        let _ = (0xC0_000001u32);
    } // entered

    let node_data = &styled_dom.node_data.as_container()[dom_id];

    // Get styled node state
    let node_state = styled_dom
        .styled_nodes
        .as_container()
        .get(dom_id)
        .map(|n| &n.styled_node_state)
        .copied()
        .unwrap_or_default();
    {
        let _ = (0xC0_000002u32);
    } // after node_state (clone)

    // Create resolution context for this element
    // Note: containing_block_size is None here because we don't have it yet
    // This is fine for initial resolution - will be re-resolved during layout
    let context = create_resolution_context(styled_dom, dom_id, None, viewport_size);
    {
        let _ = (0xC0_000003u32);
    } // after create_resolution_context

    // Read margin values from styled_dom
    let margin_top_mv = get_css_margin_top(styled_dom, dom_id, &node_state);
    {
        let _ = (0xC0_000004u32);
    } // after get_css_margin_top
    let margin_right_mv = get_css_margin_right(styled_dom, dom_id, &node_state);
    let margin_bottom_mv = get_css_margin_bottom(styled_dom, dom_id, &node_state);
    let margin_left_mv = get_css_margin_left(styled_dom, dom_id, &node_state);

    // Convert MultiValue to UnresolvedMargin
    let to_unresolved_margin = |mv: &MultiValue<PixelValue>| -> UnresolvedMargin {
        match mv {
            MultiValue::Auto => UnresolvedMargin::Auto,
            MultiValue::Exact(pv) => UnresolvedMargin::Length(*pv),
            _ => UnresolvedMargin::Zero,
        }
    };

    // Build unresolved margins
    let unresolved_margin = UnresolvedEdge {
        top: to_unresolved_margin(&margin_top_mv),
        right: to_unresolved_margin(&margin_right_mv),
        bottom: to_unresolved_margin(&margin_bottom_mv),
        left: to_unresolved_margin(&margin_left_mv),
    };
    {
        let _ = (0xC0_000005u32);
    } // after margin block

    // Read padding values
    let padding_top_mv = get_css_padding_top(styled_dom, dom_id, &node_state);
    let padding_right_mv = get_css_padding_right(styled_dom, dom_id, &node_state);
    let padding_bottom_mv = get_css_padding_bottom(styled_dom, dom_id, &node_state);
    let padding_left_mv = get_css_padding_left(styled_dom, dom_id, &node_state);

    // Convert MultiValue to PixelValue (default to 0px)
    let to_pixel_value = |mv: MultiValue<PixelValue>| -> PixelValue {
        match mv {
            MultiValue::Exact(pv) => pv,
            _ => PixelValue::const_px(0),
        }
    };

    // Build unresolved padding
    let unresolved_padding = UnresolvedEdge {
        top: to_pixel_value(padding_top_mv),
        right: to_pixel_value(padding_right_mv),
        bottom: to_pixel_value(padding_bottom_mv),
        left: to_pixel_value(padding_left_mv),
    };
    {
        let _ = (0xC0_000056u32);
    } // after padding getters+values, before get_display_type

    // +spec:table-layout:038f9d - padding does not apply to table-row-group, table-header-group,
    // table-footer-group, table-row, table-column-group, table-column Non-cell internal table
    // elements (rows, row groups, columns, column groups) do not have padding. 0xC0_57<dt> the
    // CALL returned (dt = LayoutDisplay discriminant) and the MATCH below diverges; if it stays
    // 0x56, get_display_type (the enum extraction) itself diverges. M12.7 NOTE:
    // get_display_type RETURNS a valid dt here (captured =2), but the code immediately after
    // diverges — and replacing the `match` below with a branchless bitmask test did NOT help
    // (so it's NOT the multi-way-branch codegen). So the get_display_type CALL corrupts the
    // caller frame / control flow (same class as create_node's return 0→48704), specific to
    // ENUM-returning getters (pixel getters like get_css_margin_* lift fine). Remill-level. The
    // match is kept (original).
    let unresolved_padding = match get_display_type(styled_dom, dom_id) {
        LayoutDisplay::TableRow
        | LayoutDisplay::TableRowGroup
        | LayoutDisplay::TableHeaderGroup
        | LayoutDisplay::TableFooterGroup
        | LayoutDisplay::TableColumn
        | LayoutDisplay::TableColumnGroup => UnresolvedEdge {
            top: PixelValue::const_px(0),
            right: PixelValue::const_px(0),
            bottom: PixelValue::const_px(0),
            left: PixelValue::const_px(0),
        },
        _ => unresolved_padding,
    };
    {
        let _ = (0xC0_000006u32);
    } // after padding block

    // Read border values
    let border_top_mv = get_css_border_top_width(styled_dom, dom_id, &node_state);
    let border_right_mv = get_css_border_right_width(styled_dom, dom_id, &node_state);
    let border_bottom_mv = get_css_border_bottom_width(styled_dom, dom_id, &node_state);
    let border_left_mv = get_css_border_left_width(styled_dom, dom_id, &node_state);

    // +spec:box-model:17c0e0 - computed border-width is 0 if border-style is none or hidden
    // +spec:box-model:5d2b66 - border-style none/hidden means no border
    // CSS 2.2 §8.5.1: "Computed value: absolute length; '0' if the border style is 'none' or
    // 'hidden'" - applied by `getters::used_border_width` below.

    // Read border styles to check if widths should be zeroed.
    // FAST PATH: compact cache returns styles directly for normal state — no
    // cascade walks. Prior code here did 4 cascade walks × 586 nodes.
    let (bs_top, bs_right, bs_bottom, bs_left) = {
        let cache_ptr = &styled_dom.css_property_cache.ptr;
        if node_state.is_normal() {
            cache_ptr.compact_cache.as_ref().map_or_else(
                || {
                    (
                        cache_ptr
                            .get_border_top_style(node_data, &dom_id, &node_state)
                            .and_then(|v| v.get_property())
                            .map_or(BorderStyle::None, |s| s.inner),
                        cache_ptr
                            .get_border_right_style(node_data, &dom_id, &node_state)
                            .and_then(|v| v.get_property())
                            .map_or(BorderStyle::None, |s| s.inner),
                        cache_ptr
                            .get_border_bottom_style(node_data, &dom_id, &node_state)
                            .and_then(|v| v.get_property())
                            .map_or(BorderStyle::None, |s| s.inner),
                        cache_ptr
                            .get_border_left_style(node_data, &dom_id, &node_state)
                            .and_then(|v| v.get_property())
                            .map_or(BorderStyle::None, |s| s.inner),
                    )
                },
                |cc| {
                    let idx = dom_id.index();
                    (
                        cc.get_border_top_style(idx),
                        cc.get_border_right_style(idx),
                        cc.get_border_bottom_style(idx),
                        cc.get_border_left_style(idx),
                    )
                },
            )
        } else {
            (
                cache_ptr
                    .get_border_top_style(node_data, &dom_id, &node_state)
                    .and_then(|v| v.get_property())
                    .map_or(BorderStyle::None, |s| s.inner),
                cache_ptr
                    .get_border_right_style(node_data, &dom_id, &node_state)
                    .and_then(|v| v.get_property())
                    .map_or(BorderStyle::None, |s| s.inner),
                cache_ptr
                    .get_border_bottom_style(node_data, &dom_id, &node_state)
                    .and_then(|v| v.get_property())
                    .map_or(BorderStyle::None, |s| s.inner),
                cache_ptr
                    .get_border_left_style(node_data, &dom_id, &node_state)
                    .and_then(|v| v.get_property())
                    .map_or(BorderStyle::None, |s| s.inner),
            )
        }
    };

    // Build unresolved border: zero when the style is none or hidden, the
    // declared width, else `medium` (a style alone has a 3px border) - the one
    // rule the painter's `get_border_info` uses too.
    let used_border_width = used_border_width;
    let unresolved_border = UnresolvedEdge {
        top: used_border_width(border_top_mv, bs_top),
        right: used_border_width(border_right_mv, bs_right),
        bottom: used_border_width(border_bottom_mv, bs_bottom),
        left: used_border_width(border_left_mv, bs_left),
    };
    {
        let _ = (0xC0_000007u32);
    } // after border block (incl is_normal/compact_cache fast-path)

    // +spec:box-model:8538a9 - Internal table elements do not have margins (CSS 2.2 §17.5)
    // "These boxes have content and borders and cells have padding as well.
    //  Internal table elements do not have margins."
    // +spec:box-model:b4923a - Internal table elements do not have margins (CSS 2.2 § 17.5)
    // +spec:box-model:0a9f8e - Internal table elements do not have margins (CSS 2.2 § 17.5)
    let display_type = get_display_type(styled_dom, dom_id);
    let unresolved_margin = match display_type {
        LayoutDisplay::TableRow
        | LayoutDisplay::TableRowGroup
        | LayoutDisplay::TableHeaderGroup
        | LayoutDisplay::TableFooterGroup
        | LayoutDisplay::TableCell
        | LayoutDisplay::TableColumn
        | LayoutDisplay::TableColumnGroup => UnresolvedEdge {
            top: UnresolvedMargin::Zero,
            right: UnresolvedMargin::Zero,
            bottom: UnresolvedMargin::Zero,
            left: UnresolvedMargin::Zero,
        },
        // +spec:box-model:1197a5 - height property does not apply to non-replaced inline elements;
        // vertical margins zeroed +spec:replaced-elements:f07118 - non-replaced elements
        // have rendering dictated by CSS model "These properties apply to all elements, but
        // vertical margins will not have  any effect on non-replaced inline elements."
        LayoutDisplay::Inline | LayoutDisplay::InlineListItem => {
            let is_replaced = node_data.is_sized_replaced_node();
            if is_replaced {
                unresolved_margin
            } else {
                UnresolvedEdge {
                    top: UnresolvedMargin::Zero,
                    bottom: UnresolvedMargin::Zero,
                    ..unresolved_margin
                }
            }
        }
        _ => unresolved_margin,
    };

    // Build the UnresolvedBoxProps
    let unresolved = UnresolvedBoxProps {
        margin: unresolved_margin,
        padding: unresolved_padding,
        border: unresolved_border,
        // Percentage basis axis for margin/padding (writing-modes-4 §7.2).
        vertical_writing_mode: matches!(
            get_writing_mode(styled_dom, dom_id, &node_state),
            MultiValue::Exact(
                azul_css::props::layout::wrapping::LayoutWritingMode::VerticalRl
                    | azul_css::props::layout::wrapping::LayoutWritingMode::VerticalLr
            )
        ),
        // CSS `zoom` scales the absolute box lengths (LAYOUT7).
        zoom: get_effective_zoom(styled_dom, dom_id),
        root_zoom: get_effective_zoom(styled_dom, NodeId::new(0)),
    };

    // Create initial resolution params (with viewport as containing block for now)
    let params = crate::solver3::geometry::ResolutionParams {
        containing_block: viewport_size,
        viewport_size,
        element_font_size: context.parent_font_size,
        root_font_size: context.root_font_size,
    };

    // Resolve to get initial box_props
    let resolved = unresolved.resolve(&params);

    if let Some(msgs) = debug_messages.as_mut() {
        msgs.push(LayoutDebugMessage::box_props(format!(
            "[BOX] node[{}] {:?} pad=[{:.1} {:.1} {:.1} {:.1}] mar=[{:.1} {:.1} {:.1} {:.1}] \
             bor=[{:.1} {:.1} {:.1} {:.1}]",
            dom_id.index(),
            node_data.node_type,
            resolved.padding.top,
            resolved.padding.right,
            resolved.padding.bottom,
            resolved.padding.left,
            resolved.margin.top,
            resolved.margin.right,
            resolved.margin.bottom,
            resolved.margin.left,
            resolved.border.top,
            resolved.border.right,
            resolved.border.bottom,
            resolved.border.left,
        )));

        let has_vh = match &unresolved_margin.top {
            UnresolvedMargin::Length(pv) => pv.metric == azul_css::props::basic::SizeMetric::Vh,
            _ => false,
        };
        if has_vh || resolved.margin.top > 0.0 || resolved.margin.left > 0.0 {
            msgs.push(LayoutDebugMessage::box_props(format!(
                "NodeId {:?} ({:?}): unresolved_margin_top={:?}, resolved_margin_top={:.2}, \
                 viewport_size={:?}",
                dom_id,
                node_data.node_type,
                unresolved_margin.top,
                resolved.margin.top,
                viewport_size
            )));
        }

        msgs.push(LayoutDebugMessage::box_props(format!(
            "NodeId {:?} ({:?}): margin_auto: left={}, right={}, top={}, bottom={} | \
             margin_left={:?}",
            dom_id,
            node_data.node_type,
            resolved.margin_auto.left,
            resolved.margin_auto.right,
            resolved.margin_auto.top,
            resolved.margin_auto.bottom,
            unresolved_margin.left
        )));

        if matches!(node_data.node_type, NodeType::Body) {
            msgs.push(LayoutDebugMessage::box_props(format!(
                "Body margin resolved: top={:.2}, right={:.2}, bottom={:.2}, left={:.2}",
                resolved.margin.top,
                resolved.margin.right,
                resolved.margin.bottom,
                resolved.margin.left
            )));
        }
    }

    CollectedBoxProps {
        unresolved,
        resolved,
    }
}

/// CSS 2.2 Section 17.2.1 - Anonymous box generation, Stage 1:
///
/// "Remove all irrelevant boxes. These are boxes that do not contain table-related boxes
/// and do not themselves have 'display' set to a table-related value. In this context,
/// 'irrelevant boxes' means anonymous inline boxes that contain only white space."
///
/// Checks if a DOM node is whitespace-only text (for table anonymous box generation).
/// Returns true if the node is a text node containing only whitespace characters
/// that would be collapsed away by the white-space property.
// according to the 'white-space' property does not generate any anonymous inline boxes
// (CSS2§9.2.2.1)
#[must_use]
pub fn is_whitespace_only_text(styled_dom: &StyledDom, node_id: NodeId) -> bool {
    let binding = styled_dom.node_data.as_container();
    let node_data = binding.get(node_id);
    if let Some(data) = node_data {
        if let NodeType::Text(text) = data.get_node_type() {
            // Check if the text contains only CSS document white space characters
            // Per CSS Text 3 §4.1: document white space = U+0020, U+0009, segment breaks
            if !text
                .chars()
                .all(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C'))
            {
                return false;
            }
            // Per CSS2§9.2.2.1: "White space content that would subsequently be
            // collapsed away according to the 'white-space' property does not
            // generate any anonymous inline boxes."
            // For white-space: pre / pre-wrap / break-spaces, whitespace is preserved
            // and should NOT be treated as collapsible.
            let white_space = styled_dom.styled_nodes.as_container().get(node_id).map_or(
                StyleWhiteSpace::Normal,
                |n| match get_white_space_property(styled_dom, node_id, &n.styled_node_state) {
                    MultiValue::Exact(ws) => ws,
                    _ => StyleWhiteSpace::Normal,
                },
            );
            return match white_space {
                // These values collapse whitespace — whitespace-only text is collapsible
                StyleWhiteSpace::Normal | StyleWhiteSpace::Nowrap | StyleWhiteSpace::PreLine => {
                    true
                }
                // These values preserve whitespace — whitespace-only text is NOT collapsible
                StyleWhiteSpace::Pre | StyleWhiteSpace::PreWrap | StyleWhiteSpace::BreakSpaces => {
                    false
                }
            };
        }
    }

    false
}

/// Anonymous box generation: is this node a whitespace-only text child that
/// must NOT generate a box for this kind of parent?
///
/// - CSS 2.2 section 17.2.1 (tables): whitespace between table structural elements is "irrelevant"
///   and generates nothing.
/// - css-flexbox-1 section 4: "an anonymous flex item that contains only white space is not
///   rendered".
/// - css-grid-1 section 6: same rule for grid items.
///
/// Without the flex/grid arms, every newline between `<div>` children of a
/// grid container became an anonymous grid ITEM, occupying auto-placement
/// cells: grid-minmax-fr-001 rendered its 9 items in a checkerboard with
/// phantom gaps and overflow rows.
fn should_skip_for_table_structure(
    styled_dom: &StyledDom,
    node_id: NodeId,
    parent_display: LayoutDisplay,
) -> bool {
    matches!(
        parent_display,
        LayoutDisplay::Table
            | LayoutDisplay::InlineTable
            | LayoutDisplay::TableRowGroup
            | LayoutDisplay::TableHeaderGroup
            | LayoutDisplay::TableFooterGroup
            | LayoutDisplay::TableRow
            | LayoutDisplay::Grid
            | LayoutDisplay::InlineGrid
            | LayoutDisplay::Flex
            | LayoutDisplay::InlineFlex
    ) && is_whitespace_only_text(styled_dom, node_id)
}

/// The children of a table-structural parent (table, row group, row) that
/// take part in its box tree, in order (CSS 2.2 17.2.1 rule 1): a
/// whitespace-only text child is "irrelevant" and dropped only when its
/// nearest non-whitespace siblings on BOTH sides (where there are any) are
/// table-internal boxes or captions - the newlines between `<tr>`s and
/// `<td>`s. Between inline-level children it is a space of the anonymous
/// cell that wraps them, kept (WPT css-tables whitespace-001,
/// anonymous-table-ws-001). Any other parent's list comes back as it is.
///
/// The one rule for both tree builders: the reconciler
/// (`cache::reconcile_recursive`) and [`LayoutTreeBuilder`]'s
/// `process_table_level_children`.
pub(crate) fn table_relevant_children(
    styled_dom: &StyledDom,
    parent_display: LayoutDisplay,
    children: Vec<NodeId>,
) -> Vec<NodeId> {
    if !matches!(
        parent_display,
        LayoutDisplay::Table
            | LayoutDisplay::InlineTable
            | LayoutDisplay::TableRowGroup
            | LayoutDisplay::TableHeaderGroup
            | LayoutDisplay::TableFooterGroup
            | LayoutDisplay::TableRow
    ) {
        return children;
    }
    // (For a table-structural parent: "whitespace-only text".)
    let is_ws = |id: NodeId| should_skip_for_table_structure(styled_dom, id, parent_display);
    let internal_or_caption = |id: NodeId| {
        matches!(
            get_display_type(styled_dom, id),
            LayoutDisplay::TableRowGroup
                | LayoutDisplay::TableHeaderGroup
                | LayoutDisplay::TableFooterGroup
                | LayoutDisplay::TableRow
                | LayoutDisplay::TableCell
                | LayoutDisplay::TableColumn
                | LayoutDisplay::TableColumnGroup
                | LayoutDisplay::TableCaption
        )
    };
    let keep: Vec<bool> = (0..children.len())
        .map(|i| {
            if !is_ws(children[i]) {
                return true;
            }
            let before = children[..i].iter().rev().copied().find(|&s| !is_ws(s));
            let after = children[i + 1..].iter().copied().find(|&s| !is_ws(s));
            !(before.is_none_or(internal_or_caption) && after.is_none_or(internal_or_caption))
        })
        .collect();
    children
        .into_iter()
        .zip(keep)
        .filter_map(|(id, keep)| keep.then_some(id))
        .collect()
}

/// Returns true if the given display type is a "proper table child" of a table/inline-table box.
/// Per CSS 2.2 §17.2.1, proper table children are: table-row-group, table-header-group,
/// table-footer-group, table-row, table-column-group, table-column, table-caption.
pub(crate) const fn is_proper_table_child(display: LayoutDisplay) -> bool {
    matches!(
        display,
        LayoutDisplay::TableRowGroup
            | LayoutDisplay::TableHeaderGroup
            | LayoutDisplay::TableFooterGroup
            | LayoutDisplay::TableRow
            | LayoutDisplay::TableColumnGroup
            | LayoutDisplay::TableColumn
            | LayoutDisplay::TableCaption
    )
}

// Determines the display type of a node based on its tag and CSS properties.
// Delegates to getters::get_display_property which uses the compact cache fast path.
// M12.7 ROOT: get_display_type (and every layout enum getter) mis-lifts to wasm via the
// remill enum-return/decode path — the geometry-chain blocker. FOUR Rust workarounds all
// FAILED to advance (none reached collect_box_props past get_display_type):
//   1. skip the get_css_property! enum compact-cache fast path  → no change
//   2. replace the LayoutDisplay `match` with a branchless bitmask → no change
//   3. #[inline(never)] (wrap the call w/ enforce_sp_preservation) → made it diverge earlier
//   4. bypass MultiValue<LayoutDisplay> by reading cc.get_display() directly → diverges earlier
// So it is NOT the match codegen, NOT the MultiValue wrapper, NOT a frame/SP issue — it is
// the lift of a fn RETURNING a small fieldless enum (LayoutDisplay) corrupting control flow
// (pixel/i16-returning getters lift fine). Needs the remill m12-q-reg-x8-sret fork's
// enum-return handling — not fixable in Rust. (Original kept.)
#[must_use]
pub fn get_display_type(styled_dom: &StyledDom, node_id: NodeId) -> LayoutDisplay {
    use crate::solver3::getters::get_display_property;

    // A `<transient-window>` takes part in its PARENT's layout only while it
    // is docked INLINE (`dock="inline"`, not torn off - see
    // `transient::TransientDocks`). Otherwise it is nothing here: closed, it
    // is nothing at all; open as a popup or torn off, its subtree is laid out
    // as the root of its OWN window, and laying it out here as well would
    // render the content twice. `display: none` is the one choke point every
    // child-collection honours, which is why it is decided here and not in
    // each of them.
    if let Some(NodeType::TransientWindow(cfg)) = styled_dom
        .node_data
        .as_container()
        .get(node_id)
        .map(NodeData::get_node_type)
    {
        if !transient_node_is_shown(node_id, cfg) {
            return LayoutDisplay::None;
        }
    }

    // A list item's `::marker` node is in the item's line only in an inline
    // list item. A block list item lays its marker out itself (the marker
    // box `create_marker_pseudo_element` makes) and only takes its style
    // from the node, so the node is nothing in the item's content.
    let is_marker = matches!(
        styled_dom
            .node_data
            .as_container()
            .get(node_id)
            .map(NodeData::get_node_type),
        Some(NodeType::Marker)
    );
    if is_marker {
        let host = styled_dom.node_hierarchy.as_container()[node_id].parent_id();
        let in_line = host.is_some_and(|h| {
            get_display_property(styled_dom, Some(h)).unwrap_or(LayoutDisplay::Inline)
                == LayoutDisplay::InlineListItem
        });
        if !in_line {
            return LayoutDisplay::None;
        }
    }

    get_display_property(styled_dom, Some(node_id)).unwrap_or(LayoutDisplay::Inline)
}

// ---------------------------------------------------------------------------
// Inline-docked transient windows: the per-pass dock set
// ---------------------------------------------------------------------------

// OPEN, the owner's question (see the report of refactor/statics-solver): the pass's docking
// state is read by ~50 call sites of `get_display_type` and `layout_children`, free functions
// that take no context; it needs a handle threaded to each of them, or a home beside the cascade
// context of the `StyledDom` (azul-core).
thread_local! {
    /// The docking state of the layout pass running on this thread (set by
    /// [`with_transient_docks`] for exactly the duration of a solver call).
    /// `None` outside a pass: nodes are then judged by their config alone.
    static TRANSIENT_DOCKS: core::cell::RefCell<Option<crate::transient::TransientDocks>> =
        const { core::cell::RefCell::new(None) };
}

/// Run `f` with `docks` as the current pass's docking state. Every solver
/// entry (`LayoutWindow`'s `layout_document` call) wraps itself in this so
/// the 25 `get_display_type` call sites and the five child-collection sites
/// agree on which `<transient-window>` is inline and where it is grafted.
/// Nests safely (the previous value is restored) and is per thread, so
/// parallel headless layouts do not see each other's docks.
pub fn with_transient_docks<R>(
    docks: crate::transient::TransientDocks,
    f: impl FnOnce() -> R,
) -> R {
    let previous = TRANSIENT_DOCKS.with(|d| d.replace(Some(docks)));
    struct Restore(Option<crate::transient::TransientDocks>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let prev = self.0.take();
            TRANSIENT_DOCKS.with(|d| *d.borrow_mut() = prev);
        }
    }
    let _restore = Restore(previous);
    f()
}

/// Is the `<transient-window>` `node` part of this window's layout this pass: inline
/// content of its parent, or an overlay over the page ([`crate::transient::TransientDocks::shows`])?
fn transient_node_is_shown(
    node: NodeId,
    cfg: &azul_core::transient::TransientWindowConfig,
) -> bool {
    TRANSIENT_DOCKS.with(|d| match d.borrow().as_ref() {
        Some(docks) => docks.shows(node, cfg),
        None => cfg.dock == azul_core::transient::TransientDock::Inline && cfg.open && !cfg.torn,
    })
}

/// The insets `[top, right, bottom, left]` of `node` against a viewport of `viewport_size` when it
/// is an overlay (a `<transient-window>` presented inside its window,
/// [`crate::transient::OverlayBox`]); `None` for every other node. Read where the solver resolves
/// the insets of an out-of-flow box: the one place, whoever asks.
#[must_use]
pub(crate) fn overlay_insets_of(node: NodeId, viewport_size: LogicalSize) -> Option<[f32; 4]> {
    TRANSIENT_DOCKS.with(|d| {
        d.borrow()
            .as_ref()
            .filter(|docks| !docks.overlay.is_empty())
            .and_then(|docks| docks.overlay_insets(node, viewport_size))
    })
}

/// The children `parent` lays out, in order: its DOM children, minus any
/// inline transient window that was dropped onto another zone, plus the
/// inline transient windows dropped onto `parent` itself (appended last).
/// THE child-collection helper: every site that used to iterate
/// `az_children` directly goes through here, so a grafted panel is a child
/// of its zone for block, flex, grid, table and `display: contents`
/// processing alike.
#[must_use]
pub fn layout_children(styled_dom: &StyledDom, parent: NodeId) -> Vec<NodeId> {
    let hierarchy = styled_dom.node_hierarchy.as_container();
    if hierarchy.get(parent).is_none() {
        return Vec::new(); // an id past the arena: no children, no panic
    }
    let children = TRANSIENT_DOCKS.with(|d| {
        let borrow = d.borrow();
        match borrow.as_ref() {
            Some(docks) if !docks.inline.is_empty() => {
                let mut out: Vec<NodeId> = parent
                    .az_children(&hierarchy)
                    .filter(|c| !docks.moved_away_from(*c, parent))
                    .collect();
                out.extend(docks.grafted_onto(parent, styled_dom));
                out
            }
            _ => parent.az_children(&hierarchy).collect(),
        }
    });
    // Named flows (CSS Regions 1): what goes into a flow leaves its parent,
    // and a region lays out its flow's content, not its own children.
    if crate::solver3::regions::document_has_named_flows(styled_dom) {
        crate::solver3::regions::flow_children(styled_dom, parent, children)
    } else {
        children
    }
}

// +spec:display-contents:95faa5 - blockification has no effect on none/contents (other => other)
// +spec:display-property:f68848 - Automatic box type transformations: blockification of computed
// display values
/// Blockify a display type per CSS Display 3 §2.7.
// +spec:display-property:760c5f - blockification sets computed outer display type to block
/// +spec:display-property:d50f70 - blockification affects computed values, determining principal
/// box type only // +spec:inline-block:692e44 - blockification of inline-block per CSS2
/// compatibility
// +spec:display-property:c3aca2 - inline-block blockifies to block, not flow-root
// +spec:display-property:ee2d65 - blockification of inline-level display types (CSS Display 3 §2.7)
// +spec:display-property:e4a8b7 - layout-internal boxes blockified to flow (block container)
/// CSS Flexbox §3: flex items with table-internal display values
/// (table-cell, table-row, table-row-group, table-header-group, table-footer-group,
/// table-column, table-column-group, table-caption) are blockified to display:block
/// before anonymous table box generation can occur. E.g. two consecutive
/// display:table-cell flex items become two separate display:block flex items.
fn blockify_flex_item_if_table_internal(nodes: &mut [LayoutNode], node_idx: usize) {
    if let Some(node) = nodes.get_mut(node_idx) {
        let is_table_internal = matches!(
            node.formatting_context,
            FormattingContext::TableCell
                | FormattingContext::TableRow
                | FormattingContext::TableRowGroup
                | FormattingContext::TableColumnGroup
                | FormattingContext::TableCaption
                | FormattingContext::Table
        );
        if is_table_internal {
            node.formatting_context = FormattingContext::Block {
                establishes_new_context: true,
            };
        }
    }
}

/// Returns true if the node is a replaced element per CSS Display 3 Appendix B.
/// Replaced elements (img, canvas, embed, object, audio, video, input, textarea,
/// select, br, wbr, meter, progress, virtual views, web views) cannot be
/// un-boxed by `display: contents` and always establish an independent
/// formatting context.
pub(crate) const fn is_replaced_element(node_data: &NodeData) -> bool {
    matches!(
        node_data.get_node_type(),
        NodeType::Image(_)
            | NodeType::VirtualView
            | NodeType::WebView(_)
            | NodeType::Br
            | NodeType::Wbr
            | NodeType::Meter
            | NodeType::Progress
            | NodeType::Canvas
            | NodeType::Embed
            | NodeType::Object
            | NodeType::Audio
            | NodeType::Video
            | NodeType::Input
            | NodeType::TextArea
            | NodeType::Select
    )
}

// +spec:display-property:285fe7 - block box establishing a BFC (block-level block container with
// new BFC)
/// **Corrected:** Checks for all conditions that create a new Block Formatting Context.
/// A BFC contains floats and prevents margin collapse.
fn establishes_new_block_formatting_context(styled_dom: &StyledDom, node_id: NodeId) -> bool {
    // CSS Regions 1: a region establishes a new block formatting context.
    if crate::solver3::regions::is_region(styled_dom, node_id) {
        return true;
    }
    let display = get_display_type(styled_dom, node_id);
    if matches!(
        display,
        LayoutDisplay::InlineBlock
            | LayoutDisplay::InlineBlockListItem
            | LayoutDisplay::TableCell
            | LayoutDisplay::TableCaption
            | LayoutDisplay::FlowRoot
    ) {
        return true;
    }

    if let Some(styled_node) = styled_dom.styled_nodes.as_container().get(node_id) {
        // Only an EXPLICIT overflow of hidden/scroll/auto establishes a BFC. The
        // initial value is `visible` (no BFC), so an unset overflow — which the
        // slow cascade path returns as the `MultiValue::Auto` "not set" sentinel —
        // must NOT trigger one (`!is_visible_or_clip()` wrongly did, since the
        // sentinel is neither visible nor clip).
        let overflow_x = get_overflow_x(styled_dom, node_id, &styled_node.styled_node_state);
        let overflow_y = get_overflow_y(styled_dom, node_id, &styled_node.styled_node_state);
        if overflow_x.establishes_bfc() || overflow_y.establishes_bfc() {
            return true;
        }

        let position = get_position(styled_dom, node_id, &styled_node.styled_node_state);
        if position.is_absolute_or_fixed() {
            return true;
        }

        let float = get_float(styled_dom, node_id, &styled_node.styled_node_state);
        if !float.is_none() {
            return true;
        }
    }

    // CSS Writing Modes 4 § 3.2: block container with different writing-mode than parent
    // establishes BFC
    if let Some(styled_node) = styled_dom.styled_nodes.as_container().get(node_id) {
        let hierarchy = styled_dom.node_hierarchy.as_container();
        if let Some(parent_dom_id) = hierarchy[node_id].parent_id() {
            let parent_state =
                &styled_dom.styled_nodes.as_container()[parent_dom_id].styled_node_state;
            let child_wm = get_writing_mode(styled_dom, node_id, &styled_node.styled_node_state)
                .unwrap_or_default();
            let parent_wm =
                get_writing_mode(styled_dom, parent_dom_id, parent_state).unwrap_or_default();
            if child_wm != parent_wm {
                return true;
            }
        }
    }

    // +spec:replaced-elements:4f494d - replaced elements always establish an independent formatting
    // context
    let node_data = &styled_dom.node_data.as_container()[node_id];
    if is_replaced_element(node_data) {
        return true;
    }

    // The root element (<html>) also establishes a BFC.
    if styled_dom.root.into_crate_internal() == Some(node_id) {
        return true;
    }

    false
}

// +spec:display-property:0d93f1 - maps display value to box generation (principal box, none, or
// contents)
/// Like `determine_formatting_context`, but uses an explicit (possibly blockified) display type
/// instead of reading it from the DOM. Used when blockification changes the display.
// +spec:display-property:80f43f - inner display type defines formatting context for non-replaced
// elements +spec:display-property:46e71c - Maps outer display (block/inline) and inner display
// (flow/flow-root/table/flex/grid) to FormattingContext +spec:display-property:aa582d - maps
// display types to formatting contexts (inline-level, block-level, atomic inline, block container)
#[allow(clippy::match_same_arms)]
// enum/value mapping/dispatch table: one arm per input variant (or cross-type bindings that can't
// merge)
/// A CHILDLESS block that is (or sits inside) a `contenteditable` editing host
/// still establishes an inline formatting context.
///
/// `layout_ifc` keeps ONE line box — the editing-host strut — for an IFC root
/// with no inline content that is editable: the line the caret stands on, the
/// height `display_list::empty_editable_caret_rect` paints into, and the box a
/// click has to land in. A block with NO CHILDREN AT ALL never reached that
/// code, because `has_only_inline_children` answers false for "no children"
/// (an empty box is neither inline nor block content), so the box became a
/// Block FC and collapsed to zero height.
///
/// A brand-new document is exactly one such box: an empty `<p>` inside the
/// editable content root. With no line box there was nothing to click, nothing
/// to paint a caret on, and no way to start typing — you could only get a
/// caret into a document that already had text in it.
///
/// Non-editable empty blocks are untouched: they keep collapsing to nothing.
fn is_empty_editing_host_line(styled_dom: &StyledDom, node_id: NodeId) -> bool {
    let hierarchy = styled_dom.node_hierarchy.as_container();
    let has_children = hierarchy
        .get(node_id)
        .and_then(|h| h.first_child_id(node_id))
        .is_some();
    !has_children && crate::solver3::getters::is_node_contenteditable_inherited(styled_dom, node_id)
}

fn determine_formatting_context_for_display(
    styled_dom: &StyledDom,
    node_id: NodeId,
    display_type: LayoutDisplay,
) -> FormattingContext {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    if matches!(node_data.get_node_type(), NodeType::Text(_)) {
        // [g147h az-web-lift DIAG] CONSTANT marker of the COMPUTED FC per DOM node_id
        // (0x60B60+slot), written WITHOUT reading the stored field. 1=text→Inline,
        // 2=block-with-inline→Inline, 4=Block. For the divs (node_id 1,3): 2 ⇒ computed
        // Inline correctly (bug is store/clone/read); 4 ⇒ has_only_inline_children
        // mis-lifted to false (computed Block).
        #[cfg(feature = "web_lift")]
        unsafe {
            crate::az_mark(
                (0x60B60 + (node_id.index() & 7) * 4) as u32,
                (0xC0DE0001) as u32,
            );
        }
        return FormattingContext::Inline;
    }
    // +spec:display-property:2a8d62 - block containers with inline-level content establish an IFC
    match display_type {
        // +spec:display-property:37bcf3 - inline outer display type generates an inline box
        // +spec:display-property:30a935 - outer display without inner defaults to flow
        // (block/inline both use flow context)
        // An inline list item is an inline box (its marker is a generated
        // `::marker` child, inline like its text).
        LayoutDisplay::Inline | LayoutDisplay::InlineListItem => FormattingContext::Inline,
        // +spec:block-formatting-context:97b03b - flow-root always establishes a new BFC;
        // block/list-item may establish one based on other conditions
        // +spec:display-property:0bac26 - list-item limited to flow layout inner types
        // (block/flow-root) +spec:display-property:0beffc - block container with only
        // inline children establishes IFC +spec:display-property:7c49c1 - block container
        // with only inline children establishes an IFC +spec:display-property:90ba2a -
        // flow-root always establishes a new BFC
        LayoutDisplay::FlowRoot => FormattingContext::Block {
            establishes_new_context: true,
        },
        LayoutDisplay::Block | LayoutDisplay::ListItem => {
            // A REPLACED element is never a block *container*: its content is the
            // replaced object (an image, a video, a canvas), not a flow of boxes,
            // so it cannot establish an IFC no matter what its children look like.
            // azul lets a replaced element carry overlay children — the frontpage
            // `opengl` example composits a `Button` over its canvas — and they are
            // laid out by an interior run, not by an inline formatting context.
            //
            // Without this guard the classification depended on something entirely
            // unrelated: an `<img>` keeps `display: inline-block` (and so an
            // independent FC) in normal flow, but as a FLEX ITEM it is blockified
            // to `Block`, fell into the branch below, and became `Inline`. Its
            // overlay child was then painted twice — once as an inline shape of
            // that bogus IFC and once by the ordinary node walk — and the interior
            // run dropped the child's margin, so the two copies disagreed about
            // where the child was.
            if !is_replaced_element(node_data)
                && (has_only_inline_children(styled_dom, node_id)
                    || is_empty_editing_host_line(styled_dom, node_id))
            {
                #[cfg(feature = "web_lift")]
                unsafe {
                    crate::az_mark(
                        (0x60B60 + (node_id.index() & 7) * 4) as u32,
                        (0xC0DE0002) as u32,
                    );
                }
                FormattingContext::Inline
            } else {
                #[cfg(feature = "web_lift")]
                unsafe {
                    crate::az_mark(
                        (0x60B60 + (node_id.index() & 7) * 4) as u32,
                        (0xC0DE0004) as u32,
                    );
                }
                FormattingContext::Block {
                    establishes_new_context: establishes_new_block_formatting_context(
                        styled_dom, node_id,
                    ),
                }
            }
        }
        LayoutDisplay::InlineBlock | LayoutDisplay::InlineBlockListItem => {
            FormattingContext::InlineBlock
        }
        // +spec:display-property:723fe8 - CSS 2.2 §17.2 table model: display types map to
        // formatting contexts, table-column/column-group not rendered, anonymous table objects
        // generated +spec:table-layout:023714 - map display values to table formatting
        // contexts per CSS 2.2 §17.2 +spec:table-layout:6c5039 - row-primary table model:
        // rows/cells/captions/columns mapped here +spec:table-layout:75eea9 - display
        // property values for table elements (table, tr, td, etc.) +spec:table-layout:
        // 3ee121 - layout-internal display types map to table formatting context
        // +spec:display-property:b02b7f - table display types map to table formatting contexts;
        // table-column/table-column-group not rendered (treated as display:none for box generation)
        LayoutDisplay::Table | LayoutDisplay::InlineTable => FormattingContext::Table,
        LayoutDisplay::TableRowGroup
        | LayoutDisplay::TableHeaderGroup
        | LayoutDisplay::TableFooterGroup => FormattingContext::TableRowGroup,
        LayoutDisplay::TableRow => FormattingContext::TableRow,
        LayoutDisplay::TableCell => FormattingContext::TableCell,
        // +spec:display-property:da3fc7 - display:none/contents generate no boxes (no inner/outer
        // display types) +spec:display-property:e370af - display:none generates no boxes or
        // text sequences
        LayoutDisplay::None => FormattingContext::None,
        LayoutDisplay::Flex | LayoutDisplay::InlineFlex => FormattingContext::Flex,
        LayoutDisplay::TableColumnGroup => FormattingContext::TableColumnGroup,
        LayoutDisplay::TableCaption => FormattingContext::TableCaption,
        LayoutDisplay::Grid | LayoutDisplay::InlineGrid => FormattingContext::Grid,
        // table-column elements are used only for column styling, not for generating boxes
        LayoutDisplay::TableColumn => FormattingContext::None,
        // +spec:display-contents:584072 - no special behavior for legend/HTML elements; contents
        // handled normally display:contents - element generates no box, children are
        // promoted to parent
        LayoutDisplay::Contents => FormattingContext::Contents,
        // +spec:display-property:b89b80 - run-in box falls back to block (merging into next block
        // not implemented) +spec:display-property:ccd4e6 - run-in falls back to block;
        // reparenting not implemented These less common display types default to block
        // behavior +spec:display-property:7d77f5 - run-in treated as block (run-in
        // sequencing fixup not yet implemented) +spec:display-property:0c30c4 - run-in
        // boxes fall back to block (run-in reparenting not implemented, matches browser behavior)
        // +spec:display-property:2f5c52 - run-in treated as block (full run-in merging not
        // implemented)
        LayoutDisplay::RunIn | LayoutDisplay::Marker => FormattingContext::Block {
            establishes_new_context: true,
        },
    }
}

/// The logic now correctly identifies all BFC roots.
fn determine_formatting_context(styled_dom: &StyledDom, node_id: NodeId) -> FormattingContext {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    // [g147j az-web-lift DIAG] OUTER determine_ entry (0x60BB0+slot): 1=Text early-exit,
    // 0x10|disc = went through for_display and returned that repr(C,u8) discriminant.
    // Discriminates "never called during the lifted build" (slot stays 0) vs "called but
    // the for_display match mis-routes" (here=0x10|x while the g147h inner markers stay 0)
    // vs "value correct at build, corrupted later" (here says Inline, dispatch reads garbage).
    if matches!(node_data.get_node_type(), NodeType::Text(_)) {
        #[cfg(feature = "web_lift")]
        unsafe {
            crate::az_mark(0x60BB0 + (node_id.index() & 7) as u32 * 4, 0xC0DE0001);
        }
        return FormattingContext::Inline;
    }
    let display_type = get_display_type(styled_dom, node_id);
    let fc = determine_formatting_context_for_display(styled_dom, node_id, display_type);
    #[cfg(feature = "web_lift")]
    unsafe {
        let disc: u8 = core::ptr::read_volatile((&fc) as *const FormattingContext as *const u8);
        crate::az_mark(
            0x60BB0 + (node_id.index() & 7) as u32 * 4,
            0xC0DE0010 | disc as u32,
        );
    }
    fc
}

#[cfg(test)]
#[allow(clippy::float_cmp, clippy::too_many_lines)]
mod autotest_generated {
    use azul_core::{
        dom::{Dom, IdOrClass},
        resources::{ImageRef, RawImageFormat},
        selection::ContentIndex,
    };

    use super::*;
    use crate::{
        solver3::geometry::{EdgeSizes, PackedBoxProps},
        text3::{
            cache::{
                BidiDirection, ClusterFlags, GlyphKind, GraphemeClusterId, LayoutFontMetrics,
                OverflowInfo, Point, PositionedItem, Rect, ShapedCluster, ShapedGlyph, ShapedItem,
                StyleProperties,
            },
            script::Script,
        },
    };

    // ==================================================================
    // Fixtures
    // ==================================================================

    const VIEWPORT: LogicalSize = LogicalSize {
        width: 800.0,
        height: 600.0,
    };

    fn styled(dom: Dom, css_str: &str) -> StyledDom {
        let mut dom = dom;
        let (css, _warnings) = azul_css::parser2::new_from_str(css_str);
        StyledDom::create(&mut dom, css)
    }

    fn div_class(class: &str) -> Dom {
        Dom::create_div().with_ids_and_classes(vec![IdOrClass::Class(class.into())].into())
    }

    /// Runs the real build pipeline (`process_node` → `build` → STF bitmap) —
    /// i.e. everything `generate_layout_tree` does minus the `LayoutContext`
    /// (which would need a system-font `FontManager`).
    fn build_tree(styled_dom: &StyledDom) -> LayoutTree {
        let mut builder = LayoutTreeBuilder::new(VIEWPORT);
        let mut msgs: Option<Vec<LayoutDebugMessage>> = None;
        let root_id = styled_dom
            .root
            .into_crate_internal()
            .unwrap_or(NodeId::ZERO);
        let root_index = builder
            .process_node(styled_dom, root_id, None, &mut msgs)
            .expect("process_node on a well-formed DOM");
        let mut tree = builder.build(root_index);
        tree.subtree_needs_intrinsic = compute_subtree_needs_intrinsic(styled_dom, &tree);
        tree
    }

    /// `body(0) > [ .block(1) > [ text "hello"(2), .inline(3) > text "world"(4) ],
    ///              .mixed(5) > [ text " \n\t"(6), .block2(7), text "tail"(8) ] ]`
    ///
    /// The `.mixed` subtree is the interesting one: a whitespace-only inline run
    /// followed by a block sibling and a real inline run — exactly the CSS 2.1
    /// §9.2.2.1 anonymous-box case.
    fn mixed_dom() -> StyledDom {
        styled(
            Dom::create_body()
                .with_child(
                    div_class("block")
                        .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                            "hello",
                        ))
                        .with_child(div_class("inline").with_child(
                            Dom::create_text_do_not_use_without_block_level_wrapper("world"),
                        )),
                )
                .with_child(
                    div_class("mixed")
                        .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                            " \n\t",
                        ))
                        .with_child(div_class("block2"))
                        .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                            "tail",
                        )),
                ),
            ".block { display: block; } .inline { display: inline; } .mixed { display: block; } \
             .block2 { display: block; }",
        )
    }

    /// Locates a DOM node by its exact text content. Keeps the tests structural
    /// instead of hard-coding `CompactDom` pre-order indices.
    fn text_node(styled_dom: &StyledDom, needle: &str) -> NodeId {
        let container = styled_dom.node_data.as_container();
        for i in 0..styled_dom.node_data.len() {
            let id = NodeId::new(i);
            if let NodeType::Text(text) = container[id].get_node_type() {
                if text.as_str() == needle {
                    return id;
                }
            }
        }
        panic!("no text node with content {needle:?}");
    }

    fn empty_layout() -> Arc<UnifiedLayout> {
        Arc::new(UnifiedLayout {
            items: Vec::new(),
            overflow: OverflowInfo::default(),
        })
    }

    fn layout_of(items: Vec<PositionedItem>) -> Arc<UnifiedLayout> {
        Arc::new(UnifiedLayout {
            items,
            overflow: OverflowInfo::default(),
        })
    }

    fn tab_item(width: f32, height: f32, x: f32, line_index: usize) -> PositionedItem {
        PositionedItem {
            item: ShapedItem::Tab {
                source: ContentIndex {
                    run_index: 0,
                    item_index: 0,
                },
                bounds: Rect {
                    x: 0.0,
                    y: 0.0,
                    width,
                    height,
                },
            },
            position: Point { x, y: 0.0 },
            line_index,
        }
    }

    /// A positioned text cluster with `n_glyphs` degenerate glyphs, all on
    /// one shared default style/font — so same-line clusters MERGE into one
    /// paint run (the report fixtures need runs that actually hold glyphs;
    /// `tab_item` yields none).
    fn glyph_cluster_item(
        text: &str,
        n_glyphs: usize,
        x: f32,
        line_index: usize,
    ) -> PositionedItem {
        let glyphs: Vec<ShapedGlyph> = (0..n_glyphs)
            .map(|i| ShapedGlyph {
                kind: GlyphKind::Character,
                glyph_id: u16::try_from(i + 1).unwrap(),
                cluster_offset: 0,
                advance: 6.0,
                kerning: 0.0,
                offset: Point { x: 0.0, y: 0.0 },
                vertical_advance: 0.0,
                vertical_offset: Point { x: 0.0, y: 0.0 },
                script: Script::Latin,
                font_hash: 0xF0F0,
                font_metrics: LayoutFontMetrics {
                    ascent: 0.0,
                    descent: 0.0,
                    line_gap: 0.0,
                    units_per_em: 0,
                    x_height: None,
                    cap_height: None,
                    browser_ascent_boost: false,
                },
            })
            .collect();
        PositionedItem {
            item: ShapedItem::Cluster(ShapedCluster {
                flags: ClusterFlags::classify(text),
                source_text: Arc::from(text),
                source_byte_len: u16::try_from(text.len()).unwrap(),
                source_cluster_id: GraphemeClusterId {
                    source_run: 0,
                    start_byte_in_run: 0,
                },
                source_content_index: ContentIndex {
                    run_index: 0,
                    item_index: 0,
                },
                source_node_id: None,
                glyphs: glyphs.into_iter().collect(),
                advance: 6.0,
                direction: BidiDirection::Ltr,
                bidi_level: crate::text3::cache::BidiLevel::paragraph(BidiDirection::Ltr),
                style: Arc::new(StyleProperties::default()),
                marker_position_outside: None,
                is_first_fragment: true,
                is_last_fragment: true,
            }),
            position: Point { x, y: 0.0 },
            line_index,
        }
    }

    fn hot(parent: Option<usize>) -> LayoutNodeHot {
        LayoutNodeHot {
            box_props: PackedBoxProps::default(),
            dom_node_id: None,
            used_size: None,
            formatting_context: FormattingContext::Block {
                establishes_new_context: false,
            },
            parent,
        }
    }

    /// Hand-assembles a `LayoutTree` from raw hot nodes + child lists so the
    /// index/cycle edge cases the builder can never produce are still reachable.
    fn raw_tree(nodes: Vec<LayoutNodeHot>, child_lists: &[Vec<usize>]) -> LayoutTree {
        let n = nodes.len();
        let mut children_arena: Vec<usize> = Vec::new();
        let mut children_offsets: Vec<(u32, u32)> = Vec::with_capacity(n);
        for cl in child_lists {
            let start = u32::try_from(children_arena.len()).unwrap();
            children_arena.extend_from_slice(cl);
            children_offsets.push((start, u32::try_from(cl.len()).unwrap()));
        }
        while children_offsets.len() < n {
            children_offsets.push((0, 0));
        }
        LayoutTree {
            nodes,
            warm: vec![LayoutNodeWarm::default(); n],
            cold: vec![LayoutNodeCold::default(); n],
            root: 0,
            dom_to_layout: DomBoxes::new(),
            children_arena,
            children_offsets,
            subtree_needs_intrinsic: Vec::new(),
        }
    }

    const ALL_DISPLAYS: [LayoutDisplay; 23] = [
        LayoutDisplay::None,
        LayoutDisplay::Block,
        LayoutDisplay::Inline,
        LayoutDisplay::InlineBlock,
        LayoutDisplay::Flex,
        LayoutDisplay::InlineFlex,
        LayoutDisplay::Table,
        LayoutDisplay::InlineTable,
        LayoutDisplay::TableRowGroup,
        LayoutDisplay::TableHeaderGroup,
        LayoutDisplay::TableFooterGroup,
        LayoutDisplay::TableRow,
        LayoutDisplay::TableColumnGroup,
        LayoutDisplay::TableColumn,
        LayoutDisplay::TableCell,
        LayoutDisplay::TableCaption,
        LayoutDisplay::FlowRoot,
        LayoutDisplay::ListItem,
        LayoutDisplay::RunIn,
        LayoutDisplay::Marker,
        LayoutDisplay::Grid,
        LayoutDisplay::InlineGrid,
        LayoutDisplay::Contents,
    ];

    // ==================================================================
    // IfcIdSequence — one sequence per pass (numeric / overflow)
    // ==================================================================

    #[test]
    fn an_ifc_id_sequence_hands_out_a_fresh_id_per_call_and_a_new_one_starts_at_zero() {
        let pass = IfcIdSequence::default();
        assert_eq!(pass.issue(), IfcId(0));
        assert_eq!(pass.issue(), IfcId(1));
        assert_eq!(pass.issue(), IfcId(2));
        assert_eq!(
            IfcIdSequence::default().issue(),
            IfcId(0),
            "a new pass restarts the sequence, it does not continue the last one's"
        );
        assert_eq!(pass.issue(), IfcId(3), "and does not touch the first one's");
    }

    #[test]
    fn an_ifc_id_sequence_wraps_at_u32_max_instead_of_panicking() {
        // `wrapping_add` is deliberate: a layout pass with 2^32 IFCs is not a
        // thing, but a debug-mode overflow panic in the middle of layout is.
        let pass = IfcIdSequence {
            next: Cell::new(u32::MAX),
        };
        assert_eq!(pass.issue(), IfcId(u32::MAX));
        assert_eq!(pass.issue(), IfcId(0), "wraps rather than overflow-panics");
        assert_eq!(pass.issue(), IfcId(1));
    }

    // ==================================================================
    // CachedInlineLayout — constructors + metrics extraction
    // ==================================================================

    #[test]
    fn cached_inline_layout_new_keeps_the_args_it_was_given() {
        let arc = empty_layout();
        let c = CachedInlineLayout::new(Arc::clone(&arc), AvailableSpace::Definite(123.5), true);
        assert!(Arc::ptr_eq(&c.layout, &arc));
        assert_eq!(c.available_width, AvailableSpace::Definite(123.5));
        assert!(c.has_floats);
        assert!(c.constraints.is_none(), "new() carries no constraints");
        assert_eq!(
            c.inline_content_hash, 0,
            "0 = unknown ⇒ never fast-path-reuse"
        );
    }

    #[test]
    fn cached_inline_layout_new_survives_extreme_widths() {
        for w in [
            AvailableSpace::Definite(0.0),
            AvailableSpace::Definite(-1.0),
            AvailableSpace::Definite(f32::MAX),
            AvailableSpace::Definite(f32::MIN),
            AvailableSpace::Definite(f32::INFINITY),
            AvailableSpace::Definite(f32::NEG_INFINITY),
            AvailableSpace::Definite(f32::NAN),
            AvailableSpace::MinContent,
            AvailableSpace::MaxContent,
        ] {
            let c = CachedInlineLayout::new(empty_layout(), w, false);
            assert!(c.layout.items.is_empty());
        }
    }

    #[test]
    fn cached_inline_layout_new_with_constraints_records_its_constraints() {
        let arc = layout_of(vec![tab_item(10.0, 20.0, 0.0, 0)]);
        let c = CachedInlineLayout::new_with_constraints(
            Arc::clone(&arc),
            AvailableSpace::Definite(200.0),
            false,
            UnifiedConstraints::default(),
        );
        assert!(c.constraints.is_some());
        assert_eq!(c.available_width, AvailableSpace::Definite(200.0));
    }

    #[test]
    fn new_with_constraints_keeps_an_indefinite_width_as_its_key() {
        for w in [AvailableSpace::MinContent, AvailableSpace::MaxContent] {
            let c = CachedInlineLayout::new_with_constraints(
                empty_layout(),
                w,
                false,
                UnifiedConstraints::default(),
            );
            assert_eq!(c.available_width, w, "the cache key keeps the real variant");
        }
    }

    // ==================================================================
    // CachedInlineLayout — width matching / validity (predicates)
    // ==================================================================

    fn cached(width: AvailableSpace, has_floats: bool) -> CachedInlineLayout {
        CachedInlineLayout::new(empty_layout(), width, has_floats)
    }

    /// d1 retention wiring: `Off` stores NO dense view; `On` (and `Verify`)
    /// store one, and the runs it derives equal the reference's. The
    /// SEMANTIC equality over real shaped content is pinned by
    /// text3_dense_equivalence + the e2e corpus under `DenseTextMode::Verify`;
    /// this pins the CACHE wiring (someone dropping the retention or the
    /// tuple plumbing goes red here).
    #[test]
    fn dense_view_is_retained_exactly_when_the_flag_asks() {
        let l = empty_layout();
        let (runs0, d0) = compute_glyph_runs_with_mode(&l, DenseTextMode::Off);
        assert!(d0.is_none(), "Off must not retain a dense view");
        let (runs1, d1) = compute_glyph_runs_with_mode(&l, DenseTextMode::On);
        assert!(d1.is_some(), "On must retain the dense view");
        let (runs2, d2) = compute_glyph_runs_with_mode(&l, DenseTextMode::Verify);
        assert!(d2.is_some(), "verify mode must retain the dense view");
        assert_eq!(runs0.len(), runs1.len());
        assert_eq!(runs0.len(), runs2.len());
    }

    #[test]
    fn width_constraint_matches_definite_widths_within_the_epsilon() {
        let c = cached(AvailableSpace::Definite(100.0), false);
        assert!(c.width_constraint_matches(AvailableSpace::Definite(100.0)));
        assert!(
            c.width_constraint_matches(AvailableSpace::Definite(100.09)),
            "sub-0.1px drift must not force a relayout"
        );
        // 100.1 is NOT exactly 0.1 away: the f32 literal is 100.0999984741211, so the
        // real diff is ~0.09999847, which genuinely IS < 0.1. Binary floats, not
        // decimal. (Pick a literal that clears the epsilon after rounding to test the
        // miss branch -- see below.)
        assert!(c.width_constraint_matches(AvailableSpace::Definite(100.1)));
        assert!(
            !c.width_constraint_matches(AvailableSpace::Definite(100.2)),
            "the epsilon is strict (`< 0.1`), so a 0.2 drift must miss"
        );
        assert!(!c.width_constraint_matches(AvailableSpace::Definite(0.0)));
    }

    #[test]
    fn width_constraint_matches_only_pairs_like_with_like() {
        let min = cached(AvailableSpace::MinContent, false);
        let max = cached(AvailableSpace::MaxContent, false);
        let def = cached(AvailableSpace::Definite(50.0), false);

        assert!(min.width_constraint_matches(AvailableSpace::MinContent));
        assert!(max.width_constraint_matches(AvailableSpace::MaxContent));
        assert!(!min.width_constraint_matches(AvailableSpace::MaxContent));
        assert!(!max.width_constraint_matches(AvailableSpace::MinContent));
        assert!(!min.width_constraint_matches(AvailableSpace::Definite(50.0)));
        assert!(!def.width_constraint_matches(AvailableSpace::MinContent));
        assert!(!def.width_constraint_matches(AvailableSpace::MaxContent));
    }

    #[test]
    fn width_constraint_matches_is_false_for_nan_widths_rather_than_panicking() {
        // (NaN - NaN).abs() is NaN, and `NaN < eps` is false — so a NaN-width
        // cache entry never validates. Deterministic (always relayout), not a panic.
        let c = cached(AvailableSpace::Definite(f32::NAN), false);
        assert!(!c.width_constraint_matches(AvailableSpace::Definite(f32::NAN)));
        assert!(!c.width_constraint_matches(AvailableSpace::Definite(0.0)));

        let good = cached(AvailableSpace::Definite(10.0), false);
        assert!(!good.width_constraint_matches(AvailableSpace::Definite(f32::NAN)));
    }

    #[test]
    fn width_constraint_matches_is_false_for_an_infinite_width_against_itself() {
        // inf - inf == NaN, so an infinite cached width never matches — the cache
        // simply always misses. Surprising, but safe and deterministic.
        let c = cached(AvailableSpace::Definite(f32::INFINITY), false);
        assert!(!c.width_constraint_matches(AvailableSpace::Definite(f32::INFINITY)));
        assert!(!c.is_valid_for(AvailableSpace::Definite(f32::INFINITY), false));
        assert!(c.should_replace_with(AvailableSpace::Definite(f32::INFINITY), false));
    }

    #[test]
    fn width_constraint_matches_handles_huge_finite_widths() {
        let c = cached(AvailableSpace::Definite(f32::MAX), false);
        assert!(c.width_constraint_matches(AvailableSpace::Definite(f32::MAX)));
        assert!(!c.width_constraint_matches(AvailableSpace::Definite(f32::MIN)));
    }

    #[test]
    fn is_valid_for_rejects_a_no_float_cache_when_the_request_gains_floats() {
        // A cached layout with no floats must be invalidated once the new request
        // carries floats, so the text re-wraps around them (#19); every other float
        // combination reduces to width_constraint_matches. This mirrors
        // should_replace_with()'s gain-float branch (they must stay consistent).
        let widths = [
            AvailableSpace::Definite(0.0),
            AvailableSpace::Definite(100.0),
            AvailableSpace::MinContent,
            AvailableSpace::MaxContent,
        ];
        for cached_floats in [false, true] {
            for cached_w in widths {
                let c = cached(cached_w, cached_floats);
                for new_w in widths {
                    let width_ok = c.width_constraint_matches(new_w);
                    // No-float request: pure width match (a float-aware cache is
                    // still kept for a no-float request, gated on width).
                    assert_eq!(c.is_valid_for(new_w, false), width_ok);
                    // Float request: a no-float cache is always rejected so the text
                    // re-wraps; a float-aware cache stays gated on width.
                    let expected_with_floats = if cached_floats { width_ok } else { false };
                    assert_eq!(c.is_valid_for(new_w, true), expected_with_floats);
                    // is_valid_for and should_replace_with must stay opposites on the
                    // gain-float axis.
                    if !cached_floats {
                        assert!(c.should_replace_with(new_w, true));
                    }
                }
            }
        }
    }

    #[test]
    fn is_valid_for_returns_the_expected_true_and_false() {
        let c = cached(AvailableSpace::Definite(300.0), false);
        assert!(c.is_valid_for(AvailableSpace::Definite(300.0), false));
        assert!(!c.is_valid_for(AvailableSpace::Definite(299.0), false));
    }

    #[test]
    fn should_replace_with_always_replaces_when_float_info_is_gained() {
        // Even at an identical width: a float-aware layout strictly dominates.
        let c = cached(AvailableSpace::Definite(300.0), false);
        assert!(c.should_replace_with(AvailableSpace::Definite(300.0), true));
        assert!(c.should_replace_with(AvailableSpace::MinContent, true));
    }

    #[test]
    fn should_replace_with_keeps_a_float_aware_layout_at_a_matching_width() {
        let c = cached(AvailableSpace::Definite(300.0), true);
        assert!(
            !c.should_replace_with(AvailableSpace::Definite(300.0), false),
            "a non-float layout must not overwrite a float-aware one at the same width"
        );
        assert!(
            c.should_replace_with(AvailableSpace::Definite(100.0), false),
            "…but a width change still forces a replace"
        );
    }

    #[test]
    fn should_replace_with_is_the_negation_of_is_valid_for_when_floats_are_unchanged() {
        let widths = [
            AvailableSpace::Definite(0.0),
            AvailableSpace::Definite(42.0),
            AvailableSpace::MinContent,
            AvailableSpace::MaxContent,
        ];
        for floats in [false, true] {
            for cached_w in widths {
                let c = cached(cached_w, floats);
                for new_w in widths {
                    assert_eq!(
                        c.should_replace_with(new_w, floats),
                        !c.is_valid_for(new_w, floats),
                        "cached={cached_w:?} new={new_w:?} floats={floats}"
                    );
                }
            }
        }
    }

    // ==================================================================
    // InlineMeasureLayouts — the min-/max-content slots
    // ==================================================================

    fn measure(width: AvailableSpace, content_hash: u64) -> CachedInlineLayout {
        let mut c = cached(width, false);
        c.inline_content_hash = content_hash;
        c
    }

    #[test]
    fn a_measure_is_kept_in_the_slot_of_its_width_and_a_definite_layout_in_none() {
        let mut m = InlineMeasureLayouts::default();
        assert!(m.is_empty());
        m.keep(measure(AvailableSpace::MinContent, 1));
        m.keep(measure(AvailableSpace::MaxContent, 2));
        m.keep(measure(AvailableSpace::Definite(120.0), 3));
        let hash_at = |w| m.get(w).map(|c| c.inline_content_hash);
        assert_eq!(hash_at(AvailableSpace::MinContent), Some(1));
        assert_eq!(hash_at(AvailableSpace::MaxContent), Some(2));
        assert_eq!(
            hash_at(AvailableSpace::Definite(120.0)),
            None,
            "a definite width is answered by the final layout alone"
        );
        assert_eq!(m.layouts().count(), 2);
    }

    #[test]
    fn a_measure_at_the_same_width_takes_the_place_of_the_last_one() {
        let mut m = InlineMeasureLayouts::default();
        m.keep(measure(AvailableSpace::MaxContent, 1));
        m.keep(measure(AvailableSpace::MaxContent, 2));
        assert_eq!(
            m.get(AvailableSpace::MaxContent).map(|c| c.inline_content_hash),
            Some(2)
        );
        assert_eq!(m.layouts().count(), 1);
    }

    #[test]
    fn retain_content_drops_exactly_the_measures_of_other_content() {
        let mut m = InlineMeasureLayouts::default();
        m.keep(measure(AvailableSpace::MinContent, 7));
        m.keep(measure(AvailableSpace::MaxContent, 8));
        m.retain_content(7);
        assert!(m.get(AvailableSpace::MinContent).is_some());
        assert!(m.get(AvailableSpace::MaxContent).is_none());
        m.retain_content(9);
        assert!(m.is_empty());
    }

    // ==================================================================
    // CachedInlineLayout — getters
    // ==================================================================

    #[test]
    fn get_layout_and_clone_layout_hand_back_the_very_same_arc() {
        let arc = layout_of(vec![tab_item(1.0, 2.0, 0.0, 0)]);
        let c = CachedInlineLayout::new(Arc::clone(&arc), AvailableSpace::MaxContent, false);
        assert!(Arc::ptr_eq(c.get_layout(), &arc));

        let cloned = c.clone_layout();
        assert!(
            Arc::ptr_eq(&cloned, &arc),
            "clone_layout must not deep-copy"
        );
        assert_eq!(
            Arc::strong_count(&arc),
            4,
            "the original + the cache's + the clone + the DL payload (d5: the payload is built \
             ONCE at store time and holds the layout Arc so TextLayout damage ptr_eq stays \
             stable; 3 -> 4 on 2026-08-11)"
        );
        assert_eq!(c.get_layout().items.len(), 1);
    }

    #[test]
    fn get_layout_works_on_an_empty_extreme_instance() {
        let c = cached(AvailableSpace::Definite(f32::NAN), true);
        assert!(c.get_layout().items.is_empty());
        assert!(c.clone_layout().items.is_empty());
    }

    // ==================================================================
    // LayoutNode::split / LayoutTree::get_full_node — round-trip
    // ==================================================================

    #[test]
    fn get_full_node_then_split_round_trips_through_the_soa_arrays() {
        let sd = mixed_dom();
        let tree = build_tree(&sd);
        assert!(tree.nodes.len() >= 2);

        for i in 0..tree.nodes.len() {
            let full = tree.get_full_node(i).expect("in-range node");
            let (h, w, c) = full.split();

            let hot = tree.get(LayoutNodeId::new(i)).unwrap();
            assert_eq!(h.dom_node_id, hot.dom_node_id, "node {i}");
            assert_eq!(h.parent, hot.parent, "node {i}");
            assert_eq!(h.used_size, hot.used_size, "node {i}");
            assert_eq!(h.formatting_context, hot.formatting_context, "node {i}");
            // box_props survive a pack → unpack → pack round-trip bit-for-bit.
            assert_eq!(h.box_props.margin, hot.box_props.margin, "node {i}");
            assert_eq!(h.box_props.padding, hot.box_props.padding, "node {i}");
            assert_eq!(h.box_props.border, hot.box_props.border, "node {i}");

            let warm = tree.warm(LayoutNodeId::new(i)).unwrap();
            assert_eq!(w.pseudo_element, warm.pseudo_element, "node {i}");
            assert_eq!(w.baseline, warm.baseline, "node {i}");
            assert_eq!(
                w.computed_style.display, warm.computed_style.display,
                "node {i}"
            );

            let cold = tree.cold(LayoutNodeId::new(i)).unwrap();
            assert_eq!(c.anonymous_type, cold.anonymous_type, "node {i}");
            assert_eq!(c.dirty_flag, cold.dirty_flag, "node {i}");
            assert_eq!(c.subtree_hash, cold.subtree_hash, "node {i}");
            assert_eq!(c.ifc_id, cold.ifc_id, "node {i}");
        }
    }

    #[test]
    fn get_full_node_restores_the_children_from_the_arena() {
        let sd = mixed_dom();
        let tree = build_tree(&sd);
        for i in 0..tree.nodes.len() {
            let full = tree.get_full_node(i).unwrap();
            assert_eq!(full.children, tree.children(i).to_vec(), "node {i}");
        }
    }

    #[test]
    fn get_full_node_is_none_out_of_range() {
        let tree = build_tree(&mixed_dom());
        assert!(tree.get_full_node(tree.nodes.len()).is_none());
        assert!(tree.get_full_node(usize::MAX).is_none());
    }

    // ==================================================================
    // LayoutTree — index-taking accessors (numeric / min-max / overflow)
    // ==================================================================

    #[test]
    fn tree_accessors_return_none_for_every_out_of_range_index() {
        let mut tree = build_tree(&mixed_dom());
        let n = tree.nodes.len();
        for idx in [n, n + 1, usize::MAX, usize::MAX - 1, usize::MAX / 2] {
            assert!(tree.get(LayoutNodeId::new(idx)).is_none(), "get({idx})");
            assert!(tree.warm(LayoutNodeId::new(idx)).is_none(), "warm({idx})");
            assert!(tree.cold(LayoutNodeId::new(idx)).is_none(), "cold({idx})");
            assert!(
                tree.get_mut(LayoutNodeId::new(idx)).is_none(),
                "get_mut({idx})"
            );
            assert!(
                tree.warm_mut(LayoutNodeId::new(idx)).is_none(),
                "warm_mut({idx})"
            );
            assert!(
                tree.cold_mut(LayoutNodeId::new(idx)).is_none(),
                "cold_mut({idx})"
            );
            assert!(tree.get_inline_layout_for_node(idx).is_none());
        }
    }

    #[test]
    fn tree_accessors_all_resolve_at_index_zero() {
        let mut tree = build_tree(&mixed_dom());
        assert!(tree.get(LayoutNodeId::new(0)).is_some());
        assert!(tree.warm(LayoutNodeId::new(0)).is_some());
        assert!(tree.cold(LayoutNodeId::new(0)).is_some());
        assert!(tree.get_mut(LayoutNodeId::new(0)).is_some());
        assert!(tree.warm_mut(LayoutNodeId::new(0)).is_some());
        assert!(tree.cold_mut(LayoutNodeId::new(0)).is_some());
        assert_eq!(
            tree.get(LayoutNodeId::new(0)).unwrap().parent,
            None,
            "index 0 is the root"
        );
    }

    #[test]
    fn children_of_an_out_of_range_index_is_an_empty_slice() {
        let tree = build_tree(&mixed_dom());
        assert!(tree.children(tree.nodes.len()).is_empty());
        assert!(tree.children(usize::MAX).is_empty());
        assert!(tree.children(usize::MAX - 1).is_empty());
    }

    #[test]
    fn children_arena_slices_agree_with_the_parent_pointers() {
        let tree = build_tree(&mixed_dom());
        let n = tree.nodes.len();
        let mut seen: Vec<usize> = Vec::new();
        for i in 0..n {
            for &child in tree.children(i) {
                assert!(child < n, "child {child} of {i} is out of range");
                assert_eq!(
                    tree.get(LayoutNodeId::new(child)).unwrap().parent,
                    Some(i),
                    "child {child} does not point back at parent {i}"
                );
                seen.push(child);
            }
        }
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(
            seen.len(),
            n - 1,
            "every node but the root is someone's child"
        );
        assert!(!seen.contains(&tree.root), "the root is nobody's child");
    }

    #[test]
    fn children_offsets_stay_inside_the_arena() {
        let tree = build_tree(&mixed_dom());
        assert_eq!(tree.children_offsets.len(), tree.nodes.len());
        let total: usize = tree
            .children_offsets
            .iter()
            .map(|&(_, len)| len as usize)
            .sum();
        assert_eq!(total, tree.children_arena.len());
        for &(start, len) in &tree.children_offsets {
            assert!((start as usize) + (len as usize) <= tree.children_arena.len());
        }
    }

    #[test]
    fn get_content_size_is_default_for_an_out_of_range_index() {
        let tree = build_tree(&mixed_dom());
        assert_eq!(
            tree.get_content_size(LayoutNodeId::new(usize::MAX)),
            LogicalSize::default()
        );
        assert_eq!(
            tree.get_content_size(LayoutNodeId::new(tree.nodes.len())),
            LogicalSize::default()
        );
    }

    #[test]
    fn get_content_size_prefers_the_explicit_overflow_content_size() {
        let mut tree = raw_tree(vec![hot(None)], &[vec![]]);
        tree.nodes[0].used_size = Some(LogicalSize::new(10.0, 10.0));
        tree.warm[0].overflow_content_size = Some(LogicalSize::new(999.0, 888.0));
        assert_eq!(
            tree.get_content_size(LayoutNodeId::new(0)),
            LogicalSize::new(999.0, 888.0)
        );
    }

    #[test]
    fn get_content_size_grows_the_used_size_to_cover_the_inline_items() {
        let mut tree = raw_tree(vec![hot(None)], &[vec![]]);
        tree.nodes[0].used_size = Some(LogicalSize::new(10.0, 10.0));
        tree.warm[0].inline_layout_result = Some(Box::new(CachedInlineLayout::new(
            layout_of(vec![tab_item(30.0, 40.0, 25.0, 0)]),
            AvailableSpace::MaxContent,
            false,
        )));
        // item spans x ∈ [25, 55], y ∈ [0, 40]  →  content must cover 55 × 40.
        let cs = tree.get_content_size(LayoutNodeId::new(0));
        assert_eq!(cs.width, 55.0);
        assert_eq!(cs.height, 40.0);
    }

    #[test]
    fn get_content_size_never_shrinks_below_the_used_size() {
        let mut tree = raw_tree(vec![hot(None)], &[vec![]]);
        tree.nodes[0].used_size = Some(LogicalSize::new(500.0, 500.0));
        tree.warm[0].inline_layout_result = Some(Box::new(CachedInlineLayout::new(
            layout_of(vec![tab_item(1.0, 1.0, 0.0, 0)]),
            AvailableSpace::MaxContent,
            false,
        )));
        assert_eq!(
            tree.get_content_size(LayoutNodeId::new(0)),
            LogicalSize::new(500.0, 500.0)
        );
    }

    #[test]
    fn get_content_size_of_a_node_with_no_used_size_is_zero() {
        let tree = raw_tree(vec![hot(None)], &[vec![]]);
        assert_eq!(
            tree.get_content_size(LayoutNodeId::new(0)),
            LogicalSize::default()
        );
    }

    // ==================================================================
    // LayoutTree — IFC navigation
    // ==================================================================

    #[test]
    fn get_ifc_root_layout_index_returns_the_input_unchanged_when_out_of_range() {
        let tree = build_tree(&mixed_dom());
        // Documented contract: no membership ⇒ identity. That must hold for
        // garbage indices too, and it must not panic.
        assert_eq!(tree.get_ifc_root_layout_index(usize::MAX), usize::MAX);
        assert_eq!(tree.get_ifc_root_layout_index(0), 0);
    }

    #[test]
    fn get_ifc_root_layout_index_follows_membership_only_for_non_ifc_roots() {
        let mut tree = raw_tree(vec![hot(None), hot(Some(0))], &[vec![1], vec![]]);
        tree.warm[0].inline_layout_result = Some(Box::new(CachedInlineLayout::new(
            empty_layout(),
            AvailableSpace::MaxContent,
            false,
        )));
        tree.warm[1].ifc_membership = Some(IfcMembership {
            ifc_id: IfcId(0),
            ifc_root_layout_index: 0,
            run_index: 0,
        });

        assert_eq!(
            tree.get_ifc_root_layout_index(1),
            0,
            "a text node anchors to its IFC root"
        );
        assert_eq!(
            tree.get_ifc_root_layout_index(0),
            0,
            "the IFC root itself is its own anchor"
        );

        // A node that owns an inline_layout_result must NOT be redirected, even
        // if it also carries a (stale) membership.
        tree.warm[0].ifc_membership = Some(IfcMembership {
            ifc_id: IfcId(9),
            ifc_root_layout_index: 1,
            run_index: 0,
        });
        assert_eq!(tree.get_ifc_root_layout_index(0), 0);
    }

    #[test]
    fn get_inline_layout_for_node_walks_membership_then_gives_up_cleanly() {
        let mut tree = raw_tree(vec![hot(None), hot(Some(0)), hot(Some(0))], &[vec![1, 2]]);
        let arc = empty_layout();
        tree.warm[0].inline_layout_result = Some(Box::new(CachedInlineLayout::new(
            Arc::clone(&arc),
            AvailableSpace::MaxContent,
            false,
        )));
        tree.warm[1].ifc_membership = Some(IfcMembership {
            ifc_id: IfcId(0),
            ifc_root_layout_index: 0,
            run_index: 0,
        });
        // Node 2 has neither its own layout nor a membership.
        assert!(Arc::ptr_eq(
            tree.get_inline_layout_for_node(0).unwrap(),
            &arc
        ));
        assert!(Arc::ptr_eq(
            tree.get_inline_layout_for_node(1).unwrap(),
            &arc
        ));
        assert!(tree.get_inline_layout_for_node(2).is_none());
    }

    #[test]
    fn get_inline_layout_for_node_is_none_when_membership_dangles() {
        // A membership pointing at a bogus root index must return None, not panic.
        let mut tree = raw_tree(vec![hot(None)], &[vec![]]);
        tree.warm[0].ifc_membership = Some(IfcMembership {
            ifc_id: IfcId(3),
            ifc_root_layout_index: usize::MAX,
            run_index: 0,
        });
        assert!(tree.get_inline_layout_for_node(0).is_none());

        // …and when the referenced root exists but has no cached layout.
        let mut tree = raw_tree(vec![hot(None), hot(Some(0))], &[vec![1], vec![]]);
        tree.warm[1].ifc_membership = Some(IfcMembership {
            ifc_id: IfcId(3),
            ifc_root_layout_index: 0,
            run_index: 0,
        });
        assert!(tree.get_inline_layout_for_node(1).is_none());
    }

    // ==================================================================
    // LayoutTree — dirty flags
    // ==================================================================

    /// `0 → 1 → 2` chain plus a sibling `3` under `1`.
    fn dirty_tree() -> LayoutTree {
        raw_tree(
            vec![hot(None), hot(Some(0)), hot(Some(1)), hot(Some(1))],
            &[vec![1], vec![2, 3], vec![], vec![]],
        )
    }

    #[test]
    fn mark_dirty_walks_up_to_the_root() {
        let mut tree = dirty_tree();
        tree.mark_dirty(2, DirtyFlag::Layout);
        assert_eq!(
            tree.cold(LayoutNodeId::new(2)).unwrap().dirty_flag,
            DirtyFlag::Layout
        );
        assert_eq!(
            tree.cold(LayoutNodeId::new(1)).unwrap().dirty_flag,
            DirtyFlag::Layout
        );
        assert_eq!(
            tree.cold(LayoutNodeId::new(0)).unwrap().dirty_flag,
            DirtyFlag::Layout
        );
        assert_eq!(
            tree.cold(LayoutNodeId::new(3)).unwrap().dirty_flag,
            DirtyFlag::None,
            "the sibling is untouched"
        );
    }

    #[test]
    fn mark_dirty_with_flag_none_is_a_no_op() {
        let mut tree = dirty_tree();
        tree.mark_dirty(2, DirtyFlag::None);
        assert!(tree.cold.iter().all(|c| c.dirty_flag == DirtyFlag::None));
    }

    #[test]
    fn mark_dirty_never_downgrades_an_existing_flag() {
        let mut tree = dirty_tree();
        tree.mark_dirty(2, DirtyFlag::Layout);
        tree.mark_dirty(2, DirtyFlag::Paint);
        assert_eq!(
            tree.cold(LayoutNodeId::new(2)).unwrap().dirty_flag,
            DirtyFlag::Layout,
            "Layout > Paint — a Paint request must not weaken it"
        );
    }

    #[test]
    fn mark_dirty_upgrades_paint_to_layout_and_keeps_propagating() {
        let mut tree = dirty_tree();
        tree.mark_dirty(2, DirtyFlag::Paint);
        assert_eq!(
            tree.cold(LayoutNodeId::new(0)).unwrap().dirty_flag,
            DirtyFlag::Paint
        );
        tree.mark_dirty(2, DirtyFlag::Layout);
        assert_eq!(
            tree.cold(LayoutNodeId::new(2)).unwrap().dirty_flag,
            DirtyFlag::Layout
        );
        assert_eq!(
            tree.cold(LayoutNodeId::new(0)).unwrap().dirty_flag,
            DirtyFlag::Layout
        );
    }

    #[test]
    fn mark_dirty_stops_early_when_an_ancestor_is_already_at_least_as_dirty() {
        let mut tree = dirty_tree();
        tree.mark_dirty(3, DirtyFlag::Layout); // marks 3, 1, 0
        tree.mark_dirty(2, DirtyFlag::Layout); // marks 2, then stops at 1
        assert_eq!(
            tree.cold(LayoutNodeId::new(2)).unwrap().dirty_flag,
            DirtyFlag::Layout
        );
        assert_eq!(
            tree.cold(LayoutNodeId::new(1)).unwrap().dirty_flag,
            DirtyFlag::Layout
        );
    }

    #[test]
    fn mark_dirty_out_of_range_is_a_silent_no_op() {
        let mut tree = dirty_tree();
        tree.mark_dirty(usize::MAX, DirtyFlag::Layout);
        tree.mark_dirty(tree.nodes.len(), DirtyFlag::Layout);
        assert!(tree.cold.iter().all(|c| c.dirty_flag == DirtyFlag::None));
    }

    #[test]
    fn mark_dirty_terminates_on_a_cyclic_parent_chain() {
        // Not reachable through the builder, but the `>= flag` early-out is the
        // only thing standing between a corrupted parent pointer and a hang.
        let mut tree = raw_tree(vec![hot(Some(1)), hot(Some(0))], &[vec![], vec![]]);
        tree.mark_dirty(0, DirtyFlag::Layout);
        assert_eq!(
            tree.cold(LayoutNodeId::new(0)).unwrap().dirty_flag,
            DirtyFlag::Layout
        );
        assert_eq!(
            tree.cold(LayoutNodeId::new(1)).unwrap().dirty_flag,
            DirtyFlag::Layout
        );
    }

    #[test]
    fn mark_dirty_terminates_when_a_node_is_its_own_parent() {
        let mut tree = raw_tree(vec![hot(Some(0))], &[vec![]]);
        tree.mark_dirty(0, DirtyFlag::Layout);
        assert_eq!(
            tree.cold(LayoutNodeId::new(0)).unwrap().dirty_flag,
            DirtyFlag::Layout
        );
    }

    #[test]
    fn mark_subtree_dirty_marks_descendants_but_not_ancestors_or_siblings() {
        let mut tree = dirty_tree();
        tree.mark_subtree_dirty(1, DirtyFlag::Layout);
        assert_eq!(
            tree.cold(LayoutNodeId::new(1)).unwrap().dirty_flag,
            DirtyFlag::Layout
        );
        assert_eq!(
            tree.cold(LayoutNodeId::new(2)).unwrap().dirty_flag,
            DirtyFlag::Layout
        );
        assert_eq!(
            tree.cold(LayoutNodeId::new(3)).unwrap().dirty_flag,
            DirtyFlag::Layout
        );
        assert_eq!(
            tree.cold(LayoutNodeId::new(0)).unwrap().dirty_flag,
            DirtyFlag::None,
            "mark_subtree_dirty walks DOWN only"
        );
    }

    #[test]
    fn mark_subtree_dirty_with_none_or_a_bad_index_is_a_no_op() {
        let mut tree = dirty_tree();
        tree.mark_subtree_dirty(0, DirtyFlag::None);
        tree.mark_subtree_dirty(usize::MAX, DirtyFlag::Layout);
        assert!(tree.cold.iter().all(|c| c.dirty_flag == DirtyFlag::None));
    }

    #[test]
    fn mark_subtree_dirty_does_not_downgrade() {
        let mut tree = dirty_tree();
        tree.mark_subtree_dirty(0, DirtyFlag::Layout);
        tree.mark_subtree_dirty(0, DirtyFlag::Paint);
        assert!(tree.cold.iter().all(|c| c.dirty_flag == DirtyFlag::Layout));
    }

    #[test]
    fn clear_all_dirty_flags_resets_every_node() {
        let mut tree = dirty_tree();
        tree.mark_subtree_dirty(0, DirtyFlag::Layout);
        assert!(tree.cold.iter().any(|c| c.dirty_flag != DirtyFlag::None));
        tree.clear_all_dirty_flags();
        assert!(tree.cold.iter().all(|c| c.dirty_flag == DirtyFlag::None));
    }

    #[test]
    fn clear_all_dirty_flags_on_an_empty_tree_does_not_panic() {
        let mut tree = raw_tree(Vec::new(), &[]);
        tree.clear_all_dirty_flags();
        assert!(tree.cold.is_empty());
    }

    // ==================================================================
    // LayoutTree — memory report (getters / numeric)
    // ==================================================================

    #[test]
    fn memory_report_total_is_the_sum_of_its_parts() {
        let tree = build_tree(&mixed_dom());
        let r = tree.memory_report();
        assert_eq!(r.node_count, tree.nodes.len());
        assert_eq!(
            r.total_bytes(),
            r.hot_bytes
                + r.warm_bytes
                + r.warm_inline_layout_bytes
                + r.warm_taffy_cache_bytes
                + r.cold_bytes
                + r.dom_to_layout_bytes
                + r.children_arena_bytes
                + r.children_offsets_bytes
        );
        assert!(r.hot_bytes >= r.node_count * size_of::<LayoutNodeHot>());
        assert!(r.total_bytes() > 0, "a non-empty tree retains something");
    }

    #[test]
    fn memory_report_of_an_empty_tree_is_all_zero() {
        let tree = raw_tree(Vec::new(), &[]);
        let r = tree.memory_report();
        assert_eq!(r.node_count, 0);
        assert_eq!(r.total_bytes(), 0);
    }

    #[test]
    fn memory_report_total_bytes_default_is_zero() {
        assert_eq!(LayoutTreeMemoryReport::default().total_bytes(), 0);
    }

    #[test]
    fn memory_report_total_bytes_at_the_usize_boundary_does_not_overflow() {
        // Nine byte-fields, each usize::MAX / 9 → usize::MAX - 6 (MAX ≡ 6 mod 9).
        // One notch further and `total_bytes`'s plain `+` chain would
        // overflow-panic in debug.
        let ninth = usize::MAX / 9;
        let r = LayoutTreeMemoryReport {
            node_count: 0,
            hot_bytes: ninth,
            warm_bytes: ninth,
            warm_inline_layout_bytes: ninth,
            glyph_run_bytes: ninth,
            warm_taffy_cache_bytes: ninth,
            cold_bytes: ninth,
            dom_to_layout_bytes: ninth,
            children_arena_bytes: ninth,
            children_offsets_bytes: ninth,
            // Counters, not byte totals — `total_bytes` must not add them.
            shaped_cluster_count: 0,
            shaped_glyph_count: 0,
            shaped_cluster_text_bytes: 0,
            distinct_glyph_style_arcs: 0,
            glyph_run_count: 0,
            glyph_instance_count: 0,
        };
        assert_eq!(r.total_bytes(), ninth * 9);
        assert_eq!(r.total_bytes(), usize::MAX - 6);
    }

    #[test]
    fn memory_report_counts_a_cached_inline_layout() {
        let mut tree = raw_tree(vec![hot(None)], &[vec![]]);
        let bare = tree.memory_report().warm_inline_layout_bytes;
        assert_eq!(bare, 0);

        tree.warm[0].inline_layout_result = Some(Box::new(CachedInlineLayout::new(
            layout_of(vec![tab_item(1.0, 1.0, 0.0, 0)]),
            AvailableSpace::MaxContent,
            false,
        )));
        assert!(
            tree.memory_report().warm_inline_layout_bytes >= size_of::<UnifiedLayout>(),
            "the UnifiedLayout header must at least be counted"
        );
        // The Box allocation itself is retained heap the `warm` line can't
        // see (CachedInlineLayout is boxed off LayoutNodeWarm).
        assert!(
            tree.memory_report().warm_inline_layout_bytes >= size_of::<CachedInlineLayout>(),
            "the boxed CachedInlineLayout struct must be counted"
        );
    }

    #[test]
    fn memory_report_itemizes_the_glyph_run_cache() {
        use crate::text3::glyphs::CompactGlyphRun;

        let mut tree = raw_tree(vec![hot(None), hot(Some(0))], &[vec![1], vec![]]);
        let r0 = tree.memory_report();
        assert_eq!(
            (
                r0.glyph_run_bytes,
                r0.glyph_run_count,
                r0.glyph_instance_count
            ),
            (0, 0, 0)
        );

        // Two same-style same-baseline clusters (2 + 1 glyphs) merge into ONE
        // paint run of 3 instances — the run-merging law, pinned through the
        // report counters.
        tree.warm[0].inline_layout_result = Some(Box::new(CachedInlineLayout::new(
            layout_of(vec![
                glyph_cluster_item("a", 2, 0.0, 0),
                glyph_cluster_item("b", 1, 12.0, 0),
            ]),
            AvailableSpace::MaxContent,
            false,
        )));
        let r1 = tree.memory_report();
        assert_eq!(r1.glyph_run_count, 1, "same style+font+baseline must merge");
        assert_eq!(r1.glyph_instance_count, 3);
        assert!(
            r1.glyph_run_bytes >= size_of::<CompactGlyphRun>() + 3 * size_of::<(u32, f32)>(),
            "bytes must cover the run header and all three compact entries (got {}, header {})",
            r1.glyph_run_bytes,
            size_of::<CompactGlyphRun>(),
        );

        // Arc-dedup law: a second node SHARING the same run list (a reused
        // layout clones the Arc) must add ZERO bytes and ZERO counts.
        let shared = tree.warm[0]
            .inline_layout_result
            .as_ref()
            .unwrap()
            .glyph_runs
            .clone();
        let mut second = CachedInlineLayout::new(
            layout_of(vec![glyph_cluster_item("c", 1, 0.0, 0)]),
            AvailableSpace::MaxContent,
            false,
        );
        second.glyph_runs = shared;
        tree.warm[1].inline_layout_result = Some(Box::new(second));
        let r2 = tree.memory_report();
        assert_eq!(
            (
                r2.glyph_run_bytes,
                r2.glyph_run_count,
                r2.glyph_instance_count
            ),
            (
                r1.glyph_run_bytes,
                r1.glyph_run_count,
                r1.glyph_instance_count
            ),
            "a shared Arc must not be double-counted"
        );

        // A DISTINCT run list does count.
        let third = CachedInlineLayout::new(
            layout_of(vec![glyph_cluster_item("d", 1, 0.0, 0)]),
            AvailableSpace::MaxContent,
            false,
        );
        tree.warm[1].inline_layout_result = Some(Box::new(third));
        let r3 = tree.memory_report();
        assert_eq!(r3.glyph_run_count, 2);
        assert_eq!(r3.glyph_instance_count, 4);
        assert!(r3.glyph_run_bytes > r1.glyph_run_bytes);
    }

    #[test]
    fn root_node_returns_the_hot_node_at_the_root_index() {
        let sd = mixed_dom();
        let tree = build_tree(&sd);
        let root = tree.root_node();
        assert_eq!(root.parent, None);
        assert_eq!(root.dom_node_id, sd.root.into_crate_internal());
    }

    // ==================================================================
    // LayoutTree::resolve_box_props (numeric / NaN-inf)
    // ==================================================================

    #[test]
    fn resolve_box_props_out_of_range_is_a_no_op() {
        let mut tree = build_tree(&mixed_dom());
        tree.resolve_box_props(usize::MAX, VIEWPORT, VIEWPORT, 16.0, 16.0);
        tree.resolve_box_props(tree.nodes.len(), VIEWPORT, VIEWPORT, 16.0, 16.0);
    }

    #[test]
    fn resolve_box_props_keeps_the_stored_props_finite_for_nan_and_inf_inputs() {
        let sd = styled(
            Dom::create_body().with_child(div_class("m")),
            ".m { margin: 50%; padding: 10em; border: 1px solid black; }",
        );
        let mut tree = build_tree(&sd);

        for (cb, vp, efs, rfs) in [
            (
                LogicalSize::new(f32::NAN, f32::NAN),
                LogicalSize::new(f32::NAN, f32::NAN),
                f32::NAN,
                f32::NAN,
            ),
            (
                LogicalSize::new(f32::INFINITY, f32::INFINITY),
                LogicalSize::new(f32::INFINITY, f32::INFINITY),
                f32::INFINITY,
                f32::INFINITY,
            ),
            (
                LogicalSize::new(f32::NEG_INFINITY, 0.0),
                LogicalSize::new(0.0, f32::NEG_INFINITY),
                f32::NEG_INFINITY,
                0.0,
            ),
            (
                LogicalSize::new(f32::MAX, f32::MAX),
                LogicalSize::new(f32::MAX, f32::MAX),
                f32::MAX,
                f32::MAX,
            ),
            (
                LogicalSize::new(0.0, 0.0),
                LogicalSize::new(0.0, 0.0),
                0.0,
                0.0,
            ),
        ] {
            tree.resolve_box_props(1, cb, vp, efs, rfs);
            let bp = tree.get(LayoutNodeId::new(1)).unwrap().box_props.unpack();
            for v in [
                bp.margin.top,
                bp.margin.right,
                bp.margin.bottom,
                bp.margin.left,
                bp.padding.top,
                bp.padding.left,
                bp.border.top,
                bp.border.left,
            ] {
                assert!(
                    v.is_finite(),
                    "the i16×10 packing must launder NaN/inf into a finite value, got {v}"
                );
                assert!(
                    (-3277.0..=3277.0).contains(&v),
                    "packed edges are clamped to ±3276.8px, got {v}"
                );
            }
        }
    }

    #[test]
    fn resolve_box_props_resolves_percentages_against_the_containing_block() {
        let sd = styled(
            Dom::create_body().with_child(div_class("m")),
            ".m { margin-left: 50%; }",
        );
        let mut tree = build_tree(&sd);
        tree.resolve_box_props(1, LogicalSize::new(200.0, 100.0), VIEWPORT, 16.0, 16.0);
        let bp = tree.get(LayoutNodeId::new(1)).unwrap().box_props.unpack();
        assert!(
            (bp.margin.left - 100.0).abs() < 0.2,
            "50% of a 200px containing block ≈ 100px, got {}",
            bp.margin.left
        );
    }

    // ==================================================================
    // Anonymous box generation via the real builder
    // ==================================================================

    #[test]
    fn a_whitespace_only_inline_run_generates_no_anonymous_box() {
        let sd = mixed_dom();
        let tree = build_tree(&sd);
        let ws = text_node(&sd, " \n\t");
        assert!(
            !tree.dom_to_layout.contains_key(&ws),
            "CSS 2.1 §9.2.2.1: collapsible whitespace generates no box"
        );
        assert!(
            tree.nodes.iter().all(|n| n.dom_node_id != Some(ws)),
            "…and no layout node references it"
        );
    }

    #[test]
    fn a_real_inline_run_next_to_a_block_sibling_gets_exactly_one_anonymous_wrapper() {
        let sd = mixed_dom();
        let tree = build_tree(&sd);
        let wrappers: Vec<usize> = (0..tree.nodes.len())
            .filter(|&i| {
                tree.cold(LayoutNodeId::new(i)).unwrap().anonymous_type
                    == Some(AnonymousBoxType::InlineWrapper)
            })
            .collect();
        assert_eq!(
            wrappers.len(),
            1,
            "only the trailing `tail` run needs wrapping"
        );

        let w = wrappers[0];
        assert_eq!(
            tree.get(LayoutNodeId::new(w)).unwrap().dom_node_id,
            None,
            "anon boxes have no DOM node"
        );
        assert_eq!(
            tree.cold(LayoutNodeId::new(w)).unwrap().dirty_flag,
            DirtyFlag::Layout
        );
        let tail = text_node(&sd, "tail");
        let kids = tree.children(w);
        assert_eq!(kids.len(), 1);
        assert_eq!(
            tree.get(LayoutNodeId::new(kids[0])).unwrap().dom_node_id,
            Some(tail)
        );
    }

    #[test]
    fn an_all_inline_block_container_gets_no_anonymous_wrapper() {
        let sd = mixed_dom();
        let tree = build_tree(&sd);
        // `.block` (DOM 1) holds only inline children — the all-inline fast path
        // must hand them straight to the parent, with no wrapper in between.
        let block_idx = (0..tree.nodes.len())
            .find(|&i| tree.get(LayoutNodeId::new(i)).unwrap().dom_node_id == Some(NodeId::new(1)))
            .expect("the .block layout node");
        let kids = tree.children(block_idx);
        assert_eq!(kids.len(), 2, "the text run and the inline div, unwrapped");
        assert!(
            kids.iter().all(|&c| tree
                .cold(LayoutNodeId::new(c))
                .unwrap()
                .anonymous_type
                .is_none()),
            "an all-inline block container needs no anonymous wrapper"
        );
        assert_eq!(
            tree.get(LayoutNodeId::new(block_idx))
                .unwrap()
                .formatting_context,
            FormattingContext::Inline,
            "it establishes an IFC instead"
        );
    }

    #[test]
    fn the_marker_pseudo_element_is_inserted_as_the_first_child_of_a_list_item() {
        let sd = styled(
            Dom::create_body().with_child(div_class("li").with_child(
                Dom::create_text_do_not_use_without_block_level_wrapper("item"),
            )),
            ".li { display: list-item; }",
        );
        let tree = build_tree(&sd);

        let marker = (0..tree.nodes.len())
            .find(|&i| {
                tree.warm(LayoutNodeId::new(i)).unwrap().pseudo_element
                    == Some(PseudoElement::Marker)
            })
            .expect("display:list-item must generate a ::marker");
        let li = tree
            .get(LayoutNodeId::new(marker))
            .unwrap()
            .parent
            .expect("marker has a parent");
        assert_eq!(
            tree.children(li)[0],
            marker,
            "CSS Lists 3 §3.1: ::marker is the FIRST child"
        );
        assert_eq!(
            tree.get(LayoutNodeId::new(marker)).unwrap().dom_node_id,
            tree.get(LayoutNodeId::new(li)).unwrap().dom_node_id,
            "the marker shares the list-item's DOM node for counter/style resolution"
        );
        assert_eq!(
            tree.get(LayoutNodeId::new(marker))
                .unwrap()
                .formatting_context,
            FormattingContext::Inline
        );
        assert!(
            tree.dom_to_layout[&tree
                .get(LayoutNodeId::new(li))
                .unwrap()
                .dom_node_id
                .unwrap()]
                .contains(&LayoutNodeId::new(marker)),
            "the marker is registered in dom_to_layout for counter resolution"
        );
    }

    #[test]
    fn display_none_children_never_reach_the_layout_tree() {
        let sd = styled(
            Dom::create_body()
                .with_child(div_class("gone"))
                .with_child(div_class("here")),
            ".gone { display: none; } .here { display: block; }",
        );
        let tree = build_tree(&sd);
        assert_eq!(
            tree.children(tree.root).len(),
            1,
            "display:none generates no box"
        );
    }

    #[test]
    fn display_contents_promotes_its_children_to_the_grandparent() {
        let sd = styled(
            Dom::create_body().with_child(div_class("c").with_child(div_class("kid"))),
            ".c { display: contents; } .kid { display: block; }",
        );
        let tree = build_tree(&sd);
        // The `.c` box is removed from its parent's child list; `.kid` is hoisted.
        let root_kids = tree.children(tree.root);
        assert!(
            root_kids.iter().any(|&i| tree
                .warm(LayoutNodeId::new(i))
                .unwrap()
                .computed_style
                .display
                == LayoutDisplay::Block),
            "the promoted child must be a direct child of the root"
        );
    }

    #[test]
    fn a_table_with_a_bare_cell_gets_an_anonymous_row() {
        let sd = styled(
            Dom::create_body().with_child(div_class("t").with_child(div_class("cell"))),
            ".t { display: table; } .cell { display: table-cell; }",
        );
        let tree = build_tree(&sd);
        assert!(
            (0..tree.nodes.len()).any(|i| {
                tree.cold(LayoutNodeId::new(i)).unwrap().anonymous_type
                    == Some(AnonymousBoxType::TableRow)
            }),
            "CSS 2.2 §17.2.1 stage 2: a non-proper table child is wrapped in an anonymous row"
        );
    }

    #[test]
    fn whitespace_between_table_rows_is_dropped_not_wrapped() {
        let sd = styled(
            Dom::create_body().with_child(
                div_class("t")
                    .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                        "   ",
                    ))
                    .with_child(div_class("row")),
            ),
            ".t { display: table; } .row { display: table-row; }",
        );
        let tree = build_tree(&sd);
        let ws = text_node(&sd, "   ");
        assert!(
            !tree.dom_to_layout.contains_key(&ws),
            "stage 1: irrelevant (whitespace) boxes are removed"
        );
        assert!(
            !(0..tree.nodes.len()).any(|i| tree.cold(LayoutNodeId::new(i)).unwrap().anonymous_type
                == Some(AnonymousBoxType::TableRow)),
            "and no anonymous row is generated for it"
        );
    }

    #[test]
    fn table_column_children_are_suppressed_entirely() {
        let sd = styled(
            Dom::create_body().with_child(div_class("col").with_child(div_class("kid"))),
            ".col { display: table-column; } .kid { display: block; }",
        );
        let tree = build_tree(&sd);
        // CSS 2.2 §17.2.1: all children of a table-column are display:none.
        let col = tree.children(tree.root)[0];
        assert!(tree.children(col).is_empty());
    }

    // ==================================================================
    // LayoutTreeBuilder (constructor / numeric / boundary)
    // ==================================================================

    #[test]
    fn builder_new_starts_completely_empty() {
        let b = LayoutTreeBuilder::new(VIEWPORT);
        assert!(b.get(0).is_none());
        assert!(b.get(usize::MAX).is_none());
        assert!(b.nodes.is_empty());
        assert!(b.dom_to_layout.is_empty());
        assert_eq!(b.viewport_size, VIEWPORT);
    }

    #[test]
    fn builder_new_accepts_degenerate_viewports() {
        for vp in [
            LogicalSize::new(0.0, 0.0),
            LogicalSize::new(-1.0, -1.0),
            LogicalSize::new(f32::MAX, f32::MAX),
            LogicalSize::new(f32::NAN, f32::INFINITY),
        ] {
            let b = LayoutTreeBuilder::new(vp);
            assert!(b.nodes.is_empty());
        }
    }

    #[test]
    fn builder_get_and_get_mut_are_none_out_of_range() {
        let sd = mixed_dom();
        let mut b = LayoutTreeBuilder::new(VIEWPORT);
        let mut msgs = None;
        let root = b.create_node_from_dom(&sd, NodeId::ZERO, None, &mut msgs);
        assert_eq!(root, 0);
        assert!(b.get(0).is_some());
        assert!(b.get_mut(0).is_some());
        for idx in [1, usize::MAX, usize::MAX - 1] {
            assert!(b.get(idx).is_none(), "get({idx})");
            assert!(b.get_mut(idx).is_none(), "get_mut({idx})");
        }
    }

    #[test]
    fn create_anonymous_node_wires_up_parent_children_and_cold_defaults() {
        let sd = mixed_dom();
        let mut b = LayoutTreeBuilder::new(VIEWPORT);
        let mut msgs = None;
        let root = b.create_node_from_dom(&sd, NodeId::ZERO, None, &mut msgs);
        let root_fc = b.get(root).unwrap().formatting_context;

        let anon = b.create_anonymous_node(
            root,
            AnonymousBoxType::TableCell,
            FormattingContext::TableCell,
        );
        assert_eq!(anon, 1, "anon nodes are appended");

        let n = b.get(anon).unwrap();
        assert_eq!(n.dom_node_id, None, "anonymous ⇒ no DOM node");
        assert_eq!(n.anonymous_type, Some(AnonymousBoxType::TableCell));
        assert_eq!(n.formatting_context, FormattingContext::TableCell);
        assert_eq!(n.parent, Some(root));
        assert_eq!(n.parent_formatting_context, Some(root_fc));
        assert_eq!(n.dirty_flag, DirtyFlag::Layout, "a fresh box needs layout");
        assert!(n.children.is_empty());
        assert_eq!(n.subtree_hash, SubtreeHash(0));
        assert!(n.ifc_id.is_none());
        assert_eq!(b.get(root).unwrap().children, vec![anon]);
        assert!(
            b.dom_to_layout
                .values()
                .all(|v| !v.contains(&LayoutNodeId::new(anon))),
            "anon boxes are never registered in dom_to_layout"
        );
    }

    #[test]
    fn create_anonymous_node_appends_in_call_order() {
        let sd = mixed_dom();
        let mut b = LayoutTreeBuilder::new(VIEWPORT);
        let mut msgs = None;
        let root = b.create_node_from_dom(&sd, NodeId::ZERO, None, &mut msgs);
        let a = b.create_anonymous_node(
            root,
            AnonymousBoxType::TableRow,
            FormattingContext::TableRow,
        );
        let c = b.create_anonymous_node(
            root,
            AnonymousBoxType::TableCell,
            FormattingContext::TableCell,
        );
        assert_eq!((a, c), (1, 2));
        assert_eq!(b.get(root).unwrap().children, vec![a, c]);
    }

    #[test]
    fn create_node_from_dom_registers_the_dom_mapping_and_the_parent_link() {
        let sd = mixed_dom();
        let mut b = LayoutTreeBuilder::new(VIEWPORT);
        let mut msgs = None;
        let root = b.create_node_from_dom(&sd, NodeId::ZERO, None, &mut msgs);
        let child = b.create_node_from_dom(&sd, NodeId::new(1), Some(root), &mut msgs);

        assert_eq!(b.get(child).unwrap().dom_node_id, Some(NodeId::new(1)));
        assert_eq!(b.get(child).unwrap().parent, Some(root));
        assert_eq!(b.get(root).unwrap().children, vec![child]);
        assert_eq!(b.dom_to_layout[&NodeId::new(1)], vec![LayoutNodeId::new(child)]);
        assert_eq!(b.get(child).unwrap().dirty_flag, DirtyFlag::Layout);
    }

    #[test]
    fn create_node_from_dom_turns_the_roots_visible_overflow_into_auto() {
        // CSS Overflow 3 §3.3 — only for the root (parent == None).
        let sd = styled(
            Dom::create_body().with_child(div_class("d")),
            ".d { display: block; }",
        );
        let mut b = LayoutTreeBuilder::new(VIEWPORT);
        let mut msgs = None;
        let root = b.create_node_from_dom(&sd, NodeId::ZERO, None, &mut msgs);
        let child = b.create_node_from_dom(&sd, NodeId::new(1), Some(root), &mut msgs);

        let root_style = &b.get(root).unwrap().computed_style;
        assert_ne!(root_style.overflow_x, LayoutOverflow::Visible);
        assert_ne!(root_style.overflow_y, LayoutOverflow::Visible);

        let child_style = &b.get(child).unwrap().computed_style;
        assert_eq!(
            child_style.overflow_x,
            LayoutOverflow::Visible,
            "the rule applies to the viewport only, not to every node"
        );
    }

    #[test]
    fn clone_node_from_old_resets_children_and_dirty_state() {
        let sd = mixed_dom();
        let tree = build_tree(&sd);
        let old_root = tree.get_full_node(0).unwrap();
        let old_child = tree.get_full_node(1).unwrap();
        assert!(
            !old_root.children.is_empty(),
            "the source root has children"
        );

        let mut b = LayoutTreeBuilder::new(VIEWPORT);
        let root = b.clone_node_from_old(&old_root, None, old_root.dom_node_id);
        let child = b.clone_node_from_old(&old_child, Some(root), old_child.dom_node_id);
        assert_eq!((root, child), (0, 1));

        assert!(
            b.get(root).unwrap().children == vec![child],
            "the clone's children come only from later clone calls"
        );
        assert!(b.get(child).unwrap().children.is_empty());
        assert_eq!(b.get(child).unwrap().parent, Some(root));
        assert_eq!(b.get(child).unwrap().dirty_flag, DirtyFlag::None);
        let root_fc = b.get(root).unwrap().formatting_context;
        assert_eq!(
            b.get(child).unwrap().parent_formatting_context,
            Some(root_fc)
        );
    }

    #[test]
    fn clone_node_from_old_skips_dom_registration_for_anonymous_nodes() {
        let sd = mixed_dom();
        let tree = build_tree(&sd);
        let anon = (0..tree.nodes.len())
            .find(|&i| {
                tree.cold(LayoutNodeId::new(i))
                    .unwrap()
                    .anonymous_type
                    .is_some()
            })
            .expect("mixed_dom generates one anonymous wrapper");
        let old = tree.get_full_node(anon).unwrap();
        assert_eq!(old.dom_node_id, None);

        let mut b = LayoutTreeBuilder::new(VIEWPORT);
        let idx = b.clone_node_from_old(&old, None, old.dom_node_id);
        assert_eq!(idx, 0);
        assert!(
            b.dom_to_layout.is_empty(),
            "a node with no dom_node_id must not create a mapping entry"
        );
    }

    /// A clone takes the identity it is given, not the identity it was
    /// copied from.
    ///
    /// Reconciliation falls back to POSITIONAL matching when a new child's
    /// DOM id is absent from the old child list (`cache.rs`, the
    /// `.or_else(|| old_children_indices.get(i))` arm). That pairs an old
    /// node with a new node of a DIFFERENT id, and the clone is taken to
    /// reuse the old node's measurements. Carrying the old id through made
    /// the new tree describe a DOM that no longer exists: after a ribbon
    /// tab switch shrank the tree, `compute_counters` panicked indexing
    /// `node_data[52]` on a 37-node StyledDom, and everything quieter —
    /// style lookups, node rects, damage attribution — read the wrong node.
    ///
    /// NEGATIVE CONTROL: restoring `new_node.dom_node_id` to the old value
    /// (i.e. dropping the `new_node.dom_node_id = new_dom_id` assignment)
    /// makes both assertions below fail — verified.
    #[test]
    fn a_clone_takes_the_new_dom_identity_not_the_one_it_was_copied_from() {
        let sd = mixed_dom();
        let tree = build_tree(&sd);
        // Any node that HAS a DOM id; its id is the "old" one.
        let old_idx = (0..tree.nodes.len())
            .find(|&i| tree.get_full_node(i).and_then(|n| n.dom_node_id).is_some())
            .expect("mixed_dom has DOM-backed nodes");
        let old = tree.get_full_node(old_idx).unwrap();
        let old_id = old.dom_node_id.unwrap();

        // Reconcile it against a DIFFERENT DOM node, as the positional
        // fallback does.
        let new_id = NodeId::new(old_id.index() + 7);

        let mut b = LayoutTreeBuilder::new(VIEWPORT);
        let idx = b.clone_node_from_old(&old, None, Some(new_id));

        assert_eq!(
            b.get(idx).unwrap().dom_node_id,
            Some(new_id),
            "the clone must describe the node it was reconciled AGAINST"
        );
        assert_eq!(
            b.dom_to_layout.get(&new_id),
            Some(&[LayoutNodeId::new(idx)][..]),
            "dom_to_layout must index the clone under its NEW id"
        );
        assert!(
            !b.dom_to_layout.contains_key(&old_id),
            "the identity it was copied from must leave no mapping behind - a stale entry here is \
             what hands a later lookup a different node's rect"
        );
    }

    #[test]
    fn build_flattens_children_into_the_arena_losslessly() {
        let sd = mixed_dom();
        let mut builder = LayoutTreeBuilder::new(VIEWPORT);
        let mut msgs = None;
        let root_id = sd.root.into_crate_internal().unwrap_or(NodeId::ZERO);
        let root = builder.process_node(&sd, root_id, None, &mut msgs).unwrap();
        let expected: Vec<Vec<usize>> = builder.nodes.iter().map(|n| n.children.clone()).collect();

        let tree = builder.build(root);
        assert_eq!(tree.nodes.len(), expected.len());
        assert_eq!(tree.warm.len(), expected.len());
        assert_eq!(tree.cold.len(), expected.len());
        for (i, want) in expected.iter().enumerate() {
            assert_eq!(tree.children(i), want.as_slice(), "node {i}");
        }
    }

    #[test]
    fn build_on_an_empty_builder_yields_an_empty_tree() {
        let tree = LayoutTreeBuilder::new(VIEWPORT).build(0);
        assert!(tree.nodes.is_empty());
        assert!(tree.children_arena.is_empty());
        assert!(tree.children_offsets.is_empty());
        assert!(tree.subtree_needs_intrinsic.is_empty());
        assert!(tree.get(LayoutNodeId::new(0)).is_none());
        assert!(tree.children(0).is_empty());
        assert_eq!(
            tree.get_content_size(LayoutNodeId::new(0)),
            LogicalSize::default()
        );
        assert_eq!(tree.memory_report().node_count, 0);
    }

    #[test]
    fn build_with_an_out_of_range_root_index_does_not_panic() {
        let sd = mixed_dom();
        let mut builder = LayoutTreeBuilder::new(VIEWPORT);
        let mut msgs = None;
        builder
            .process_node(&sd, NodeId::ZERO, None, &mut msgs)
            .unwrap();

        let tree = builder.build(usize::MAX);
        assert_eq!(tree.root, usize::MAX, "build() stores the index verbatim");
        assert!(tree.get(LayoutNodeId::new(tree.root)).is_none());
        assert!(tree.children(tree.root).is_empty());
        assert_eq!(tree.get_ifc_root_layout_index(tree.root), usize::MAX);
    }

    #[test]
    fn blockify_node_display_blockifies_an_inline_flex_item() {
        let sd = styled(
            Dom::create_body().with_child(div_class("f").with_child(div_class("i"))),
            ".f { display: flex; } .i { display: inline; }",
        );
        let mut b = LayoutTreeBuilder::new(VIEWPORT);
        let mut msgs = None;
        let root = b.create_node_from_dom(&sd, NodeId::ZERO, None, &mut msgs);
        let flex = b.create_node_from_dom(&sd, NodeId::new(1), Some(root), &mut msgs);
        let item = b.create_node_from_dom(&sd, NodeId::new(2), Some(flex), &mut msgs);

        assert_eq!(
            b.get(flex).unwrap().formatting_context,
            FormattingContext::Flex
        );
        assert_eq!(
            b.get(item).unwrap().computed_style.display,
            LayoutDisplay::Inline
        );

        b.blockify_node_display(&sd, NodeId::new(2), item, Some(flex));

        assert_eq!(
            b.get(item).unwrap().computed_style.display,
            LayoutDisplay::Block,
            "CSS Display 3 §2.7: a flex item's inline display blockifies"
        );
        assert!(matches!(
            b.get(item).unwrap().formatting_context,
            FormattingContext::Block { .. }
        ));
    }

    #[test]
    fn blockify_node_display_leaves_a_plain_block_child_alone() {
        let sd = styled(
            Dom::create_body().with_child(div_class("p").with_child(div_class("b"))),
            ".p { display: block; } .b { display: block; }",
        );
        let mut b = LayoutTreeBuilder::new(VIEWPORT);
        let mut msgs = None;
        let root = b.create_node_from_dom(&sd, NodeId::ZERO, None, &mut msgs);
        let p = b.create_node_from_dom(&sd, NodeId::new(1), Some(root), &mut msgs);
        let child = b.create_node_from_dom(&sd, NodeId::new(2), Some(p), &mut msgs);
        let before = b.get(child).unwrap().formatting_context;

        b.blockify_node_display(&sd, NodeId::new(2), child, Some(p));
        assert_eq!(
            b.get(child).unwrap().computed_style.display,
            LayoutDisplay::Block
        );
        assert_eq!(b.get(child).unwrap().formatting_context, before);
    }

    #[test]
    fn blockify_node_display_with_a_bogus_node_index_is_a_no_op() {
        let sd = mixed_dom();
        let mut b = LayoutTreeBuilder::new(VIEWPORT);
        let mut msgs = None;
        let root = b.create_node_from_dom(&sd, NodeId::ZERO, None, &mut msgs);
        // A valid DOM id with a garbage layout index must not panic: both the
        // read and the write go through `get`/`get_mut`.
        b.blockify_node_display(&sd, NodeId::ZERO, usize::MAX, None);
        b.blockify_node_display(&sd, NodeId::ZERO, 999, Some(usize::MAX));
        assert_eq!(b.nodes.len(), 1);
        assert!(b.get(root).is_some());
    }

    // ==================================================================
    // blockify_flex_item_if_table_internal (numeric / slice bounds)
    // ==================================================================

    #[test]
    fn blockify_flex_item_rewrites_every_table_internal_context() {
        let tree = build_tree(&mixed_dom());
        let mut nodes = vec![tree.get_full_node(0).unwrap()];

        for fc in [
            FormattingContext::TableCell,
            FormattingContext::TableRow,
            FormattingContext::TableRowGroup,
            FormattingContext::TableColumnGroup,
            FormattingContext::TableCaption,
            FormattingContext::Table,
        ] {
            nodes[0].formatting_context = fc;
            blockify_flex_item_if_table_internal(&mut nodes, 0);
            assert_eq!(
                nodes[0].formatting_context,
                FormattingContext::Block {
                    establishes_new_context: true
                },
                "{fc:?} is table-internal and must blockify"
            );
        }
    }

    #[test]
    fn blockify_flex_item_leaves_non_table_contexts_untouched() {
        let tree = build_tree(&mixed_dom());
        let mut nodes = vec![tree.get_full_node(0).unwrap()];

        for fc in [
            FormattingContext::Inline,
            FormattingContext::InlineBlock,
            FormattingContext::Flex,
            FormattingContext::Grid,
            FormattingContext::None,
            FormattingContext::Contents,
            FormattingContext::Block {
                establishes_new_context: false,
            },
        ] {
            nodes[0].formatting_context = fc;
            blockify_flex_item_if_table_internal(&mut nodes, 0);
            assert_eq!(nodes[0].formatting_context, fc, "{fc:?} must be left alone");
        }
    }

    #[test]
    fn blockify_flex_item_out_of_range_or_empty_is_a_no_op() {
        let tree = build_tree(&mixed_dom());
        let mut nodes = vec![tree.get_full_node(0).unwrap()];
        nodes[0].formatting_context = FormattingContext::TableCell;

        blockify_flex_item_if_table_internal(&mut nodes, 1);
        blockify_flex_item_if_table_internal(&mut nodes, usize::MAX);
        blockify_flex_item_if_table_internal(&mut [], 0);
        blockify_flex_item_if_table_internal(&mut [], usize::MAX);
        assert_eq!(nodes[0].formatting_context, FormattingContext::TableCell);
    }

    #[test]
    fn table_cell_flex_items_do_not_produce_anonymous_table_boxes() {
        // CSS Flexbox §3: two `display:table-cell` flex items become two
        // independent block flex items, NOT one anonymous table row.
        let sd = styled(
            Dom::create_body().with_child(
                div_class("f")
                    .with_child(div_class("c"))
                    .with_child(div_class("c")),
            ),
            ".f { display: flex; } .c { display: table-cell; }",
        );
        let tree = build_tree(&sd);
        assert!(
            (0..tree.nodes.len()).all(|i| tree
                .cold(LayoutNodeId::new(i))
                .unwrap()
                .anonymous_type
                .is_none()),
            "no anonymous table boxes for blockified flex items"
        );
        let flex = tree.children(tree.root)[0];
        for &c in tree.children(flex) {
            assert!(matches!(
                tree.get(LayoutNodeId::new(c)).unwrap().formatting_context,
                FormattingContext::Block { .. }
            ));
        }
    }

    // ==================================================================
    // Shrink-to-fit bitmap
    // ==================================================================

    #[test]
    fn is_shrink_to_fit_context_is_true_for_the_intrinsic_reading_contexts() {
        let sd = mixed_dom();
        for fc in [
            FormattingContext::Flex,
            FormattingContext::Grid,
            FormattingContext::Table,
            FormattingContext::InlineBlock,
        ] {
            assert!(
                is_shrink_to_fit_context(&sd, None, fc),
                "{fc:?} sizes from children's intrinsics"
            );
        }
    }

    #[test]
    fn is_shrink_to_fit_context_is_false_for_a_plain_block_with_no_dom_node() {
        let sd = mixed_dom();
        for fc in [
            FormattingContext::Block {
                establishes_new_context: false,
            },
            FormattingContext::Block {
                establishes_new_context: true,
            },
            FormattingContext::Inline,
            FormattingContext::None,
            FormattingContext::TableRow,
        ] {
            assert!(
                !is_shrink_to_fit_context(&sd, None, fc),
                "{fc:?} with no DOM node cannot be float/abspos ⇒ not STF"
            );
        }
    }

    #[test]
    fn is_shrink_to_fit_context_catches_floats_and_abspos() {
        let sd = styled(
            Dom::create_body()
                .with_child(div_class("fl"))
                .with_child(div_class("ab"))
                .with_child(div_class("fx"))
                .with_child(div_class("plain")),
            ".fl { float: left; } .ab { position: absolute; } .fx { position: fixed; } .plain { \
             display: block; }",
        );
        let block = FormattingContext::Block {
            establishes_new_context: false,
        };
        assert!(
            is_shrink_to_fit_context(&sd, Some(NodeId::new(1)), block),
            "float:left"
        );
        assert!(
            is_shrink_to_fit_context(&sd, Some(NodeId::new(2)), block),
            "position:absolute"
        );
        assert!(
            is_shrink_to_fit_context(&sd, Some(NodeId::new(3)), block),
            "position:fixed"
        );
        assert!(
            !is_shrink_to_fit_context(&sd, Some(NodeId::new(4)), block),
            "an in-flow static block is sized top-down ⇒ not STF"
        );
    }

    #[test]
    fn compute_subtree_needs_intrinsic_is_one_bit_per_node() {
        let sd = mixed_dom();
        let tree = build_tree(&sd);
        let bits = compute_subtree_needs_intrinsic(&sd, &tree);
        assert_eq!(bits.len(), tree.nodes.len());
        assert_eq!(tree.subtree_needs_intrinsic.len(), tree.nodes.len());
    }

    #[test]
    fn compute_subtree_needs_intrinsic_is_all_false_for_a_pure_block_tree() {
        let sd = mixed_dom();
        let tree = build_tree(&sd);
        assert!(
            compute_subtree_needs_intrinsic(&sd, &tree)
                .iter()
                .all(|b| !b),
            "nothing in mixed_dom() is flex/grid/table/float/abspos"
        );
    }

    #[test]
    fn compute_subtree_needs_intrinsic_propagates_a_deep_flex_up_to_the_root() {
        let sd = styled(
            Dom::create_body()
                .with_child(div_class("a").with_child(div_class("b").with_child(div_class("f")))),
            ".a { display: block; } .b { display: block; } .f { display: flex; }",
        );
        let tree = build_tree(&sd);
        let bits = compute_subtree_needs_intrinsic(&sd, &tree);
        assert!(
            bits[tree.root],
            "out[i] = self || any(children) — must reach the root"
        );
        assert!(
            bits.iter().all(|b| *b),
            "every node on the chain is on the flex path"
        );
    }

    #[test]
    fn compute_subtree_needs_intrinsic_leaves_a_flex_free_sibling_branch_false() {
        let sd = styled(
            Dom::create_body()
                .with_child(div_class("f"))
                .with_child(div_class("plain")),
            ".f { display: flex; } .plain { display: block; }",
        );
        let tree = build_tree(&sd);
        let bits = compute_subtree_needs_intrinsic(&sd, &tree);
        let kids = tree.children(tree.root);
        let flex = kids
            .iter()
            .copied()
            .find(|&i| {
                tree.get(LayoutNodeId::new(i)).unwrap().formatting_context
                    == FormattingContext::Flex
            })
            .expect("the flex child");
        let plain = kids
            .iter()
            .copied()
            .find(|&i| i != flex)
            .expect("the plain child");
        assert!(bits[flex]);
        assert!(
            !bits[plain],
            "a sibling that reads no intrinsics stays false"
        );
        assert!(bits[tree.root], "…but the root still sees the flex branch");
    }

    #[test]
    fn compute_subtree_needs_intrinsic_on_an_empty_tree_is_empty() {
        let sd = mixed_dom();
        let tree = raw_tree(Vec::new(), &[]);
        assert!(compute_subtree_needs_intrinsic(&sd, &tree).is_empty());
    }

    // ==================================================================
    // Level / display predicates
    // ==================================================================

    #[test]
    fn is_block_level_matches_the_block_level_display_values() {
        let sd = styled(
            Dom::create_body()
                .with_child(div_class("b"))
                .with_child(div_class("i")),
            ".b { display: block; } .i { display: inline; }",
        );
        assert!(is_block_level(&sd, NodeId::new(1)));
        assert!(!is_block_level(&sd, NodeId::new(2)));
    }

    #[test]
    fn is_block_level_covers_the_table_and_list_item_families() {
        for (css_display, want) in [
            ("block", true),
            ("flow-root", true),
            ("flex", true),
            ("grid", true),
            ("table", true),
            ("table-row", true),
            ("table-cell", true),
            ("table-caption", true),
            ("list-item", true),
            ("inline", false),
            ("inline-block", false),
            ("inline-flex", false),
            ("inline-grid", false),
            ("inline-table", false),
            ("none", false),
        ] {
            let sd = styled(
                Dom::create_body().with_child(div_class("x")),
                &format!(".x {{ display: {css_display}; }}"),
            );
            assert_eq!(
                is_block_level(&sd, NodeId::new(1)),
                want,
                "display:{css_display}"
            );
        }
    }

    #[test]
    fn is_inline_level_is_always_true_for_text_regardless_of_display() {
        let sd = styled(
            Dom::create_body().with_child(
                div_class("b")
                    .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("t")),
            ),
            ".b { display: block; }",
        );
        let t = text_node(&sd, "t");
        assert!(
            is_inline_level(&sd, t),
            "text nodes are inline-level by definition"
        );
        assert!(
            !is_inline_level(&sd, NodeId::new(1)),
            "the block div is not"
        );
    }

    #[test]
    fn is_inline_level_matches_the_inline_display_family() {
        for (css_display, want) in [
            ("inline", true),
            ("inline list-item", true),
            ("inline-block", true),
            ("inline-table", true),
            ("inline-flex", true),
            ("inline-grid", true),
            ("block", false),
            ("flex", false),
            ("table", false),
            ("list-item", false),
        ] {
            let sd = styled(
                Dom::create_body().with_child(div_class("x")),
                &format!(".x {{ display: {css_display}; }}"),
            );
            assert_eq!(
                is_inline_level(&sd, NodeId::new(1)),
                want,
                "display:{css_display}"
            );
        }
    }

    #[test]
    fn block_and_inline_level_are_mutually_exclusive_for_element_nodes() {
        for css_display in [
            "block",
            "inline",
            "inline-block",
            "flex",
            "inline-flex",
            "grid",
            "table",
            "list-item",
        ] {
            let sd = styled(
                Dom::create_body().with_child(div_class("x")),
                &format!(".x {{ display: {css_display}; }}"),
            );
            let id = NodeId::new(1);
            assert!(
                !(is_block_level(&sd, id) && is_inline_level(&sd, id)),
                "display:{css_display} cannot be both block- and inline-level"
            );
        }
    }

    #[test]
    fn has_only_inline_children_is_false_for_a_childless_node() {
        let sd = styled(
            Dom::create_body().with_child(div_class("e")),
            ".e { display: block; }",
        );
        assert!(
            !has_only_inline_children(&sd, NodeId::new(1)),
            "no children ⇒ no IFC (it's empty, not inline)"
        );
    }

    #[test]
    fn has_only_inline_children_is_true_for_an_all_inline_run() {
        let sd = mixed_dom();
        // `.block` (DOM 1) holds a text node and an inline div.
        assert!(has_only_inline_children(&sd, NodeId::new(1)));
    }

    #[test]
    fn has_only_inline_children_is_false_as_soon_as_one_block_child_appears() {
        let sd = mixed_dom();
        // `.mixed` (DOM 5) holds text + a block div + text.
        assert!(!has_only_inline_children(&sd, NodeId::new(5)));
    }

    #[test]
    fn has_only_inline_children_is_false_for_an_out_of_range_node_id() {
        let sd = mixed_dom();
        let past_end = NodeId::new(sd.node_data.len() + 10);
        assert!(
            !has_only_inline_children(&sd, past_end),
            "the hierarchy lookup is a `.get`, so a bogus id must be false, not a panic"
        );
        assert!(!has_only_inline_children(&sd, NodeId::new(usize::MAX / 2)));
    }

    // ==================================================================
    // is_whitespace_only_text (predicate / unicode / boundary)
    // ==================================================================

    fn ws_dom(text: &str, css: &str) -> StyledDom {
        styled(
            Dom::create_body().with_child(div_class("p").with_child(
                Dom::create_text_do_not_use_without_block_level_wrapper(text),
            )),
            css,
        )
    }

    #[test]
    fn is_whitespace_only_text_recognises_the_css_document_whitespace_set() {
        // CSS Text 3 §4.1: space, tab, CR, LF, FF.
        for text in [" ", "\t", "\n", "\r", "\u{000C}", " \t\r\n\u{000C} "] {
            let sd = ws_dom(text, "");
            let id = NodeId::new(2);
            assert!(
                is_whitespace_only_text(&sd, id),
                "{text:?} is collapsible document whitespace"
            );
        }
    }

    #[test]
    fn is_whitespace_only_text_rejects_unicode_spaces_that_css_does_not_collapse() {
        // NBSP, ideographic space, en/em space, zero-width space, line separator:
        // none of these are in the CSS document-whitespace set.
        for text in [
            "\u{00A0}",
            "\u{3000}",
            "\u{2002}",
            "\u{2003}",
            "\u{200B}",
            "\u{2028}",
            " \u{00A0} ",
        ] {
            let sd = ws_dom(text, "");
            assert!(
                !is_whitespace_only_text(&sd, NodeId::new(2)),
                "{text:?} must NOT be treated as collapsible whitespace"
            );
        }
    }

    #[test]
    fn is_whitespace_only_text_is_false_for_real_text() {
        for text in ["hi", " hi ", "\u{1F600}", "a\nb"] {
            let sd = ws_dom(text, "");
            assert!(!is_whitespace_only_text(&sd, NodeId::new(2)), "{text:?}");
        }
    }

    #[test]
    fn is_whitespace_only_text_treats_the_empty_string_as_whitespace() {
        // `"".chars().all(..)` is vacuously true — an empty text node is
        // collapsible and generates no anonymous inline box.
        let sd = ws_dom("", "");
        assert!(is_whitespace_only_text(&sd, NodeId::new(2)));
    }

    #[test]
    fn is_whitespace_only_text_respects_whitespace_preserving_modes() {
        for (ws, collapses) in [
            ("normal", true),
            ("nowrap", true),
            ("pre-line", true),
            ("pre", false),
            ("pre-wrap", false),
            ("break-spaces", false),
        ] {
            let sd = ws_dom(" \n ", &format!(".p {{ white-space: {ws}; }}"));
            assert_eq!(
                is_whitespace_only_text(&sd, NodeId::new(2)),
                collapses,
                "white-space:{ws} — preserved whitespace still generates a box"
            );
        }
    }

    #[test]
    fn is_whitespace_only_text_is_false_for_non_text_and_bogus_nodes() {
        let sd = mixed_dom();
        assert!(
            !is_whitespace_only_text(&sd, NodeId::new(1)),
            "a div is not text"
        );
        assert!(
            !is_whitespace_only_text(&sd, NodeId::ZERO),
            "the body is not text"
        );
        let past_end = NodeId::new(sd.node_data.len() + 1);
        assert!(
            !is_whitespace_only_text(&sd, past_end),
            "an out-of-range id must return false, not panic"
        );
        assert!(!is_whitespace_only_text(&sd, NodeId::new(usize::MAX / 2)));
    }

    // ==================================================================
    // Table-structure predicates
    // ==================================================================

    #[test]
    fn should_skip_for_table_structure_only_fires_inside_table_parents() {
        let sd = ws_dom(" ", "");
        let ws = NodeId::new(2);
        for parent in [
            LayoutDisplay::Table,
            LayoutDisplay::InlineTable,
            LayoutDisplay::TableRowGroup,
            LayoutDisplay::TableHeaderGroup,
            LayoutDisplay::TableFooterGroup,
            LayoutDisplay::TableRow,
            // css-flexbox-1 section 4 / css-grid-1 section 6: whitespace-only
            // anonymous items are not rendered in flex/grid containers.
            LayoutDisplay::Flex,
            LayoutDisplay::InlineFlex,
            LayoutDisplay::Grid,
            LayoutDisplay::InlineGrid,
        ] {
            assert!(
                should_skip_for_table_structure(&sd, ws, parent),
                "whitespace under {parent:?} is an irrelevant box"
            );
        }
        for parent in [
            LayoutDisplay::Block,
            LayoutDisplay::Inline,
            LayoutDisplay::TableCell,
            LayoutDisplay::TableCaption,
            LayoutDisplay::TableColumn,
        ] {
            assert!(
                !should_skip_for_table_structure(&sd, ws, parent),
                "whitespace under {parent:?} is NOT an irrelevant box"
            );
        }
    }

    #[test]
    fn should_skip_for_table_structure_never_skips_real_content() {
        let sd = ws_dom("cell text", "");
        for parent in ALL_DISPLAYS {
            assert!(
                !should_skip_for_table_structure(&sd, NodeId::new(2), parent),
                "non-whitespace text must never be dropped (parent {parent:?})"
            );
        }
    }

    #[test]
    fn is_proper_table_child_matches_exactly_the_seven_spec_values() {
        let proper = [
            LayoutDisplay::TableRowGroup,
            LayoutDisplay::TableHeaderGroup,
            LayoutDisplay::TableFooterGroup,
            LayoutDisplay::TableRow,
            LayoutDisplay::TableColumnGroup,
            LayoutDisplay::TableColumn,
            LayoutDisplay::TableCaption,
        ];
        for d in ALL_DISPLAYS {
            assert_eq!(
                is_proper_table_child(d),
                proper.contains(&d),
                "CSS 2.2 §17.2.1 proper-table-child set: {d:?}"
            );
        }
        assert!(
            !is_proper_table_child(LayoutDisplay::TableCell),
            "a cell is a proper child of a ROW, not of a table"
        );
    }

    // ==================================================================
    // is_replaced_element
    // ==================================================================

    #[test]
    fn is_replaced_element_covers_the_css_display_3_appendix_b_set() {
        for nt in [
            NodeType::Br,
            NodeType::Wbr,
            NodeType::Meter,
            NodeType::Progress,
            NodeType::Canvas,
            NodeType::Embed,
            NodeType::Object,
            NodeType::Audio,
            NodeType::Video,
            NodeType::Input,
            NodeType::TextArea,
            NodeType::Select,
            NodeType::VirtualView,
        ] {
            let nd = NodeData::create_node(nt.clone());
            assert!(is_replaced_element(&nd), "{nt:?} is a replaced element");
        }

        let img =
            NodeData::create_image(ImageRef::null_image(1, 1, RawImageFormat::R8, Vec::new()));
        assert!(
            is_replaced_element(&img),
            "an <img> is the canonical replaced element"
        );
    }

    #[test]
    fn is_replaced_element_is_false_for_ordinary_containers_and_text() {
        for nt in [
            NodeType::Div,
            NodeType::Body,
            NodeType::Html,
            NodeType::P,
            NodeType::Span,
            NodeType::Table,
            NodeType::Button,
            NodeType::Label,
            NodeType::Hr,
        ] {
            let nd = NodeData::create_node(nt.clone());
            assert!(!is_replaced_element(&nd), "{nt:?} is not replaced");
        }
        assert!(!is_replaced_element(
            &NodeData::create_text_do_not_use_without_block_level_wrapper("hello")
        ));
    }

    #[test]
    fn display_contents_on_a_replaced_element_degrades_to_display_none() {
        // CSS Display 3 §2.5: a replaced element cannot be un-boxed.
        let sd = styled(
            Dom::create_body().with_child(
                Dom::create_from_data(NodeData::create_node(NodeType::Br))
                    .with_ids_and_classes(vec![IdOrClass::Class("c".into())].into()),
            ),
            ".c { display: contents; }",
        );
        let tree = build_tree(&sd);
        assert!(
            tree.children(tree.root).is_empty(),
            "the <br> must be dropped from its parent's child list"
        );
        let br = (0..tree.nodes.len())
            .find(|&i| tree.get(LayoutNodeId::new(i)).unwrap().dom_node_id == Some(NodeId::new(1)))
            .expect("the node object still exists, just unparented");
        assert_eq!(
            tree.warm(LayoutNodeId::new(br))
                .unwrap()
                .computed_style
                .display,
            LayoutDisplay::None
        );
        assert_eq!(
            tree.get(LayoutNodeId::new(br)).unwrap().formatting_context,
            FormattingContext::None
        );
    }

    // ==================================================================
    // get_display_type
    // ==================================================================

    #[test]
    fn get_display_type_reads_the_computed_display() {
        for (css_display, want) in [
            ("none", LayoutDisplay::None),
            ("block", LayoutDisplay::Block),
            ("inline", LayoutDisplay::Inline),
            ("inline-block", LayoutDisplay::InlineBlock),
            ("flex", LayoutDisplay::Flex),
            ("grid", LayoutDisplay::Grid),
            ("table", LayoutDisplay::Table),
            ("table-row", LayoutDisplay::TableRow),
            ("table-cell", LayoutDisplay::TableCell),
            ("flow-root", LayoutDisplay::FlowRoot),
            ("list-item", LayoutDisplay::ListItem),
            ("contents", LayoutDisplay::Contents),
        ] {
            let sd = styled(
                Dom::create_body().with_child(div_class("x")),
                &format!(".x {{ display: {css_display}; }}"),
            );
            assert_eq!(
                get_display_type(&sd, NodeId::new(1)),
                want,
                "display:{css_display}"
            );
        }
    }

    #[test]
    fn get_display_type_is_stable_across_repeated_calls() {
        let sd = mixed_dom();
        for i in 0..sd.node_data.len() {
            let id = NodeId::new(i);
            let a = get_display_type(&sd, id);
            let b = get_display_type(&sd, id);
            assert_eq!(a, b, "node {i} must be deterministic");
        }
    }

    // ==================================================================
    // Formatting-context determination
    // ==================================================================

    #[test]
    fn determine_formatting_context_is_inline_for_every_text_node() {
        let sd = mixed_dom();
        for needle in ["hello", "world", "tail", " \n\t"] {
            let id = text_node(&sd, needle);
            assert_eq!(
                determine_formatting_context(&sd, id),
                FormattingContext::Inline,
                "text node {needle:?}"
            );
        }
    }

    #[test]
    fn determine_formatting_context_for_display_ignores_display_on_text_nodes() {
        // The text early-out fires before the display match — a text node is
        // Inline even if you hand it `display: grid`.
        let sd = mixed_dom();
        let t = text_node(&sd, "hello");
        for d in ALL_DISPLAYS {
            assert_eq!(
                determine_formatting_context_for_display(&sd, t, d),
                FormattingContext::Inline,
                "text + display:{d:?}"
            );
        }
    }

    #[test]
    fn determine_formatting_context_for_display_maps_each_display_value() {
        let sd = styled(
            Dom::create_body().with_child(div_class("x")),
            ".x { display: block; }",
        );
        let id = NodeId::new(1);
        for (d, want) in [
            (LayoutDisplay::Inline, FormattingContext::Inline),
            (
                LayoutDisplay::FlowRoot,
                FormattingContext::Block {
                    establishes_new_context: true,
                },
            ),
            (LayoutDisplay::InlineBlock, FormattingContext::InlineBlock),
            (LayoutDisplay::Table, FormattingContext::Table),
            (LayoutDisplay::InlineTable, FormattingContext::Table),
            (
                LayoutDisplay::TableRowGroup,
                FormattingContext::TableRowGroup,
            ),
            (
                LayoutDisplay::TableHeaderGroup,
                FormattingContext::TableRowGroup,
            ),
            (
                LayoutDisplay::TableFooterGroup,
                FormattingContext::TableRowGroup,
            ),
            (LayoutDisplay::TableRow, FormattingContext::TableRow),
            (LayoutDisplay::TableCell, FormattingContext::TableCell),
            (
                LayoutDisplay::TableColumnGroup,
                FormattingContext::TableColumnGroup,
            ),
            (LayoutDisplay::TableCaption, FormattingContext::TableCaption),
            (LayoutDisplay::TableColumn, FormattingContext::None),
            (LayoutDisplay::None, FormattingContext::None),
            (LayoutDisplay::Flex, FormattingContext::Flex),
            (LayoutDisplay::InlineFlex, FormattingContext::Flex),
            (LayoutDisplay::Grid, FormattingContext::Grid),
            (LayoutDisplay::InlineGrid, FormattingContext::Grid),
            (LayoutDisplay::Contents, FormattingContext::Contents),
            (
                LayoutDisplay::RunIn,
                FormattingContext::Block {
                    establishes_new_context: true,
                },
            ),
            (
                LayoutDisplay::Marker,
                FormattingContext::Block {
                    establishes_new_context: true,
                },
            ),
        ] {
            assert_eq!(
                determine_formatting_context_for_display(&sd, id, d),
                want,
                "display:{d:?}"
            );
        }
    }

    #[test]
    fn determine_formatting_context_for_display_never_panics_on_any_display_value() {
        let sd = styled(
            Dom::create_body().with_child(div_class("x")),
            ".x { display: block; }",
        );
        for d in ALL_DISPLAYS {
            let _ = determine_formatting_context_for_display(&sd, NodeId::new(1), d);
            let _ = determine_formatting_context_for_display(&sd, NodeId::ZERO, d);
        }
    }

    #[test]
    fn a_block_with_only_inline_children_establishes_an_ifc() {
        let sd = mixed_dom();
        assert_eq!(
            determine_formatting_context(&sd, NodeId::new(1)),
            FormattingContext::Inline,
            "CSS 2.2 §9.4.2: a block container with no block-level boxes establishes an IFC"
        );
    }

    #[test]
    fn a_block_with_a_block_child_stays_a_bfc() {
        let sd = mixed_dom();
        assert!(matches!(
            determine_formatting_context(&sd, NodeId::new(5)),
            FormattingContext::Block { .. }
        ));
    }

    #[test]
    fn establishes_new_bfc_for_the_unconditional_display_values() {
        for css_display in ["inline-block", "table-cell", "table-caption", "flow-root"] {
            let sd = styled(
                Dom::create_body().with_child(div_class("x")),
                &format!(".x {{ display: {css_display}; }}"),
            );
            assert!(
                establishes_new_block_formatting_context(&sd, NodeId::new(1)),
                "display:{css_display} always establishes a BFC"
            );
        }
    }

    #[test]
    fn establishes_new_bfc_for_non_visible_overflow_floats_and_abspos() {
        for css in [
            ".x { display: block; overflow-x: hidden; }",
            ".x { display: block; overflow-y: scroll; }",
            ".x { display: block; overflow: auto; }",
            ".x { display: block; float: left; }",
            ".x { display: block; float: right; }",
            ".x { display: block; position: absolute; }",
            ".x { display: block; position: fixed; }",
        ] {
            let sd = styled(Dom::create_body().with_child(div_class("x")), css);
            assert!(
                establishes_new_block_formatting_context(&sd, NodeId::new(1)),
                "{css} must establish a BFC"
            );
        }
    }

    #[test]
    fn establishes_new_bfc_is_false_for_a_plain_in_flow_block() {
        let sd = styled(
            Dom::create_body().with_child(div_class("x")),
            ".x { display: block; }",
        );
        assert!(
            !establishes_new_block_formatting_context(&sd, NodeId::new(1)),
            "a static, visible-overflow, unfloated block does not open a BFC"
        );
    }

    #[test]
    fn establishes_new_bfc_for_the_root_and_for_replaced_elements() {
        let sd = styled(
            Dom::create_body()
                .with_child(Dom::create_from_data(NodeData::create_node(NodeType::Br))),
            "",
        );
        assert!(
            establishes_new_block_formatting_context(&sd, NodeId::ZERO),
            "the root element always establishes a BFC"
        );
        assert!(
            establishes_new_block_formatting_context(&sd, NodeId::new(1)),
            "replaced elements always establish an independent formatting context"
        );
    }

    // ==================================================================
    // compute_layout_style
    // ==================================================================

    #[test]
    fn compute_layout_style_captures_every_property_it_advertises() {
        let sd = styled(
            Dom::create_body().with_child(div_class("x")),
            ".x { display: flex; position: absolute; overflow-x: hidden; overflow-y: scroll; \
             width: 50px; height: 60px; min-width: 10px; min-height: 11px; max-width: 99px; \
             max-height: 98px; text-align: center; }",
        );
        let s = compute_layout_style(&sd, NodeId::new(1));
        assert_eq!(s.display, LayoutDisplay::Flex);
        assert_eq!(s.position, LayoutPosition::Absolute);
        assert_eq!(s.overflow_x, LayoutOverflow::Hidden);
        assert_eq!(s.overflow_y, LayoutOverflow::Scroll);
        assert_eq!(s.text_align, StyleTextAlign::Center);
        assert!(s.width.is_some());
        assert!(s.height.is_some());
        assert!(s.min_width.is_some());
        assert!(s.min_height.is_some());
        assert!(s.max_width.is_some());
        assert!(s.max_height.is_some());
    }

    #[test]
    fn compute_layout_style_leaves_auto_sizes_as_none() {
        let sd = styled(
            Dom::create_body().with_child(div_class("x")),
            ".x { display: block; }",
        );
        let s = compute_layout_style(&sd, NodeId::new(1));
        assert!(s.width.is_none(), "auto width must be None, not 0px");
        assert!(s.height.is_none());
        assert!(s.max_width.is_none());
        assert!(s.max_height.is_none());
        assert_eq!(s.float, LayoutFloat::None);
        assert_eq!(s.position, LayoutPosition::Static);
    }

    #[test]
    fn compute_layout_style_reads_float_left_and_right() {
        for (css, want) in [("left", LayoutFloat::Left), ("right", LayoutFloat::Right)] {
            let sd = styled(
                Dom::create_body().with_child(div_class("x")),
                &format!(".x {{ float: {css}; }}"),
            );
            assert_eq!(compute_layout_style(&sd, NodeId::new(1)).float, want);
        }
    }

    #[test]
    fn compute_layout_style_never_panics_on_any_node_of_a_real_dom() {
        let sd = mixed_dom();
        for i in 0..sd.node_data.len() {
            let _ = compute_layout_style(&sd, NodeId::new(i));
        }
    }

    // ==================================================================
    // Font-size helpers
    // ==================================================================

    #[test]
    fn font_size_helpers_fall_back_to_the_default_when_nothing_is_specified() {
        let sd = styled(Dom::create_body().with_child(div_class("x")), "");
        assert_eq!(get_root_font_size(&sd), DEFAULT_FONT_SIZE);
        assert_eq!(
            get_parent_font_size(&sd, NodeId::ZERO),
            DEFAULT_FONT_SIZE,
            "the root has no parent ⇒ documented DEFAULT_FONT_SIZE fallback"
        );
        assert_eq!(
            get_element_font_size(&sd, NodeId::new(1)),
            DEFAULT_FONT_SIZE
        );
    }

    #[test]
    fn get_element_and_parent_font_size_track_the_cascade() {
        let sd = styled(
            Dom::create_body().with_child(div_class("big").with_child(div_class("small"))),
            ".big { font-size: 32px; } .small { font-size: 8px; }",
        );
        assert_eq!(get_element_font_size(&sd, NodeId::new(1)), 32.0);
        assert_eq!(get_element_font_size(&sd, NodeId::new(2)), 8.0);
        assert_eq!(
            get_parent_font_size(&sd, NodeId::new(2)),
            32.0,
            "the parent's size, not the element's own"
        );
    }

    #[test]
    fn get_root_font_size_reads_node_zero() {
        let root = Dom::create_body()
            .with_ids_and_classes(vec![IdOrClass::Class("root".into())].into())
            .with_child(div_class("x"));
        let sd = styled(root, ".root { font-size: 20px; }");
        assert_eq!(
            get_root_font_size(&sd),
            20.0,
            "get_root_font_size hard-codes NodeId(0)"
        );
        assert_eq!(
            get_root_font_size(&sd),
            get_element_font_size(&sd, NodeId::ZERO)
        );
    }

    #[test]
    fn font_size_helpers_return_a_finite_positive_size_for_every_node() {
        let sd = mixed_dom();
        for i in 0..sd.node_data.len() {
            let id = NodeId::new(i);
            for size in [
                get_element_font_size(&sd, id),
                get_parent_font_size(&sd, id),
            ] {
                assert!(size.is_finite(), "node {i}: {size}");
                assert!(
                    size > 0.0,
                    "node {i}: a zero/negative font-size breaks em math"
                );
            }
        }
    }

    // ==================================================================
    // create_resolution_context (numeric / NaN-inf passthrough)
    // ==================================================================

    #[test]
    fn create_resolution_context_zeroes_an_unknown_containing_block() {
        // css-sizing-3 §5.2.1: % margins/padding resolve against 0 when the
        // containing block isn't known yet (cycle breaking).
        let sd = mixed_dom();
        let ctx = create_resolution_context(&sd, NodeId::new(1), None, VIEWPORT);
        assert_eq!(ctx.containing_block_size.width, 0.0);
        assert_eq!(ctx.containing_block_size.height, 0.0);
        assert!(ctx.element_size.is_none(), "not laid out yet");
        assert_eq!(ctx.viewport_size.width, VIEWPORT.width);
        assert_eq!(ctx.viewport_size.height, VIEWPORT.height);
    }

    #[test]
    fn create_resolution_context_passes_a_known_containing_block_through() {
        let sd = mixed_dom();
        let cb = PhysicalSize::new(321.0, 123.0);
        let ctx = create_resolution_context(&sd, NodeId::new(1), Some(cb), VIEWPORT);
        assert_eq!(ctx.containing_block_size.width, 321.0);
        assert_eq!(ctx.containing_block_size.height, 123.0);
    }

    #[test]
    fn create_resolution_context_survives_a_degenerate_viewport() {
        let sd = mixed_dom();
        for vp in [
            LogicalSize::new(0.0, 0.0),
            LogicalSize::new(-100.0, -100.0),
            LogicalSize::new(f32::MAX, f32::MAX),
            LogicalSize::new(f32::INFINITY, f32::NEG_INFINITY),
            LogicalSize::new(f32::NAN, f32::NAN),
        ] {
            let ctx = create_resolution_context(&sd, NodeId::new(1), None, vp);
            // Viewport is passed through verbatim; the font sizes must stay sane.
            assert!(ctx.element_font_size.is_finite());
            assert!(ctx.parent_font_size.is_finite());
            assert!(ctx.root_font_size.is_finite());
        }
    }

    #[test]
    fn create_resolution_context_survives_a_degenerate_containing_block() {
        let sd = mixed_dom();
        for cb in [
            PhysicalSize::new(0.0, 0.0),
            PhysicalSize::new(-1.0, -1.0),
            PhysicalSize::new(f32::NAN, f32::INFINITY),
            PhysicalSize::new(f32::MAX, f32::MIN),
        ] {
            let ctx = create_resolution_context(&sd, NodeId::new(1), Some(cb), VIEWPORT);
            assert!(ctx.root_font_size.is_finite());
        }
    }

    // ==================================================================
    // collect_box_props (numeric / saturation / spec zeroing)
    // ==================================================================

    fn collect_for(css: &str, node: usize, viewport: LogicalSize) -> CollectedBoxProps {
        let sd = styled(Dom::create_body().with_child(div_class("x")), css);
        let mut msgs = None;
        collect_box_props(&sd, NodeId::new(node), &mut msgs, viewport)
    }

    #[test]
    fn collect_box_props_resolves_plain_pixel_edges() {
        let c = collect_for(
            ".x { margin: 10px; padding: 5px; border: 2px solid black; }",
            1,
            VIEWPORT,
        );
        assert_eq!(c.resolved.margin.top, 10.0);
        assert_eq!(c.resolved.margin.left, 10.0);
        assert_eq!(c.resolved.padding.right, 5.0);
        assert_eq!(c.resolved.border.bottom, 2.0);
    }

    #[test]
    fn collect_box_props_zeroes_a_border_whose_style_is_none() {
        // CSS 2.2 §8.5.1: computed border-width is 0 when border-style is none/hidden.
        let c = collect_for(".x { border-width: 9px; border-style: none; }", 1, VIEWPORT);
        assert_eq!(c.resolved.border.top, 0.0);
        assert_eq!(c.resolved.border.left, 0.0);

        let c = collect_for(
            ".x { border-width: 9px; border-style: hidden; }",
            1,
            VIEWPORT,
        );
        assert_eq!(c.resolved.border.right, 0.0);
    }

    #[test]
    fn collect_box_props_strips_margins_and_padding_from_internal_table_boxes() {
        // CSS 2.2 §17.5: internal table elements have no margins; rows/groups/
        // columns additionally have no padding.
        for display in [
            "table-row",
            "table-row-group",
            "table-header-group",
            "table-footer-group",
            "table-column",
            "table-column-group",
        ] {
            let c = collect_for(
                &format!(".x {{ display: {display}; margin: 10px; padding: 7px; }}"),
                1,
                VIEWPORT,
            );
            assert_eq!(c.resolved.margin.top, 0.0, "display:{display} margin");
            assert_eq!(c.resolved.padding.top, 0.0, "display:{display} padding");
        }

        // A cell keeps its padding but loses its margin.
        let c = collect_for(
            ".x { display: table-cell; margin: 10px; padding: 7px; }",
            1,
            VIEWPORT,
        );
        assert_eq!(c.resolved.margin.left, 0.0, "cells have no margins");
        assert_eq!(c.resolved.padding.left, 7.0, "…but they do have padding");
    }

    #[test]
    fn collect_box_props_zeroes_vertical_margins_on_a_non_replaced_inline() {
        let c = collect_for(".x { display: inline; margin: 10px; }", 1, VIEWPORT);
        assert_eq!(c.resolved.margin.top, 0.0);
        assert_eq!(c.resolved.margin.bottom, 0.0);
        assert_eq!(
            c.resolved.margin.left, 10.0,
            "horizontal margins still apply to inline boxes"
        );
        assert_eq!(c.resolved.margin.right, 10.0);
    }

    #[test]
    fn collect_box_props_does_not_clamp_huge_lengths_before_packing() {
        // collect_box_props returns f32; the ±3276.8px saturation happens later,
        // in PackedBoxProps. Assert the split so a regression in either is visible.
        let c = collect_for(".x { margin: 99999px; }", 1, VIEWPORT);
        assert_eq!(c.resolved.margin.top, 99_999.0);

        let packed = PackedBoxProps::pack(&c.resolved);
        assert_eq!(
            packed.margin[0],
            i16::MAX,
            "the packing saturates, it does not wrap"
        );
    }

    #[test]
    fn collect_box_props_survives_a_degenerate_viewport() {
        for vp in [
            LogicalSize::new(0.0, 0.0),
            LogicalSize::new(-800.0, -600.0),
            LogicalSize::new(f32::MAX, f32::MAX),
            LogicalSize::new(f32::INFINITY, f32::INFINITY),
            LogicalSize::new(f32::NAN, f32::NAN),
        ] {
            // vh/vw units make the viewport actually load-bearing here.
            let c = collect_for(".x { margin: 10vh; padding: 5vw; }", 1, vp);
            let packed = PackedBoxProps::pack(&c.resolved);
            for v in packed.margin.iter().chain(packed.padding.iter()) {
                assert!(
                    (i16::MIN..=i16::MAX).contains(v),
                    "packing must stay in range for viewport {vp:?}"
                );
            }
        }
    }

    #[test]
    fn collect_box_props_fills_debug_messages_when_asked() {
        let sd = styled(
            Dom::create_body().with_child(div_class("x")),
            ".x { margin: 3px; }",
        );
        let mut msgs: Option<Vec<LayoutDebugMessage>> = Some(Vec::new());
        let _ = collect_box_props(&sd, NodeId::new(1), &mut msgs, VIEWPORT);
        assert!(
            !msgs.expect("still Some").is_empty(),
            "a Some(vec) sink must actually receive the [BOX] trace"
        );

        // …and a None sink must be left alone (no allocation, no panic).
        let mut none_sink: Option<Vec<LayoutDebugMessage>> = None;
        let _ = collect_box_props(&sd, NodeId::new(1), &mut none_sink, VIEWPORT);
        assert!(none_sink.is_none());
    }

    #[test]
    fn collect_box_props_unresolved_and_resolved_agree_after_a_re_resolve() {
        let c = collect_for(".x { margin: 4px; padding: 6px; }", 1, VIEWPORT);
        let params = crate::solver3::geometry::ResolutionParams {
            containing_block: VIEWPORT,
            viewport_size: VIEWPORT,
            element_font_size: DEFAULT_FONT_SIZE,
            root_font_size: DEFAULT_FONT_SIZE,
        };
        let again = c.unresolved.resolve(&params);
        assert_eq!(again.margin.top, c.resolved.margin.top);
        assert_eq!(again.padding.left, c.resolved.padding.left);
        assert_eq!(again.border.top, c.resolved.border.top);
    }

    #[test]
    fn edge_sizes_default_is_all_zero() {
        let e = EdgeSizes::default();
        assert_eq!((e.top, e.right, e.bottom, e.left), (0.0, 0.0, 0.0, 0.0));
    }

    // ==================================================================
    // Whole-pipeline invariants
    // ==================================================================

    #[test]
    fn a_freshly_built_tree_satisfies_every_structural_invariant() {
        for sd in [
            mixed_dom(),
            styled(Dom::create_body(), ""),
            styled(
                Dom::create_body().with_child(div_class("f").with_child(div_class("c"))),
                ".f { display: flex; } .c { display: table-cell; }",
            ),
            styled(
                Dom::create_body().with_child(div_class("t").with_child(div_class("c"))),
                ".t { display: table; } .c { display: table-cell; }",
            ),
            styled(
                Dom::create_body().with_child(
                    div_class("li")
                        .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("x")),
                ),
                ".li { display: list-item; }",
            ),
        ] {
            let tree = build_tree(&sd);
            let n = tree.nodes.len();
            assert!(n >= 1);
            assert_eq!(tree.warm.len(), n);
            assert_eq!(tree.cold.len(), n);
            assert_eq!(tree.children_offsets.len(), n);
            assert_eq!(tree.subtree_needs_intrinsic.len(), n);
            assert!(tree.root < n);
            assert_eq!(tree.get(LayoutNodeId::new(tree.root)).unwrap().parent, None);

            for i in 0..n {
                if let Some(p) = tree.get(LayoutNodeId::new(i)).unwrap().parent {
                    assert!(p < n, "node {i}'s parent {p} is out of range");
                }
                for &c in tree.children(i) {
                    assert!(c < n, "node {i}'s child {c} is out of range");
                    assert_ne!(c, i, "no node may be its own child");
                }
            }
            for (dom_id, indices) in &tree.dom_to_layout {
                for &i in indices {
                    assert!(
                        i < LayoutNodeId::new(n),
                        "dom_to_layout[{dom_id:?}] points at {i}, out of range"
                    );
                    assert_eq!(tree.get(i).unwrap().dom_node_id, Some(dom_id));
                }
            }
        }
    }

    #[test]
    fn building_a_body_only_dom_yields_exactly_one_node() {
        let sd = styled(Dom::create_body(), "");
        let tree = build_tree(&sd);
        assert_eq!(tree.nodes.len(), 1);
        assert_eq!(tree.root, 0);
        assert!(tree.children(0).is_empty());
        assert!(tree.children_arena.is_empty());
        assert_eq!(tree.children_offsets, vec![(0, 0)]);
        assert_eq!(tree.memory_report().node_count, 1);
    }

    #[test]
    fn the_root_box_always_establishes_a_new_block_formatting_context() {
        let tree = build_tree(&mixed_dom());
        match tree
            .get(LayoutNodeId::new(tree.root))
            .unwrap()
            .formatting_context
        {
            FormattingContext::Block {
                establishes_new_context,
            } => assert!(
                establishes_new_context,
                "process_node forces this for the root"
            ),
            other => panic!("the root should be a Block FC, got {other:?}"),
        }
    }

    #[test]
    fn a_deeply_nested_dom_builds_without_blowing_the_stack() {
        // process_node recurses once per level; 200 is well inside a test thread's
        // stack but deep enough to catch an accidental per-level allocation blowup.
        let mut dom = div_class("d");
        for _ in 0..200 {
            dom = div_class("d").with_child(dom);
        }
        let sd = styled(Dom::create_body().with_child(dom), ".d { display: block; }");
        let tree = build_tree(&sd);
        assert_eq!(tree.nodes.len(), 202, "body + 201 divs");
        // The chain must be a straight line: every node but the last has 1 child.
        let mut i = tree.root;
        let mut depth = 0;
        while let Some(&next) = tree.children(i).first() {
            i = next;
            depth += 1;
            assert!(depth <= 202, "the parent/child links formed a cycle");
        }
        assert_eq!(depth, 201);
    }

    // ==================================================================
    // ancestor_chain — THE ancestor walk, with explicit inclusivity
    // ==================================================================

    /// body > a > b, a straight chain, so the ancestor order is unambiguous.
    fn chain_tree() -> LayoutTree {
        let sd = styled(
            Dom::create_body().with_child(div_class("a").with_child(div_class("b"))),
            ".a, .b { display: block; }",
        );
        build_tree(&sd)
    }

    fn chain_from(tree: &LayoutTree, start: usize, incl: Inclusivity) -> Vec<usize> {
        tree.ancestor_chain(LayoutNodeId::new(start), incl)
            .map(LayoutNodeId::index)
            .collect()
    }

    #[test]
    fn ancestor_chain_inclusivity_decides_only_the_first_element() {
        let tree = chain_tree();
        // The deepest node is the last one the straight chain reaches.
        let mut deepest = tree.root;
        while let Some(&next) = tree.children(deepest).first() {
            deepest = next;
        }
        let with_self = chain_from(&tree, deepest, Inclusivity::SelfAndAncestors);
        let without = chain_from(&tree, deepest, Inclusivity::AncestorsOnly);
        assert_eq!(with_self.first(), Some(&deepest));
        assert_eq!(&with_self[1..], &without[..]);
        assert_eq!(
            with_self.last(),
            Some(&tree.root),
            "the walk must reach the root"
        );
        assert_eq!(with_self.len(), without.len() + 1);
    }

    #[test]
    fn ancestor_chain_at_the_root_is_the_root_or_nothing() {
        let tree = chain_tree();
        assert_eq!(
            chain_from(&tree, tree.root, Inclusivity::SelfAndAncestors),
            vec![tree.root]
        );
        assert!(chain_from(&tree, tree.root, Inclusivity::AncestorsOnly).is_empty());
    }

    #[test]
    fn ancestor_chain_on_an_out_of_range_index_yields_at_most_that_index() {
        let tree = chain_tree();
        assert!(chain_from(&tree, 9_999, Inclusivity::AncestorsOnly).is_empty());
        // Self-inclusive still reports the requested index once (callers
        // filter on `tree.get()`), then stops: no panic, no spin.
        assert_eq!(
            chain_from(&tree, 9_999, Inclusivity::SelfAndAncestors),
            vec![9_999]
        );
    }

    #[test]
    fn ancestor_chain_terminates_on_a_cyclic_parent_link() {
        let mut tree = chain_tree();
        // Forge a cycle: root's parent points at its own child.
        let child = tree
            .children(tree.root)
            .first()
            .copied()
            .expect("body has a child");
        tree.nodes[tree.root].parent = Some(child);
        let walked = chain_from(&tree, child, Inclusivity::SelfAndAncestors);
        assert!(
            walked.len() <= tree.nodes.len(),
            "the budget must stop a cyclic chain, walked {} of {} nodes",
            walked.len(),
            tree.nodes.len()
        );
    }
}

#[cfg(test)]
mod audit_a3_solver_tests {
    use super::*;

    /// A3-solver-11: the reconcile reserves the builder's node buffer for the DOM it is about
    /// to walk (`cache::reconcile_and_invalidate_restyled`); reserving adds no node.
    #[test]
    fn reserve_nodes_makes_room_without_adding_a_node() {
        let mut builder = LayoutTreeBuilder::new(LogicalSize::new(800.0, 600.0));
        builder.reserve_nodes(1_000);
        assert!(builder.nodes.capacity() >= 1_000);
        assert!(builder.nodes.is_empty());
        assert!(builder.dom_to_layout.is_empty());
    }

    /// A3-solver-25: `build` hands the builder's DOM-to-box map to the tree as it is. The
    /// builder kept the box indices as `usize` and `build` made the tree's map from it entry
    /// by entry - every list converted, the map's nodes allocated a second time - for every
    /// reconcile of every pass (25,000 entries for a view of 12,500 labels).
    ///
    /// The entries are where they were (the address of an entry's list inside the map, not
    /// only of the list's buffer, which a conversion in place keeps too), and say what the
    /// builder said.
    ///
    /// Mutation: a map made anew in `build` (`.into_iter().map(..).collect()`) holds its
    /// entries in other nodes - unless the allocator hands the very blocks back.
    #[test]
    fn build_hands_the_dom_map_over_as_it_is() {
        let mut body = azul_core::dom::Dom::create_body();
        for _ in 0..40 {
            body = body.with_child(azul_core::dom::Dom::create_div());
        }
        let sd = StyledDom::create_from_dom(body);
        let mut builder = LayoutTreeBuilder::new(LogicalSize::new(800.0, 600.0));
        let mut msgs = None;
        let root = builder.create_node_from_dom(&sd, NodeId::ZERO, None, &mut msgs);
        let boxes: Vec<usize> = (1..=40)
            .map(|i| builder.create_node_from_dom(&sd, NodeId::new(i), Some(root), &mut msgs))
            .collect();
        // Where the entry of a node lies: its one box is IN the table (25b), so this is an
        // address inside the table's slots.
        let entry_of =
            |map: &DomBoxes, i: usize| map[&NodeId::new(i)].as_ptr() as usize;
        let before: Vec<usize> = (0..=40).map(|i| entry_of(&builder.dom_to_layout, i)).collect();
        let tree = builder.build(root);
        let after: Vec<usize> = (0..=40).map(|i| entry_of(&tree.dom_to_layout, i)).collect();
        assert_eq!(before, after, "the entries of the map moved: it was made a second time");
        assert_eq!(tree.dom_to_layout.len(), 41);
        assert_eq!(tree.dom_to_layout[&NodeId::ZERO], vec![LayoutNodeId::new(root)]);
        for (i, index) in boxes.iter().enumerate() {
            assert_eq!(
                tree.dom_to_layout[&NodeId::new(i + 1)],
                vec![LayoutNodeId::new(*index)],
                "DOM node {} maps to its box",
                i + 1
            );
        }
    }

    /// A3-solver-25b, the count: the boxes of a DOM whose nodes have a box each lie in ONE
    /// table - no list per node, at n nodes and at 4 n - and the table the reconcile reserved
    /// for the DOM is not regrown while the tree is built. It was a map of lists: n heap lists
    /// and a tree node for every few of them, per reconciling pass.
    ///
    /// Mutations: `DomBoxes::push` opening a list for a node's first box -> 41 and 161 lists;
    /// `LayoutTreeBuilder::reserve_nodes` not reserving the table -> its capacity grows.
    #[test]
    fn a_tree_of_one_box_per_node_keeps_no_list_per_node() {
        for n in [40_usize, 160] {
            let mut body = azul_core::dom::Dom::create_body();
            for _ in 0..n {
                body = body.with_child(azul_core::dom::Dom::create_div());
            }
            let sd = StyledDom::create_from_dom(body);
            let mut builder = LayoutTreeBuilder::new(LogicalSize::new(800.0, 600.0));
            builder.reserve_nodes(n + 1);
            let reserved = builder.dom_to_layout.slot_capacity();
            assert!(reserved > n, "the table has room for every DOM node");
            let mut msgs = None;
            let root = builder.create_node_from_dom(&sd, NodeId::ZERO, None, &mut msgs);
            for i in 1..=n {
                builder.create_node_from_dom(&sd, NodeId::new(i), Some(root), &mut msgs);
            }
            let tree = builder.build(root);
            assert_eq!(tree.dom_to_layout.len(), n + 1, "harness: a box per DOM node");
            assert_eq!(
                tree.dom_to_layout.list_count(),
                0,
                "{n} nodes of one box each: no list beside the table"
            );
            assert_eq!(
                tree.dom_to_layout.slot_capacity(),
                reserved,
                "{n} nodes: the table was not regrown"
            );
        }
        // A second box of a node (a list item's marker, the second part of a split) costs
        // that node a list, and no other node one.
        let mut table = DomBoxes::new();
        for i in 0..100 {
            table.push(NodeId::new(i), LayoutNodeId::new(i));
        }
        table.push(NodeId::new(7), LayoutNodeId::new(100));
        table.push(NodeId::new(7), LayoutNodeId::new(101));
        assert_eq!(table.list_count(), 1);
        assert_eq!(
            table[&NodeId::new(7)],
            vec![
                LayoutNodeId::new(7),
                LayoutNodeId::new(100),
                LayoutNodeId::new(101)
            ]
        );
    }

    /// A3-solver-25b, the equality: the table answers every lookup as the map it replaces.
    /// Both are filled by the same generated sequence of `push` (the builder's only write;
    /// nodes end with no, one or several boxes, pushed in no node order) and of `insert`
    /// (what fixtures use: an empty list, one box, several, a second insert for the same
    /// node), and every reader the map had is asked of both.
    ///
    /// Mutations: `get` answering `None` for a node with an empty list; `push` to a node
    /// with one box replacing it; the iterator starting at slot 1; `last_key_value`
    /// answering the first entry -> each fails its assertion.
    #[test]
    fn the_table_answers_what_the_map_answered() {
        fn slice_of(boxes: &Vec<LayoutNodeId>) -> &[LayoutNodeId] {
            boxes.as_slice()
        }

        let mut map: BTreeMap<NodeId, Vec<LayoutNodeId>> = BTreeMap::new();
        let mut table = DomBoxes::new();
        assert!(table.is_empty());
        assert_eq!(table.last_key_value(), None);
        assert_eq!(table.get(&NodeId::ZERO), None);

        // A linear congruential generator: the same sequence on every run.
        let mut seed: u32 = 0x9E37_79B9;
        for layout_index in 0..600_usize {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let node = NodeId::new((seed >> 8) as usize % 257);
            map.entry(node)
                .or_default()
                .push(LayoutNodeId::new(layout_index));
            table.push(node, LayoutNodeId::new(layout_index));
        }
        let fixtures: [(usize, Vec<usize>); 6] = [
            (300, vec![]),
            (5, vec![9000]),
            (6, vec![1, 2, 3]),
            (301, vec![7]),
            (5, vec![]),
            (6, vec![4, 5]),
        ];
        for (node, boxes) in fixtures {
            let boxes: Vec<LayoutNodeId> = boxes.into_iter().map(LayoutNodeId::new).collect();
            map.insert(NodeId::new(node), boxes.clone());
            table.insert(NodeId::new(node), boxes);
        }
        assert!(map.values().any(|boxes| boxes.len() == 1), "harness: nodes with one box");
        assert!(map.values().any(|boxes| boxes.len() > 2), "harness: nodes with several");
        assert!(map.len() < 257, "harness: nodes without a box");

        assert_eq!(table.len(), map.len());
        assert_eq!(table.is_empty(), map.is_empty());
        for index in 0..400 {
            let node = NodeId::new(index);
            assert_eq!(table.get(&node), map.get(&node).map(slice_of), "get({index})");
            assert_eq!(
                table.contains_key(&node),
                map.contains_key(&node),
                "contains_key({index})"
            );
        }
        for (node, boxes) in &map {
            assert_eq!(&table[node], boxes.as_slice(), "index {node:?}");
        }
        assert_eq!(
            table.keys().collect::<Vec<_>>(),
            map.keys().copied().collect::<Vec<_>>()
        );
        assert_eq!(
            table.values().collect::<Vec<_>>(),
            map.values().map(slice_of).collect::<Vec<_>>()
        );
        let entries_of_map: Vec<(NodeId, &[LayoutNodeId])> = map
            .iter()
            .map(|(node, boxes)| (*node, boxes.as_slice()))
            .collect();
        assert_eq!(table.iter().collect::<Vec<_>>(), entries_of_map);
        let mut walked = Vec::new();
        for (node, boxes) in &table {
            walked.push((node, boxes));
        }
        assert_eq!(walked, entries_of_map);
        assert_eq!(
            table.last_key_value(),
            map.last_key_value()
                .map(|(node, boxes)| (*node, boxes.as_slice()))
        );

        // Equal tables are equal however they were filled; one box more is another table.
        let collected: DomBoxes = map.clone().into_iter().collect();
        assert_eq!(collected, table);
        assert_eq!(DomBoxes::from(map.clone()), table);
        let mut other = table.clone();
        other.push(NodeId::new(0), LayoutNodeId::new(77_777));
        assert_ne!(other, table);
    }

    /// `body(0) > div(1)` as a tree of two boxes, the div's carrying what a layout leaves on
    /// a node (a used size, a baseline, a position, a dirty flag).
    fn laid_out_pair() -> LayoutTree {
        let sd = StyledDom::create_from_dom(
            azul_core::dom::Dom::create_body().with_child(azul_core::dom::Dom::create_div()),
        );
        let mut builder = LayoutTreeBuilder::new(LogicalSize::new(800.0, 600.0));
        let mut msgs = None;
        let root = builder.create_node_from_dom(&sd, NodeId::ZERO, None, &mut msgs);
        let child = builder.create_node_from_dom(&sd, NodeId::new(1), Some(root), &mut msgs);
        if let Some(node) = builder.get_mut(child) {
            node.used_size = Some(LogicalSize::new(120.0, 30.0));
            node.baseline = Some(11.0);
            node.relative_position = Some(LogicalPosition::new(3.0, 4.0));
            node.dirty_flag = DirtyFlag::Layout;
        }
        builder.build(root)
    }

    /// A3-solver-24: a node read out of a tree without its children is the node read with
    /// them, less the list. (Compared as `Debug` text: every field of a node is in it, also
    /// the ones without `PartialEq` - the inline layouts, the taffy cache.)
    ///
    /// Mutation: any field `full_node` fills differently for `with_children: false`.
    #[test]
    fn a_node_read_without_its_children_is_the_node_less_the_list() {
        let old = laid_out_pair();
        let mut with = old.get_full_node(0).expect("the root");
        assert_eq!(with.children, vec![1], "harness: the root lists its child");
        with.children.clear();
        let without = old.get_full_node_without_children(0).expect("the root");
        assert_eq!(format!("{with:?}"), format!("{without:?}"));
        assert!(old.get_full_node_without_children(2).is_none());
    }

    /// A3-solver-24: moving an old node into a builder (`adopt_node_from_old`) makes the node
    /// that cloning it into the builder makes (`clone_node_from_old`) - under the new parent
    /// and the new DOM identity, clean, with the children the new tree gives it and the
    /// measurements the old node had - and registers it under the same DOM node.
    ///
    /// Mutation: without `new_node.children = Vec::new()` the cloned root, read with its
    /// children, lists its child twice and the adopted one once; an `adopt_node_from_old`
    /// that keeps the old dirty flag or DOM node fails the last assertions.
    #[test]
    fn adopting_an_old_node_makes_the_node_that_cloning_it_makes() {
        let old = laid_out_pair();
        let viewport = LogicalSize::new(800.0, 600.0);
        let (mut by_clone, mut by_adoption) =
            (LayoutTreeBuilder::new(viewport), LayoutTreeBuilder::new(viewport));
        // The child moves to another DOM node, as a positional match makes it.
        let moved = Some(NodeId::new(5));

        let root = old.get_full_node(0).expect("the root");
        let child = old.get_full_node(1).expect("the child");
        let cloned_root = by_clone.clone_node_from_old(&root, None, Some(NodeId::ZERO));
        let cloned_child = by_clone.clone_node_from_old(&child, Some(cloned_root), moved);

        let adopted_root = by_adoption.adopt_node_from_old(
            old.get_full_node_without_children(0).expect("the root"),
            None,
            Some(NodeId::ZERO),
        );
        let adopted_child = by_adoption.adopt_node_from_old(
            old.get_full_node_without_children(1).expect("the child"),
            Some(adopted_root),
            moved,
        );

        assert_eq!((cloned_root, cloned_child), (adopted_root, adopted_child));
        for index in [cloned_root, cloned_child] {
            assert_eq!(
                format!("{:?}", by_clone.get(index)),
                format!("{:?}", by_adoption.get(index)),
                "node {index}"
            );
        }
        assert_eq!(by_clone.dom_to_layout, by_adoption.dom_to_layout);

        let adopted = by_adoption.get(adopted_child).expect("the adopted child");
        assert_eq!(adopted.dom_node_id, moved);
        assert_eq!(adopted.parent, Some(adopted_root));
        assert_eq!(adopted.dirty_flag, DirtyFlag::None);
        assert!(adopted.children.is_empty());
        assert_eq!(adopted.used_size, Some(LogicalSize::new(120.0, 30.0)));
        assert_eq!(adopted.baseline, Some(11.0));
        assert_eq!(
            by_adoption.get(adopted_root).map(|n| n.children.clone()),
            Some(vec![adopted_child])
        );
    }

    /// One positioned cluster: the ASCII letter at byte `start_byte` of `text`, one glyph 10px
    /// wide of a face 800 up and 200 down in 1000 units, at `(x, y)` on line `line`. Clusters
    /// that share `style` and `text` and stand at one `y` make ONE run of the dense view
    /// (`DenseText::from_unified`).
    fn letter_at(
        style: &Arc<crate::text3::cache::StyleProperties>,
        text: &Arc<str>,
        start_byte: u32,
        x: f32,
        y: f32,
        line: usize,
    ) -> crate::text3::cache::PositionedItem {
        use crate::text3::{
            cache::{
                BidiDirection, BidiLevel, ClusterFlags, ContentIndex, GlyphKind,
                GraphemeClusterId, LayoutFontMetrics, Point, PositionedItem, ShapedCluster,
                ShapedGlyph, ShapedItem,
            },
            script::Script,
        };
        let glyph = ShapedGlyph {
            kind: GlyphKind::Character,
            glyph_id: 7,
            cluster_offset: 0,
            advance: 10.0,
            kerning: 0.0,
            offset: Point { x: 0.0, y: 0.0 },
            vertical_advance: 0.0,
            vertical_offset: Point { x: 0.0, y: 0.0 },
            script: Script::Latin,
            font_hash: 0xF0F0,
            font_metrics: LayoutFontMetrics {
                ascent: 800.0,
                descent: -200.0,
                line_gap: 0.0,
                units_per_em: 1000,
                x_height: None,
                cap_height: None,
                browser_ascent_boost: false,
            },
        };
        PositionedItem {
            item: ShapedItem::Cluster(ShapedCluster {
                flags: ClusterFlags::classify("a"),
                source_text: Arc::clone(text),
                source_byte_len: 1,
                source_cluster_id: GraphemeClusterId {
                    source_run: 0,
                    start_byte_in_run: start_byte,
                },
                source_content_index: ContentIndex {
                    run_index: 0,
                    item_index: start_byte,
                },
                source_node_id: None,
                glyphs: core::iter::once(glyph).collect(),
                advance: 10.0,
                direction: BidiDirection::Ltr,
                bidi_level: BidiLevel::paragraph(BidiDirection::Ltr),
                style: Arc::clone(style),
                marker_position_outside: None,
                is_first_fragment: true,
                is_last_fragment: true,
            }),
            position: Point { x, y },
            line_index: line,
        }
    }

    fn style_20px() -> Arc<crate::text3::cache::StyleProperties> {
        Arc::new(crate::text3::cache::StyleProperties {
            font_size_px: 20.0,
            ..crate::text3::cache::StyleProperties::default()
        })
    }

    fn stored(items: Vec<crate::text3::cache::PositionedItem>) -> CachedInlineLayout {
        CachedInlineLayout::new(
            Arc::new(UnifiedLayout {
                items,
                overflow: crate::text3::cache::OverflowInfo::default(),
            }),
            AvailableSpace::Definite(100.0),
            false,
        )
    }

    /// A3-solver-21: a layout stored as its dense view alone keeps the `bounds()` and the
    /// `last_baseline()` of the layout it was stored from, and they are, to the bit, those of
    /// the layout the dense view expands to - what the reuse exit of `layout_ifc` used to
    /// expand it for on every reuse.
    ///
    /// Mutation: `last_baseline: layout.first_baseline()` in
    /// `CachedInlineLayout::retired_metrics_of` keeps the first line's baseline, 24px above the
    /// expansion's last.
    #[test]
    fn a_retired_layout_keeps_the_measures_its_expansion_has() {
        let (style, text) = (style_20px(), Arc::<str>::from("abcd"));
        // Two lines of two letters, the second line 24px below the first.
        let cached = stored(vec![
            letter_at(&style, &text, 0, 3.0, 4.0, 0),
            letter_at(&style, &text, 1, 13.0, 4.0, 0),
            letter_at(&style, &text, 2, 3.0, 28.0, 1),
            letter_at(&style, &text, 3, 13.0, 28.0, 1),
        ]);
        assert!(
            cached.layout.items.is_empty(),
            "harness: four clusters retire into the dense view"
        );
        let expanded = cached.materialized();
        assert_eq!(expanded.items.len(), 4, "harness: the dense view expands to four clusters");
        let kept = cached
            .retired_metrics
            .expect("a retired layout whose runs stand at one y each keeps its measures");
        let (b, e) = (kept.bounds, expanded.bounds());
        assert_eq!(
            [b.x.to_bits(), b.y.to_bits(), b.width.to_bits(), b.height.to_bits()],
            [e.x.to_bits(), e.y.to_bits(), e.width.to_bits(), e.height.to_bits()],
            "the kept bounds {b:?} are not the expansion's {e:?}"
        );
        assert_eq!(
            kept.last_baseline.map(f32::to_bits),
            expanded.last_baseline().map(f32::to_bits),
            "the kept last baseline is not the expansion's"
        );
        assert!(
            b.width > 0.0 && kept.last_baseline.is_some(),
            "harness: the lines measure something ({b:?}, {:?})",
            kept.last_baseline
        );
    }

    /// A3-solver-21: the expansion gives every cluster of a run the run's `y` and every glyph
    /// the font metrics of the run's first glyph. A layout in which either differs within a run
    /// expands to one that measures differently, so it keeps no measures and a reuse expands
    /// it as before.
    ///
    /// Mutation: dropping the `y` comparison (or the font metrics comparison) in
    /// `CachedInlineLayout::retired_metrics_of` keeps measures for the first (the second) layout.
    #[test]
    fn a_retired_layout_whose_expansion_could_measure_differently_keeps_no_measures() {
        let (style, text) = (style_20px(), Arc::<str>::from("ab"));
        // The second letter half a thousandth of a pixel lower: the dense view splits a run
        // only where `y` moves by more than a thousandth.
        let drifting = stored(vec![
            letter_at(&style, &text, 0, 0.0, 4.0, 0),
            letter_at(&style, &text, 1, 10.0, 4.0005, 0),
        ]);
        // The second letter's glyph from a face of another ascent under the same font hash.
        let mut taller = letter_at(&style, &text, 1, 10.0, 4.0, 0);
        if let crate::text3::cache::ShapedItem::Cluster(c) = &mut taller.item {
            c.glyphs[0].font_metrics.ascent = 900.0;
        }
        let mixed = stored(vec![letter_at(&style, &text, 0, 0.0, 4.0, 0), taller]);
        for (what, cached) in [("y", &drifting), ("font metrics", &mixed)] {
            assert!(
                cached.layout.items.is_empty(),
                "harness ({what}): two clusters retire into the dense view"
            );
            assert_eq!(
                cached.dense.as_deref().map(|d| d.runs.len()),
                Some(1),
                "harness ({what}): the two letters share a run"
            );
            assert!(
                cached.retired_metrics.is_none(),
                "the {what} of a run's second letter is not the run's, and the measures were kept"
            );
        }
    }

    /// A3-solver-22: a layout stored by a measure is the entry `new_with_constraints` makes of
    /// the same lines - the same dense view, retired alike, the same kept measures - whose
    /// paint runs are built when they are first read, once for the entry and its clones, and
    /// are then the runs the stored layout has.
    ///
    /// Mutation: `new_measure_with_constraints` going through `compute_glyph_runs` builds at
    /// store time; a deferred list made of anything but the entry's dense view (an empty list,
    /// say) reads other runs than the stored layout's.
    #[test]
    fn a_measures_paint_runs_are_built_when_first_read_and_are_the_stored_layouts() {
        use crate::text3::glyphs::CompactGlyphRun;
        let (style, text) = (style_20px(), Arc::<str>::from("abcd"));
        let lines = || {
            Arc::new(UnifiedLayout {
                items: vec![
                    letter_at(&style, &text, 0, 3.0, 4.0, 0),
                    letter_at(&style, &text, 1, 13.0, 4.0, 0),
                    letter_at(&style, &text, 2, 3.0, 28.0, 1),
                    letter_at(&style, &text, 3, 13.0, 28.0, 1),
                ],
                overflow: crate::text3::cache::OverflowInfo::default(),
            })
        };
        // (built when a layout was stored, built when a list was first read)
        let built = || {
            (
                GLYPH_RUNS_BUILT_AT_STORE.with(Cell::get),
                GLYPH_RUNS_BUILT_ON_READ.with(Cell::get),
            )
        };
        let start = built();
        let eager = CachedInlineLayout::new_with_constraints(
            lines(),
            AvailableSpace::MaxContent,
            false,
            UnifiedConstraints::default(),
        );
        assert_eq!(
            built(),
            (start.0 + 1, start.1),
            "harness: a layout stored for painting builds its runs"
        );
        let measure = CachedInlineLayout::new_measure_with_constraints(
            lines(),
            AvailableSpace::MaxContent,
            false,
            UnifiedConstraints::default(),
        );
        assert_eq!(
            built(),
            (start.0 + 1, start.1),
            "a measure built its paint runs when it was stored"
        );
        assert!(measure.glyph_runs.made_runs().is_none());

        // What `layout_ifc` reads of a stored measure.
        assert!(measure.layout.items.is_empty() && eager.layout.items.is_empty());
        assert_eq!(format!("{:?}", measure.dense), format!("{:?}", eager.dense));
        assert_eq!(
            format!("{:?}", measure.retired_metrics),
            format!("{:?}", eager.retired_metrics)
        );
        assert_eq!(format!("{:?}", measure.overflow), format!("{:?}", eager.overflow));
        assert!(measure.constraints.is_some());

        let eager_runs: &[CompactGlyphRun] = &eager.glyph_runs;
        assert!(!eager_runs.is_empty(), "harness: four letters make a paint run");
        // The copy the measure slot holds beside the final slot's.
        let copy = measure.clone();
        let read: &[CompactGlyphRun] = &measure.glyph_runs;
        assert_eq!(format!("{read:?}"), format!("{eager_runs:?}"));
        assert_eq!(built(), (start.0 + 1, start.1 + 1));
        let read_again: &[CompactGlyphRun] = &copy.glyph_runs;
        assert_eq!(read_again.len(), read.len());
        assert_eq!(
            built(),
            (start.0 + 1, start.1 + 1),
            "the runs of one stored measure were built a second time"
        );
        assert!(measure.glyph_runs.made_runs().is_some());
    }
}

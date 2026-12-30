//! Handling Viewport Resizing and Layout Thrashing
//!
//! The viewport size is a fundamental input to the entire layout process.
//! A change in viewport size must trigger a relayout.
//!
//! 1. The `layout_document` function takes the `viewport` as an argument. The `LayoutCache` stores
//!    the `viewport` from the previous frame.
//! 2. The `reconcile_and_invalidate` function detects that the viewport has changed size
//! 3. This single change—marking the root as a layout root—forces a full top-down pass
//!    (`calculate_layout_for_subtree` starting from the root). This correctly recalculates all
//!    percentage-based sizes and repositions all elements according to the new viewport dimensions.
//! 4. The intrinsic size calculation (bottom-up) can often be skipped, as it's independent of the
//!    container size, which is a significant optimization.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    hash::{DefaultHasher, Hash, Hasher},
};

use crate::solver3::layout_tree::LayoutNodeId;

/// Floating-point comparison epsilon for cache size lookups.
/// Controls the tolerance for cache hit matching in the per-node multi-slot cache.
const CACHE_SIZE_EPSILON: f32 = 0.1;

use azul_core::{
    diff::NodeDataFingerprint,
    dom::{FormattingContext, NodeId, NodeType},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    styled_dom::{StyledDom, StyledNode},
};
use azul_css::{
    css::CssPropertyValue,
    props::{
        layout::{LayoutDisplay, LayoutHeight, LayoutOverflow, LayoutPosition, LayoutWritingMode},
        property::{CssProperty, CssPropertyType},
        style::StyleTextAlign,
    },
    LayoutDebugMessage, LayoutDebugMessageType,
};

use crate::{
    font_traits::{FontLoaderTrait, ParsedFontTrait, TextLayoutCache},
    solver3::{
        fc::{self, layout_formatting_context, LayoutConstraints, OverflowBehavior},
        geometry::PositionedRectangle,
        getters::{
            get_css_height, get_display_property, get_overflow_x, get_overflow_y,
            get_scrollbar_gutter_property, get_text_align, get_white_space_property,
            get_writing_mode, MultiValue,
        },
        layout_tree::{
            get_display_type, in_flow_block_level_mask, AnonymousBoxType, DirtyFlag, LayoutNode,
            LayoutNodeHot, LayoutTreeBuilder, SubtreeHash, TextStyleKey,
        },
        positioning::get_position_type,
        scrollbar::ScrollbarRequirements,
        sizing::calculate_used_size_for_node,
        LayoutContext, LayoutError, LayoutTree, Result,
    },
    text3::cache::AvailableSpace as Text3AvailableSpace,
};

// ============================================================================
// Per-Node Multi-Slot Cache (inspired by Taffy's 9+1 slot cache architecture)
//
// Instead of a global BTreeMap keyed by (node_index, available_size), each node
// gets its own deterministic cache with 9 measurement slots + 1 full layout slot.
// This eliminates O(log n) lookups, prevents slot collisions between MinContent/
// MaxContent/Definite measurements, and cleanly separates sizing from positioning.
//
// Reference: https://github.com/DioxusLabs/taffy — Cache struct in src/tree/cache.rs
// Azul improvement: cache is EXTERNAL (Vec<NodeCache> parallel to LayoutTree.nodes)
// rather than stored on the node, keeping LayoutNode slim and avoiding &mut tree
// for cache operations.
// ============================================================================

/// Determines whether `calculate_layout_for_subtree` should only compute
/// the node's size (for parent's sizing pass) or perform full layout
/// including child positioning.
///
/// Inspired by Taffy's `RunMode` enum. The two-mode approach enables the
/// classic CSS two-pass layout: Pass 1 (`ComputeSize`) measures all children,
/// Pass 2 (`PerformLayout`) positions them using the measured sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComputeMode {
    /// Only compute the node's border-box size and baseline.
    /// Does NOT store child positions. Used in BFC Pass 1 (sizing).
    ComputeSize,
    /// Compute size AND position all children.
    /// Stores the full layout result including child positions.
    /// Used in BFC Pass 2 (positioning) and as the final layout step.
    PerformLayout,
}

/// Constraint classification for deterministic cache slot selection.
///
/// Inspired by Taffy's `AvailableSpace` enum. Each constraint type maps to a
/// different cache slot, preventing collisions between e.g. `MinContent` and
/// Definite measurements of the same node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AvailableWidthType {
    /// A definite pixel value (or percentage resolved to pixels).
    Definite,
    /// Shrink-to-fit: the smallest size that doesn't cause overflow.
    MinContent,
    /// Use all available space: the largest size the content can use.
    MaxContent,
}

/// Cache entry for sizing (`ComputeSize` mode) — stores NO positions.
///
/// This is the lightweight entry stored in the 9 measurement slots.
/// It records what constraints were provided and what size resulted,
/// enabling Taffy's "result matches request" optimization.
#[derive(Copy, Debug, Clone)]
pub struct SizingCacheEntry {
    /// The available size that was provided as input.
    pub available_size: LogicalSize,
    /// The computed border-box size (output).
    pub result_size: LogicalSize,
    /// Baseline for inline alignment (if applicable).
    pub baseline: Option<f32>,
    /// First child's escaped top margin (CSS 2.2 § 8.3.1).
    pub escaped_top_margin: Option<f32>,
    /// Last child's escaped bottom margin (CSS 2.2 § 8.3.1).
    pub escaped_bottom_margin: Option<f32>,
}

/// Cache entry for full layout (`PerformLayout` mode).
///
/// This is the single "final layout" slot. It includes child positions
/// (relative to parent's content-box) and overflow/scrollbar info.
#[derive(Debug, Clone)]
pub struct LayoutCacheEntry {
    /// The available size that was provided as input.
    pub available_size: LogicalSize,
    /// The measurement slot of the containing block it was laid out in
    /// ([`NodeCache::classify_size_key`]). With `available_size` it names
    /// the constraint: a min-content and a max-content block flatten to the
    /// same size, and a lookup or [`NodeCache::holds`] that compared the
    /// sizes alone took one for the other.
    pub size_slot: usize,
    /// The computed border-box size (output).
    pub result_size: LogicalSize,
    /// Content overflow size (for scrolling).
    pub content_size: LogicalSize,
    /// Child positions relative to parent's content-box (NOT absolute).
    pub child_positions: Vec<(usize, LogicalPosition)>,
    /// First child's escaped top margin.
    pub escaped_top_margin: Option<f32>,
    /// Last child's escaped bottom margin.
    pub escaped_bottom_margin: Option<f32>,
    /// Scrollbar requirements for this node.
    pub scrollbar_info: ScrollbarRequirements,
}

/// Per-node cache entry with 9 measurement slots + 1 full layout slot.
///
/// Inspired by Taffy's `Cache` struct (9+1 slots per node). The deterministic
/// slot index is computed from the constraint combination, so entries never
/// clobber each other (unlike the old global `BTreeMap` where fixed-point
/// collisions were possible).
///
/// NOT stored on `LayoutNode` — lives in the external `LayoutCacheMap`.
#[derive(Debug, Clone)]
pub struct NodeCache {
    /// 9 measurement slots (Taffy's deterministic scheme):
    /// - Slot 0: both dimensions known
    /// - Slots 1-2: only width known (MaxContent/Definite vs `MinContent`)
    /// - Slots 3-4: only height known (MaxContent/Definite vs `MinContent`)
    /// - Slots 5-8: neither known (2×2 combos of width/height constraint types)
    pub measure_entries: [Option<SizingCacheEntry>; 9],

    /// 1 full layout slot (with child positions, overflow, baseline).
    /// Only populated after `PerformLayout`, not after `ComputeSize`.
    pub layout_entry: Option<LayoutCacheEntry>,

    /// Fast check for dirty propagation (Taffy optimization).
    /// When true, all slots are empty — ancestors are also dirty.
    pub is_empty: bool,

    /// The containing block this node was last laid out against. It is the
    /// PARENT's input to this node, not a result of the node's own content,
    /// so [`Self::clear`] keeps it.
    ///
    /// A dirty subtree re-solved on its own — a layout root below the tree
    /// root — must be handed the block its parent's pass handed it. The
    /// parent's final used size is not that block: an auto-height parent has
    /// grown by its overflowing content. A `height: 100%` body under an
    /// `<html>` that also holds a menu bar resolved against the viewport in
    /// the full pass and against the taller html in the partial one.
    pub last_containing_block: Option<super::geometry::ContainingBlock>,

    /// Whether this node's subtree still holds what its last FINAL layout
    /// (taffy `RunMode::PerformLayout`, through the taffy bridge) wrote: its
    /// children's used sizes and offsets, its inline layout, its scrollbar
    /// geometry.
    ///
    /// Taffy memoises a final layout by its inputs alone, but in the bridge a
    /// measure of the same node (`ComputeSize`) writes the same state: every
    /// `compute_child_layout` stores the size it answered as the node's
    /// `used_size`, `compute_non_flex_layout` re-flows the inline content and
    /// re-places the children at the measure's constraints. So a final served
    /// from taffy's cache after a measure of the node COMPUTED something in
    /// between kept the measure's state: a stretched flex item painted at its
    /// hypothetical (content) width, a column's text at the width of its
    /// min-content probe. Cleared by every computation of the node, set by
    /// its final computation; a `PerformLayout` cache hit requires it
    /// (`TaffyBridge::cache_get`). Taffy's caches survive every pass - the
    /// resize fast path keeps the tree, and a reconciled tree's clones carry
    /// theirs (`LayoutTreeBuilder::clone_node_from_old`) - and this field
    /// rides the `cache_map` remap with them, so a clean node's final layout
    /// is served across passes exactly while its subtree still holds it.
    pub final_layout_current: bool,

    /// The second way of this node's taffy measurement cache
    /// (`LayoutNodeWarm::taffy_cache`) - see
    /// [`super::taffy_bridge::TaffyMeasureSpill`]. Allocated only for a node
    /// one of whose measurement slot classes was stored into twice since its
    /// taffy cache was last empty; never read while that cache is empty, and
    /// dropped by the first store into it after it was emptied.
    pub taffy_measure_spill: Option<Box<super::taffy_bridge::TaffyMeasureSpill>>,

    /// One bit per taffy measurement slot class stored into since the node's
    /// taffy cache was last empty - what tells a second store into a class
    /// (an eviction) from the first. Reset with `taffy_measure_spill`.
    pub taffy_slots_stored: u16,

    /// The widths a flex ROW - or a flex column whose width does not follow
    /// its height - answered to width-only questions (a parent asking how
    /// wide it is - its max-content width, its width at a known height) - see
    /// [`super::taffy_bridge::TaffyWidthOnlyAnswers`]. Such an
    /// answer runs the whole row algorithm and stays out of taffy's own cache
    /// (whose key ignores the axis), so without this every re-layout of the
    /// row's parent ran it again, and marked the row's final layout stale. The
    /// same validity as `taffy_measure_spill`: never read while the node's
    /// taffy cache is empty, dropped by the first store into it after it was
    /// emptied, and by [`Self::clear`].
    pub taffy_width_only: Option<Box<super::taffy_bridge::TaffyWidthOnlyAnswers>>,

    /// Whether this node's subtree lays out alike at every definite height
    /// it is given (`lays_out_alike_at_every_given_height`), once decided.
    /// Read by the cache key of [`calculate_layout_for_subtree`] (such a
    /// subtree's layout is kept by the width of its containing block) and by
    /// a flex row's width-only answers. A property of the subtree's styles and
    /// shape alone, so [`Self::clear`] forgets it: a dirty mark of the node or
    /// of anything below it clears the node.
    pub free_of_given_height: Option<bool>,

    /// Whether the width this node answers when its parent asks how wide it
    /// is comes out the same at every definite height it is given
    /// (`answers_its_width_alike_at_every_given_height`), once decided. Read
    /// by the width-only answers of the taffy bridge, which drop the heights
    /// from the question of such a node. Forgotten by [`Self::clear`], like
    /// `free_of_given_height`.
    pub width_free_of_given_height: Option<bool>,

    /// For an absolutely positioned box: what the positioning pass
    /// (`positioning::position_out_of_flow_elements`) last laid its interior
    /// out for - see [`AbsInterior`]. Forgotten by [`Self::clear`] (the box
    /// or something below it is dirty) and by every visit of the box by
    /// [`calculate_layout_for_subtree_fragment`] that wrote into the tree.
    pub abs_interior: Option<Box<AbsInterior>>,
}

/// What the positioning pass laid the interior of an absolutely positioned
/// box out for, and what it took from that run.
///
/// The pass solves the box of every absolutely positioned node in every
/// layout pass that is not the clean early exit, and used to lay the box's
/// interior out again each time - for a box whose subtree nothing had touched
/// and whose size had not moved, a run that leaves the tree as it found it.
/// While this entry stands, the box's subtree holds what that run left:
///
/// - a dirty node below the box clears the box's [`NodeCache`]
///   (`LayoutCacheMap::mark_dirty_all` clears every ancestor), and
/// - a visit of the box from its parent's flow drops the entry unless it
///   changed nothing in the tree ([`calculate_layout_for_subtree_fragment`],
///   `LayoutCacheMap::tree_writes`).
///
/// So a pass that solves the box to the same size reads the content height
/// off this entry instead of running the formatting context again.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AbsInterior {
    /// The bits of the border-box width and height the interior was laid out
    /// in (compared exactly: `LogicalSize`'s own equality is quantized).
    pub size_bits: (u32, u32),
    /// The box's packed margin, padding and border at that run.
    pub margin: [i16; 4],
    /// See `margin`.
    pub padding: [i16; 4],
    /// See `margin`.
    pub border: [i16; 4],
    /// See `margin`: which of the edges are in whole pixels.
    pub in_pixels: u16,
    /// `LayoutOutput::overflow_size.height` of that run, and the horizontal
    /// scrollbar's room under it (`horizontal_bar_at_the_foot`): the height
    /// an auto-height box takes its used height from (CSS 2.2 10.6.4).
    pub overflow_height: f32,
    /// Where the positioning pass put the box with that run, and from what
    /// ([`AbsPlacement`]); none where it may not be read again.
    pub placement: Option<AbsPlacement>,
}

/// What the positioning pass solved an absolutely positioned box from and
/// to: the inputs of its solve that can move while the box's [`NodeCache`]
/// stands, and the results.
///
/// The pass solves every absolutely positioned box in every pass: its used
/// size, its insets and the six rules of CSS 2.2 10.3.7 / 10.6.4, some forty
/// style reads for a label. With this entry standing and its inputs as they
/// were, the solve comes out as it did, and the box is placed from the entry.
///
/// The inputs kept here: the containing block's rectangle, the viewport, the
/// containing block's direction, the box's margins / borders / paddings (in
/// its [`AbsInterior`]) and which margins are `auto`, and its static
/// position. The box's own style is not kept: a change of it that lays out
/// clears the box's `NodeCache` (the reconcile builds the box fresh, the css
/// diff names it), and a change of its insets alone, which does not
/// (`cache::reconcile_node`, the paint flag), drops this entry
/// (`layout_document`, after the dirty marks).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AbsPlacement {
    /// The containing block's origin and size, as bits.
    pub containing_block: [u32; 4],
    /// The pass's viewport (origin, size) and the context's viewport size.
    pub viewport: [u32; 6],
    /// Whether the containing block's direction is `rtl`.
    pub rtl: bool,
    /// Which of the box's margins are `auto` (top, right, bottom, left).
    pub margin_auto: [bool; 4],
    /// The box's slot of the position vector when the solve read it: its
    /// static position.
    pub static_bits: (u32, u32),
    /// The position the pass gave the box.
    pub final_bits: (u32, u32),
    /// The used size the pass gave the box.
    pub solved_bits: (u32, u32),
}

impl AbsPlacement {
    /// The bits of a rectangle's origin and size.
    #[must_use]
    pub const fn rect_bits(rect: LogicalRect) -> [u32; 4] {
        [
            rect.origin.x.to_bits(),
            rect.origin.y.to_bits(),
            rect.size.width.to_bits(),
            rect.size.height.to_bits(),
        ]
    }

    /// The bits of the pass's viewport and the context's viewport size.
    #[must_use]
    pub const fn viewport_bits(viewport: LogicalRect, viewport_size: LogicalSize) -> [u32; 6] {
        let [x, y, w, h] = Self::rect_bits(viewport);
        [x, y, w, h, viewport_size.width.to_bits(), viewport_size.height.to_bits()]
    }

    /// Whether a box whose slot holds `slot` is solved from the same inputs:
    /// the slot is the static position the solve read, or still the position
    /// it wrote (no pass derived the slot from the flow since).
    #[must_use]
    pub fn is_for(
        &self,
        containing_block: [u32; 4],
        viewport: [u32; 6],
        rtl: bool,
        margin_auto: [bool; 4],
        slot: LogicalPosition,
    ) -> bool {
        let slot = (slot.x.to_bits(), slot.y.to_bits());
        self.containing_block == containing_block
            && self.viewport == viewport
            && self.rtl == rtl
            && self.margin_auto == margin_auto
            && (slot == self.static_bits || slot == self.final_bits)
    }

    /// The position the pass gave the box.
    #[must_use]
    pub const fn final_position(&self) -> LogicalPosition {
        LogicalPosition::new(f32::from_bits(self.final_bits.0), f32::from_bits(self.final_bits.1))
    }

    /// The used size the pass gave the box.
    #[must_use]
    pub const fn solved_size(&self) -> LogicalSize {
        LogicalSize::new(f32::from_bits(self.solved_bits.0), f32::from_bits(self.solved_bits.1))
    }
}

impl AbsInterior {
    /// The entry of a run in a box of `size` and `box_props` that reported
    /// `overflow_height`.
    #[must_use]
    pub const fn new(
        size: LogicalSize,
        box_props: &super::geometry::PackedBoxProps,
        overflow_height: f32,
    ) -> Self {
        Self {
            size_bits: (size.width.to_bits(), size.height.to_bits()),
            margin: box_props.margin,
            padding: box_props.padding,
            border: box_props.border,
            in_pixels: box_props.in_pixels,
            overflow_height,
            placement: None,
        }
    }

    /// Whether this entry's run was in a box of exactly `size` and
    /// `box_props`.
    #[must_use]
    pub fn is_for(&self, size: LogicalSize, box_props: &super::geometry::PackedBoxProps) -> bool {
        self.size_bits == (size.width.to_bits(), size.height.to_bits())
            && self.margin == box_props.margin
            && self.padding == box_props.padding
            && self.border == box_props.border
            && self.in_pixels == box_props.in_pixels
    }
}

impl Default for NodeCache {
    fn default() -> Self {
        Self {
            measure_entries: [None, None, None, None, None, None, None, None, None],
            layout_entry: None,
            is_empty: true, // fresh cache is empty/dirty
            last_containing_block: None,
            final_layout_current: false,
            taffy_measure_spill: None,
            taffy_slots_stored: 0,
            taffy_width_only: None,
            free_of_given_height: None,
            width_free_of_given_height: None,
            abs_interior: None,
        }
    }
}

impl NodeCache {
    /// Clear all cache entries, marking this node as dirty.
    ///
    /// `last_containing_block` survives: it describes the parent, which a
    /// dirty mark on this node does not change.
    pub fn clear(&mut self) {
        self.measure_entries = [None, None, None, None, None, None, None, None, None];
        self.layout_entry = None;
        self.is_empty = true;
        self.final_layout_current = false;
        self.taffy_measure_spill = None;
        self.taffy_slots_stored = 0;
        self.taffy_width_only = None;
        self.free_of_given_height = None;
        self.width_free_of_given_height = None;
        self.abs_interior = None;
    }

    /// Compute the deterministic slot index from constraint dimensions.
    ///
    /// This is Taffy's slot selection scheme: given whether width/height are
    /// "known" (definite constraint provided by parent) and what type of
    /// constraint applies to the unknown dimension(s), we get a unique slot 0–8.
    /// A known axis is a length, and its type does not matter; an unknown one
    /// is a min-content or a max-content constraint (a definite type counts
    /// as max-content), and the two give a box different sizes.
    #[must_use]
    pub fn slot_index(
        width_known: bool,
        height_known: bool,
        width_type: AvailableWidthType,
        height_type: AvailableWidthType,
    ) -> usize {
        match (width_known, height_known) {
            (true, true) => 0,
            (true, false) => {
                if height_type == AvailableWidthType::MinContent {
                    2
                } else {
                    1
                }
            }
            (false, true) => {
                if width_type == AvailableWidthType::MinContent {
                    4
                } else {
                    3
                }
            }
            (false, false) => {
                let w = usize::from(width_type == AvailableWidthType::MinContent);
                let h = usize::from(height_type == AvailableWidthType::MinContent);
                5 + w * 2 + h
            }
        }
    }

    /// Classify the cache key `size` of containing block `block` (its
    /// flattened size, or what `cache_key_block` made of it) into
    /// (measurement slot, canonicalized key). An axis is indefinite by value
    /// - non-finite or the ≥1e9 sentinel family - and the block's typed axis
    /// says which constraint stands in for it: a min-content and a
    /// max-content measure flatten to the same size, and only the slot tells
    /// them apart.
    ///
    /// WHY THIS EXISTS (2026-08-08, measured on big.md): with everything
    /// collapsed onto slot 0, ~507 nodes were each sized TWICE per pass —
    /// the measure visit under an INDEFINITE height and the final visit
    /// under the resolved height — and the single slot ping-ponged between
    /// the two keys: 506 `h_qinf` + 508 `h_sinf` misses, a structural 100%
    /// miss rate on a pass where nothing changed. Separate slots per
    /// known/unknown combination make both visits hit from the second pass
    /// on; canonicalizing the indefinite axis to `f32::MAX` keeps the
    /// epsilon compare meaningful (`INFINITY - INFINITY` is NaN, which
    /// fails every `<` test and would turn a same-key lookup into a miss).
    #[must_use]
    pub fn classify_size_key(
        block: &super::geometry::ContainingBlock,
        size: LogicalSize,
    ) -> (usize, LogicalSize) {
        let constraint = |axis: crate::text3::cache::AvailableSpace| match axis {
            crate::text3::cache::AvailableSpace::MinContent => AvailableWidthType::MinContent,
            crate::text3::cache::AvailableSpace::MaxContent => AvailableWidthType::MaxContent,
            crate::text3::cache::AvailableSpace::Definite(_) => AvailableWidthType::Definite,
        };
        // The key holds an indefinite axis as `f32::MAX`.
        let key = Self::canonical_size_key(size);
        let slot = Self::slot_index(
            key.width < f32::MAX,
            key.height < f32::MAX,
            constraint(block.width),
            constraint(block.height),
        );
        (slot, key)
    }

    /// `size` with each indefinite axis (non-finite or ≥1e9) as `f32::MAX`:
    /// the size half of a [`Self::classify_size_key`] key.
    #[must_use]
    pub fn canonical_size_key(size: LogicalSize) -> LogicalSize {
        const INDEFINITE: f32 = 1.0e9;
        let known = |v: f32| v.is_finite() && v.abs() < INDEFINITE;
        LogicalSize {
            width: if known(size.width) {
                size.width
            } else {
                f32::MAX
            },
            height: if known(size.height) {
                size.height
            } else {
                f32::MAX
            },
        }
    }

    /// Look up a sizing cache entry, implementing Taffy's "result matches request"
    /// optimization: if the caller provides the result size as a known dimension
    /// (common in Pass1→Pass2 transitions), it's still a cache hit.
    #[must_use]
    pub fn get_size(&self, slot: usize, known_dims: LogicalSize) -> Option<&SizingCacheEntry> {
        self.find_size(slot, known_dims).map(|(_, entry)| entry)
    }

    /// [`Self::get_size`], with the slot the entry answered from: a result
    /// that matches the request may be answered from another slot.
    #[must_use]
    pub fn find_size(
        &self,
        slot: usize,
        known_dims: LogicalSize,
    ) -> Option<(usize, &SizingCacheEntry)> {
        if let Some(entry) = self.measure_entries[slot].as_ref() {
            // Exact match on input constraints
            if (known_dims.width - entry.available_size.width).abs() < CACHE_SIZE_EPSILON
                && (known_dims.height - entry.available_size.height).abs() < CACHE_SIZE_EPSILON
            {
                return Some((slot, entry));
            }
        }
        // "Result matches request" — if the caller provides the result size
        // as a known dimension, it's still a hit. This is the key optimization
        // that makes two-pass layout O(n): Pass 1 measures a node, Pass 2
        // provides the measured size as a constraint → automatic cache hit.
        // Valid only for a fully-definite query (both axes are real lengths),
        // and the matching entry may live in ANY slot — pass 1 stored its
        // result under the measure-constraint slot, not the definite one.
        if known_dims.width < 1.0e9 && known_dims.height < 1.0e9 {
            for (found_in, entry) in self.measure_entries.iter().enumerate() {
                let Some(entry) = entry.as_ref() else {
                    continue;
                };
                if (known_dims.width - entry.result_size.width).abs() < CACHE_SIZE_EPSILON
                    && (known_dims.height - entry.result_size.height).abs() < CACHE_SIZE_EPSILON
                {
                    return Some((found_in, entry));
                }
            }
        }
        None
    }

    /// Store a sizing result in the given slot.
    pub const fn store_size(&mut self, slot: usize, entry: SizingCacheEntry) {
        self.measure_entries[slot] = Some(entry);
        self.is_empty = false;
    }

    /// Look up the full layout cache entry for containing block `known_dims`
    /// of measurement slot `slot` (both from [`Self::classify_size_key`]'s
    /// inputs: the slot tells a min-content from a max-content block of the
    /// same flattened size).
    #[must_use]
    pub fn get_layout(&self, slot: usize, known_dims: LogicalSize) -> Option<&LayoutCacheEntry> {
        let entry = self.layout_entry.as_ref()?;
        if entry.size_slot == slot
            && (known_dims.width - entry.available_size.width).abs() < CACHE_SIZE_EPSILON
            && (known_dims.height - entry.available_size.height).abs() < CACHE_SIZE_EPSILON
        {
            return Some(entry);
        }
        // "Result matches request" for layout too
        if (known_dims.width - entry.result_size.width).abs() < CACHE_SIZE_EPSILON
            && (known_dims.height - entry.result_size.height).abs() < CACHE_SIZE_EPSILON
        {
            return Some(entry);
        }
        None
    }

    /// Store a full layout result.
    pub fn store_layout(&mut self, entry: LayoutCacheEntry) {
        self.layout_entry = Some(entry);
        self.is_empty = false;
    }

    /// Does the subtree still hold the layout computed for the sizing key
    /// `(slot, key)` (a [`Self::classify_size_key`] key)? Every computation
    /// of the node stores its layout slot, so the slot names what its
    /// children's sizes and offsets were last laid out for.
    #[must_use]
    pub fn holds(&self, slot: usize, key: LogicalSize) -> bool {
        self.layout_entry.as_ref().is_some_and(|l| {
            let laid_out_for = Self::canonical_size_key(l.available_size);
            l.size_slot == slot
                && (laid_out_for.width - key.width).abs() < CACHE_SIZE_EPSILON
                && (laid_out_for.height - key.height).abs() < CACHE_SIZE_EPSILON
        })
    }
}

/// External layout cache, parallel to `LayoutTree.nodes`.
///
/// `cache_map.entries[i]` holds the cache for `LayoutTree.nodes[i]`.
/// Stored on `LayoutCache` (persists across frames).
///
/// This is Azul's improvement over Taffy's on-node cache:
/// - `LayoutNode` stays slim (0 bytes overhead)
/// - No `&mut tree` needed to read/write cache entries
/// - Cache can be resized independently after reconciliation
/// - O(1) indexed lookup (Vec) instead of O(log n) (`BTreeMap`)
#[derive(Debug, Clone, Default)]
pub struct LayoutCacheMap {
    pub entries: Vec<NodeCache>,
    /// Counts what [`calculate_layout_for_subtree_fragment`] wrote into the
    /// layout tree: one per layout it computed and one per cache hit that
    /// left a node's size, scroll geometry, escaped margins, baseline or a
    /// child's offset other than it found it. A visit that returns with the
    /// count where it was changed nothing below its node - what keeps
    /// [`NodeCache::abs_interior`]. Only ever compared within one visit.
    pub tree_writes: u64,
    /// The node whose own used size - and nothing else - a `PerformLayout`
    /// cache hit changed, with the value `tree_writes` had after it. A visit
    /// of an absolutely positioned box that wrote this alone keeps the box's
    /// [`NodeCache::abs_interior`]: the positioning pass sets that size anew
    /// before it reads it (the flow's size of such a box and the solved one
    /// are the same content height added up in another order).
    pub own_size_write: Option<(usize, u64)>,
    /// What the multi-column containers of one layout pass leave for the
    /// next on paged media (`multicol::ColumnPages`).
    pub column_pages: super::multicol::ColumnPages,
}

impl LayoutCacheMap {
    /// Resize to match tree length after reconciliation.
    /// New nodes get empty (dirty) caches. Removed nodes' caches are dropped.
    pub fn resize_to_tree(&mut self, tree_len: usize) {
        self.entries.resize_with(tree_len, NodeCache::default);
    }

    /// The caches of `old_tree`'s nodes, each moved to where the reconcile
    /// put its node in `new_tree`. The new tree numbers its nodes anew (a
    /// node added or dropped before another shifts it), so an entry follows
    /// its node's identity, never its index: a node of a DOM node by that
    /// node's id, an anonymous box only into the box the reconcile carried it
    /// into (`carried`, [`ReconciliationResult::carried_indices`]). Every
    /// other new node starts with an empty entry and is laid out anew - an
    /// anonymous block built around another run of words is such a node,
    /// even though nothing inside it is dirty.
    ///
    /// The `::marker` box of a list item carries the item's DOM id, but every
    /// reconcile makes a new one. It gets the old entry only together with
    /// the old glyphs, so along `carried` as well. With the entry alone,
    /// layout took the marker's size from the entry and left the new box
    /// without glyphs. Example: an item that holds one empty block gets a
    /// second one, and its bullet disappeared.
    #[must_use]
    pub fn remapped(
        mut self,
        old_tree: &LayoutTree,
        new_tree: &LayoutTree,
        carried: &HashMap<usize, usize>,
    ) -> Self {
        let mut remapped = Self {
            column_pages: core::mem::take(&mut self.column_pages),
            ..Self::default()
        };
        remapped.resize_to_tree(new_tree.nodes.len());
        let mut hand_over = |old: usize, new: usize| {
            if old < self.entries.len() && new < remapped.entries.len() {
                remapped.entries[new] = core::mem::take(&mut self.entries[old]);
            }
        };
        for (dom_id, new_indices) in &new_tree.dom_to_layout {
            let Some(old_indices) = old_tree.dom_to_layout.get(&dom_id) else {
                continue;
            };
            for (new_idx, old_idx) in new_indices.iter().zip(old_indices) {
                let (new_idx, old_idx) = (new_idx.index(), old_idx.index());
                if fc::is_marker_box(new_tree, new_idx) || fc::is_marker_box(old_tree, old_idx) {
                    continue;
                }
                hand_over(old_idx, new_idx);
            }
        }
        for (&old_idx, &new_idx) in carried {
            let anonymous = new_tree
                .nodes
                .get(new_idx)
                .is_some_and(|n| n.dom_node_id.is_none());
            if anonymous || fc::is_marker_box(new_tree, new_idx) {
                hand_over(old_idx, new_idx);
            }
        }
        remapped
    }

    /// O(1) lookup by layout tree index.
    #[inline]
    #[must_use]
    pub fn get(&self, node_index: usize) -> &NodeCache {
        &self.entries[node_index]
    }

    /// O(1) mutable lookup by layout tree index.
    #[inline]
    pub fn get_mut(&mut self, node_index: usize) -> &mut NodeCache {
        &mut self.entries[node_index]
    }

    /// Invalidate a node and every ancestor.
    ///
    /// An EMPTY entry says nothing about the ancestors: a flex / grid item
    /// laid out by taffy never gets an entry, nor does a node the reconcile
    /// built fresh. Taffy's early stop ("an empty ancestor is already dirty")
    /// left a flex container's layout slot in place, which served the old
    /// child positions and never laid the fresh item out (a dragged slider's
    /// thumb vanished, FIX9 1.6). The early stop survives in
    /// [`Self::mark_dirty_all`], keyed by what that call cleared.
    pub fn mark_dirty(&mut self, node_index: usize, tree: &[LayoutNodeHot]) {
        self.mark_dirty_all(core::iter::once(node_index), tree);
    }

    /// [`Self::mark_dirty`] for many nodes: every ancestor chain is walked
    /// once - a walk stops at a node an earlier walk of THIS call cleared, so
    /// the whole batch costs O(nodes), not O(nodes x depth).
    pub fn mark_dirty_all(
        &mut self,
        nodes: impl IntoIterator<Item = usize>,
        tree: &[LayoutNodeHot],
    ) {
        let mut cleared = alloc::vec![false; self.entries.len()];
        for node_index in nodes {
            let mut current = Some(node_index);
            while let Some(idx) = current {
                if idx >= self.entries.len() || cleared[idx] {
                    break;
                }
                cleared[idx] = true;
                self.entries[idx].clear();
                current = tree.get(idx).and_then(|n| n.parent);
            }
        }
    }
}

/// What [`LayoutCache::overrides_only_hint`] claims about a DOM: when the
/// latch was armed it had this many nodes, this cascade epoch (every restyle
/// and every override write through `restyle_user_property` moves it) and
/// these interaction states (hover, focus, active, ... - the one input of the
/// reconcile's fingerprints that changes without either). A pass handed a DOM
/// with another stamp was changed since, and reconciles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverridesOnlyStamp {
    /// `node_data.len()` of the DOM.
    pub node_count: usize,
    /// `CssPropertyCache::cascade_epoch` of the DOM.
    pub cascade_epoch: u64,
    /// A hash of every node's `StyledNodeState`, in node order.
    pub states_hash: u64,
    /// Whether another frame of a layout tween follows the pass the latch is
    /// armed for: a transition of a layout property is still in flight when
    /// the pass starts (the window says so at the head of its layout funnel;
    /// the tick that armed the latch has dropped the transitions that ended).
    /// Such a pass translates the display-list runs of the boxes it moves
    /// (`display_list::PatchState`); the frame that ends the tween, and every
    /// pass that is no tween frame, paints them anew. No claim about the DOM:
    /// [`Self::describes`] does not read it, and [`Self::of`] leaves it off.
    pub more_frames_follow: bool,
}

impl OverridesOnlyStamp {
    /// The stamp of `styled_dom` as it is now (one pass over its states).
    #[must_use]
    pub fn of(styled_dom: &StyledDom) -> Self {
        let mut h = DefaultHasher::new();
        for node in styled_dom.styled_nodes.as_container().internal {
            node.styled_node_state.hash(&mut h);
        }
        Self {
            node_count: styled_dom.node_data.as_ref().len(),
            cascade_epoch: styled_dom.get_css_property_cache().cascade_epoch,
            states_hash: h.finish(),
            more_frames_follow: false,
        }
    }

    /// Whether `styled_dom` is still the DOM the latch was armed for: its
    /// node count, cascade epoch and interaction states are the stamp's.
    #[must_use]
    pub fn describes(&self, styled_dom: &StyledDom) -> bool {
        let now = Self::of(styled_dom);
        self.node_count == now.node_count
            && self.cascade_epoch == now.cascade_epoch
            && self.states_hash == now.states_hash
    }
}

/// `tree` as a pass's own tree: moved out of the `Arc` when nothing else
/// holds it, copied when the window still holds the previous result.
#[must_use]
pub fn unshare(tree: alloc::sync::Arc<LayoutTree>) -> LayoutTree {
    alloc::sync::Arc::try_unwrap(tree).unwrap_or_else(|shared| {
        #[cfg(test)]
        TREE_COPIES.with(|copies| copies.set(copies.get() + 1));
        (*shared).clone()
    })
}

/// How many times a pass on this thread copied a whole layout tree because the window still
/// held the previous result of its DOM ([`unshare`]): what a test reads.
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static TREE_COPIES: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// `tree` to write to after its pass (a text edit's reshape, the scrollbars a
/// display-list build must find in it): the tree itself when nothing else
/// holds it, a copy of every node of it while the solver's cache still shares
/// it - the cache keeps the tree its next pass starts from.
pub fn own_mut(tree: &mut alloc::sync::Arc<LayoutTree>) -> &mut LayoutTree {
    #[cfg(test)]
    {
        if alloc::sync::Arc::strong_count(tree) > 1 {
            TREE_WRITE_COPIES.with(|copies| copies.set(copies.get() + 1));
        }
    }
    alloc::sync::Arc::make_mut(tree)
}

/// How many times a write to a result's tree on this thread copied the whole tree because
/// the solver's cache still shared it ([`own_mut`]): what a test reads.
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static TREE_WRITE_COPIES: core::cell::Cell<usize> =
        const { core::cell::Cell::new(0) };
}

/// What a producer that styled NAMED nodes of a DOM tells the pass that lays
/// the DOM out next (`LayoutCache::cascaded_since_list`).
///
/// The cached display list may be patched only where no node's paint values
/// moved since it was built. The cascade epoch is the proof the pass has that
/// NO cascade ran (`LayoutCache::last_cascade_epoch`): when it moved, the pass
/// does not know which nodes were styled again, and paints the whole list. A
/// producer that ran the cascade for named nodes alone - a view rendered again
/// under the diff-first steps (`StyledDom::cascade_reusing`,
/// `StyledDom::restyle_changed_nodes_moving`), a rebuild that kept its DOM -
/// does know: every other node kept its rows and resolves every property as
/// it did. It says so here, with the two epochs that make the statement
/// checkable: the pass takes it only when its cached list was built at
/// `from_epoch` (nothing else styled the DOM between the list and the
/// producer) and the DOM it is handed stands at `to_epoch` (nothing styled it
/// after the producer). Then the runs of the boxes of every node that is NOT
/// named are what a paint would make, unless the pass itself says otherwise
/// (a box built fresh, moved, resized, reflowed, paint-dirty), and are copied;
/// the named nodes' boxes are painted. Anything else: the whole list, as before.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CascadedSince {
    /// `CssPropertyCache::cascade_epoch` of the DOM before the producer styled
    /// anything: the state the cached display list has to be built from.
    pub from_epoch: u64,
    /// The DOM's `cascade_epoch` when the producer was done.
    pub to_epoch: u64,
    /// Every node (of the DOM as it is now) whose cascade may answer anything
    /// else at `to_epoch` than its node answered at `from_epoch`: a superset.
    pub nodes: Vec<NodeId>,
    /// Whether the pass may patch the list ACROSS a tree that changed its node
    /// count (the step `tlist` of the diff-first pipeline): the producer's
    /// window says so, from its own switches, because the pass has no window
    /// to ask. Where it is `false` a changed tree emits the whole list.
    pub across_trees: bool,
}

/// What the layout passes of one document run under: how they build their display list
/// (`patching`, `moved_runs`, `skip`), the storage form of text, the switches back to the old
/// behaviour and the traces ([`crate::settings::SolverSettings`], which holds them all).
///
/// A window owns one value (`LayoutWindow::display_list_options`) and writes it
/// into the cache of every pass it runs; a program or a test sets the value of
/// its own window. It is no process-wide switch: two windows - two tests of one
/// binary - can differ. [`Default`] is what an empty environment asks for, so a
/// window nobody configured patches its display list and paints a moved box's run
/// anew; the process environment reaches a window through
/// `LayoutWindow::set_settings`, built once at the start by the dll.
///
/// Kept out of the `display_list` module on purpose: the web backend's lift
/// stubs every symbol of that module, and this type is read by the layout pass
/// of every backend.
pub use crate::settings::SolverSettings as DisplayListOptions;

/// What the display-list patching of one document's layout passes did, summed
/// over the passes of its cache (`LayoutCache::display_list_patch_counters`;
/// `LayoutWindow::display_list_patch_counters` for a window's documents). A
/// test says "this rebuild copied the runs of the boxes it did not change" by
/// the difference of two readings.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DisplayListPatchCounters {
    /// Cached runs not copied because their box MOVED in a pass that is no
    /// tween frame: each is one paint call made anew
    /// (`DisplayListGenerator::try_copy_cached_run`).
    pub moved_runs_painted_anew: usize,
    /// Cached runs copied shifted by their box's move: the frames of a layout
    /// tween (and every pass under
    /// [`super::display_list::MovedRunPolicy::AlwaysTranslate`]).
    pub moved_runs_translated: usize,
    /// Cached runs not copied although their box stood where it stood,
    /// because a tween frame had translated them since they were painted
    /// ([`super::display_list::DisplayList::translated_since_painted`]): the
    /// paint calls that bring a list to rest after a tween.
    pub translated_runs_painted_anew: usize,
    /// Cached runs copied from the list before in place of a paint call,
    /// where they lay or translated.
    pub cached_runs_copied: usize,
    /// Paint calls the patched builds made themselves for a box they could
    /// not copy the run of: one in the re-emit set (styled again, fresh,
    /// reflowed, resized, paint-dirty), one that moved, one a tween frame had
    /// translated. With `cached_runs_copied`: what a patched build painted and
    /// what it copied (a call for a box that painted nothing before and paints
    /// nothing now counts as neither).
    pub runs_painted_by_patched_builds: usize,
    /// Lists patched although the cascade epoch had moved since the list
    /// before was built, because the producer of the pass named the nodes it
    /// had cascaded ([`CascadedSince`], the step `list` of the diff-first
    /// pipeline): what a test reads to say a view's re-render took that path.
    pub lists_patched_after_a_named_cascade: usize,
    /// Lists patched ACROSS A CHANGED TREE (`PatchState::build_across_trees`,
    /// the step `tlist` of the diff-first pipeline): the runs of the boxes the
    /// reconcile carried over were copied from a list built for another tree.
    pub lists_patched_across_trees: usize,
}

impl DisplayListPatchCounters {
    /// These counters with `other` counted in.
    pub const fn add(&mut self, other: &Self) {
        self.moved_runs_painted_anew += other.moved_runs_painted_anew;
        self.moved_runs_translated += other.moved_runs_translated;
        self.translated_runs_painted_anew += other.translated_runs_painted_anew;
        self.cached_runs_copied += other.cached_runs_copied;
        self.runs_painted_by_patched_builds += other.runs_painted_by_patched_builds;
        self.lists_patched_after_a_named_cascade += other.lists_patched_after_a_named_cascade;
        self.lists_patched_across_trees += other.lists_patched_across_trees;
    }
}

/// The persistent cache that holds the layout state between frames.
// Independent per-pass state FLAGS, not a state machine to enum-ify: each
// bool is set by a different stage and read by a different consumer.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Default)]
pub struct LayoutCache {
    /// The fully laid-out tree from the previous frame. This is our primary cache.
    ///
    /// Shared with the window's result for the DOM
    /// (`DomLayoutResult::layout_tree`): handing the result a copy of every
    /// node was a fixed cost of every pass. A pass takes it back as its own
    /// with [`unshare`]: moved when the window dropped its result first (a
    /// relayout of the same DOM does), copied only while the old result is
    /// still held.
    pub tree: Option<alloc::sync::Arc<LayoutTree>>,
    /// One-shot latch: the next `layout_document` call is a RESIZE-ONLY
    /// relayout of the SAME `StyledDom` object (set by the dll's
    /// `incremental_relayout_for_resize`, consumed unconditionally at entry).
    /// Skips reconcile + `cache_map` remap wholesale — see the Step-1 branch
    /// in `layout_document` for the contract and the dom-id sanity guard.
    pub resize_only_hint: bool,
    /// One-shot latch: since the last pass only user OVERRIDES moved - the
    /// frame of a layout-property tween (`LayoutWindow::tick_animations`
    /// arms it) - so the next `layout_document` may take the retained tree
    /// as it is: the reconcile reads node data and interaction states, and an
    /// override is neither, so it would rebuild exactly the retained tree
    /// (4.4 ms of every `AzWidgets` knob frame, for nothing). Taken at the next
    /// pass's entry and honoured only while the stamp still describes the
    /// DOM handed in (`OverridesOnlyStamp::of`); the css dirt of the pass
    /// names what to lay out again.
    pub overrides_only_hint: Option<OverridesOnlyStamp>,
    /// The CSS diff for the next PAGED pass on this cache
    /// (`paged_layout`), which has no `css_dirty` argument of its own: a
    /// caller that keeps a paged cache across restyles puts the restyled
    /// nodes here, and the paged reconcile builds them fresh with the new
    /// cascade's box props, as `layout_document`'s does. Taken by the pass.
    pub paged_css_dirty: Vec<(NodeId, azul_css::props::property::RelayoutScope)>,
    /// The runtime font registry's generation this cache was laid out at
    /// (`RegisteredFonts::generation`): when a face is registered, the next
    /// pass drops the tree and lays the document out cold.
    pub font_epoch: u64,
    /// Whether the retained tree was laid out with overlay content that
    /// shapes the layout (`ContentOverlay::shapes_layout`: an edited text, a
    /// pending structure). Its boxes then differ from what the DOM alone
    /// says, so a pass the DOM diff calls unchanged still reconciles: the
    /// overlay entry may have been retired meanwhile (the app's re-render
    /// caught up) and the tree would keep showing it.
    pub laid_out_with_overlay: bool,
    /// The typed texts the retained tree was laid out with, by the text node each stood in for
    /// (`LayoutWindow::lay_out_with_typed_texts`). The nodes' DOM says another text.
    pub typed_texts: Vec<(NodeId, azul_css::AzString)>,
    /// Census: did the LAST `layout_document` take a reconcile-skip branch
    /// (resize-only or overrides-only)? The external observable that
    /// distinguishes "skipped the walk" from "walked and found everything
    /// clean" (both produce identical pixels and identical reuse censuses).
    pub last_reconcile_was_skipped: bool,
    /// The last reconcile RAN and preserved the tree's structure exactly —
    /// zero fresh nodes, zero drops, indices stable. Content changes (a text
    /// edit reflowing its IFC) land here, and it is what lets the per-IFC
    /// display-list patch engage for them: unchanged nodes splice their
    /// items from the previous DL, only reflowed IFCs re-emit.
    pub last_reconcile_structure_preserved: bool,
    /// Whether the last display-list BUILD went through the per-IFC patch
    /// (splice + re-emit) rather than a full emission — the honest marker
    /// the `dl_text_patch` law reads.
    pub last_build_was_patched: bool,
    /// The PRECISE damage of the last patched build (logical px): old ∪ new
    /// bounds of every re-emitted or moved/resized node. A patched build may
    /// change the ITEM COUNT (the new text emits different runs), which
    /// makes the renderer's old-vs-new item diff bail to a full repaint —
    /// but the patch knows exactly what it touched, so the renderers prefer
    /// this when the diff gives up. `None` after a full emission.
    pub last_patch_damage: Option<Vec<LogicalRect>>,
    /// Monotonic count of display-list BUILDS, full or patched.
    ///
    /// A renderer
    /// remembers the value it last presented against, so
    /// [`Self::pending_patch_damage`] can hand it the damage of EVERY
    /// patched build since — not just the last one.
    pub build_seq: u64,
    /// `build_seq` of the last FULL emission (0 = none yet).
    ///
    /// A renderer that
    /// has not presented that build cannot use the patch log in its place:
    /// its own item diff against the list it last presented is the
    /// authority, and when that bails it repaints in full.
    pub last_full_build_seq: u64,
    /// `(build_seq, damage)` of the patched builds since the last full
    /// emission, oldest first.
    ///
    /// WHY A LOG: two patched builds can land between two presents — a
    /// callback's `set_css_property` patch followed, in the same pass, by
    /// the `RefreshDom` it returns (a structure-preserved relayout is a
    /// patched build too). Each build's damage is relative to the LAYOUT
    /// before it, so the second knows nothing about the rect the first
    /// vacated; when `last_patch_damage` was simply overwritten and the
    /// renderer's item diff bailed (the rebuild changed the item count),
    /// that rect was never repainted — the slider dragged a trail of
    /// thumbs. Cleared by every full emission (its item diff against the
    /// last presented list covers everything); bounded, and a renderer that
    /// fell behind the window repaints in full.
    pub patch_damage_log: Vec<(u64, Vec<LogicalRect>)>,
    /// The `DynamicSelectorContext` the cached display list was BUILT under.
    /// The structure-preserved patch arm requires the current context to be
    /// EQUAL: a cascade-external flip (viewport crossing an @media bound, a
    /// theme/OS change) restyles reused nodes without touching `NodeData` or
    /// `css_dirty`, so spliced items would serve the OLD styles (the
    /// blue-desktop-box-after-crossing-to-mobile bug).
    pub last_dynamic_context: Option<azul_css::dynamic_selector::DynamicSelectorContext>,
    /// `CssPropertyCache::cascade_epoch` of the DOM the cached display list
    /// was BUILT from. The structure-preserved patch arm requires the
    /// current DOM's epoch to be EQUAL — this subsumes the context equality
    /// above (every accepted context change bumps the epoch) and also
    /// catches restyles and user overrides, which leave the context alone.
    /// `last_dynamic_context` stays for the `AZ_PATCH_DEBUG` diagnostics.
    pub last_cascade_epoch: u64,
    /// `used_size` of every layout node as of the PREVIOUS pass — captured at
    /// the resize-skip branch (the pass overwrites `used_size` in the shared
    /// tree object). DL patching diffs these against the new sizes: a node
    /// whose size changed must re-emit its items (a translated background
    /// rect would be the wrong SIZE, not just the wrong place).
    pub previous_sizes: Vec<Option<LogicalSize>>,
    /// GRANULAR DIFF channel (task #15b, one-shot): per flattened `NodeId`,
    /// `true` = the pre-cascade DOM fingerprints proved this node AND every
    /// ancestor unchanged on BOTH tiers (structure + style). Reconcile may
    /// then reuse the old node's fingerprint after a cheap state-hash check
    /// instead of re-hashing node content — the diff feeds the later
    /// stages instead of being thrown away. Set by the dll's full-produce
    /// arm; consumed (taken) by `reconcile_and_invalidate`.
    pub dom_diff_clean: Option<Vec<bool>>,
    /// One-shot, for the display-list patch of the next pass: the nodes a
    /// producer cascaded since the cached list was built, when it cascaded
    /// NAMED nodes only and knows them all. See [`CascadedSince`].
    pub cascaded_since_list: Option<CascadedSince>,
    /// How the DOM the next pass lays out pairs its nodes with the DOM the
    /// cached tree was laid out from, when it is a rebuilt one: the DOM
    /// diff's pairing, set where the rebuild is folded into the window
    /// (`LayoutWindow::remap_node_ids`). One-shot, read by the reconcile and
    /// dropped by the pass. See [`DomPairing`].
    pub dom_pairing: Option<DomPairing>,
    /// Census: fingerprint computations skipped via `dom_diff_clean` in the
    /// LAST pass — the external observable for the channel's tests. A pass
    /// the diff proved unchanged skips the reconcile and counts every node.
    pub last_fingerprint_skips: usize,
    /// Presentation hint of the LAST pass, set ONLY when the DL patch fired:
    /// the dominant translation + exceptions. The CPU compositor turns it
    /// into a retained-pixmap blit + strip repaint (round 3). One-shot in
    /// spirit — the consumer must guard against re-application on the SAME
    /// display list (buffers-held retries re-run the present path).
    pub last_patch_move: Option<super::display_list::PatchMoveSummary>,
    /// Counts the passes that placed the nodes again (each one that
    /// computed or dropped [`Self::last_patch_move`]).
    pub layout_seq: u64,
    /// The [`Self::layout_seq`] the move of [`Self::last_patch_move`] starts
    /// from. A CPU frame blits by the move only when the frame it shows is
    /// that pass's (`CpuBackend::presented_layout_seq`): a list built again
    /// for the same layout (a caret blink, a content patch) still moves
    /// from there, and a move already presented never moves twice.
    pub last_patch_move_from_seq: u64,
    /// Reconciliation census of the LAST pass: how many nodes were CLONED
    /// from the previous tree (warm shaped-text + intrinsic caches carried
    /// forward) vs built FRESH (no warm data). This pair is what makes cache
    /// reuse TESTABLE from outside solver3: `resize_relayout_bug.rs` asserts
    /// a same-DOM viewport resize reuses every node — the regression that
    /// motivated it (`old_tree = None` on any viewport change) re-shaped 917
    /// paragraphs and re-measured 1112 intrinsic widths per resize while
    /// every test still passed, because rebuilt-from-scratch produces the
    /// same pixels as reused, just ~130 ms slower.
    pub last_reconcile_reused: usize,
    /// See [`Self::last_reconcile_reused`].
    pub last_reconcile_fresh: usize,
    /// How many nodes the LAST pass actually recomputed intrinsic sizes for
    /// (the `intrinsic_dirty` set at the final `calculate_intrinsic_sizes`
    /// call). Same testability rationale as the reconcile census: the
    /// scrollbar-reflow loop used to mark EVERY node intrinsic-dirty
    /// (`(0..len).collect()`) — 75 ms re-measuring a whole document whose
    /// content had not changed — and no pixel test could see it, because
    /// recomputed intrinsics equal reused intrinsics.
    pub last_intrinsic_dirty: usize,
    /// The final, absolute positions of all nodes from the previous frame.
    pub calculated_positions: super::PositionVec,
    /// The viewport size from the last layout pass, used to detect resizes.
    pub viewport: Option<LogicalRect>,
    /// Stable scroll IDs computed from `node_data_hash` (layout index -> scroll ID)
    pub scroll_ids: HashMap<LayoutNodeId, u64>,
    /// Mapping from scroll ID to DOM `NodeId` for hit testing
    pub scroll_id_to_node_id: HashMap<u64, NodeId>,
    /// CSS counter values for each node and counter name.
    /// Key: (`layout_index`, `counter_name`), Value: counter value
    /// This stores the computed counter values after processing counter-reset and
    /// counter-increment.
    pub counters: HashMap<(usize, String), i32>,
    /// Cache of positioned floats for each BFC node (`layout_index` -> `FloatingContext`).
    /// This persists float positions across multiple layout passes, ensuring IFC
    /// children always have access to correct float exclusions even when layout is
    /// recalculated.
    pub float_cache: HashMap<usize, fc::FloatingContext>,
    /// Per-node multi-slot cache (inspired by Taffy's 9+1 architecture).
    /// External to `LayoutTree` — indexed by node index for O(1) lookup.
    /// Persists across frames; resized after reconciliation.
    pub cache_map: LayoutCacheMap,
    /// Snapshot of `calculated_positions` from the previous frame, used by the
    /// compositor to compute damage rects (old bounds vs new bounds).
    pub previous_positions: super::PositionVec,
    /// Cached display list keyed by `(root_subtree_hash, viewport)`.
    /// When the reconciled tree has the same root `subtree_hash` AND
    /// the same viewport as the cached one, the display list is
    /// returned as-is — skipping layout, positioning, and
    /// display-list generation entirely. Cleared whenever
    /// `mark_dirty` fires on any node (since the root's upstream
    /// invalidation chain clears its ancestors).
    /// The third key component (`u64`) is the GPU-key-population fingerprint
    /// (`GpuValueCache::dl_emission_fingerprint`): the emitted list is a
    /// function of which nodes carry transform/opacity keys, and diff-driven
    /// animation mints keys AFTER a layout pass — matching on (hash, viewport)
    /// alone served the pre-key list back and made animations invisible.
    /// The fourth (`u64`) is the scroll GEOMETRY fingerprint
    /// (`scroll_geometry_fingerprint`): scrollbar necessity/track layout and
    /// the `VirtualView` placeholder consume the `ScrollManager` snapshot, and a
    /// `VirtualView`'s published virtual size arrives ONLY through it — matching
    /// without it served the pre-publication list (no scrollbar) forever. Live
    /// scroll OFFSETS are deliberately excluded: they are GPU-animated so that
    /// scrolling never re-emits the list.
    /// Key = (root subtree hash, viewport, GPU-key-population fingerprint,
    /// scroll-geometry fingerprint, DL-INPUT fingerprint, list). The fifth
    /// component covers the inputs `layout_document` takes besides the DOM
    /// that change the emitted list: caret visibility + locations, text
    /// selections, IME preedit (`dl_input_fingerprint`). Without it a
    /// relayout right after a click served the PRE-CARET list verbatim - the
    /// caret only appeared when a blink tick rebuilt (2026-08-31).
    pub cached_display_list: Option<(
        SubtreeHash,
        LogicalRect,
        u64,
        u64,
        u64,
        std::sync::Arc<super::display_list::DisplayList>,
    )>,
    /// Raw pointer of the `StyledDom` from the previous layout pass.
    ///
    /// DIAGNOSTICS ONLY. This used to describe a fast path — same pointer plus
    /// same viewport means skip reconcile and return the cached display list —
    /// and that path was removed as unsound: each `regenerate_layout` builds a
    /// fresh `StyledDom`, and once the previous one is dropped the allocator
    /// frequently hands the new, DIFFERENT dom the same address, so a pointer
    /// match does not prove the content is unchanged. `layout_document`'s Step 0
    /// carries the full reasoning. The content-based skip that replaced it is
    /// the Step 1.1 structural-identity cache (root `subtree_hash` + viewport),
    /// which address reuse cannot fool. Do not reintroduce a pointer fast path.
    pub prev_dom_ptr: usize,
    pub prev_viewport: LogicalRect,
    /// How this document's passes build their display list. The window writes
    /// its own value here before each pass (`LayoutWindow::display_list_options`);
    /// a cache nobody wrote to holds what the environment asks for.
    pub display_list_options: DisplayListOptions,
    /// What the display-list patching of this document's passes did, summed
    /// over the cache's life: kept in the cache, not in a pass, so that a test
    /// can read it after the pass.
    pub display_list_patch_counters: DisplayListPatchCounters,
    /// The SVG masks this document's display-list builds drew, kept for the
    /// next build ([`super::svg_masks::SvgMaskMemo`]): a pass lends the memo to
    /// its build and takes it back.
    pub svg_masks: super::svg_masks::SvgMaskMemo,
}

/// Approximate heap-byte breakdown of the solver3 `LayoutCache`.
#[derive(Copy, Debug, Clone, Default)]
pub struct Solver3CacheMemoryReport {
    pub tree_bytes: usize,
    pub tree_report: Option<super::layout_tree::LayoutTreeMemoryReport>,
    pub calculated_positions_bytes: usize,
    pub previous_positions_bytes: usize,
    pub scroll_ids_bytes: usize,
    pub scroll_id_to_node_id_bytes: usize,
    pub counters_bytes: usize,
    pub float_cache_bytes: usize,
    pub cache_map_bytes: usize,
    pub cached_display_list_bytes: usize,
    /// `GlyphInstance`s inside the cached DL's `Text` items — the offset
    /// COPIES of `glyph_runs` instances. Counter, not a byte total (the
    /// bytes are inside `cached_display_list_bytes`).
    pub cached_display_list_text_instances: usize,
    /// Item slots in the cached DL (each costs `size_of::<DisplayListItem>()`
    /// inline). Counter, not a byte total.
    pub cached_display_list_items: usize,
}

impl Solver3CacheMemoryReport {
    #[must_use]
    pub const fn total_bytes(&self) -> usize {
        self.tree_bytes
            + self.calculated_positions_bytes
            + self.previous_positions_bytes
            + self.scroll_ids_bytes
            + self.scroll_id_to_node_id_bytes
            + self.counters_bytes
            + self.float_cache_bytes
            + self.cache_map_bytes
            + self.cached_display_list_bytes
    }
}

/// What a renderer that last presented against `build_seq == consumed` still
/// has to repaint from patched builds, per [`LayoutCache::pending_patch_damage`].
#[derive(Debug, Clone, PartialEq)]
pub enum PendingPatchDamage {
    /// Nothing was built since the renderer's last present.
    None,
    /// Every build since then was patched, the chain is complete, and this
    /// is the union of their damage.
    Rects(Vec<LogicalRect>),
    /// A FULL emission happened since the renderer's last present.
    ///
    /// The log
    /// cannot stand in for that: the renderer's item diff against the list
    /// it last presented is the authority, and when that bails it repaints
    /// in full.
    FullBuildSincePresent,
    /// The renderer fell further behind than the log keeps: the damage is
    /// not known, repaint in full.
    Unknown,
}

/// How many patched builds the log keeps. A renderer presents after nearly
/// every build, so this is a bound on a pathological run of layouts between
/// presents, not a working set.
pub const PATCH_DAMAGE_LOG_CAP: usize = 16;

impl LayoutCache {
    /// A FULL emission happened: nothing patched is pending any more.
    pub fn record_full_emission(&mut self) {
        self.build_seq = self.build_seq.wrapping_add(1);
        self.last_full_build_seq = self.build_seq;
        self.last_build_was_patched = false;
        self.last_patch_damage = None;
        // The move hint is NOT dropped: it describes how the nodes moved
        // between two layout passes, whatever list is built from the second,
        // and a CPU frame takes it only while it still shows the first
        // (`last_patch_move_from_seq`). Dropping it here dropped every move
        // of a layout tween whose frame rebuilt its list.
        self.patch_damage_log.clear();
    }

    /// Record a PATCHED build's damage: the latest goes to `last_patch_damage`
    /// (what the frame report and the debug traces read) AND onto the log a
    /// renderer drains through [`Self::pending_patch_damage`].
    pub fn record_patch_damage(&mut self, rects: Vec<LogicalRect>) {
        self.build_seq = self.build_seq.wrapping_add(1);
        self.patch_damage_log.push((self.build_seq, rects.clone()));
        if self.patch_damage_log.len() > PATCH_DAMAGE_LOG_CAP {
            let excess = self.patch_damage_log.len() - PATCH_DAMAGE_LOG_CAP;
            self.patch_damage_log.drain(..excess);
        }
        self.last_patch_damage = Some(rects);
    }

    /// The damage of every patched build after the one a renderer last
    /// presented against (`consumed` = the `build_seq` it saw then).
    #[must_use]
    pub fn pending_patch_damage(&self, consumed: u64) -> PendingPatchDamage {
        if self.build_seq == consumed {
            return PendingPatchDamage::None;
        }
        if self.last_full_build_seq > consumed {
            return PendingPatchDamage::FullBuildSincePresent;
        }
        // Every build since `consumed` was patched, and the log is
        // consecutive from the last full emission on — so the chain is
        // complete exactly when its first entry is still logged.
        match self.patch_damage_log.first() {
            Some((oldest, _)) if *oldest <= consumed.wrapping_add(1) => {}
            _ => return PendingPatchDamage::Unknown,
        }
        let mut rects = Vec::new();
        for (seq, r) in &self.patch_damage_log {
            if *seq > consumed {
                rects.extend_from_slice(r);
            }
        }
        PendingPatchDamage::Rects(rects)
    }

    /// Drop all incremental-reuse state so the next `layout_document` lays the
    /// DOM out from scratch (cold path), as if no previous frame existed.
    ///
    /// Required before laying out a DOM whose `NodeIds` are NOT a stable evolution
    /// of whatever this (shared) cache last held — namely `VirtualView` / iframe
    /// child DOMs, which their callbacks rebuild wholesale on every invocation.
    /// Incremental reconciliation matches/reuses subtrees by `NodeId` + subtree
    /// hash; on a wholesale rebuild those `NodeIds` are reassigned, so reusing the
    /// prior tree can graft `NodeIds` that no longer exist in the new `StyledDom`
    /// (panic: out-of-bounds `node_data` index when the DOM shrinks — e.g. the map
    /// dropping tiles on zoom-out).
    pub fn reset_incremental(&mut self) {
        self.tree = None;
        self.cache_map = LayoutCacheMap::default();
        self.cached_display_list = None;
        self.prev_dom_ptr = 0;
        self.counters.clear();
        self.float_cache.clear();
    }

    /// Approximate heap bytes retained by this `LayoutCache`.
    #[must_use]
    pub fn memory_report(&self) -> Solver3CacheMemoryReport {
        let tree_report = self.tree.as_deref().map(LayoutTree::memory_report);
        let tree_bytes = tree_report
            .as_ref()
            .map_or(0, super::layout_tree::LayoutTreeMemoryReport::total_bytes);
        // cache_map: Vec<NodeCache>; NodeCache has 9 Option<SizingCacheEntry>
        // + 1 Option<LayoutCacheEntry>. Count filled layout entries' child_positions.
        let mut cache_map_bytes = self.cache_map.entries.capacity() * size_of::<NodeCache>();
        for e in &self.cache_map.entries {
            if let Some(le) = &e.layout_entry {
                cache_map_bytes +=
                    le.child_positions.capacity() * size_of::<(usize, LogicalPosition)>();
            }
            if e.taffy_measure_spill.is_some() {
                cache_map_bytes += size_of::<super::taffy_bridge::TaffyMeasureSpill>();
            }
            if e.taffy_width_only.is_some() {
                cache_map_bytes += size_of::<super::taffy_bridge::TaffyWidthOnlyAnswers>();
            }
        }
        let cached_dl = self
            .cached_display_list
            .as_ref()
            .map_or((0, 0, 0), |(_, _, _, _, _, dl)| dl.retained_bytes());
        Solver3CacheMemoryReport {
            tree_bytes,
            tree_report,
            calculated_positions_bytes: self.calculated_positions.len()
                * size_of::<LogicalPosition>(),
            previous_positions_bytes: self.previous_positions.len() * size_of::<LogicalPosition>(),
            scroll_ids_bytes: self.scroll_ids.len() * (size_of::<usize>() + size_of::<u64>()),
            scroll_id_to_node_id_bytes: self.scroll_id_to_node_id.len()
                * (size_of::<u64>() + size_of::<NodeId>()),
            counters_bytes: self
                .counters
                .iter()
                .map(|((_, name), _)| {
                    size_of::<(usize, String)>() + size_of::<i32>() + name.capacity()
                })
                .sum(),
            float_cache_bytes: self.float_cache.len() * 256, // conservative per-FC
            cache_map_bytes,
            // Real walk — this was a FLAT 2048 guess, which hid the DL's
            // per-Text-item glyph copies (20 B/painted glyph) entirely.
            cached_display_list_bytes: cached_dl.0,
            cached_display_list_text_instances: cached_dl.1,
            cached_display_list_items: cached_dl.2,
        }
    }
}

/// The result of a reconciliation pass.
#[derive(Debug, Default)]
pub struct ReconciliationResult {
    /// Set of nodes whose intrinsic size needs to be recalculated (bottom-up pass).
    pub intrinsic_dirty: BTreeSet<usize>,
    /// Set of layout roots whose subtrees need a new top-down layout pass.
    pub layout_roots: BTreeSet<usize>,
    /// Set of nodes that only need a paint/display-list update (no relayout).
    pub paint_dirty: BTreeSet<usize>,
    /// Nodes CLONED from the previous tree, warm data (shaped text, intrinsic
    /// widths) and all. The observable half of cache reuse — see
    /// [`LayoutCache::last_reconcile_reused`] for why this is load-bearing.
    pub reused_nodes: usize,
    /// Nodes built fresh (`create_node_from_dom`): genuinely new or
    /// Layout-dirty, with NO warm data. On a same-DOM relayout (a pure
    /// resize) this being anything but 0 means warm caches were thrown away.
    pub fresh_nodes: usize,
    /// The INDICES of those fresh nodes — the display-list patch re-emits
    /// exactly these (their previous items describe content that no longer
    /// exists: an edited text run, a same-count replace), instead of the
    /// whole intrinsic-dirty ancestor chain whose items are unchanged.
    pub fresh_indices: BTreeSet<usize>,
    /// The INDICES of the nodes CLONED from the previous tree that became a
    /// hit-test target or stopped being one (a handler, a tab stop, a context
    /// menu came or went,
    /// [`azul_core::diff::NodeDataFingerprint::hit_test_target`]). They are
    /// laid out as before, but the items they painted hold the hit-test
    /// area of what they were: the display-list patch re-emits them, as it
    /// does `fresh_indices`.
    pub retargeted: BTreeSet<usize>,
    /// Fingerprint computations skipped because the pre-cascade DOM diff
    /// proved the node (and its ancestors) unchanged. See
    /// `LayoutCache::dom_diff_clean`.
    pub fingerprint_skips: usize,
    /// Where the nodes this reconcile CARRIED over from the previous tree
    /// went: old layout index -> new layout index, for every clone, every
    /// matched anonymous block and the marker box of every list item that
    /// stayed as it was (`unchanged_item_keeps_its_marker`). A carried node
    /// keeps what the previous tree
    /// wrote into it, and some of that names other nodes by their OLD index
    /// (a text node's `ifc_membership` names its IFC root); the reconcile
    /// re-points those through this map.
    pub carried_indices: HashMap<usize, usize>,
    /// INPUT of the walk, set by [`reconcile_and_invalidate_restyled`]
    /// before it starts: the DOM nodes whose own computed style moved in a
    /// layout-affecting way this pass (the CSS diff's entries with a scope
    /// above `RelayoutScope::None`). `reconcile_recursive` builds each of
    /// them FRESH, as a `DirtyFlag::Layout` node: a clone carries the box
    /// props (margins, padding, borders), computed style and formatting
    /// context resolved from the OLD cascade, which no dirty mark refreshes
    /// (LAYOUTPERF8 bug B: a block whose stylesheet margin changed kept the
    /// old one).
    pub css_relayout: BTreeSet<NodeId>,
    /// INPUT of the walk, set with `css_relayout`: print the reconcile's
    /// decisions to stderr (`SolverSettings::trace_reconcile`). The walk has
    /// no context to ask, so the result it fills carries the switch.
    pub trace: bool,
}

impl ReconciliationResult {
    /// Checks if any layout or paint work is needed.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.intrinsic_dirty.is_empty()
            && self.layout_roots.is_empty()
            && self.paint_dirty.is_empty()
    }

    /// Returns true if full layout work is needed for at least one node.
    #[must_use]
    pub fn needs_layout(&self) -> bool {
        !self.intrinsic_dirty.is_empty() || !self.layout_roots.is_empty()
    }

    /// Returns true if only paint work is needed (no layout).
    #[must_use]
    pub fn needs_paint_only(&self) -> bool {
        !self.needs_layout() && !self.paint_dirty.is_empty()
    }
}

/// Lift each layout root to the container that decides its slot.
///
/// A dirty FLEX / GRID ITEM cannot be laid out on its own: its size is
/// decided by its container's flex algorithm, and its siblings' slots move
/// with it. The same holds for an INLINE-LEVEL box (an inline-block, an
/// inline replaced element): its box sits on a line the parent's inline
/// formatting context lays out, and a size change re-breaks that line. And
/// for a PART OF A TABLE (a cell, a row, a row group, a column, the caption):
/// the table's grid decides its size and place, and a cell's span or content
/// moves every column and row of the grid.
/// Promote such a root to its container, walking up through nested
/// containers (a flex item inside a flex item; an inline-block inside a
/// flex row; a cell up through its row and row group to the table).
/// Block-flow siblings need no promotion: `reposition_clean_subtrees`
/// re-stacks them after the root is re-solved.
///
/// Nor can anything inside a MULTI-COLUMN container's flow: the container
/// cuts its content into columns (`multicol::plan_columns`), so a size
/// change anywhere in it can move every box into another column - and
/// re-stacking block-flow siblings would pile the columns into one. Such a
/// root goes to the outermost multi-column container around it.
///
/// `node` yields a node's parent, its formatting context and whether it is
/// a multi-column container; the reconcile calls this on its tree builder,
/// the css-dirty channel on the built tree - the two producers of layout
/// roots, which used to disagree (only the reconcile promoted, so a `width`
/// change delivered through the css-dirty channel re-solved a flex item in
/// place while its siblings kept their slots).
pub(crate) fn promote_layout_roots_to_containers(
    roots: &BTreeSet<usize>,
    node: impl Fn(usize) -> Option<(Option<usize>, FormattingContext, bool)>,
) -> BTreeSet<usize> {
    roots
        .iter()
        .map(|&idx| {
            let mut root = idx;
            loop {
                root = lift_to_slot_container(root, &node);
                // The outermost multi-column container around it, if any.
                let mut outermost = None;
                let mut cursor = root;
                while let Some((Some(parent), _, _)) = node(cursor) {
                    if node(parent).is_some_and(|(_, _, multicol)| multicol) {
                        outermost = Some(parent);
                    }
                    cursor = parent;
                }
                match outermost {
                    Some(container) => root = container,
                    None => break,
                }
            }
            root
        })
        .collect()
}

/// [`promote_layout_roots_to_containers`] for all roots but the ones `alone`
/// names, which stay their own roots ([`restyled_out_of_flow_box_stands_alone`]).
pub(crate) fn promote_layout_roots_to_containers_but(
    roots: &BTreeSet<usize>,
    node: impl Fn(usize) -> Option<(Option<usize>, FormattingContext, bool)>,
    alone: impl Fn(usize) -> bool,
) -> BTreeSet<usize> {
    let (kept, lifted): (BTreeSet<usize>, BTreeSet<usize>) =
        roots.iter().copied().partition(|&idx| alone(idx));
    let mut promoted = promote_layout_roots_to_containers(&lifted, node);
    promoted.extend(kept);
    promoted
}

/// The DOM nodes of `css_dirty` whose restyle changed what lays out without
/// reaching the scope `Full`: their size or their text moved (`SizingOnly`,
/// `IfcOnly`), not their `position`, `display`, `float`, margins or insets.
#[must_use]
pub(crate) fn restyled_in_size_only(
    css_dirty: &[(NodeId, azul_css::props::property::RelayoutScope)],
) -> BTreeSet<NodeId> {
    use azul_css::props::property::RelayoutScope;
    let mut nodes: BTreeSet<NodeId> = css_dirty
        .iter()
        .filter(|(_, scope)| matches!(scope, RelayoutScope::IfcOnly | RelayoutScope::SizingOnly))
        .map(|(node, _)| *node)
        .collect();
    for (node, scope) in css_dirty {
        if *scope == RelayoutScope::Full {
            nodes.remove(node);
        }
    }
    nodes
}

/// Whether a box whose restyle changed its size or its text
/// ([`restyled_in_size_only`]) is laid out as its own layout root: an
/// absolutely or fixed positioned box under a block container, in a document
/// without multi-column flow.
///
/// A restyled box of block flow is laid out by its PARENT (the css-dirty
/// channel of `layout_document`), and an inline-level one or a block that
/// holds only inline content is lifted to it ([`lift_to_slot_container`]):
/// its new size moves its siblings and changes what the parent holds. None of
/// that holds for a box that is out of the flow and stays out of it: no
/// sibling moves, the parent's size, intrinsic sizes and scroll extent do not
/// take it in (`fc::layout_bfc` skips it, `sizing::adds_nothing_to_its_parent`),
/// and the positioning pass places it from its containing block and its own
/// size. Laid out by its parent, one restyled label of a map's layer laid the
/// whole layer out again: its 12,000 static positions and a visit of every
/// label.
///
/// Not under a flex or grid container (taffy places its absolutely
/// positioned children with the container) or a part of a table.
#[must_use]
pub(crate) const fn restyled_out_of_flow_box_stands_alone(
    position: LayoutPosition,
    parent_fc: Option<FormattingContext>,
    any_columns: bool,
) -> bool {
    !any_columns
        && matches!(position, LayoutPosition::Absolute | LayoutPosition::Fixed)
        && matches!(
            parent_fc,
            Some(
                FormattingContext::Block { .. }
                    | FormattingContext::Inline
                    | FormattingContext::InlineBlock
            )
        )
}

/// The layout roots with no ancestor among them: a root's pass lays out its
/// whole subtree, so a root below another one needs no pass of its own.
/// `parent_of` yields a node's parent. The one cleanup for both producers of
/// layout roots (the reconcile and the css-dirty fold of `layout_document`).
pub(crate) fn outermost_layout_roots(
    roots: &BTreeSet<usize>,
    parent_of: impl Fn(usize) -> Option<usize>,
) -> BTreeSet<usize> {
    roots
        .iter()
        .copied()
        .filter(|&idx| {
            let mut current = parent_of(idx);
            // A parent chain is at most as long as the tree; the bound
            // keeps a corrupt (cyclic) chain from hanging the pass.
            let mut guard = 0usize;
            while let Some(p_idx) = current {
                if roots.contains(&p_idx) {
                    return false;
                }
                guard += 1;
                if guard > 1 << 20 {
                    break;
                }
                current = parent_of(p_idx);
            }
            true
        })
        .collect()
}

/// Where a layout root that came out another size must be laid out again
/// from: up through its ancestors whose height follows their content (no
/// definite `height`), to the child of the first one with a definite
/// height, or to the tree root. `idx` itself when its parent's height is
/// definite: re-stacking its siblings is then all that moves.
#[must_use]
pub(crate) fn root_for_resized(tree: &LayoutTree, idx: usize) -> usize {
    use azul_css::props::layout::LayoutHeight;

    let mut root = idx;
    // A parent chain is at most as long as the tree; the bound keeps a
    // corrupt (cyclic) chain from hanging the pass.
    for _ in 0..tree.nodes.len() {
        let Some(parent) = tree.get(LayoutNodeId::new(root)).and_then(|n| n.parent) else {
            break;
        };
        let definite = tree
            .warm(LayoutNodeId::new(parent))
            .is_some_and(|w| match &w.computed_style.height {
                Some(LayoutHeight::Px(v)) => v.to_percent().is_none(),
                _ => false,
            });
        if definite {
            break;
        }
        root = parent;
    }
    root
}

/// [`promote_layout_roots_to_containers`]' flex / grid / inline-level lift
/// of one root.
pub(crate) fn lift_to_slot_container(
    idx: usize,
    node: &impl Fn(usize) -> Option<(Option<usize>, FormattingContext, bool)>,
) -> usize {
    let mut root = idx;
    while let Some((Some(parent), own_fc, _)) = node(root) {
        let parent_fc = node(parent).map(|(_, fc, _)| fc);
        // Inline-level by its OWN context (an inline box, an
        // inline-block) — or by where it SITS: a box whose parent
        // establishes an inline formatting context is on one of that
        // context's lines whatever it establishes itself (an
        // `inline-flex` button, an `inline-grid`, a replaced element).
        // The own-context test alone missed exactly those: an
        // inline-flex button dirtied by a colour twin was re-solved
        // as its own root, under a definite containing-block height
        // the line would never have given it, and grew by its
        // line-height.
        let inline_level = matches!(
            own_fc,
            FormattingContext::Inline | FormattingContext::InlineBlock
        ) || matches!(parent_fc, Some(FormattingContext::Inline));
        let parent_is_flex_or_grid = matches!(
            parent_fc,
            Some(FormattingContext::Flex | FormattingContext::Grid)
        );
        // A part of a table (a cell, a row, a row group, a column, the
        // caption) is sized and placed by its table's grid: a cell's span or
        // content moves every column and row of it.
        let parent_is_a_table_part = matches!(
            parent_fc,
            Some(
                FormattingContext::Table
                    | FormattingContext::TableRowGroup
                    | FormattingContext::TableRow
                    | FormattingContext::TableColumnGroup
            )
        );
        if !inline_level && !parent_is_flex_or_grid && !parent_is_a_table_part {
            break;
        }
        root = parent;
    }
    root
}

/// After dirty subtrees are laid out, this repositions their clean siblings
/// without recalculating their internal layout. This is a critical optimization.
///
/// This function acts as a dispatcher, inspecting the parent's formatting context
/// and calling the appropriate repositioning algorithm. For complex layout modes
/// like Flexbox or Grid, this optimization is skipped, as a full relayout is
/// often required to correctly recalculate spacing and sizing for all siblings.
#[allow(clippy::match_same_arms)] // enum/value mapping/dispatch table: one arm per input variant
                                  // (or cross-type bindings that can't merge)
pub fn reposition_clean_subtrees(
    styled_dom: &StyledDom,
    tree: &LayoutTree,
    layout_roots: &BTreeSet<usize>,
    // The used size each layout root had BEFORE this pass laid it out again
    // (none for a root built fresh): how far what follows it has to move.
    sizes_before: &BTreeMap<usize, LogicalSize>,
    calculated_positions: &mut super::PositionVec,
) {
    // Find the unique parents of all dirty layout roots. These are the containers
    // where sibling positions need to be adjusted.
    let mut parents_to_reposition = BTreeSet::new();
    for &root_idx in layout_roots {
        if let Some(parent_idx) = tree.get(LayoutNodeId::new(root_idx)).and_then(|n| n.parent) {
            parents_to_reposition.insert(parent_idx);
        }
    }

    for parent_idx in parents_to_reposition {
        let Some(parent_node) = tree.get(LayoutNodeId::new(parent_idx)) else {
            continue;
        };

        // Dispatch to the correct repositioning logic based on the parent's layout mode.
        match parent_node.formatting_context {
            // Cases that use simple block-flow stacking can be optimized.
            FormattingContext::Block { .. } | FormattingContext::TableRowGroup => {
                reposition_block_flow_siblings(
                    styled_dom,
                    parent_idx,
                    tree,
                    layout_roots,
                    sizes_before,
                    calculated_positions,
                );
            }

            FormattingContext::Flex | FormattingContext::Grid => {
                // Taffy handles this, so if a child is dirty, the parent would have
                // already been marked as a layout_root and re-laid out by Taffy.
                // We do nothing here for Flex or Grid.
            }

            FormattingContext::Table | FormattingContext::TableRow => {
                // TODO: Table layout is interdependent. A change in one cell's size
                // can affect the entire column's width or row's height, requiring a
                // full relayout of the table. This optimization is skipped.
            }

            // Other contexts either don't contain children in a way that this
            // optimization applies (e.g., Inline, TableCell) or are handled by other
            // layout mechanisms (e.g., OutOfFlow).
            _ => { /* Do nothing */ }
        }
    }
}

/// Convert `LayoutOverflow` to `OverflowBehavior`
/// CSS Overflow Module Level 3: initial value of `overflow` is `visible`.
// +spec:overflow:3a6297 - initial value 'visible', maps hidden/scroll/auto overflow behaviors
pub(crate) fn to_overflow_behavior(overflow: MultiValue<LayoutOverflow>) -> fc::OverflowBehavior {
    match overflow.unwrap_or(LayoutOverflow::Visible) {
        LayoutOverflow::Visible => fc::OverflowBehavior::Visible,
        LayoutOverflow::Hidden | LayoutOverflow::Clip => fc::OverflowBehavior::Hidden,
        LayoutOverflow::Scroll => fc::OverflowBehavior::Scroll,
        LayoutOverflow::Auto => fc::OverflowBehavior::Auto,
    }
}

/// Convert `StyleTextAlign` to `fc::TextAlign`
// +spec:text-alignment-spacing:43ea0a - text-align-all shorthand: aligns all lines except last
// (overridden by text-align-last)
const fn style_text_align_to_fc(text_align: StyleTextAlign) -> fc::TextAlign {
    match text_align {
        StyleTextAlign::Start | StyleTextAlign::Left => fc::TextAlign::Start,
        StyleTextAlign::End | StyleTextAlign::Right => fc::TextAlign::End,
        StyleTextAlign::Center => fc::TextAlign::Center,
        StyleTextAlign::Justify => fc::TextAlign::Justify,
    }
}

/// Collects DOM child IDs from the node hierarchy into a Vec.
///
/// This is a helper function that flattens the sibling iteration into a simple loop.
/// Children with `display: none` are filtered out since they generate no boxes.
#[allow(clippy::cast_possible_truncation)] // bounded graphics/coord/counter/fixed-point cast
#[must_use]
pub fn collect_children_dom_ids(styled_dom: &StyledDom, parent_dom_id: NodeId) -> Vec<NodeId> {
    // The same child list the tree builder lays out (`layout_children`:
    // DOM children, minus inline transient windows grafted elsewhere, plus
    // the ones grafted onto this parent) - so a panel dropped onto another
    // zone reads as a STRUCTURAL change here and its old position is not
    // kept. Then the display:none filter.
    // +spec:display-property:9f02c6 - display:none elements generate no boxes
    // +spec:display-property:3b507e - display:none excludes subtree from box tree
    let children: Vec<NodeId> =
        crate::solver3::layout_tree::layout_children(styled_dom, parent_dom_id)
            .into_iter()
            .filter(|&child_id| get_display_type(styled_dom, child_id) != LayoutDisplay::None)
            .collect();

    // DEBUG (2026-06-02 children-None): record collected child count per parent
    // @0x40540+parent*4 (0xCC00_00NN). N=0 with first_child Some ⇒ get_display_type
    // mis-lift skipped them; N>0 ⇒ walk works. REVERT before commit.
    unsafe {
        let pi = parent_dom_id.index();
        if pi < 8 {
            crate::az_mark(
                (0x40540 + pi * 4) as u32,
                (0xCC00_0000u32 | (children.len() as u32 & 0xffff)),
            );
        }
    }
    children
}

/// Moves the children of the block-flow parent `parent_idx` (a block container or a
/// table-row-group) that come AFTER a child this pass laid out again as a
/// layout root, without laying anything out.
///
/// A layout root is laid out where it stood, in the slot its parent's last
/// pass gave it. What changes for its siblings is its SIZE: every child after
/// it moves along the main axis by what the root grew (its used size now
/// minus `sizes_before`), with its whole subtree - the gaps between the
/// children, collapsed margins included, stay what the parent's last layout
/// made them. A root that kept its size moves nothing, and children before a
/// root never move. A later root moves by the growth of the roots before it
/// like any other child (it was laid out at its old place).
///
/// A root whose size before the pass is not known (one built fresh) cannot
/// say how much it grew: the children after it are stacked from its end
/// along the main axis, each at its own margins, as this function did for
/// every child - right for plain blocks without collapsing margins only.
///
/// What this replaced: all children - before and after the root, in flow or
/// not - were stacked again from the parent's content-box origin with their
/// full margins. That origin left the parent's BORDER out, sibling margins
/// were summed where the layout had collapsed them, and an absolutely
/// positioned child was given room like a block, so a pass that changed
/// nothing but one box's width moved its clean siblings: left and up by the
/// parent's border, down by every collapsed margin.
pub fn reposition_block_flow_siblings(
    styled_dom: &StyledDom,
    parent_idx: usize,
    tree: &LayoutTree,
    layout_roots: &BTreeSet<usize>,
    sizes_before: &BTreeMap<usize, LogicalSize>,
    calculated_positions: &mut super::PositionVec,
) {
    let Some(parent_node) = tree.get(LayoutNodeId::new(parent_idx)) else {
        return;
    };
    let dom_id = parent_node.dom_node_id.unwrap_or(NodeId::ZERO);
    let styled_node_state = styled_dom
        .styled_nodes
        .as_container()
        .get(dom_id)
        .map_or_default(|n| n.styled_node_state);

    let writing_mode = get_writing_mode(styled_dom, dom_id, &styled_node_state).unwrap_or_default();

    let parent_pos = calculated_positions
        .get(parent_idx)
        .copied()
        .unwrap_or_default();

    // The parent's content box: inside its border and its padding
    // (`calculate_content_box_pos`).
    let parent_bp = parent_node.box_props.unpack();
    let content_box_origin = calculate_content_box_pos(parent_pos, &parent_bp);

    // How far the children after the roots met so far move along the main axis.
    let mut shift = 0.0f32;
    // `Some` from the first root of unknown former size on: where the next
    // child's margin box starts, from the content-box origin.
    let mut main_pen: Option<f32> = None;

    for &child_idx in tree.children(parent_idx) {
        let Some(child_node) = tree.get(LayoutNodeId::new(child_idx)) else {
            continue;
        };

        let child_size = child_node.used_size.unwrap_or_default();
        let child_bp = child_node.box_props.unpack();
        let child_main_sum = child_bp.margin.main_sum(writing_mode);
        let margin_box_main_size = child_size.main(writing_mode) + child_main_sum;

        // A box out of the flow takes no room in it: one laid out again as a
        // root moves nothing however it grew, and a clean one behind a root
        // follows the flow (its static position) without being stacked into
        // it.
        let out_of_flow = matches!(
            get_position_type(
                styled_dom,
                // (A box of a node the DOM does not hold is taken for in flow.)
                child_node
                    .dom_node_id
                    .filter(|id| id.index() < styled_dom.node_data.len()),
            ),
            LayoutPosition::Absolute | LayoutPosition::Fixed
        ) && !fc::is_marker_box(tree, child_idx);
        if layout_roots.contains(&child_idx) {
            if out_of_flow {
                continue;
            }
            // Laid out again by this pass, at the place it had.
            if calculated_positions.get(child_idx).is_none() {
                continue;
            }
            let grown = match (sizes_before.get(&child_idx), child_node.used_size) {
                (Some(before), Some(after)) if main_pen.is_none() => {
                    Some(after.main(writing_mode) - before.main(writing_mode))
                }
                _ => None,
            };
            if let Some(grown) = grown {
                // It follows the roots before it, then pushes what follows.
                if shift != 0.0 {
                    shift_subtree_position(
                        child_idx,
                        LogicalPosition::from_main_cross(shift, 0.0, writing_mode),
                        tree,
                        calculated_positions,
                    );
                }
                if grown.is_finite() {
                    shift += grown;
                }
                continue;
            }
            // Its former size is unknown: what follows is stacked from its
            // end. The root itself stays where it was laid out (moved only
            // with the roots that grew before it).
            if main_pen.is_none() && shift != 0.0 {
                shift_subtree_position(
                    child_idx,
                    LogicalPosition::from_main_cross(shift, 0.0, writing_mode),
                    tree,
                    calculated_positions,
                );
            }
            let new_pos = match calculated_positions.get(child_idx) {
                Some(p) => *p,
                None => continue,
            };

            let main_axis_offset = if writing_mode.is_vertical() {
                new_pos.x - content_box_origin.x
            } else {
                new_pos.y - content_box_origin.y
            };

            main_pen = Some(
                main_axis_offset
                    + child_size.main(writing_mode)
                    + child_bp.margin.main_end(writing_mode),
            );
        } else if let Some(pen) = main_pen {
            // This child is *clean*, behind a root of unknown former size:
            // its place in the stack, its cross position as it was.
            let old_pos = match calculated_positions.get(child_idx) {
                Some(p) => *p,
                None => continue,
            };

            let child_main_start = child_bp.margin.main_start(writing_mode);
            let new_main_pos = pen + child_main_start;
            let old_relative_pos = tree
                .warm(LayoutNodeId::new(child_idx))
                .and_then(|w| w.relative_position)
                .unwrap_or_default();
            let cross_pos = if writing_mode.is_vertical() {
                old_relative_pos.y
            } else {
                old_relative_pos.x
            };
            let new_relative_pos =
                LogicalPosition::from_main_cross(new_main_pos, cross_pos, writing_mode);

            let new_absolute_pos = LogicalPosition::new(
                content_box_origin.x + new_relative_pos.x,
                content_box_origin.y + new_relative_pos.y,
            );

            if old_pos != new_absolute_pos {
                let delta = LogicalPosition::new(
                    new_absolute_pos.x - old_pos.x,
                    new_absolute_pos.y - old_pos.y,
                );
                shift_subtree_position(child_idx, delta, tree, calculated_positions);
            }

            if !out_of_flow {
                main_pen = Some(pen + margin_box_main_size);
            }
        } else if shift != 0.0 {
            // This child is *clean*, behind roots that grew by `shift`.
            shift_subtree_position(
                child_idx,
                LogicalPosition::from_main_cross(shift, 0.0, writing_mode),
                tree,
                calculated_positions,
            );
        }
    }
}

/// Helper to recursively shift the absolute position of a node and all its descendants.
fn shift_subtree_position(
    node_idx: usize,
    delta: LogicalPosition,
    tree: &LayoutTree,
    calculated_positions: &mut super::PositionVec,
) {
    if let Some(pos) = calculated_positions.get_mut(node_idx) {
        pos.x += delta.x;
        pos.y += delta.y;
    }

    if let Some(node) = tree.get(LayoutNodeId::new(node_idx)) {
        let children = tree.children(node_idx).to_vec();
        for &child_idx in &children {
            shift_subtree_position(child_idx, delta, tree, calculated_positions);
        }
    }
}

/// Compares the new DOM against the cached tree, creating a new tree
/// and identifying which parts need to be re-laid out.
/// Count how many of the supplied DOM children would actually end up
/// in the layout tree. Mirrors the filters applied by
/// `LayoutTreeBuilder::build_recursive` so reconciliation can compare
/// like-for-like:
///
/// - `display: none` nodes are skipped entirely.
/// - In table structural contexts (table, row-group, row) whitespace text nodes are skipped (CSS
///   2.2 §17.2.1, matches `should_skip_for_table_structure`).
/// - Whitespace-only inline runs that sit between block siblings collapse to zero boxes (CSS 2.2
///   §9.2.2.1).
///
/// The first two rules drop children unconditionally; the third only
/// fires on siblings surrounding a block-level child, so we detect it
/// by walking the run pairs. We do not build the runs — just count
/// survivors.
fn layout_relevant_child_count(
    styled_dom: &StyledDom,
    children: &[NodeId],
    parent_id: NodeId,
) -> usize {
    use super::{
        getters::{get_display_property, MultiValue},
        layout_tree::is_whitespace_only_text,
    };

    let parent_display = match get_display_property(styled_dom, Some(parent_id)) {
        MultiValue::Exact(d) => d,
        _ => LayoutDisplay::Block,
    };
    // Table-structural parents drop whitespace per CSS 2.2 section 17.2.1;
    // flex/grid containers drop it per css-flexbox-1 section 4 /
    // css-grid-1 section 6 (whitespace-only anonymous items are not
    // rendered).
    let is_table_structural = matches!(
        parent_display,
        LayoutDisplay::Table
            | LayoutDisplay::InlineTable
            | LayoutDisplay::TableRowGroup
            | LayoutDisplay::TableHeaderGroup
            | LayoutDisplay::TableFooterGroup
            | LayoutDisplay::TableRow
            | LayoutDisplay::Flex
            | LayoutDisplay::InlineFlex
            | LayoutDisplay::Grid
            | LayoutDisplay::InlineGrid
    );

    // In-flow block-level children only (CSS 2.2 s9.2.1.1, the builders'
    // `in_flow_block_level_mask`).
    let block_level = in_flow_block_level_mask(styled_dom, children);
    let has_any_block_child = block_level.iter().any(|&b| b);

    let mut count = 0usize;
    // When parent has any block child, whitespace-only inline runs
    // surrounding blocks collapse. We approximate that by skipping
    // whitespace text whenever any block sibling exists.
    let collapse_inline_whitespace = has_any_block_child;
    for (&id, &is_block) in children.iter().zip(&block_level) {
        // display:none drops
        let display = match get_display_property(styled_dom, Some(id)) {
            MultiValue::Exact(d) => d,
            _ => LayoutDisplay::Block,
        };
        if matches!(display, LayoutDisplay::None) {
            continue;
        }
        // Table-structural whitespace drops.
        if is_table_structural && is_whitespace_only_text(styled_dom, id) {
            continue;
        }
        // Whitespace-only inline run collapse when mixed with blocks.
        if collapse_inline_whitespace && !is_block && is_whitespace_only_text(styled_dom, id) {
            continue;
        }
        count += 1;
    }
    count
}

/// [`reconcile_and_invalidate_restyled`] without a CSS diff (the paged
/// layout's reconcile).
///
/// # Errors
///
/// Returns a `LayoutError` if layout reconciliation fails.
pub fn reconcile_and_invalidate<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    cache: &LayoutCache,
    viewport: LogicalRect,
    dom_diff_clean: Option<Vec<bool>>,
) -> Result<(LayoutTree, ReconciliationResult)> {
    reconcile_and_invalidate_restyled(ctx, cache, viewport, dom_diff_clean, &[])
}

/// How the reconcile reads the style of a text node under a restyled box
/// ([`TextStyleKey::of`]): the pass's style memo and what sizes resolve
/// against.
#[derive(Debug)]
pub struct TextStyleReader<'a> {
    styles: &'a mut crate::solver3::getters::StyleCache,
    system_style: Option<&'a std::sync::Arc<azul_css::system::SystemStyle>>,
    viewport: azul_css::props::basic::PhysicalSize,
}

/// Whether the styles an IFC root broke its lines with (`laid_out_with`;
/// `None` for a node never laid out as one) are not what the cascade says
/// now for `style_dom_id`, the element the root takes its style from.
fn line_style_moved(
    laid_out_with: Option<&fc::LineStyle>,
    styled_dom: &StyledDom,
    style_dom_id: NodeId,
    text_styles: &mut TextStyleReader<'_>,
) -> bool {
    laid_out_with.is_some_and(|old| {
        let now = fc::LineStyle::of(
            styled_dom,
            style_dom_id,
            text_styles.styles,
            text_styles.system_style,
            text_styles.viewport,
        );
        let moved = *old != now;
        if moved {
            drop(crate::probe::Probe::span("recon_line_restyled"));
        }
        moved
    })
}

/// Reconciles the new DOM against the cached tree. `css_dirty` is this
/// pass's CSS diff (`layout_document`'s): a node whose own computed style
/// moved in a layout-affecting way is built fresh
/// ([`ReconciliationResult::css_relayout`]).
///
/// # Errors
///
/// Returns a `LayoutError` if layout reconciliation fails.
pub fn reconcile_and_invalidate_restyled<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    cache: &LayoutCache,
    viewport: LogicalRect,
    // GRANULAR DIFF (see LayoutCache::dom_diff_clean) — taken by the
    // caller (this fn only has &cache) and moved in.
    dom_diff_clean: Option<Vec<bool>>,
    css_dirty: &[(NodeId, azul_css::props::property::RelayoutScope)],
) -> Result<(LayoutTree, ReconciliationResult)> {
    let _probe_outer = crate::probe::Probe::span("reconcile_and_invalidate");
    let _flows = crate::solver3::regions::NamedFlowScope::enter(ctx.styled_dom);
    let mut new_tree_builder = LayoutTreeBuilder::new(ctx.viewport_size);
    // Room for a box per DOM node and some anonymous ones: grown by doubling,
    // the builder's nodes (about a kilobyte each) were copied to a larger
    // buffer a dozen times while a 12,000-node tree was built.
    new_tree_builder.reserve_nodes({
        let dom_nodes = ctx.styled_dom.node_data.len();
        dom_nodes + dom_nodes / 8 + 16
    });
    let mut recon_result = ReconciliationResult {
        css_relayout: css_dirty
            .iter()
            .filter(|(_, scope)| *scope != azul_css::props::property::RelayoutScope::None)
            .map(|(node, _)| *node)
            .collect(),
        trace: ctx.settings().trace_reconcile,
        ..Default::default()
    };
    // A viewport SIZE change invalidates every VIEWPORT-DEPENDENT computed
    // size — and nothing else. The old code dropped the ENTIRE cached tree
    // here (`old_tree = None`), which made every node reconcile as brand-new
    // (`recon_old_tree_none` 1209/1209 on a same-DOM resize) and threw away
    // every warm handle with it: measured on big.md, ~54 ms of re-SHAPING
    // (917 `text_shape_stage` calls — shaping does not depend on the
    // viewport) plus ~75 ms of intrinsic-width recomputation (also
    // viewport-independent) per resize, ~130 ms of a 246 ms pass re-deriving
    // bit-identical results. That was the single largest reason a drag-resize
    // could not approach interactive rates (scripts/RSS_MAP §36,
    // ICON_CACHE_AND_RELAYOUT_REUSE §4).
    //
    // KEEPING the tree is sound because the things that DO depend on the
    // viewport re-derive through keys, not through tree identity:
    //
    //   * size/layout cache slots are KEYED by `containing_block_size`
    //     (`NodeCache::get_size/get_layout`) — the new viewport enters as the root containing block
    //     and every affected chain misses its key and recomputes. This is exactly the mechanism
    //     that fixed #9 "grey on resize" (an abs-positioned node's containing block IS the
    //     viewport, so its key changes); dropping the whole tree on top of it was belt-and-braces
    //     from before the keys existed.
    //   * conditional (@media-style) properties evaluate per pass against the dynamic-selector
    //     context (`style_cache` is rebuilt per `LayoutContext`), and shaping keys carry the
    //     RESOLVED font size — a viewport-relative font re-shapes via its changed content hash.
    //   * `layout_roots.insert(0)` below still forces the full top-down layout pass at the new
    //     size; reconciliation merely decides what that pass may REUSE (shaped runs, intrinsic
    //     widths), not whether it runs.
    let viewport_resized = cache.viewport.is_none_or(|v| v.size != viewport.size);
    // A viewport that kept its SIZE and moved its ORIGIN (the window's safe area moved without
    // changing what is left of the window: a phone turned over from one landscape to the other,
    // the bar at its left now at its right): every box of the tree stands somewhere else, and no
    // node is dirty. The size keys hit - the pass is the cheap one of a clean tree placed anew.
    let viewport_moved = cache.viewport.is_some_and(|v| v.origin != viewport.origin);
    let old_tree = cache.tree.as_deref();

    if viewport_resized || viewport_moved {
        recon_result.layout_roots.insert(0); // Root is always index 0
    }

    let root_dom_id = ctx
        .styled_dom
        .root
        .into_crate_internal()
        .unwrap_or(NodeId::ZERO);
    let clean_slice: Option<&[bool]> = dom_diff_clean
        .as_deref()
        .filter(|c| c.len() == ctx.styled_dom.node_data.as_ref().len());
    let mut text_styles = TextStyleReader {
        styles: &mut ctx.style_cache,
        system_style: ctx.system_style.as_ref(),
        viewport: azul_css::props::basic::PhysicalSize::new(
            ctx.viewport_size.width,
            ctx.viewport_size.height,
        ),
    };
    let diff = DomDiff {
        clean: clean_slice,
        pairing: cache.dom_pairing.as_ref(),
    };
    let root_idx = reconcile_recursive(
        ctx.styled_dom,
        root_dom_id,
        old_tree.map(|t| t.root),
        None,
        old_tree,
        &mut new_tree_builder,
        &mut recon_result,
        ctx.debug_messages,
        // The root has no ancestor whose change could reach it.
        InheritedChange::default(),
        diff,
        &mut text_styles,
    )?;

    // A dirty FLEX / GRID ITEM cannot be laid out on its own: its size is
    // decided by its container's flex algorithm, and its siblings' slots
    // move with it. Promote such a root to its container (walking up through
    // nested flex/grid containers). Without this the item was re-solved as
    // a standalone root with its own `min-height` while the container kept
    // the slot it had reserved from the item's content size — the TextArea
    // painted 64 px into a 36 px slot, over the widget beneath it. (The
    // `reposition_clean_subtrees` comment always claimed the parent would
    // "already be a layout root"; now it is.)
    let any_columns = crate::solver3::multicol::dom_declares_columns(ctx.styled_dom);
    // ...but for an out-of-flow box whose restyle changed its size or text
    // alone: it is its own root (`restyled_out_of_flow_box_stands_alone`).
    let size_only = restyled_in_size_only(css_dirty);
    let promoted_layout_roots = promote_layout_roots_to_containers_but(
        &recon_result.layout_roots,
        |idx| {
            new_tree_builder.get(idx).map(|n| {
                (
                    n.parent,
                    n.formatting_context,
                    any_columns
                        && crate::solver3::multicol::is_multicol_box(ctx.styled_dom, n.dom_node_id),
                )
            })
        },
        |idx| {
            new_tree_builder.get(idx).is_some_and(|n| {
                n.dom_node_id.is_some_and(|dom| size_only.contains(&dom))
                    && restyled_out_of_flow_box_stands_alone(
                        n.computed_style.position,
                        n.parent
                            .and_then(|p| new_tree_builder.get(p))
                            .map(|p| p.formatting_context),
                        any_columns,
                    )
            })
        },
    );
    recon_result.layout_roots = promoted_layout_roots;

    // Clean up layout roots: if a parent is a layout root, its children don't need to be.
    recon_result.layout_roots = outermost_layout_roots(&recon_result.layout_roots, |idx| {
        new_tree_builder.get(idx).and_then(|n| n.parent)
    });

    new_tree_builder.apply_split_previews(ctx.content_overlay, ctx.styled_dom);
    let new_tree = new_tree_builder.build(root_idx);
    // layout_document's step marker is stuck at 1 (post-`?` not reached), the
    // lifted `?` mis-discriminated this Ok as Err (niche-Result mis-lift).
    {
        let _ = (0xCC00_0001u32);
    }
    assert_dom_ids_are_in_range(&new_tree, ctx.styled_dom);
    Ok((new_tree, recon_result))
}

/// Every `dom_node_id` in a freshly reconciled tree must address a node of
/// the `StyledDom` it was reconciled against.
///
/// WHY THIS IS AN ASSERTION AND NOT A `Result`. A tree that survives with a
/// stale id does not fail — it succeeds at describing the WRONG node. Some
/// thirty display-list sites, the style getters, the hit-test areas and the
/// damage attribution all read `styled_dom` through this id, and each one
/// silently returns another node's data. The reported symptom was a ribbon
/// tab click repainting rects belonging to unrelated nodes; the only reason
/// it was ever caught is that `compute_counters` happened to index far
/// enough out of range to trip a bounds check. Checking the invariant once,
/// here, converts that whole class of silent corruption into one failure
/// that names the node.
///
/// Cost: one comparison per layout node, against a pass that does real work
/// per node.
fn assert_dom_ids_are_in_range(tree: &LayoutTree, styled_dom: &StyledDom) {
    let dom_len = styled_dom.node_data.as_container().internal.len();
    for idx in 0..tree.nodes.len() {
        let Some(dom_id) = tree.get(LayoutNodeId::new(idx)).and_then(|n| n.dom_node_id) else {
            continue;
        };
        assert!(
            dom_id.index() < dom_len,
            "layout node {idx} claims DOM node {} but the StyledDom it was reconciled against has \
             only {dom_len} nodes. A layout node's identity must come from the DOM node it was \
             reconciled AGAINST, never from one it merely reused measurements from (see \
             `clone_node_from_old`).",
            dom_id.index(),
        );
    }
    for dom_id in tree.dom_to_layout.keys() {
        assert!(
            dom_id.index() < dom_len,
            "dom_to_layout maps DOM node {} but the StyledDom has only {dom_len} nodes - a lookup \
             through this map would hand out a layout index for a node that does not exist",
            dom_id.index(),
        );
    }
}

/// CSS 2.2 § 9.2.2.1: Checks whether an inline run consists entirely of
/// whitespace-only text nodes, in which case it should NOT generate an
/// anonymous IFC wrapper in a BFC mixed-content context.
///
/// This prevents whitespace between block elements from creating empty
/// anonymous blocks that take up vertical space (regression c33e94b0).
///
/// Exception: if the parent (or any ancestor) has `white-space: pre`,
/// `pre-wrap`, or `pre-line`, whitespace IS significant and the wrapper
/// must still be created.
fn is_whitespace_only_inline_run(
    styled_dom: &StyledDom,
    inline_run: &[(usize, NodeId)],
    parent_dom_id: NodeId,
) -> bool {
    use azul_css::props::style::text::StyleWhiteSpace;

    if inline_run.is_empty() {
        return true;
    }

    // Check if the parent preserves whitespace
    let parent_state = &styled_dom.styled_nodes.as_container()[parent_dom_id].styled_node_state;
    let white_space = match get_white_space_property(styled_dom, parent_dom_id, parent_state) {
        MultiValue::Exact(ws) => Some(ws),
        _ => None,
    };

    // If white-space preserves whitespace, don't strip
    if matches!(
        white_space,
        Some(StyleWhiteSpace::Pre | StyleWhiteSpace::PreWrap | StyleWhiteSpace::PreLine)
    ) {
        return false;
    }

    // Check that every node in the run is a whitespace-only text node
    let binding = styled_dom.node_data.as_container();
    for &(_, dom_id) in inline_run {
        if let Some(data) = binding.get(dom_id) {
            match data.get_node_type() {
                NodeType::Text(text) => {
                    let s = text.as_str();
                    if !s
                        .chars()
                        .all(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C'))
                    {
                        return false; // Non-whitespace text → must create wrapper
                    }
                }
                _ => {
                    return false; // Non-text inline element → must create wrapper
                }
            }
        }
    }

    true // All nodes are whitespace-only text
}

// ==== TABLES: anonymous table objects (CSS 2.2 17.2.1) ====

/// A table-structural parent, as CSS 2.2 17.2.1 sorts its children: the
/// kind of box it takes as a child, everything else being wrapped in
/// anonymous table boxes ([`reconcile_table_children`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TableParent {
    /// `table` / `inline-table`: row groups, rows, columns, column groups
    /// and captions.
    Table,
    /// `table-row-group` / `-header-group` / `-footer-group`: rows.
    RowGroup,
    /// `table-row`: cells.
    Row,
}

impl TableParent {
    const fn of(display: LayoutDisplay) -> Option<Self> {
        match display {
            LayoutDisplay::Table | LayoutDisplay::InlineTable => Some(Self::Table),
            LayoutDisplay::TableRowGroup
            | LayoutDisplay::TableHeaderGroup
            | LayoutDisplay::TableFooterGroup => Some(Self::RowGroup),
            LayoutDisplay::TableRow => Some(Self::Row),
            _ => None,
        }
    }

    /// Is a child of this display one of the boxes this parent takes?
    fn takes(self, child: LayoutDisplay) -> bool {
        match self {
            Self::Table => crate::solver3::layout_tree::is_proper_table_child(child),
            Self::RowGroup => child == LayoutDisplay::TableRow,
            Self::Row => child == LayoutDisplay::TableCell,
        }
    }
}

/// The pairing of a rebuilt DOM's nodes with those of the DOM the cached tree
/// was laid out from: the DOM diff's (`azul_core::diff::reconcile_dom`), the
/// one every other piece of window state is remapped with.
///
/// A rebuilt DOM numbers its nodes anew: a node inserted early moves every
/// later one on by one. Paired by their raw ids, each box after the insertion
/// met its next sibling of the old tree, and a `Dom::with_css` style is
/// matched by selector and leaves the node's own data empty: the fingerprint
/// saw no change, and the box was cloned with its sibling's borders.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DomPairing {
    now_of_old: BTreeMap<NodeId, NodeId>,
    old_of_now: BTreeMap<NodeId, NodeId>,
}

impl DomPairing {
    /// From the diff's old -> new moves.
    #[must_use]
    pub fn from_moves(moves: &BTreeMap<NodeId, NodeId>) -> Self {
        Self {
            now_of_old: moves.clone(),
            old_of_now: moves.iter().map(|(old, now)| (*now, *old)).collect(),
        }
    }

    /// This pairing followed by a later rebuild's `moves`, for a DOM rebuilt
    /// twice before it is laid out: the cached tree's ids in the latest DOM.
    #[must_use]
    pub fn then(&self, moves: &BTreeMap<NodeId, NodeId>) -> Self {
        let through: BTreeMap<NodeId, NodeId> = self
            .now_of_old
            .iter()
            .filter_map(|(old, mid)| moves.get(mid).map(|now| (*old, *now)))
            .collect();
        Self::from_moves(&through)
    }

    /// Where a node of the old DOM is in the new one; `None` once it is gone.
    #[must_use]
    pub fn now_of(&self, old: NodeId) -> Option<NodeId> {
        self.now_of_old.get(&old).copied()
    }

    /// Does every node that stayed keep its id (nothing was inserted or
    /// removed before it)?
    #[must_use]
    pub fn keeps_every_id(&self) -> bool {
        self.now_of_old.iter().all(|(old, now)| old == now)
    }
}

/// What the DOM diff before a pass tells its reconcile.
#[derive(Debug, Clone, Copy, Default)]
struct DomDiff<'a> {
    /// Per new `NodeId`: the node and its ancestors are unchanged
    /// (`LayoutCache::dom_diff_clean`). `None`: no diff, every node is
    /// fingerprinted.
    clean: Option<&'a [bool]>,
    /// The old DOM's nodes in the new one (`LayoutCache::dom_pairing`).
    /// `None`: the DOM is the one laid out before, its ids unchanged.
    pairing: Option<&'a DomPairing>,
}

impl DomDiff<'_> {
    /// An old node's id in the DOM laid out now; `None` once it is gone.
    fn now(self, old: Option<NodeId>) -> Option<NodeId> {
        match self.pairing {
            Some(pairing) => old.and_then(|old| pairing.now_of_old.get(&old).copied()),
            None => old,
        }
    }

    /// Is the old node the node `now` under the same id? A node a rebuild
    /// renumbered is still that node, but what was laid out for it - its
    /// inline items, its run's content - names the nodes by their old ids,
    /// so it is laid out anew rather than carried over.
    fn keeps(self, old: Option<NodeId>, now: NodeId) -> bool {
        old == Some(now) && self.now(old) == Some(now)
    }

    /// A node's id in the DOM the cached tree was laid out from; `None` for
    /// a node new to it.
    fn before(self, now: NodeId) -> Option<NodeId> {
        match self.pairing {
            Some(pairing) => pairing.old_of_now.get(&now).copied(),
            None => Some(now),
        }
    }
}

/// The old layout node a child of a reconciled parent is matched with: the
/// parent's direct old child of the same DOM node, or - for a child that sat
/// in a box the parent's layout built around it (an anonymous block holding
/// an inline run, an anonymous table box) - that DOM node's first layout
/// node anywhere in the old tree.
///
/// The ONE lookup for such children. The run that ENDS a box after a block
/// used the direct-children map alone and never found its children (they
/// are in the anonymous block, not under the parent): they were rebuilt
/// fresh by every reconcile, and every relayout re-laid out their ancestors
/// up to the root - `AzWidgets`' form column, which ends with its "Send the
/// raw form" button, on every switch-knob frame.
fn old_layout_index_of(
    old_children_by_dom: &BTreeMap<NodeId, usize>,
    old_tree: Option<&LayoutTree>,
    diff: DomDiff<'_>,
    dom_id: NodeId,
) -> Option<usize> {
    old_children_by_dom.get(&dom_id).copied().or_else(|| {
        let before = diff.before(dom_id)?;
        old_tree
            .and_then(|t| t.dom_to_layout.get(&before))
            .and_then(|v| v.first().copied().map(LayoutNodeId::index))
    })
}

/// Reconcile the DOM child `child_dom_id` as a child of the layout node
/// `parent_idx` (its old layout node found by DOM id anywhere in the old
/// tree: an anonymous box above it has no DOM id to be matched by) and
/// record its subtree hash.
#[allow(clippy::too_many_arguments)] // reconcile_recursive's own state, passed through
fn reconcile_child_under(
    styled_dom: &StyledDom,
    child_dom_id: NodeId,
    parent_idx: usize,
    old_children_by_dom: &BTreeMap<NodeId, usize>,
    old_tree: Option<&LayoutTree>,
    new_tree_builder: &mut LayoutTreeBuilder,
    recon: &mut ReconciliationResult,
    debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
    ancestor: InheritedChange,
    diff: DomDiff<'_>,
    new_child_hashes: &mut Vec<u64>,
    text_styles: &mut TextStyleReader<'_>,
) -> Result<usize> {
    let old_child_idx = old_layout_index_of(old_children_by_dom, old_tree, diff, child_dom_id);
    let child_idx = reconcile_recursive(
        styled_dom,
        child_dom_id,
        old_child_idx,
        Some(parent_idx),
        old_tree,
        new_tree_builder,
        recon,
        debug_messages,
        ancestor,
        diff,
        text_styles,
    )?;
    if let Some(child_node) = new_tree_builder.get(child_idx) {
        new_child_hashes.push(child_node.subtree_hash.0);
    }
    Ok(child_idx)
}

/// The children of a table-structural parent (`parent_idx`, DOM node
/// `parent_dom_id`) that are not all of the kind it takes, with the
/// anonymous table boxes CSS 2.2 17.2.1 rule 2 puts around the others:
///
/// - a run of consecutive children a table or row group does not take goes into an anonymous
///   `table-row`;
/// - inside a row (the real one or that anonymous one) a run of consecutive non-cells goes into
///   an anonymous `table-cell`, a block container (its inline runs in anonymous inline wrappers,
///   whitespace-only ones dropped, like any block container's).
///
/// Built by the reconciler only, the layout's tree builder, these were
/// missing: a `display: block` `<td>` in a row (the mailgun "container")
/// was a direct child of the row, the grid skipped it as no cell, and its
/// whole subtree had no box.
#[allow(clippy::too_many_arguments)] // reconcile_recursive's own state, passed through
fn reconcile_table_children(
    parent: TableParent,
    children: &[NodeId],
    styled_dom: &StyledDom,
    parent_dom_id: NodeId,
    parent_idx: usize,
    old_children_by_dom: &BTreeMap<NodeId, usize>,
    old_tree: Option<&LayoutTree>,
    new_tree_builder: &mut LayoutTreeBuilder,
    recon: &mut ReconciliationResult,
    debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
    ancestor: InheritedChange,
    diff: DomDiff<'_>,
    new_child_hashes: &mut Vec<u64>,
    text_styles: &mut TextStyleReader<'_>,
) -> Result<()> {
    let display_of = |id: NodeId| get_display_type(styled_dom, id);
    let mut i = 0;
    while i < children.len() {
        if parent.takes(display_of(children[i])) {
            reconcile_child_under(
                styled_dom,
                children[i],
                parent_idx,
                old_children_by_dom,
                old_tree,
                new_tree_builder,
                recon,
                debug_messages,
                ancestor,
                diff,
                new_child_hashes,
                text_styles,
            )?;
            i += 1;
            continue;
        }
        let run_start = i;
        while i < children.len() && !parent.takes(display_of(children[i])) {
            i += 1;
        }
        let run = &children[run_start..i];
        let row_idx = match parent {
            TableParent::Row => parent_idx,
            TableParent::Table | TableParent::RowGroup => new_tree_builder.create_anonymous_node(
                parent_idx,
                AnonymousBoxType::TableRow,
                FormattingContext::TableRow,
            ),
        };
        let mut j = 0;
        while j < run.len() {
            if display_of(run[j]) == LayoutDisplay::TableCell {
                reconcile_child_under(
                    styled_dom,
                    run[j],
                    row_idx,
                    old_children_by_dom,
                    old_tree,
                    new_tree_builder,
                    recon,
                    debug_messages,
                    ancestor,
                    diff,
                    new_child_hashes,
                    text_styles,
                )?;
                j += 1;
                continue;
            }
            let cell_start = j;
            while j < run.len() && display_of(run[j]) != LayoutDisplay::TableCell {
                j += 1;
            }
            let cell_idx = new_tree_builder.create_anonymous_node(
                row_idx,
                AnonymousBoxType::TableCell,
                FormattingContext::TableCell,
            );
            // The anonymous cell is a block container: its block-level
            // children as they are, each run of inline-level ones in an
            // anonymous inline wrapper (none for collapsible whitespace).
            // An inline holding a block is split around it (CSS 2.2 s9.2.1.1).
            let split_content = super::layout_tree::split_inlines_around_blocks(
                styled_dom,
                run[cell_start..j].to_vec(),
            );
            let content = &split_content[..];
            let block_level = in_flow_block_level_mask(styled_dom, content);
            let mut k = 0;
            while k < content.len() {
                if block_level[k] {
                    reconcile_child_under(
                        styled_dom,
                        content[k],
                        cell_idx,
                        old_children_by_dom,
                        old_tree,
                        new_tree_builder,
                        recon,
                        debug_messages,
                        ancestor,
                        diff,
                        new_child_hashes,
                        text_styles,
                    )?;
                    k += 1;
                    continue;
                }
                let inline_start = k;
                while k < content.len() && !block_level[k] {
                    k += 1;
                }
                let inline_run: Vec<(usize, NodeId)> =
                    (inline_start..k).map(|n| (n, content[n])).collect();
                if is_whitespace_only_inline_run(styled_dom, &inline_run, parent_dom_id) {
                    continue;
                }
                let wrapper_idx = new_tree_builder.create_anonymous_node(
                    cell_idx,
                    AnonymousBoxType::InlineWrapper,
                    FormattingContext::Inline,
                );
                for &(_, inline_dom_id) in &inline_run {
                    reconcile_child_under(
                        styled_dom,
                        inline_dom_id,
                        wrapper_idx,
                        old_children_by_dom,
                        old_tree,
                        new_tree_builder,
                        recon,
                        debug_messages,
                        ancestor,
                        diff,
                        new_child_hashes,
                        text_styles,
                    )?;
                }
            }
        }
    }
    Ok(())
}

/// How many children of old parents [`try_reuse_anon_wrapper`] looked at on this
/// thread to list their anonymous inline wrappers: each parent's children once,
/// not once per inline run (the size sweep of `audit_tests::a3_solver` reads it).
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static OLD_WRAPPER_CANDIDATES: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// Ordinal-match a freshly created anonymous inline wrapper to the old
/// parent's Nth anon wrapper and, when the run's children are IDENTICAL
/// (same dom ids, same order), carry the warm caches forward.
///
/// Anonymous wrappers have no `dom_node_id`, so ordinary reconciliation
/// cannot see them — every reconcile pass recreated them cold and flipped
/// their parent to `children_are_different = true` UNCONDITIONALLY, which put
/// every paragraph's parent into `intrinsic_dirty` + `layout_roots` on EVERY
/// pass (measured on big.md: 240 intrinsic IFC roots and 112 inline-content
/// re-collections per resize with a bit-identical DOM, ~12 ms). The ordinal
/// IS the identity: wrappers exist only for inline runs, runs are ordered by
/// child position, so the Nth wrapper under a node corresponds to the Nth run
/// - once its run holds the same children. The match is also what hands the
/// wrapper its size cache: `layout_document`'s `cache_map` remap moves an
/// anonymous box's entry only along `carried_indices`, so a wrapper that is
/// not matched starts with an empty one and is laid out anew.
///
/// A matched wrapper IS its old self, as a clean clone is, and carries what a
/// clone carries: the content-derived caches (`inline_content_cache`
/// re-validates itself against the subtree fingerprint, `intrinsic_sizes`
/// with the children verified identical) AND the layout it last produced -
/// its inline layout and the measures kept beside it, used size, offset in
/// its parent, baseline, overflow, scrollbars and escaped margins.
///
/// The layout half used to stay `None`, on the assumption that it
/// "re-derives through the CB-size-keyed caches like any other clean node".
/// It does not: those caches are what let a clean box NOT be laid out again,
/// and a clean box is exactly the one whose wrapper nothing visits. A block
/// page whose box restyled lost the text beside the block in its sibling -
/// the sibling was skipped (its parent only re-stacks it), its wrapper was
/// new and empty, and the display list painted no inline layout for it
/// (the prebuilt azul-doc e2e runner: 3 text runs before, 2 after); a flex
/// item served from its kept measurements skips its wrapper the same way.
/// When the wrapper IS laid out again (a dirty child, a changed width), the
/// carried inline layout is re-validated where it is used: `layout_ifc`
/// reuses it only at the same width and the same content hash.
///
/// "Self-validating" is not the whole story for the collection, and the gap
/// is worth naming: a collection containing an atomic inline child also
/// STANDS FOR that child's layout, because the collection call is what sizes
/// it. The fingerprint cannot see this; it describes content, not whether
/// anything has been laid out. `layout_ifc` therefore re-checks that
/// precondition where it USES the cache (`atomic_inline_children_are_laid_out`),
/// which is the only place that can know - and the same check keeps the
/// carried inline layout honest: by the time `layout_ifc` could reuse it, the
/// atomic children it places are laid out (carried by their own clones, or
/// measured by a fresh collection).
///
/// The wrapper breaks its lines with the styles of its element,
/// `style_dom_id`. When a restyle on or above the element (`subtree.restyled`)
/// moved them (`fc::LineStyle`), the wrapper is not matched: it keeps nothing
/// and is laid out anew, as an element that is an IFC root is built anew
/// (`reconcile_node`). Nor is it under an element whose subtree is built
/// fresh (`subtree.rebuilt`).
///
/// Returns whether the wrapper matched; the caller folds `!matched` into
/// `children_are_different` instead of flipping it unconditionally. A DIRTY
/// child inside a matched run still invalidates through that child's own
/// `mark_dirty` propagation — matching the wrapper never masks content edits.
/// A match is recorded in `recon.carried_indices`.
fn try_reuse_anon_wrapper(
    old_tree: Option<&LayoutTree>,
    diff: DomDiff<'_>,
    old_parent_idx: Option<usize>,
    anon_ordinal: usize,
    inline_run: &[(usize, NodeId)],
    new_tree_builder: &mut LayoutTreeBuilder,
    anon_idx: usize,
    recon: &mut ReconciliationResult,
    styled_dom: &StyledDom,
    style_dom_id: NodeId,
    subtree: InheritedChange,
    text_styles: &mut TextStyleReader<'_>,
    // The old parent's anonymous inline wrappers in child order, listed by
    // the first run that asks and kept for the parent's later runs.
    old_wrappers: &mut Option<Vec<usize>>,
) -> bool {
    let (Some(t), Some(op)) = (old_tree, old_parent_idx) else {
        return false;
    };
    // Its run is built fresh: what the old block laid out is not that run.
    if subtree.rebuilt {
        return false;
    }
    // Children live on the TREE (hot/warm/cold split), not the node struct.
    // The wrappers are listed once per parent: counted off again from the
    // parent's first child for every run (`.filter(..).nth(anon_ordinal)`), a
    // block of r inline runs between its blocks looked at r * children / 2
    // children.
    let wrappers = old_wrappers.get_or_insert_with(|| {
        t.children(op)
            .iter()
            .copied()
            .filter(|&c| {
                #[cfg(test)]
                OLD_WRAPPER_CANDIDATES.with(|n| n.set(n.get() + 1));
                t.cold(LayoutNodeId::new(c)).is_some_and(|cold| {
                    cold.anonymous_type == Some(AnonymousBoxType::InlineWrapper)
                })
            })
            .collect()
    });
    let Some(old_anon) = wrappers.get(anon_ordinal).copied() else {
        return false;
    };
    let old_anon_children = t.children(old_anon);
    if old_anon_children.len() != inline_run.len() {
        return false;
    }
    let ids_match = old_anon_children
        .iter()
        .zip(inline_run.iter())
        .all(|(&oc, &(_, nid))| {
            diff.keeps(t.get(LayoutNodeId::new(oc)).and_then(|n| n.dom_node_id), nid)
        });
    if !ids_match {
        return false;
    }
    let laid_out_with = t
        .cold(LayoutNodeId::new(old_anon))
        .and_then(|cold| cold.line_style.clone());
    if subtree.restyled
        && line_style_moved(
            laid_out_with.as_deref(),
            styled_dom,
            style_dom_id,
            text_styles,
        )
    {
        // Unmatched, it is handed no cache and measured and laid out anew.
        return false;
    }
    if let Some(new_node) = new_tree_builder.get_mut(anon_idx) {
        hand_layout_over(t, old_anon, new_node);
        // The styles that inline layout was broken with.
        new_node.line_style = laid_out_with;
    }
    recon.carried_indices.insert(old_anon, anon_idx);
    true
}

/// Gives `new_node`, a box this reconcile made, what the last layout left in the box `old_index` that it stands for:
/// its size, its lines, its place in its parent.
fn hand_layout_over(old_tree: &LayoutTree, old_index: usize, new_node: &mut LayoutNode) {
    let Some(old_warm) = old_tree.warm(LayoutNodeId::new(old_index)) else {
        return;
    };
    // Carried unconditionally: `layout_ifc` re-checks the cache's OTHER
    // precondition (that the atomic inline children it stands for are laid
    // out in this tree) at the point of use, and re-collects if they are
    // not. See `atomic_inline_children_are_laid_out` in `fc.rs`.
    new_node
        .inline_content_cache
        .clone_from(&old_warm.inline_content_cache);
    new_node.intrinsic_sizes = old_warm.intrinsic_sizes;
    // The layout it last produced.
    new_node.used_size = old_tree
        .get(LayoutNodeId::new(old_index))
        .and_then(|h| h.used_size);
    new_node
        .inline_layout_result
        .clone_from(&old_warm.inline_layout_result);
    new_node
        .inline_measure_layouts
        .clone_from(&old_warm.inline_measure_layouts);
    new_node.baseline = old_warm.baseline;
    new_node.relative_position = old_warm.relative_position;
    new_node.overflow_content_size = old_warm.overflow_content_size;
    new_node.scrollbar_info = old_warm.scrollbar_info;
    new_node.escaped_top_margin = old_warm.escaped_top_margin;
    new_node.escaped_bottom_margin = old_warm.escaped_bottom_margin;
}

/// Whether the list item `new_item`, which holds what it held before, can stay as it was laid out. If so, the marker
/// box that this reconcile made for it gets the layout of the old one.
///
/// The bullet of an item is painted with the item's first line. An item without a line of its own (it is empty, or it
/// starts with a flex row) has its bullet laid out as a box of its own, and every reconcile makes that box anew.
/// Example: a list with such an item and a heading below it. The heading gets another text, the item is not laid out
/// again, and its bullet was gone.
///
/// The answer is `false`, and the item is laid out again, when the marker may look different now: it shows a number
/// ("2." is "3." when an item before it appears), a style above it moved, or it was turned off.
#[inline(never)]
fn unchanged_item_keeps_its_marker(
    styled_dom: &StyledDom,
    new_dom_id: NodeId,
    old_tree: Option<&LayoutTree>,
    old_item: Option<usize>,
    new_tree_builder: &mut LayoutTreeBuilder,
    new_item: usize,
    restyled: bool,
    recon: &mut ReconciliationResult,
) -> bool {
    let (Some(old_tree), Some(old_item)) = (old_tree, old_item) else {
        return true;
    };
    let old_marker = old_tree.children(old_item).iter().copied().find(|&child| {
        fc::is_marker_box(old_tree, child)
            && old_tree
                .warm(LayoutNodeId::new(child))
                .is_some_and(|marker| marker.inline_layout_result.is_some())
    });
    // No list item, or its marker is part of a line.
    let Some(old_marker) = old_marker else {
        return true;
    };
    if restyled || fc::marker_shows_a_number(styled_dom, new_dom_id) {
        return false;
    }
    let new_marker = new_tree_builder.get(new_item).and_then(|item| {
        item.children.iter().copied().find(|&child| {
            new_tree_builder
                .get(child)
                .is_some_and(|c| c.pseudo_element == Some(super::layout_tree::PseudoElement::Marker))
        })
    });
    let Some(new_marker) = new_marker else {
        return false;
    };
    let Some(marker) = new_tree_builder.get_mut(new_marker) else {
        return false;
    };
    hand_layout_over(old_tree, old_marker, marker);
    recon.carried_indices.insert(old_marker, new_marker);
    true
}

/// Recursively traverses the new DOM and old tree, building a new tree and marking dirty nodes.
#[allow(clippy::cast_possible_truncation)] // bounded graphics/coord/counter/fixed-point cast
#[allow(clippy::too_many_lines, clippy::cognitive_complexity)] // large but cohesive: single-purpose layout/render/parse routine (one branch per case)
/// # Errors
///
/// Returns a `LayoutError` if recursive reconciliation fails.
pub fn reconcile_recursive(
    styled_dom: &StyledDom,
    new_dom_id: NodeId,
    old_tree_idx: Option<usize>,
    new_parent_idx: Option<usize>,
    old_tree: Option<&LayoutTree>,
    new_tree_builder: &mut LayoutTreeBuilder,
    recon: &mut ReconciliationResult,
    debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
    ancestor: InheritedChange,
    // What the DOM diff before the pass knows (see `DomDiff`).
    diff: DomDiff<'_>,
    text_styles: &mut TextStyleReader<'_>,
) -> Result<usize> {
    let ReconciledNode {
        new_node_idx,
        subtree,
        new_fingerprint,
        dirty_flag,
        new_children_dom_ids,
        old_children_indices,
        old_children_by_dom,
        mut children_are_different,
        mut new_child_hashes,
    } = reconcile_node(
        styled_dom,
        new_dom_id,
        old_tree_idx,
        new_parent_idx,
        old_tree,
        new_tree_builder,
        recon,
        debug_messages,
        ancestor,
        diff,
        text_styles,
    )?;

    // +spec:display-property:42f9c0 - anonymous block boxes wrap inline runs when block container
    // has mixed block/inline children CSS 2.2 Section 9.2.1.1: Anonymous Block Boxes
    // When a block container has mixed block/inline children, we must:
    // 1. Wrap consecutive inline children in anonymous block boxes
    // 2. Leave block-level children as direct children

    // Only IN-FLOW block-level children split the inline content: an
    // absolutely positioned block goes with the inline run around it (the
    // fresh tree's rule, `in_flow_block_level_mask`).
    let block_level = in_flow_block_level_mask(styled_dom, &new_children_dom_ids);
    // A region holds block-level boxes only (the fresh tree's rule,
    // `process_block_children`).
    let has_block_child = block_level.iter().any(|&b| b)
        || crate::solver3::regions::is_region(styled_dom, new_dom_id);

    // CSS Flexbox §4 / Grid §6: every in-flow child of a flex/grid container
    // becomes a (blockified) flex/grid item. Anonymous-block wrapping of inline
    // runs is a BLOCK-container concept and must NOT apply here — otherwise an
    // inline-level child (e.g. an <img> with flex-grow, default display
    // inline-block) gets wrapped in an anonymous IFC block, so it's no longer a
    // direct flex item and its flex-grow is ignored (laid out 300×0). Processing
    // each child directly lets `blockify_node_display` (in create_node_from_dom)
    // see the flex/grid parent and blockify the child into a real flex item.
    let parent_is_flex_or_grid = matches!(
        get_display_type(styled_dom, new_dom_id),
        LayoutDisplay::Flex
            | LayoutDisplay::InlineFlex
            | LayoutDisplay::Grid
            | LayoutDisplay::InlineGrid
    );

    // CSS 2.2 17.2.1 rule 2: a table, row group or row with a child that is
    // not of the kind it takes gets anonymous table boxes around such
    // children - a block `<td>` in a row, a cell straight under a table.
    let table_fixup = TableParent::of(get_display_type(styled_dom, new_dom_id)).filter(|parent| {
        new_children_dom_ids
            .iter()
            .any(|&id| !parent.takes(get_display_type(styled_dom, id)))
    });

    if let Some(parent) = table_fixup {
        reconcile_table_children(
            parent,
            &new_children_dom_ids,
            styled_dom,
            new_dom_id,
            new_node_idx,
            &old_children_by_dom,
            old_tree,
            new_tree_builder,
            recon,
            debug_messages,
            subtree,
            diff,
            &mut new_child_hashes,
            text_styles,
        )?;
        // The anonymous boxes are made anew on every pass (they have no DOM
        // id to be matched by): the parent's layout is redone.
        children_are_different = true;
    } else if !has_block_child || parent_is_flex_or_grid {
        // All children are inline (block container) OR the parent is a flex/grid
        // container (all children are direct items) — no anonymous boxes needed.
        // Process each child directly.
        for (i, &new_child_dom_id) in new_children_dom_ids.iter().enumerate() {
            // css-flexbox-1 section 4 / css-grid-1 section 6: an anonymous
            // flex/grid item that contains only white space is not rendered.
            // Without this, every newline between a grid container's <div>
            // children became a real grid item and consumed an auto-placement
            // cell (grid-minmax-fr-001 rendered 0-height phantom items and
            // pushed real items into implicit rows).
            if parent_is_flex_or_grid
                && super::layout_tree::is_whitespace_only_text(styled_dom, new_child_dom_id)
            {
                continue;
            }
            // DOM-ID match rather than positional — tree builder
            // may have dropped some DOM children (whitespace text
            // nodes) so positional drift mis-aligns the cache.
            // DOM-id match only: positional fallback would align
            // anonymous wrappers against real DOM nodes and trigger
            // spurious fingerprint mismatches (see fp_diff dump).
            let old_child_idx = old_children_by_dom.get(&new_child_dom_id).copied();

            let reconciled_child_idx = reconcile_recursive(
                styled_dom,
                new_child_dom_id,
                old_child_idx,
                Some(new_node_idx),
                old_tree,
                new_tree_builder,
                recon,
                debug_messages,
                subtree,
                diff,
                text_styles,
            )?;
            if let Some(child_node) = new_tree_builder.get(reconciled_child_idx) {
                new_child_hashes.push(child_node.subtree_hash.0);
            }

            if old_tree.and_then(|t| {
                t.cold(LayoutNodeId::new(old_child_idx?))
                    .map(|n| n.subtree_hash)
            }) != new_tree_builder
                .get(reconciled_child_idx)
                .map(|n| n.subtree_hash)
            {
                children_are_different = true;
            }
        }
    } else {
        // Mixed content: block and inline children
        // We must create anonymous block boxes around consecutive inline runs

        if let Some(msgs) = debug_messages.as_mut() {
            msgs.push(LayoutDebugMessage::info(format!(
                "[reconcile_recursive] Mixed content in node {}: creating anonymous IFC wrappers",
                new_dom_id.index()
            )));
        }

        let mut inline_run: Vec<(usize, NodeId)> = Vec::new(); // (dom_child_index, dom_id)
                                                               // Which inline run (== which
                                                               // anon-wrapper ordinal) we're on —
                                                               // the
                                                               // identity try_reuse_anon_wrapper
                                                               // matches against the old tree.
        let mut anon_ordinal: usize = 0;
        // The old parent's anonymous inline wrappers, listed by the first
        // run that asks for one (`try_reuse_anon_wrapper`).
        let mut old_wrappers: Option<Vec<usize>> = None;

        for (i, &new_child_dom_id) in new_children_dom_ids.iter().enumerate() {
            if block_level[i] {
                // End current inline run if any
                if !inline_run.is_empty() {
                    // CSS 2.2 § 9.2.2.1: If the inline run consists entirely of
                    // whitespace-only text nodes (and white-space doesn't preserve it),
                    // skip creating the anonymous IFC wrapper. This prevents inter-block
                    // whitespace from creating empty blocks that take up vertical space.
                    // +spec:display-property:bef3fc - anonymous blocks of only collapsible
                    // whitespace removed from rendering tree
                    if is_whitespace_only_inline_run(styled_dom, &inline_run, new_dom_id) {
                        if let Some(msgs) = debug_messages.as_mut() {
                            msgs.push(LayoutDebugMessage::info(format!(
                                "[reconcile_recursive] Skipping whitespace-only inline run ({} \
                                 nodes) between blocks in node {}",
                                inline_run.len(),
                                new_dom_id.index()
                            )));
                        }
                        inline_run.clear();
                    } else {
                        // Create anonymous IFC wrapper for the inline run
                        // This wrapper establishes an Inline Formatting Context
                        let anon_idx = new_tree_builder.create_anonymous_node(
                            new_node_idx,
                            AnonymousBoxType::InlineWrapper,
                            FormattingContext::Inline, // IFC for inline content
                        );
                        let anon_reused = try_reuse_anon_wrapper(
                            old_tree,
                            diff,
                            old_tree_idx,
                            anon_ordinal,
                            &inline_run,
                            new_tree_builder,
                            anon_idx,
                            recon,
                            styled_dom,
                            new_dom_id,
                            subtree,
                            text_styles,
                            &mut old_wrappers,
                        );
                        anon_ordinal += 1;

                        if let Some(msgs) = debug_messages.as_mut() {
                            msgs.push(LayoutDebugMessage::info(format!(
                                "[reconcile_recursive] Created anonymous IFC wrapper \
                                 (layout_idx={}) for {} inline children: {:?}",
                                anon_idx,
                                inline_run.len(),
                                inline_run
                                    .iter()
                                    .map(|(_, id)| id.index())
                                    .collect::<Vec<_>>()
                            )));
                        }

                        // Process each inline child under the anonymous wrapper
                        #[allow(clippy::iter_with_drain)]
                        // accumulator Vec reused across runs; drain(..) empties it while retaining
                        // the allocation
                        for (pos, inline_dom_id) in inline_run.drain(..) {
                            // Inline children live under the anon wrapper
                            // in the old tree, so the parent's direct
                            // `old_children_by_dom` map won't hit them; the
                            // lookup falls through to the whole old tree.
                            let old_child_idx =
                                old_layout_index_of(&old_children_by_dom, old_tree, diff, inline_dom_id);
                            let reconciled_child_idx = reconcile_recursive(
                                styled_dom,
                                inline_dom_id,
                                old_child_idx,
                                Some(anon_idx), // Parent is the anonymous wrapper
                                old_tree,
                                new_tree_builder,
                                recon,
                                debug_messages,
                                subtree,
                                diff,
                                text_styles,
                            )?;
                            if let Some(child_node) = new_tree_builder.get(reconciled_child_idx) {
                                new_child_hashes.push(child_node.subtree_hash.0);
                            }
                        }

                        // NOTE: We intentionally do NOT unconditionally
                        // mark the anonymous wrapper as intrinsic_dirty
                        // here. If any of the inline children are
                        // themselves dirty, their own `mark_dirty` call
                        // propagates upward through this wrapper, so
                        // wrappers whose content is unchanged keep their
                        // cached layout. `children_are_different` flips the
                        // parent to layout-dirty ONLY when the wrapper is
                        // genuinely new / its run changed — the previous
                        // unconditional `= true` here re-dirtied every
                        // paragraph's parent on every reconcile (see
                        // try_reuse_anon_wrapper).
                        if !anon_reused {
                            if recon.trace {
                                eprintln!(
                                    "[recon] mid-loop wrapper ord {} NOT reused (run len {})",
                                    anon_ordinal - 1,
                                    inline_run.len()
                                );
                            }
                            children_are_different = true;
                        }
                    } // end else (non-whitespace run)
                }

                // Process block-level child directly under parent
                // A child the DOM-keyed map misses is paired by its place
                // when the DOM is the one laid out before (the layout tree
                // drops and wraps DOM children). In a rebuilt DOM the diff
                // names each child's old node, and a child it names none of
                // is new: its place belongs to another node.
                let old_child_idx = old_children_by_dom
                    .get(&new_child_dom_id)
                    .copied()
                    .or_else(|| match diff.pairing {
                        Some(_) => old_layout_index_of(
                            &old_children_by_dom,
                            old_tree,
                            diff,
                            new_child_dom_id,
                        ),
                        None => old_children_indices.get(i).copied(),
                    });
                let reconciled_child_idx = reconcile_recursive(
                    styled_dom,
                    new_child_dom_id,
                    old_child_idx,
                    Some(new_node_idx),
                    old_tree,
                    new_tree_builder,
                    recon,
                    debug_messages,
                    subtree,
                    diff,
                    text_styles,
                )?;
                if let Some(child_node) = new_tree_builder.get(reconciled_child_idx) {
                    new_child_hashes.push(child_node.subtree_hash.0);
                }

                if old_tree.and_then(|t| {
                    t.cold(LayoutNodeId::new(old_child_idx?))
                        .map(|n| n.subtree_hash)
                }) != new_tree_builder
                    .get(reconciled_child_idx)
                    .map(|n| n.subtree_hash)
                {
                    if recon.trace {
                        eprintln!(
                            "[recon] block child dom {:?} under parent dom {:?} hash MISMATCH \
                             warm_pass={} old_idx={:?} (old {:?} vs new {:?})",
                            new_child_dom_id.index(),
                            new_dom_id.index(),
                            old_tree.is_some(),
                            old_child_idx,
                            old_tree.and_then(|t| t
                                .cold(LayoutNodeId::new(old_child_idx.unwrap_or(usize::MAX)))
                                .map(|n| n.subtree_hash)),
                            new_tree_builder
                                .get(reconciled_child_idx)
                                .map(|n| n.subtree_hash),
                        );
                    }
                    children_are_different = true;
                }
            } else {
                // Inline-level child - add to current run
                inline_run.push((i, new_child_dom_id));
            }
        }

        // Process any remaining inline run at the end
        if !inline_run.is_empty() {
            // CSS 2.2 § 9.2.2.1: Skip whitespace-only trailing inline runs
            if is_whitespace_only_inline_run(styled_dom, &inline_run, new_dom_id) {
                if let Some(msgs) = debug_messages.as_mut() {
                    msgs.push(LayoutDebugMessage::info(format!(
                        "[reconcile_recursive] Skipping trailing whitespace-only inline run ({} \
                         nodes) in node {}",
                        inline_run.len(),
                        new_dom_id.index()
                    )));
                }
                // Don't create a wrapper — just drop the run
            } else {
                let anon_idx = new_tree_builder.create_anonymous_node(
                    new_node_idx,
                    AnonymousBoxType::InlineWrapper,
                    FormattingContext::Inline, // IFC for inline content
                );
                let anon_reused = try_reuse_anon_wrapper(
                    old_tree,
                    diff,
                    old_tree_idx,
                    anon_ordinal,
                    &inline_run,
                    new_tree_builder,
                    anon_idx,
                    recon,
                    styled_dom,
                    new_dom_id,
                    subtree,
                    text_styles,
                    &mut old_wrappers,
                );
                anon_ordinal += 1;

                if let Some(msgs) = debug_messages.as_mut() {
                    msgs.push(LayoutDebugMessage::info(format!(
                        "[reconcile_recursive] Created trailing anonymous IFC wrapper \
                         (layout_idx={}) for {} inline children: {:?}",
                        anon_idx,
                        inline_run.len(),
                        inline_run
                            .iter()
                            .map(|(_, id)| id.index())
                            .collect::<Vec<_>>()
                    )));
                }

                #[allow(clippy::iter_with_drain)]
                // accumulator Vec reused across runs; drain(..) empties it while retaining the
                // allocation
                for (pos, inline_dom_id) in inline_run.drain(..) {
                    // In the anonymous block, not under the parent: the same
                    // lookup as the runs before a block (`old_layout_index_of`).
                    let old_child_idx =
                        old_layout_index_of(&old_children_by_dom, old_tree, diff, inline_dom_id);
                    let reconciled_child_idx = reconcile_recursive(
                        styled_dom,
                        inline_dom_id,
                        old_child_idx,
                        Some(anon_idx),
                        old_tree,
                        new_tree_builder,
                        recon,
                        debug_messages,
                        subtree,
                        diff,
                        text_styles,
                    )?;
                    if let Some(child_node) = new_tree_builder.get(reconciled_child_idx) {
                        new_child_hashes.push(child_node.subtree_hash.0);
                    }
                }

                // See note in main mixed-content branch: rely on
                // children's own mark_dirty to propagate upward rather
                // than invalidating the whole wrapper each reconcile.
                if !anon_reused {
                    if recon.trace {
                        eprintln!(
                            "[recon] trailing wrapper ord {} NOT reused",
                            anon_ordinal - 1
                        );
                    }
                    children_are_different = true;
                }
            } // end else (non-whitespace trailing run)
        }
    }

    if dirty_flag < DirtyFlag::Layout && !children_are_different {
        children_are_different = !unchanged_item_keeps_its_marker(
            styled_dom,
            new_dom_id,
            old_tree,
            old_tree_idx,
            new_tree_builder,
            new_node_idx,
            subtree.restyled,
            recon,
        );
    }

    classify_reconciled_node(
        new_tree_builder,
        recon,
        new_dom_id,
        new_node_idx,
        new_fingerprint,
        new_child_hashes,
        dirty_flag,
        children_are_different,
    );

    Ok(new_node_idx)
}

/// What moved above a node that its own data does not show: what
/// [`reconcile_recursive`] hands each child down.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InheritedChange {
    /// A style the node may inherit moved: an ancestor's inline CSS, classes,
    /// state or content language
    /// ([`NodeDataFingerprint::may_restyle_descendants`]). The node's text
    /// and line styles are compared with the ones it was laid out with.
    pub restyled: bool,
    /// Something the node reads from an ancestor moved, or a new ancestor
    /// states it ([`NodeDataFingerprint::rebuilds_descendants`]): the node
    /// is built fresh.
    pub rebuilt: bool,
}

/// What [`reconcile_node`] decided about one node before its children are
/// reconciled.
struct ReconciledNode {
    new_node_idx: usize,
    subtree: InheritedChange,
    new_fingerprint: NodeDataFingerprint,
    dirty_flag: DirtyFlag,
    new_children_dom_ids: Vec<NodeId>,
    old_children_indices: Vec<usize>,
    old_children_by_dom: BTreeMap<NodeId, usize>,
    children_are_different: bool,
    new_child_hashes: Vec<u64>,
}

/// How many boxes [`reconcile_node`] kept on this thread because the values of
/// their insets were all that moved (`audit_tests::a3_solver`).
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static INSET_MOVES: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// [`reconcile_recursive`] for the node itself, before its children: its
/// fingerprint against the old tree's and what is dirty, the node built fresh or
/// cloned from the old tree (and its `::marker`), and the children the layout
/// tree will hold, matched by DOM id against the old tree's.
///
/// Out of line, so that none of its locals is on the stack while
/// `reconcile_recursive` recurses into the children: a debug build keeps every
/// local of a function in its frame, and one frame is on the stack per DOM level.
#[inline(never)]
fn reconcile_node(
    styled_dom: &StyledDom,
    new_dom_id: NodeId,
    old_tree_idx: Option<usize>,
    new_parent_idx: Option<usize>,
    old_tree: Option<&LayoutTree>,
    new_tree_builder: &mut LayoutTreeBuilder,
    recon: &mut ReconciliationResult,
    debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
    ancestor: InheritedChange,
    diff: DomDiff<'_>,
    text_styles: &mut TextStyleReader<'_>,
) -> Result<ReconciledNode> {
    let node_data = &styled_dom.node_data.as_container()[new_dom_id];

    let old_cold =
        old_tree.and_then(|t| old_tree_idx.and_then(|idx| t.cold(LayoutNodeId::new(idx))));
    match (
        old_tree.is_some(),
        old_tree_idx.is_some(),
        old_cold.is_some(),
    ) {
        (false, _, _) => drop(crate::probe::Probe::span("recon_old_tree_none")),
        (true, false, _) => drop(crate::probe::Probe::span("recon_old_idx_none")),
        (true, true, false) => drop(crate::probe::Probe::span("recon_cold_none")),
        (true, true, true) => drop(crate::probe::Probe::span("recon_cold_some")),
    }

    // Compute the new multi-field fingerprint instead of a single hash —
    // UNLESS the pre-cascade DOM diff proved this node (and its ancestors)
    // unchanged on both tiers. The diff cannot see runtime STATE
    // (hover/focus applied after produce), so a skip still requires the
    // state hash to match the old fingerprint; content/inline/attr hashing
    // (the expensive part) is what gets skipped.
    let diff_clean_here = diff
        .clean
        .and_then(|c| c.get(new_dom_id.index()))
        .copied()
        .unwrap_or(false);
    // `fingerprint_computed`: computed here, from this DOM node and its state -
    // what `create_node_from_dom` would compute again for a fresh node.
    let (new_fingerprint, fingerprint_computed) = {
        let mut reused: Option<NodeDataFingerprint> = None;
        if diff_clean_here {
            if let Some(old_c) = old_cold {
                let state_hash = NodeDataFingerprint::hash_of_state(
                    styled_dom.styled_nodes.as_container().get(new_dom_id).map(|n| &n.styled_node_state),
                );
                if state_hash == old_c.node_data_fingerprint.state_hash {
                    recon.fingerprint_skips += 1;
                    drop(crate::probe::Probe::span("fingerprint_skipped_by_diff"));
                    reused = Some(old_c.node_data_fingerprint);
                }
            }
        }
        if let Some(fp) = reused {
            (fp, false)
        } else {
            let _p = crate::probe::Probe::span("fingerprint_compute");
            (
                NodeDataFingerprint::compute(
                    node_data,
                    styled_dom
                        .styled_nodes
                        .as_container()
                        .get(new_dom_id)
                        .map(|n| &n.styled_node_state),
                ),
                true,
            )
        }
    };
    // Compare fingerprints to determine what changed (Layout, Paint, or Nothing).
    let dirty_flag = old_cold.map_or_else(
        || {
            drop(crate::probe::Probe::span("fp_new_node"));
            DirtyFlag::Layout // new node → full layout
        },
        |old_c| {
            let change_set = old_c.node_data_fingerprint.diff(&new_fingerprint);
            // The VALUES of the node's insets are all that moved (`left` /
            // `top` / `right` / `bottom`; which of them it declares did not
            // change), and the box is absolutely positioned or fixed, as it
            // was: its insets say where it stands in its containing block and
            // nothing about what is in it. It keeps its box - intrinsic sizes,
            // inline layout, measurements - and is PLACED again:
            // `positioning::position_out_of_flow_elements` solves every such
            // box from the insets the cascade holds now, on every pass that is
            // not clean (its size too, where `left` and `right` or `top` and
            // `bottom` stretch it, and then its interior at that size), and a
            // child of a positioned flex or grid container is placed by its
            // container, which is laid out again because this child's subtree
            // hash moved. A box in flow whose insets moved (`relative`,
            // `sticky`) is built fresh as before.
            let insets_alone = (change_set.bits & azul_core::diff::NodeChangeSet::AFFECTS_LAYOUT)
                == azul_core::diff::NodeChangeSet::INLINE_STYLE_INSETS;
            if insets_alone
                && super::layout_tree::is_out_of_flow_positioned(styled_dom, new_dom_id)
                && old_tree
                    .zip(old_tree_idx)
                    .and_then(|(t, i)| t.warm(LayoutNodeId::new(i)))
                    .is_some_and(|w| {
                        matches!(
                            w.computed_style.position,
                            LayoutPosition::Absolute | LayoutPosition::Fixed
                        )
                    })
            {
                drop(crate::probe::Probe::span("fp_insets_moved"));
                #[cfg(test)]
                INSET_MOVES.with(|n| n.set(n.get() + 1));
                DirtyFlag::Paint
            } else if change_set.needs_layout() {
                drop(crate::probe::Probe::span("fp_needs_layout"));
                DirtyFlag::Layout
            } else if change_set.needs_paint() {
                drop(crate::probe::Probe::span("fp_needs_paint"));
                DirtyFlag::Paint
            } else {
                drop(crate::probe::Probe::span("fp_clean"));
                DirtyFlag::None
            }
        },
    );
    // INHERITANCE. `NodeDataFingerprint` describes ONE node: content,
    // state, inline CSS, classes, callbacks, attributes. Nothing in it
    // mentions the parent - so a child whose own data is untouched compares
    // CLEAN even when the style it INHERITS changed underneath it, and gets
    // cloned complete with the `inline_layout_result` that has the old
    // computed colour shaped into its glyphs. `layout_ifc` is then never
    // re-entered for that node, so the IFC content hash - which DOES
    // include colour - never gets a chance to reject the stale layout, and
    // the display-list builder paints straight out of it.
    //
    // Traced on the ribbon: clicking tab 1 makes tab 0's header
    // Layout-dirty (its classes and inline props both change) but leaves
    // its child text node at DirtyFlag::None, and the deactivated tab's
    // label keeps painting Word-blue #2B579A instead of #444444.
    //
    // A node re-cascades its descendants when the parts of its fingerprint
    // that can change a COMPUTED INHERITED value move: inline CSS (declares
    // them), ids/classes (select the rules that declare them), and the
    // styled state (:hover/:focus/:active variants). The `lang` attribute is
    // inherited too: the content language every line below hyphenates in
    // (`fc::LineStyle`). Content, callbacks and the attributes its own box is
    // laid out from (a cell's span, an SVG text's `x`) are the node's own, so
    // a plain text edit still invalidates only its own node and the
    // incremental-edit path is untouched.
    //
    // The CSS diff of this pass names the nodes whose computed style moved
    // with the fingerprint untouched (another stylesheet, a dynamic
    // selector): such a node is restyled too, and is built fresh below.
    //
    // What the boxes below a node read from it without inheriting it as a
    // style (the legacy `align`, an SVG group's `transform` and stroke, an
    // `<svg>`'s `viewBox`) reaches into layouts and paths no style comparison
    // looks at: when it moves, or a node new to the tree states it, every
    // node below is built fresh.
    let css_relayout_here = recon.css_relayout.contains(&new_dom_id);
    let own_style_changed = css_relayout_here
        || old_cold.is_none_or(|old_c| {
            old_c
                .node_data_fingerprint
                .may_restyle_descendants(&new_fingerprint)
        });
    let subtree = InheritedChange {
        restyled: ancestor.restyled || own_style_changed,
        rebuilt: ancestor.rebuilt
            || old_cold.map_or_else(
                || new_fingerprint.reaches_descendants(),
                |old_c| {
                    old_c
                        .node_data_fingerprint
                        .rebuilds_descendants(&new_fingerprint)
                },
            ),
    };

    // A text node under a restyled ancestor is REBUILT rather than cloned
    // when the style it is laid out with moved: the clone carries the shaped
    // glyphs, so marking it paint-dirty would repaint the old colour rather
    // than re-resolve it. Every other node re-reads its own computed style
    // from the cascade when the display list is built.
    //
    // Whether it moved is read, not assumed: the text's style now
    // (`TextStyleKey`) against the one it was laid out with. A restyle that
    // reaches no text property - a hover on a toolbar, a class flip on a
    // ribbon that only recolours its background - keeps every label's shaped
    // lines (the AzDrive ribbon rebuilt and re-shaped ~120 labels on every
    // hover). A text node without a key yet is rebuilt, and gets one.
    //
    // A node the CSS diff restyled in a layout-affecting way is rebuilt
    // fresh as well (`ReconciliationResult::css_relayout`): its clone would
    // keep the box props, computed style and formatting context of the old
    // cascade, and be re-solved with them.
    // The key read this pass, for a fresh node to keep (a clone keeps its own).
    let mut text_style_now: Option<std::sync::Arc<TextStyleKey>> = None;
    let text_restyled = ancestor.restyled
        && matches!(node_data.get_node_type(), NodeType::Text(_))
        && {
            let now = TextStyleKey::of(
                styled_dom,
                new_dom_id,
                text_styles.styles,
                text_styles.system_style,
                text_styles.viewport,
            );
            match old_cold.and_then(|c| c.text_style.as_ref()) {
                Some(old) if **old == now => {
                    text_style_now = Some(std::sync::Arc::clone(old));
                    false
                }
                _ => {
                    text_style_now = Some(std::sync::Arc::new(now));
                    true
                }
            }
        };
    // An IFC root is built anew, too, when the styles its lines were broken
    // with moved (`fc::LineStyle`). Most of them are inherited: a
    // `word-break` or `text-align` set on an ancestor reaches the root while
    // the root and its text keep their own data, and a kept root would serve
    // its old lines from its size cache.
    let line_restyled = subtree.restyled
        && line_style_moved(
            old_cold.and_then(|c| c.line_style.as_deref()),
            styled_dom,
            new_dom_id,
            text_styles,
        );
    // CSS `zoom` is not inherited, but it multiplies down the tree: a box whose own style did not move has
    // other paddings, borders and margins when an ancestor's zoom did. The clone would keep the old ones, and
    // the first line of a page zoomed from 1 to 1.5 stood where it stood.
    let zoom_moved = subtree.restyled
        && old_cold.is_some_and(|old| {
            let factor = |zoom: f32| if zoom > 0.0 { zoom } else { 1.0 };
            let now = |node| crate::solver3::getters::get_effective_zoom(styled_dom, node);
            let was = &old.unresolved_box_props;
            (factor(was.zoom) - now(new_dom_id)).abs() > f32::EPSILON
                || (factor(was.root_zoom) - now(NodeId::new(0))).abs() > f32::EPSILON
        });
    // Paired with its old node under another id (a rebuild renumbered it):
    // see `DomDiff::keeps`.
    let renumbered = diff.pairing.is_some()
        && old_tree
            .and_then(|t| old_tree_idx.and_then(|i| t.get(LayoutNodeId::new(i))))
            .is_some_and(|old| !diff.keeps(old.dom_node_id, new_dom_id));
    // A box is built as lines or as a stack of blocks, and its own data does not say which: its children do. A row
    // `[words]` that became `[words, block]` was kept as lines: the block stood in the line with them, and a span
    // with words in it was not drawn at all.
    let holds_another_kind = || {
        old_tree
            .zip(old_tree_idx)
            .and_then(|(tree, index)| {
                let index = LayoutNodeId::new(index);
                Some((tree.get(index)?.formatting_context, &tree.warm(index)?.computed_style))
            })
            .is_some_and(|(was, style)| {
                new_tree_builder.holds_another_kind_of_content(styled_dom, new_dom_id, new_parent_idx, was, style)
            })
    };
    let dirty_flag = if css_relayout_here
        || text_restyled
        || line_restyled
        || zoom_moved
        || ancestor.rebuilt
        || renumbered
        || (dirty_flag < DirtyFlag::Layout && holds_another_kind())
    {
        DirtyFlag::Layout
    } else {
        dirty_flag
    };

    let is_dirty = dirty_flag >= DirtyFlag::Paint;

    // M12.7: `|| old_tree.is_none()` — on COLD layout there is no old tree to
    // clone, so we MUST create a fresh node; taking the else-branch would hit
    // `ok_or(InvalidTree)` on a None old_tree. This is both semantically correct
    // AND robust against a mis-lifted `dirty_flag`/Option match (the suspected
    // niche-enum mis-discriminant) wrongly steering cold nodes into the else.
    let new_node_idx = if dirty_flag >= DirtyFlag::Layout || old_tree.is_none() {
        {
            let _ = (0xBB00_0001u32);
        }
        recon.fresh_nodes += 1;
        // The fingerprint computed above goes with the node: the builder
        // computed it a second time for every fresh node (seven hashes over
        // the node's text, inline CSS, classes, callbacks and attributes) -
        // every node of a view rendered again with new label positions. One
        // taken over from the old tree (the diff's skip) is not handed on:
        // the builder computes the node's own, as it always did.
        let idx = new_tree_builder.create_node_from_dom_fingerprinted(
            styled_dom,
            new_dom_id,
            new_parent_idx,
            debug_messages,
            fingerprint_computed.then_some(new_fingerprint),
        );
        recon.fresh_indices.insert(idx);
        if let Some(node) = new_tree_builder.get_mut(idx) {
            node.text_style = text_style_now;
        }
        // Blockify replaced/inline flex-or-grid items (CSS Display 3 §2.7). The
        // full `process_node` build does this; this incremental path called
        // `create_node_from_dom` directly and skipped it, so a flex-item <img>
        // (e.g. the AzulPaint canvas) stayed inline and ignored flex-grow.
        new_tree_builder.blockify_node_display(styled_dom, new_dom_id, idx, new_parent_idx);
        idx
    } else {
        {
            let _ = (0xBB00_0002u32);
        }
        recon.reused_nodes += 1;
        // Paint-only or clean: the old node goes on into the new tree
        // (preserving layout cache). It is read out of the old tree once -
        // a copy of its hot, warm and cold parts, without its child list,
        // which the new tree fills again - and that copy is MOVED into the
        // builder. It was read with its children and then cloned a second
        // time (`clone_node_from_old(&old_full_node, ..)`): every box, map
        // and list of every clean node copied twice per reconcile.
        let old_full_node = old_tree
            .and_then(|t| old_tree_idx.and_then(|idx| t.get_full_node_without_children(idx)))
            .ok_or(LayoutError::InvalidTree)?;
        // The node reuses the OLD node's measurements under the NEW node's
        // identity: `old_tree_idx` may have come from the positional
        // fallback below, in which case `old_dom_node_id` names a
        // different (or, after the DOM shrank, a nonexistent) node.
        let old_dom_node_id = old_full_node.dom_node_id;
        let mut idx =
            new_tree_builder.adopt_node_from_old(old_full_node, new_parent_idx, Some(new_dom_id));
        // A node that became a hit-test target, or stopped being one (a
        // handler, a tab stop, a context menu came or went), is laid out as
        // it was, but the items it keeps hold the hit-test area of what it
        // was: the display list paints it anew (`retargeted`).
        let retargeted = old_cold.is_some_and(|old_c| {
            old_c.node_data_fingerprint.hit_test_target != new_fingerprint.hit_test_target
        });
        if retargeted {
            recon.retargeted.insert(idx);
        }
        // A node painted anew takes the fingerprint it is painted from, and
        // a paint-only change its dirty flag.
        if dirty_flag == DirtyFlag::Paint || retargeted {
            if let Some(cloned) = new_tree_builder.get_mut(idx) {
                cloned.node_data_fingerprint = new_fingerprint;
                if dirty_flag == DirtyFlag::Paint {
                    cloned.dirty_flag = DirtyFlag::Paint;
                }
            }
        }
        if let Some(old_idx) = old_tree_idx {
            recon.carried_indices.insert(old_idx, idx);
        }
        // Paired by POSITION with an old node of another identity (the
        // fallback above): the clone carries that node's measurements, while
        // `layout_document`'s `cache_map` remap hands it the per-node cache -
        // and `final_layout_current` - of its own id. The two must describe
        // the same node for a memoised final layout to be served.
        let paired_by_position = diff.now(old_dom_node_id) != Some(new_dom_id);
        if let Some(cloned) = new_tree_builder.get_mut(idx) {
            // The clone keeps its flex measurements (`clone_node_from_old`) -
            // unless a restyle on it or above it may have moved what it
            // INHERITS (a font size, an `em` padding): no dirty mark reaches a
            // clean descendant of a restyled node, and its measurements would
            // describe the old values. Such a node is laid out again, as every
            // clone was before; so is a node paired by position.
            if subtree.restyled || paired_by_position {
                cloned.taffy_cache.clear();
                cloned.measured_content_sizes = (None, None);
            }
            // A text node names the IFC root it was laid out in by the OLD
            // tree's index. Re-point it at that root's place in this tree (the
            // root is an ancestor, so it was reconciled first); a root that was
            // built fresh is laid out again this pass and re-registers its
            // members, so until then the membership names nothing.
            let old_root = cloned
                .ifc_membership
                .as_ref()
                .map(|m| m.ifc_root_layout_index);
            if let Some(old_root) = old_root {
                match recon.carried_indices.get(&old_root).copied() {
                    Some(new_root) => {
                        if let Some(m) = cloned.ifc_membership.as_mut() {
                            m.ifc_root_layout_index = new_root;
                        }
                    }
                    None => cloned.ifc_membership = None,
                }
            }
        }
        idx
    };

    // reconcile_recursive sees it. 0 = correct (the first node); 64 (matching the
    // build-marker root_idx) = the usize return mis-reads here.
    {
        let _ = (0xAB00_0000u32 | (new_node_idx as u32 & 0xffff));
    }

    // CRITICAL: For list-items, create a ::marker pseudo-element as the first child
    // This must be done after the node is created but before processing children
    // Per CSS Lists Module Level 3, ::marker is generated as the first child of list-items
    {
        use crate::solver3::getters::get_display_property;
        let display = get_display_property(styled_dom, Some(new_dom_id)).exact();

        if matches!(
            display,
            Some(LayoutDisplay::ListItem | LayoutDisplay::InlineBlockListItem)
        ) {
            // Create ::marker pseudo-element for this list-item
            new_tree_builder.create_marker_pseudo_element(styled_dom, new_dom_id, new_node_idx);
        }
    }

    // Reconcile children to check for structural changes and build the new tree structure.
    let mut new_children_dom_ids: Vec<_> = collect_children_dom_ids(styled_dom, new_dom_id);

    // CSS 2.2 §17.2.1: Filter whitespace-only text nodes from table structural elements
    // (table, row-group, row). Without this, the reconciler sees them as "inline" children
    // mixed with block-level <td>/<th>, triggering incorrect anonymous IFC wrapping.
    // The layout tree builder applies the same rule (`table_relevant_children`).
    {
        use super::getters::{get_display_property, MultiValue};
        let parent_display = match get_display_property(styled_dom, Some(new_dom_id)) {
            MultiValue::Exact(d) => d,
            _ => LayoutDisplay::Block,
        };
        // Only whitespace BETWEEN table-internal boxes is irrelevant; beside
        // an inline-level child it is a space of the anonymous cell that
        // wraps them (`reconcile_table_children`).
        new_children_dom_ids = super::layout_tree::table_relevant_children(
            styled_dom,
            parent_display,
            new_children_dom_ids,
        );
        // CSS 2.2 s9.2.1.1: in a block container an inline box that holds a
        // block is split around it - its children take its place (the fresh
        // tree's `process_block_children` does the same). Flex / grid items
        // and table parts are not block containers' children.
        if !matches!(
            parent_display,
            LayoutDisplay::Flex
                | LayoutDisplay::InlineFlex
                | LayoutDisplay::Grid
                | LayoutDisplay::InlineGrid
                | LayoutDisplay::Table
                | LayoutDisplay::InlineTable
                | LayoutDisplay::TableRowGroup
                | LayoutDisplay::TableHeaderGroup
                | LayoutDisplay::TableFooterGroup
                | LayoutDisplay::TableRow
                | LayoutDisplay::TableColumnGroup
                | LayoutDisplay::TableColumn
                | LayoutDisplay::Contents
                | LayoutDisplay::None
        ) {
            new_children_dom_ids =
                super::layout_tree::split_inlines_around_blocks(styled_dom, new_children_dom_ids);
        }
    }

    // Compute both positional and DOM-keyed lookups for the old
    // tree's children. The DOM-keyed map is authoritative for
    // reconciliation (positional drifts every time the layout-tree
    // builder drops a DOM child — whitespace text, display:none,
    // table-structural whitespace — or inserts an anonymous
    // wrapper that isn't in the DOM).
    let old_children_indices: Vec<usize> = old_tree
        .and_then(|t| old_tree_idx.map(|idx| t.children(idx).to_vec()))
        .unwrap_or_default();
    let old_dom_children: Vec<(NodeId, usize)> = old_tree
        .and_then(|t| old_tree_idx.map(|idx| {
            t.children(idx).iter()
                // Pseudo-element nodes (::marker on list items) are
                // layout-SYNTHESIZED children that carry their originating
                // node's dom id without being DOM children. Counting them made
                // every <li> compare old=2 vs new=1 and flip
                // `children_are_different` on every reconcile (360 clean
                // parents re-dirtied per resize on big.md — the whole list
                // content re-measured each pass); keying them into the by-dom
                // map could also alias a marker as its own host during lookup.
                .filter(|&&cidx| t.warm(LayoutNodeId::new(cidx)).is_none_or(|w| w.pseudo_element.is_none()))
                .filter_map(|&cidx| t.get(LayoutNodeId::new(cidx)).and_then(|n| n.dom_node_id).map(|did| (did, cidx)))
                .collect::<Vec<_>>()
        }))
        .unwrap_or_default();
    // The old DOM children, counted below, include the ones a rebuild
    // removed; the lookup holds the ones still there, by their ids in the
    // DOM laid out now.
    let old_dom_children_count = old_dom_children.len();
    let old_children_by_dom: BTreeMap<NodeId, usize> = old_dom_children
        .into_iter()
        .filter_map(|(old, cidx)| diff.now(Some(old)).map(|now| (now, cidx)))
        .collect();

    // Count of old layout children that correspond to a real DOM node. The
    // old tree hides inline children UNDER anonymous wrappers, so the direct
    // children alone under-count every mixed-content parent (a wrapper is one
    // layout child holding N dom children) — the initializer then compared
    // old=1 against new=2 for a plain [text, div] parent and flipped
    // `children_are_different` on EVERY reconcile. That wrongness was masked
    // for as long as the wrapper sites flipped the flag unconditionally
    // anyway; ordinal-matched wrapper reuse unmasked it. Flatten wrappers:
    // count their dom-id'd children as if they were direct.
    let old_layout_relevant_count = old_dom_children_count
        + old_tree.zip(old_tree_idx).map_or(0, |(t, oidx)| {
            t.children(oidx)
                .iter()
                .copied()
                .filter(|&c| {
                    t.cold(LayoutNodeId::new(c)).is_some_and(|cold| {
                        cold.anonymous_type == Some(AnonymousBoxType::InlineWrapper)
                    })
                })
                .map(|w| {
                    t.children(w)
                        .iter()
                        .filter(|&&cc| {
                            t.get(LayoutNodeId::new(cc))
                                .and_then(|n| n.dom_node_id)
                                .is_some()
                        })
                        .count()
                })
                .sum::<usize>()
        });

    // Filter new DOM children to the subset the layout-tree builder
    // would actually emit. This mirrors `should_skip_for_table_structure`
    // and the `is_whitespace_only_inline_run` logic. Without this
    // filter, `children_are_different` fires on every reconcile
    // because the DOM has whitespace text nodes the layout tree
    // drops.
    let new_layout_relevant_count =
        layout_relevant_child_count(styled_dom, &new_children_dom_ids, new_dom_id);

    if recon.trace
        && old_tree.is_some()
        && new_layout_relevant_count != old_layout_relevant_count
    {
        eprintln!(
            "[recon] COUNT MISMATCH parent dom {:?}: old_relevant={} new_relevant={} \
             (direct_old={})",
            new_dom_id.index(),
            old_layout_relevant_count,
            new_layout_relevant_count,
            old_dom_children_count,
        );
    }
    let mut children_are_different = new_layout_relevant_count != old_layout_relevant_count;
    let mut new_child_hashes = Vec::new();

    Ok(ReconciledNode {
        new_node_idx,
        subtree,
        new_fingerprint,
        dirty_flag,
        new_children_dom_ids,
        old_children_indices,
        old_children_by_dom,
        children_are_different,
        new_child_hashes,
    })
}

/// [`reconcile_recursive`] after the children: the node's subtree hash, and the
/// dirty set it goes into. Out of line for the same reason as [`reconcile_node`].
#[inline(never)]
fn classify_reconciled_node(
    new_tree_builder: &mut LayoutTreeBuilder,
    recon: &mut ReconciliationResult,
    new_dom_id: NodeId,
    new_node_idx: usize,
    new_fingerprint: NodeDataFingerprint,
    new_child_hashes: Vec<u64>,
    dirty_flag: DirtyFlag,
    children_are_different: bool,
) {
    // After reconciling children, calculate this node's full subtree hash.
    // Use a combined hash of the fingerprint fields for the subtree hash.
    let node_self_hash = {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut h = DefaultHasher::new();
        new_fingerprint.hash(&mut h);
        h.finish()
    };
    let final_subtree_hash = calculate_subtree_hash(node_self_hash, &new_child_hashes);
    if let Some(current_node) = new_tree_builder.get_mut(new_node_idx) {
        current_node.subtree_hash = final_subtree_hash;
    }

    // Classify this node into the appropriate dirty set based on what changed.
    if dirty_flag >= DirtyFlag::Layout || children_are_different {
        // Runtime-gated classification trace: names WHY a node went dirty,
        // which is the question every reconcile investigation starts with.
        if recon.trace {
            eprintln!(
                "[recon] intrinsic_dirty += layout_idx {} (dom {:?}, flag {:?}, children_diff {})",
                new_node_idx,
                new_dom_id.index(),
                dirty_flag,
                children_are_different
            );
        }
        recon.intrinsic_dirty.insert(new_node_idx);
        recon.layout_roots.insert(new_node_idx);
    } else if dirty_flag == DirtyFlag::Paint {
        recon.paint_dirty.insert(new_node_idx);
    }

}

/// Whether a box whose `height` is auto hands its OWN containing block's
/// height on to its children - their percentage heights resolve against it -
/// or an indefinite height, against which a percentage height computes to
/// `auto` (CSS 2.2 10.5).
///
/// Indefinite, as in Chrome's standards mode, for a box whose height really
/// is decided by its content: an in-flow `display: block` (`list-item`,
/// `flow-root`) box of a DOM node, in horizontal writing, that is not the
/// root and sits in a block container. Mail templates' `body { height: 100% }`
/// (`AzMail` maps it onto the paper `div`) then makes the paper as tall as the
/// mail, not one window tall with the mail running on below its background
/// (MAILENG6 item 2).
///
/// Every other auto-height box keeps forwarding, because its height is
/// decided by its surroundings or azul relies on it:
/// - the root: the window (azul's root carries no `height: 100%` of its own,
///   and an app's `body > div { height: 100% }` fills the window through it);
/// - a flex or grid item (CSS Flexbox 9.8: a stretched item's size is
///   definite; a split pane's pane, `PANE_BASE`), and an anonymous box (Chrome
///   skips those for percentages too);
/// - an absolutely positioned box (inset-sized, `top: 0; bottom: 0`, the map
///   widget), a float, a table box (CSS 2.2 17.5.3), an inline-block, and a
///   box in vertical writing (its `height` is the inline size).
pub(crate) fn forwards_containing_block_height(tree: &LayoutTree, node_index: usize) -> bool {
    let id = LayoutNodeId::new(node_index);
    let (Some(node), Some(warm)) = (tree.get(id), tree.warm(id)) else {
        return true;
    };
    let Some(parent) = node.parent else {
        return true;
    };
    if node.dom_node_id.is_none() {
        return true;
    }
    let style = &warm.computed_style;
    let content_sized_block = matches!(
        style.display,
        LayoutDisplay::Block | LayoutDisplay::ListItem | LayoutDisplay::FlowRoot
    ) && matches!(
        style.position,
        LayoutPosition::Static | LayoutPosition::Relative | LayoutPosition::Sticky
    ) && style.float == azul_css::props::layout::LayoutFloat::None
        && style.writing_mode == LayoutWritingMode::HorizontalTb;
    let parent = LayoutNodeId::new(parent);
    let in_a_block_container = tree.get(parent).is_some_and(|p| {
        !matches!(
            p.formatting_context,
            FormattingContext::Flex | FormattingContext::Grid
        )
    }) && tree.warm(parent).is_some_and(|w| {
        !matches!(
            w.computed_style.display,
            LayoutDisplay::Flex
                | LayoutDisplay::InlineFlex
                | LayoutDisplay::Grid
                | LayoutDisplay::InlineGrid
        )
    });
    !(content_sized_block && in_a_block_container)
}

/// Whether the layout of `node_index`'s subtree comes out the same at every
/// definite height it is given: the height of the containing block its
/// parent hands it, the space a flex container lets it take. Nothing in such
/// a subtree is sized against that height or placed in it, so a box that
/// only got another height around it keeps its layout - the rows of a list
/// inside a flex item when a ribbon above grows and the item gets shorter -
/// and a flex row's width does not follow the height it is stretched to.
///
/// Decided box by box and conservatively
/// ([`box_alike_at_every_given_height`]); a subtree is free when every box in
/// it is. A document that declares `shape-inside` or `shape-outside` is free
/// nowhere (its shapes are drawn into the available height), nor is one that
/// uses viewport units anywhere (a resize keeps the per-node cache, and a
/// length in viewport units moves with the window whatever height a box is
/// given - the same gate as the pure-measure cache of the taffy bridge).
/// Memoised in `NodeCache::free_of_given_height`.
pub(crate) fn lays_out_alike_at_every_given_height(
    map: &mut LayoutCacheMap,
    tree: &LayoutTree,
    styled_dom: &StyledDom,
    node_index: usize,
) -> bool {
    alike_at_every_given_height(map, tree, styled_dom, node_index, AlikeAtEveryHeight::Layout)
}

/// Whether the width `node_index` answers when its parent asks how wide it
/// is comes out the same at every definite height it is given. True of every
/// subtree that lays out alike ([`lays_out_alike_at_every_given_height`]),
/// and of one that would but for its scroll containers: whether a scroll
/// container shows its bar depends on its height, but the bar is taken from
/// inside its box (`compute_scrollbar_info` narrows its content box), so its
/// own width does not follow its height. `AzDrive`'s row holding the
/// navigation pane and the folder list - two scroll containers - is asked
/// its width at a new height on every frame of the ribbon opening above it.
/// Read only by the width-only answers of the taffy bridge, never by a cache
/// of a whole layout. Memoised in `NodeCache::width_free_of_given_height`.
pub(crate) fn answers_its_width_alike_at_every_given_height(
    map: &mut LayoutCacheMap,
    tree: &LayoutTree,
    styled_dom: &StyledDom,
    node_index: usize,
) -> bool {
    alike_at_every_given_height(map, tree, styled_dom, node_index, AlikeAtEveryHeight::Width)
}

/// What a subtree keeps at every definite height it is given: its whole
/// layout, or the width it answers. Each has a memo of its own in
/// `NodeCache`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AlikeAtEveryHeight {
    /// [`lays_out_alike_at_every_given_height`].
    Layout,
    /// [`answers_its_width_alike_at_every_given_height`].
    Width,
}

impl AlikeAtEveryHeight {
    const fn memo(self, entry: &NodeCache) -> Option<bool> {
        match self {
            Self::Layout => entry.free_of_given_height,
            Self::Width => entry.width_free_of_given_height,
        }
    }

    const fn remember(self, entry: &mut NodeCache, free: bool) {
        match self {
            Self::Layout => entry.free_of_given_height = Some(free),
            Self::Width => entry.width_free_of_given_height = Some(free),
        }
    }
}

/// The walk behind [`lays_out_alike_at_every_given_height`] and
/// [`answers_its_width_alike_at_every_given_height`].
fn alike_at_every_given_height(
    map: &mut LayoutCacheMap,
    tree: &LayoutTree,
    styled_dom: &StyledDom,
    node_index: usize,
    question: AlikeAtEveryHeight,
) -> bool {
    use azul_css::compact_cache::{DOM_HAS_SHAPE_INSIDE, DOM_HAS_SHAPE_OUTSIDE};

    let Some(entry) = map.entries.get(node_index) else {
        return false;
    };
    if let Some(known) = question.memo(entry) {
        return known;
    }
    let free_nowhere = styled_dom
        .css_property_cache
        .ptr
        .compact_cache
        .as_ref()
        .is_none_or(|cc| {
            cc.uses_viewport_units
                || cc.dom_declared_flags & (DOM_HAS_SHAPE_INSIDE | DOM_HAS_SHAPE_OUTSIDE) != 0
        });
    if free_nowhere {
        question.remember(&mut map.entries[node_index], false);
        return false;
    }
    // Post-order without recursion: a box is decided once its children are.
    // A child outside the cache map is never decided, and its parent is not
    // free.
    let mut stack: Vec<(usize, bool)> = vec![(node_index, false)];
    while let Some((idx, children_decided)) = stack.pop() {
        if map
            .entries
            .get(idx)
            .is_none_or(|e| question.memo(e).is_some())
        {
            continue;
        }
        if children_decided {
            let free = tree.children(idx).iter().all(|&child| {
                map.entries.get(child).and_then(|e| question.memo(e)) == Some(true)
            });
            question.remember(&mut map.entries[idx], free);
        } else if box_alike_at_every_given_height(tree, styled_dom, idx, question) {
            stack.push((idx, true));
            for &child in tree.children(idx) {
                if map
                    .entries
                    .get(child)
                    .is_some_and(|e| question.memo(e).is_none())
                {
                    stack.push((child, false));
                }
            }
        } else {
            question.remember(&mut map.entries[idx], false);
        }
    }
    question.memo(&map.entries[node_index]) == Some(true)
}

/// [`alike_at_every_given_height`] for one box, its children aside. Not
/// free: a box whose `height`, `min-height`, `max-height` or `flex-basis` is
/// a percentage or a `calc()`; a table box, a grid or a grid item (their
/// algorithms size rows and tracks into the space); an absolutely
/// positioned, fixed or sticky box (inset into a containing block); a
/// replaced element (its size follows its aspect); a wrapping flex container
/// or a multi-column box (they break their lines and columns in the space); a
/// box with an aspect ratio or in a vertical writing mode. A scroll container
/// keeps the height it is given and shows its bar at some heights only, so
/// its layout is not free - its width is (see
/// [`answers_its_width_alike_at_every_given_height`]). An anonymous box has
/// no style: its children decide.
fn box_alike_at_every_given_height(
    tree: &LayoutTree,
    styled_dom: &StyledDom,
    node_index: usize,
    question: AlikeAtEveryHeight,
) -> bool {
    use azul_css::props::{
        basic::{PixelValue, SizeMetric},
        layout::{flex::LayoutFlexBasis, LayoutFlexWrap},
        style::effects::StyleAspectRatio,
    };

    let id = LayoutNodeId::new(node_index);
    let (Some(node), Some(warm)) = (tree.get(id), tree.warm(id)) else {
        return false;
    };
    let sized_by_its_surroundings = |fc: FormattingContext| {
        matches!(
            fc,
            FormattingContext::Table
                | FormattingContext::TableRowGroup
                | FormattingContext::TableRow
                | FormattingContext::TableCell
                | FormattingContext::TableColumnGroup
                | FormattingContext::TableCaption
                | FormattingContext::Grid
                | FormattingContext::OutOfFlow(_)
        )
    };
    if sized_by_its_surroundings(node.formatting_context)
        || node
            .parent
            .and_then(|p| tree.get(LayoutNodeId::new(p)))
            .is_some_and(|p| sized_by_its_surroundings(p.formatting_context))
    {
        return false;
    }
    let Some(dom_id) = node.dom_node_id else {
        return true;
    };
    let style = &warm.computed_style;
    let scrolls = matches!(
        style.overflow_x,
        LayoutOverflow::Scroll | LayoutOverflow::Auto
    ) || matches!(
        style.overflow_y,
        LayoutOverflow::Scroll | LayoutOverflow::Auto
    );
    if !matches!(
        style.position,
        LayoutPosition::Static | LayoutPosition::Relative
    ) || style.writing_mode != LayoutWritingMode::HorizontalTb
        || (scrolls && question == AlikeAtEveryHeight::Layout)
    {
        return false;
    }
    let reads_the_space = |pv: &PixelValue| pv.metric == SizeMetric::Percent;
    let height_reads_the_space = match &style.height {
        None | Some(LayoutHeight::Auto | LayoutHeight::MinContent | LayoutHeight::MaxContent) => {
            false
        }
        Some(LayoutHeight::Px(pv) | LayoutHeight::FitContent(pv)) => reads_the_space(pv),
        Some(LayoutHeight::Calc(_)) => true,
    };
    if height_reads_the_space
        || style
            .min_height
            .as_ref()
            .is_some_and(|m| reads_the_space(&m.inner))
        || style
            .max_height
            .as_ref()
            .is_some_and(|m| reads_the_space(&m.inner))
    {
        return false;
    }
    let node_data = &styled_dom.node_data.as_container()[dom_id];
    if node_data.is_sized_replaced_node()
        || super::multicol::is_multicol_box(styled_dom, Some(dom_id))
    {
        return false;
    }
    let state = &styled_dom.styled_nodes.as_container()[dom_id].styled_node_state;
    let cache = styled_dom.get_css_property_cache();
    let declared = |ty: CssPropertyType| cache.get_property(node_data, &dom_id, state, &ty);
    let wraps = matches!(
        declared(CssPropertyType::FlexWrap),
        Some(CssProperty::FlexWrap(v))
            if matches!(v.get_property(), Some(LayoutFlexWrap::Wrap | LayoutFlexWrap::WrapReverse))
    );
    let basis_reads_the_space = matches!(
        declared(CssPropertyType::FlexBasis),
        Some(CssProperty::FlexBasis(v))
            if matches!(v.get_property(), Some(LayoutFlexBasis::Exact(pv)) if reads_the_space(pv))
    );
    let has_an_aspect_ratio = matches!(
        declared(CssPropertyType::AspectRatio),
        Some(CssProperty::AspectRatio(v)) if matches!(v.get_property(), Some(StyleAspectRatio::Ratio(_)))
    );
    !(wraps || basis_reads_the_space || has_an_aspect_ratio)
}

/// The containing block `node_index`'s layout is cached under: the one it is
/// laid out in, or - for a subtree that lays out alike at every definite
/// height ([`lays_out_alike_at_every_given_height`]) - that block with its
/// definite height replaced by one key for all of them. A block that changed
/// only its height then finds the layout it holds. The key is negative, so
/// the cache's "result matches request" rule never takes it for a laid-out
/// size, and an indefinite height keeps a key of its own: a flex column
/// sizes itself differently in a definite and an indefinite space.
fn cache_key_block<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &LayoutTree,
    node_index: usize,
    block: LogicalSize,
) -> LogicalSize {
    const INDEFINITE: f32 = 1.0e9;
    let definite = block.height.is_finite() && block.height.abs() < INDEFINITE;
    if !definite {
        return block;
    }
    let styled_dom = ctx.styled_dom;
    if !lays_out_alike_at_every_given_height(&mut ctx.cache_map, tree, styled_dom, node_index) {
        return block;
    }
    LogicalSize::new(block.width, -1.0)
}

/// Result of `prepare_layout_context`: contains the layout constraints and
/// intermediate values needed for `calculate_layout_for_subtree`.
struct PreparedLayoutContext<'a> {
    constraints: LayoutConstraints<'a>,
    /// DOM ID for the node. None for anonymous boxes.
    dom_id: Option<NodeId>,
    writing_mode: LayoutWritingMode,
    final_used_size: LogicalSize,
    box_props: crate::solver3::geometry::BoxProps,
}

/// Prepares the layout context for a single node by calculating its used size
/// and building the layout constraints for its children.
///
/// For anonymous boxes (no `dom_node_id`), we use default values and inherit
/// from the containing block.
fn prepare_layout_context<'a, T: ParsedFontTrait>(
    ctx: &LayoutContext<'a, T>,
    tree: &LayoutTree,
    node_index: usize,
    cb: &super::geometry::ContainingBlock,
) -> Result<PreparedLayoutContext<'a>> {
    // Legacy view for the consumers below that are still keyed on the
    // flattened form (cache slots, LayoutConstraints). Sizing itself gets the
    // TYPED cb so no arm of it can do arithmetic on a sentinel.
    let containing_block_size = cb.flattened();
    let node = tree
        .get(LayoutNodeId::new(node_index))
        .ok_or(LayoutError::InvalidTree)?;
    let warm = tree
        .warm(LayoutNodeId::new(node_index))
        .ok_or(LayoutError::InvalidTree)?;
    let dom_id = node.dom_node_id; // Can be None for anonymous boxes

    // Phase 1: Calculate this node's provisional used size

    // This size is based on the node's CSS properties (width, height, etc.) and
    // its containing block. If height is 'auto', this is a temporary value.
    let intrinsic = warm.intrinsic_sizes.unwrap_or_default();
    // A TABLE CELL's size is the table's to decide: its final layout
    // (`fc::layout_cell_for_height`) writes the column width into `used_size`
    // before laying the cell out, and a measurement clears it first. Re-
    // deriving it here gave the cell its intrinsic max-content width
    // (`calculate_used_size_for_node`'s TableCell arm), and that became its
    // children's available width: a 600px table in an 800px cell had 600px
    // to be centred in (`<td align="center">`, `margin: 0 auto`) and stayed
    // at the cell's left edge.
    let table_cell_size = node
        .used_size
        .filter(|s| {
            matches!(node.formatting_context, FormattingContext::TableCell)
                && s.width.is_finite()
                && s.height.is_finite()
        });
    let final_used_size = match table_cell_size {
        Some(size) => size,
        None => calculate_used_size_for_node(
            ctx.styled_dom,
            dom_id, // Now Option<NodeId>
            cb,
            intrinsic,
            &node.box_props.unpack(),
            &ctx.viewport_size,
        )?,
    };

    // Phase 2: Layout children using a formatting context
    // Use pre-computed styles from LayoutNodeWarm instead of repeated lookups
    let writing_mode = warm.computed_style.writing_mode;
    let text_align = warm.computed_style.text_align;
    let display = warm.computed_style.display;
    let overflow_y = warm.computed_style.overflow_y;

    // Check if height is auto (no explicit height set), or a percentage that
    // computes to auto against this box's indefinite containing block (CSS
    // 2.2 10.5): its used height is only a placeholder until its content is
    // laid out, never a height its children's percentages resolve against.
    let height_is_auto = super::sizing::height_is_auto_for_children(
        ctx.styled_dom,
        dom_id,
        node.formatting_context,
        warm.computed_style.height.as_ref(),
        cb.height.is_definite(),
    );

    let available_size_for_children = if height_is_auto {
        // Height is auto - use containing block size as available size
        let inner_size = node.box_props.inner_size(final_used_size, writing_mode);

        // For inline elements (display: inline), the available width comes from
        // the containing block, not from the element's own intrinsic size.
        // CSS 2.2 § 10.3.1: Inline, non-replaced elements use containing block width.
        let available_width = match display {
            LayoutDisplay::Inline | LayoutDisplay::InlineListItem => containing_block_size.width,
            _ => inner_size.width,
        };

        LogicalSize {
            width: available_width,
            // The containing block's height where this box's own height is
            // decided by its surroundings, an indefinite one where its
            // content decides it (`forwards_containing_block_height`).
            height: if forwards_containing_block_height(tree, node_index) {
                containing_block_size.height
            } else {
                f32::INFINITY
            },
        }
    } else {
        // Height is explicit - use inner size (after padding/border)
        node.box_props.inner_size(final_used_size, writing_mode)
    };

    // NOTE: Scrollbar reservation is handled inside layout_bfc() where it subtracts
    // scrollbar width from children_containing_block_size. We do NOT subtract here
    // to avoid double-subtraction (layout_bfc already handles both the used_size
    // and available_size code paths).

    let wm_ctx = crate::solver3::geometry::WritingModeContext::new(
        writing_mode,
        warm.computed_style.direction,
        warm.computed_style.text_orientation,
    );
    let constraints = LayoutConstraints {
        available_size: available_size_for_children,
        bfc_state: None,
        writing_mode,
        writing_mode_ctx: wm_ctx,
        text_align: style_text_align_to_fc(text_align),
        containing_block_size,
        available_width_type: Text3AvailableSpace::Definite(available_size_for_children.width),
        fragmentainer: None,
        column_flow: None,
    };

    Ok(PreparedLayoutContext {
        constraints,
        dom_id,
        writing_mode,
        final_used_size,
        box_props: node.box_props.unpack(),
    })
}

/// Core scrollbar info computation: given pre-computed content and container sizes plus
/// a DOM node for style look-up, determines whether scrollbars are needed.
///
/// This is the single source of truth for scrollbar detection AT LAYOUT TIME.
/// Both the BFC path (`compute_scrollbar_info`) and the Taffy flex/grid path
/// (`compute_child_layout` in `taffy_bridge.rs`) call this function, ensuring
/// consistent behaviour. A `VirtualView`'s scrollable extent is not known yet
/// when this runs — [`apply_virtual_scroll_necessity`] amends the result after
/// layout and is the only other place a necessity flag is ever raised.
///
/// For paged media (PDF), scrollbars are never added since they don't exist in print.
pub fn compute_scrollbar_info_core<T: ParsedFontTrait>(
    ctx: &LayoutContext<'_, T>,
    dom_id: NodeId,
    styled_node_state: &azul_core::styled_dom::StyledNodeState,
    content_size: LogicalSize,
    container_size: LogicalSize,
) -> ScrollbarRequirements {
    // +spec:overflow:08b60d - non-interactive media: UA may show scroll indicators but we skip them
    // for print
    if ctx.fragmentation_context.is_some() {
        return ScrollbarRequirements::default();
    }

    // CSS Overflow 3 §3.3: on the ROOT element, `visible` is applied to the
    // VIEWPORT as `auto` (and `clip` as `hidden`) - that is what scrolls a
    // page taller than the window. The rule belongs to the SCROLLPORT
    // decision only: the root's own clip, hit testing and pagination keep
    // reading the declared value.
    let is_viewport_root =
        crate::solver3::scrollbar::is_viewport_scroller(ctx.styled_dom.dom_id, dom_id);
    let viewport_rule = |v| {
        if is_viewport_root {
            crate::solver3::getters::apply_viewport_overflow_rule(dom_id, v)
        } else {
            v
        }
    };
    let overflow_x = viewport_rule(get_overflow_x(ctx.styled_dom, dom_id, styled_node_state));
    let overflow_y = viewport_rule(get_overflow_y(ctx.styled_dom, dom_id, styled_node_state));

    // Resolve the full scrollbar style **once** and reuse it
    // across the rest of this function + any further calls from
    // the same layout pass via `LayoutContext::scrollbar_style_cache`.
    // Previously we called `get_layout_scrollbar_width_px` (which
    // builds the full scrollbar_style internally, keeps only
    // `reserve_width_px`, then drops it) and then
    // `get_scrollbar_style` again — each build performs 9 cascade
    // walks (track/thumb/button/corner/width/color/visibility/
    // fade-delay/fade-duration). With the memo, subsequent calls
    // on the same (dom_id, state) are a HashMap hit.
    let scrollbar_style =
        crate::solver3::getters::get_scrollbar_style_cached(ctx, dom_id, styled_node_state);
    // The VIEWPORT's scrollbar is an OVERLAY: it is drawn at the window edge
    // over the page instead of reserving a gutter. Reserving one would make
    // every page that overflows by a pixel reflow to a narrower viewport -
    // and a layout that only overflows BECAUSE of that gutter oscillates.
    let scrollbar_width_px = if is_viewport_root {
        0.0
    } else {
        scrollbar_style.reserve_width_px
    };

    let mut reqs = fc::check_scrollbar_necessity(
        content_size,
        container_size,
        to_overflow_behavior(overflow_x),
        to_overflow_behavior(overflow_y),
        scrollbar_width_px,
    );
    reqs.visual_width_px = scrollbar_style.visual_width_px;
    // "Does this axis scroll" (`needs_*`, above) and "is a bar DRAWN there"
    // are two questions: `scrollbar-width: none` scrolls without one. The
    // second is answered here, once, from the style the painter reads - the
    // scroll manager, the GPU thumb and the paint all take it from
    // `ScrollbarRequirements::presence`.
    reqs.bar_kind = crate::solver3::scrollbar::ScrollbarKind::from_style(
        &scrollbar_style,
        is_viewport_root,
    );

    // +spec:overflow:e90f12 - scrollbar-gutter reserves space independently of scrollbar presence
    // +spec:overflow:e8a828 - scrollbar-gutter affects gutter presence at the box's inline edges
    // +spec:overflow:3a6966 - classic scrollbar gutter width == scrollbar width; overlay scrollbars
    // have no gutter
    //
    // NOT modeled: the non-normative side-selection note (overflow:3c44cc,
    // "which side a scrollbar appears on MAY depend on OS conventions or
    // bidirectionality") - the gutter is hardcoded to the physical right via
    // the width-only shrink. A "may", so the fixed choice is conformant; a
    // bidi-aware side needs writing-mode plumbing through ScrollbarReqs.
    //
    // scrollbar-gutter only applies to scroll containers (overflow: auto or scroll).
    // "stable" reserves gutter on the inline-end edge even if no scrollbar is needed.
    // "stable both-edges" reserves gutter on both inline edges.
    let scrollbar_gutter = get_scrollbar_gutter_property(ctx.styled_dom, dom_id, styled_node_state)
        .unwrap_or(azul_css::props::layout::overflow::StyleScrollbarGutter::Auto);
    let ob_y = to_overflow_behavior(overflow_y);
    let is_scroll_container = matches!(
        ob_y,
        fc::OverflowBehavior::Scroll | fc::OverflowBehavior::Auto
    );

    if is_scroll_container {
        use azul_css::props::layout::overflow::StyleScrollbarGutter;
        match scrollbar_gutter {
            StyleScrollbarGutter::Stable => {
                // Reserve gutter on inline-end even if no scrollbar is currently needed
                if !reqs.needs_vertical {
                    reqs.scrollbar_width = scrollbar_width_px;
                }
            }
            StyleScrollbarGutter::StableBothEdges => {
                // Reserve gutter on both inline edges
                reqs.scrollbar_width = scrollbar_width_px * 2.0;
            }
            StyleScrollbarGutter::Auto => {
                // Default: gutter only present when scrollbar is present (already handled)
            }
        }
    }

    reqs
}

/// Amends a node's [`ScrollbarRequirements`] with the `VirtualView` virtual
/// scroll size — the half of the necessity decision that only exists AFTER
/// layout.
///
/// `compute_scrollbar_info_core` decides from the LAID-OUT content size. A
/// `VirtualView` is a replaced element with no flow content, so its laid-out
/// content IS its viewport: `overflow: auto` can never fire for it, and the real
/// scrollable extent lives in `ScrollManager`'s `virtual_scroll_size`, which the
/// `VirtualView` callback publishes strictly after the layout pass that would
/// need to read it.
///
/// This is the ONE place that compares the two. Every consumer of
/// `needs_horizontal` / `needs_vertical` must reach the answer through it, or
/// the paint side and the GPU thumb updater disagree — a painted bar whose thumb
/// never moves. Two callers:
///
/// * `display_list::paint_scrollbars`, which cannot read a post-layout write-back: the display list
///   is built inside the very layout pass that recomputes `warm.scrollbar_info` from scratch; and
/// * `shell2::common::layout::register_scroll_nodes`, which stores the amended value back into
///   `warm.scrollbar_info`, so that `GpuStateManager::update_scrollbar_transforms`, the
///   `ScrollManager` registration and the hit-test scrollbar states all see the same answer.
///
/// `virtual_content_size` is `ScrollPosition::children_rect.size` — the same
/// number the thumb geometry is built from, so "is there a bar" and "how long is
/// its thumb" can never come from different sizes. `padding_box_size` is the
/// node's border box minus its borders: a `VirtualView` renders its child DOM
/// into its bounds, so that IS its viewport, and there is no flow content to
/// inset by padding.
///
/// Only the two booleans move. Layout has already run, so raising
/// `scrollbar_width` / `scrollbar_height` here would desync the paint from the
/// clip rect that reserved no gutter — an `auto` `VirtualView`'s bar overlays the
/// viewport's inner edge, while `overflow: scroll` keeps reserving its gutter at
/// layout time. Nothing is ever lowered: a bar layout already asked for stays.
///
/// Returns `true` if a flag was raised.
pub fn apply_virtual_scroll_necessity(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    virtual_content_size: LogicalSize,
    padding_box_size: LogicalSize,
    reqs: &mut ScrollbarRequirements,
) -> bool {
    let is_virtual_view = styled_dom
        .node_data
        .as_container()
        .get(dom_id)
        .is_some_and(azul_core::dom::NodeData::is_virtual_view_node);
    if !is_virtual_view {
        return false;
    }
    apply_content_scroll_necessity(
        styled_dom,
        dom_id,
        virtual_content_size,
        padding_box_size,
        reqs,
    )
}

/// The axis-raising core of [`apply_virtual_scroll_necessity`], without the
/// `VirtualView` gate: raise `needs_horizontal` / `needs_vertical` when the
/// node's resolved `overflow-x`/`overflow-y` allows user scrolling and
/// `content_size` exceeds the padding box.
///
/// `register_scroll_nodes` also calls this for ORDINARY nodes, because a text
/// edit can grow an IFC's content after layout: `reshape_text_node` re-runs
/// text3 and refreshes `overflow_content_size`, but nothing re-runs the
/// Phase-3 `compute_scrollbar_info` pass — so a single-line text input whose
/// value outgrew the field would keep `needs_horizontal == false` forever and
/// never register the scroll box the caret-reveal needs. For nodes whose
/// content did NOT change after layout this is a no-op (both sides read the
/// same `overflow_content_size` Phase 3 wrote). Nothing is ever lowered.
///
/// Returns `true` if a flag was raised.
pub fn apply_content_scroll_necessity(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    content_size: LogicalSize,
    padding_box_size: LogicalSize,
    reqs: &mut ScrollbarRequirements,
) -> bool {
    // Same tolerance as `check_scrollbar_necessity`: a sub-pixel difference must
    // not raise a bar.
    const EPSILON: f32 = 1.0;
    let virtual_content_size = content_size;

    let node_state = styled_dom
        .styled_nodes
        .as_container()
        .get(dom_id)
        .map_or_default(|n| n.styled_node_state);
    // Computed values (CSS Overflow 3 §3.1), like every other reader.
    let overflow_x = get_overflow_x(styled_dom, dom_id, &node_state);
    let overflow_y = get_overflow_y(styled_dom, dom_id, &node_state);

    let raise_horizontal = !reqs.needs_horizontal
        && overflow_x.allows_user_scrolling()
        && virtual_content_size.width > padding_box_size.width + EPSILON;
    if raise_horizontal {
        reqs.needs_horizontal = true;
    }
    let raise_vertical = !reqs.needs_vertical
        && overflow_y.allows_user_scrolling()
        && virtual_content_size.height > padding_box_size.height + EPSILON;
    if raise_vertical {
        reqs.needs_vertical = true;
    }
    raise_horizontal || raise_vertical
}

/// Determines scrollbar requirements for a node based on content overflow.
///
/// Convenience wrapper around `compute_scrollbar_info_core` for the BFC layout path,
/// where the container size is derived from `box_props.inner_size(final_used_size, …)`.
pub(crate) fn compute_scrollbar_info<T: ParsedFontTrait>(
    ctx: &LayoutContext<'_, T>,
    dom_id: NodeId,
    styled_node_state: &azul_core::styled_dom::StyledNodeState,
    content_size: LogicalSize,
    box_props: &crate::solver3::geometry::BoxProps,
    final_used_size: LogicalSize,
    writing_mode: LayoutWritingMode,
) -> ScrollbarRequirements {
    // THE ROOT SCROLLS THE VIEWPORT (CSS Overflow 3 §3.3), not its own box:
    // the root has `height: auto` and grows to its content, so measured
    // against itself it can never overflow and a page taller than the window
    // had nothing to scroll. Its scrollport is the window and what has to fit
    // in it is the root's MARGIN box - the UA's 8px body margins alone put
    // 16px past the bottom edge.
    if crate::solver3::scrollbar::is_viewport_scroller(ctx.styled_dom.dom_id, dom_id) {
        let content = crate::solver3::scrollbar::viewport_scroll_extent(
            content_size,
            final_used_size,
            &box_props.margin,
        );
        return compute_scrollbar_info_core(
            ctx,
            dom_id,
            styled_node_state,
            content,
            ctx.viewport_size,
        );
    }
    let container_size = box_props.inner_size(final_used_size, writing_mode);
    compute_scrollbar_info_core(ctx, dom_id, styled_node_state, content_size, container_size)
}

/// The room the horizontal scrollbar of `dom_id` takes at the foot of a box that is as tall as its content, in px.
///
/// The bar stands between the box's border and its padding (CSS 2.2 11.1.1), so a box of automatic height is that much
/// taller than its content. It was not: the last lines lay under the bar, and a box with `overflow-x: auto` - which makes
/// `overflow-y` compute to `auto` too - got a second bar for the px the first one covered. 0: nothing to scroll to at
/// the side, or a bar that lies over the content and takes no room.
pub(crate) fn horizontal_bar_at_the_foot<T: ParsedFontTrait>(
    ctx: &LayoutContext<'_, T>,
    dom_id: NodeId,
    styled_node_state: &azul_core::styled_dom::StyledNodeState,
    content_width: f32,
    container_width: f32,
) -> f32 {
    if !matches!(
        get_overflow_x(ctx.styled_dom, dom_id, styled_node_state),
        MultiValue::Exact(LayoutOverflow::Scroll | LayoutOverflow::Auto)
    ) {
        return 0.0;
    }
    // The height is what is being asked for: nothing is too tall for it yet.
    compute_scrollbar_info_core(
        ctx,
        dom_id,
        styled_node_state,
        LogicalSize::new(content_width, 0.0),
        LogicalSize::new(container_width, f32::INFINITY),
    )
    .scrollbar_height
}

/// Checks if scrollbars changed compared to previous layout and if reflow is needed.
///
/// Detects both addition AND removal of scrollbars. Oscillation (add → remove → add)
/// is prevented by the outer layout loop's iteration limit (`loop_count > 10` in mod.rs),
/// not by suppressing removal detection here. This allows scrollbars to correctly
/// disappear when content shrinks or the window is resized larger.
///
/// A flip only counts when at least one of the two states RESERVES layout space —
/// the same criterion the no-previous-info arm has always used
/// (`ScrollbarRequirements::needs_reflow`). What a reflow buys is a corrected
/// available width/height (`layout_bfc`'s `scrollbar_reservation`, and
/// `shrink_size` below), so two zero-reservation states cannot need one. This
/// keeps overlay scrollbars (macOS-style, `reserve_width_px == 0`) from paying a
/// full extra layout pass every time a bar appears, and it is what stops
/// [`apply_virtual_scroll_necessity`]'s post-layout amendment — which raises
/// flags without reserving anything — from asking for one on every single pass
/// over an `overflow: auto` `VirtualView`.
fn check_scrollbar_change(
    tree: &LayoutTree,
    node_index: usize,
    scrollbar_info: &ScrollbarRequirements,
    skip_scrollbar_check: bool,
) -> bool {
    if skip_scrollbar_check {
        return false;
    }

    let Some(warm_node) = tree.warm(LayoutNodeId::new(node_index)) else {
        return false;
    };

    warm_node.scrollbar_info.as_ref().map_or_else(
        || scrollbar_info.needs_reflow(),
        |old_info| {
            // Trigger reflow if scrollbar state changed in either direction
            let horizontal_changed = old_info.needs_horizontal != scrollbar_info.needs_horizontal;
            let vertical_changed = old_info.needs_vertical != scrollbar_info.needs_vertical;
            (horizontal_changed || vertical_changed)
                && (old_info.needs_reflow() || scrollbar_info.needs_reflow())
        },
    )
}

/// Calculates the content-box position from a margin-box position.
///
/// The content-box is offset from the margin-box by border + padding.
/// Margin is NOT added here because `containing_block_pos` already accounts for it.
fn calculate_content_box_pos(
    containing_block_pos: LogicalPosition,
    box_props: &crate::solver3::geometry::BoxProps,
) -> LogicalPosition {
    LogicalPosition::new(
        containing_block_pos.x + box_props.border.left + box_props.padding.left,
        containing_block_pos.y + box_props.border.top + box_props.padding.top,
    )
}

/// Emits debug logging for content-box calculation if debug messages are enabled.
fn log_content_box_calculation<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    node_index: usize,
    current_node: &LayoutNodeHot,
    containing_block_pos: LogicalPosition,
    self_content_box_pos: LogicalPosition,
) {
    let Some(debug_msgs) = ctx.debug_messages.as_mut() else {
        return;
    };

    let dom_name = current_node
        .dom_node_id
        .and_then(|id| {
            ctx.styled_dom
                .node_data
                .as_container()
                .internal
                .get(id.index())
        })
        .map_or_else(|| "Unknown".to_string(), |n| format!("{:?}", n.node_type));

    let cbp = current_node.box_props.unpack();
    debug_msgs.push(LayoutDebugMessage::new(
        LayoutDebugMessageType::PositionCalculation,
        format!(
            "[CONTENT BOX {}] {} - margin-box pos=({:.2}, {:.2}) + border=({:.2},{:.2}) + \
             padding=({:.2},{:.2}) = content-box pos=({:.2}, {:.2})",
            node_index,
            dom_name,
            containing_block_pos.x,
            containing_block_pos.y,
            cbp.border.left,
            cbp.border.top,
            cbp.padding.left,
            cbp.padding.top,
            self_content_box_pos.x,
            self_content_box_pos.y
        ),
    ));
}

/// Emits debug logging for child positioning if debug messages are enabled.
fn log_child_positioning<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    child_index: usize,
    child_node: &LayoutNodeHot,
    self_content_box_pos: LogicalPosition,
    child_relative_pos: LogicalPosition,
    child_absolute_pos: LogicalPosition,
) {
    // Gate FIRST — this used to compute `child_dom_name` (a String allocation
    // plus a `{:?}` Debug of the whole NodeType enum) before checking whether
    // debug messages are even enabled, i.e. on EVERY child of EVERY node in
    // EVERY layout. Besides the wasted work on desktop, on the web-lift path
    // that Debug chain reaches `hyphenation_commons::dictionary::trie`'s Debug,
    // which reads through `std::io::Read` — a Leaf stub in wasm — so the
    // formatter returned Err and `format_inner`'s `.expect` aborted the whole
    // solve. `log_content_box_calculation` above already gates first; mirror it.
    let Some(debug_msgs) = ctx.debug_messages.as_mut() else {
        return;
    };

    let child_dom_name = child_node
        .dom_node_id
        .and_then(|id| {
            ctx.styled_dom
                .node_data
                .as_container()
                .internal
                .get(id.index())
        })
        .map_or_else(|| "Unknown".to_string(), |n| format!("{:?}", n.node_type));

    debug_msgs.push(LayoutDebugMessage::new(
        LayoutDebugMessageType::PositionCalculation,
        format!(
            "[CHILD POS {}] {} - parent content-box=({:.2}, {:.2}) + relative=({:.2}, {:.2}) + \
             margin=({:.2}, {:.2}) = absolute=({:.2}, {:.2})",
            child_index,
            child_dom_name,
            self_content_box_pos.x,
            self_content_box_pos.y,
            child_relative_pos.x,
            child_relative_pos.y,
            child_node.box_props.unpack().margin.left,
            child_node.box_props.unpack().margin.top,
            child_absolute_pos.x,
            child_absolute_pos.y
        ),
    ));
}

/// Processes a single in-flow child: sets position and recurses.
///
/// For Flex/Grid containers, Taffy has already laid out the children completely.
/// We only recurse to position their grandchildren.
/// For Block/Inline/Table, `layout_bfc/layout_ifc` already laid out children in Pass 1.
/// We only need to set absolute positions and recurse for positioning grandchildren.
fn process_inflow_child<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &mut LayoutTree,
    text_cache: &TextLayoutCache,
    child_index: usize,
    child_relative_pos: LogicalPosition,
    self_content_box_pos: LogicalPosition,
    inner_size_after_scrollbars: LogicalSize,
    writing_mode: LayoutWritingMode,
    is_flex_or_grid: bool,
    calculated_positions: &mut super::PositionVec,
    reflow_needed_for_scrollbars: bool,
    float_cache: &HashMap<usize, fc::FloatingContext>,
) -> Result<()> {
    // Debug logging
    {
        let child_node = tree
            .get(LayoutNodeId::new(child_index))
            .ok_or(LayoutError::InvalidTree)?;
        let child_absolute_pos = LogicalPosition::new(
            self_content_box_pos.x + child_relative_pos.x,
            self_content_box_pos.y + child_relative_pos.y,
        );
        log_child_positioning(
            ctx,
            child_index,
            child_node,
            self_content_box_pos,
            child_relative_pos,
            child_absolute_pos,
        );
    }
    place_inflow_child(
        tree,
        child_index,
        child_relative_pos,
        self_content_box_pos,
        writing_mode,
        is_flex_or_grid,
        calculated_positions,
    )
}

/// Puts the in-flow child `child_index` where its parent's formatting
/// context placed it, `child_relative_pos` from the parent's content box at
/// `self_content_box_pos`, and its descendants with it, from the layout
/// they already have.
///
/// The solver places every in-flow child here once its parent is laid out,
/// and a relayout after an edit places an inline formatting context's
/// atomic inlines here too, so both put a box where the other would.
///
/// # Errors
///
/// Returns `LayoutError::InvalidTree` if `child_index` is no node of `tree`.
pub(crate) fn place_inflow_child(
    tree: &mut LayoutTree,
    child_index: usize,
    child_relative_pos: LogicalPosition,
    self_content_box_pos: LogicalPosition,
    writing_mode: LayoutWritingMode,
    is_flex_or_grid: bool,
    calculated_positions: &mut super::PositionVec,
) -> Result<()> {
    // Set relative position on child
    // child_relative_pos is [CoordinateSpace::Parent] - relative to parent's content-box
    let child_warm = tree
        .warm_mut(LayoutNodeId::new(child_index))
        .ok_or(LayoutError::InvalidTree)?;
    child_warm.relative_position = Some(child_relative_pos);

    // Calculate absolute position
    // self_content_box_pos is [CoordinateSpace::Window] - absolute position of parent's content-box
    // child_absolute_pos becomes [CoordinateSpace::Window] - absolute window position of child
    let child_absolute_pos = LogicalPosition::new(
        self_content_box_pos.x + child_relative_pos.x,
        self_content_box_pos.y + child_relative_pos.y,
    );

    // calculated_positions stores [CoordinateSpace::Window] - absolute positions
    super::pos_set(calculated_positions, child_index, child_absolute_pos);

    // Get child's properties for recursion
    let child_node = tree
        .get(LayoutNodeId::new(child_index))
        .ok_or(LayoutError::InvalidTree)?;
    let child_bp = child_node.box_props.unpack();
    let child_content_box_pos = calculate_content_box_pos(child_absolute_pos, &child_bp);
    let child_inner_size =
        child_bp.inner_size(child_node.used_size.unwrap_or_default(), writing_mode);
    let child_children: Vec<usize> = tree.children(child_index).to_vec();
    let child_fc = child_node.formatting_context;

    // Recurse to position grandchildren
    // OPTIMIZATION: For BFC/IFC children, layout_bfc/layout_ifc already computed their layout.
    // We just need to set absolute positions for descendants.
    // Only recurse if child has children to position.
    if !child_children.is_empty() {
        if is_flex_or_grid {
            // For Flex/Grid: Taffy already set used_size. Only recurse for grandchildren.
            position_flex_child_descendants(
                tree,
                child_index,
                child_content_box_pos,
                child_inner_size,
                calculated_positions,
            )?;
        } else {
            // For Block/Inline/Table: The formatting context already laid out children.
            // Recursively position grandchildren using their cached layout data.
            position_bfc_child_descendants(
                tree,
                child_index,
                child_content_box_pos,
                calculated_positions,
            );
        }
    }

    Ok(())
}

/// Recursively positions descendants of a BFC/IFC child without re-computing layout.
/// The layout was already computed by `layout_bfc/layout_ifc`.
/// We only need to convert relative positions to absolute positions.
pub(super) fn position_bfc_child_descendants(
    tree: &LayoutTree,
    node_index: usize,
    content_box_pos: LogicalPosition,
    calculated_positions: &mut super::PositionVec,
) {
    let Some(node) = tree.get(LayoutNodeId::new(node_index)) else {
        return;
    };

    for &child_index in tree.children(node_index) {
        let Some(child_node) = tree.get(LayoutNodeId::new(child_index)) else {
            continue;
        };

        // Use the relative_position that was set during formatting context layout
        let child_rel_pos = tree
            .warm(LayoutNodeId::new(child_index))
            .and_then(|w| w.relative_position)
            .unwrap_or_default();
        let child_abs_pos = LogicalPosition::new(
            content_box_pos.x + child_rel_pos.x,
            content_box_pos.y + child_rel_pos.y,
        );

        super::pos_set(calculated_positions, child_index, child_abs_pos);

        // Calculate child's content-box position for recursion
        let cbp = child_node.box_props.unpack();
        let child_content_box_pos = LogicalPosition::new(
            child_abs_pos.x + cbp.border.left + cbp.padding.left,
            child_abs_pos.y + cbp.border.top + cbp.padding.top,
        );

        // Recurse to grandchildren
        position_bfc_child_descendants(
            tree,
            child_index,
            child_content_box_pos,
            calculated_positions,
        );
    }
}

/// How many indices [`is_one_of_sorted`] compared on this thread: what the size
/// sweep of the tests reads (`audit_tests::a3_solver`) to say that a block of
/// many absolutely positioned children is not scanned once per child.
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static CHILD_LOOKUP_STEPS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// Whether `index` is one of `sorted`, layout indices in ascending order.
fn is_one_of_sorted(sorted: &[usize], index: usize) -> bool {
    sorted
        .binary_search_by(|probe| {
            #[cfg(test)]
            CHILD_LOOKUP_STEPS.with(|n| n.set(n.get() + 1));
            probe.cmp(&index)
        })
        .is_ok()
}

/// Processes out-of-flow children (absolute/fixed positioned elements).
///
/// Out-of-flow elements don't appear in `layout_output.positions` but still need
/// a static position for when no explicit offsets are specified: the one the
/// formatting context recorded (`LayoutOutput::static_positions`, relative to
/// the parent's content box - where the box would have been in the flow),
/// else the parent's content-box origin.
fn process_out_of_flow_children<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &mut LayoutTree,
    text_cache: &mut TextLayoutCache,
    node_index: usize,
    self_content_box_pos: LogicalPosition,
    static_positions: &BTreeMap<usize, LogicalPosition>,
    cb: &super::geometry::ContainingBlock,
    calculated_positions: &mut super::PositionVec,
    reflow_needed_for_scrollbars: &mut bool,
    float_cache: &mut HashMap<usize, fc::FloatingContext>,
) -> Result<()> {
    // "Is this box one of the children" is asked by binary search in a sorted
    // copy of the children, made once. Asked with `children.contains(index)`
    // for every recorded static position, a block of k absolutely positioned
    // children - `fc::layout_bfc` records a static position for each - compared
    // k * k / 2 indices: 72 million at the map editor's 12,000 labels.
    let sorted_children: Vec<usize> = if static_positions.is_empty() {
        Vec::new()
    } else {
        let mut sorted = tree.children(node_index).to_vec();
        sorted.sort_unstable();
        sorted
    };
    // Collect out-of-flow children (those not already positioned)
    let out_of_flow_children: Vec<(usize, Option<NodeId>)> = {
        let current_node = tree
            .get(LayoutNodeId::new(node_index))
            .ok_or(LayoutError::InvalidTree)?;
        // Its children - and the boxes taken out of the inline boxes of its
        // inline formatting context, whose static positions it recorded
        // too (`fc::out_of_flow_static_positions`): no one else lays those
        // out, an inline box is not laid out as a subtree of its own.
        let nested = static_positions
            .keys()
            .copied()
            .filter(|index| !is_one_of_sorted(&sorted_children, *index));
        tree.children(node_index)
            .iter()
            .copied()
            .chain(nested)
            .filter_map(|child_index| {
                if super::pos_contains(calculated_positions, child_index) {
                    return None;
                }
                let child = tree.get(LayoutNodeId::new(child_index))?;
                Some((child_index, child.dom_node_id))
            })
            .collect()
    };

    for (child_index, child_dom_id_opt) in out_of_flow_children {
        let Some(child_dom_id) = child_dom_id_opt else {
            continue;
        };

        let position_type = get_position_type(ctx.styled_dom, Some(child_dom_id));
        if position_type != LayoutPosition::Absolute && position_type != LayoutPosition::Fixed {
            continue;
        }
        // A `::marker` box carries its LIST ITEM's DOM node, so an
        // absolutely positioned item made its marker look positioned too.
        // Every marker is laid out by its item's flow: one that rides the
        // item's first line with that line, one with no line box at the
        // item's content start (`fc::layout_bfc`).
        if fc::is_marker_box(tree, child_index) {
            continue;
        }

        // Its static position: where the parent's flow would have put it,
        // else the parent's content-box origin.
        let static_pos = static_positions
            .get(&child_index)
            .map_or(self_content_box_pos, |rel| {
                LogicalPosition::new(
                    self_content_box_pos.x + rel.x,
                    self_content_box_pos.y + rel.y,
                )
            });
        super::pos_set(calculated_positions, child_index, static_pos);
        // ...and kept relative to the parent like an in-flow child's: a
        // parent laid out at a provisional origin and moved afterwards
        // re-derives its children from `relative_position`
        // (`position_bfc_child_descendants`), which put the box back at the
        // parent's content-box origin - over the paragraph before it (WPT
        // css/CSS2/tables/height-table-cell-001). Only a recorded one: a
        // flex / grid container's taffy already wrote its children's.
        if let Some(rel) = static_positions.get(&child_index) {
            // Relative to ITS parent's content box: this node's, or that of
            // the inline box it stands in.
            let parent = fc::inline_parent_offset(tree, node_index, child_index);
            if let Some(warm) = tree.warm_mut(LayoutNodeId::new(child_index)) {
                warm.relative_position = Some(LogicalPosition::new(rel.x - parent.x, rel.y - parent.y));
            }
        }

        // Perform full layout for the absolutely positioned child so its
        // inline_layout_result is populated (text rendering needs this).
        // The containing block for abs-pos is the parent's padding box.
        calculate_layout_for_subtree(
            ctx,
            tree,
            text_cache,
            child_index,
            static_pos,
            cb,
            calculated_positions,
            reflow_needed_for_scrollbars,
            float_cache,
            ComputeMode::PerformLayout,
        )?;
    }

    Ok(())
}

/// Recursive, top-down pass to calculate used sizes and positions for a given subtree.
/// This is the single, authoritative function for in-flow layout.
///
/// Uses the per-node multi-slot cache (inspired by Taffy's 9+1 architecture) to
/// avoid O(n²) complexity. Each node has 9 measurement slots + 1 full layout slot.
///
/// ## Two-Mode Architecture (CSS Two-Pass Layout)
///
/// `compute_mode` determines behavior:
///
/// - **`ComputeSize`** (BFC Pass 1 — sizing): Computes only the node's border-box size. On cache
///   hit from measurement slots, sets `used_size` and returns immediately — no child positioning.
///   This is the key to O(n) two-pass BFC: Pass 1 fills measurement caches cheaply.
///
/// - **`PerformLayout`** (BFC Pass 2 — positioning): Computes size AND positions all children. On
///   cache hit from layout slot, applies cached child positions recursively. When Pass 2 provides
///   the same constraints as Pass 1, the "result matches request" optimization triggers automatic
///   cache hits.
///
/// ## Cache Hit Rates (Taffy's "result matches request" optimization)
///
/// When Pass 1 measures a node with `available_size` A and gets `result_size` R,
/// then Pass 2 provides R as a `known_dimension`, `get_size()` / `get_layout()`
/// recognize R == `cached.result_size` as a cache hit. This is the fundamental
/// mechanism ensuring O(n) total complexity across both passes.
#[allow(clippy::implicit_hasher)] // internal helper; only ever called with the default-hasher HashMap/HashSet
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine (one branch per case)
/// # Errors
///
/// Returns a `LayoutError` if laying out the subtree fails.
pub fn calculate_layout_for_subtree<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &mut LayoutTree,
    text_cache: &mut TextLayoutCache,
    node_index: usize,
    containing_block_pos: LogicalPosition,
    cb: &super::geometry::ContainingBlock,
    calculated_positions: &mut super::PositionVec,
    reflow_needed_for_scrollbars: &mut bool,
    float_cache: &mut HashMap<usize, fc::FloatingContext>,
    compute_mode: ComputeMode,
) -> Result<()> {
    calculate_layout_for_subtree_fragment(
        ctx,
        tree,
        text_cache,
        node_index,
        containing_block_pos,
        cb,
        calculated_positions,
        reflow_needed_for_scrollbars,
        float_cache,
        compute_mode,
        None,
        None,
    )
}

/// [`calculate_layout_for_subtree`] + the K30b fragment channel: `fragment`
/// arms this subtree's fragmentainer (space + optional resume token, riding
/// `LayoutConstraints.fragmentainer` — design §4.3/4.4); `fragment_out`
/// receives the subtree's outgoing [`BreakToken`], `None` = finished.
/// Existing callers use the plain wrapper (both channels `None` — the
/// continuous path is bit-identical by construction).
#[allow(clippy::too_many_arguments)]
pub fn calculate_layout_for_subtree_fragment<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &mut LayoutTree,
    text_cache: &mut TextLayoutCache,
    node_index: usize,
    containing_block_pos: LogicalPosition,
    cb: &super::geometry::ContainingBlock,
    calculated_positions: &mut super::PositionVec,
    reflow_needed_for_scrollbars: &mut bool,
    float_cache: &mut HashMap<usize, fc::FloatingContext>,
    compute_mode: ComputeMode,
    fragment: Option<fc::FragmentainerSpace<'_>>,
    fragment_out: Option<&mut Option<crate::solver3::break_token::BreakToken>>,
) -> Result<()> {
    // A visit that wrote into the tree - below this node or into the node -
    // left its subtree other than the positioning pass's last interior run
    // left it: that run's entry no longer describes it ([`AbsInterior`]).
    // Every visit of a node comes through here, the recursion's included.
    let writes_before = ctx.cache_map.tree_writes;
    let result = calculate_layout_for_subtree_visit_counted(
        ctx,
        tree,
        text_cache,
        node_index,
        containing_block_pos,
        cb,
        calculated_positions,
        reflow_needed_for_scrollbars,
        float_cache,
        compute_mode,
        fragment,
        fragment_out,
    );
    let writes = ctx.cache_map.tree_writes;
    if writes != writes_before {
        // ...but for a hit that changed this node's own size alone
        // (`LayoutCacheMap::own_size_write`).
        let own_size_alone = writes == writes_before.wrapping_add(1)
            && ctx.cache_map.own_size_write == Some((node_index, writes));
        if !own_size_alone {
            if let Some(entry) = ctx.cache_map.entries.get_mut(node_index) {
                entry.abs_interior = None;
            }
        }
    }
    result
}

/// Whether `held` is exactly `size`, bit for bit (`LogicalSize`'s own
/// equality is quantized).
fn holds_size(held: Option<LogicalSize>, size: LogicalSize) -> bool {
    held.is_some_and(|h| {
        h.width.to_bits() == size.width.to_bits() && h.height.to_bits() == size.height.to_bits()
    })
}

/// Whether `held` is exactly `value`, bit for bit, or both are none.
fn holds_f32(held: Option<f32>, value: Option<f32>) -> bool {
    held.map(f32::to_bits) == value.map(f32::to_bits)
}

/// Whether `held` is exactly `position`, bit for bit.
fn holds_position(held: Option<LogicalPosition>, position: LogicalPosition) -> bool {
    held.is_some_and(|h| {
        h.x.to_bits() == position.x.to_bits() && h.y.to_bits() == position.y.to_bits()
    })
}

/// Whether `held` is exactly `scrollbars`, field for field.
fn holds_scrollbars(held: Option<&ScrollbarRequirements>, scrollbars: &ScrollbarRequirements) -> bool {
    held.is_some_and(|h| {
        h.needs_horizontal == scrollbars.needs_horizontal
            && h.needs_vertical == scrollbars.needs_vertical
            && h.bar_kind == scrollbars.bar_kind
            && h.scrollbar_width.to_bits() == scrollbars.scrollbar_width.to_bits()
            && h.scrollbar_height.to_bits() == scrollbars.scrollbar_height.to_bits()
            && h.visual_width_px.to_bits() == scrollbars.visual_width_px.to_bits()
    })
}

/// [`calculate_layout_for_subtree_fragment`] proper: one visit of a node.
/// Called by nothing else, so that every visit is counted there.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine (one branch per case)
fn calculate_layout_for_subtree_visit_counted<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &mut LayoutTree,
    text_cache: &mut TextLayoutCache,
    node_index: usize,
    containing_block_pos: LogicalPosition,
    cb: &super::geometry::ContainingBlock,
    calculated_positions: &mut super::PositionVec,
    reflow_needed_for_scrollbars: &mut bool,
    float_cache: &mut HashMap<usize, fc::FloatingContext>,
    compute_mode: ComputeMode,
    fragment: Option<fc::FragmentainerSpace<'_>>,
    mut fragment_out: Option<&mut Option<crate::solver3::break_token::BreakToken>>,
) -> Result<()> {
    // Legacy flattened view for the cache keys and the not-yet-migrated
    // consumers in this body; the typed `cb` travels to sizing and recursion.
    let containing_block_size = cb.flattened();
    // What the node's layout is cached under: the block, or for a subtree
    // that lays out alike at every definite height, the block's width alone
    // (`cache_key_block`). Fragment passes are never cached.
    let cache_key_size = if fragment.is_none() && node_index < ctx.cache_map.entries.len() {
        cache_key_block(ctx, tree, node_index, containing_block_size)
    } else {
        containing_block_size
    };
    // [g147b az-web-lift DIAG] per-node calculate_layout_for_subtree entry (0x60980+slot): records
    // the last compute_mode that reached this node (PerformLayout=2 wins, runs after
    // ComputeSize=1). If a div shows 0x...0002 here but its layout_formatting_context marker
    // (0x609A0+) is UNSET → positioning reached calculate but short-circuited (cache hit)
    // before dispatching to the formatting context.
    #[cfg(feature = "web_lift")]
    unsafe {
        let m = match compute_mode {
            ComputeMode::PerformLayout => 0xC0DE0002u32,
            _ => 0xC0DE0001u32,
        };
        crate::az_mark((0x60980 + (node_index & 7) * 4) as u32, (m) as u32);
    }
    let _probe = match compute_mode {
        ComputeMode::ComputeSize => crate::probe::Probe::span("size_node"),
        ComputeMode::PerformLayout => crate::probe::Probe::span("pos_node"),
    };
    // HIT path; 0x60 = reached cache-miss compute.) Distinguishes stub/not-entered vs an
    // early Err in the cache-check vs the compute path.
    // === PER-NODE CACHE CHECK (Taffy-inspired 9+1 slot cache) ===
    //
    // Two-mode cache lookup (CSS two-pass architecture):
    //
    // ComputeSize (Pass 1 — sizing):
    //   1. Check measurement slots (get_size) → if hit, set used_size and return. No child
    //      positioning needed — we only need the node's border-box size.
    //   2. Fall back to layout slot → if hit, extract size from full layout result.
    //
    // PerformLayout (Pass 2 — positioning):
    //   1. Check layout slot (get_layout) → if hit, apply cached child positions.
    //   2. No fallback to measurement slots (we need full positions, not just size).
    //
    // This split is critical for O(n) two-pass BFC:
    // - Pass 1 populates measurement slots (cheap: no absolute positioning)
    // - Pass 2 hits layout slot or re-computes with positions
    // NG rule (design doc §1.3 / research §2.1): the layout-result cache is
    // BYPASSED for fragment passes — the fragmentainer (remaining extent +
    // resume token) is not part of the cache key, so a hit would return the
    // CONTINUOUS geometry and silently skip breaking. Fragment results are
    // also never STORED (they would poison the continuous cache).
    // Both modes: a block container sizes its in-flow children in its
    // Pass 1 (`ComputeSize`) against the block that decides their size, and
    // only applies positions afterwards. Flex and grid items never pass
    // through here (taffy lays them out directly), and a dirty flex item is
    // promoted to its container before it could be a layout root.
    if fragment.is_none() && node_index < ctx.cache_map.entries.len() {
        ctx.cache_map.entries[node_index].last_containing_block = Some(*cb);
    }
    if fragment.is_none() && node_index < ctx.cache_map.entries.len() {
        match compute_mode {
            ComputeMode::ComputeSize => {
                // ComputeSize: check the measurement slot for THIS constraint
                // shape (Taffy's 9-slot scheme, wired 2026-08-08). The measure
                // visit (indefinite height) and the final visit (definite
                // height) land in different slots, so neither evicts the
                // other — the slot-0 collapse made every visit a miss.
                let (size_slot, size_key) = NodeCache::classify_size_key(cb, cache_key_size);
                // This is the node's layout (its parent's Pass 1; the children
                // are only positioned after), and whatever it leaves behind
                // may be what the page keeps - a final layout further up can
                // be served from a cache that a pass inside a MEASURE filled.
                // So a hit must describe what the subtree holds now
                // ([`NodeCache::holds`]). AzContacts' search field, measured
                // at 148 px and then at 6 px by its flex-grow block's probes,
                // was served the 148 px entry by the block's final layout and
                // kept the 6 px input the last probe had laid out inside it.
                let entry = &ctx.cache_map.entries[node_index];
                let sizing_hit = entry
                    .find_size(size_slot, size_key)
                    .filter(|&(found_in, hit)| entry.holds(found_in, hit.available_size))
                    .map(|(_, hit)| *hit);
                if let Some(cached_sizing) = sizing_hit {
                    // SIZING CACHE HIT — set used_size and return immediately.
                    // No child positioning needed in ComputeSize mode.
                    drop(crate::probe::Probe::span("size_cache_hit_sizing"));
                    // Whether the hit finds the node as it leaves it
                    // (`LayoutCacheMap::tree_writes`).
                    let mut as_found = true;
                    if let Some(node) = tree.get_mut(LayoutNodeId::new(node_index)) {
                        as_found &= holds_size(node.used_size, cached_sizing.result_size);
                        node.used_size = Some(cached_sizing.result_size);
                    }
                    if let Some(warm) = tree.warm_mut(LayoutNodeId::new(node_index)) {
                        as_found &= holds_f32(
                            warm.escaped_top_margin,
                            cached_sizing.escaped_top_margin,
                        ) && holds_f32(
                            warm.escaped_bottom_margin,
                            cached_sizing.escaped_bottom_margin,
                        ) && holds_f32(warm.baseline, cached_sizing.baseline);
                        warm.escaped_top_margin = cached_sizing.escaped_top_margin;
                        warm.escaped_bottom_margin = cached_sizing.escaped_bottom_margin;
                        warm.baseline = cached_sizing.baseline;
                    }
                    if !as_found {
                        ctx.cache_map.tree_writes = ctx.cache_map.tree_writes.wrapping_add(1);
                    }
                    return Ok(());
                }
                // Fall through to layout slot check
                let layout_hit = ctx.cache_map.entries[node_index]
                    .get_layout(size_slot, cache_key_size)
                    .cloned();
                if let Some(cached_layout) = layout_hit {
                    // Layout slot hit in ComputeSize mode — extract size only
                    drop(crate::probe::Probe::span("size_cache_hit_layout"));
                    let mut as_found = true;
                    if let Some(node) = tree.get_mut(LayoutNodeId::new(node_index)) {
                        as_found &= holds_size(node.used_size, cached_layout.result_size);
                        node.used_size = Some(cached_layout.result_size);
                    }
                    if let Some(warm) = tree.warm_mut(LayoutNodeId::new(node_index)) {
                        as_found &= holds_size(
                            warm.overflow_content_size,
                            cached_layout.content_size,
                        ) && holds_scrollbars(
                            warm.scrollbar_info.as_ref(),
                            &cached_layout.scrollbar_info,
                        );
                        warm.overflow_content_size = Some(cached_layout.content_size);
                        warm.scrollbar_info = Some(cached_layout.scrollbar_info);
                    }
                    if !as_found {
                        ctx.cache_map.tree_writes = ctx.cache_map.tree_writes.wrapping_add(1);
                    }
                    return Ok(());
                }
                // [g147c az-web-lift DIAG] ComputeSize cache MISS for this node (0x60A60+slot): the
                // compute path WILL run → layout_formatting_context should fire. If a div is sized
                // by Pass-1 (0x60A40 set) but this miss-flag is UNSET →
                // calculate(child,ComputeSize) hit the cache instead (so
                // layout_formatting_context/layout_ifc were skipped).
                #[cfg(feature = "web_lift")]
                unsafe {
                    crate::az_mark((0x60A60 + (node_index & 7) * 4) as u32, (0xC0DE0001) as u32);
                }
                // Miss triage (AZ_PROFILE=cpu): a steady-state resize showed
                // 1020/1020 misses — this names WHICH failure it is. "empty"
                // = slot never stored / cleared (invalidation or remap loss);
                // "sizekey" = an entry exists but was stored under different
                // constraints (the slot-0 collapse overwriting, or a genuine
                // containing-block change); "laykey" = only the layout slot
                // exists and its key mismatches.
                {
                    let e = &ctx.cache_map.entries[node_index];
                    let reason = if let Some(m) = e.measure_entries[size_slot].as_ref() {
                        let dw = (size_key.width - m.available_size.width).abs();
                        let dh = (size_key.height - m.available_size.height).abs();
                        if dw >= CACHE_SIZE_EPSILON && dh >= CACHE_SIZE_EPSILON {
                            "size_cache_miss_sizekey_both"
                        } else if dw >= CACHE_SIZE_EPSILON {
                            "size_cache_miss_sizekey_w"
                        } else {
                            // Which SIDE of the height pair is the indefinite
                            // sentinel? q∞/s∞ = the measure-vs-final ping-pong
                            // (one slot alternating between an indefinite
                            // measure query and a definite final query);
                            // finite/finite = a genuinely changed containing
                            // block height.
                            const BIG: f32 = 1.0e9;
                            let qi = size_key.height >= BIG || !size_key.height.is_finite();
                            let si = m.available_size.height >= BIG
                                || !m.available_size.height.is_finite();
                            match (qi, si) {
                                (true, false) => "size_cache_miss_sizekey_h_qinf",
                                (false, true) => "size_cache_miss_sizekey_h_sinf",
                                (true, true) => "size_cache_miss_sizekey_h_bothinf",
                                (false, false) => "size_cache_miss_sizekey_h_finite",
                            }
                        }
                    } else if e.layout_entry.is_some() {
                        "size_cache_miss_laykey"
                    } else {
                        "size_cache_miss_empty"
                    };
                    drop(crate::probe::Probe::span(reason));
                }
                drop(crate::probe::Probe::span("size_cache_miss"));
            }
            ComputeMode::PerformLayout => {
                // PerformLayout: check layout slot (the single "full layout" slot)
                let (size_slot, _) = NodeCache::classify_size_key(cb, cache_key_size);
                let layout_hit = ctx.cache_map.entries[node_index]
                    .get_layout(size_slot, cache_key_size)
                    .cloned();
                if let Some(cached_layout) = layout_hit {
                    drop(crate::probe::Probe::span("pos_cache_hit"));
                    // LAYOUT CACHE HIT — apply cached results with child positions
                    // Whether the hit finds the node and its children's
                    // offsets as it leaves them (`LayoutCacheMap::tree_writes`).
                    let mut as_found = true;
                    let mut size_as_found = true;
                    if let Some(node) = tree.get_mut(LayoutNodeId::new(node_index)) {
                        size_as_found = holds_size(node.used_size, cached_layout.result_size);
                        node.used_size = Some(cached_layout.result_size);
                    }
                    if let Some(warm) = tree.warm_mut(LayoutNodeId::new(node_index)) {
                        as_found &= holds_size(
                            warm.overflow_content_size,
                            cached_layout.content_size,
                        ) && holds_scrollbars(
                            warm.scrollbar_info.as_ref(),
                            &cached_layout.scrollbar_info,
                        );
                        warm.overflow_content_size = Some(cached_layout.content_size);
                        warm.scrollbar_info = Some(cached_layout.scrollbar_info);
                    }
                    if !as_found || !size_as_found {
                        ctx.cache_map.tree_writes = ctx.cache_map.tree_writes.wrapping_add(1);
                        if as_found {
                            ctx.cache_map.own_size_write =
                                Some((node_index, ctx.cache_map.tree_writes));
                        }
                    }

                    let box_props = tree
                        .get(LayoutNodeId::new(node_index))
                        .map_or_default(|n| n.box_props.unpack());
                    let writing_mode = tree
                        .warm(LayoutNodeId::new(node_index))
                        .map_or_default(|w| w.computed_style.writing_mode);
                    let self_content_box_pos =
                        calculate_content_box_pos(containing_block_pos, &box_props);

                    // A flex or grid container's items were laid out by taffy
                    // together with the container: their sizes and positions
                    // are in the tree (the miss path only positions them,
                    // `process_inflow_child`). Re-laying an item out on its own
                    // through `calculate_layout_for_subtree` treated it as a
                    // block with an auto height, so a `flex-grow: 1` pane that
                    // is itself a flex container shrank to its content on the
                    // second pass of a page (tests/flex_items_keep_the_size_
                    // their_container_gave_them.rs, C).
                    let items_laid_out_by_taffy =
                        tree.get(LayoutNodeId::new(node_index)).is_some_and(|n| {
                            matches!(
                                n.formatting_context,
                                FormattingContext::Flex | FormattingContext::Grid
                            )
                        });

                    let laid_out_by_table = tree
                        .get(LayoutNodeId::new(node_index))
                        .is_some_and(|n| matches!(n.formatting_context, FormattingContext::Table));

                    // Apply cached child positions and recurse
                    let result_size = cached_layout.result_size;
                    for (child_index, child_relative_pos) in &cached_layout.child_positions {
                        let child_abs_pos = LogicalPosition::new(
                            self_content_box_pos.x + child_relative_pos.x,
                            self_content_box_pos.y + child_relative_pos.y,
                        );
                        super::pos_set(calculated_positions, *child_index, child_abs_pos);

                        // A table's children (its row groups, rows, column
                        // groups, caption) were placed by the table algorithm
                        // together with the table, and everything below them
                        // carries its relative position (fc.rs
                        // `place_table_grid_boxes`): position them, never lay
                        // a row group out again as a block of its own.
                        if laid_out_by_table {
                            if let Some(child_warm) = tree.warm_mut(LayoutNodeId::new(*child_index))
                            {
                                if !holds_position(child_warm.relative_position, *child_relative_pos)
                                {
                                    ctx.cache_map.tree_writes =
                                        ctx.cache_map.tree_writes.wrapping_add(1);
                                }
                                child_warm.relative_position = Some(*child_relative_pos);
                            }
                            let child_bp = tree
                                .get(LayoutNodeId::new(*child_index))
                                .map_or_default(|c| c.box_props.unpack());
                            position_bfc_child_descendants(
                                tree,
                                *child_index,
                                calculate_content_box_pos(child_abs_pos, &child_bp),
                                calculated_positions,
                            );
                            continue;
                        }

                        if items_laid_out_by_taffy {
                            if let Some(child_warm) = tree.warm_mut(LayoutNodeId::new(*child_index))
                            {
                                if !holds_position(child_warm.relative_position, *child_relative_pos)
                                {
                                    ctx.cache_map.tree_writes =
                                        ctx.cache_map.tree_writes.wrapping_add(1);
                                }
                                child_warm.relative_position = Some(*child_relative_pos);
                            }
                            let (child_bp, child_used_size) = tree
                                .get(LayoutNodeId::new(*child_index))
                                .map_or_default(|c| (c.box_props.unpack(), c.used_size.unwrap_or_default()));
                            position_flex_child_descendants(
                                tree,
                                *child_index,
                                calculate_content_box_pos(child_abs_pos, &child_bp),
                                child_bp.inner_size(child_used_size, writing_mode),
                                calculated_positions,
                            )?;
                            continue;
                        }

                        let inner = box_props.inner_size(result_size, writing_mode);
                        // Subtract scrollbar reservation from the available size
                        // passed to children. This mirrors what layout_bfc does in
                        // the MISS path — without it, a reflow-loop cache hit
                        // would hand children the full content-box width, ignoring
                        // any vertical/horizontal scrollbar that was detected.
                        let child_available_size = cached_layout.scrollbar_info.shrink_size(inner);
                        // A cache-hit parent has a RESOLVED content box, so the
                        // children's containing block is fully definite.
                        let child_cb =
                            super::geometry::ContainingBlock::definite(child_available_size);
                        calculate_layout_for_subtree(
                            ctx,
                            tree,
                            text_cache,
                            *child_index,
                            child_abs_pos,
                            &child_cb,
                            calculated_positions,
                            reflow_needed_for_scrollbars,
                            float_cache,
                            compute_mode,
                        )?;
                    }

                    return Ok(());
                }
            }
        }
    }

    // === CACHE MISS — compute layout ===
    if compute_mode == ComputeMode::PerformLayout {
        drop(crate::probe::Probe::span("pos_cache_miss"));
    }
    // The node is laid out: its subtree is written (`LayoutCacheMap::tree_writes`).
    ctx.cache_map.tree_writes = ctx.cache_map.tree_writes.wrapping_add(1);

    // returned Ok; 0x64 = layout_formatting_context returned Ok. Last value before the
    // Err pins the failing phase (fires per recursive node; bare body is shallow).
    // Phase 1: Prepare layout context (calculate used size, constraints)
    let PreparedLayoutContext {
        mut constraints,
        dom_id,
        writing_mode,
        mut final_used_size,
        box_props,
    } = {
        let _p = crate::probe::Probe::span("prepare_layout_context");
        prepare_layout_context(ctx, tree, node_index, cb)?
    };
    // K30b: arm this subtree's fragmentainer (None on the continuous path).
    if let Some(fs) = fragment {
        constraints.fragmentainer = Some(fs);
    }

    // Phase 1.5: Update used_size BEFORE calling layout_formatting_context.
    //
    // When a node is cloned from the old tree (clone_node_from_old), its used_size
    // retains the value from the previous layout pass. If the containing block changed
    // (e.g. viewport resize), the stale used_size would cause layout_bfc() to compute
    // an incorrect children_containing_block_size. By updating used_size here, we ensure
    // that layout_bfc reads the freshly resolved size from prepare_layout_context.
    {
        let is_table_cell = tree
            .get(LayoutNodeId::new(node_index))
            .is_some_and(|n| matches!(n.formatting_context, FormattingContext::TableCell));
        if !is_table_cell {
            if let Some(node) = tree.get_mut(LayoutNodeId::new(node_index)) {
                node.used_size = Some(final_used_size);
            }
        }
    }

    // Phase 2: Layout children using the formatting context
    let layout_result = {
        let _p = crate::probe::Probe::span("layout_formatting_context");
        layout_formatting_context(ctx, tree, text_cache, node_index, &constraints, float_cache)?
    };
    // K30b: hand the subtree's resume state up (None = finished).
    if let Some(slot) = fragment_out {
        slot.clone_from(&layout_result.outgoing_token);
    }
    let content_size = layout_result.output.overflow_size;
    // For the scroll bars and the scroll range, never for the size of the box.
    let reach = super::visible_overflow::reach_of_children(
        ctx.styled_dom,
        tree,
        node_index,
        &layout_result.output.positions,
    );
    // A descendant discovered a space-reserving scrollbar while being sized
    // against the unreserved width. Hand the need to the document-level loop.
    if layout_result.scrollbar_reflow_needed {
        *reflow_needed_for_scrollbars = true;
    }
    // Whether the pass that reflow runs has to lay this node out again: a
    // scrollbar in its in-flow subtree (here), its own (Phase 3) or one under
    // an out-of-flow child (Phase 7) asked for it, so what this visit computes
    // is the layout from BEFORE that gutter - never to be served from the
    // cache (see the store at the end).
    let mut superseded_by_reflow = layout_result.scrollbar_reflow_needed;

    // If layout_formatting_context adjusted this node's used_size (e.g.
    // layout_flex_grid auto-applying box-sizing:border-box on the root),
    // propagate that back into final_used_size so Phase 3 (scrollbars),
    // Phase 4 (final write), and the self_content_box_pos calculation all
    // see the same border-box that the children were laid out inside.
    if let Some(adjusted) = tree
        .get(LayoutNodeId::new(node_index))
        .and_then(|n| n.used_size)
    {
        final_used_size = adjusted;
    }

    // Phase 2.5: Resolve 'auto' main-axis size based on content
    // For anonymous boxes, use default styled node state
    let styled_node_state = dom_id
        .and_then(|id| ctx.styled_dom.styled_nodes.as_container().get(id).cloned())
        .map_or_default(|n| n.styled_node_state);

    let css_height: MultiValue<LayoutHeight> = match dom_id {
        Some(id) => get_css_height(ctx.styled_dom, id, &styled_node_state),
        None => MultiValue::Auto, // Anonymous boxes have auto height
    };

    // +spec:overflow:44ef3b - scroll container detection: overflow scroll/auto makes box a scroll
    // container A box whose BLOCK (height) axis scrolls must NOT expand to fit content —
    // its height comes from the containing block and the overflow scrolls. But
    // that gate is per-AXIS: `overflow-x` / `overflow-y` are PHYSICAL, so only a
    // VERTICAL scroll container (`overflow-y: scroll|auto`) fixes the height.
    // A purely HORIZONTAL scroll container — e.g. a single-line text field with
    // `overflow-x: auto, overflow-y: hidden` — must still grow its height to the
    // text line. Gating on EITHER axis collapsed such a field to zero height, so
    // its overflowing line was never measured and it never became a scroll box
    // the caret-reveal could shift (the append-only caret bug).
    //
    // Exception: if the containing block height is infinite (unconstrained),
    // we must still grow, since you can't scroll inside an infinitely tall box.
    let scrolls_vertically = dom_id.is_some_and(|id| {
        let ov_y = get_overflow_y(ctx.styled_dom, id, &styled_node_state);
        matches!(
            ov_y,
            MultiValue::Exact(LayoutOverflow::Scroll | LayoutOverflow::Auto)
        )
    });

    // CSS 2.2 10.5: a percentage height against a containing block whose
    // height is not definite (it depends on content) computes to `auto` -
    // the box is as tall as its content, exactly like an auto height. Sizing
    // (`calculate_used_size_for_node`) could only give it a pre-layout
    // estimate (`intrinsic.max_content_height`, 0 where the intrinsic pass
    // short-circuits); the laid-out content decides here.
    let percentage_height_is_auto = super::sizing::percentage_height_computes_to_auto(
        css_height.as_exact(),
        cb.height.is_definite(),
    );

    // A scroll container keeps the height it was given only where its
    // height is someone else's answer: a flex or grid item (the container's
    // algorithm sized it, and a scroll container's automatic minimum size is
    // 0) and an out-of-flow box with both `top` and `bottom` (CSS 2.2 10.6.4).
    // With only one of them, the box is as tall as its content. In block flow - a page's
    // box, the root of a popover - an auto height is the content's height,
    // clamped by max-height below, and only what exceeds THAT scrolls (CSS
    // 2.2 10.6.3, 10.7). Taking the containing block's leftover instead
    // collapsed an `overflow: auto` box with nothing above it to 0 px.
    let out_of_flow =
        dom_id.filter(|id| super::layout_tree::is_out_of_flow_positioned(ctx.styled_dom, *id));
    let height_given_from_outside = if out_of_flow.is_some() {
        let insets = super::positioning::resolve_position_offsets(
            ctx.styled_dom,
            out_of_flow,
            containing_block_size,
            ctx.viewport_size,
        );
        insets.top.is_some() && insets.bottom.is_some()
    } else {
        tree.get(LayoutNodeId::new(node_index))
            .and_then(|n| n.parent)
            .and_then(|p| tree.get(LayoutNodeId::new(p)))
            .is_some_and(|p| {
                matches!(
                    p.formatting_context,
                    FormattingContext::Flex | FormattingContext::Grid
                )
            })
    };

    let (is_container, is_root) = tree
        .get(LayoutNodeId::new(node_index))
        .map_or((false, false), |n| {
            let container = matches!(
                n.formatting_context,
                FormattingContext::Flex | FormattingContext::Grid
            );
            (container, n.parent.is_none())
        });

    if should_use_content_height(&css_height) || percentage_height_is_auto {
        let skip_expansion = scrolls_vertically
            && height_given_from_outside
            && containing_block_size.height.is_finite()
            && containing_block_size.height > 0.0;

        if !skip_expansion {
            // A flex or grid container has taken the bar into its own size (`taffy_bridge`).
            let bar = match dom_id {
                Some(id) if !is_container && writing_mode == LayoutWritingMode::HorizontalTb => {
                    horizontal_bar_at_the_foot(
                        ctx,
                        id,
                        &styled_node_state,
                        super::visible_overflow::ContentSpan::of(content_size, reach, &box_props, false)
                            .for_bars
                            .width,
                        box_props.inner_size(final_used_size, writing_mode).width,
                    )
                }
                _ => 0.0,
            };
            final_used_size = apply_content_based_height(
                final_used_size,
                LogicalSize::new(content_size.width, content_size.height + bar),
                tree,
                node_index,
                writing_mode,
            )?;
            // CSS 2.2 10.7: the content height is only the TENTATIVE auto
            // height - `max-height`, then `min-height`, clamp it. The sizing
            // pass clamped the pre-layout placeholder, and the content-based
            // height above replaces that placeholder with the larger of the
            // two, so without this a `max-height: 0; overflow: hidden` mail
            // preheader stood as tall as its text. Not for the table boxes:
            // min/max-height on tables, rows, row groups and cells is
            // undefined in CSS 2.2 (17.5.3), and Chrome ignores max-height
            // there; nor for an inline box, which has no height property
            // (by its `display`: `FormattingContext::Inline` is also a BLOCK
            // that establishes an inline formatting context - the preheader
            // div itself).
            let clamps = tree.get(LayoutNodeId::new(node_index)).is_some_and(|n| {
                !matches!(
                    n.formatting_context,
                    FormattingContext::Table
                        | FormattingContext::TableRowGroup
                        | FormattingContext::TableRow
                        | FormattingContext::TableCell
                        | FormattingContext::TableColumnGroup
                )
            });
            let inline_box = dom_id.is_some_and(|id| {
                matches!(
                    get_display_property(ctx.styled_dom, Some(id)),
                    MultiValue::Exact(LayoutDisplay::Inline)
                )
            });
            if let (true, false, Some(id)) = (clamps, inline_box, dom_id) {
                let horizontal = matches!(writing_mode, LayoutWritingMode::HorizontalTb);
                let cb_extent = if horizontal {
                    cb.height.definite()
                } else {
                    cb.width.definite()
                };
                let clamped = super::sizing::clamp_auto_block_size(
                    ctx.styled_dom,
                    id,
                    &styled_node_state,
                    final_used_size.main(writing_mode),
                    cb_extent.unwrap_or(f32::NAN),
                    &box_props,
                    horizontal,
                    ctx.viewport_size,
                );
                final_used_size = final_used_size.with_main(writing_mode, clamped);
            }
        }
    }

    // The bars, and how far the box scrolls, are read off the extent of its content in the CONTENT box, as `layout_bfc`
    // reports it. `layout_flex_grid` reports it in the padding box: a container in block flow with `padding: 10px;
    // overflow: auto` got a bar for its own 20 px of padding, with nothing to scroll to. The root's extent is the
    // viewport's (`viewport_scroll_extent`), its padding included.
    let content_size = if is_container && !is_root {
        LogicalSize::new(
            (content_size.width - box_props.padding.left - box_props.padding.right).max(0.0),
            (content_size.height - box_props.padding.top - box_props.padding.bottom).max(0.0),
        )
    } else {
        content_size
    };
    let is_viewport = dom_id
        .is_some_and(|id| super::scrollbar::is_viewport_scroller(ctx.styled_dom.dom_id, id));
    let span =
        super::visible_overflow::ContentSpan::of(content_size, reach, &box_props, is_viewport);
    let content_size = span.whole;

    // Phase 3: Scrollbar handling
    // Anonymous boxes don't have scrollbars
    let skip_scrollbar_check = ctx.fragmentation_context.is_some();
    let scrollbar_info = dom_id.map_or_else(ScrollbarRequirements::default, |id| {
        compute_scrollbar_info(
            ctx,
            id,
            &styled_node_state,
            span.for_bars,
            &box_props,
            final_used_size,
            writing_mode,
        )
    });

    // A reflow is for laying the children out again inside a box that
    // CHANGED SIZE. If this node's formatting context already took exactly
    // this gutter out of their containing block - which `overflow: scroll`
    // does on the very first pass, the bar being there whether or not
    // anything overflows - there is nothing to lay out again, and asking for
    // a pass anyway made every document holding a `scroll` box do its whole
    // layout twice and re-damage what the first pass had already painted.
    let gutter_already_taken = (scrollbar_info.scrollbar_width
        - layout_result.reserved_scrollbar_width)
        .abs()
        < 0.01;
    if !gutter_already_taken
        && check_scrollbar_change(tree, node_index, &scrollbar_info, skip_scrollbar_check)
    {
        *reflow_needed_for_scrollbars = true;
        superseded_by_reflow = true;
    }

    let merged_scrollbar_info = scrollbar_info;
    let content_box_size = box_props.inner_size(final_used_size, writing_mode);
    let inner_size_after_scrollbars = merged_scrollbar_info.shrink_size(content_box_size);

    // Phase 4: Update this node's state
    let self_content_box_pos = {
        {
            let current_node = tree
                .get_mut(LayoutNodeId::new(node_index))
                .ok_or(LayoutError::InvalidTree)?;

            // Table cells get their size from the table layout algorithm, don't overwrite
            let is_table_cell = matches!(
                current_node.formatting_context,
                FormattingContext::TableCell
            );
            if !is_table_cell || current_node.used_size.is_none() {
                current_node.used_size = Some(final_used_size);
            }
        }

        // Update warm fields
        if let Some(warm) = tree.warm_mut(LayoutNodeId::new(node_index)) {
            warm.scrollbar_info = Some(merged_scrollbar_info);
            // Store overflow content size for scroll frame calculation
            // +spec:overflow:f28d6a - hanging glyphs should be ink overflow, not scrollable
            // overflow (not yet subtracted from content_size)
            warm.overflow_content_size = Some(content_size);
        }

        // self_content_box_pos is [CoordinateSpace::Window] - the absolute position of this node's
        // content-box
        let current_node = tree
            .get(LayoutNodeId::new(node_index))
            .ok_or(LayoutError::InvalidTree)?;
        let current_bp = current_node.box_props.unpack();
        let pos = calculate_content_box_pos(containing_block_pos, &current_bp);
        log_content_box_calculation(ctx, node_index, current_node, containing_block_pos, pos);
        pos
    };

    // Phase 5: Determine formatting context type
    let is_flex_or_grid = {
        let node = tree
            .get(LayoutNodeId::new(node_index))
            .ok_or(LayoutError::InvalidTree)?;
        matches!(
            node.formatting_context,
            FormattingContext::Flex | FormattingContext::Grid
        )
    };

    // Phase 6: Process in-flow children
    // Positions in layout_result.output.positions are [CoordinateSpace::Parent] - relative to this
    // node's content-box
    let positions: Vec<_> = layout_result
        .output
        .positions
        .iter()
        .map(|(&idx, &pos)| (idx, pos))
        .collect();

    // Store child positions for cache
    let child_positions_for_cache: Vec<(usize, LogicalPosition)> = positions.clone();

    for (child_index, child_relative_pos) in positions {
        process_inflow_child(
            ctx,
            tree,
            text_cache,
            child_index,
            child_relative_pos,
            self_content_box_pos,
            inner_size_after_scrollbars,
            writing_mode,
            is_flex_or_grid,
            calculated_positions,
            *reflow_needed_for_scrollbars,
            float_cache,
        )?;
    }

    // Phase 7: Process out-of-flow children (absolute/fixed). The node's own
    // used size is resolved by now, so the abs-pos containing block is
    // definite regardless of the constraint this node was measured under.
    let mut out_of_flow_reflow = false;
    process_out_of_flow_children(
        ctx,
        tree,
        text_cache,
        node_index,
        self_content_box_pos,
        &layout_result.output.static_positions,
        &super::geometry::ContainingBlock::definite(inner_size_after_scrollbars),
        calculated_positions,
        &mut out_of_flow_reflow,
        float_cache,
    )?;
    if out_of_flow_reflow {
        *reflow_needed_for_scrollbars = true;
        superseded_by_reflow = true;
    }

    // === STORE RESULT IN PER-NODE CACHE (Taffy-inspired 9+1 slot cache) ===
    // Store both the full layout entry and a sizing measurement entry.
    // This enables O(n) two-pass BFC: Pass 1 populates cache, Pass 2 reads it.
    // Fragment passes never store (NG rule, same as the hit-side gate above:
    // fragment geometry would poison the continuous cache).
    if fragment.is_none() && node_index < ctx.cache_map.entries.len() {
        // ...nor does a visit whose layout the scrollbar reflow replaces, and
        // it drops what an earlier one stored: the subtree no longer holds
        // that. The pass that reserves the gutter has to REACH the box that
        // asked for it, and a cache hit on the way served the layout from
        // before the gutter instead. A layout hit of the box itself (its own
        // key, or a cached parent's content box as large as the box - a
        // full-width box in the body) brought back the content measured at
        // the full width and the horizontal bar decided from it, while the
        // children were laid out again inside the gutter; a size hit of an
        // ancestor laid nothing out again at all. Not cached, the box and
        // every ancestor it reported to are laid out again (their siblings
        // still hit), the box inside its gutter (CSS 2.2 §11.1.1), and its
        // bars are decided from what overflows THAT layout.
        if superseded_by_reflow {
            ctx.cache_map.get_mut(node_index).clear();
            return Ok(());
        }
        let warm_ref = tree.warm(LayoutNodeId::new(node_index));
        let baseline = warm_ref.and_then(|n| n.baseline);
        let escaped_top = warm_ref.and_then(|n| n.escaped_top_margin);
        let escaped_bottom = warm_ref.and_then(|n| n.escaped_bottom_margin);

        // The measurement slot matching THIS constraint shape (same
        // classification as the lookup — the measure visit and the final
        // visit must land in different slots or they evict each other every
        // pass). The canonicalized key replaces the raw containing block so an
        // indefinite axis compares equal next time.
        let (size_slot, size_key) = NodeCache::classify_size_key(cb, cache_key_size);

        // Store in the layout slot (PerformLayout result)
        ctx.cache_map
            .get_mut(node_index)
            .store_layout(LayoutCacheEntry {
                available_size: cache_key_size,
                size_slot,
                result_size: final_used_size,
                content_size,
                child_positions: child_positions_for_cache,
                escaped_top_margin: escaped_top,
                escaped_bottom_margin: escaped_bottom,
                scrollbar_info: merged_scrollbar_info,
            });

        // Also store in that measurement slot.
        ctx.cache_map.get_mut(node_index).store_size(
            size_slot,
            SizingCacheEntry {
                available_size: size_key,
                result_size: final_used_size,
                baseline,
                escaped_top_margin: escaped_top,
                escaped_bottom_margin: escaped_bottom,
            },
        );
    }

    Ok(())
}

/// Recursively set static positions for out-of-flow descendants without doing layout
/// Recursively positions descendants of Flex/Grid children.
///
/// When a Flex container lays out its children via Taffy, the children have their
/// `used_size` and `relative_position` set, but their GRANDCHILDREN don't have positions
/// in `calculated_positions` yet. This function traverses down the tree and positions
/// all descendants properly.
fn position_flex_child_descendants(
    tree: &mut LayoutTree,
    node_index: usize,
    content_box_pos: LogicalPosition,
    available_size: LogicalSize,
    calculated_positions: &mut super::PositionVec,
) -> Result<()> {
    let children: Vec<usize> = tree.children(node_index).to_vec();

    for &child_index in &children {
        let child_node = tree
            .get(LayoutNodeId::new(child_index))
            .ok_or(LayoutError::InvalidTree)?;
        let child_rel_pos = tree
            .warm(LayoutNodeId::new(child_index))
            .and_then(|w| w.relative_position)
            .unwrap_or_default();
        let child_abs_pos = LogicalPosition::new(
            content_box_pos.x + child_rel_pos.x,
            content_box_pos.y + child_rel_pos.y,
        );

        // Insert position
        super::pos_set(calculated_positions, child_index, child_abs_pos);

        // Get child's content box for recursion
        let cbp = child_node.box_props.unpack();
        let child_writing_mode = tree
            .warm(LayoutNodeId::new(child_index))
            .map_or_default(|w| w.computed_style.writing_mode);
        let child_content_box = LogicalPosition::new(
            child_abs_pos.x + cbp.border.left + cbp.padding.left,
            child_abs_pos.y + cbp.border.top + cbp.padding.top,
        );
        let child_inner_size =
            cbp.inner_size(child_node.used_size.unwrap_or_default(), child_writing_mode);

        // Recurse
        position_flex_child_descendants(
            tree,
            child_index,
            child_content_box,
            child_inner_size,
            calculated_positions,
        )?;
    }

    Ok(())
}

/// Checks if the given CSS height value should use content-based sizing
#[allow(clippy::match_same_arms)] // enum/value mapping/dispatch table: one arm per input variant
                                  // (or cross-type bindings that can't merge)
const fn should_use_content_height(css_height: &MultiValue<LayoutHeight>) -> bool {
    match css_height {
        MultiValue::Auto | MultiValue::Initial | MultiValue::Inherit => {
            // Auto/Initial/Inherit height should use content-based sizing
            true
        }
        MultiValue::Exact(height) => match height {
            LayoutHeight::Auto => {
                // Auto height should use content-based sizing
                true
            }
            // Every length is a definite height, zero and the viewport,
            // print and font units included: sizing resolved it. A closed
            // panel's `height: 0px` stood as tall as its content, and
            // `height: 100vh` grew with it like a min-height. (A percentage
            // against an indefinite containing block is the caller's
            // `percentage_height_computes_to_auto`.)
            LayoutHeight::Px(_) => false,
            LayoutHeight::MinContent | LayoutHeight::MaxContent | LayoutHeight::FitContent(_) => {
                // These are content-based, so they should use the content size
                true
            }
            LayoutHeight::Calc(_) => {
                // Calc expressions are not auto, they compute to a specific value
                false
            }
        },
    }
}

/// Applies content-based height sizing to a node
///
/// **Note**: This function respects min-height/max-height constraints from Phase 1.
///
/// According to CSS 2.2 § 10.7, when height is 'auto', the final height must be
/// `max(min_height`, `min(content_height`, `max_height`)).
///
/// The `used_size` parameter already contains the size constrained by
/// min-height/max-height from the initial sizing pass. We must take the
/// maximum of this constrained size and the new content-based size to ensure
/// min-height is not lost.
fn apply_content_based_height(
    mut used_size: LogicalSize,
    content_size: LogicalSize,
    tree: &LayoutTree,
    node_index: usize,
    writing_mode: LayoutWritingMode,
) -> Result<LogicalSize> {
    let node = tree
        .get(LayoutNodeId::new(node_index))
        .ok_or(LayoutError::InvalidTree)?;
    // A flex or grid container's auto size is its lines' or tracks' (CSS
    // Flexbox 1 §9.4, Grid 1 §12): what taffy computed, and what
    // `layout_flex_grid` already made the used size of every container but the
    // root. `content_size` is taffy's SCROLLABLE overflow - it also holds an
    // item that overhangs by a negative margin or is shifted by `position:
    // relative` - and growing to it made a row 2 px taller than its line for a
    // selected tab reaching down over its strip's rule (the rule moved down
    // with it and stayed visible under the tab). The overflow still scrolls.
    if matches!(
        node.formatting_context,
        FormattingContext::Flex | FormattingContext::Grid
    ) && node.parent.is_some()
    {
        return Ok(used_size);
    }
    let node_props = node.box_props.unpack();
    // `content_size` is `LayoutOutput::overflow_size`, and that is NOT the
    // same extent in every formatting context (`atomic_inline_auto_height`
    // in `fc.rs` tells the same story for atomic inlines): `layout_bfc`
    // reports the CONTENT box, so padding and border are added to reach the
    // border box; `layout_flex_grid` reports taffy's `content_size` with
    // only the leading border stripped — the padding is still inside it,
    // deliberately, because the scrollbar geometry measures in the padding
    // box. Adding the padding to THAT counts it twice: an `inline-flex`
    // button with `padding: 6px 12px` laid out as a BLOCK-level child — of a
    // `flow-root` box, or of a replaced element's interior run (the opengl
    // example's `Button` over its canvas) — came out 40 px instead of the
    // 28 px taffy had sized it to, with its label centred in the 28.
    let main_axis_extra = match node.formatting_context {
        FormattingContext::Flex | FormattingContext::Grid => {
            node_props.border.main_sum(writing_mode)
        }
        _ => node_props.padding.main_sum(writing_mode) + node_props.border.main_sum(writing_mode),
    };

    // CRITICAL: 'old_main_size' holds the size constrained by min-height/max-height from Phase 1
    let old_main_size = used_size.main(writing_mode);
    let new_main_size = content_size.main(writing_mode) + main_axis_extra;

    // Final size = max(min_height_constrained_size, content_size)
    // This ensures that min-height is respected even when content is smaller
    let final_main_size = old_main_size.max(new_main_size);

    used_size = used_size.with_main(writing_mode, final_main_size);

    Ok(used_size)
}

// hash_styled_node_data() removed — replaced by NodeDataFingerprint::compute()

fn calculate_subtree_hash(node_self_hash: u64, child_hashes: &[u64]) -> SubtreeHash {
    let mut hasher = DefaultHasher::new();
    node_self_hash.hash(&mut hasher);
    child_hashes.hash(&mut hasher);
    SubtreeHash(hasher.finish())
}

/// The number of every list item, for the markers layout makes, keyed
/// `(layout node, "list-item")`: what `fc::list_markers` reads. The numbers
/// come from the one counter walk the document's generated content counts
/// with (`azul_core::generated_content::list_item_numbers`: resets, `<ol
/// start / reversed>`, `<li value>`, `counter-increment`, inline list items
/// too); a box shares its element's number (a list item's `::marker` box
/// carries the item's DOM node).
#[allow(clippy::implicit_hasher)] // internal helper; only ever called with the default-hasher
                                  // HashMap/HashSet
pub fn compute_counters(
    styled_dom: &StyledDom,
    tree: &LayoutTree,
    counters: &mut HashMap<(usize, String), i32>,
) {
    let numbers = azul_core::generated_content::list_item_numbers(styled_dom);
    if numbers.is_empty() {
        return;
    }
    for idx in 0..tree.nodes.len() {
        let Some(dom_id) = tree.get(LayoutNodeId::new(idx)).and_then(|n| n.dom_node_id) else {
            continue;
        };
        if let Some(&value) = numbers.get(&dom_id) {
            counters.insert((idx, "list-item".to_string()), value);
        }
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod autotest_generated {
    use azul_core::dom::{Dom, IdOrClass};
    use azul_css::props::{
        basic::{pixel::PixelValue, SizeMetric},
        layout::dimensions::CalcAstItemVec,
    };

    use super::*;
    use crate::solver3::{
        display_list::DisplayList,
        geometry::{EdgeSizes, MarginAuto, PackedBoxProps, ResolvedBoxProps},
        layout_tree::{LayoutNodeCold, LayoutNodeWarm},
        pos_get, PositionVec, POSITION_UNSET,
    };

    // ------------------------------------------------------------------
    // Fixtures
    // ------------------------------------------------------------------

    fn size(w: f32, h: f32) -> LogicalSize {
        LogicalSize::new(w, h)
    }

    fn pos(x: f32, y: f32) -> LogicalPosition {
        LogicalPosition::new(x, y)
    }

    fn sizing_entry(available: LogicalSize, result: LogicalSize) -> SizingCacheEntry {
        SizingCacheEntry {
            available_size: available,
            result_size: result,
            baseline: None,
            escaped_top_margin: None,
            escaped_bottom_margin: None,
        }
    }

    fn layout_entry(available: LogicalSize, result: LogicalSize) -> LayoutCacheEntry {
        LayoutCacheEntry {
            available_size: available,
            size_slot: 0,
            result_size: result,
            content_size: result,
            child_positions: Vec::new(),
            escaped_top_margin: None,
            escaped_bottom_margin: None,
            scrollbar_info: ScrollbarRequirements::default(),
        }
    }

    fn edges(top: f32, right: f32, bottom: f32, left: f32) -> EdgeSizes {
        EdgeSizes {
            top,
            right,
            bottom,
            left,
        }
    }

    fn box_props(margin: EdgeSizes, border: EdgeSizes, padding: EdgeSizes) -> ResolvedBoxProps {
        ResolvedBoxProps {
            margin,
            padding,
            border,
            margin_auto: MarginAuto::default(),
        }
    }

    fn zero_box_props() -> ResolvedBoxProps {
        box_props(
            edges(0.0, 0.0, 0.0, 0.0),
            edges(0.0, 0.0, 0.0, 0.0),
            edges(0.0, 0.0, 0.0, 0.0),
        )
    }

    fn hot(
        parent: Option<usize>,
        dom_node_id: Option<NodeId>,
        used_size: Option<LogicalSize>,
        bp: &ResolvedBoxProps,
    ) -> LayoutNodeHot {
        LayoutNodeHot {
            box_props: PackedBoxProps::pack(bp),
            dom_node_id,
            used_size,
            formatting_context: FormattingContext::Block {
                establishes_new_context: false,
            },
            parent,
        }
    }

    /// Plain hot node with no box props and no DOM id.
    fn plain(parent: Option<usize>) -> LayoutNodeHot {
        hot(parent, None, Some(size(0.0, 0.0)), &zero_box_props())
    }

    /// Builds a `LayoutTree` from hot nodes + per-node child lists.
    /// `child_lists[i]` are the children of node `i`.
    fn build_tree(
        nodes: Vec<LayoutNodeHot>,
        warm: Vec<LayoutNodeWarm>,
        child_lists: &[Vec<usize>],
    ) -> LayoutTree {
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
            warm,
            cold: vec![LayoutNodeCold::default(); n],
            root: 0,
            dom_to_layout: Default::default(),
            children_arena,
            children_offsets,
            subtree_needs_intrinsic: Vec::new(),
        }
    }

    fn warm_default(n: usize) -> Vec<LayoutNodeWarm> {
        vec![LayoutNodeWarm::default(); n]
    }

    fn div_class(class: &str) -> Dom {
        Dom::create_div().with_ids_and_classes(vec![IdOrClass::Class(class.into())].into())
    }

    fn styled(dom: Dom, css_str: &str) -> StyledDom {
        let mut dom = dom;
        let (css, _warnings) = azul_css::parser2::new_from_str(css_str);
        StyledDom::create(&mut dom, css)
    }

    /// `body(0) > .p(1) > [ text " \n\t"(2), text "hi"(3), div(4), text NBSP(5) ]`
    ///
    /// DOM ids follow the depth-first pre-order numbering of `CompactDom`.
    fn whitespace_dom(css_str: &str) -> StyledDom {
        styled(
            Dom::create_body().with_child(
                div_class("p")
                    .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                        " \n\t",
                    ))
                    .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                        "hi",
                    ))
                    .with_child(Dom::create_div())
                    .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                        "\u{00A0}",
                    )),
            ),
            css_str,
        )
    }

    // ==================================================================
    // NodeCache — slot cache (numeric / round-trip)
    // ==================================================================

    #[test]
    fn nodecache_default_is_empty_and_never_hits() {
        let c = NodeCache::default();
        assert!(c.is_empty);
        assert!(c.layout_entry.is_none());
        assert!(c.measure_entries.iter().all(Option::is_none));
        for slot in 0..9 {
            assert!(c.get_size(slot, size(0.0, 0.0)).is_none());
            assert!(c.get_size(slot, size(100.0, 100.0)).is_none());
        }
        assert!(c.get_layout(0, size(0.0, 0.0)).is_none());
    }

    #[test]
    fn nodecache_store_size_then_exact_lookup_round_trips() {
        let mut c = NodeCache::default();
        c.store_size(0, sizing_entry(size(200.0, 100.0), size(50.0, 40.0)));
        assert!(!c.is_empty);

        let hit = c.get_size(0, size(200.0, 100.0)).expect("exact hit");
        assert_eq!(hit.available_size, size(200.0, 100.0));
        assert_eq!(hit.result_size, size(50.0, 40.0));
    }

    #[test]
    fn nodecache_get_size_result_matches_request() {
        // Taffy's key optimization: Pass 2 hands back the size Pass 1 produced.
        let mut c = NodeCache::default();
        c.store_size(0, sizing_entry(size(200.0, 100.0), size(50.0, 40.0)));

        let hit = c
            .get_size(0, size(50.0, 40.0))
            .expect("result-matches-request hit");
        assert_eq!(hit.result_size, size(50.0, 40.0));
        // A size matching neither the request nor the result must miss.
        assert!(c.get_size(0, size(51.0, 41.0)).is_none());
    }

    #[test]
    fn nodecache_get_size_epsilon_boundary() {
        let mut c = NodeCache::default();
        c.store_size(0, sizing_entry(size(100.0, 100.0), size(10.0, 10.0)));

        // Sub-epsilon drift on either axis is still a hit (CACHE_SIZE_EPSILON = 0.1).
        assert!(c.get_size(0, size(100.05, 99.95)).is_some());
        // A drift clearly past the epsilon is a miss on both the request and the
        // result comparison. (The exact `== EPSILON` boundary is deliberately not
        // asserted: `100.1f32 - 100.0f32` rounds to 0.09999847, just under it.)
        assert!(c.get_size(0, size(100.2, 100.0)).is_none());
        assert!(c.get_size(0, size(100.0, 99.5)).is_none());
    }

    #[test]
    fn nodecache_get_size_nan_request_misses_instead_of_panicking() {
        let mut c = NodeCache::default();
        c.store_size(0, sizing_entry(size(100.0, 100.0), size(10.0, 10.0)));

        // NaN - x = NaN, and every NaN comparison is false → miss, not a hit.
        assert!(c.get_size(0, size(f32::NAN, 100.0)).is_none());
        assert!(c.get_size(0, size(100.0, f32::NAN)).is_none());
        assert!(c.get_size(0, size(f32::NAN, f32::NAN)).is_none());
    }

    #[test]
    fn nodecache_nan_and_infinite_entries_are_unreachable() {
        // An entry stored with a non-finite available/result size can never be
        // hit again (inf - inf = NaN, NaN - NaN = NaN) — the node simply gets
        // re-measured. That is safe, but it means such slots are dead weight.
        let mut c = NodeCache::default();
        c.store_size(
            0,
            sizing_entry(
                size(f32::INFINITY, f32::INFINITY),
                size(f32::INFINITY, f32::INFINITY),
            ),
        );
        assert!(c.get_size(0, size(f32::INFINITY, f32::INFINITY)).is_none());

        c.store_size(
            1,
            sizing_entry(size(f32::NAN, f32::NAN), size(f32::NAN, f32::NAN)),
        );
        assert!(c.get_size(1, size(f32::NAN, f32::NAN)).is_none());
        // ...but the cache still reports itself as populated.
        assert!(!c.is_empty);
    }

    #[test]
    fn nodecache_handles_zero_and_negative_sizes() {
        let mut c = NodeCache::default();
        c.store_size(0, sizing_entry(size(0.0, 0.0), size(0.0, 0.0)));
        assert!(c.get_size(0, size(0.0, 0.0)).is_some());
        assert!(c.get_size(0, size(-0.0, -0.0)).is_some());

        c.store_size(1, sizing_entry(size(-100.0, -50.0), size(-1.0, -1.0)));
        let hit = c
            .get_size(1, size(-100.0, -50.0))
            .expect("negative sizes are deterministic");
        assert_eq!(hit.result_size, size(-1.0, -1.0));
    }

    #[test]
    fn nodecache_extreme_finite_sizes_do_not_panic() {
        let mut c = NodeCache::default();
        c.store_size(
            0,
            sizing_entry(size(f32::MAX, f32::MIN), size(f32::MAX, f32::MIN)),
        );
        // MAX - MAX == 0 → exact hit; no overflow panic on the subtraction.
        assert!(c.get_size(0, size(f32::MAX, f32::MIN)).is_some());
        // MIN - MAX overflows to -inf, abs() = inf, inf < 0.1 is false → miss.
        assert!(c.get_size(0, size(f32::MIN, f32::MAX)).is_none());
    }

    #[test]
    fn nodecache_slots_are_independent() {
        let mut c = NodeCache::default();
        c.store_size(0, sizing_entry(size(1.0, 1.0), size(9.0, 9.0)));
        c.store_size(8, sizing_entry(size(2.0, 2.0), size(7.0, 7.0)));

        assert!(c.get_size(0, size(1.0, 1.0)).is_some());
        assert!(c.get_size(8, size(2.0, 2.0)).is_some());
        // No cross-talk between slots on the AVAILABLE-SIZE key: a query
        // whose constraints were stored in another slot does not hit here
        // (result sizes chosen so the result-matches fallback stays silent).
        assert!(c.get_size(0, size(2.0, 2.0)).is_none());
        assert!(c.get_size(8, size(1.0, 1.0)).is_none());
        assert!(c.get_size(4, size(1.0, 1.0)).is_none());
    }

    #[test]
    fn nodecache_result_match_crosses_slots_for_definite_queries() {
        // The pass1→pass2 handoff (2026-08-08 slot wiring): pass 1 measures
        // under an indefinite constraint and stores in a MEASURE slot; pass 2
        // queries with the measured result as a DEFINITE constraint — which
        // classifies to a different slot. "Result matches request" must
        // therefore scan ALL slots (Taffy's Cache::get does the same), or
        // wiring the 9 slots would have traded the eviction bug for a
        // permanent pass-2 miss.
        let mut c = NodeCache::default();
        // Stored under slot 1 (definite width, indefinite height).
        c.store_size(1, sizing_entry(size(100.0, f32::MAX), size(100.0, 40.0)));
        // Pass 2 asks with the RESULT as a fully-definite constraint → slot 0
        // is empty, but the slot-1 entry's result matches the request.
        let hit = c
            .get_size(0, size(100.0, 40.0))
            .expect("cross-slot result match");
        assert_eq!(hit.result_size, size(100.0, 40.0));
        // An INDEFINITE query never takes the fallback: only exact key hits.
        assert!(c.get_size(0, size(100.0, f32::MAX)).is_none());
    }

    #[test]
    #[should_panic(expected = "index out of bounds")]
    fn nodecache_get_size_slot_out_of_range_panics() {
        // There are exactly 9 measurement slots; slot 9 is a caller bug and is
        // reported as an index panic rather than silently returning None.
        let c = NodeCache::default();
        let _ = c.get_size(9, size(0.0, 0.0));
    }

    #[test]
    #[should_panic(expected = "index out of bounds")]
    fn nodecache_store_size_slot_out_of_range_panics() {
        let mut c = NodeCache::default();
        c.store_size(9, sizing_entry(size(1.0, 1.0), size(1.0, 1.0)));
    }

    #[test]
    fn nodecache_layout_slot_round_trips_and_matches_result() {
        let mut c = NodeCache::default();
        c.store_layout(layout_entry(size(800.0, 600.0), size(800.0, 123.0)));
        assert!(!c.is_empty);

        assert!(c.get_layout(0, size(800.0, 600.0)).is_some());
        // "Result matches request" applies to the layout slot too.
        let hit = c
            .get_layout(0, size(800.0, 123.0))
            .expect("result-matches-request");
        assert_eq!(hit.result_size, size(800.0, 123.0));
        assert!(c.get_layout(0, size(400.0, 300.0)).is_none());
        assert!(c.get_layout(0, size(f32::NAN, f32::NAN)).is_none());
    }

    #[test]
    fn a_layout_answers_only_the_constraint_it_was_laid_out_under() {
        use crate::{solver3::geometry::ContainingBlock, text3::cache::AvailableSpace};
        // A box measured at the finite sentinel width a table cell's measure
        // flattens to, in a 600 px tall block, as a min-content and as a
        // max-content constraint.
        let sentinel = size(f32::MAX / 2.0, 600.0);
        let min_content = ContainingBlock::from_axes(
            AvailableSpace::MinContent,
            AvailableSpace::Definite(600.0),
            sentinel,
        );
        let max_content = ContainingBlock::from_axes(
            AvailableSpace::MaxContent,
            AvailableSpace::Definite(600.0),
            sentinel,
        );
        let (min_slot, min_key) = NodeCache::classify_size_key(&min_content, sentinel);
        let (max_slot, max_key) = NodeCache::classify_size_key(&max_content, sentinel);
        assert_eq!(min_key, max_key, "both constraints flatten to one size");
        assert_ne!(min_slot, max_slot, "and land in two slots");

        let mut c = NodeCache::default();
        c.store_layout(LayoutCacheEntry {
            size_slot: max_slot,
            ..layout_entry(sentinel, size(420.0, 30.0))
        });
        c.store_size(max_slot, sizing_entry(max_key, size(420.0, 30.0)));
        assert!(c.get_layout(max_slot, sentinel).is_some());
        assert!(c.holds(max_slot, max_key));
        assert!(
            c.get_layout(min_slot, sentinel).is_none(),
            "a max-content layout does not answer a min-content measure"
        );
        assert!(c.get_size(min_slot, min_key).is_none());
        assert!(
            !c.holds(min_slot, min_key),
            "the subtree holds the max-content layout, not a min-content one"
        );
    }

    #[test]
    fn nodecache_clear_wipes_every_slot() {
        let mut c = NodeCache::default();
        for slot in 0..9 {
            c.store_size(slot, sizing_entry(size(10.0, 10.0), size(10.0, 10.0)));
        }
        c.store_layout(layout_entry(size(10.0, 10.0), size(10.0, 10.0)));
        assert!(!c.is_empty);

        c.clear();

        assert!(c.is_empty);
        assert!(c.layout_entry.is_none());
        assert!(c.measure_entries.iter().all(Option::is_none));
        assert!(c.get_size(0, size(10.0, 10.0)).is_none());
        assert!(c.get_layout(0, size(10.0, 10.0)).is_none());

        // Clearing twice is harmless.
        c.clear();
        assert!(c.is_empty);
    }

    #[test]
    fn slot_index_always_lands_in_range_and_partitions_the_unknown_case() {
        use AvailableWidthType::{Definite, MaxContent, MinContent};
        let types = [Definite, MinContent, MaxContent];

        for &wt in &types {
            for &ht in &types {
                for wk in [true, false] {
                    for hk in [true, false] {
                        let slot = NodeCache::slot_index(wk, hk, wt, ht);
                        assert!(slot < 9, "slot {slot} out of the 9-slot range");
                    }
                }
            }
        }

        // Both known → always slot 0, regardless of the constraint types.
        for &wt in &types {
            for &ht in &types {
                assert_eq!(NodeCache::slot_index(true, true, wt, ht), 0);
            }
        }

        // Neither known → the 4 MinContent combos partition slots 5..=8.
        let mut neither: Vec<usize> = Vec::new();
        for &wt in &[Definite, MinContent] {
            for &ht in &[Definite, MinContent] {
                neither.push(NodeCache::slot_index(false, false, wt, ht));
            }
        }
        neither.sort_unstable();
        assert_eq!(neither, vec![5, 6, 7, 8]);
    }

    #[test]
    fn slot_index_collapses_definite_and_maxcontent_onto_one_slot() {
        use AvailableWidthType::{Definite, MaxContent, MinContent};
        // Documented: on the unknown axis "MaxContent/Definite vs MinContent"
        // share a slot.
        assert_eq!(
            NodeCache::slot_index(true, false, Definite, Definite),
            NodeCache::slot_index(true, false, Definite, MaxContent)
        );
        assert_ne!(
            NodeCache::slot_index(true, false, Definite, Definite),
            NodeCache::slot_index(true, false, Definite, MinContent)
        );
    }

    #[test]
    fn slot_index_keys_the_single_unknown_axis_off_its_own_constraint() {
        use AvailableWidthType::{Definite, MinContent};
        // As in Taffy: with only the width known, the height's constraint
        // picks slot 1 or 2, and the mirrored case keys off the width's. The
        // known axis is a length, whatever its type says: keyed off it, a
        // min-content and a max-content measure of the unknown axis would
        // share one slot.
        assert_eq!(NodeCache::slot_index(true, false, Definite, MinContent), 2);
        assert_eq!(NodeCache::slot_index(true, false, MinContent, Definite), 1);
        assert_eq!(NodeCache::slot_index(false, true, MinContent, Definite), 4);
        assert_eq!(NodeCache::slot_index(false, true, Definite, MinContent), 3);
    }

    // ==================================================================
    // LayoutCacheMap
    // ==================================================================

    #[test]
    fn cachemap_resize_to_tree_grows_shrinks_and_zeroes() {
        let mut m = LayoutCacheMap::default();
        assert!(m.entries.is_empty());

        m.resize_to_tree(0);
        assert!(m.entries.is_empty());

        m.resize_to_tree(3);
        assert_eq!(m.entries.len(), 3);
        assert!(m.entries.iter().all(|e| e.is_empty));

        // Populated entries survive a grow; new entries are dirty.
        m.get_mut(1)
            .store_size(0, sizing_entry(size(5.0, 5.0), size(5.0, 5.0)));
        m.resize_to_tree(5);
        assert_eq!(m.entries.len(), 5);
        assert!(!m.get(1).is_empty);
        assert!(m.get(4).is_empty);

        // Shrink drops the tail.
        m.resize_to_tree(1);
        assert_eq!(m.entries.len(), 1);
        m.resize_to_tree(0);
        assert!(m.entries.is_empty());
    }

    #[test]
    #[should_panic(expected = "index out of bounds")]
    fn cachemap_get_out_of_range_panics() {
        let m = LayoutCacheMap::default();
        let _ = m.get(0);
    }

    #[test]
    fn cachemap_mark_dirty_out_of_range_index_is_a_noop() {
        let mut m = LayoutCacheMap::default();
        m.resize_to_tree(2);
        m.get_mut(0)
            .store_size(0, sizing_entry(size(1.0, 1.0), size(1.0, 1.0)));

        m.mark_dirty(99, &[]);
        m.mark_dirty(usize::MAX, &[]);

        // Guard clause hit: nothing was touched.
        assert!(!m.get(0).is_empty);
        assert_eq!(m.entries.len(), 2);
    }

    #[test]
    fn cachemap_mark_dirty_propagates_up_the_ancestor_chain() {
        // 0 <- 1 <- 2
        let tree = vec![plain(None), plain(Some(0)), plain(Some(1))];
        let mut m = LayoutCacheMap::default();
        m.resize_to_tree(3);
        for i in 0..3 {
            m.get_mut(i)
                .store_size(0, sizing_entry(size(1.0, 1.0), size(1.0, 1.0)));
        }

        m.mark_dirty(2, &tree);

        assert!(m.get(2).is_empty);
        assert!(m.get(1).is_empty);
        assert!(m.get(0).is_empty);
    }

    #[test]
    fn cachemap_mark_dirty_all_walks_a_shared_ancestor_chain_once() {
        // 0 <- 1 <- {2, 3}: the second walk stops at 1, which the first
        // walk of the same call cleared.
        let tree = vec![plain(None), plain(Some(0)), plain(Some(1)), plain(Some(1))];
        let mut m = LayoutCacheMap::default();
        m.resize_to_tree(4);
        for i in 0..4 {
            m.get_mut(i)
                .store_size(0, sizing_entry(size(1.0, 1.0), size(1.0, 1.0)));
        }

        m.mark_dirty_all([2, 3], &tree);

        assert!(m.entries.iter().all(|e| e.is_empty));
    }

    /// A flex item laid out by taffy never gets an entry of its own, and
    /// neither does a node the reconcile built fresh: an EMPTY entry says
    /// nothing about its ancestors. Stopping there left the flex container's
    /// layout slot in place, which served the old child positions and never
    /// laid the fresh item out - a dragged slider's thumb vanished
    /// (`dragging_the_slider_leaves_no_thumb_behind`, FIX9 1.6, 2026-10-05).
    #[test]
    fn cachemap_mark_dirty_on_a_node_with_no_entry_still_clears_its_ancestors() {
        // 0 (block) <- 1 (flex container, laid out) <- 2 (flex item, no entry)
        let tree = vec![plain(None), plain(Some(0)), plain(Some(1))];
        let mut m = LayoutCacheMap::default();
        m.resize_to_tree(3);
        m.get_mut(0)
            .store_size(0, sizing_entry(size(1.0, 1.0), size(1.0, 1.0)));
        m.get_mut(1)
            .store_size(0, sizing_entry(size(1.0, 1.0), size(1.0, 1.0)));

        m.mark_dirty(2, &tree);

        assert!(m.get(1).is_empty, "the container lays its items out again");
        assert!(m.get(0).is_empty);
    }

    #[test]
    fn cachemap_mark_dirty_terminates_on_cyclic_parent_links() {
        // A malformed tree (0 <-> 1, and 2 as its own parent) must not spin
        // forever: the `is_empty` early-stop breaks every cycle after one lap.
        let tree = vec![plain(Some(1)), plain(Some(0)), plain(Some(2))];
        let mut m = LayoutCacheMap::default();
        m.resize_to_tree(3);
        for i in 0..3 {
            m.get_mut(i)
                .store_size(0, sizing_entry(size(1.0, 1.0), size(1.0, 1.0)));
        }

        m.mark_dirty(0, &tree);
        assert!(m.get(0).is_empty);
        assert!(m.get(1).is_empty);

        m.mark_dirty(2, &tree);
        assert!(m.get(2).is_empty);
    }

    #[test]
    fn cachemap_mark_dirty_survives_a_tree_that_disagrees_with_the_cache() {
        let mut m = LayoutCacheMap::default();
        m.resize_to_tree(3);
        for i in 0..3 {
            m.get_mut(i)
                .store_size(0, sizing_entry(size(1.0, 1.0), size(1.0, 1.0)));
        }

        // Tree shorter than the cache: parent lookup returns None → stop.
        let short_tree = vec![plain(None)];
        m.mark_dirty(2, &short_tree);
        assert!(m.get(2).is_empty);
        assert!(!m.get(0).is_empty);

        // Parent index past the end of the cache: break, don't index-panic.
        let dangling = vec![plain(Some(usize::MAX)), plain(None), plain(None)];
        m.mark_dirty(0, &dangling);
        assert!(m.get(0).is_empty);
    }

    // ==================================================================
    // Solver3CacheMemoryReport / LayoutCache (getters)
    // ==================================================================

    #[test]
    fn memory_report_total_bytes_sums_every_field_exactly_once() {
        assert_eq!(Solver3CacheMemoryReport::default().total_bytes(), 0);

        // Distinct powers of two: a missing or double-counted field shows up as
        // a wrong total rather than an accidental coincidence.
        let r = Solver3CacheMemoryReport {
            tree_bytes: 1,
            tree_report: None,
            calculated_positions_bytes: 2,
            previous_positions_bytes: 4,
            scroll_ids_bytes: 8,
            scroll_id_to_node_id_bytes: 16,
            counters_bytes: 32,
            float_cache_bytes: 64,
            cache_map_bytes: 128,
            cached_display_list_bytes: 256,
            // Counters, not byte totals — must NOT contribute.
            cached_display_list_text_instances: 512,
            cached_display_list_items: 1024,
        };
        assert_eq!(r.total_bytes(), 511);
    }

    #[test]
    fn memory_report_of_a_default_cache_is_all_zero() {
        let cache = LayoutCache::default();
        let r = cache.memory_report();
        assert_eq!(r.total_bytes(), 0);
        assert_eq!(r.tree_bytes, 0);
        assert!(r.tree_report.is_none());
        assert_eq!(r.cache_map_bytes, 0);
        assert_eq!(r.cached_display_list_bytes, 0);
    }

    #[test]
    fn memory_report_accounts_for_populated_state() {
        let mut cache = LayoutCache::default();
        cache.cache_map.resize_to_tree(4);
        cache.calculated_positions = vec![pos(1.0, 2.0), pos(3.0, 4.0), pos(5.0, 6.0)];
        cache.previous_positions = vec![pos(0.0, 0.0)];
        cache.counters.insert((0, "list-item".to_string()), 7);
        cache.float_cache.insert(0, fc::FloatingContext::default());
        cache.scroll_ids.insert(LayoutNodeId::new(0), 42);
        cache.scroll_id_to_node_id.insert(42, NodeId::ZERO);
        // A DL with one Text item: the walk must count the item slot AND
        // its glyph Vec heap — this was a flat 2048 guess before, which
        // hid every cached DL's real size (the per-glyph copies).
        let glyphs = vec![azul_core::ui_solver::GlyphInstance::default(); 5];
        let glyph_heap = glyphs.capacity() * size_of::<azul_core::ui_solver::GlyphInstance>();
        let mut dl = DisplayList::default();
        dl.items
            .push(crate::solver3::display_list::DisplayListItem::Text {
                glyphs,
                font_hash: crate::text3::cache::FontHash::from_hash(1),
                font_size_px: 16.0,
                color: azul_css::props::basic::ColorU::BLACK,
                clip_rect: crate::solver3::display_list::WindowLogicalRect(LogicalRect::new(
                    pos(0.0, 0.0),
                    size(10.0, 10.0),
                )),
                line_box: crate::solver3::display_list::WindowLogicalRect(LogicalRect::new(
                    pos(0.0, 0.0),
                    size(10.0, 10.0),
                )),
                source_node_index: None,
            });
        let dl_expected = dl.retained_bytes();
        cache.cached_display_list = Some((
            SubtreeHash(1),
            LogicalRect::new(pos(0.0, 0.0), size(10.0, 10.0)),
            0,
            0,
            0,
            std::sync::Arc::new(dl),
        ));

        let r = cache.memory_report();

        assert!(r.cache_map_bytes >= 4 * size_of::<NodeCache>());
        assert_eq!(
            r.calculated_positions_bytes,
            3 * size_of::<LogicalPosition>()
        );
        assert_eq!(r.previous_positions_bytes, size_of::<LogicalPosition>());
        assert!(r.counters_bytes >= "list-item".len());
        assert_eq!(r.float_cache_bytes, 256);
        assert_eq!(r.cached_display_list_bytes, dl_expected.0);
        assert_eq!(r.cached_display_list_text_instances, 5);
        assert_eq!(dl_expected.1, 5);
        assert_eq!(r.cached_display_list_items, 1);
        assert_eq!(dl_expected.2, 1);
        assert!(
            r.cached_display_list_bytes
                >= size_of::<crate::solver3::display_list::DisplayListItem>() + glyph_heap,
            "the Text item slot and its glyph heap must both be visible (got {}, item {}, glyphs \
             {glyph_heap})",
            r.cached_display_list_bytes,
            size_of::<crate::solver3::display_list::DisplayListItem>(),
        );
        assert_eq!(
            r.total_bytes(),
            r.tree_bytes
                + r.calculated_positions_bytes
                + r.previous_positions_bytes
                + r.scroll_ids_bytes
                + r.scroll_id_to_node_id_bytes
                + r.counters_bytes
                + r.float_cache_bytes
                + r.cache_map_bytes
                + r.cached_display_list_bytes
        );
    }

    /// The patch-damage LOG: a renderer that presented before two patched
    /// builds gets BOTH builds' damage (the first's vacated rect was the
    /// slider's thumb trail); a full emission in between hands authority
    /// back to the renderer's own diff; falling off the log means "repaint
    /// in full"; and nothing pending is nothing pending.
    #[test]
    fn pending_patch_damage_unions_every_patched_build_since_the_last_present() {
        let r = |x: f32| LogicalRect::new(pos(x, 0.0), size(16.0, 16.0));
        let mut cache = LayoutCache::default();
        assert_eq!(cache.pending_patch_damage(0), PendingPatchDamage::None);

        // The renderer presented against build 0. Then: a css patch (moves
        // the thumb 100 -> 120) and, in the same pass, the RefreshDom's
        // structure-preserved relayout (damages the caption + the thumb's
        // CURRENT rect only — it never saw 100).
        cache.record_patch_damage(vec![r(100.0), r(120.0)]);
        cache.record_patch_damage(vec![r(300.0), r(120.0)]);
        assert_eq!(
            cache.pending_patch_damage(0),
            PendingPatchDamage::Rects(vec![r(100.0), r(120.0), r(300.0), r(120.0)]),
            "the first build's vacated rect must survive the second build"
        );
        assert_eq!(
            cache.last_patch_damage,
            Some(vec![r(300.0), r(120.0)]),
            "the slot still reports the LAST build, for the frame report"
        );
        // Presented against build 2: nothing pending; a third patch is
        // pending on its own.
        assert_eq!(cache.pending_patch_damage(2), PendingPatchDamage::None);
        cache.record_patch_damage(vec![r(140.0)]);
        assert_eq!(
            cache.pending_patch_damage(2),
            PendingPatchDamage::Rects(vec![r(140.0)])
        );

        // A full emission retires the log: a renderer that has not seen it
        // must trust its own diff, and one that has sees nothing pending.
        cache.record_full_emission();
        assert_eq!(
            cache.pending_patch_damage(2),
            PendingPatchDamage::FullBuildSincePresent
        );
        assert_eq!(cache.pending_patch_damage(4), PendingPatchDamage::None);
        assert!(cache.last_patch_damage.is_none());
        assert!(!cache.last_build_was_patched);

        // Patches after the full emission chain from it.
        cache.record_patch_damage(vec![r(1.0)]);
        cache.record_patch_damage(vec![r(2.0)]);
        assert_eq!(
            cache.pending_patch_damage(4),
            PendingPatchDamage::Rects(vec![r(1.0), r(2.0)])
        );
        assert_eq!(
            cache.pending_patch_damage(5),
            PendingPatchDamage::Rects(vec![r(2.0)])
        );

        // Falling off the bounded log means the damage is unknown.
        for i in 0..40 {
            cache.record_patch_damage(vec![r(i as f32)]);
        }
        assert_eq!(cache.pending_patch_damage(4), PendingPatchDamage::Unknown);
        let seq = cache.build_seq;
        assert!(
            matches!(cache.pending_patch_damage(seq - 1), PendingPatchDamage::Rects(ref v) if v.len() == 1)
        );
    }

    #[test]
    fn reset_incremental_drops_reuse_state_keeps_the_rest_and_is_idempotent() {
        let mut cache = LayoutCache {
            tree: Some(build_tree(vec![plain(None)], warm_default(1), &[vec![]]).into()),
            ..Default::default()
        };
        cache.cache_map.resize_to_tree(2);
        cache.cached_display_list = Some((
            SubtreeHash(9),
            LogicalRect::new(pos(0.0, 0.0), size(1.0, 1.0)),
            0,
            0,
            0,
            std::sync::Arc::new(DisplayList::default()),
        ));
        cache.prev_dom_ptr = 0xDEAD_BEEF;
        cache.counters.insert((0, "c".to_string()), 1);
        cache.float_cache.insert(0, fc::FloatingContext::default());
        // Not incremental-reuse state — must survive.
        cache.calculated_positions = vec![pos(1.0, 2.0)];
        cache.scroll_ids.insert(LayoutNodeId::new(0), 5);
        cache.viewport = Some(LogicalRect::new(pos(0.0, 0.0), size(800.0, 600.0)));

        cache.reset_incremental();

        assert!(cache.tree.is_none());
        assert!(cache.cache_map.entries.is_empty());
        assert!(cache.cached_display_list.is_none());
        assert_eq!(cache.prev_dom_ptr, 0);
        assert!(cache.counters.is_empty());
        assert!(cache.float_cache.is_empty());
        assert_eq!(cache.calculated_positions.len(), 1);
        assert_eq!(cache.scroll_ids.len(), 1);
        assert!(cache.viewport.is_some());

        // Idempotent: a second reset on the already-cold cache is a no-op.
        cache.reset_incremental();
        assert!(cache.tree.is_none());
        // Only the two retained fields (1 position + 1 scroll id) still cost bytes.
        assert_eq!(
            cache.memory_report().total_bytes(),
            size_of::<LogicalPosition>() + size_of::<usize>() + size_of::<u64>()
        );
    }

    // ==================================================================
    // ReconciliationResult (predicates)
    // ==================================================================

    #[test]
    fn reconciliation_result_default_is_clean() {
        let r = ReconciliationResult::default();
        assert!(r.is_clean());
        assert!(!r.needs_layout());
        assert!(!r.needs_paint_only());
    }

    #[test]
    fn reconciliation_result_predicates_hold_over_every_combination() {
        for intrinsic in [false, true] {
            for roots in [false, true] {
                for paint in [false, true] {
                    let mut r = ReconciliationResult::default();
                    if intrinsic {
                        r.intrinsic_dirty.insert(0);
                    }
                    if roots {
                        r.layout_roots.insert(usize::MAX);
                    }
                    if paint {
                        r.paint_dirty.insert(7);
                    }

                    let expect_layout = intrinsic || roots;
                    assert_eq!(r.needs_layout(), expect_layout);
                    assert_eq!(r.is_clean(), !intrinsic && !roots && !paint);
                    assert_eq!(r.needs_paint_only(), !expect_layout && paint);
                    // Invariants: clean ⇒ no work; layout and paint-only are exclusive.
                    assert!(!(r.is_clean() && (r.needs_layout() || r.needs_paint_only())));
                    assert!(!(r.needs_layout() && r.needs_paint_only()));
                }
            }
        }
    }

    // ==================================================================
    // to_overflow_behavior / style_text_align_to_fc (mapping tables)
    // ==================================================================

    #[test]
    fn to_overflow_behavior_maps_every_layout_overflow_variant() {
        assert_eq!(
            to_overflow_behavior(MultiValue::Exact(LayoutOverflow::Visible)),
            OverflowBehavior::Visible
        );
        assert_eq!(
            to_overflow_behavior(MultiValue::Exact(LayoutOverflow::Hidden)),
            OverflowBehavior::Hidden
        );
        assert_eq!(
            to_overflow_behavior(MultiValue::Exact(LayoutOverflow::Scroll)),
            OverflowBehavior::Scroll
        );
        assert_eq!(
            to_overflow_behavior(MultiValue::Exact(LayoutOverflow::Auto)),
            OverflowBehavior::Auto
        );
        // BEHAVIOUR PIN: `overflow: clip` is folded into Hidden, so the distinct
        // `OverflowBehavior::Clip` variant is never produced here. Clip differs
        // from hidden in CSS Overflow 3 (no scroll container, no scrollport), so
        // a `clip` box is currently treated as a (non-scrollable) hidden box.
        assert_eq!(
            to_overflow_behavior(MultiValue::Exact(LayoutOverflow::Clip)),
            OverflowBehavior::Hidden
        );
    }

    #[test]
    fn to_overflow_behavior_falls_back_to_the_initial_value() {
        // CSS Overflow 3: initial value is `visible`. Auto/Initial/Inherit here
        // are the *CSS-wide keyword* arms of MultiValue, not `overflow: auto`.
        for mv in [MultiValue::Auto, MultiValue::Initial, MultiValue::Inherit] {
            assert_eq!(to_overflow_behavior(mv), OverflowBehavior::Visible);
        }
    }

    #[test]
    fn overflow_auto_keyword_is_a_typed_value_not_a_css_wide_keyword() {
        // Regression guard: if `overflow: auto` were parsed as the generic
        // CSS-wide `auto` keyword it would arrive as MultiValue::Auto and
        // to_overflow_behavior would silently downgrade it to Visible — i.e. no
        // scrollbars at all. It must arrive as Exact(LayoutOverflow::Auto).
        let sd = styled(
            Dom::create_body().with_child(div_class("s")),
            ".s { overflow-x: auto; overflow-y: scroll; }",
        );
        let id = NodeId::new(1);
        let state = sd.styled_nodes.as_container()[id].styled_node_state;

        assert_eq!(
            to_overflow_behavior(get_overflow_x(&sd, id, &state)),
            OverflowBehavior::Auto
        );
        assert_eq!(
            to_overflow_behavior(get_overflow_y(&sd, id, &state)),
            OverflowBehavior::Scroll
        );
    }

    #[test]
    fn style_text_align_to_fc_maps_every_variant() {
        // fc::TextAlign has no PartialEq, so match on the variant.
        assert!(matches!(
            style_text_align_to_fc(StyleTextAlign::Start),
            fc::TextAlign::Start
        ));
        assert!(matches!(
            style_text_align_to_fc(StyleTextAlign::Left),
            fc::TextAlign::Start
        ));
        assert!(matches!(
            style_text_align_to_fc(StyleTextAlign::End),
            fc::TextAlign::End
        ));
        assert!(matches!(
            style_text_align_to_fc(StyleTextAlign::Right),
            fc::TextAlign::End
        ));
        assert!(matches!(
            style_text_align_to_fc(StyleTextAlign::Center),
            fc::TextAlign::Center
        ));
        assert!(matches!(
            style_text_align_to_fc(StyleTextAlign::Justify),
            fc::TextAlign::Justify
        ));
    }

    // ==================================================================
    // should_use_content_height (predicate)
    // ==================================================================

    #[test]
    fn should_use_content_height_for_css_wide_keywords_and_auto() {
        assert!(should_use_content_height(&MultiValue::Auto));
        assert!(should_use_content_height(&MultiValue::Initial));
        assert!(should_use_content_height(&MultiValue::Inherit));
        assert!(should_use_content_height(&MultiValue::Exact(
            LayoutHeight::Auto
        )));
    }

    #[test]
    fn should_use_content_height_is_false_for_definite_lengths() {
        for pv in [
            PixelValue::px(100.0),
            PixelValue::px(-10.0),
            PixelValue::percent(50.0),
            PixelValue::percent(0.0),
            PixelValue::em(2.0),
            PixelValue::rem(2.0),
        ] {
            assert!(
                !should_use_content_height(&MultiValue::Exact(LayoutHeight::Px(pv))),
                "expected a definite height for {pv:?}"
            );
        }
    }

    #[test]
    fn a_zero_height_is_a_definite_height_not_auto() {
        assert!(!should_use_content_height(&MultiValue::Exact(
            LayoutHeight::Px(PixelValue::zero())
        )));
        assert!(!should_use_content_height(&MultiValue::Exact(
            LayoutHeight::Px(PixelValue::px(0.0))
        )));
    }

    #[test]
    fn a_height_in_any_length_unit_is_definite() {
        for metric in [
            SizeMetric::Pt,
            SizeMetric::Vh,
            SizeMetric::Vw,
            SizeMetric::Vmin,
            SizeMetric::Vmax,
            SizeMetric::Cm,
            SizeMetric::Mm,
            SizeMetric::In,
        ] {
            let pv = PixelValue::from_metric(metric, 100.0);
            assert!(
                !should_use_content_height(&MultiValue::Exact(LayoutHeight::Px(pv))),
                "{metric:?} is a definite height"
            );
        }
    }

    #[test]
    fn should_use_content_height_for_intrinsic_keywords_but_not_calc() {
        assert!(should_use_content_height(&MultiValue::Exact(
            LayoutHeight::MinContent
        )));
        assert!(should_use_content_height(&MultiValue::Exact(
            LayoutHeight::MaxContent
        )));
        assert!(should_use_content_height(&MultiValue::Exact(
            LayoutHeight::FitContent(PixelValue::px(10.0))
        )));
        // calc() resolves to a definite value.
        assert!(!should_use_content_height(&MultiValue::Exact(
            LayoutHeight::Calc(CalcAstItemVec::from_vec(Vec::new()))
        )));
    }

    // ==================================================================
    // apply_content_based_height (numeric)
    // ==================================================================

    fn one_node_tree_with(bp: &ResolvedBoxProps) -> LayoutTree {
        build_tree(
            vec![hot(None, None, Some(size(100.0, 100.0)), bp)],
            warm_default(1),
            &[vec![]],
        )
    }

    #[test]
    fn apply_content_based_height_keeps_the_larger_of_min_height_and_content() {
        let bp = box_props(
            edges(0.0, 0.0, 0.0, 0.0),
            edges(0.0, 0.0, 0.0, 0.0),
            edges(10.0, 0.0, 10.0, 0.0), // padding: 20px on the block axis
        );
        let tree = one_node_tree_with(&bp);
        let wm = LayoutWritingMode::HorizontalTb;

        // Content (50 + 20 padding = 70) is smaller than the min-height-constrained
        // 100 → the Phase-1 size wins (CSS 2.2 § 10.7).
        let out = apply_content_based_height(size(100.0, 100.0), size(0.0, 50.0), &tree, 0, wm)
            .expect("valid node");
        assert_eq!(out, size(100.0, 100.0));

        // Content wins when it is taller.
        let out = apply_content_based_height(size(100.0, 40.0), size(0.0, 50.0), &tree, 0, wm)
            .expect("valid node");
        assert_eq!(out, size(100.0, 70.0));
    }

    /// `overflow_size` is a PADDING-box extent for a flex or grid container
    /// (taffy's `content_size` minus the leading border) and a CONTENT-box
    /// extent for everything else, so only the border is added back for the
    /// former. The opengl example's button (`inline-flex`, `padding: 6px
    /// 12px`, a 1 px border) over its canvas came out 40 px instead of 28.
    #[test]
    fn apply_content_based_height_adds_only_the_border_to_a_flex_containers_padding_box() {
        let bp = box_props(
            edges(0.0, 0.0, 0.0, 0.0),
            edges(1.0, 1.0, 1.0, 1.0),
            edges(6.0, 12.0, 6.0, 12.0),
        );
        let wm = LayoutWritingMode::HorizontalTb;
        let mut tree = one_node_tree_with(&bp);
        // A block container: 26 px of content + 12 padding + 2 border.
        let out = apply_content_based_height(size(292.0, 0.0), size(0.0, 26.0), &tree, 0, wm)
            .expect("valid node");
        assert_eq!(out.height, 40.0);
        // The same box as a flex container: the 26 px ARE the padding box.
        tree.get_mut(LayoutNodeId::new(0))
            .expect("node 0")
            .formatting_context = FormattingContext::Flex;
        let out = apply_content_based_height(size(292.0, 0.0), size(0.0, 26.0), &tree, 0, wm)
            .expect("valid node");
        assert_eq!(
            out.height, 28.0,
            "a flex container's padding is inside taffy's extent already — adding it again is the \
             12 px every padded button gained as a block-level child"
        );
    }

    #[test]
    fn apply_content_based_height_at_zero_and_in_vertical_writing_modes() {
        let tree = one_node_tree_with(&zero_box_props());

        let out = apply_content_based_height(
            size(0.0, 0.0),
            size(0.0, 0.0),
            &tree,
            0,
            LayoutWritingMode::HorizontalTb,
        )
        .expect("valid node");
        assert_eq!(out, size(0.0, 0.0));

        // Vertical writing mode: the main axis is the *width*.
        let out = apply_content_based_height(
            size(10.0, 80.0),
            size(50.0, 0.0),
            &tree,
            0,
            LayoutWritingMode::VerticalRl,
        )
        .expect("valid node");
        assert_eq!(out, size(50.0, 80.0));
    }

    #[test]
    fn apply_content_based_height_does_not_propagate_nan() {
        let tree = one_node_tree_with(&zero_box_props());
        let wm = LayoutWritingMode::HorizontalTb;

        // f32::max ignores a NaN operand, so a NaN content size cannot poison the
        // used size — the Phase-1 height survives.
        let out = apply_content_based_height(size(100.0, 40.0), size(0.0, f32::NAN), &tree, 0, wm)
            .expect("valid node");
        assert!(!out.height.is_nan());
        assert_eq!(out.height, 40.0);

        // ...and symmetrically, a NaN used size is replaced by the content size.
        let out = apply_content_based_height(size(100.0, f32::NAN), size(0.0, 50.0), &tree, 0, wm)
            .expect("valid node");
        assert!(!out.height.is_nan());
        assert_eq!(out.height, 50.0);
    }

    #[test]
    fn apply_content_based_height_saturates_at_infinity_and_rejects_bad_indices() {
        let tree = one_node_tree_with(&zero_box_props());
        let wm = LayoutWritingMode::HorizontalTb;

        let out =
            apply_content_based_height(size(10.0, 10.0), size(0.0, f32::INFINITY), &tree, 0, wm)
                .expect("valid node");
        assert!(out.height.is_infinite() && out.height.is_sign_positive());

        // A huge finite content size stays finite (no overflow panic).
        let out = apply_content_based_height(size(10.0, 10.0), size(0.0, f32::MAX), &tree, 0, wm)
            .expect("valid node");
        assert_eq!(out.height, f32::MAX);

        // Out-of-range node → Err, not a panic.
        assert!(apply_content_based_height(size(1.0, 1.0), size(1.0, 1.0), &tree, 1, wm).is_err());
        assert!(
            apply_content_based_height(size(1.0, 1.0), size(1.0, 1.0), &tree, usize::MAX, wm)
                .is_err()
        );
    }

    // ==================================================================
    // calculate_subtree_hash (numeric / round-trip-ish)
    // ==================================================================

    #[test]
    fn subtree_hash_is_deterministic() {
        let a = calculate_subtree_hash(42, &[1, 2, 3]);
        let b = calculate_subtree_hash(42, &[1, 2, 3]);
        assert_eq!(a, b);
        assert_eq!(a, calculate_subtree_hash(42, &[1, 2, 3]));
    }

    #[test]
    fn subtree_hash_depends_on_child_order_and_arity() {
        let base = calculate_subtree_hash(1, &[10, 20]);
        assert_ne!(
            base,
            calculate_subtree_hash(1, &[20, 10]),
            "order must matter"
        );
        assert_ne!(
            base,
            calculate_subtree_hash(1, &[10, 20, 30]),
            "arity must matter"
        );
        assert_ne!(
            base,
            calculate_subtree_hash(1, &[10]),
            "a dropped child must matter"
        );
        assert_ne!(
            base,
            calculate_subtree_hash(2, &[10, 20]),
            "self hash must matter"
        );
    }

    #[test]
    fn subtree_hash_distinguishes_no_children_from_a_zero_child() {
        // Length is folded in (slice Hash writes the length), so an empty child
        // list is not confusable with a single 0-hash child.
        assert_ne!(
            calculate_subtree_hash(0, &[]),
            calculate_subtree_hash(0, &[0])
        );
        assert_ne!(
            calculate_subtree_hash(0, &[0]),
            calculate_subtree_hash(0, &[0, 0])
        );
    }

    #[test]
    fn subtree_hash_does_not_swap_self_hash_and_child_hash() {
        assert_ne!(
            calculate_subtree_hash(7, &[9]),
            calculate_subtree_hash(9, &[7])
        );
    }

    #[test]
    fn subtree_hash_handles_extremes_and_large_child_lists() {
        let extremes = calculate_subtree_hash(u64::MAX, &[u64::MAX, 0, u64::MAX]);
        assert_eq!(
            extremes,
            calculate_subtree_hash(u64::MAX, &[u64::MAX, 0, u64::MAX])
        );
        assert_ne!(extremes, calculate_subtree_hash(0, &[0, 0, 0]));

        // 10k children: no overflow, no panic, still deterministic.
        let many: Vec<u64> = (0..10_000).collect();
        assert_eq!(
            calculate_subtree_hash(1, &many),
            calculate_subtree_hash(1, &many)
        );
    }

    // ==================================================================
    // calculate_content_box_pos (numeric)
    // ==================================================================

    #[test]
    fn content_box_pos_adds_border_and_padding_but_not_margin() {
        let bp = box_props(
            edges(999.0, 999.0, 999.0, 999.0), // margin must be ignored
            edges(2.0, 0.0, 0.0, 3.0),         // border top/left
            edges(5.0, 0.0, 0.0, 7.0),         // padding top/left
        );
        let out = calculate_content_box_pos(pos(10.0, 20.0), &bp);
        assert_eq!(out, pos(10.0 + 3.0 + 7.0, 20.0 + 2.0 + 5.0));

        // Zero box props → identity.
        assert_eq!(
            calculate_content_box_pos(pos(4.0, 5.0), &zero_box_props()),
            pos(4.0, 5.0)
        );
    }

    #[test]
    fn content_box_pos_with_negative_edges_shifts_backwards() {
        let bp = box_props(
            edges(0.0, 0.0, 0.0, 0.0),
            edges(-1.0, 0.0, 0.0, -2.0),
            edges(-3.0, 0.0, 0.0, -4.0),
        );
        assert_eq!(
            calculate_content_box_pos(pos(0.0, 0.0), &bp),
            pos(-6.0, -4.0)
        );
    }

    #[test]
    fn content_box_pos_with_non_finite_edges_is_deterministic() {
        let nan_bp = box_props(
            edges(0.0, 0.0, 0.0, 0.0),
            edges(f32::NAN, 0.0, 0.0, f32::NAN),
            edges(0.0, 0.0, 0.0, 0.0),
        );
        let out = calculate_content_box_pos(pos(1.0, 1.0), &nan_bp);
        assert!(
            out.x.is_nan() && out.y.is_nan(),
            "NaN edges propagate, no panic"
        );

        // +inf border with a -inf containing block → NaN, still no panic.
        let inf_bp = box_props(
            edges(0.0, 0.0, 0.0, 0.0),
            edges(f32::INFINITY, 0.0, 0.0, f32::INFINITY),
            edges(0.0, 0.0, 0.0, 0.0),
        );
        let out = calculate_content_box_pos(pos(f32::NEG_INFINITY, f32::NEG_INFINITY), &inf_bp);
        assert!(out.x.is_nan() && out.y.is_nan());

        // Saturation rather than wrap-around at the top of the f32 range.
        let max_bp = box_props(
            edges(0.0, 0.0, 0.0, 0.0),
            edges(f32::MAX, 0.0, 0.0, f32::MAX),
            edges(f32::MAX, 0.0, 0.0, f32::MAX),
        );
        let out = calculate_content_box_pos(pos(f32::MAX, f32::MAX), &max_bp);
        assert!(out.x.is_infinite() && out.x.is_sign_positive());
        assert!(out.y.is_infinite() && out.y.is_sign_positive());
    }

    // ==================================================================
    // check_scrollbar_change (numeric / predicate)
    // ==================================================================

    fn scrollbars(h: bool, v: bool, w: f32) -> ScrollbarRequirements {
        ScrollbarRequirements {
            needs_horizontal: h,
            needs_vertical: v,
            bar_kind: crate::solver3::scrollbar::ScrollbarKind::Classic,
            scrollbar_width: w,
            scrollbar_height: w,
            visual_width_px: w,
        }
    }

    fn tree_with_scrollbar_info(info: Option<ScrollbarRequirements>) -> LayoutTree {
        let mut warm = warm_default(1);
        warm[0].scrollbar_info = info;
        build_tree(vec![plain(None)], warm, &[vec![]])
    }

    #[test]
    fn check_scrollbar_change_skip_flag_short_circuits_everything() {
        let tree = tree_with_scrollbar_info(Some(scrollbars(false, false, 0.0)));
        // Even a full add of both scrollbars is suppressed by the skip flag.
        assert!(!check_scrollbar_change(
            &tree,
            0,
            &scrollbars(true, true, 16.0),
            true
        ));
    }

    #[test]
    fn check_scrollbar_change_out_of_range_node_is_false() {
        let tree = tree_with_scrollbar_info(None);
        assert!(!check_scrollbar_change(
            &tree,
            1,
            &scrollbars(true, true, 16.0),
            false
        ));
        assert!(!check_scrollbar_change(
            &tree,
            usize::MAX,
            &scrollbars(true, true, 16.0),
            false
        ));
    }

    #[test]
    fn check_scrollbar_change_without_previous_info_uses_needs_reflow() {
        let tree = tree_with_scrollbar_info(None);
        // No reserved space → nothing to reflow for.
        assert!(!check_scrollbar_change(
            &tree,
            0,
            &scrollbars(true, true, 0.0),
            false
        ));
        // Reserved space → reflow.
        assert!(check_scrollbar_change(
            &tree,
            0,
            &scrollbars(false, false, 16.0),
            false
        ));
        // NaN reserved width: `NaN > 0.0` is false → deterministic `false`, no panic.
        assert!(!check_scrollbar_change(
            &tree,
            0,
            &scrollbars(true, true, f32::NAN),
            false
        ));
    }

    #[test]
    fn check_scrollbar_change_detects_both_addition_and_removal() {
        let had_vertical = tree_with_scrollbar_info(Some(scrollbars(false, true, 16.0)));
        // Removal (vertical true → false) must be detected, not suppressed.
        assert!(check_scrollbar_change(
            &had_vertical,
            0,
            &scrollbars(false, false, 0.0),
            false
        ));
        // Addition of the horizontal bar.
        assert!(check_scrollbar_change(
            &had_vertical,
            0,
            &scrollbars(true, true, 16.0),
            false
        ));
        // No change at all.
        assert!(!check_scrollbar_change(
            &had_vertical,
            0,
            &scrollbars(false, true, 16.0),
            false
        ));
    }

    #[test]
    fn check_scrollbar_change_ignores_width_only_changes() {
        // BEHAVIOUR PIN: only the needs_horizontal/needs_vertical booleans are
        // compared. A scrollbar that keeps existing but changes reserved width
        // (e.g. a restyle from a classic to a thin scrollbar) does not trigger a
        // reflow here.
        let tree = tree_with_scrollbar_info(Some(scrollbars(false, true, 16.0)));
        assert!(!check_scrollbar_change(
            &tree,
            0,
            &scrollbars(false, true, 4.0),
            false
        ));
    }

    #[test]
    fn check_scrollbar_change_ignores_a_flip_between_two_zero_reservation_states() {
        // Overlay scrollbars reserve nothing, so a bar appearing or vanishing
        // cannot change the available space a reflow would recompute. Same for
        // the post-layout `apply_virtual_scroll_necessity` amendment, which
        // raises a flag without reserving a gutter — without this, an
        // `overflow: auto` VirtualView asked for a full extra layout pass on
        // every single pass, forever.
        let overlay_bar = tree_with_scrollbar_info(Some(scrollbars(false, true, 0.0)));
        assert!(!check_scrollbar_change(
            &overlay_bar,
            0,
            &scrollbars(false, false, 0.0),
            false
        ));
        let no_bar = tree_with_scrollbar_info(Some(scrollbars(false, false, 0.0)));
        assert!(!check_scrollbar_change(
            &no_bar,
            0,
            &scrollbars(false, true, 0.0),
            false
        ));

        // A space-reserving bar on EITHER side still forces the reflow.
        assert!(check_scrollbar_change(
            &no_bar,
            0,
            &scrollbars(false, true, 16.0),
            false
        ));
        let classic_bar = tree_with_scrollbar_info(Some(scrollbars(false, true, 16.0)));
        assert!(check_scrollbar_change(
            &classic_bar,
            0,
            &scrollbars(false, false, 0.0),
            false
        ));
    }

    // ==================================================================
    // apply_virtual_scroll_necessity
    // ==================================================================

    /// `body(0) > node(1)`, where node 1 carries `.vv` and the given node type.
    fn dom_with_styled_child(node_type: NodeType, css_str: &str) -> StyledDom {
        styled(
            Dom::create_body().with_child(
                Dom::create_node(node_type)
                    .with_ids_and_classes(vec![IdOrClass::Class("vv".into())].into()),
            ),
            css_str,
        )
    }

    fn no_scrollbars() -> ScrollbarRequirements {
        scrollbars(false, false, 0.0)
    }

    #[test]
    fn apply_virtual_scroll_necessity_raises_the_axis_the_virtual_document_overflows() {
        let dom = dom_with_styled_child(
            NodeType::VirtualView,
            ".vv { overflow-x: hidden; overflow-y: auto; }",
        );
        let mut info = no_scrollbars();
        assert!(apply_virtual_scroll_necessity(
            &dom,
            NodeId::new(1),
            size(100.0, 1000.0),
            size(100.0, 100.0),
            &mut info,
        ));
        assert!(info.needs_vertical);
        assert!(!info.needs_horizontal, "the hidden axis never gains a bar");
        // Layout has already run: no gutter is reserved after the fact.
        assert_eq!(info.scrollbar_width, 0.0);
        assert_eq!(info.scrollbar_height, 0.0);
    }

    #[test]
    fn apply_virtual_scroll_necessity_ignores_everything_that_is_not_a_virtual_view() {
        // Same CSS, same overflowing virtual size — a plain div's necessity is
        // layout's business and must not be second-guessed here.
        let dom = dom_with_styled_child(NodeType::Div, ".vv { overflow: auto; }");
        let mut info = no_scrollbars();
        assert!(!apply_virtual_scroll_necessity(
            &dom,
            NodeId::new(1),
            size(1000.0, 1000.0),
            size(100.0, 100.0),
            &mut info,
        ));
        assert!(!info.needs_vertical && !info.needs_horizontal);

        // An out-of-range node is inert rather than a panic.
        let mut info = no_scrollbars();
        assert!(!apply_virtual_scroll_necessity(
            &dom,
            NodeId::new(9_999),
            size(1000.0, 1000.0),
            size(100.0, 100.0),
            &mut info,
        ));
    }

    #[test]
    fn apply_virtual_scroll_necessity_honours_the_one_pixel_epsilon_and_the_overflow_value() {
        let auto = dom_with_styled_child(NodeType::VirtualView, ".vv { overflow: auto; }");
        // Exactly at the boundary: 101 is NOT > 100 + 1 — same tolerance as
        // check_scrollbar_necessity, so sub-pixel noise cannot flicker a bar.
        let mut info = no_scrollbars();
        assert!(!apply_virtual_scroll_necessity(
            &auto,
            NodeId::new(1),
            size(101.0, 101.0),
            size(100.0, 100.0),
            &mut info,
        ));
        // One pixel past it raises both axes.
        let mut info = no_scrollbars();
        assert!(apply_virtual_scroll_necessity(
            &auto,
            NodeId::new(1),
            size(102.0, 102.0),
            size(100.0, 100.0),
            &mut info,
        ));
        assert!(info.needs_horizontal && info.needs_vertical);

        // `hidden` is a scroll container but not a user-scrollable one: no bar,
        // however large the virtual document is.
        let hidden = dom_with_styled_child(NodeType::VirtualView, ".vv { overflow: hidden; }");
        let mut info = no_scrollbars();
        assert!(!apply_virtual_scroll_necessity(
            &hidden,
            NodeId::new(1),
            size(9999.0, 9999.0),
            size(100.0, 100.0),
            &mut info,
        ));
        assert!(!info.needs_horizontal && !info.needs_vertical);
    }

    #[test]
    fn apply_virtual_scroll_necessity_never_lowers_a_flag_layout_already_raised() {
        // `overflow: scroll` sets needs_* unconditionally at layout time (and
        // reserves the gutter). A virtual size that fits must not undo that.
        let dom = dom_with_styled_child(NodeType::VirtualView, ".vv { overflow-y: scroll; }");
        let mut info = scrollbars(false, true, 16.0);
        assert!(!apply_virtual_scroll_necessity(
            &dom,
            NodeId::new(1),
            size(100.0, 10.0),
            size(100.0, 100.0),
            &mut info,
        ));
        assert!(info.needs_vertical, "the reserved bar survives");
        assert_eq!(
            info.scrollbar_width, 16.0,
            "and keeps its layout reservation"
        );
    }

    // ==================================================================
    // shift_subtree_position (numeric)
    // ==================================================================

    /// 0 -> [1, 2]; 1 -> [3]
    fn shift_fixture() -> (LayoutTree, PositionVec) {
        let tree = build_tree(
            vec![plain(None), plain(Some(0)), plain(Some(0)), plain(Some(1))],
            warm_default(4),
            &[vec![1, 2], vec![3], vec![], vec![]],
        );
        let positions = vec![
            pos(0.0, 0.0),
            pos(10.0, 10.0),
            pos(20.0, 20.0),
            pos(30.0, 30.0),
        ];
        (tree, positions)
    }

    #[test]
    fn shift_subtree_position_zero_delta_is_identity() {
        let (tree, mut positions) = shift_fixture();
        let before = positions.clone();
        shift_subtree_position(0, pos(0.0, 0.0), &tree, &mut positions);
        assert_eq!(positions, before);
    }

    #[test]
    fn shift_subtree_position_moves_the_subtree_and_leaves_siblings_alone() {
        let (tree, mut positions) = shift_fixture();
        shift_subtree_position(1, pos(5.0, -3.0), &tree, &mut positions);

        assert_eq!(positions[0], pos(0.0, 0.0), "parent untouched");
        assert_eq!(positions[1], pos(15.0, 7.0), "shifted node");
        assert_eq!(positions[2], pos(20.0, 20.0), "sibling untouched");
        assert_eq!(positions[3], pos(35.0, 27.0), "descendant follows");
    }

    #[test]
    fn shift_subtree_position_out_of_range_node_is_a_noop() {
        let (tree, mut positions) = shift_fixture();
        let before = positions.clone();
        shift_subtree_position(99, pos(5.0, 5.0), &tree, &mut positions);
        shift_subtree_position(usize::MAX, pos(5.0, 5.0), &tree, &mut positions);
        assert_eq!(positions, before);
    }

    #[test]
    fn shift_subtree_position_skips_nodes_without_a_stored_position() {
        let (tree, _) = shift_fixture();
        // Only node 0 has a position; 1..3 are missing from the vec entirely.
        let mut positions = vec![pos(1.0, 1.0)];
        shift_subtree_position(0, pos(2.0, 2.0), &tree, &mut positions);
        assert_eq!(positions.len(), 1, "the vec is not grown by the shift");
        assert_eq!(positions[0], pos(3.0, 3.0));
    }

    #[test]
    fn shift_subtree_position_leaves_the_unset_sentinel_unset() {
        // POSITION_UNSET is f32::MIN; adding a small delta to it is a no-op at
        // f32 precision, so an un-positioned node stays "unset" after a shift
        // instead of turning into a bogus near-MIN coordinate.
        let (tree, _) = shift_fixture();
        let mut positions = vec![
            pos(0.0, 0.0),
            POSITION_UNSET,
            POSITION_UNSET,
            POSITION_UNSET,
        ];
        shift_subtree_position(0, pos(7.0, 9.0), &tree, &mut positions);

        assert_eq!(pos_get(&positions, 0), Some(pos(7.0, 9.0)));
        assert!(pos_get(&positions, 1).is_none());
        assert!(pos_get(&positions, 3).is_none());
    }

    #[test]
    fn shift_subtree_position_nan_delta_is_confined_to_the_subtree() {
        let (tree, mut positions) = shift_fixture();
        shift_subtree_position(1, pos(f32::NAN, f32::NAN), &tree, &mut positions);

        assert!(positions[1].x.is_nan() && positions[1].y.is_nan());
        assert!(positions[3].x.is_nan(), "NaN reaches the descendant");
        assert!(!positions[2].x.is_nan(), "the sibling is untouched");
        assert_eq!(positions[0], pos(0.0, 0.0));
    }

    #[test]
    fn shift_subtree_position_walks_a_deep_chain_without_blowing_the_stack() {
        const DEPTH: usize = 500;
        let mut nodes = vec![plain(None)];
        let mut child_lists: Vec<Vec<usize>> = vec![vec![1]];
        for i in 1..DEPTH {
            nodes.push(plain(Some(i - 1)));
            child_lists.push(if i + 1 < DEPTH { vec![i + 1] } else { vec![] });
        }
        let tree = build_tree(nodes, warm_default(DEPTH), &child_lists);
        let mut positions = vec![pos(0.0, 0.0); DEPTH];

        shift_subtree_position(0, pos(1.0, 2.0), &tree, &mut positions);

        assert_eq!(positions[0], pos(1.0, 2.0));
        assert_eq!(positions[DEPTH - 1], pos(1.0, 2.0));
    }

    // ==================================================================
    // position_bfc_child_descendants / position_flex_child_descendants
    // ==================================================================

    #[test]
    fn position_bfc_child_descendants_out_of_range_node_is_a_noop() {
        let (tree, mut positions) = shift_fixture();
        let before = positions.clone();
        position_bfc_child_descendants(&tree, 99, pos(1.0, 1.0), &mut positions);
        assert_eq!(positions, before);
    }

    #[test]
    fn position_bfc_child_descendants_converts_relative_to_absolute() {
        // 0 -> [1] -> [2]; node 1 has a 2px border + 3px padding on top/left.
        let bp = box_props(
            edges(0.0, 0.0, 0.0, 0.0),
            edges(2.0, 0.0, 0.0, 2.0),
            edges(3.0, 0.0, 0.0, 3.0),
        );
        let mut warm = warm_default(3);
        warm[1].relative_position = Some(pos(10.0, 20.0));
        warm[2].relative_position = Some(pos(1.0, 1.0));
        let tree = build_tree(
            vec![
                plain(None),
                hot(Some(0), None, Some(size(50.0, 50.0)), &bp),
                plain(Some(1)),
            ],
            warm,
            &[vec![1], vec![2], vec![]],
        );

        let mut positions: PositionVec = Vec::new();
        position_bfc_child_descendants(&tree, 0, pos(100.0, 200.0), &mut positions);

        // child: content-box origin + relative
        assert_eq!(pos_get(&positions, 1), Some(pos(110.0, 220.0)));
        // grandchild: child's own content box (abs + border + padding) + relative
        assert_eq!(
            pos_get(&positions, 2),
            Some(pos(110.0 + 5.0 + 1.0, 220.0 + 5.0 + 1.0))
        );
    }

    #[test]
    fn position_bfc_child_descendants_defaults_a_missing_relative_position_to_the_origin() {
        let tree = build_tree(
            vec![plain(None), plain(Some(0))],
            warm_default(2), // relative_position: None
            &[vec![1], vec![]],
        );
        let mut positions: PositionVec = Vec::new();
        position_bfc_child_descendants(&tree, 0, pos(7.0, 8.0), &mut positions);
        assert_eq!(pos_get(&positions, 1), Some(pos(7.0, 8.0)));
    }

    #[test]
    fn position_flex_child_descendants_rejects_a_dangling_child_index() {
        // children_arena points at a node that does not exist → Err, not a panic.
        let mut tree = build_tree(vec![plain(None)], warm_default(1), &[vec![99]]);
        let mut positions: PositionVec = Vec::new();
        let r = position_flex_child_descendants(
            &mut tree,
            0,
            pos(0.0, 0.0),
            size(100.0, 100.0),
            &mut positions,
        );
        assert!(r.is_err());
    }

    #[test]
    fn position_flex_child_descendants_positions_children_and_grandchildren() {
        let mut warm = warm_default(3);
        warm[1].relative_position = Some(pos(5.0, 5.0));
        warm[2].relative_position = Some(pos(2.0, 2.0));
        let mut tree = build_tree(
            vec![plain(None), plain(Some(0)), plain(Some(1))],
            warm,
            &[vec![1], vec![2], vec![]],
        );

        let mut positions: PositionVec = Vec::new();
        position_flex_child_descendants(
            &mut tree,
            0,
            pos(50.0, 60.0),
            size(100.0, 100.0),
            &mut positions,
        )
        .expect("well-formed tree");

        assert_eq!(pos_get(&positions, 1), Some(pos(55.0, 65.0)));
        assert_eq!(pos_get(&positions, 2), Some(pos(57.0, 67.0)));
    }

    // ==================================================================
    // collect_children_dom_ids / layout_relevant_child_count
    // ==================================================================

    #[test]
    fn collect_children_dom_ids_skips_display_none_children() {
        // body(0) > [ div(1), div.hide(2), div(3) ]
        let sd = styled(
            Dom::create_body()
                .with_child(Dom::create_div())
                .with_child(div_class("hide"))
                .with_child(Dom::create_div()),
            ".hide { display: none; }",
        );

        let children = collect_children_dom_ids(&sd, NodeId::ZERO);
        assert_eq!(children, vec![NodeId::new(1), NodeId::new(3)]);
    }

    #[test]
    fn collect_children_dom_ids_for_leaves_and_unknown_parents_is_empty() {
        let sd = styled(Dom::create_body().with_child(Dom::create_div()), "");

        // A leaf has no children.
        assert!(collect_children_dom_ids(&sd, NodeId::new(1)).is_empty());
        // An id past the end of the hierarchy must not panic.
        assert!(collect_children_dom_ids(&sd, NodeId::new(999)).is_empty());
        assert!(collect_children_dom_ids(&sd, NodeId::new(usize::MAX)).is_empty());
    }

    #[test]
    fn layout_relevant_child_count_counts_only_boxes_the_builder_would_emit() {
        // body(0) > [ div(1), text " "(2), div.hide(3) ]
        let sd = styled(
            Dom::create_body()
                .with_child(Dom::create_div())
                .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(" "))
                .with_child(div_class("hide")),
            ".hide { display: none; }",
        );
        let children = [NodeId::new(1), NodeId::new(2), NodeId::new(3)];

        // display:none is dropped, and the whitespace-only inline run between
        // block siblings collapses → only the first div survives.
        assert_eq!(layout_relevant_child_count(&sd, &children, NodeId::ZERO), 1);
        // Empty input → 0, no panic.
        assert_eq!(layout_relevant_child_count(&sd, &[], NodeId::ZERO), 0);
    }

    // ==================================================================
    // is_whitespace_only_inline_run (predicate)
    // ==================================================================

    #[test]
    fn is_whitespace_only_inline_run_empty_run_is_true() {
        let sd = whitespace_dom("");
        assert!(is_whitespace_only_inline_run(&sd, &[], NodeId::new(1)));
    }

    #[test]
    fn is_whitespace_only_inline_run_detects_collapsible_whitespace_text() {
        let sd = whitespace_dom("");
        // " \n\t" — only ASCII whitespace.
        assert!(is_whitespace_only_inline_run(
            &sd,
            &[(0, NodeId::new(2))],
            NodeId::new(1)
        ));
        // "hi" — real text.
        assert!(!is_whitespace_only_inline_run(
            &sd,
            &[(1, NodeId::new(3))],
            NodeId::new(1)
        ));
        // A mixed run is not whitespace-only.
        assert!(!is_whitespace_only_inline_run(
            &sd,
            &[(0, NodeId::new(2)), (1, NodeId::new(3))],
            NodeId::new(1)
        ));
    }

    #[test]
    fn is_whitespace_only_inline_run_rejects_elements_and_non_ascii_spaces() {
        let sd = whitespace_dom("");
        // A <div> in the run is not a text node → wrapper required.
        assert!(!is_whitespace_only_inline_run(
            &sd,
            &[(2, NodeId::new(4))],
            NodeId::new(1)
        ));
        // U+00A0 NO-BREAK SPACE is *not* collapsible whitespace in CSS, and the
        // ASCII-only char set correctly treats it as real content.
        assert!(!is_whitespace_only_inline_run(
            &sd,
            &[(3, NodeId::new(5))],
            NodeId::new(1)
        ));
    }

    #[test]
    fn is_whitespace_only_inline_run_respects_white_space_pre() {
        // With `white-space: pre` on the parent, whitespace is significant and the
        // anonymous IFC wrapper must still be created.
        let sd = whitespace_dom(".p { white-space: pre; }");
        assert!(!is_whitespace_only_inline_run(
            &sd,
            &[(0, NodeId::new(2))],
            NodeId::new(1)
        ));

        // Sanity: the same run collapses without the `pre`.
        let sd = whitespace_dom(".p { white-space: normal; }");
        assert!(is_whitespace_only_inline_run(
            &sd,
            &[(0, NodeId::new(2))],
            NodeId::new(1)
        ));
    }

    // ==================================================================
    // reposition_clean_subtrees / reposition_block_flow_siblings
    // ==================================================================

    #[test]
    fn reposition_clean_subtrees_ignores_empty_and_dangling_roots() {
        let sd = styled(Dom::create_body().with_child(Dom::create_div()), "");
        let tree = build_tree(
            vec![
                hot(
                    None,
                    Some(NodeId::ZERO),
                    Some(size(100.0, 100.0)),
                    &zero_box_props(),
                ),
                plain(Some(0)),
            ],
            warm_default(2),
            &[vec![1], vec![]],
        );
        let mut positions = vec![pos(0.0, 0.0), pos(1.0, 1.0)];
        let before = positions.clone();

        // No dirty roots → nothing to reposition.
        reposition_clean_subtrees(&sd, &tree, &BTreeSet::new(), &BTreeMap::new(), &mut positions);
        assert_eq!(positions, before);

        // A layout root that isn't in the tree must not panic.
        let mut roots = BTreeSet::new();
        roots.insert(99);
        roots.insert(usize::MAX);
        reposition_clean_subtrees(&sd, &tree, &roots, &BTreeMap::new(), &mut positions);
        assert_eq!(positions, before);
    }

    #[test]
    fn reposition_clean_subtrees_skips_flex_parents() {
        let sd = styled(Dom::create_body().with_child(Dom::create_div()), "");
        let mut nodes = vec![
            hot(
                None,
                Some(NodeId::ZERO),
                Some(size(100.0, 100.0)),
                &zero_box_props(),
            ),
            plain(Some(0)),
        ];
        nodes[0].formatting_context = FormattingContext::Flex;
        let tree = build_tree(nodes, warm_default(2), &[vec![1], vec![]]);

        let mut positions = vec![pos(0.0, 0.0), pos(1.0, 1.0)];
        let before = positions.clone();
        let mut roots = BTreeSet::new();
        roots.insert(1);

        // Taffy owns flex layout; the sibling-repositioning shortcut is skipped.
        reposition_clean_subtrees(&sd, &tree, &roots, &BTreeMap::new(), &mut positions);
        assert_eq!(positions, before);
    }

    /// body(0), bordered 5 and padded 3, at (10, 20): its content box starts
    /// at (18, 28). Children 1 (50 high), 2 (30 high) and 3 (10 high) stand
    /// below each other with a gap of 4 between 1 and 2 (a collapsed margin
    /// the box props do not show); 4 is a grandchild inside 2.
    fn three_stacked_children() -> (StyledDom, LayoutTree, Vec<LogicalPosition>) {
        let sd = styled(Dom::create_body().with_child(Dom::create_div()), "");
        let parent_bp = box_props(
            edges(0.0, 0.0, 0.0, 0.0),
            edges(5.0, 5.0, 5.0, 5.0), // border
            edges(3.0, 3.0, 3.0, 3.0), // padding
        );
        let tree = build_tree(
            vec![
                hot(
                    None,
                    Some(NodeId::ZERO),
                    Some(size(200.0, 200.0)),
                    &parent_bp,
                ),
                hot(Some(0), None, Some(size(200.0, 50.0)), &zero_box_props()),
                hot(Some(0), None, Some(size(200.0, 30.0)), &zero_box_props()),
                hot(Some(0), None, Some(size(200.0, 10.0)), &zero_box_props()),
                plain(Some(2)),
            ],
            warm_default(5),
            &[vec![1, 2, 3], vec![], vec![4], vec![], vec![]],
        );
        let positions = vec![
            pos(10.0, 20.0),  // parent (border-box origin)
            pos(18.0, 28.0),  // child 1
            pos(18.0, 82.0),  // child 2: 28 + 50 + the gap of 4
            pos(18.0, 112.0), // child 3: 82 + 30
            pos(20.0, 85.0),  // the grandchild in 2
        ];
        (sd, tree, positions)
    }

    /// A3-solver-29. A root that kept its size moves none of its siblings:
    /// not the one before it, not the ones after it. (They were all stacked
    /// again from `parent position + padding`, without the border and without
    /// the gap: child 1 went to (13, 23), child 3 to (13, 103).)
    #[test]
    fn reposition_block_flow_siblings_keeps_the_siblings_of_a_root_that_kept_its_size() {
        let (sd, tree, mut positions) = three_stacked_children();
        let before = positions.clone();
        let mut roots = BTreeSet::new();
        roots.insert(2);
        let mut sizes_before = BTreeMap::new();
        sizes_before.insert(2, size(200.0, 30.0));

        reposition_block_flow_siblings(&sd, 0, &tree, &roots, &sizes_before, &mut positions);

        assert_eq!(positions, before);
    }

    /// A3-solver-29. A root that grew pushes what follows it by its growth,
    /// subtree and all, and leaves what stands before it and every x alone.
    /// Child 1 grew from 20 to 50: child 2 from 82 to 112, its grandchild
    /// from 85 to 115, child 3 from 112 to 142.
    #[test]
    fn reposition_block_flow_siblings_moves_what_follows_a_root_by_what_it_grew() {
        let (sd, tree, mut positions) = three_stacked_children();
        let mut roots = BTreeSet::new();
        roots.insert(1);
        let mut sizes_before = BTreeMap::new();
        sizes_before.insert(1, size(200.0, 20.0));

        reposition_block_flow_siblings(&sd, 0, &tree, &roots, &sizes_before, &mut positions);

        assert_eq!(positions[0], pos(10.0, 20.0));
        assert_eq!(positions[1], pos(18.0, 28.0), "the root stays where it was laid out");
        assert_eq!(positions[2], pos(18.0, 112.0));
        assert_eq!(positions[3], pos(18.0, 142.0));
        assert_eq!(positions[4], pos(20.0, 115.0), "the grandchild moves with its parent");
    }

    /// A3-solver-29. A root whose former size is unknown (built fresh): what
    /// follows is stacked from its end, from the parent's CONTENT box - inside
    /// the border AND the padding - at the cross position each child had. The
    /// child before the root stays. Root 2 ends at 82 + 30 = 112: child 3
    /// stands at (18 + 0, 28 + (112 - 28)) = (18, 112).
    #[test]
    fn reposition_block_flow_siblings_stacks_what_follows_a_root_of_unknown_former_size() {
        let (sd, tree, mut positions) = three_stacked_children();
        // Child 3 stood somewhere else before (the root's old extent).
        positions[3] = pos(18.0, 300.0);
        let mut roots = BTreeSet::new();
        roots.insert(2);

        reposition_block_flow_siblings(&sd, 0, &tree, &roots, &BTreeMap::new(), &mut positions);

        assert_eq!(positions[1], pos(18.0, 28.0), "before the root: untouched");
        assert_eq!(positions[2], pos(18.0, 82.0), "the root stays where it was laid out");
        assert_eq!(
            positions[3],
            pos(18.0, 112.0),
            "stacked at the root's end, inside the parent's border and padding"
        );
    }

    // ==================================================================
    // compute_counters
    // ==================================================================

    #[test]
    fn compute_counters_on_an_empty_or_anonymous_tree_does_not_panic() {
        let sd = styled(Dom::create_body(), "");
        let mut counters: HashMap<(usize, String), i32> = HashMap::new();

        // Root index past the end of the node list.
        let empty = build_tree(Vec::new(), Vec::new(), &[]);
        compute_counters(&sd, &empty, &mut counters);
        assert!(counters.is_empty());

        // Anonymous root (no dom_node_id) with an anonymous child.
        let anon = build_tree(
            vec![plain(None), plain(Some(0))],
            warm_default(2),
            &[vec![1], vec![]],
        );
        compute_counters(&sd, &anon, &mut counters);
        assert!(counters.is_empty());
    }

    #[test]
    fn compute_counters_increments_the_list_item_counter_in_document_order() {
        // body(0) > [ div.li(1), div.li(2) ]
        let sd = styled(
            Dom::create_body()
                .with_child(div_class("li"))
                .with_child(div_class("li")),
            ".li { display: list-item; }",
        );
        let tree = build_tree(
            vec![
                hot(
                    None,
                    Some(NodeId::ZERO),
                    Some(size(100.0, 100.0)),
                    &zero_box_props(),
                ),
                hot(
                    Some(0),
                    Some(NodeId::new(1)),
                    Some(size(100.0, 10.0)),
                    &zero_box_props(),
                ),
                hot(
                    Some(0),
                    Some(NodeId::new(2)),
                    Some(size(100.0, 10.0)),
                    &zero_box_props(),
                ),
            ],
            warm_default(3),
            &[vec![1, 2], vec![], vec![]],
        );

        let mut counters: HashMap<(usize, String), i32> = HashMap::new();
        compute_counters(&sd, &tree, &mut counters);

        // CSS Lists 3 § 3: `display: list-item` auto-increments "list-item".
        assert_eq!(counters.get(&(1, "list-item".to_string())), Some(&1));
        assert_eq!(counters.get(&(2, "list-item".to_string())), Some(&2));
        // The non-list-item root never enters a counter scope.
        assert_eq!(counters.get(&(0, "list-item".to_string())), None);
    }

    #[test]
    fn compute_counters_leaves_plain_elements_alone() {
        let sd = styled(Dom::create_body().with_child(Dom::create_div()), "");
        let tree = build_tree(
            vec![
                hot(
                    None,
                    Some(NodeId::ZERO),
                    Some(size(100.0, 100.0)),
                    &zero_box_props(),
                ),
                hot(
                    Some(0),
                    Some(NodeId::new(1)),
                    Some(size(100.0, 10.0)),
                    &zero_box_props(),
                ),
            ],
            warm_default(2),
            &[vec![1], vec![]],
        );

        let mut counters: HashMap<(usize, String), i32> = HashMap::new();
        compute_counters(&sd, &tree, &mut counters);
        assert!(
            counters.is_empty(),
            "no counter-reset/increment → no counters"
        );
    }

    /// `body(0) > ol(1) > [ li(2), li(3) > ol(4) > [ li(5), li(6) ] ]`, the
    /// layout tree numbered like the DOM.
    fn nested_lists() -> (StyledDom, LayoutTree) {
        let sd = styled(
            Dom::create_body().with_child(
                Dom::create_ol()
                    .with_child(Dom::create_li())
                    .with_child(
                        Dom::create_li().with_child(
                            Dom::create_ol()
                                .with_child(Dom::create_li())
                                .with_child(Dom::create_li()),
                        ),
                    ),
            ),
            "",
        );
        let node = |parent: Option<usize>, dom: usize| {
            hot(
                parent,
                Some(NodeId::new(dom)),
                Some(size(100.0, 10.0)),
                &zero_box_props(),
            )
        };
        let tree = build_tree(
            vec![
                node(None, 0),
                node(Some(0), 1),
                node(Some(1), 2),
                node(Some(1), 3),
                node(Some(3), 4),
                node(Some(4), 5),
                node(Some(4), 6),
            ],
            warm_default(7),
            &[vec![1], vec![2, 3], vec![], vec![4], vec![5, 6], vec![], vec![]],
        );
        (sd, tree)
    }

    fn list_item_value(counters: &HashMap<(usize, String), i32>, node: usize) -> Option<i32> {
        counters.get(&(node, "list-item".to_string())).copied()
    }

    /// A list keeps its numbering while the pointer is over it (or it holds
    /// the focus): a pseudo-state changes which declarations apply, never
    /// whether the list's own `counter-reset` (the UA sheet's, here) counts.
    /// CSS Lists 3 section 4.4: `ol` / `ul` reset `list-item`, so the inner
    /// list counts 1, 2 again in every state.
    #[test]
    fn a_hovered_list_keeps_its_numbering() {
        let (mut sd, tree) = nested_lists();
        let mut at_rest: HashMap<(usize, String), i32> = HashMap::new();
        compute_counters(&sd, &tree, &mut at_rest);
        assert_eq!(
            (list_item_value(&at_rest, 5), list_item_value(&at_rest, 6)),
            (Some(1), Some(2)),
            "premise: at rest the inner list counts from 1"
        );

        {
            let mut nodes = sd.styled_nodes.as_container_mut();
            nodes[NodeId::new(4)].styled_node_state.hover = true;
            nodes[NodeId::new(5)].styled_node_state.focused = true;
        }
        let mut hovered: HashMap<(usize, String), i32> = HashMap::new();
        compute_counters(&sd, &tree, &mut hovered);
        assert_eq!(
            (list_item_value(&hovered, 5), list_item_value(&hovered, 6)),
            (Some(1), Some(2)),
            "the hovered inner list still resets list-item (it continued the outer list's count)"
        );
        assert_eq!(
            (list_item_value(&hovered, 2), list_item_value(&hovered, 3)),
            (Some(1), Some(2)),
            "the outer list is untouched by the inner one's state"
        );
    }
}

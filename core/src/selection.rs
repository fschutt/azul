//! Bidi- and line-break-aware text cursors, multi-cursor editing, and selection ranges.
//!
//! - [`ContentIndex`], [`GraphemeClusterId`], [`TextCursor`], and [`SelectionRange`]:
//!   grapheme-cluster positions with leading/trailing affinity.
//! - [`TextBlock`] and [`MultiCursorState`]: IFC-scoped local and peer cursor sets.
//! - [`TextSelection`]: W3C Anchor/Focus selection state spanning multiple text blocks.

use alloc::{collections::BTreeMap, vec::Vec};
use core::sync::atomic::{AtomicU64, Ordering};

use azul_css::props::basic::color::{ColorU, OptionColorU};

use crate::dom::{DomId, DomNodeId, NodeId};

/// A stable, logical pointer to an item within the original `InlineContent` array.
///
/// This structure eliminates the need for string concatenation and byte-offset math
/// by tracking both the run index and the item index within that run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContentIndex {
    /// The index of the `InlineContent` run in the original input array.
    pub run_index: u32,
    /// The byte index of the character or item *within* that run's string.
    pub item_index: u32,
}

/// A stable, logical identifier for a grapheme cluster.
///
/// This survives Bidi reordering and line breaking, making it ideal for tracking
/// text positions for selection and cursor logic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(C)]
pub struct GraphemeClusterId {
    /// The `run_index` from the source `ContentIndex`.
    pub source_run: u32,
    /// The byte index of the start of the cluster in its original `StyledRun`.
    pub start_byte_in_run: u32,
}

/// Represents the logical position of the cursor *between* two grapheme clusters
/// or at the start/end of the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Ord, PartialOrd)]
#[repr(C)]
pub enum CursorAffinity {
    /// The cursor is at the leading edge of the character (left in LTR, right in RTL).
    Leading,
    /// The cursor is at the trailing edge of the character (right in LTR, left in RTL).
    Trailing,
}

/// Represents a precise cursor location in the logical text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Ord, PartialOrd)]
#[repr(C)]
pub struct TextCursor {
    /// The grapheme cluster the cursor is associated with.
    pub cluster_id: GraphemeClusterId,
    /// The edge of the cluster the cursor is on.
    pub affinity: CursorAffinity,
}

impl_option!(
    TextCursor,
    OptionTextCursor,
    [Debug, Clone, Copy, PartialEq, Eq, Hash, Ord, PartialOrd]
);

/// Represents a range of selected text. The direction is implicit (start can be
/// logically after end if selecting backwards).
#[derive(Debug, PartialOrd, Ord, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(C)]
pub struct SelectionRange {
    /// Inclusive start cursor of the selected range.
    pub start: TextCursor,
    /// Exclusive end cursor of the selected range.
    pub end: TextCursor,
}

impl_option!(
    SelectionRange,
    OptionSelectionRange,
    [Debug, Clone, Copy, PartialEq, Eq, Hash, Ord, PartialOrd]
);

impl_vec!(
    SelectionRange,
    SelectionRangeVec,
    SelectionRangeVecDestructor,
    SelectionRangeVecDestructorType,
    SelectionRangeVecSlice,
    OptionSelectionRange
);
impl_vec_debug!(SelectionRange, SelectionRangeVec);
impl_vec_clone!(
    SelectionRange,
    SelectionRangeVec,
    SelectionRangeVecDestructor
);
impl_vec_partialeq!(SelectionRange, SelectionRangeVec);
impl_vec_partialord!(SelectionRange, SelectionRangeVec);

/// A single selection, which can be either a blinking cursor or a highlighted range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(C, u8)]
pub enum Selection {
    /// Collapsed single-position text insertion caret.
    Cursor(TextCursor),
    /// Non-empty selection spanning from anchor to focus `TextCursor`.
    Range(SelectionRange),
}

impl_option!(
    Selection,
    OptionSelection,
    [Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord]
);

impl_vec!(
    Selection,
    SelectionVec,
    SelectionVecDestructor,
    SelectionVecDestructorType,
    SelectionVecSlice,
    OptionSelection
);
impl_vec_debug!(Selection, SelectionVec);
impl_vec_clone!(Selection, SelectionVec, SelectionVecDestructor);
impl_vec_partialeq!(Selection, SelectionVec);
impl_vec_partialord!(Selection, SelectionVec);

// Multi-cursor support

/// Process-unique, monotonic `u64` identifier for a cursor or selection in `MultiCursorState` (implements `Copy` for C API compatibility).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(C)]
pub struct SelectionId {
    /// Opaque 64-bit identifier distinguishing independent text or document selections.
    pub inner: u64,
}

impl SelectionId {
    /// Generate a new unique `SelectionId`.
    pub fn new() -> Self {
        // Process-wide: `SelectionId::default()` is a C-API entry point (api.json) with no
        // `MultiCursorState` to ask, and the ids are said to be unique for the life of the process.
        static COUNTER: AtomicU64 = AtomicU64::new(1);
        Self {
            inner: COUNTER.fetch_add(1, Ordering::Relaxed),
        }
    }
}

/// Note: `Default` generates a new unique ID (increments global counter),
/// rather than returning a zero/sentinel value.
impl Default for SelectionId {
    fn default() -> Self {
        Self::new()
    }
}

impl_option!(
    SelectionId,
    OptionSelectionId,
    [Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord]
);

impl_vec!(
    SelectionId,
    SelectionIdVec,
    SelectionIdVecDestructor,
    SelectionIdVecDestructorType,
    SelectionIdVecSlice,
    OptionSelectionId
);
impl_vec_debug!(SelectionId, SelectionIdVec);
impl_vec_clone!(SelectionId, SelectionIdVec, SelectionIdVecDestructor);
impl_vec_partialeq!(SelectionId, SelectionIdVec);
impl_vec_partialord!(SelectionId, SelectionIdVec);

/// Where somebody is in a text: a caret or a selected range in one block, with a name that stays.
///
/// One shape for the carets of the person at this keyboard ([`MultiCursorState`]), for a second keyboard at the
/// same window and for other people in the same document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IdentifiedSelection {
    /// Stays while the selection moves and grows.
    pub id: SelectionId,
    /// Whose it is.
    pub owner: SelectionOwner,
    /// The text block the cursors count in.
    pub block: TextBlock,
    /// The caret, or the range from its anchor (`start`) to the end that moves (`end`).
    pub selection: Selection,
    /// Its own colour; without one the colour of its owner.
    pub color: OptionColorU,
}

impl IdentifiedSelection {
    /// A new one of `owner`.
    #[must_use]
    pub fn new(owner: SelectionOwner, block: TextBlock, selection: Selection) -> Self {
        Self { id: SelectionId::new(), owner, block, selection, color: OptionColorU::None }
    }

    /// The end that moves: where the caret is, and what the next key moves.
    #[must_use]
    pub const fn cursor(&self) -> TextCursor {
        match self.selection {
            Selection::Cursor(cursor) => cursor,
            Selection::Range(range) => range.end,
        }
    }

    /// The selected range, `None` for a caret.
    #[must_use]
    pub fn range(&self) -> Option<SelectionRange> {
        match self.selection {
            Selection::Range(range) if range.start != range.end => Some(range),
            _ => None,
        }
    }

    /// Moves along when somebody changed the text of its block.
    pub fn shift_across_diff(&mut self, diff: &RunTextDiff) {
        self.selection = match self.selection {
            Selection::Cursor(cursor) => Selection::Cursor(diff.map_cursor(cursor)),
            Selection::Range(range) => {
                let (start, end) = (diff.map_cursor(range.start), diff.map_cursor(range.end));
                if start == end { Selection::Cursor(start) } else { Selection::Range(SelectionRange { start, end }) }
            }
        };
    }

    /// The same one in the next build of the page; `None` when its block is gone.
    #[must_use]
    pub fn remapped(self, dom: DomId, resolve: impl Fn(NodeId) -> Option<NodeId>) -> Option<Self> {
        if self.block.dom() != dom {
            return Some(self);
        }
        self.block.remap(resolve).map(|block| Self { block, ..self })
    }
}

/// Globally unique 128-bit identifier for the owner of a cursor or selection.
///
/// - Carries an application-assigned ID (server, CRDT peer, or user account) across networks, complementing the local engine-assigned `SelectionId`.
/// - Split into two `u64` fields for C ABI compatibility.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
pub struct SelectionOwner {
    /// Upper 64 bits of the 128-bit collaborator or window selection owner ID.
    pub high: u64,
    /// Lower 64 bits of the 128-bit collaborator or window selection owner ID.
    pub low: u64,
}

impl SelectionOwner {
    /// Local user owner (all-zero default).
    pub const LOCAL: Self = Self { high: 0, low: 0 };

    #[must_use]
    pub const fn new(high: u64, low: u64) -> Self {
        Self { high, low }
    }

    /// Is this the local participant?
    #[must_use]
    pub const fn is_local(self) -> bool {
        self.high == 0 && self.low == 0
    }

    /// High 64-bit tag shared by all secondary seat owners, distinguishing them from
    /// `LOCAL` and random v4 peer UUIDs.
    pub const SEAT_HIGH: u64 = 0x5EA7_0000_0000_0001;

    /// Owner representing pointer/keyboard seat `seat_id` (`LOCAL` for primary seat 0;
    /// secondary seats render in their seat color).
    #[must_use]
    pub const fn seat(seat_id: u64) -> Self {
        if seat_id == 0 {
            return Self::LOCAL;
        }
        Self {
            high: Self::SEAT_HIGH,
            low: seat_id,
        }
    }

    /// Whether this owner is a (non-primary) seat at this machine.
    #[must_use]
    pub const fn is_seat(self) -> bool {
        self.high == Self::SEAT_HIGH
    }

    /// The seat this owner stands for, if it is one.
    #[must_use]
    pub const fn seat_id(self) -> Option<u64> {
        if self.is_seat() {
            Some(self.low)
        } else {
            None
        }
    }
}

// Text blocks (inline formatting context identity)

/// Inline formatting context (IFC) owning a [`TextCursor`]'s `source_run` and `start_byte_in_run`.
///
/// Minted by the layout resolver or [`TextBlock::remap`] (never constructed from a raw `NodeId`).
/// Ordering follows pre-order DOM document order, with an anonymous block sorting before an
/// element that is its own first node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextBlock {
    dom: DomId,
    key: TextBlockKey,
}

/// How a [`TextBlock`] is named inside its DOM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TextBlockKey {
    /// The element whose box establishes the inline formatting context: a
    /// paragraph, a list item, an `inline-block`, a flat editable.
    Element(NodeId),
    /// Anonymous block box (CSS 2 s9.2.1.1) wrapping inline content alongside block siblings
    /// (for example `"Item"` in `li > ["Item", ul]`), identified by its container and first
    /// DOM node in the run.
    Anonymous {
        /// The element whose box holds the anonymous block.
        parent: NodeId,
        /// The first DOM node inside the anonymous block.
        first_child: NodeId,
    },
}

impl TextBlock {
    /// For the layout's resolver ONLY (`LayoutTree::text_block_at`), and for
    /// tests that stand in for it. Everything else asks the resolver.
    #[doc(hidden)]
    #[must_use]
    pub const fn from_resolved(dom: DomId, key: TextBlockKey) -> Self {
        Self { dom, key }
    }

    /// The DOM the block belongs to.
    #[must_use]
    pub const fn dom(&self) -> DomId {
        self.dom
    }

    /// How the block is named in its DOM.
    #[must_use]
    pub const fn key(&self) -> TextBlockKey {
        self.key
    }

    /// Element owning the block's inline layout, or `None` for an anonymous block
    /// (edits target the container's inline run rather than a single node's text).
    #[must_use]
    pub const fn element(&self) -> Option<NodeId> {
        match self.key {
            TextBlockKey::Element(n) => Some(n),
            TextBlockKey::Anonymous { .. } => None,
        }
    }

    /// Element holding the block (itself for elements, or the container for an anonymous block),
    /// used for resolved style (`user-select`, `::selection`, editability) and ancestor walks.
    #[must_use]
    pub const fn container(&self) -> NodeId {
        match self.key {
            TextBlockKey::Element(n) => n,
            TextBlockKey::Anonymous { parent, .. } => parent,
        }
    }

    /// The first DOM node inside the block: its element, or the first node of
    /// an anonymous block's run. Its position in the arena is the block's
    /// position in the document.
    #[must_use]
    pub const fn first_node(&self) -> NodeId {
        match self.key {
            TextBlockKey::Element(n) => n,
            TextBlockKey::Anonymous { first_child, .. } => first_child,
        }
    }

    /// Whether this is an anonymous block box.
    #[must_use]
    pub const fn is_anonymous(&self) -> bool {
        matches!(self.key, TextBlockKey::Anonymous { .. })
    }

    /// [`Self::container`] as a `DomNodeId`.
    #[must_use]
    pub const fn container_dom_node(&self) -> DomNodeId {
        DomNodeId {
            dom: self.dom,
            node: crate::styled_dom::NodeHierarchyItemId::from_crate_internal(Some(
                self.container(),
            )),
        }
    }

    /// [`Self::element`] as a `DomNodeId`.
    #[must_use]
    pub fn element_dom_node(&self) -> Option<DomNodeId> {
        self.element().map(|n| DomNodeId {
            dom: self.dom,
            node: crate::styled_dom::NodeHierarchyItemId::from_crate_internal(Some(n)),
        })
    }

    /// The same block in a rebuilt DOM, through `resolve` (old id -> new id).
    /// `None` when a node that names the block did not survive.
    #[must_use]
    pub fn remap(self, resolve: impl Fn(NodeId) -> Option<NodeId>) -> Option<Self> {
        let key = match self.key {
            TextBlockKey::Element(n) => TextBlockKey::Element(resolve(n)?),
            TextBlockKey::Anonymous {
                parent,
                first_child,
            } => TextBlockKey::Anonymous {
                parent: resolve(parent)?,
                first_child: resolve(first_child)?,
            },
        };
        Some(Self { dom: self.dom, key })
    }
}

impl Ord for TextBlock {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.dom
            .cmp(&other.dom)
            .then_with(|| self.first_node().cmp(&other.first_node()))
            // An anonymous block starts before an element that is its first node.
            .then_with(|| other.is_anonymous().cmp(&self.is_anonymous()))
            .then_with(|| self.key.cmp(&other.key))
    }
}

impl PartialOrd for TextBlock {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// The carets and selections of the person at one keyboard, in the blocks of one editing host. An edit of that
/// keyboard goes through all of these and through nobody else's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiCursorState {
    /// In the order of the document; no two of one block touch.
    pub selections: Vec<IdentifiedSelection>,
    /// The one that was set last: the view, the input method and the keys that know one caret follow it.
    pub primary_id: SelectionId,
    /// The editing host, by a key that outlives a rebuild (`calculate_contenteditable_key`).
    pub contenteditable_key: u64,
}

impl MultiCursorState {
    /// The person's one caret or range.
    #[must_use]
    pub fn new(owner: SelectionOwner, block: TextBlock, selection: Selection, contenteditable_key: u64) -> Self {
        let first = IdentifiedSelection::new(owner, block, selection);
        Self { selections: vec![first], primary_id: first.id, contenteditable_key }
    }

    /// One caret of the first keyboard.
    #[must_use]
    pub fn new_with_cursor(cursor: TextCursor, block: TextBlock, contenteditable_key: u64) -> Self {
        Self::new(SelectionOwner::LOCAL, block, Selection::Cursor(cursor), contenteditable_key)
    }

    fn owner(&self) -> SelectionOwner {
        self.selections.first().map_or(SelectionOwner::LOCAL, |s| s.owner)
    }

    /// Adds a caret or a range in `block`, which is the primary then. One it touches becomes part of it.
    pub fn add(&mut self, block: TextBlock, selection: Selection) -> SelectionId {
        let added = IdentifiedSelection::new(self.owner(), block, selection);
        self.selections.push(added);
        self.primary_id = added.id;
        self.merge_overlapping();
        self.primary_id
    }

    /// Takes one away. `false` when there is none with this id.
    pub fn remove_selection(&mut self, id: SelectionId) -> bool {
        let before = self.selections.len();
        self.selections.retain(|s| s.id != id);
        self.selections.len() < before
    }

    /// The primary; when it is gone, the last one.
    #[must_use]
    pub fn get_primary(&self) -> Option<&IdentifiedSelection> {
        self.selections.iter().find(|s| s.id == self.primary_id).or_else(|| self.selections.last())
    }

    /// The block of the primary.
    #[must_use]
    pub fn block(&self) -> Option<TextBlock> {
        self.get_primary().map(|s| s.block)
    }

    /// The place of the primary's caret.
    #[must_use]
    pub fn get_primary_cursor(&self) -> Option<TextCursor> {
        self.get_primary().map(IdentifiedSelection::cursor)
    }

    /// Every block with a caret or a selection, in the order of the document.
    #[must_use]
    pub fn blocks(&self) -> Vec<TextBlock> {
        let mut blocks: Vec<TextBlock> = self.selections.iter().map(|s| s.block).collect();
        blocks.sort_unstable();
        blocks.dedup();
        blocks
    }

    /// The selections in `block`, as an edit of its text takes them.
    #[must_use]
    pub fn selections_in(&self, block: TextBlock) -> Vec<Selection> {
        self.selections.iter().filter(|s| s.block == block).map(|s| s.selection).collect()
    }

    /// What an edit of `block` left of the selections in it. They keep their ids, one after the other.
    pub fn update_from_edit_result(&mut self, block: TextBlock, after: &[Selection]) {
        let owner = self.owner();
        let mut before = self.selections.iter().filter(|s| s.block == block).copied().collect::<Vec<_>>().into_iter();
        self.selections.retain(|s| s.block != block);
        self.selections.extend(after.iter().map(|selection| match before.next() {
            Some(old) => IdentifiedSelection { selection: *selection, ..old },
            None => IdentifiedSelection::new(owner, block, *selection),
        }));
        self.selections.sort_by_key(|s| (s.block, selection_start_pos(&s.selection)));
    }

    /// The primary is `selection` now, in the block it is in; the others stay.
    pub fn set_primary(&mut self, selection: Selection) {
        let primary = self.get_primary().map(|s| s.id);
        self.selections.iter_mut().filter(|s| Some(s.id) == primary).for_each(|s| s.selection = selection);
    }

    /// The primary alone is left, as `selection` in its block.
    pub fn set_single(&mut self, selection: Selection) {
        if let Some(primary) = self.get_primary().copied() {
            self.primary_id = primary.id;
            self.selections = vec![IdentifiedSelection { selection, ..primary }];
        }
    }

    /// The primary alone is left, as a caret at `cursor` in its block.
    pub fn set_single_cursor(&mut self, cursor: TextCursor) {
        self.set_single(Selection::Cursor(cursor));
    }

    /// The primary alone is left, as `range` in its block.
    pub fn set_single_range(&mut self, range: SelectionRange) {
        self.set_single(Selection::Range(range));
    }

    /// Those in `block` move along when somebody else changed its text.
    pub fn shift_across_diff(&mut self, block: TextBlock, diff: &RunTextDiff) {
        self.selections.iter_mut().filter(|s| s.block == block).for_each(|s| s.shift_across_diff(diff));
    }

    /// Brings the selections into the order of the document and makes one of two that touch: it reaches from
    /// the start of the first to the end of the later one, and is the primary when one of them was.
    pub fn merge_overlapping(&mut self) {
        self.selections.sort_by_key(|s| (s.block, selection_start_pos(&s.selection)));
        let mut merged: Vec<IdentifiedSelection> = Vec::with_capacity(self.selections.len());
        for sel in self.selections.drain(..) {
            let last = merged.last_mut().filter(|last| {
                last.block == sel.block && selection_start_pos(&sel.selection) <= selection_end_pos(&last.selection)
            });
            let Some(last) = last else {
                merged.push(sel);
                continue;
            };
            let start = selection_start_pos(&last.selection);
            let end = selection_end_pos(&last.selection).max(selection_end_pos(&sel.selection));
            last.selection =
                if start == end { Selection::Cursor(start) } else { Selection::Range(SelectionRange { start, end }) };
            if last.id == self.primary_id {
                self.primary_id = sel.id;
            }
            last.id = sel.id;
        }
        self.selections = merged;
    }

    /// Moves every caret by `step`, which is told the block. With `extend` the anchor stays and only the end
    /// moves. Without it a range ends as a caret: at its edge in the direction of the step for Left and Right
    /// (`to_the_edge`), a step from its end for all other keys. Carets that meet become one.
    pub fn move_all_cursors(
        &mut self,
        extend: bool,
        to_the_edge: bool,
        step: impl Fn(TextBlock, &TextCursor) -> TextCursor,
    ) {
        for sel in &mut self.selections {
            let (anchor, from) = match sel.selection {
                Selection::Cursor(caret) => (caret, caret),
                Selection::Range(range) => (range.start, range.end),
            };
            let to = step(sel.block, &from);
            sel.selection = if extend {
                if anchor == to { Selection::Cursor(to) } else { Selection::Range(SelectionRange { start: anchor, end: to }) }
            } else if to_the_edge && anchor != from {
                Selection::Cursor(match to.cmp(&from) {
                    core::cmp::Ordering::Greater => anchor.max(from),
                    core::cmp::Ordering::Less => anchor.min(from),
                    // A step that stays is at the edge of the text.
                    core::cmp::Ordering::Equal => from,
                })
            } else {
                Selection::Cursor(to)
            };
        }
        self.merge_overlapping();
    }

    /// The same selections in the next build of the page. One whose block is gone ends; the last one before it
    /// is the primary when it was. `false` when none is left.
    #[must_use]
    pub fn remap_node_ids(&mut self, dom: DomId, resolve: impl Fn(NodeId) -> Option<NodeId>) -> bool {
        let primary = self.selections.iter().position(|s| s.id == self.primary_id);
        let kept: Vec<Option<IdentifiedSelection>> =
            self.selections.iter().map(|s| s.remapped(dom, &resolve)).collect();
        let nearest = primary.and_then(|at| {
            kept[..=at].iter().rev().chain(&kept[at + 1..]).find_map(|s| s.as_ref().map(|s| s.id))
        });
        self.selections = kept.into_iter().flatten().collect();
        self.primary_id = nearest.unwrap_or(self.primary_id);
        !self.selections.is_empty()
    }
}

/// Where a selection starts in the text, whichever way it was made.
fn selection_start_pos(sel: &Selection) -> TextCursor {
    match sel {
        Selection::Cursor(c) => *c,
        Selection::Range(r) => r.start.min(r.end),
    }
}

/// Where it ends.
fn selection_end_pos(sel: &Selection) -> TextCursor {
    match sel {
        Selection::Cursor(c) => *c,
        Selection::Range(r) => r.start.max(r.end),
    }
}

// Multi-node selection (W3C Anchor/Focus model)

/// The anchor point of a text selection - where the user started selecting.
///
/// The fixed end during a drag; only the focus moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionAnchor {
    /// The text block the selection started in.
    pub block: TextBlock,

    /// The exact cursor position within the block's `UnifiedLayout`.
    pub cursor: TextCursor,
}

/// The focus point of a text selection - where the selection currently ends.
///
/// The moving end during a drag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionFocus {
    /// The text block the selection currently ends in. May differ from the
    /// anchor's during a selection across blocks.
    pub block: TextBlock,

    /// The exact cursor position within the block's `UnifiedLayout`.
    pub cursor: TextCursor,
}

/// Complete selection state spanning potentially multiple DOM nodes.
///
/// This implements the W3C Selection API model with anchor/focus endpoints.
/// The selection can span multiple IFC roots (e.g., multiple `<p>` elements).
///
/// ## Storage Model
///
/// Uses `BTreeMap<TextBlock, Vec<SelectionRange>>` for O(log N) lookup during
/// rendering. The key is the **text block** (the IFC), and the value is every
/// `SelectionRange` that block contributes.
///
/// ## Example
///
/// ```text
/// <p id="1">Hello [World</p>     <- Anchor in IFC 1, partial selection
/// <p id="2">Complete line</p>    <- InBetween, fully selected
/// <p id="3">Partial] end</p>     <- Focus in IFC 3, partial selection
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextSelection {
    /// The DOM this selection belongs to.
    pub dom_id: DomId,

    /// The anchor point - where the selection started (fixed during drag).
    pub anchor: SelectionAnchor,

    /// The focus point - where the selection currently ends (moves during drag).
    pub focus: SelectionFocus,

    /// Document-ordered map from text block to disjoint `SelectionRange` entries for
    /// `UnifiedLayout::get_selection_rects()` (blocks can hold multiple ranges under
    /// multi-cursor selection).
    pub affected_blocks: BTreeMap<TextBlock, Vec<SelectionRange>>,

    /// What others have selected, each range in the colour it is painted in.
    pub remote_ranges: BTreeMap<TextBlock, Vec<(ColorU, SelectionRange)>>,

    /// Ranges the app marked, a misspelled word for one: a red wave under each. They are no selection.
    pub marks: BTreeMap<TextBlock, Vec<SelectionRange>>,

    /// Indicates whether anchor comes before focus in document order.
    /// True = forward selection (left-to-right), False = backward selection.
    pub is_forward: bool,
}

/// Run-index remapping for inline content edits that change run count (such as run splits or
/// merges).
///
/// Runs outside the changed middle keep their bytes and shift run index by the count delta;
/// carets inside the changed middle map through the concatenated middle text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRemap {
    /// The first old run index that differs.
    pub first: u32,
    /// Text lengths of the old middle runs `first ..`.
    pub old_lens: Vec<u32>,
    /// Text lengths of the new middle runs `first ..`.
    pub new_lens: Vec<u32>,
    /// The byte change between the concatenated old and new middle texts,
    /// if they differ (`run` is meaningless here).
    pub middle: Option<RunTextChange>,
    /// Length of the unchanged run just before the middle, when there is
    /// one: where a caret lands when the whole middle vanished.
    pub prev_len: Option<u32>,
}

impl RunRemap {
    /// Where a caret of the old generation sits in the new one.
    #[must_use]
    // Run counts come from `old_lens`/`new_lens`, whose elements and indices are
    // already u32; a run count past u32::MAX cannot be built in the first place.
    #[allow(clippy::cast_possible_truncation)]
    pub fn map_cursor(&self, c: TextCursor) -> TextCursor {
        let run = c.cluster_id.source_run;
        let first = self.first;
        let old_end = first + self.old_lens.len() as u32;
        let new_end = first + self.new_lens.len() as u32;
        if run < first {
            return c;
        }
        if run >= old_end {
            return TextCursor {
                cluster_id: GraphemeClusterId {
                    source_run: run - old_end + new_end,
                    start_byte_in_run: c.cluster_id.start_byte_in_run,
                },
                affinity: c.affinity,
            };
        }
        // In the middle: through the concatenated text.
        let mut global: u32 = self.old_lens[..(run - first) as usize].iter().sum();
        global = global.saturating_add(c.cluster_id.start_byte_in_run);
        if let Some(m) = &self.middle {
            global = m.transform(global);
        }
        let total_new: u32 = self.new_lens.iter().sum();
        global = global.min(total_new);
        if self.new_lens.is_empty() {
            // The middle vanished: the end of the run before it, or the
            // start of what follows.
            return match (first.checked_sub(1), self.prev_len) {
                (Some(prev), Some(len)) => TextCursor {
                    cluster_id: GraphemeClusterId {
                        source_run: prev,
                        start_byte_in_run: len,
                    },
                    affinity: c.affinity,
                },
                _ => TextCursor {
                    cluster_id: GraphemeClusterId {
                        source_run: first,
                        start_byte_in_run: 0,
                    },
                    affinity: c.affinity,
                },
            };
        }
        let mut offset = global;
        let mut target = first;
        for (i, len) in self.new_lens.iter().enumerate() {
            let last = i + 1 == self.new_lens.len();
            if offset <= *len || last {
                target = first + i as u32;
                break;
            }
            offset -= len;
        }
        TextCursor {
            cluster_id: GraphemeClusterId {
                source_run: target,
                start_byte_in_run: offset,
            },
            affinity: c.affinity,
        }
    }
}

/// What an edit did to a node's text, for moving carets across it (U3-a,
/// U3-a-i): a run remap when the run count changed, then byte changes
/// within runs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RunTextDiff {
    pub remap: Option<RunRemap>,
    pub changes: Vec<RunTextChange>,
}

impl RunTextDiff {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.remap.is_none() && self.changes.is_empty()
    }

    /// A caret of the old generation in the new one: the remap first, then
    /// the byte changes of its (new) run.
    #[must_use]
    pub fn map_cursor(&self, c: TextCursor) -> TextCursor {
        let mut c = self.remap.as_ref().map_or(c, |remap| remap.map_cursor(c));
        for change in &self.changes {
            if change.run == c.cluster_id.source_run {
                c.cluster_id.start_byte_in_run = change.transform(c.cluster_id.start_byte_in_run);
            }
        }
        c
    }
}

/// Contiguous edit to a single run's text where bytes `start..end` of the old text were
/// replaced by `inserted` bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RunTextChange {
    /// The run (`GraphemeClusterId::source_run`) whose text changed.
    pub run: u32,
    /// First changed byte of the old text.
    pub start: u32,
    /// One past the last changed byte of the old text (`== start` for a pure
    /// insert).
    pub end: u32,
    /// How many bytes replaced `start..end`.
    pub inserted: u32,
}

impl RunTextChange {
    /// Minimal contiguous diff between two versions of a run's text (`None` if identical),
    /// trimmed by common prefix and suffix and aligned to UTF-8 char boundaries on both sides.
    ///
    /// For ambiguous repeated-character inserts (`aa` -> `aaa`), common prefix takes precedence
    /// so the change is placed after the existing copy.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)] // run text is bounded far below u32
    pub fn between(run: u32, old: &str, new: &str) -> Option<Self> {
        if old == new {
            return None;
        }
        let ob = old.as_bytes();
        let nb = new.as_bytes();
        let shorter = ob.len().min(nb.len());
        let mut prefix = 0;
        while prefix < shorter && ob[prefix] == nb[prefix] {
            prefix += 1;
        }
        while prefix > 0 && !(old.is_char_boundary(prefix) && new.is_char_boundary(prefix)) {
            prefix -= 1;
        }
        let mut suffix = 0;
        while suffix < shorter - prefix && ob[ob.len() - 1 - suffix] == nb[nb.len() - 1 - suffix] {
            suffix += 1;
        }
        while suffix > 0
            && !(old.is_char_boundary(ob.len() - suffix) && new.is_char_boundary(nb.len() - suffix))
        {
            suffix -= 1;
        }
        Some(Self {
            run,
            start: prefix as u32,
            end: (ob.len() - suffix) as u32,
            inserted: (nb.len() - prefix - suffix) as u32,
        })
    }

    /// Maps a `byte` offset in the old text to its position after this change.
    ///
    /// Offsets before the change stay fixed, offsets after shift by the length delta, and offsets
    /// inside a replaced span collapse to `start`. At a pure insertion (`start == end`), a caret
    /// at `start` shifts past the inserted bytes.
    #[must_use]
    pub const fn transform(&self, byte: u32) -> u32 {
        if byte < self.start {
            byte
        } else if byte >= self.end {
            byte - (self.end - self.start) + self.inserted
        } else {
            self.start
        }
    }
}

impl TextSelection {
    /// Create a new collapsed selection (a caret) at `cursor` in `block`.
    #[must_use]
    pub fn new_collapsed(block: TextBlock, cursor: TextCursor) -> Self {
        // For a collapsed selection, the anchor block has a zero-width range
        let mut affected_blocks = BTreeMap::new();
        affected_blocks.insert(
            block,
            vec![SelectionRange {
                start: cursor,
                end: cursor,
            }],
        );

        Self {
            remote_ranges: BTreeMap::new(),
            marks: BTreeMap::new(),
            dom_id: block.dom(),
            anchor: SelectionAnchor { block, cursor },
            focus: SelectionFocus { block, cursor },
            affected_blocks,
            is_forward: true, // Direction doesn't matter for collapsed selection
        }
    }

    /// Check if this is a collapsed selection (cursor with no range).
    #[must_use]
    pub fn is_collapsed(&self) -> bool {
        self.anchor.block == self.focus.block && self.anchor.cursor == self.focus.cursor
    }

    /// Get the first selection range in `block`. Returns `None` if the block is
    /// not part of the selection.
    ///
    /// A multi-range block has more; [`Self::ranges_for_block`] returns all of
    /// them.
    #[must_use]
    pub fn get_range_for_block(&self, block: &TextBlock) -> Option<&SelectionRange> {
        self.affected_blocks.get(block).and_then(|r| r.first())
    }

    /// Every range `block` contributes (empty slice when unaffected).
    #[must_use]
    pub fn ranges_for_block(&self, block: &TextBlock) -> &[SelectionRange] {
        self.affected_blocks.get(block).map_or(&[], Vec::as_slice)
    }
}

impl_option!(
    TextSelection,
    OptionTextSelection,
    copy = false,
    clone = false,
    [Debug, Clone, PartialEq, Eq]
);

// App-facing document coordinates

/// Grapheme-aligned logical byte offset (`text_byte`) within the flattened text content of `node`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(C)]
pub struct DocumentPosition {
    /// Target DOM node identifier.
    pub node: DomNodeId,
    /// UTF-8 byte offset within that node's text.
    pub text_byte: u32,
}

impl_option!(
    DocumentPosition,
    OptionDocumentPosition,
    [Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord]
);

/// Normalized logical byte range `[start_byte, end_byte)` within `node`'s text content (`start_byte <= end_byte`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(C)]
pub struct DocumentSelectionSpan {
    /// DOM text or inline-flow node covered by this selection span.
    pub node: DomNodeId,
    /// Starting UTF-8 byte offset within `node`.
    pub start_byte: u32,
    /// Ending UTF-8 byte offset within `node`.
    pub end_byte: u32,
}

impl_option!(
    DocumentSelectionSpan,
    OptionDocumentSelectionSpan,
    [Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord]
);

impl_vec!(
    DocumentSelectionSpan,
    DocumentSelectionSpanVec,
    DocumentSelectionSpanVecDestructor,
    DocumentSelectionSpanVecDestructorType,
    DocumentSelectionSpanVecSlice,
    OptionDocumentSelectionSpan
);
impl_vec_debug!(DocumentSelectionSpan, DocumentSelectionSpanVec);
impl_vec_clone!(
    DocumentSelectionSpan,
    DocumentSelectionSpanVec,
    DocumentSelectionSpanVecDestructor
);
impl_vec_partialeq!(DocumentSelectionSpan, DocumentSelectionSpanVec);
impl_vec_partialord!(DocumentSelectionSpan, DocumentSelectionSpanVec);

/// Bytes `start..end` of a `DocumentTextEdit`'s `text` and the inline
/// formats they carry over the style of the block element the edit names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(C)]
pub struct TextFormatSpan {
    /// Inclusive byte offset where these formats start.
    pub start: u32,
    /// Exclusive byte offset where these formats end.
    pub end: u32,
    /// Inline text formatting flags active across `[start, end)`.
    pub formats: crate::events::TextFormatSet,
}

impl_option!(
    TextFormatSpan,
    OptionTextFormatSpan,
    [Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord]
);

impl_vec!(
    TextFormatSpan,
    TextFormatSpanVec,
    TextFormatSpanVecDestructor,
    TextFormatSpanVecDestructorType,
    TextFormatSpanVecSlice,
    OptionTextFormatSpan
);
impl_vec_debug!(TextFormatSpan, TextFormatSpanVec);
impl_vec_clone!(
    TextFormatSpan,
    TextFormatSpanVec,
    TextFormatSpanVecDestructor
);
impl_vec_partialeq!(TextFormatSpan, TextFormatSpanVec);
impl_vec_eq!(TextFormatSpan, TextFormatSpanVec);
impl_vec_partialord!(TextFormatSpan, TextFormatSpanVec);
impl_vec_ord!(TextFormatSpan, TextFormatSpanVec);
impl_vec_hash!(TextFormatSpan, TextFormatSpanVec);

/// Unsynchronized character-level text edit specifying the revision-stamped `text` and inline formatting `runs` for `node`.
///
/// - Counterpart to structural `DocumentEdit`: applications merge this into their model and acknowledge the highest observed revision via `CallbackInfo::mark_text_revision_synced`.
/// - `runs` are ordered, disjoint byte spans carrying inline formats layered over `node`'s base style (unspanned text is plain), covering caret format toggles, formatted pastes, and typing inside formatted spans.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(C)]
pub struct DocumentTextEdit {
    /// DOM node whose text was edited.
    pub node: DomNodeId,
    /// Updated full plain text of the node.
    pub text: azul_css::corety::AzString,
    /// Monotonic edit revision counter.
    pub revision: u64,
    /// Formatted inline style spans within `text`.
    pub runs: TextFormatSpanVec,
}

impl_option!(
    DocumentTextEdit,
    OptionDocumentTextEdit,
    copy = false,
    [Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord]
);

impl_vec!(
    DocumentTextEdit,
    DocumentTextEditVec,
    DocumentTextEditVecDestructor,
    DocumentTextEditVecDestructorType,
    DocumentTextEditVecSlice,
    OptionDocumentTextEdit
);
impl_vec_debug!(DocumentTextEdit, DocumentTextEditVec);
impl_vec_clone!(
    DocumentTextEdit,
    DocumentTextEditVec,
    DocumentTextEditVecDestructor
);
impl_vec_partialeq!(DocumentTextEdit, DocumentTextEditVec);
impl_vec_partialord!(DocumentTextEdit, DocumentTextEditVec);

#[cfg(test)]
#[path = "selection_test.rs"]
mod selection_test;

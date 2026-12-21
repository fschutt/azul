//! Bidi- and line-break-aware text cursors, multi-cursor editing, and selection ranges.
//!
//! - [`ContentIndex`], [`GraphemeClusterId`], [`TextCursor`], and [`SelectionRange`]:
//!   grapheme-cluster positions with leading/trailing affinity.
//! - [`TextBlock`] and [`MultiCursorState`]: IFC-scoped local and peer cursor sets.
//! - [`TextSelection`]: W3C Anchor/Focus selection state spanning multiple text blocks.

use alloc::{collections::BTreeMap, vec::Vec};
use core::sync::atomic::{AtomicU64, Ordering};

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

/// The complete selection state for a single text block, supporting multiple cursors/ranges.
#[derive(Debug, Clone, PartialEq)]
#[repr(C)]
pub struct SelectionState {
    /// A list of all active selections. This list is kept sorted and non-overlapping.
    pub selections: SelectionVec,
    /// The DOM node this selection state applies to.
    pub node_id: DomNodeId,
}

impl SelectionState {
    /// Adds a new selection, merging it with any existing selections it overlaps with.
    pub fn add(&mut self, new_selection: Selection) {
        // A full implementation would handle merging overlapping ranges.
        // For now, we simply add and sort for simplicity.
        let mut selections: Vec<Selection> = self.selections.as_ref().to_vec();
        selections.push(new_selection);
        selections.sort_unstable();
        selections.dedup(); // Removes duplicate cursors
        self.selections = selections.into();
    }
}

impl_option!(
    SelectionState,
    OptionSelectionState,
    copy = false,
    clone = false,
    [Debug, Clone, PartialEq]
);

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

/// A selection (cursor or range) paired with a stable identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(C)]
pub struct IdentifiedSelection {
    /// Stable identifier of the active selection.
    pub id: SelectionId,
    /// Current cursor or range selection state.
    pub selection: Selection,
    /// Participant that owns this selection.
    ///
    /// - Defaults to `SelectionOwner::LOCAL` for engine-created selections.
    /// - Collaborative editing apps can inject remote cursors with distinct owners so painting colors each participant separately instead of using `caret-color`.
    pub owner: SelectionOwner,
}

impl_option!(
    IdentifiedSelection,
    OptionIdentifiedSelection,
    [Debug, Clone, Copy, PartialEq, Eq, Hash]
);

impl_vec!(
    IdentifiedSelection,
    IdentifiedSelectionVec,
    IdentifiedSelectionVecDestructor,
    IdentifiedSelectionVecDestructorType,
    IdentifiedSelectionVecSlice,
    OptionIdentifiedSelection
);
impl_vec_debug!(IdentifiedSelection, IdentifiedSelectionVec);
impl_vec_clone!(
    IdentifiedSelection,
    IdentifiedSelectionVec,
    IdentifiedSelectionVecDestructor
);
impl_vec_partialeq!(IdentifiedSelection, IdentifiedSelectionVec);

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

/// Multi-cursor state for a `contenteditable` element.
///
/// ## Invariants
///
/// - `selections` is sorted by `(owner, position)` and non-overlapping within each owner.
/// - `primary_id` identifies the primary local selection (`merge_overlapping()` re-sorts
///   entries by position, so vector order is not insertion order).
/// - Mutations call `merge_overlapping()` to preserve sortedness and disjointness.
/// - Only [`SelectionOwner::LOCAL`] selections are edited, moved, or reported as the
///   primary/IME selection; remote owners' entries are display-only snapshots updated via
///   `set_owner_selections`, `remove_owner`, and [`Self::shift_peers_across`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiCursorState {
    /// Sorted by position, non-overlapping. Primary is tracked via `primary_id`.
    pub selections: Vec<IdentifiedSelection>,
    /// Stable ID of the primary selection (most recently added/set). Survives the
    /// position sort in `merge_overlapping`, which would otherwise make the
    /// vector's last element (position-last) masquerade as the primary.
    pub primary_id: SelectionId,
    /// The text block every selection's cursors index - one block by
    /// construction; a selection spanning blocks is `TextSelection`'s.
    pub block: TextBlock,
    /// Stable key that survives DOM rebuilds (from `calculate_contenteditable_key`).
    pub contenteditable_key: u64,
}

impl MultiCursorState {
    /// Create a new `MultiCursorState` with a single cursor.
    #[must_use]
    pub fn new_with_cursor(cursor: TextCursor, block: TextBlock, contenteditable_key: u64) -> Self {
        let id = SelectionId::new();
        Self {
            selections: vec![IdentifiedSelection {
                id,
                selection: Selection::Cursor(cursor),
                owner: SelectionOwner::LOCAL,
            }],
            primary_id: id,
            block,
            contenteditable_key,
        }
    }

    /// Add a cursor, merging if it overlaps with existing selections.
    /// Returns the `SelectionId` of the new (or merged) cursor.
    #[must_use]
    pub fn add_cursor(&mut self, cursor: TextCursor) -> SelectionId {
        let id = SelectionId::new();
        self.selections.push(IdentifiedSelection {
            id,
            selection: Selection::Cursor(cursor),
            owner: SelectionOwner::LOCAL,
        });
        self.primary_id = id;
        self.merge_overlapping();
        id
    }

    /// Add a selection range, merging if it overlaps.
    /// Returns the `SelectionId` of the new (or merged) selection.
    #[must_use]
    pub fn add_selection(&mut self, range: SelectionRange) -> SelectionId {
        let id = SelectionId::new();
        self.selections.push(IdentifiedSelection {
            id,
            selection: Selection::Range(range),
            owner: SelectionOwner::LOCAL,
        });
        self.primary_id = id;
        self.merge_overlapping();
        id
    }

    /// Remove a selection by its stable ID. Returns true if found and removed.
    #[must_use]
    pub fn remove_selection(&mut self, id: SelectionId) -> bool {
        let len_before = self.selections.len();
        self.selections.retain(|s| s.id != id);
        let removed = self.selections.len() < len_before;
        if removed {
            // If we just removed the primary, re-point it at a surviving one.
            self.ensure_primary_valid();
        }
        removed
    }

    /// Iterates over the local participant's selections, excluding peer snapshots.
    pub fn local_selections(&self) -> impl Iterator<Item = &IdentifiedSelection> {
        self.selections.iter().filter(|s| s.owner.is_local())
    }

    /// Mutable [`Self::local_selections`].
    pub fn local_selections_mut(&mut self) -> impl Iterator<Item = &mut IdentifiedSelection> {
        self.selections.iter_mut().filter(|s| s.owner.is_local())
    }

    /// Number of local cursors/selections (used for editing, unlike [`Self::len`]).
    #[must_use]
    pub fn local_len(&self) -> usize {
        self.local_selections().count()
    }

    /// Returns the primary local selection tracked by `primary_id`, falling back to the
    /// last local selection (never a peer snapshot).
    #[must_use]
    pub fn get_primary(&self) -> Option<&IdentifiedSelection> {
        let pid = self.primary_id;
        self.selections
            .iter()
            .find(|s| s.id == pid && s.owner.is_local())
            .or_else(|| self.local_selections().last())
    }

    /// Get a mutable reference to the primary selection (see `get_primary`).
    pub fn get_primary_mut(&mut self) -> Option<&mut IdentifiedSelection> {
        let pid = self.primary_id;
        if let Some(pos) = self
            .selections
            .iter()
            .position(|s| s.id == pid && s.owner.is_local())
        {
            return self.selections.get_mut(pos);
        }
        self.local_selections_mut().last()
    }

    /// Ensures `primary_id` names an existing local selection, adopting the last local one
    /// if needed or leaving it unmatched when no local selections remain.
    fn ensure_primary_valid(&mut self) {
        let pid = self.primary_id;
        if !self
            .selections
            .iter()
            .any(|s| s.id == pid && s.owner.is_local())
        {
            if let Some(last) = self.local_selections().last() {
                self.primary_id = last.id;
            }
        }
    }

    /// Get the primary cursor position (for scroll-into-view, IME, etc.)
    #[must_use]
    pub fn get_primary_cursor(&self) -> Option<TextCursor> {
        self.get_primary().map(|s| match &s.selection {
            Selection::Cursor(c) => *c,
            Selection::Range(r) => r.end,
        })
    }

    /// Returns the local selections as a `Vec<Selection>` for `edit_text()`, excluding peers.
    #[must_use]
    pub fn to_selections(&self) -> Vec<Selection> {
        self.local_selections().map(|s| s.selection).collect()
    }

    /// Updates local selections from the result of `edit_text()`, preserving existing local IDs
    /// where possible and keeping peer entries untouched (call [`Self::shift_peers_across`] to
    /// adjust peer positions for the text delta).
    pub fn update_from_edit_result(&mut self, new_selections: &[Selection]) {
        let old_ids: Vec<SelectionId> = self.local_selections().map(|s| s.id).collect();
        let peers: Vec<IdentifiedSelection> = self
            .selections
            .iter()
            .filter(|s| !s.owner.is_local())
            .copied()
            .collect();
        self.selections.clear();
        for (i, sel) in new_selections.iter().enumerate() {
            let id = old_ids.get(i).copied().unwrap_or_else(SelectionId::new);
            self.selections.push(IdentifiedSelection {
                id,
                selection: *sel,
                owner: SelectionOwner::LOCAL,
            });
        }
        // Owner-sorted order: SelectionOwner::LOCAL is all-zero and sorts first.
        self.selections.extend(peers);
        // IDs are reassigned by index; make sure primary_id still resolves.
        self.ensure_primary_valid();
        // Don't merge here — edit_text already returns correct positions
    }

    /// Shifts peer selections across local text edits (`RunTextChange` values relative to the old
    /// text) via [`RunTextChange::transform`].
    ///
    /// Local selections are left unchanged; peer ranges transform both endpoints and collapse if
    /// spanned by a change. Concurrent-edit semantics remain owned by the sync layer.
    pub fn shift_peers_across(&mut self, changes: &[RunTextChange]) {
        self.shift_across(changes, false);
    }

    /// Shifts all selections (including local ones) across external text changes not produced by
    /// local `edit_text()`, preserving each caret's logical anchor.
    pub fn shift_all_across(&mut self, changes: &[RunTextChange]) {
        self.shift_across(changes, true);
    }

    /// `shift_peers_across` for a diff that may also have changed the run
    /// count (U3-a-i).
    pub fn shift_peers_across_diff(&mut self, diff: &RunTextDiff) {
        self.shift_across_diff(diff, false);
    }

    /// `shift_all_across` for a diff that may also have changed the run
    /// count (U3-a-i).
    pub fn shift_all_across_diff(&mut self, diff: &RunTextDiff) {
        self.shift_across_diff(diff, true);
    }

    fn shift_across_diff(&mut self, diff: &RunTextDiff, include_local: bool) {
        if diff.is_empty() {
            return;
        }
        for sel in self
            .selections
            .iter_mut()
            .filter(|s| include_local || !s.owner.is_local())
        {
            sel.selection = match sel.selection {
                Selection::Cursor(c) => Selection::Cursor(diff.map_cursor(c)),
                Selection::Range(r) => {
                    let start = diff.map_cursor(r.start);
                    let end = diff.map_cursor(r.end);
                    if start == end {
                        Selection::Cursor(start)
                    } else {
                        Selection::Range(SelectionRange { start, end })
                    }
                }
            };
        }
    }

    fn shift_across(&mut self, changes: &[RunTextChange], include_local: bool) {
        if changes.is_empty() {
            return;
        }
        let shift = |mut c: TextCursor| -> TextCursor {
            for change in changes {
                if change.run == c.cluster_id.source_run {
                    c.cluster_id.start_byte_in_run =
                        change.transform(c.cluster_id.start_byte_in_run);
                }
            }
            c
        };
        for sel in self
            .selections
            .iter_mut()
            .filter(|s| include_local || !s.owner.is_local())
        {
            sel.selection = match sel.selection {
                Selection::Cursor(c) => Selection::Cursor(shift(c)),
                Selection::Range(r) => Selection::Range(SelectionRange {
                    start: shift(r.start),
                    end: shift(r.end),
                }),
            };
        }
    }

    /// The id a collapsed local set keeps: the local primary's when there is
    /// one, so a caller tracking it sees the same selection continue.
    fn surviving_local_id(&self) -> SelectionId {
        self.get_primary()
            .map_or_else(SelectionId::new, |primary| primary.id)
    }

    /// Collapses local selections to a single cursor (leaving peer selections intact).
    pub fn set_single_cursor(&mut self, cursor: TextCursor) {
        let id = self.surviving_local_id();
        self.selections.retain(|s| !s.owner.is_local());
        self.selections.insert(
            0,
            IdentifiedSelection {
                id,
                selection: Selection::Cursor(cursor),
                owner: SelectionOwner::LOCAL,
            },
        );
        self.primary_id = id;
    }

    /// Collapses local selections to a single range, leaving peer selections intact.
    pub fn set_single_range(&mut self, range: SelectionRange) {
        let id = self.surviving_local_id();
        self.selections.retain(|s| !s.owner.is_local());
        self.selections.insert(
            0,
            IdentifiedSelection {
                id,
                selection: Selection::Range(range),
                owner: SelectionOwner::LOCAL,
            },
        );
        self.primary_id = id;
    }

    /// Total number of selections across all owners (see [`Self::local_len`] for local-only count).
    #[must_use]
    pub const fn len(&self) -> usize {
        self.selections.len()
    }

    /// Whether there are no selections (should not normally happen).
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.selections.is_empty()
    }

    /// Sort selections by position and merge any that overlap.
    pub fn merge_overlapping(&mut self) {
        if self.selections.len() <= 1 {
            return;
        }

        // Capture the primary before sorting/merging reorders and rewrites IDs.
        let primary = self.primary_id;
        let mut new_primary = primary;

        // Sort by owner first, then position, so overlap merging never merges cursors
        // belonging to different participants.
        self.selections.sort_by(|a, b| {
            a.owner.cmp(&b.owner).then_with(|| {
                let pos_a = selection_start_pos(&a.selection);
                let pos_b = selection_start_pos(&b.selection);
                pos_a.cmp(&pos_b)
            })
        });

        // Merge overlapping: if selection[i+1] starts at or before selection[i] ends,
        // merge them into one range (keeping the later ID as it's more recent).
        let mut merged: Vec<IdentifiedSelection> = Vec::with_capacity(self.selections.len());
        for sel in self.selections.drain(..) {
            if let Some(last) = merged.last_mut() {
                let last_end = selection_end_pos(&last.selection);
                let cur_start = selection_start_pos(&sel.selection);
                // Merge within the same owner only (sorted above).
                if last.owner == sel.owner && cur_start <= last_end {
                    // Overlap — merge into one range covering both
                    let new_start = selection_start_pos(&last.selection);
                    let cur_end = selection_end_pos(&sel.selection);
                    let new_end = if cur_end > last_end {
                        cur_end
                    } else {
                        last_end
                    };
                    if new_start == new_end {
                        last.selection = Selection::Cursor(new_start);
                    } else {
                        last.selection = Selection::Range(SelectionRange {
                            start: new_start,
                            end: new_end,
                        });
                    }
                    // If either side of the merge — or the accumulator that has
                    // already absorbed the primary earlier in the chain — was the
                    // primary, the merged selection inherits primary status.
                    // `last.id == new_primary` carries the primary across a 3+-link
                    // chain: without it, `new_primary` would keep pointing at an
                    // intermediate id that the next merge overwrites, and
                    // `ensure_primary_valid` would then adopt an unrelated tail.
                    let inherits_primary =
                        last.id == primary || sel.id == primary || last.id == new_primary;
                    // Keep the newer ID (the one being merged in)
                    last.id = sel.id;
                    if inherits_primary {
                        new_primary = sel.id;
                    }
                    continue;
                }
            }
            merged.push(sel);
        }
        self.selections = merged;

        // Point primary at a surviving selection (fallback: last element).
        self.primary_id = new_primary;
        self.ensure_primary_valid();
    }

    /// Replaces all selections for a remote `owner` with a snapshot.
    ///
    /// Returns `false` without modifying state if `owner` is [`SelectionOwner::LOCAL`].
    pub fn set_owner_selections(
        &mut self,
        owner: SelectionOwner,
        selections: &[Selection],
    ) -> bool {
        if owner.is_local() {
            return false;
        }
        self.selections.retain(|s| s.owner != owner);
        for selection in selections {
            self.selections.push(IdentifiedSelection {
                id: SelectionId::new(),
                selection: *selection,
                owner,
            });
        }
        // Skip `merge_overlapping`: remote snapshots are authoritative and merging would renumber IDs.
        self.ensure_primary_valid();
        true
    }

    /// Forget a participant - they left, or their connection dropped.
    ///
    /// Returns how many selections went. `LOCAL` is refused for the same
    /// reason as above; removing it would leave the document with no caret.
    pub fn remove_owner(&mut self, owner: SelectionOwner) -> usize {
        if owner.is_local() {
            return 0;
        }
        let before = self.selections.len();
        self.selections.retain(|s| s.owner != owner);
        self.ensure_primary_valid();
        before - self.selections.len()
    }

    /// Every participant with a selection right now, `LOCAL` included.
    #[must_use]
    pub fn owners(&self) -> Vec<SelectionOwner> {
        let mut out: Vec<SelectionOwner> = self.selections.iter().map(|s| s.owner).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Moves all local cursors using `move_fn` and merges resulting collisions.
    ///
    /// When `extend_selection` is `true`, the anchor stays fixed and only the focus moves.
    /// Non-extending moves over an active range collapse to the range boundary (arrow-key rule);
    /// use [`Self::move_all_cursors_with`] for jumps such as Home/End.
    pub fn move_all_cursors(
        &mut self,
        extend_selection: bool,
        move_fn: impl Fn(&TextCursor) -> TextCursor,
    ) {
        self.move_all_cursors_with(extend_selection, true, move_fn);
    }

    /// Variant of [`Self::move_all_cursors`] controlling whether non-extending moves over an
    /// active selection collapse to the range boundary.
    ///
    /// Set `collapse_range_to_boundary` to `true` for Left/Right arrows and `false` for steps
    /// such as Home/End, word, or visual-line navigation.
    pub fn move_all_cursors_with(
        &mut self,
        extend_selection: bool,
        collapse_range_to_boundary: bool,
        move_fn: impl Fn(&TextCursor) -> TextCursor,
    ) {
        // Move local carets only; peer carets track remote participants.
        for sel in self.selections.iter_mut().filter(|s| s.owner.is_local()) {
            match &sel.selection {
                Selection::Cursor(c) => {
                    let new_cursor = move_fn(c);
                    if extend_selection {
                        if *c != new_cursor {
                            sel.selection = Selection::Range(SelectionRange {
                                start: *c,
                                end: new_cursor,
                            });
                        }
                    } else {
                        sel.selection = Selection::Cursor(new_cursor);
                    }
                }
                Selection::Range(r) => {
                    if extend_selection {
                        let new_end = move_fn(&r.end);
                        if r.start == new_end {
                            sel.selection = Selection::Cursor(r.start);
                        } else {
                            sel.selection = Selection::Range(SelectionRange {
                                start: r.start,
                                end: new_end,
                            });
                        }
                    } else if collapse_range_to_boundary {
                        // Bare arrow over a selection collapses to the boundary in the arrow
                        // direction without stepping past it. Probe `move_fn` on the focus to
                        // infer forward (max boundary) vs. backward (min boundary).
                        let (lo, hi) = if r.start <= r.end {
                            (r.start, r.end)
                        } else {
                            (r.end, r.start)
                        };
                        // A step that stays is at the edge of the text the focus stands at.
                        let probe = move_fn(&r.end);
                        let collapsed = match probe.cmp(&r.end) {
                            core::cmp::Ordering::Greater => hi,
                            core::cmp::Ordering::Less => lo,
                            core::cmp::Ordering::Equal => r.end,
                        };
                        sel.selection = Selection::Cursor(collapsed);
                    } else {
                        // Non-collapsing steps (Home/End, word, visual line) advance from focus.
                        sel.selection = Selection::Cursor(move_fn(&r.end));
                    }
                }
            }
        }
        self.merge_overlapping();
    }

    /// Remap the session's text block after DOM reconciliation.
    ///
    /// If a node naming the block was removed (not in the map), the
    /// selections are cleared and the block is left as it was.
    pub fn remap_node_ids(&mut self, dom_id: DomId, node_id_map: &BTreeMap<NodeId, NodeId>) {
        if self.block.dom() != dom_id {
            return;
        }
        match self.block.remap(|old| node_id_map.get(&old).copied()) {
            Some(block) => self.block = block,
            // Block removed — clear selections
            None => self.selections.clear(),
        }
    }
}

/// Helper: get the start position of a Selection for sorting.
fn selection_start_pos(sel: &Selection) -> TextCursor {
    match sel {
        Selection::Cursor(c) => *c,
        Selection::Range(r) => {
            if r.start <= r.end {
                r.start
            } else {
                r.end
            }
        }
    }
}

/// Helper: get the end position of a Selection for merging.
fn selection_end_pos(sel: &Selection) -> TextCursor {
    match sel {
        Selection::Cursor(c) => *c,
        Selection::Range(r) => {
            if r.end >= r.start {
                r.end
            } else {
                r.start
            }
        }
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

    /// Non-local participants' selection ranges per text block, paired with their [`SelectionOwner`].
    ///
    /// Rendered with each owner's color rather than `::selection`; empty in single-user sessions.
    pub remote_ranges: BTreeMap<TextBlock, Vec<(SelectionOwner, SelectionRange)>>,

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

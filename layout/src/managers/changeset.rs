//! Structural edits of a document (Return splits a block, Backspace joins two, a paste of blocks): the engine
//! records what a person did, the app applies it to its own document and builds the page again. What changes in
//! the text of one block goes through [`crate::text_edits`].

use azul_core::{dom::DomNodeId, task::Instant};
use azul_css::{corety::U32Vec, impl_option};

// ============================================================================
// Structural document changesets (`DocumentOperation`)
// ============================================================================
//
// Azul NEVER applies these to `StyledDom` — the DOM is immutable. Azul
// records intent (Enter → SplitBlock, Backspace-at-start → MergeBlocks, a
// bold-toolbar → WrapRange) and delivers it; the APP applies it to its own
// document model and regenerates, or uses the provided helper
// (`crate::document_edit::apply_document_operation`) on its XML tree. The
// existing remap machinery (`NodeIdRemap` + `calculate_contenteditable_key`)
// preserves caret/selection/undo across the resulting generation swap.

/// Structural position inside a node: before direct child `child_index`, or at `text_byte` inside that child when it is a text node.
///
/// - Used as a split/join coordinate rather than a text cursor (e.g. between `<li>` items with `text_byte: None`, or mid-word inside a `<p>` text child with `text_byte: Some(5)`).
/// - Element children always move as whole subtrees; only text children are split, always at a char boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct NodePosition {
    /// Index among the node's direct children where this position sits.
    pub child_index: u32,
    /// Byte offset inside `children[child_index]` when that child is a text node, or `None` for a structural boundary between children.
    pub text_byte: azul_css::corety::OptionU32,
}

impl NodePosition {
    /// A pure structural boundary before child `child_index`.
    #[must_use]
    pub const fn before_child(child_index: u32) -> Self {
        Self {
            child_index,
            text_byte: azul_css::corety::OptionU32::None,
        }
    }

    /// A position inside the text child at `child_index`.
    #[must_use]
    pub const fn in_text_child(child_index: u32, text_byte: u32) -> Self {
        Self {
            child_index,
            text_byte: azul_css::corety::OptionU32::Some(text_byte),
        }
    }
}

/// Split a node at a structural position.
///
/// Enter in a contenteditable is one producer; splitting any container
/// between children is the same op.
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct DocOpSplitNode {
    /// The node being split.
    pub node: DomNodeId,
    /// Where: children before the position stay, children after move to the
    /// new sibling; a text child AT the position is cut at `text_byte`.
    pub at: NodePosition,
}

/// Merge two adjacent sibling nodes by appending `second`'s children to `first` and removing `second`.
///
/// - Covers Backspace-at-start, Delete-at-end, and joining containers; preserves subtrees intact and coalesces adjacent text nodes at the seam.
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct DocOpMergeNodes {
    /// The surviving first node.
    pub first: DomNodeId,
    /// The node whose children are appended to `first`.
    pub second: DomNodeId,
    /// The seam (where the caret lands): `first`'s old child count, with
    /// `text_byte` set when the seam coalesces two text nodes.
    pub join: NodePosition,
}

/// Wrap a contiguous content range of a node in a new wrapper element.
///
/// - Moves everything between `start` and `end` into `wrapper`, splitting boundary text nodes and moving element children intact (handles both inline formatting like `<strong>` and block wrappers like `<blockquote>`).
#[derive(Debug, Clone)]
#[repr(C)]
pub struct DocOpWrapRange {
    /// The node whose children the range covers.
    pub node: DomNodeId,
    /// Range start (inclusive; byte inside a text child cuts it).
    pub start: NodePosition,
    /// Range end (exclusive at a child boundary; a byte inside a text child
    /// includes that child's text up to the byte).
    pub end: NodePosition,
    /// Wrapper element payload taken from `wrapper.root` (tag, classes, dataset, and attributes); `wrapper.children` is ignored.
    pub wrapper: azul_core::dom::Dom,
}

/// Remove the wrapper element at direct child index `at` of `node`, splicing its children in place and coalescing adjacent text at both seams (inverse of `DocOpWrapRange`).
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct DocOpUnwrapRange {
    /// The node whose direct child is the wrapper.
    pub node: DomNodeId,
    /// Position of the wrapper child (`text_byte` is ignored).
    pub at: NodePosition,
}

/// Insert a `dom::Dom` node subtree under `parent` at child `index` (immutable-DOM analog of `.insertChild()`).
#[derive(Debug, Clone)]
#[repr(C)]
pub struct DocOpInsertChildren {
    /// Parent the new children are inserted under.
    pub parent: DomNodeId,
    /// Child index within `parent` (clamped by the applier).
    pub index: u32,
    /// Subtree to insert, using `content.root` as the inserted child.
    ///
    /// - Inserts one `Dom` subtree per operation (use multiple operations or `ReplaceChildren` for multiple siblings).
    pub content: azul_core::dom::Dom,
}

/// Remove a contiguous range of direct children (and their subtrees) from `parent`.
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct DocOpRemoveChildren {
    /// Identifier of the parent DOM node whose child range is removed.
    pub parent: DomNodeId,
    /// `[start, end)` among `parent`'s direct children.
    pub start: u32,
    /// Exclusive ending child index for the `[start, end)` removal range.
    pub end: u32,
}

/// Replace a range of direct children of `parent` with a subtree - the
/// analog of `.replaceChild()`. `Insert` and `Remove` are its two
/// degenerate forms; the three share one inverse algebra.
#[derive(Debug, Clone)]
#[repr(C)]
pub struct DocOpReplaceChildren {
    /// Identifier of the parent DOM node whose child range is replaced.
    pub parent: DomNodeId,
    /// `[start, end)` among `parent`'s direct children to replace.
    pub start: u32,
    /// Exclusive ending child index for the `[start, end)` replacement range.
    pub end: u32,
    /// The replacement subtree.
    pub content: azul_core::dom::Dom,
}

/// Structural document edit operation delivered as recorded intent because the DOM is immutable.
///
/// - Expresses block-level and tree mutations (`insertChild` / `removeChild` / `replaceChild` / split / merge) alongside inline `WrapRange` and `UnwrapRange`.
/// - Applications apply operations to their model (or via `document_edit` on a `Dom`) while the overlay previews them until re-render.
/// - Positions use structural `NodePosition` coordinates and content payloads use `dom::Dom` subtrees rather than markup strings.
#[derive(Debug, Clone)]
#[repr(C, u8)]
pub enum DocumentOperation {
    /// Split any node at a structural position.
    SplitNode(DocOpSplitNode),
    /// Merge two adjacent sibling nodes.
    MergeNodes(DocOpMergeNodes),
    /// Insert a subtree under a parent (`.insertChild`).
    InsertChildren(DocOpInsertChildren),
    /// Remove a range of direct children (`.removeChild`).
    RemoveChildren(DocOpRemoveChildren),
    /// Replace a range of direct children with a subtree (`.replaceChild`).
    ReplaceChildren(DocOpReplaceChildren),
    /// Text-specific operation: wrap a text range in an inline element (e.g. bold or italic).
    WrapRange(DocOpWrapRange),
    /// Text-specific operation: remove an inline wrapper element from a text range.
    UnwrapRange(DocOpUnwrapRange),
}

/// Re-render-stable caret/selection anchor position resolved against the post-edit logical structure.
///
/// - Avoids stale `NodeId` values across DOM swaps by identifying any stable node via structural key, child-index path, and structural position.
#[derive(Debug, Clone)]
#[repr(C)]
pub struct EditResumePoint {
    /// Stable key of the anchor node computed via `calculate_contenteditable_key` (priority: explicit key > CSS id > structural path).
    pub anchor_key: u64,
    /// Child-index path from the anchor to the target node in the post-edit tree (for example, the path to the split suffix after a split).
    pub node_path: U32Vec,
    /// Where inside the target node (child boundary, or byte in a text
    /// child).
    pub position: NodePosition,
}

/// A recorded structural edit: intent + resume point + identity for the
/// commit handshake (`LayoutWindow::mark_document_edit_applied`).
#[derive(Debug, Clone)]
#[repr(C)]
pub struct DocumentChangeset {
    /// Monotonic id - the commit-handshake token.
    pub id: u64,
    /// Primary affected node (the event target) in the current DOM generation.
    pub target: DomNodeId,
    /// Atomic document or text edit operation to record in the undo/redo history.
    pub operation: DocumentOperation,
    /// Cursor or selection state to restore when redoing or undoing this changeset.
    pub resume: EditResumePoint,
    /// Monotonic timestamp captured when this edit occurred, used to coalesce rapid typing edits.
    pub timestamp: Instant,
}

impl DocumentChangeset {
    /// Create a changeset with a fresh monotonic id.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `operation` - Operation parameter (`DocumentOperation`, passed as `DocumentOperation`).
    /// * `resume` - Resume parameter (`EditResumePoint`, passed as `EditResumePoint`).
    /// * `timestamp` - Timestamp parameter (`Instant`, passed as `Instant`).
    ///
    /// # Returns
    ///
    /// A newly constructed `DocumentChangeset` instance ready for configuration or use.
    pub fn new(
        target: DomNodeId,
        operation: DocumentOperation,
        resume: EditResumePoint,
        timestamp: Instant,
    ) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static DOCUMENT_CHANGESET_ID: AtomicU64 = AtomicU64::new(1);
        Self {
            id: DOCUMENT_CHANGESET_ID.fetch_add(1, Ordering::Relaxed),
            target,
            operation,
            resume,
            timestamp,
        }
    }

    /// Whether this operation restructures the node tree (vs inline-only wrap).
    ///
    /// # Returns
    ///
    /// `true` if `changes_block_structure` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub const fn changes_block_structure(&self) -> bool {
        matches!(
            self.operation,
            DocumentOperation::SplitNode(_)
                | DocumentOperation::MergeNodes(_)
                | DocumentOperation::InsertChildren(_)
                | DocumentOperation::RemoveChildren(_)
                | DocumentOperation::ReplaceChildren(_)
        )
    }
}

impl_option!(
    DocumentChangeset,
    OptionDocumentChangeset,
    copy = false,
    [Debug, Clone]
);

/// Gated on `xml`: the body of `apply_to_dom` - and its return type - is
/// `crate::document_edit`, which `layout/src/lib.rs` declares as
/// `#[cfg(all(feature = "text_layout", feature = "xml"))] pub mod
/// document_edit;`. `managers` is already `#[cfg(feature = "text_layout")]`,
/// so `xml` is the only half of that gate still missing here.
///
/// What an `xml`-less build loses: the Path-2 convenience method only. Apps
/// with their own document model are unaffected - they apply the
/// `DocumentOperation` themselves; it is the built-in "apply this changeset to
/// a plain `Dom`" helper that disappears.
#[cfg(feature = "xml")]
/// Gated exactly like [`crate::document_edit`], the module this reaches into:
/// `text_layout` alone (printpdf's reduced build) compiles the changeset types
/// but not `document_edit`, and an ungated method referring to it fails to
/// resolve. Same class as the `cpurender` gaps on `tray_icon` and
/// `rasterize_svg_clip_to_r8`.
#[cfg(all(feature = "text_layout", feature = "xml"))]
impl DocumentChangeset {
    /// Applies this structural changeset to `model` at `host_path`, returning the resume point and inverse operation (leaves `model` unchanged on error).
    ///
    /// # Arguments
    ///
    /// * `model` - Model parameter (`*mut Dom`, passed as `*mut Dom`).
    /// * `host_path` - Host path parameter (`U32Vec`, passed as `U32Vec`).
    ///
    /// # Returns
    ///
    /// `ResultAppliedEditDocumentEditError::Ok(...)` on success, or `Err(...)` describing what failed.
    pub fn apply_to_dom(
        &self,
        model: &mut azul_core::dom::Dom,
        host_path: U32Vec,
    ) -> crate::document_edit::ResultAppliedEditDocumentEditError {
        crate::document_edit::apply_document_operation(model, host_path.as_ref(), self).into()
    }
}

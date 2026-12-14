//! Accessibility Manager for integrating with `accesskit`.
//!
//! This module provides the `A11yManager` which:
//!
//! - Maintains the accessibility tree state
//! - Generates `TreeUpdate`s after each layout pass
//! - Handles `ActionRequest`s from assistive technologies
//!
//! The manager translates between Azul's internal DOM representation and
//! the platform-agnostic `accesskit` tree format.

#[cfg(feature = "a11y")]
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[cfg(feature = "a11y")]
use accesskit::{Action, ActionRequest, Node, NodeId as A11yNodeId, Rect, Role, TreeInfo, TreeUpdate};
use azul_core::{
    dom::{
        AccessibilityAction, AccessibilityInfo, AccessibilityRole, AccessibilityState, DomId,
        DomNodeId, NodeData, NodeId, NodeType, TextSelectionStartEnd,
    },
    geom::{LogicalPosition, LogicalSize},
    styled_dom::NodeHierarchyItem,
};
use azul_css::AzString;

use crate::{solver3::layout_tree::LayoutNodeHot, window::DomLayoutResult};

/// Is this DOM node exposed to assistive technology?
///
/// ONE definition, deliberately. It used to be an inline condition inside
/// [`A11yManager::update_tree`], which is fine while accesskit is the only
/// consumer — but accesskit ships no `UIKit` and no Android backend, so the iOS
/// and Android bridges have to build their element lists themselves, and the
/// E2E `accessibility_action` op has to decide whether the node a test is
/// activating is one a screen reader could ever reach. Three consumers guessing
/// separately is three different answers to "can a screen reader see this?".
///
/// Included: anything carrying explicit `AccessibilityInfo`, anything
/// contenteditable, anything focusable, and every node type that is not pure
/// metadata (`<head>`, `<meta>`, `<script>`, …) or a pseudo-element. A text
/// node of white space only is layout glue between elements, not content: a
/// screen reader would stop on it and say nothing.
///
/// This answers for the node alone. Whether the window renders it at all is
/// [`rendered_nodes`], which needs the layout.
#[must_use]
pub fn is_exposed_to_accessibility(node_data: &NodeData) -> bool {
    if let NodeType::Text(text) = &node_data.node_type {
        if text.as_str().trim().is_empty() {
            return false;
        }
    }
    node_data.get_accessibility_info().is_some()
        || node_data.is_contenteditable()
        || node_data.is_focusable()
        || !matches!(
            node_data.node_type,
            NodeType::Head
                | NodeType::Meta
                | NodeType::Link
                | NodeType::Script
                | NodeType::Style
                | NodeType::Base
                | NodeType::Before
                | NodeType::After
                | NodeType::Marker
                | NodeType::Placeholder
                | NodeType::Source
                | NodeType::Track
                | NodeType::Param
                | NodeType::Col
                | NodeType::ColGroup
                | NodeType::Wbr
                | NodeType::Rp
                | NodeType::Rtc
                | NodeType::Bdo
                | NodeType::Bdi
                | NodeType::Data
                | NodeType::Map
                | NodeType::Area
                | NodeType::VirtualView
        )
}

/// Which nodes of a laid-out DOM the window renders, by node index: a node
/// with a box, every ancestor of one (a `display: contents` element has no
/// box of its own, its children do) and every text node of a rendered
/// parent. A `display: none` subtree generates no box at all - a closed popup,
/// a hidden tab panel, a collapsed menu - so nothing of it is read, the way a
/// browser leaves it out of its accessibility tree.
///
/// A DOM without a layout tree (not laid out yet) answers "rendered" for every
/// node: there is nothing to tell yet, and an empty tree would be worse.
///
/// Shared by every surface that decides what a screen reader reaches (the
/// accesskit tree, its text-edit increment, the iOS/Android snapshot), so they
/// agree.
#[must_use]
pub fn rendered_nodes(layout_result: &DomLayoutResult) -> Vec<bool> {
    let node_data = layout_result.styled_dom.node_data.as_ref();
    let boxes = &layout_result.layout_tree.dom_to_layout;
    if boxes.is_empty() {
        return vec![true; node_data.len()];
    }
    let hierarchy = layout_result.styled_dom.node_hierarchy.as_ref();
    let parent_of = |idx: usize| {
        hierarchy
            .get(idx)
            .and_then(NodeHierarchyItem::parent_id)
            .map(|parent| parent.index())
    };
    let mut rendered = vec![false; node_data.len()];
    for node in boxes.keys() {
        let mut current = Some(node.index());
        while let Some(idx) = current {
            match rendered.get_mut(idx) {
                Some(seen) if !*seen => *seen = true,
                _ => break,
            }
            current = parent_of(idx);
        }
    }
    for (idx, data) in node_data.iter().enumerate() {
        let parent_rendered = parent_of(idx).is_some_and(|p| rendered.get(p).copied() == Some(true));
        if matches!(data.node_type, NodeType::Text(_)) && parent_rendered {
            rendered[idx] = true;
        }
    }
    rendered
}

/// Which nodes assistive technology must not read although the window
/// renders them, by node index: a node with the `hidden` attribute or the
/// `Offscreen` state, and its whole subtree (ARIA's `aria-hidden`), such as
/// a tooltip's tip whose text is already its anchor's description.
///
/// The accesskit tree marks such a node hidden and every accesskit platform
/// drops the subtree; the iOS / Android element list has no such consumer
/// and leaves the subtree out with this, so the platforms agree.
#[must_use]
pub fn hidden_from_assistive_technology(layout_result: &DomLayoutResult) -> Vec<bool> {
    let node_data = layout_result.styled_dom.node_data.as_ref();
    let hierarchy = layout_result.styled_dom.node_hierarchy.as_ref();
    let mut hidden: Vec<bool> = node_data
        .iter()
        .map(|data| {
            data.attributes()
                .as_ref()
                .iter()
                .any(|attr| matches!(attr, azul_core::dom::AttributeType::Hidden))
                || data.get_accessibility_info().is_some_and(|info| {
                    info.states
                        .as_ref()
                        .iter()
                        .any(|state| matches!(state, AccessibilityState::Offscreen))
                })
        })
        .collect();
    // The arena stores a parent before its children, so one forward pass
    // carries a hidden ancestor down to every descendant.
    for idx in 0..hidden.len() {
        let parent = hierarchy
            .get(idx)
            .and_then(NodeHierarchyItem::parent_id)
            .map(|parent| parent.index());
        if parent.is_some_and(|p| p < idx && hidden[p]) {
            hidden[idx] = true;
        }
    }
    hide_page_under_modal(layout_result, &mut hidden);
    hidden
}

/// A modal dialog makes the page under it inert for assistive technology as it does for the pointer:
/// while one is shown (a `<transient-window anchor="dialog">` or `"viewport"` the layout holds, the
/// last of them when several are), everything of the document outside it - and outside the chain of
/// its ancestors, which keeps the tree connected - is hidden, as `aria-modal` asks. A window that
/// opens windows lays its popups out nowhere, so nothing is hidden there: the OS window does it.
fn hide_page_under_modal(layout_result: &DomLayoutResult, hidden: &mut [bool]) {
    use azul_core::transient::TransientAnchor;

    let node_data = layout_result.styled_dom.node_data.as_ref();
    let hierarchy = layout_result.styled_dom.node_hierarchy.as_ref();
    let boxes = &layout_result.layout_tree.dom_to_layout;
    if boxes.is_empty() {
        return;
    }
    let modal = node_data.iter().enumerate().rev().find_map(|(idx, data)| {
        let NodeType::TransientWindow(config) = &data.node_type else {
            return None;
        };
        let shown = boxes.contains_key(&NodeId::new(idx));
        let covers = matches!(config.anchor, TransientAnchor::Dialog | TransientAnchor::Viewport);
        (shown && covers && config.dock == azul_core::transient::TransientDock::Popup)
            .then_some(idx)
    });
    let Some(modal) = modal else {
        return;
    };
    let parent_of = |idx: usize| {
        hierarchy
            .get(idx)
            .and_then(NodeHierarchyItem::parent_id)
            .map(|parent| parent.index())
    };
    // The modal and what is inside it (a parent before its children: one forward pass), and the
    // chain of its ancestors.
    let mut keep = vec![false; hidden.len()];
    for idx in modal..hidden.len() {
        if idx == modal || parent_of(idx).is_some_and(|p| p < idx && keep[p]) {
            keep[idx] = true;
        }
    }
    let mut ancestor = parent_of(modal);
    for _ in 0..hidden.len() {
        let Some(idx) = ancestor else {
            break;
        };
        keep[idx] = true;
        ancestor = parent_of(idx);
    }
    for (idx, kept) in keep.iter().enumerate() {
        if !*kept {
            hidden[idx] = true;
        }
    }
}

/// How many nodes a scan of one `<label>`'s subtree visits. Labels hold a
/// few words and maybe their control; the bound only stops a malformed
/// hierarchy from spinning.
#[cfg(feature = "a11y")]
const LABEL_SCAN_LIMIT: usize = 4096;

/// The text of the `<label>`s naming each control of a DOM, by the control's
/// node index: HTML's label association, the control's name when it
/// declares none. A label `for` an id names the node with that id; a label
/// without `for` names the first control inside it (a focusable, editable
/// or form-control node). Several labels of one control join with a space.
///
/// The text is the label's text nodes in document order without the
/// control's own; the DOM's translation pass has already translated them.
/// Shared by the accesskit tree and the iOS / Android element list.
#[cfg(feature = "a11y")]
#[must_use]
pub fn label_texts(
    node_data: &[NodeData],
    node_hierarchy: &[NodeHierarchyItem],
) -> BTreeMap<usize, String> {
    // The subtree of `root` in document order, at most LABEL_SCAN_LIMIT nodes.
    let subtree = |root: usize| -> Vec<usize> {
        let mut out = Vec::new();
        let mut stack = vec![root];
        while let Some(idx) = stack.pop() {
            if out.len() >= LABEL_SCAN_LIMIT {
                break;
            }
            out.push(idx);
            let mut children = Vec::new();
            let mut child = node_hierarchy
                .get(idx)
                .and_then(|item| item.first_child_id(NodeId::new(idx)));
            while let Some(c) = child {
                if children.len() >= LABEL_SCAN_LIMIT {
                    break;
                }
                children.push(c.index());
                child = node_hierarchy
                    .get(c.index())
                    .and_then(NodeHierarchyItem::next_sibling_id);
            }
            stack.extend(children.into_iter().rev());
        }
        out
    };
    let is_control = |data: &NodeData| {
        data.is_focusable()
            || data.is_contenteditable()
            || matches!(
                data.node_type,
                NodeType::Input | NodeType::TextArea | NodeType::Select | NodeType::Button
            )
    };
    let mut by_id: BTreeMap<&str, usize> = BTreeMap::new();
    for (idx, data) in node_data.iter().enumerate() {
        for id in data.attributes().as_ref().iter().filter_map(|a| a.as_id()) {
            by_id.entry(id).or_insert(idx);
        }
    }

    let mut out: BTreeMap<usize, String> = BTreeMap::new();
    for (label_idx, data) in node_data.iter().enumerate() {
        if !matches!(data.node_type, NodeType::Label) {
            continue;
        }
        let nodes = subtree(label_idx);
        let for_id = data.attributes().as_ref().iter().find_map(|attr| match attr {
            azul_core::dom::AttributeType::Custom(nv) if nv.attr_name.as_str() == "for" => {
                Some(nv.value.as_str())
            }
            _ => None,
        });
        let control = match for_id {
            Some(id) => by_id.get(id.trim()).copied(),
            None => nodes
                .iter()
                .skip(1)
                .copied()
                .find(|&idx| node_data.get(idx).is_some_and(is_control)),
        };
        let Some(control) = control.filter(|&c| c != label_idx) else {
            continue;
        };
        // The control's own subtree, when it sits in the label, is not part
        // of its name.
        let inside: BTreeSet<usize> = if nodes.contains(&control) {
            subtree(control).into_iter().collect()
        } else {
            BTreeSet::new()
        };
        let mut text = String::new();
        for idx in nodes.iter().filter(|idx| !inside.contains(idx)) {
            if let Some(NodeType::Text(t)) = node_data.get(*idx).map(|d| &d.node_type) {
                let t = t.as_str().trim();
                if !t.is_empty() {
                    if !text.is_empty() {
                        text.push(' ');
                    }
                    text.push_str(t);
                }
            }
        }
        if text.is_empty() {
            continue;
        }
        out.entry(control)
            .and_modify(|joined| {
                joined.push(' ');
                joined.push_str(&text);
            })
            .or_insert(text);
    }
    out
}

/// Does this declaration actually say what KIND of control the node is?
///
/// ONE definition, deliberately — three surfaces resolve a node's role (the
/// accesskit tree's `A11yManager::build_node`, its no-layout fallback in
/// `A11yManager::update_tree`, and the iOS/Android `A11ySnapshot`) and they
/// must not disagree about it.
///
/// `AccessibilityRole::Unknown` is what `AccessibilityInfo::default()` hands
/// out, and it is the value `AccessibilityInfo::assign` treats as "not
/// specified" when it merges a patch. It therefore means *the declaration is
/// silent about the kind of control*, NOT *this control is of an unknown
/// kind* — so it must never outrank the element's own type.
///
/// It used to. Because `build_node` selected the role as "if there is any
/// `AccessibilityInfo` at all, its `role` wins", the one-field form the engine
/// itself recommends —
///
/// ```ignore
/// slider.dom().with_accessibility_name("Volume")
/// ```
///
/// — replaced the node's real role with `Role::Unknown`, which `VoiceOver` skips
/// exactly the way it skips `GenericContainer`. Naming a control DELETED it
/// from the accessibility tree, so the more accessibility an app declared the
/// less of it a screen reader could reach: 25 of `AzWidgets`' 691 nodes were
/// `Unknown` for this reason alone.
#[must_use]
pub const fn accessibility_role_is_specified(role: &AccessibilityRole) -> bool {
    !matches!(role, AccessibilityRole::Unknown)
}

/// The input role of a contenteditable host that says WHAT it edits.
///
/// Editability wins over a declared role (a widget's `Text` role included), so
/// every text field used to be announced as a generic multi-line editor - a
/// password field too, which a screen reader must treat differently (it does
/// not echo the keys). The host says what it is the HTML way: the `type`
/// attribute (`password`, `search`, `email`, `tel`, `url`, `text`), or the
/// `Protected` accessibility state for a masked field. Anything else keeps the
/// generic role (`None`).
///
/// Gated like `Role` itself: without the `a11y` feature (the `webrender`
/// crate's own build of this crate) the type does not exist, and this file
/// did not compile.
#[cfg(feature = "a11y")]
#[must_use]
pub fn typed_text_input_role(
    node_data: &NodeData,
    a11y_info: Option<&AccessibilityInfo>,
) -> Option<Role> {
    if a11y_info.is_some_and(|info| {
        info.states
            .as_ref()
            .iter()
            .any(|s| matches!(s, AccessibilityState::Protected))
    }) {
        return Some(Role::PasswordInput);
    }
    node_data.attributes().as_ref().iter().find_map(|attr| {
        let azul_core::dom::AttributeType::InputType(t) = attr else {
            return None;
        };
        let t = t.as_str();
        // ASCII-case-insensitive, as HTML attribute values are.
        if t.eq_ignore_ascii_case("password") {
            Some(Role::PasswordInput)
        } else if t.eq_ignore_ascii_case("search") {
            Some(Role::SearchInput)
        } else if t.eq_ignore_ascii_case("email") {
            Some(Role::EmailInput)
        } else if t.eq_ignore_ascii_case("tel") {
            Some(Role::PhoneNumberInput)
        } else if t.eq_ignore_ascii_case("url") {
            Some(Role::UrlInput)
        } else if t.eq_ignore_ascii_case("text") {
            Some(Role::TextInput)
        } else {
            None
        }
    })
}

/// Cursor/selection info passed to the a11y tree builder.
/// Used to set `text_selection` on contenteditable nodes so screen readers
/// can announce the cursor position and selection range.
#[cfg(feature = "a11y")]
#[derive(Debug, Clone, Copy)]
pub struct CursorA11yInfo {
    pub dom_id: DomId,
    pub node_id: NodeId,
    /// Byte offset of the selection anchor (start of selection, or cursor pos if no range)
    pub anchor_offset: usize,
    /// Byte offset of the selection focus (end of selection, or same as anchor for cursor)
    pub focus_offset: usize,
}

/// Why [`A11yManager::publish`] refused a `TreeUpdate`.
///
/// Each variant is one invariant `accesskit_consumer::tree::State::update`
/// enforces with a `panic!` — and the release build is `panic = "abort"`, so
/// the `catch_unwind` the shells wrap the adapter in cannot save the process.
/// An update that would trip one of these is never handed over; the caller
/// rebuilds the full tree (incremental path) or keeps the last good state
/// (full path). This is the 2026-08-29 `AzWriter` crash class: focus parked in a
/// DOM that two `RefreshDom` relayouts had rebuilt.
#[cfg(feature = "a11y")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum A11yUpdateError {
    /// An incremental update (no `tree`) arrived before any full tree.
    NoTreeYet,
    /// A child id names neither a delivered node nor a node in this update.
    UnknownChild {
        parent: A11yNodeId,
        child: A11yNodeId,
    },
    /// The update lists one child under two parents (or twice under one).
    DuplicateChild(A11yNodeId),
    /// An update node is neither the root, nor already delivered, nor the
    /// child of another update node — the consumer cannot place it.
    OrphanNode(A11yNodeId),
    /// The root the update names is not in the resulting tree.
    RootMissing(A11yNodeId),
    /// `focus` names no node in the resulting tree (tree.rs:75).
    FocusNotInTree(A11yNodeId),
}

/// Where a screen reader draws the nodes of the whole tree `tree` ([`A11yManager::full_tree`]): the tree is read ONCE (which node is
/// whose child), and [`Self::of`] answers for any node by walking up from it. A dump of every node asks for every node, so a tree of
/// 15,000 nodes was read 15,000 times by the one-shot [`window_bounds_of`], and the e2e `get_accessibility_tree` of a 6,000 paragraph
/// document took minutes in a debug build.
#[cfg(feature = "a11y")]
pub struct WindowBounds<'a> {
    parent_of: HashMap<A11yNodeId, A11yNodeId>,
    index: HashMap<A11yNodeId, &'a Node>,
}

#[cfg(feature = "a11y")]
impl core::fmt::Debug for WindowBounds<'_> {
    /// The sizes only: a dump of every node of a big tree is not what a debug print of the reader wants.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("WindowBounds")
            .field("nodes", &self.index.len())
            .field("children", &self.parent_of.len())
            .finish()
    }
}

#[cfg(feature = "a11y")]
impl<'a> WindowBounds<'a> {
    /// Reads `tree`: every node by its id, and the parent of every child.
    #[must_use]
    pub fn new(tree: &'a TreeUpdate) -> Self {
        let mut parent_of: HashMap<A11yNodeId, A11yNodeId> = HashMap::with_capacity(tree.nodes.len());
        let mut index: HashMap<A11yNodeId, &Node> = HashMap::with_capacity(tree.nodes.len());
        for (node_id, node) in &tree.nodes {
            index.insert(*node_id, node);
            for child in node.children() {
                parent_of.insert(*child, *node_id);
            }
        }
        Self { parent_of, index }
    }

    /// Where a screen reader draws node `id`: its bounds through its own transform and every ancestor's, in window physical px. A
    /// node's bounds are in its parent's space (see `A11yPlacement`); this is the window-space rect a consumer computes
    /// (`accesskit_consumer::Node::bounding_box`). `None` for a node without bounds, or not in the tree.
    #[must_use]
    pub fn of(&self, id: A11yNodeId) -> Option<Rect> {
        let bounds = self.index.get(&id)?.bounds()?;
        let mut transform = accesskit::Affine::IDENTITY;
        let mut current = Some(id);
        let mut steps = 0usize;
        while let Some(node_id) = current {
            if let Some(t) = self.index.get(&node_id).and_then(|n| n.transform()) {
                transform = *t * transform;
            }
            steps += 1;
            if steps > 10_000 {
                break;
            }
            current = self.parent_of.get(&node_id).copied();
        }
        Some(transform.transform_rect_bbox(bounds))
    }
}

/// Where a screen reader draws node `id` of the whole tree `tree` ([`A11yManager::full_tree`]), in window physical px: see
/// [`WindowBounds::of`]. It reads the whole tree for the one node; a caller that asks for many nodes makes one [`WindowBounds`].
#[cfg(feature = "a11y")]
#[must_use]
pub fn window_bounds_of(tree: &TreeUpdate, id: A11yNodeId) -> Option<Rect> {
    WindowBounds::new(tree).of(id)
}

/// The accessibility tree as the platform adapter currently holds it: every
/// node id with its child list. [`Self::apply`] replays the consumer's merge
/// rules so a bad update is caught HERE, in safe code, instead of aborting
/// the process inside the adapter.
#[cfg(feature = "a11y")]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct A11yTreeMirror {
    pub root: Option<A11yNodeId>,
    pub children: BTreeMap<A11yNodeId, Vec<A11yNodeId>>,
}

#[cfg(feature = "a11y")]
impl A11yTreeMirror {
    /// Apply `update` exactly the way `accesskit_consumer` would and return
    /// the resulting tree — or the invariant the consumer would have
    /// panicked on.
    ///
    /// Merge rules mirrored from `tree.rs::State::update`:
    /// - `tree: Some` re-roots; `tree: None` keeps the delivered root (and needs one).
    /// - every child an update node lists must exist (delivered or in the update); a child listed
    ///   twice is a duplicate.
    /// - an update node must be the root, already delivered, or listed as a child by another update
    ///   node.
    /// - nodes an updated parent no longer lists become unreachable and are dropped (with their
    ///   subtrees) — the consumer removes them silently, which is why a focus on such a node is the
    ///   classic abort.
    /// - root and focus must survive in the reachable set.
    pub fn apply(&self, update: &TreeUpdate) -> Result<Self, A11yUpdateError> {
        let root = match (&update.tree, self.root) {
            (Some(t), _) => t.root,
            (None, Some(r)) => r,
            (None, None) => return Err(A11yUpdateError::NoTreeYet),
        };
        let update_ids: BTreeSet<A11yNodeId> = update.nodes.iter().map(|(id, _)| *id).collect();

        let mut seen_children = BTreeSet::new();
        for (id, node) in &update.nodes {
            for &child in node.children() {
                if !seen_children.insert(child) {
                    return Err(A11yUpdateError::DuplicateChild(child));
                }
                if !self.children.contains_key(&child) && !update_ids.contains(&child) {
                    return Err(A11yUpdateError::UnknownChild { parent: *id, child });
                }
            }
        }
        for id in &update_ids {
            if *id != root && !self.children.contains_key(id) && !seen_children.contains(id) {
                return Err(A11yUpdateError::OrphanNode(*id));
            }
        }

        let mut merged = self.children.clone();
        for (id, node) in &update.nodes {
            merged.insert(*id, node.children().to_vec());
        }
        if !merged.contains_key(&root) {
            return Err(A11yUpdateError::RootMissing(root));
        }
        let mut reachable = BTreeSet::new();
        let mut stack = vec![root];
        while let Some(n) = stack.pop() {
            if reachable.insert(n) {
                if let Some(cs) = merged.get(&n) {
                    stack.extend(cs.iter().copied());
                }
            }
        }
        merged.retain(|id, _| reachable.contains(id));
        if !merged.contains_key(&update.focus) {
            return Err(A11yUpdateError::FocusNotInTree(update.focus));
        }
        Ok(Self {
            root: Some(root),
            children: merged,
        })
    }

    /// [`Self::apply`] for a PATCH (`tree: None`), in place: the same rules,
    /// at the cost of the patch and of what it removes - [`Self::apply`]
    /// clones the whole tree, and a patch arrives every frame of a tween.
    ///
    /// Validates everything first; a refused patch leaves the mirror exactly
    /// as it was. Returns the ids the patch cut loose: children an updated
    /// node no longer lists and no updated node lists, with their subtrees -
    /// what the consumer removes. A patch that both updates a node and cuts it
    /// loose is malformed (accesskit: "neither the child nor any of its
    /// descendants may be included") and refused as an orphan.
    ///
    /// # Errors
    ///
    /// The invariant the consumer would have panicked on.
    pub fn apply_patch_in_place(
        &mut self,
        update: &TreeUpdate,
    ) -> Result<BTreeSet<A11yNodeId>, A11yUpdateError> {
        let Some(root) = self.root else {
            return Err(A11yUpdateError::NoTreeYet);
        };
        let update_ids: BTreeSet<A11yNodeId> = update.nodes.iter().map(|(id, _)| *id).collect();

        let mut listed = BTreeSet::new();
        for (id, node) in &update.nodes {
            for &child in node.children() {
                if !listed.insert(child) {
                    return Err(A11yUpdateError::DuplicateChild(child));
                }
                if !self.children.contains_key(&child) && !update_ids.contains(&child) {
                    return Err(A11yUpdateError::UnknownChild { parent: *id, child });
                }
            }
        }
        for id in &update_ids {
            if *id != root && !self.children.contains_key(id) && !listed.contains(id) {
                return Err(A11yUpdateError::OrphanNode(*id));
            }
        }

        // What the patch cuts loose.
        let mut removed = BTreeSet::new();
        let mut stack: Vec<A11yNodeId> = Vec::new();
        for (id, _) in &update.nodes {
            if let Some(old) = self.children.get(id) {
                stack.extend(old.iter().copied().filter(|c| !listed.contains(c)));
            }
        }
        while let Some(n) = stack.pop() {
            if n == root || listed.contains(&n) {
                continue;
            }
            if removed.insert(n) {
                if let Some(cs) = self.children.get(&n) {
                    stack.extend(cs.iter().copied());
                }
            }
        }
        if let Some(id) = update_ids.iter().find(|id| removed.contains(*id)) {
            return Err(A11yUpdateError::OrphanNode(*id));
        }

        let focus = update.focus;
        let focus_survives = focus == root
            || ((self.children.contains_key(&focus) || update_ids.contains(&focus))
                && !removed.contains(&focus));
        if !focus_survives {
            return Err(A11yUpdateError::FocusNotInTree(focus));
        }

        for (id, node) in &update.nodes {
            self.children.insert(*id, node.children().to_vec());
        }
        for id in &removed {
            self.children.remove(id);
        }
        Ok(removed)
    }
}

/// The hasher of the maps keyed by accessibility node id: one multiply
/// (Fibonacci hashing). The ids are `(dom << 32) | (index + 1)` - distinct
/// `u64`s that only need spreading into the high bits the table probes by.
/// The default `SipHash` cost every pass a few lookups per node per frame.
#[cfg(feature = "a11y")]
#[derive(Debug, Default, Clone, Copy)]
pub struct A11yIdHasher(u64);

#[cfg(feature = "a11y")]
impl core::hash::Hasher for A11yIdHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(8) ^ u64::from(b)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
    }

    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0 ^ n).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

/// A map keyed by accessibility node id ([`A11yIdHasher`]).
#[cfg(feature = "a11y")]
pub type A11yIdMap<V> = HashMap<A11yNodeId, V, core::hash::BuildHasherDefault<A11yIdHasher>>;

/// One node of the accessibility tree as it was last published.
#[cfg(feature = "a11y")]
#[derive(Debug, Clone)]
pub struct RetainedA11yNode {
    /// Signature of every input the node's content was built from
    /// (`A11yManager::node_signature`). Equal inputs reuse `content`
    /// without building it; `0` means "unknown - build it again".
    pub inputs: u64,
    /// The pass ([`A11yRetainedTree::pass`]) that last found the node in the
    /// tree; whatever a pass did not find has left it.
    pub seen: u64,
    /// The node without its child list - exactly what a full build makes of
    /// it before it links the children.
    pub content: Node,
    /// Its children, set LAST, as the full build does (`None`: the build
    /// sets none).
    pub children: Option<Vec<A11yNodeId>>,
}

#[cfg(feature = "a11y")]
impl RetainedA11yNode {
    /// The node as the platform adapter holds it.
    #[must_use]
    pub fn node(&self) -> Node {
        let mut node = self.content.clone();
        if let Some(children) = &self.children {
            node.set_children(children.clone());
        }
        node
    }
}

/// The accessibility tree as it was last published - what every pass diffs
/// against, so a pass sends only what changed (and nothing when nothing did),
/// and what a full tree is rebuilt from without building a node.
#[cfg(feature = "a11y")]
#[derive(Debug, Clone, Default)]
pub struct A11yRetainedTree {
    pub nodes: A11yIdMap<RetainedA11yNode>,
    /// The ids in document order (the root first), as the last pass found
    /// them.
    pub order: Vec<A11yNodeId>,
    /// The focus the last pass published.
    pub focus: Option<A11yNodeId>,
    /// Counts the passes ([`RetainedA11yNode::seen`]).
    pub pass: u64,
    /// Per DOM, what the last pass that walked it found - kept only while
    /// the pass is told the DOMs' generations
    /// ([`A11yTreeInputs::dom_generations`]), so that a DOM that is still
    /// the one it was is replayed instead of walked.
    pub doms: BTreeMap<DomId, RetainedA11yDom>,
    /// What every replay depends on beside its own DOM
    /// (`A11yManager::replay_key`), as the last pass found it.
    pub replay_key: u64,
}

/// What a pass keeps of one DOM it walked (`A11yManager::rebuild_retained`):
/// enough to put the DOM's nodes back into the next pass without reading one
/// of them, and what has to be unchanged for that to be the same tree.
#[cfg(feature = "a11y")]
#[derive(Debug, Clone, Default)]
pub struct RetainedA11yDom {
    /// The DOM's generation at the walk.
    pub generation: u64,
    /// Where the DOM's space started in the window (`dom_window_origin`,
    /// the bits of x and y).
    pub origin: (u32, u32),
    /// A text override or the caret was in the DOM: its nodes carried
    /// content that is not the DOM's.
    pub edited: bool,
    /// The node of another DOM its top-level nodes hang off (a view's host);
    /// `None`: the window root.
    pub host_parent: Option<A11yNodeId>,
    /// That node's origin in the window (the bits), when the pass that
    /// walked this DOM also walked the host's and gave it a box.
    pub host_space: Option<(u64, u64)>,
    /// Which of the DOM's nodes are exposed, by node index.
    pub exposed: Vec<bool>,
    /// Its exposed nodes, in document order.
    pub entries: Vec<RetainedA11yEntry>,
}

/// One exposed node of a [`RetainedA11yDom`].
#[cfg(feature = "a11y")]
#[derive(Debug, Clone, Copy)]
pub struct RetainedA11yEntry {
    pub id: A11yNodeId,
    /// Its accessible parent (`None`: the window root).
    pub parent: Option<A11yNodeId>,
    /// `parent` is the host's node, in another DOM.
    pub hosted: bool,
    /// Its own origin in the window, physical px (`None`: no box).
    pub origin: Option<(f64, f64)>,
}

#[cfg(feature = "a11y")]
impl A11yRetainedTree {
    /// The whole tree, as one full `TreeUpdate` (every node, in document
    /// order) - for a platform adapter that needs a complete tree.
    #[must_use]
    pub fn full_update(&self, root_id: A11yNodeId) -> TreeUpdate {
        TreeUpdate {
            nodes: self
                .order
                .iter()
                .filter_map(|id| self.nodes.get(id).map(|r| (*id, r.node())))
                .collect(),
            tree: Some(TreeInfo::new(root_id)),
            focus: self.focus.unwrap_or(root_id),
            tree_id: accesskit::TreeId::ROOT,
        }
    }
}

/// Translates an `AzString::tr` key into the window's language (the app's
/// Fluent resources). The tree reads every string a node DECLARES - an
/// accessible name, a description, an `aria-label` - through it: the DOM's
/// translation pass translates text nodes only, and a screen reader read the
/// key itself. A word with `{name}` places is filled from the arguments the
/// node declares (`Dom::with_fluent_args`), the second parameter.
#[cfg(feature = "a11y")]
#[derive(Clone, Copy)]
pub struct A11yTranslate<'a>(pub &'a dyn Fn(&str, Option<&azul_core::dom::FluentArgKVVec>) -> String);

#[cfg(feature = "a11y")]
impl core::fmt::Debug for A11yTranslate<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("A11yTranslate")
    }
}

/// The strings a node declares for assistive technology, translated: they
/// win over its text content (ARIA accname puts `aria-label` before the
/// content), so an icon button named "Search" does not read its glyph.
/// Shared by the accesskit tree and the iOS / Android element list, so a
/// node has one name on every platform.
#[cfg(feature = "a11y")]
#[derive(Debug, Default)]
pub(crate) struct DeclaredStrings {
    /// `aria-label`, else the `AccessibilityInfo` name, else `alt` (an
    /// image's name), else the text of the `<label>` naming the node
    /// ([`label_texts`]). Wins over the node's text.
    pub name: Option<String>,
    /// The `AccessibilityInfo` description. [`Self::resolve_title`] adds
    /// the `title` when the title does not name the node.
    pub description: Option<String>,
    /// The `title` attribute, a tooltip: the name of last resort, else the
    /// description. Kept apart because which one it is depends on the text
    /// content, known only to the caller.
    pub title: Option<String>,
    /// The `AccessibilityInfo` value, else the `value` attribute.
    pub value: Option<String>,
    /// The `placeholder` attribute.
    pub placeholder: Option<String>,
}

#[cfg(feature = "a11y")]
impl DeclaredStrings {
    /// Places the `title` once the caller knows whether the node's own text
    /// names it: the title names a node nothing else names, and otherwise
    /// describes it. A title that became the name is not read a second time
    /// as the description.
    pub(crate) fn resolve_title(&mut self, named_by_text: bool) {
        let Some(title) = self.title.take() else {
            return;
        };
        if self.name.is_none() && !named_by_text {
            self.name = Some(title);
        } else if self.description.is_none() {
            self.description = Some(title);
        }
    }
}

/// The bounds a node is published with on a phone: an interactive node smaller than the platform's
/// touch target (48 dp on Android, 44 pt on iOS) is published at the target's size round its own
/// centre, so a screen reader's focus rectangle (`TalkBack`, `VoiceOver`) is the box a finger can press
/// (the touch hit-slop of `crate::hit_slop` presses it from that far). Anything else, and any
/// platform without a floor (a desktop), keeps its own bounds.
#[cfg(feature = "a11y")]
fn touch_target_bounds(rect: Rect, node: &NodeData, hidpi_factor: f32) -> Rect {
    let Some(floor) = crate::hit_slop::touch_floor(&azul_css::system::Platform::current()) else {
        return rect;
    };
    if !crate::hit_slop::node_is_interactive(node) {
        return rect;
    }
    // The rect is in physical px; the floor is in logical ones.
    let floor = f64::from(floor) * f64::from(hidpi_factor);
    let grown = |lo: f64, hi: f64| {
        let length = hi - lo;
        if length >= floor {
            (lo, hi)
        } else {
            let more = (floor - length) / 2.0;
            (lo - more, hi + more)
        }
    };
    let (x0, x1) = grown(rect.x0, rect.x1);
    let (y0, y1) = grown(rect.y0, rect.y1);
    Rect { x0, y0, x1, y1 }
}

/// One frame's inputs to the accessibility tree: everything a node's
/// content, its place and the focus are built from.
#[cfg(feature = "a11y")]
#[derive(Debug, Clone, Copy)]
pub struct A11yTreeInputs<'a> {
    pub layout_results: &'a BTreeMap<DomId, DomLayoutResult>,
    pub scroll_manager: &'a crate::managers::scroll_state::ScrollManager,
    pub window_title: &'a AzString,
    pub window_size: LogicalSize,
    pub focused_node: Option<DomNodeId>,
    pub hidpi_factor: f32,
    pub dirty_text_overrides: &'a BTreeMap<(DomId, NodeId), String>,
    pub cursor_info: Option<CursorA11yInfo>,
    /// Every virtual view's dom with the view that hosts it (`(host dom,
    /// host node)`): where its content is read, in the host's reading order.
    /// Empty without virtual views.
    pub nested_dom_hosts: &'a BTreeMap<DomId, (DomId, NodeId)>,
    /// The language the window's text is in, a BCP 47 tag
    /// (`LayoutWindow::active_language`); empty when unknown. Set on the
    /// window root, where every element inherits it: a screen reader picks
    /// its voice by it.
    pub language: &'a str,
    /// Whether that language is written right to left.
    pub language_is_rtl: bool,
    /// Translates the keys among the strings nodes declare (`None`: the
    /// window has no translations, a key is read as it is).
    pub translate: Option<A11yTranslate<'a>>,
    /// The generation of each DOM (`LayoutWindow::dom_generation`): equal
    /// values of a DOM promise the same nodes (types, texts, attributes),
    /// the same layout tree and positions. A DOM whose generation and whose
    /// other inputs (see `A11yManager::rebuild_retained`) are the ones of
    /// the pass that last walked it is not walked again. `None`: unknown,
    /// every DOM is walked in every pass.
    pub dom_generations: Option<&'a BTreeMap<DomId, u64>>,
}

/// What one accessibility pass did ([`A11yManager::refresh`]) - the cost
/// counters an animation frame is held to.
#[cfg(feature = "a11y")]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct A11yPassStats {
    /// Nodes in the tree, the root included.
    pub nodes: usize,
    /// Nodes whose content was built (new, or an input changed).
    pub built: usize,
    /// Nodes in the published update.
    pub sent: usize,
    /// Nodes that left the tree.
    pub removed: usize,
    /// The pass published an update at all.
    pub published: bool,
    /// The update was a full tree (the first one, or a resync).
    pub full: bool,
    /// Exposed nodes read from their DOM (signature, box, parent).
    pub walked: usize,
    /// Exposed nodes put back from the last walk of their DOM, unread.
    pub replayed: usize,
}

/// A node as it was published: its content and its child list.
#[cfg(feature = "a11y")]
type PublishedContent = (Node, Option<Vec<A11yNodeId>>);

/// An exposed node as `A11yManager::rebuild_retained` places it: where it is
/// in its dom, its box, and its accessible parent (`None`: the window root).
#[cfg(feature = "a11y")]
struct ExposedEntry<'l> {
    dom_id: DomId,
    dom_idx: usize,
    id: A11yNodeId,
    parent: Option<A11yNodeId>,
    /// The node's first box and its position in the window (scrolled, in
    /// its view's place), logical px; `None` before it has a box.
    layout_info: Option<(&'l LayoutNodeHot, Option<LogicalPosition>)>,
}

/// Where a node with a box is, in its accessible parent's space: what the
/// published node carries as its bounds and its transform.
#[cfg(feature = "a11y")]
#[derive(Debug, Clone, Copy, PartialEq)]
struct A11yPlacement {
    /// The padding box from the node's own origin, physical px
    /// (`A11yManager::screen_bounds` of the box at 0, 0).
    bounds: Option<Rect>,
    /// The node's origin from its parent's, physical px
    /// ([`quantize_a11y_offset`]).
    offset: (f64, f64),
}

/// An offset between two boxes, physical px, to a 64th of a pixel. Layout
/// positions are window-absolute `f32`s: a box and its child that moved
/// together differ by a last-bit rounding, and an unquantized difference
/// would publish the child as moved. A screen reader's rectangles need no
/// finer grain.
#[cfg(feature = "a11y")]
fn quantize_a11y_offset(v: f64) -> f64 {
    if v.is_finite() {
        (v * 64.0).round() / 64.0
    } else {
        0.0
    }
}

/// What `A11yManager::rebuild_retained` found.
#[cfg(feature = "a11y")]
struct A11yRebuild {
    /// Nodes that are new or differ from what was last published, in
    /// document order.
    changed: Vec<A11yNodeId>,
    built: usize,
    removed: usize,
    focus_changed: bool,
    walked: usize,
    replayed: usize,
}

/// Manager for accessibility tree state and updates.
///
/// The `A11yManager` sits within `LayoutWindow` and is responsible for:
///
/// 1. Maintaining the current accessibility tree state
/// 2. Generating `TreeUpdate`s by comparing layout results with the stored tree
/// 3. Translating `ActionRequest`s from screen readers into synthetic Azul events
#[cfg(feature = "a11y")]
#[derive(Debug)]
// plain flags, set and read one by one: a state enum would not be simpler
#[allow(clippy::struct_excessive_bools)]
pub struct A11yManager {
    /// The root node ID of the accessibility tree (represents the window).
    pub root_id: A11yNodeId,
    /// The current accessibility tree state.
    pub tree: Option<TreeInfo>,
    /// The last generated tree update (for platform adapter consumption).
    pub last_tree_update: Option<TreeUpdate>,
    /// Whether the full tree has been sent to the platform adapter at least once.
    /// After initialization, incremental updates can use `tree: None`.
    pub tree_initialized: bool,
    /// The tree's shape as the platform adapter holds it once the parked
    /// `last_tree_update` (if any) is handed over - advanced by every update
    /// [`Self::publish`] accepts, so the next one is validated against it.
    pub delivered: A11yTreeMirror,
    /// The last update [`Self::publish`] refused (diagnostics, tests).
    pub last_rejection: Option<A11yUpdateError>,
    /// The tree as published so far, node by node, with the inputs each node
    /// was built from - what [`Self::refresh`] diffs a frame against.
    pub retained: A11yRetainedTree,
    /// What the last [`Self::refresh`] did (built / sent / removed counts).
    pub last_pass: A11yPassStats,
    /// Scroll offsets moved since the last full rebuild — bounds and
    /// `scroll_x/y` in the delivered tree are stale until one runs.
    pub scroll_dirty: bool,
    /// When the last scroll-driven rebuild ran (see
    /// [`Self::scroll_rebuild_due`]).
    pub last_scroll_rebuild: Option<std::time::Instant>,
    /// The scroll offsets the tree's bounds were last built with
    /// (`ScrollManager::offsets_fingerprint`). A tick that finds another
    /// fingerprint marks the tree scroll-dirty, whoever moved the offset.
    pub scroll_fingerprint: u64,
    /// The tree is built ON DEMAND: a pass asked for
    /// (`LayoutWindow::update_a11y_tree`, after every layout and at most
    /// every 100 ms of scrolling) only marks the tree [`Self::stale`], and
    /// the pass runs when the shell asks for the update
    /// (`LayoutWindow::a11y_update_on_demand`) - which a shell does from
    /// inside its platform adapter's `update_if_active` closure, so that it
    /// runs only while an assistive technology reads the tree. `false`
    /// (the default): every pass asked for runs at once, as it always did.
    /// Only a shell whose adapter has such a closure sets it.
    ///
    /// While no assistive technology is active nothing is built, and the
    /// retained tree ("what was sent last") does not advance either: it
    /// changes only inside `a11y_update_on_demand`, that is, only when an
    /// adapter takes the result. An adapter that becomes active holds no
    /// tree; the shell asks for the whole one then (`full`), so the first
    /// update after an activation is never a patch against a tree the
    /// adapter was not given.
    pub on_demand: bool,
    /// A pass was asked for and not run yet ([`Self::on_demand`]).
    pub stale: bool,
    /// The focus of the last update [`Self::hand_to_adapter`] handed out:
    /// what an adapter that is fed on demand holds as its focus.
    pub handed_focus: Option<A11yNodeId>,
}

#[cfg(feature = "a11y")]
impl Default for A11yManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "a11y")]
impl A11yManager {
    /// Creates a new `A11yManager` with an empty tree containing only a root window node.
    #[must_use]
    pub fn new() -> Self {
        let root_id = A11yNodeId(0);
        Self {
            root_id,
            tree: None,
            last_tree_update: None,
            tree_initialized: false,
            delivered: A11yTreeMirror {
                root: None,
                children: BTreeMap::new(),
            },
            last_rejection: None,
            scroll_dirty: false,
            last_scroll_rebuild: None,
            scroll_fingerprint: 0,
            retained: A11yRetainedTree::default(),
            last_pass: A11yPassStats::default(),
            on_demand: false,
            stale: false,
            handed_focus: None,
        }
    }

    /// Bring the published tree up to date with this frame: the ONE pass
    /// every layout runs (`LayoutWindow::update_a11y_tree`).
    ///
    /// Walks the exposed nodes and compares each one's inputs with the
    /// retained tree's: a node whose inputs are unchanged is not built at all,
    /// a changed one is built and compared with what was published. Then it
    /// publishes ONLY what differs, a patch (`tree: None`) of the new and
    /// changed nodes (a node that left goes with its parent's new child
    /// list), and NOTHING when nothing a screen reader can see changed. The
    /// first pass, and the first after [`Self::resend_full_tree`] or a
    /// refused update, publishes the whole tree.
    ///
    /// Before this the tree was rebuilt and published whole after every
    /// layout: every frame of a layout-property tween re-sent all of
    /// `AzWidgets`' ~3500 nodes (~3 ms per frame), and every platform adapter
    /// re-diffed them.
    pub fn refresh(&mut self, inputs: &A11yTreeInputs<'_>) -> A11yPassStats {
        let full = !self.tree_initialized || self.retained.nodes.is_empty();
        let rebuild = Self::rebuild_retained(&mut self.retained, self.root_id, inputs);
        let mut stats = A11yPassStats {
            nodes: self.retained.nodes.len(),
            built: rebuild.built,
            removed: rebuild.removed,
            full,
            walked: rebuild.walked,
            replayed: rebuild.replayed,
            ..A11yPassStats::default()
        };
        let update = if full {
            Some(self.retained.full_update(self.root_id))
        } else if rebuild.changed.is_empty() && !rebuild.focus_changed {
            None
        } else {
            Some(TreeUpdate {
                nodes: rebuild
                    .changed
                    .iter()
                    .filter_map(|id| self.retained.nodes.get(id).map(|r| (*id, r.node())))
                    .collect(),
                tree: None,
                focus: self.retained.focus.unwrap_or(self.root_id),
                tree_id: accesskit::TreeId::ROOT,
            })
        };
        if let Some(update) = update {
            stats.sent = update.nodes.len();
            stats.published = true;
            if self.publish(update).is_err() {
                // What the adapter holds and what we retained may differ
                // now: the next pass sends the whole tree again.
                self.resend_full_tree();
                stats.published = false;
            }
        }
        self.last_pass = stats;
        stats
    }

    /// Forget the retained tree: the next [`Self::refresh`] builds every node
    /// and publishes the WHOLE tree. For a platform adapter created after the
    /// first tree (it holds nothing yet) and after a refused update (what it
    /// holds is no longer known).
    pub fn resend_full_tree(&mut self) {
        self.retained = A11yRetainedTree::default();
    }

    /// The complete tree as published so far (every node, the focus) - what a
    /// platform adapter holds once it took every parked update.
    #[must_use]
    pub fn full_tree(&self) -> TreeUpdate {
        self.retained.full_update(self.root_id)
    }

    /// One node of the tree as published so far.
    #[must_use]
    pub fn published_node(&self, id: A11yNodeId) -> Option<Node> {
        self.retained.nodes.get(&id).map(RetainedA11yNode::node)
    }

    /// A node and focus published outside [`Self::refresh`] (the text-edit
    /// increment, `LayoutWindow::update_a11y_tree_incremental`): the retained
    /// tree records them as the adapter now holds them, and the next pass
    /// builds the node again (its inputs are unknown) and sends it if the
    /// full build differs.
    pub fn note_published_node(&mut self, id: A11yNodeId, node: Node, focus: A11yNodeId) {
        if let Some(r) = self.retained.nodes.get_mut(&id) {
            r.inputs = 0;
            r.content = node;
            r.children = None;
        }
        // The node has to be built again: its DOM is walked, not replayed.
        self.retained.doms.remove(&decode_a11y_node_id(id).0);
        self.retained.focus = Some(focus);
    }

    /// THE ONE WAY an update reaches `last_tree_update`.
    ///
    /// Replays the consumer's merge rules against the tree the adapter will
    /// hold once whatever is parked is handed over (`delivered`, advanced by
    /// every accepted update) - a patch in place, at the cost of the patch
    /// ([`A11yTreeMirror::apply_patch_in_place`]); a full tree must be
    /// complete on its own. Then folds `update` into whatever is still parked
    /// (see `Self::fold`), so the slot always holds ONE coherent update.
    /// Refused updates leave the slot and the mirror exactly as they were and
    /// are recorded in `last_rejection`; the caller decides (incremental:
    /// rebuild the full tree; full: keep the last good state).
    ///
    /// # Errors
    ///
    /// The invariant the consumer would have panicked on.
    pub fn publish(&mut self, update: TreeUpdate) -> Result<(), A11yUpdateError> {
        let removed = if update.tree.is_some() {
            // Complete on its own: a parked update it supersedes may have
            // carried nodes this one only lists.
            match A11yTreeMirror::default().apply(&update) {
                Ok(post) => {
                    self.delivered = post;
                    BTreeSet::new()
                }
                Err(e) => {
                    self.last_rejection = Some(e);
                    return Err(e);
                }
            }
        } else {
            match self.delivered.apply_patch_in_place(&update) {
                Ok(removed) => removed,
                Err(e) => {
                    self.last_rejection = Some(e);
                    return Err(e);
                }
            }
        };
        if update.tree.is_some() {
            self.tree_initialized = true;
        }
        self.last_tree_update = Some(match self.last_tree_update.take() {
            None => update,
            Some(parked) => Self::fold(parked, update, &removed),
        });
        Ok(())
    }

    /// Fold `new` into a still-parked update (see [`Self::publish`]): a full
    /// tree supersedes; a patch replaces or adds its nodes, and every parked
    /// node it cut loose (`removed`) leaves the fold - a removed node may not
    /// appear in an update (the consumer would keep it, unreachable, or
    /// refuse it as an orphan), and a full tree with an unreachable node in
    /// it is refused the same way.
    fn fold(mut parked: TreeUpdate, new: TreeUpdate, removed: &BTreeSet<A11yNodeId>) -> TreeUpdate {
        if new.tree.is_some() {
            return new;
        }
        if !removed.is_empty() {
            parked.nodes.retain(|(id, _)| !removed.contains(id));
        }
        // A frame's patch is a node or two: a scan beats indexing a parked
        // full tree; a big patch indexes it once.
        if new.nodes.len() <= 8 {
            for (id, node) in new.nodes {
                if let Some(slot) = parked.nodes.iter_mut().find(|(i, _)| *i == id) {
                    slot.1 = node;
                } else {
                    parked.nodes.push((id, node));
                }
            }
        } else {
            let mut index: HashMap<A11yNodeId, usize> = parked
                .nodes
                .iter()
                .enumerate()
                .map(|(i, (id, _))| (*id, i))
                .collect();
            for (id, node) in new.nodes {
                if let Some(&i) = index.get(&id) {
                    parked.nodes[i].1 = node;
                } else {
                    index.insert(id, parked.nodes.len());
                    parked.nodes.push((id, node));
                }
            }
        }
        parked.focus = new.focus;
        parked
    }

    /// Hand the parked update to a platform adapter. Every shell drains the
    /// slot through this. (`delivered` already describes the tree the
    /// adapter holds afterwards: [`Self::publish`] advanced it.)
    pub const fn take_pending(&mut self) -> Option<TreeUpdate> {
        self.last_tree_update.take()
    }

    /// An adapter is owed something: a pass was asked for and has not run
    /// ([`Self::on_demand`]), or an update is parked.
    #[must_use]
    pub const fn update_pending(&self) -> bool {
        self.stale || self.last_tree_update.is_some()
    }

    /// What a platform adapter is handed by a shell that builds on demand
    /// ([`Self::on_demand`]), once the pass that was due has run
    /// (`LayoutWindow::a11y_update_on_demand`). Always an update the adapter
    /// can take, because the adapter's closure has to return one:
    ///
    /// - `full` (the adapter holds no tree: it was just activated, or it
    ///   missed an update): the WHOLE tree as published so far, whatever was
    ///   parked (the parked patch is part of it);
    /// - otherwise the parked patch, or, when nothing a screen reader can
    ///   see changed, a patch without a node that repeats the focus the
    ///   adapter already holds.
    ///
    /// When no tree could be built (the pass was refused or panicked, the
    /// retained tree is empty): `full` hands out the window alone, which is
    /// a valid tree, otherwise the adapter keeps what it has; the next pass
    /// publishes the whole tree either way (`Self::refresh`).
    pub fn hand_to_adapter(&mut self, full: bool) -> TreeUpdate {
        let parked = self.take_pending();
        let patch_of = |focus: A11yNodeId| TreeUpdate {
            nodes: Vec::new(),
            tree: None,
            focus,
            tree_id: accesskit::TreeId::ROOT,
        };
        let update = if self.retained.nodes.is_empty() {
            if full {
                TreeUpdate {
                    nodes: vec![(self.root_id, Node::new(Role::Window))],
                    tree: Some(TreeInfo::new(self.root_id)),
                    focus: self.root_id,
                    tree_id: accesskit::TreeId::ROOT,
                }
            } else {
                parked.unwrap_or_else(|| patch_of(self.handed_focus.unwrap_or(self.root_id)))
            }
        } else if full {
            self.full_tree()
        } else {
            parked.unwrap_or_else(|| patch_of(self.retained.focus.unwrap_or(self.root_id)))
        };
        self.handed_focus = Some(update.focus);
        update
    }

    /// A scroll offset changed: bounds and `scroll_x/y` in the delivered tree
    /// are stale. The fast scroll path never re-lays out, so nothing else
    /// would ever rebuild the tree — screen readers saw pre-scroll rects.
    pub const fn mark_scroll_dirty(&mut self) {
        self.scroll_dirty = true;
    }

    /// Whether a scroll-driven full rebuild should run NOW: dirty, and at
    /// least `min_interval` since the previous one. Clears the flag and
    /// stamps the time when it answers `true`; a throttled `false` keeps the
    /// flag so the next tick re-asks — the final state of a glide lands
    /// within one interval of the last offset change.
    pub fn scroll_rebuild_due(
        &mut self,
        now: std::time::Instant,
        min_interval: std::time::Duration,
    ) -> bool {
        if !self.scroll_dirty {
            return false;
        }
        let due = self
            .last_scroll_rebuild
            .is_none_or(|last| now.saturating_duration_since(last) >= min_interval);
        if due {
            self.scroll_dirty = false;
            self.last_scroll_rebuild = Some(now);
        }
        due
    }

    /// The summed offset of the scroll frames the display list paints a
    /// node's BOX in - its `ScrollChain` - which is what translates its
    /// static layout position to where it is on screen. A scroller's own box
    /// does not move when it scrolls; its content does, so the node's own
    /// frame is not in it.
    ///
    /// Layout rects are in CONTENT space; anything reported in VIEWPORT
    /// space (the a11y tree's bounds) has to subtract this or it lands where
    /// the node would be if nothing were scrolled. It used to add up every
    /// DOM ancestor holding scroll state: the page's offset for a fixed box
    /// the page does not move, and any stray offset on a box that opens no
    /// frame.
    ///
    /// `scroll_chains` is every box chain of the node's dom, resolved ONCE
    /// per tree update (`None`: the dom has no scroll id, so no frame moves
    /// anything). The tree is rebuilt after every layout - every frame of a
    /// layout-property tween - and resolving each node's chain on its own
    /// (`ScrollChain::of`) walked all of its ancestors, a cascade lookup per
    /// level: quadratic in the page's depth, per frame.
    pub(crate) fn ancestor_scroll_offset(
        dom_id: DomId,
        scroll_chains: Option<&crate::solver3::scroll_chain::ScrollChains>,
        layout_idx: crate::solver3::layout_tree::LayoutNodeId,
        scroll_manager: &crate::managers::scroll_state::ScrollManager,
    ) -> LogicalPosition {
        let Some(chains) = scroll_chains else {
            return LogicalPosition::zero();
        };
        chains
            .box_chain(layout_idx)
            .scrolling()
            .filter_map(|link| scroll_manager.get_current_offset(dom_id, link.node))
            .fold(LogicalPosition::zero(), |acc, off| {
                LogicalPosition::new(acc.x + off.x, acc.y + off.y)
            })
    }

    /// Force the collected child lists to satisfy accesskit's `TreeUpdate`
    /// invariants, so a malformed a11y tree can never abort the process (the
    /// release build is `panic = "abort"`, so the shell's `catch_unwind` around
    /// `update_if_active` cannot catch accesskit's consumer panic).
    ///
    /// Given `node_ids` (every node present in the update, in order), the
    /// `root_id`, and the raw `root_children` + `parent_children_map`, this:
    /// - drops any child that names no present node, is its own parent, or was ALREADY claimed by
    ///   another parent (accesskit forbids a node having two parents — a GLOBAL duplicate,
    ///   tree.rs:225), and clears the child list of a parent that is itself not present;
    /// - re-hangs every exposed non-root node that no parent claimed off the root, so every node is
    ///   reachable (accesskit tree.rs:307).
    ///
    /// Root's children win a tie (they are processed first). The result is a
    /// forest rooted at `root_id` with each node reachable exactly once.
    fn enforce_child_invariants<S: core::hash::BuildHasher>(
        node_ids: &[A11yNodeId],
        root_id: A11yNodeId,
        root_children: &mut Vec<A11yNodeId>,
        parent_children_map: &mut HashMap<A11yNodeId, Vec<A11yNodeId>, S>,
    ) {
        type IdSet =
            std::collections::HashSet<A11yNodeId, core::hash::BuildHasherDefault<A11yIdHasher>>;
        let valid: IdSet = node_ids.iter().copied().collect();
        let mut claimed = IdSet::default();
        root_children.retain(|c| valid.contains(c) && *c != root_id && claimed.insert(*c));
        for (parent, children) in parent_children_map.iter_mut() {
            if !valid.contains(parent) {
                children.clear();
                continue;
            }
            let p = *parent;
            children.retain(|c| valid.contains(c) && *c != p && claimed.insert(*c));
        }
        for id in node_ids {
            if *id != root_id && !claimed.contains(id) {
                claimed.insert(*id);
                root_children.push(*id);
            }
        }
    }

    /// The whole accessibility tree of the current layout, as one full
    /// `TreeUpdate`, built from scratch (nothing retained) - the reference
    /// every patch [`Self::refresh`] publishes must add up to.
    ///
    /// `language` and `language_is_rtl` are the window's language (empty
    /// when unknown): the root carries it, so a reference for a window has
    /// to be built in the language that window speaks.
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn update_tree(
        root_id: A11yNodeId,
        layout_results: &BTreeMap<DomId, DomLayoutResult>,
        scroll_manager: &crate::managers::scroll_state::ScrollManager,
        window_title: &AzString,
        window_size: LogicalSize,
        focused_node: Option<DomNodeId>,
        hidpi_factor: f32,
        dirty_text_overrides: &BTreeMap<(DomId, NodeId), String>,
        cursor_info: Option<CursorA11yInfo>,
        language: &str,
        language_is_rtl: bool,
    ) -> TreeUpdate {
        let no_hosts = BTreeMap::new();
        let inputs = A11yTreeInputs {
            layout_results,
            scroll_manager,
            window_title,
            window_size,
            focused_node,
            hidpi_factor,
            dirty_text_overrides,
            cursor_info,
            nested_dom_hosts: &no_hosts,
            language,
            language_is_rtl,
            translate: None,
            dom_generations: None,
        };
        let mut retained = A11yRetainedTree::default();
        drop(Self::rebuild_retained(&mut retained, root_id, &inputs));
        retained.full_update(root_id)
    }

    /// One pass over the exposed nodes of every DOM against `retained` - the
    /// tree as last published - which it brings up to date in place.
    ///
    /// Three passes, as the tree has always been built: create a node for
    /// every exposed DOM node (in document order, DOM by DOM), link each to
    /// its nearest exposed ancestor (else the root window node), set the
    /// child lists. What is new is the first pass: a node whose inputs
    /// (`Self::node_signature`) equal the retained node's is not built at
    /// all; a node built again is compared with what was published. Returns
    /// the nodes that are new or differ from the published ones (in document
    /// order), how many were built and removed, and whether the focus moved.
    #[allow(clippy::too_many_lines)]
    fn rebuild_retained(
        retained: &mut A11yRetainedTree,
        root_id: A11yNodeId,
        inputs: &A11yTreeInputs<'_>,
    ) -> A11yRebuild {
        use core::hash::Hash;

        let _p = crate::probe::Probe::span("a11y_rebuild");
        retained.pass = retained.pass.wrapping_add(1);
        let pass = retained.pass;
        let mut order = core::mem::take(&mut retained.order);
        order.clear();
        let mut built = 0usize;
        // For every node this pass built again: the node as it was published
        // before (`None`: it is new).
        let mut rebuilt: A11yIdMap<Option<PublishedContent>> = A11yIdMap::default();

        let mut root_children = Vec::new();
        // Map to collect children for each parent
        let mut parent_children_map: A11yIdMap<Vec<A11yNodeId>> = A11yIdMap::default();

        // The root window node.
        order.push(root_id);
        let root_inputs = {
            let mut h = azul_core::hash::FastHasher::new();
            inputs.window_title.as_str().hash(&mut h);
            inputs.language.hash(&mut h);
            inputs.language_is_rtl.hash(&mut h);
            Self::finish_signature(&h)
        };
        Self::retain_or_build(
            retained,
            pass,
            root_id,
            root_inputs,
            &mut rebuilt,
            &mut built,
            || {
                let mut root_node = Node::new(Role::Window);
                root_node.set_label(inputs.window_title.as_str());
                if !inputs.language.is_empty() {
                    root_node.set_language(inputs.language);
                }
                if inputs.language_is_rtl {
                    root_node.set_text_direction(accesskit::TextDirection::RightToLeft);
                }
                root_node
            },
        );

        // Which nodes of each dom are exposed, by node index - the
        // definitions every a11y surface shares (`rendered_nodes`,
        // `is_exposed_to_accessibility`). Known for every dom before any
        // node is placed: a virtual view's content hangs off the element
        // around its view, in another dom.
        //
        // A DOM that is still the one the last pass walked (the same
        // generation) has the flags it had: they are taken from what that
        // pass kept. `memos` holds only such DOMs from here on.
        // (Without generations nothing is kept and no key is made: the
        // pass is the walk of every DOM it always was.)
        let replay_key = if inputs.dom_generations.is_some() {
            Self::replay_key(inputs)
        } else {
            0
        };
        let mut memos = core::mem::take(&mut retained.doms);
        if inputs.dom_generations.is_none() || retained.replay_key != replay_key {
            memos.clear();
        }
        retained.replay_key = replay_key;
        let generation_of =
            |dom_id: &DomId| inputs.dom_generations.and_then(|g| g.get(dom_id).copied());
        memos.retain(|dom_id, memo| {
            inputs.layout_results.contains_key(dom_id)
                && generation_of(dom_id) == Some(memo.generation)
        });
        let mut exposed_by_dom: BTreeMap<DomId, Vec<bool>> = BTreeMap::new();
        for (dom_id, layout_result) in inputs.layout_results {
            if let Some(memo) = memos.get_mut(dom_id) {
                exposed_by_dom.insert(*dom_id, core::mem::take(&mut memo.exposed));
                continue;
            }
            let rendered = rendered_nodes(layout_result);
            let exposed = layout_result
                .styled_dom
                .node_data
                .as_ref()
                .iter()
                .enumerate()
                .map(|(i, node_data)| {
                    rendered.get(i).copied().unwrap_or(true)
                        && is_exposed_to_accessibility(node_data)
                })
                .collect();
            exposed_by_dom.insert(*dom_id, exposed);
        }

        // Every exposed node in document order, dom by dom: its box and its
        // accessible parent - the nearest exposed ancestor (the DOM
        // hierarchy, walked up), for a top-level node of a virtual view's
        // dom the element around its view, else the window root (`None`).
        let mut entries: Vec<ExposedEntry<'_>> = Vec::new();
        // Lists that took a node of another dom (a virtual view's content):
        // sorted into reading order below.
        let mut mixed_parents: Vec<A11yNodeId> = Vec::new();
        // Each node's own origin in the window (physical px) and its
        // accessible parent, filled as the entries are made (see below
        // where they are read).
        let hidpi = f64::from(inputs.hidpi_factor);
        let mut own_origin: A11yIdMap<(f64, f64)> = A11yIdMap::default();
        let mut parent_of_entry: A11yIdMap<Option<A11yNodeId>> = A11yIdMap::default();
        // The doms in document order: the entries a walk of the dom made,
        // or `None` for a dom that is replayed from its last walk.
        let mut plan: Vec<(DomId, Option<core::ops::Range<usize>>)> = Vec::new();
        let mut replayed_doms: BTreeSet<DomId> = BTreeSet::new();
        for (dom_id, layout_result) in inputs.layout_results {
            let node_hierarchy = layout_result.styled_dom.node_hierarchy.as_ref();
            let Some(exposed) = exposed_by_dom.get(dom_id) else {
                continue;
            };
            // Where the dom's 0-relative space starts in the window: a
            // virtual view's content is laid out from its own origin and
            // composited at its view (zero for the window's own dom).
            let dom_origin = inputs.scroll_manager.dom_window_origin(*dom_id);
            // The node of another dom this dom's top-level nodes hang off.
            let host_parent = Self::host_parent(
                *dom_id,
                inputs.nested_dom_hosts,
                &exposed_by_dom,
                inputs.layout_results,
            );

            // REPLAY. Everything a node of this dom is built from is either
            // the dom's (nodes, hierarchy, boxes, positions: the generation,
            // checked above), the same for every dom (`replay_key`), or one
            // of: a text override or the caret in this dom (`edited`), where
            // the dom starts in the window, which node its top-level nodes
            // hang off and where that node is. When none of them moved, a
            // walk would find every node's inputs equal to the retained
            // ones and only mark it seen: the nodes are put back from what
            // the last walk kept, in the same order, under the same parents.
            let edited = inputs.cursor_info.is_some_and(|c| c.dom_id == *dom_id)
                || inputs
                    .dirty_text_overrides
                    .range((*dom_id, NodeId::new(0))..)
                    .next()
                    .is_some_and(|((dom, _), _)| dom == dom_id);
            let origin_bits = (dom_origin.x.to_bits(), dom_origin.y.to_bits());
            // Known only when the host's dom was walked earlier in this
            // pass and the host has a box.
            let host_space = host_parent
                .and_then(|host| own_origin.get(&host))
                .map(|origin| (origin.0.to_bits(), origin.1.to_bits()));
            let replay = memos.get(dom_id).is_some_and(|memo| {
                !edited
                    && !memo.edited
                    && memo.origin == origin_bits
                    && memo.host_parent == host_parent
                    && host_parent.is_none_or(|host| {
                        // A replayed host has every node where it was; a
                        // walked one has to show the host where it was.
                        replayed_doms.contains(&decode_a11y_node_id(host).0)
                            || (host_space.is_some() && host_space == memo.host_space)
                    })
            });
            if replay {
                replayed_doms.insert(*dom_id);
                plan.push((*dom_id, None));
                continue;
            }
            memos.remove(dom_id);
            let first_entry = entries.len();
            // Every box chain of this dom in one linear pass - see
            // `ancestor_scroll_offset`. Without a scroll id no frame moves
            // anything, and there is nothing to resolve.
            let scroll_chains = (!layout_result.scroll_ids.is_empty()).then(|| {
                crate::solver3::scroll_chain::ScrollChains::compute(
                    &layout_result.layout_tree,
                    &layout_result.styled_dom,
                    &layout_result.scroll_ids,
                )
            });
            for (dom_idx, &is_exposed) in exposed.iter().enumerate() {
                if !is_exposed {
                    continue;
                }
                let dom_node_id = NodeId::new(dom_idx);
                // Layout info: the node's first box, its absolute position
                // minus the offsets of the scroll frames it is painted in.
                // With the unscrolled layout rects VoiceOver's cursor
                // rectangles sat where the content had been after a scroll.
                let layout_info = layout_result
                    .layout_tree
                    .dom_to_layout
                    .get(&dom_node_id)
                    .and_then(|indices| indices.first())
                    .and_then(|&layout_idx| {
                        let hot = layout_result.layout_tree.get(layout_idx)?;
                        let abs_pos = layout_result
                            .calculated_positions
                            .get(layout_idx.index())
                            .copied();
                        let ancestor_scroll = Self::ancestor_scroll_offset(
                            *dom_id,
                            scroll_chains.as_ref(),
                            layout_idx,
                            inputs.scroll_manager,
                        );
                        Some((
                            hot,
                            abs_pos.map(|p| LogicalPosition {
                                x: p.x - ancestor_scroll.x + dom_origin.x,
                                y: p.y - ancestor_scroll.y + dom_origin.y,
                            }),
                        ))
                    });

                let mut current_parent = node_hierarchy
                    .get(dom_idx)
                    .and_then(NodeHierarchyItem::parent_id);
                let mut parent = None;
                let mut iterations = 0;
                while let Some(parent_node_id) = current_parent {
                    iterations += 1;
                    if iterations > 10_000 {
                        break;
                    }
                    let parent_idx = parent_node_id.index();
                    if exposed.get(parent_idx).copied().unwrap_or(false) {
                        parent = Some(Self::encode_a11y_node_id(dom_id.inner, parent_idx));
                        break;
                    }
                    current_parent = node_hierarchy
                        .get(parent_idx)
                        .and_then(NodeHierarchyItem::parent_id);
                }
                if parent.is_none() {
                    parent = host_parent;
                    if let Some(host) = parent {
                        mixed_parents.push(host);
                    }
                }
                let id = Self::encode_a11y_node_id(dom_id.inner, dom_idx);
                if let Some((_, Some(pos))) = layout_info {
                    let origin = (f64::from(pos.x) * hidpi, f64::from(pos.y) * hidpi);
                    if origin.0.is_finite() && origin.1.is_finite() {
                        own_origin.insert(id, origin);
                    }
                }
                parent_of_entry.insert(id, parent);
                entries.push(ExposedEntry {
                    dom_id: *dom_id,
                    dom_idx,
                    id,
                    parent,
                    layout_info,
                });
            }
            plan.push((*dom_id, Some(first_entry..entries.len())));
            // What a later pass replays this dom from.
            if let Some(generation) = generation_of(dom_id) {
                let kept = entries[first_entry..]
                    .iter()
                    .map(|e| RetainedA11yEntry {
                        id: e.id,
                        parent: e.parent,
                        hosted: e.parent.is_some_and(|p| decode_a11y_node_id(p).0 != *dom_id),
                        origin: own_origin.get(&e.id).copied(),
                    })
                    .collect();
                memos.insert(
                    *dom_id,
                    RetainedA11yDom {
                        generation,
                        origin: origin_bits,
                        edited,
                        host_parent,
                        host_space,
                        exposed: Vec::new(),
                        entries: kept,
                    },
                );
            }
        }
        // A walked dom under a replayed host places its top-level nodes
        // against the host's boxes: the origins and parents the host's last
        // walk found are put back for it (and its host's, and so on up).
        if !replayed_doms.is_empty() {
            let mut put_back: BTreeSet<DomId> = BTreeSet::new();
            for (dom_id, walked) in &plan {
                if walked.is_none() {
                    continue;
                }
                let mut dom = *dom_id;
                // Views nest a handful deep; a host map that loops must not hang.
                for _ in 0..64 {
                    let Some(&(host_dom, _)) = inputs.nested_dom_hosts.get(&dom) else {
                        break;
                    };
                    if replayed_doms.contains(&host_dom) && put_back.insert(host_dom) {
                        if let Some(memo) = memos.get(&host_dom) {
                            for e in &memo.entries {
                                if let Some(origin) = e.origin {
                                    own_origin.insert(e.id, origin);
                                }
                                parent_of_entry.insert(e.id, e.parent);
                            }
                        }
                    }
                    dom = host_dom;
                }
            }
        }

        // Each node is placed in its accessible parent's space: its bounds
        // are its own box (`origin` at 0, 0) and its accesskit `transform`
        // is its offset from the parent, which a consumer composes up the
        // tree. A box that moves changes its own offset and nothing below
        // it, so the frame of an animation that pushes a list down publishes
        // the list's container, not every row of it. With window-space
        // bounds every node under a moving box was a changed node, and the
        // macOS adapter walks each one's ancestors.
        // (`own_origin` and `parent_of_entry` were filled with the entries.)
        // The origin of a node's space: its own box's, else (no box) its
        // parent's - the root window's is the window's top-left.
        let space_origin = |id: Option<A11yNodeId>| -> (f64, f64) {
            let mut current = id;
            let mut steps = 0usize;
            while let Some(node) = current {
                if let Some(origin) = own_origin.get(&node) {
                    return *origin;
                }
                steps += 1;
                if steps > 10_000 {
                    break;
                }
                current = parent_of_entry.get(&node).copied().flatten();
            }
            (0.0, 0.0)
        };

        let mut current_dom: Option<DomId> = None;
        let mut labels: BTreeMap<usize, String> = BTreeMap::new();
        let walked = entries.len();
        let mut replayed = 0usize;
        for (plan_dom, walked_entries) in &plan {
            let Some(walked_entries) = walked_entries else {
                // Replayed: each node as the last walk of its dom left it.
                let kept = memos.get(plan_dom).map_or(&[][..], |memo| memo.entries.as_slice());
                for e in kept {
                    let Some(r) = retained.nodes.get_mut(&e.id) else {
                        continue;
                    };
                    r.seen = pass;
                    replayed += 1;
                    order.push(e.id);
                    match e.parent {
                        Some(parent_id) => {
                            parent_children_map.entry(parent_id).or_default().push(e.id);
                            if e.hosted {
                                mixed_parents.push(parent_id);
                            }
                        }
                        None => root_children.push(e.id),
                    }
                }
                continue;
            };
            for entry in &entries[walked_entries.clone()] {
                let Some(layout_result) = inputs.layout_results.get(&entry.dom_id) else {
                    continue;
                };
                let styled_dom = &layout_result.styled_dom;
                let node_data_slice = styled_dom.node_data.as_ref();
                let node_hierarchy = styled_dom.node_hierarchy.as_ref();
                if current_dom != Some(entry.dom_id) {
                    current_dom = Some(entry.dom_id);
                    labels = label_texts(node_data_slice, node_hierarchy);
                }
                let Some(node_data) = node_data_slice.get(entry.dom_idx) else {
                    continue;
                };
                let (dom_id, dom_idx, a11y_node_id) = (entry.dom_id, entry.dom_idx, entry.id);
                let dom_node_id = NodeId::new(dom_idx);
                let layout_info = entry.layout_info;
                let placement = own_origin.get(&a11y_node_id).map(|origin| {
                    let parent = space_origin(entry.parent);
                    A11yPlacement {
                        bounds: layout_info
                            .and_then(|(hot, _)| {
                                Self::screen_bounds(hot, Some(LogicalPosition::zero()), inputs.hidpi_factor)
                            })
                            .map(|rect| touch_target_bounds(rect, node_data, inputs.hidpi_factor)),
                        offset: (
                            quantize_a11y_offset(origin.0 - parent.0),
                            quantize_a11y_offset(origin.1 - parent.1),
                        ),
                    }
                });
                let scroll_info = inputs.scroll_manager.a11y_scroll_info(dom_id, dom_node_id);
                let text_override = inputs.dirty_text_overrides.get(&(dom_id, dom_node_id));
                let cursor = inputs
                    .cursor_info
                    .filter(|ci| ci.dom_id == dom_id && ci.node_id == dom_node_id);
                let label = labels.get(&dom_idx).map(String::as_str);
                let node_inputs = Self::node_signature(
                    node_data,
                    node_data_slice,
                    node_hierarchy,
                    dom_idx,
                    layout_info.is_some(),
                    placement,
                    scroll_info,
                    text_override,
                    cursor.as_ref(),
                    inputs.language,
                    label,
                );

                order.push(a11y_node_id);
                Self::retain_or_build(
                    retained,
                    pass,
                    a11y_node_id,
                    node_inputs,
                    &mut rebuilt,
                    &mut built,
                    || {
                        Self::build_content(
                            a11y_node_id,
                            node_data,
                            node_data_slice,
                            node_hierarchy,
                            dom_idx,
                            layout_info,
                            placement,
                            scroll_info,
                            text_override,
                            cursor.as_ref(),
                            inputs.hidpi_factor,
                            inputs.translate,
                            label,
                        )
                    },
                );

                match entry.parent {
                    Some(parent_id) => parent_children_map
                        .entry(parent_id)
                        .or_default()
                        .push(a11y_node_id),
                    None => root_children.push(a11y_node_id),
                }
            }
        }
        for parent in mixed_parents {
            if let Some(children) = parent_children_map.get_mut(&parent) {
                children.sort_by_cached_key(|id| Self::reading_key(*id, inputs.nested_dom_hosts));
            }
        }

        // A11Y CONSISTENCY GUARD. accesskit's tree consumer PANICS on a
        // malformed `TreeUpdate` — a focus/child naming no node (tree.rs:75), a
        // node claimed as a child by two parents (:225, a GLOBAL "duplicate
        // child"), or a node reachable from no parent at all (:307). Because the
        // release build is `panic = "abort"`, the `catch_unwind` around
        // `update_if_active` in the macOS shell CANNOT save it: the process
        // aborts. This merges the MAIN window's DOM with EVERY transient-window
        // child DOM into one tree, which is exactly where a dangling/duplicate/
        // orphan reference slips in (a focused node from a DOM that just
        // regenerated, a subtree whose accessible parent wasn't exposed). Enforce
        // the invariants here so a bad tree degrades gracefully — the whole
        // "a11y update aborts the app" bug class cannot recur.
        Self::enforce_child_invariants(
            &order,
            root_id,
            &mut root_children,
            &mut parent_children_map,
        );

        // Third pass: set the children (the root always gets its list), and
        // collect what differs from what was published.
        let mut changed = Vec::new();
        // Each node's parent, for the focus check below; only built when
        // there is a focus to check.
        let mut parent_of: A11yIdMap<A11yNodeId> = A11yIdMap::default();
        for id in &order {
            let children = if *id == root_id {
                Some(core::mem::take(&mut root_children))
            } else {
                parent_children_map.remove(id)
            };
            if inputs.focused_node.is_some() {
                for kid in children.iter().flatten() {
                    parent_of.insert(*kid, *id);
                }
            }
            let Some(r) = retained.nodes.get_mut(id) else {
                continue;
            };
            match rebuilt.remove(id) {
                // Retained: only its child list can have changed.
                None => {
                    if r.children != children {
                        r.children = children;
                        changed.push(*id);
                    }
                }
                Some(published) => {
                    r.children = children;
                    let same = published
                        .is_some_and(|(content, kids)| content == r.content && kids == r.children);
                    if !same {
                        changed.push(*id);
                    }
                }
            }
        }

        // Whatever this pass did not find has left the tree (with its old
        // parent's new child list in `changed`).
        let before = retained.nodes.len();
        retained.nodes.retain(|_, r| r.seen == pass);
        let removed = before - retained.nodes.len();

        // Focus: the focused DOM node (the FocusManager's) if the tree holds
        // it under no hidden ancestor, else the root - accesskit's rule for
        // "no node has the keyboard". A label that does not have the keyboard
        // must not be announced as focused. A focus under a hidden ancestor
        // is one the platform tree cannot reach: the consumer keeps the node,
        // but its parent does not list it, and the VoiceOver cursor is
        // stranded there. Focus MUST name a node in the tree (accesskit
        // tree.rs:75): a `focused_node` from a DOM that regenerated between
        // the focus write and this pass degrades instead of aborting.
        let focus = inputs
            .focused_node
            .and_then(|dom_node_id| {
                let dom_idx = dom_node_id.node.into_crate_internal()?.index();
                let id = Self::encode_a11y_node_id(dom_node_id.dom.inner, dom_idx);
                retained.nodes.contains_key(&id).then_some(id)
            })
            .filter(|id| !Self::has_hidden_ancestor(retained, &parent_of, *id))
            .unwrap_or(root_id);
        let focus_changed = retained.focus != Some(focus);
        retained.focus = Some(focus);
        retained.order = order;
        // What the next pass replays from: each dom kept gets its exposure
        // flags back (a replayed dom's were lent to this pass, a walked
        // dom's were made by it).
        for (dom_id, memo) in &mut memos {
            if let Some(exposed) = exposed_by_dom.remove(dom_id) {
                memo.exposed = exposed;
            }
        }
        retained.doms = memos;

        A11yRebuild {
            changed,
            built,
            removed,
            focus_changed,
            walked,
            replayed,
        }
    }

    /// What a replayed dom's nodes depend on that is not the dom's own and
    /// not checked per dom in [`Self::rebuild_retained`]: the pixel factor
    /// (bounds), the language and whether there are translations (names),
    /// and every scroll node's offset and travel (a node's place under its
    /// scroll frames, its scroll state). A pass that finds another value
    /// than the last one walks every dom.
    fn replay_key(inputs: &A11yTreeInputs<'_>) -> u64 {
        use core::hash::Hash;

        let mut h = azul_core::hash::FastHasher::new();
        inputs.hidpi_factor.to_bits().hash(&mut h);
        inputs.language.hash(&mut h);
        inputs.language_is_rtl.hash(&mut h);
        inputs.translate.is_some().hash(&mut h);
        inputs.scroll_manager.offsets_fingerprint().hash(&mut h);
        for (dom_id, node_id) in inputs.scroll_manager.state_keys() {
            if let Some((offset, max_x, max_y)) =
                inputs.scroll_manager.a11y_scroll_info(dom_id, node_id)
            {
                dom_id.inner.hash(&mut h);
                node_id.index().hash(&mut h);
                offset.x.to_bits().hash(&mut h);
                offset.y.to_bits().hash(&mut h);
                max_x.to_bits().hash(&mut h);
                max_y.to_bits().hash(&mut h);
            }
        }
        Self::finish_signature(&h)
    }

    /// The element the top-level nodes of a virtual view's dom hang off:
    /// the nearest exposed ancestor-or-self of the view that hosts the dom,
    /// in the host's dom - or, when the host's dom has none, of the host's
    /// own host. `None`: the window root.
    fn host_parent(
        dom_id: DomId,
        hosts: &BTreeMap<DomId, (DomId, NodeId)>,
        exposed_by_dom: &BTreeMap<DomId, Vec<bool>>,
        layout_results: &BTreeMap<DomId, DomLayoutResult>,
    ) -> Option<A11yNodeId> {
        let mut dom = dom_id;
        // Views nest a handful deep; a host map that loops must not hang.
        for _ in 0..64 {
            let &(host_dom, host_node) = hosts.get(&dom)?;
            let exposed = exposed_by_dom.get(&host_dom)?;
            let hierarchy = layout_results
                .get(&host_dom)?
                .styled_dom
                .node_hierarchy
                .as_ref();
            let mut current = Some(host_node);
            let mut steps = 0usize;
            while let Some(node) = current {
                if exposed.get(node.index()).copied().unwrap_or(false) {
                    return Some(Self::encode_a11y_node_id(host_dom.inner, node.index()));
                }
                steps += 1;
                if steps > 10_000 {
                    break;
                }
                current = hierarchy
                    .get(node.index())
                    .and_then(NodeHierarchyItem::parent_id);
            }
            dom = host_dom;
        }
        None
    }

    /// Where a node stands in reading order across doms: the node index of
    /// each view its dom is nested in (outermost first), then its own index.
    /// A virtual view's content sorts right after the nodes before its view
    /// and before the nodes after it.
    fn reading_key(id: A11yNodeId, hosts: &BTreeMap<DomId, (DomId, NodeId)>) -> Vec<usize> {
        let (dom, node) = decode_a11y_node_id(id);
        crate::managers::virtual_view::reading_order_key(dom, node.index(), hosts)
    }

    /// Whether an ancestor of `id` is hidden: accesskit leaves a hidden
    /// node's whole subtree out of the platform tree.
    fn has_hidden_ancestor(
        retained: &A11yRetainedTree,
        parent_of: &A11yIdMap<A11yNodeId>,
        id: A11yNodeId,
    ) -> bool {
        let mut current = parent_of.get(&id).copied();
        // A malformed parent map can hold a cycle; no real tree is this deep.
        let mut steps = 0usize;
        while let Some(parent) = current {
            if retained
                .nodes
                .get(&parent)
                .is_some_and(|r| r.content.is_hidden())
            {
                return true;
            }
            steps += 1;
            if steps > 10_000 {
                return false;
            }
            current = parent_of.get(&parent).copied();
        }
        false
    }

    /// Reuse the retained node `id` if its `inputs` are unchanged (marking
    /// it seen), else build it and remember what was published before.
    fn retain_or_build(
        retained: &mut A11yRetainedTree,
        pass: u64,
        id: A11yNodeId,
        inputs: u64,
        rebuilt: &mut A11yIdMap<Option<PublishedContent>>,
        built: &mut usize,
        build: impl FnOnce() -> Node,
    ) {
        match retained.nodes.get_mut(&id) {
            Some(r) if r.inputs == inputs && r.seen != pass => {
                r.seen = pass;
            }
            Some(r) => {
                let content = core::mem::replace(&mut r.content, build());
                let children = r.children.take();
                r.inputs = inputs;
                r.seen = pass;
                *built += 1;
                rebuilt.insert(id, Some((content, children)));
            }
            None => {
                retained.nodes.insert(
                    id,
                    RetainedA11yNode {
                        inputs,
                        seen: pass,
                        content: build(),
                        children: None,
                    },
                );
                *built += 1;
                rebuilt.insert(id, None);
            }
        }
    }

    /// A signature never `0` (`0` = "unknown, build it").
    fn finish_signature(h: &azul_core::hash::FastHasher) -> u64 {
        use core::hash::Hasher;
        h.finish().max(1)
    }

    /// The signature of every input a node's content is built from
    /// (`Self::build_content`): the node's type, attributes, flags,
    /// accessibility info, focusability and activation behaviour, the text
    /// its label / value pass reads (an override, else its direct children's
    /// text), the caret on it, whether it has a box, its placement in its parent
    /// (bounds and offset) and its scroll state. Equal signatures, equal content: the node is not built.
    ///
    /// Hashing is a few hundred nanoseconds per node; building one allocates
    /// its tag, label and property vectors - the ~3 ms of a full rebuild.
    #[allow(clippy::too_many_arguments)]
    fn node_signature(
        node_data: &NodeData,
        node_data_slice: &[NodeData],
        node_hierarchy: &[NodeHierarchyItem],
        dom_idx: usize,
        has_layout: bool,
        placement: Option<A11yPlacement>,
        scroll_info: Option<(LogicalPosition, f32, f32)>,
        text_override: Option<&String>,
        cursor: Option<&CursorA11yInfo>,
        language: &str,
        label: Option<&str>,
    ) -> u64 {
        use core::hash::Hash;

        let mut h = azul_core::hash::FastHasher::new();
        // A declared key reads in the window's language: a switch rebuilds.
        language.hash(&mut h);
        // A label elsewhere in the DOM names the node: its text is content.
        label.hash(&mut h);
        node_data.node_type.hash(&mut h);
        node_data.attributes().as_ref().hash(&mut h);
        node_data.flags.hash(&mut h);
        node_data.accessibility.hash(&mut h);
        node_data.is_focusable().hash(&mut h);
        node_data.has_activation_behavior().hash(&mut h);
        if let Some(text) = text_override {
            1u8.hash(&mut h);
            text.hash(&mut h);
        } else {
            0u8.hash(&mut h);
            let mut child = node_hierarchy
                .get(dom_idx)
                .and_then(|item| item.first_child_id(NodeId::new(dom_idx)));
            while let Some(child_id) = child {
                match node_data_slice.get(child_id.index()).map(|d| &d.node_type) {
                    Some(NodeType::Text(t)) => {
                        1u8.hash(&mut h);
                        t.as_str().hash(&mut h);
                    }
                    Some(_) => 2u8.hash(&mut h),
                    None => 3u8.hash(&mut h),
                }
                child = node_hierarchy
                    .get(child_id.index())
                    .and_then(NodeHierarchyItem::next_sibling_id);
            }
        }
        cursor
            .map(|c| (c.anchor_offset, c.focus_offset))
            .hash(&mut h);
        has_layout.hash(&mut h);
        placement
            .map(|p| {
                let b = p.bounds.map(|r| {
                    [
                        r.x0.to_bits(),
                        r.y0.to_bits(),
                        r.x1.to_bits(),
                        r.y1.to_bits(),
                    ]
                });
                (b, p.offset.0.to_bits(), p.offset.1.to_bits())
            })
            .hash(&mut h);
        scroll_info
            .map(|(o, max_x, max_y)| {
                [
                    o.x.to_bits(),
                    o.y.to_bits(),
                    max_x.to_bits(),
                    max_y.to_bits(),
                ]
            })
            .hash(&mut h);
        Self::finish_signature(&h)
    }

    /// One exposed node's content - everything but its child list: the node
    /// `Self::build_node` makes of its box (or, with no box yet, its role and
    /// text), its scroll surface, and its label / value / caret.
    #[allow(clippy::too_many_arguments, clippy::cast_possible_truncation)]
    fn build_content(
        a11y_node_id: A11yNodeId,
        node_data: &NodeData,
        node_data_slice: &[NodeData],
        node_hierarchy: &[NodeHierarchyItem],
        dom_idx: usize,
        layout_info: Option<(&LayoutNodeHot, Option<LogicalPosition>)>,
        placement: Option<A11yPlacement>,
        scroll_info: Option<(LogicalPosition, f32, f32)>,
        text_override: Option<&String>,
        cursor: Option<&CursorA11yInfo>,
        hidpi_factor: f32,
        translate: Option<A11yTranslate<'_>>,
        label: Option<&str>,
    ) -> Node {
        let a11y_info_ref = node_data.get_accessibility_info();
        let mut declared = Self::declared_strings(node_data, translate, label);
        let mut node = if let Some((layout_node, abs_pos)) = layout_info {
            let mut node = Self::build_node(
                node_data,
                layout_node,
                abs_pos,
                a11y_info_ref,
                hidpi_factor,
            );
            // In its parent's space (`A11yPlacement`): its own box as its
            // bounds, its offset as its transform.
            match placement {
                Some(placement) => {
                    match placement.bounds {
                        Some(bounds) => node.set_bounds(bounds),
                        None => node.clear_bounds(),
                    }
                    if placement.offset != (0.0, 0.0) {
                        let (dx, dy) = placement.offset;
                        node.set_transform(accesskit::Affine::new([1.0, 0.0, 0.0, 1.0, dx, dy]));
                    }
                }
                None => node.clear_bounds(),
            }
            node
        } else {
            // Same rule as `build_node` (which this branch stands in
            // for when the node has no layout yet): only a SPECIFIED
            // role overrides the element's own type.
            let role = match a11y_info_ref {
                Some(info) if accessibility_role_is_specified(&info.role) => {
                    Self::map_role(&info.role)
                }
                _ => Self::node_type_to_role(&node_data.node_type),
            };
            let mut builder = Node::new(role);
            if let NodeType::Text(text) = &node_data.node_type {
                builder.set_label(text.as_str());
            }
            builder
        };

        // MWA-B10: advertise the scroll surface. The INBOUND handler
        // (LayoutWindow::process_accessibility_action) has handled
        // ScrollUp/Down/Left/Right/SetScrollOffset/ScrollIntoView all
        // along — but the tree never declared any scroll action or
        // offset, so screen readers had nothing to invoke.
        if let Some((offset, max_x, max_y)) = scroll_info {
            node.set_scroll_x(f64::from(offset.x));
            node.set_scroll_x_min(0.0);
            node.set_scroll_x_max(f64::from(max_x));
            node.set_scroll_y(f64::from(offset.y));
            node.set_scroll_y_min(0.0);
            node.set_scroll_y_max(f64::from(max_y));
            node.set_clips_children();
            if max_y > 0.0 {
                node.add_action(Action::ScrollUp);
                node.add_action(Action::ScrollDown);
            }
            if max_x > 0.0 {
                node.add_action(Action::ScrollLeft);
                node.add_action(Action::ScrollRight);
            }
            node.add_action(Action::SetScrollOffset);
        }

        // Collect child text and promote to this node's label or value.
        // Only do this when all children are text nodes — if the node has
        // interactive children (links, buttons, inputs), DON'T set a group
        // label, so VoiceOver navigates into the children individually.
        //
        // For edited contenteditable nodes, the text override has the
        // current text (from the relayout path) instead of the stale
        // StyledDom text.
        let (text_content, has_non_text_children) = text_override.map_or_else(
            || {
                let mut text = String::new();
                let mut has_non_text = false;

                let mut child = node_hierarchy
                    .get(dom_idx)
                    .and_then(|item| item.first_child_id(NodeId::new(dom_idx)));
                while let Some(child_id) = child {
                    if let Some(child_data) = node_data_slice.get(child_id.index()) {
                        if let NodeType::Text(t) = &child_data.node_type {
                            if !text.is_empty() {
                                text.push(' ');
                            }
                            text.push_str(t.as_str());
                        } else {
                            has_non_text = true;
                        }
                    }
                    child = node_hierarchy
                        .get(child_id.index())
                        .and_then(NodeHierarchyItem::next_sibling_id);
                }
                (text, has_non_text)
            },
            |override_text| (override_text.clone(), false),
        );

        if !text_content.is_empty() {
            if node_data.is_contenteditable()
                || matches!(node_data.node_type, NodeType::TextArea | NodeType::Input)
            {
                node.set_value(text_content.as_str());
                // Add text editing actions for contenteditable/input nodes
                node.add_action(Action::SetTextSelection);
                node.add_action(Action::ReplaceSelectedText);
                node.add_action(Action::SetValue);

                // If cursor/selection is in this node, expose to screen readers
                if let Some(ci) = cursor {
                    let char_lengths: Vec<u8> =
                        text_content.chars().map(|c| c.len_utf16() as u8).collect();
                    node.set_character_lengths(char_lengths.clone());

                    let byte_to_char_idx = |byte_off: usize| -> usize {
                        text_content
                            .char_indices()
                            .take_while(|(b, _)| *b < byte_off)
                            .count()
                            .min(char_lengths.len())
                    };

                    let anchor_idx = byte_to_char_idx(ci.anchor_offset);
                    let focus_idx = byte_to_char_idx(ci.focus_offset);

                    node.set_text_selection(accesskit::TextSelection {
                        anchor: accesskit::TextPosition {
                            node: a11y_node_id,
                            character_index: anchor_idx,
                        },
                        focus: accesskit::TextPosition {
                            node: a11y_node_id,
                            character_index: focus_idx,
                        },
                    });
                }
            } else if !has_non_text_children && declared.name.is_none() {
                // Only promote text when there are NO interactive children
                // (otherwise VoiceOver reads the label instead of navigating
                // the children) and the node declares no name of its own.
                node.set_label(text_content.as_str());
            }
        }

        // An edited field's text is its value, never its name.
        let edited = node_data.is_contenteditable()
            || matches!(node_data.node_type, NodeType::TextArea | NodeType::Input);
        let named_by_text = matches!(node_data.node_type, NodeType::Text(_))
            || (!edited && !has_non_text_children && !text_content.trim().is_empty());
        declared.resolve_title(named_by_text);
        if let Some(name) = &declared.name {
            node.set_label(name.as_str());
        }
        // The declared description is the whole answer: `build_node` reads
        // the title as a description, which is wrong once it names the node.
        match &declared.description {
            Some(description) => node.set_description(description.as_str()),
            None => node.clear_description(),
        }
        if let Some(value) = declared.value.as_ref().filter(|_| !edited) {
            node.set_value(value.as_str());
        }
        if let Some(placeholder) = &declared.placeholder {
            node.set_placeholder(placeholder.as_str());
        }

        node
    }

    /// What `node_data` declares for assistive technology
    /// ([`DeclaredStrings`]), each key translated with `translate`. The
    /// caller places the title with [`DeclaredStrings::resolve_title`] once
    /// it knows the node's text.
    pub(crate) fn declared_strings(
        node_data: &NodeData,
        translate: Option<A11yTranslate<'_>>,
        label: Option<&str>,
    ) -> DeclaredStrings {
        let text = |s: &AzString| -> String {
            match translate {
                Some(t) if s.is_localizable() => (t.0)(s.as_str(), node_data.fluent_args.as_deref()),
                _ => s.as_str().to_string(),
            }
        };
        let mut out = DeclaredStrings::default();
        if let Some(info) = node_data.get_accessibility_info() {
            out.name = info.accessibility_name.as_option().map(&text);
            out.description = info.description.as_option().map(&text);
            out.value = info.accessibility_value.as_option().map(&text);
        }
        let mut aria_label = None;
        let mut alt = None;
        for attr in node_data.attributes().as_ref() {
            match attr {
                azul_core::dom::AttributeType::AriaLabel(s) => aria_label = Some(text(s)),
                azul_core::dom::AttributeType::Alt(s) => alt = Some(text(s)),
                azul_core::dom::AttributeType::Title(s) => out.title = Some(text(s)),
                azul_core::dom::AttributeType::Placeholder(s) => out.placeholder = Some(text(s)),
                azul_core::dom::AttributeType::Value(s) => out.value = Some(text(s)),
                _ => {}
            }
        }
        out.name = aria_label
            .or(out.name)
            .or(alt)
            .or_else(|| label.map(str::to_string));
        out
    }

    /// A box's bounds as a screen reader draws them: its padding box (the
    /// absolute position offset by padding + border), in physical pixels.
    /// `None` for a box with no position or size, or with a non-finite or
    /// empty rect.
    ///
    /// Not clipped to the window. accesskit decides what a clipping parent
    /// (a scroll container) hides by comparing a child's rect with the
    /// parent's: a child outside it is dropped, except the one next to a
    /// visible sibling, which a screen reader scrolls into view. A rect
    /// clamped to the window made that decision one-sided: a child past the
    /// window edge lost its rect and stayed reachable, a child behind a
    /// toolbar kept its rect and was dropped, so a screen reader could move
    /// down a list but not back up.
    fn screen_bounds(
        layout_node: &LayoutNodeHot,
        abs_pos: Option<LogicalPosition>,
        hidpi_factor: f32,
    ) -> Option<Rect> {
        let (pos, size) = (abs_pos?, layout_node.used_size?);
        let bp = layout_node.box_props.unpack();
        let pad_left = bp.padding.left + bp.border.left;
        let pad_top = bp.padding.top + bp.border.top;
        let pad_right = bp.padding.right + bp.border.right;
        let pad_bottom = bp.padding.bottom + bp.border.bottom;

        let s = f64::from(hidpi_factor);
        let x0 = f64::from(pos.x + pad_left) * s;
        let y0 = f64::from(pos.y + pad_top) * s;
        let x1 = f64::from(pos.x + size.width - pad_right) * s;
        let y1 = f64::from(pos.y + size.height - pad_bottom) * s;

        let finite = x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite();
        (finite && x1 > x0 && y1 > y0).then_some(Rect { x0, y0, x1, y1 })
    }

    /// MWA-B10: outbound twin of `map_accesskit_action` — declares a node's
    /// supported actions in the tree (payload-carrying variants map to their
    /// action KIND; the payload only exists on inbound requests).
    const fn map_action_to_accesskit(action: &AccessibilityAction) -> Action {
        use azul_core::a11y::AccessibilityAction as A;
        match action {
            A::Default => Action::Click,
            A::Focus => Action::Focus,
            A::Blur => Action::Blur,
            A::Collapse => Action::Collapse,
            A::Expand => Action::Expand,
            A::ScrollIntoView => Action::ScrollIntoView,
            A::Increment => Action::Increment,
            A::Decrement => Action::Decrement,
            A::ShowContextMenu => Action::ShowContextMenu,
            A::HideTooltip => Action::HideTooltip,
            A::ShowTooltip => Action::ShowTooltip,
            A::ScrollUp => Action::ScrollUp,
            A::ScrollDown => Action::ScrollDown,
            A::ScrollLeft => Action::ScrollLeft,
            A::ScrollRight => Action::ScrollRight,
            A::ReplaceSelectedText(_) => Action::ReplaceSelectedText,
            A::ScrollToPoint(_) => Action::ScrollToPoint,
            A::SetScrollOffset(_) => Action::SetScrollOffset,
            A::SetTextSelection(_) => Action::SetTextSelection,
            A::SetSequentialFocusNavigationStartingPoint => {
                Action::SetSequentialFocusNavigationStartingPoint
            }
            A::SetValue(_) | A::SetNumericValue(_) => Action::SetValue,
            A::CustomAction(_) => Action::CustomAction,
        }
    }

    /// Builds an accesskit Node from Azul's `NodeData` and layout information.
    #[allow(clippy::cast_sign_loss)] // bounded graphics/coord/font/fixed-point/debug-marker cast
    #[allow(clippy::too_many_lines, clippy::cognitive_complexity)] // large but cohesive:
                                                                   // single-purpose
                                                                   // layout/render/parse routine
                                                                   // (one branch per case)
    fn build_node(
        node_data: &NodeData,
        layout_node: &LayoutNodeHot,
        abs_pos: Option<LogicalPosition>,
        a11y_info: Option<&AccessibilityInfo>,
        hidpi_factor: f32,
    ) -> Node {
        // Set role based on NodeType or AccessibilityInfo. A DECLARED role
        // wins; an `Unknown` one is not a declaration at all — see
        // `accessibility_role_is_specified`, which is why naming a control no
        // longer erases its role.
        let role = if node_data.is_contenteditable() {
            typed_text_input_role(node_data, a11y_info).unwrap_or(Role::MultilineTextInput)
        } else {
            match a11y_info {
                Some(info) if accessibility_role_is_specified(&info.role) => {
                    Self::map_role(&info.role)
                }
                _ => Self::node_type_to_role(&node_data.node_type),
            }
        };

        let mut builder = Node::new(role);

        // Set HTML tag name for screen readers that use it
        let tag = node_data.node_type.get_path().to_string();
        if !tag.is_empty() {
            builder.set_html_tag(tag.as_str());
        }

        // === Label and Value ===
        // Priority: explicit a11y info > DOM attributes > text content
        if let Some(info) = a11y_info {
            if let Some(name) = info.accessibility_name.as_option() {
                builder.set_label(name.as_str());
            }
            if let Some(value) = info.accessibility_value.as_option() {
                builder.set_value(value.as_str());
            }
            if let Some(desc) = info.description.as_option() {
                builder.set_description(desc.as_str());
            }
        }

        // DOM attribute overrides
        if let Some(label) = node_data.get_accessible_label() {
            builder.set_label(label);
        }
        if let Some(value) = node_data.get_accessible_value() {
            builder.set_value(value);
        }
        // Text node: set as label
        if let NodeType::Text(text) = &node_data.node_type {
            builder.set_label(text.as_str());
        }

        // === States from AccessibilityInfo ===
        if let Some(info) = a11y_info {
            // The shortcut that does what the node does, as a menu writes it.
            if let Some(combo) = info.accelerator.as_option() {
                if !combo.keys.as_slice().is_empty() {
                    builder.set_keyboard_shortcut(combo.to_display_string().as_str());
                }
            }
            for state in info.states.as_ref() {
                match state {
                    AccessibilityState::Unavailable => {
                        builder.set_disabled();
                    }
                    AccessibilityState::Readonly => {
                        builder.set_read_only();
                    }
                    // A link that has been followed: the screen reader says "visited".
                    AccessibilityState::Traversed => {
                        builder.set_visited();
                    }
                    AccessibilityState::CheckedTrue => {
                        builder.set_toggled(accesskit::Toggled::True);
                    }
                    AccessibilityState::CheckedFalse => {
                        builder.set_toggled(accesskit::Toggled::False);
                    }
                    // A box that stands for several things of which some are ticked (`aria-checked="mixed"`): the header box of a table.
                    AccessibilityState::CheckedMixed => {
                        builder.set_toggled(accesskit::Toggled::Mixed);
                    }
                    AccessibilityState::Expanded => {
                        builder.set_expanded(true);
                    }
                    AccessibilityState::Collapsed => {
                        builder.set_expanded(false);
                    }
                    AccessibilityState::Focusable => {
                        builder.add_action(Action::Focus);
                    }
                    AccessibilityState::Selected => {
                        builder.set_selected(true);
                    }
                    // Can be selected and is not: `aria-selected="false"`, not the silence of an element that cannot be selected.
                    AccessibilityState::Unselected => {
                        if !info.states.as_ref().contains(&AccessibilityState::Selected) {
                            builder.set_selected(false);
                        }
                    }
                    AccessibilityState::Busy => {
                        builder.set_busy();
                    }
                    AccessibilityState::Offscreen => {
                        builder.set_hidden();
                    }
                    AccessibilityState::SortedAscending => {
                        builder.set_sort_direction(accesskit::SortDirection::Ascending);
                    }
                    AccessibilityState::SortedDescending => {
                        builder.set_sort_direction(accesskit::SortDirection::Descending);
                    }
                    // A grid or a list whose rows can be selected several at a time: the
                    // screen reader says so (`aria-multiselectable`).
                    AccessibilityState::Multiselectable => {
                        builder.set_multiselectable();
                    }
                    _ => {}
                }
            }
        }

        // MWA-B10: declare user-supplied supported actions — the public
        // AccessibilityInfo.supported_actions field was never read, so
        // API-declared actions never reached assistive technology.
        if let Some(info) = a11y_info {
            for action in info.supported_actions.as_ref() {
                builder.add_action(Self::map_action_to_accesskit(action));
            }
        }

        // MWA-B10: every content node can be scrolled into view — the
        // inbound handler implements it; declaring it lets screen readers
        // use it for navigation.
        builder.add_action(Action::ScrollIntoView);

        // === Heading level ===
        match &node_data.node_type {
            NodeType::H1 => {
                builder.set_level(1);
            }
            NodeType::H2 => {
                builder.set_level(2);
            }
            NodeType::H3 => {
                builder.set_level(3);
            }
            NodeType::H4 => {
                builder.set_level(4);
            }
            NodeType::H5 => {
                builder.set_level(5);
            }
            NodeType::H6 => {
                builder.set_level(6);
            }
            _ => {}
        }

        // Wire up HTML attributes to accesskit properties
        for attr in node_data.attributes().as_ref() {
            match attr {
                azul_core::dom::AttributeType::AriaLabel(s) => {
                    builder.set_label(s.as_str());
                }
                azul_core::dom::AttributeType::Title(s) | azul_core::dom::AttributeType::Alt(s) => {
                    builder.set_description(s.as_str());
                }
                azul_core::dom::AttributeType::Placeholder(s) => {
                    builder.set_placeholder(s.as_str());
                }
                azul_core::dom::AttributeType::Value(s) => {
                    builder.set_value(s.as_str());
                }
                azul_core::dom::AttributeType::Disabled => {
                    builder.set_disabled();
                }
                azul_core::dom::AttributeType::Readonly => {
                    builder.set_read_only();
                }
                azul_core::dom::AttributeType::CheckedTrue => {
                    builder.set_toggled(accesskit::Toggled::True);
                }
                azul_core::dom::AttributeType::CheckedFalse => {
                    builder.set_toggled(accesskit::Toggled::False);
                }
                azul_core::dom::AttributeType::Required => {
                    builder.set_required();
                }
                azul_core::dom::AttributeType::Hidden => {
                    builder.set_hidden();
                }
                azul_core::dom::AttributeType::Lang(s) => {
                    builder.set_language(s.as_str());
                }
                azul_core::dom::AttributeType::ColSpan(n) => {
                    builder.set_column_span(*n as usize);
                }
                azul_core::dom::AttributeType::RowSpan(n) => {
                    builder.set_row_span(*n as usize);
                }
                _ => {}
            }
        }

        // Bounds: the padding box in physical pixels (see `screen_bounds`).
        if let Some(bounds) = Self::screen_bounds(layout_node, abs_pos, hidpi_factor) {
            builder.set_bounds(bounds);
        }

        // Add supported actions based on the DOM node's own properties.
        // VoiceOver uses these to determine what the user can do with the element.
        if node_data.is_focusable() || node_data.is_contenteditable() {
            builder.add_action(Action::Focus);
        }
        if node_data.has_activation_behavior() {
            builder.add_action(Action::Click);
        }

        // ARIA relations + live-region from AccessibilityInfo. aria-labelledby /
        // aria-describedby reference another node; encode its id the SAME way the
        // tree walk does (encode_a11y_node_id) so the relation resolves to a real
        // node. is_live_region maps to accesskit's Live property. These were all
        // previously dropped (screen readers got no labelled-by/described-by
        // relations and no live-region announcements).
        if let Some(info) = a11y_info {
            if let azul_core::dom::OptionDomNodeId::Some(target) = info.labelled_by {
                if let Some(id) = Self::a11y_node_id_for(&target) {
                    builder.push_labelled_by(id);
                }
            }
            if let azul_core::dom::OptionDomNodeId::Some(target) = info.described_by {
                if let Some(id) = Self::a11y_node_id_for(&target) {
                    builder.push_described_by(id);
                }
            }
            if info.is_live_region {
                builder.set_live(accesskit::Live::Polite);
            }
            // A cell's place in the WHOLE grid: a virtualised grid renders a
            // window of its rows, so the tree position cannot say it.
            if let azul_css::corety::OptionUsize::Some(row) = info.row_index {
                builder.set_row_index(row);
            }
            if let azul_css::corety::OptionUsize::Some(column) = info.column_index {
                builder.set_column_index(column);
            }
            // A list that builds a window of its rows: the place of an item
            // in the WHOLE list (accesskit counts from 0, aria from 1) and
            // the size of the list on the list.
            if let azul_css::corety::OptionUsize::Some(place) = info.position_in_set {
                builder.set_position_in_set(place.saturating_sub(1));
            }
            if let azul_css::corety::OptionUsize::Some(size) = info.size_of_set {
                builder.set_size_of_set(size);
            }
        }

        // MWA-C-a11y: aria-live="polite|assertive" HTML attribute — arrives
        // as AriaProperty/Custom (no parsing existed; live regions were only
        // reachable through the explicit AccessibilityInfo.is_live_region
        // flag, so HTML-defined live regions never announced).
        for attr in node_data.attributes() {
            let (name, value) = match attr {
                azul_core::dom::AttributeType::AriaProperty(nv)
                | azul_core::dom::AttributeType::Custom(nv) => {
                    (nv.attr_name.as_str(), nv.value.as_str())
                }
                _ => continue,
            };
            if name.eq_ignore_ascii_case("aria-live") {
                match value.to_ascii_lowercase().as_str() {
                    "polite" => builder.set_live(accesskit::Live::Polite),
                    "assertive" => builder.set_live(accesskit::Live::Assertive),
                    _ => builder.set_live(accesskit::Live::Off),
                }
            }
        }

        builder
    }

    /// Encode a `(DomId.inner, node index)` pair into the stable `A11yNodeId` used
    /// throughout the tree (offset by 1 so it never collides with `root_id` 0).
    /// Shared by the tree walk and the aria-labelledby/-describedby relation
    /// mapping, so a relation always resolves to the node the walk emitted.
    const fn encode_a11y_node_id(dom_inner: usize, node_idx: usize) -> A11yNodeId {
        A11yNodeId(((dom_inner as u64) << 32) | ((node_idx as u64) + 1))
    }

    /// Map an aria-labelledby/-describedby target `DomNodeId` to its `A11yNodeId`,
    /// or `None` if the node id can't be resolved.
    fn a11y_node_id_for(target: &DomNodeId) -> Option<A11yNodeId> {
        let idx = target.node.into_crate_internal()?.index();
        Some(Self::encode_a11y_node_id(target.dom.inner, idx))
    }

    /// Maps an HTML `NodeType` to an accesskit `Role`.
    ///
    /// Every role used here must pass accesskit's `common_filter` (i.e. NOT be
    /// `GenericContainer` or `TextRun`) or `VoiceOver` will skip the node entirely.
    /// Use `Group` for structural containers, `Paragraph` for text blocks, `Label`
    /// for inline text, and semantic roles for everything else.
    // Exhaustive NodeType -> accessibility Role mapping table; many node types share
    // a Role, but one-arm-per-NodeType is intentional for readability/maintainability.
    #[allow(clippy::match_same_arms)]
    const fn node_type_to_role(node_type: &NodeType) -> Role {
        match node_type {
            // === Text content ===
            NodeType::Text(_) => Role::Label,
            NodeType::P => Role::Paragraph,
            NodeType::Pre => Role::Code,
            NodeType::BlockQuote => Role::Blockquote,
            NodeType::Code => Role::Code,
            NodeType::Em | NodeType::I => Role::Emphasis,
            NodeType::Strong | NodeType::B => Role::Strong,
            NodeType::Mark => Role::Mark,
            NodeType::Del => Role::ContentDeletion,
            NodeType::Ins => Role::ContentInsertion,
            NodeType::Abbr | NodeType::Acronym => Role::Abbr,
            NodeType::Q => Role::Blockquote,
            NodeType::Time => Role::Time,
            NodeType::Cite | NodeType::Dfn | NodeType::Var | NodeType::Samp | NodeType::Kbd => {
                Role::Label
            }
            NodeType::Small
            | NodeType::Big
            | NodeType::Sub
            | NodeType::Sup
            | NodeType::U
            | NodeType::S => Role::Label,
            NodeType::Ruby => Role::Ruby,
            NodeType::Rt => Role::RubyAnnotation,
            NodeType::Br => Role::LineBreak,
            NodeType::Hr => Role::Splitter,

            // === Structural containers ===
            // Group (not GenericContainer) so VoiceOver can navigate into them
            NodeType::Body => Role::Group,
            NodeType::Div => Role::Group,
            NodeType::Span => Role::Group,
            NodeType::Html => Role::Group,

            // === Semantic sections ===
            NodeType::Article => Role::Article,
            NodeType::Section => Role::Section,
            NodeType::Nav => Role::Navigation,
            NodeType::Main => Role::Main,
            NodeType::Header => Role::Header,
            NodeType::Footer => Role::Footer,
            NodeType::Aside => Role::Complementary,
            NodeType::Address => Role::Group,
            NodeType::Figure => Role::Figure,
            NodeType::FigCaption => Role::FigureCaption,
            NodeType::Details => Role::Details,
            NodeType::Summary => Role::DisclosureTriangle,
            NodeType::Dialog => Role::Dialog,

            // === Headings ===
            NodeType::H1
            | NodeType::H2
            | NodeType::H3
            | NodeType::H4
            | NodeType::H5
            | NodeType::H6 => Role::Heading,

            // === Lists ===
            NodeType::Ul | NodeType::Ol | NodeType::Dir => Role::List,
            NodeType::Li => Role::ListItem,
            NodeType::Dl => Role::DescriptionList,
            NodeType::Dt => Role::Term,
            NodeType::Dd => Role::Definition,
            NodeType::Menu => Role::Menu,
            NodeType::MenuItem => Role::MenuItem,

            // === Tables ===
            NodeType::Table => Role::Table,
            NodeType::Caption => Role::Caption,
            NodeType::THead | NodeType::TBody | NodeType::TFoot => Role::RowGroup,
            NodeType::Tr => Role::Row,
            NodeType::Th => Role::ColumnHeader,
            NodeType::Td => Role::Cell,
            NodeType::ColGroup | NodeType::Col => Role::GenericContainer,

            // === Forms ===
            NodeType::Form => Role::Form,
            NodeType::FieldSet => Role::Group,
            NodeType::Legend => Role::Legend,
            NodeType::Label => Role::Label,
            NodeType::Input => Role::TextInput,
            NodeType::Button => Role::Button,
            NodeType::Select => Role::ComboBox,
            NodeType::OptGroup => Role::Group,
            NodeType::SelectOption => Role::ListBoxOption,
            NodeType::TextArea => Role::MultilineTextInput,
            NodeType::Output => Role::Status,
            NodeType::Progress => Role::ProgressIndicator,
            NodeType::Meter => Role::Meter,
            NodeType::DataList => Role::ListBox,

            // === Links ===
            NodeType::A => Role::Link,

            // === Embedded content ===
            NodeType::Image(_) => Role::Image,
            NodeType::Icon(_) => Role::Image,
            NodeType::Canvas => Role::Canvas,
            NodeType::Audio => Role::Audio,
            NodeType::Video => Role::Video,
            NodeType::Svg => Role::SvgRoot,
            NodeType::Object | NodeType::Embed => Role::EmbeddedObject,
            // The native view exposes the page's own tree; this node is its
            // place in ours.
            NodeType::WebView(_) => Role::WebView,

            // === Everything else: Group (visible to VoiceOver) ===
            _ => Role::Group,
        }
    }

    /// Maps Azul's `AccessibilityRole` to accesskit's Role.
    // Exhaustive AccessibilityRole -> AccessKit Role mapping table (see node_type_to_role).
    #[allow(clippy::match_same_arms)]
    #[allow(clippy::trivially_copy_pass_by_ref)] // <=8B Copy param kept by-ref intentionally (hot
                                                 // pixel/coord path or to avoid churning call sites
                                                 // for a perf-neutral change)
    const fn map_role(role: &AccessibilityRole) -> Role {
        match role {
            AccessibilityRole::TitleBar => Role::TitleBar,
            AccessibilityRole::MenuBar => Role::MenuBar,
            AccessibilityRole::ScrollBar => Role::ScrollBar,
            AccessibilityRole::Grip => Role::Splitter,
            AccessibilityRole::Sound => Role::Audio,
            AccessibilityRole::Cursor => Role::Caret,
            AccessibilityRole::Caret => Role::Caret,
            AccessibilityRole::Alert => Role::Alert,
            AccessibilityRole::Window => Role::Window,
            AccessibilityRole::Client => Role::GenericContainer,
            AccessibilityRole::MenuPopup => Role::Menu,
            AccessibilityRole::MenuItem => Role::MenuItem,
            AccessibilityRole::Tooltip => Role::Tooltip,
            AccessibilityRole::Application => Role::Application,
            AccessibilityRole::Document => Role::Document,
            AccessibilityRole::Pane => Role::Pane,
            AccessibilityRole::Chart => Role::Figure,
            AccessibilityRole::Dialog => Role::Dialog,
            AccessibilityRole::Border => Role::GenericContainer,
            AccessibilityRole::Grouping => Role::Group,
            AccessibilityRole::Separator => Role::GenericContainer,
            AccessibilityRole::Toolbar => Role::Toolbar,
            AccessibilityRole::StatusBar => Role::Status,
            AccessibilityRole::Table => Role::Table,
            AccessibilityRole::ColumnHeader => Role::ColumnHeader,
            AccessibilityRole::RowHeader => Role::RowHeader,
            AccessibilityRole::Column => Role::GenericContainer, // No Column in accesskit 0.17
            AccessibilityRole::Row => Role::Row,
            AccessibilityRole::Cell => Role::Cell,
            AccessibilityRole::Link => Role::Link,
            AccessibilityRole::HelpBalloon => Role::Tooltip,
            AccessibilityRole::Character => Role::GenericContainer,
            AccessibilityRole::List => Role::List,
            AccessibilityRole::ListItem => Role::ListItem,
            AccessibilityRole::Outline => Role::Tree,
            AccessibilityRole::OutlineItem => Role::TreeItem,
            AccessibilityRole::PageTab => Role::Tab,
            AccessibilityRole::PropertyPage => Role::TabPanel,
            AccessibilityRole::Indicator => Role::Meter,
            AccessibilityRole::Graphic => Role::Image,
            // StaticText -> Label in accesskit 0.17
            AccessibilityRole::StaticText => Role::Label,
            AccessibilityRole::Text => Role::TextInput,
            AccessibilityRole::PushButton => Role::Button,
            AccessibilityRole::CheckButton => Role::CheckBox,
            AccessibilityRole::RadioButton => Role::RadioButton,
            AccessibilityRole::ComboBox => Role::ComboBox,
            AccessibilityRole::DropList => Role::ListBox,
            AccessibilityRole::ProgressBar => Role::ProgressIndicator,
            AccessibilityRole::Dial => Role::Meter,
            AccessibilityRole::HotkeyField => Role::TextInput,
            AccessibilityRole::Slider => Role::Slider,
            AccessibilityRole::SpinButton => Role::SpinButton,
            AccessibilityRole::Diagram => Role::Figure,
            AccessibilityRole::Animation => Role::GenericContainer,
            AccessibilityRole::Equation => Role::Math,
            AccessibilityRole::ButtonDropdown => Role::Button,
            // No MenuButton in accesskit 0.17
            AccessibilityRole::ButtonMenu => Role::Button,
            AccessibilityRole::ButtonDropdownGrid => Role::Button,
            AccessibilityRole::Whitespace => Role::GenericContainer,
            AccessibilityRole::PageTabList => Role::TabList,
            AccessibilityRole::Clock => Role::Timer,
            AccessibilityRole::SplitButton => Role::Button,
            AccessibilityRole::IpAddress => Role::TextInput,
            AccessibilityRole::Unknown => Role::Unknown,
            AccessibilityRole::Nothing => Role::GenericContainer,
            AccessibilityRole::Grid => Role::Grid,
            AccessibilityRole::GridCell => Role::GridCell,
            AccessibilityRole::Switch => Role::Switch,
        }
    }
}

/// Decodes an `A11yNodeId` back into its `(DomId, NodeId)` components.
///
/// The `A11yNodeId` encodes both values in a single u64:
/// - Upper 32 bits: `DomId` (which DOM tree the node belongs to)
/// - Lower 32 bits: `NodeId + 1` (index within that DOM tree, offset by 1 to avoid colliding with
///   the accesskit root node id, matching the encoding in `update_tree`)
#[cfg(feature = "a11y")]
#[must_use]
pub const fn decode_a11y_node_id(a11y_node_id: A11yNodeId) -> (DomId, NodeId) {
    let raw = a11y_node_id.0;
    let dom_id = DomId {
        inner: (raw >> 32) as usize,
    };
    let node_id = NodeId::new(((raw & 0xFFFF_FFFF).wrapping_sub(1)) as usize);
    (dom_id, node_id)
}

/// Maps an accesskit `ActionRequest` to an Azul `AccessibilityAction`.
///
/// Returns `None` if the action requires data that was not provided or is invalid.
#[cfg(feature = "a11y")]
#[allow(clippy::cast_possible_truncation)] // bounded graphics/coord/font/fixed-point/debug-marker cast
#[must_use]
pub fn map_accesskit_action(request: ActionRequest) -> Option<AccessibilityAction> {
    use azul_css::{props::basic::FloatValue, AzString};

    let action = match request.action {
        Action::Click => AccessibilityAction::Default,
        Action::Focus => AccessibilityAction::Focus,
        Action::Blur => AccessibilityAction::Blur,
        Action::Collapse => AccessibilityAction::Collapse,
        Action::Expand => AccessibilityAction::Expand,
        Action::ScrollIntoView => AccessibilityAction::ScrollIntoView,
        Action::Increment => AccessibilityAction::Increment,
        Action::Decrement => AccessibilityAction::Decrement,
        Action::ShowContextMenu => AccessibilityAction::ShowContextMenu,
        Action::HideTooltip => AccessibilityAction::HideTooltip,
        Action::ShowTooltip => AccessibilityAction::ShowTooltip,
        Action::ScrollUp => AccessibilityAction::ScrollUp,
        Action::ScrollDown => AccessibilityAction::ScrollDown,
        Action::ScrollLeft => AccessibilityAction::ScrollLeft,
        Action::ScrollRight => AccessibilityAction::ScrollRight,
        Action::SetSequentialFocusNavigationStartingPoint => {
            AccessibilityAction::SetSequentialFocusNavigationStartingPoint
        }
        Action::ReplaceSelectedText => {
            let accesskit::ActionData::Value(value) = request.data? else {
                return None;
            };
            AccessibilityAction::ReplaceSelectedText(AzString::from(value.as_ref()))
        }
        Action::ScrollToPoint => {
            let accesskit::ActionData::ScrollToPoint(point) = request.data? else {
                return None;
            };
            AccessibilityAction::ScrollToPoint(LogicalPosition {
                x: point.x as f32,
                y: point.y as f32,
            })
        }
        Action::SetScrollOffset => {
            let accesskit::ActionData::SetScrollOffset(point) = request.data? else {
                return None;
            };
            AccessibilityAction::SetScrollOffset(LogicalPosition {
                x: point.x as f32,
                y: point.y as f32,
            })
        }
        Action::SetTextSelection => {
            let accesskit::ActionData::SetTextSelection(selection) = request.data? else {
                return None;
            };
            AccessibilityAction::SetTextSelection(TextSelectionStartEnd {
                selection_start: selection.anchor.character_index,
                selection_end: selection.focus.character_index,
            })
        }
        Action::SetValue => match request.data? {
            accesskit::ActionData::Value(value) => {
                AccessibilityAction::SetValue(AzString::from(value.as_ref()))
            }
            accesskit::ActionData::NumericValue(value) => {
                AccessibilityAction::SetNumericValue(FloatValue::new(value as f32))
            }
            _ => return None,
        },
        Action::CustomAction => {
            let accesskit::ActionData::CustomAction(id) = request.data? else {
                return None;
            };
            AccessibilityAction::CustomAction(id)
        }
    };

    Some(action)
}

/// Stub implementation when accessibility feature is disabled.
#[cfg(not(feature = "a11y"))]
#[derive(Debug)]
pub struct A11yManager {
    _private: (),
}

#[cfg(not(feature = "a11y"))]
impl A11yManager {
    /// Creates a new stub `A11yManager` (no-op when accessibility is disabled).
    pub fn new() -> Self {
        Self { _private: () }
    }
}

#[cfg(all(test, feature = "a11y"))]
mod a11y_relation_tests {
    use accesskit::NodeId as A11yNodeId;

    use super::A11yManager;

    /// The a11y node-id encoding must stay in lockstep with the tree walk:
    /// `(dom.inner << 32) | (idx + 1)`. `labelled_by/described_by` relations encode
    /// their targets the same way, so any drift here would point a relation at
    /// the wrong (or a nonexistent) node.
    #[test]
    fn a11y_node_id_encoding_is_stable_and_offset() {
        assert_eq!(A11yManager::encode_a11y_node_id(0, 0), A11yNodeId(1));
        assert_eq!(A11yManager::encode_a11y_node_id(0, 5), A11yNodeId(6));
        assert_eq!(
            A11yManager::encode_a11y_node_id(2, 3),
            A11yNodeId((2u64 << 32) | 4)
        );
        // Never collides with the root window node (id 0).
        assert_ne!(A11yManager::encode_a11y_node_id(0, 0), A11yNodeId(0));
    }
}

#[cfg(all(test, feature = "a11y"))]
#[allow(clippy::float_cmp, clippy::too_many_lines)]
mod autotest_generated {
    use std::collections::BTreeMap;

    use accesskit::{ActionData, Live, Point, TextPosition, TextSelection, Toggled, TreeId};
    use azul_core::{
        dom::{AttributeNameValue, AttributeType, FormattingContext, OptionDomNodeId},
        styled_dom::NodeHierarchyItemId,
        window::OptionVirtualKeyCodeCombo,
    };
    use azul_css::{css::BoxOrStatic, props::basic::FloatValue, OptionString};

    use super::*;
    use crate::{managers::scroll_state::ScrollManager, solver3::geometry::PackedBoxProps};

    // ---------------------------------------------------------------------
    // fixtures
    // ---------------------------------------------------------------------

    /// A `LayoutNodeHot` with the given used size and packed box props.
    /// `PackedBoxProps` edges are `[top, right, bottom, left]` in tenths of a pixel.
    fn hot(used_size: Option<LogicalSize>, padding: [i16; 4], border: [i16; 4]) -> LayoutNodeHot {
        LayoutNodeHot {
            box_props: PackedBoxProps {
                padding,
                border,
                ..PackedBoxProps::default()
            },
            dom_node_id: Some(NodeId::new(0)),
            used_size,
            formatting_context: FormattingContext::Block {
                establishes_new_context: false,
            },
            parent: None,
        }
    }

    fn plain_hot() -> LayoutNodeHot {
        hot(Some(LogicalSize::new(100.0, 50.0)), [0; 4], [0; 4])
    }

    fn info(role: AccessibilityRole) -> AccessibilityInfo {
        AccessibilityInfo {
            accessibility_name: OptionString::None,
            accessibility_value: OptionString::None,
            description: OptionString::None,
            accelerator: OptionVirtualKeyCodeCombo::None,
            states: Vec::<AccessibilityState>::new().into(),
            supported_actions: Vec::<AccessibilityAction>::new().into(),
            labelled_by: OptionDomNodeId::None,
            described_by: OptionDomNodeId::None,
            row_index: azul_css::corety::OptionUsize::None,
            column_index: azul_css::corety::OptionUsize::None,
            position_in_set: azul_css::corety::OptionUsize::None,
            size_of_set: azul_css::corety::OptionUsize::None,
            role,
            is_live_region: false,
        }
    }

    fn dom_node(dom: usize, idx: usize) -> DomNodeId {
        DomNodeId {
            dom: DomId { inner: dom },
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(idx))),
        }
    }

    fn text_node(s: &str) -> NodeData {
        NodeData::create_node(NodeType::Text(BoxOrStatic::heap(AzString::from(s))))
    }

    fn request(action: Action, data: Option<ActionData>) -> ActionRequest {
        ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: A11yNodeId(1),
            data,
        }
    }

    /// A `DomLayoutResult` carrying a real `StyledDom` but an EMPTY layout
    /// tree. `update_tree`'s tree SHAPE — who is whose child, what is
    /// reachable, where focus lands — is a pure function of `node_data` +
    /// `node_hierarchy`; the layout tree only supplies bounds. So this is
    /// enough to reproduce exactly the tree a real window publishes, with no
    /// solver pass and no fonts.
    pub(super) fn layout_result_of(
        styled_dom: azul_core::styled_dom::StyledDom,
    ) -> DomLayoutResult {
        use std::{collections::HashMap, sync::Arc};

        use azul_core::geom::LogicalRect;

        use crate::solver3::{display_list::DisplayList, layout_tree::LayoutTree};

        DomLayoutResult {
            styled_dom,
            layout_tree: LayoutTree {
                nodes: Vec::new(),
                warm: Vec::new(),
                cold: Vec::new(),
                root: 0,
                dom_to_layout: Default::default(),
                children_arena: Vec::new(),
                children_offsets: Vec::new(),
                subtree_needs_intrinsic: Vec::new(),
            }.into(),
            calculated_positions: Vec::new(),
            viewport: LogicalRect::zero(),
            display_list: Arc::new(DisplayList::default()),
            scroll_ids: HashMap::new(),
            scroll_id_to_node_id: HashMap::new(),
        }
    }

    /// `update_tree` over a set of real DOMs, one per `DomId`, in id order.
    fn update_over_doms(doms: Vec<azul_core::dom::Dom>) -> TreeUpdate {
        use azul_core::styled_dom::StyledDom;

        let mut layout_results = BTreeMap::new();
        for (i, dom) in doms.into_iter().enumerate() {
            layout_results.insert(
                DomId { inner: i },
                layout_result_of(StyledDom::create_from_dom(dom)),
            );
        }
        let scroll_manager = ScrollManager::new();
        let overrides = BTreeMap::new();
        A11yManager::update_tree(
            A11yNodeId(0),
            &layout_results,
            &scroll_manager,
            &AzString::from("Azul Widget Showcase"),
            LogicalSize::new(1000.0, 700.0),
            None,
            1.0,
            &overrides,
            None,
            "",
            false,
        )
    }

    /// `update_tree` with no DOMs at all — the smallest legal input.
    fn empty_update(
        window_size: LogicalSize,
        focused_node: Option<DomNodeId>,
        hidpi_factor: f32,
        title: &str,
    ) -> TreeUpdate {
        let layout_results = BTreeMap::new();
        let scroll_manager = ScrollManager::new();
        let overrides = BTreeMap::new();
        A11yManager::update_tree(
            A11yNodeId(0),
            &layout_results,
            &scroll_manager,
            &AzString::from(title),
            window_size,
            focused_node,
            hidpi_factor,
            &overrides,
            None,
            "",
            false,
        )
    }

    // ---------------------------------------------------------------------
    // A11yManager::new / Default (constructor)
    // ---------------------------------------------------------------------

    #[test]
    fn new_starts_with_root_zero_and_uninitialized_tree() {
        let manager = A11yManager::new();
        assert_eq!(manager.root_id, A11yNodeId(0));
        assert!(manager.tree.is_none());
        assert!(manager.last_tree_update.is_none());
        assert!(
            !manager.tree_initialized,
            "a fresh manager must force a full first TreeUpdate"
        );
    }

    #[test]
    fn default_matches_new() {
        let a = A11yManager::new();
        let b = A11yManager::default();
        assert_eq!(a.root_id, b.root_id);
        assert_eq!(a.tree_initialized, b.tree_initialized);
        assert!(b.tree.is_none() && b.last_tree_update.is_none());
    }

    // ---------------------------------------------------------------------
    // encode_a11y_node_id / decode_a11y_node_id (numeric + round-trip)
    // ---------------------------------------------------------------------

    #[test]
    fn encode_decode_round_trips_over_the_representable_domain() {
        // node_idx must stay < u32::MAX so `idx + 1` cannot carry out of the
        // low 32 bits; dom_inner must stay <= u32::MAX so it cannot shift out.
        let cases: [(usize, usize); 7] = [
            (0, 0),
            (0, 1),
            (1, 0),
            (2, 3),
            (0, u32::MAX as usize - 1),
            (u32::MAX as usize, 0),
            (u32::MAX as usize, u32::MAX as usize - 1),
        ];
        for (dom, idx) in cases {
            let encoded = A11yManager::encode_a11y_node_id(dom, idx);
            let (decoded_dom, decoded_node) = decode_a11y_node_id(encoded);
            assert_eq!(decoded_dom.inner, dom, "dom round-trip for ({dom}, {idx})");
            assert_eq!(
                decoded_node.index(),
                idx,
                "idx round-trip for ({dom}, {idx})"
            );
        }
    }

    #[test]
    fn encoded_ids_never_collide_with_the_root_window_id() {
        // root_id is 0; the +1 offset is the only thing keeping node 0 of dom 0
        // from being mistaken for the window itself.
        for (dom, idx) in [(0usize, 0usize), (0, 1), (5, 0), (u32::MAX as usize, 0)] {
            assert_ne!(
                A11yManager::encode_a11y_node_id(dom, idx),
                A11yNodeId(0),
                "({dom}, {idx}) must not encode to the root id"
            );
        }
    }

    #[test]
    fn encode_is_injective_for_neighbouring_ids() {
        let a = A11yManager::encode_a11y_node_id(0, 1);
        let b = A11yManager::encode_a11y_node_id(1, 0);
        let c = A11yManager::encode_a11y_node_id(0, 2);
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert_ne!(b, c);
    }

    /// Characterisation of a known-lossy boundary: `idx + 1` carries out of the
    /// low 32 bits at `idx == u32::MAX`, silently incrementing the DomId field.
    /// Not reachable with real DOMs (a 4-billion-node tree), but pinned so the
    /// encoding contract can't drift unnoticed. Does not panic.
    #[test]
    fn encode_node_idx_at_u32_max_carries_into_the_dom_field() {
        let encoded = A11yManager::encode_a11y_node_id(0, u32::MAX as usize);
        assert_eq!(encoded, A11yNodeId(1u64 << 32));
        let (dom, node) = decode_a11y_node_id(encoded);
        assert_eq!(dom.inner, 1, "dom 0 aliases onto dom 1 at the carry");
        assert_eq!(node.index(), usize::MAX);
        // Still never collides with the root window node.
        assert_ne!(encoded, A11yNodeId(0));
    }

    /// Decoding the root id itself is nonsense (root is not a DOM node), but it
    /// must not panic: the `wrapping_sub(1)` yields the usize::MAX sentinel.
    #[test]
    fn decode_of_root_id_wraps_instead_of_panicking() {
        let (dom, node) = decode_a11y_node_id(A11yNodeId(0));
        assert_eq!(dom.inner, 0);
        assert_eq!(node.index(), usize::MAX);
    }

    #[test]
    fn decode_of_u64_max_does_not_panic() {
        let (dom, node) = decode_a11y_node_id(A11yNodeId(u64::MAX));
        assert_eq!(dom.inner, u32::MAX as usize);
        assert_eq!(node.index(), u32::MAX as usize - 1);
    }

    // ---------------------------------------------------------------------
    // a11y_node_id_for
    // ---------------------------------------------------------------------

    #[test]
    fn a11y_node_id_for_resolves_to_the_same_id_the_tree_walk_emits() {
        let target = dom_node(2, 3);
        assert_eq!(
            A11yManager::a11y_node_id_for(&target),
            Some(A11yManager::encode_a11y_node_id(2, 3)),
            "a relation must resolve to the node the walk emitted"
        );
    }

    #[test]
    fn a11y_node_id_for_returns_none_for_the_none_sentinel() {
        let target = DomNodeId {
            dom: DomId { inner: 0 },
            node: NodeHierarchyItemId::NONE,
        };
        assert_eq!(A11yManager::a11y_node_id_for(&target), None);
    }

    #[test]
    fn a11y_node_id_for_handles_extreme_dom_ids_without_panicking() {
        let target = dom_node(u32::MAX as usize, 0);
        assert_eq!(
            A11yManager::a11y_node_id_for(&target),
            Some(A11yNodeId((u32::MAX as u64) << 32 | 1))
        );
    }

    // ---------------------------------------------------------------------
    // node_type_to_role
    // ---------------------------------------------------------------------

    #[test]
    fn node_type_to_role_maps_the_documented_roles() {
        let cases: [(NodeType, Role); 18] = [
            (
                NodeType::Text(BoxOrStatic::heap(AzString::from("x"))),
                Role::Label,
            ),
            (NodeType::P, Role::Paragraph),
            (NodeType::Div, Role::Group),
            (NodeType::Body, Role::Group),
            (NodeType::A, Role::Link),
            (NodeType::Button, Role::Button),
            (NodeType::H1, Role::Heading),
            (NodeType::H6, Role::Heading),
            (NodeType::Input, Role::TextInput),
            (NodeType::TextArea, Role::MultilineTextInput),
            (NodeType::Table, Role::Table),
            (NodeType::Tr, Role::Row),
            (NodeType::Td, Role::Cell),
            (NodeType::Th, Role::ColumnHeader),
            (NodeType::Ul, Role::List),
            (NodeType::Li, Role::ListItem),
            (NodeType::Br, Role::LineBreak),
            (NodeType::Hr, Role::Splitter),
        ];
        for (node_type, expected) in cases {
            assert_eq!(
                A11yManager::node_type_to_role(&node_type),
                expected,
                "{node_type:?}"
            );
        }
    }

    #[test]
    fn node_type_to_role_falls_back_to_group_for_unmapped_types() {
        // The `_ => Role::Group` arm: metadata types that never reach the tree
        // must still produce a VoiceOver-visible role rather than a filtered one.
        for node_type in [
            NodeType::Script,
            NodeType::Style,
            NodeType::Meta,
            NodeType::Head,
        ] {
            assert_eq!(A11yManager::node_type_to_role(&node_type), Role::Group);
        }
    }

    /// The doc contract: no role emitted here may be filtered out by accesskit's
    /// `common_filter` (`GenericContainer` / `TextRun`), or VoiceOver skips the
    /// node. `Col`/`ColGroup` are the sole exceptions — see the test below.
    #[test]
    fn node_type_to_role_never_emits_a_voiceover_filtered_role() {
        let node_types = [
            NodeType::Text(BoxOrStatic::heap(AzString::from("x"))),
            NodeType::P,
            NodeType::Pre,
            NodeType::BlockQuote,
            NodeType::Code,
            NodeType::Em,
            NodeType::Strong,
            NodeType::Mark,
            NodeType::Del,
            NodeType::Ins,
            NodeType::Abbr,
            NodeType::Q,
            NodeType::Time,
            NodeType::Ruby,
            NodeType::Rt,
            NodeType::Br,
            NodeType::Hr,
            NodeType::Body,
            NodeType::Div,
            NodeType::Span,
            NodeType::Html,
            NodeType::Article,
            NodeType::Section,
            NodeType::Nav,
            NodeType::Main,
            NodeType::Header,
            NodeType::Footer,
            NodeType::Aside,
            NodeType::Figure,
            NodeType::FigCaption,
            NodeType::Details,
            NodeType::Summary,
            NodeType::Dialog,
            NodeType::H1,
            NodeType::H2,
            NodeType::H3,
            NodeType::H4,
            NodeType::H5,
            NodeType::H6,
            NodeType::Ul,
            NodeType::Ol,
            NodeType::Li,
            NodeType::Dl,
            NodeType::Dt,
            NodeType::Dd,
            NodeType::Menu,
            NodeType::MenuItem,
            NodeType::Table,
            NodeType::Caption,
            NodeType::THead,
            NodeType::TBody,
            NodeType::TFoot,
            NodeType::Tr,
            NodeType::Th,
            NodeType::Td,
            NodeType::Form,
            NodeType::FieldSet,
            NodeType::Legend,
            NodeType::Label,
            NodeType::Input,
            NodeType::Button,
            NodeType::Select,
            NodeType::SelectOption,
            NodeType::TextArea,
            NodeType::Output,
            NodeType::Progress,
            NodeType::Meter,
            NodeType::DataList,
            NodeType::A,
            NodeType::Canvas,
            NodeType::Audio,
            NodeType::Video,
            NodeType::Svg,
            NodeType::Object,
            NodeType::Embed,
            NodeType::Script,
        ];
        for node_type in node_types {
            let role = A11yManager::node_type_to_role(&node_type);
            assert!(
                role != Role::GenericContainer && role != Role::TextRun,
                "{node_type:?} -> {role:?} would be skipped by VoiceOver's common_filter"
            );
        }
    }

    /// `Col`/`ColGroup` do map to the filtered `GenericContainer` role, against the
    /// function's own doc comment. Harmless today only because `update_tree` drops
    /// both node types before they can reach the tree — pinned so that stays true.
    #[test]
    fn col_and_colgroup_map_to_the_filtered_generic_container_role() {
        assert_eq!(
            A11yManager::node_type_to_role(&NodeType::Col),
            Role::GenericContainer
        );
        assert_eq!(
            A11yManager::node_type_to_role(&NodeType::ColGroup),
            Role::GenericContainer
        );
    }

    // ---------------------------------------------------------------------
    // map_role
    // ---------------------------------------------------------------------

    #[test]
    fn map_role_is_total_and_matches_the_documented_table() {
        let cases: [(AccessibilityRole, Role); 68] = [
            (AccessibilityRole::TitleBar, Role::TitleBar),
            (AccessibilityRole::MenuBar, Role::MenuBar),
            (AccessibilityRole::ScrollBar, Role::ScrollBar),
            (AccessibilityRole::Grip, Role::Splitter),
            (AccessibilityRole::Sound, Role::Audio),
            (AccessibilityRole::Cursor, Role::Caret),
            (AccessibilityRole::Caret, Role::Caret),
            (AccessibilityRole::Alert, Role::Alert),
            (AccessibilityRole::Window, Role::Window),
            (AccessibilityRole::Client, Role::GenericContainer),
            (AccessibilityRole::MenuPopup, Role::Menu),
            (AccessibilityRole::MenuItem, Role::MenuItem),
            (AccessibilityRole::Tooltip, Role::Tooltip),
            (AccessibilityRole::Application, Role::Application),
            (AccessibilityRole::Document, Role::Document),
            (AccessibilityRole::Pane, Role::Pane),
            (AccessibilityRole::Chart, Role::Figure),
            (AccessibilityRole::Dialog, Role::Dialog),
            (AccessibilityRole::Border, Role::GenericContainer),
            (AccessibilityRole::Grouping, Role::Group),
            (AccessibilityRole::Separator, Role::GenericContainer),
            (AccessibilityRole::Toolbar, Role::Toolbar),
            (AccessibilityRole::StatusBar, Role::Status),
            (AccessibilityRole::Table, Role::Table),
            (AccessibilityRole::ColumnHeader, Role::ColumnHeader),
            (AccessibilityRole::RowHeader, Role::RowHeader),
            (AccessibilityRole::Column, Role::GenericContainer),
            (AccessibilityRole::Row, Role::Row),
            (AccessibilityRole::Cell, Role::Cell),
            (AccessibilityRole::Link, Role::Link),
            (AccessibilityRole::HelpBalloon, Role::Tooltip),
            (AccessibilityRole::Character, Role::GenericContainer),
            (AccessibilityRole::List, Role::List),
            (AccessibilityRole::ListItem, Role::ListItem),
            (AccessibilityRole::Outline, Role::Tree),
            (AccessibilityRole::OutlineItem, Role::TreeItem),
            (AccessibilityRole::PageTab, Role::Tab),
            (AccessibilityRole::PropertyPage, Role::TabPanel),
            (AccessibilityRole::Indicator, Role::Meter),
            (AccessibilityRole::Graphic, Role::Image),
            (AccessibilityRole::StaticText, Role::Label),
            (AccessibilityRole::Text, Role::TextInput),
            (AccessibilityRole::PushButton, Role::Button),
            (AccessibilityRole::CheckButton, Role::CheckBox),
            (AccessibilityRole::RadioButton, Role::RadioButton),
            (AccessibilityRole::ComboBox, Role::ComboBox),
            (AccessibilityRole::DropList, Role::ListBox),
            (AccessibilityRole::ProgressBar, Role::ProgressIndicator),
            (AccessibilityRole::Dial, Role::Meter),
            (AccessibilityRole::HotkeyField, Role::TextInput),
            (AccessibilityRole::Slider, Role::Slider),
            (AccessibilityRole::SpinButton, Role::SpinButton),
            (AccessibilityRole::Diagram, Role::Figure),
            (AccessibilityRole::Animation, Role::GenericContainer),
            (AccessibilityRole::Equation, Role::Math),
            (AccessibilityRole::ButtonDropdown, Role::Button),
            (AccessibilityRole::ButtonMenu, Role::Button),
            (AccessibilityRole::ButtonDropdownGrid, Role::Button),
            (AccessibilityRole::Whitespace, Role::GenericContainer),
            (AccessibilityRole::PageTabList, Role::TabList),
            (AccessibilityRole::Clock, Role::Timer),
            (AccessibilityRole::SplitButton, Role::Button),
            (AccessibilityRole::IpAddress, Role::TextInput),
            (AccessibilityRole::Unknown, Role::Unknown),
            (AccessibilityRole::Nothing, Role::GenericContainer),
            (AccessibilityRole::Grid, Role::Grid),
            (AccessibilityRole::GridCell, Role::GridCell),
            (AccessibilityRole::Switch, Role::Switch),
        ];
        for (role, expected) in cases {
            assert_eq!(A11yManager::map_role(&role), expected, "{role:?}");
        }
    }

    // ---------------------------------------------------------------------
    // map_action_to_accesskit / map_accesskit_action (round-trip)
    // ---------------------------------------------------------------------

    /// Every payload-free action must survive outbound -> inbound unchanged:
    /// the tree declares `map_action_to_accesskit(a)`, the screen reader sends
    /// that action back, and `map_accesskit_action` must hand back exactly `a`.
    #[test]
    fn payload_free_actions_round_trip_through_accesskit() {
        let actions = [
            AccessibilityAction::Default,
            AccessibilityAction::Focus,
            AccessibilityAction::Blur,
            AccessibilityAction::Collapse,
            AccessibilityAction::Expand,
            AccessibilityAction::ScrollIntoView,
            AccessibilityAction::Increment,
            AccessibilityAction::Decrement,
            AccessibilityAction::ShowContextMenu,
            AccessibilityAction::HideTooltip,
            AccessibilityAction::ShowTooltip,
            AccessibilityAction::ScrollUp,
            AccessibilityAction::ScrollDown,
            AccessibilityAction::ScrollLeft,
            AccessibilityAction::ScrollRight,
            AccessibilityAction::SetSequentialFocusNavigationStartingPoint,
        ];
        for action in actions {
            let outbound = A11yManager::map_action_to_accesskit(&action);
            let inbound = map_accesskit_action(request(outbound, None));
            assert_eq!(
                inbound,
                Some(action.clone()),
                "{action:?} did not survive the outbound/inbound round-trip"
            );
        }
    }

    #[test]
    fn payload_carrying_actions_map_to_their_action_kind() {
        let cases = [
            (
                AccessibilityAction::ReplaceSelectedText(AzString::from("x")),
                Action::ReplaceSelectedText,
            ),
            (
                AccessibilityAction::ScrollToPoint(LogicalPosition::new(f32::NAN, 0.0)),
                Action::ScrollToPoint,
            ),
            (
                AccessibilityAction::SetScrollOffset(LogicalPosition::new(-1.0, f32::INFINITY)),
                Action::SetScrollOffset,
            ),
            (
                AccessibilityAction::SetTextSelection(TextSelectionStartEnd {
                    selection_start: usize::MAX,
                    selection_end: 0,
                }),
                Action::SetTextSelection,
            ),
            (
                AccessibilityAction::SetValue(AzString::from("")),
                Action::SetValue,
            ),
            (
                AccessibilityAction::SetNumericValue(FloatValue::new(f32::NAN)),
                Action::SetValue,
            ),
            (
                AccessibilityAction::CustomAction(i32::MIN),
                Action::CustomAction,
            ),
        ];
        for (action, expected) in cases {
            assert_eq!(
                A11yManager::map_action_to_accesskit(&action),
                expected,
                "{action:?}"
            );
        }
    }

    #[test]
    fn data_requiring_actions_return_none_when_data_is_missing() {
        for action in [
            Action::ReplaceSelectedText,
            Action::ScrollToPoint,
            Action::SetScrollOffset,
            Action::SetTextSelection,
            Action::SetValue,
            Action::CustomAction,
        ] {
            assert_eq!(
                map_accesskit_action(request(action, None)),
                None,
                "{action:?} must reject a request with no payload"
            );
        }
    }

    #[test]
    fn data_requiring_actions_return_none_on_mismatched_payloads() {
        let mismatches = [
            (Action::ReplaceSelectedText, ActionData::NumericValue(1.0)),
            (Action::ScrollToPoint, ActionData::NumericValue(1.0)),
            (
                Action::SetScrollOffset,
                ActionData::Value(Box::from("not a point")),
            ),
            (Action::SetTextSelection, ActionData::CustomAction(3)),
            (Action::SetValue, ActionData::CustomAction(3)),
            (Action::CustomAction, ActionData::NumericValue(1.0)),
        ];
        for (action, data) in mismatches {
            assert_eq!(
                map_accesskit_action(request(action, Some(data.clone()))),
                None,
                "{action:?} must reject payload {data:?}"
            );
        }
    }

    #[test]
    fn payload_free_actions_ignore_an_unexpected_payload() {
        // ScrollIntoView takes an *optional* hint; a stray payload must not
        // turn the request into a no-op.
        assert_eq!(
            map_accesskit_action(request(
                Action::ScrollIntoView,
                Some(ActionData::NumericValue(1.0))
            )),
            Some(AccessibilityAction::ScrollIntoView)
        );
    }

    #[test]
    fn set_value_accepts_unicode_and_empty_strings() {
        for s in ["", "héllo 🎉", "a\0b", "\u{202e}rtl"] {
            let got = map_accesskit_action(request(
                Action::SetValue,
                Some(ActionData::Value(Box::from(s))),
            ));
            assert_eq!(got, Some(AccessibilityAction::SetValue(AzString::from(s))));
        }
    }

    #[test]
    fn set_numeric_value_saturates_instead_of_panicking() {
        for v in [
            0.0_f64,
            -0.0,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            1e300,
            -1e300,
            f64::from(f32::MAX),
        ] {
            let got =
                map_accesskit_action(request(Action::SetValue, Some(ActionData::NumericValue(v))));
            #[allow(clippy::cast_possible_truncation)]
            let expected = AccessibilityAction::SetNumericValue(FloatValue::new(v as f32));
            assert_eq!(got, Some(expected), "NumericValue({v}) must not panic");
        }
    }

    #[test]
    fn scroll_to_point_preserves_nan_and_saturates_out_of_range_f64() {
        let got = map_accesskit_action(request(
            Action::ScrollToPoint,
            Some(ActionData::ScrollToPoint(Point {
                x: f64::NAN,
                y: 1e308,
            })),
        ));
        let Some(AccessibilityAction::ScrollToPoint(p)) = got else {
            panic!("expected ScrollToPoint, got {got:?}");
        };
        assert!(p.x.is_nan(), "NaN must pass through, not trap");
        assert!(
            p.y.is_infinite() && p.y.is_sign_positive(),
            "1e308 must saturate to +inf, got {}",
            p.y
        );
    }

    #[test]
    fn set_scroll_offset_saturates_negative_out_of_range_f64() {
        let got = map_accesskit_action(request(
            Action::SetScrollOffset,
            Some(ActionData::SetScrollOffset(Point {
                x: -1e308,
                y: f64::NEG_INFINITY,
            })),
        ));
        let Some(AccessibilityAction::SetScrollOffset(p)) = got else {
            panic!("expected SetScrollOffset, got {got:?}");
        };
        assert!(p.x.is_infinite() && p.x.is_sign_negative());
        assert!(p.y.is_infinite() && p.y.is_sign_negative());
    }

    #[test]
    fn set_text_selection_passes_through_extreme_character_indices() {
        let got = map_accesskit_action(request(
            Action::SetTextSelection,
            Some(ActionData::SetTextSelection(TextSelection {
                anchor: TextPosition {
                    node: A11yNodeId(1),
                    character_index: usize::MAX,
                },
                focus: TextPosition {
                    node: A11yNodeId(2),
                    character_index: 0,
                },
            })),
        ));
        assert_eq!(
            got,
            Some(AccessibilityAction::SetTextSelection(
                TextSelectionStartEnd {
                    selection_start: usize::MAX,
                    selection_end: 0,
                }
            )),
            "an inverted, out-of-range selection must be forwarded verbatim, not clamped"
        );
    }

    #[test]
    fn custom_action_forwards_extreme_ids() {
        for id in [i32::MIN, -1, 0, i32::MAX] {
            assert_eq!(
                map_accesskit_action(request(
                    Action::CustomAction,
                    Some(ActionData::CustomAction(id))
                )),
                Some(AccessibilityAction::CustomAction(id))
            );
        }
    }

    // ---------------------------------------------------------------------
    // build_node — bounds arithmetic (numeric)
    // ---------------------------------------------------------------------

    #[test]
    fn build_node_bounds_are_padding_inset_and_hidpi_scaled() {
        let node_data = NodeData::create_node(NodeType::Div);
        // padding 5px top/bottom, 2px left/right (packed as tenths of a px).
        let layout_node = hot(
            Some(LogicalSize::new(100.0, 50.0)),
            [50, 20, 50, 20],
            [0; 4],
        );
        let node = A11yManager::build_node(
            &node_data,
            &layout_node,
            Some(LogicalPosition::new(10.0, 20.0)),
            None,
            2.0,
        );
        let bounds = node.bounds().expect("in-viewport node must have bounds");
        assert_eq!(bounds.x0, 24.0); // (10 + 2) * 2
        assert_eq!(bounds.y0, 50.0); // (20 + 5) * 2
        assert_eq!(bounds.x1, 216.0); // (10 + 100 - 2) * 2
        assert_eq!(bounds.y1, 130.0); // (20 + 50 - 5) * 2
    }

    #[test]
    fn build_node_keeps_the_true_rect_of_a_box_partly_outside_the_window() {
        // accesskit's clip filter compares a child's rect with its scroll
        // container's; a rect cut to the window would hide where it is.
        let node_data = NodeData::create_node(NodeType::Div);
        let layout_node = hot(Some(LogicalSize::new(10_000.0, 10_000.0)), [0; 4], [0; 4]);
        let node = A11yManager::build_node(
            &node_data,
            &layout_node,
            Some(LogicalPosition::new(-500.0, -500.0)),
            None,
            1.0,
        );
        let bounds = node.bounds().expect("an off-screen box still has bounds");
        assert_eq!((bounds.x0, bounds.y0), (-500.0, -500.0));
        assert_eq!((bounds.x1, bounds.y1), (9_500.0, 9_500.0));
    }

    #[test]
    fn build_node_omits_bounds_when_padding_exceeds_the_used_size() {
        // Degenerate box: x1 <= x0, so accesskit must not be handed an inverted rect.
        let node_data = NodeData::create_node(NodeType::Div);
        let layout_node = hot(
            Some(LogicalSize::new(10.0, 10.0)),
            [500, 500, 500, 500],
            [0; 4],
        );
        let node = A11yManager::build_node(
            &node_data,
            &layout_node,
            Some(LogicalPosition::new(0.0, 0.0)),
            None,
            1.0,
        );
        assert_eq!(node.bounds(), None);
    }

    #[test]
    fn build_node_omits_bounds_for_zero_and_nan_hidpi() {
        let node_data = NodeData::create_node(NodeType::Div);
        let layout_node = plain_hot();
        for hidpi in [0.0_f32, f32::NAN, -2.0] {
            let node = A11yManager::build_node(
                &node_data,
                &layout_node,
                Some(LogicalPosition::new(10.0, 20.0)),
                None,
                hidpi,
            );
            assert_eq!(
                node.bounds(),
                None,
                "hidpi {hidpi} collapses the rect; no bounds must be set"
            );
        }
    }

    #[test]
    fn build_node_never_emits_an_inverted_rect_for_hostile_geometry() {
        // The `x1 > x0 && y1 > y0` guard is the only thing between accesskit and
        // an inverted/degenerate rect. Sweep the nastiest float inputs at it.
        let node_data = NodeData::create_node(NodeType::Div);
        let sizes = [
            LogicalSize::new(0.0, 0.0),
            LogicalSize::new(f32::MAX, f32::MAX),
            LogicalSize::new(-100.0, -100.0),
            LogicalSize::new(f32::NAN, f32::NAN),
            LogicalSize::new(f32::INFINITY, f32::INFINITY),
        ];
        let positions = [
            LogicalPosition::new(0.0, 0.0),
            LogicalPosition::new(-f32::MAX, -f32::MAX),
            LogicalPosition::new(f32::NAN, 0.0),
            LogicalPosition::new(f32::INFINITY, f32::NEG_INFINITY),
        ];
        for size in sizes {
            for pos in positions {
                for hidpi in [1.0_f32, 0.5, 3.0, f32::INFINITY] {
                    let layout_node = hot(Some(size), [i16::MAX; 4], [i16::MIN; 4]);
                    let node =
                        A11yManager::build_node(&node_data, &layout_node, Some(pos), None, hidpi);
                    if let Some(b) = node.bounds() {
                        assert!(
                            b.x1 > b.x0
                                && b.y1 > b.y0
                                && [b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite()),
                            "inverted or infinite rect {b:?} for size={size:?} pos={pos:?} \
                             hidpi={hidpi}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn build_node_omits_bounds_when_layout_info_is_missing() {
        let node_data = NodeData::create_node(NodeType::Div);
        // No absolute position.
        let node = A11yManager::build_node(
            &node_data,
            &plain_hot(),
            None,
            None,
            1.0,
        );
        assert_eq!(node.bounds(), None);

        // No used size.
        let node = A11yManager::build_node(
            &node_data,
            &hot(None, [0; 4], [0; 4]),
            Some(LogicalPosition::new(0.0, 0.0)),
            None,
            1.0,
        );
        assert_eq!(node.bounds(), None);
    }

    // ---------------------------------------------------------------------
    // build_node — roles, labels, states, actions (invariants)
    // ---------------------------------------------------------------------

    #[test]
    fn build_node_always_declares_scroll_into_view() {
        let node = A11yManager::build_node(
            &NodeData::create_node(NodeType::Div),
            &plain_hot(),
            None,
            None,
            1.0,
        );
        assert!(node.supports_action(Action::ScrollIntoView));
    }

    #[test]
    fn build_node_sets_the_html_tag() {
        let node = A11yManager::build_node(
            &NodeData::create_node(NodeType::Div),
            &plain_hot(),
            None,
            None,
            1.0,
        );
        let expected = NodeType::Div.get_path().to_string();
        assert_eq!(node.html_tag(), Some(expected.as_str()));
    }

    #[test]
    fn build_node_contenteditable_wins_over_a11y_role_and_gains_focus() {
        let mut node_data = NodeData::create_node(NodeType::Div);
        node_data.set_contenteditable(true);
        // Even an explicit (conflicting) role must not override editability.
        node_data.set_accessibility_info(info(AccessibilityRole::PushButton));
        let node = A11yManager::build_node(
            &node_data,
            &plain_hot(),
            None,
            node_data.get_accessibility_info(),
            1.0,
        );
        assert_eq!(node.role(), Role::MultilineTextInput);
        assert!(node.supports_action(Action::Focus));
    }

    #[test]
    fn build_node_labels_text_nodes_including_unicode_and_empty() {
        for s in ["", "héllo 🎉", "a\u{202e}b"] {
            let node_data = text_node(s);
            let node = A11yManager::build_node(
                &node_data,
                &plain_hot(),
                None,
                None,
                1.0,
            );
            assert_eq!(node.role(), Role::Label);
            assert_eq!(node.label(), Some(s));
        }
    }

    #[test]
    fn build_node_sets_heading_levels_one_through_six() {
        let expected = [
            (NodeType::H1, 1),
            (NodeType::H2, 2),
            (NodeType::H3, 3),
            (NodeType::H4, 4),
            (NodeType::H5, 5),
            (NodeType::H6, 6),
        ];
        for (node_type, level) in expected {
            let node_data = NodeData::create_node(node_type);
            let node = A11yManager::build_node(
                &node_data,
                &plain_hot(),
                None,
                None,
                1.0,
            );
            assert_eq!(node.role(), Role::Heading);
            assert_eq!(node.level(), Some(level));
        }
    }

    #[test]
    fn build_node_maps_every_handled_accessibility_state() {
        let states = [
            AccessibilityState::Unavailable,
            AccessibilityState::Readonly,
            AccessibilityState::CheckedTrue,
            AccessibilityState::Expanded,
            AccessibilityState::Selected,
            AccessibilityState::Busy,
            AccessibilityState::Offscreen,
            AccessibilityState::Focusable,
        ];
        let mut a11y = info(AccessibilityRole::CheckButton);
        a11y.states = states.to_vec().into();
        let node_data = NodeData::create_node(NodeType::Div);
        let node = A11yManager::build_node(
            &node_data,
            &plain_hot(),
            None,
            Some(&a11y),
            1.0,
        );
        assert_eq!(node.role(), Role::CheckBox);
        assert!(node.is_disabled());
        assert!(node.is_read_only());
        assert_eq!(node.toggled(), Some(Toggled::True));
        assert_eq!(node.is_expanded(), Some(true));
        assert_eq!(node.is_selected(), Some(true));
        assert!(node.is_busy());
        assert!(node.is_hidden());
        assert!(node.supports_action(Action::Focus));
    }

    #[test]
    fn every_accessibility_state_is_told_or_named_as_not_told() {
        // A state a widget sets and the bridge drops is a promise nobody keeps: `Selectable`,
        // `Traversed`, `Multiselectable` and the accelerator were dropped for months. The match
        // is exhaustive, so a state added to the enum does not compile until it is placed here.
        use AccessibilityState::{
            Busy, CheckedFalse, CheckedMixed, CheckedTrue, Collapsed, Default, Expanded, Focusable,
            Focused, Linked, Multiselectable, Offscreen, Protected, Readonly, Selectable, Selected,
            SortedAscending, SortedDescending, Traversed, Unavailable, Unselected,
        };
        let told = |s: AccessibilityState| match s {
            Unavailable | Readonly | Traversed | CheckedTrue | CheckedFalse | CheckedMixed
            | Expanded | Collapsed | Focusable | Selected | Unselected | Busy | Offscreen
            | SortedAscending | SortedDescending | Multiselectable => Some(true),
            // The tree tells the focus, AccessKit has no default property, the link role says
            // it, `Selected` and `Unselected` say what `Selectable` would: each doc says so.
            Focused | Default | Linked | Selectable => Some(false),
            // Told by the role of a text input, not by this arm.
            Protected => None,
        };
        let all = [
            Unavailable, Selected, Focused, CheckedTrue, CheckedFalse, Readonly, Default,
            Expanded, Collapsed, Busy, Offscreen, Focusable, Selectable, Linked, Traversed,
            Multiselectable, Protected, SortedAscending, SortedDescending, CheckedMixed,
            Unselected,
        ];
        let node_of = |states: Vec<AccessibilityState>| {
            let mut a11y = info(AccessibilityRole::PageTab);
            a11y.states = states.into();
            A11yManager::build_node(
                &NodeData::create_node(NodeType::Div),
                &plain_hot(),
                None,
                Some(&a11y),
                1.0,
            )
        };
        let bare = node_of(Vec::new());
        for state in all {
            if let Some(told) = told(state) {
                assert_eq!(
                    node_of(vec![state]) != bare,
                    told,
                    "{state:?}: the bridge {} it",
                    if told { "must tell" } else { "does not tell, and the docs say so:" }
                );
            }
        }
    }

    #[test]
    fn build_node_collapsed_and_checked_false_are_distinct_from_absent() {
        let mut a11y = info(AccessibilityRole::CheckButton);
        a11y.states = vec![
            AccessibilityState::Collapsed,
            AccessibilityState::CheckedFalse,
        ]
        .into();
        let node = A11yManager::build_node(
            &NodeData::create_node(NodeType::Div),
            &plain_hot(),
            None,
            Some(&a11y),
            1.0,
        );
        assert_eq!(node.is_expanded(), Some(false));
        assert_eq!(node.toggled(), Some(Toggled::False));
    }

    #[test]
    fn build_node_tells_an_item_that_is_unselected_as_not_selected() {
        let node_of = |states: Vec<AccessibilityState>| {
            let mut a11y = info(AccessibilityRole::PageTab);
            a11y.states = states.into();
            A11yManager::build_node(
                &NodeData::create_node(NodeType::Div),
                &plain_hot(),
                None,
                Some(&a11y),
                1.0,
            )
        };
        assert_eq!(
            node_of(vec![AccessibilityState::Unselected]).is_selected(),
            Some(false),
            "unselected is told as not selected"
        );
        for order in [
            vec![AccessibilityState::Unselected, AccessibilityState::Selected],
            vec![AccessibilityState::Selected, AccessibilityState::Unselected],
        ] {
            assert_eq!(
                node_of(order).is_selected(),
                Some(true),
                "selected wins whichever state comes first"
            );
        }
        assert_eq!(
            node_of(Vec::new()).is_selected(),
            None,
            "an item with no selection state is not told as one that can be selected"
        );
    }

    #[test]
    fn build_node_tells_a_visited_link() {
        let mut a11y = info(AccessibilityRole::Link);
        a11y.states = vec![AccessibilityState::Traversed].into();
        let node = A11yManager::build_node(
            &NodeData::create_node(NodeType::Div),
            &plain_hot(),
            None,
            Some(&a11y),
            1.0,
        );
        assert!(node.is_visited());
    }

    #[test]
    fn build_node_tells_the_accelerator_as_the_keyboard_shortcut() {
        use azul_core::window::{VirtualKeyCode, VirtualKeyCodeCombo, VirtualKeyCodeVec};

        let mut a11y = info(AccessibilityRole::MenuItem);
        a11y.accelerator = Some(VirtualKeyCodeCombo {
            keys: VirtualKeyCodeVec::from_vec(vec![VirtualKeyCode::LControl, VirtualKeyCode::S]),
        })
        .into();
        let node = A11yManager::build_node(
            &NodeData::create_node(NodeType::Div),
            &plain_hot(),
            None,
            Some(&a11y),
            1.0,
        );
        assert_eq!(node.keyboard_shortcut(), Some("Ctrl+S"));

        let none = A11yManager::build_node(
            &NodeData::create_node(NodeType::Div),
            &plain_hot(),
            None,
            Some(&info(AccessibilityRole::MenuItem)),
            1.0,
        );
        assert_eq!(none.keyboard_shortcut(), None, "no accelerator, no shortcut");
    }

    #[test]
    fn build_node_declares_api_supplied_supported_actions() {
        let mut a11y = info(AccessibilityRole::Slider);
        a11y.supported_actions = vec![
            AccessibilityAction::Increment,
            AccessibilityAction::Decrement,
            AccessibilityAction::SetValue(AzString::from("x")),
            AccessibilityAction::CustomAction(1),
        ]
        .into();
        let node = A11yManager::build_node(
            &NodeData::create_node(NodeType::Div),
            &plain_hot(),
            None,
            Some(&a11y),
            1.0,
        );
        assert!(node.supports_action(Action::Increment));
        assert!(node.supports_action(Action::Decrement));
        assert!(node.supports_action(Action::SetValue));
        assert!(node.supports_action(Action::CustomAction));
    }

    #[test]
    fn build_node_relations_resolve_to_walk_emitted_ids() {
        let mut a11y = info(AccessibilityRole::Text);
        a11y.labelled_by = OptionDomNodeId::Some(dom_node(2, 3));
        a11y.described_by = OptionDomNodeId::Some(dom_node(0, 0));
        a11y.is_live_region = true;
        let node = A11yManager::build_node(
            &NodeData::create_node(NodeType::Div),
            &plain_hot(),
            None,
            Some(&a11y),
            1.0,
        );
        assert_eq!(
            node.labelled_by(),
            &[A11yManager::encode_a11y_node_id(2, 3)]
        );
        assert_eq!(
            node.described_by(),
            &[A11yManager::encode_a11y_node_id(0, 0)]
        );
        assert_eq!(node.live(), Some(Live::Polite));
    }

    /// A virtualised grid shows a window of its rows: each cell names its
    /// place in the WHOLE grid (`aria-rowindex` / `aria-colindex`), so a
    /// screen reader says "row 1000" for the thousandth row although it is
    /// the first one in the DOM.
    #[test]
    fn build_node_carries_a_grid_cells_row_and_column_index() {
        let mut a11y = info(AccessibilityRole::GridCell);
        a11y.row_index = azul_css::corety::OptionUsize::Some(1000);
        a11y.column_index = azul_css::corety::OptionUsize::Some(3);
        let node = A11yManager::build_node(
            &NodeData::create_node(NodeType::Div),
            &plain_hot(),
            None,
            Some(&a11y),
            1.0,
        );
        assert_eq!(node.role(), Role::GridCell);
        assert_eq!(node.row_index(), Some(1000));
        assert_eq!(node.column_index(), Some(3));

        let plain = A11yManager::build_node(
            &NodeData::create_node(NodeType::Div),
            &plain_hot(),
            None,
            Some(&info(AccessibilityRole::Cell)),
            1.0,
        );
        assert_eq!(plain.row_index(), None, "no index declared, none published");
    }

    #[test]
    fn build_node_drops_relations_pointing_at_the_none_sentinel() {
        let mut a11y = info(AccessibilityRole::Text);
        let unresolvable = DomNodeId {
            dom: DomId { inner: 0 },
            node: NodeHierarchyItemId::NONE,
        };
        a11y.labelled_by = OptionDomNodeId::Some(unresolvable);
        a11y.described_by = OptionDomNodeId::Some(unresolvable);
        let node = A11yManager::build_node(
            &NodeData::create_node(NodeType::Div),
            &plain_hot(),
            None,
            Some(&a11y),
            1.0,
        );
        assert!(
            node.labelled_by().is_empty() && node.described_by().is_empty(),
            "an unresolvable relation must be dropped, not encoded as a bogus id"
        );
    }

    // ---------------------------------------------------------------------
    // build_node — HTML attributes
    // ---------------------------------------------------------------------

    #[test]
    fn build_node_parses_aria_live_case_insensitively() {
        for (value, expected) in [
            ("polite", Live::Polite),
            ("POLITE", Live::Polite),
            ("assertive", Live::Assertive),
            ("AsSeRtIvE", Live::Assertive),
            ("off", Live::Off),
            ("", Live::Off),
            ("banana", Live::Off),
            ("🎉", Live::Off),
        ] {
            let mut node_data = NodeData::create_node(NodeType::Div);
            node_data.set_attributes(
                vec![AttributeType::AriaProperty(AttributeNameValue {
                    attr_name: AzString::from("ARIA-LIVE"),
                    value: AzString::from(value),
                })]
                .into(),
            );
            let node = A11yManager::build_node(
                &node_data,
                &plain_hot(),
                None,
                None,
                1.0,
            );
            assert_eq!(node.live(), Some(expected), "aria-live={value:?}");
        }
    }

    #[test]
    fn build_node_wires_up_html_attributes() {
        let mut node_data = NodeData::create_node(NodeType::Input);
        node_data.set_attributes(
            vec![
                AttributeType::AriaLabel(AzString::from("label")),
                AttributeType::Title(AzString::from("desc")),
                AttributeType::Placeholder(AzString::from("hint")),
                AttributeType::Value(AzString::from("val")),
                AttributeType::Disabled,
                AttributeType::Readonly,
                AttributeType::Required,
                AttributeType::Hidden,
                AttributeType::CheckedTrue,
                AttributeType::Lang(AzString::from("de")),
                AttributeType::ColSpan(2),
                AttributeType::RowSpan(3),
            ]
            .into(),
        );
        let node = A11yManager::build_node(
            &node_data,
            &plain_hot(),
            None,
            None,
            1.0,
        );
        assert_eq!(node.label(), Some("label"));
        assert_eq!(node.description(), Some("desc"));
        assert_eq!(node.placeholder(), Some("hint"));
        assert_eq!(node.value(), Some("val"));
        assert!(node.is_disabled());
        assert!(node.is_read_only());
        assert!(node.is_required());
        assert!(node.is_hidden());
        assert_eq!(node.toggled(), Some(Toggled::True));
        assert_eq!(node.language(), Some("de"));
        assert_eq!(node.column_span(), Some(2));
        assert_eq!(node.row_span(), Some(3));
    }

    /// `colspan`/`rowspan` are `i32` in the DOM but `usize` in accesskit, and the
    /// conversion is an unchecked `as` cast. A negative span (HTML lets you write
    /// `colspan="-1"`) sign-extends into an astronomically large span instead of
    /// being rejected or clamped. Pinned here: no panic, but the value is garbage.
    #[test]
    fn build_node_negative_col_and_row_span_sign_extend_to_usize_max() {
        let mut node_data = NodeData::create_node(NodeType::Td);
        node_data
            .set_attributes(vec![AttributeType::ColSpan(-1), AttributeType::RowSpan(-1)].into());
        let node = A11yManager::build_node(
            &node_data,
            &plain_hot(),
            None,
            None,
            1.0,
        );
        assert_eq!(node.column_span(), Some(usize::MAX));
        assert_eq!(node.row_span(), Some(usize::MAX));
    }

    #[test]
    fn build_node_zero_span_is_forwarded_unchanged() {
        let mut node_data = NodeData::create_node(NodeType::Td);
        node_data.set_attributes(vec![AttributeType::ColSpan(0)].into());
        let node = A11yManager::build_node(
            &node_data,
            &plain_hot(),
            None,
            None,
            1.0,
        );
        assert_eq!(node.column_span(), Some(0));
    }

    #[test]
    fn build_node_dom_attributes_override_accessibility_info() {
        // Documented priority: explicit a11y info < DOM attributes.
        let mut a11y = info(AccessibilityRole::PushButton);
        a11y.accessibility_name = OptionString::Some(AzString::from("from-info"));
        a11y.accessibility_value = OptionString::Some(AzString::from("info-value"));
        let mut node_data = NodeData::create_node(NodeType::Button);
        node_data.set_attributes(
            vec![
                AttributeType::AriaLabel(AzString::from("from-attr")),
                AttributeType::Value(AzString::from("attr-value")),
            ]
            .into(),
        );
        let node = A11yManager::build_node(
            &node_data,
            &plain_hot(),
            None,
            Some(&a11y),
            1.0,
        );
        assert_eq!(node.label(), Some("from-attr"));
        assert_eq!(node.value(), Some("attr-value"));
    }

    // ---------------------------------------------------------------------
    // update_tree (numeric / no-panic)
    // ---------------------------------------------------------------------

    #[test]
    fn update_tree_with_no_doms_emits_only_the_root_window_node() {
        let update = empty_update(LogicalSize::new(800.0, 600.0), None, 1.0, "title");
        assert_eq!(update.nodes.len(), 1);
        assert_eq!(update.nodes[0].0, A11yNodeId(0));
        assert_eq!(update.nodes[0].1.role(), Role::Window);
        assert_eq!(update.nodes[0].1.label(), Some("title"));
        assert!(update.nodes[0].1.children().is_empty());
        assert!(
            update.tree.is_some(),
            "the first update must carry the tree"
        );
        assert_eq!(update.tree_id, TreeId::ROOT);
        assert_eq!(
            update.focus,
            A11yNodeId(0),
            "with no content nodes, focus must fall back to the root"
        );
    }

    // ---------------------------------------------------------------------
    // Naming a control must not DELETE it (the AzWidgets a11y regression)
    // ---------------------------------------------------------------------

    #[test]
    fn naming_a_node_keeps_the_role_its_element_type_implies() {
        // The one-field form the engine's own lint recommends. It produces
        // `AccessibilityInfo { name: Some(..), role: Unknown, .. }`, and
        // `Unknown` is `Default`'s "not specified" — so the element's own kind
        // must survive. It used to be replaced by `Role::Unknown`, which
        // VoiceOver skips exactly the way it skips `GenericContainer`: naming a
        // control removed it from the tree.
        for (node_type, expected) in [
            (NodeType::Button, Role::Button),
            (NodeType::Div, Role::Group),
            (NodeType::A, Role::Link),
            (NodeType::Input, Role::TextInput),
            (NodeType::H1, Role::Heading),
        ] {
            let a11y = AccessibilityInfo {
                accessibility_name: OptionString::Some(AzString::from("Accent colour")),
                ..Default::default()
            };
            assert_eq!(
                a11y.role,
                AccessibilityRole::Unknown,
                "the fixture must exercise the unspecified-role case"
            );

            let node = A11yManager::build_node(
                &NodeData::create_node(node_type.clone()),
                &plain_hot(),
                None,
                Some(&a11y),
                1.0,
            );
            assert_eq!(
                node.role(),
                expected,
                "{node_type:?} lost its role to a name-only declaration"
            );
            assert_eq!(
                node.label(),
                Some("Accent colour"),
                "the name must survive too"
            );
        }
    }

    #[test]
    fn a_declared_role_still_outranks_the_element_type() {
        // The other half of the contract: an explicit role is authoritative.
        let mut a11y = info(AccessibilityRole::Slider);
        a11y.accessibility_name = OptionString::Some(AzString::from("Volume"));
        let node = A11yManager::build_node(
            &NodeData::create_node(NodeType::Div),
            &plain_hot(),
            None,
            Some(&a11y),
            1.0,
        );
        assert_eq!(node.role(), Role::Slider);
    }

    #[test]
    fn no_named_node_in_a_widget_showcase_tree_is_announced_as_unknown() {
        // Whole-tree statement of the same bug, over the shape AzWidgets
        // actually builds: a labelled section whose control carries a name and
        // nothing else. `Role::Unknown` must not appear anywhere.
        use azul_core::dom::Dom;

        let labelled = |caption: &str, control: Dom| {
            Dom::create_div()
                .with_child(Dom::create_span_with_text(caption))
                // Exactly what `examples/azul-widgets`' `labelled()` helper
                // does: the caption a sighted user reads IS the control's name.
                .with_child(control.with_accessibility_name(caption))
        };
        let body = Dom::create_body().with_child(
            Dom::create_div()
                .with_child(labelled("Accent colour", Dom::create_div()))
                .with_child(labelled("Volume", Dom::create_div()))
                .with_child(labelled("Subscribe", Dom::create_div())),
        );

        let update = update_over_doms(vec![body]);
        let unknown: Vec<_> = update
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::Unknown)
            .map(|(id, n)| (*id, n.label()))
            .collect();
        assert!(
            unknown.is_empty(),
            "named controls fell out of the tree as Role::Unknown: {unknown:?}"
        );
    }

    #[test]
    fn the_ios_android_snapshot_resolves_roles_the_same_way_the_accesskit_tree_does() {
        // `A11ySnapshot` is the platform-neutral twin for the two shells
        // accesskit has no backend for. It carried the identical defect, and a
        // second copy of a rule is how the two drift apart — both now go
        // through `accessibility_role_is_specified`.
        use azul_core::{dom::Dom, styled_dom::StyledDom};

        use crate::managers::{a11y_snapshot::A11ySnapshot, gpu_state::GpuStateManager};

        let mut layout_results = BTreeMap::new();
        layout_results.insert(
            DomId { inner: 0 },
            layout_result_of(StyledDom::create_from_dom(
                Dom::create_body().with_child(
                    Dom::create_button(
                        "Subscribe",
                        azul_core::a11y::SmallAriaInfo::label("Subscribe"),
                    )
                    .with_accessibility_name("Subscribe"),
                ),
            )),
        );
        let gpu = GpuStateManager::new(
            azul_core::task::Duration::from_millis(0),
            azul_core::task::Duration::from_millis(0),
        );
        let snapshot = A11ySnapshot::build(
            &layout_results,
            &ScrollManager::new(),
            &gpu,
            None,
            "t",
            LogicalSize::new(800.0, 600.0),
            None,
        );
        let unknown: Vec<_> = snapshot
            .elements
            .iter()
            .filter(|e| e.role == AccessibilityRole::Unknown)
            .map(|e| e.label.clone())
            .collect();
        assert!(
            unknown.is_empty(),
            "named elements came back with an Unknown role: {unknown:?}"
        );
    }

    #[test]
    fn the_ios_android_snapshot_tells_a_selected_row_and_not_the_others() {
        // TalkBack and VoiceOver read `selected` from the snapshot: before it had the field,
        // the selected row of a list was told as every other row.
        use azul_core::{dom::Dom, styled_dom::StyledDom};

        use crate::managers::{a11y_snapshot::A11ySnapshot, gpu_state::GpuStateManager};

        let row = |name: &str, selected: bool| {
            let mut a11y = AccessibilityInfo::named(name, AccessibilityRole::ListItem);
            a11y.states = vec![if selected {
                AccessibilityState::Selected
            } else {
                AccessibilityState::Unselected
            }]
            .into();
            Dom::create_div().with_accessibility_info(a11y)
        };
        let mut layout_results = BTreeMap::new();
        layout_results.insert(
            DomId { inner: 0 },
            layout_result_of(StyledDom::create_from_dom(
                Dom::create_body()
                    .with_child(row("first", false))
                    .with_child(row("second", true)),
            )),
        );
        let gpu = GpuStateManager::new(
            azul_core::task::Duration::from_millis(0),
            azul_core::task::Duration::from_millis(0),
        );
        let snapshot = A11ySnapshot::build(
            &layout_results,
            &ScrollManager::new(),
            &gpu,
            None,
            "t",
            LogicalSize::new(800.0, 600.0),
            None,
        );
        let selected = |name: &str| {
            snapshot
                .elements
                .iter()
                .find(|e| e.label == name)
                .map(|e| e.selected)
        };
        assert_eq!(selected("first"), Some(false), "an unselected row is not told as selected");
        assert_eq!(selected("second"), Some(true), "the selected row is");
    }

    #[test]
    fn a_well_formed_multi_dom_tree_passes_through_the_guard_untouched() {
        // The consistency guard exists to neutralise MALFORMED input. On a
        // well-formed one — including the main window merged with a
        // `<transient-window>` child DOM — it must be a NO-OP: every node
        // present, reachable exactly once, nothing re-hung on the root. (The
        // AzWidgets a11y regression was blamed on this guard; it is not the
        // culprit, and this pins that.)
        use azul_core::dom::Dom;

        let page = |name: &str| {
            Dom::create_body()
                .with_child(Dom::create_span_with_text(name))
                .with_child(
                    Dom::create_div()
                        .with_child(Dom::create_span_with_text("one"))
                        .with_child(Dom::create_span_with_text("two")),
                )
        };
        let update = update_over_doms(vec![page("main"), page("popup")]);

        let by_id: HashMap<A11yNodeId, &Node> =
            update.nodes.iter().map(|(id, n)| (*id, n)).collect();
        let root = by_id[&A11yNodeId(0)];
        assert_eq!(
            root.children().len(),
            2,
            "one root child per DOM, and no orphan re-hung alongside them: {:?}",
            root.children()
        );

        let mut reachable = std::collections::HashSet::new();
        let mut stack = vec![A11yNodeId(0)];
        while let Some(id) = stack.pop() {
            assert!(reachable.insert(id), "{id:?} is reachable twice");
            if let Some(n) = by_id.get(&id) {
                stack.extend(n.children().iter().copied());
            }
        }
        assert_eq!(
            reachable.len(),
            update.nodes.len(),
            "the guard dropped nodes from a well-formed tree"
        );
    }

    #[test]
    fn enforce_child_invariants_makes_a_malformed_tree_accesskit_safe() {
        use std::collections::{HashMap, HashSet};

        // Regression for the SIGABRT in accesskit_consumer::tree::State::update
        // (a mouse_up a11y flush): a malformed TreeUpdate ABORTS the process
        // under panic=abort, so the shell's catch_unwind can't save it. This one
        // input carries EVERY accesskit-fatal shape at once — a class-level guard
        // has to neutralise all of them, no matter what the multi-DOM merge emits.
        let root = A11yNodeId(0);
        let node_ids = vec![
            root,
            A11yNodeId(1),
            A11yNodeId(2),
            A11yNodeId(3),
            A11yNodeId(4),
            A11yNodeId(5),
        ];
        //   99 = child that names no present node   -> must be dropped (else
        // tree.rs:75/307-adjacent)   2  = claimed by root AND node 1          -> a node
        // with two parents (tree.rs:225)   3  = claimed by node 1 AND node 2        -> two
        // parents again   4  = its own child                       -> self-cycle
        //   88 = parent that is not a present node   -> its child list must be cleared
        //   5  = only child of missing parent 88     -> orphan; must be re-hung reachable
        // (tree.rs:307)
        let mut root_children = vec![A11yNodeId(1), A11yNodeId(2), A11yNodeId(99)];
        let mut map: HashMap<A11yNodeId, Vec<A11yNodeId>> = HashMap::new();
        map.insert(A11yNodeId(1), vec![A11yNodeId(2), A11yNodeId(3)]);
        map.insert(A11yNodeId(2), vec![A11yNodeId(3)]);
        map.insert(A11yNodeId(4), vec![A11yNodeId(4)]);
        map.insert(A11yNodeId(88), vec![A11yNodeId(5)]);

        A11yManager::enforce_child_invariants(&node_ids, root, &mut root_children, &mut map);

        let valid: HashSet<A11yNodeId> = node_ids.iter().copied().collect();
        let mut all_children: Vec<A11yNodeId> = root_children.clone();
        for children in map.values() {
            all_children.extend(children.iter().copied());
        }

        // 1. No child names a node absent from the update.
        for c in &all_children {
            assert!(valid.contains(c), "dangling child {c:?} survived the guard");
        }
        // 2. No node is a child of two parents (accesskit's GLOBAL duplicate).
        let mut seen = HashSet::new();
        for c in &all_children {
            assert!(seen.insert(*c), "node {c:?} still has two parents");
        }
        // 3. No node is its own child.
        assert!(
            !map.get(&A11yNodeId(4))
                .is_some_and(|ch| ch.contains(&A11yNodeId(4))),
            "self-parent survived the guard"
        );
        // 4. Every present non-root node is reachable exactly once (no orphan).
        let reachable: HashSet<A11yNodeId> = all_children.iter().copied().collect();
        for id in &node_ids {
            if *id == root {
                continue;
            }
            assert!(
                reachable.contains(id),
                "node {id:?} is an orphan (unreachable from root)"
            );
        }
    }

    #[test]
    fn update_tree_survives_degenerate_window_sizes_and_hidpi() {
        let sizes = [
            LogicalSize::new(0.0, 0.0),
            LogicalSize::new(-1.0, -1.0),
            LogicalSize::new(f32::MAX, f32::MAX),
            LogicalSize::new(f32::NAN, f32::NAN),
            LogicalSize::new(f32::INFINITY, f32::NEG_INFINITY),
        ];
        for size in sizes {
            for hidpi in [0.0_f32, 1.0, -1.0, f32::NAN, f32::INFINITY, f32::MIN] {
                let update = empty_update(size, None, hidpi, "t");
                assert_eq!(update.nodes.len(), 1, "size={size:?} hidpi={hidpi}");
                assert_eq!(update.focus, A11yNodeId(0));
            }
        }
    }

    #[test]
    fn update_tree_focus_falls_back_to_root_for_an_unresolvable_focused_node() {
        // A focused node in a DOM that isn't in layout_results at all.
        let update = empty_update(
            LogicalSize::new(800.0, 600.0),
            Some(dom_node(9, 42)),
            1.0,
            "t",
        );
        assert_eq!(update.focus, A11yNodeId(0));

        // A focused node whose NodeHierarchyItemId is the None sentinel.
        let update = empty_update(
            LogicalSize::new(800.0, 600.0),
            Some(DomNodeId {
                dom: DomId { inner: 0 },
                node: NodeHierarchyItemId::NONE,
            }),
            1.0,
            "t",
        );
        assert_eq!(update.focus, A11yNodeId(0));
    }

    #[test]
    fn update_tree_preserves_unicode_and_empty_window_titles() {
        for title in ["", "Ünïcødé 🪟", "a\u{202e}b"] {
            let update = empty_update(LogicalSize::new(800.0, 600.0), None, 1.0, title);
            assert_eq!(update.nodes[0].1.label(), Some(title));
        }
    }

    #[test]
    fn update_tree_honours_a_non_zero_root_id() {
        let layout_results = BTreeMap::new();
        let scroll_manager = ScrollManager::new();
        let overrides = BTreeMap::new();
        let root = A11yNodeId(999);
        let update = A11yManager::update_tree(
            root,
            &layout_results,
            &scroll_manager,
            &AzString::from("t"),
            LogicalSize::new(800.0, 600.0),
            None,
            1.0,
            &overrides,
            None,
            "",
            false,
        );
        assert_eq!(update.nodes[0].0, root);
        assert_eq!(update.focus, root);
        assert_eq!(
            update.tree.map(|t| t.root),
            Some(root),
            "the declared tree root must match the emitted root node"
        );
    }

    /// The tree is rebuilt after EVERY layout - every frame of a switch
    /// knob's tween relays the window out - and it places every node in the
    /// scroll frames its box is painted in. Resolving that chain node by node
    /// (`ScrollChain::of`) walked every ancestor of every node, a cascade
    /// lookup per level: quadratic in the page's depth, per frame. The chains
    /// of a whole dom resolve in one linear pass (`ScrollChains`).
    #[test]
    fn the_a11y_tree_places_its_nodes_with_linear_scroll_chain_work() {
        // Laid out with the stack the engine lays out on, the main thread's
        // 8 MiB: a debug build's block layout takes ~36 KiB a level of the
        // chain (~7 KiB in release), and the 61 levels outgrew the test
        // harness's 2 MiB threads.
        std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn(a11y_tree_places_a_deep_chain_with_linear_work)
            .expect("a thread for the deep chain")
            .join()
            .expect("the deep chain");
    }

    fn a11y_tree_places_a_deep_chain_with_linear_work() {
        use crate::solver3::scroll_chain::BOX_ANCHOR_CALLS;

        const DEPTH: usize = 60;
        let mut chain = azul_core::dom::Dom::create_div();
        for _ in 0..DEPTH {
            chain = azul_core::dom::Dom::create_div().with_child(chain);
        }
        let styled = azul_core::styled_dom::StyledDom::create_from_dom(
            azul_core::dom::Dom::create_body().with_child(chain),
        );
        let mut lw = crate::window::LayoutWindow::new(rust_fontconfig::FcFontCache::default())
            .expect("a layout window");
        let mut ws = crate::window_state::FullWindowState::default();
        ws.size.dimensions = LogicalSize::new(400.0, 300.0);
        lw.current_window_state = ws.clone();
        let mut debug = None;
        lw.layout_and_generate_display_list(
            styled,
            &ws,
            &azul_core::resources::RendererResources::default(),
            &crate::callbacks::ExternalSystemCallbacks::rust_internal(),
            &mut debug,
        )
        .expect("the chain of divs lays out");
        let boxes = lw.layout_results[&DomId::ROOT_ID].layout_tree.nodes.len();
        assert!(boxes > DEPTH, "harness: every div has a box, got {boxes}");

        BOX_ANCHOR_CALLS.with(|calls| calls.set(0));
        let _update = A11yManager::update_tree(
            A11yNodeId(0),
            &lw.layout_results,
            &lw.scroll_manager,
            &AzString::from("t"),
            LogicalSize::new(400.0, 300.0),
            None,
            1.0,
            &BTreeMap::new(),
            None,
            "",
            false,
        );
        let calls = BOX_ANCHOR_CALLS.with(core::cell::Cell::get);
        assert!(
            calls <= 2 * boxes,
            "placing {boxes} boxes resolved {calls} chain links - the per-node walk is \
             quadratic in the depth ({DEPTH}); expected at most {}",
            2 * boxes
        );
    }

    // ---------------------------------------------------------------------
    // typed text inputs: a contenteditable host that says WHAT it edits
    // ---------------------------------------------------------------------

    fn typed_host(input_type: Option<&str>, states: Vec<AccessibilityState>) -> Role {
        let mut node_data = NodeData::create_node(NodeType::Div);
        node_data.set_contenteditable(true);
        if let Some(t) = input_type {
            node_data.set_attributes(vec![AttributeType::InputType(t.into())].into());
        }
        let mut a11y = info(AccessibilityRole::Text);
        a11y.states = states.into();
        node_data.set_accessibility_info(a11y);
        A11yManager::build_node(
            &node_data,
            &plain_hot(),
            None,
            node_data.get_accessibility_info(),
            1.0,
        )
        .role()
    }

    #[test]
    fn a_contenteditable_host_marked_protected_is_announced_as_a_password_input() {
        assert_eq!(
            typed_host(None, vec![AccessibilityState::Protected]),
            Role::PasswordInput
        );
        assert_eq!(typed_host(Some("password"), Vec::new()), Role::PasswordInput);
    }

    #[test]
    fn a_contenteditable_host_with_an_input_type_is_announced_as_that_input() {
        assert_eq!(typed_host(Some("search"), Vec::new()), Role::SearchInput);
        assert_eq!(typed_host(Some("email"), Vec::new()), Role::EmailInput);
        assert_eq!(typed_host(Some("tel"), Vec::new()), Role::PhoneNumberInput);
        assert_eq!(typed_host(Some("URL"), Vec::new()), Role::UrlInput);
    }

    #[test]
    fn a_contenteditable_host_without_a_type_stays_a_multiline_editor() {
        assert_eq!(typed_host(None, Vec::new()), Role::MultilineTextInput);
        assert_eq!(typed_host(Some("no-such-type"), Vec::new()), Role::MultilineTextInput);
    }

    /// aria-sort (DATATABLE7): a sorted column's header says which way it
    /// sorts; an unsorted one says nothing.
    #[test]
    fn a_sorted_column_header_tells_the_screen_reader_its_sort_direction() {
        let header = |states: Vec<AccessibilityState>| {
            let mut a11y = info(AccessibilityRole::ColumnHeader);
            a11y.states = states.into();
            A11yManager::build_node(
                &NodeData::create_node(NodeType::Div),
                &plain_hot(),
                None,
                Some(&a11y),
                1.0,
            )
        };
        assert_eq!(
            header(vec![AccessibilityState::SortedAscending]).sort_direction(),
            Some(accesskit::SortDirection::Ascending)
        );
        assert_eq!(
            header(vec![AccessibilityState::SortedDescending]).sort_direction(),
            Some(accesskit::SortDirection::Descending)
        );
        assert_eq!(header(Vec::new()).sort_direction(), None);
    }
}

/// The retained tree: what a pass publishes against what it published before.
#[cfg(all(test, feature = "a11y"))]
mod retained_tree_tests {
    use std::collections::BTreeMap;

    use accesskit::{Node, NodeId as A11yNodeId, Role, TreeId, TreeUpdate};
    use azul_core::{
        dom::{Dom, DomId, DomNodeId, NodeId},
        geom::LogicalSize,
        styled_dom::{NodeHierarchyItemId, StyledDom},
    };
    use azul_css::AzString;

    use super::{autotest_generated::layout_result_of, A11yManager, A11yTreeInputs, A11yTreeMirror};
    use crate::{managers::scroll_state::ScrollManager, window::DomLayoutResult};

    /// body(0) > p(1) > text(2) "alpha", and body > div(3) > text(4) `div_text`;
    /// a11y ids are index + 1.
    fn page(div_text: Option<&str>) -> BTreeMap<DomId, DomLayoutResult> {
        let mut body = Dom::create_body().with_child(
            Dom::create_p()
                .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("alpha")),
        );
        if let Some(text) = div_text {
            body = body.with_child(
                Dom::create_div()
                    .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(text)),
            );
        }
        let mut results = BTreeMap::new();
        results.insert(DomId::ROOT_ID, layout_result_of(StyledDom::create_from_dom(body)));
        results
    }

    fn refresh(
        m: &mut A11yManager,
        results: &BTreeMap<DomId, DomLayoutResult>,
        focused: Option<usize>,
    ) -> Option<TreeUpdate> {
        let scroll_manager = ScrollManager::new();
        let overrides = BTreeMap::new();
        let title = AzString::from("t");
        let inputs = A11yTreeInputs {
            layout_results: results,
            scroll_manager: &scroll_manager,
            window_title: &title,
            window_size: LogicalSize::new(800.0, 600.0),
            focused_node: focused.map(|idx| DomNodeId {
                dom: DomId::ROOT_ID,
                node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(idx))),
            }),
            hidpi_factor: 1.0,
            dirty_text_overrides: &overrides,
            cursor_info: None,
            nested_dom_hosts: &BTreeMap::new(),
            language: "",
            language_is_rtl: false,
            translate: None,
            dom_generations: None,
        };
        let _ = m.refresh(&inputs);
        m.take_pending()
    }

    fn ids(update: &TreeUpdate) -> Vec<u64> {
        update.nodes.iter().map(|(id, _)| id.0).collect()
    }

    #[test]
    fn the_first_pass_publishes_the_whole_tree_and_an_unchanged_one_nothing() {
        let mut m = A11yManager::new();
        let first = refresh(&mut m, &page(Some("beta")), None).expect("the first tree");
        assert!(first.tree.is_some());
        assert_eq!(ids(&first), vec![0, 1, 2, 3, 4, 5]);
        assert_eq!(m.last_pass.built, 6);

        assert!(refresh(&mut m, &page(Some("beta")), None).is_none());
        assert_eq!(
            m.last_pass.built, 0,
            "an unchanged node is reused, not built: {:?}",
            m.last_pass
        );
        assert!(!m.last_pass.published);
    }

    #[test]
    fn a_changed_text_publishes_its_node_and_the_label_it_feeds_only() {
        let mut m = A11yManager::new();
        let _ = refresh(&mut m, &page(Some("beta")), None);
        let patch = refresh(&mut m, &page(Some("gamma")), None).expect("the text changed");
        assert!(patch.tree.is_none(), "a patch, not the tree");
        // The div's label is promoted from its only child's text.
        assert_eq!(ids(&patch), vec![4, 5]);
        assert_eq!(patch.nodes[0].1.label(), Some("gamma"));
        assert_eq!(m.last_pass.built, 2);
    }

    #[test]
    fn a_removed_subtree_publishes_its_parent_and_leaves_the_mirror() {
        let mut m = A11yManager::new();
        let _ = refresh(&mut m, &page(Some("beta")), None);
        let patch = refresh(&mut m, &page(None), None).expect("the div left");
        assert_eq!(ids(&patch), vec![1], "only the body's child list changed");
        assert_eq!(patch.nodes[0].1.children(), &[A11yNodeId(2)]);
        assert_eq!(m.last_pass.removed, 2);
        assert!(!m.delivered.children.contains_key(&A11yNodeId(4)));
        assert!(!m.delivered.children.contains_key(&A11yNodeId(5)));
        assert_eq!(m.full_tree().nodes.len(), 4);
    }

    #[test]
    fn a_focus_move_alone_publishes_an_empty_patch_with_the_new_focus() {
        let mut m = A11yManager::new();
        let _ = refresh(&mut m, &page(Some("beta")), None);
        let patch = refresh(&mut m, &page(Some("beta")), Some(3)).expect("the focus moved");
        assert!(patch.nodes.is_empty());
        assert_eq!(patch.focus, A11yNodeId(4));
    }

    #[test]
    fn two_unsent_passes_fold_into_one_patch_without_the_nodes_the_second_removed() {
        let mut m = A11yManager::new();
        let _ = refresh(&mut m, &page(Some("beta")), None);
        // Neither pass is drained in between.
        let _ = m.refresh(&inputs_for_test(&page(Some("gamma"))));
        let _ = m.refresh(&inputs_for_test(&page(None)));
        let folded = m.take_pending().expect("both passes are parked");
        assert!(folded.tree.is_none());
        assert_eq!(
            ids(&folded),
            vec![1],
            "the div the first pass changed is gone by the second: only the body remains"
        );
    }

    /// `A11yTreeInputs` over `results` with no focus (the leaked locals live
    /// for the test).
    fn inputs_for_test(results: &BTreeMap<DomId, DomLayoutResult>) -> A11yTreeInputs<'_> {
        let scroll_manager: &'static ScrollManager = Box::leak(Box::new(ScrollManager::new()));
        let overrides: &'static BTreeMap<(DomId, NodeId), String> =
            Box::leak(Box::new(BTreeMap::new()));
        let title: &'static AzString = Box::leak(Box::new(AzString::from("t")));
        let hosts: &'static BTreeMap<DomId, (DomId, NodeId)> = Box::leak(Box::new(BTreeMap::new()));
        A11yTreeInputs {
            layout_results: results,
            scroll_manager,
            window_title: title,
            window_size: LogicalSize::new(800.0, 600.0),
            focused_node: None,
            hidpi_factor: 1.0,
            dirty_text_overrides: overrides,
            cursor_info: None,
            nested_dom_hosts: hosts,
            language: "",
            language_is_rtl: false,
            translate: None,
            dom_generations: None,
        }
    }

    fn container(children: &[u64]) -> Node {
        let mut n = Node::new(Role::GenericContainer);
        n.set_children(children.iter().map(|c| A11yNodeId(*c)).collect::<Vec<_>>());
        n
    }

    fn mirror(nodes: &[(u64, &[u64])]) -> A11yTreeMirror {
        A11yTreeMirror::default()
            .apply(&TreeUpdate {
                nodes: nodes.iter().map(|(id, cs)| (A11yNodeId(*id), container(cs))).collect(),
                tree: Some(accesskit::TreeInfo::new(A11yNodeId(0))),
                focus: A11yNodeId(0),
                tree_id: TreeId::ROOT,
            })
            .expect("a well-formed tree")
    }

    fn patch(nodes: &[(u64, &[u64])], focus: u64) -> TreeUpdate {
        TreeUpdate {
            nodes: nodes.iter().map(|(id, cs)| (A11yNodeId(*id), container(cs))).collect(),
            tree: None,
            focus: A11yNodeId(focus),
            tree_id: TreeId::ROOT,
        }
    }

    #[test]
    fn a_patch_applied_in_place_drops_what_it_cut_loose_and_keeps_a_moved_child() {
        // 0 > [1 > [3 > [4]], 2]
        let mut m = mirror(&[(0, &[1, 2]), (1, &[3]), (2, &[]), (3, &[4]), (4, &[])]);
        let removed = m
            .apply_patch_in_place(&patch(&[(0, &[2]), (2, &[4])], 2))
            .expect("a well-formed patch");
        assert_eq!(
            removed.iter().map(|id| id.0).collect::<Vec<_>>(),
            vec![1, 3],
            "1 and 3 leave; 4 moved under 2"
        );
        assert_eq!(
            m.children.keys().map(|id| id.0).collect::<Vec<_>>(),
            vec![0, 2, 4]
        );
        assert_eq!(m.children[&A11yNodeId(2)], vec![A11yNodeId(4)]);
    }

    #[test]
    fn a_patch_applied_in_place_is_refused_whole_and_changes_nothing() {
        let before = mirror(&[(0, &[1]), (1, &[])]);
        let mut m = before.clone();
        // Focus on the node the patch removes.
        assert!(m.apply_patch_in_place(&patch(&[(0, &[])], 1)).is_err());
        // A node the patch both updates and cuts loose.
        assert!(m
            .apply_patch_in_place(&patch(&[(0, &[]), (1, &[])], 0))
            .is_err());
        // An unknown child.
        assert!(m.apply_patch_in_place(&patch(&[(1, &[9])], 0)).is_err());
        assert_eq!(m, before, "a refused patch leaves the mirror as it was");
    }
}

// What the bridge says of a grid that takes several rows, of a row that is not selected and of a box that is mixed.
#[cfg(all(test, feature = "a11y"))]
#[path = "a11y_grid_test.rs"]
mod a11y_grid_test;

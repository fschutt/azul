//! DOM tree to CSS style tree cascading.
//!
//! Implements CSS selector matching (`matches_html_element`) and cascade-info
//! construction (`construct_html_cascade_tree`). Used by `styled_dom` and
//! `prop_cache` to resolve which CSS rules apply to each DOM node.

use alloc::vec::Vec;

use azul_css::{
    css::{
        AttributeMatchOp, CssAttributeSelector, CssContentGroup, CssNthChildSelector,
        CssNthChildSelector::{Even, Number, Odd, Pattern},
        CssPath, CssPathPseudoSelector, CssPathSelector,
    },
    dynamic_selector::PseudoStateType,
};

use crate::{
    dom::NodeData,
    id::{NodeDataContainer, NodeDataContainerRef, NodeHierarchyRef, NodeId},
    styled_dom::{NodeHierarchyItem, StyledNodeState},
    work_count::WorkCount,
};

/// Has all the necessary information about the style CSS path
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct CascadeInfo {
    /// Zero-based child index among siblings of the parent node.
    pub index_in_parent: u32,
    /// Whether this node is the last child of its parent (`:last-child`).
    pub is_last_child: bool,
}

impl_option!(
    CascadeInfo,
    OptionCascadeInfo,
    [Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

impl_vec!(
    CascadeInfo,
    CascadeInfoVec,
    CascadeInfoVecDestructor,
    CascadeInfoVecDestructorType,
    CascadeInfoVecSlice,
    OptionCascadeInfo
);
impl_vec_mut!(CascadeInfo, CascadeInfoVec);
impl_vec_debug!(CascadeInfo, CascadeInfoVec);
impl_vec_partialord!(CascadeInfo, CascadeInfoVec);
impl_vec_clone!(CascadeInfo, CascadeInfoVec, CascadeInfoVecDestructor);
impl_vec_partialeq!(CascadeInfo, CascadeInfoVec);

impl CascadeInfoVec {
    #[must_use]
    pub fn as_container(&self) -> NodeDataContainerRef<'_, CascadeInfo> {
        NodeDataContainerRef {
            internal: self.as_ref(),
        }
    }
}

/// Counters tracking selector-matching work performed during a cascade
/// (`CssPropertyCache::match_work`), excluded from cache equality.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MatchWork {
    /// How often [`matches_html_element_metered`] ran.
    pub(crate) attempts: WorkCount,
    /// How many earlier siblings the general sibling combinator (`~`) tried.
    pub(crate) sibling_steps: WorkCount,
}

/// Interaction states read by selector matching for compounds left of a rule's subject
/// (e.g. `.btn:hover` in `.btn:hover .ink`).
///
/// Subject pseudo-classes are handled per cascade pass, whereas ancestor/sibling states are
/// evaluated from each node's current state during the cascade (`StyledDom::restyle_nodes_state`).
#[derive(Debug, Clone, Copy)]
pub struct AncestorStates<'a> {
    /// Every node's flags, by node index. A node past the end is in no state.
    pub nodes: &'a [StyledNodeState],
    /// Whether the window is not the active one. `:backdrop` names that
    /// window state, so it holds for every node then.
    pub window_inactive: bool,
    /// Treats every interaction pseudo-class as active (used by generated content when
    /// deciding which host nodes require a `::before` / `::after` node).
    pub every_state: bool,
}

impl AncestorStates<'_> {
    /// Whether `node` is in the state `pseudo` names. Structural
    /// pseudo-classes are not states and never hold here.
    fn holds(&self, node: NodeId, pseudo: &CssPathPseudoSelector) -> bool {
        if self.every_state {
            return true;
        }
        if matches!(pseudo, CssPathPseudoSelector::Backdrop) {
            return self.window_inactive;
        }
        match (pseudo.dynamic_state(), self.nodes.get(node.index())) {
            (Some(ty), Some(state)) => crate::styled_dom::state_is_raised(state, ty),
            _ => false,
        }
    }
}

/// Returns if the style CSS path matches the DOM node (i.e. if the DOM node should be styled by
/// that element).
///
/// The compounds left of the subject are in no interaction state; the cascade passes the real
/// ones through [`matches_html_element_in`].
#[allow(clippy::needless_pass_by_value)] // owned azul value taken by value (public API / ownership-transfer convention)
#[must_use]
pub fn matches_html_element(
    css_path: &CssPath,
    node_id: NodeId,
    node_hierarchy: &NodeDataContainerRef<'_, NodeHierarchyItem>,
    node_data: &NodeDataContainerRef<'_, NodeData>,
    html_node_tree: &NodeDataContainerRef<'_, CascadeInfo>,
    expected_path_ending: Option<CssPathPseudoSelector>,
) -> bool {
    matches_html_element_in(
        css_path,
        node_id,
        node_hierarchy,
        node_data,
        html_node_tree,
        expected_path_ending,
        None,
    )
}

/// Like [`matches_html_element`], providing interaction states (`AncestorStates`) for
/// compounds left of the subject (e.g. `.btn:hover .ink`).
#[allow(clippy::needless_pass_by_value)] // owned azul value taken by value (public API / ownership-transfer convention)
#[must_use]
pub fn matches_html_element_in(
    css_path: &CssPath,
    node_id: NodeId,
    node_hierarchy: &NodeDataContainerRef<'_, NodeHierarchyItem>,
    node_data: &NodeDataContainerRef<'_, NodeData>,
    html_node_tree: &NodeDataContainerRef<'_, CascadeInfo>,
    expected_path_ending: Option<CssPathPseudoSelector>,
    ancestor_states: Option<AncestorStates<'_>>,
) -> bool {
    matches_html_element_remembering(
        css_path,
        node_id,
        node_hierarchy,
        node_data,
        html_node_tree,
        expected_path_ending,
        ancestor_states,
        None,
    )
}

/// Per-cascade memoization table for general sibling combinators (`~`).
///
/// Caches the nearest matching earlier sibling per `(rule_id, combinator_idx, node_id)` so
/// repeated sibling walks across non-matching elements stay O(n) rather than O(n^2).
#[derive(Debug, Default)]
pub struct GeneralSiblingMemo {
    nearest: alloc::collections::BTreeMap<(usize, usize, NodeId), Option<NodeId>>,
}

/// [`matches_html_element_in`] for a caller that matches many nodes against
/// the same rules: `sibling_memo` is its [`GeneralSiblingMemo`] and the
/// number it names `css_path` by.
#[allow(clippy::needless_pass_by_value)] // owned azul value taken by value (public API / ownership-transfer convention)
#[allow(clippy::too_many_arguments)] // the matcher's inputs plus the memo
#[must_use]
pub fn matches_html_element_remembering(
    css_path: &CssPath,
    node_id: NodeId,
    node_hierarchy: &NodeDataContainerRef<'_, NodeHierarchyItem>,
    node_data: &NodeDataContainerRef<'_, NodeData>,
    html_node_tree: &NodeDataContainerRef<'_, CascadeInfo>,
    expected_path_ending: Option<CssPathPseudoSelector>,
    ancestor_states: Option<AncestorStates<'_>>,
    sibling_memo: Option<(&mut GeneralSiblingMemo, usize)>,
) -> bool {
    matches_html_element_metered(
        css_path,
        node_id,
        node_hierarchy,
        node_data,
        html_node_tree,
        expected_path_ending,
        ancestor_states,
        sibling_memo,
        &MatchWork::default(),
    )
}

/// [`matches_html_element_remembering`], adding the matching it did to `work`: the cascade
/// passes the [`MatchWork`] of the cache it styles.
#[allow(clippy::needless_pass_by_value)] // owned azul value taken by value (public API / ownership-transfer convention)
#[allow(clippy::too_many_lines)] // large but cohesive: one branch per selector kind
#[allow(clippy::too_many_arguments)] // the matcher's inputs plus the memo and the meter
#[must_use]
pub(crate) fn matches_html_element_metered(
    css_path: &CssPath,
    node_id: NodeId,
    node_hierarchy: &NodeDataContainerRef<'_, NodeHierarchyItem>,
    node_data: &NodeDataContainerRef<'_, NodeData>,
    html_node_tree: &NodeDataContainerRef<'_, CascadeInfo>,
    expected_path_ending: Option<CssPathPseudoSelector>,
    ancestor_states: Option<AncestorStates<'_>>,
    mut sibling_memo: Option<(&mut GeneralSiblingMemo, usize)>,
    work: &MatchWork,
) -> bool {
    use self::CssGroupSplitReason::{AdjacentSibling, Children, DirectChildren, GeneralSibling};

    work.attempts.bump();

    if css_path.selectors.is_empty() {
        return false;
    }

    // Skip anonymous nodes - they are not part of the original DOM tree
    // and should not participate in CSS selector matching
    if node_data[node_id].is_anonymous() {
        return false;
    }

    // The selector groups, right to left, walked without collecting them:
    // this runs for every node x rule.
    let mut groups = CssGroupIterator::new(css_path.selectors.as_ref());

    // The rightmost group must match the target node directly.
    let Some((first_group, first_reason)) = groups.next() else {
        return false;
    };
    // `groups[0]` is always the rightmost subject group where interactive pseudo-classes
    // (`:hover`, `:focus`, `:active`) apply, even in multi-group selectors like `body > div:hover`.
    let is_last_content_group = true;
    if !selector_group_matches(
        first_group,
        html_node_tree[node_id],
        &node_data[node_id],
        node_id,
        expected_path_ending.as_ref(),
        is_last_content_group,
    ) {
        return false;
    }

    // Navigate from the target node upward/sideways through the DOM,
    // matching each remaining selector group with its combinator.
    let mut current_node = node_id;
    // The combinator to a group's right comes from the previous group's split reason.
    let mut combinator = first_reason;

    for (ordinal, (content_group, reason)) in groups.enumerate() {
        let this_combinator = combinator;
        combinator = reason;

        match this_combinator {
            DirectChildren => {
                // Child combinator `>`: match direct parent, or the host node for generated
                // content (`host > ::pseudo` from `crate::generated_content`).
                let parent = if matches!(
                    node_data[current_node].get_node_type(),
                    crate::dom::NodeType::FootnoteCall
                ) {
                    node_hierarchy[current_node].next_sibling_id()
                } else {
                    find_non_anonymous_parent(current_node, node_hierarchy, node_data)
                };
                match parent {
                    Some(p)
                        if left_group_matches(
                            content_group,
                            html_node_tree[p],
                            &node_data[p],
                            p,
                            ancestor_states,
                        ) =>
                    {
                        current_node = p;
                    }
                    _ => return false,
                }
            }
            Children => {
                // Search up ancestor chain for a match (descendant combinator ` `)
                let mut ancestor =
                    find_non_anonymous_parent(current_node, node_hierarchy, node_data);
                let mut found = false;
                while let Some(anc) = ancestor {
                    if left_group_matches(
                        content_group,
                        html_node_tree[anc],
                        &node_data[anc],
                        anc,
                        ancestor_states,
                    ) {
                        current_node = anc;
                        found = true;
                        break;
                    }
                    ancestor = find_non_anonymous_parent(anc, node_hierarchy, node_data);
                }
                if !found {
                    return false;
                }
            }
            AdjacentSibling => {
                // Immediate previous sibling must match (adjacent sibling `+`)
                let sibling =
                    find_non_anonymous_prev_sibling(current_node, node_hierarchy, node_data);
                match sibling {
                    Some(s)
                        if left_group_matches(
                            content_group,
                            html_node_tree[s],
                            &node_data[s],
                            s,
                            ancestor_states,
                        ) =>
                    {
                        current_node = s;
                    }
                    _ => return false,
                }
            }
            GeneralSibling => {
                // Search previous siblings for a match (general sibling `~`):
                // the nearest one, remembered for this node and for every
                // sibling the search passes (`GeneralSiblingMemo`).
                let key = |node: NodeId, memo: &(&mut GeneralSiblingMemo, usize)| {
                    (memo.1, ordinal, node)
                };
                let known = sibling_memo
                    .as_ref()
                    .and_then(|memo| memo.0.nearest.get(&key(current_node, memo)).copied());
                let found = known.map_or_else(|| {
                    let mut sibling =
                        find_non_anonymous_prev_sibling(current_node, node_hierarchy, node_data);
                    let mut found = None;
                    // The siblings passed: none of them matches, so each has
                    // the answer this search ends with.
                    let mut passed: Vec<NodeId> = Vec::new();
                    while let Some(sib) = sibling {
                        work.sibling_steps.bump();
                        if left_group_matches(
                            content_group,
                            html_node_tree[sib],
                            &node_data[sib],
                            sib,
                            ancestor_states,
                        ) {
                            found = Some(sib);
                            break;
                        }
                        if let Some(memo) = sibling_memo.as_ref() {
                            if let Some(known) = memo.0.nearest.get(&key(sib, memo)) {
                                found = *known;
                                break;
                            }
                            passed.push(sib);
                        }
                        sibling = find_non_anonymous_prev_sibling(sib, node_hierarchy, node_data);
                    }
                    if let Some(memo) = sibling_memo.as_mut() {
                        let rule = memo.1;
                        memo.0.nearest.insert((rule, ordinal, current_node), found);
                        for sib in passed {
                            memo.0.nearest.insert((rule, ordinal, sib), found);
                        }
                    }
                    found
                }, |known| known);
                match found {
                    Some(sib) => current_node = sib,
                    None => return false,
                }
            }
        }
    }

    true
}

/// Find the first non-anonymous parent of a node.
fn find_non_anonymous_parent(
    node_id: NodeId,
    node_hierarchy: &NodeDataContainerRef<'_, NodeHierarchyItem>,
    node_data: &NodeDataContainerRef<'_, NodeData>,
) -> Option<NodeId> {
    let mut next = node_hierarchy[node_id].parent_id();
    while let Some(n) = next {
        if !node_data[n].is_anonymous() {
            return Some(n);
        }
        next = node_hierarchy[n].parent_id();
    }
    None
}

/// Returns `true` if `node_data` is an element sibling (excluding text and generated content,
/// so e.g. `ul::before` does not shift `:first-child` on `li`).
const fn is_element_sibling(node_data: &NodeData) -> bool {
    !node_data.is_text_node() && !node_data.is_generated_content()
}

/// Returns the first preceding element sibling for `+`/`~` combinators, skipping
/// anonymous, text, and generated-content nodes (Selectors Level 4 section 15.2).
fn find_non_anonymous_prev_sibling(
    node_id: NodeId,
    node_hierarchy: &NodeDataContainerRef<'_, NodeHierarchyItem>,
    node_data: &NodeDataContainerRef<'_, NodeData>,
) -> Option<NodeId> {
    let mut next = node_hierarchy[node_id].previous_sibling_id();
    while let Some(n) = next {
        if !node_data[n].is_anonymous() && is_element_sibling(&node_data[n]) {
            return Some(n);
        }
        next = node_hierarchy[n].previous_sibling_id();
    }
    None
}

/// Iterates over a `CssPath` in reverse (right-to-left) compound selector groups
/// (for example, `"body > .foo.main > #baz"` yields `["#baz", ".foo.main", "body"]`).
#[derive(Debug)]
pub struct CssGroupIterator<'a> {
    pub css_path: &'a [CssPathSelector],
    current_idx: usize,
    last_reason: CssGroupSplitReason,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum CssGroupSplitReason {
    /// ".foo .main" - match any children
    Children,
    /// ".foo > .main" - match only direct children
    DirectChildren,
    /// ".foo + .main" - match adjacent sibling (immediately preceding)
    AdjacentSibling,
    /// ".foo ~ .main" - match general sibling (any preceding sibling)
    GeneralSibling,
}

impl<'a> CssGroupIterator<'a> {
    #[must_use]
    pub const fn new(css_path: &'a [CssPathSelector]) -> Self {
        let initial_len = css_path.len();
        Self {
            css_path,
            current_idx: initial_len,
            last_reason: CssGroupSplitReason::Children,
        }
    }
}

impl<'a> Iterator for CssGroupIterator<'a> {
    type Item = (CssContentGroup<'a>, CssGroupSplitReason);

    fn next(&mut self) -> Option<(CssContentGroup<'a>, CssGroupSplitReason)> {
        use self::CssPathSelector::{AdjacentSibling, Children, DirectChildren, GeneralSibling};

        let end = self.current_idx;
        let mut new_idx = end;

        if new_idx == 0 {
            return None;
        }

        while new_idx != 0 {
            match self.css_path.get(new_idx - 1)? {
                Children => {
                    self.last_reason = CssGroupSplitReason::Children;
                    break;
                }
                DirectChildren => {
                    self.last_reason = CssGroupSplitReason::DirectChildren;
                    break;
                }
                AdjacentSibling => {
                    self.last_reason = CssGroupSplitReason::AdjacentSibling;
                    break;
                }
                GeneralSibling => {
                    self.last_reason = CssGroupSplitReason::GeneralSibling;
                    break;
                }
                _ => {}
            }
            new_idx -= 1;
        }

        // A group is a contiguous run of the path: borrowed, not collected.
        // Selector matching runs this for every node x rule, and the Vec it
        // built per group was most of a 300-contact list's restyle.
        let current_path = &self.css_path[new_idx..end];

        if new_idx == 0 {
            if current_path.is_empty() {
                None
            } else {
                // Last element of path
                self.current_idx = 0;
                Some((current_path, self.last_reason))
            }
        } else {
            // skip the "Children | DirectChildren" element itself
            self.current_idx = new_idx - 1;
            Some((current_path, self.last_reason))
        }
    }
}

/// Computes each node's 1-based element index and sibling-last flags ([`CascadeInfo`])
/// for structural pseudo-classes.
///
/// Expects `node_depths_sorted` in parent-before-child order and consistent bidirectional
/// sibling links in `node_hierarchy`.
#[must_use]
pub fn construct_html_cascade_tree(
    node_hierarchy: &NodeHierarchyRef<'_>,
    node_depths_sorted: &[(usize, NodeId)],
    node_data: &NodeDataContainerRef<'_, NodeData>,
) -> NodeDataContainer<CascadeInfo> {
    construct_html_cascade_tree_metered(node_hierarchy, node_depths_sorted, node_data, &mut 0)
}

/// [`construct_html_cascade_tree`], adding the sibling links it followed to `sibling_steps`:
/// what the size sweep of the tests reads to say a parent of many children is walked once, not
/// once per child that has children.
#[must_use]
pub(crate) fn construct_html_cascade_tree_metered(
    node_hierarchy: &NodeHierarchyRef<'_>,
    node_depths_sorted: &[(usize, NodeId)],
    node_data: &NodeDataContainerRef<'_, NodeData>,
    sibling_steps: &mut u64,
) -> NodeDataContainer<CascadeInfo> {
    let mut nodes = (0..node_hierarchy.len())
        .map(|_| CascadeInfo {
            index_in_parent: 0,
            is_last_child: false,
        })
        .collect::<Vec<_>>();
    // How many element siblings stand before each node, as the walk over
    // its parent's children below counted them; `None` until that walk has
    // run (the root, a list that names a node before its parent).
    let mut elements_before: Vec<Option<u32>> = alloc::vec![None; node_hierarchy.len()];

    for (_depth, parent_id) in node_depths_sorted {
        // Selectors Level 4 section 13: count only element siblings for `index_in_parent`.
        // Reuse the running count from the parent's child walk to stay O(n) rather than O(k^2).
        let counted_before = elements_before.get(parent_id.index()).copied().flatten();
        let element_index_in_parent = counted_before.map_or_else(|| parent_id
                .preceding_siblings(node_hierarchy)
                .inspect(|_| *sibling_steps += 1)
                .filter(|sib_id| is_element_sibling(&node_data[*sib_id]))
                .count(), |before| before as usize + usize::from(is_element_sibling(&node_data[*parent_id])));

        let parent_html_matcher = CascadeInfo {
            index_in_parent: u32::try_from(element_index_in_parent.saturating_sub(1))
                .unwrap_or(u32::MAX),
            // Necessary for :last selectors — find last element sibling
            is_last_child: {
                let mut is_last_element = true;
                let mut next = node_hierarchy[*parent_id].next_sibling;
                while let Some(sib_id) = next {
                    *sibling_steps += 1;
                    if is_element_sibling(&node_data[sib_id]) {
                        is_last_element = false;
                        break;
                    }
                    next = node_hierarchy[sib_id].next_sibling;
                }
                is_last_element
            },
        };

        nodes[parent_id.index()] = parent_html_matcher;

        // Count only element children for index_in_parent
        let mut element_idx: u32 = 0;
        for child_id in parent_id.children(node_hierarchy) {
            *sibling_steps += 1;
            let is_text = !is_element_sibling(&node_data[child_id]);

            // Find whether this is the last element child (skip trailing text nodes)
            let is_last_element_child = if is_text {
                false
            } else {
                let mut is_last = true;
                let mut next = node_hierarchy[child_id].next_sibling;
                while let Some(sib_id) = next {
                    *sibling_steps += 1;
                    if is_element_sibling(&node_data[sib_id]) {
                        is_last = false;
                        break;
                    }
                    next = node_hierarchy[sib_id].next_sibling;
                }
                is_last
            };

            let child_html_matcher = CascadeInfo {
                index_in_parent: element_idx,
                is_last_child: is_last_element_child,
            };

            nodes[child_id.index()] = child_html_matcher;
            if let Some(before) = elements_before.get_mut(child_id.index()) {
                *before = Some(element_idx);
            }

            if !is_text {
                element_idx += 1;
            }
        }
    }

    NodeDataContainer { internal: nodes }
}

/// Returns the first class name required by the rightmost subject compound of `path`,
/// or `None` if the subject names no class.
fn subject_class(path: &CssPath) -> Option<&str> {
    let (subject, _) = CssGroupIterator::new(path.selectors.as_ref()).next()?;
    subject.iter().find_map(|selector| match selector {
        CssPathSelector::Class(class) => Some(class.as_str()),
        _ => None,
    })
}

/// Pre-filters stylesheet rules per node by [`CssPathSelector::Root`] subtree scope and
/// [`subject_class`] while preserving cascade declaration order.
///
/// Call [`Self::candidates_into`] in ascending `NodeId` order so active subtree scopes can be
/// entered and exited incrementally.
pub(crate) struct SubjectRuleIndex<'a> {
    /// The rules that can match anywhere and whose subject names no class,
    /// ascending.
    unscoped: Vec<usize>,
    /// The rules that can match anywhere, by the class their subject names,
    /// ascending per class.
    unscoped_by_class: alloc::collections::BTreeMap<&'a str, Vec<usize>>,
    /// `(first node, last node, rule, class of its subject)` of every scoped
    /// rule, by first node.
    scoped: Vec<(usize, usize, usize, Option<&'a str>)>,
    /// How many entries of `scoped` the walk has entered.
    entered: usize,
    /// `(last node, rule)` of the entered scoped rules without a class that
    /// the walk is still inside.
    active: Vec<(usize, usize)>,
    /// `(last_node, rule)` of active scoped rules keyed by class; expired scopes are pruned
    /// when queried by a node carrying that class.
    active_by_class: alloc::collections::BTreeMap<&'a str, Vec<(usize, usize)>>,
}

impl<'a> SubjectRuleIndex<'a> {
    /// The index of `paths`, the rules in cascade order (a rule is its
    /// position in `paths`), over the tree `hierarchy`.
    pub(crate) fn new(
        paths: impl Iterator<Item = &'a CssPath>,
        hierarchy: &NodeDataContainerRef<'_, NodeHierarchyItem>,
    ) -> Self {
        let mut unscoped = Vec::new();
        let mut unscoped_by_class: alloc::collections::BTreeMap<&'a str, Vec<usize>> =
            alloc::collections::BTreeMap::new();
        let mut scoped = Vec::new();
        for (rule, path) in paths.enumerate() {
            let class = subject_class(path);
            match (subject_range(path, hierarchy), class) {
                (Some((first, last)), class) => scoped.push((first, last, rule, class)),
                (None, Some(class)) => unscoped_by_class.entry(class).or_default().push(rule),
                (None, None) => unscoped.push(rule),
            }
        }
        scoped.sort_unstable_by_key(|&(first, last, rule, _)| (first, last, rule));
        Self {
            unscoped,
            unscoped_by_class,
            scoped,
            entered: 0,
            active: Vec::new(),
            active_by_class: alloc::collections::BTreeMap::new(),
        }
    }

    /// The rules the node `node` (its data: `data`) can match, in rule
    /// order, into `out`. Nodes must be asked for in ascending order: a
    /// scope the walk has left is not entered again.
    pub(crate) fn candidates_into(&mut self, node: usize, data: &NodeData, out: &mut Vec<usize>) {
        while let Some(&(first, last, rule, class)) = self.scoped.get(self.entered) {
            if first > node {
                break;
            }
            match class {
                Some(class) => self
                    .active_by_class
                    .entry(class)
                    .or_default()
                    .push((last, rule)),
                None => self.active.push((last, rule)),
            }
            self.entered += 1;
        }
        self.active.retain(|&(last, _)| last >= node);

        out.clear();
        out.extend_from_slice(&self.unscoped);
        let ascending = out.len();
        out.extend(self.active.iter().map(|&(_, rule)| rule));
        for class in data.attributes().iter().filter_map(|attr| attr.as_class()) {
            if let Some(rules) = self.unscoped_by_class.get(class) {
                out.extend_from_slice(rules);
            }
            if let Some(rules) = self.active_by_class.get_mut(class) {
                rules.retain(|&(last, _)| last >= node);
                out.extend(rules.iter().map(|&(_, rule)| rule));
            }
        }
        if out.len() > ascending {
            // Rule order is cascade order; a class the node lists twice
            // offers its rules twice.
            out.sort_unstable();
            out.dedup();
        }
    }
}

/// Returns the inclusive `(first, last)` node range where `path`'s subject can match from a
/// leading `Root(range)` selector, or `None` if unscoped (e.g. across sibling combinators).
fn subject_range(
    path: &CssPath,
    hierarchy: &NodeDataContainerRef<'_, NodeHierarchyItem>,
) -> Option<(usize, usize)> {
    let is_combinator = |s: &CssPathSelector| {
        matches!(
            s,
            CssPathSelector::Children
                | CssPathSelector::DirectChildren
                | CssPathSelector::AdjacentSibling
                | CssPathSelector::GeneralSibling
        )
    };
    let selectors = path.selectors.as_ref();
    let (at, range) = selectors.iter().enumerate().find_map(|(i, s)| match s {
        CssPathSelector::Root(range) => Some((i, *range)),
        _ => None,
    })?;
    if !selectors[at + 1..].iter().any(is_combinator) {
        return Some((range.start, range.end));
    }
    let sibling = selectors.iter().any(|s| {
        matches!(
            s,
            CssPathSelector::AdjacentSibling | CssPathSelector::GeneralSibling
        )
    });
    if sibling {
        return None;
    }
    if range.start >= hierarchy.len() {
        // Empty range cannot match any descendant node.
        return Some((range.start, range.start));
    }
    let last = range.start + hierarchy.subtree_len(NodeId::new(range.start));
    (range.end <= last).then_some((range.start, last))
}

/// Checks whether the trailing selector in `path` matches `target` (or lacks an
/// interactive pseudo-selector when `target` is `None`).
///
/// Limitation: only inspects the final selector, so compound selectors like
/// `div:hover:first-child` only test the trailing pseudo-selector.
#[inline]
#[must_use]
pub fn rule_ends_with(path: &CssPath, target: Option<CssPathPseudoSelector>) -> bool {
    // Helper to check if a pseudo-selector is "interactive" (requires user interaction state)
    // vs "structural" (based on DOM structure only): the one mapping of the
    // crate, `CssPathPseudoSelector::dynamic_state`.
    const fn is_interactive_pseudo(p: &CssPathPseudoSelector) -> bool {
        p.dynamic_state().is_some()
    }

    let Some(last) = path.selectors.as_ref().last() else {
        return false;
    };
    target.map_or_else(
        || match last {
            // Only reject interactive pseudo-selectors (hover, active, focus).
            // Structural pseudo-selectors (nth-child, first, last) should be allowed.
            CssPathSelector::PseudoSelector(p) => !is_interactive_pseudo(p),
            _ => true,
        },
        |s| matches!(last, CssPathSelector::PseudoSelector(q) if *q == s),
    )
}

/// Returns `true` when `selectors` contains a node-only `Root([owner, owner])` scope
/// (inline `with_css` rules), allowing universal `*` rules to style text nodes directly.
fn scoped_to_self(selectors: &[CssPathSelector], node_id: NodeId) -> bool {
    selectors.iter().any(|s| {
        matches!(s, CssPathSelector::Root(r)
            if r.start == r.end && r.start == node_id.index())
    })
}

/// Matches a compound selector left of the rule's subject, checking interaction
/// pseudo-classes against `states` for `node_id`.
fn left_group_matches(
    selectors: &[CssPathSelector],
    html_node: CascadeInfo,
    node_data: &NodeData,
    node_id: NodeId,
    states: Option<AncestorStates<'_>>,
) -> bool {
    let node_scoped_to_self = scoped_to_self(selectors, node_id);
    selectors.iter().all(|selector| match selector {
        CssPathSelector::PseudoSelector(p) if p.dynamic_state().is_some() => {
            states.is_some_and(|s| s.holds(node_id, p))
        }
        _ => match_single_selector(
            selector,
            html_node,
            node_data,
            node_id,
            None,
            false,
            node_scoped_to_self,
        ),
    })
}

/// One bit per `PseudoStateType`, for the masks below.
#[must_use]
pub(crate) const fn state_bit(ty: PseudoStateType) -> u32 {
    1 << (ty as u32)
}

/// Bitmask of interaction states referenced in compounds left of `path`'s subject.
#[must_use]
pub(crate) fn left_state_bits(path: &CssPath) -> u32 {
    let mut groups = CssGroupIterator::new(path.selectors.as_ref());
    let _subject = groups.next();
    groups
        .flat_map(|(group, _)| group.iter())
        .filter_map(|s| match s {
            CssPathSelector::PseudoSelector(p) => p.dynamic_state(),
            _ => None,
        })
        .fold(0, |bits, ty| bits | state_bit(ty))
}

/// Returns `true` if `node_id` matches any compound left of `path`'s subject that references
/// `state` (ignoring interaction flags).
#[must_use]
pub(crate) fn can_anchor(
    path: &CssPath,
    state: PseudoStateType,
    node_id: NodeId,
    html_node: CascadeInfo,
    node_data: &NodeData,
) -> bool {
    let mut groups = CssGroupIterator::new(path.selectors.as_ref());
    let _subject = groups.next();
    groups.any(|(group, _)| {
        let names_state = group.iter().any(|s| {
            matches!(s, CssPathSelector::PseudoSelector(p) if p.dynamic_state() == Some(state))
        });
        if !names_state {
            return false;
        }
        let scoped = scoped_to_self(group, node_id);
        group.iter().all(|s| match s {
            CssPathSelector::PseudoSelector(p) if p.dynamic_state().is_some() => true,
            _ => match_single_selector(s, html_node, node_data, node_id, None, false, scoped),
        })
    })
}

/// Whether `path` reaches its subject through a sibling combinator, so that
/// a state change of its anchor can restyle a node beside it, not only the
/// nodes below it.
#[must_use]
pub(crate) fn has_sibling_combinator(path: &CssPath) -> bool {
    path.selectors.as_ref().iter().any(|s| {
        matches!(
            s,
            CssPathSelector::AdjacentSibling | CssPathSelector::GeneralSibling
        )
    })
}

/// Returns `true` if `path` uses `:first-child`, `:last-child`, or `:nth-child`
/// ([`CascadeInfo`]-dependent structural pseudo-classes).
#[must_use]
pub(crate) fn has_structural_pseudo(path: &CssPath) -> bool {
    path.selectors.as_ref().iter().any(|s| {
        matches!(
            s,
            CssPathSelector::PseudoSelector(
                CssPathPseudoSelector::First
                    | CssPathPseudoSelector::Last
                    | CssPathPseudoSelector::NthChild(_)
            )
        )
    })
}

/// Matches all selectors in a single compound group (without combinators) against `node_id`.
fn selector_group_matches(
    selectors: &[CssPathSelector],
    html_node: CascadeInfo,
    node_data: &NodeData,
    node_id: NodeId,
    expected_path_ending: Option<&CssPathPseudoSelector>,
    is_last_content_group: bool,
) -> bool {
    let node_scoped_to_self = scoped_to_self(selectors, node_id);
    selectors.iter().all(|selector| {
        match_single_selector(
            selector,
            html_node,
            node_data,
            node_id,
            expected_path_ending,
            is_last_content_group,
            node_scoped_to_self,
        )
    })
}

/// Matches a single CSS selector against a DOM node.
fn match_single_selector(
    selector: &CssPathSelector,
    html_node: CascadeInfo,
    node_data: &NodeData,
    node_id: NodeId,
    expected_path_ending: Option<&CssPathPseudoSelector>,
    is_last_content_group: bool,
    node_scoped_to_self: bool,
) -> bool {
    use self::CssPathSelector::{
        AdjacentSibling, Attribute, Children, Class, DirectChildren, GeneralSibling, Global, Id,
        PseudoSelector, Root, Type,
    };

    match selector {
        // Universal `*` matches elements only (not text nodes or generated content),
        // except inline-scoped bare `with_css` rules targeting `node_id` itself (`node_scoped_to_self`).
        Global => {
            (!node_data.is_text_node() && !node_data.is_generated_content())
                || node_scoped_to_self
        }
        // `Root(range)` scopes rules to `[start, start]` (bare `with_css` inline rules) or
        // `[start, end]` (component stylesheets via `add_component_css`).
        Root(range) => range.contains(node_id.index()),
        Type(t) => node_data.get_node_type().get_path() == *t,
        Class(c) => node_data.has_class(c.as_str()),
        Id(id) => node_data.has_id(id.as_str()),
        // `:root` matches `NodeId::ZERO` (handled here because it needs `node_id`).
        PseudoSelector(CssPathPseudoSelector::Root) => node_id.index() == 0,
        PseudoSelector(p) => {
            match_pseudo_selector(p, html_node, expected_path_ending, is_last_content_group)
        }
        Attribute(a) => match_attribute_selector(a, node_data),
        DirectChildren | Children | AdjacentSibling | GeneralSibling => false,
    }
}

/// Matches an attribute selector against `node_data`, checking across all entries for
/// multi-valued attributes such as `class`.
fn match_attribute_selector(sel: &CssAttributeSelector, node_data: &NodeData) -> bool {
    let name = sel.name.as_str();
    let target = sel.value.as_ref().map(azul_css::AzString::as_str);

    let check = |actual: &str| -> bool {
        match (&sel.op, target) {
            (AttributeMatchOp::Exists, _) => true,
            (AttributeMatchOp::Eq, Some(t)) => actual == t,
            (AttributeMatchOp::Includes, Some(t)) => {
                if t.is_empty() || t.contains(char::is_whitespace) {
                    return false;
                }
                actual.split_whitespace().any(|word| word == t)
            }
            (AttributeMatchOp::DashMatch, Some(t)) => {
                actual == t || actual.starts_with(&alloc::format!("{t}-"))
            }
            (AttributeMatchOp::Prefix, Some(t)) => !t.is_empty() && actual.starts_with(t),
            (AttributeMatchOp::Suffix, Some(t)) => !t.is_empty() && actual.ends_with(t),
            (AttributeMatchOp::Substring, Some(t)) => !t.is_empty() && actual.contains(t),
            // Operator with a missing value (parser should reject these — be defensive).
            (_, None) => false,
        }
    };

    for attr in node_data.attributes() {
        if attr.name() != name {
            continue;
        }
        if check(attr.value().as_str()) {
            return true;
        }
    }

    false
}

/// Matches a pseudo-selector (:first, :last, :nth-child, :hover, etc.) against a node.
fn match_pseudo_selector(
    pseudo: &CssPathPseudoSelector,
    html_node: CascadeInfo,
    expected_path_ending: Option<&CssPathPseudoSelector>,
    is_last_content_group: bool,
) -> bool {
    match pseudo {
        CssPathPseudoSelector::First => match_first_child(html_node),
        CssPathPseudoSelector::Last => match_last_child(html_node),
        CssPathPseudoSelector::NthChild(pattern) => match_nth_child(html_node, pattern),
        CssPathPseudoSelector::Hover => match_interactive_pseudo(
            &CssPathPseudoSelector::Hover,
            expected_path_ending,
            is_last_content_group,
        ),
        CssPathPseudoSelector::Active => match_interactive_pseudo(
            &CssPathPseudoSelector::Active,
            expected_path_ending,
            is_last_content_group,
        ),
        CssPathPseudoSelector::Focus => match_interactive_pseudo(
            &CssPathPseudoSelector::Focus,
            expected_path_ending,
            is_last_content_group,
        ),
        CssPathPseudoSelector::SeatFocus => match_interactive_pseudo(
            &CssPathPseudoSelector::SeatFocus,
            expected_path_ending,
            is_last_content_group,
        ),
        CssPathPseudoSelector::FocusVisible => match_interactive_pseudo(
            &CssPathPseudoSelector::FocusVisible,
            expected_path_ending,
            is_last_content_group,
        ),
        CssPathPseudoSelector::FocusWithin => match_interactive_pseudo(
            &CssPathPseudoSelector::FocusWithin,
            expected_path_ending,
            is_last_content_group,
        ),
        CssPathPseudoSelector::Backdrop => match_interactive_pseudo(
            &CssPathPseudoSelector::Backdrop,
            expected_path_ending,
            is_last_content_group,
        ),
        CssPathPseudoSelector::Dragging => match_interactive_pseudo(
            &CssPathPseudoSelector::Dragging,
            expected_path_ending,
            is_last_content_group,
        ),
        CssPathPseudoSelector::DragOver => match_interactive_pseudo(
            &CssPathPseudoSelector::DragOver,
            expected_path_ending,
            is_last_content_group,
        ),
        CssPathPseudoSelector::Lang(lang) => {
            // :lang() is matched via DynamicSelector at runtime, not during CSS cascade
            // During cascade, we just check if this is the expected ending
            if let Some(CssPathPseudoSelector::Lang(expected_lang)) = expected_path_ending {
                return lang == expected_lang;
            }
            // If not specifically looking for :lang, it doesn't match structurally
            false
        }
        // `::placeholder` only matches when specifically requested via `expected_path_ending`.
        CssPathPseudoSelector::Placeholder => match_interactive_pseudo(
            &CssPathPseudoSelector::Placeholder,
            expected_path_ending,
            is_last_content_group,
        ),
        // `:root` is matched in `match_single_selector` (it needs `node_id`), so it
        // never reaches here — return false defensively.
        CssPathPseudoSelector::Root => false,
    }
}

/// Returns true if the node is the first child of its parent.
const fn match_first_child(html_node: CascadeInfo) -> bool {
    html_node.index_in_parent == 0
}

/// Returns true if the node is the last child of its parent.
const fn match_last_child(html_node: CascadeInfo) -> bool {
    html_node.is_last_child
}

/// Matches :nth-child(n), :nth-child(even), :nth-child(odd), or :nth-child(An+B) patterns.
fn match_nth_child(html_node: CascadeInfo, pattern: &CssNthChildSelector) -> bool {
    use azul_css::css::CssNthChildPattern;

    // nth-child is 1-indexed, index_in_parent is 0-indexed
    let index = html_node.index_in_parent + 1;

    match pattern {
        Number(n) => index == *n,
        Even => index.is_multiple_of(2),
        Odd => index % 2 == 1,
        Pattern(CssNthChildPattern {
            pattern_repeat,
            offset,
        }) => {
            if *pattern_repeat == 0 {
                index == *offset
            } else {
                index >= *offset && (index - offset).is_multiple_of(*pattern_repeat)
            }
        }
    }
}

/// Matches interactive pseudo-selectors (:hover, :active, :focus).
/// These only apply if they appear in the last content group of the CSS path.
fn match_interactive_pseudo(
    pseudo: &CssPathPseudoSelector,
    expected_path_ending: Option<&CssPathPseudoSelector>,
    is_last_content_group: bool,
) -> bool {
    is_last_content_group && expected_path_ending == Some(pseudo)
}

#[cfg(test)]
#[path = "style_test.rs"]
mod style_test;

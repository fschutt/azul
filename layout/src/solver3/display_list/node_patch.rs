//! One node's background, border and shadows painted again INTO a display list that is kept.
//!
//! A `:hover { background }` on one label of a map changes what ONE paint call of the
//! build emits: the node's background-and-border run (`EmitPhase::BgBorder`). The list was
//! built again whole for it - 12,470 nodes walked, 17,495 items emitted - on every enter
//! and every leave. Here the run alone is painted, by the build's own function
//! (`DisplayListGenerator::paint_node_background_and_border_inner`), and put where the
//! build puts it:
//!
//! - in place of the node's run, when the list holds one (a leave: the hover colour goes;
//!   an enter over a label that has a background of its own);
//! - right before the first item of the node's CONTENT run, when the node painted no
//!   background or border before (the item a colour that was transparent needs: the
//!   insert). The build paints a box's background-and-border run, then - for that box -
//!   its scroll hit area, its clip and scroll frames, the stacking contexts below it, its
//!   selection and its placeholder prompt, then its content run. [`plan`] asks the build's
//!   own functions whether any of those emits something for the box; when none does, the
//!   two runs are neighbours and the place is known.
//!
//! Everything else is a reason to build the list again, which the caller does when
//! [`plan`] or [`locate`] answer `None`: a box painted in several pieces or by another box
//! (an inline box on a line, a table part, the canvas' root, a list marker, an SVG shape's
//! stroke), a box in a named flow, a box inside an opacity group (the group's bounds are
//! what it paints), a run that did not change (the decorations are painted somewhere this
//! patch does not look).
//!
//! What a node's background changes beyond its own run is the PROOF of the text below it
//! ([`DisplayList::uniform_text_bgs`]): a run that had one gets the proof a build gives it
//! now, as a copied run does (`try_copy_cached_run`); a run without one keeps none, which
//! every renderer paints correctly (the proof is only a faster path).
//!
//! A restyle that changes the colour of texts (a link under the pointer) paints those texts and what else is drawn in
//! their colour: [`painted_in_the_colour_of`] names them, [`plan_texts`] paints them as it does for an edit.

// A part of the module above, split out of it: it takes the names of that module, and its tests take more of them.
#[allow(clippy::wildcard_imports)]
use super::*;

/// How many boxes below a restyled node are looked at for the text runs whose proven
/// background the node's own background can change. A node with more is built again
/// with its list.
const MAX_SUBTREE: usize = 256;

/// What of a box's own run of the list a restyle changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoxPaint {
    /// Its background and nothing else: one colour that is bound to the node's key changes by the key's value.
    Background,
    /// The colour of its border or its shadows, with the background or without: the run is painted.
    Decorations,
}

/// What a restyle paints in another way, by the piece of a list that holds it.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct RestylePaint {
    /// The nodes whose own background, border or shadow is another.
    pub(crate) boxes: BTreeMap<NodeId, BoxPaint>,
    /// The nodes whose text colour is another.
    pub(crate) inks: Vec<NodeId>,
}

impl RestylePaint {
    /// `None` for a restyle with a property a list shows in more places than these.
    pub(crate) fn of(changed: &azul_core::events::RestyleNodes) -> Option<Self> {
        use azul_css::props::property::CssPropertyType as Ty;

        let mut paint = Self::default();
        for (node, changes) in changed {
            for change in changes {
                let (now, before) = (change.current_prop.get_type(), change.previous_prop.get_type());
                for ty in [now, before] {
                    let what = match ty {
                        ty if azul_core::diff::paints_nothing(ty) => continue,
                        Ty::TextColor => {
                            if paint.inks.last() != Some(node) {
                                paint.inks.push(*node);
                            }
                            continue;
                        }
                        Ty::BackgroundContent | Ty::BackgroundColor => BoxPaint::Background,
                        Ty::BackgroundPosition
                        | Ty::BackgroundSize
                        | Ty::BackgroundRepeat
                        | Ty::BorderTopColor
                        | Ty::BorderRightColor
                        | Ty::BorderBottomColor
                        | Ty::BorderLeftColor
                        | Ty::BoxShadowTop
                        | Ty::BoxShadowRight
                        | Ty::BoxShadowBottom
                        | Ty::BoxShadowLeft => BoxPaint::Decorations,
                        _ => return None,
                    };
                    match (paint.boxes.get(node).copied(), what) {
                        (Some(BoxPaint::Decorations), BoxPaint::Background) => {}
                        (_, what) => {
                            paint.boxes.insert(*node, what);
                        }
                    }
                }
            }
        }
        Some(paint)
    }
}

/// What of a page is painted in the text colour of some nodes.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ReachOfInk {
    /// The boxes with the lines their text is on.
    pub(crate) texts: std::collections::BTreeSet<usize>,
    /// The nodes with a border or a background in the colour of their text.
    pub(crate) boxes: Vec<NodeId>,
}

/// What is painted in the text colour of `nodes`: of each of them and of everything inside it, which inherits it.
/// (What has a colour of its own is painted again as it is.) `None` when that is more than a few boxes, or something no
/// piece of a list holds alone (an icon drawn in the text colour, a shape): the caller builds the list.
pub(crate) fn painted_in_the_colour_of(
    styled_dom: &StyledDom,
    tree: &LayoutTree,
    nodes: &[NodeId],
) -> Option<ReachOfInk> {
    use crate::solver3::getters::{what_is_in_the_text_colour, InTheTextColour};

    let mut reach = ReachOfInk::default();
    let mut seen: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
    let mut open: Vec<usize> = Vec::new();
    let hierarchy = styled_dom.node_hierarchy.as_container();
    let states = styled_dom.styled_nodes.as_container();
    for node in nodes {
        if let Some(boxes) = tree.dom_to_layout.get(node) {
            open.extend(boxes.iter().map(|at| at.index()));
            continue;
        }
        // A node without a box: a text on the lines of a box around it, or nothing that is shown.
        let mut around = hierarchy.get(*node).and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id);
        while let Some(at) = around {
            if let Some(boxes) = tree.dom_to_layout.get(&at) {
                reach.texts.extend(boxes.iter().filter_map(|at| tree.owning_ifc_root(at.index())));
                break;
            }
            around = hierarchy.get(at).and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id);
        }
    }
    while let Some(at) = open.pop() {
        if !seen.insert(at) {
            continue;
        }
        if seen.len() > MAX_SUBTREE {
            return None;
        }
        reach.texts.extend(tree.owning_ifc_root(at));
        open.extend_from_slice(tree.children(at));
        let Some(node) = tree.get(LayoutNodeId::new(at)).and_then(|hot| hot.dom_node_id) else {
            continue;
        };
        let state = states.get(node)?.styled_node_state;
        match what_is_in_the_text_colour(styled_dom, node, &state) {
            InTheTextColour::ItsText => {}
            InTheTextColour::ItsBoxToo => reach.boxes.push(node),
            InTheTextColour::WhatIsInsideToo => return None,
        }
    }
    Some(reach)
}

/// One node's background-and-border run as a build paints it now, and what [`locate`]
/// needs to put it into a list.
#[derive(Debug)]
pub(crate) struct DecorationPatch {
    /// The node's layout box.
    layout_index: usize,
    /// The run: its items and their side tables, a list of its own.
    run: DisplayList,
    /// Whether the build emits nothing between this run and the node's content run, so
    /// that a run the list does not hold yet goes right before the content run.
    content_follows: bool,
    /// The layout boxes of the node's subtree, the node's own with them, sorted.
    subtree: Vec<usize>,
    /// The background a build proves now for a text run of each box of `subtree`
    /// (`compute_uniform_text_bg`), in the order of `subtree`.
    proofs: Vec<(usize, Option<(ColorU, WindowLogicalRect)>)>,
}

/// Does the box of `dom_id` open an opacity group around what it paints (the condition of
/// `generate_for_stacking_context`)? Its `PushOpacity` carries the bounds of that paint.
fn opens_opacity_group(
    styled_dom: &StyledDom,
    gpu_value_cache: Option<&GpuValueCache>,
    dom_id: NodeId,
) -> bool {
    let node_data = styled_dom.node_data.as_container();
    let styled_nodes = styled_dom.styled_nodes.as_container();
    let (Some(node_data), Some(styled)) = (node_data.get(dom_id), styled_nodes.get(dom_id)) else {
        return true;
    };
    let node_state = &styled.styled_node_state;
    let opacity = crate::solver3::getters::get_opacity(styled_dom, dom_id, node_state);
    let animated = gpu_value_cache.is_some_and(|cache| {
        cache.anim_opacity_keys.contains_key(&dom_id)
            && cache.anim_current_opacity_values.contains_key(&dom_id)
    });
    let mix_blend_mode = styled_dom
        .css_property_cache
        .ptr
        .get_mix_blend_mode(node_data, &dom_id, node_state)
        .and_then(|v| v.get_property().copied())
        .unwrap_or_default();
    opacity < 1.0 || animated || mix_blend_mode != StyleMixBlendMode::Normal
}

/// Whether what the box at `index` paints is that box's alone: neither it nor a box around it
/// is in a named flow (a region paints its parts) or an opacity group (its bounds are what it
/// paints). `see` is told each of them, the box itself first.
fn boxes_around<T: ParsedFontTrait + Sync + 'static>(
    generator: &DisplayListGenerator<'_, '_, T>,
    index: usize,
    mut see: impl FnMut(usize),
) -> bool {
    let tree = generator.positioned_tree.tree;
    let mut at = Some(index);
    let mut steps = 0_usize;
    while let Some(i) = at {
        steps += 1;
        if steps > tree.nodes.len() {
            return false;
        }
        let id = LayoutNodeId::new(i);
        let Some(around) = tree.get(id) else {
            return false;
        };
        if tree.warm(id).is_some_and(|w| w.flow.is_some()) {
            return false;
        }
        let in_a_group = around.dom_node_id.is_some_and(|dom_id| {
            opens_opacity_group(generator.ctx.styled_dom, generator.gpu_value_cache, dom_id)
        });
        if in_a_group {
            return false;
        }
        see(i);
        at = around.parent;
    }
    true
}

/// The patch of one node, `None` when its decorations cannot be painted alone.
fn plan_one<T: ParsedFontTrait + Sync + 'static>(
    generator: &mut DisplayListGenerator<'_, '_, T>,
    node: NodeId,
) -> Option<DecorationPatch> {
    let tree = generator.positioned_tree.tree;
    let styled_dom = generator.ctx.styled_dom;
    let gpu_value_cache = generator.gpu_value_cache;

    // One box, painted once: a node of several boxes (a list item and its marker) is not.
    let boxes = tree.dom_to_layout.get(&node)?;
    if boxes.len() != 1 {
        return None;
    }
    let index = boxes[0].index();
    let hot = tree.get(LayoutNodeId::new(index))?;
    if hot.dom_node_id != Some(node) || crate::solver3::fc::is_marker_box(tree, index) {
        return None;
    }
    // The canvas paints the root's background (and a body's it took over), a table paints
    // its parts' backgrounds in its own run.
    if generator.canvas_painted.contains(&Some(node))
        || matches!(
            hot.formatting_context,
            FormattingContext::Table
                | FormattingContext::TableRowGroup
                | FormattingContext::TableRow
                | FormattingContext::TableCell
                | FormattingContext::TableColumnGroup
                | FormattingContext::TableCaption
        )
    {
        return None;
    }
    if !boxes_around(generator, index, |_| {}) {
        return None;
    }
    // A box with an outline is built with its list: a build holds the ring back to the end of
    // the box's stacking context, outside this run, which a run painted alone cannot know.
    if generator.document_has_outline && generator.paints_an_outline(index) {
        return None;
    }
    // An SVG shape takes its border as a stroke, painted outside this run.
    let state = generator.get_styled_node_state(node);
    let border_info = get_border_info(styled_dom, node, &state);
    if generator.svg_stroke_for(node, &border_info).is_some() {
        return None;
    }

    // The run, as the build paints it.
    let mut builder = DisplayListBuilder::with_debug(false);
    // The run is this node's alone: its own key is the only one it can bind. (Every key of
    // the DOM was copied into the builder per patched node: a key per label that has a
    // `:hover` background, audit A4-23.)
    if let Some(key) = gpu_value_cache.and_then(|cache| cache.color_key(node)) {
        builder.bound_colors.insert(node, key);
    }
    builder.set_current_layout(Some((index, EmitPhase::BgBorder)));
    generator
        .paint_node_background_and_border_inner(&mut builder, index)
        .ok()?;
    builder.set_current_layout(None);
    if !builder.forced_page_breaks.is_empty() || !builder.open_opacity_groups.is_empty() {
        return None;
    }
    let run = builder.build();
    if !run.carets.is_empty() || !run.fixed_position_item_ranges.is_empty() {
        return None;
    }

    // What the build emits for this box between the run and its content run: its scroll
    // hit area, its clip and scroll frames, the stacking contexts below it, its selection,
    // its placeholder prompt.
    let scrolls = get_overflow_x(styled_dom, node, &state).is_scroll()
        || get_overflow_y(styled_dom, node, &state).is_scroll();
    let mut between = DisplayListBuilder::with_debug(false);
    let clips = generator.push_node_clips(&mut between, index, hot);
    generator.paint_selections(&mut between, index).ok()?;
    if let Some(rect) = generator.get_paint_rect(index) {
        generator.maybe_paint_placeholder_prompt(&mut between, index, &rect);
    }
    let contexts_below = generator.establishes_stacking_context(index)
        && generator
            .collect_stacking_contexts(index)
            .ok()?
            .child_contexts
            .iter()
            .any(|context| context.z_index < 0);
    let content_follows = !scrolls && !clips && between.items.is_empty() && !contexts_below;

    // The boxes whose text sits on this node's background.
    let mut subtree = vec![index];
    let mut next = 0_usize;
    while next < subtree.len() {
        if subtree.len() > MAX_SUBTREE {
            return None;
        }
        let children = tree.children(subtree[next]);
        subtree.extend_from_slice(children);
        next += 1;
    }
    subtree.sort_unstable();
    subtree.dedup();
    let proofs = subtree
        .iter()
        .map(|i| (*i, generator.compute_uniform_text_bg(*i)))
        .collect();

    Some(DecorationPatch {
        layout_index: index,
        run,
        content_follows,
        subtree,
        proofs,
    })
}

/// The background-and-border runs of `nodes` as a build of the list paints them now, from
/// the inputs `generate_display_list` takes. `None` when one of them cannot be painted
/// alone: the caller builds the list.
#[allow(clippy::too_many_arguments)] // the inputs of `generate_display_list`
pub(crate) fn plan<T: ParsedFontTrait + Sync + 'static>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &LayoutTree,
    calculated_positions: &crate::solver3::PositionVec,
    scroll_offsets: &BTreeMap<NodeId, ScrollPosition>,
    scroll_ids: &HashMap<LayoutNodeId, u64>,
    gpu_value_cache: Option<&GpuValueCache>,
    renderer_resources: &RendererResources,
    id_namespace: IdNamespace,
    dom_id: DomId,
    nodes: &[NodeId],
) -> Option<Vec<DecorationPatch>> {
    let positioned_tree = PositionedTree {
        tree,
        calculated_positions,
    };
    let mut generator = DisplayListGenerator::new(
        ctx,
        scroll_offsets,
        &positioned_tree,
        scroll_ids,
        gpu_value_cache,
        renderer_resources,
        id_namespace,
        dom_id,
    );
    // The nodes whose background the canvas painted, as step 0 of the build finds them.
    let root_dom_id = tree
        .get(LayoutNodeId::new(tree.root))
        .and_then(|root| root.dom_node_id)?;
    let root_state = generator.get_styled_node_state(root_dom_id);
    let body = crate::solver3::getters::body_background_propagated_to(
        generator.ctx.styled_dom,
        root_dom_id,
        &root_state,
    );
    generator.canvas_painted = [Some(root_dom_id), body];

    let mut patches = Vec::with_capacity(nodes.len());
    for node in nodes {
        patches.push(plan_one(&mut generator, *node)?);
    }
    Some(patches)
}

/// Where the runs of `patches` go in `list`: `(index of the first item, items replaced)`
/// per patch. `None`, and nothing is to be changed, when one of them has no place this
/// patch can prove: the caller builds the list.
pub(crate) fn locate(list: &DisplayList, patches: &[DecorationPatch]) -> Option<Vec<(usize, usize)>> {
    let n = list.items.len();
    if list.layout_node_mapping.len() != n
        || list.node_mapping.len() != n
        || list.uniform_text_bgs.len() != n
        || list.text_selection_colors.len() != n
        || list.color_bindings.len() != n
    {
        return None;
    }
    // The runs of each patched box in the list: its background-and-border runs, and
    // where its content runs start.
    let mut background: Vec<Vec<(usize, usize)>> = vec![Vec::new(); patches.len()];
    let mut content: Vec<Vec<usize>> = vec![Vec::new(); patches.len()];
    // Whether the list holds a selection run of the box (`EmitPhase::Selection`, A3-core-17):
    // it lies between the box's background run and its content run.
    let mut selected: Vec<bool> = vec![false; patches.len()];
    let mut i = 0_usize;
    while i < n {
        let tag = list.layout_node_mapping[i];
        let start = i;
        while i < n && list.layout_node_mapping[i] == tag {
            i += 1;
        }
        let Some((index, phase)) = tag else {
            continue;
        };
        let Some(k) = patches.iter().position(|p| p.layout_index == index) else {
            continue;
        };
        match phase {
            EmitPhase::BgBorder => background[k].push((start, i)),
            EmitPhase::Content => content[k].push(start),
            // (The prompt of an empty field stands there too.)
            EmitPhase::Selection | EmitPhase::Prompt => selected[k] = true,
            EmitPhase::ScWalk | EmitPhase::Caret | EmitPhase::Bars => {}
        }
    }

    let mut placements: Vec<(usize, usize)> = Vec::with_capacity(patches.len());
    for (k, patch) in patches.iter().enumerate() {
        let (at, old_len) = match background[k].as_slice() {
            [(start, end)] => (*start, *end - *start),
            [] => match content[k].as_slice() {
                // A run the list does not hold yet goes right before the content run only
                // when nothing lies between the two: not when the box's highlight does
                // (`plan_one` says so too, from the selection as it is now; this is the
                // list as it was built).
                [start] if patch.content_follows && !selected[k] => (*start, 0),
                _ => return None,
            },
            _ => return None,
        };
        let end = at + old_len;
        // A run that stays as it is: the node's decorations are painted somewhere this
        // patch does not look (or the restyle changed nothing that is painted).
        let old = &list.items[at..end];
        if old.len() == patch.run.items.len()
            && old
                .iter()
                .zip(&patch.run.items)
                .all(|(a, b)| a.is_visually_equal(b))
        {
            return None;
        }
        // A fixed-position range that begins or ends at an insert: on which side of the
        // new items it lies is not known. One that cuts through a run cannot be.
        let ranges = &list.fixed_position_item_ranges;
        if old_len == 0 && ranges.iter().any(|(s, e)| *s == at || *e == at) {
            return None;
        }
        if ranges
            .iter()
            .any(|(s, e)| (*s > at && *s < end) || (*e > at && *e < end))
        {
            return None;
        }
        if list.carets.iter().any(|(index, _)| *index >= at && *index < end) {
            return None;
        }
        if placements.iter().any(|(other, _)| *other == at) {
            return None;
        }
        placements.push((at, old_len));
    }
    Some(placements)
}

/// Puts the runs of `patches` into `list` at the `placements` [`locate`] found in this
/// very list, every side table and index range kept aligned.
pub(crate) fn commit(list: &mut DisplayList, patches: &[DecorationPatch], placements: &[(usize, usize)]) {
    // The proofs of the text runs painted below the nodes, while the indices still are
    // the ones of the list as it was located in.
    for i in 0..list.items.len() {
        let Some(Some((index, EmitPhase::Content))) = list.layout_node_mapping.get(i).copied() else {
            continue;
        };
        if list.uniform_text_bgs.get(i).copied().flatten().is_none() {
            continue;
        }
        let Some(patch) = patches
            .iter()
            .find(|p| p.subtree.binary_search(&index).is_ok())
        else {
            continue;
        };
        let DisplayListItem::Text {
            source_node_index: Some(source),
            ..
        } = &list.items[i]
        else {
            continue;
        };
        if let Ok(found) = patch.proofs.binary_search_by_key(source, |(box_index, _)| *box_index) {
            list.uniform_text_bgs[i] = patch.proofs[found].1;
        }
    }

    // From the back of the list, so the places of the earlier runs stay valid.
    let mut order: Vec<usize> = (0..patches.len().min(placements.len())).collect();
    order.sort_by_key(|k| core::cmp::Reverse(placements[*k].0));
    for k in order {
        let (at, old_len) = placements[k];
        let run = &patches[k].run;
        let end = at + old_len;
        if end > list.items.len() {
            continue;
        }
        put_run(list, at..end, run);
    }
    list.frame_index.clear();
}

/// Puts `run` in place of the items `at` of `list`, every side table and index kept aligned.
/// The range is within the list, and no fixed-position range begins or ends inside it.
fn put_run(list: &mut DisplayList, at: core::ops::Range<usize>, run: &DisplayList) {
    let (start, end) = (at.start, at.end);
    let (old_len, new_len) = (end - start, run.items.len());
    list.items.splice(at.clone(), run.items.iter().cloned());
    list.node_mapping.splice(at.clone(), run.node_mapping.iter().copied());
    list.layout_node_mapping.splice(at.clone(), run.layout_node_mapping.iter().copied());
    list.uniform_text_bgs.splice(at.clone(), run.uniform_text_bgs.iter().copied());
    // The ink table may be shorter than the list (a list from before it existed, a
    // table nobody filled): padded up to the run, then kept in step like the others.
    if list.text_ink.len() < end {
        list.text_ink.resize(end, None);
    }
    list.text_ink.splice(at.clone(), (0..new_len).map(|i| run.text_ink.get(i).copied().flatten()));
    list.text_selection_colors.splice(at.clone(), run.text_selection_colors.iter().copied());
    list.color_bindings.splice(at, run.color_bindings.iter().copied());

    // What lies behind the run moves by the difference; an index at or beyond `end`
    // is at least `old_len` beyond `start`, so the subtraction cannot wrap.
    let moved = |index: usize| index - old_len + new_len;
    list.carets.retain(|(index, _)| *index < start || *index >= end);
    for (index, _) in &mut list.carets {
        if *index >= end {
            *index = moved(*index);
        }
    }
    list.carets.extend(run.carets.iter().map(|(index, shown)| (start + index, *shown)));
    list.carets.sort_by_key(|(index, _)| *index);
    if new_len == old_len {
        return;
    }
    for (from, to) in &mut list.fixed_position_item_ranges {
        // No range begins or ends inside the run, nor at an insert.
        if *from > start {
            *from = moved(*from);
        }
        if *to > start {
            *to = moved(*to);
        }
    }
}

// ---------------------------------------------------------------------------------------
// An edited text painted again INTO a list that is kept.
//
// A typed letter changes what ONE box paints of its text: the highlight, the letters and the
// caret, which lie side by side in the list (`DisplayListGenerator::paint_text_of_box`). No box
// moves (an edit that moves one is laid out by a pass). So that piece is painted alone, by the
// build's own function, and put in place of the old one. Walking the page to copy the runs of
// all the other boxes cost 14 ms on a page of 4,000 nodes, for every letter.
//
// Two more things follow a text. The boxes the caret and the selection were in and are in now:
// they paint the same piece. And the boxes that scroll: the content size in the frame of each
// box around the text, and the bars of every box that has some (they carry the offset of the
// moment they are painted at).
// ---------------------------------------------------------------------------------------

/// How many boxes an edit paints again at most: a selection over a whole document is built with
/// its list.
const MAX_TEXTS: usize = 64;

/// The pieces of a list an edit of texts changes, painted as a build paints them now, each with
/// its place in the list they were planned for.
#[derive(Debug)]
pub(crate) struct TextPatch {
    /// The items each piece replaces, in the order of the list.
    pieces: Vec<(core::ops::Range<usize>, DisplayList)>,
    /// The scroll frames whose content has another size now: the item, the size.
    frames: Vec<(usize, LogicalSize)>,
}

impl TextPatch {
    /// How many paint calls made the patch.
    pub(crate) fn painted(&self) -> usize {
        self.pieces.len()
    }
}

/// The items of one box that lie side by side.
fn extend_piece(places: &mut BTreeMap<usize, core::ops::Range<usize>>, index: usize, item: usize) -> bool {
    let place = places.entry(index).or_insert(item..item);
    let follows = place.end == item;
    place.end = item + 1;
    follows
}

/// Whether the display list contains only text runs for the box at `index`, like for `<span>`. If the
/// box also has a clip (`overflow: hidden`), a transform, an SVG stroke or an embedded view, its text
/// cannot be replaced on its own, and the function returns `false`.
fn is_its_runs_alone<T: ParsedFontTrait + Sync + 'static>(
    generator: &DisplayListGenerator<'_, '_, T>,
    index: usize,
) -> bool {
    let tree = generator.positioned_tree.tree;
    let Some(hot) = tree.get(LayoutNodeId::new(index)) else {
        return false;
    };
    if generator.establishes_stacking_context(index)
        || generator.paints_as_positioned_box(index)
        || generator.is_being_dragged(index)
    {
        return false;
    }
    let mut beside = DisplayListBuilder::with_debug(false);
    if generator.push_node_clips(&mut beside, index, hot) || generator.push_image_mask_clip(&mut beside, index) {
        return false;
    }
    generator.paint_svg_stroke(&mut beside, index);
    if let Some(node) = hot.dom_node_id {
        let size = hot.used_size.unwrap_or_default();
        let in_a_frame = generator.gpu_value_cache.is_some_and(|cache| {
            cache.reference_frame_at(generator.ctx.styled_dom, node, (size.width, size.height)).is_some()
        });
        if in_a_frame || generator.is_virtual_view_node(node) {
            return false;
        }
        generator.maybe_push_webview(&mut beside, node, index);
    }
    beside.items.is_empty()
}

/// What `list` has to change when the texts of the boxes `edited` were laid out anew and no box
/// moved, or when only the carets and the selection moved (`edited` is empty). `None`: the
/// change does not stay in these pieces (or it cannot be proven), and the caller builds the
/// list.
#[allow(clippy::too_many_arguments)] // the inputs of `generate_display_list`
pub(crate) fn plan_texts<T: ParsedFontTrait + Sync + 'static>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &LayoutTree,
    calculated_positions: &crate::solver3::PositionVec,
    scroll_offsets: &BTreeMap<NodeId, ScrollPosition>,
    scroll_ids: &HashMap<LayoutNodeId, u64>,
    gpu_value_cache: Option<&GpuValueCache>,
    renderer_resources: &RendererResources,
    id_namespace: IdNamespace,
    dom_id: DomId,
    list: &DisplayList,
    edited: &std::collections::BTreeSet<usize>,
) -> Option<TextPatch> {
    use std::collections::BTreeSet;
    let n = list.items.len();
    if [
        list.layout_node_mapping.len(),
        list.node_mapping.len(),
        list.uniform_text_bgs.len(),
        list.text_selection_colors.len(),
        list.color_bindings.len(),
    ]
    .iter()
    .any(|len| *len != n)
    {
        return None;
    }
    let positioned_tree = PositionedTree { tree, calculated_positions };
    let mut generator = DisplayListGenerator::new(
        ctx,
        scroll_offsets,
        &positioned_tree,
        scroll_ids,
        gpu_value_cache,
        renderer_resources,
        id_namespace,
        dom_id,
    );

    // The boxes that paint a caret, a highlight or a mark now.
    let mut texts: BTreeSet<usize> = edited.clone();
    let selection = generator.ctx.text_selections.get(&dom_id);
    let selected = selection.into_iter().flat_map(|s| {
        s.affected_blocks.keys().chain(s.remote_ranges.keys()).chain(s.marks.keys())
    });
    let with_a_caret = generator.ctx.cursor_locations.iter().map(|location| &location.block);
    for block in selected.chain(with_a_caret).filter(|block| block.dom() == dom_id) {
        texts.extend(tree.text_block_root(block.key()));
    }
    // And the ones that painted one in the list.
    let mut with_bars: BTreeSet<usize> = BTreeSet::new();
    for tag in list.layout_node_mapping.iter().flatten() {
        match tag {
            (index, EmitPhase::Selection | EmitPhase::Caret) => {
                texts.insert(*index);
            }
            (index, EmitPhase::Bars) => {
                with_bars.insert(*index);
            }
            _ => {}
        }
    }
    // (A box a tween frame moved in the list is painted anew whole, by a build.)
    if texts.len() > MAX_TEXTS || !list.translated_since_painted.is_empty() {
        return None;
    }

    // What is around each text; and what is inside an edited one: a box on its lines moves with
    // them.
    let mut around: BTreeSet<usize> = BTreeSet::new();
    let mut inside: BTreeSet<usize> = BTreeSet::new();
    for index in &texts {
        let is_edited = edited.contains(index);
        let alone = boxes_around(&generator, *index, |at| {
            if is_edited {
                around.insert(at);
            }
        });
        if !alone {
            return None;
        }
    }
    // A box inside an edited line, for example a mention, has its own text run after the run of the
    // line. If the user types in front of it, it moves. So its run is replaced together with the line,
    // provided that it and the boxes around it consist of text runs only (`is_its_runs_alone`).
    let mut on_the_lines: BTreeSet<usize> = BTreeSet::new();
    for index in edited {
        let mut open: Vec<(usize, bool)> = tree.children(*index).iter().map(|at| (*at, true)).collect();
        while let Some((at, runs_alone_around)) = open.pop() {
            if inside.len() > MAX_SUBTREE {
                return None;
            }
            if inside.insert(at) {
                let runs_alone = runs_alone_around && is_its_runs_alone(&generator, at);
                if runs_alone {
                    on_the_lines.insert(at);
                }
                open.extend(tree.children(at).iter().map(|below| (*below, runs_alone)));
            }
        }
    }
    with_bars.extend(&around);
    texts.extend(&on_the_lines);

    // The scroll frames of the boxes around the edited texts, as a build pushes them now.
    // (And no prompt of an editor that is empty now.)
    let mut frames_now: BTreeMap<LocalScrollId, (WindowLogicalRect, LogicalSize)> = BTreeMap::new();
    for index in &around {
        let hot = tree.get(LayoutNodeId::new(*index))?;
        let mut pushed = DisplayListBuilder::with_debug(false);
        if let (false, Some(rect)) = (texts.contains(index), generator.get_paint_rect(*index)) {
            generator.maybe_paint_placeholder_prompt(&mut pushed, *index, &rect);
        }
        if !pushed.items.is_empty() {
            return None;
        }
        let _ = generator.push_node_clips(&mut pushed, *index, hot);
        for item in pushed.items {
            if let DisplayListItem::PushScrollFrame { clip_bounds, content_size, scroll_id } = item {
                frames_now.insert(scroll_id, (clip_bounds, content_size));
            }
        }
    }

    // Where all that lies in the list.
    let mut text_places: BTreeMap<usize, core::ops::Range<usize>> = BTreeMap::new();
    let mut bar_places: BTreeMap<usize, core::ops::Range<usize>> = BTreeMap::new();
    let mut frames: Vec<(usize, LogicalSize)> = Vec::new();
    for (i, item) in list.items.iter().enumerate() {
        if let DisplayListItem::PushScrollFrame { clip_bounds, content_size, scroll_id } = item {
            if let Some((clip_now, size_now)) = frames_now.get(scroll_id) {
                // The room for a bar came or went: more than the frame changes.
                if clip_bounds != clip_now {
                    return None;
                }
                if content_size != size_now {
                    frames.push((i, *size_now));
                }
            }
        }
        let Some((index, phase)) = list.layout_node_mapping[i] else {
            continue;
        };
        let in_one_piece = if phase.is_text() && texts.contains(&index) {
            extend_piece(&mut text_places, index, i)
        } else if phase == EmitPhase::Bars {
            extend_piece(&mut bar_places, index, i)
        } else if phase == EmitPhase::Prompt {
            // The prompt of an editor that is empty, painted by a box around its paragraphs.
            !around.contains(&index)
        } else {
            !inside.contains(&index)
        };
        if !in_one_piece {
            return None;
        }
    }

    // The pieces, painted. One the list has no place for (an empty field that shows its first
    // letter, the first bar of a box) is built with the list.
    let mut pieces: Vec<(core::ops::Range<usize>, DisplayList)> = Vec::new();
    let mut put = |place: Option<&core::ops::Range<usize>>, painted: DisplayListBuilder| -> bool {
        if !painted.forced_page_breaks.is_empty()
            || !painted.open_opacity_groups.is_empty()
            || !painted.fixed_position_item_ranges.is_empty()
        {
            return false;
        }
        match place {
            Some(place) => pieces.push((place.clone(), painted.build())),
            None if painted.items.is_empty() => {}
            None => return false,
        }
        true
    };
    for index in &texts {
        let mut painted = DisplayListBuilder::with_debug(false);
        // The boxes on its lines are painted with it, each background bound to its node's key.
        if let Some(cache) = gpu_value_cache.filter(|cache| !cache.color_keys.is_empty()) {
            let mut open = vec![*index];
            let mut seen = 0usize;
            while let Some(at) = open.pop() {
                seen += 1;
                if seen > MAX_SUBTREE {
                    return None;
                }
                let node = tree.get(LayoutNodeId::new(at)).and_then(|hot| hot.dom_node_id);
                if let Some((node, key)) = node.and_then(|node| Some((node, cache.color_key(node)?))) {
                    painted.bound_colors.insert(node, key);
                }
                open.extend_from_slice(tree.children(at));
            }
        }
        generator.paint_text_of_box(&mut painted, *index).ok()?;
        if !put(text_places.get(index), painted) {
            return None;
        }
    }
    for index in &with_bars {
        let mut painted = DisplayListBuilder::with_debug(false);
        generator.paint_scrollbars(&mut painted, *index).ok()?;
        if !put(bar_places.get(index), painted) {
            return None;
        }
    }
    pieces.sort_by_key(|(place, _)| place.start);
    // A fixed-position range that cuts through a piece cannot be kept.
    let cut = pieces.iter().any(|(place, _)| {
        let inside = |at: usize| at > place.start && at < place.end;
        list.fixed_position_item_ranges.iter().any(|(from, to)| inside(*from) || inside(*to))
    });
    (!cut).then_some(TextPatch { pieces, frames })
}

/// Puts what [`plan_texts`] planned for this very list into it.
pub(crate) fn commit_texts(list: &mut DisplayList, patch: TextPatch) {
    for (at, size) in patch.frames {
        if let Some(DisplayListItem::PushScrollFrame { content_size, .. }) = list.items.get_mut(at) {
            *content_size = size;
        }
    }
    // From the back of the list, so the places of the earlier pieces stay valid.
    for (place, run) in patch.pieces.into_iter().rev() {
        if place.end <= list.items.len() {
            put_run(list, place, &run);
        }
    }
    list.frame_index.clear();
}

/// A3-core-26 (a), by area A1: the ink table ([`DisplayList::text_ink`]) through a patch.
/// A list patched by [`commit`] or moved by [`move_frame`] knows for every text run the ink a
/// build of the changed document knows.
#[cfg(test)]
mod audit_a1_ink_tests {
    use super::*;

    fn pen(index: u32, x: f32, y: f32) -> GlyphInstance {
        GlyphInstance {
            index,
            point: LogicalPosition { x, y },
            size: LogicalSize { width: 0.0, height: 0.0 },
        }
    }

    fn rect(x: f32, y: f32, w: f32, h: f32) -> LogicalRect {
        LogicalRect {
            origin: LogicalPosition { x, y },
            size: LogicalSize { width: w, height: h },
        }
    }

    fn fill(x: f32, y: f32, w: f32, h: f32, rgb: [u8; 3]) -> DisplayListItem {
        DisplayListItem::Rect {
            bounds: rect(x, y, w, h).into(),
            color: ColorU { r: rgb[0], g: rgb[1], b: rgb[2], a: 255 },
            border_radius: BorderRadius::default(),
        }
    }

    /// A 1000-unit face: glyph 1 a letter (box 50 .. 550, -200 .. 700), glyph 2 a swash that
    /// reaches 2.4 em right of its pen (box 0 .. 2400, 0 .. 700).
    fn boxes(id: u16) -> Option<[i16; 4]> {
        match id {
            1 => Some([50, -200, 550, 700]),
            2 => Some([0, 0, 2400, 700]),
            _ => None,
        }
    }

    /// The layout box of label `i`.
    const fn label_box(i: usize) -> usize {
        10 + i
    }

    /// A label as a build paints it: its background-and-border run and the glyphs of its
    /// text at 20 px.
    type Label = (Vec<DisplayListItem>, Vec<GlyphInstance>);

    /// The background-and-border run of label `i` as a build paints it alone (what
    /// `plan_one` hands to [`commit`]).
    fn background_run(i: usize, background: &[DisplayListItem]) -> DisplayList {
        let mut builder = DisplayListBuilder::with_debug(false);
        builder.set_current_layout(Some((label_box(i), EmitPhase::BgBorder)));
        for item in background {
            builder.push_item(item.clone());
        }
        builder.set_current_layout(None);
        builder.build()
    }

    /// The list a build gives for `labels`: per label its background run (tagged as the
    /// build tags it) and its text run with the ink of its glyphs, as the generator's
    /// `push_run` announces it.
    fn built(labels: &[Label]) -> DisplayList {
        let everything = rect(-10_000.0, -10_000.0, 20_000.0, 20_000.0);
        let mut builder = DisplayListBuilder::with_debug(false);
        for (i, (background, glyphs)) in labels.iter().enumerate() {
            builder.set_current_layout(Some((label_box(i), EmitPhase::BgBorder)));
            for item in background {
                builder.push_item(item.clone());
            }
            builder.set_current_layout(Some((label_box(i), EmitPhase::Content)));
            builder.next_text_ink = text_ink_of_run(glyphs, 20.0, 1000.0, boxes);
            builder.push_item(DisplayListItem::Text {
                glyphs: glyphs.clone(),
                font_hash: FontHash::from_hash(1),
                font_size_px: 20.0,
                color: ColorU { r: 0, g: 0, b: 0, a: 255 },
                clip_rect: everything.into(),
                line_box: everything.into(),
                source_node_index: Some(label_box(i)),
            });
        }
        builder.set_current_layout(None);
        builder.build()
    }

    fn patch_of(i: usize, background: &[DisplayListItem]) -> DecorationPatch {
        DecorationPatch {
            layout_index: label_box(i),
            run: background_run(i, background),
            content_follows: true,
            subtree: vec![label_box(i)],
            proofs: vec![(label_box(i), None)],
        }
    }

    /// `list` patched with the new backgrounds of the labels `changed`.
    fn patched(mut list: DisplayList, changed: &[(usize, &[DisplayListItem])]) -> DisplayList {
        let patches: Vec<DecorationPatch> = changed.iter().map(|(i, background)| patch_of(*i, background)).collect();
        let placements = locate(&list, &patches).expect("the runs have their places");
        commit(&mut list, &patches, &placements);
        list
    }

    /// The same table, and the same answer of the list for every item.
    fn assert_same_ink(got: &DisplayList, want: &DisplayList, what: &str) {
        assert_eq!(got.items.len(), want.items.len(), "{what}: the items");
        assert_eq!(got.text_ink, want.text_ink, "{what}: the ink table");
        for i in 0..want.items.len() {
            assert_eq!(got.visual_bounds_of(i), want.visual_bounds_of(i), "{what}: item {i}");
        }
    }

    /// Two labels, each a grey box and a text; label 1 ends in the wide swash, whose ink
    /// (to x = 300 + 12 + 48 + 3 = 363) the item's own estimate (to 300 + 12 + 20 = 332)
    /// does not hold.
    fn two_labels() -> Vec<Label> {
        vec![
            (vec![fill(90.0, 30.0, 60.0, 30.0, [200, 200, 200])], vec![pen(1, 100.0, 50.0), pen(1, 112.0, 50.0)]),
            (vec![fill(290.0, 30.0, 60.0, 30.0, [200, 200, 200])], vec![pen(1, 300.0, 50.0), pen(2, 312.0, 50.0)]),
        ]
    }

    /// A3-core-26 (a): a patched list's ink table is a rebuilt list's.
    /// - a colour patch (a hover colour: one item for one item): nothing moves;
    /// - a patch that changes the item count (a border comes: one item becomes two, and two
    ///   labels patched at once): the runs behind it move by one, their entries with them;
    /// - a run the list did not hold (label 0 without a background gets one: an insert) and
    ///   a run that goes (two items become none);
    /// - a table shorter than the list (a list from before the table, a table nobody
    ///   filled): no entry is put under a wrong item - every run answers with its estimate
    ///   or with its own ink.
    /// Premise of each: the swash's ink is what the list answers for label 1's run (to x =
    /// 363), at the run's index after the patch.
    /// Mutations: `commit` without the `text_ink.splice` leaves the table as it was: after
    /// the border patch label 0's entry lies under the border and both runs answer with
    /// their estimates (the first assertion of that block); without the `resize` before it
    /// the splice of the short table panics (a range past the table's end).
    #[test]
    fn a_patched_lists_ink_table_is_a_rebuilt_lists() {
        let labels = two_labels();
        let ink_end = |list: &DisplayList, at: usize| {
            let b = list.visual_bounds_of(at).expect("a run has bounds");
            b.origin.x + b.size.width
        };
        let ends_at = |list: &DisplayList, at: usize, x: f32| (ink_end(list, at) - x).abs() <= 0.01;
        assert!(ends_at(&built(&labels), 3, 363.0), "premise: the swash is held");
        let estimate = built(&labels).items[3].visual_bounds().expect("a run has bounds");
        assert!(estimate.origin.x + estimate.size.width < 340.0, "premise: the estimate ends before it: {estimate:?}");

        // A colour patch.
        let red = [fill(90.0, 30.0, 60.0, 30.0, [255, 0, 0])];
        let mut want = labels.clone();
        want[0].0 = red.to_vec();
        let got = patched(built(&labels), &[(0, &red[..])]);
        assert_same_ink(&got, &built(&want), "a colour patch");
        assert!(ends_at(&got, 3, 363.0));

        // A border comes on both labels: one item becomes two, twice.
        let framed = |x: f32| [fill(x, 30.0, 60.0, 30.0, [255, 0, 0]), fill(x, 30.0, 60.0, 2.0, [0, 0, 0])];
        let (first, second) = (framed(90.0), framed(290.0));
        let mut want = labels.clone();
        want[0].0 = first.to_vec();
        want[1].0 = second.to_vec();
        let got = patched(built(&labels), &[(0, &first[..]), (1, &second[..])]);
        assert_same_ink(&got, &built(&want), "a border on both labels");
        assert_eq!(got.items.len(), 6);
        assert!(got.text_ink[2].is_some() && got.text_ink[5].is_some(), "the runs' entries moved with the runs");
        assert!(ends_at(&got, 5, 363.0));

        // The border goes again: two items become none on label 0.
        let nothing: [DisplayListItem; 0] = [];
        let got = patched(built(&want), &[(0, &nothing[..])]);
        let mut bare = want.clone();
        bare[0].0 = Vec::new();
        assert_same_ink(&got, &built(&bare), "a run that goes");
        // And comes back: an insert before the content run.
        let got = patched(built(&bare), &[(0, &first[..])]);
        assert_same_ink(&got, &built(&want), "a run the list did not hold");
        assert!(ends_at(&got, 5, 363.0));

        // A table shorter than the list.
        let mut short = built(&labels);
        short.text_ink.clear();
        let got = patched(short, &[(0, &first[..])]);
        assert_eq!(got.items.len(), 5);
        for i in 0..got.items.len() {
            assert_eq!(got.text_ink_at(i), None, "item {i}: no ink was known, none is claimed");
            assert_eq!(got.visual_bounds_of(i), got.items[i].visual_bounds(), "item {i}: the estimate");
        }
        let mut half = built(&labels);
        half.text_ink.truncate(2);
        let got = patched(half, &[(1, &second[..])]);
        assert_eq!(got.text_ink_at(1), built(&labels).text_ink_at(1), "the entry in front of the patch stays");
        assert_eq!(got.text_ink_at(4), None, "label 1's run had no entry and gets none");
        assert_eq!(got.visual_bounds_of(4), got.items[4].visual_bounds());
    }

    /// A3-core-26 (a): a frame moved where it lies ([`move_frame`]) keeps the ink of its
    /// runs, moved with them: the entry is relative to the run's first pen, and the pens
    /// move. Label 1 in a reference frame, moved by (25.5, -8): the list answers for its run
    /// what a build of the moved label answers - the swash's end at 363 + 25.5 = 388.5 -
    /// and the run in front of the frame answers as before.
    /// Mutation: an entry kept as an absolute rect (or dropped by the move) answers 363, or
    /// the estimate's 357.5.
    #[test]
    fn a_frame_moved_where_it_lies_keeps_the_ink_of_its_runs() {
        let framed = |dx: f32, dy: f32| {
            let labels = two_labels();
            let everything = rect(-10_000.0, -10_000.0, 20_000.0, 20_000.0);
            let mut builder = DisplayListBuilder::with_debug(false);
            let run = |builder: &mut DisplayListBuilder, glyphs: &[GlyphInstance], dx: f32, dy: f32| {
                let glyphs: Vec<GlyphInstance> = glyphs.iter().map(|g| pen(g.index, g.point.x + dx, g.point.y + dy)).collect();
                builder.next_text_ink = text_ink_of_run(&glyphs, 20.0, 1000.0, boxes);
                builder.push_item(DisplayListItem::Text {
                    glyphs,
                    font_hash: FontHash::from_hash(1),
                    font_size_px: 20.0,
                    color: ColorU { r: 0, g: 0, b: 0, a: 255 },
                    clip_rect: everything.into(),
                    line_box: everything.into(),
                    source_node_index: None,
                });
            };
            run(&mut builder, &labels[0].1, 0.0, 0.0);
            builder.push_item(DisplayListItem::PushReferenceFrame {
                transform_key: azul_core::resources::TransformKey { id: 7 },
                initial_transform: azul_core::transform::ComputedTransform3D::IDENTITY,
                bounds: rect(290.0 + dx, 30.0 + dy, 60.0, 30.0).into(),
            });
            builder.push_item(fill(290.0 + dx, 30.0 + dy, 60.0, 30.0, [200, 200, 200]));
            run(&mut builder, &labels[1].1, dx, dy);
            builder.push_item(DisplayListItem::PopReferenceFrame);
            builder.build()
        };
        let mut moved = framed(0.0, 0.0);
        assert!(matches!(moved.items[1], DisplayListItem::PushReferenceFrame { .. }));
        move_frame(&mut moved, 1, 4, LogicalPosition { x: 25.5, y: -8.0 }, &[]);
        let fresh = framed(25.5, -8.0);
        let near = |a: Option<LogicalRect>, b: Option<LogicalRect>| match (a, b) {
            (Some(a), Some(b)) => {
                (a.origin.x - b.origin.x).abs() <= 0.01
                    && (a.origin.y - b.origin.y).abs() <= 0.01
                    && (a.size.width - b.size.width).abs() <= 0.01
                    && (a.size.height - b.size.height).abs() <= 0.01
            }
            (None, None) => true,
            _ => false,
        };
        for i in 0..fresh.items.len() {
            assert!(
                near(moved.visual_bounds_of(i), fresh.visual_bounds_of(i)),
                "item {i}: {:?}, a build of the moved label: {:?}",
                moved.visual_bounds_of(i),
                fresh.visual_bounds_of(i)
            );
        }
        assert!(moved.text_ink_at(3).is_some(), "the moved run's entry is its own");
        let b = moved.visual_bounds_of(3).expect("a run has bounds");
        assert!((b.origin.x + b.size.width - 388.5).abs() <= 0.01, "the swash's end moved: {b:?}");
        assert_eq!(moved.visual_bounds_of(0), framed(0.0, 0.0).visual_bounds_of(0), "the run in front stays");
    }
}

/// Where the run of each patch lies in the list AFTER [`commit`] put the runs in at
/// `placements`: `(first item, items)` per patch. A run in front of another one moved it by
/// the difference between what it replaced and what it is.
pub(crate) fn committed_runs(
    patches: &[DecorationPatch],
    placements: &[(usize, usize)],
) -> Vec<(usize, usize)> {
    let n = patches.len().min(placements.len());
    (0..n)
        .map(|k| {
            let at = placements[k].0;
            let mut first = at;
            for j in 0..n {
                if placements[j].0 < at {
                    // A run in front: `first` is behind its old items, so the subtraction
                    // cannot wrap.
                    first = first + patches[j].run.items.len() - placements[j].1;
                }
            }
            (first, patches[k].run.items.len())
        })
        .collect()
}

// ---------------------------------------------------------------------------------------
// A box that MOVED where it lies: the items of its reference frame shifted (A3-window-49).
//
// A node that opens a reference frame (a `transform`: a turned label of a map) paints
// everything it and the boxes below it paint between that frame's push and its pop, and
// nothing else is painted there. When the node's `left` / `top` alone move, every item of
// that range moves by the same vector and nothing else of the list changes: the range is
// shifted in place instead of the document being laid out and its list built or patched.
// ---------------------------------------------------------------------------------------

/// How many items the reference frame of a moved node may hold; a larger one is laid out
/// and built by a pass.
pub(crate) const MAX_MOVED_ITEMS: usize = 4096;

/// How many display-list items the search for a moved node's frame and the move itself
/// looked at on this thread ([`frame_owners`], [`movable_frame`], [`move_frame`]): what a
/// test reads to say that a move looks at its own items and not at the list.
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static MOVE_ITEM_VISITS: core::cell::Cell<usize> =
        const { core::cell::Cell::new(0) };
}

#[cfg(test)]
fn moved_items(steps: usize) {
    MOVE_ITEM_VISITS.with(|visits| visits.set(visits.get() + steps));
}

#[cfg(not(test))]
#[inline(always)]
const fn moved_items(_steps: usize) {}

/// The pushes of the reference frames of `list`, by the node each belongs to (the builder
/// writes a frame's owner into `node_mapping`, `DisplayListBuilder::push_reference_frame`).
/// One walk of the list, kept by the caller while the list holds the items it held; a node
/// that owns two frames is left out (which of them is its box's is not known).
pub(crate) fn frame_owners(list: &DisplayList) -> BTreeMap<NodeId, usize> {
    moved_items(list.items.len());
    let mut owners: BTreeMap<NodeId, usize> = BTreeMap::new();
    let mut twice: Vec<NodeId> = Vec::new();
    for (index, item) in list.items.iter().enumerate() {
        if !matches!(item, DisplayListItem::PushReferenceFrame { .. }) {
            continue;
        }
        let Some(owner) = list.node_mapping.get(index).copied().flatten() else {
            continue;
        };
        if owners.insert(owner, index).is_some() {
            twice.push(owner);
        }
    }
    for owner in twice {
        owners.remove(&owner);
    }
    owners
}

/// Whether two rects are the same box (to a hundredth of a pixel).
fn same_box(a: LogicalRect, b: LogicalRect) -> bool {
    let near = |x: f32, y: f32| (x - y).abs() <= 0.01;
    near(a.origin.x, b.origin.x)
        && near(a.origin.y, b.origin.y)
        && near(a.size.width, b.size.width)
        && near(a.size.height, b.size.height)
}

/// Where the reference frame that `owner` opens at `push` in `list` ends (the index of its
/// pop), when that frame is the box `frame_box` and every item from the push to the pop
/// can be moved with the box by [`move_frame`]. `None`, and the caller lays the document
/// out: the push is not that frame any more (a list changed behind the index), or the
/// frame holds something whose place is kept elsewhere too or in a space of its own - a
/// scroll frame, a scrollbar, a `VirtualView`, a web view, an image mask, a stroked path -
/// or its box's scrollbars follow it (a stacking context paints them behind its pop), or
/// it holds more than [`MAX_MOVED_ITEMS`] items.
pub(crate) fn movable_frame(
    list: &DisplayList,
    push: usize,
    owner: NodeId,
    frame_box: LogicalRect,
) -> Option<usize> {
    let n = list.items.len();
    if list.node_mapping.len() != n || list.uniform_text_bgs.len() != n {
        return None;
    }
    let DisplayListItem::PushReferenceFrame { bounds, .. } = list.items.get(push)? else {
        return None;
    };
    if list.node_mapping[push] != Some(owner) || !same_box(bounds.0, frame_box) {
        return None;
    }
    let mut depth = 0_usize;
    let mut index = push;
    loop {
        if index >= n || index - push > MAX_MOVED_ITEMS {
            return None;
        }
        moved_items(1);
        match &list.items[index] {
            DisplayListItem::PushReferenceFrame { .. } => depth += 1,
            DisplayListItem::PopReferenceFrame => {
                // The first item of the walk is a push: `depth` is at least 1 here.
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    break;
                }
            }
            DisplayListItem::ScrollBar { .. }
            | DisplayListItem::ScrollBarStyled { .. }
            | DisplayListItem::VirtualView { .. }
            | DisplayListItem::VirtualViewPlaceholder { .. }
            | DisplayListItem::WebView { .. }
            | DisplayListItem::PushScrollFrame { .. }
            | DisplayListItem::PopScrollFrame
            | DisplayListItem::PushImageMaskClip { .. }
            | DisplayListItem::PopImageMaskClip
            | DisplayListItem::StrokedPath { .. } => return None,
            _ => {}
        }
        index += 1;
    }
    if matches!(
        list.items.get(index + 1),
        Some(DisplayListItem::ScrollBar { .. } | DisplayListItem::ScrollBarStyled { .. })
    ) {
        return None;
    }
    Some(index)
}

/// Moves the items `push ..= pop` of `list` - a frame [`movable_frame`] found in this very
/// list - by `delta`, where they lie: the frame's own box, the rects, glyphs, clips and
/// groups inside it and the frames inside it (a frame turns its content about its own
/// box's corner, so its matrix stays). No item changes its kind or its index.
///
/// `proven_inside` (sorted) are the layout boxes whose text has its background proven by a
/// box of the moved subtree ([`DisplayList::uniform_text_bgs`]): that proof's rect moves
/// with them. A proof by a box outside stays (that box did not move); one of a run that
/// does not name its box is dropped (a run without a proof is painted right, the proof is
/// a faster path).
pub(crate) fn move_frame(
    list: &mut DisplayList,
    push: usize,
    pop: usize,
    delta: LogicalPosition,
    proven_inside: &[usize],
) {
    if list.items.is_empty() || (delta.x == 0.0 && delta.y == 0.0) {
        return;
    }
    let pop = pop.min(list.items.len() - 1);
    for index in push..=pop {
        moved_items(1);
        let source = match &list.items[index] {
            DisplayListItem::Text {
                source_node_index, ..
            } => *source_node_index,
            _ => None,
        };
        match &mut list.items[index] {
            // The three pushes `translate_item` leaves where they are.
            DisplayListItem::PushReferenceFrame { bounds, .. }
            | DisplayListItem::PushFilter { bounds, .. }
            | DisplayListItem::PushBackdropFilter { bounds, .. } => {
                bounds.0.origin.x += delta.x;
                bounds.0.origin.y += delta.y;
            }
            item => {
                let taken = core::mem::replace(item, DisplayListItem::PopClip);
                *item = translate_item(taken, delta);
            }
        }
        if let Some(proof) = list.uniform_text_bgs.get_mut(index) {
            if proof.is_some() {
                match source {
                    Some(source) => {
                        if proven_inside.binary_search(&source).is_ok() {
                            if let Some((_, rect)) = proof.as_mut() {
                                rect.0.origin.x += delta.x;
                                rect.0.origin.y += delta.y;
                            }
                        }
                    }
                    None => *proof = None,
                }
            }
        }
    }
    list.frame_index.clear();
}

#[cfg(test)]
#[path = "node_patch_test.rs"]
mod node_patch_test;

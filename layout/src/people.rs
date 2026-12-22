//! Where other people are in a text this window shows: their carets and selections, each with a name and a
//! colour. They take no key and change nothing of this person's.

use alloc::vec::Vec;

use azul_core::{
    dom::{DomId, DomNodeId, NodeId},
    geom::{LogicalPosition, LogicalRect},
    selection::{IdentifiedSelection, Selection, SelectionOwner, SelectionRange, TextBlock},
};
use azul_css::{props::basic::color::ColorU, AzString};

use crate::{left_editing::BlockPlace, window::LayoutWindow};

/// How far beside a caret the pointer still names whose it is, in logical px.
const BESIDE_PX: f32 = 4.0;

/// One caret of another person, with what they have selected: from `anchor` up to `caret`.
#[derive(Debug, Clone, PartialEq)]
pub struct PersonPlace {
    pub owner: SelectionOwner,
    pub name: AzString,
    pub color: ColorU,
    pub anchor: BlockPlace,
    pub caret: BlockPlace,
}

/// Everybody else in the text of one editor.
#[derive(Debug, Clone, PartialEq)]
pub struct People {
    pub dom: DomId,
    /// The DOM id of the editing host; its blocks are `EDITOR-0`, `EDITOR-1` and so on.
    pub editor: AzString,
    pub places: Vec<PersonPlace>,
}

impl LayoutWindow {
    /// These are the people in an editor now, instead of those before. Who stands in a block the page does not
    /// have is not shown. Nobody of this window is changed: an owner that is this keyboard or another one here
    /// is left out.
    pub fn show_people(&mut self, people: &People) {
        self.set_people(people);
        self.repaint_carets(people.dom);
    }

    /// [`Self::show_people`] without painting them.
    pub(crate) fn set_people(&mut self, people: &People) {
        let shown: Vec<(IdentifiedSelection, AzString)> = people
            .places
            .iter()
            .filter(|person| !person.owner.is_local() && !person.owner.is_seat())
            .flat_map(|person| {
                let parts = self.parts_of(people.dom, person);
                parts.into_iter().map(|part| (part, person.name.clone()))
            })
            .collect();
        let mut kept = core::mem::take(&mut self.text_edit_manager.people);
        kept.retain(|person| person.block.dom() != people.dom || !self.is_in_editor(person.block, people.editor.as_str()));
        for (part, name) in shown {
            self.text_edit_manager.owner_names.insert(part.owner, name);
            kept.push(part);
        }
        self.text_edit_manager.owner_names.retain(|owner, _| kept.iter().any(|person| person.owner == *owner));
        self.text_edit_manager.people = kept;
        self.text_edit_manager.mark_dirty();
    }

    /// What a person has selected, block by block, and the caret: in the last part.
    fn parts_of(&self, dom: DomId, person: &PersonPlace) -> Vec<IdentifiedSelection> {
        let Some((caret_node, caret)) = self.place_on_the_page(dom, &person.caret) else {
            return Vec::new();
        };
        let part = |block: TextBlock, start, end, is_part: bool| {
            let selection = if start == end { Selection::Cursor(end) } else { Selection::Range(SelectionRange { start, end }) };
            IdentifiedSelection {
                color: Some(person.color).into(),
                is_part,
                ..IdentifiedSelection::new(person.owner, block, selection)
            }
        };
        let anchor = self.place_on_the_page(dom, &person.anchor).unwrap_or((caret_node, caret));
        if anchor.0 == caret_node {
            let range = self.range_in_block(caret_node, anchor.1, caret);
            return range.map(|(block, range)| part(block, range.start, range.end, false)).into_iter().collect();
        }
        // Over several blocks: the rest of the first, whole ones, the beginning of the last.
        let ends = (self.range_in_block(anchor.0, anchor.1, anchor.1), self.range_in_block(caret_node, caret, caret));
        let (Some((from, from_at)), Some((to, to_at))) = ends else {
            return Vec::new();
        };
        let host = self.find_contenteditable_host(caret_node);
        let blocks = host.map_or_default(|host| self.text_blocks_within(host.dom_node()));
        let is_between = |block: &&TextBlock| from.min(to) < **block && **block < from.max(to);
        let mut parts = Vec::new();
        let is_upwards = to < from;
        if let Some(edge) = self.block_edge_caret(from, !is_upwards) {
            parts.push(part(from, from_at.end, edge, true));
        }
        for block in blocks.iter().filter(is_between) {
            if let (Some(start), Some(end)) = (self.block_edge_caret(*block, false), self.block_edge_caret(*block, true)) {
                parts.push(part(*block, start, end, true));
            }
        }
        let edge = self.block_edge_caret(to, is_upwards).unwrap_or(to_at.end);
        parts.push(part(to, edge, to_at.end, false));
        parts
    }

    /// Whether `block` is in the text of the editor with the DOM id `editor`: its host, or one of its pages.
    fn is_in_editor(&self, block: TextBlock, editor: &str) -> bool {
        let Some(styled) = self.layout_results.get(&block.dom()).map(|result| &result.styled_dom) else {
            return false;
        };
        let (nodes, hierarchy) = (styled.node_data.as_container(), styled.node_hierarchy.as_container());
        let is_named = |node: NodeId| {
            let mut ids = nodes.get(node).into_iter().flat_map(|data| data.attributes().as_ref()).filter_map(|a| a.as_id());
            ids.any(|id| id.strip_prefix(editor).is_some_and(|rest| rest.is_empty() || rest.starts_with('-')))
        };
        let parent = |node: &NodeId| hierarchy.get(*node).and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id);
        core::iter::successors(Some(block.container()), parent).any(is_named)
    }

    /// The name of the person whose caret is at `pointer`, a place in the window, when the text it is in is
    /// under it: `hovered` are the elements there.
    pub(crate) fn person_at(&self, pointer: LogicalPosition, hovered: &[DomNodeId]) -> Option<(AzString, LogicalRect)> {
        self.text_edit_manager.people.iter().filter(|person| !person.is_part).find_map(|person| {
            let name = self.text_edit_manager.owner_names.get(&person.owner).filter(|name| !name.as_str().is_empty())?;
            if !hovered.contains(&person.block.container_dom_node()) {
                return None;
            }
            let caret = self.cursor_rect_for(person.block, &person.cursor())?;
            let caret = self.cursor_rect_viewport_for(person.block, caret)?;
            let (left, top) = (caret.origin.x - BESIDE_PX, caret.origin.y);
            let is_there = pointer.x >= left
                && pointer.x <= caret.origin.x + caret.size.width + BESIDE_PX
                && pointer.y >= top
                && pointer.y <= top + caret.size.height;
            is_there.then(|| (name.clone(), caret))
        })
    }
}

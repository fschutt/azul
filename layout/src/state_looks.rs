//! The look a state of the pointer or of a pressed key gives a page: `:hover` and `:active`.
//!
//! The shells and the scenario runner hand the events of a pass to [`LayoutWindow::show_pointer_states`] and do what
//! it asks for. (Each had its own copy: the runner's built the whole list for a hover, showed no `transform` of one,
//! and knew no `:active` at all, so no scene saw what a press looks like.)

use std::collections::BTreeMap;

use azul_core::{
    diff::paints_nothing,
    dom::{DomId, NodeId},
    events::{EventType, ProcessEventResult, SyntheticEvent},
    styled_dom::{ActiveChange, HoverChange, NodeHierarchyItem, RestyleResult},
};

use crate::window::LayoutWindow;

/// What becomes of the nodes that are pressed already when a press or a release is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressedBefore {
    /// They stay pressed: nothing was released.
    Stay,
    /// They are released, every one: the pointer may have left the node it was pressed on.
    LetGo,
}

/// The change of `dom` among the hovered ones, an empty one at first.
fn change_of(hovered: &mut BTreeMap<DomId, HoverChange>, dom: DomId) -> &mut HoverChange {
    hovered.entry(dom).or_insert_with(|| HoverChange { left_nodes: Vec::new(), entered_nodes: Vec::new() })
}

impl LayoutWindow {
    /// The nodes the pointer entered and left and the ones it pressed or let go in `events` take their looks: `:hover`
    /// and `:active` need no new page. `DoNothing` when no look changed.
    pub fn show_pointer_states(&mut self, events: &[SyntheticEvent]) -> ProcessEventResult {
        let mut hovered: BTreeMap<DomId, HoverChange> = BTreeMap::new();
        let mut pressed: BTreeMap<DomId, Vec<NodeId>> = BTreeMap::new();
        let mut before = PressedBefore::Stay;
        let mut a_key_went_up = false;
        for event in events {
            let dom = event.target.dom;
            match (event.event_type, event.target.node.into_crate_internal()) {
                (EventType::MouseEnter, Some(node)) => change_of(&mut hovered, dom).entered_nodes.push(node),
                (EventType::MouseLeave, Some(node)) => change_of(&mut hovered, dom).left_nodes.push(node),
                (EventType::MouseDown, Some(node)) => pressed.entry(dom).or_default().push(node),
                (EventType::MouseUp, _) => before = PressedBefore::LetGo,
                (EventType::KeyUp, _) => a_key_went_up = true,
                _ => {}
            }
        }
        // What a key pressed (Space on a button) is let go with the key, or with the pointer.
        if (a_key_went_up || before == PressedBefore::LetGo)
            && core::mem::take(&mut self.focus_manager.pressed_by_key)
        {
            before = PressedBefore::LetGo;
        }
        self.restyle_hovered(hovered).max(self.restyle_pressed(&pressed, before))
    }

    /// `:hover` for the nodes the pointer entered and left, by DOM.
    pub fn restyle_hovered(&mut self, by_dom: BTreeMap<DomId, HoverChange>) -> ProcessEventResult {
        let mut result = ProcessEventResult::DoNothing;
        for (dom_id, change) in by_dom {
            // The states before the flip: a declared `animation` fades from them.
            let before =
                self.node_states(dom_id, change.left_nodes.iter().chain(change.entered_nodes.iter()).copied());
            let Some(layout_result) = self.layout_results.get_mut(&dom_id) else {
                continue;
            };
            let restyled = layout_result.styled_dom.restyle_on_state_change(None, Some(change), None);
            // Before the empty check: a property in mid-fade is invisible to the restyle's diff (its override answers
            // for both states), and its reversal is still owed.
            let _faded = self.seed_state_change_transitions(dom_id, &before, &restyled.changed_nodes);
            if !restyled.changed_nodes.is_empty() {
                result = result.max(self.show_restyle(dom_id, &restyled));
            }
        }
        result
    }

    /// `:active` for the nodes that are pressed now, by DOM, each with the nodes around it (Selectors 4: a press hits
    /// the deepest node), and for the ones that were pressed before, in every DOM.
    pub fn restyle_pressed(
        &mut self,
        pressed: &BTreeMap<DomId, Vec<NodeId>>,
        before: PressedBefore,
    ) -> ProcessEventResult {
        let dom_ids: Vec<DomId> = match before {
            PressedBefore::Stay => pressed.keys().copied().collect(),
            PressedBefore::LetGo => self.layout_results.keys().copied().collect(),
        };
        let mut result = ProcessEventResult::DoNothing;
        for dom_id in dom_ids {
            let Some(layout_result) = self.layout_results.get(&dom_id) else {
                continue;
            };
            let deactivated: Vec<NodeId> = match before {
                PressedBefore::Stay => Vec::new(),
                PressedBefore::LetGo => (layout_result.styled_dom.styled_nodes.as_ref().iter().enumerate())
                    .filter(|(_, node)| node.styled_node_state.active)
                    .map(|(index, _)| NodeId::new(index))
                    .collect(),
            };
            let hierarchy = layout_result.styled_dom.node_hierarchy.as_container();
            let mut activated: Vec<NodeId> = Vec::new();
            for node in pressed.get(&dom_id).into_iter().flatten() {
                let mut around = Some(*node);
                while let Some(at) = around {
                    if !activated.contains(&at) {
                        activated.push(at);
                    }
                    around = hierarchy.get(at).and_then(NodeHierarchyItem::parent_id);
                }
            }
            if deactivated.is_empty() && activated.is_empty() {
                continue;
            }
            // The states before the flip: a declared `animation` fades from them.
            let states = self.node_states(dom_id, deactivated.iter().chain(activated.iter()).copied());
            let Some(layout_result) = self.layout_results.get_mut(&dom_id) else {
                continue;
            };
            let change = ActiveChange { deactivated, activated };
            let restyled = layout_result.styled_dom.restyle_on_state_change(None, None, Some(change));
            let _faded = self.seed_state_change_transitions(dom_id, &states, &restyled.changed_nodes);
            if !restyled.changed_nodes.is_empty() {
                result = result.max(self.show_restyle(dom_id, &restyled));
            }
        }
        result
    }

    /// What a change of a state did to the styles of `dom_id` is shown as cheaply as it can be: by the values of a
    /// `transform` or an `opacity`, by the few runs of the list it paints, by a new list. Or it asks for a layout, and
    /// the pass that follows finds the nodes it is for.
    pub fn show_restyle(&mut self, dom_id: DomId, restyled: &RestyleResult) -> ProcessEventResult {
        let without_the_unpainted;
        let restyled = if restyled.changed_nodes.values().flatten().any(|c| paints_nothing(c.current_prop.get_type())) {
            without_the_unpainted = restyled.what_is_painted();
            &without_the_unpainted
        } else {
            restyled
        };
        if restyled.changed_nodes.is_empty() {
            // The shape of the pointer alone.
            return ProcessEventResult::ShouldReRenderCurrentWindow;
        }
        self.stage_css_dirty(dom_id, restyled);
        if restyled.needs_layout {
            return ProcessEventResult::ShouldIncrementalRelayout;
        }
        if restyled.gpu_only_changes && self.publish_gpu_only_restyle(dom_id, &restyled.changed_nodes) {
            self.serve_paint_dirt(dom_id);
        } else if !self.patch_restyled_decorations(dom_id, &restyled.changed_nodes) {
            self.regenerate_display_list_for_dom(dom_id);
        }
        ProcessEventResult::ShouldReRenderCurrentWindow
    }
}

#[cfg(test)]
#[path = "state_looks_test.rs"]
mod tests;

//! What a node still hears when it leaves its page.
//!
//! A rebuild that does not carry a node over takes its handlers with it: in the new document there is nobody
//! to tell. So what it hears is resolved from its OLD data while that is at hand, and waits in
//! [`LayoutWindow::pending_unmount_invocations`] for the shell: that it goes (`BeforeUnmount`), and that it
//! lost the focus (`FocusLost`), when the keyboard of some seat was in it.
//!
//! The page of the window, the content of a view and a view that goes with its host all do it here. Only the
//! window's page did: a field that vanished from a view never told its app that the typing was over, and its
//! index was looked up in the window's page, where it names another node.

use alloc::vec::Vec;

use azul_core::{
    callbacks::CoreCallbackData,
    dom::{DomId, DomNodeId, NodeData, NodeId},
    events::{
        ComponentEventFilter, EventData, EventFilter, EventSource, EventType, FocusEventFilter, LifecycleEventData,
        LifecycleReason, SyntheticEvent,
    },
    geom::LogicalRect,
    styled_dom::{NodeHierarchyItemId, StyledDom},
    task::Instant,
};

use crate::{managers::NodeIdMap, window::LayoutWindow};

/// A handler and the event it is called with.
pub type Farewell = (CoreCallbackData, SyntheticEvent);

/// The handlers `gone` has for `what`, each with `event`.
#[must_use]
pub fn farewells(gone: &NodeData, what: EventFilter, event: &SyntheticEvent) -> Vec<Farewell> {
    gone.get_callbacks()
        .as_ref()
        .iter()
        .filter(|handler| handler.event == what)
        .map(|handler| (handler.clone(), event.clone()))
        .collect()
}

/// What a node with the unmount `event` hears.
#[must_use]
pub fn unmount_farewells(gone: &NodeData, event: &SyntheticEvent) -> Vec<Farewell> {
    farewells(gone, EventFilter::Component(ComponentEventFilter::BeforeUnmount), event)
}

impl LayoutWindow {
    /// The nodes of `dom` with a seat's focus in them that `map` carries nowhere, with their data in `nodes`,
    /// the document `dom` was. Read before [`Self::remap_node_ids`], which drops those focuses.
    pub(crate) fn focused_nodes_that_go(
        &self,
        dom: DomId,
        nodes: &[NodeData],
        map: &NodeIdMap,
    ) -> Vec<(NodeId, NodeData)> {
        self.focus_manager
            .focused_nodes_in(dom)
            .into_iter()
            .filter(|node| map.resolve(*node).is_none())
            .filter_map(|node| Some((node, nodes.get(node.index())?.clone())))
            .collect()
    }

    /// Queues the `FocusLost` of every node of `dom` whose focus the rebuild dropped. `old_node` finds a node
    /// in the document `dom` was. When nobody else took the focus and `page`, the document `dom` is now, has
    /// the same editor again, the writing goes on there ([`Self::follow_the_editor`]).
    pub fn tell_the_lost_focus<'a>(
        &mut self,
        dom: DomId,
        page: Option<&StyledDom>,
        old_node: impl Fn(NodeId) -> Option<&'a NodeData>,
    ) {
        for lost in self.focus_manager.take_focus_lost_to_unmount(dom) {
            let Some(gone) = lost.node.into_crate_internal().and_then(&old_node) else {
                continue;
            };
            if let Some(page) = page.filter(|_| self.focus_manager.get_focused_node().is_none()) {
                self.follow_the_editor(gone, dom, page);
            }
            let blur = SyntheticEvent::new(
                EventType::Blur,
                EventSource::Lifecycle,
                lost,
                Instant::now(),
                EventData::None,
            );
            self.pending_unmount_invocations
                .extend(farewells(gone, EventFilter::Focus(FocusEventFilter::FocusLost), &blur));
        }
    }

    /// Drops what every manager holds for the child DOM of a view whose host is gone, and queues what its nodes
    /// hear: all of them go.
    pub(crate) fn dismiss_child_nodes(&mut self, child: DomId) {
        let nobody_stays = NodeIdMap::default();
        let (focused, unmounts) = {
            let nodes = self.old_nodes_of_child(child);
            (
                self.focused_nodes_that_go(child, nodes, &nobody_stays),
                unmounts_of_all(child, nodes),
            )
        };
        self.remap_node_ids(child, &nobody_stays);
        self.pending_unmount_invocations.extend(unmounts);
        self.tell_the_lost_focus(child, None, |node| node_among(&focused, node));
    }

    /// The nodes of the child DOM `child` as it was last rendered: laid out, set aside for the pass that is
    /// running, or left by a view that is hidden. None for a child that never was.
    fn old_nodes_of_child(&self, child: DomId) -> &[NodeData] {
        let result = self
            .layout_results
            .get(&child)
            .or_else(|| self.retired_child_results.get(&child));
        match (result, self.previous_child_arenas.get(&child)) {
            (Some(result), _) => result.styled_dom.node_data.as_ref(),
            (None, Some((nodes, _))) => nodes.as_slice(),
            (None, None) => &[],
        }
    }
}

/// `node` in what [`LayoutWindow::focused_nodes_that_go`] found.
pub(crate) fn node_among(found: &[(NodeId, NodeData)], node: NodeId) -> Option<&NodeData> {
    found.iter().find(|(id, _)| *id == node).map(|(_, data)| data)
}

/// What the nodes of `child` hear when every one of them goes.
fn unmounts_of_all(child: DomId, nodes: &[NodeData]) -> Vec<Farewell> {
    let event_of = |index: usize| {
        SyntheticEvent::new(
            EventType::Unmount,
            EventSource::Lifecycle,
            DomNodeId {
                dom: child,
                node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(index))),
            },
            Instant::now(),
            EventData::Lifecycle(LifecycleEventData {
                reason: LifecycleReason::Unmount,
                previous_bounds: Some(LogicalRect::zero()),
                current_bounds: LogicalRect::zero(),
            }),
        )
    };
    nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| !node.get_callbacks().as_ref().is_empty())
        .flat_map(|(index, node)| unmount_farewells(node, &event_of(index)))
        .collect()
}

#[cfg(test)]
#[path = "leaving_nodes_test.rs"]
mod leaving_nodes_test;

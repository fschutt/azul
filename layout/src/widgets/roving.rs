//! WAI-ARIA APG "roving tabindex" for composite widgets.
//!
//! A radio group, a segmented control, a tab list, a listbox, a tree and a
//! date grid are each ONE stop in the Tab order. Tab lands on the group's
//! active item (the checked radio, the selected segment, the active tab, the
//! selected row, the chosen day) - or on its first item when nothing is
//! active - and the next Tab leaves the group. Inside the group the ARROW keys
//! move between items, and the Tab stop moves with them:
//!
//! * the active item is built with `TabIndex::Auto`, every other item with
//!   `TabIndex::NoKeyboardFocus` (focusable by click and from code, never by
//!   Tab) - [`item_tab_index`] / [`stop_index`];
//! * an arrow handler (`EventFilter::Focus(VirtualKeyDown)` on every item)
//!   works out the target item, rewrites the tab indices through
//!   `CallbackInfo::set_tab_index` and focuses the target - [`move_stop`];
//!   a click only rewrites them, because the click already focused the row -
//!   [`set_stop`];
//! * a handled key calls `prevent_default`, so the engine's spatial
//!   navigation does not ALSO move focus. A key held with Alt, Ctrl, Cmd or
//!   Shift is left alone - [`plain_key`] - so OS and app shortcuts survive.
//!
//! The mechanics live here so every composite widget behaves the same; which
//! keys do what (wrap or not, move-and-select or move-only, Home/End, the
//! grid's week/month steps) stays with each widget.

use alloc::vec::Vec;

use azul_core::{
    a11y::{AccessibilityState, AccessibilityStateVec},
    callbacks::FocusTarget,
    dom::{DomNodeId, TabIndex},
    window::{KeyboardState, VirtualKeyCode},
};

use crate::callbacks::CallbackInfo;

/// The tab index item `index` of a roving group is built with when item
/// `stop` holds the group's one Tab stop.
#[must_use]
pub(crate) const fn item_tab_index(index: usize, stop: usize) -> TabIndex {
    if index == stop {
        TabIndex::Auto
    } else {
        TabIndex::NoKeyboardFocus
    }
}

/// Which item of a `count`-item group holds the Tab stop: `active` when it
/// names an item, the first item otherwise (APG: "if no item is selected,
/// focus lands on the first").
#[must_use]
pub(crate) const fn stop_index(active: Option<usize>, count: usize) -> usize {
    match active {
        Some(i) if i < count => i,
        _ => 0,
    }
}

/// The key a composite widget may claim: the key being pressed, or `None`
/// when Alt, Ctrl, Cmd (super) or Shift is held. Those chords belong to the
/// OS and the app (Alt+arrow is "back" in many shells, Cmd+arrow jumps
/// lines), so the widget must neither act on them nor `prevent_default`.
#[must_use]
pub(crate) fn plain_key(ks: &KeyboardState) -> Option<VirtualKeyCode> {
    if ks.alt_down() || ks.ctrl_down() || ks.super_down() || ks.shift_down() {
        return None;
    }
    ks.current_virtual_keycode.into_option()
}

/// A move along a one-dimensional group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Previous,
    Next,
    First,
    Last,
}

/// The item a `step` from `current` lands on, in a group of `count` items.
///
/// `wrap` makes Previous on the first item land on the last and Next on the
/// last land on the first, as a radio group and a tab list do; without it the
/// ends hold, as in a listbox or a tree. `None` for an empty group. A
/// `current` past the end is treated as the last item.
#[must_use]
pub(crate) const fn step_target(
    current: usize,
    count: usize,
    step: Step,
    wrap: bool,
) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let last = count - 1;
    let current = if current > last { last } else { current };
    Some(match step {
        Step::First => 0,
        Step::Last => last,
        Step::Previous => {
            if current > 0 {
                current - 1
            } else if wrap {
                last
            } else {
                0
            }
        }
        Step::Next => {
            if current < last {
                current + 1
            } else if wrap {
                0
            } else {
                last
            }
        }
    })
}

/// The children of `parent`, in document order.
#[must_use]
pub(crate) fn children_of(info: &CallbackInfo, parent: DomNodeId) -> Vec<DomNodeId> {
    let mut out = Vec::new();
    let mut cur = info.get_first_child(parent);
    while let Some(node) = cur {
        out.push(node);
        cur = info.get_next_sibling(node);
    }
    out
}

/// Whether `node` carries the class `class`.
#[must_use]
pub(crate) fn has_class(info: &CallbackInfo, node: DomNodeId, class: &str) -> bool {
    info.get_node_classes(node)
        .as_ref()
        .iter()
        .any(|c| c.as_str() == class)
}

/// The children of `parent` that carry `class`, in document order: a group's
/// items, told apart by their class from anything else among the children
/// (a tab list's spacers) - and from the inner nodes of an item, should a
/// hit ever resolve to one of those.
#[must_use]
pub(crate) fn items_of(info: &CallbackInfo, parent: DomNodeId, class: &str) -> Vec<DomNodeId> {
    children_of(info, parent)
        .into_iter()
        .filter(|n| has_class(info, *n, class))
        .collect()
}

/// Makes `items[stop]` the group's one Tab stop WITHOUT moving focus - for a
/// click, which has already focused the clicked item.
///
/// Every item is written, not just the old and the new stop: the group then
/// heals whatever state its stop was in (a stale build, an out-of-range
/// selection) instead of trusting it.
pub(crate) fn set_stop(info: &mut CallbackInfo, items: &[DomNodeId], stop: usize) {
    if stop >= items.len() {
        return;
    }
    for (i, item) in items.iter().enumerate() {
        info.set_tab_index(*item, item_tab_index(i, stop));
    }
}

/// Makes `items[stop]` the group's one Tab stop and focuses it - what an
/// arrow key does.
pub(crate) fn move_stop(info: &mut CallbackInfo, items: &[DomNodeId], stop: usize) {
    let Some(target) = items.get(stop).copied() else {
        return;
    };
    set_stop(info, items, stop);
    info.set_focus(FocusTarget::Id(target));
}

/// Announces LIVE which item of the group is the chosen one: `items[chosen]`
/// gets the state `on` (checked, selected), every other item `off` (or no
/// state at all). A click or an arrow key changes the choice without a
/// rebuild, so the states the widget published when it was built would keep
/// telling a screen reader about the item the user just left.
///
/// Each item's states are replaced wholesale
/// (`CallbackInfo::set_accessibility_state`): the chosen-or-not state is the
/// only one these group items carry.
pub(crate) fn announce_chosen(
    info: &mut CallbackInfo,
    items: &[DomNodeId],
    chosen: usize,
    on: AccessibilityState,
    off: Option<AccessibilityState>,
) {
    if chosen >= items.len() {
        return;
    }
    for (i, item) in items.iter().enumerate() {
        let state = if i == chosen { Some(on) } else { off };
        let states: Vec<AccessibilityState> = state.into_iter().collect();
        info.set_accessibility_state(*item, states.into());
    }
}

/// The states of one item of a group that has a selection (a tab, a list
/// row, an option, a tile): `Selected` for the chosen one, `Unselected` for
/// the others. An item with no state at all would be told as one that cannot
/// be selected, so the user would never hear which of the items the chosen
/// one is not.
#[must_use]
pub(crate) fn selection_states(selected: bool) -> AccessibilityStateVec {
    AccessibilityStateVec::from_vec(alloc::vec![if selected {
        AccessibilityState::Selected
    } else {
        AccessibilityState::Unselected
    }])
}

/// Announces LIVE which item of a selection group is the selected one
/// ([`selection_states`] for every item): the same as [`announce_chosen`],
/// for a group whose other items are told as not selected.
pub(crate) fn announce_selected(info: &mut CallbackInfo, items: &[DomNodeId], chosen: usize) {
    if chosen >= items.len() {
        return;
    }
    for (i, item) in items.iter().enumerate() {
        info.set_accessibility_state(*item, selection_states(i == chosen));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_stop_is_built_as_a_tab_stop() {
        assert_eq!(item_tab_index(2, 2), TabIndex::Auto);
        assert_eq!(item_tab_index(0, 2), TabIndex::NoKeyboardFocus);
        assert_eq!(item_tab_index(3, 2), TabIndex::NoKeyboardFocus);
    }

    #[test]
    fn an_item_that_is_not_selected_is_unselected_so_it_is_told_as_not_selected() {
        assert_eq!(
            selection_states(false).as_ref(),
            &[AccessibilityState::Unselected]
        );
        assert_eq!(
            selection_states(true).as_ref(),
            &[AccessibilityState::Selected]
        );
    }

    #[test]
    fn the_stop_is_the_active_item_or_else_the_first() {
        assert_eq!(stop_index(Some(2), 4), 2);
        assert_eq!(stop_index(Some(4), 4), 0, "an out-of-range active item");
        assert_eq!(stop_index(None, 4), 0);
        assert_eq!(stop_index(None, 0), 0);
    }

    #[test]
    fn steps_wrap_only_when_asked_to() {
        assert_eq!(step_target(0, 3, Step::Previous, true), Some(2));
        assert_eq!(step_target(2, 3, Step::Next, true), Some(0));
        assert_eq!(step_target(0, 3, Step::Previous, false), Some(0));
        assert_eq!(step_target(2, 3, Step::Next, false), Some(2));
        assert_eq!(step_target(1, 3, Step::Next, false), Some(2));
        assert_eq!(step_target(1, 3, Step::Previous, false), Some(0));
        assert_eq!(step_target(1, 3, Step::First, true), Some(0));
        assert_eq!(step_target(1, 3, Step::Last, true), Some(2));
        assert_eq!(step_target(9, 3, Step::Previous, false), Some(1));
        assert_eq!(step_target(0, 0, Step::Next, true), None);
    }

    #[test]
    #[allow(clippy::field_reassign_with_default)] // keyboard state built key by key
    fn a_held_modifier_leaves_the_key_to_the_os_and_the_app() {
        let mut ks = KeyboardState::default();
        ks.current_virtual_keycode = Some(VirtualKeyCode::Down).into();
        ks.pressed_virtual_keycodes = vec![VirtualKeyCode::Down].into();
        assert_eq!(plain_key(&ks), Some(VirtualKeyCode::Down));
        for m in [
            VirtualKeyCode::LAlt,
            VirtualKeyCode::RControl,
            VirtualKeyCode::LWin,
            VirtualKeyCode::LShift,
        ] {
            ks.pressed_virtual_keycodes = vec![m, VirtualKeyCode::Down].into();
            assert_eq!(plain_key(&ks), None, "{m:?}+Down must not be claimed");
        }
    }
}

/// Test harness shared by the composite widgets' tests: it drives a widget's
/// REAL key handler (the one registered on the focused node) and the REAL Tab
/// order (`resolve_focus_target`) over a laid-out-free `StyledDom`.
#[cfg(test)]
pub(crate) mod test_support {
    use std::{
        collections::{BTreeMap, BTreeSet, HashMap},
        sync::{Arc, Mutex},
    };

    use azul_core::{
        callbacks::{FocusTarget, Update},
        dom::{DomId, DomNodeId, EventFilter, FormattingContext, NodeId},
        events::FocusEventFilter,
        geom::{LogicalRect, LogicalSize, OptionLogicalPosition},
        gl::OptionGlContextPtr,
        hit_test::ScrollPosition,
        refany::OptionRefAny,
        resources::RendererResources,
        styled_dom::{NodeHierarchyItemId, StyledDom},
        window::{MonitorVec, RawWindowHandle, VirtualKeyCode},
    };
    use azul_css::system::SystemStyle;
    use rust_fontconfig::FcFontCache;

    #[cfg(feature = "icu")]
    use crate::icu::IcuLocalizerHandle;
    use crate::{
        callbacks::{
            Callback, CallbackChange, CallbackInfo, CallbackInfoRefData, ExternalSystemCallbacks,
        },
        managers::focus_cursor::{resolve_focus_target, FocusResolution},
        solver3::{
            display_list::DisplayList,
            geometry::PackedBoxProps,
            layout_tree::{LayoutNodeHot, LayoutNodeId, LayoutTree},
        },
        window::{DomLayoutResult, LayoutWindow},
        window_state::FullWindowState,
    };

    /// A `DomLayoutResult` with an EMPTY layout tree: the Tab order and the
    /// hierarchy walks a key handler does read only the styled DOM, so no
    /// real layout (and no font) is needed.
    fn layout_result(styled_dom: StyledDom) -> DomLayoutResult {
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

    /// `layout_result` with the nodes in `sizes` laid out: `(dom node, (width, height))`, so a
    /// handler that asks for the size of the node it hit (`get_hit_node_rect`) gets it. Every
    /// node sits at the origin.
    fn layout_result_sized(styled_dom: StyledDom, sizes: &[(usize, (f32, f32))]) -> DomLayoutResult {
        let mut result = layout_result(styled_dom);
        let mut dom_to_layout = BTreeMap::new();
        let mut nodes = Vec::new();
        for (layout_index, (dom_node, (width, height))) in sizes.iter().enumerate() {
            dom_to_layout.insert(NodeId::new(*dom_node), vec![LayoutNodeId::new(layout_index)]);
            nodes.push(LayoutNodeHot {
                box_props: PackedBoxProps::default(),
                dom_node_id: Some(NodeId::new(*dom_node)),
                used_size: Some(LogicalSize::new(*width, *height)),
                formatting_context: FormattingContext::Flex,
                parent: None,
            });
        }
        let tree = Arc::make_mut(&mut result.layout_tree);
        tree.nodes = nodes;
        tree.dom_to_layout = dom_to_layout.into();
        result.calculated_positions = sizes
            .iter()
            .map(|_| azul_core::geom::LogicalPosition::zero())
            .collect();
        result
    }

    /// The nodes `presses` Tab presses land on, one after the other, starting
    /// with focus on `from` (`None` = nothing focused). Shift+Tab when
    /// `forward` is false. This is the engine's own Tab order.
    pub(crate) fn tab_walk(
        styled: &StyledDom,
        from: Option<DomNodeId>,
        forward: bool,
        presses: usize,
    ) -> Vec<DomNodeId> {
        let mut results = BTreeMap::new();
        results.insert(DomId::ROOT_ID, layout_result(styled.clone()));
        let target = if forward {
            FocusTarget::Next
        } else {
            FocusTarget::Previous
        };
        let mut at = from;
        let mut out = Vec::with_capacity(presses);
        for _ in 0..presses {
            match resolve_focus_target(&target, &results, at, &BTreeSet::new()) {
                Ok(FocusResolution::Resolved(n)) => {
                    out.push(n);
                    at = Some(n);
                }
                _ => break,
            }
        }
        out
    }

    /// Applies the `SetNodeTabIndex` writes in `changes` to `styled`, as the
    /// shell does after the callback returns.
    pub(crate) fn apply_tab_index_writes(styled: &mut StyledDom, changes: &[CallbackChange]) {
        for change in changes {
            if let CallbackChange::SetNodeTabIndex {
                node_id, tab_index, ..
            } = change
            {
                if node_id.index() < styled.node_data.as_ref().len() {
                    styled.node_data.as_container_mut()[*node_id].set_tab_index(*tab_index);
                }
            }
        }
    }

    /// Presses `key` - holding the `held` modifier keys - while `focused` has
    /// keyboard focus: runs the `Focus(VirtualKeyDown)` handler the widget
    /// registered ON THAT NODE, with the payload it registered, the way the
    /// engine dispatches a key to the focused node.
    ///
    /// `None` when the node carries no key handler at all.
    pub(crate) fn press(
        styled: &StyledDom,
        focused: DomNodeId,
        key: VirtualKeyCode,
        held: &[VirtualKeyCode],
    ) -> Option<(Update, Vec<CallbackChange>)> {
        let mut current_window_state = FullWindowState::default();
        current_window_state.keyboard_state.current_virtual_keycode = Some(key).into();
        let mut pressed: Vec<VirtualKeyCode> = held.to_vec();
        pressed.push(key);
        current_window_state.keyboard_state.pressed_virtual_keycodes = pressed.into();
        run(
            styled,
            focused,
            EventFilter::Focus(FocusEventFilter::VirtualKeyDown),
            current_window_state,
            None,
            None,
            &[],
        )
    }

    /// The system's BACK while `focused` has the focus: `press` of an Escape in the key pass of a BACK (`CallbackInfo::is_system_back`).
    pub(crate) fn press_back(styled: &StyledDom, focused: DomNodeId) -> Option<(Update, Vec<CallbackChange>)> {
        let mut state = FullWindowState::default();
        state.keyboard_state.current_virtual_keycode = Some(VirtualKeyCode::Escape).into();
        state.keyboard_state.pressed_virtual_keycodes = vec![VirtualKeyCode::Escape].into();
        let event = EventFilter::Focus(FocusEventFilter::VirtualKeyDown);
        run(styled, focused, event, state, None, Some(Pass::Back), &[])
    }

    /// `(primary, other)`: the key of the host's PRIMARY shortcut modifier
    /// (Cmd = `LWin` under the Mac's conventions, `LControl` elsewhere) and
    /// the other command key, which must NOT act as the primary one (Ctrl on
    /// a Mac, the Win key elsewhere). A test that holds both covers the
    /// convention of whichever host runs it.
    pub(crate) fn command_keys() -> (VirtualKeyCode, VirtualKeyCode) {
        if azul_core::window::mac_shortcut_conventions() {
            (VirtualKeyCode::LWin, VirtualKeyCode::LControl)
        } else {
            (VirtualKeyCode::LControl, VirtualKeyCode::LWin)
        }
    }

    /// Presses `key` - holding the `held` modifier keys - as the WINDOW
    /// delivers it: runs the `Window(VirtualKeyDown)` handler the widget
    /// registered on `target` (a shell root's F6 hook, a backstage's
    /// Escape), which fires whatever node has the focus.
    ///
    /// `None` when the node carries no window-level key handler.
    pub(crate) fn press_window(
        styled: &StyledDom,
        target: DomNodeId,
        key: VirtualKeyCode,
        held: &[VirtualKeyCode],
    ) -> Option<(Update, Vec<CallbackChange>)> {
        let mut current_window_state = FullWindowState::default();
        current_window_state.keyboard_state.current_virtual_keycode = Some(key).into();
        let mut pressed: Vec<VirtualKeyCode> = held.to_vec();
        pressed.push(key);
        current_window_state.keyboard_state.pressed_virtual_keycodes = pressed.into();
        run(
            styled,
            target,
            EventFilter::Window(azul_core::events::WindowEventFilter::VirtualKeyDown),
            current_window_state,
            None,
            None,
            &[],
        )
    }

    /// Fires `event` on `target`: runs the handler the widget registered ON
    /// THAT NODE for exactly that event, with the payload it registered - a
    /// click on a node, as the engine dispatches it to the node it hit.
    ///
    /// `None` when the node carries no handler for `event`.
    pub(crate) fn fire(
        styled: &StyledDom,
        target: DomNodeId,
        event: EventFilter,
    ) -> Option<(Update, Vec<CallbackChange>)> {
        run(styled, target, event, FullWindowState::default(), None, None, &[])
    }

    /// `fire` with the pointer at `at` (logical px from the top left of the
    /// node the widget registered the handler on, as the engine measures
    /// it) and the keys `held` down: the real `LeftMouseDown`, `MouseMove`,
    /// `RightMouseUp` or `LongPress` handler of a widget that hit-tests
    /// itself. The window cursor is the same point. The layout of the page
    /// is empty, so a handler that asks for the size or the place of a node
    /// gets nothing.
    ///
    /// `None` when the node carries no handler for `event`.
    pub(crate) fn fire_at(
        styled: &StyledDom,
        target: DomNodeId,
        event: EventFilter,
        at: (f32, f32),
        held: &[VirtualKeyCode],
    ) -> Option<(Update, Vec<CallbackChange>)> {
        let mut current_window_state = FullWindowState::default();
        current_window_state.keyboard_state.pressed_virtual_keycodes = held.to_vec().into();
        run(styled, target, event, current_window_state, Some(at), None, &[])
    }

    /// `fire_at` on a page whose nodes in `sizes` are laid out (`(dom node, (width, height))`): the
    /// real pointer handler of a widget that measures the node it hit, such as a slider, a seek
    /// bar or a splitter.
    ///
    /// `None` when the node carries no handler for `event`.
    pub(crate) fn fire_sized(
        styled: &StyledDom,
        target: DomNodeId,
        event: EventFilter,
        at: (f32, f32),
        held: &[VirtualKeyCode],
        sizes: &[(usize, (f32, f32))],
    ) -> Option<(Update, Vec<CallbackChange>)> {
        let mut current_window_state = FullWindowState::default();
        current_window_state.keyboard_state.pressed_virtual_keycodes = held.to_vec().into();
        run(styled, target, event, current_window_state, Some(at), None, sizes)
    }

    /// `fire_at` in a window whose state is `state` (a button held, a finger down: [`mouse_at`], [`finger_at`]), the pointer at
    /// `at`: the real handler of a gesture that follows the pointer, such as a drag the window-level `MouseMove` and `TouchMove`
    /// follow.
    ///
    /// `None` when the node carries no handler for `event`.
    pub(crate) fn fire_in(
        styled: &StyledDom,
        target: DomNodeId,
        event: EventFilter,
        state: FullWindowState,
        at: (f32, f32),
    ) -> Option<(Update, Vec<CallbackChange>)> {
        run(styled, target, event, state, Some(at), None, &[])
    }

    /// [`fire_in`] on a page whose nodes in `sizes` are laid out (`(dom node, (width, height))`): the real handler of a drag
    /// that measures the node it began on.
    ///
    /// `None` when the node carries no handler for `event`.
    pub(crate) fn fire_in_sized(
        styled: &StyledDom,
        target: DomNodeId,
        event: EventFilter,
        state: FullWindowState,
        at: (f32, f32),
        sizes: &[(usize, (f32, f32))],
    ) -> Option<(Update, Vec<CallbackChange>)> {
        run(styled, target, event, state, Some(at), None, sizes)
    }

    /// The texts the callback showed as tooltips (`CallbackInfo::show_tooltip`, `show_tooltip_at`), in order.
    pub(crate) fn tooltips(changes: &[CallbackChange]) -> Vec<String> {
        changes
            .iter()
            .filter_map(|c| match c {
                CallbackChange::ShowTooltip { text, .. } => Some(text.as_str().to_string()),
                _ => None,
            })
            .collect()
    }

    /// Whether the callback hid the tooltip (`CallbackInfo::hide_tooltip`).
    pub(crate) fn tooltip_hidden(changes: &[CallbackChange]) -> bool {
        changes.iter().any(|c| matches!(c, CallbackChange::HideTooltip { .. }))
    }

    /// The nodes of `styled` that carry a handler for `event`, in document order.
    pub(crate) fn nodes_with_handler(styled: &StyledDom, event: EventFilter) -> Vec<DomNodeId> {
        let nodes = styled.node_data.as_container();
        (0..nodes.len())
            .filter(|i| nodes[NodeId::new(*i)].get_callbacks().as_ref().iter().any(|cb| cb.event == event))
            .map(|i| DomNodeId {
                dom: DomId::ROOT_ID,
                node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(i))),
            })
            .collect()
    }

    /// A window whose cursor is at `at` and whose left button is `down`.
    pub(crate) fn mouse_at(at: (f32, f32), down: bool) -> FullWindowState {
        let mut state = FullWindowState::default();
        state.mouse_state.cursor_position = azul_core::window::CursorPosition::InWindow(
            azul_core::geom::LogicalPosition::new(at.0, at.1),
        );
        state.mouse_state.left_down = down;
        state
    }

    /// A window with one finger down at `at`.
    pub(crate) fn finger_at(at: (f32, f32)) -> FullWindowState {
        let mut state = FullWindowState::default();
        state.touch_state.touch_points = alloc::vec![azul_core::window::TouchPoint {
            id: 1,
            seat_id: azul_core::window::PRIMARY_POINTER_SEAT,
            position: azul_core::geom::LogicalPosition::new(at.0, at.1),
            force: 0.5,
            major: 0.0,
            minor: 0.0,
            orientation_rad: 0.0,
            tool_type: azul_core::window::TouchToolType::Unknown,
        }]
        .into();
        state.touch_state.num_touches = 1;
        state
    }

    /// `fire` for a wheel: the `Scroll` handler of `target` with the pointer at
    /// `at` and the wheel turned by `raw` (the device's delta: a negative y is
    /// the wheel turned down, which scrolls the content forward).
    ///
    /// `None` when the node carries no handler for `Scroll`.
    pub(crate) fn fire_wheel(
        styled: &StyledDom,
        target: DomNodeId,
        at: (f32, f32),
        raw: (f32, f32),
    ) -> Option<(Update, Vec<CallbackChange>)> {
        run(
            styled,
            target,
            EventFilter::Hover(azul_core::events::HoverEventFilter::Scroll),
            FullWindowState::default(),
            Some(at),
            Some(Pass::Wheel(raw.0, raw.1)),
            &[],
        )
    }

    /// What the event pass is besides the event itself.
    #[derive(Clone, Copy)]
    enum Pass {
        /// The wheel turned by so much.
        Wheel(f32, f32),
        /// The key pass of the system's BACK.
        Back,
    }

    /// `press` and `fire`: the handler for `event` on `target`, run in a
    /// window whose state is `current_window_state`, with the pointer at
    /// `pointer` when it is given.
    fn run(
        styled: &StyledDom,
        target: DomNodeId,
        event: EventFilter,
        current_window_state: FullWindowState,
        pointer: Option<(f32, f32)>,
        pass: Option<Pass>,
        sizes: &[(usize, (f32, f32))],
    ) -> Option<(Update, Vec<CallbackChange>)> {
        let node_id = target.node.into_crate_internal()?;
        let (core_cb, data) = styled
            .node_data
            .as_container()
            .get(node_id)?
            .get_callbacks()
            .as_ref()
            .iter()
            .find(|cb| cb.event == event)
            .map(|cb| (cb.callback.clone(), cb.refany.clone()))?;
        Some(with_info(
            styled,
            target,
            current_window_state,
            pointer,
            pass,
            sizes,
            |info| Callback::from_core(core_cb).invoke(data, info),
        ))
    }

    /// One tick of a timer a handler started: `tick` runs with the timer's `data` in a window
    /// whose cursor is at `cursor` and whose left button is `left_down`, on a page whose nodes in
    /// `sizes` are laid out.
    pub(crate) fn tick_timer(
        styled: &StyledDom,
        data: azul_core::refany::RefAny,
        tick: crate::timer::TimerCallbackType,
        cursor: (f32, f32),
        left_down: bool,
        sizes: &[(usize, (f32, f32))],
    ) -> (azul_core::callbacks::TimerCallbackReturn, Vec<CallbackChange>) {
        let mut state = FullWindowState::default();
        state.mouse_state.cursor_position = azul_core::window::CursorPosition::InWindow(
            azul_core::geom::LogicalPosition::new(cursor.0, cursor.1),
        );
        state.mouse_state.left_down = left_down;
        let target = DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(0))),
        };
        with_info(styled, target, state, Some(cursor), None, sizes, |info| {
            tick(
                data,
                crate::timer::TimerCallbackInfo::create(
                    info,
                    azul_core::dom::OptionDomNodeId::None,
                    azul_core::task::Instant::Tick(azul_core::task::SystemTick::new(0)),
                    0,
                    false,
                ),
            )
        })
    }

    /// Runs `f` with a `CallbackInfo` over `styled` (the nodes in `sizes` laid out), hitting
    /// `target`, and returns its value with everything it pushed onto the change log.
    fn with_info<R>(
        styled: &StyledDom,
        target: DomNodeId,
        current_window_state: FullWindowState,
        pointer: Option<(f32, f32)>,
        pass: Option<Pass>,
        sizes: &[(usize, (f32, f32))],
        f: impl FnOnce(CallbackInfo) -> R,
    ) -> (R, Vec<CallbackChange>) {
        let mut layout_window =
            LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        layout_window
            .layout_results
            .insert(DomId::ROOT_ID, layout_result_sized(styled.clone(), sizes));
        match pass {
            Some(Pass::Wheel(x, y)) => {
                layout_window.scroll_manager.pending_wheel_event = Some(azul_core::geom::LogicalPosition::new(x, y));
            }
            Some(Pass::Back) => layout_window.set_back_key_pass(true),
            None => {}
        }

        let renderer_resources = RendererResources::default();
        let previous_window_state: Option<FullWindowState> = None;
        let gl_context = OptionGlContextPtr::None;
        let scroll_states: BTreeMap<DomId, BTreeMap<NodeHierarchyItemId, ScrollPosition>> =
            BTreeMap::new();
        let window_handle = RawWindowHandle::Unsupported;
        let system_callbacks = ExternalSystemCallbacks::rust_internal();

        let ref_data = CallbackInfoRefData {
            layout_window: &layout_window,
            renderer_resources: &renderer_resources,
            previous_window_state: &previous_window_state,
            current_window_state: &current_window_state,
            gl_context: &gl_context,
            current_scroll_manager: &scroll_states,
            current_window_handle: &window_handle,
            system_callbacks: &system_callbacks,
            system_style: Arc::new(SystemStyle::default()),
            monitors: Arc::new(Mutex::new(MonitorVec::from_const_slice(&[]))),
            #[cfg(feature = "icu")]
            icu_localizer: IcuLocalizerHandle::default(),
            ctx: core::cell::RefCell::new(OptionRefAny::None),
        };

        let changes: Arc<Mutex<Vec<CallbackChange>>> = Arc::new(Mutex::new(Vec::new()));
        let at = || -> OptionLogicalPosition {
            pointer
                .map(|(x, y)| azul_core::geom::LogicalPosition::new(x, y))
                .into()
        };
        let info = CallbackInfo::new(&ref_data, &changes, target, at(), at());
        let out = f(info);
        let recorded = core::mem::take(&mut *changes.lock().expect("change log poisoned"));
        (out, recorded)
    }

    /// The timer the callback started: its data and its tick (the last `AddTimer`).
    pub(crate) fn started_timer(
        changes: &[CallbackChange],
    ) -> Option<(azul_core::refany::RefAny, crate::timer::TimerCallbackType)> {
        changes.iter().rev().find_map(|c| match c {
            CallbackChange::AddTimer { timer, .. } => {
                Some((timer.refany.clone(), timer.callback.cb))
            }
            _ => None,
        })
    }

    /// The node the callback asked to focus (the last `FocusTarget::Id`).
    pub(crate) fn focus_request(changes: &[CallbackChange]) -> Option<DomNodeId> {
        changes.iter().rev().find_map(|c| match c {
            CallbackChange::SetFocusTarget {
                target: FocusTarget::Id(n),
            } => Some(*n),
            _ => None,
        })
    }

    /// Whether the callback cancelled the key's default action (spatial
    /// navigation / scrolling).
    pub(crate) fn prevented(changes: &[CallbackChange]) -> bool {
        changes
            .iter()
            .any(|c| matches!(c, CallbackChange::PreventDefault))
    }

    /// The accessibility states the callback announced live
    /// (`CallbackInfo::set_accessibility_state`), per node, in emission order.
    pub(crate) fn announced_states(
        changes: &[CallbackChange],
    ) -> Vec<(DomNodeId, Vec<azul_core::a11y::AccessibilityState>)> {
        changes
            .iter()
            .filter_map(|c| match c {
                CallbackChange::ChangeNodeAccessibilityState { node_id, states } => {
                    Some((*node_id, states.as_ref().to_vec()))
                }
                _ => None,
            })
            .collect()
    }

    /// The accessibility VALUES the callback announced live
    /// (`CallbackInfo::set_accessibility_value`), per node, in emission
    /// order - a spin button's new value.
    pub(crate) fn announced_values(changes: &[CallbackChange]) -> Vec<(DomNodeId, String)> {
        changes
            .iter()
            .filter_map(|c| match c {
                CallbackChange::ChangeNodeAccessibilityValue { node_id, value } => {
                    Some((*node_id, crate::engine_words::in_english(value)))
                }
                _ => None,
            })
            .collect()
    }

    /// The role and states `node` DECLARES in `styled` - what the
    /// accessibility tree is built from. `None` when it declares nothing.
    pub(crate) fn declared(
        styled: &StyledDom,
        node: DomNodeId,
    ) -> Option<(
        azul_core::a11y::AccessibilityRole,
        Vec<azul_core::a11y::AccessibilityState>,
    )> {
        let id = node.node.into_crate_internal()?;
        let nodes = styled.node_data.as_container();
        let info = nodes.get(id)?.get_accessibility_info()?;
        Some((info.role, info.states.as_ref().to_vec()))
    }
}

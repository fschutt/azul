//! Who a press at the top of a window belongs to: the window, which it moves, or what the page holds there.
//!
//! A window that draws its page behind the title bar ([`WindowDecorations::NoTitle`]) has no bar one could take hold of. So
//! the strip where the bar would be is the window's, over the whole width and on every page: a press that moves there moves
//! the window, a double click does what the system does with a double click on a title bar, a right click opens the menu of
//! the window. What stands in the strip and answers presses itself keeps them: a button, a field, a tab, text one can
//! select. A page says more with `-azul-app-region`: `drag` makes a box of any height part of the window, `no-drag` takes a
//! box out of it.
//!
//! No app has to mark anything for it, so a page without a header (a sign-in, an assistant, an error) has its strip too.
//! [`press_owner`] is the one answer: the shells act on it, and the gate of the scenes asks it along the top of every window
//! ([`LayoutWindow::window_top`]).

use azul_core::{
    dom::{AttributeType, DomId, DomNodeId, NodeData, NodeId, NodeType, TabIndex},
    events::{EventFilter, HoverEventFilter, MouseButton},
    geom::{LogicalPosition, LogicalSize},
    hit_test::FullHitTest,
    styled_dom::{NodeHierarchyItemId, StyledDom},
    window::{WindowDecorations, WindowFlags, WindowFrame, WindowType, PRIMARY_POINTER_SEAT},
};
use azul_css::props::style::transform::StyleAppRegion;

use crate::{
    headless::CpuHitTester,
    managers::hover::{deepest_node_across_doms, PointerCapture},
    solver3::getters::{get_app_region, is_node_contenteditable, is_text_selectable, MultiValue},
    window::LayoutWindow,
    window_state::FullWindowState,
};

/// The largest box that is a control when it hears presses. One that is larger both ways is a surface - a page that closes a
/// menu, a map, a list, a card - and its part in the strip is the window's: a click there is still the surface's. A box that
/// is high and narrow is a handle: the divider between two panes, the edge of a sidebar.
const LARGEST_CONTROL: f32 = 96.0;
/// How many text nodes of a box are looked at for text one can select.
const MOST_SIBLINGS: usize = 64;
/// How far the points of [`LayoutWindow::window_top`] lie apart.
const STEP: f32 = 4.0;

/// What a press asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressUse {
    /// It moves with the button down, or it is the second of a double click.
    Move,
    /// It is the secondary button's: it asks for a menu.
    Menu,
}

/// Who a press belongs to.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressOwner {
    /// The window: it moves, zooms or shows its menu.
    Window(WindowPart),
    /// Something of the page that answers presses itself.
    Content(ContentPart),
    /// The page below the strip.
    Page,
}

/// The part of the window a press took hold of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowPart {
    /// A box with `-azul-app-region: drag`.
    Declared,
    /// The strip along the top.
    Strip,
}

/// Why a press is not the window's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContentPart {
    /// A box with `-azul-app-region: no-drag` that answers no press itself.
    NoDrag,
    /// A field or a document one writes in.
    Edits,
    /// A button, a tab, a handle: something that hears a press or a drag.
    Control,
    /// Text one can select.
    Text,
    /// It has a menu of its own, or hears the secondary button.
    OwnMenu,
}

/// Whose the last presses of the primary button were. A double click is the window's only when both of its presses were: the
/// first one may close the tab that stood there, and the second then falls into the empty strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LastPresses {
    /// The last one was the page's.
    #[default]
    ThePages,
    /// The last one was the window's, the one before the page's.
    OneOfTheWindow,
    /// The last two were the window's.
    TwoOfTheWindow,
}

impl LastPresses {
    /// After one more press, which was `owner`'s.
    #[must_use]
    pub const fn and(self, owner: PressOwner) -> Self {
        match (owner, self) {
            (PressOwner::Content(_) | PressOwner::Page, _) => Self::ThePages,
            (PressOwner::Window(_), Self::ThePages) => Self::OneOfTheWindow,
            (PressOwner::Window(_), Self::OneOfTheWindow | Self::TwoOfTheWindow) => Self::TwoOfTheWindow,
        }
    }
}

/// What the system does with a double click on a title bar.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TitlebarDoubleClick {
    /// The window fills the screen, and goes back.
    #[default]
    Zoom,
    /// The window goes to the dock.
    Minimize,
    /// Nothing.
    Nothing,
}

impl TitlebarDoubleClick {
    /// The frame `window` has after the double click, or `None` when it stays as it is.
    #[must_use]
    pub const fn frame_after(self, window: &WindowFlags) -> Option<WindowFrame> {
        match (self, window.frame) {
            (Self::Nothing, _) | (_, WindowFrame::Fullscreen | WindowFrame::Minimized) => None,
            (Self::Minimize, WindowFrame::Normal | WindowFrame::Maximized) => Some(WindowFrame::Minimized),
            (Self::Zoom, WindowFrame::Maximized) => Some(WindowFrame::Normal),
            (Self::Zoom, WindowFrame::Normal) => {
                if window.is_resizable {
                    Some(WindowFrame::Maximized)
                } else {
                    None
                }
            }
        }
    }
}

/// The height of the strip, or `None` when the window has none: its title bar is the system's (or it has none at all), it
/// fills the screen, it is a menu, or it stands for a phone.
#[must_use]
pub fn strip_height(lw: &LayoutWindow, window: &FullWindowState) -> Option<f32> {
    match window.flags.decorations {
        WindowDecorations::NoTitle | WindowDecorations::NoTitleAutoInject => {}
        WindowDecorations::Normal | WindowDecorations::NoControls | WindowDecorations::None => return None,
    }
    match window.flags.window_type {
        WindowType::Normal | WindowType::Dialog => {}
        WindowType::Menu | WindowType::Tooltip => return None,
    }
    if window.flags.frame == WindowFrame::Fullscreen || window.flags.display_preset.is_simulated() {
        return None;
    }
    let area = lw.titlebar_area(window)?;
    let height = area.y + area.height;
    (height > 0.0).then_some(height)
}

/// Who a press at `at` belongs to. `hit` is what lies there.
///
/// The front-most box is asked first and then what is around it: the nearest one that says something decides. When nobody
/// says anything the strip along the top is the window's.
pub fn press_owner(
    lw: &LayoutWindow,
    window: &FullWindowState,
    hit: &FullHitTest,
    at: LogicalPosition,
    what: PressUse,
) -> PressOwner {
    let front = deepest_node_across_doms(hit);
    if let Some(owner) = front.and_then(|front| said_by_the_page(lw, front, what)) {
        return owner;
    }
    if !strip_height(lw, window).is_some_and(|height| at.y >= 0.0 && at.y < height) {
        return PressOwner::Page;
    }
    match front {
        Some(front) if holds_selectable_text(lw, front) && lw.letters_lie_at(hit, front) => {
            PressOwner::Content(ContentPart::Text)
        }
        Some(_) | None => PressOwner::Window(WindowPart::Strip),
    }
}

/// Whether a press on `target` takes hold of a box with `-azul-app-region: drag`. What one writes in stands for itself, also
/// in such a box.
#[must_use]
pub fn node_is_window_drag_region(lw: &LayoutWindow, target: DomNodeId) -> bool {
    path_from(lw, target).into_iter().find_map(|at| {
        let node = NodeOf::find(lw, at)?;
        node.region().or_else(|| node.edits().then_some(PressOwner::Content(ContentPart::Edits)))
    }) == Some(PressOwner::Window(WindowPart::Declared))
}

/// What the page says of a press on `front`, or `None` when nothing from there to the root says anything.
fn said_by_the_page(lw: &LayoutWindow, front: DomNodeId, what: PressUse) -> Option<PressOwner> {
    let path = path_from(lw, front);
    let nodes = || path.iter().filter_map(|at| NodeOf::find(lw, *at));
    match what {
        PressUse::Move => {}
        PressUse::Menu => {
            if nodes().any(|node| node.has_a_menu()) {
                return Some(PressOwner::Content(ContentPart::OwnMenu));
            }
        }
    }
    nodes().find_map(|node| node.says(lw))
}

/// `front` and everything around it, inside out, on through the hosts of nested documents.
fn path_from(lw: &LayoutWindow, front: DomNodeId) -> Vec<DomNodeId> {
    let parent_of =
        |dom: DomId, node: NodeId| lw.layout_results.get(&dom).and_then(|result| result.styled_dom.event_parent_of(node));
    let host_of = |dom: DomId| lw.virtual_view_manager.host_of_nested_dom(dom);
    let mut path = azul_core::events::get_event_path(front, &parent_of, &host_of);
    path.reverse();
    path
}

/// A node of a laid-out document.
struct NodeOf<'a> {
    styled: &'a StyledDom,
    id: NodeId,
    at: DomNodeId,
    data: &'a NodeData,
}

impl<'a> NodeOf<'a> {
    fn find(lw: &'a LayoutWindow, at: DomNodeId) -> Option<Self> {
        let id = at.node.into_crate_internal()?;
        let styled = &lw.layout_results.get(&at.dom)?.styled_dom;
        let data = styled.node_data.as_slice().get(id.index())?;
        Some(Self { styled, id, at, data })
    }

    fn says(&self, lw: &LayoutWindow) -> Option<PressOwner> {
        match self.region() {
            Some(PressOwner::Window(part)) => return Some(PressOwner::Window(part)),
            // below: a button that is taken out of the bar is a button first
            Some(PressOwner::Content(_) | PressOwner::Page) | None => {}
        }
        if self.edits() {
            return Some(PressOwner::Content(ContentPart::Edits));
        }
        if self.is_a_control(lw) {
            return Some(PressOwner::Content(ContentPart::Control));
        }
        self.region()
    }

    fn region(&self) -> Option<PressOwner> {
        let state = self.styled.styled_nodes.as_ref().get(self.id.index())?.styled_node_state;
        match get_app_region(self.styled, self.id, &state) {
            MultiValue::Exact(StyleAppRegion::Drag) => Some(PressOwner::Window(WindowPart::Declared)),
            MultiValue::Exact(StyleAppRegion::NoDrag) => Some(PressOwner::Content(ContentPart::NoDrag)),
            _ => None,
        }
    }

    fn edits(&self) -> bool {
        matches!(self.data.get_node_type(), NodeType::Input | NodeType::TextArea)
            || is_node_contenteditable(self.styled, self.id)
    }

    fn is_a_control(&self, lw: &LayoutWindow) -> bool {
        if matches!(self.data.get_node_type(), NodeType::Button | NodeType::A | NodeType::Select) {
            return true;
        }
        if self.data.attributes().as_ref().iter().any(|a| matches!(a, AttributeType::Draggable(true))) {
            return true;
        }
        let tab_stop = match self.data.get_tab_index() {
            Some(TabIndex::Auto | TabIndex::OverrideInParent(_)) => true,
            Some(TabIndex::NoKeyboardFocus) | None => false,
        };
        (tab_stop
            || self.data.has_activation_behavior()
            || self.data.get_callbacks().iter().any(|callback| hears_a_press(callback.event)))
            && !lw.get_node_layout_rect(self.at).is_some_and(|rect| is_a_surface(rect.size))
    }

    fn has_a_menu(&self) -> bool {
        self.data.has_context_menu()
            || self.data.get_callbacks().iter().any(|callback| {
                matches!(
                    callback.event,
                    EventFilter::Hover(HoverEventFilter::RightMouseDown | HoverEventFilter::RightMouseUp)
                )
            })
    }
}

/// Whether a box is too large for a control ([`LARGEST_CONTROL`]).
const fn is_a_surface(size: LogicalSize) -> bool {
    size.height > LARGEST_CONTROL && size.width > LARGEST_CONTROL
}

/// The events of the primary button, a finger or a pen that something which answers presses listens to.
const fn hears_a_press(event: EventFilter) -> bool {
    matches!(
        event,
        EventFilter::Hover(
            HoverEventFilter::MouseDown
                | HoverEventFilter::LeftMouseDown
                | HoverEventFilter::MouseUp
                | HoverEventFilter::LeftMouseUp
                | HoverEventFilter::Click
                | HoverEventFilter::DoubleClick
                | HoverEventFilter::DragStart
                | HoverEventFilter::Drag
                | HoverEventFilter::DragEnd
                | HoverEventFilter::TouchStart
                | HoverEventFilter::TouchMove
                | HoverEventFilter::TouchEnd
                | HoverEventFilter::PenDown
                | HoverEventFilter::PenMove
                | HoverEventFilter::PenUp
        )
    )
}

/// Whether `node` is text one can select, or holds it itself.
#[must_use]
pub(crate) fn holds_selectable_text(lw: &LayoutWindow, node: DomNodeId) -> bool {
    let Some(node) = NodeOf::find(lw, node) else {
        return false;
    };
    let hierarchy = node.styled.node_hierarchy.as_container();
    let data = node.styled.node_data.as_container();
    let is_text = |id: NodeId| data.get(id).is_some_and(|data| matches!(data.get_node_type(), NodeType::Text(_)));
    let children = std::iter::successors(hierarchy.get(node.id).and_then(|item| item.first_child_id(node.id)), |child| {
        hierarchy.get(*child).and_then(azul_core::styled_dom::NodeHierarchyItem::next_sibling_id)
    });
    (is_text(node.id) || children.take(MOST_SIBLINGS).any(is_text))
        && node
            .styled
            .styled_nodes
            .as_container()
            .get(node.id)
            .is_some_and(|styled| is_text_selectable(node.styled, node.id, &styled.styled_node_state))
}

/// The boxes that are higher inside than outside and show their content at the point of `hit`.
fn scrolled_at(hit: &FullHitTest) -> impl Iterator<Item = Covered> + '_ {
    hit.hovered_nodes.iter().flat_map(|(dom, hit)| {
        let dom = *dom;
        hit.scroll_hit_test_nodes
            .iter()
            .filter(|(_, item)| item.scroll_node.child_rect.size.height > item.scroll_node.parent_rect.size.height + 1.0)
            .map(move |(id, _)| Covered {
                node: DomNodeId { dom, node: NodeHierarchyItemId::from_crate_internal(Some(*id)) },
                what: CoveredPart::Scrolled,
            })
    })
}

/// The way from `from` to `to` in pieces of [`STEP`]; the last one is what is left.
fn steps(from: f32, to: f32) -> impl Iterator<Item = (f32, f32)> {
    let start = move |piece: u16| f32::from(piece).mul_add(STEP, from);
    (0..u16::MAX).map(start).take_while(move |at| *at < to).map(move |at| (at, (at + STEP).min(to)))
}

/// A stretch of the strip that is not the window's, from its left end to its right one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Taken {
    /// Its left end.
    pub from: f32,
    /// Its right end.
    pub to: f32,
    /// Who has it.
    pub by: ContentPart,
    /// The box that has it.
    pub node: Option<DomNodeId>,
}

/// Something of the page that stands below the window's own buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Covered {
    /// The box.
    pub node: DomNodeId,
    /// What of it is there.
    pub what: CoveredPart,
}

/// What the window's own buttons cover.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CoveredPart {
    /// Something one presses.
    Control,
    /// Letters.
    Letters,
    /// A box whose content passes there while one scrolls it.
    Scrolled,
}

/// The top of a window, asked point by point.
#[must_use]
#[derive(Debug, Clone, PartialEq)]
pub enum WindowTop {
    /// The window has no strip ([`strip_height`]).
    NoStrip,
    /// It has one.
    Strip {
        /// Its height.
        height: f32,
        /// The width beside the window's own buttons.
        width: f32,
        /// How much of that width takes hold of the window.
        free: f32,
        /// What takes the rest.
        taken: Vec<Taken>,
        /// What lies below the window's own buttons, each box once.
        covered: Vec<Covered>,
    },
}

impl LayoutWindow {
    /// What a press along the middle of the window's strip takes hold of, beside the window's own buttons, and what of the
    /// page lies below them.
    pub fn window_top(&self, window: &FullWindowState) -> WindowTop {
        let (Some(height), Some(area)) = (strip_height(self, window), self.titlebar_area(window)) else {
            return WindowTop::NoStrip;
        };
        let mut boxes = CpuHitTester::new();
        boxes.rebuild_from_layout_with_gpu(&self.layout_results, Some(&self.gpu_state_manager));
        let (mut free, mut taken): (f32, Vec<Taken>) = (0.0, Vec::new());
        for (from, to) in steps(area.x, area.x + area.width) {
            let at = LogicalPosition::new((from + to) / 2.0, height / 2.0);
            let hit = self.boxes_under(&boxes, at);
            match press_owner(self, window, &hit, at, PressUse::Move) {
                PressOwner::Window(_) => free += to - from,
                PressOwner::Content(by) => {
                    let node = deepest_node_across_doms(&hit);
                    match taken.last_mut() {
                        Some(last) if last.by == by && last.node == node && last.to >= from => last.to = to,
                        _ => taken.push(Taken { from, to, by, node }),
                    }
                }
                PressOwner::Page => {}
            }
        }
        let mut covered = Vec::new();
        let buttons = steps(0.0, area.x).chain(steps(area.x + area.width, window.size.dimensions.width));
        for (from, to) in buttons {
            for (upper, lower) in steps(0.0, height) {
                let at = LogicalPosition::new((from + to) / 2.0, (upper + lower) / 2.0);
                let hit = self.boxes_under(&boxes, at);
                for found in self.covered_at(&hit).into_iter().chain(scrolled_at(&hit)) {
                    if !covered.contains(&found) {
                        covered.push(found);
                    }
                }
            }
        }
        WindowTop::Strip { height, width: area.width, free, taken, covered }
    }

    /// What of the page the front-most box of `hit` shows there: a control, letters, or nothing (a ground, a picture).
    fn covered_at(&self, hit: &FullHitTest) -> Option<Covered> {
        let node = deepest_node_across_doms(hit)?;
        match said_by_the_page(self, node, PressUse::Move) {
            Some(PressOwner::Content(ContentPart::Control | ContentPart::Edits)) => {
                return Some(Covered { node, what: CoveredPart::Control });
            }
            Some(_) | None => {}
        }
        self.letters_lie_at(hit, node).then_some(Covered { node, what: CoveredPart::Letters })
    }

    /// Whether the text that `node` holds lies at the point of `hit`, and not only the empty rest of its box.
    fn letters_lie_at(&self, hit: &FullHitTest, node: DomNodeId) -> bool {
        let Some(id) = node.node.into_crate_internal() else {
            return false;
        };
        let hits = hit.hovered_nodes.get(&node.dom).map(|hit| &hit.regular_hit_test_nodes);
        let (Some(item), Some(text)) = (hits.and_then(|hits| hits.get(&id)), self.get_inline_layout_for_node(node.dom, id))
        else {
            return false;
        };
        let (at, letters) = (item.point_relative_to_item.get(), text.bounds());
        at.x >= letters.x && at.x < letters.x + letters.width && at.y >= letters.y && at.y < letters.y + letters.height
    }

    /// The system takes the pointer that is down, to move the window with it. The gesture and the selection that the press
    /// began end here. What was pressed gets the release alone, and so no click: it holds the pointer until then.
    pub fn give_the_pointer_to_the_system(&mut self) {
        self.gesture_drag_manager.forget_primary_sessions();
        self.text_selection_drag_anchor = None;
        if self.pointer_capture.is_none() {
            self.pointer_capture = self
                .hover_manager
                .press_target(MouseButton::Left)
                .map(|node| PointerCapture { seat_id: PRIMARY_POINTER_SEAT, node });
        }
        self.hover_manager.clear_press_targets();
    }

    fn boxes_under(&self, boxes: &CpuHitTester, at: LogicalPosition) -> FullHitTest {
        let scroll = |dom: DomId, node: NodeId| self.scroll_manager.get_current_offset(dom, node);
        let moved = |dom: DomId, node: NodeId| self.gpu_state_manager.painted_transform_of(dom, node);
        crate::headless::convert_cpu_hit_test_to_full(
            boxes,
            &boxes.hit_test_scrolled(at, &scroll, &moved),
            None,
            &self.layout_results,
            at,
            &scroll,
            &moved,
        )
    }
}

#[cfg(test)]
#[path = "window_top_test.rs"]
mod tests;

//! What the interface of a window says to a mouse, collected while the scenes of an app run
//! (`AZ_E2E_INTERFACE=<file>`, [`E2eSettings::interface`](crate::settings::E2eSettings::interface)).
//!
//! Before each step of a scene, and at its end, the window's documents are looked through, and what was not seen before
//! becomes a line of JSON in the file:
//!
//! ```json
//! {"test":"mail","is":"text","can_be_selected":"no","words":"Inbox","at":"p.row > div.sidebar"}
//! {"test":"mail","is":"pressable","pointer":"default","words":"Reply","at":"div.az-button > div.bar"}
//! {"test":"mail","is":"switched_off","pointer":"default","words":"Send","at":"div.az-button > div.bar"}
//! {"test":"mail","is":"selection","can_be_selected":"no","words":"Inbox","at":"p.row > div.sidebar"}
//! {"test":"mail","is":"top","free":640,"of":1180}
//! {"test":"mail","is":"dead","by":"no_drag","wide":48,"words":"","at":"div.tools > div.bar"}
//! {"test":"mail","is":"covered","what":"letters","words":"Settings","at":"p > div.page"}
//! ```
//!
//! The last three are of the strip along the top that moves the window ([`crate::window_top`]): how much of it one can take
//! hold of, what lies in it and neither moves the window nor answers a press, and what the window's own buttons cover.
//!
//! No scene says a word for it, so it covers what any scene ever shows. `scripts/ci/interface_gate.py` reads the file.

use std::{
    collections::HashSet,
    io::Write as _,
    path::{Path, PathBuf},
};

use azul_core::{
    a11y::AccessibilityRole,
    dom::{DomId, DomNodeId, EventFilter, HoverEventFilter, NodeData, NodeType},
    geom::{LogicalRect, LogicalSize},
    id::NodeId,
    selection::Selection,
    styled_dom::StyledDom,
};
use azul_css::props::style::StyleCursor;
use serde::Serialize;

use crate::{
    solver3::getters::is_text_selectable,
    window::LayoutWindow,
    window_top::{ContentPart, CoveredPart, WindowTop},
};

/// The most letters of a node's text a line carries.
const MOST_WORDS: usize = 80;
/// How many boxes a place names: the node, and those around it.
const PLACE_DEPTH: usize = 4;
/// From this share of the window on, a box that hears a click is a surface (the scrim of a dialog, a page that closes what
/// is open), not something one presses.
const SURFACE_SHARE: f32 = 0.8;

/// Whether the words of a node can be selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Selectable {
    /// They are part of the frame.
    No,
    /// They are content.
    Yes,
    /// They can, and they are the caption of something one presses (a button, a tab, an entry of a menu).
    OnAControl,
}

/// What the pointer shows over a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Pointer {
    /// The hand.
    Hand,
    /// The arrow: nothing says that the node can be pressed.
    Default,
    /// Another one, chosen for what the node does (the I-beam, a resize arrow, a cross).
    Own,
}

/// What makes a piece of the strip along the top dead: it does not move the window and does nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum DeadBy {
    /// The page takes a box out of the strip in which nothing can be pressed.
    NoDrag,
    /// Text of the interface that can be selected.
    Text,
}

/// What the window's own buttons cover.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Below {
    /// Something one presses.
    Control,
    /// Letters.
    Letters,
    /// A box whose content passes there while one scrolls it.
    Scrolled,
}

/// One thing a window shows.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub(super) enum Seen {
    /// The letters of a text node.
    Text { can_be_selected: Selectable, words: String, at: String },
    /// A node that does something when it is pressed.
    Pressable { pointer: Pointer, words: String, at: String },
    /// A node that is pressed at other times and is switched off now.
    SwitchedOff { pointer: Pointer, words: String, at: String },
    /// A block that is selected now.
    Selection { can_be_selected: Selectable, words: String, at: String },
    /// The strip along the top that moves the window: how many px of it do, and how wide it is beside the window's buttons.
    Top { free: u32, of: u32 },
    /// A piece of that strip that is dead, and how wide it is.
    Dead { by: DeadBy, wide: u32, words: String, at: String },
    /// Something that stands below the window's own buttons.
    Covered { what: Below, words: String, at: String },
}

/// A line of the report.
#[derive(Serialize)]
struct Line<'a> {
    test: &'a str,
    #[serde(flatten)]
    seen: &'a Seen,
}

/// The report of one run: what it wrote already, so that every thing stands there once.
#[derive(Debug, Default)]
pub(super) struct InterfaceReport {
    written: HashSet<Seen>,
}

impl InterfaceReport {
    /// Writes what `window` shows and the report does not know yet. Without a file this does nothing.
    ///
    /// # Errors
    ///
    /// Why the file cannot be written.
    pub(super) fn look(&mut self, window: &LayoutWindow, test: &str) -> Result<(), String> {
        let Some(file) = window.settings.e2e.interface.as_deref() else {
            return Ok(());
        };
        let news: Vec<Seen> = shown(window).into_iter().filter(|seen| self.written.insert(seen.clone())).collect();
        append(file, test, &news).map_err(|e| format!("AZ_E2E_INTERFACE: cannot write {}: {e}", file.display()))
    }
}

/// Adds `news` to the file in one write: the windows and the runs of an app share it.
fn append(file: &Path, test: &str, news: &[Seen]) -> std::io::Result<()> {
    if news.is_empty() {
        return Ok(());
    }
    let mut lines = Vec::new();
    for seen in news {
        serde_json::to_writer(&mut lines, &Line { test, seen })?;
        lines.push(b'\n');
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(PathBuf::from(file))?
        .write_all(&lines)
}

/// Everything the window shows, document by document.
pub(super) fn shown(window: &LayoutWindow) -> Vec<Seen> {
    let mut seen = Vec::new();
    for (dom, result) in &window.layout_results {
        let page = Page { window, dom: *dom, styled: &result.styled_dom };
        for index in 0..result.styled_dom.node_data.len() {
            let node = NodeId::new(index);
            seen.extend(page.text(node));
            seen.extend(page.pressable(node));
        }
    }
    seen.extend(selected(window));
    seen.extend(top(window));
    seen
}

/// The strip along the top of the window; nothing when it has none (a phone, a menu, a window with the system's bar).
fn top(window: &LayoutWindow) -> Vec<Seen> {
    let WindowTop::Strip { free, width, taken, covered, .. } = window.window_top(&window.current_window_state) else {
        return Vec::new();
    };
    let named = |node: DomNodeId| {
        let styled = &window.layout_results.get(&node.dom)?.styled_dom;
        let page = Page { window, dom: node.dom, styled };
        let id = node.node.into_crate_internal()?;
        Some((page.words(id), page.place(id)))
    };
    let dead = taken.into_iter().filter_map(|piece| {
        let by = match piece.by {
            ContentPart::NoDrag => DeadBy::NoDrag,
            ContentPart::Text => DeadBy::Text,
            ContentPart::Edits | ContentPart::Control | ContentPart::OwnMenu => return None,
        };
        let (words, at) = piece.node.and_then(named)?;
        Some(Seen::Dead { by, wide: whole(piece.to - piece.from), words, at })
    });
    let below = covered.into_iter().filter_map(|found| {
        let what = match found.what {
            CoveredPart::Control => Below::Control,
            CoveredPart::Letters => Below::Letters,
            CoveredPart::Scrolled => Below::Scrolled,
        };
        let (words, at) = named(found.node)?;
        Some(Seen::Covered { what, words, at })
    });
    [Seen::Top { free: whole(free), of: whole(width) }].into_iter().chain(dead).chain(below).collect()
}

/// `px` as a whole number, for a line that stands in the report once.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // rounded, and a width is not below 0
fn whole(px: f32) -> u32 {
    px.max(0.0).round() as u32
}

/// The blocks of the current selection. A caret selects nothing.
fn selected(window: &LayoutWindow) -> Vec<Seen> {
    let edits = &window.text_edit_manager;
    let blocks: Vec<_> = if let Some(across) = edits.get_cross_block_selection() {
        across.affected_blocks.iter().filter(|(_, ranges)| !ranges.is_empty()).map(|(block, _)| *block).collect()
    } else {
        let carets = edits.multi_cursor.iter();
        carets
            .flat_map(|carets| {
                carets
                    .blocks()
                    .into_iter()
                    .filter(|block| carets.selections_in(*block).iter().any(|s| matches!(s, Selection::Range(_))))
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    blocks
        .into_iter()
        .filter_map(|block| {
            let result = window.layout_results.get(&block.dom())?;
            let page = Page { window, dom: block.dom(), styled: &result.styled_dom };
            let node = block.container();
            (node.index() < result.styled_dom.node_data.len()).then(|| Seen::Selection {
                can_be_selected: page.selectable(node),
                words: page.words(node),
                at: page.place(node),
            })
        })
        .collect()
}

/// One document of the window.
struct Page<'a> {
    window: &'a LayoutWindow,
    dom: DomId,
    styled: &'a StyledDom,
}

impl Page<'_> {
    fn node(&self, node: NodeId) -> &NodeData {
        &self.styled.node_data.as_container().internal[node.index()]
    }

    fn parent(&self, node: NodeId) -> Option<NodeId> {
        self.styled.node_hierarchy.as_container()[node].parent_id()
    }

    /// The node and everything around it, inside out.
    fn around(&self, node: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(Some(node), |at| self.parent(*at))
    }

    /// The part of the node's box that lies in the window; `None` when it has no box, or an empty one.
    fn visible(&self, node: NodeId) -> Option<LogicalRect> {
        let rect = self.window.get_node_layout_rect(DomNodeId { dom: self.dom, node: Some(node).into() })?;
        let size = self.window_size();
        let (left, top) = (rect.origin.x.max(0.0), rect.origin.y.max(0.0));
        let (right, bottom) = (
            (rect.origin.x + rect.size.width).min(size.width),
            (rect.origin.y + rect.size.height).min(size.height),
        );
        (right > left && bottom > top).then(|| {
            LogicalRect::new(
                azul_core::geom::LogicalPosition::new(left, top),
                LogicalSize::new(right - left, bottom - top),
            )
        })
    }

    fn window_size(&self) -> LogicalSize {
        self.window.current_window_state.size.dimensions
    }

    fn selectable(&self, node: NodeId) -> Selectable {
        let state = &self.styled.styled_nodes.as_container()[node].styled_node_state;
        if !is_text_selectable(self.styled, node, state) {
            Selectable::No
        } else if self.around(node).any(|at| is_a_control(self.node(at))) {
            Selectable::OnAControl
        } else {
            Selectable::Yes
        }
    }

    /// The letters of a text node, when its block is laid out.
    fn text(&self, node: NodeId) -> Option<Seen> {
        let words = short(text_of(self.node(node))?)?;
        // The box of the letters is the box of their block: the text node itself has none.
        self.around(node).skip(1).find_map(|at| self.visible(at))?;
        Some(Seen::Text { can_be_selected: self.selectable(node), words, at: self.place(node) })
    }

    /// A node that hears a click, and what the pointer says over it.
    fn pressable(&self, node: NodeId) -> Option<Seen> {
        if !is_pressed(self.node(node)) {
            return None;
        }
        let rect = self.visible(node)?;
        let window = self.window_size();
        if rect.size.width * rect.size.height >= SURFACE_SHARE * window.width * window.height {
            return None;
        }
        let (pointer, words, at) = (self.pointer(node), self.words(node), self.place(node));
        // Something that is switched off keeps the arrow, and so does all that lies in it.
        let off = |at: NodeId| {
            let data = self.node(at);
            data.has_activation_behavior() && !data.is_activatable()
        };
        Some(if self.around(node).any(off) {
            Seen::SwitchedOff { pointer, words, at }
        } else {
            Seen::Pressable { pointer, words, at }
        })
    }

    /// The cursor the node shows: its own, or that of the nearest box around it that says one (`hit_test`).
    fn pointer(&self, node: NodeId) -> Pointer {
        let cache = self.styled.get_css_property_cache();
        let states = self.styled.styled_nodes.as_container();
        let said = self.around(node).find_map(|at| {
            let data = self.node(at);
            let cursor = cache.get_cursor(data, &at, &states[at].styled_node_state);
            cursor
                .map(|cursor| cursor.get_property().copied().unwrap_or_default())
                .or_else(|| crate::hit_test::cursor_of_itself(data))
        });
        match said {
            Some(StyleCursor::Pointer) => Pointer::Hand,
            None | Some(StyleCursor::Default | StyleCursor::Unset) => Pointer::Default,
            Some(_) => Pointer::Own,
        }
    }

    /// The words in the node: its texts one after the other, or without any the name a screen reader says.
    fn words(&self, node: NodeId) -> String {
        let inside = self.styled.node_hierarchy.as_container().subtree_len(node);
        let mut words = String::new();
        for index in node.index()..=node.index() + inside {
            if let Some(text) = text_of(self.node(NodeId::new(index))) {
                if !words.is_empty() {
                    words.push(' ');
                }
                words.push_str(text);
            }
            if words.len() > MOST_WORDS * 4 {
                break;
            }
        }
        short(&words)
            .or_else(|| {
                let info = self.node(node).get_accessibility_info()?;
                short(info.accessibility_name.as_ref()?.as_str())
            })
            .unwrap_or_default()
    }

    /// Where the node stands: itself and the boxes around it, each with its id and its classes.
    fn place(&self, node: NodeId) -> String {
        let names: Vec<String> = self
            .around(node)
            .filter(|at| !matches!(self.node(*at).node_type, NodeType::Text(_)))
            .map(|at| name_of(self.node(at)))
            .take(PLACE_DEPTH)
            .collect();
        names.join(" < ")
    }
}

/// The letters of a text node.
fn text_of(node: &NodeData) -> Option<&str> {
    match node.get_node_type() {
        NodeType::Text(text) => Some(text.as_str()),
        _ => None,
    }
}

/// `text` on one line, cut to what a line of the report holds; `None` when nothing is left.
fn short(text: &str) -> Option<String> {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!line.is_empty()).then(|| line.chars().take(MOST_WORDS).collect())
}

/// `p#name.one.two`.
fn name_of(node: &NodeData) -> String {
    let mut name = format!("{:?}", node.get_node_type().get_path()).to_lowercase();
    for attribute in node.attributes().as_ref() {
        if let Some(id) = attribute.as_id() {
            name.push('#');
            name.push_str(id);
        }
        if let Some(class) = attribute.as_class() {
            name.push('.');
            name.push_str(class);
        }
    }
    name
}

/// Whether the node does something when it is pressed: at the click, or at the press itself where the keyboard stops too (a
/// row that is dragged as well). A drawing that hears the press and is no stop of the keyboard is a surface.
fn is_pressed(node: &NodeData) -> bool {
    let hears_the_press = || {
        node.get_callbacks().iter().any(|callback| {
            matches!(
                callback.event,
                EventFilter::Hover(HoverEventFilter::MouseDown | HoverEventFilter::LeftMouseDown)
            )
        })
    };
    node.has_activation_behavior() || (node.is_focusable() && hears_the_press())
}

/// Whether the node is something one presses by what it says it is. A row of a table or a link in a letter hears a click
/// too, and its words are content all the same.
fn is_a_control(node: &NodeData) -> bool {
    matches!(node.node_type, NodeType::Button)
        || node.get_accessibility_info().is_some_and(|info| {
            matches!(
                info.role,
                AccessibilityRole::PushButton
                    | AccessibilityRole::CheckButton
                    | AccessibilityRole::Switch
                    | AccessibilityRole::RadioButton
                    | AccessibilityRole::MenuItem
                    | AccessibilityRole::PageTab
            )
        })
}

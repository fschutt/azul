//! `<transient-window>`: a popup that is a REAL OS window, drawn from a subtree
//! of the one DOM.
//!
//! A colour picker that opens below its swatch, a tooltip with a pointer
//! arrow, a tear-off tool palette - each wants its own window surface (so it
//! can escape the parent's bounds, carry a shadow, sit above everything) but
//! NOT its own application: it needs the parent's state, callbacks and
//! styling, and it must open and close by flipping one attribute.
//!
//! That is what this node type provides. While `open == false` the element
//! contributes nothing to layout - its subtree is not laid out at all. When
//! `open == true` the engine materialises the subtree as a transient window
//! anchored to the node's PARENT, routes input on that surface back into the
//! same `LayoutWindow`, and tears it down when `open` flips back.
//!
//! The app never touches a window. It toggles `open`.
//!
//! ## Why not the existing menu path
//!
//! Context menus already become real OS windows on every backend, but each
//! one runs a SEPARATE application window with its own layout callback and a
//! copied `RefAny`. That is why the Wayland menu renders white (its private
//! `LayoutWindow` never receives a layout pass from the parent's loop) and why
//! Escape / outside-click are reimplemented per backend and broken on some. A
//! transient window owns a SURFACE but renders a subtree of the PARENT's DOM:
//! one tree, one event loop, one dismiss implementation.
//!
//! Tear-off and window shapes build on this.

use alloc::vec::Vec;

use crate::geom::{LogicalSize, OptionLogicalSize};

/// Which edge of the anchor node a transient window opens from.
///
/// Expressed as an EDGE, never as coordinates. Wayland clients cannot address
/// screen positions - the compositor hides them - so the only placement that
/// works everywhere is "this edge of that rect, with this gravity", which
/// `xdg_positioner` takes natively and the other backends can compute from.
/// A design that stored `(x, y)` would work on X11 and be wrong on Wayland.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum TransientAnchor {
    /// Below the anchor, left edges aligned - what a dropdown or a colour
    /// picker does. The default, because it is what `<select>` does.
    #[default]
    Bottom,
    /// Above the anchor, left edges aligned.
    Top,
    /// To the left of the anchor, top edges aligned.
    Left,
    /// To the right of the anchor, top edges aligned - what a submenu does.
    Right,
    /// At the pointer position rather than the anchor rect - what a context
    /// menu does.
    Cursor,
    /// Covering the parent window's whole viewport, whatever the anchor
    /// node's own rect: the window's origin is the parent's (0,0) and its
    /// content is laid out at the viewport's size, following the parent as
    /// it is resized. The TOP LAYER of a modal dialog - its `::backdrop`
    /// fills the window and the dialog sits centred on it, so nothing in
    /// the parent can be reached by the pointer while it is open.
    Viewport,
    /// Centred over the parent window, in a window of its own with the
    /// system's title bar and close box, sized to its content: how every
    /// desktop shows a modal dialog. The window stays above its parent (a
    /// child window, an owned window, `WM_TRANSIENT_FOR`) but not above other
    /// programs, the user moves it by its title bar, and the parent takes no
    /// press while it is open.
    Dialog,
}

/// What closes a transient window without the app asking.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum TransientDismiss {
    /// A press outside the window closes it, and so does Escape. The default:
    /// it is how every popup a user has ever met behaves.
    #[default]
    Outside,
    /// Only Escape closes it. For a popup the user interacts with by clicking
    /// around it - a floating toolbar.
    Escape,
    /// Nothing closes it but the app. For palettes that stay up.
    None,
    /// A press outside the window (or the window losing focus) closes it,
    /// but Escape is left to the CONTENT. For a dialog: it answers Escape
    /// itself, with a cancelable `cancel` step first (HTML `<dialog
    /// closedby="any">`), which an engine-side Escape - decided before any
    /// callback runs - would skip.
    OutsideOnly,
}

/// Whether - and how - the user may drag a transient window away from its
/// anchor.
///
/// A torn-off window is a free toplevel that is STILL the same DOM subtree:
/// Photoshop palettes, GIMP tear-off menus, Firefox tear-off tabs. The drag
/// starts on any node inside the window that declares `-azul-app-region:
/// drag` (the window's own title strip); the engine moves the window with the
/// pointer and decides on release.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum TransientTearoff {
    /// The window stays where its anchor put it. The default.
    #[default]
    None,
    /// Dropping it anywhere off its anchor makes it a free toplevel; dragging
    /// the toplevel back over the anchor docks it again.
    Free,
    /// Like `Free`, and dropping it onto a DROP ZONE re-anchors the window
    /// there instead. Zones are the nodes matching the selector carried in
    /// the node's `tearoff-zone` attribute (`tearoff="zone:.sidebar"` in
    /// XML sets both); they are hit-tested in the PARENT's layout.
    Zone,
}

impl TransientTearoff {
    /// `"true"` / `"free"` / `"1"` / `""` -> `Free`, `"zone"` or
    /// `"zone:<selector>"` -> `Zone`, anything else -> `None`.
    #[must_use]
    pub fn parse(value: &str) -> Self {
        let v = value.trim();
        if matches!(v, "true" | "free" | "1" | "") {
            Self::Free
        } else if v == "zone" || v.starts_with("zone:") {
            Self::Zone
        } else {
            Self::None
        }
    }
}

/// Where a transient window lives while it is not torn off.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum TransientDock {
    /// A popup window anchored to an edge of its parent (or of the drop
    /// zone it was dropped on). The default: menus, pickers, tooltips.
    #[default]
    Popup,
    /// Laid out INLINE as ordinary content of its parent - or of the drop
    /// zone it was dropped on, where it then scrolls, clips and reflows
    /// with that zone's layout. The Visual-Studio tool-window model: drag
    /// the grip out to float it (`tearoff`), drop it on another zone to move
    /// it there, and the app's DOM never changes - the engine re-parents
    /// the subtree in the layout tree.
    Inline,
}

impl TransientDock {
    /// `"inline"` -> `Inline`, anything else -> `Popup`.
    #[must_use]
    pub fn parse(value: &str) -> Self {
        if value.trim() == "inline" {
            Self::Inline
        } else {
            Self::Popup
        }
    }
}

/// The inline configuration of a `NodeType::TransientWindow`.
///
/// `Copy` and small on purpose: it rides inside `NodeType` the way
/// `GeolocationProbeConfig` does, so opening a popup needs no allocation and
/// `NodeType` (48 bytes, set by its largest payload) does not grow.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct TransientWindowConfig {
    /// Explicit size, or `None` to size the window to its content - the
    /// common case, and the reason a colour picker never has to guess how tall
    /// its own panel is.
    ///
    /// `OptionLogicalSize`, the `#[repr(C, u8)]` option, not `Option<_>`: this
    /// struct rides inside `NodeType`, which rides inside every `Dom` the C ABI
    /// passes by value, and a Rust `Option` has no stable layout - clippy's
    /// `improper_ctypes_definitions` flagged every `extern "C" fn -> Dom` in
    /// the tree the moment a plain `Option` went in here.
    pub size: OptionLogicalSize,
    /// Which edge of the anchor (the node's parent) it opens from.
    pub anchor: TransientAnchor,
    /// What closes it.
    pub dismiss: TransientDismiss,
    /// Whether the user may drag the window OUT of its anchor into a free
    /// toplevel that is still the same DOM subtree (see `TransientTearoff`).
    pub tearoff: TransientTearoff,
    /// Popup at an anchor edge (the default), or inline content of its
    /// parent / drop zone that can be torn off and dropped elsewhere
    /// (`dock="inline"`, see `TransientDock`).
    pub dock: TransientDock,
    /// The popup window's background material (`material="transparent"`):
    /// `Transparent` gives the window per-pixel alpha, and its shape follows
    /// what the content paints - rounded corners are real corners, a
    /// pointer arrow is part of the window, a click beside it falls through.
    /// A clip mask on the node (`set_clip_mask`, the same mask any DOM node
    /// can carry) implies `Transparent`: the mask is the window's shape.
    pub material: crate::window::WindowBackgroundMaterial,
    /// The only thing an application toggles. `true` materialises the subtree
    /// as a window; `false` tears it down and drops it from layout entirely.
    pub open: bool,
    /// The app's word on whether the window is currently torn off. Like
    /// `open`, this is a REQUEST the engine follows on every change: flipping
    /// it `true` tears the window off at its anchor position, flipping it
    /// `false` docks it. In between, the user's own drags win - a palette the
    /// user parked by the document does not snap back on the next layout
    /// just because the app still says `torn="false"`. The app learns about
    /// user tear-offs through `ComponentEventFilter::TornOff` / `Docked`.
    pub torn: bool,
}

impl Default for TransientWindowConfig {
    /// Closed, anchored below, dismissed by outside-click, content-sized.
    fn default() -> Self {
        Self {
            open: false,
            anchor: TransientAnchor::Bottom,
            dismiss: TransientDismiss::Outside,
            size: OptionLogicalSize::None,
            tearoff: TransientTearoff::None,
            dock: TransientDock::Popup,
            material: crate::window::WindowBackgroundMaterial::Opaque,
            torn: false,
        }
    }
}

impl TransientWindowConfig {
    /// Creates a closed transient window configuration with default settings.
    ///
    /// # Returns
    ///
    /// A new `TransientWindowConfig` instance initialized via `closed` (for example `TransientWindowConfig::closed(...)`).
    #[must_use]
    pub const fn closed() -> Self {
        Self {
            open: false,
            anchor: TransientAnchor::Bottom,
            dismiss: TransientDismiss::Outside,
            size: OptionLogicalSize::None,
            tearoff: TransientTearoff::None,
            dock: TransientDock::Popup,
            material: crate::window::WindowBackgroundMaterial::Opaque,
            torn: false,
        }
    }

    /// Creates an open transient window configuration with default settings.
    ///
    /// # Returns
    ///
    /// A new `TransientWindowConfig` instance initialized via `opened` (for example `TransientWindowConfig::opened(...)`).
    #[must_use]
    pub const fn opened() -> Self {
        Self {
            open: true,
            ..Self::closed()
        }
    }

    /// Sets the anchor rectangle or edge placement of the transient popup window and returns the updated config.
    ///
    /// # Arguments
    ///
    /// * `anchor` - Anchor parameter (`TransientAnchor`, passed as `TransientAnchor`).
    ///
    /// # Returns
    ///
    /// Updated `TransientWindowConfig` with `anchor` configured, allowing chained builder calls.
    #[must_use]
    pub const fn with_anchor(mut self, anchor: TransientAnchor) -> Self {
        self.anchor = anchor;
        self
    }

    /// Sets the auto-dismiss policy (on blur, escape, outside click, etc.) and returns the updated config.
    ///
    /// # Arguments
    ///
    /// * `dismiss` - Dismiss parameter (`TransientDismiss`, passed as `TransientDismiss`).
    ///
    /// # Returns
    ///
    /// Updated `TransientWindowConfig` with `dismiss` configured, allowing chained builder calls.
    #[must_use]
    pub const fn with_dismiss(mut self, dismiss: TransientDismiss) -> Self {
        self.dismiss = dismiss;
        self
    }

    /// Sets an explicit logical size for the transient window and returns the updated config.
    ///
    /// # Arguments
    ///
    /// * `size` - 2D size in logical pixels (for example `LogicalSize::new(640.0, 480.0)`).
    ///
    /// # Returns
    ///
    /// Updated `TransientWindowConfig` with `size` configured, allowing chained builder calls.
    #[must_use]
    pub const fn with_size(mut self, size: LogicalSize) -> Self {
        self.size = OptionLogicalSize::Some(size);
        self
    }

    /// Configures whether the transient popup supports tearing off into an independent window and returns the updated config.
    ///
    /// # Arguments
    ///
    /// * `tearoff` - Tearoff parameter (`TransientTearoff`, passed as `TransientTearoff`).
    ///
    /// # Returns
    ///
    /// Updated `TransientWindowConfig` with `tearoff` configured, allowing chained builder calls.
    #[must_use]
    pub const fn with_tearoff(mut self, tearoff: TransientTearoff) -> Self {
        self.tearoff = tearoff;
        self
    }

    /// Sets whether the window initializes in a torn-off detached state and returns the updated config.
    ///
    /// # Arguments
    ///
    /// * `torn` - Boolean flag controlling `torn` (`true` or `false`).
    ///
    /// # Returns
    ///
    /// Updated `TransientWindowConfig` with `torn` configured, allowing chained builder calls.
    #[must_use]
    pub const fn with_torn(mut self, torn: bool) -> Self {
        self.torn = torn;
        self
    }

    /// Sets the compositor background blur/transparency material for the transient window and returns the updated config.
    ///
    /// # Arguments
    ///
    /// * `material` - Material parameter (`WindowBackgroundMaterial`, passed as `WindowBackgroundMaterial`).
    ///
    /// # Returns
    ///
    /// Updated `TransientWindowConfig` with `material` configured, allowing chained builder calls.
    #[must_use]
    pub const fn with_material(
        mut self,
        material: crate::window::WindowBackgroundMaterial,
    ) -> Self {
        self.material = material;
        self
    }

    /// Sets the edge-docking behavior when attached to a parent edge and returns the updated config.
    ///
    /// # Arguments
    ///
    /// * `dock` - Dock parameter (`TransientDock`, passed as `TransientDock`).
    ///
    /// # Returns
    ///
    /// Updated `TransientWindowConfig` with `dock` configured, allowing chained builder calls.
    #[must_use]
    pub const fn with_dock(mut self, dock: TransientDock) -> Self {
        self.dock = dock;
        self
    }
}

impl TransientWindowConfig {
    /// Applies an XML/HTML attribute to this configuration, returning `true` if the attribute name was recognized.
    /// Supports `size="WxH"` in logical pixels; invalid values for known attributes fall back to defaults, and unknown keys return `false`.
    ///
    /// # Arguments
    ///
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    /// * `value` - Value string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// `true` if `apply_attr` succeeded or matched, or `false` otherwise.
    pub fn apply_attr(&mut self, key: &str, value: &str) -> bool {
        match key {
            "open" => {
                self.open = matches!(value.trim(), "true" | "open" | "1" | "");
                true
            }
            "anchor" => {
                self.anchor = TransientAnchor::parse(value);
                true
            }
            "dismiss" => {
                self.dismiss = TransientDismiss::parse(value);
                true
            }
            "tearoff" => {
                self.tearoff = TransientTearoff::parse(value);
                true
            }
            "torn" => {
                self.torn = matches!(value.trim(), "true" | "1" | "");
                true
            }
            "dock" => {
                self.dock = TransientDock::parse(value);
                true
            }
            "material" => {
                self.material = match value.trim() {
                    "transparent" => crate::window::WindowBackgroundMaterial::Transparent,
                    "sidebar" => crate::window::WindowBackgroundMaterial::Sidebar,
                    "menu" => crate::window::WindowBackgroundMaterial::Menu,
                    "hud" => crate::window::WindowBackgroundMaterial::HUD,
                    "titlebar" => crate::window::WindowBackgroundMaterial::Titlebar,
                    "mica-alt" => crate::window::WindowBackgroundMaterial::MicaAlt,
                    _ => crate::window::WindowBackgroundMaterial::Opaque,
                };
                true
            }
            "size" => {
                self.size = match value.trim().split_once('x') {
                    Some((w, h)) => match (w.trim().parse::<f32>(), h.trim().parse::<f32>()) {
                        (Ok(w), Ok(h)) if w > 0.0 && h > 0.0 => {
                            OptionLogicalSize::Some(LogicalSize::new(w, h))
                        }
                        _ => OptionLogicalSize::None,
                    },
                    None => OptionLogicalSize::None, // "content" or garbage
                };
                true
            }
            _ => false,
        }
    }
}

impl TransientAnchor {
    /// The attribute value, as written in XML: `anchor="bottom"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bottom => "bottom",
            Self::Top => "top",
            Self::Left => "left",
            Self::Right => "right",
            Self::Cursor => "cursor",
            Self::Viewport => "viewport",
            Self::Dialog => "dialog",
        }
    }

    /// Parse the attribute value. Unknown strings fall back to the default
    /// rather than erroring: a typo in a popup's anchor should degrade to
    /// "opens below", not to "does not open".
    #[must_use]
    pub fn parse(s: &str) -> Self {
        match s.trim() {
            "top" => Self::Top,
            "left" => Self::Left,
            "right" => Self::Right,
            "cursor" => Self::Cursor,
            "viewport" => Self::Viewport,
            "dialog" => Self::Dialog,
            _ => Self::Bottom,
        }
    }
}

impl TransientDismiss {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Outside => "outside",
            Self::Escape => "escape",
            Self::None => "none",
            Self::OutsideOnly => "outside-only",
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Self {
        match s.trim() {
            "escape" => Self::Escape,
            "none" => Self::None,
            "outside-only" => Self::OutsideOnly,
            _ => Self::Outside,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The default must be CLOSED. A popup that is open by default would
    /// materialise a window for every `<transient-window>` in the tree on
    /// first layout.
    #[test]
    fn the_default_is_closed_and_anchored_below() {
        let c = TransientWindowConfig::default();
        assert!(!c.open);
        assert_eq!(c.anchor, TransientAnchor::Bottom);
        assert_eq!(c.dismiss, TransientDismiss::Outside);
        assert!(
            matches!(c.size, OptionLogicalSize::None),
            "content-sized unless told otherwise"
        );
    }

    /// Attribute values round-trip, and unknown ones degrade to the default
    /// rather than failing.
    #[test]
    fn anchor_and_dismiss_round_trip_through_their_attribute_strings() {
        for a in [
            TransientAnchor::Bottom,
            TransientAnchor::Top,
            TransientAnchor::Left,
            TransientAnchor::Right,
            TransientAnchor::Cursor,
            TransientAnchor::Viewport,
            TransientAnchor::Dialog,
        ] {
            assert_eq!(TransientAnchor::parse(a.as_str()), a);
        }
        for d in [
            TransientDismiss::Outside,
            TransientDismiss::Escape,
            TransientDismiss::None,
            TransientDismiss::OutsideOnly,
        ] {
            assert_eq!(TransientDismiss::parse(d.as_str()), d);
        }
        assert_eq!(TransientAnchor::parse("sideways"), TransientAnchor::Bottom);
        assert_eq!(TransientDismiss::parse("maybe"), TransientDismiss::Outside);
    }

    /// Attributes as written in XML produce the config they name.
    #[test]
    fn attributes_apply_onto_the_config() {
        let mut c = TransientWindowConfig::closed();
        assert!(c.apply_attr("open", "true"));
        assert!(c.apply_attr("anchor", "right"));
        assert!(c.apply_attr("dismiss", "escape"));
        assert!(c.apply_attr("size", "320x240"));
        assert!(c.apply_attr("tearoff", "true"));
        assert!(c.apply_attr("torn", "true"));
        assert!(c.apply_attr("material", "transparent"));
        assert!(c.apply_attr("dock", "inline"));
        assert!(
            !c.apply_attr("class", "x"),
            "not ours - the caller keeps it"
        );

        assert!(c.open);
        assert_eq!(c.anchor, TransientAnchor::Right);
        assert_eq!(c.dismiss, TransientDismiss::Escape);
        assert!(
            matches!(c.size, OptionLogicalSize::Some(s) if s.width == 320.0 && s.height == 240.0)
        );
        assert_eq!(c.tearoff, TransientTearoff::Free);
        assert!(c.torn);
        assert_eq!(
            c.material,
            crate::window::WindowBackgroundMaterial::Transparent
        );
        assert_eq!(c.dock, TransientDock::Inline);
        c.apply_attr("dock", "popup");
        assert_eq!(c.dock, TransientDock::Popup);
        c.apply_attr("material", "opaque");
        assert_eq!(c.material, crate::window::WindowBackgroundMaterial::Opaque);
        c.apply_attr("tearoff", "zone:.sidebar");
        assert_eq!(c.tearoff, TransientTearoff::Zone);
        c.apply_attr("tearoff", "nope");
        assert_eq!(c.tearoff, TransientTearoff::None);

        // Degrade, never refuse: a bad size means content-sized.
        c.apply_attr("size", "big");
        assert!(matches!(c.size, OptionLogicalSize::None));
        c.apply_attr("open", "false");
        assert!(!c.open);
    }

    /// The config must not GROW `NodeType`.
    ///
    /// `NodeType` is 48 bytes today (measured 2026-08-22); the largest payload
    /// sets that. This config rides inline, so it must fit under the existing
    /// largest variant rather than under some round number - a first version
    /// of this test said `<= 16` and failed at 28 bytes, which would have been
    /// a false alarm about a struct that fits comfortably.
    #[test]
    fn the_config_does_not_grow_node_type() {
        let cfg = core::mem::size_of::<TransientWindowConfig>();
        let node = core::mem::size_of::<crate::dom::NodeType>();
        assert!(
            cfg < node,
            "TransientWindowConfig is {cfg} bytes, NodeType is {node}: the config has become the \
             largest payload and is now what sets NodeType's size"
        );
    }
}

/// Rebuild the subtree under `root` as a standalone [`crate::dom::Dom`], for
/// laying out as the root of a transient window.
///
/// This is how a popup stays part of the ONE tree while owning its own
/// surface. The node data is cloned - and `NodeData::clone` shares every
/// `RefAny` by refcount, so a callback on the copy fires against the very same
/// application state as the original. Nothing is re-parented, nothing is
/// re-registered: the copy is a VIEW of the subtree that a second layout can
/// consume, not a second widget.
///
/// `root` is the `<transient-window>` node itself. Its children become the
/// popup's content; the transient node's own type is rewritten to a plain
/// `Div` in the copy, because inside its own window it is just the container -
/// leaving it as `TransientWindow` would make the popup's layout cut it out
/// again (see `layout_tree::get_display_type`) and render nothing.
///
/// Returns `None` if `root` is not a `TransientWindow` or has no subtree to
/// show, so a caller cannot open a window onto nothing.
///
/// A node that carries a content callback
/// (`NodeData::set_transient_content`) is ASKED for its content here
/// (A3-solver-34): the callback is called with the node's data and the `Dom`
/// it returns becomes the last child of the window's root - after the node's
/// own children, if it has any. The callback is not carried into the copy.
/// Both callers go through this: the measure of a window about to open
/// (`LayoutWindow::layout_transient_content`) and the shell's sync after
/// every layout of the parent while the window is open.
#[must_use]
pub fn extract_subtree_as_dom(
    styled_dom: &crate::styled_dom::StyledDom,
    root: crate::id::NodeId,
) -> Option<crate::dom::Dom> {
    use crate::dom::NodeType;

    {
        let nodes = styled_dom.node_data.as_container();
        let root_data = nodes.get(root)?;
        if !matches!(root_data.get_node_type(), NodeType::TransientWindow(_)) {
            return None;
        }
    }

    let mut dom = build_subtree(styled_dom, root, true, 0)?;
    // The container inside its own window is just a block.
    dom.root.set_node_type(NodeType::Div);
    // Content the node builds when it is shown: asked for now.
    if let Some(content) = dom.root.take_transient_content() {
        dom.add_child(content.callback.invoke(content.refany));
    }
    Some(dom)
}

/// A3-solver-34: the content callback of a transient node.
#[cfg(test)]
mod audit_a3_solver_tests {
    use alloc::{
        string::{String, ToString},
        vec::Vec,
    };

    use crate::{
        dom::{Dom, IdOrClass, NodeData, NodeType},
        id::NodeId,
        refany::RefAny,
        styled_dom::StyledDom,
    };

    use super::{extract_subtree_as_dom, TransientWindowConfig};

    /// How often the content was asked for, and what it is asked to say.
    struct Panel {
        asked: usize,
        label: &'static str,
    }

    /// The content: a box of the class the data names, holding one box.
    extern "C" fn panel(mut data: RefAny) -> Dom {
        let label = match data.downcast_mut::<Panel>() {
            Some(mut state) => {
                state.asked += 1;
                state.label
            }
            None => "no-data",
        };
        Dom::create_div()
            .with_ids_and_classes(vec![IdOrClass::Class(label.into())].into())
            .with_child(Dom::create_div())
    }

    fn classes_of(dom: &Dom) -> Vec<String> {
        dom.root
            .get_ids_and_classes()
            .as_ref()
            .iter()
            .filter_map(|c| match c {
                IdOrClass::Class(name) => Some(name.as_str().to_string()),
                IdOrClass::Id(_) => None,
            })
            .collect()
    }

    /// A closed popup that builds its content when shown is ONE node of the
    /// DOM around it; the window's content is what the callback returns for
    /// the node's data, asked once per extraction, after the node's own
    /// children. A node without a callback is its children, as before.
    ///
    /// Mutation: the call taken out of `extract_subtree_as_dom` leaves the
    /// window empty (0 children, never asked).
    #[test]
    fn a_transient_node_is_asked_for_its_content_when_its_window_is_shown() {
        let data = RefAny::new(Panel {
            asked: 0,
            label: "lazy-panel",
        });
        let asked = |data: &RefAny| {
            let mut data = data.clone();
            let asked = data.downcast_ref::<Panel>().map(|p| p.asked);
            asked
        };
        let popup = Dom::create_from_data(NodeData::create_node(NodeType::TransientWindow(
            TransientWindowConfig::closed(),
        )))
        .with_transient_content(data.clone(), panel as crate::callbacks::TransientContentCallbackType);
        // body > swatch > popup: three nodes, none of them the panel's.
        let page = Dom::create_body().with_child(Dom::create_div().with_child(popup));
        let styled = StyledDom::create_from_dom(page);
        assert_eq!(styled.node_data.as_ref().len(), 3, "the closed popup is one node");
        assert_eq!(asked(&data), Some(0), "building the DOM asks for nothing");

        let content = extract_subtree_as_dom(&styled, NodeId::new(2)).expect("the popup's content");
        assert_eq!(asked(&data), Some(1));
        assert!(matches!(content.root.get_node_type(), NodeType::Div));
        assert!(
            content.root.get_transient_content().is_none(),
            "the copy shows the content, it does not build it again"
        );
        assert_eq!(content.children.as_ref().len(), 1);
        let shown = &content.children.as_ref()[0];
        assert_eq!(classes_of(shown), vec!["lazy-panel".to_string()]);
        assert_eq!(shown.children.as_ref().len(), 1);

        // Asked again by every extraction: the content follows its data.
        let _ = extract_subtree_as_dom(&styled, NodeId::new(2));
        assert_eq!(asked(&data), Some(2));

        // A node with children and a callback: the children, then the content.
        let both = Dom::create_from_data(NodeData::create_node(NodeType::TransientWindow(
            TransientWindowConfig::closed(),
        )))
        .with_child(Dom::create_div().with_ids_and_classes(
            vec![IdOrClass::Class("own-child".into())].into(),
        ))
        .with_transient_content(data.clone(), panel as crate::callbacks::TransientContentCallbackType);
        let styled = StyledDom::create_from_dom(Dom::create_body().with_child(both));
        let content = extract_subtree_as_dom(&styled, NodeId::new(1)).expect("content");
        let shown: Vec<Vec<String>> = content.children.as_ref().iter().map(classes_of).collect();
        assert_eq!(
            shown,
            vec![vec!["own-child".to_string()], vec!["lazy-panel".to_string()]]
        );

        // No callback: the children alone, nothing asked.
        let plain = Dom::create_from_data(NodeData::create_node(NodeType::TransientWindow(
            TransientWindowConfig::closed(),
        )))
        .with_child(Dom::create_div());
        let styled = StyledDom::create_from_dom(Dom::create_body().with_child(plain));
        let content = extract_subtree_as_dom(&styled, NodeId::new(1)).expect("content");
        assert_eq!(content.children.as_ref().len(), 1);
        assert_eq!(asked(&data), Some(3), "three extractions of nodes with a callback");
    }

    /// The dataset merge of a rebuild repoints the content's data like every
    /// other `RefAny` of the node: the callback is called with the state the
    /// widget kept, not with the one the rebuild made (a colour picker would
    /// be built closed, its hue forgotten). The node's table of fields has a
    /// row for it.
    ///
    /// Mutation: the `TransientContent` arm of `NodeField::for_each_refany`
    /// visiting nothing leaves the content's data unvisited (0 for 1).
    #[test]
    fn the_data_of_a_transient_nodes_content_is_one_of_the_nodes_refanys() {
        use crate::refany::RefAnyHolder;

        let data = RefAny::new(Panel {
            asked: 0,
            label: "lazy-panel",
        });
        let mut node = NodeData::create_node(NodeType::TransientWindow(
            TransientWindowConfig::closed(),
        ));
        node.set_transient_content(data.clone(), panel as crate::callbacks::TransientContentCallbackType);
        let mut seen = 0;
        node.for_each_refany(&mut |held: &mut RefAny| {
            if held.sharing_info.ptr == data.sharing_info.ptr {
                seen += 1;
            }
        });
        assert_eq!(seen, 1, "the content's data is walked with the node's other data");
        // A rebuild that keeps its DOM carries the fresh callback and data over.
        let field = crate::layout_inputs::NodeField::TransientContent;
        assert!(field.retained().carries() && field.holds_value(&node));
        let mut held = NodeData::create_div();
        field.carry(&node, &mut held);
        assert!(held.get_transient_content().is_some());
        assert!(!field.holds_value(&NodeData::create_div()));
    }
}

/// Clones `id` and its descendants into a fresh `Dom`, styles baked in.
fn build_subtree(
    styled_dom: &crate::styled_dom::StyledDom,
    id: crate::id::NodeId,
    is_root: bool,
    depth: usize,
) -> Option<crate::dom::Dom> {
    use crate::styled_dom::NodeHierarchyItem;

    if depth > 256 {
        return None; // a malformed tree must not recurse forever
    }
    let nodes = styled_dom.node_data.as_container();
    let hierarchy = styled_dom.node_hierarchy.as_container();
    let mut data = nodes.get(id)?.clone();
    bake_resolved_style(styled_dom, id, is_root, &mut data);
    let mut dom = crate::dom::Dom::create_from_data(data);
    let mut child = hierarchy.get(id).and_then(|h| h.first_child_id(id));
    while let Some(c) = child {
        if let Some(cd) = build_subtree(styled_dom, c, false, depth + 1) {
            dom.add_child(cd);
        }
        child = hierarchy
            .get(c)
            .and_then(NodeHierarchyItem::next_sibling_id);
    }
    Some(dom)
}

/// Copies the style the PARENT tree's cascade resolved for `id` onto the
/// extracted node as inline properties, so the copy looks exactly as the
/// original did in place.
///
/// A `Dom::with_css(..)` sheet is *scoped*: it lives on the `Dom` subtree it
/// was attached to and is selector-matched into the property cache when the
/// `StyledDom` is built, after which the sheet itself is gone. Cloning
/// `NodeData` alone therefore loses every author rule - the popup would come
/// up unstyled, block-stretched, in the UA defaults. The resolved result is
/// still in the cache, per node and per pseudo-state, so that is what travels:
///
/// - every node gets its matched author properties (`css_props`), keeping the
///   `:hover`/`:active`/`:focus` variants as conditional inline rules;
/// - the ROOT additionally gets every inheritable property it computed - its ancestors stay behind
///   in the parent tree, so `body { font-family }` or a panel's `color` would otherwise be cut off
///   at the popup's edge. Inside the subtree, inheritance is re-derived from the root by the normal
///   cascade.
///
/// Inline rules outrank author rules in the new cascade, which is the intent:
/// these ARE the author's resolved values, nothing in the popup's own tree
/// should re-match them differently.
fn bake_resolved_style(
    styled_dom: &crate::styled_dom::StyledDom,
    id: crate::id::NodeId,
    is_root: bool,
    data: &mut crate::dom::NodeData,
) {
    use azul_css::dynamic_selector::{CssPropertyWithConditions, DynamicSelector, PseudoStateType};

    let cache = styled_dom.get_css_property_cache();
    let i = id.index(); // `get_slice` is empty past the end, so no guard needed
    let with_state = |p: &crate::prop_cache::StatefulCssProperty| CssPropertyWithConditions {
        property: p.property.clone(),
        apply_if: if p.state == PseudoStateType::Normal {
            Vec::new().into()
        } else {
            vec![DynamicSelector::PseudoState(p.state)].into()
        },
    };
    // Inherited first, so the node's own matched rules win on a clash (later
    // inline rules outrank earlier ones at equal priority). `computed_values`
    // holds the resolved Normal-state value of every property the node ends
    // up with; the INHERITABLE ones are exactly "what the ancestors gave it"
    // (font-size already resolved to px, so an `em` chain stays intact). The
    // origin tag is not usable here - the UA sheet resolves `inherit` and
    // re-stamps the result as the node's own. Non-inheritable entries must
    // not travel: the transient node's own UA `position: absolute; top: 100%`
    // would otherwise displace the popup's content inside its own window.
    if is_root {
        {
            // The store is inheritable-only by invariant, but the filter stays:
            // it states the requirement locally rather than trusting a caller.
            for (prop_type, p) in cache.computed_values.values_for(i) {
                if prop_type.is_inheritable() {
                    data.add_css_property(CssPropertyWithConditions {
                        property: p.property.clone(),
                        apply_if: Vec::new().into(),
                    });
                }
            }
        }
    }
    for p in cache.css_props.get_slice(i) {
        data.add_css_property(with_state(p));
    }
}

/// Fits the root of a transient window's content into `cap`, the most room
/// its window may take.
///
/// A root that does not scroll needs nothing: it is as
/// big as its content, and the window, a viewport like a document's, scrolls
/// what does not fit. A root that is its own scroll container on an axis
/// (`overflow: auto | scroll`) scrolls only inside its box, so on that axis
/// its border box is at most `cap` (its own `max-width` / `max-height` win
/// when smaller); a box bigger than its window would leave its overflow out
/// of reach.
///
/// The same cap goes in when the content is measured (the room on the
/// screen) and when its window lays it out (the size it was measured at).
pub fn fit_root_to(dom: &mut crate::dom::Dom, cap: LogicalSize) {
    use azul_css::props::{
        basic::pixel::PixelValue,
        layout::{LayoutBoxSizing, LayoutMaxHeight, LayoutMaxWidth, LayoutOverflow},
        property::CssProperty,
    };

    let root = &mut dom.root;
    // The node's own unconditional values, the last one of each winning.
    let mut own_max = (None::<PixelValue>, None::<PixelValue>);
    let mut scrolls = (false, false);
    let mut border_box = false;
    let mut frame = (0.0f32, 0.0f32);
    let px = |v: &PixelValue| v.to_pixels_absolute().into_option().unwrap_or(0.0).max(0.0);
    let is_scroll_container = |o: Option<&LayoutOverflow>| {
        matches!(o, Some(LayoutOverflow::Auto | LayoutOverflow::Scroll))
    };
    for (p, conditions) in root.style.iter_inline_properties() {
        if !conditions.as_ref().is_empty() {
            continue;
        }
        let side = |v: Option<f32>| v.unwrap_or(0.0);
        match p {
            CssProperty::MaxWidth(v) => own_max.0 = v.get_property().map(|m| m.inner),
            CssProperty::MaxHeight(v) => own_max.1 = v.get_property().map(|m| m.inner),
            CssProperty::OverflowX(v) => scrolls.0 = is_scroll_container(v.get_property()),
            CssProperty::OverflowY(v) => scrolls.1 = is_scroll_container(v.get_property()),
            CssProperty::BoxSizing(v) => {
                border_box = v.get_property() == Some(&LayoutBoxSizing::BorderBox);
            }
            CssProperty::PaddingLeft(v) => frame.0 += side(v.get_property().map(|s| px(&s.inner))),
            CssProperty::PaddingRight(v) => frame.0 += side(v.get_property().map(|s| px(&s.inner))),
            CssProperty::BorderLeftWidth(v) => {
                frame.0 += side(v.get_property().map(|s| px(&s.inner)));
            }
            CssProperty::BorderRightWidth(v) => {
                frame.0 += side(v.get_property().map(|s| px(&s.inner)));
            }
            CssProperty::PaddingTop(v) => frame.1 += side(v.get_property().map(|s| px(&s.inner))),
            CssProperty::PaddingBottom(v) => frame.1 += side(v.get_property().map(|s| px(&s.inner))),
            CssProperty::BorderTopWidth(v) => {
                frame.1 += side(v.get_property().map(|s| px(&s.inner)));
            }
            CssProperty::BorderBottomWidth(v) => {
                frame.1 += side(v.get_property().map(|s| px(&s.inner)));
            }
            _ => {}
        }
    }
    if border_box {
        frame = (0.0, 0.0);
    }
    // The max a scrolling axis gets: the room less the box's frame, unless
    // the node's own max in px is already tighter; a relative one resolves
    // against the window, which is never bigger.
    let fitted = |own: Option<PixelValue>, room: f32, frame: f32| -> Option<f32> {
        let inner = (room - frame).max(0.0);
        if !inner.is_finite() {
            return None;
        }
        match own {
            Some(v) if v.to_pixels_absolute().into_option().is_some() => {
                (px(&v) > inner).then_some(inner)
            }
            Some(_) => None,
            None => Some(inner),
        }
    };
    if let Some(w) = fitted(own_max.0, cap.width, frame.0).filter(|_| scrolls.0) {
        root.upsert_inline_css_property(CssProperty::const_max_width(LayoutMaxWidth {
            inner: PixelValue::px(w),
        }));
    }
    if let Some(h) = fitted(own_max.1, cap.height, frame.1).filter(|_| scrolls.1) {
        root.upsert_inline_css_property(CssProperty::const_max_height(LayoutMaxHeight {
            inner: PixelValue::px(h),
        }));
    }
}

#[cfg(test)]
#[path = "transient_test.rs"]
mod transient_test;

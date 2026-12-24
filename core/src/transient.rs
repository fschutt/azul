//! `<transient-window>`: OS-level popup windows backed by a subtree of the parent DOM.
//!
//! When `open == false`, the element is excluded from layout; when `open == true`, its subtree is
//! extracted into a transient surface anchored to its parent node, sharing `RefAny` state and
//! routing events back through the same `LayoutWindow` and single-tree dismiss logic.

use alloc::vec::Vec;

use crate::geom::{LogicalSize, OptionLogicalSize};

/// Anchor edge of the anchor node from which a transient window opens.
///
/// - Expressed by edge and gravity rather than screen coordinates so Wayland `xdg_positioner` and all other backends compute consistent placement.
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
    /// Covers the parent window's entire viewport at `(0, 0)` and resizes with it, serving as the top layer for modal dialogs whose `::backdrop` blocks parent pointer input.
    Viewport,
    /// Centered over the parent window in a borderless modal window sized to its content.
    ///
    /// - Belongs to its parent: remains above it (`WM_TRANSIENT_FOR` / owned window) without covering unrelated apps, moves with it, and blocks its input while open. Only `titlebar="true"` gives it the system's title bar.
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
    /// Dismissed only explicitly by the application (for persistent palettes).
    None,
    /// Dismisses on an outside pointer press or focus loss while leaving Escape to the transient content (e.g. dialogs implementing a cancelable `cancel` event like HTML `<dialog closedby="any">`).
    OutsideOnly,
}

/// Whether and how the user may drag a transient window away from its anchor into a free toplevel sharing the same DOM subtree.
///
/// - Dragging starts on any descendant declaring `-azul-app-region: drag` and tracks pointer movement until release.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum TransientTearoff {
    /// The window stays where its anchor put it. The default.
    #[default]
    None,
    /// Dropping it anywhere off its anchor makes it a free toplevel; dragging
    /// the toplevel back over the anchor docks it again.
    Free,
    /// Like `Free`, except dropping onto a matching drop zone re-anchors the window there.
    ///
    /// - Drop zones match the selector in the node's `tearoff-zone` attribute (e.g. `tearoff="zone:.sidebar"` in XML) and are hit-tested in the parent's layout.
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
    /// Renders inline as normal content inside its parent or target drop zone, scrolling, clipping, and reflowing with that container.
    ///
    /// - Supports tool-window docking: dragging a grip floats the window (`tearoff`), and dropping onto another zone re-parents the subtree in the layout tree without altering the app DOM.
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

/// Inline `Copy` configuration embedded in `NodeType::TransientWindow`, sized to avoid inflating `NodeType` (48 bytes) or allocating when opening popups.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct TransientWindowConfig {
    /// Explicit window size, or `None` to size automatically to content.
    ///
    /// - Uses `#[repr(C, u8)]` `OptionLogicalSize` rather than Rust `Option` because this struct is embedded in `NodeType` and `Dom` across the C ABI.
    pub size: OptionLogicalSize,
    /// Which edge of the anchor (the node's parent) it opens from.
    pub anchor: TransientAnchor,
    /// What closes it.
    pub dismiss: TransientDismiss,
    /// Controls whether the user may drag the window out of its anchor into a free toplevel sharing the same DOM subtree (see `TransientTearoff`).
    pub tearoff: TransientTearoff,
    /// Popup at an anchor edge (the default), or inline content of its
    /// parent / drop zone that can be torn off and dropped elsewhere
    /// (`dock="inline"`, see `TransientDock`).
    pub dock: TransientDock,
    /// Popup window background material (`material="transparent"`).
    ///
    /// - `Transparent` enables per-pixel alpha so painted content (rounded corners, pointer arrows) defines the clickable window shape.
    /// - Applying a clip mask (`set_clip_mask`) on the node implies `Transparent` and shapes the window to the mask.
    pub material: crate::window::WindowBackgroundMaterial,
    /// The only thing an application toggles. `true` materialises the subtree
    /// as a window; `false` tears it down and drops it from layout entirely.
    pub open: bool,
    /// Application-requested tear-off state (`true` tears off at the anchor position, `false` docks).
    ///
    /// - Applied when the value changes so intermediate user drags persist across layouts; user tear-offs and docks emit `ComponentEventFilter::TornOff` / `Docked`.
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

    /// Defaults to closed so `<transient-window>` elements do not open OS windows on initial layout.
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

    /// Ensures `TransientWindowConfig` stays smaller than `NodeType` so storing it inline
    /// does not increase `NodeType`'s enum size.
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

/// Rebuilds the subtree under `root` as a standalone [`crate::dom::Dom`] for a transient window.
///
/// Clones node data (sharing every `RefAny` by refcount), rewrites the transient root to `Div` so
/// layout does not hide it inside its own window, and appends any lazy content from
/// `NodeData::set_transient_content` after existing children without forwarding the callback.
/// Returns `None` if `root` is not a `TransientWindow` or has no subtree.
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
    // The app's unscoped `*` rules are in no node's matched properties (`CssPropertyCache::global_css_props`): they go
    // along as one sheet on the copy's root, below everything baked into the nodes, as they rank in the page.
    if let Some(sheet) = global_rules_sheet(styled_dom) {
        dom.add_component_css(sheet);
    }
    // Content the node builds when it is shown: asked for now.
    if let Some(content) = dom.root.take_transient_content() {
        dom.add_child(content.callback.invoke(content.refany));
    }
    Some(dom)
}

/// Tests for the transient node content callback.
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

    /// Verifies that a transient node's content callback runs once per extraction and appends
    /// after any static children, while nodes without a callback extract only their children.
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

        // No callback: extract only the node's static children.
        let plain = Dom::create_from_data(NodeData::create_node(NodeType::TransientWindow(
            TransientWindowConfig::closed(),
        )))
        .with_child(Dom::create_div());
        let styled = StyledDom::create_from_dom(Dom::create_body().with_child(plain));
        let content = extract_subtree_as_dom(&styled, NodeId::new(1)).expect("content");
        assert_eq!(content.children.as_ref().len(), 1);
        assert_eq!(asked(&data), Some(3), "three extractions of nodes with a callback");
    }

    /// Verifies that `NodeField::TransientContent` visits and carries the content callback's
    /// `RefAny` across DOM rebuilds so widget state is preserved.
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

/// The properties of the app's unscoped `*` rules as one stylesheet (author priority, `*` path), or `None` when there
/// are none.
fn global_rules_sheet(styled_dom: &crate::styled_dom::StyledDom) -> Option<azul_css::css::Css> {
    use azul_css::css::{rule_priority, Css, CssDeclaration, CssPath, CssPathSelector, CssRuleBlock};

    let global = &styled_dom.get_css_property_cache().global_css_props;
    if global.is_empty() {
        return None;
    }
    Some(Css {
        rules: vec![CssRuleBlock {
            path: CssPath {
                selectors: vec![CssPathSelector::Global].into(),
            },
            declarations: global
                .iter()
                .cloned()
                .map(CssDeclaration::Static)
                .collect::<Vec<_>>()
                .into(),
            conditions: Vec::new().into(),
            priority: rule_priority::AUTHOR,
        }]
        .into(),
        ..Css::default()
    })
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

/// Copies the parent cascade's resolved styles for `id` onto `data` as inline rules.
///
/// Scoped stylesheets are lost when cloning a subtree into its own `Dom`, so each node receives
/// its matched author properties (preserving `:hover`/`:active`/`:focus` conditions) and the
/// extracted root also receives all computed inheritable properties so ancestor styles carry
/// across the window boundary.
///
/// The copy must answer what the parent's cascade answers, and there a node's own inline declaration beats
/// every stylesheet rule up to its own priority (`rule_priority::INLINE`) and loses only to a rule above it.
/// Inline rules resolve in source order, the last one winning, so the baked rules of the first kind go BEFORE
/// the node's own rules and those of the second kind after them. (They were all appended after them: a widget's
/// component sheet - `margin-bottom: 0` at AUTHOR priority, the paragraph reset of `widget_p` - then beat the
/// skin's own `margin-bottom: 12px`, and a dialog's title came out 12 px closer to its content in a popup
/// window than in the page it was made for.)
fn bake_resolved_style(
    styled_dom: &crate::styled_dom::StyledDom,
    id: crate::id::NodeId,
    is_root: bool,
    data: &mut crate::dom::NodeData,
) {
    use azul_css::{
        css::{rule_priority, CssDeclaration, CssPath, CssRuleBlock},
        dynamic_selector::{CssPropertyWithConditions, DynamicSelector, PseudoStateType},
    };

    let cache = styled_dom.get_css_property_cache();
    let i = id.index(); // `get_slice` is empty past the end, so no guard needed
    // One baked declaration as a rule of the copy's own style (inline priority, as `NodeData::add_css_property`).
    let rule = |p: CssPropertyWithConditions| CssRuleBlock {
        path: CssPath {
            selectors: Vec::new().into(),
        },
        declarations: vec![CssDeclaration::Static(p.property)].into(),
        conditions: p.apply_if,
        priority: rule_priority::INLINE,
    };
    let mut before: Vec<CssRuleBlock> = Vec::new();
    let mut after: Vec<CssRuleBlock> = Vec::new();
    // Apply inherited properties before matched rules so own rules win on tie. Only
    // inheritable properties from `computed_values` may cross the root boundary (for example,
    // keeping resolved `px` font sizes while excluding non-inheritable positioning like `position: absolute`).
    if is_root {
        // The store is inheritable-only by invariant, but the filter stays:
        // it states the requirement locally rather than trusting a caller.
        for (prop_type, p) in cache.computed_values.values_for(i) {
            if prop_type.is_inheritable() {
                before.push(rule(CssPropertyWithConditions {
                    property: p.property,
                    apply_if: Vec::new().into(),
                }));
            }
        }
    }
    for p in cache.css_props.get_slice(i) {
        let baked = rule(CssPropertyWithConditions {
            property: p.property.clone(),
            apply_if: if p.state == PseudoStateType::Normal {
                Vec::new().into()
            } else {
                vec![DynamicSelector::PseudoState(p.state)].into()
            },
        });
        // A rule above inline priority overrules the node's own declarations (`inline_overruled`); every other
        // one is overruled by them.
        if p.priority > rule_priority::INLINE {
            after.push(baked);
        } else {
            before.push(baked);
        }
    }
    let own = core::mem::take(&mut data.style.rules).into_library_owned_vec();
    before.extend(own);
    before.extend(after);
    data.style.rules = before.into();
}

/// Clamps the root box of a transient window's content to `cap` along any axis where the root
/// scrolls or cuts what does not fit (`overflow: auto | scroll | hidden`): the first scrolls
/// itself, the last leaves it to what is in it (a dialog's panel, whose content scrolls between
/// its title and its buttons).
///
/// Respects smaller `max-width`/`max-height` values while leaving every other root content-sized.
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
        matches!(
            o,
            Some(LayoutOverflow::Auto | LayoutOverflow::Scroll | LayoutOverflow::Hidden)
        )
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

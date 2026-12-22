//! Engine-side support for `<transient-window>`: find the open ones after a
//! layout, and describe each as something a backend can turn into a surface.
//!
//! The node type and its config live in `azul_core::transient`. This module is
//! the bridge between "a node in the parent's DOM says `open=true`" and "the
//! backend has a window to create" — it does the part that is the same on
//! every platform, so the per-backend code only has to answer "given this
//! anchor rect and this gravity, make a surface".
//!
//! A transient window is NOT laid out in its parent (see
//! `layout_tree::get_display_type`, which returns `display: none` for the node
//! in its parent's flow). Its subtree is laid out separately, as a root, with
//! its own `DomId` — the same treatment a `VirtualView` child gets — and that
//! is what [`collect_open_transient_windows`] sets up.

use alloc::vec::Vec;

use azul_core::{
    dom::{DomId, NodeType},
    geom::{LogicalRect, LogicalSize, OptionLogicalSize},
    id::NodeId,
    refany::OptionRefAny,
    styled_dom::StyledDom,
    transient::{
        TransientAnchor, TransientDismiss, TransientDock, TransientTearoff, TransientWindowConfig,
    },
};

use crate::placement::{floating_frame, FloatingPlacement};

/// Everything a backend needs to materialise one open transient window.
///
/// Placement is an ANCHOR RECT plus an EDGE, never a screen position. Wayland
/// cannot be given coordinates (the compositor hides them) and `xdg_positioner`
/// takes exactly this shape; the other backends compute a position from it in
/// one shared place ([`TransientPlacement::resolve`]) so they cannot disagree.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct TransientPlacement {
    /// The `<transient-window>` node in the PARENT dom.
    pub node: NodeId,
    /// The anchor: the transient node's parent element, in parent-window
    /// logical coordinates. What the popup opens FROM.
    pub anchor_rect: LogicalRect,
    /// Which edge of the anchor it opens from.
    pub anchor: TransientAnchor,
    /// What closes it.
    pub dismiss: TransientDismiss,
    /// The requested size, or `None` for content-sized. The backend lays the
    /// subtree out with `available = size` when given, and with an unbounded
    /// available size otherwise, then uses the content's extent.
    pub size: OptionLogicalSize,
    /// Whether the user may tear it off into a free toplevel, and whether
    /// drop zones take part.
    pub tearoff: TransientTearoff,
    /// The app's `torn` attribute: a request, applied when it CHANGES (the
    /// manager keeps the user's own tear-offs in between).
    pub torn: bool,
    /// The popup window's background material (a clip mask on the node
    /// implies `Transparent`, see `collect_open_transient_windows`).
    pub material: azul_core::window::WindowBackgroundMaterial,
    /// Popup at the anchor, or inline content of it (`dock="inline"`).
    pub dock: TransientDock,
}

impl TransientPlacement {
    /// The rule this popup is placed by, in the form every floating surface states it
    /// ([`crate::placement`]): its anchor box and, per axis, which edge it opens on, and
    /// whether it may flip to the other edge or slide when the screen has no room. A
    /// Wayland backend hands this to the compositor's positioner, every other backend to
    /// [`crate::placement::floating_frame`], so the two cannot disagree.
    ///
    /// `cursor` is used only for [`TransientAnchor::Cursor`]; pass the current pointer
    /// position, or `None` to fall back to the anchor's corner.
    #[must_use]
    pub const fn floating(
        &self,
        cursor: Option<azul_core::geom::LogicalPosition>,
    ) -> FloatingPlacement {
        let a = self.anchor_rect;
        match self.anchor {
            TransientAnchor::Bottom => FloatingPlacement::below(a, false),
            TransientAnchor::Top => FloatingPlacement::above(a, false),
            TransientAnchor::Left => FloatingPlacement::left_of(a),
            TransientAnchor::Right => FloatingPlacement::right_of(a),
            // At the pointer, like a context menu: it flips to the pointer's left or
            // above it where there is no room right or below.
            TransientAnchor::Cursor => FloatingPlacement::at_point(
                match cursor {
                    Some(point) => point,
                    None => a.origin,
                },
                true,
            ),
            // The anchor rect IS the viewport (`cover_viewport`).
            TransientAnchor::Viewport => FloatingPlacement::pinned(a.origin),
            // Centred over the viewport (`cover_viewport` made it the anchor).
            TransientAnchor::Dialog => FloatingPlacement::centered_over(a),
        }
    }

    /// Where the popup's top-left goes, in the PARENT's logical coordinates,
    /// for a popup of `size` opening from this anchor, before any screen edge
    /// has a say (a torn-off window that has not been dropped anywhere yet).
    ///
    /// `cursor` is used only for [`TransientAnchor::Cursor`]; pass the current
    /// pointer position, or `None` to fall back to the anchor's corner.
    #[must_use]
    pub const fn resolve(
        &self,
        size: LogicalSize,
        cursor: Option<azul_core::geom::LogicalPosition>,
    ) -> azul_core::geom::LogicalPosition {
        self.floating(cursor).preferred_origin(size)
    }

    /// For an `anchor="viewport"` placement, the placement that covers a
    /// parent viewport of `viewport` size: anchored to the whole viewport and
    /// sized to it. An `anchor="dialog"` placement is anchored to the whole
    /// viewport too, to be centred over it, and keeps its size. Any other
    /// placement is returned unchanged. The shell applies this to every
    /// placement it collects, with the parent window's current size, so a
    /// parent resize resizes (or re-centres) the window.
    #[must_use]
    pub fn cover_viewport(self, viewport: LogicalSize) -> Self {
        let whole = LogicalRect::new(azul_core::geom::LogicalPosition::zero(), viewport);
        if self.anchor == TransientAnchor::Dialog {
            return Self {
                anchor_rect: whole,
                ..self
            };
        }
        if self.anchor != TransientAnchor::Viewport {
            return self;
        }
        Self {
            anchor_rect: whole,
            size: OptionLogicalSize::Some(viewport),
            ..self
        }
    }

    /// [`Self::resolve`], then keep the popup inside `bounds` — a rect in the
    /// PARENT's coordinate space, normally the work area of the screen the
    /// anchor is on (a popup is its own OS window and may hang out of the
    /// parent, but not off the screen; a short parent window must not force
    /// its picker to flip). A popup that would run off the bottom flips to
    /// open upward when there is room above (and vice versa; left/right the
    /// same), and whatever still overflows is slid back in - the rule every
    /// floating surface follows ([`crate::placement::floating_frame`]). A
    /// viewport cover sits exactly on its parent and is never moved.
    #[must_use]
    pub const fn resolve_within(
        &self,
        size: LogicalSize,
        cursor: Option<azul_core::geom::LogicalPosition>,
        bounds: LogicalRect,
    ) -> azul_core::geom::LogicalPosition {
        floating_frame(&self.floating(cursor), size, bounds).origin
    }
}

/// Does the popup hanging off `source_node` TAKE the keyboard focus when it
/// opens, or leave it on its invoker?
///
/// Two WAI-ARIA models, one per kind of popup:
/// - a panel you work IN (the colour picker, a date picker, anything
///   dialog-like) takes focus: it autofocuses its first control, holds its
///   parent's keyboard, and hands focus back on close;
/// - a LIST you pick from (a combobox's options, a menu, a tree, a tooltip)
///   leaves DOM focus on the invoker - typing keeps editing a combobox field
///   while its list is open - and only takes focus once the user navigates
///   into it.
///
/// Derived from the role of the popup's content root (the node's first
/// child): `List`, `MenuPopup`, `DropList`, `Outline` and `Tooltip` keep the
/// focus, anything else takes it. A node with no content takes it (there is
/// nothing to keep focus away from).
#[must_use]
pub fn transient_takes_focus(styled_dom: &StyledDom, source_node: NodeId) -> bool {
    use azul_core::a11y::AccessibilityRole;

    let hierarchy = styled_dom.node_hierarchy.as_container();
    let nodes = styled_dom.node_data.as_container();
    let Some(content) = hierarchy
        .get(source_node)
        .and_then(|h| h.first_child_id(source_node))
    else {
        return true;
    };
    let role = nodes
        .get(content)
        .and_then(|nd| nd.get_accessibility_info())
        .map(|a| a.role);
    !matches!(
        role,
        Some(
            AccessibilityRole::List
                | AccessibilityRole::MenuPopup
                | AccessibilityRole::DropList
                | AccessibilityRole::Outline
                | AccessibilityRole::Tooltip
        )
    )
}

/// Every `<transient-window>` in `styled_dom` whose config says `open`, with
/// the anchor rect of its parent element taken from `positions` (the
/// parent-window layout result, indexed by `NodeId`).
///
/// Closed transient windows are not returned — there is nothing to do for
/// them, and the caller must not have to filter. A transient window with no
/// parent (the root itself) is skipped: there is nothing to anchor to.
///
/// `rect_of` is how the caller supplies "where did node N land in the parent's
/// layout"; it is a closure rather than a map so a `DomLayoutResult` and a test
/// fixture can both drive it without converting.
///
/// `anchor_overrides` are `(transient node, zone node)` pairs for windows the
/// user docked onto a drop zone: such a window anchors to the ZONE's rect,
/// not its parent's. A zone that is no longer laid out falls back to the
/// parent, so the window never anchors to nothing.
#[must_use]
pub fn collect_open_transient_windows(
    styled_dom: &StyledDom,
    forced_open: &[NodeId],
    anchor_overrides: &[(NodeId, NodeId)],
    mut rect_of: impl FnMut(NodeId) -> Option<LogicalRect>,
) -> Vec<TransientPlacement> {
    let nodes = styled_dom.node_data.as_container();
    let hierarchy = styled_dom.node_hierarchy.as_container();
    let mut out = Vec::new();

    for node in nodes.linear_iter() {
        let Some(nd) = nodes.get(node) else { continue };
        let NodeType::TransientWindow(cfg) = nd.get_node_type() else {
            continue;
        };
        // The attribute, or a callback's `set_transient_window_open(true)`
        // held by the manager — a widget can open its own popup without the
        // app carrying a flag for it.
        if !cfg.open && !forced_open.contains(&node) {
            continue;
        }
        let Some(parent) = hierarchy
            .get(node)
            .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id)
        else {
            continue; // a root transient window has nothing to anchor to
        };
        let zone_rect = anchor_overrides
            .iter()
            .find(|(n, _)| *n == node)
            .and_then(|(_, zone)| rect_of(*zone));
        let Some(anchor_rect) = zone_rect.or_else(|| rect_of(parent)) else {
            continue; // the parent was not laid out (display:none ancestor)
        };
        let mut placement = placement_for(node, anchor_rect, cfg);
        // A clip mask on the node is the window's shape: that needs alpha.
        if nd.get_svg_data().is_some()
            && placement.material == azul_core::window::WindowBackgroundMaterial::Opaque
        {
            placement.material = azul_core::window::WindowBackgroundMaterial::Transparent;
        }
        out.push(placement);
    }
    out
}

/// Build the placement for one open node. Split out so the pure mapping from
/// config to placement is testable without a `StyledDom`.
#[must_use]
pub const fn placement_for(
    node: NodeId,
    anchor_rect: LogicalRect,
    cfg: &TransientWindowConfig,
) -> TransientPlacement {
    TransientPlacement {
        node,
        anchor_rect,
        anchor: cfg.anchor,
        dismiss: cfg.dismiss,
        size: cfg.size,
        tearoff: cfg.tearoff,
        torn: cfg.torn,
        material: cfg.material,
        dock: cfg.dock,
    }
}

/// The selector naming a `tearoff="zone"` window's drop zones, from the
/// node's `tearoff-zone` attribute (XML: `tearoff="zone:<selector>"` sets it).
#[must_use]
pub fn tearoff_zone_selector(styled_dom: &StyledDom, node: NodeId) -> Option<String> {
    use azul_core::dom::AttributeType;
    let nodes = styled_dom.node_data.as_container();
    let nd = nodes.get(node)?;
    nd.attributes().as_ref().iter().find_map(|a| match a {
        AttributeType::Custom(kv) | AttributeType::Data(kv)
            if kv.attr_name.as_str() == "tearoff-zone" =>
        {
            Some(kv.value.as_str().to_owned())
        }
        _ => None,
    })
}

/// The nodes of `styled_dom` matching `selector` - the drop zones of a
/// `tearoff="zone:<selector>"` window. An unparsable selector matches nothing.
#[must_use]
pub fn nodes_matching_selector(styled_dom: &StyledDom, selector: &str) -> Vec<NodeId> {
    let Ok(path) = azul_css::parser2::parse_css_path(selector) else {
        return Vec::new();
    };
    let hierarchy = styled_dom.node_hierarchy.as_container();
    let nodes = styled_dom.node_data.as_container();
    let cascade = styled_dom.cascade_info.as_container();
    (0..nodes.len())
        .map(NodeId::new)
        .filter(|n| {
            azul_core::style::matches_html_element(&path, *n, &hierarchy, &nodes, &cascade, None)
        })
        .collect()
}

/// What the end of a tear-off drag means. Decided from WHERE THE POINTER
/// IS, in the parent's coordinates - that is what the user aimed with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TearDrop {
    /// Released over the window's current anchor: it docks back (or stays).
    Dock,
    /// Released over a drop zone: it docks onto THAT node from now on.
    DockOnto(NodeId),
    /// Released anywhere else: a free toplevel at `origin` (the window's
    /// top-left in parent coordinates).
    TearOff(azul_core::geom::LogicalPosition),
}

/// Decide a drop. `zone_at` answers "which drop zone, if any, is under this
/// point" - the caller hit-tests its zone rects in the parent's layout.
#[must_use]
pub fn decide_drop(
    cursor: azul_core::geom::LogicalPosition,
    anchor_rect: LogicalRect,
    window_origin: azul_core::geom::LogicalPosition,
    zone_at: impl FnOnce(azul_core::geom::LogicalPosition) -> Option<NodeId>,
) -> TearDrop {
    if anchor_rect.contains(cursor) {
        return TearDrop::Dock;
    }
    if let Some(zone) = zone_at(cursor) {
        return TearDrop::DockOnto(zone);
    }
    TearDrop::TearOff(window_origin)
}

/// The `DomId` under which an open transient window's subtree is laid out.
///
/// Transient windows are children of the PARENT dom but laid out as roots of
/// their own, and the child-dom machinery (`VirtualView`, iframes) keys
/// everything by `DomId`. Allocating from a high base keeps these ids clear of
/// the ones `VirtualView` hands out from 1 upward, so the two never collide in
/// `layout_results`.
#[must_use]
pub const fn transient_dom_id(index: usize) -> DomId {
    DomId {
        inner: 0x1000_0000 + index,
    }
}

#[cfg(test)]
mod tests {
    use azul_core::{dom::Dom, geom::LogicalPosition};

    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> LogicalRect {
        LogicalRect::new(LogicalPosition::new(x, y), LogicalSize::new(w, h))
    }

    /// Only OPEN transient windows are collected, and each one's anchor is its
    /// PARENT's rect — not its own, which has no layout.
    #[test]
    fn only_open_windows_are_collected_and_anchored_to_their_parent() {
        let dom = Dom::create_body()
            .with_child(Dom::create_div().with_child(Dom::create_from_data(
                azul_core::dom::NodeData::create_node(NodeType::TransientWindow(
                    TransientWindowConfig::opened(),
                )),
            )))
            .with_child(Dom::create_div().with_child(Dom::create_from_data(
                azul_core::dom::NodeData::create_node(NodeType::TransientWindow(
                    TransientWindowConfig::closed(),
                )),
            )));
        let styled = StyledDom::create_from_dom(dom);

        // Give every node a distinct rect keyed by its index so we can tell
        // "anchored to parent" from "anchored to self".
        let rect_of = |n: NodeId| Some(rect(n.index() as f32 * 100.0, 0.0, 50.0, 20.0));
        let found = collect_open_transient_windows(&styled, &[], &[], rect_of);

        assert_eq!(found.len(), 1, "the closed one must not be returned");
        let p = &found[0];
        // body=0, div=1, transient=2 — the anchor must be the DIV's rect (x=100),
        // not the transient node's own (x=200).
        assert_eq!(
            p.anchor_rect.origin.x, 100.0,
            "anchored to the parent, not itself"
        );
        assert_eq!(p.anchor, TransientAnchor::Bottom);
        assert_eq!(p.dismiss, TransientDismiss::Outside);

        // A callback's `set_transient_window_open(node, true)` opens the
        // CLOSED one too (body=0, div=1, tw=2, div=3, tw=4) — anchored to
        // its own parent (x=300), never to the other popup's.
        let forced = collect_open_transient_windows(&styled, &[NodeId::new(4)], &[], rect_of);
        assert_eq!(forced.len(), 2, "attribute-open plus forced-open");
        assert_eq!(forced[1].node, NodeId::new(4));
        assert_eq!(forced[1].anchor_rect.origin.x, 300.0);
        // Forcing a node that is not a transient window is ignored.
        let bogus = collect_open_transient_windows(&styled, &[NodeId::new(1)], &[], rect_of);
        assert_eq!(bogus.len(), 1);
    }

    /// A popup that would run off the parent flips to the other side when
    /// there is room, and is slid back in otherwise.
    #[test]
    fn resolve_within_flips_and_clamps_inside_the_parent() {
        let mk = |anchor, y| TransientPlacement {
            node: NodeId::new(0),
            anchor_rect: rect(700.0, y, 40.0, 20.0),
            anchor,
            dismiss: TransientDismiss::Outside,
            size: OptionLogicalSize::None,
            tearoff: TransientTearoff::None,
            torn: false,
            material: azul_core::window::WindowBackgroundMaterial::Opaque,
            dock: TransientDock::Popup,
        };
        let size = LogicalSize::new(200.0, 150.0);
        let bounds = rect(0.0, 0.0, 800.0, 600.0);
        // Plenty of room below: unchanged except the x clamp (700+200 > 800).
        let p = mk(TransientAnchor::Bottom, 100.0).resolve_within(size, None, bounds);
        assert_eq!((p.x, p.y), (600.0, 120.0));
        // Near the bottom: flips to open upward.
        let p = mk(TransientAnchor::Bottom, 550.0).resolve_within(size, None, bounds);
        assert_eq!(p.y, 400.0, "flipped above the anchor");
        // Near the top with anchor=top: flips to open downward.
        let p = mk(TransientAnchor::Top, 10.0).resolve_within(size, None, bounds);
        assert_eq!(p.y, 30.0);
        // No room either way: clamped to the bounds.
        let p = mk(TransientAnchor::Bottom, 590.0).resolve_within(
            LogicalSize::new(200.0, 700.0),
            None,
            bounds,
        );
        assert_eq!(p.y, 0.0);
        // Bounds that START above/left of the parent (a monitor around a
        // window that sits at (300, 200) on it): a popup may hang below the
        // parent's own bottom edge, since the screen continues there.
        let monitor = rect(-300.0, -200.0, 1920.0, 1080.0);
        let p = mk(TransientAnchor::Bottom, 550.0).resolve_within(size, None, monitor);
        assert_eq!(p.y, 570.0, "room on the screen below the window: no flip");
    }

    /// A popup at the pointer opens the way a context menu does: with no room right of or
    /// below the pointer it opens left of or above it, instead of being slid back over the
    /// spot the user pointed at.
    #[test]
    fn a_popup_at_the_cursor_near_the_screen_edge_opens_left_of_and_above_it() {
        let at_cursor = TransientPlacement {
            node: NodeId::new(0),
            anchor_rect: rect(40.0, 40.0, 10.0, 10.0),
            anchor: TransientAnchor::Cursor,
            dismiss: TransientDismiss::Outside,
            size: OptionLogicalSize::None,
            tearoff: TransientTearoff::None,
            torn: false,
            material: azul_core::window::WindowBackgroundMaterial::Opaque,
            dock: TransientDock::Popup,
        };
        let size = LogicalSize::new(200.0, 150.0);
        let bounds = rect(0.0, 0.0, 800.0, 600.0);
        let p = at_cursor.resolve_within(size, Some(LogicalPosition::new(780.0, 590.0)), bounds);
        assert_eq!((p.x, p.y), (580.0, 440.0));
        let p = at_cursor.resolve_within(size, Some(LogicalPosition::new(100.0, 100.0)), bounds);
        assert_eq!((p.x, p.y), (100.0, 100.0), "with room it opens right at the pointer");
    }

    /// `anchor="viewport"`, the modal dialog's top layer: the window covers
    /// the PARENT's whole viewport - its origin the parent's (0,0) and its
    /// size the viewport's, whatever the anchor node's own rect - so its
    /// content (the `::backdrop` and the centred dialog) is laid out at that
    /// size, and a parent resize resizes it.
    #[test]
    fn a_viewport_placement_covers_the_parent_window() {
        let cfg = TransientWindowConfig::opened().with_anchor(TransientAnchor::Viewport);
        let p = placement_for(NodeId::new(3), rect(120.0, 80.0, 40.0, 20.0), &cfg)
            .cover_viewport(LogicalSize::new(800.0, 600.0));
        assert_eq!(
            p.anchor_rect,
            rect(0.0, 0.0, 800.0, 600.0),
            "anchored to the whole viewport, not to the anchor node"
        );
        assert!(
            matches!(p.size, OptionLogicalSize::Some(s) if s.width == 800.0 && s.height == 600.0),
            "laid out at the viewport's size, got {:?}",
            p.size
        );
        let size = LogicalSize::new(800.0, 600.0);
        assert_eq!(p.resolve(size, None), LogicalPosition::new(0.0, 0.0));
        // Not slid around by a monitor work area the window hangs out of.
        let monitor = rect(-100.0, -50.0, 850.0, 620.0);
        assert_eq!(
            p.resolve_within(size, None, monitor),
            LogicalPosition::new(0.0, 0.0),
            "the cover sits exactly on its parent"
        );

        // Any other anchor is left alone.
        let below = placement_for(
            NodeId::new(3),
            rect(120.0, 80.0, 40.0, 20.0),
            &TransientWindowConfig::opened(),
        );
        assert_eq!(below.cover_viewport(LogicalSize::new(800.0, 600.0)), below);
    }

    /// Placement arithmetic: the popup's top-left for each edge.
    #[test]
    fn resolve_places_the_popup_on_the_requested_edge() {
        let mk = |anchor| TransientPlacement {
            node: NodeId::new(0),
            anchor_rect: rect(100.0, 200.0, 40.0, 20.0),
            anchor,
            dismiss: TransientDismiss::Outside,
            size: OptionLogicalSize::None,
            tearoff: TransientTearoff::None,
            torn: false,
            material: azul_core::window::WindowBackgroundMaterial::Opaque,
            dock: TransientDock::Popup,
        };
        let popup = LogicalSize::new(300.0, 150.0);

        assert_eq!(
            mk(TransientAnchor::Bottom).resolve(popup, None),
            LogicalPosition::new(100.0, 220.0)
        );
        assert_eq!(
            mk(TransientAnchor::Top).resolve(popup, None),
            LogicalPosition::new(100.0, 50.0)
        );
        assert_eq!(
            mk(TransientAnchor::Right).resolve(popup, None),
            LogicalPosition::new(140.0, 200.0)
        );
        assert_eq!(
            mk(TransientAnchor::Left).resolve(popup, None),
            LogicalPosition::new(-200.0, 200.0)
        );
        assert_eq!(
            mk(TransientAnchor::Cursor).resolve(popup, Some(LogicalPosition::new(7.0, 9.0))),
            LogicalPosition::new(7.0, 9.0)
        );
        assert_eq!(
            mk(TransientAnchor::Cursor).resolve(popup, None),
            LogicalPosition::new(100.0, 200.0),
            "no cursor: fall back to the anchor corner rather than (0,0)"
        );
    }

    /// Transient dom ids must never collide with the VirtualView ids that
    /// count up from 1.
    #[test]
    fn transient_dom_ids_do_not_collide_with_virtual_view_ids() {
        for i in 0..64 {
            assert!(transient_dom_id(i).inner >= 0x1000_0000);
        }
        assert_ne!(transient_dom_id(0), transient_dom_id(1));
    }
}

// ============================================================================
// Presentation: what a window can show besides its own surface
// ============================================================================

/// How a window's shell presents the windows an app and its widgets ask for.
///
/// The shell reports it next to the safe-area insets
/// (`LayoutWindow::transient_windows`'s [`TransientWindowManager::set_shell_presentation`]);
/// `WindowFlags::display_preset` simulates it (a phone preset is a phone: one surface),
/// and `LayoutWindow::effective_presentation` answers with both. It is THE one place the
/// engine asks "can this window open another OS window?": widgets, apps and the transient
/// manager never look at the platform.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, Hash)]
pub enum WindowPresentation {
    /// The shell opens an OS window for every popup, dialog and window that is asked for:
    /// a desktop. The default.
    #[default]
    Windows,
    /// The shell has one surface and cannot open another (a phone: Android, iOS). Every popup,
    /// dialog and menu is presented INSIDE the window, over its content, as an overlay
    /// ([`OverlayBox`]); a second window of the app is a view pushed over the first.
    OneSurface,
}

impl WindowPresentation {
    /// Whether this window has no other surface to open.
    #[must_use]
    pub const fn is_one_surface(self) -> bool {
        matches!(self, Self::OneSurface)
    }
}

/// Where an overlay - a `<transient-window>` presented inside its parent window - is, and
/// what it covers.
///
/// The overlay is the `<transient-window>` node itself, laid out `position: fixed` over the
/// page at this box (the solver reads it where it resolves the insets of an out-of-flow
/// box). It is an INPUT of the layout pass, so a change of it - the overlay opens, closes
/// or moves - asks the root for a pass, but not a cold one: the page under the overlay keeps
/// its cache.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct OverlayBox {
    /// The border box of the overlay in WINDOW coordinates (origin at the window's top left).
    pub rect: LogicalRect,
    /// The overlay is the window's whole top layer, the scrim of a modal dialog: its box is
    /// the window and the panel sits on it. Otherwise it is an anchored panel (a popover, a
    /// list) at its own place.
    pub cover: bool,
}

/// What a reconcile pass needs to know about the window the popups open from, besides the
/// placements themselves.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct ReconcileEnv {
    /// How this window presents what it is asked for. [`WindowPresentation::Windows`] leaves
    /// the rest of this struct unread.
    pub presentation: WindowPresentation,
    /// The size of the whole window, for an overlay that covers it.
    pub window: LogicalSize,
    /// Where an anchored overlay may be, in window coordinates: the window less the safe area,
    /// the keyboard and a margin. The placement rule flips and slides within it.
    pub bounds: LogicalRect,
    /// The pointer, for a popup anchored at it.
    pub cursor: Option<azul_core::geom::LogicalPosition>,
}

impl Default for ReconcileEnv {
    fn default() -> Self {
        Self {
            presentation: WindowPresentation::Windows,
            window: LogicalSize::zero(),
            bounds: LogicalRect::zero(),
            cursor: None,
        }
    }
}

/// Where the overlay of `placement` goes, for content that measured `size`.
///
/// A dialog (`anchor="dialog"`) and a viewport cover are the window's top layer. Everything
/// else is placed by the one rule every floating surface follows
/// ([`crate::placement::floating_frame`]): it flips to the other side of its anchor and slides
/// back into `env.bounds`, and a surface longer than the bounds is shortened to them (its
/// content scrolls).
#[must_use]
pub const fn overlay_box_for(
    placement: &TransientPlacement,
    size: LogicalSize,
    env: &ReconcileEnv,
) -> OverlayBox {
    if matches!(
        placement.anchor,
        TransientAnchor::Viewport | TransientAnchor::Dialog
    ) {
        return OverlayBox {
            rect: LogicalRect::new(azul_core::geom::LogicalPosition::zero(), env.window),
            cover: true,
        };
    }
    // Never bigger than the room there is: a panel taller than the window less its keyboard
    // comes up at that size and scrolls inside (the Dom pass makes it a scroll container).
    let size = LogicalSize::new(
        size.width.min(env.bounds.size.width),
        size.height.min(env.bounds.size.height),
    );
    OverlayBox {
        rect: floating_frame(&placement.floating(env.cursor), size, env.bounds),
        cover: false,
    }
}

// ============================================================================
// The manager: which transient windows are open, and their laid-out content
// ============================================================================

/// One open transient window as the ENGINE sees it: where it is anchored,
/// what it contains, and how big its content came out.
///
/// The backend owns the SURFACE (an `xdg_popup`, an `NSPanel`, a `WS_POPUP` hwnd,
/// or nothing at all headless); this owns everything the surface displays.
/// The split is deliberate — it is what lets one dismiss implementation and
/// one layout path serve every platform.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenTransientWindow {
    /// The `<transient-window>` node in the parent DOM that this window IS.
    /// Identity: if the parent rebuilds and the same node is still open, the
    /// window persists rather than closing and re-opening.
    pub source_node: NodeId,
    /// The id under which the popup's content is laid out. Stable for the
    /// window's lifetime, so `layout_results[content_dom]` is its content.
    pub content_dom: DomId,
    /// Anchor, edge, dismiss, requested size — from the last parent layout.
    pub placement: TransientPlacement,
    /// The size the content came out at after its own layout, or the
    /// requested size if one was given. What the backend sizes the surface to.
    pub content_size: LogicalSize,
    /// The backend's handle on the surface — whatever it chooses to keep
    /// (the shell keeps the popup window's shared mailbox here). `None` until
    /// the backend has acted on `opened`, and always `None` headless. Opaque
    /// to this crate on purpose: the engine does not know what a surface is.
    pub surface: OptionRefAny,
    /// `Some` while the window is TORN OFF into a free toplevel: the
    /// toplevel's top-left in the parent's coordinates. `None` = a popup on
    /// its anchor.
    pub torn: Option<azul_core::geom::LogicalPosition>,
    /// The drop zone this window was docked onto, if any: it anchors to
    /// that node instead of its parent from then on.
    pub anchor_override: Option<NodeId>,
    /// The app's `torn` attribute as last seen, so a CHANGE of it can be
    /// told from the user's own drags. Bookkeeping, not state a backend reads.
    pub attr_torn: bool,
    /// `Some` while the window is presented INSIDE its parent, as an overlay over the page
    /// ([`WindowPresentation::OneSurface`]): it has no surface of its own, the
    /// `<transient-window>` node is laid out at this box. `None` for a window with a surface.
    pub overlay: Option<OverlayBox>,
}

impl OpenTransientWindow {
    /// Laid out INLINE (`dock="inline"`, not torn off): no surface of its
    /// own; the subtree is content of its parent or of the zone it was
    /// dropped on (see [`TransientDocks`]).
    #[must_use]
    pub fn is_inline(&self) -> bool {
        self.placement.dock == TransientDock::Inline && self.torn.is_none()
    }

    /// Has no surface of its own to create: it is inline content of its parent
    /// ([`Self::is_inline`]) or an overlay over it ([`Self::overlay`]). What a shell
    /// skips when it turns the open set into windows, and what never holds the
    /// keyboard of a separate window.
    #[must_use]
    pub fn has_no_surface(&self) -> bool {
        self.is_inline() || self.overlay.is_some()
    }
}

/// The docking state of one layout pass: which `<transient-window
/// dock="inline">` nodes are laid out inline, and onto which zone each is
/// grafted. Built by [`TransientWindowManager::layout_docks`] and handed to
/// the layout-tree builder for the duration of the pass
/// (`solver3::layout_tree::with_transient_docks`).
///
/// A node the manager does not know yet (its first layout, before the
/// reconcile that opens it) falls back to its config: inline if the config
/// says `dock="inline"`, `open`, and not `torn` - so a freshly mounted panel
/// is inline on its very first frame instead of one frame late.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TransientDocks {
    /// Inline nodes -> the zone they are grafted onto (`None` = laid out in
    /// place, as a child of their own DOM parent).
    pub inline: alloc::collections::BTreeMap<NodeId, Option<NodeId>>,
    /// Every transient node the manager has an opinion about (open ones that are
    /// not overlays). A node not in here is judged by its config alone.
    pub known: alloc::collections::BTreeSet<NodeId>,
    /// The overlays of this pass: transient nodes shown over the page at a box
    /// ([`OverlayBox`]). An overlay is neither `known` nor `inline`: it does not
    /// move in the layout tree (a dock change is a cold relayout of the root), it
    /// is only shown, `position: fixed`, where the manager put it.
    pub overlay: alloc::collections::BTreeMap<NodeId, OverlayBox>,
    /// The top left of the viewport the root is laid out in, in window coordinates (the safe area
    /// takes the status bar and the cutout off the window): an overlay's box is in the window's
    /// coordinates, the solver's insets are the viewport's.
    pub viewport_origin: azul_core::geom::LogicalPosition,
}

impl TransientDocks {
    /// Is `node` (whose config is `cfg`) laid out inline this pass?
    #[must_use]
    pub fn is_inline(&self, node: NodeId, cfg: &TransientWindowConfig) -> bool {
        if self.known.contains(&node) {
            self.inline.contains_key(&node)
        } else {
            cfg.dock == TransientDock::Inline && cfg.open && !cfg.torn
        }
    }

    /// Is `node` part of THIS window's layout this pass: inline content of its
    /// parent, or an overlay over the page? Every other `<transient-window>` is
    /// `display: none` here (closed, or a window of its own).
    #[must_use]
    pub fn shows(&self, node: NodeId, cfg: &TransientWindowConfig) -> bool {
        self.overlay.contains_key(&node) || self.is_inline(node, cfg)
    }

    /// The box `node` is shown at this pass, if it is an overlay.
    #[must_use]
    pub fn overlay_box(&self, node: NodeId) -> Option<OverlayBox> {
        self.overlay.get(&node).copied()
    }

    /// The insets `[top, right, bottom, left]` an overlay `node` has against the viewport it is
    /// fixed to, a viewport of `viewport_size`: what makes the box the manager chose the box the
    /// solver lays out (both insets of an axis set and the size `auto` is exactly that box).
    /// `None` for a node that is not an overlay.
    #[must_use]
    pub fn overlay_insets(&self, node: NodeId, viewport_size: LogicalSize) -> Option<[f32; 4]> {
        let rect = self.overlay.get(&node)?.rect;
        let left = rect.origin.x - self.viewport_origin.x;
        let top = rect.origin.y - self.viewport_origin.y;
        Some([
            top,
            viewport_size.width - left - rect.size.width,
            viewport_size.height - top - rect.size.height,
            left,
        ])
    }

    /// Is `node` an inline transient node grafted onto a zone OTHER than
    /// `parent` (its DOM parent) - i.e. must `parent` skip it?
    #[must_use]
    pub fn moved_away_from(&self, node: NodeId, parent: NodeId) -> bool {
        matches!(self.inline.get(&node), Some(Some(zone)) if *zone != parent)
    }

    /// The inline transient nodes grafted onto `zone` that are not already
    /// its DOM children (in dom order, stable across passes).
    pub fn grafted_onto<'a>(
        &'a self,
        zone: NodeId,
        styled_dom: &'a StyledDom,
    ) -> impl Iterator<Item = NodeId> + 'a {
        let hierarchy = styled_dom.node_hierarchy.as_container();
        self.inline.iter().filter_map(move |(node, z)| {
            if *z != Some(zone) {
                return None;
            }
            let dom_parent = hierarchy
                .get(*node)
                .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id);
            (dom_parent != Some(zone)).then_some(*node)
        })
    }
}

/// Tracks the open transient windows across parent layouts.
///
/// The hard part is CONTINUITY. The parent may rebuild its DOM sixty times a
/// second (a resize drag), and each rebuild produces a fresh `StyledDom` with
/// fresh node ids. A popup must not close and re-open on every one of those —
/// that is the flicker the screenshare fix (d386614cd) chased out of image
/// nodes, and it would be far worse on a window. So a window is matched to its
/// source node across rebuilds, and only a node that is genuinely gone (or
/// `open=false`) tears its window down.
#[derive(Debug, Default)]
pub struct TransientWindowManager {
    open: Vec<OpenTransientWindow>,
    /// Monotonic: a content `DomId` is never reused within a window's lifetime,
    /// so a stale reference to a closed popup cannot alias a new one.
    next_index: usize,
    /// Source nodes the USER dismissed (outside click, Escape) whose node may
    /// still say `open=true` — the app has not caught up yet, or does not
    /// care. Edge-triggered: such a node stays closed until its `open` goes
    /// false and true again. Without this a dismissed popup would reopen on
    /// the very next parent layout, which is the bug that makes "click
    /// outside to close" feel broken.
    dismissed: Vec<NodeId>,
    /// Surface handles of windows this manager closed on its own (the app
    /// set `open=false`, or the node unmounted), waiting for the backend to
    /// collect them with [`Self::take_closed_surfaces`] and tear the surfaces
    /// down. A dismissal hands its window straight back to the caller instead.
    closed_surfaces: Vec<OptionRefAny>,
    /// WHERE FOCUS WAS when each popup opened, so closing it can put focus
    /// back exactly there.
    ///
    /// Without this a popup was a one-way trip for the keyboard: you could
    /// Tab to a colour swatch and open its picker, but dismissing the picker
    /// left focus nowhere, so the next Tab restarted from the top of the
    /// document. Kept HERE, at the one seam every popup opens through, so no
    /// widget has to remember it (and none can forget).
    /// The bool is the opener's `:focus-visible` MODALITY, so a popup opened
    /// with Enter/Space hands the ring back too - not a bare, unringed focus.
    focus_before_open: Vec<(NodeId, azul_core::dom::DomNodeId, bool)>,
    /// A popup the ENGINE closed (Escape, an outside press, the popup
    /// dismissing itself) left this focus owed back to the parent.
    ///
    /// The explicit `set_transient_window_open(node, false)` route hands focus
    /// back at its own seam, but a DISMISSAL never reaches it - the widget only
    /// hears `Dismissed` and updates its own state - so an Escape used to leave
    /// focus (and the ring) nowhere (device report, 2026-09-01). Drained once,
    /// by the shell, on the next pass.
    pending_focus_restore: Option<(azul_core::dom::DomNodeId, bool)>,
    /// Nodes a callback opened with `set_transient_window_open(node, true)`.
    /// Held here, node-keyed, so a self-contained widget (the colour picker's
    /// swatch) can open its popup without the app threading an `open` flag
    /// through its state and layout callback. Cleared by
    /// `set_transient_window_open(node, false)` or by a user dismissal.
    forced_open: Vec<NodeId>,
    /// Bumped whenever the set of inline-docked nodes or their zones may
    /// have changed (a drop, a tear-off, a window opening or closing), never
    /// for a window that only moved with its anchor, nor for an inline window
    /// that opens as its config said (the pass before drew it so). The
    /// layout fast path compares it with the generation it last laid out:
    /// an identical DOM whose docking changed must still re-layout.
    dock_generation: u64,
    /// What the shell reports of its windows ([`Self::set_shell_presentation`]). The
    /// window's [`WindowPresentation`] is this, or a phone when its display is simulated.
    shell_presentation: WindowPresentation,
    /// What the shell reports of THIS window ([`Self::set_pushed_view`]): it is a view pushed over
    /// another window of the app, on a shell with one surface. Its app bar and the room that bar
    /// takes ([`crate::window::LayoutWindow::view_bar_height`]) follow from it.
    pushed_view: bool,
    /// The overlays the last root layout pass laid out, by node: what
    /// [`Self::overlays_changed`] compares the open set with, and
    /// [`Self::take_overlay_dirt`] diffs. Keyed by node, so a rebuild remaps it.
    laid_out_overlays: alloc::collections::BTreeMap<NodeId, OverlayBox>,
    /// The overlays that opened and have not been handed the keyboard yet: the focus moves into
    /// them once they are laid out ([`Self::take_pending_overlay_focus`]).
    pending_overlay_focus: Vec<NodeId>,
    /// The overlay the USER closed last (an outside press, Escape, its close box): where the focus
    /// that is still inside it, hidden now, is owed back to the opener from.
    dismissed_overlay: Option<NodeId>,
    /// The last frame of each surface, for a shell that has no screen to capture. They are in the
    /// order the app opened the windows ([`Self::set_surface_pictures`]).
    surface_pictures: Vec<crate::transient_surface::SurfacePicture>,
    /// The last [`Self::set_surface_pictures`] was offered more than it keeps. It said so.
    surface_pictures_cut: bool,
    /// One of the open surfaces still moves ([`Self::set_surfaces_move`]).
    surfaces_move: bool,
}

/// What changed between two parent layouts, so the backend knows which
/// surfaces to create, move, or destroy. Returned by
/// [`TransientWindowManager::reconcile`] and accumulated on the window until
/// the backend takes it — a layout call may run several passes (lifecycle
/// callbacks re-layout) before the backend looks.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct TransientDiff {
    /// Content dom ids whose window must be CREATED.
    pub opened: Vec<DomId>,
    /// Content dom ids whose window still exists but moved or resized.
    pub moved: Vec<DomId>,
    /// Content dom ids whose window must be DESTROYED.
    pub closed: Vec<DomId>,
    /// Nodes whose window was torn off (`true`) or docked (`false`) by the
    /// app's `torn` attribute during this reconcile, with the rect to report
    /// (the toplevel's, or the anchor's). The caller fires
    /// `TornOff` / `Docked` for them - the same events a user's drag fires.
    pub torn_changes: Vec<(NodeId, bool, LogicalRect)>,
}

impl TransientDiff {
    /// Nothing to do.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.opened.is_empty()
            && self.moved.is_empty()
            && self.closed.is_empty()
            && self.torn_changes.is_empty()
    }

    /// Fold a later pass's diff into this one.
    ///
    /// A window opened and then closed before the backend ever saw it cancels
    /// out entirely — creating a surface only to destroy it would flash. A
    /// move on a window that is about to be created or destroyed is noise.
    pub fn merge(&mut self, later: Self) {
        for dom in later.closed {
            if let Some(i) = self.opened.iter().position(|d| *d == dom) {
                self.opened.remove(i); // never existed as far as the backend knows
                self.moved.retain(|d| *d != dom);
                continue;
            }
            self.moved.retain(|d| *d != dom);
            if !self.closed.contains(&dom) {
                self.closed.push(dom);
            }
        }
        for dom in later.opened {
            // Content ids are never reused, so an id in `closed` cannot reopen.
            if !self.opened.contains(&dom) {
                self.opened.push(dom);
            }
        }
        for dom in later.moved {
            if !self.opened.contains(&dom) && !self.moved.contains(&dom) {
                self.moved.push(dom);
            }
        }
        self.torn_changes.extend(later.torn_changes);
    }
}

impl TransientWindowManager {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            open: Vec::new(),
            next_index: 0,
            dismissed: Vec::new(),
            closed_surfaces: Vec::new(),
            forced_open: Vec::new(),
            focus_before_open: Vec::new(),
            pending_focus_restore: None,
            dock_generation: 0,
            shell_presentation: WindowPresentation::Windows,
            pushed_view: false,
            laid_out_overlays: alloc::collections::BTreeMap::new(),
            pending_overlay_focus: Vec::new(),
            dismissed_overlay: None,
            surface_pictures: Vec::new(),
            surface_pictures_cut: false,
            surfaces_move: false,
        }
    }

    /// The shell says how it presents windows (see [`WindowPresentation`]): a phone's shell
    /// says [`WindowPresentation::OneSurface`] where it makes the window, like it writes the
    /// safe-area insets. Never changes for the life of a window.
    pub const fn set_shell_presentation(&mut self, presentation: WindowPresentation) {
        self.shell_presentation = presentation;
    }

    /// What the shell reported ([`Self::set_shell_presentation`]); the window's effective
    /// answer is `LayoutWindow::effective_presentation`.
    #[must_use]
    pub const fn shell_presentation(&self) -> WindowPresentation {
        self.shell_presentation
    }

    /// The shell says this window is a view pushed over another window of the app
    /// ([`WindowPresentation::OneSurface`] shells: a second window of the app is a full-screen
    /// view with back navigation). Written where the shell makes the view's window; a view that
    /// is popped is dropped with its window, so it never goes back to `false`.
    pub const fn set_pushed_view(&mut self, pushed: bool) {
        self.pushed_view = pushed;
    }

    /// What the shell reported ([`Self::set_pushed_view`]).
    #[must_use]
    pub const fn is_pushed_view(&self) -> bool {
        self.pushed_view
    }

    /// Every currently open window.
    #[must_use]
    pub fn open_windows(&self) -> &[OpenTransientWindow] {
        &self.open
    }

    /// The shell gives the pixels each open surface showed in its last frame
    /// ([`crate::transient_surface`]), in the order the app opened the windows. A screenshot of this
    /// window paints them over the page. They replace the ones given before. A window keeps the first
    /// [`crate::transient_surface::MAX_SURFACE_PICTURES`] of them and says so once.
    pub fn set_surface_pictures(
        &mut self,
        mut pictures: Vec<crate::transient_surface::SurfacePicture>,
    ) {
        use crate::transient_surface::{say_surfaces_were_cut, MAX_SURFACE_PICTURES};
        let cut = pictures.len() > MAX_SURFACE_PICTURES;
        if cut && !self.surface_pictures_cut {
            say_surfaces_were_cut(MAX_SURFACE_PICTURES, pictures.len());
        }
        self.surface_pictures_cut = cut;
        pictures.truncate(MAX_SURFACE_PICTURES);
        self.surface_pictures = pictures;
    }

    /// The shell says whether an animation of an open surface has not ended: such a window has a
    /// `LayoutWindow` of its own, and this one is not at rest before it is.
    pub const fn set_surfaces_move(&mut self, moves: bool) {
        self.surfaces_move = moves;
    }

    /// What the shell said last ([`Self::set_surfaces_move`]).
    #[must_use]
    pub const fn surfaces_move(&self) -> bool {
        self.surfaces_move
    }

    /// What the shell gave last ([`Self::set_surface_pictures`]).
    #[must_use]
    pub fn surface_pictures(&self) -> &[crate::transient_surface::SurfacePicture] {
        &self.surface_pictures
    }

    /// The pictures of the surfaces that are still open. A window that closed since the shell gave its
    /// picture is not in a screenshot.
    pub fn shown_surface_pictures(
        &self,
    ) -> impl Iterator<Item = &crate::transient_surface::SurfacePicture> + '_ {
        self.surface_pictures
            .iter()
            .filter(|picture| self.open.iter().any(|w| w.content_dom == picture.owner))
    }

    /// The open window whose content is laid out under `dom`, if any.
    #[must_use]
    pub fn get(&self, dom: DomId) -> Option<&OpenTransientWindow> {
        self.open.iter().find(|w| w.content_dom == dom)
    }

    /// Mutable access, for the backend to attach its surface handle.
    #[must_use]
    pub fn get_mut(&mut self, dom: DomId) -> Option<&mut OpenTransientWindow> {
        self.open.iter_mut().find(|w| w.content_dom == dom)
    }

    /// The USER closed the popup hanging off `source_node` (outside click,
    /// Escape). Closes it now and remembers the node as dismissed, so the
    /// node's still-`open` attribute does not reopen it on the next pass —
    /// only an `open` that goes false and true again can. Returns the window
    /// that was closed, so the caller can drop its surface and its layout
    /// result and tell the app.
    pub fn dismiss(&mut self, source_node: NodeId) -> Option<OpenTransientWindow> {
        // The user closed it: a callback's "keep open" is over too.
        self.forced_open.retain(|n| *n != source_node);
        // A dismissal is a close like any other: it owes focus back to
        // whatever opened the popup. Taken HERE so all three dismissal routes
        // (Escape in the parent, an outside press, the popup dismissing
        // itself) inherit it without each having to remember.
        if let Some(restore) = self.take_focus_before_open(source_node) {
            self.pending_focus_restore = Some(restore);
        }
        if !self.dismissed.contains(&source_node) {
            self.dismissed.push(source_node);
        }
        let i = self
            .open
            .iter()
            .position(|w| w.source_node == source_node)?;
        self.dock_generation += 1;
        // An overlay the focus was inside of: the focus it hid is owed back to the opener.
        if self.open[i].overlay.is_some() {
            self.dismissed_overlay = Some(source_node);
        }
        self.pending_overlay_focus.retain(|n| *n != source_node);
        Some(self.open.remove(i))
    }

    /// The overlays opened since the keyboard was last handed to one, oldest first, each
    /// once: what [`crate::window::LayoutWindow::overlay_autofocus_target`] takes.
    pub fn take_pending_overlay_focus(&mut self) -> Vec<NodeId> {
        core::mem::take(&mut self.pending_overlay_focus)
    }

    /// Gives back an overlay [`Self::take_pending_overlay_focus`] took that was not laid out
    /// yet: it is tried again after the next pass.
    pub fn keep_pending_overlay_focus(&mut self, node: NodeId) {
        if !self.pending_overlay_focus.contains(&node) {
            self.pending_overlay_focus.push(node);
        }
    }

    /// The overlay the user closed since this was last asked, once: the focus that sits inside it
    /// still is not "moved away by the user" - it is lost with the overlay, and goes back to the
    /// control that opened it.
    pub const fn take_dismissed_overlay(&mut self) -> Option<NodeId> {
        self.dismissed_overlay.take()
    }

    /// Source nodes currently held closed by a user dismissal.
    #[must_use]
    pub fn dismissed_nodes(&self) -> &[NodeId] {
        &self.dismissed
    }

    /// Surfaces of windows closed since the backend last asked. Each comes
    /// out exactly once.
    pub fn take_closed_surfaces(&mut self) -> Vec<OptionRefAny> {
        core::mem::take(&mut self.closed_surfaces)
    }

    /// A callback asked for `node`'s popup to be open (or closed) regardless
    /// of its `open` attribute. Opening also lifts an earlier user dismissal —
    /// the user clicked the swatch again, which is the re-arm. Takes effect
    /// on the next reconcile. Returns whether anything changed.
    ///
    /// Closing wins over the attribute the way a user dismissal does: a
    /// window that is open (through its attribute or a callback) is held
    /// closed until its attribute goes false and true again. Without that, a
    /// popup the app opened through its attribute could not be closed from a
    /// callback at all - `forced_open` was the only thing this cleared.
    pub fn set_forced_open(&mut self, node: NodeId, open: bool) -> bool {
        let was = self.forced_open.contains(&node);
        if open {
            self.dismissed.retain(|n| *n != node);
            if !was {
                self.forced_open.push(node);
            }
            !was
        } else {
            self.forced_open.retain(|n| *n != node);
            let is_open = self.open.iter().any(|w| w.source_node == node);
            if is_open && !self.dismissed.contains(&node) {
                self.dismissed.push(node);
            }
            was || is_open
        }
    }

    /// Remember where focus was as `node`'s popup opens. Overwrites any
    /// earlier record for the same node: the latest opening is the one whose
    /// focus we owe the user back.
    /// `visible` is the opener's `:focus-visible` state, handed back on close.
    pub fn remember_focus_before_open(
        &mut self,
        node: NodeId,
        focused: azul_core::dom::DomNodeId,
        visible: bool,
    ) {
        self.focus_before_open.retain(|(n, _, _)| *n != node);
        self.focus_before_open.push((node, focused, visible));
    }

    /// Record `focused` (with its `:focus-visible` modality) as the focus to
    /// hand back for every window `diff` just OPENED that no seam recorded
    /// one for.
    ///
    /// The `open` ATTRIBUTE is the documented way to open a popup ("the app
    /// never touches a window, it toggles `open`") and it reaches no callback
    /// seam, so only `set_transient_window_open` used to record anything: an
    /// attribute-opened popup owed nobody their focus, and Escape left it
    /// nowhere. Called right after [`Self::reconcile`], while the focus the
    /// user had when the popup appeared is still the focus.
    pub fn remember_focus_for_opened(
        &mut self,
        diff: &TransientDiff,
        focused: Option<(azul_core::dom::DomNodeId, bool)>,
    ) {
        let Some((focused, visible)) = focused else {
            return;
        };
        for dom in &diff.opened {
            // A torn-off toplevel is no popup of its invoker: nothing is
            // owed back when it closes (see `recreate`).
            let Some(node) = self
                .get(*dom)
                .filter(|w| w.torn.is_none())
                .map(|w| w.source_node)
            else {
                continue;
            };
            if self.focus_before_open.iter().any(|(n, _, _)| *n == node) {
                continue;
            }
            self.focus_before_open.push((node, focused, visible));
        }
    }

    /// Take back the focus recorded for `node` (one-shot, so a second close
    /// cannot steal focus from wherever the user has since moved it), together
    /// with whether it was INDICATED when the popup opened.
    pub fn take_focus_before_open(
        &mut self,
        node: NodeId,
    ) -> Option<(azul_core::dom::DomNodeId, bool)> {
        let i = self
            .focus_before_open
            .iter()
            .position(|(n, _, _)| *n == node)?;
        let (_, focused, visible) = self.focus_before_open.remove(i);
        Some((focused, visible))
    }

    /// Focus a dismissal owes back to the parent, if any. One-shot.
    pub const fn take_pending_focus_restore(
        &mut self,
    ) -> Option<(azul_core::dom::DomNodeId, bool)> {
        self.pending_focus_restore.take()
    }

    /// Nodes currently held open by a callback.
    #[must_use]
    pub fn forced_open_nodes(&self) -> &[NodeId] {
        &self.forced_open
    }

    /// Is `dom` one of ours? Lets a dispatcher route a click on a popup surface
    /// to the right content without the backend knowing about content ids.
    #[must_use]
    pub fn is_transient_dom(&self, dom: DomId) -> bool {
        self.get(dom).is_some()
    }

    /// Bring the open set in line with what the parent's latest layout says, for a window
    /// that opens real windows ([`ReconcileEnv::default`]: [`WindowPresentation::Windows`]).
    ///
    /// `wanted` is what [`collect_open_transient_windows`] found this pass.
    /// `content_size_of` lays out a window's content and reports its extent;
    /// it is a closure because layout needs the whole `LayoutWindow` and this
    /// struct must not borrow it.
    ///
    /// Matching is by `source_node`. That is exactly right for a rebuild that
    /// preserved structure and exactly wrong for one that reordered siblings —
    /// which is the same trade the reconciler already makes for every other
    /// per-node state (datasets, images), so a transient window is no more and
    /// no less stable than the node it hangs off.
    pub fn reconcile(
        &mut self,
        wanted: &[TransientPlacement],
        content_size_of: impl FnMut(DomId, &TransientPlacement) -> Option<LogicalSize>,
    ) -> TransientDiff {
        self.reconcile_in(wanted, &ReconcileEnv::default(), content_size_of)
    }

    /// [`Self::reconcile`] for a window in `env`: on a [`WindowPresentation::OneSurface`]
    /// window every popup (`dock="popup"`, the default) is presented as an OVERLAY inside
    /// the window - it gets an [`OverlayBox`] instead of a surface, is never torn off, and
    /// is placed within `env.bounds` by the one placement rule. A window already open that
    /// is shown the other way now (the presentation changed under it: a desktop window put
    /// on a phone preset) changes KIND like a popup that is torn off: the shell's surface
    /// goes, or one is made.
    pub fn reconcile_in(
        &mut self,
        wanted: &[TransientPlacement],
        env: &ReconcileEnv,
        mut content_size_of: impl FnMut(DomId, &TransientPlacement) -> Option<LogicalSize>,
    ) -> TransientDiff {
        let mut diff = TransientDiff::default();
        // The structure the layout tree builder reads: which windows are open and which of them
        // are grafted inline where. Overlays are not in it (`layout_structure`): they are shown
        // where they are, they move nothing in the tree.
        let docks_before = self.layout_structure();

        // 0. A dismissed node is re-armed the moment the app stops asking for it (`open=false`);
        //    while it still asks, the dismissal wins.
        self.dismissed
            .retain(|n| wanted.iter().any(|p| p.node == *n));
        let wanted: Vec<TransientPlacement> = wanted
            .iter()
            .filter(|p| !self.dismissed.contains(&p.node))
            .copied()
            .collect();

        // 1. Close anything no longer wanted.
        let still_wanted = |w: &OpenTransientWindow| wanted.iter().any(|p| p.node == w.source_node);
        let (keep, close): (Vec<_>, Vec<_>) = core::mem::take(&mut self.open)
            .into_iter()
            .partition(still_wanted);
        for w in close {
            diff.closed.push(w.content_dom);
            self.closed_surfaces.push(w.surface);
        }
        self.open = keep;

        // 2. Update or open each wanted window.
        for p in &wanted {
            // Shown inside the window? Only a popup is: inline content already is, and the
            // window the app tore off has none to be in.
            let overlay_wanted = env.presentation.is_one_surface() && p.dock == TransientDock::Popup;
            if let Some(i) = self.open.iter().position(|w| w.source_node == p.node) {
                // Presented the other way than it was: a window becomes an overlay (its surface
                // goes) or an overlay becomes a window (one is made). A torn-off toplevel is a
                // window of its own and stays one until the presentation says otherwise.
                if self.open[i].overlay.is_some() != overlay_wanted && !self.open[i].is_inline() {
                    let (old, new) = self.recreate(i);
                    diff.closed.push(old);
                    diff.opened.push(new);
                    self.open[i].overlay = None;
                    self.open[i].torn = None;
                    self.open[i].attr_torn = p.torn;
                    // The window's focus bookkeeping moves with it: an overlay owes the invoker its
                    // focus back like a popup does.
                }
                let existing = &mut self.open[i];
                let moved = existing.placement != *p;
                existing.placement = *p;
                // A popup follows its content's measure. A torn-off toplevel
                // keeps the size it was torn off at (its content reflows
                // inside; a `width: 100%` panel measures to nothing on its
                // own), and an inline panel is sized by its zone's layout. The
                // overlay that covers the window is the window's size.
                let covers = overlay_wanted
                    && matches!(p.anchor, TransientAnchor::Viewport | TransientAnchor::Dialog);
                let remeasure = existing.torn.is_none() && !existing.is_inline() && !covers;
                if covers {
                    if existing.content_size != env.window {
                        existing.content_size = env.window;
                        diff.moved.push(existing.content_dom);
                    }
                } else if let Some(sz) = if remeasure {
                    content_size_of(existing.content_dom, p)
                } else {
                    None
                } {
                    if moved || sz != existing.content_size {
                        existing.content_size = sz;
                        diff.moved.push(existing.content_dom);
                    }
                } else if moved {
                    diff.moved.push(existing.content_dom);
                }
                // Where an overlay is: placed anew every pass (the anchor moves with the page, the
                // keyboard comes and goes), a change is a move the layout must see.
                let overlay = overlay_wanted.then(|| overlay_box_for(p, existing.content_size, env));
                if overlay != existing.overlay {
                    existing.overlay = overlay;
                    if !diff.moved.contains(&existing.content_dom)
                        && !diff.opened.contains(&existing.content_dom)
                    {
                        diff.moved.push(existing.content_dom);
                    }
                }
                // The app flipped `torn`: follow it. Unchanged, the user's
                // own drags stand. (An overlay is never torn off.)
                if p.torn != existing.attr_torn {
                    existing.attr_torn = p.torn;
                    let want = p.torn && p.tearoff != TransientTearoff::None && !overlay_wanted;
                    if want != existing.torn.is_some() {
                        let origin = p.resolve(existing.content_size, None);
                        existing.torn = want.then_some(origin);
                        let bounds = if want {
                            LogicalRect::new(origin, existing.content_size)
                        } else {
                            p.anchor_rect
                        };
                        let (old, new) = self.recreate(i);
                        diff.closed.push(old);
                        diff.opened.push(new);
                        diff.torn_changes.push((p.node, want, bounds));
                    }
                }
                continue;
            }

            let content_dom = transient_dom_id(self.next_index);
            self.next_index += 1;
            let covers = overlay_wanted
                && matches!(p.anchor, TransientAnchor::Viewport | TransientAnchor::Dialog);
            let content_size = if covers {
                env.window
            } else {
                let Some(measured) = content_size_of(content_dom, p) else {
                    continue; // content could not be laid out; do not open onto nothing
                };
                measured
            };
            let torn = (p.torn && p.tearoff != TransientTearoff::None && !overlay_wanted)
                .then(|| p.resolve(content_size, None));
            if torn.is_some() {
                // Opened as a toplevel of its own: it owes nobody focus (see
                // `recreate`), whatever the callback seam recorded.
                let _ = self.take_focus_before_open(p.node);
            }
            self.open.push(OpenTransientWindow {
                source_node: p.node,
                content_dom,
                placement: *p,
                content_size,
                surface: OptionRefAny::None,
                torn,
                anchor_override: None,
                attr_torn: p.torn,
                overlay: overlay_wanted.then(|| overlay_box_for(p, content_size, env)),
            });
            if overlay_wanted {
                self.pending_overlay_focus.push(p.node);
            }
            diff.opened.push(content_dom);
        }

        // Only what the layout tree builder reads counts: which windows are
        // open and which of them are grafted inline where. A window that
        // merely moved followed its anchor, which the parent's layout has
        // just placed - another pass would lay the page out again, cold.
        let docks_after = self.layout_structure();
        // A window the manager had not met was drawn by its config alone by the
        // pass this reconcile follows (`TransientDocks::is_inline`: "inline on
        // its very first frame instead of one frame late"). Opening it as the
        // inline window its config said it is changes nothing that pass read:
        // the layout already has it grafted where the registry puts it. (An app
        // whose first DOM holds an opened inline panel laid itself out twice
        // before its first frame, the second time cold.) Not for a window the
        // config did not open or inline (a callback's `set_transient_window_open`
        // opened it, or the app's `torn` attribute says it is not inline): that
        // pass drew it as nothing or elsewhere.
        let mut docks_before = docks_before;
        for p in &wanted {
            let drawn_by_config = p.dock == TransientDock::Inline
                && !p.torn
                && !self.forced_open.contains(&p.node);
            if !drawn_by_config || docks_before.known.contains(&p.node) {
                continue;
            }
            if let Some(zone) = docks_after.inline.get(&p.node) {
                docks_before.known.insert(p.node);
                docks_before.inline.insert(p.node, *zone);
            }
        }
        if docks_after != docks_before {
            self.dock_generation += 1;
        }
        diff
    }

    /// The window at `i` changes KIND (popup <-> toplevel): its surface must
    /// be destroyed and a new one created. Gives it a fresh content id - ids
    /// are never reused, so the backend sees an ordinary close + open - and
    /// hands the old surface to `closed_surfaces`. Returns `(old, new)`.
    fn recreate(&mut self, i: usize) -> (DomId, DomId) {
        let w = &mut self.open[i];
        let old = w.content_dom;
        let new = transient_dom_id(self.next_index);
        self.next_index += 1;
        w.content_dom = new;
        let surface = core::mem::replace(&mut w.surface, OptionRefAny::None);
        let (node, torn) = (w.source_node, w.torn.is_some());
        self.closed_surfaces.push(surface);
        // Torn off, it is a window of its own the user clicks into (open
        // question 4 of the focus report): no longer its invoker's popup, so
        // closing it must not pull focus back from wherever the user went.
        if torn {
            let _ = self.take_focus_before_open(node);
        }
        (old, new)
    }

    /// The size the window at `source_node` has on screen right now - set
    /// by the engine from an INLINE panel's laid-out box before it is torn
    /// off, so the toplevel opens at that size instead of a shrink-to-fit
    /// measure that means nothing for a `width: 100%` panel.
    pub fn set_content_size(&mut self, source_node: NodeId, size: LogicalSize) {
        if let Some(w) = self.open.iter_mut().find(|w| w.source_node == source_node) {
            w.content_size = size;
        }
    }

    /// The docking state for the next layout pass (see [`TransientDocks`]).
    #[must_use]
    pub fn layout_docks(&self) -> TransientDocks {
        let mut docks = TransientDocks::default();
        for w in &self.open {
            if let Some(overlay) = w.overlay {
                // Shown over the page where it is: not docked, not moved in the tree.
                docks.overlay.insert(w.source_node, overlay);
                continue;
            }
            docks.known.insert(w.source_node);
            if w.is_inline() {
                docks.inline.insert(w.source_node, w.anchor_override);
            }
        }
        docks
    }

    /// [`Self::layout_docks`] without the overlays: the docking STRUCTURE, what a change of
    /// asks for a cold layout of the root. An overlay opening, closing or moving is a change
    /// of what is shown, not of how the tree is built ([`Self::overlays_changed`]).
    #[must_use]
    pub fn layout_structure(&self) -> TransientDocks {
        let mut docks = self.layout_docks();
        docks.overlay.clear();
        docks
    }

    /// The overlays of the open windows, by node: what the next layout pass lays out.
    #[must_use]
    pub fn overlay_boxes(&self) -> alloc::collections::BTreeMap<NodeId, OverlayBox> {
        self.open
            .iter()
            .filter_map(|w| w.overlay.map(|overlay| (w.source_node, overlay)))
            .collect()
    }

    /// Do the open overlays differ from the ones the last layout pass of the root laid out
    /// (one opened, closed or moved)? Then the retained layout of the root is stale, though
    /// the DOM and the docking are the same: the shell asks for a pass that keeps the cache.
    #[must_use]
    pub fn overlays_changed(&self) -> bool {
        self.overlay_boxes() != self.laid_out_overlays
    }

    /// The root layout pass is about to lay the overlays out: takes them as what it lays out,
    /// and returns the nodes whose box differs from the pass before (opened, moved, closed),
    /// which the pass rebuilds fresh.
    pub fn take_overlay_dirt(&mut self) -> Vec<NodeId> {
        let now = self.overlay_boxes();
        let mut dirt = Vec::new();
        for (node, overlay) in &now {
            if self.laid_out_overlays.get(node) != Some(overlay) {
                dirt.push(*node);
            }
        }
        for node in self.laid_out_overlays.keys() {
            if !now.contains_key(node) {
                dirt.push(*node);
            }
        }
        self.laid_out_overlays = now;
        dirt
    }

    /// See the `dock_generation` field.
    #[must_use]
    pub const fn dock_generation(&self) -> u64 {
        self.dock_generation
    }

    /// `(transient node, zone node)` for every window docked onto a drop
    /// zone - what [`collect_open_transient_windows`] anchors them by.
    #[must_use]
    pub fn anchor_overrides(&self) -> Vec<(NodeId, NodeId)> {
        self.open
            .iter()
            .filter_map(|w| w.anchor_override.map(|z| (w.source_node, z)))
            .collect()
    }

    /// The user's drag of the window at `source_node` ended as `drop`. Applies
    /// it: tears the window off (a popup becomes a toplevel at the drop
    /// origin; an already-torn window just moves), docks it back, or docks
    /// it onto a zone. Returns the diff to accumulate and whether the
    /// window's torn-ness CHANGED (the lifecycle event the caller fires);
    /// `None` if no such window is open or it is not tear-off capable.
    pub fn apply_drop(
        &mut self,
        source_node: NodeId,
        drop: TearDrop,
    ) -> Option<(TransientDiff, bool)> {
        let i = self
            .open
            .iter()
            .position(|w| w.source_node == source_node)?;
        if self.open[i].placement.tearoff == TransientTearoff::None {
            return None;
        }
        let mut diff = TransientDiff::default();
        self.dock_generation += 1;
        let was_torn = self.open[i].torn.is_some();
        match drop {
            TearDrop::TearOff(origin) => {
                self.open[i].torn = Some(origin);
            }
            TearDrop::Dock => {
                self.open[i].torn = None;
            }
            TearDrop::DockOnto(zone) => {
                self.open[i].torn = None;
                self.open[i].anchor_override = Some(zone);
            }
        }
        // Same kind (a torn window moved, a docked one released back on an
        // anchor): the surface is kept; a changed anchor re-places it on the
        // next reconcile.
        let changed = was_torn != self.open[i].torn.is_some();
        if changed {
            let (old, new) = self.recreate(i);
            diff.closed.push(old);
            diff.opened.push(new);
        }
        Some((diff, changed))
    }

    /// A callback's `set_transient_window_torn(node, torn)`: the same as the
    /// app flipping the `torn` attribute, without waiting for a layout.
    pub fn set_torn(&mut self, source_node: NodeId, torn: bool) -> Option<(TransientDiff, bool)> {
        let w = self.open.iter().find(|w| w.source_node == source_node)?;
        let drop = if torn {
            TearDrop::TearOff(
                w.torn
                    .unwrap_or_else(|| w.placement.resolve(w.content_size, None)),
            )
        } else {
            TearDrop::Dock
        };
        self.apply_drop(source_node, drop)
    }

    /// Close everything — the parent window is going away.
    pub fn close_all(&mut self) -> Vec<DomId> {
        self.dock_generation += 1;
        core::mem::take(&mut self.open)
            .into_iter()
            .map(|w| {
                self.closed_surfaces.push(w.surface);
                w.content_dom
            })
            .collect()
    }
}

/// A popup is keyed by the node it hangs off, and node ids are arena indices
/// that shift when the parent rebuilds. Without this the popup would point at
/// a live but WRONG node after any rebuild that inserted or removed a sibling
/// above it — and `LayoutWindow`'s remap destructure refuses to compile until
/// every node-keyed manager is listed, which is how this impl came to exist.
///
/// A source node that is UNMOUNTED by the rebuild drops its window: the thing
/// it was anchored to is gone, so there is nothing for the popup to belong to.
// `managers` (the trait's home) is `text_layout`-gated; without it there is no
// remap machinery to implement against (e.g. the no-default-features ICU build).
#[cfg(feature = "text_layout")]
impl crate::managers::NodeIdRemap for TransientWindowManager {
    fn remap_node_ids(&mut self, dom: DomId, map: &crate::managers::NodeIdMap) {
        if dom != DomId::ROOT_ID {
            return; // transient windows hang off the parent (root) dom only
        }
        let mut unmounted = Vec::new();
        self.open.retain_mut(|w| {
            if let Some(new_id) = map.resolve(w.source_node) {
                w.source_node = new_id;
                w.placement.node = new_id;
                // A zone that unmounted is no anchor; back to the parent.
                w.anchor_override = w.anchor_override.and_then(|z| map.resolve(z));
                true
            } else {
                unmounted.push(core::mem::replace(&mut w.surface, OptionRefAny::None));
                false
            }
        });
        self.closed_surfaces.extend(unmounted);
        // A dismissal follows its node too; an unmounted node's is moot.
        self.dismissed = self
            .dismissed
            .iter()
            .filter_map(|n| map.resolve(*n))
            .collect();
        self.forced_open = self
            .forced_open
            .iter()
            .filter_map(|n| map.resolve(*n))
            .collect();
        self.pending_overlay_focus = self
            .pending_overlay_focus
            .iter()
            .filter_map(|n| map.resolve(*n))
            .collect();
        self.dismissed_overlay = self.dismissed_overlay.and_then(|n| map.resolve(n));
        // What the last pass laid out follows its nodes too: an overlay whose node
        // unmounted is gone, one that shifted is the same overlay at the same box.
        self.laid_out_overlays = core::mem::take(&mut self.laid_out_overlays)
            .into_iter()
            .filter_map(|(node, overlay)| Some((map.resolve(node)?, overlay)))
            .collect();
        // Focus owed back follows its nodes too - both the popup that
        // remembered it and the node the focus goes to (which lives in this
        // same root dom).
        let remap_target = |t: &azul_core::dom::DomNodeId| {
            if t.dom != DomId::ROOT_ID {
                return Some(*t);
            }
            let old = t.node.into_crate_internal()?;
            let new = map.resolve(old)?;
            Some(azul_core::dom::DomNodeId {
                dom: t.dom,
                node: azul_core::styled_dom::NodeHierarchyItemId::from_crate_internal(Some(new)),
            })
        };
        self.focus_before_open = self
            .focus_before_open
            .iter()
            .filter_map(|(n, t, v)| Some((map.resolve(*n)?, remap_target(t)?, *v)))
            .collect();
        self.pending_focus_restore = self
            .pending_focus_restore
            .and_then(|(t, v)| Some((remap_target(&t)?, v)));
    }
}

#[cfg(test)]
mod manager_tests {
    use azul_core::geom::LogicalPosition;

    use super::*;

    fn placement(node: usize, x: f32) -> TransientPlacement {
        TransientPlacement {
            node: NodeId::new(node),
            anchor_rect: LogicalRect::new(
                LogicalPosition::new(x, 0.0),
                LogicalSize::new(10.0, 10.0),
            ),
            anchor: TransientAnchor::Bottom,
            dismiss: TransientDismiss::Outside,
            size: OptionLogicalSize::None,
            tearoff: TransientTearoff::None,
            torn: false,
            material: azul_core::window::WindowBackgroundMaterial::Opaque,
            dock: TransientDock::Popup,
        }
    }
    pub(super) fn sized(_: DomId, _: &TransientPlacement) -> Option<LogicalSize> {
        Some(LogicalSize::new(100.0, 50.0))
    }

    /// THE property this exists for: a window that is still wanted after a
    /// parent rebuild keeps its content dom — it is not closed and re-opened.
    #[test]
    fn a_still_open_window_survives_a_rebuild_without_reopening() {
        let mut m = TransientWindowManager::new();
        let d1 = m.reconcile(&[placement(4, 0.0)], sized);
        assert_eq!(d1.opened.len(), 1);
        let id = d1.opened[0];

        // Same node, same place: nothing happens.
        let d2 = m.reconcile(&[placement(4, 0.0)], sized);
        assert_eq!(
            d2,
            TransientDiff::default(),
            "nothing changed, nothing to do"
        );
        assert_eq!(m.get(id).map(|w| w.source_node), Some(NodeId::new(4)));

        // Same node, anchor moved (the parent was resized): MOVED, not re-opened.
        let d3 = m.reconcile(&[placement(4, 50.0)], sized);
        assert_eq!(d3.moved, vec![id]);
        assert!(d3.opened.is_empty() && d3.closed.is_empty());
    }

    /// A popup or an inline panel whose anchor moved - a section above it
    /// opened - docks exactly as before. The parent's layout tree does not
    /// change, so the parent must not be asked for another pass: that pass
    /// lays the whole page out again from a cold cache.
    #[test]
    fn a_window_that_only_moved_leaves_the_docking_alone() {
        let inline = |x: f32| TransientPlacement {
            dock: TransientDock::Inline,
            ..placement(7, x)
        };
        let mut m = TransientWindowManager::new();
        m.reconcile(&[placement(4, 0.0), inline(0.0)], sized);
        let docked = m.dock_generation();

        let d = m.reconcile(&[placement(4, 0.0), inline(0.0)], sized);
        assert_eq!(d, TransientDiff::default(), "premise: nothing changed");
        let d = m.reconcile(&[placement(4, 50.0), inline(80.0)], sized);
        assert_eq!(d.moved.len(), 2, "premise: both windows moved");

        assert_eq!(m.dock_generation(), docked);
    }

    /// What does change the docking still asks for a pass: a window that
    /// opens, one that closes, and an open window that turns inline.
    #[test]
    fn opening_closing_or_inlining_a_window_changes_the_docking() {
        let mut m = TransientWindowManager::new();
        let start = m.dock_generation();
        m.reconcile(&[placement(4, 0.0)], sized);
        let opened = m.dock_generation();
        assert_ne!(opened, start, "an opened window");

        let inline = TransientPlacement {
            dock: TransientDock::Inline,
            ..placement(4, 0.0)
        };
        m.reconcile(&[inline], sized);
        let inlined = m.dock_generation();
        assert_ne!(inlined, opened, "a window that turned inline");

        m.reconcile(&[], sized);
        assert_ne!(m.dock_generation(), inlined, "a closed window");
    }

    /// A node that stops being open closes its window, and a new open node
    /// gets a FRESH id — never a recycled one.
    #[test]
    fn closing_and_reopening_never_reuses_an_id() {
        let mut m = TransientWindowManager::new();
        let first = m.reconcile(&[placement(4, 0.0)], sized).opened[0];
        let d = m.reconcile(&[], sized);
        assert_eq!(d.closed, vec![first]);
        assert!(m.open_windows().is_empty());

        let second = m.reconcile(&[placement(4, 0.0)], sized).opened[0];
        assert_ne!(
            first, second,
            "a stale handle to the old popup must not alias the new one"
        );
    }

    /// Content that cannot be laid out does not open a window.
    #[test]
    fn unlayoutable_content_does_not_open() {
        let mut m = TransientWindowManager::new();
        let d = m.reconcile(&[placement(4, 0.0)], |_, _| None);
        assert!(d.opened.is_empty());
        assert!(m.open_windows().is_empty());
    }

    pub(super) fn tearable(node: usize) -> TransientPlacement {
        TransientPlacement {
            tearoff: TransientTearoff::Free,
            ..placement(node, 0.0)
        }
    }

    #[test]
    fn a_drop_off_the_anchor_tears_off_with_a_fresh_id_and_back_on_it_docks() {
        let mut m = TransientWindowManager::new();
        let d = m.reconcile(&[tearable(4)], sized);
        let popup = d.opened[0];
        assert!(m.get(popup).unwrap().torn.is_none());

        // Off the anchor: a toplevel at the drop origin, under a NEW id (the
        // backend sees close + open, never a popup that changes shape).
        let (d, changed) = m
            .apply_drop(
                NodeId::new(4),
                TearDrop::TearOff(LogicalPosition::new(300.0, 40.0)),
            )
            .unwrap();
        assert!(changed);
        assert_eq!(d.closed, vec![popup]);
        assert_eq!(d.opened.len(), 1);
        let top = d.opened[0];
        assert_ne!(top, popup);
        assert!(m.get(popup).is_none(), "the old id is gone");
        assert_eq!(
            m.get(top).unwrap().torn,
            Some(LogicalPosition::new(300.0, 40.0))
        );
        assert_eq!(
            m.take_closed_surfaces().len(),
            1,
            "the popup's surface is handed back"
        );

        // A torn window dropped elsewhere just moves: same id, no diff.
        let (d, changed) = m
            .apply_drop(
                NodeId::new(4),
                TearDrop::TearOff(LogicalPosition::new(10.0, 10.0)),
            )
            .unwrap();
        assert!(!changed);
        assert!(d.is_empty());
        assert_eq!(
            m.get(top).unwrap().torn,
            Some(LogicalPosition::new(10.0, 10.0))
        );

        // Back over the anchor: a popup again, again under a fresh id.
        let (d, changed) = m.apply_drop(NodeId::new(4), TearDrop::Dock).unwrap();
        assert!(changed);
        assert_eq!(d.closed, vec![top]);
        let popup2 = d.opened[0];
        assert!(popup2 != top && popup2 != popup);
        assert!(m.get(popup2).unwrap().torn.is_none());

        // A rebuild keeps it: still one window, still the same id.
        let d = m.reconcile(&[tearable(4)], sized);
        assert!(d.is_empty());
        assert_eq!(m.open_windows().len(), 1);
        assert_eq!(m.open_windows()[0].content_dom, popup2);
    }

    /// `set_transient_window_open(node, false)` is documented to close the
    /// popup "regardless of its `open` attribute". A popup the app opened
    /// through its attribute must close when a callback closes it, and stay
    /// closed until the attribute goes false and true again - the same edge
    /// a user dismissal re-arms on.
    #[test]
    fn closing_through_the_api_wins_over_an_open_attribute() {
        let mut m = TransientWindowManager::new();
        let opened = m.reconcile(&[placement(4, 0.0)], sized);
        assert_eq!(opened.opened.len(), 1, "premise: the attribute opens it");

        assert!(
            m.set_forced_open(NodeId::new(4), false),
            "closing an open window is a change"
        );
        let d = m.reconcile(&[placement(4, 0.0)], sized);
        assert_eq!(
            d.closed, opened.opened,
            "the API close wins over the open attribute"
        );
        assert!(m.open_windows().is_empty());

        // The attribute going false re-arms the node; true opens it again.
        let _ = m.reconcile(&[], sized);
        let d = m.reconcile(&[placement(4, 0.0)], sized);
        assert_eq!(d.opened.len(), 1, "false then true opens it again");
    }

    #[test]
    fn a_window_without_tearoff_ignores_drops() {
        let mut m = TransientWindowManager::new();
        m.reconcile(&[placement(4, 0.0)], sized);
        assert!(m
            .apply_drop(NodeId::new(4), TearDrop::TearOff(LogicalPosition::zero()))
            .is_none());
        assert!(m.open_windows()[0].torn.is_none());
    }

    #[test]
    fn the_torn_attribute_is_followed_on_change_and_the_users_drag_stands_otherwise() {
        let mut m = TransientWindowManager::new();
        let torn_attr = |torn: bool| TransientPlacement {
            torn,
            ..tearable(4)
        };

        // Opens torn when the app says so, at the anchor position.
        let d = m.reconcile(&[torn_attr(true)], sized);
        let first = d.opened[0];
        let w = m.get(first).unwrap();
        assert_eq!(w.torn, Some(w.placement.resolve(w.content_size, None)));

        // The attribute stays true while the user docks it: the dock stands.
        let (_, changed) = m.apply_drop(NodeId::new(4), TearDrop::Dock).unwrap();
        assert!(changed);
        let d = m.reconcile(&[torn_attr(true)], sized);
        assert!(d.is_empty(), "unchanged attribute must not re-tear");
        assert!(m.open_windows()[0].torn.is_none());

        // The attribute flipping false->true tears it off again.
        m.reconcile(&[torn_attr(false)], sized);
        let d = m.reconcile(&[torn_attr(true)], sized);
        assert_eq!(d.closed.len(), 1);
        assert_eq!(d.opened.len(), 1);
        assert!(m.open_windows()[0].torn.is_some());

        // And true->false docks it.
        let d = m.reconcile(&[torn_attr(false)], sized);
        assert_eq!(d.closed.len(), 1);
        assert!(m.open_windows()[0].torn.is_none());
    }

    #[test]
    fn docking_onto_a_zone_re_anchors_and_survives_remaps() {
        let mut m = TransientWindowManager::new();
        m.reconcile(
            &[TransientPlacement {
                tearoff: TransientTearoff::Zone,
                ..placement(4, 0.0)
            }],
            sized,
        );
        let (d, changed) = m
            .apply_drop(NodeId::new(4), TearDrop::DockOnto(NodeId::new(9)))
            .unwrap();
        assert!(!changed, "popup to popup: same kind, the surface is kept");
        assert!(d.is_empty());
        assert_eq!(m.anchor_overrides(), vec![(NodeId::new(4), NodeId::new(9))]);

        // Torn off from the zone and docked back onto the anchor it has now.
        m.apply_drop(NodeId::new(4), TearDrop::TearOff(LogicalPosition::zero()))
            .unwrap();
        m.apply_drop(NodeId::new(4), TearDrop::Dock).unwrap();
        assert_eq!(
            m.anchor_overrides(),
            vec![(NodeId::new(4), NodeId::new(9))],
            "Dock keeps the zone"
        );
    }

    #[test]
    fn decide_drop_prefers_the_anchor_then_a_zone_then_tears_off() {
        let anchor = LogicalRect::new(
            LogicalPosition::new(10.0, 10.0),
            LogicalSize::new(50.0, 20.0),
        );
        let zone_at = |p: LogicalPosition| (p.x > 200.0).then_some(NodeId::new(7));
        let origin = LogicalPosition::new(400.0, 400.0);
        assert_eq!(
            decide_drop(LogicalPosition::new(20.0, 20.0), anchor, origin, zone_at),
            TearDrop::Dock
        );
        assert_eq!(
            decide_drop(LogicalPosition::new(250.0, 20.0), anchor, origin, zone_at),
            TearDrop::DockOnto(NodeId::new(7))
        );
        assert_eq!(
            decide_drop(LogicalPosition::new(100.0, 100.0), anchor, origin, zone_at),
            TearDrop::TearOff(origin)
        );
    }
}

#[cfg(test)]
mod focus_return_tests {
    use azul_core::{
        dom::{DomId, DomNodeId, NodeId},
        geom::LogicalPosition,
        styled_dom::NodeHierarchyItemId,
    };

    use super::{
        manager_tests::{sized, tearable},
        TearDrop, TransientPlacement, TransientWindowManager,
    };

    fn dnid(n: usize) -> DomNodeId {
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(n))),
        }
    }

    /// A popup must be a ROUND TRIP for the keyboard: closing it puts focus
    /// back exactly where it was when it opened (2026-09-01 request - open a
    /// colour picker from a swatch, dismiss it, and land back on the swatch).
    #[test]
    fn a_popup_returns_focus_to_wherever_it_was_opened_from() {
        let mut m = TransientWindowManager::new();
        let popup = NodeId::new(7);

        m.remember_focus_before_open(popup, dnid(3), true);
        assert_eq!(
            m.take_focus_before_open(popup),
            Some((dnid(3), true)),
            "closing must hand back the node focus came from",
        );

        // ONE-SHOT: a second close must not yank focus away from wherever the
        // user has since moved it.
        assert_eq!(m.take_focus_before_open(popup), None);
    }

    /// Reopening records the LATEST origin - that is the focus we owe back.
    #[test]
    fn reopening_a_popup_overwrites_the_remembered_origin() {
        let mut m = TransientWindowManager::new();
        let popup = NodeId::new(7);
        m.remember_focus_before_open(popup, dnid(3), false);
        m.remember_focus_before_open(popup, dnid(9), true);
        assert_eq!(m.take_focus_before_open(popup), Some((dnid(9), true)));
    }

    /// OPEN QUESTION 4 of the focus report, decided by its own reasoning: a
    /// torn-off palette is "a window of its own that the user clicks into"
    /// (`LayoutWindow::transient_keyboard_owner` already leaves it out), not
    /// a popup holding its swatch's keyboard. So it owes the swatch nothing:
    /// closing it must not pull focus back there from wherever the user has
    /// worked since. A drag tears it off here.
    #[test]
    fn a_torn_off_palette_owes_no_focus_back_to_its_swatch() {
        let mut m = TransientWindowManager::new();
        let opened = m.reconcile(&[tearable(4)], sized);
        m.remember_focus_for_opened(&opened, Some((dnid(3), true)));
        m.apply_drop(
            NodeId::new(4),
            TearDrop::TearOff(LogicalPosition::new(300.0, 40.0)),
        )
        .expect("premise: the palette tears off");
        assert!(
            m.dismiss(NodeId::new(4)).is_some(),
            "premise: the user closes the torn palette"
        );
        assert_eq!(
            m.take_pending_focus_restore(),
            None,
            "closing a torn-off palette leaves focus where the user last was"
        );
    }

    /// The same when the APP tears the palette off (its `torn` attribute
    /// flips), with the shell's usual "remember focus for what just opened"
    /// after the reconcile that re-creates the window as a toplevel.
    #[test]
    fn a_palette_the_app_tears_off_owes_no_focus_back_either() {
        let mut m = TransientWindowManager::new();
        let attr = |torn: bool| TransientPlacement {
            torn,
            ..tearable(4)
        };
        let opened = m.reconcile(&[attr(false)], sized);
        m.remember_focus_for_opened(&opened, Some((dnid(3), true)));
        let torn = m.reconcile(&[attr(true)], sized);
        assert_eq!(torn.opened.len(), 1, "premise: re-created as a toplevel");
        m.remember_focus_for_opened(&torn, Some((dnid(8), false)));
        m.dismiss(NodeId::new(4)).expect("premise: it is open");
        assert_eq!(m.take_pending_focus_restore(), None);
    }

    /// A palette that opens ALREADY torn off never was its swatch's popup:
    /// neither the callback seam nor the attribute seam records a focus to
    /// hand back.
    #[test]
    fn a_palette_opened_torn_off_owes_no_focus_back() {
        let mut m = TransientWindowManager::new();
        m.remember_focus_before_open(NodeId::new(4), dnid(3), true);
        let opened = m.reconcile(
            &[TransientPlacement {
                torn: true,
                ..tearable(4)
            }],
            sized,
        );
        m.remember_focus_for_opened(&opened, Some((dnid(3), true)));
        m.dismiss(NodeId::new(4)).expect("premise: it is open");
        assert_eq!(m.take_pending_focus_restore(), None);
    }

    /// GUARD for the three above: a palette that stays DOCKED on its swatch
    /// is a popup, and closing it still hands focus and ring back.
    #[test]
    fn a_docked_palette_still_owes_focus_back_to_its_swatch() {
        let mut m = TransientWindowManager::new();
        let opened = m.reconcile(&[tearable(4)], sized);
        m.remember_focus_for_opened(&opened, Some((dnid(3), true)));
        m.dismiss(NodeId::new(4)).expect("premise: it is open");
        assert_eq!(m.take_pending_focus_restore(), Some((dnid(3), true)));
    }

    /// Two popups do not cross their records.
    #[test]
    fn each_popup_remembers_its_own_origin() {
        let mut m = TransientWindowManager::new();
        m.remember_focus_before_open(NodeId::new(1), dnid(10), true);
        m.remember_focus_before_open(NodeId::new(2), dnid(20), false);
        assert_eq!(
            m.take_focus_before_open(NodeId::new(2)),
            Some((dnid(20), false))
        );
        assert_eq!(
            m.take_focus_before_open(NodeId::new(1)),
            Some((dnid(10), true))
        );
    }
}

#[cfg(test)]
#[path = "transient_dock_test.rs"]
mod transient_dock_test;

#[cfg(test)]
#[path = "transient_overlay_test.rs"]
mod transient_overlay_test;

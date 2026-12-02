//! A window with ONE surface (a phone) shows its popups and dialogs inside itself.
//!
//! A `<transient-window>` is an OS window of its own on a desktop. A phone cannot open another
//! window, so the engine lays the very same node out over the page: `position: fixed`, at the box the
//! transient manager placed, above everything - and gives a window the OS would have framed what the
//! OS gave it (a sheet: the scrim, the title, the close box). The page under it is laid out as if the
//! overlay were not there, the app's callbacks and DOM are the ones they were.
#![cfg(feature = "widgets")]

use azul_core::{
    a11y::{AccessibilityInfo, AccessibilityRole},
    dom::{AttributeType, Dom, DomId, DomNodeId, IdOrClass, NodeData, NodeId, NodeType},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    resources::RendererResources,
    styled_dom::{NodeHierarchyItemId, StyledDom},
    transient::{TransientAnchor, TransientDismiss, TransientWindowConfig},
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    transient::WindowPresentation,
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

const PHONE: LogicalSize = LogicalSize {
    width: 412.0,
    height: 915.0,
};

fn class(name: &str) -> azul_core::dom::IdOrClassVec {
    vec![IdOrClass::Class(name.into())].into()
}

/// A window of `size` whose shell reports one surface (`one_surface`) or opens windows.
fn window(size: LogicalSize, one_surface: bool) -> (LayoutWindow, FullWindowState) {
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    if one_surface {
        lw.transient_windows
            .set_shell_presentation(WindowPresentation::OneSurface);
    }
    let mut ws = FullWindowState::default();
    ws.size.dimensions = size;
    lw.current_window_state = ws.clone();
    (lw, ws)
}

/// The popup `anchor`ed to its parent, open or closed, around `children`.
fn popup(anchor: TransientAnchor, open: bool, label: Option<&str>, children: Vec<Dom>) -> Dom {
    let config = if open {
        TransientWindowConfig::opened()
    } else {
        TransientWindowConfig::closed()
    }
    .with_anchor(anchor)
    .with_dismiss(TransientDismiss::Outside);
    let mut node = Dom::create_from_data(NodeData::create_node(NodeType::TransientWindow(config)));
    if let Some(label) = label {
        node = node.with_attribute(AttributeType::AriaLabel(label.into()));
    }
    for child in children {
        node = node.with_child(child);
    }
    node
}

/// `body > [div.top (100 px), div.row (40 px, 120 wide, 20 px from the left) > popup, div.page]`.
fn page(popup: Dom) -> Dom {
    Dom::create_body()
        .with_css("margin: 0;")
        .with_child(Dom::create_div().with_ids_and_classes(class("top")).with_css("height: 100px;"))
        .with_child(
            Dom::create_div()
                .with_ids_and_classes(class("row"))
                .with_css("height: 40px; width: 120px; margin-left: 20px;")
                .with_child(popup),
        )
        .with_child(Dom::create_div().with_ids_and_classes(class("page")).with_css("height: 600px;"))
}

fn panel(width: f32, height: f32) -> Dom {
    Dom::create_div()
        .with_ids_and_classes(class("panel"))
        .with_css(&format!("width: {width}px; height: {height}px;"))
}

/// What a shell's `regenerate_layout` does: the app's DOM goes through the Dom pass, is laid out, the
/// popups are reconciled - and while that asks for another pass, again.
fn show(lw: &mut LayoutWindow, ws: &FullWindowState, dom: &Dom) {
    let mut dom = dom.clone();
    let _ = lw.present_transient_windows(&mut dom, ws);
    for _ in 0..4 {
        let styled = StyledDom::create(&mut dom.clone(), azul_css::css::Css::empty());
        lw.layout_and_generate_display_list(
            styled,
            ws,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut Some(Vec::new()),
        )
        .unwrap();
        lw.reconcile_transients(ws, &mut || Vec::new());
        if !lw.transient_overlays_changed() && !lw.transient_docks_changed() {
            return;
        }
    }
    panic!("the layout never settled: {:?}", lw.transient_windows.open_windows());
}

fn node_of_type(lw: &LayoutWindow, matches: impl Fn(&NodeType) -> bool) -> NodeId {
    let nodes = lw.layout_results[&DomId::ROOT_ID].styled_dom.node_data.as_container();
    (0..nodes.len())
        .map(NodeId::new)
        .find(|n| matches(nodes[*n].get_node_type()))
        .expect("the node")
}

fn popup_node(lw: &LayoutWindow) -> NodeId {
    node_of_type(lw, |t| matches!(t, NodeType::TransientWindow(_)))
}

fn node_with_class(lw: &LayoutWindow, name: &str) -> NodeId {
    let nodes = lw.layout_results[&DomId::ROOT_ID].styled_dom.node_data.as_container();
    (0..nodes.len())
        .map(NodeId::new)
        .find(|n| {
            nodes[*n]
                .get_ids_and_classes()
                .iter()
                .any(|c| matches!(c.as_class(), Some(s) if s == name))
        })
        .unwrap_or_else(|| panic!("no node with class {name}"))
}

fn rect_of(lw: &LayoutWindow, node: NodeId) -> Option<LogicalRect> {
    lw.get_node_rect_in_viewport(DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(node)),
    })
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> LogicalRect {
    LogicalRect::new(LogicalPosition::new(x, y), LogicalSize::new(w, h))
}

/// Opens the popup the way a widget's callback does (`set_transient_window_open`).
fn open_popup(lw: &mut LayoutWindow) {
    let node = popup_node(lw);
    assert!(lw.transient_windows.set_forced_open(node, true));
}

/// THE picture: a popover opened from a row of the page is laid out at the box the manager placed,
/// below its invoker, over the page - and nothing of the page moved.
#[test]
fn a_popover_is_laid_out_below_its_invoker_over_the_page() {
    let (mut lw, ws) = window(PHONE, true);
    let dom = page(popup(TransientAnchor::Bottom, false, None, vec![panel(200.0, 150.0)]));
    show(&mut lw, &ws, &dom);
    let node = popup_node(&lw);
    let page_before = rect_of(&lw, node_with_class(&lw, "page")).unwrap();
    assert!(rect_of(&lw, node).is_none(), "closed: nothing to lay out");

    open_popup(&mut lw);
    show(&mut lw, &ws, &dom);

    let window_of = &lw.transient_windows.open_windows()[0];
    let overlay = window_of.overlay.expect("an overlay, not a window");
    assert_eq!(overlay.rect, rect(20.0, 140.0, 200.0, 150.0), "below the row, left edges lined up");
    assert_eq!(
        rect_of(&lw, popup_node(&lw)),
        Some(overlay.rect),
        "the node is laid out where the manager put it"
    );
    assert_eq!(
        rect_of(&lw, node_with_class(&lw, "panel")),
        Some(rect(20.0, 140.0, 200.0, 150.0)),
        "and its content in it"
    );
    assert_eq!(
        rect_of(&lw, node_with_class(&lw, "page")),
        Some(page_before),
        "the page under the overlay is where it was: an overlay is out of the flow"
    );
}

/// Closing it takes it out of the layout again.
#[test]
fn a_closed_popover_is_not_laid_out() {
    let (mut lw, ws) = window(PHONE, true);
    let dom = page(popup(TransientAnchor::Bottom, false, None, vec![panel(200.0, 150.0)]));
    show(&mut lw, &ws, &dom);
    open_popup(&mut lw);
    show(&mut lw, &ws, &dom);
    assert!(rect_of(&lw, popup_node(&lw)).is_some(), "premise: shown");

    let node = popup_node(&lw);
    assert!(lw.transient_windows.set_forced_open(node, false));
    show(&mut lw, &ws, &dom);
    assert!(lw.transient_windows.open_windows().is_empty());
    assert!(rect_of(&lw, popup_node(&lw)).is_none(), "gone");
}

/// A window that opens real windows is left alone: the popup is a window of the shell's, the node
/// is nothing in the page, the DOM is the app's.
#[test]
fn a_window_that_opens_windows_is_not_touched() {
    let (mut lw, ws) = window(PHONE, false);
    let dom = page(popup(TransientAnchor::Bottom, true, None, vec![panel(200.0, 150.0)]));
    show(&mut lw, &ws, &dom);
    let w = &lw.transient_windows.open_windows()[0];
    assert!(w.overlay.is_none() && !w.has_no_surface(), "a window: {w:?}");
    assert!(rect_of(&lw, popup_node(&lw)).is_none(), "not laid out in the page");
}

/// The preset of a phone display makes ANY window one with one surface: the host tests and the
/// pictures of a desktop window put on a phone show the popups as the phone does.
#[test]
fn a_display_preset_makes_a_desktop_window_a_one_surface_window() {
    let (mut lw, mut ws) = window(PHONE, false);
    assert_eq!(lw.effective_presentation(&ws), WindowPresentation::Windows);
    ws.flags.display_preset = azul_core::display_features::DisplayPreset::Pixel8;
    assert_eq!(lw.effective_presentation(&ws), WindowPresentation::OneSurface);
    let dom = page(popup(TransientAnchor::Bottom, true, None, vec![panel(200.0, 150.0)]));
    show(&mut lw, &ws, &dom);
    assert!(lw.transient_windows.open_windows()[0].overlay.is_some());
    ws.flags.display_preset = azul_core::display_features::DisplayPreset::Off;
    assert_eq!(lw.effective_presentation(&ws), WindowPresentation::Windows);
}

/// A dialog is the window's top layer: the scrim is the whole window, the card is a bottom sheet on
/// a narrow window, with the title the OS's title bar was and a close box.
#[test]
fn a_dialog_is_a_sheet_at_the_bottom_of_a_narrow_window() {
    let (mut lw, ws) = window(PHONE, true);
    let content = Dom::create_div()
        .with_ids_and_classes(class("panel"))
        .with_css("width: 280px; height: 120px;")
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::Dialog,
            accessibility_name: Some(azul_css::AzString::from("Delete?")).into(),
            ..Default::default()
        });
    let dom = page(popup(TransientAnchor::Dialog, true, Some("Delete?"), vec![content]));
    show(&mut lw, &ws, &dom);

    let overlay = lw.transient_windows.open_windows()[0].overlay.expect("an overlay");
    assert!(overlay.cover);
    assert_eq!(rect_of(&lw, popup_node(&lw)), Some(rect(0.0, 0.0, 412.0, 915.0)), "the scrim is the window");

    let sheet = rect_of(&lw, node_with_class(&lw, "__azul-overlay-sheet")).expect("the sheet is laid out");
    assert_eq!(sheet.size.width, 412.0, "full width");
    assert_eq!(sheet.origin.y + sheet.size.height, 915.0, "at the bottom of the window");
    assert!(sheet.size.height >= 120.0, "it holds the content: {sheet:?}");

    let title = rect_of(&lw, node_with_class(&lw, "__azul-overlay-title")).expect("the title row");
    let close = rect_of(&lw, node_with_class(&lw, "__azul-overlay-close")).expect("the close box");
    assert!(title.origin.y >= sheet.origin.y && close.origin.y >= sheet.origin.y);
    // (the card has a 1 px border: the band is inside it)
    assert!(
        (title.origin.x - sheet.origin.x).abs() <= 1.5 && (sheet.size.width - title.size.width).abs() <= 3.0,
        "the title band spans the card, edge to edge (not past it): {title:?} in {sheet:?}"
    );
    // (the skin puts it 3 px - flora - or 8 px - flat - below the top of the card's padding box, inside the 1 px border)
    assert!(
        close.origin.y >= sheet.origin.y && close.origin.y <= sheet.origin.y + 12.0,
        "the close box hangs from the top of the title band: {close:?} in {sheet:?}"
    );
    assert!(close.size.width >= 44.0 && close.size.height >= 44.0, "a finger can hit it: {close:?}");
    let content_rect = rect_of(&lw, node_with_class(&lw, "panel")).expect("the content");
    assert!(
        content_rect.origin.y >= title.origin.y + title.size.height - 1.0,
        "the content is under the title: {content_rect:?} {title:?}"
    );
}

/// The soft keyboard is up: the sheet stands ON it. The scrim stays the whole window (it reaches under the keyboard); its
/// bottom padding is the keyboard's height, so the field the keyboard was asked for is above it.
#[test]
fn a_dialog_stands_on_the_soft_keyboard() {
    use azul_css::{
        props::basic::pixel::{OptionPixelValue, PixelValue},
        system::SafeAreaInsets,
    };

    let (mut lw, ws) = window(PHONE, true);
    lw.safe_area_insets = SafeAreaInsets {
        keyboard: OptionPixelValue::Some(PixelValue::px(300.0)),
        ..SafeAreaInsets::default()
    };
    let dom = page(popup(TransientAnchor::Dialog, true, Some("Sign in"), vec![panel(280.0, 120.0)]));
    show(&mut lw, &ws, &dom);

    assert_eq!(rect_of(&lw, popup_node(&lw)), Some(rect(0.0, 0.0, 412.0, 915.0)), "the scrim is still the window");
    let sheet = rect_of(&lw, node_with_class(&lw, "__azul-overlay-sheet")).expect("the sheet is laid out");
    assert!(
        (sheet.origin.y + sheet.size.height - (915.0 - 300.0)).abs() < 1.0,
        "the sheet's bottom edge is the keyboard's top edge (615): {sheet:?}"
    );
}

/// The keyboard comes up AFTER the dialog opened (a field of the dialog took the focus, the system showed the keyboard): the
/// environment the sheet's padding reads moved while the app's DOM stayed the DOM it was. The window says so - the shell may not
/// keep the retained layout - and the next pass puts the sheet on the keyboard.
#[test]
fn a_keyboard_that_comes_up_after_the_dialog_moves_the_sheet() {
    use azul_css::{
        props::basic::pixel::{OptionPixelValue, PixelValue},
        system::SafeAreaInsets,
    };

    let (mut lw, ws) = window(PHONE, true);
    let dom = page(popup(TransientAnchor::Dialog, true, Some("Sign in"), vec![panel(280.0, 120.0)]));
    show(&mut lw, &ws, &dom);
    let before = rect_of(&lw, node_with_class(&lw, "__azul-overlay-sheet")).expect("the sheet is laid out");
    assert!(
        before.origin.y + before.size.height > 900.0,
        "no keyboard: the sheet stands at the bottom of the window: {before:?}"
    );
    assert!(!lw.env_moved_since_layout(&ws), "nothing moved since that layout");

    lw.safe_area_insets = SafeAreaInsets {
        keyboard: OptionPixelValue::Some(PixelValue::px(300.0)),
        ..SafeAreaInsets::default()
    };
    assert!(
        lw.env_moved_since_layout(&ws),
        "the keyboard is part of what the sheet's padding reads: the layout may not be kept"
    );

    show(&mut lw, &ws, &dom);
    let after = rect_of(&lw, node_with_class(&lw, "__azul-overlay-sheet")).expect("the sheet is laid out");
    assert!(
        (after.origin.y + after.size.height - (915.0 - 300.0)).abs() < 1.0,
        "the sheet's bottom edge is the keyboard's top edge (615): {after:?}"
    );
    assert!(!lw.env_moved_since_layout(&ws), "and that layout is made for the keyboard");
}

/// A page whose nodes read nothing of the environment is never asked to lay out again for it: the keyboard comes up over a page
/// without a popup and nothing moves.
#[test]
fn a_keyboard_over_a_page_that_reads_no_environment_moves_nothing() {
    use azul_css::{
        props::basic::pixel::{OptionPixelValue, PixelValue},
        system::SafeAreaInsets,
    };

    let (mut lw, ws) = window(PHONE, true);
    let dom = Dom::create_body()
        .with_css("margin: 0;")
        .with_child(Dom::create_div().with_css("height: 100px;"));
    show(&mut lw, &ws, &dom);
    lw.safe_area_insets = SafeAreaInsets {
        keyboard: OptionPixelValue::Some(PixelValue::px(300.0)),
        ..SafeAreaInsets::default()
    };
    assert!(!lw.env_moved_since_layout(&ws), "no node reads env(): the retained layout stands");
}

/// The home indicator is the window's bottom edge, not the sheet's: the card keeps its content clear of it.
#[test]
fn a_sheet_keeps_its_content_clear_of_the_home_indicator() {
    use azul_css::{
        props::basic::pixel::{OptionPixelValue, PixelValue},
        system::SafeAreaInsets,
    };

    let (mut lw, ws) = window(PHONE, true);
    lw.safe_area_insets = SafeAreaInsets {
        bottom: OptionPixelValue::Some(PixelValue::px(34.0)),
        ..SafeAreaInsets::default()
    };
    let dom = page(popup(TransientAnchor::Dialog, true, Some("Sign in"), vec![panel(280.0, 120.0)]));
    show(&mut lw, &ws, &dom);

    let sheet = rect_of(&lw, node_with_class(&lw, "__azul-overlay-sheet")).expect("the sheet is laid out");
    let content = rect_of(&lw, node_with_class(&lw, "panel")).expect("the content");
    assert!(
        content.origin.y + content.size.height <= sheet.origin.y + sheet.size.height - 34.0 + 1.0,
        "the content ends 34 px above the sheet's bottom edge: {content:?} in {sheet:?}"
    );
}

/// From 600 px of width a dialog is a centred card, not a sheet.
#[test]
fn a_dialog_is_a_centred_card_on_a_wide_window() {
    let wide = LogicalSize::new(800.0, 600.0);
    let (mut lw, ws) = window(wide, true);
    let content = panel(280.0, 120.0);
    let dom = page(popup(TransientAnchor::Dialog, true, Some("Delete?"), vec![content]));
    show(&mut lw, &ws, &dom);
    let sheet = rect_of(&lw, node_with_class(&lw, "__azul-overlay-sheet")).expect("the card");
    assert!(sheet.size.width <= 560.0 && sheet.size.width >= 320.0, "a card: {sheet:?}");
    let centre_x = sheet.origin.x + sheet.size.width / 2.0;
    let centre_y = sheet.origin.y + sheet.size.height / 2.0;
    assert!((centre_x - 400.0).abs() <= 1.0, "centred across: {sheet:?}");
    assert!((centre_y - 300.0).abs() <= 1.0, "and down: {sheet:?}");
}

/// What the Dialog widget makes as a popover - a panel with its own frame (border, title band, padding) - is held
/// WHOLE by its overlay: the overlay's box ends where the panel ends, the bottom border included. An emulator showed
/// the panel cut off at its bottom edge, the border gone.
#[test]
fn an_overlay_holds_the_dialog_widgets_panel_whole() {
    use azul_layout::widgets::{
        button::Button,
        dialog::{Dialog, DialogClosedBy},
        themes::UiTheme,
    };

    let (mut lw, ws) = window(PHONE, true);
    let dialog = Dialog::create(Dom::create_p_with_text("A non-modal dialog below its button."))
        .with_title("Popover".into())
        .with_invoker(Button::create("Open popover".into()).with_theme(UiTheme::Flora).dom())
        .with_closed_by(DialogClosedBy::Any)
        .with_close_button(true)
        .with_theme(UiTheme::Flora)
        .dom();
    let dom = Dom::create_body().with_css("margin: 0;").with_child(dialog);
    show(&mut lw, &ws, &dom);
    open_popup(&mut lw);
    show(&mut lw, &ws, &dom);

    let overlay = rect_of(&lw, popup_node(&lw)).expect("the overlay is laid out");
    let panel = rect_of(&lw, node_with_class(&lw, "__azul-native-dialog-panel")).expect("the panel is laid out");
    // What the measure said, and what the same subtree is when it is laid out on its own at that width: where the
    // difference comes from, should the overlay be short.
    let source = popup_node(&lw);
    let room = lw.overlay_bounds(&ws).size;
    let measured = lw.layout_transient_content(
        source,
        DomId { inner: 7 },
        azul_core::geom::OptionLogicalSize::None,
        &ws,
        room,
    );
    let alone = measured.map(|size| {
        let (mut lw2, ws2) = window(LogicalSize::new(size.width, 800.0), false);
        let mut dom2 =
            azul_core::transient::extract_subtree_as_dom(&lw.layout_results[&DomId::ROOT_ID].styled_dom, source)
                .expect("the subtree");
        dom2.root.upsert_inline_css_property(azul_css::props::property::CssProperty::const_position(
            azul_css::props::layout::LayoutPosition::Static,
        ));
        let styled2 = StyledDom::create_from_dom(dom2);
        lw2.layout_and_generate_display_list(
            styled2,
            &ws2,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut Some(Vec::new()),
        )
        .unwrap();
        let part = |class: &str| rect_of(&lw2, node_with_class(&lw2, class));
        (
            rect_of(&lw2, NodeId::new(0)),
            part("__azul-native-dialog-panel"),
            part("__azul-native-dialog-title"),
            part("__azul-native-dialog-content"),
        )
    });
    let title = rect_of(&lw, node_with_class(&lw, "__azul-native-dialog-title"));
    let content = rect_of(&lw, node_with_class(&lw, "__azul-native-dialog-content"));
    let numbers = format!(
        "measured {measured:?}; the subtree alone at that width (root, panel, title, content) {alone:?}; in the window: \
         overlay {overlay:?}, panel {panel:?}, title {title:?}, content {content:?}"
    );
    assert!(
        panel.origin.y + panel.size.height <= overlay.origin.y + overlay.size.height + 0.5,
        "the overlay ends where the panel ends: {numbers}"
    );
    assert!(
        panel.origin.x + panel.size.width <= overlay.origin.x + overlay.size.width + 0.5,
        "and holds its width: panel {panel:?} in overlay {overlay:?}"
    );
}

/// A press outside an open popover closes it - and the press on its invoker does not, the invoker
/// decides about a press on itself.
#[test]
fn a_press_outside_a_popover_closes_it_and_a_press_inside_or_on_its_invoker_does_not() {
    let (mut lw, ws) = window(PHONE, true);
    let dom = page(popup(TransientAnchor::Bottom, false, None, vec![panel(200.0, 150.0)]));
    show(&mut lw, &ws, &dom);
    open_popup(&mut lw);
    show(&mut lw, &ws, &dom);

    let inside = LogicalPosition::new(100.0, 200.0);
    let on_invoker = LogicalPosition::new(60.0, 120.0);
    let outside = LogicalPosition::new(300.0, 600.0);
    assert!(!lw.dismiss_overlays_on_press(Some(inside)), "inside it");
    assert!(!lw.dismiss_overlays_on_press(Some(on_invoker)), "on its invoker");
    assert!(!lw.dismiss_overlays_on_press(None), "off the window");
    assert_eq!(lw.transient_windows.open_windows().len(), 1);

    let events_before = lw.pending_lifecycle_events.len();
    assert!(lw.dismiss_overlays_on_press(Some(outside)), "outside it");
    assert!(lw.transient_windows.open_windows().is_empty());
    assert_eq!(
        lw.pending_lifecycle_events.len(),
        events_before + 1,
        "the node hears `Dismissed`"
    );
}

/// A modal's page is inert: a press on the scrim is not a light dismiss, the dialog closes by a
/// request (Escape, back, its close box).
#[test]
fn a_modal_dialog_is_not_closed_by_a_press_outside_it() {
    let (mut lw, ws) = window(PHONE, true);
    let dom = page(popup(TransientAnchor::Dialog, true, Some("Delete?"), vec![panel(280.0, 120.0)]));
    show(&mut lw, &ws, &dom);
    assert!(!lw.dismiss_overlays_on_press(Some(LogicalPosition::new(10.0, 10.0))));
    assert_eq!(lw.transient_windows.open_windows().len(), 1);
}

/// Escape closes ONE overlay, the top one: the one opened last. A dropdown open over a popover
/// closes first.
#[test]
fn escape_closes_the_top_overlay_only() {
    let (mut lw, ws) = window(PHONE, true);
    let dom = Dom::create_body()
        .with_css("margin: 0;")
        .with_child(
            Dom::create_div()
                .with_css("height: 40px; width: 120px;")
                .with_child(popup(TransientAnchor::Bottom, true, None, vec![panel(100.0, 50.0)])),
        )
        .with_child(
            Dom::create_div()
                .with_css("height: 40px; width: 120px;")
                .with_child(popup(TransientAnchor::Bottom, true, None, vec![panel(100.0, 50.0)])),
        );
    show(&mut lw, &ws, &dom);
    let nodes: Vec<NodeId> = lw
        .transient_windows
        .open_windows()
        .iter()
        .map(|w| w.source_node)
        .collect();
    assert_eq!(nodes.len(), 2);

    assert!(lw.dismiss_top_overlay_on_escape());
    let left: Vec<NodeId> = lw
        .transient_windows
        .open_windows()
        .iter()
        .map(|w| w.source_node)
        .collect();
    assert_eq!(left, vec![nodes[0]], "the last opened closed");
    assert!(lw.dismiss_top_overlay_on_escape());
    assert!(!lw.dismiss_top_overlay_on_escape(), "nothing left");
}

/// A popup you work in takes the keyboard when it appears: its first control, never the close box
/// (last in tree order), once it is laid out - and not before.
#[test]
fn a_dialog_takes_the_keyboard_when_it_opens_and_not_before_it_is_laid_out() {
    use azul_core::dom::TabIndex;
    let (mut lw, ws) = window(PHONE, true);
    let control = |name: &str| {
        let mut d = Dom::create_div().with_ids_and_classes(class(name)).with_css("height: 30px;");
        d.set_tab_index(TabIndex::Auto);
        d
    };
    let content = Dom::create_div()
        .with_css("width: 280px;")
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::Dialog,
            ..Default::default()
        })
        .with_child(control("first"))
        .with_child(control("second"));
    let dom = page(popup(TransientAnchor::Dialog, false, Some("Rename"), vec![content]));
    show(&mut lw, &ws, &dom);
    assert!(lw.overlay_autofocus_target().is_none(), "nothing is open");

    open_popup(&mut lw);
    // The reconcile has found it, the root has not laid it out: not yet.
    let mut dom_pass = dom.clone();
    let _ = lw.present_transient_windows(&mut dom_pass, &ws);
    let styled = StyledDom::create(&mut dom_pass.clone(), azul_css::css::Css::empty());
    lw.layout_and_generate_display_list(
        styled,
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut Some(Vec::new()),
    )
    .unwrap();
    lw.reconcile_transients(&ws, &mut || Vec::new());
    assert!(lw.overlay_autofocus_target().is_none(), "the overlay is not laid out yet");

    show(&mut lw, &ws, &dom);
    let target = lw.overlay_autofocus_target().expect("the first control of the dialog");
    assert_eq!(target.node.into_crate_internal(), Some(node_with_class(&lw, "first")));
    assert!(lw.overlay_autofocus_target().is_none(), "once");
}

/// A list popup (a combobox's options) leaves the keyboard on its field.
#[test]
fn a_list_popup_leaves_the_keyboard_on_its_invoker() {
    use azul_core::dom::TabIndex;
    let (mut lw, ws) = window(PHONE, true);
    let mut option = Dom::create_div().with_css("height: 30px; width: 100px;");
    option.set_tab_index(TabIndex::Auto);
    let list = Dom::create_div()
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::List,
            ..Default::default()
        })
        .with_child(option);
    let dom = page(popup(TransientAnchor::Bottom, true, None, vec![list]));
    show(&mut lw, &ws, &dom);
    assert!(lw.overlay_autofocus_target().is_none());
}

/// The focus a closed overlay hid is not "moved away by the user": it goes back.
#[test]
fn focus_inside_a_dismissed_overlay_is_lost_with_it() {
    let (mut lw, ws) = window(PHONE, true);
    let dom = page(popup(TransientAnchor::Bottom, false, None, vec![panel(200.0, 150.0)]));
    show(&mut lw, &ws, &dom);
    open_popup(&mut lw);
    show(&mut lw, &ws, &dom);
    let inside = DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(node_with_class(&lw, "panel"))),
    };
    let elsewhere = DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(node_with_class(&lw, "page"))),
    };
    let node = popup_node(&lw);
    assert!(lw.dismiss_transient_window(node).is_some());
    assert!(lw.focus_is_inside_dismissed_overlay(inside), "focus was in the overlay");
    assert!(!lw.focus_is_inside_dismissed_overlay(inside), "asked once");

    open_popup(&mut lw);
    show(&mut lw, &ws, &dom);
    let node = popup_node(&lw);
    assert!(lw.dismiss_transient_window(node).is_some());
    assert!(!lw.focus_is_inside_dismissed_overlay(elsewhere), "the user clicked elsewhere");
}

/// A popup's own window-level key listener (a dialog's Escape handler) hears keys only while its popup
/// is open and on top: a closed dialog's `cancel` must not run for any Escape of the page, and the
/// page's shortcuts must not run behind a dialog that holds the keyboard.
#[test]
fn a_listener_inside_a_popup_hears_keys_only_while_the_popup_is_open_and_on_top() {
    let (mut lw, ws) = window(PHONE, true);
    let dom = page(popup(TransientAnchor::Dialog, false, Some("Rename"), vec![panel(280.0, 100.0)]));
    show(&mut lw, &ws, &dom);
    let transient = popup_node(&lw);
    let inside = node_with_class(&lw, "panel");
    let page_node = node_with_class(&lw, "page");
    let hears = |lw: &LayoutWindow, node| lw.key_listener_hears(DomId::ROOT_ID, node, &ws);
    assert!(!hears(&lw, transient), "closed: its listener hears nothing");
    assert!(!hears(&lw, inside));
    assert!(hears(&lw, page_node), "the page hears as before");

    open_popup(&mut lw);
    show(&mut lw, &ws, &dom);
    assert!(hears(&lw, transient), "open and on top");
    assert!(hears(&lw, inside));
    assert!(!hears(&lw, page_node), "a dialog holds the keyboard of the window");

    // A window that opens windows is not touched: every listener hears.
    let (lw2, ws2) = window(PHONE, false);
    assert!(lw2.key_listener_hears(DomId::ROOT_ID, NodeId::new(0), &ws2));
}

/// Two overlays: the one opened last is on top, and only it hears. Closed, the one under it does.
#[test]
fn only_the_top_overlay_hears_a_key() {
    let (mut lw, ws) = window(PHONE, true);
    let dom = Dom::create_body()
        .with_css("margin: 0;")
        .with_child(
            Dom::create_div()
                .with_css("height: 40px; width: 120px;")
                .with_child(popup(TransientAnchor::Bottom, true, None, vec![panel(100.0, 50.0)])),
        )
        .with_child(
            Dom::create_div()
                .with_css("height: 40px; width: 120px;")
                .with_child(popup(TransientAnchor::Bottom, true, None, vec![panel(100.0, 50.0)])),
        );
    show(&mut lw, &ws, &dom);
    let nodes: Vec<NodeId> = lw
        .transient_windows
        .open_windows()
        .iter()
        .map(|w| w.source_node)
        .collect();
    assert_eq!(nodes.len(), 2);
    let hears = |lw: &LayoutWindow, node| lw.key_listener_hears(DomId::ROOT_ID, node, &ws);
    assert!(!hears(&lw, nodes[0]), "under the other");
    assert!(hears(&lw, nodes[1]), "on top");
    assert!(lw.dismiss_transient_window(nodes[1]).is_some());
    assert!(hears(&lw, nodes[0]), "on top now");
}

/// An open list (a combobox's options) takes no keyboard: the page keeps typing into its field.
#[test]
fn a_list_popup_leaves_the_page_its_keys() {
    let (mut lw, ws) = window(PHONE, true);
    let list = Dom::create_div()
        .with_ids_and_classes(class("list"))
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::List,
            ..Default::default()
        })
        .with_css("height: 30px; width: 100px;");
    let dom = page(popup(TransientAnchor::Bottom, true, None, vec![list]));
    show(&mut lw, &ws, &dom);
    let transient = popup_node(&lw);
    let page_node = node_with_class(&lw, "page");
    assert!(lw.key_listener_hears(DomId::ROOT_ID, page_node, &ws), "the field keeps its keys");
    assert!(lw.key_listener_hears(DomId::ROOT_ID, transient, &ws), "and the list hears its arrows");
}

/// The question a script asks - "which popups are open, where, and which is on top?" - has one
/// answer on both hosts: only HOW each is shown differs.
#[test]
fn the_open_popups_are_listed_the_same_way_on_a_phone_and_on_a_desktop() {
    use azul_layout::transient_reconcile::PopupShown;

    let dom = page(popup(TransientAnchor::Dialog, true, Some("Delete?"), vec![panel(280.0, 120.0)]));

    let (mut phone, ws) = window(PHONE, true);
    assert!(phone.open_popups().is_empty(), "nothing opened yet");
    show(&mut phone, &ws, &dom);
    let listed = phone.open_popups();
    assert_eq!(listed.len(), 1);
    let dialog = &listed[0];
    assert_eq!(dialog.node, popup_node(&phone));
    assert_eq!(dialog.anchor, TransientAnchor::Dialog);
    assert_eq!(dialog.dismiss, TransientDismiss::Outside);
    assert_eq!(dialog.title.as_deref(), Some("Delete?"));
    assert_eq!(dialog.shown, PopupShown::Overlay);
    assert_eq!(dialog.rect, Some(rect(0.0, 0.0, 412.0, 915.0)), "the scrim is the window");
    assert!(dialog.covers_window && dialog.top);

    let (mut desktop, ws) = window(PHONE, false);
    show(&mut desktop, &ws, &dom);
    let listed = desktop.open_popups();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].shown, PopupShown::Window);
    assert_eq!(listed[0].title.as_deref(), Some("Delete?"), "named the same");
    assert_eq!(listed[0].rect, None, "the window manager places a window");
    assert!(!listed[0].covers_window && !listed[0].top, "no overlay, no top");
}

/// The popup that Escape and the back button close first is the one opened last.
#[test]
fn only_the_newest_overlay_is_the_top_one() {
    let (mut lw, ws) = window(PHONE, true);
    let row = || {
        Dom::create_div()
            .with_css("height: 40px; width: 120px;")
            .with_child(popup(TransientAnchor::Bottom, true, None, vec![panel(100.0, 50.0)]))
    };
    let dom = Dom::create_body().with_css("margin: 0;").with_child(row()).with_child(row());
    show(&mut lw, &ws, &dom);
    let listed = lw.open_popups();
    assert_eq!(listed.len(), 2);
    assert!(!listed[0].top && listed[1].top, "the later is on top: {listed:?}");
    assert!(lw.dismiss_top_overlay_on_escape());
    let listed = lw.open_popups();
    assert_eq!(listed.len(), 1);
    assert!(listed[0].top, "the one left is the top");
}

/// The stacking contexts of the display list in paint order, as `(z-index, depth)` - the depth being
/// how many contexts are open around it.
fn stacking_contexts(lw: &LayoutWindow) -> Vec<(i32, usize)> {
    use azul_layout::solver3::display_list::DisplayListItem;

    let mut depth = 0_usize;
    let mut found = Vec::new();
    for item in &lw.layout_results[&DomId::ROOT_ID].display_list.items {
        match item {
            DisplayListItem::PushStackingContext { z_index, .. } => {
                depth += 1;
                found.push((*z_index, depth));
            }
            DisplayListItem::PopStackingContext => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    found
}

/// The rail of an app is a stacking context (`z-index: 6`) and a card beside it is another with a
/// higher one: the popup of a control in the rail is painted over BOTH, in the top layer of the
/// window, as the OS window it stands in for was over everything - not inside the rail's context,
/// where the card would have covered it.
#[test]
fn a_popup_in_a_stacking_context_is_painted_in_the_top_layer_of_the_window() {
    let (mut lw, ws) = window(PHONE, true);
    let dom = Dom::create_body()
        .with_css("margin: 0;")
        .with_child(
            Dom::create_div()
                .with_ids_and_classes(class("rail"))
                .with_css("position: relative; z-index: 6; width: 100px; height: 100px;")
                .with_child(
                    Dom::create_div()
                        .with_css("height: 40px; width: 100px;")
                        .with_child(popup(TransientAnchor::Bottom, true, None, vec![panel(100.0, 50.0)])),
                ),
        )
        .with_child(
            Dom::create_div()
                .with_ids_and_classes(class("card"))
                .with_css(
                    "position: relative; z-index: 50; width: 300px; height: 300px; margin-top: -60px; \
                     background: #cc0000;",
                ),
        );
    show(&mut lw, &ws, &dom);

    let contexts = stacking_contexts(&lw);
    let at = |z: i32| contexts.iter().position(|(zi, _)| *zi == z);
    let (rail, card, overlay) = (at(6), at(50), at(azul_layout::transient_overlay::OVERLAY_Z_INDEX));
    let (rail, card, overlay) = (
        rail.expect("the rail's context"),
        card.expect("the card's context"),
        overlay.expect("the popup's context"),
    );
    assert!(overlay > card && card > rail, "paint order rail, card, popup: {contexts:?}");
    assert_eq!(
        contexts[overlay].1, contexts[card].1,
        "the popup is a context of the same level as the page's own, not inside the rail's: {contexts:?}"
    );
}

/// A modal dialog makes the page under it inert for assistive technology as for the pointer
/// (`aria-modal`): the page's own nodes are hidden from it while the dialog is shown, the dialog's
/// are not, and a popover that is no modal hides nothing.
#[test]
fn a_modal_dialog_hides_the_page_under_it_from_assistive_technology() {
    use azul_layout::managers::a11y::hidden_from_assistive_technology;

    let (mut lw, ws) = window(PHONE, true);
    let dom = page(popup(TransientAnchor::Dialog, false, Some("Delete?"), vec![panel(280.0, 120.0)]));
    show(&mut lw, &ws, &dom);
    let page_node = node_with_class(&lw, "page");
    let hidden = hidden_from_assistive_technology(&lw.layout_results[&DomId::ROOT_ID]);
    assert!(!hidden[page_node.index()], "closed: the page is read as ever");

    open_popup(&mut lw);
    show(&mut lw, &ws, &dom);
    let hidden = hidden_from_assistive_technology(&lw.layout_results[&DomId::ROOT_ID]);
    let panel_node = node_with_class(&lw, "panel");
    assert!(hidden[page_node.index()], "the page under a modal is not read");
    assert!(hidden[node_with_class(&lw, "top").index()], "none of it");
    assert!(!hidden[panel_node.index()], "the dialog is");
    assert!(!hidden[popup_node(&lw).index()], "and so is the node that holds it");

    // A popover is no modal.
    let (mut lw, ws) = window(PHONE, true);
    let dom = page(popup(TransientAnchor::Bottom, true, None, vec![panel(100.0, 60.0)]));
    show(&mut lw, &ws, &dom);
    let hidden = hidden_from_assistive_technology(&lw.layout_results[&DomId::ROOT_ID]);
    assert!(!hidden[node_with_class(&lw, "page").index()], "a popover hides nothing");
}

//! A dialog fits the screen it is on: what does not fit scrolls between its title and its buttons.
//!
//! A form that is taller than a small laptop's screen ended below its edge, and the buttons that send it
//! or close it were the part one could not see. The window of a dialog is never taller than the screen;
//! in it the title row stays at the top, the last row of buttons at the bottom, and the rest scrolls. A
//! dialog that fits looks as its content is written.
#![cfg(feature = "widgets")]

use azul_core::{
    dom::{Dom, DomId, DomNodeId, IdOrClass, NodeId, NodeType},
    geom::{LogicalRect, LogicalSize, OptionLogicalSize},
    resources::RendererResources,
    styled_dom::{NodeHierarchyItemId, StyledDom},
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    transient::WindowPresentation,
    widgets::{button::Button, modal::Modal, themes::UiTheme},
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

/// The room on the screen of a small laptop.
const LAPTOP: LogicalSize = LogicalSize {
    width: 1264.0,
    height: 784.0,
};

const TITLE: &str = "__azul-native-dialog-title";
const PANEL: &str = "__azul-native-dialog-panel";
const CLOSE: &str = "__azul-native-dialog-close";
const CONTENT: &str = "__azul-native-dialog-content";

fn class(name: &str) -> azul_core::dom::IdOrClassVec {
    vec![IdOrClass::Class(name.into())].into()
}

fn window(size: LogicalSize, presentation: WindowPresentation) -> (LayoutWindow, FullWindowState) {
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    lw.transient_windows.set_shell_presentation(presentation);
    let mut ws = FullWindowState::default();
    ws.size.dimensions = size;
    lw.current_window_state = ws.clone();
    (lw, ws)
}

fn lay_out(lw: &mut LayoutWindow, ws: &FullWindowState, dom: Dom) {
    lw.layout_and_generate_display_list(
        StyledDom::create_from_dom(dom),
        ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut Some(Vec::new()),
    )
    .unwrap();
}

fn node_where(lw: &LayoutWindow, wanted: impl Fn(&azul_core::dom::NodeData) -> bool) -> Option<NodeId> {
    let nodes = lw.layout_results[&DomId::ROOT_ID].styled_dom.node_data.as_container();
    (0..nodes.len()).map(NodeId::new).find(|n| wanted(&nodes[*n]))
}

fn find(lw: &LayoutWindow, name: &str) -> Option<LogicalRect> {
    let node = node_where(lw, |n| {
        n.get_ids_and_classes()
            .iter()
            .any(|c| matches!(c.as_class(), Some(s) if s == name))
    })?;
    lw.get_node_rect_in_viewport(DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(node)),
    })
}

fn rect_of(lw: &LayoutWindow, name: &str) -> LogicalRect {
    find(lw, name).unwrap_or_else(|| panic!("{name} is laid out"))
}

fn bottom(rect: LogicalRect) -> f32 {
    rect.origin.y + rect.size.height
}

/// A form of `rows` rows of 40 px and its buttons, as an app writes it: one column.
fn form(rows: usize) -> Dom {
    let mut column = Dom::create_div()
        .with_css("display: flex; flex-direction: column; gap: 10px; padding: 4px 4px 12px 4px;");
    for i in 0..rows {
        let mut row = Dom::create_div().with_css("height: 40px; flex-shrink: 0; width: 300px;");
        if i + 1 == rows {
            row = row.with_ids_and_classes(class("last-row"));
        }
        column = column.with_child(row);
    }
    column.with_child(
        Dom::create_div()
            .with_ids_and_classes(class("buttons"))
            .with_css("display: flex; flex-direction: row; gap: 8px; justify-content: flex-end;")
            .with_child(Button::create("Cancel".into()).dom())
            .with_child(Button::create("Connect".into()).dom()),
    )
}

fn page(theme: UiTheme, rows: usize) -> Dom {
    Dom::create_body().with_css("margin: 0;").with_child(
        Modal::create(form(rows))
            .with_title("Add web server".into())
            .with_open(true)
            .with_theme(theme)
            .dom(),
    )
}

/// The window of the dialog on a desktop: what the shell measures in `room`, laid out in a window of
/// that size as the shell does it.
fn dialog_window(theme: UiTheme, rows: usize, room: LogicalSize) -> (LayoutWindow, LogicalSize) {
    let (mut parent, ws) = window(LogicalSize::new(1280.0, 800.0), WindowPresentation::Windows);
    lay_out(&mut parent, &ws, page(theme, rows));
    let source = node_where(&parent, |n| {
        matches!(n.get_node_type(), NodeType::TransientWindow(_))
    })
    .expect("the dialog's window");
    let size = parent
        .layout_transient_content(source, DomId { inner: 7 }, OptionLogicalSize::None, &ws, room)
        .expect("measured");
    let mut content = azul_core::transient::extract_subtree_as_dom(
        &parent.layout_results[&DomId::ROOT_ID].styled_dom,
        source,
    )
    .expect("the content");
    azul_core::transient::fit_root_to(&mut content, size);
    content
        .root
        .upsert_inline_css_property(azul_css::props::property::CssProperty::const_position(
            azul_css::props::layout::LayoutPosition::Static,
        ));
    let (mut dialog, state) = window(size, WindowPresentation::Windows);
    lay_out(&mut dialog, &state, content);
    (dialog, size)
}

#[test]
fn a_dialog_taller_than_the_screen_keeps_its_title_and_its_buttons_in_sight() {
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        let (dialog, size) = dialog_window(theme, 30, LAPTOP);
        assert!(size.height <= LAPTOP.height, "{theme:?}: no taller than the screen: {size:?}");
        let panel = rect_of(&dialog, PANEL);
        assert!(bottom(panel) <= size.height + 0.5, "{theme:?}: the panel ends in the window: {panel:?}");
        let title = rect_of(&dialog, TITLE);
        assert!(title.origin.y >= 0.0 && bottom(title) < 80.0, "{theme:?}: {title:?}");
        let buttons = rect_of(&dialog, "buttons");
        assert!(
            bottom(buttons) <= bottom(panel) && buttons.origin.y > size.height - 100.0,
            "{theme:?}: the buttons stand at the bottom edge: {buttons:?} in {panel:?}"
        );
        let last = rect_of(&dialog, "last-row");
        assert!(last.origin.y > size.height, "{theme:?}: premise: the form is longer: {last:?}");
        let content = rect_of(&dialog, CONTENT);
        assert!(
            content.origin.y >= bottom(title) - 0.5 && bottom(content) <= bottom(panel) + 0.5,
            "{theme:?}: what scrolls is between the title and the panel's edge: {content:?}"
        );
    }
}

#[test]
fn a_dialog_that_fits_is_as_its_content_is_written() {
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        let (dialog, size) = dialog_window(theme, 3, LAPTOP);
        let buttons = rect_of(&dialog, "buttons");
        let last = rect_of(&dialog, "last-row");
        let gap = buttons.origin.y - bottom(last);
        assert!((gap - 10.0).abs() < 0.6, "{theme:?}: the column's own gap: {gap}");
        let panel = rect_of(&dialog, PANEL);
        assert!(
            (bottom(panel) - size.height).abs() < 0.6 && bottom(buttons) < bottom(panel),
            "{theme:?}: the window is the panel: {panel:?} in {size:?}"
        );
        assert!((panel.size.width - size.width).abs() < 1.0, "{theme:?}: {panel:?} in {size:?}");
        let close = rect_of(&dialog, CLOSE);
        assert!(
            close.origin.x + close.size.width <= size.width && close.origin.y >= 0.0,
            "{theme:?}: the close box is in the corner: {close:?}"
        );
    }
}

/// Content that names its width gets it: the panel's widest is a limit for text.
#[test]
fn a_dialog_is_as_wide_as_its_content_says() {
    let content = Dom::create_div()
        .with_ids_and_classes(class("wide"))
        .with_css("width: 600px; height: 60px; padding: 4px 8px;");
    let dom = Dom::create_body()
        .with_child(Modal::create(content).with_title("Format".into()).with_open(true).dom());
    let (mut parent, ws) = window(LogicalSize::new(1280.0, 800.0), WindowPresentation::Windows);
    lay_out(&mut parent, &ws, dom);
    let source = node_where(&parent, |n| {
        matches!(n.get_node_type(), NodeType::TransientWindow(_))
    })
    .expect("the dialog's window");
    let size = parent
        .layout_transient_content(source, DomId { inner: 7 }, OptionLogicalSize::None, &ws, LAPTOP)
        .expect("measured");
    assert!(size.width >= 616.0 && size.width < 700.0, "{size:?}");
}

/// On a phone the sheet has the title and the close box, the panel in it has none, and the buttons
/// stay in sight there too.
#[test]
fn a_phone_shows_one_title_and_the_buttons() {
    let phone = LogicalSize::new(412.0, 915.0);
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        let (mut lw, ws) = window(phone, WindowPresentation::OneSurface);
        let mut dom = page(theme, 30);
        assert_eq!(lw.present_transient_windows(&mut dom, &ws), 1);
        for _ in 0..4 {
            lay_out(&mut lw, &ws, dom.clone());
            lw.reconcile_transients(&ws, &mut || Vec::new());
            if !lw.transient_overlays_changed() && !lw.transient_docks_changed() {
                break;
            }
        }
        assert!(find(&lw, "__azul-overlay-title").is_some() && find(&lw, "__azul-overlay-close").is_some());
        assert!(find(&lw, TITLE).is_none() && find(&lw, CLOSE).is_none(), "{theme:?}: one title");
        let buttons = rect_of(&lw, "buttons");
        assert!(
            bottom(buttons) <= phone.height && buttons.origin.y > phone.height - 120.0,
            "{theme:?}: {buttons:?}"
        );
    }
}

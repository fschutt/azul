//! A window the app opens on a shell with ONE surface (a phone) is a view pushed over the first one.
//!
//! The OS would give a window a title bar and a close box; a view has neither, so the engine draws
//! the bar the window asked for (`WindowDecorations`, `Normal` by default): a back button and the
//! title, in a band over the top of the window that is as high as the top inset - the status bar's
//! band and a row of 48 px. The page of the view is laid out below it, with the DOM and the style
//! the app made.
#![cfg(feature = "widgets")]

use azul_core::{
    a11y::AccessibilityRole,
    dom::{Dom, DomId, DomNodeId, IdOrClass, NodeId},
    geom::{LogicalRect, LogicalSize},
    resources::RendererResources,
    styled_dom::{NodeHierarchyItemId, StyledDom},
    window::WindowDecorations,
};
use azul_css::{
    props::basic::pixel::{OptionPixelValue, PixelValue},
    system::SafeAreaInsets,
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    transient::WindowPresentation,
    view_bar::{VIEW_BAR_BACK_CLASS, VIEW_BAR_CLASS, VIEW_BAR_HEIGHT, VIEW_BAR_TITLE_CLASS},
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

const PHONE: LogicalSize = LogicalSize {
    width: 412.0,
    height: 915.0,
};
/// The height of the status bar the platform reports.
const STATUS_BAR: f32 = 24.0;

/// A phone window whose shell reports ONE surface, a pushed view or the first window, with these
/// decorations and the title "Compose".
fn window(pushed: bool, decorations: WindowDecorations) -> (LayoutWindow, FullWindowState) {
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    lw.transient_windows
        .set_shell_presentation(WindowPresentation::OneSurface);
    lw.transient_windows.set_pushed_view(pushed);
    lw.safe_area_insets = SafeAreaInsets {
        top: OptionPixelValue::Some(PixelValue::px(STATUS_BAR)),
        ..SafeAreaInsets::default()
    };
    let mut ws = FullWindowState::default();
    ws.size.dimensions = PHONE;
    ws.title = "Compose".into();
    ws.flags.decorations = decorations;
    lw.current_window_state = ws.clone();
    (lw, ws)
}

/// The app's page: a body with one block, 200 px high.
fn page() -> Dom {
    Dom::create_body().with_css("margin: 0;").with_child(
        Dom::create_div()
            .with_ids_and_classes(vec![IdOrClass::Class("page".into())].into())
            .with_css("height: 200px;"),
    )
}

/// What a shell's `regenerate_layout` does for the window's own document: the app's DOM goes
/// through the Dom pass of the root (`present_root_overlays`) and is laid out.
fn show(lw: &mut LayoutWindow, ws: &FullWindowState) {
    let mut dom = page();
    let _ = lw.present_root_overlays(&mut dom, ws);
    let styled = StyledDom::create(&mut dom, azul_css::css::Css::empty());
    lw.layout_and_generate_display_list(
        styled,
        ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut Some(Vec::new()),
    )
    .unwrap();
}

fn node_with_class(lw: &LayoutWindow, name: &str) -> Option<NodeId> {
    let nodes = lw.layout_results[&DomId::ROOT_ID].styled_dom.node_data.as_container();
    (0..nodes.len()).map(NodeId::new).find(|n| {
        nodes[*n]
            .get_ids_and_classes()
            .iter()
            .any(|c| matches!(c.as_class(), Some(s) if s == name))
    })
}

fn rect_of(lw: &LayoutWindow, node: NodeId) -> LogicalRect {
    lw.get_node_rect_in_viewport(DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(node)),
    })
    .expect("the node has a box")
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.5
}

/// THE picture: the bar is a band over the top of the window, as high as the status bar and the
/// row together, the back button at its left edge, the title next to it, and the page of the view
/// starts right under it.
#[test]
fn a_view_with_a_title_bar_has_the_bar_over_the_top_and_its_page_under_it() {
    let (mut lw, ws) = window(true, WindowDecorations::Normal);
    show(&mut lw, &ws);

    let bar = rect_of(&lw, node_with_class(&lw, VIEW_BAR_CLASS).expect("the bar"));
    let band = STATUS_BAR + VIEW_BAR_HEIGHT;
    assert!(near(bar.origin.x, 0.0) && near(bar.origin.y, 0.0), "at the top left: {bar:?}");
    assert!(near(bar.size.width, PHONE.width), "as wide as the window: {bar:?}");
    assert!(near(bar.size.height, band), "the status bar's band and the row: {bar:?}");

    let back = rect_of(&lw, node_with_class(&lw, VIEW_BAR_BACK_CLASS).expect("the back button"));
    assert!(near(back.origin.x, 0.0), "at the left edge: {back:?}");
    assert!(back.size.width >= 44.0 && back.size.height >= 44.0, "a finger can hit it: {back:?}");
    assert!(
        back.origin.y >= STATUS_BAR - 1.5 && back.origin.y + back.size.height <= band + 1.5,
        "in the row, under the status bar's band: {back:?}"
    );

    let title = rect_of(&lw, node_with_class(&lw, VIEW_BAR_TITLE_CLASS).expect("the title"));
    assert!(title.origin.x >= back.origin.x + back.size.width - 1.0, "next to the button: {title:?}");

    let page = rect_of(&lw, node_with_class(&lw, "page").expect("the page"));
    assert!(near(page.origin.y, band), "the page starts under the bar: {page:?}");
    assert!(near(page.size.width, PHONE.width), "and keeps the window's width: {page:?}");
}

/// A bar is the OS's title bar: it names the window and has a close box that is a button.
#[test]
fn the_back_button_is_a_named_button_and_the_bar_a_toolbar() {
    let (mut lw, ws) = window(true, WindowDecorations::Normal);
    show(&mut lw, &ws);
    let nodes = lw.layout_results[&DomId::ROOT_ID].styled_dom.node_data.as_container();

    let bar = &nodes[node_with_class(&lw, VIEW_BAR_CLASS).expect("the bar")];
    let info = bar.get_accessibility_info().expect("a toolbar");
    assert!(matches!(info.role, AccessibilityRole::Toolbar));
    assert_eq!(info.accessibility_name.as_option().map(|n| n.as_str()), Some("Compose"));

    let back = &nodes[node_with_class(&lw, VIEW_BAR_BACK_CLASS).expect("the back button")];
    let info = back.get_accessibility_info().expect("a button");
    assert!(matches!(info.role, AccessibilityRole::PushButton));
    // a word of the engine: the window says "Back", in German "Zurück"
    let name = info.accessibility_name.as_option().expect("a name");
    assert!(name.is_localizable());
    assert_eq!(name.as_str(), "azul-action-back");
}

/// The first window of the app, and a view that draws its own header, have no bar and the page
/// starts under the status bar alone.
#[test]
fn a_window_that_is_not_a_view_or_has_its_own_header_has_no_bar() {
    for (pushed, decorations) in [
        (false, WindowDecorations::Normal),
        (true, WindowDecorations::NoTitle),
        (true, WindowDecorations::NoTitleAutoInject),
        (true, WindowDecorations::None),
    ] {
        let (mut lw, ws) = window(pushed, decorations);
        show(&mut lw, &ws);
        assert!(
            node_with_class(&lw, VIEW_BAR_CLASS).is_none(),
            "pushed {pushed}, {decorations:?}: no bar"
        );
        let page = rect_of(&lw, node_with_class(&lw, "page").expect("the page"));
        assert!(
            near(page.origin.y, STATUS_BAR),
            "pushed {pushed}, {decorations:?}: the page is under the status bar: {page:?}"
        );
    }
}

/// A window without controls has the title and no back button.
#[test]
fn a_view_without_controls_has_the_title_only() {
    let (mut lw, ws) = window(true, WindowDecorations::NoControls);
    show(&mut lw, &ws);
    assert!(node_with_class(&lw, VIEW_BAR_CLASS).is_some());
    assert!(node_with_class(&lw, VIEW_BAR_TITLE_CLASS).is_some());
    assert!(node_with_class(&lw, VIEW_BAR_BACK_CLASS).is_none());
    let page = rect_of(&lw, node_with_class(&lw, "page").expect("the page"));
    assert!(near(page.origin.y, STATUS_BAR + VIEW_BAR_HEIGHT), "{page:?}");
}

/// A turn of the phone (another status bar, another window size) takes the bar along: it fills the
/// top inset again, whatever it is.
#[test]
fn the_bar_follows_the_top_inset_when_the_phone_turns() {
    let (mut lw, mut ws) = window(true, WindowDecorations::Normal);
    show(&mut lw, &ws);

    // Landscape: the status bar's band is gone, the window is wide and low.
    lw.safe_area_insets = SafeAreaInsets::default();
    ws.size.dimensions = LogicalSize::new(PHONE.height, PHONE.width);
    lw.current_window_state = ws.clone();
    show(&mut lw, &ws);

    let bar = rect_of(&lw, node_with_class(&lw, VIEW_BAR_CLASS).expect("the bar"));
    assert!(near(bar.size.height, VIEW_BAR_HEIGHT), "only the row is left: {bar:?}");
    assert!(near(bar.size.width, PHONE.height), "as wide as the turned window: {bar:?}");
    let page = rect_of(&lw, node_with_class(&lw, "page").expect("the page"));
    assert!(near(page.origin.y, VIEW_BAR_HEIGHT), "{page:?}");
}

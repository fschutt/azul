//! Who a press at the top of a window belongs to, asked of laid-out pages.

use azul_core::{
    callbacks::CoreCallback,
    dom::{Dom, EventFilter, HoverEventFilter, TabIndex},
    geom::{LogicalPosition, LogicalSize},
    refany::{OptionRefAny, RefAny},
    resources::RendererResources,
    styled_dom::StyledDom,
    window::{WindowDecorations, WindowFlags, WindowFrame, WindowType},
};
use azul_css::system::{TitlebarGeometry, TitlebarReport};
use rust_fontconfig::FcFontCache;

use super::{
    press_owner, strip_height, ContentPart, CoveredPart, LastPresses, PressOwner, PressUse, TitlebarDoubleClick, WindowPart, WindowTop,
};
use crate::{
    callbacks::{CallbackInfo, ExternalSystemCallbacks},
    window::LayoutWindow,
    window_state::FullWindowState,
};

const WIDTH: f32 = 800.0;
/// The bar of a Mac, with the three buttons at the left.
const BAR: TitlebarGeometry = TitlebarGeometry { height: 28.0, left: 78.0, right: 0.0 };

extern "C" fn nothing(_: RefAny, _: CallbackInfo) -> azul_core::callbacks::Update {
    azul_core::callbacks::Update::DoNothing
}

fn hears(dom: Dom, event: HoverEventFilter) -> Dom {
    dom.with_callback(EventFilter::Hover(event), RefAny::new(()), CoreCallback { cb: nothing as usize, ctx: OptionRefAny::None })
}

fn bar_window() -> FullWindowState {
    let mut window = FullWindowState::default();
    window.size.dimensions = LogicalSize::new(WIDTH, 600.0);
    window.flags.decorations = WindowDecorations::NoTitle;
    window
}

/// A window whose page is `children`, one after the other.
fn page(children: Vec<Dom>) -> (LayoutWindow, FullWindowState) {
    let window = bar_window();
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    lw.drawn_titlebar = TitlebarReport::Measured(BAR);
    let mut body = Dom::create_body().with_css("margin: 0; padding: 0; width: 800px; height: 600px;");
    for child in children {
        body = body.with_child(child);
    }
    let styled = StyledDom::create(&mut body, azul_css::css::Css::empty());
    lw.layout_and_generate_display_list(
        styled,
        &window,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("a layout");
    (lw, window)
}

fn asked(lw: &LayoutWindow, window: &FullWindowState, x: f32, y: f32, what: PressUse) -> PressOwner {
    let mut boxes = crate::headless::CpuHitTester::new();
    boxes.rebuild_from_layout_with_gpu(&lw.layout_results, Some(&lw.gpu_state_manager));
    let at = LogicalPosition::new(x, y);
    press_owner(lw, window, &lw.boxes_under(&boxes, at), at, what)
}

fn at(children: Vec<Dom>, x: f32, y: f32) -> PressOwner {
    let (lw, window) = page(children);
    asked(&lw, &window, x, y, PressUse::Move)
}

fn a_box(css: &str) -> Dom {
    Dom::create_div().with_css(css)
}

const STRIP: PressOwner = PressOwner::Window(WindowPart::Strip);

/// A sign-in or an assistant marks nothing: its top moves the window all the same, and only its top.
#[test]
fn a_page_that_says_nothing_has_its_strip() {
    assert_eq!(at(vec![], 400.0, 10.0), STRIP);
    assert_eq!(at(vec![a_box("height: 400px;")], 400.0, 10.0), STRIP);
    assert_eq!(at(vec![a_box("height: 400px;")], 400.0, 27.0), STRIP);
    assert_eq!(at(vec![a_box("height: 400px;")], 400.0, 29.0), PressOwner::Page);
}

#[test]
fn what_answers_presses_keeps_them() {
    let small = "width: 200px; height: 24px;";
    let control = PressOwner::Content(ContentPart::Control);
    assert_eq!(at(vec![Dom::create_button_no_a11y("Reply".into()).with_css(small)], 100.0, 10.0), control);
    assert_eq!(at(vec![hears(a_box(small), HoverEventFilter::Click)], 100.0, 10.0), control);
    assert_eq!(at(vec![hears(a_box(small), HoverEventFilter::DragStart)], 100.0, 10.0), control);
    assert_eq!(at(vec![a_box(small).with_tab_index(TabIndex::Auto)], 100.0, 10.0), control);
    // a child of it too, and beside it the strip goes on
    let nested = || vec![hears(a_box(small), HoverEventFilter::Click).with_child(a_box("width: 50px; height: 20px;"))];
    assert_eq!(at(nested(), 20.0, 10.0), control);
    assert_eq!(at(nested(), 500.0, 10.0), STRIP);
    let field = a_box(small).with_contenteditable(true);
    assert_eq!(at(vec![field], 100.0, 10.0), PressOwner::Content(ContentPart::Edits));
}

/// A page that closes what is open when it is clicked, or a list one can walk through with the keys, is no control.
#[test]
fn a_surface_below_the_strip_does_not_take_it() {
    let high = "width: 800px; height: 500px;";
    assert_eq!(at(vec![hears(a_box(high), HoverEventFilter::Click)], 400.0, 10.0), STRIP);
    assert_eq!(at(vec![a_box(high).with_tab_index(TabIndex::Auto)], 400.0, 10.0), STRIP);
}

/// The divider between two panes and the edge of a sidebar are high, and narrow.
#[test]
fn a_handle_as_high_as_the_window_keeps_its_presses() {
    let handle = || vec![a_box("width: 6px; height: 500px;").with_tab_index(TabIndex::Auto)];
    assert_eq!(at(handle(), 3.0, 10.0), PressOwner::Content(ContentPart::Control));
    assert_eq!(at(handle(), 60.0, 10.0), STRIP);
}

/// The first click closes the last tab, the second one falls into the strip where the tab was.
#[test]
fn a_double_click_is_the_windows_when_both_presses_are() {
    let tab = PressOwner::Content(ContentPart::Control);
    let after = |presses: &[PressOwner]| presses.iter().fold(LastPresses::default(), |last, owner| last.and(*owner));
    assert_eq!(after(&[STRIP, STRIP]), LastPresses::TwoOfTheWindow);
    assert_eq!(after(&[tab, STRIP]), LastPresses::OneOfTheWindow);
    assert_eq!(after(&[STRIP, STRIP, PressOwner::Page]), LastPresses::ThePages);
    assert_eq!(after(&[STRIP, tab, STRIP, STRIP, STRIP]), LastPresses::TwoOfTheWindow);
}

/// A listener for the pointer alone (a tooltip, a hover colour) is no reason to keep a press.
#[test]
fn hovering_is_no_press() {
    let small = "width: 200px; height: 24px;";
    assert_eq!(at(vec![hears(a_box(small), HoverEventFilter::MouseEnter)], 100.0, 10.0), STRIP);
}

/// The nearest box that says something decides.
#[test]
fn a_page_says_what_belongs_to_the_window() {
    let bar = |inner: Dom| vec![a_box("height: 60px; -azul-app-region: drag;").with_child(inner)];
    let small = "width: 200px; height: 50px;";
    assert_eq!(at(bar(a_box(small)), 100.0, 40.0), PressOwner::Window(WindowPart::Declared));
    assert_eq!(
        at(bar(hears(a_box(small), HoverEventFilter::Click)), 100.0, 40.0),
        PressOwner::Content(ContentPart::Control)
    );
    let out = || a_box("width: 200px; height: 50px; -azul-app-region: no-drag;");
    assert_eq!(at(bar(out()), 100.0, 10.0), PressOwner::Content(ContentPart::NoDrag));
    let tab = hears(out(), HoverEventFilter::Click);
    assert_eq!(at(bar(tab), 100.0, 10.0), PressOwner::Content(ContentPart::Control));
    // a box that is part of the bar and moves the window by itself where the system does not (`Titlebar`)
    let title = hears(a_box("width: 200px; height: 50px; -azul-app-region: drag;"), HoverEventFilter::DragStart);
    assert_eq!(at(bar(title), 100.0, 10.0), PressOwner::Window(WindowPart::Declared));
}

#[test]
fn a_menu_of_the_page_comes_before_that_of_the_window() {
    let small = "width: 200px; height: 24px;";
    let (lw, window) = page(vec![hears(a_box(small), HoverEventFilter::RightMouseDown)]);
    assert_eq!(asked(&lw, &window, 100.0, 10.0, PressUse::Menu), PressOwner::Content(ContentPart::OwnMenu));
    assert_eq!(asked(&lw, &window, 100.0, 10.0, PressUse::Move), STRIP);
    assert_eq!(asked(&lw, &window, 500.0, 10.0, PressUse::Menu), STRIP);
}

#[test]
fn a_window_without_a_bar_of_its_own_has_no_strip() {
    let (lw, window) = page(vec![]);
    assert_eq!(strip_height(&lw, &window), Some(28.0));
    let without = |change: fn(&mut WindowFlags)| {
        let mut other = window.clone();
        change(&mut other.flags);
        strip_height(&lw, &other)
    };
    assert_eq!(without(|flags| flags.decorations = WindowDecorations::Normal), None);
    assert_eq!(without(|flags| flags.decorations = WindowDecorations::None), None);
    assert_eq!(without(|flags| flags.frame = WindowFrame::Fullscreen), None);
    assert_eq!(without(|flags| flags.window_type = WindowType::Menu), None);
    assert_eq!(without(|flags| flags.frame = WindowFrame::Maximized), Some(28.0));
}

/// What the gate of the scenes reads.
#[test]
fn the_top_is_measured_beside_the_buttons_of_the_window() {
    let button = hears(a_box("margin-left: 300px; width: 200px; height: 28px;"), HoverEventFilter::Click);
    let (lw, window) = page(vec![button]);
    let area = lw.titlebar_area(&window).expect("a title bar");
    let WindowTop::Strip { height, width, free, taken, covered } = lw.window_top(&window) else {
        panic!("the window has a strip");
    };
    assert_eq!((height, width), (28.0, area.width));
    let [button] = taken.as_slice() else {
        panic!("one box takes a part of it: {taken:?}");
    };
    assert_eq!(button.by, ContentPart::Control);
    assert!((button.to - button.from - 200.0).abs() <= 8.0, "{button:?}");
    assert!((free - (width - 200.0)).abs() <= 8.0, "{free}");
    assert_eq!(covered, []);
}

/// A button at the left edge of a Mac's window lies below the round buttons. A ground without words may lie there.
#[test]
fn what_the_buttons_of_the_window_cover_is_found() {
    let small = "width: 60px; height: 24px;";
    let covered = |child: Dom| {
        let (lw, window) = page(vec![child]);
        match lw.window_top(&window) {
            WindowTop::Strip { covered, .. } => covered.into_iter().map(|found| found.what).collect::<Vec<_>>(),
            WindowTop::NoStrip => panic!("the window has a strip"),
        }
    };
    assert_eq!(covered(hears(a_box(small), HoverEventFilter::Click)), [CoveredPart::Control]);
    assert_eq!(covered(a_box("height: 400px; background: red;")), []);
    assert_eq!(covered(hears(a_box("margin-left: 200px; width: 60px; height: 24px;"), HoverEventFilter::Click)), []);
}

#[test]
fn a_double_click_does_what_the_system_says() {
    let window = |frame, is_resizable| WindowFlags { frame, is_resizable, ..WindowFlags::default() };
    let zoom = TitlebarDoubleClick::Zoom;
    assert_eq!(zoom.frame_after(&window(WindowFrame::Normal, true)), Some(WindowFrame::Maximized));
    assert_eq!(zoom.frame_after(&window(WindowFrame::Maximized, true)), Some(WindowFrame::Normal));
    assert_eq!(zoom.frame_after(&window(WindowFrame::Normal, false)), None);
    assert_eq!(zoom.frame_after(&window(WindowFrame::Fullscreen, true)), None);
    let minimize = TitlebarDoubleClick::Minimize;
    assert_eq!(minimize.frame_after(&window(WindowFrame::Normal, true)), Some(WindowFrame::Minimized));
    assert_eq!(TitlebarDoubleClick::Nothing.frame_after(&window(WindowFrame::Normal, true)), None);
}

/// A page that scrolls from the upper edge of the window on passes below the round buttons, one that begins under the strip does not.
#[test]
fn a_page_that_scrolls_past_the_buttons_of_the_window_is_found() {
    let covered = |above: &str, inside: &str| {
        let list = a_box("height: 300px; overflow-y: auto;").with_child(a_box(&format!("{inside} flex-shrink: 0;")));
        let (lw, window) = page(vec![a_box(&format!("{above} flex-shrink: 0;")), list]);
        match lw.window_top(&window) {
            WindowTop::Strip { covered, .. } => covered.into_iter().map(|found| found.what).collect::<Vec<_>>(),
            WindowTop::NoStrip => panic!("the window has a strip"),
        }
    };
    assert_eq!(covered("height: 0px;", "height: 900px;"), [CoveredPart::Scrolled]);
    assert_eq!(covered("height: 0px;", "height: 200px;"), []);
    assert_eq!(covered("height: 40px;", "height: 900px;"), []);
}

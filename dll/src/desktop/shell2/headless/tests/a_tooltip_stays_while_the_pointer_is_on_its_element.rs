//! The window's tooltip, through the event pass every desktop runs: it opens once, stays while the
//! pointer moves inside its element, and goes when the pointer has left it.
//!
//! What the shells showed and hid is read from the headless window's own log of the orders it got.

use azul_core::{
    dom::{AttributeType, DomId},
    events::ProcessEventResult,
    geom::LogicalRect,
    window::CursorPosition,
};
use azul_layout::widgets::{button::Button, tooltip::Tooltip};

use super::*;

const SAVE: &str = "Saves the file";
const CARD: &str = "Drop pictures here";

/// What the page is built from: with or without the card, with this many rows before it.
#[derive(Debug, Clone, Copy)]
struct Page {
    card: bool,
    rows: usize,
}

/// `body > [div.save > Tooltip(Button "Save"), div.gap (4 px high), div.card[title] > [p, div.inside],
/// div.rest]`, the rows (of no height) before it all.
extern "C" fn page_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let page = data.downcast_ref::<Page>().map_or(Page { card: true, rows: 0 }, |page| *page);
    let text = Dom::create_text_do_not_use_without_block_level_wrapper;
    let mut dom = Dom::create_body().with_css("margin: 0;");
    for _ in 0..page.rows {
        dom.add_child(Dom::create_div());
    }
    let dom = dom
        .with_child(Dom::create_div().with_class("save".into()).with_child(
            Tooltip::new(Button::create("Save".into()).dom(), SAVE.into()).dom(),
        ))
        .with_child(Dom::create_div().with_class("gap".into()).with_css("height: 4px;"));
    let dom = if page.card {
        dom.with_child(
            Dom::create_div()
                .with_class("card".into())
                .with_css("height: 100px; padding: 10px;")
                .with_attribute(AttributeType::Title(CARD.into()))
                .with_child(Dom::create_p().with_child(text("Pictures")))
                .with_child(Dom::create_div().with_class("inside".into()).with_css("height: 30px;")),
        )
    } else {
        dom
    };
    dom.with_child(Dom::create_div().with_class("rest".into()).with_css("height: 80px;"))
}

/// Laid out, on a frozen clock.
fn page() -> HeadlessWindow {
    page_and_state().1
}

fn page_and_state() -> (Arc<RefCell<RefAny>>, HeadlessWindow) {
    azul_core::task::reset_test_clock();
    azul_core::task::freeze_test_clock();
    let state = Arc::new(RefCell::new(RefAny::new(Page { card: true, rows: 0 })));
    let mut window = make_window_with(&state, page_layout);
    window.regenerate_layout().expect("initial layout");
    window.regenerate_layout().expect("settle");
    let _ = window.common.take_regeneration();
    (state, window)
}

/// The app changes its page, and the window builds it again under the pointer.
fn rebuild(state: &Arc<RefCell<RefAny>>, window: &mut HeadlessWindow, page: Page) {
    if let Some(mut now) = state.borrow_mut().downcast_mut::<Page>() {
        *now = page;
    }
    window.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
    window.regenerate_layout().expect("the page is built again");
    let _ = window.common.take_regeneration();
}

/// The middle of `.class`.
fn middle_of(window: &HeadlessWindow, class: &str) -> (f32, f32) {
    let rect = rect_of(window, class);
    (rect.origin.x + rect.size.width / 2.0, rect.origin.y + rect.size.height / 2.0)
}

/// The left button goes down or up where the pointer is.
fn press(window: &mut HeadlessWindow, down: bool) {
    window.snapshot_window_state_baseline("headless.test.press");
    window.common.mouse_state_mut().left_down = down;
    let tier = window.process_window_events(0);
    if tier > ProcessEventResult::DoNothing {
        window.service_frame(tier);
    }
}

fn lw(window: &HeadlessWindow) -> &LayoutWindow {
    window.common.layout_window.as_ref().expect("layout window")
}

fn rect_of(window: &HeadlessWindow, class: &str) -> LogicalRect {
    let node = node_with_class(window, class).unwrap_or_else(|| panic!("no .{class}"));
    lw(window)
        .get_node_laid_out_bounds_on_screen(azul_core::dom::DomNodeId {
            dom: DomId::ROOT_ID,
            node: azul_core::styled_dom::NodeHierarchyItemId::from_crate_internal(Some(node)),
        })
        .unwrap_or_else(|| panic!(".{class} is not laid out"))
}

/// The pointer comes to `(x, y)`, as a shell reports it.
fn move_to(window: &mut HeadlessWindow, x: f32, y: f32) {
    window.snapshot_window_state_baseline("headless.test.move_to");
    let at = LogicalPosition { x, y };
    window.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(at);
    window.update_hit_test_at(at);
    let tier = window.process_window_events(0);
    if tier > ProcessEventResult::DoNothing {
        window.service_frame(tier);
    }
}

/// `ms` of the test clock, in steps of 10 ms, with the timers that are due.
fn wait(window: &mut HeadlessWindow, ms: u64) {
    for _ in 0..ms / 10 {
        let _ = azul_core::task::advance_test_clock_ms(10);
        let _ = window.process_timers_and_threads();
    }
}

fn under_the_pointer(window: &HeadlessWindow) -> Option<azul_core::dom::DomNodeId> {
    lw(window).hover_manager.current_hover_node_full()
}

/// The tip of a widget (its handlers show it on `MouseEnter`): the pointer goes from the button's
/// padding to its label, and the tip stays.
#[test]
fn a_widgets_tooltip_stays_when_the_pointer_reaches_the_label() {
    let mut window = page();
    let button = rect_of(&window, "__azul-native-button");
    let y = button.origin.y + button.size.height / 2.0;

    move_to(&mut window, button.origin.x + 2.0, y);
    let padding = under_the_pointer(&window);
    wait(&mut window, 1000);
    assert_eq!(window.tooltip_log, [format!("show {SAVE}")], "the pointer rested on the button");

    move_to(&mut window, button.origin.x + button.size.width / 2.0, y);
    assert_ne!(under_the_pointer(&window), padding, "harness: the pointer is on another node");
    wait(&mut window, 1000);
    assert_eq!(
        window.tooltip_log,
        [format!("show {SAVE}")],
        "the pointer moved inside of the button: its tooltip was taken away or shown again"
    );
}

/// The tip of a title: over the box, its text and its other child, with a layout between any two moves.
#[test]
fn a_titles_tooltip_holds_still_through_moves_and_layouts() {
    let mut window = page();
    let card = rect_of(&window, "card");
    move_to(&mut window, card.origin.x + 4.0, card.origin.y + 4.0);
    wait(&mut window, 1000);
    let shown = [format!("show {CARD}")];
    assert_eq!(window.tooltip_log, shown);
    let stands = lw(&window).tooltip.visible_placement().copied();

    let mut nodes = std::collections::BTreeSet::new();
    for step in 0..60_u8 {
        let part = f32::from(step) / 60.0;
        let (x, y) = (card.size.width * part, card.size.height * part);
        move_to(&mut window, card.origin.x + x, card.origin.y + y);
        nodes.insert(under_the_pointer(&window));
        window.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        window.regenerate_layout().expect("a layout under the pointer");
        wait(&mut window, 20);
    }
    assert!(nodes.len() >= 3, "harness: over the box and what is in it: {nodes:?}");
    assert_eq!(window.tooltip_log, shown, "it flickered");
    assert_eq!(lw(&window).tooltip.visible_placement().copied(), stands, "it moved with the pointer");
}

/// The Tooltip widget keeps its text in the page for a screen reader, and it takes no room there: what
/// lies under the button, where that text would stand, hears the pointer.
#[test]
fn the_text_of_a_widgets_tooltip_takes_the_pointer_from_nothing() {
    let mut window = page();
    let card = rect_of(&window, "card");
    move_to(&mut window, card.origin.x + 4.0, card.origin.y + 4.0);
    let under = under_the_pointer(&window).and_then(|node| node.node.into_crate_internal());
    assert_eq!(under, node_with_class(&window, "card"), "the card's own padding");
}

/// From the button over the gap to the card: one tip in the place of the other, and no blink.
#[test]
fn from_one_element_to_the_next_the_tooltip_changes_in_place() {
    let mut window = page();
    let (x, y) = middle_of(&window, "__azul-native-tooltip");
    move_to(&mut window, x, y);
    wait(&mut window, 600);
    let (_, gap) = middle_of(&window, "gap");
    move_to(&mut window, x, gap);
    wait(&mut window, 50);
    let (_, card) = middle_of(&window, "inside");
    move_to(&mut window, x, card);
    assert_eq!(window.tooltip_log, [format!("show {SAVE}"), format!("show {CARD}")]);
    let (_, rest) = middle_of(&window, "rest");
    move_to(&mut window, x, rest);
    wait(&mut window, 50);
    assert_eq!(window.tooltip_log.len(), 2, "it stays a moment");
    wait(&mut window, 100);
    assert_eq!(window.tooltip_log.back().map(String::as_str), Some("hide"));
    assert_eq!(window.tooltip_log.len(), 3);
}

/// A press takes it away, and the still pointer does not bring it back.
#[test]
fn a_press_takes_the_tooltip_away_for_good() {
    let mut window = page();
    let (x, y) = middle_of(&window, "inside");
    move_to(&mut window, x, y);
    wait(&mut window, 600);
    press(&mut window, true);
    assert_eq!(window.tooltip_log, [format!("show {CARD}"), "hide".to_string()]);
    press(&mut window, false);
    move_to(&mut window, x + 9.0, y);
    wait(&mut window, 3000);
    assert_eq!(window.tooltip_log.len(), 2, "{:?}", window.tooltip_log);
}

/// The page is built again under a still pointer: the element that is still there keeps its tip under
/// its new number, the one that is gone takes it along, without a move of the pointer.
#[test]
fn a_rebuilt_page_keeps_the_tooltip_only_while_its_element_is_there() {
    let (state, mut window) = page_and_state();
    let (x, y) = middle_of(&window, "inside");
    move_to(&mut window, x, y);
    wait(&mut window, 600);
    rebuild(&state, &mut window, Page { card: true, rows: 3 });
    wait(&mut window, 1000);
    assert_eq!(window.tooltip_log, [format!("show {CARD}")]);
    rebuild(&state, &mut window, Page { card: false, rows: 3 });
    assert_eq!(window.tooltip_log.back().map(String::as_str), Some("hide"));
}

/// The timer of the tooltip runs for the delay and rests while the tip is open.
#[test]
fn an_open_tooltip_wakes_nobody() {
    let mut window = page();
    let (x, y) = middle_of(&window, "inside");
    move_to(&mut window, x, y);
    let running = |window: &HeadlessWindow| {
        lw(window).timers.contains_key(&azul_core::task::TOOLTIP_DELAY_TIMER_ID)
    };
    assert!(running(&window), "the delay");
    wait(&mut window, 600);
    assert!(!running(&window), "the tip is open: nothing is due");
}

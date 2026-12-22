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

/// `body > [div.save > Tooltip(Button "Save"), div.gap (4 px high), div.card[title] > [p, div.inside],
/// div.rest]`.
extern "C" fn page_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let text = Dom::create_text_do_not_use_without_block_level_wrapper;
    Dom::create_body()
        .with_css("margin: 0;")
        .with_child(Dom::create_div().with_class("save".into()).with_child(
            Tooltip::new(Button::create("Save".into()).dom(), SAVE.into()).dom(),
        ))
        .with_child(Dom::create_div().with_class("gap".into()).with_css("height: 4px;"))
        .with_child(
            Dom::create_div()
                .with_class("card".into())
                .with_css("height: 100px; padding: 10px;")
                .with_attribute(AttributeType::Title(CARD.into()))
                .with_child(Dom::create_p().with_child(text("Pictures")))
                .with_child(Dom::create_div().with_class("inside".into()).with_css("height: 30px;")),
        )
        .with_child(Dom::create_div().with_class("rest".into()).with_css("height: 80px;"))
}

/// Laid out, on a frozen clock.
fn page() -> HeadlessWindow {
    azul_core::task::reset_test_clock();
    azul_core::task::freeze_test_clock();
    let state = Arc::new(RefCell::new(RefAny::new(())));
    let mut window = make_window_with(&state, page_layout);
    window.regenerate_layout().expect("initial layout");
    window.regenerate_layout().expect("settle");
    let _ = window.common.take_regeneration();
    window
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
    // (the old code also sends a `hide` for a window that shows nothing, as the pointer comes)
    assert_eq!(window.tooltip_log.last(), Some(&format!("show {SAVE}")), "the pointer rested on the button");
    window.tooltip_log.clear();

    move_to(&mut window, button.origin.x + button.size.width / 2.0, y);
    assert_ne!(under_the_pointer(&window), padding, "harness: the pointer is on another node");
    wait(&mut window, 1000);
    assert!(
        window.tooltip_log.is_empty(),
        "the pointer moved inside of the button, and its tooltip was told: {:?}",
        window.tooltip_log
    );
}

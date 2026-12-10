//! The keyboard that was up for a text field goes down when the rebuild leaves the focus on a node that is
//! not a field.
//!
//! On a phone a page can replace the page whose field was typed into (a meeting's page replaces the start
//! page whose Join field held the link). The focus-driven path takes the keyboard down only when the focus
//! moves; a focus that was dropped with its node, or carried over to a node that takes no text, left the
//! keyboard over the new page (AzMeet on the Android emulator: the call's controls under the keyboard).

use super::*;

/// What the page shows.
#[derive(Debug, Clone, Copy)]
enum Page {
    /// A field that asks for the focus.
    Field,
    /// A label where the field was: the same place in the tree, a node that takes no text.
    Label,
    /// Nothing where the field was.
    Empty,
}

/// `body(0) > div[contenteditable, autofocus](1) > "Dear"` | `body(0) > div(1)` | `body(0)`.
extern "C" fn page_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    use azul_core::dom::AttributeType;
    let page = data.downcast_ref::<Page>().map_or(Page::Field, |p| *p);
    match page {
        Page::Field => Dom::create_body().with_child(
            Dom::create_div()
                .with_contenteditable(true)
                .with_attribute(AttributeType::Autofocus)
                .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("Dear")),
        ),
        Page::Label => Dom::create_body().with_child(Dom::create_div().with_css("height: 20px;")),
        Page::Empty => Dom::create_body(),
    }
}

fn show(state: &Arc<RefCell<RefAny>>, page: Page) {
    let mut g = state.borrow_mut();
    let r: &mut RefAny = &mut g;
    if let Some(mut now) = r.downcast_mut::<Page>() {
        *now = page;
    };
}

/// The window on the page with the field, its caret blinking, the shell's drain of the keyboard request done.
fn window_with_the_field(state: &Arc<RefCell<RefAny>>) -> HeadlessWindow {
    let mut window = make_window_with(state, page_layout);
    window.regenerate_layout().expect("the page with the field");
    let lw = window.common.layout_window.as_mut().expect("the window has a layout");
    assert!(lw.focus_manager.get_focused_node().is_some(), "the field has the focus");
    assert!(lw.focus_is_editable(), "and it takes text");
    assert!(lw.text_edit_manager.blink.is_blink_timer_active(), "and a caret that blinks");
    let _ = lw.text_edit_manager.take_soft_keyboard_request();
    window
}

#[test]
fn a_field_that_a_rebuild_removes_takes_the_keyboard_with_it() {
    let state = Arc::new(RefCell::new(RefAny::new(Page::Field)));
    let mut window = window_with_the_field(&state);

    show(&state, Page::Empty);
    window.regenerate_layout().expect("the page without the field");
    let lw = window.common.layout_window.as_mut().expect("the window has a layout");
    assert!(lw.focus_manager.get_focused_node().is_none(), "the field is gone, so is the focus");
    assert_eq!(
        lw.text_edit_manager.take_soft_keyboard_request(),
        Some(false),
        "the keyboard that was up for the field goes down with it"
    );
    assert!(!lw.text_edit_manager.blink.is_blink_timer_active(), "and the caret stops blinking");
}

#[test]
fn a_focus_that_a_rebuild_carries_to_a_label_takes_the_keyboard_with_it() {
    let state = Arc::new(RefCell::new(RefAny::new(Page::Field)));
    let mut window = window_with_the_field(&state);

    show(&state, Page::Label);
    window.regenerate_layout().expect("the page with a label");
    let lw = window.common.layout_window.as_mut().expect("the window has a layout");
    assert!(!lw.focus_is_editable(), "whatever holds the focus now takes no text");
    assert_eq!(
        lw.text_edit_manager.take_soft_keyboard_request(),
        Some(false),
        "the keyboard that was up for the field goes down"
    );
    assert!(!lw.text_edit_manager.blink.is_blink_timer_active(), "and the caret stops blinking");
}

#[test]
fn a_rebuild_that_keeps_the_field_leaves_the_keyboard_alone() {
    let state = Arc::new(RefCell::new(RefAny::new(Page::Field)));
    let mut window = window_with_the_field(&state);

    window.regenerate_layout().expect("an unrelated rebuild");
    let lw = window.common.layout_window.as_mut().expect("the window has a layout");
    assert_eq!(
        lw.text_edit_manager.take_soft_keyboard_request(),
        None,
        "the field stayed, so the keyboard is not asked to move"
    );
    assert!(lw.text_edit_manager.blink.is_blink_timer_active(), "and its caret still blinks");
}

#[test]
fn a_focus_that_an_app_clears_takes_the_keyboard_with_it() {
    let state = Arc::new(RefCell::new(RefAny::new(Page::Field)));
    let mut window = window_with_the_field(&state);

    let lw = window.common.layout_window.as_mut().expect("the window has a layout");
    let ws = lw.current_window_state.clone();
    lw.focus_manager.set_focused_node(None);
    let action = lw.handle_focus_change_for_cursor_blink(None, &ws);
    assert!(
        matches!(action, azul_layout::CursorBlinkTimerAction::Stop),
        "the caret of the field stops"
    );
    assert_eq!(
        lw.text_edit_manager.take_soft_keyboard_request(),
        Some(false),
        "the keyboard that was up for the field goes down, whichever shell path moved the focus"
    );
}

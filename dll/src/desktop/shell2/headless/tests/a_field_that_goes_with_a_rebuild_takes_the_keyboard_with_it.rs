//! The keyboard that was up for a text field goes down when the rebuild removes the field.
//!
//! On a phone a page can replace the page whose field was typed into (a meeting's page replaces
//! the start page whose Join field held the link). The focus-driven path takes the keyboard down
//! only when the focus moves; a focus that was dropped because its node is gone left the keyboard
//! over the new page (AzMeet on the Android emulator: the call's controls under the keyboard).

use super::*;

/// Whether the page holds the field.
#[derive(Debug, Clone, Copy)]
struct Page {
    field: bool,
}

/// `body(0) > div[contenteditable, autofocus](1) > "Dear"` while the field is on the page,
/// `body(0) > div(1)` (a label that takes no focus) after.
extern "C" fn page_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    use azul_core::dom::AttributeType;
    let field = data.downcast_ref::<Page>().is_some_and(|p| p.field);
    if field {
        return Dom::create_body().with_child(
            Dom::create_div()
                .with_contenteditable(true)
                .with_attribute(AttributeType::Autofocus)
                .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("Dear")),
        );
    }
    Dom::create_body().with_child(Dom::create_div().with_css("height: 20px;"))
}

fn set_field(state: &Arc<RefCell<RefAny>>, field: bool) {
    let mut g = state.borrow_mut();
    let r: &mut RefAny = &mut g;
    if let Some(mut page) = r.downcast_mut::<Page>() {
        page.field = field;
    };
}

#[test]
fn a_field_that_goes_with_a_rebuild_takes_the_keyboard_with_it() {
    let state = Arc::new(RefCell::new(RefAny::new(Page { field: true })));
    let mut window = make_window_with(&state, page_layout);
    window.regenerate_layout().expect("the page with the field");
    {
        let lw = window.common.layout_window.as_mut().expect("the window has a layout");
        assert!(lw.focus_manager.get_focused_node().is_some(), "the field has the focus");
        assert!(lw.text_edit_manager.blink.is_blink_timer_active(), "and a caret that blinks");
        // what the shell has drained by now
        let _ = lw.text_edit_manager.take_soft_keyboard_request();
    }

    set_field(&state, false);
    window.regenerate_layout().expect("the page without the field");
    let lw = window.common.layout_window.as_mut().expect("the window has a layout");
    assert!(lw.focus_manager.get_focused_node().is_none(), "the field is gone, so is the focus");
    assert_eq!(
        lw.text_edit_manager.take_soft_keyboard_request(),
        Some(false),
        "the keyboard that was up for the field goes down with it"
    );
}

#[test]
fn a_rebuild_that_keeps_the_field_leaves_the_keyboard_alone() {
    let state = Arc::new(RefCell::new(RefAny::new(Page { field: true })));
    let mut window = make_window_with(&state, page_layout);
    window.regenerate_layout().expect("the page with the field");
    {
        let lw = window.common.layout_window.as_mut().expect("the window has a layout");
        let _ = lw.text_edit_manager.take_soft_keyboard_request();
    }
    window.regenerate_layout().expect("an unrelated rebuild");
    let lw = window.common.layout_window.as_mut().expect("the window has a layout");
    assert_eq!(
        lw.text_edit_manager.take_soft_keyboard_request(),
        None,
        "the field stayed, so the keyboard is not asked to move"
    );
}

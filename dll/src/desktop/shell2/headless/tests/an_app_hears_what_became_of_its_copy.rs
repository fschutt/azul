//! An app that copies hears what became of it (S0857).
//!
//! `CallbackInfo::set_clipboard_content` only asks, and what the system said about the copy was dropped: every app said "Copied"
//! where it asked, also for a copy that the clipboard refused. A recovery code of AzDrive was gone from the screen and was
//! nowhere else.
//!
//! The page has a sheet that is open, and it listens at its body, as an app does. A copy is applied as the shell applies the
//! one of a callback (`apply_user_change`), and the pass after it is the one that the timer of the capability pump runs.

use super::*;
use azul_core::{
    callbacks::{CoreCallback, LayoutCallbackInfo, Update},
    clipboard::{CopyAnswer, CopyRefusal},
    dom::{DomNodeId, NodeData, NodeType},
    events::{EventFilter, ProcessEventResult, WindowEventFilter},
    task::CAPABILITY_PUMP_TIMER_ID,
    transient::{TransientAnchor, TransientDismiss, TransientWindowConfig},
};
use azul_layout::{
    callbacks::{CallbackChange, CallbackInfo},
    managers::{clipboard::CopyReceipt, selection::ClipboardContent},
};

/// What the app heard: the answer that each event brought.
#[derive(Default)]
struct Heard {
    answers: Vec<Option<CopyAnswer>>,
}

extern "C" fn on_copy_answered(mut data: RefAny, info: CallbackInfo) -> Update {
    let answer = info.get_copy_answer();
    if let Some(mut heard) = data.downcast_mut::<Heard>() {
        heard.answers.push(answer);
    }
    Update::DoNothing
}

extern "C" fn page(data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let sheet = Dom::create_from_data(NodeData::create_node(NodeType::TransientWindow(
        TransientWindowConfig::opened()
            .with_anchor(TransientAnchor::Bottom)
            .with_dismiss(TransientDismiss::None),
    )))
    .with_child(Dom::create_div().with_css("width: 200px; height: 150px;"));
    Dom::create_body()
        .with_callback(
            EventFilter::Window(WindowEventFilter::CopyAnswered),
            data,
            CoreCallback {
                cb: on_copy_answered as usize,
                ctx: azul_core::refany::OptionRefAny::None,
            },
        )
        .with_child(
            Dom::create_div()
                .with_css("height: 40px; width: 120px;")
                .with_child(sheet),
        )
}

fn settled(says: ClipboardSays) -> (Arc<RefCell<RefAny>>, HeadlessWindow) {
    let state = Arc::new(RefCell::new(RefAny::new(Heard::default())));
    let mut window = make_window_sized(&state, page, 800.0, 600.0);
    window.clipboard_says = says;
    window.regenerate_layout().expect("the first layout");
    let _ = window.common.take_regeneration();
    (state, window)
}

fn heard(state: &Arc<RefCell<RefAny>>) -> Vec<Option<CopyAnswer>> {
    let mut state = state.borrow_mut();
    let heard = state.downcast_ref::<Heard>().expect("the state of the app");
    heard.answers.clone()
}

fn text(text: &str) -> ClipboardContent {
    ClipboardContent {
        plain_text: text.into(),
        ..ClipboardContent::default()
    }
}

/// A callback of `window` copies `content`.
fn copy(window: &mut HeadlessWindow, content: ClipboardContent) {
    let result = window.apply_user_change(&CallbackChange::SetCopyContent {
        target: DomNodeId::ROOT,
        content,
    });
    assert_eq!(result, ProcessEventResult::DoNothing);
}

/// The pass that the timer runs.
fn pass(window: &mut HeadlessWindow) {
    window.snapshot_window_state_baseline("headless.test.copy_answer");
    let result = window.process_window_events(0);
    window.service_frame(result);
}

fn a_pass_will_come(window: &HeadlessWindow) -> bool {
    let lw = window
        .common
        .layout_window
        .as_ref()
        .expect("a layout window");
    lw.timers.contains_key(&CAPABILITY_PUMP_TIMER_ID)
}

fn says(at_once: Published) -> ClipboardSays {
    ClipboardSays {
        at_once,
        later: at_once,
    }
}

/// Mutation: `publish_app_copy` drops the outcome again: nothing is heard.
#[test]
fn every_outcome_of_a_copy_is_heard_once() {
    for (published, answer) in [
        (Published::Done, CopyAnswer::Accepted),
        (Published::Unmarked, CopyAnswer::AcceptedUnmarked),
        (Published::Refused, CopyAnswer::Refused(CopyRefusal::System)),
        (Published::NotKnown, CopyAnswer::NotKnown),
    ] {
        let (state, mut window) = settled(says(published));
        copy(&mut window, text("a recovery code"));
        assert!(
            heard(&state).is_empty(),
            "{published:?}: the callback that copies has not returned"
        );
        assert!(
            a_pass_will_come(&window),
            "{published:?}: an idle window runs no pass by itself"
        );
        pass(&mut window);
        assert_eq!(heard(&state), [Some(answer)], "{published:?}");
        pass(&mut window);
        assert_eq!(heard(&state), [Some(answer)], "{published:?} is told once");
    }
}

/// Wayland and iOS answer in a later turn of their loop.
///
/// Mutation: `settle_waiting_copy` is not called: the second pass brings nothing.
#[test]
fn a_late_answer_is_heard_when_it_comes() {
    let silent = Published::NotYet(CopyReceipt(3));
    for (later, answer) in [
        (Published::Done, CopyAnswer::Accepted),
        (Published::Refused, CopyAnswer::Refused(CopyRefusal::System)),
    ] {
        let (state, mut window) = settled(says(silent));
        copy(&mut window, text("a link"));
        pass(&mut window);
        assert!(heard(&state).is_empty(), "the system has said nothing yet");
        assert!(a_pass_will_come(&window), "somebody has to ask again");
        window.clipboard_says.later = later;
        pass(&mut window);
        assert_eq!(heard(&state), [Some(answer)]);
    }
}

/// A password is taken off the clipboard a minute after it was copied.
#[test]
fn an_emptied_clipboard_is_no_copy() {
    let (state, mut window) = settled(ClipboardSays::default());
    copy(&mut window, ClipboardContent::default());
    pass(&mut window);
    assert!(heard(&state).is_empty());
    let held = window.clipboard.lock().expect("the clipboard").clone();
    assert!(
        held.is_some(),
        "an empty text was written over what stood there"
    );
}

/// A button in a sheet copies. The sheet is a window of its own and only a part of the page, and the app listens at the page.
///
/// Mutation: `tell_app_copy` without `post_app_copy`: the page hears nothing.
#[test]
fn a_copy_in_a_popup_is_answered_in_the_window_that_opened_it() {
    let (state, mut window) = settled(ClipboardSays::default());
    for _ in 0..3 {
        window.pump_once(true);
        window.pump_children();
    }
    assert_eq!(window.children.len(), 1, "the sheet is open");
    copy(&mut window.children[0], text("a link"));
    // The turn in which the page takes over what its sheet handed it, and the pass of the timer.
    window.pump_once(true);
    pass(&mut window);
    assert_eq!(heard(&state), [Some(CopyAnswer::Accepted)]);
    pass(&mut window.children[0]);
    assert_eq!(heard(&state).len(), 1, "one copy, one answer");
}

//! A lock, a sleep or a phone's background reaches the app as `SessionChange` events, one per
//! change, and `Resumed` is told before the first frame after it is made: what the app takes off the
//! page (it signs out) is in no picture.

use azul_core::{
    callbacks::{CoreCallback, Update},
    dom::DomId,
    events::{ApplicationEventFilter, EventFilter, SessionChange},
};
use azul_layout::managers::suspend::SuspendCause;

use super::*;

/// The page of an app that signs out on `Resumed`, and what it was told.
struct SignedIn {
    here: bool,
    heard: Vec<(SessionChange, u64)>,
}

extern "C" fn page(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let here = data.downcast_ref::<SignedIn>().is_some_and(|s| s.here);
    let text = if here { "the secret page" } else { "sign in" };
    Dom::create_body()
        .with_callback(
            EventFilter::Application(ApplicationEventFilter::SessionChange),
            data.clone(),
            CoreCallback {
                cb: on_session as usize,
                ctx: azul_core::refany::OptionRefAny::None,
            },
        )
        .with_child(Dom::create_div().with_child(
            Dom::create_text_do_not_use_without_block_level_wrapper(text),
        ))
}

extern "C" fn on_session(mut data: RefAny, info: azul_layout::callbacks::CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<SignedIn>() else {
        return Update::DoNothing;
    };
    let Some(change) = info.get_session_change().into_option() else {
        return Update::DoNothing;
    };
    s.heard.push((change, info.get_suspended_ms()));
    if change == SessionChange::Resumed && info.get_suspended_ms() > 5000 {
        s.here = false;
        return Update::RefreshDom;
    }
    Update::DoNothing
}

fn window() -> (Arc<RefCell<RefAny>>, HeadlessWindow) {
    let state = Arc::new(RefCell::new(RefAny::new(SignedIn {
        here: true,
        heard: Vec::new(),
    })));
    let mut window = make_window_with(&state, page);
    window.regenerate_layout().expect("the first layout");
    window.regenerate_layout().expect("the second layout");
    let _ = window.common.take_regeneration();
    (state, window)
}

fn heard(state: &Arc<RefCell<RefAny>>) -> Vec<SessionChange> {
    let mut data = state.borrow().clone();
    let s = data.downcast_ref::<SignedIn>().expect("the state");
    s.heard.iter().map(|(change, _)| *change).collect()
}

fn session(window: &HeadlessWindow) -> azul_layout::managers::device_events::SessionLog {
    let lw = window.common.layout_window.as_ref().expect("layout window");
    lw.app_services.session.clone()
}

/// The text of the page the window has laid out.
fn shown(window: &HeadlessWindow) -> String {
    let lw = window.common.layout_window.as_ref().expect("layout window");
    let result = lw.layout_results.get(&DomId::ROOT_ID).expect("a layout");
    result
        .styled_dom
        .node_data
        .as_ref()
        .iter()
        .filter_map(|n| match n.get_node_type() {
            azul_core::dom::NodeType::Text(t) => Some(t.as_str().to_string()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_frame_after_a_resume_is_made_after_the_app_heard_of_it() {
    let (state, mut window) = window();
    assert!(shown(&window).contains("secret"), "premise: signed in");
    session(&window).play_suspension(6000);
    // Nothing but a repaint is asked for: the frame looks at the session by itself.
    window.service_frame(azul_core::events::ProcessEventResult::ShouldReRenderCurrentWindow);
    assert_eq!(heard(&state), [SessionChange::Suspended, SessionChange::Resumed]);
    assert_eq!(shown(&window), "sign in", "the frame shows what the app made of the resume");
}

#[test]
fn a_short_absence_is_told_with_its_length_and_changes_nothing() {
    let (state, mut window) = window();
    session(&window).play_suspension(800);
    window.service_frame(azul_core::events::ProcessEventResult::ShouldReRenderCurrentWindow);
    assert_eq!(heard(&state).len(), 2);
    let mut data = state.borrow().clone();
    let told = data.downcast_ref::<SignedIn>().expect("the state").heard[1];
    assert_eq!(told, (SessionChange::Resumed, 800));
    assert!(shown(&window).contains("secret"));
}

/// The screen was locked and unlocked while the app's loop slept: a password manager that locks on
/// `Locked` hears it. All changes of one pass were told with the last one's name.
#[test]
fn a_lock_and_an_unlock_in_one_turn_are_told_apart() {
    let (state, mut window) = window();
    let log = session(&window);
    log.push(SessionChange::Locked);
    log.push(SessionChange::Unlocked);
    let _ = window.hear_session_changes();
    assert_eq!(
        heard(&state),
        [
            SessionChange::Locked,
            SessionChange::Suspended,
            SessionChange::Unlocked,
            SessionChange::Resumed
        ]
    );
    let _ = window.hear_session_changes();
    assert_eq!(heard(&state).len(), 4, "once");
}

#[test]
fn a_phone_that_comes_back_from_the_background_is_told_at_once() {
    let (state, mut window) = window();
    let _ = crate::desktop::lifecycle::background(&mut window, true);
    assert_eq!(heard(&state), [SessionChange::Suspended]);
    session(&window).suspend(SuspendCause::ScreensOff, true);
    let _ = crate::desktop::lifecycle::background(&mut window, false);
    assert_eq!(heard(&state).len(), 1, "its screen is still off");
    session(&window).suspend(SuspendCause::ScreensOff, false);
    let _ = window.hear_session_changes();
    assert_eq!(heard(&state), [SessionChange::Suspended, SessionChange::Resumed]);
}

/// A window without the focus, or minimised, is not suspended.
#[test]
fn a_window_that_lost_the_focus_is_not_suspended() {
    let (state, mut window) = window();
    window.snapshot_window_state_baseline("test.blur");
    window.common.update_unsynced_state(|ws| ws.window_focused = false);
    let _ = window.process_window_events(0);
    assert!(heard(&state).is_empty());
    assert_eq!(session(&window).suspended_for_ms(), None);
}

/// Android stops the app while its own file picker is on the screen. The request that waits for its answer keeps the person
/// signed in; without one the same stop is an absence.
#[test]
fn an_app_that_waits_for_its_file_picker_was_not_left() {
    let (state, mut window) = window();
    let pickers = window
        .common
        .layout_window
        .as_ref()
        .expect("layout window")
        .app_services
        .pickers
        .clone();
    let request = pickers
        .register("a file, please")
        .expect("room for one request");
    let _ = crate::desktop::lifecycle::stopped(&mut window);
    let _ = crate::desktop::lifecycle::background(&mut window, false);
    assert!(heard(&state).is_empty(), "the person looked for a file");

    assert_eq!(pickers.take::<&str>(request), Some("a file, please"));
    let _ = crate::desktop::lifecycle::stopped(&mut window);
    assert_eq!(
        heard(&state),
        [SessionChange::Suspended],
        "nothing waits: the person is at another app"
    );
}

/// The two phones differ: Android's picker covers the app, the one of iOS is a sheet inside it.
#[test]
fn only_android_asks_for_an_open_picker_when_it_leaves_the_screen() {
    let android = include_str!("../../android/mod.rs");
    let stop = android
        .split("MainEvent::Stop => {")
        .nth(1)
        .expect("the arm for Stop");
    let stop = stop.split("MainEvent::").next().unwrap_or_default();
    assert!(stop.contains("lifecycle::stopped(window)"), "{stop}");
    let ios = include_str!("../../ios/mod.rs");
    assert!(ios.contains("lifecycle::background(window, true)"));
    assert!(!ios.contains("lifecycle::stopped("));
}

/// The phone is put away with the picker open.
#[test]
fn the_screen_that_goes_off_behind_the_file_picker_is_an_absence() {
    let (state, mut window) = window();
    let services = window
        .common
        .layout_window
        .as_ref()
        .expect("layout window")
        .app_services
        .clone();
    let _request = services
        .pickers
        .register("a file, please")
        .expect("room for one request");
    let _ = crate::desktop::lifecycle::stopped(&mut window);
    services.session.screen_went_off();
    let _ = window.hear_session_changes();
    assert_eq!(heard(&state), [SessionChange::Suspended]);
    let _ = crate::desktop::lifecycle::background(&mut window, false);
    assert_eq!(
        heard(&state),
        [SessionChange::Suspended, SessionChange::Resumed]
    );

    // the activity asks the system for the screen, and its call has an answer in Rust
    let java = include_str!("../../../../../../scripts/android/AzulActivity.java");
    assert!(java.contains("new IntentFilter(Intent.ACTION_SCREEN_OFF)"));
    assert!(java.contains("native void nativeOnScreenOff()"));
    assert!(include_str!("../../android/bridge.rs")
        .contains("fn Java_com_azul_app_AzulActivity_nativeOnScreenOff("));
}

/// Android's browser covers the app for a sign-in that the app began. The dark screen ends that hold too.
#[test]
fn an_app_that_waits_for_a_sign_in_in_the_browser_was_not_left() {
    let (state, mut window) = window();
    let log = session(&window);
    let sign_in = azul_layout::managers::device_events::BrowserSignIn::new(&log);
    let _ = crate::desktop::lifecycle::stopped(&mut window);
    let _ = crate::desktop::lifecycle::background(&mut window, false);
    assert!(heard(&state).is_empty(), "the person signed in");

    let _ = crate::desktop::lifecycle::stopped(&mut window);
    log.screen_went_off();
    let _ = crate::desktop::lifecycle::background(&mut window, false);
    assert_eq!(
        heard(&state),
        [SessionChange::Suspended, SessionChange::Resumed],
        "put away"
    );

    drop(sign_in);
    let _ = crate::desktop::lifecycle::stopped(&mut window);
    assert_eq!(
        heard(&state).len(),
        3,
        "nothing waits: the person is at another app"
    );
}

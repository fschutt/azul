//! Home, a call, the notification shade: the window of a phone's app loses the focus like a desktop window does, so an
//! app that announces messages only while nobody looks at it (AzChat, AzMeet, AzMail) announces them.

use azul_core::{
    callbacks::{CoreCallback, Update},
    events::{EventFilter, WindowEventFilter},
};

use super::*;

#[derive(Default)]
struct Heard {
    came: usize,
    went: usize,
}

fn told(data: &RefAny, came: bool) -> (EventFilter, RefAny, CoreCallback) {
    let (filter, cb) = if came {
        (WindowEventFilter::WindowFocusReceived, on_come as usize)
    } else {
        (WindowEventFilter::WindowFocusLost, on_go as usize)
    };
    let callback = CoreCallback {
        cb,
        ctx: azul_core::refany::OptionRefAny::None,
    };
    (EventFilter::Window(filter), data.clone(), callback)
}

extern "C" fn page(data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let mut body = Dom::create_body();
    for came in [true, false] {
        let (filter, data, callback) = told(&data, came);
        body = body.with_callback(filter, data, callback);
    }
    body
}

extern "C" fn on_come(mut data: RefAny, _info: azul_layout::callbacks::CallbackInfo) -> Update {
    if let Some(mut heard) = data.downcast_mut::<Heard>() {
        heard.came += 1;
    }
    Update::DoNothing
}

extern "C" fn on_go(mut data: RefAny, _info: azul_layout::callbacks::CallbackInfo) -> Update {
    if let Some(mut heard) = data.downcast_mut::<Heard>() {
        heard.went += 1;
    }
    Update::DoNothing
}

fn window() -> (Arc<RefCell<RefAny>>, HeadlessWindow) {
    let state = Arc::new(RefCell::new(RefAny::new(Heard::default())));
    let mut window = make_window_with(&state, page);
    window.regenerate_layout().expect("the first layout");
    let _ = window.common.take_regeneration();
    (state, window)
}

fn heard(state: &Arc<RefCell<RefAny>>) -> (usize, usize) {
    let mut data = state.borrow().clone();
    let heard = data.downcast_ref::<Heard>().expect("the state");
    (heard.came, heard.went)
}

#[test]
fn the_app_is_told_once_when_the_person_goes_and_once_when_they_are_back() {
    let (state, mut window) = window();
    let _ = crate::desktop::lifecycle::in_front(&mut window, true);
    assert_eq!(heard(&state), (0, 0), "it starts in front: nothing changed");
    let _ = crate::desktop::lifecycle::in_front(&mut window, false);
    let _ = crate::desktop::lifecycle::in_front(&mut window, false);
    assert_eq!(heard(&state), (0, 1));
    let now = window.common.current_window_state();
    assert!(!now.window_focused && !now.flags.has_focus && !now.is_window_active(), "both flags apps read");
    let _ = crate::desktop::lifecycle::in_front(&mut window, true);
    assert_eq!(heard(&state), (1, 1));
    assert!(window.common.current_window_state().is_window_active());
}

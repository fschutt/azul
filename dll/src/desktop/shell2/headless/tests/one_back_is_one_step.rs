//! The system's BACK is one step in the app: the first handler that takes the key is the last one that hears it. A keyboard's Escape
//! goes on to everybody who asked for it.

use azul_core::{
    callbacks::{CoreCallback, Update},
    events::{EventFilter, WindowEventFilter},
    window::VirtualKeyCode,
};
use azul_layout::callbacks::CallbackInfo;

use super::*;
use crate::desktop::shell2::common::event::{BackOutcome, PlatformWindow};

/// Which handlers heard the key, and which of them takes it.
struct Steps {
    heard: Vec<&'static str>,
    taker: &'static str,
}

fn hear(data: &mut RefAny, info: &mut CallbackInfo, who: &'static str) -> Update {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    if let Some(mut steps) = data.downcast_mut::<Steps>().filter(|_| key == Some(VirtualKeyCode::Escape)) {
        steps.heard.push(who);
        if steps.taker == who {
            info.prevent_default();
        }
    }
    Update::DoNothing
}

extern "C" fn page_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    hear(&mut data, &mut info, "page")
}

extern "C" fn drawer_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    hear(&mut data, &mut info, "drawer")
}

extern "C" fn page(data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let listens = |dom: Dom, handler: usize| {
        let callback = CoreCallback { cb: handler, ctx: azul_core::refany::OptionRefAny::None };
        dom.with_callback(EventFilter::Window(WindowEventFilter::VirtualKeyDown), data.clone(), callback)
    };
    let drawer = listens(Dom::create_div().with_css("height: 40px;"), drawer_key as usize);
    listens(Dom::create_body(), page_key as usize).with_child(drawer)
}

/// The window with `taker`, the key `press`ed in it, and who heard it in which order.
fn heard(taker: &'static str, press: impl FnOnce(&mut HeadlessWindow)) -> Vec<&'static str> {
    let state = Arc::new(RefCell::new(RefAny::new(Steps { heard: Vec::new(), taker })));
    let mut window = make_window_sized(&state, page, 400.0, 300.0);
    window.regenerate_layout().expect("the page");
    press(&mut window);
    let mut app = state.borrow_mut();
    let heard = app.downcast_ref::<Steps>().expect("the app").heard.clone();
    heard
}

#[test]
fn the_first_that_takes_a_back_is_the_last_that_hears_it() {
    let back = |expected: BackOutcome| move |window: &mut HeadlessWindow| assert_eq!(window.press_back().0, expected);
    let all = heard("nobody", back(BackOutcome::Leave));
    assert_eq!(all.len(), 2, "both hear a BACK that nobody takes: {all:?}");
    assert_eq!(heard(all[0], back(BackOutcome::Consumed)), all[..1]);
    assert_eq!(heard(all[1], back(BackOutcome::Consumed)), all);

    let escape = |window: &mut HeadlessWindow| drop(window.press_shortcut_keys(&[VirtualKeyCode::Escape], "test.escape"));
    assert_eq!(heard(all[0], escape), all, "a keyboard's Escape");
}

//! `CallbackInfo::get_away_ms` through a window: the focus that goes begins the absence, the one that comes back ends it, and the
//! question of the system holds it off. The rule itself is `azul_layout::managers::away`.

use azul_core::dom::Dom;

use super::*;

extern "C" fn page(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    Dom::create_body()
}

fn window() -> HeadlessWindow {
    let mut window = make_window_with(&Arc::new(RefCell::new(RefAny::new(0_u8))), page);
    window.regenerate_layout().expect("the first layout");
    focus(&mut window, true);
    window
}

/// The system gives the window the focus, or takes it.
fn focus(window: &mut HeadlessWindow, has_focus: bool) {
    window.snapshot_window_state_baseline("test.focus");
    window.common.update_unsynced_state(|ws| ws.window_focused = has_focus);
    let _ = window.process_window_events(0);
}

fn session(window: &HeadlessWindow) -> azul_layout::managers::device_events::SessionLog {
    window.common.layout_window.as_ref().expect("layout window").app_services.session.clone()
}

fn wait() {
    std::thread::sleep(std::time::Duration::from_millis(30));
}

#[test]
fn the_focus_that_goes_and_comes_back_is_an_absence() {
    let mut window = window();
    wait();
    assert_eq!(session(&window).away_for_ms(), 0, "he is here");
    focus(&mut window, false);
    wait();
    assert!(session(&window).away_for_ms() >= 30);
    focus(&mut window, true);
    let length = session(&window).away_for_ms();
    assert!(length >= 30);
    wait();
    assert_eq!(session(&window).away_for_ms(), length, "it is over");
}

#[test]
fn the_question_of_the_system_is_none() {
    let mut window = window();
    let question = azul_layout::managers::device_events::OpenQuestion::new(&session(&window));
    focus(&mut window, false);
    wait();
    assert_eq!(session(&window).away_for_ms(), 0);
    drop(question);
    wait();
    assert!(session(&window).away_for_ms() >= 30, "nobody came back after it");
}

#[test]
fn the_focus_of_a_window_goes_with_it() {
    let first = window();
    let log = session(&first);
    drop(first);
    wait();
    assert!(log.away_for_ms() >= 30);
}

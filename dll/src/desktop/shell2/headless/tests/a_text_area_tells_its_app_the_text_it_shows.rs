//! What an app hears from a `TextArea` (`on_text_input`) is the text that stands in it, on every line,
//! and the typing goes on where it was after the app has built its page again with that text.
//!
//! The app was told the second line's letters inside of the first one ("Dear", Enter, "ab" came as
//! "Dbear" and "a"), and a line without a character lost what was typed there once the app had set the
//! text back.

use azul_core::{callbacks::Update, window::VirtualKeyCode};
use azul_layout::{
    callbacks::CallbackInfo,
    widgets::{
        text_area::{TextArea, TextAreaOnTextInputCallbackType, TextAreaState},
        text_input::{OnTextInputReturn, TextInputValid},
    },
};

use super::*;
use crate::desktop::shell2::common::event::PlatformWindow;

/// The app: a note, and every text its field told it.
struct Note {
    text: String,
    heard: Vec<String>,
}

extern "C" fn page(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let handle = data.clone();
    let text = data.downcast_ref::<Note>().map_or_else(String::new, |note| note.text.clone());
    Dom::create_body().with_css("padding: 20px;").with_child(
        TextArea::create()
            .with_text(text.into())
            .with_on_text_input(handle, on_text as TextAreaOnTextInputCallbackType)
            .dom(),
    )
}

extern "C" fn on_text(mut data: RefAny, _info: CallbackInfo, state: TextAreaState) -> OnTextInputReturn {
    if let Some(mut note) = data.downcast_mut::<Note>() {
        note.text = state.get_text();
        let text = note.text.clone();
        note.heard.push(text);
    }
    OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    }
}

/// `key` goes down and up again, with Shift for `shift`.
pub(super) fn press(window: &mut HeadlessWindow, key: VirtualKeyCode, shift: bool) {
    for down in [true, false] {
        window.snapshot_window_state_baseline("test.press");
        {
            let keyboard = window.get_common_mut().keyboard_state_mut();
            for code in [Some(key), shift.then_some(VirtualKeyCode::LShift)].into_iter().flatten() {
                if down {
                    keyboard.pressed_virtual_keycodes.insert_hm_item(code);
                } else {
                    keyboard.pressed_virtual_keycodes.remove_hm_item(&code);
                }
            }
            keyboard.current_virtual_keycode = if down {
                azul_core::window::OptionVirtualKeyCode::Some(key)
            } else {
                azul_core::window::OptionVirtualKeyCode::None
            };
            keyboard.is_repeat = false;
            keyboard.sync_modifiers();
        }
        let result = window.process_window_events(0);
        window.service_frame(result);
    }
}

/// The text that stands in the field.
fn shown(window: &HeadlessWindow) -> String {
    let lw = window.common.layout_window.as_ref().expect("laid out");
    let node = lw.focus_manager.get_focused_node().copied().expect("the field has the focus");
    let content = lw.get_text_before_textinput(node.dom, node.node.into_crate_internal().expect("a node"));
    lw.extract_text_from_inline_content(&content)
}

/// Types `sequence` into a field that holds `text`: a `'` in front of letters, which come one by one,
/// `+` in front of a key pressed with Shift, else the name of a key. With `rebuilds` the app builds its
/// page again after every entry. Every text the app heard has to be the one that stood there. Returns the last.
fn typed(text: &str, rebuilds: bool, sequence: &[&str]) -> String {
    let state = Arc::new(RefCell::new(RefAny::new(Note { text: text.into(), heard: Vec::new() })));
    let mut window = make_window_sized(&state, page, 400.0, 300.0);
    window.regenerate_layout().expect("the first page");
    let area = rects_by_class(&window, "__azul-native-text-area-container")[0];
    click_at(&mut window, area.origin.x + 5.0, area.origin.y + area.size.height - 5.0);

    let heard = |state: &Arc<RefCell<RefAny>>| {
        let mut app = state.borrow_mut();
        let app: &mut RefAny = &mut app;
        let last = app.downcast_ref::<Note>().and_then(|note| note.heard.last().cloned());
        last
    };
    let mut steps: Vec<String> = Vec::new();
    for entry in sequence {
        match entry.strip_prefix('\'') {
            Some(letters) => steps.extend(letters.chars().map(|c| format!("'{c}"))),
            None => steps.push((*entry).to_string()),
        }
    }
    for step in steps {
        if let Some(letter) = step.strip_prefix('\'') {
            type_line(&mut window, letter);
        } else {
            let key = match step.trim_start_matches('+') {
                "Return" => VirtualKeyCode::Return,
                "Up" => VirtualKeyCode::Up,
                "Down" => VirtualKeyCode::Down,
                "Home" => VirtualKeyCode::Home,
                "End" => VirtualKeyCode::End,
                "Backspace" => VirtualKeyCode::Back,
                other => panic!("no key {other}"),
            };
            press(&mut window, key, step.starts_with('+'));
        }
        if let Some(last) = heard(&state) {
            assert_eq!(last, shown(&window), "{sequence:?}, after {step}: the app heard another text");
        }
        if rebuilds {
            window
                .common
                .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
            window.regenerate_layout().expect("the page again");
        }
    }
    shown(&window)
}

/// The app that only listens, and the app that builds its page after every key.
fn both(text: &str, sequence: &[&str], expected: &str) {
    for rebuilds in [false, true] {
        assert_eq!(typed(text, rebuilds, sequence), expected, "{sequence:?}, rebuilds: {rebuilds}");
    }
}

#[test]
fn an_app_hears_the_text_of_every_line_as_it_stands() {
    both("", &["'Dear", "Return", "'ab"], "Dear\nab");
    both("", &["'Dear", "Return", "'ab", "Up", "End", "'s"], "Dears\nab");
    both("", &["'Dear", "Return", "'ab", "Backspace", "Backspace", "'x"], "Dear\nx");
    both("Dear\nab", &["End", "'c", "Return", "'d"], "Dear\nabc\nd");
}

#[test]
fn an_app_hears_what_replaces_a_selection_over_two_lines() {
    both("", &["'Dear", "Return", "'ab", "+Up", "+Home", "'x"], "x");
    both("", &["'Dear", "Return", "'ab", "+Home", "'x"], "Dear\nx");
}

#[test]
fn a_line_without_a_character_takes_what_is_typed_there() {
    both("", &["Return", "'x"], "\nx");
    both("", &["Return", "Return", "Up", "'x"], "\nx\n");
    both("", &["'a", "Return", "Return", "'b", "Up", "'x"], "a\nx\nb");
    both("a\n\nb", &["Home", "Up", "'x"], "a\nx\nb");
    both("", &["'Dear", "Home", "Return", "Up", "'x"], "x\nDear");
    both("", &["'a", "Return", "'x", "Return", "'b", "Up", "End", "Backspace", "'y"], "a\ny\nb");
}

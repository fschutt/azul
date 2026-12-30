//! What an app hears from a `TextArea` (`on_text_input`) is the text that stands in it, on every line,
//! and the typing goes on where it was after the app has built its page again with that text.
//!
//! The app was told the second line's letters inside of the first one ("Dear", Enter, "ab" came as
//! "Dbear" and "a"), and a line without a character lost what was typed there once the app had set the
//! text back.
//!
//! A text that was pasted, or came or went with undo and redo, stood in the field and the app heard nothing: "Paste the
//! key first.", with the key in the field. A password that was pasted stood there readable.
//!
//! So did a password that a second person's keyboard pasted, that the app or a screen reader put in, and every letter of
//! one pass but the first, which was lost to the app too: "aa" came for "ab".

use azul_core::{callbacks::Update, events::SystemChange, window::VirtualKeyCode};
use azul_layout::{
    callbacks::{CallbackChange, CallbackInfo},
    managers::selection::ClipboardContent,
    widgets::{
        text_area::{TextArea, TextAreaOnTextInputCallbackType, TextAreaState},
        text_input::{OnTextInputReturn, TextInput, TextInputOnTextInputCallbackType, TextInputState, TextInputValid},
    },
};

use super::*;
use crate::desktop::shell2::common::{
    clipboard::{ClipboardCopy, Published},
    event::PlatformWindow,
};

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
    let held: &[VirtualKeyCode] = if shift { &[VirtualKeyCode::LShift] } else { &[] };
    press_with(window, key, held);
}

/// `key` goes down and up again while the `held` ones are down.
fn press_with(window: &mut HeadlessWindow, key: VirtualKeyCode, held: &[VirtualKeyCode]) {
    for down in [true, false] {
        window.snapshot_window_state_baseline("test.press");
        {
            let keyboard = window.get_common_mut().keyboard_state_mut();
            for code in held.iter().copied().chain([key]) {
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

/// The last text that the app heard.
fn last_heard(state: &Arc<RefCell<RefAny>>) -> Option<String> {
    let mut app = state.borrow_mut();
    let app: &mut RefAny = &mut app;
    let last = app.downcast_ref::<Note>().and_then(|note| note.heard.last().cloned());
    last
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
        if let Some(last) = last_heard(&state) {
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

/// The app of a form: a field of one line, for a password when the note says so.
extern "C" fn form(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let handle = data.clone();
    let is_password = data.downcast_ref::<Note>().is_some_and(|note| note.text == "password");
    let field = if is_password { TextInput::create_password() } else { TextInput::create() };
    Dom::create_body()
        .with_css("padding: 20px;")
        .with_child(field.with_on_text_input(handle, on_line as TextInputOnTextInputCallbackType).dom())
}

extern "C" fn on_line(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut note) = data.downcast_mut::<Note>() {
        note.heard.push(state.get_text());
    }
    OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    }
}

/// A window with the page of `layout`, the field of the class `class` in it pressed.
fn in_the_field(text: &str, layout: extern "C" fn(RefAny, LayoutCallbackInfo) -> Dom, class: &str) -> (HeadlessWindow, Arc<RefCell<RefAny>>) {
    let state = Arc::new(RefCell::new(RefAny::new(Note { text: text.into(), heard: Vec::new() })));
    let mut window = make_window_sized(&state, layout, 400.0, 300.0);
    window.regenerate_layout().expect("the first page");
    let field = rects_by_class(&window, class)[0];
    click_at(&mut window, field.origin.x + field.size.width - 5.0, field.origin.y + field.size.height / 2.0);
    (window, state)
}

/// The ways a text is pasted.
#[derive(Clone, Copy, Debug)]
enum Way {
    /// `CallbackInfo::paste`, and the step `paste` of a scene.
    Callback,
    /// The menu of the phone's system.
    Menu,
    /// Ctrl+V, or Command+V.
    Keys,
}

/// `text` is pasted by a callback.
fn paste(window: &mut HeadlessWindow, text: &str) {
    paste_by(window, Way::Callback, text);
}

fn paste_by(window: &mut HeadlessWindow, way: Way, text: &str) {
    paste_content(window, way, ClipboardContent { plain_text: text.into(), ..ClipboardContent::default() });
}

fn paste_content(window: &mut HeadlessWindow, way: Way, content: ClipboardContent) {
    let copy = ClipboardCopy::of(&content).expect("a copy");
    assert_eq!(window.write_clipboard_copy(&copy), Published::Done);
    window.snapshot_window_state_baseline("test.paste");
    match way {
        Way::Callback => {
            let result = window.apply_user_change(&CallbackChange::Paste { content });
            let result = window.finish_text_input(result);
            window.service_frame(result);
        }
        Way::Menu => {
            let result = window.run_edit_action(&SystemChange::PasteFromClipboard);
            window.service_frame(result);
        }
        Way::Keys => press_with(window, VirtualKeyCode::V, &[primary_key()]),
    }
}

/// The key that the shortcuts are held with.
fn primary_key() -> VirtualKeyCode {
    if azul_core::window::mac_shortcut_conventions() {
        VirtualKeyCode::LWin
    } else {
        VirtualKeyCode::LControl
    }
}

#[test]
fn an_app_hears_a_text_that_is_pasted_undone_redone_or_cut() {
    use VirtualKeyCode::{LShift, A, V, X, Z};

    let (mut window, state) = in_the_field("one", page, "__azul-native-text-area-container");
    let heard = |window: &HeadlessWindow, what: &str, expected: &str| {
        assert_eq!((shown(window).as_str(), last_heard(&state).as_deref()), (expected, Some(expected)), "{what}");
    };
    paste(&mut window, " two");
    heard(&window, "pasted by the app", "one two");
    press_with(&mut window, Z, &[primary_key()]);
    heard(&window, "undone", "one");
    press_with(&mut window, Z, &[primary_key(), LShift]);
    heard(&window, "done again", "one two");
    press_with(&mut window, A, &[primary_key()]);
    press_with(&mut window, X, &[primary_key()]);
    heard(&window, "cut", "");
    press_with(&mut window, V, &[primary_key()]);
    heard(&window, "pasted with the keys", "one two");
}

/// The clipboard takes neither the copy nor the cut. Both are heard, for the person would paste something older next, and
/// the cut keeps its text: it would be nowhere.
#[test]
fn a_copy_that_the_clipboard_refuses_is_heard_and_a_cut_keeps_its_text() {
    use VirtualKeyCode::{A, C, X};

    let refusals = |window: &HeadlessWindow| {
        let lw = window.common.layout_window.as_ref().expect("laid out");
        lw.sound_manager
            .records()
            .filter(|record| record.sound == azul_core::sound::SystemSound::Error)
            .count()
    };
    let (mut window, _state) = in_the_field("one", page, "__azul-native-text-area-container");
    press_with(&mut window, A, &[primary_key()]);
    press_with(&mut window, C, &[primary_key()]);
    assert_eq!(refusals(&window), 0, "the clipboard took this copy");

    // Whoever used the clipboard died in the middle of it: from now on this window's clipboard refuses.
    let clipboard = Arc::clone(&window.clipboard);
    let died = std::thread::spawn(move || {
        let _held = clipboard.lock().expect("nobody else holds it");
        panic!("this thread dies with the clipboard in its hand");
    })
    .join();
    assert!(died.is_err());

    press_with(&mut window, C, &[primary_key()]);
    assert_eq!(refusals(&window), 1, "a refused copy");
    press_with(&mut window, X, &[primary_key()]);
    assert_eq!(
        (refusals(&window), shown(&window).as_str()),
        (2, "one"),
        "a refused cut"
    );
    let result = window.run_edit_action(&SystemChange::CopyToClipboard);
    window.service_frame(result);
    assert_eq!(
        refusals(&window),
        3,
        "a refused copy from the menu of the system"
    );
}

#[test]
fn a_pasted_password_reaches_the_app_and_stands_there_as_dots() {
    for way in [Way::Callback, Way::Menu, Way::Keys] {
        let (mut window, state) = in_the_field("password", form, "__azul-native-text-input-container");
        for (text, whole) in [("geheim\n", "geheim"), ("er", "geheimer")] {
            paste_by(&mut window, way, text);
            assert_eq!(last_heard(&state).as_deref(), Some(whole), "{way:?}");
            let dots = shown(&window);
            assert!(dots.chars().count() == whole.len() && !dots.contains(char::is_alphanumeric), "{way:?}: {dots}");
        }
        // a page or a mail gives it with its letters set in bold
        let (mut window, state) = in_the_field("password", form, "__azul-native-text-input-container");
        paste_content(&mut window, way, ClipboardContent { plain_text: "geheim".into(), html: Some(azul_css::AzString::from("<b>geheim</b>")).into(), ..ClipboardContent::default() });
        assert_eq!(last_heard(&state).as_deref(), Some("geheim"), "{way:?}, bold");
        let dots = shown(&window);
        assert!(dots.chars().count() == 6 && !dots.contains(char::is_alphanumeric), "{way:?}, bold: {dots}");
    }
}

#[test]
fn a_field_of_one_line_takes_a_pasted_text_without_its_line_ends() {
    let (mut window, state) = in_the_field("", form, "__azul-native-text-input-container");
    paste(&mut window, "\n");
    assert_eq!((shown(&window).as_str(), last_heard(&state)), ("", None), "nothing but a line end");
    paste(&mut window, "first\r\n\r\nsecond\n");
    assert_eq!((shown(&window).as_str(), last_heard(&state).as_deref()), ("first second", Some("first second")));
}

#[test]
fn two_texts_of_one_pass_are_both_heard() {
    let (mut window, state) = in_the_field("", page, "__azul-native-text-area-container");
    window.snapshot_window_state_baseline("test.two");
    for text in ["a", "b"] {
        let lw = window.common.layout_window.as_mut().expect("laid out");
        assert!(!lw.record_text_input(text).is_empty());
    }
    let result = window.process_window_events(0);
    window.service_frame(result);
    assert_eq!((shown(&window).as_str(), last_heard(&state).as_deref()), ("ab", Some("ab")));
}

/// The line holds `length` dots and no letter.
fn assert_dots(line: &str, length: usize, what: &str) {
    assert!(
        line.chars().count() == length && !line.contains(char::is_alphanumeric),
        "{what}: {line}"
    );
}

#[test]
fn the_letters_of_one_pass_all_reach_a_password() {
    let (mut window, state) = in_the_field("password", form, "__azul-native-text-input-container");
    window.snapshot_window_state_baseline("test.three");
    for text in ["a", "b", "c"] {
        let lw = window.common.layout_window.as_mut().expect("laid out");
        assert!(!lw.record_text_input(text).is_empty());
    }
    let result = window.process_window_events(0);
    assert_dots(&shown(&window), 3, "before the next frame");
    window.service_frame(result);
    assert_eq!(last_heard(&state).as_deref(), Some("abc"));
    type_line(&mut window, "d");
    assert_eq!(last_heard(&state).as_deref(), Some("abcd"));
    assert_dots(&shown(&window), 4, "after the next letter");
}

#[test]
fn an_app_hears_a_text_that_a_callback_puts_in() {
    for (kind, dots) in [("", false), ("password", true)] {
        let (mut window, state) = in_the_field(kind, form, "__azul-native-text-input-container");
        for (text, whole) in [("geheim", "geheim"), ("er", "geheimer")] {
            let field = window
                .common
                .layout_window
                .as_ref()
                .and_then(|lw| lw.focus_manager.get_focused_node().copied());
            let field = field.expect("the field has the focus");
            let insert = CallbackChange::InsertText {
                dom_id: field.dom,
                node_id: field.node.into_crate_internal().expect("a node"),
                text: text.into(),
            };
            window.snapshot_window_state_baseline("test.insert");
            let result = window.apply_user_change(&insert);
            let result = window.finish_text_input(result);
            window.service_frame(result);
            assert_eq!(last_heard(&state).as_deref(), Some(whole), "{kind}");
            if dots {
                assert_dots(&shown(&window), whole.len(), "put in by the app");
            } else {
                assert_eq!(shown(&window), whole);
            }
        }
    }
}

#[cfg(feature = "a11y")]
#[test]
fn a_password_that_a_screen_reader_sets_reaches_the_app_and_stands_there_as_dots() {
    use azul_core::dom::AccessibilityAction::SetValue;

    let (mut window, state) = in_the_field("password", form, "__azul-native-text-input-container");
    let field = window
        .common
        .layout_window
        .as_ref()
        .and_then(|lw| lw.focus_manager.get_focused_node().copied());
    let field = field.expect("the field has the focus");
    let node = field.node.into_crate_internal().expect("a node");
    for text in ["geheim", "sesam"] {
        assert!(window.dispatch_accessibility_actions(vec![(
            field.dom,
            node,
            SetValue(text.into())
        )]));
        assert_eq!(last_heard(&state).as_deref(), Some(text));
        assert_dots(&shown(&window), text.len(), text);
    }
}

/// The app of two fields: a name, and a password that a second person fills in.
extern "C" fn two_fields(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let notes = data
        .downcast_ref::<TwoNotes>()
        .map(|notes| (notes.name.clone(), notes.password.clone()));
    let (names, passwords) = notes.expect("the notes");
    let hears = on_line as TextInputOnTextInputCallbackType;
    Dom::create_body()
        .with_css("padding: 20px;")
        .with_child(TextInput::create().with_on_text_input(names, hears).dom())
        .with_child(
            TextInput::create_password()
                .with_on_text_input(passwords, hears)
                .dom(),
        )
}

struct TwoNotes {
    name: RefAny,
    password: RefAny,
}

/// A second keyboard pastes a password while the first one's person is in another field: the password's own callbacks hear
/// it, and what it selected there is what goes.
#[test]
fn a_password_of_a_second_keyboard_reaches_its_own_field() {
    use azul_core::events::KeyboardShortcut::{Paste, SelectAll};
    const SECOND: u64 = 5;

    let note = || {
        RefAny::new(Note {
            text: String::new(),
            heard: Vec::new(),
        })
    };
    let (name, password) = (note(), note());
    let notes = TwoNotes {
        name: name.clone(),
        password: password.clone(),
    };
    let state = Arc::new(RefCell::new(RefAny::new(notes)));
    let mut window = make_window_sized(&state, two_fields, 400.0, 300.0);
    window.regenerate_layout().expect("the first page");
    let fields = rects_by_class(&window, "__azul-native-text-input-container");
    let focus_of = |window: &mut HeadlessWindow, field: usize| {
        let at = fields[field];
        click_at(
            window,
            at.origin.x + at.size.width - 5.0,
            at.origin.y + at.size.height / 2.0,
        );
        let lw = window.common.layout_window.as_ref().expect("laid out");
        lw.focus_manager
            .get_focused_node()
            .copied()
            .expect("the field has the focus")
    };
    let target = focus_of(&mut window, 1);
    let first = focus_of(&mut window, 0);
    assert_ne!(first, target);
    let lw = window.common.layout_window.as_mut().expect("laid out");
    lw.focus_manager.set_focused_node_for(SECOND, Some(target));

    let heard = |note: &RefAny| {
        let mut note = note.clone();
        let last = note
            .downcast_ref::<Note>()
            .and_then(|note| note.heard.last().cloned());
        last
    };
    for text in ["geheim", "sesam"] {
        let content = ClipboardContent {
            plain_text: text.into(),
            ..ClipboardContent::default()
        };
        assert_eq!(
            window.write_clipboard_copy(&ClipboardCopy::of(&content).expect("a copy")),
            Published::Done
        );
        for shortcut in [SelectAll, Paste] {
            let result = window.apply_system_change(&SystemChange::SeatShortcut {
                seat_id: SECOND,
                target,
                shortcut,
            });
            window.service_frame(result);
        }
        let lw = window.common.layout_window.as_mut().expect("laid out");
        let landed = lw.apply_pending_text_and_reveal();
        let result = window.finish_text_input(landed.event_result());
        window.service_frame(result);
        assert_eq!(
            (heard(&password).as_deref(), heard(&name)),
            (Some(text), None)
        );
        let lw = window.common.layout_window.as_ref().expect("laid out");
        let line = lw.get_text_before_textinput(
            target.dom,
            target.node.into_crate_internal().expect("a node"),
        );
        assert_dots(
            &lw.extract_text_from_inline_content(&line),
            text.len(),
            text,
        );
    }
}

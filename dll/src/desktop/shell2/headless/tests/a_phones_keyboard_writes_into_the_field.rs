//! What a phone's keyboard does to a field (`android_core::ime_edit`), on a real page: the letters it composes are the person's text
//! from the first one on, however the composition ends.

use azul_core::callbacks::Update;
use azul_layout::{
    callbacks::CallbackInfo,
    widgets::{
        text_area::{TextArea, TextAreaOnTextInputCallbackType, TextAreaState},
        text_input::{
            OnTextInputReturn, TextInput, TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType, TextInputState,
            TextInputValid,
        },
    },
};

use super::*;
use crate::desktop::shell2::{
    android_core::{
        ime::ImeSelection,
        ime_edit::{apply_edit, mirror_of, After, Composition, FieldNumber, ImeEdit},
    },
    common::event::PlatformWindow,
};

/// The app: the text of its field as it heard of it last, and how often Enter was pressed in it.
struct Mail {
    text: String,
    sent: usize,
}

fn yes() -> OnTextInputReturn {
    OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes }
}

extern "C" fn on_line(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut mail) = data.downcast_mut::<Mail>() {
        mail.text = state.get_text();
    }
    yes()
}

extern "C" fn on_line_key(mut data: RefAny, info: CallbackInfo, _state: TextInputState) -> OnTextInputReturn {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    if let Some(mut mail) = data.downcast_mut::<Mail>() {
        mail.sent += usize::from(key == Some(azul_core::window::VirtualKeyCode::Return));
    }
    yes()
}

extern "C" fn on_area(mut data: RefAny, _info: CallbackInfo, state: TextAreaState) -> OnTextInputReturn {
    if let Some(mut mail) = data.downcast_mut::<Mail>() {
        mail.text = state.get_text();
    }
    yes()
}

extern "C" fn one_line(data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    Dom::create_body().with_css("padding: 20px;").with_child(
        TextInput::create()
            .with_on_text_input(data.clone(), on_line as TextInputOnTextInputCallbackType)
            .with_on_virtual_key_down(data, on_line_key as TextInputOnVirtualKeyDownCallbackType)
            .dom(),
    )
}

extern "C" fn many_lines(data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    Dom::create_body()
        .with_css("padding: 20px;")
        .with_child(TextArea::create().with_on_text_input(data, on_area as TextAreaOnTextInputCallbackType).dom())
}

/// The page with the focus in its field, and the keyboard's side of it.
struct Phone {
    window: HeadlessWindow,
    app: Arc<RefCell<RefAny>>,
    composition: Composition,
}

impl Phone {
    fn with(page: azul_core::callbacks::LayoutCallbackType, field: &str) -> Self {
        let app = Arc::new(RefCell::new(RefAny::new(Mail { text: String::new(), sent: 0 })));
        let mut window = make_window_sized(&app, page, 400.0, 300.0);
        window.regenerate_layout().expect("the page");
        let field = rects_by_class(&window, field)[0];
        click_at(&mut window, field.origin.x + 5.0, field.origin.y + field.size.height / 2.0);
        Self { window, app, composition: Composition::default() }
    }

    fn line() -> Self {
        Self::with(one_line, "__azul-native-text-input-container")
    }

    fn area() -> Self {
        Self::with(many_lines, "__azul-native-text-area-container")
    }

    fn edit(&mut self, edit: ImeEdit) -> &mut Self {
        apply_edit(&mut self.window, &mut self.composition, &edit, HeadlessWindow::service_frame);
        self
    }

    /// As a keyboard writes a word: letter by letter, all of it anew each time.
    fn compose(&mut self, word: &str) -> &mut Self {
        for (i, c) in word.char_indices() {
            self.edit(ImeEdit::Compose { text: word[..i + c.len_utf8()].to_string(), cursor: 1 });
        }
        self
    }

    fn commit(&mut self, text: &str) -> &mut Self {
        self.edit(ImeEdit::Commit(text.to_string()))
    }

    /// The app builds its page again.
    fn rebuild(&mut self) -> &mut Self {
        self.window.common.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        self.window.regenerate_layout().expect("the page again");
        self
    }

    /// The field as the keyboard sees it.
    fn seen(&self) -> (String, ImeSelection) {
        let lw = self.window.common.layout_window.as_ref().expect("laid out");
        let mirror = mirror_of(lw, &self.composition, 1, 0, None);
        let at = mirror.units();
        (mirror.text, at)
    }

    fn mail(&self) -> (String, usize) {
        let mut app = self.app.borrow_mut();
        let mail = app.downcast_ref::<Mail>().expect("the app");
        (mail.text.clone(), mail.sent)
    }
}

fn at(start: i32, end: i32, composing: Option<(i32, i32)>) -> ImeSelection {
    let (composing_start, composing_end) = composing.unwrap_or((-1, -1));
    ImeSelection { start, end, composing_start, composing_end }
}

#[test]
fn a_word_and_a_space_are_written_once() {
    for mut phone in [Phone::line(), Phone::area()] {
        phone.compose("Hallo");
        assert_eq!(phone.seen(), ("Hallo".to_string(), at(5, 5, Some((0, 5)))), "the keyboard reads what it composes");
        phone.commit("Hallo ").compose("Welt").commit("Welt ");
        assert_eq!(phone.seen(), ("Hallo Welt ".to_string(), at(11, 11, None)));
        assert_eq!(phone.mail().0, "Hallo Welt ");
    }
}

/// The person types "bis morgen" and presses "Send", or Home, or lets the keyboard go: the last word is still being composed then,
/// and the app has it.
#[test]
fn the_app_has_every_letter_of_a_word_that_is_composed() {
    for mut phone in [Phone::line(), Phone::area()] {
        phone.compose("bis").commit("bis ").compose("morge");
        assert_eq!(phone.mail().0, "bis morge");
        phone.compose("morgen");
        assert_eq!(phone.mail().0, "bis morgen");
        // the end of the composition comes later, and writes nothing twice
        phone.edit(ImeEdit::Finish);
        assert_eq!(phone.seen(), ("bis morgen".to_string(), at(10, 10, None)));
        assert_eq!(phone.mail().0, "bis morgen");
    }
}

/// AzNotes and AzChat build their page after every letter.
#[test]
fn a_page_that_is_built_again_leaves_the_composition_and_the_field() {
    let mut phone = Phone::area();
    let mut field = FieldNumber::default();
    let number = |phone: &Phone, field: &mut FieldNumber| {
        field.of(phone.window.common.layout_window.as_ref().expect("laid out")).expect("the field has the focus").0
    };
    let first = number(&phone, &mut field);
    for letters in ["H", "Ha", "Hal", "Hall", "Hallo"] {
        phone.edit(ImeEdit::Compose { text: letters.into(), cursor: 1 }).rebuild();
        assert_eq!(phone.seen().0, letters);
    }
    assert_eq!(phone.seen().1, at(5, 5, Some((0, 5))));
    assert_eq!(number(&phone, &mut field), first, "the keyboard has not to start anew");
}

/// The caret is set into a word that stands there: the keyboard composes it again and writes another in its place.
#[test]
fn a_word_that_stands_there_is_corrected_in_its_place() {
    let mut phone = Phone::area();
    phone.commit("Hallo Wlt, ja").edit(ImeEdit::Select { start: 8, end: 8 }).edit(ImeEdit::Region { start: 6, end: 9 });
    assert_eq!(phone.seen(), ("Hallo Wlt, ja".to_string(), at(8, 8, Some((6, 9)))), "nothing is touched yet");
    assert_eq!(phone.mail().0, "Hallo Wlt, ja");
    phone.edit(ImeEdit::Compose { text: "Welt".into(), cursor: 1 });
    assert_eq!(phone.seen(), ("Hallo Welt, ja".to_string(), at(10, 10, Some((6, 10)))));
    phone.commit("Welt");
    assert_eq!(phone.mail().0, "Hallo Welt, ja");

    phone.edit(ImeEdit::Region { start: 0, end: 5 }).edit(ImeEdit::Finish);
    assert_eq!(phone.seen().0, "Hallo Welt, ja", "a word that was only looked at stays as it is");
    phone.edit(ImeEdit::Region { start: 0, end: 5 }).commit("Tag");
    assert_eq!(phone.mail().0, "Tag Welt, ja");
}

/// A swipe over the space bar moves the caret inside of the word, and the composition goes on (`setSelection`).
#[test]
fn a_caret_that_moves_inside_of_the_word_leaves_the_composition() {
    let mut phone = Phone::area();
    phone.compose("Hallo").edit(ImeEdit::Select { start: 2, end: 2 }).edit(ImeEdit::Select { start: 5, end: 5 });
    phone.edit(ImeEdit::Compose { text: "Halloe".into(), cursor: 1 });
    assert_eq!(phone.mail().0, "Halloe");
}

#[test]
fn a_selection_is_replaced() {
    let mut phone = Phone::area();
    phone.commit("eins zwei").edit(ImeEdit::Select { start: 0, end: 4 });
    assert_eq!(phone.seen(), ("eins zwei".to_string(), at(0, 4, None)));
    phone.compose("drei").commit("drei");
    assert_eq!(phone.mail().0, "drei zwei");
    phone.edit(ImeEdit::Select { start: 4, end: 9 }).commit("");
    assert_eq!(phone.mail().0, "drei");
}

#[test]
fn deleting_around_the_caret_takes_whole_characters() {
    let mut phone = Phone::area();
    phone.commit("ab😀cd").edit(ImeEdit::Select { start: 4, end: 4 });
    phone.edit(ImeEdit::Delete { before: 2, after: 1, code_points: false });
    assert_eq!(phone.seen(), ("abd".to_string(), at(2, 2, None)));
    phone.edit(ImeEdit::Delete { before: 1, after: 0, code_points: true });
    assert_eq!(phone.mail().0, "ad");
}

/// A red heart is two code points, and a keyboard that deletes backwards asks for the second one.
#[test]
fn the_caret_stands_where_a_whole_emoji_went() {
    let mut phone = Phone::area();
    phone.commit("\u{2764}\u{fe0f}you").edit(ImeEdit::Select { start: 2, end: 2 });
    phone.edit(ImeEdit::Delete { before: 1, after: 0, code_points: false }).commit("I ");
    assert_eq!(phone.mail().0, "I you");
}

/// Nothing stands before the caret, and the keyboard deletes all the same: the engine joins the paragraph to the one before.
#[test]
fn a_deletion_at_the_beginning_of_a_paragraph_is_the_backspace_key() {
    let mut phone = Phone::area();
    phone.commit("ab").edit(ImeEdit::Select { start: 0, end: 0 });
    let lw = phone.window.common.layout_window.as_mut().expect("laid out");
    let back = ImeEdit::Delete { before: 1, after: 0, code_points: false };
    let after = phone.composition.apply(lw, &back);
    assert_eq!(after, After::Key { edited: false, key: azul_core::window::VirtualKeyCode::Back });
}

/// The app empties the field when the message is sent: the word that was composed in it does not come back.
#[test]
fn a_text_the_app_wrote_ends_the_composition() {
    let mut phone = Phone::area();
    phone.compose("Hallo");
    assert_eq!((phone.composition.believes(), phone.composition.region()), ("Hallo", Some((0, 5))));
    let lw = phone.window.common.layout_window.as_mut().expect("laid out");
    assert!(lw.set_focused_selection_from_byte_range(0, 5));
    let field = lw.focus_manager.get_focused_node().copied().expect("the field");
    let _ = lw.delete_selection(field, false);
    let gone = phone.window.process_window_events(0);
    phone.window.service_frame(gone);
    assert_eq!(phone.seen(), (String::new(), at(0, 0, None)));
    phone.compose("Tag");
    assert_eq!(phone.mail().0, "Tag");
}

/// Enter reaches the app as a key, whichever way a keyboard says it, and after the word it ends.
#[test]
fn enter_is_a_key_of_a_line_and_a_new_line_of_a_text() {
    for enter in [ImeEdit::Enter, ImeEdit::Commit("\n".into())] {
        let mut line = Phone::line();
        line.compose("Suppe").edit(enter.clone());
        assert_eq!(line.mail(), ("Suppe".to_string(), 1), "{enter:?}");
        let mut text = Phone::area();
        text.compose("Suppe").edit(enter.clone()).compose("Salz");
        assert_eq!(text.mail().0, "Suppe\nSalz", "{enter:?}");
    }
}

#[test]
fn backspace_takes_the_letter_before_the_caret() {
    let mut phone = Phone::area();
    phone.commit("abc").edit(ImeEdit::Backspace);
    assert_eq!(phone.mail().0, "ab");
}

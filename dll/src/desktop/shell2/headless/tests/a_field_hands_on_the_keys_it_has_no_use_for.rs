//! A field of one line keeps the keys its caret can use. The app hears the others: Up and Down, which go
//! to the suggestions under the field, and in an empty field Backspace too, which takes the last chip in
//! front of it.
//!
//! The window took every key of the caret for itself before any callback ran, so the lists under a field
//! could be reached with the pointer only.

use azul_core::{callbacks::Update, window::VirtualKeyCode};
use azul_layout::{
    callbacks::CallbackInfo,
    widgets::text_input::{
        OnTextInputReturn, TextInput, TextInputOnVirtualKeyDownCallbackType, TextInputState, TextInputValid,
    },
};

use super::{a_text_area_tells_its_app_the_text_it_shows::press, *};

/// The app: what its field holds at the start, and the keys the app heard from it.
struct Search {
    text: String,
    heard: Vec<VirtualKeyCode>,
}

extern "C" fn page(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let handle = data.clone();
    let text = data.downcast_ref::<Search>().map_or_else(String::new, |search| search.text.clone());
    Dom::create_body().with_css("padding: 20px;").with_child(
        TextInput::create()
            .with_text(text.into())
            .with_on_virtual_key_down(handle, on_key as TextInputOnVirtualKeyDownCallbackType)
            .dom(),
    )
}

extern "C" fn on_key(mut data: RefAny, info: CallbackInfo, _state: TextInputState) -> OnTextInputReturn {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    if let (Some(mut search), Some(key)) = (data.downcast_mut::<Search>(), key) {
        search.heard.push(key);
    }
    OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    }
}

/// The keys the app hears when `keys` are pressed one after the other in a field that holds `text`, and
/// whether the field has the focus afterwards.
fn heard(text: &str, keys: &[VirtualKeyCode]) -> (Vec<VirtualKeyCode>, bool) {
    let state = Arc::new(RefCell::new(RefAny::new(Search { text: text.into(), heard: Vec::new() })));
    let mut window = make_window_sized(&state, page, 400.0, 300.0);
    window.regenerate_layout().expect("the page");
    let field = rects_by_class(&window, "__azul-native-text-input-container")[0];
    click_at(&mut window, field.origin.x + field.size.width - 5.0, field.origin.y + field.size.height / 2.0);
    for key in keys {
        press(&mut window, *key, false);
    }
    let lw = window.common.layout_window.as_ref().expect("laid out");
    let mut app = state.borrow_mut();
    let app: &mut RefAny = &mut app;
    let heard = app.downcast_ref::<Search>().map(|search| search.heard.clone()).unwrap_or_default();
    (heard, lw.focus_is_editable())
}

#[test]
fn up_and_down_in_a_field_of_one_line_reach_its_app() {
    use VirtualKeyCode::{Down, Up};
    for text in ["", "Berl"] {
        assert_eq!(heard(text, &[Down, Down, Up]), (vec![Down, Down, Up], true), "{text:?}");
    }
}

#[test]
fn the_keys_that_move_the_caret_or_take_a_letter_stay_in_the_field() {
    use VirtualKeyCode::{Back, Delete, End, Home, Left, Right};
    assert_eq!(heard("Berlin", &[Home, Right, Left, End, Back, Home, Delete]), (vec![], true));
}

#[test]
fn an_empty_field_hands_on_every_key_of_its_caret() {
    use VirtualKeyCode::{Back, Delete, End, Home, Left, Right};
    let keys = [Back, Left, Right, Home, End, Delete];
    assert_eq!(heard("", &keys), (keys.to_vec(), true));
    // The first Backspace takes the letter, the second finds none.
    assert_eq!(heard("x", &[Back, Back]), (vec![Back], true));
}

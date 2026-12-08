//! The password dialog of the three document apps (feature `azul`): a modal with the file's name, a field that shows bullets, a note
//! when the last password was wrong, and OK and Cancel. Enter in the field is OK.
//!
//! The state is [`PasswordAsk`] (see [`crate::office_password`]). An app keeps `Option<PasswordAsk>` in its state, implements
//! [`PasswordHost`] for it, and shows the dialog while the question is there:
//!
//! ```ignore
//! impl PasswordHost for AppState {
//!     fn password_ask(&mut self) -> &mut Option<PasswordAsk> { &mut self.password_ask }
//!     fn open_with(&mut self, info: &mut CallbackInfo, app: &RefAny, answer: Answer) -> Update { self.start_open(info, app, answer) }
//! }
//! // when the open job ends with a refusal that asks:
//! //   state.password_ask = PasswordAsk::from_refusal(&refusal, name, bytes);
//! // in the layout, over the document:
//! //   if let Some(ask) = &state.password_ask { dom.add_child(office_password_ui::dialog::<AppState>(ask, &app)); }
//! ```
//!
//! The callbacks are generic over the app's state, as those of the command bar are. OK hands the password to the app once
//! ([`PasswordAsk::answer`]); the app starts the job again with it, and a wrong one comes back as a question with a note.

use azul::{
    callbacks::{ButtonOnClickCallbackType, ModalOnCloseCallbackType, TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType},
    dom::VirtualKeyCode,
    prelude::*,
    str::String as AzString,
    widgets::{Button, ButtonType, Modal, ModalState, OnTextInputReturn, TextInput, TextInputState, TextInputValid},
};

use crate::{
    l10n::{label, t},
    office_password::{take_answer, Answer, PasswordAsk},
};

/// The DOM id of the field. Scenarios click it and type into it.
pub const FIELD_ID: &str = "__azpassword_input";
/// The DOM id of the OK button.
pub const OK_ID: &str = "__azpassword_ok";
/// The DOM id of the Cancel button.
pub const CANCEL_ID: &str = "__azpassword_cancel";

/// What an app does for the dialog.
pub trait PasswordHost: 'static {
    /// The question that is open, if any.
    fn password_ask(&mut self) -> &mut Option<PasswordAsk>;

    /// OK with a password: the app opens the file again with it. The question is gone; a wrong password makes a new one.
    fn open_with(&mut self, info: &mut CallbackInfo, app: &RefAny, answer: Answer) -> Update;

    /// The question was cancelled or closed. The file stays closed. The app may say so in its status line; `name` is the file's.
    fn cancelled(&mut self, _name: &str) -> Update {
        Update::RefreshDom
    }
}

/// The dialog for `ask`, open. `app` is the app's `RefAny` (the callbacks find the state in it).
#[must_use]
pub fn dialog<S: PasswordHost>(ask: &PasswordAsk, app: &RefAny) -> Dom {
    let field = TextInput::create_password()
        .with_text(AzString::from(ask.typed()))
        .with_accessibility_name(label("kit-office-password-field"))
        .with_on_text_input(app.clone(), on_text::<S> as TextInputOnTextInputCallbackType)
        .with_on_virtual_key_down(app.clone(), on_key::<S> as TextInputOnVirtualKeyDownCallbackType)
        .dom()
        .with_id(AzString::from(FIELD_ID));
    let buttons = Dom::create_div()
        .with_css("display: flex; flex-direction: row; justify-content: flex-end; gap: 8px;")
        .with_child(
            Button::with_type(label("kit-button-ok"), ButtonType::Primary)
                .with_on_click(app.clone(), on_ok::<S> as ButtonOnClickCallbackType)
                .dom()
                .with_id(AzString::from(OK_ID)),
        )
        .with_child(
            Button::with_type(label("kit-button-cancel"), ButtonType::Secondary)
                .with_on_click(app.clone(), on_cancel::<S> as ButtonOnClickCallbackType)
                .dom()
                .with_id(AzString::from(CANCEL_ID)),
        );
    let mut content = Dom::create_div()
        .with_css("display: flex; flex-direction: column; gap: 10px; padding: 16px; min-width: 320px; max-width: 480px;")
        .with_child(Dom::create_span_with_text(AzString::from(ask.prompt())))
        .with_child(field);
    if let Some(note) = ask.note() {
        content.add_child(Dom::create_span_with_text(AzString::from(note)).with_css("font-size: 13px; color: system:danger;"));
    }
    content.add_child(buttons);
    Modal::create(content)
        .with_title(AzString::from(t("kit-office-password-title")))
        .with_open(true)
        .with_on_close(app.clone(), on_closed::<S> as ModalOnCloseCallbackType)
        .dom()
}

/// Runs `f` on the app's state with the app handle.
fn with_host<S: PasswordHost>(data: &mut RefAny, f: impl FnOnce(&RefAny, &mut S) -> Update) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<S>() else {
        return Update::DoNothing;
    };
    f(&app, &mut guard)
}

/// OK: the password goes to the app, or the question stays when nothing is typed.
fn confirm<S: PasswordHost>(s: &mut S, info: &mut CallbackInfo, app: &RefAny) -> Update {
    match take_answer(s.password_ask()) {
        Some(answer) => s.open_with(info, app, answer),
        None => Update::DoNothing,
    }
}

/// Cancel, or Escape, or a tap outside: the question is gone.
fn dismiss<S: PasswordHost>(s: &mut S) -> Update {
    match s.password_ask().take() {
        Some(ask) => s.cancelled(ask.name()),
        None => Update::DoNothing,
    }
}

extern "C" fn on_text<S: PasswordHost>(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let text = state.get_text().as_str().to_string();
    let update = with_host::<S>(&mut data, |_, s| {
        let Some(ask) = s.password_ask().as_mut() else {
            return Update::DoNothing;
        };
        let before = ask.note();
        ask.type_text(&text);
        // the note under the field appears or goes: the dialog is built again; typing alone does not rebuild it
        if ask.note() == before {
            Update::DoNothing
        } else {
            Update::RefreshDom
        }
    });
    OnTextInputReturn { update, valid: TextInputValid::Yes }
}

extern "C" fn on_key<S: PasswordHost>(mut data: RefAny, mut info: CallbackInfo, _state: TextInputState) -> OnTextInputReturn {
    let code = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let update = if matches!(code, Some(VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter)) {
        info.stop_propagation();
        with_host::<S>(&mut data, |app, s| confirm(s, &mut info, app))
    } else {
        Update::DoNothing
    };
    OnTextInputReturn { update, valid: TextInputValid::Yes }
}

extern "C" fn on_ok<S: PasswordHost>(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_host::<S>(&mut data, |app, s| confirm(s, &mut info, app))
}

extern "C" fn on_cancel<S: PasswordHost>(mut data: RefAny, _info: CallbackInfo) -> Update {
    with_host::<S>(&mut data, |_, s| dismiss(s))
}

extern "C" fn on_closed<S: PasswordHost>(mut data: RefAny, _info: CallbackInfo, _state: ModalState) -> Update {
    with_host::<S>(&mut data, |_, s| dismiss(s))
}

#[cfg(test)]
#[path = "office_password_ui_test.rs"]
mod office_password_ui_test;

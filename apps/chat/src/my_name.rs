//! The name the others see. The first form a person opens (a new team, a new message, a link to join) asks for it while there is none;
//! the settings change it later.

use azul::{
    callbacks::{TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType},
    prelude::*,
    str::String as AzString,
    widgets::{OnTextInputReturn, TextInputState, TextInputValid},
};
use azul_appkit::{l10n::t, ui as kit};

use crate::{
    actions::{self, Action},
    field, ids,
    look::{div, words},
    ui::{self, ChatApp, NewKind, Reading},
};

/// A form opens: whether it asks for the name, which stays so until it closes. The field for it, when it does.
pub(crate) fn ask(s: &mut ChatApp) -> Option<AzString> {
    s.asks_name = s.name.trim().is_empty();
    s.asks_name.then_some(ids::MY_NAME)
}

/// The rows of the form for the name; none when there is one.
pub(crate) fn rows(s: &ChatApp, app: &RefAny) -> Vec<Dom> {
    if !s.asks_name {
        return Vec::new();
    }
    let input = field::line(s, &s.name, "azchat-name-placeholder", 1.0)
        .with_on_text_input(app.clone(), on_text as TextInputOnTextInputCallbackType)
        .with_on_virtual_key_down(app.clone(), on_key as TextInputOnVirtualKeyDownCallbackType)
        .dom()
        .with_class("c-field")
        .with_id(ids::MY_NAME);
    vec![words("c-label", t("azchat-my-name")), div("c-input", vec![input]).with_css("margin-bottom: 14px;")]
}

/// The name as it is typed.
pub(crate) fn typed(s: &mut ChatApp, state: &TextInputState) {
    s.name = azul_chat_core::limits::cap_name(state.get_text().as_str()).0;
}

/// The name goes into the settings, and the conversations are told.
pub(crate) fn keep(s: &mut ChatApp, info: &mut CallbackInfo) {
    kit::set_value(&s.kit, info, "name", &s.name);
    let shown = s.name_for_records();
    s.net.rename(&shown);
}

/// The form is answered: the name it asked for is kept.
pub(crate) fn keep_asked(s: &mut ChatApp, info: &mut CallbackInfo) {
    if s.asks_name {
        keep(s, info);
    }
}

extern "C" fn on_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<ChatApp>() {
        typed(&mut s, &state);
    }
    ui::typed()
}

/// What Enter in the name does.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Next {
    /// The next field of the form is empty: the keys go there.
    Field(AzString),
    /// The form is filled in: it is answered.
    Answer(Action),
    Nothing,
}

pub(crate) fn next(reading: &Reading) -> Next {
    match reading {
        Reading::New(form) if form.kind == NewKind::Message && form.picked.is_empty() => Next::Field(ids::NEW_SEARCH),
        Reading::New(form) if form.kind != NewKind::Message && form.name.trim().is_empty() => Next::Field(ids::NEW_NAME),
        Reading::New(_) => Next::Answer(Action::Create),
        Reading::Join(link) if link.trim().is_empty() => Next::Field(ids::JOIN_FIELD),
        Reading::Join(_) => Next::Answer(Action::RunJoin),
        Reading::Conversation | Reading::Members | Reading::Report(_) | Reading::Storage => Next::Nothing,
    }
}

extern "C" fn on_key(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if !crate::ui_screens::is_enter(&info) {
        return ui::typed();
    }
    let update = ui::with_app(&mut data, &mut info, |s, info, app| {
        typed(s, &state);
        match next(&s.reading) {
            Next::Field(id) => s.focus = Some(id),
            Next::Answer(action) => actions::run_on(s, info, app, action),
            Next::Nothing => {}
        }
    });
    OnTextInputReturn { update, valid: TextInputValid::Yes }
}

#[cfg(test)]
#[path = "my_name_test.rs"]
mod my_name_test;

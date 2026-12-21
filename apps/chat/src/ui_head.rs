//! The line over the messages: what is open, what it is about, and what can be done with it.

use azul::{
    callbacks::{TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType},
    dom::VirtualKeyCode,
    prelude::*,
    widgets::{OnTextInputReturn, TextInputState, TextInputValid},
};
use azul_appkit::l10n::t;
use azul_chat_core::space::{Space, SpaceKind, SpaceState};

use crate::{
    actions::{self, Action},
    field, ids,
    look::{count, div, face, face_with_dot, icon, icon_button, words},
    ui::{ChatApp, Facts, Side},
};

/// The longest search the field keeps, in characters.
const MAX_QUERY_CHARS: usize = 128;

pub(crate) fn head(s: &ChatApp, app: &RefAny, space: &Space) -> Dom {
    let title = s.title_of(space);
    let live = space.state == SpaceState::Active;
    let mut parts = Vec::new();
    if s.phone {
        parts.push(drawer_button(s, app));
    }
    if space.kind == SpaceKind::Channel {
        parts.push(icon("tag").with_class("c-headic"));
    } else {
        let others: Vec<&str> = space.people.iter().filter(|p| p.device != s.me).map(|p| p.device.as_str()).collect();
        let device = others.first().copied().unwrap_or_default();
        let picture = face(s.pictures.face(device), &title, device, 26);
        parts.push(face_with_dot(picture, others.iter().any(|d| s.is_here(d)), false).with_class("c-headic"));
    }
    parts.push(words("c-headname c-cut", title.as_str()));
    let topic = if space.state == SpaceState::Request { t("azchat-kind-request") } else { space.topic.clone() };
    if topic.is_empty() || s.phone {
        parts.push(div("c-grow", Vec::new()));
    } else {
        parts.push(words("c-topic c-cut", topic.as_str()));
    }
    let mut tools = Vec::new();
    if live {
        tools.push(icon_button(app, "call", "azchat-call", "", ids::HEAD_CALL, Action::Call(false)));
        if !s.phone {
            tools.push(icon_button(app, "videocam", "azchat-call-video", "", ids::HEAD_VIDEO, Action::Call(true)));
            let pins = if s.side == Side::Pins { "on" } else { "" };
            tools.push(icon_button(app, "push_pin", "azchat-pins", pins, ids::HEAD_PINS, Action::TogglePins));
            tools.push(if space.muted {
                icon_button(app, "notifications_off", "azchat-unmute", "red", ids::HEAD_MUTE, Action::ToggleMute)
            } else {
                icon_button(app, "notifications", "azchat-mute", "", ids::HEAD_MUTE, Action::ToggleMute)
            });
        }
    }
    if s.phone {
        tools.push(icon_button(app, "search", "azchat-search-placeholder", "", ids::HEAD_SEARCH, Action::Find));
    }
    let people = if !s.phone && s.shows_people() && s.side == Side::People { "on" } else { "" };
    tools.push(icon_button(app, "group", "azchat-people", people, ids::HEAD_PEOPLE, Action::TogglePeople));
    parts.push(div("c-headtools", tools));
    if !s.phone {
        parts.push(search(s, app));
    }
    div("c-head", parts).with_id(ids::HEAD)
}

/// A phone's way to the teams and the channels, with what waits there.
pub(crate) fn drawer_button(s: &ChatApp, app: &RefAny) -> Dom {
    let waits: usize = Facts::of(s).rows.iter().filter(|r| s.current.as_ref() != Some(&r.id)).map(crate::nav::SpaceRow::count).sum();
    let button = icon_button(app, "menu", "azchat-conversations", "", ids::HEAD_DRAWER, Action::ToggleSidebar);
    match count(waits) {
        Some(number) => {
            let number = number.with_css("margin: -18px 0px 0px -18px;");
            div("c-facebox", vec![button, number]).with_css("display: flex; flex-direction: row; align-items: center; margin-right: 6px;")
        }
        None => button,
    }
}

/// The search field: what it finds stands in the pane at the right.
pub(crate) fn search(s: &ChatApp, app: &RefAny) -> Dom {
    let input = field::line(s, &s.query, "azchat-search-placeholder", 0.8125)
        .with_on_text_input(app.clone(), on_text as TextInputOnTextInputCallbackType)
        .with_on_virtual_key_down(app.clone(), on_key as TextInputOnVirtualKeyDownCallbackType)
        .dom()
        .with_class("c-field")
        .with_id(ids::SEARCH);
    let mut parts = vec![input];
    if s.query.is_empty() {
        parts.push(icon("search"));
    } else {
        parts.push(icon_button(app, "close", "azchat-search-close", "small", ids::SEARCH_CLOSE, Action::CloseSearch));
    }
    div("c-search", parts)
}

extern "C" fn on_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let mut changed = false;
    if let Some(mut s) = data.downcast_mut::<ChatApp>() {
        let text: String = state.get_text().as_str().chars().take(MAX_QUERY_CHARS).collect();
        changed = s.query != text;
        s.query = text;
    }
    OnTextInputReturn { update: if changed { Update::RefreshDom } else { Update::DoNothing }, valid: TextInputValid::Yes }
}

/// Escape empties the search.
extern "C" fn on_key(mut data: RefAny, mut info: CallbackInfo, _state: TextInputState) -> OnTextInputReturn {
    let escape = info.get_current_keyboard_state().current_virtual_keycode.into_option() == Some(VirtualKeyCode::Escape);
    let update = if escape { actions::run(&mut data, &mut info, Action::CloseSearch) } else { Update::DoNothing };
    OnTextInputReturn { update, valid: TextInputValid::Yes }
}

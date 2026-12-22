//! A thread: the message it is about, its answers, a field to answer in. On a desktop it stands at the right of the messages, on a phone
//! it is a page of its own.

use azul::{
    callbacks::{TextAreaOnTextInputCallbackType, TextAreaOnVirtualKeyDownCallbackType},
    prelude::*,
    str::String as AzString,
    widgets::{OnTextInputReturn, TextAreaState, TextInputValid},
};
use azul_appkit::l10n::{t, t_args, Arg};
use azul_chat_core::log::{Marker, Message};

use crate::{
    actions::{self, Action},
    field, ids,
    look::{div, icon_button, words},
    nav,
    ui::{self, ChatApp},
    ui_composer::{enter_begins_a_line, field_key, FieldKey},
    ui_messages::{close, message, Pane},
};

fn root(s: &ChatApp) -> Option<&Message> {
    s.current_log()?.get(s.thread.as_deref()?)
}

/// The thread beside the messages; none where none is open.
pub(crate) fn pane(s: &ChatApp, app: &RefAny) -> Option<Dom> {
    let root = root(s)?;
    let head = div("c-panehead", vec![words("c-grow", t("azchat-thread-title")), close(app, ids::THREAD_CLOSE, Action::CloseThread)]);
    let mut parts = vec![head];
    parts.extend(inside(s, app, root));
    Some(div("c-pane wide", parts))
}

/// The thread as a phone's page.
pub(crate) fn page(s: &ChatApp, app: &RefAny) -> Option<Dom> {
    let root = root(s)?;
    let head = div(
        "c-head",
        vec![
            icon_button(app, "arrow_back", "azchat-back", "", ids::THREAD_CLOSE, Action::CloseThread),
            words("c-headname c-grow", t("azchat-thread-title")),
        ],
    );
    let mut parts = vec![head];
    parts.extend(inside(s, app, root));
    Some(div("p-page", parts))
}

fn inside(s: &ChatApp, app: &RefAny, root: &Message) -> Vec<Dom> {
    let answers: Vec<&Message> = s.current_log().map(|l| l.thread(&root.id)).unwrap_or_default();
    // no line of new messages in a thread: the marker is past every message
    let past = Marker { ts: u64::MAX, id: String::new() };
    let plan = nav::plan_rows(&answers, &past, &s.me, s.clock.offsets());
    let mut rows = vec![message(s, app, root, true, Pane::Thread, 0)];
    if !answers.is_empty() {
        let line = || div("c-dayline", Vec::new());
        let count = words("c-dayname", t_args("azchat-replies", &[("count", Arg::from(answers.len()))]));
        rows.push(div("c-day", vec![count.with_css("padding-left: 0px;"), line()]));
    }
    for (m, p) in answers.iter().zip(plan.iter()) {
        rows.push(message(s, app, m, p.head, Pane::Thread, p.index + 1));
    }
    rows.push(div("c-gap", Vec::new()).with_css("height: 1px;").with_id(ids::THREAD_END));
    let mut talk = vec![div("c-panelist flush", rows).with_id(ids::THREAD)];
    talk.extend(crate::tool_bar::bar(s, app, true));
    let list = div("c-talk", talk).with_callback(crate::tool_bar::LEFT, app.clone(), crate::tool_bar::on_left);
    let field = field::lines(s, &s.thread_draft, AzString::from(t("azchat-thread-placeholder").as_str()), s.thread_height)
        .with_on_text_input(app.clone(), on_text as TextAreaOnTextInputCallbackType)
        .with_on_virtual_key_down(app.clone(), on_key as TextAreaOnVirtualKeyDownCallbackType)
        .dom()
        .with_class("c-field")
        .with_css("margin-left: 6px;")
        .with_id(ids::THREAD_FIELD);
    let ready = if s.thread_draft.trim().is_empty() { "idle" } else { "lit" };
    let write = div(
        "c-write",
        vec![
            field,
            icon_button(app, "emoji_emotions", "azchat-signs", "", ids::THREAD_SIGNS, Action::Signs(true)),
            icon_button(app, "send", "azchat-send", ready, ids::THREAD_SEND, Action::SendThread),
        ],
    );
    // a phone's page covers the composer, where the window says what it has to say
    let said = crate::ui_composer::notice_words(s).filter(|_| s.phone);
    let foot = said.into_iter().chain([write]).collect();
    vec![list, div("c-foot", foot).with_css("padding-bottom: 14px;")]
}

/// The answer field was typed in: the text is kept.
extern "C" fn on_text(mut data: RefAny, info: CallbackInfo, state: TextAreaState) -> OnTextInputReturn {
    let mut rebuild = false;
    if let Some(mut s) = data.downcast_mut::<ChatApp>() {
        let typed = state.get_text().as_str().to_string();
        rebuild = typed.trim().is_empty() != s.thread_draft.trim().is_empty();
        s.thread_draft = typed;
        rebuild |= ui::fit_fields(&mut s, &info);
    }
    OnTextInputReturn { update: if rebuild { Update::RefreshDom } else { Update::DoNothing }, valid: TextInputValid::Yes }
}

/// Enter sends the answer, Shift+Enter begins a line; on a phone Enter does.
extern "C" fn on_key(mut data: RefAny, mut info: CallbackInfo, state: TextAreaState) -> OnTextInputReturn {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let lines = enter_begins_a_line(&mut data, &info);
    match field_key(key, lines) {
        FieldKey::Send => {
            let typed = state.get_text().as_str().to_string();
            let update = ui::with_app(&mut data, &mut info, |s, info, app| {
                s.thread_draft = typed;
                actions::run_on(s, info, app, Action::SendThread);
            });
            OnTextInputReturn { update, valid: TextInputValid::No }
        }
        FieldKey::NewLine => {
            info.create_text_input("\n");
            OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::No }
        }
        FieldKey::Other => OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes },
    }
}

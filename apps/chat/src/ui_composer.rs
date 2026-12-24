//! The composer: one rounded field that grows with the text, the plus before it, the voice message, the signs and Send behind it. Over it
//! stands what the text answers or edits, and the names that match a mention that is typed; under it who writes just now.
//!
//! Enter sends, Shift+Enter begins a line, Up in an empty field edits the last message of the person. On a phone Enter begins a line:
//! its keyboard has no other key for that, and Send stands beside the field.

use azul::{
    callbacks::{TextAreaOnTextInputCallbackType, TextAreaOnVirtualKeyDownCallbackType},
    dom::{AccessibilityRole, VirtualKeyCode},
    prelude::*,
    str::String as AzString,
    widgets::{OnTextInputReturn, TextAreaState, TextInputValid},
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces::{self, clickable_as, text},
};
use azul_chat_core::{people, space::{Person, Space, SpaceKind}};

use crate::{
    actions::{self, Action},
    field, ids,
    look::{button, div, face, icon, icon_button, words},
    nav,
    ui::{self, ChatApp},
    ui_messages::brief,
    voice_run,
};

/// The most names the mention list shows.
const MAX_MENTIONS_SHOWN: usize = 6;

/// The people of the conversation whose names start with the partial name typed after the last `@` of `draft`, not the writer.
#[must_use]
pub(crate) fn mention_candidates<'a>(draft: &str, people_here: &'a [Person], me: &str) -> Vec<&'a Person> {
    let Some(partial) = people::open_mention(draft) else { return Vec::new() };
    people::complete(people_here, partial).into_iter().filter(|p| p.device != me).take(MAX_MENTIONS_SHOWN).collect()
}

/// Whether Enter takes the first name of the mention list: one is offered, and the name is not typed out already.
fn picks_name(draft: &str, here: &[Person], me: &str) -> bool {
    let typed = people::open_mention(draft).unwrap_or_default().to_lowercase();
    let offered = mention_candidates(draft, here, me);
    !offered.is_empty() && offered.iter().all(|p| p.name.to_lowercase() != typed)
}

/// The composer of the open conversation.
pub(crate) fn composer(s: &ChatApp, app: &RefAny, space: &Space) -> Dom {
    let mut parts: Vec<Dom> = Vec::new();
    if s.is_alone() {
        let invite = button(app, "azchat-invite", "", ids::ALONE_INVITE, Action::ShowMembers).with_css("margin-left: 12px;");
        parts.push(div("c-notice", vec![words("c-grow", t("azchat-alone")), invite]).with_css("align-items: center;").with_id(ids::ALONE));
    }
    parts.extend(notice_bar(s));
    let candidates = mention_candidates(&s.draft, &space.people, &s.me);
    if !candidates.is_empty() {
        parts.push(names(s, app, &candidates));
    }
    let about = about(s, app);
    let under = about.is_some();
    parts.extend(about);
    let inside = match s.voice.recording.as_ref() {
        Some(recording) => recorder(app, recording),
        None => writer(s, app, space),
    };
    parts.push(div(if under { "c-write under" } else { "c-write" }, inside));
    parts.push(typing(s));
    div("c-foot", parts).with_id(ids::COMPOSER)
}

fn writer(s: &ChatApp, app: &RefAny, space: &Space) -> Vec<Dom> {
    let title = s.title_of(space);
    let place = if space.kind == SpaceKind::Channel { format!("#{title}") } else { title };
    let hint = AzString::from(t_args("azchat-message-to", &[("name", Arg::from(place))]).as_str());
    let input = field::lines(s, &s.draft, hint, s.draft_height)
        .with_on_text_input(app.clone(), on_text as TextAreaOnTextInputCallbackType)
        .with_on_virtual_key_down(app.clone(), on_key as TextAreaOnVirtualKeyDownCallbackType)
        .dom()
        .with_class("c-field")
        .with_callback(EventFilter::Focus(FocusEventFilter::VirtualKeyUp), app.clone(), on_key_up)
        .with_id(ids::COMPOSER_FIELD);
    let ready = !s.draft.trim().is_empty();
    vec![
        icon_button(app, "add_circle", "azchat-attach", "", ids::COMPOSER_ATTACH, Action::Attach),
        input,
        icon_button(app, "mic", "azchat-voice-record", "", ids::COMPOSER_RECORD, Action::Record),
        icon_button(app, "emoji_emotions", "azchat-signs", "", ids::COMPOSER_SIGNS, Action::Signs(false)),
        icon_button(app, "send", "azchat-send", if ready { "lit" } else { "idle" }, ids::COMPOSER_SEND, Action::Send),
    ]
}

/// While a voice message is recorded: how loud, how long, away with it, send it.
fn recorder(app: &RefAny, recording: &voice_run::Recording) -> Vec<Dom> {
    let shown = recording.levels.len().saturating_sub(90);
    let bars = recording.levels[shown..]
        .iter()
        .map(|level| div("c-peak", Vec::new()).with_css(format!("height: {:.0}px;", 3.0 + level.clamp(0.0, 1.0).sqrt() * 25.0)))
        .collect();
    vec![
        icon_button(app, "delete", "azchat-voice-drop", "", ids::RECORD_DROP, Action::RecordDrop),
        div(
            "c-rec",
            vec![
                div("c-recdot", Vec::new()),
                words("c-long", nav::length_text(recording.length_ms())).with_css("margin-left: 0px;"),
                div("c-recwave", bars),
                voice_run::microphone(app),
            ],
        )
        .with_id(ids::RECORDING),
        icon_button(app, "send", "azchat-send", "lit", ids::COMPOSER_SEND, Action::RecordSend),
    ]
}

/// What the text is about: the message it edits, or the one it answers.
fn about(s: &ChatApp, app: &RefAny) -> Option<Dom> {
    let words_of = if s.editing.is_some() {
        vec![icon("edit").with_css("margin-right: 8px;"), words("c-grow", t("azchat-editing"))]
    } else {
        let m = s.quote.as_deref().and_then(|id| s.current_log().and_then(|l| l.get(id)))?;
        vec![
            text(t("azchat-answering")),
            words("c-aboutname", s.shown_name(m)),
            words("c-grow c-cut", brief(m)).with_css("margin-left: 8px;"),
        ]
    };
    let mut parts = words_of;
    parts.push(icon_button(app, "close", "azchat-cancel", "small", ids::COMPOSER_CANCEL, Action::CancelContext));
    Some(div("c-about", parts).with_id(ids::COMPOSER_CONTEXT))
}

/// The names that match, one under the other.
fn names(s: &ChatApp, app: &RefAny, candidates: &[&Person]) -> Dom {
    let rows = candidates
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let row = div(
                if i == 0 { "c-namesrow on" } else { "c-namesrow" },
                vec![div("c-facebox", vec![face(s.pictures.face(&p.device), &p.name, &p.device, 24)]), text(p.name.as_str())],
            )
            .with_id(ids::mention_row(i));
            clickable_as(row, &p.name, AccessibilityRole::ListItem, actions::action_ref(app, Action::PickMention(i)), actions::on_action)
        })
        .collect();
    div("c-names", rows).with_id(ids::MENTION_LIST)
}

/// Who writes just now. The line keeps its room, so nothing moves when somebody begins.
fn typing(s: &ChatApp) -> Dom {
    let who = s.who_types();
    let said = match who.as_slice() {
        [] => return div("c-typing", Vec::new()),
        [one] => t_args("azchat-types-one", &[("name", Arg::from(one.clone()))]),
        [one, two] => t_args("azchat-types-two", &[("name", Arg::from(one.clone())), ("other", Arg::from(two.clone()))]),
        _ => t("azchat-types-many"),
    };
    div("c-typing", vec![icon("more_horiz"), text(said)]).with_id(ids::TYPING)
}

/// What the window has to say: about the last thing that was done, and that something is not on the disk for as long as it is so.
pub(crate) fn said(s: &ChatApp) -> String {
    let unkept = s.unkept.values().next().map(|left| left.why.clone());
    let close = s.close.told.then(|| t("azchat-close-without"));
    let lines = [Some(s.notice.clone()), unkept, close];
    lines.into_iter().flatten().filter(|line| !line.is_empty()).collect::<Vec<String>>().join(" ")
}

fn notice_bar(s: &ChatApp) -> Option<Dom> {
    let said = said(s);
    // (a dialog says it itself)
    (!said.is_empty() && !s.dialog_open()).then(|| pieces::selectable(div("c-notice", vec![text(said)])).with_id(ids::STATUS))
}

/// [`notice_bar`] for a page.
pub(crate) fn notice_words(s: &ChatApp) -> Option<Dom> {
    notice_bar(s).map(|bar| bar.with_css("margin-top: 14px;"))
}

/// [`notice_bar`] where there is no composer.
pub(crate) fn notice(s: &ChatApp) -> Dom {
    div("c-foot", notice_bar(s).into_iter().collect())
}

/// The field was typed in: the text is kept, the others are told that somebody writes. The window is rebuilt when the mention list or
/// the Send button changes, and when a line begins.
extern "C" fn on_text(mut data: RefAny, mut info: CallbackInfo, state: TextAreaState) -> OnTextInputReturn {
    let mut rebuild = false;
    let app = data.clone();
    if let Some(mut guard) = data.downcast_mut::<ChatApp>() {
        let s = &mut *guard;
        let typed: String = state.get_text().as_str().to_string();
        let here = s.current_space().map(|sp| sp.people.as_slice()).unwrap_or_default();
        let of = |draft: &str| -> Vec<String> { mention_candidates(draft, here, &s.me).iter().map(|p| p.device.clone()).collect() };
        rebuild = of(&s.draft) != of(&typed) || s.draft.trim().is_empty() != typed.trim().is_empty();
        s.draft = typed;
        if !s.draft.trim().is_empty() && s.editing.is_none() {
            crate::peer_link::say_typing(s);
        }
        if ui::fit_fields(s, &info) {
            rebuild = true;
            ui::stay_at_end(s);
            ui::scroll_later(&mut info, &app);
        }
    }
    OnTextInputReturn { update: if rebuild { Update::RefreshDom } else { Update::DoNothing }, valid: TextInputValid::Yes }
}

/// What a key does in a field of messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldKey {
    Send,
    NewLine,
    /// The field's own.
    Other,
}

/// What `key` does in a field; `lines`: Enter begins a line in it ([`enter_begins_a_line`]).
pub(crate) fn field_key(key: Option<VirtualKeyCode>, lines: bool) -> FieldKey {
    match key {
        Some(VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter) if lines => FieldKey::NewLine,
        Some(VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter) => FieldKey::Send,
        _ => FieldKey::Other,
    }
}

/// With Shift, and always on a phone.
pub(crate) fn enter_begins_a_line(data: &mut RefAny, info: &CallbackInfo) -> bool {
    info.get_key_modifiers().shift || data.downcast_ref::<ChatApp>().is_some_and(|s| s.phone)
}

extern "C" fn on_key(mut data: RefAny, mut info: CallbackInfo, state: TextAreaState) -> OnTextInputReturn {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let lines = enter_begins_a_line(&mut data, &info);
    let typed = state.get_text().as_str().to_string();
    let done = |update: Update| OnTextInputReturn { update, valid: TextInputValid::No };
    match field_key(key, lines) {
        FieldKey::Send => done(ui::with_app(&mut data, &mut info, |s, info, app| {
            s.draft = typed;
            // Enter takes the first name of an open mention list
            let here: Vec<Person> = s.current_space().map(|sp| sp.people.clone()).unwrap_or_default();
            let names = picks_name(&s.draft, &here, &s.me);
            actions::run_on(s, info, app, if names { Action::PickMention(0) } else { Action::Send });
        })),
        FieldKey::NewLine => {
            info.create_text_input("\n");
            done(Update::DoNothing)
        }
        FieldKey::Other => OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes },
    }
}

/// Up in the empty field edits the last message of the person (`ui::released`: why it is heard when the key comes up).
extern "C" fn on_key_up(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((_, false, false)) = ui::released(&info, &[VirtualKeyCode::Up]) else { return Update::DoNothing };
    ui::with_app_if(&mut data, &mut info, |s, _info, _| edit_last(s))
}

/// Edits the last message of the person when nothing is typed. Whether there is one.
pub(crate) fn edit_last(s: &mut ChatApp) -> bool {
    if s.editing.is_some() || !s.draft.trim().is_empty() || s.over.is_open() {
        return false;
    }
    let last = s.current_log().and_then(|l| l.last_own(&s.me)).map(|m| (m.id.clone(), m.text.clone()));
    let Some((id, text)) = last else { return false };
    actions::begin_edit(s, &id, &text);
    true
}

#[cfg(test)]
#[path = "ui_composer_test.rs"]
mod ui_composer_test;

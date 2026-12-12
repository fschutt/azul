//! The composer: the field, Send and Attach under the message list. Enter sends. A message that is being edited says so over the
//! field, with a button that gives the edit up. While a name is typed after an `@` the people of the conversation who match it are
//! listed over the field; a tap puts the name in.
//!
//! The text is kept in `ChatApp::draft` while it is typed, so that a window rebuilt for another reason (the mention list opening, a
//! message arriving) puts the field back as it was. The window is rebuilt while typing only when the mention list changes.

use azul::{
    callbacks::{ButtonOnClickCallbackType, TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType},
    dom::{AccessibilityRole, VirtualKeyCode},
    prelude::*,
    widgets::{OnTextInputReturn, TextInput, TextInputState, TextInputValid},
};
use azul_appkit::{
    l10n::label,
    pieces::{block, clickable_as, column, flex_row, text},
};
use azul_chat_core::{people, space::{Person, Space}};

use crate::{
    actions::{self, Action},
    ids,
    ui::{self, ChatApp},
    ui_messages::icon_button,
};

/// The most names the mention list shows.
const MAX_MENTIONS_SHOWN: usize = 6;

/// The people of the conversation whose names start with the partial name typed after the last `@` of `draft`, not the writer.
#[must_use]
pub(crate) fn mention_candidates<'a>(draft: &str, people_here: &'a [Person], me: &str) -> Vec<&'a Person> {
    let Some(partial) = people::open_mention(draft) else { return Vec::new() };
    people::complete(people_here, partial).into_iter().filter(|p| p.device != me).take(MAX_MENTIONS_SHOWN).collect()
}

/// The composer of the open conversation.
pub(crate) fn composer(s: &ChatApp, app: &RefAny, space: &Space) -> Dom {
    let mut parts: Vec<Dom> = Vec::new();
    if s.editing.is_some() {
        parts.push(context_bar(app));
    }
    let candidates = mention_candidates(&s.draft, &space.people, &s.me);
    if !candidates.is_empty() {
        parts.push(mention_list(app, &candidates));
    }
    parts.push(input_row(s, app));
    column("flex-shrink: 0; padding: 6px 12px 10px 12px; border-top: 1px solid rgba(128, 128, 128, 0.25);", parts).with_id(ids::COMPOSER)
}

/// "Editing message" over the field, and the button that gives the edit up.
fn context_bar(app: &RefAny) -> Dom {
    flex_row(
        "padding: 2px 0px 6px 0px; font-size: 0.8125rem; color: system:secondary-text;",
        vec![
            Dom::create_icon(azul::str::String::from("edit")).with_css("font-size: 16px; margin-right: 6px;"),
            block("flex-grow: 1;", text(azul_appkit::l10n::t("azchat-editing"))),
            icon_button(
                "close",
                "azchat-edit-cancel",
                ids::COMPOSER_CANCEL,
                actions::action_ref(app, Action::CancelContext),
                actions::on_action as ButtonOnClickCallbackType,
            ),
        ],
    )
    .with_id(ids::COMPOSER_CONTEXT)
}

/// The names that match, one under the other.
fn mention_list(app: &RefAny, candidates: &[&Person]) -> Dom {
    let rows: Vec<Dom> = candidates
        .iter()
        .enumerate()
        .map(|(i, p)| {
            clickable_as(
                flex_row("padding: 6px 8px; font-size: 0.875rem;", vec![text(p.name.as_str())]).with_id(ids::mention_row(i)),
                &p.name,
                AccessibilityRole::ListItem,
                actions::action_ref(app, Action::PickMention(i)),
                actions::on_action,
            )
        })
        .collect();
    column("margin-bottom: 6px; border-radius: 6px; border: 1px solid rgba(128, 128, 128, 0.4);", rows).with_id(ids::MENTION_LIST)
}

/// The field with Attach before it and Send after it.
fn input_row(s: &ChatApp, app: &RefAny) -> Dom {
    let field = TextInput::create()
        .with_text(s.draft.as_str())
        .with_placeholder(label("azchat-message-placeholder"))
        .with_accessibility_name(label("azchat-message-placeholder"))
        .with_on_text_input(app.clone(), on_composer_text as TextInputOnTextInputCallbackType)
        .with_on_virtual_key_down(app.clone(), on_composer_key as TextInputOnVirtualKeyDownCallbackType)
        .dom()
        .with_css("flex-grow: 1; flex-shrink: 1; flex-basis: 0px; min-width: 0px; margin: 0px 6px;")
        .with_id(ids::COMPOSER_FIELD);
    flex_row(
        "",
        vec![
            icon_button(
                "attach_file",
                "azchat-attach",
                ids::COMPOSER_ATTACH,
                actions::action_ref(app, Action::Attach),
                actions::on_action as ButtonOnClickCallbackType,
            ),
            field,
            icon_button(
                "send",
                "azchat-send",
                ids::COMPOSER_SEND,
                actions::action_ref(app, Action::Send),
                actions::on_action as ButtonOnClickCallbackType,
            ),
        ],
    )
}

/// The field was typed in: the text is kept. The window is rebuilt only when the mention list opens, changes or closes.
extern "C" fn on_composer_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let mut rebuild = false;
    if let Some(mut s) = data.downcast_mut::<ChatApp>() {
        let typed: String = state.get_text().as_str().to_string();
        let people_here: Vec<Person> = s.current_space().map(|sp| sp.people.clone()).unwrap_or_default();
        let before: Vec<String> = mention_candidates(&s.draft, &people_here, &s.me).iter().map(|p| p.device.clone()).collect();
        s.draft = typed;
        let after: Vec<String> = mention_candidates(&s.draft, &people_here, &s.me).iter().map(|p| p.device.clone()).collect();
        rebuild = before != after;
    }
    OnTextInputReturn { update: if rebuild { Update::RefreshDom } else { Update::DoNothing }, valid: TextInputValid::Yes }
}

/// Enter sends what the field holds.
extern "C" fn on_composer_key(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let update = match key {
        Some(VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter) => {
            let typed = state.get_text().as_str().to_string();
            ui::with_app(&mut data, &mut info, |s, info, app| {
                s.draft = typed;
                actions::run_on(s, info, app, Action::Send);
            })
        }
        _ => Update::DoNothing,
    };
    OnTextInputReturn { update, valid: TextInputValid::Yes }
}

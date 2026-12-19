//! The thread in azul's `Preview`: the message it is about at the top, its answers under it, a field to answer in. On a desktop the
//! Preview is docked at the right of the message list; on a phone it is the bottom pane. It opens from a message's "N replies" line or
//! from the toolbar's Reply, and closes with the button at the end of its header or with Escape.
//!
//! The sizes of the text written here are in `rem`, never in px.

use azul::{
    callbacks::{ButtonOnClickCallbackType, PreviewOnEventCallbackType, TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType},
    dom::VirtualKeyCode,
    prelude::*,
    widgets::{OnTextInputReturn, Preview, PreviewEvent, PreviewEventKind, TextInput, TextInputState, TextInputValid},
};
use azul_appkit::{
    l10n::{label, t},
    pieces::{block, column, flex_row, text},
};
use azul_chat_core::log::{Marker, Message};

use crate::{
    actions::{self, Action},
    ids, nav,
    ui::{self, ChatApp, Reading},
    ui_messages::{icon_button, message_block, Pane},
};

/// The widest or tallest a Preview is taken to be from what a drag reported, px.
pub(crate) const PREVIEW_SIZE_MAX: f32 = 4_000.0;

/// A pane size a drag reported, held to what the app keeps: a number that is no size is 0 (the widget's default), a size beyond
/// [`PREVIEW_SIZE_MAX`] is the limit.
#[must_use]
pub(crate) fn clamped_preview_size(size: f32) -> f32 {
    if size.is_finite() && size > 0.0 {
        size.min(PREVIEW_SIZE_MAX)
    } else {
        0.0
    }
}

/// The Preview of the window now; `None` where it has none (no thread is open, or a screen has the whole window).
pub(crate) fn preview(s: &ChatApp, app: &RefAny) -> Option<Preview> {
    if !matches!(s.reading, Reading::Conversation) || !s.preview_open {
        return None;
    }
    let root_id = s.thread.as_deref()?;
    let log = s.current_log()?;
    let root = log.get(root_id)?;
    let preview = Preview::create(Dom::create_div(), pane(s, app, root))
        .with_title(label("azchat-thread-title"))
        .with_size(clamped_preview_size(s.preview_size))
        .with_open(true)
        .with_form(s.form)
        .with_dom_id(ids::PREVIEW)
        .with_on_event(app.clone(), on_preview as PreviewOnEventCallbackType)
        .with_header_end(icon_button(
            "close",
            "azchat-thread-close",
            ids::THREAD_CLOSE,
            actions::action_ref(app, Action::CloseThread),
            actions::on_action as ButtonOnClickCallbackType,
        ));
    Some(preview)
}

/// The pane: the message, its answers, the field.
fn pane(s: &ChatApp, app: &RefAny, root: &Message) -> Dom {
    let replies: Vec<&Message> = s.current_log().map(|l| l.thread(&root.id)).unwrap_or_default();
    // no line of new messages in a thread: the marker is past every message
    let past = Marker { ts: u64::MAX, id: String::new() };
    let plan = nav::plan_rows(&replies, &past, &s.me, s.offset_secs);
    let mut rows: Vec<Dom> = vec![message_block(s, app, root, true, Pane::Thread, 0)];
    let note = if replies.is_empty() { t("azchat-thread-no-answers") } else { String::new() };
    if !note.is_empty() {
        rows.push(block("font-size: 0.8125rem; color: system:secondary-text; padding: 8px 12px;", text(note)));
    }
    for (m, p) in replies.iter().zip(plan.iter()) {
        rows.push(message_block(s, app, m, p.head, Pane::Thread, p.index + 1));
    }
    let list = column("flex-grow: 1; min-height: 0px; overflow-y: auto; padding: 4px 0px;", rows).with_id(ids::THREAD);
    let field = TextInput::create()
        .with_text(s.thread_draft.as_str())
        .with_placeholder(label("azchat-thread-placeholder"))
        .with_accessibility_name(label("azchat-thread-placeholder"))
        .with_on_text_input(app.clone(), on_thread_text as TextInputOnTextInputCallbackType)
        .with_on_virtual_key_down(app.clone(), on_thread_key as TextInputOnVirtualKeyDownCallbackType)
        .dom()
        .with_css("flex-grow: 1; flex-shrink: 1; flex-basis: 0px; min-width: 0px; margin-right: 6px;")
        .with_id(ids::THREAD_FIELD);
    let send = icon_button(
        "send",
        "azchat-send",
        ids::THREAD_SEND,
        actions::action_ref(app, Action::SendThread),
        actions::on_action as ButtonOnClickCallbackType,
    );
    column(
        "height: 100%; min-height: 0px; min-width: 0px;",
        vec![
            list,
            flex_row("flex-shrink: 0; padding: 6px 12px 10px 12px; border-top: 1px solid rgba(128, 128, 128, 0.25);", vec![field, send]),
        ],
    )
}

/// The pane's size as a drag reports it: kept for the next build. The foot row "Collapse" closes the thread as the cross at the end
/// of the header does.
extern "C" fn on_preview(mut data: RefAny, mut info: CallbackInfo, event: PreviewEvent) -> Update {
    if event.kind == PreviewEventKind::Collapsed {
        return actions::run(&mut data, &mut info, Action::CloseThread);
    }
    // while the pane is dragged the widget moves it; a rebuild is for where it settled
    ui::with_app_if(&mut data, &mut info, |s, _info, _| {
        s.preview_size = clamped_preview_size(event.size);
        event.kind == PreviewEventKind::Settled
    })
}

/// The answer field was typed in: the text is kept.
extern "C" fn on_thread_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<ChatApp>() {
        s.thread_draft = state.get_text().as_str().to_string();
    }
    ui::typed()
}

/// Enter sends the answer.
extern "C" fn on_thread_key(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let update = match key {
        Some(VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter) => {
            let typed = state.get_text().as_str().to_string();
            ui::with_app(&mut data, &mut info, |s, info, app| {
                s.thread_draft = typed;
                actions::run_on(s, info, app, Action::SendThread);
            })
        }
        _ => Update::DoNothing,
    };
    OnTextInputReturn { update, valid: TextInputValid::Yes }
}

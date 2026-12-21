//! The screens that REPLACE the message pane while they are open: a new conversation, join by link, the people of a conversation,
//! the report of a message, where the chats are kept. The kit's rows (`kit::row`, `kit::note`) lay the forms out; a phone has them
//! one under the other as a desktop has them, in the width it has.
//!
//! `body` is the main view of the window: the open conversation, or one of these screens.

use azul::{
    callbacks::{SwitchOnToggleCallbackType, TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType},
    dom::{AccessibilityRole, VirtualKeyCode},
    prelude::*,
    str::String as AzString,
    widgets::{Avatar, AvatarSize, ButtonType, OnTextInputReturn, Switch, TextInput, TextInputState, TextInputValid},
};
use azul_appkit::{
    l10n::{label, t, t_args, Arg},
    look::NARROW,
    pieces::{block, clickable_as, column, flex_row, text},
    ui as kit,
};
use azul_chat_core::{people, space::SpaceKind};

use crate::{
    actions::{self, Action},
    ids, nav,
    ui::{self, ChatApp, Facts, NewForm, Reading, ReportForm, REPORT_REASONS},
    ui_messages::{self, action_button},
};

/// The most people the picker lists at a time (the search narrows it).
const MAX_PICKER_ROWS: usize = 100;
/// The most characters of the reported message the report screen quotes.
const QUOTE_CHARS: usize = 240;

const SCREEN_CSS: &str = "flex-grow: 1; min-height: 0px; min-width: 0px; overflow-y: auto; padding: 16px;";
const HEADING: &str = "font-size: 1.125rem; font-weight: 600; margin-bottom: 8px;";

/// The main view of the window now.
pub(crate) fn body(s: &ChatApp, app: &RefAny, _facts: &Facts) -> Dom {
    if s.locked() {
        return ui_messages::locked(app);
    }
    match &s.reading {
        Reading::Conversation => ui_messages::conversation(s, app),
        Reading::New(form) => new_screen(s, app, form),
        Reading::Join(link) => join_screen(app, link),
        Reading::Members => members_screen(s, app),
        Reading::Report(form) => report_screen(s, app, form),
        Reading::Storage => storage_screen(s, app),
    }
}

fn screen(id: AzString, title: &str, children: Vec<Dom>) -> Dom {
    let mut all = vec![block(HEADING, text(t(title)))];
    all.extend(children);
    column(SCREEN_CSS, all).with_id(id)
}

fn buttons(children: Vec<Dom>) -> Dom {
    flex_row("gap: 0.5rem; flex-wrap: wrap; margin-top: 16px;", children)
}

/// A row that is a switch of the form: the box, the words.
fn tick_row(on: bool, words: &str, id: AzString, data: RefAny, role: AccessibilityRole) -> Dom {
    let icon = if on { "check_box" } else { "check_box_outline_blank" };
    clickable_as(
        flex_row(
            "padding: 6px 4px; font-size: 0.875rem;",
            vec![Dom::create_icon(AzString::from(icon)).with_css("font-size: 20px; margin-right: 8px;"), text(t(words))],
        )
        .with_id(id),
        words,
        role,
        data,
        actions::on_action,
    )
}

// ==== New conversation ====

/// The style of a text field in a form row (`kit::row`): it takes what is left of the row beside its label. On a phone the row stacks
/// (the label over the field), and a field that only grows along the row would be as wide as its text; it takes the width of the row.
pub(crate) fn field_style() -> String {
    format!("flex-grow: 1; min-width: 0px; {NARROW} {{ width: 100%; }}")
}

fn new_screen(s: &ChatApp, app: &RefAny, form: &NewForm) -> Dom {
    let kinds = [
        (SpaceKind::Channel, "azchat-kind-channel"),
        (SpaceKind::Direct, "azchat-kind-direct"),
        (SpaceKind::Group, "azchat-kind-group"),
    ];
    let kind_buttons: Vec<Dom> = kinds
        .iter()
        .enumerate()
        .map(|(i, (kind, words))| {
            let selected = *kind == form.kind;
            action_button(
                app,
                words,
                ids::kind_button(i),
                Action::SetNewKind(*kind),
                if selected { ButtonType::Primary } else { ButtonType::Default },
            )
        })
        .collect();
    let mut rows = vec![flex_row("gap: 0.5rem; flex-wrap: wrap; margin-bottom: 12px;", kind_buttons).with_id(ids::NEW_KIND)];
    if form.kind == SpaceKind::Channel {
        rows.push(kit::row(
            "azchat-new-name",
            TextInput::create()
                .with_text(form.name.as_str())
                .with_placeholder(label("azchat-new-name-placeholder"))
                .with_accessibility_name(label("azchat-new-name"))
                .with_on_text_input(app.clone(), on_new_name as TextInputOnTextInputCallbackType)
                .dom()
                .with_css(field_style())
                .with_id(ids::NEW_NAME),
        ));
        rows.push(kit::note(&t("azchat-new-channel-note")));
    }
    if form.kind != SpaceKind::Channel || !s.contacts().is_empty() {
        rows.push(picker(s, app, form));
    }
    rows.push(buttons(vec![
        action_button(app, "azchat-create", ids::NEW_CREATE, Action::CreateConversation, ButtonType::Primary),
        action_button(app, "azchat-cancel", ids::NEW_CANCEL, Action::BackToConversation, ButtonType::Default),
        // a phone's band has no ribbon over it: the link of a conversation somebody sent is joined from here
        action_button(app, "azchat-join-by-link", ids::NEW_JOIN, Action::JoinByLink, ButtonType::Default),
    ]));
    screen(ids::NEW_SCREEN, "azchat-new-conversation", rows)
}

/// The people of the directory, with a search over them and a box before each.
fn picker(s: &ChatApp, app: &RefAny, form: &NewForm) -> Dom {
    let contacts = s.contacts();
    let mut parts: Vec<Dom> = vec![block("font-size: 0.875rem; font-weight: 600; margin: 4px 0px;", text(t("azchat-pick-people")))];
    if contacts.is_empty() {
        parts.push(kit::note(&t("azchat-no-directory")));
        return column("", parts).with_id(ids::NEW_PEOPLE);
    }
    parts.push(
        TextInput::create_search()
            .with_text(form.query.as_str())
            .with_placeholder(label("azchat-pick-search"))
            .with_accessibility_name(label("azchat-pick-search"))
            .with_on_text_input(app.clone(), on_new_query as TextInputOnTextInputCallbackType)
            .dom()
            .with_css("flex-grow: 1; min-width: 0px; margin-bottom: 6px;"),
    );
    let shown = people::matching(&contacts, &form.query);
    for (i, c) in shown.iter().take(MAX_PICKER_ROWS).enumerate() {
        let on = form.picked.contains(&c.id);
        let icon = if on { "check_box" } else { "check_box_outline_blank" };
        let mut cells = vec![
            Dom::create_icon(AzString::from(icon)).with_css("font-size: 20px; margin-right: 8px; flex-shrink: 0;"),
            Avatar::create(AzString::from(nav::initials(&c.name).as_str())).with_size(AvatarSize::Small).dom(),
            block("margin-left: 8px; font-size: 0.875rem;", text(c.name.as_str())),
        ];
        if !c.reachable {
            cells.push(block("margin-left: 8px; font-size: 0.75rem; color: system:secondary-text;", text(t("azchat-by-link"))));
        }
        parts.push(
            clickable_as(
                flex_row("padding: 4px 4px;", cells).with_id(ids::person_row(i)),
                &c.name,
                AccessibilityRole::ListItem,
                actions::action_ref(app, Action::PickPerson(i)),
                actions::on_action,
            ),
        );
    }
    column("", parts).with_id(ids::NEW_PEOPLE)
}

extern "C" fn on_new_name(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<ChatApp>() {
        if let Reading::New(form) = &mut s.reading {
            form.name = state.get_text().as_str().to_string();
        }
    }
    ui::typed()
}

/// The picker's search was typed in: the list is narrowed while the text stays.
extern "C" fn on_new_query(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let mut changed = false;
    if let Some(mut s) = data.downcast_mut::<ChatApp>() {
        if let Reading::New(form) = &mut s.reading {
            let text = state.get_text().as_str().to_string();
            changed = form.query != text;
            form.query = text;
        }
    }
    OnTextInputReturn { update: if changed { Update::RefreshDom } else { Update::DoNothing }, valid: TextInputValid::Yes }
}

// ==== Join by link ====

fn join_screen(app: &RefAny, link: &str) -> Dom {
    let field = TextInput::create()
        .with_text(link)
        .with_placeholder(label("azchat-join-placeholder"))
        .with_accessibility_name(label("azchat-join-by-link"))
        .with_on_text_input(app.clone(), on_join_text as TextInputOnTextInputCallbackType)
        .with_on_virtual_key_down(app.clone(), on_join_key as TextInputOnVirtualKeyDownCallbackType)
        .dom()
        .with_css(field_style())
        .with_id(ids::JOIN_FIELD);
    screen(
        ids::JOIN_SCREEN,
        "azchat-join-by-link",
        vec![
            kit::note(&t("azchat-join-note")),
            kit::row("azchat-join-link", field),
            buttons(vec![
                action_button(app, "azchat-join", ids::JOIN_RUN, Action::RunJoin, ButtonType::Primary),
                action_button(app, "azchat-cancel", ids::NEW_CANCEL, Action::BackToConversation, ButtonType::Default),
            ]),
        ],
    )
}

extern "C" fn on_join_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<ChatApp>() {
        if let Reading::Join(link) = &mut s.reading {
            *link = state.get_text().as_str().to_string();
        }
    }
    ui::typed()
}

extern "C" fn on_join_key(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let update = match key {
        Some(VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter) => {
            let typed = state.get_text().as_str().to_string();
            ui::with_app(&mut data, &mut info, |s, info, app| {
                s.reading = Reading::Join(typed);
                actions::run_on(s, info, app, Action::RunJoin);
            })
        }
        _ => Update::DoNothing,
    };
    OnTextInputReturn { update, valid: TextInputValid::Yes }
}

// ==== The people ====

fn members_screen(s: &ChatApp, app: &RefAny) -> Dom {
    let Some(space) = s.current_space() else {
        return screen(ids::MEMBERS_SCREEN, "azchat-people", vec![kit::note(&t("azchat-none-open"))]);
    };
    let rows: Vec<Dom> = space
        .people
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let you = p.device == s.me;
            let name = if you { t("azchat-you") } else if p.name.is_empty() { t("azchat-someone") } else { p.name.clone() };
            flex_row(
                "padding: 4px 0px;",
                vec![
                    Avatar::create(AzString::from(nav::initials(&name).as_str())).with_size(AvatarSize::Small).dom(),
                    block("margin-left: 10px; font-size: 0.875rem;", text(name)),
                ],
            )
            .with_id(ids::person_row(i))
        })
        .collect();
    let mut parts = vec![
        block("font-size: 0.875rem; font-weight: 600; margin: 4px 0px;", text(t_args("azchat-people-count", &[("count", Arg::from(space.people.len()))]))),
        column("", rows).with_id(ids::MEMBERS_LIST),
    ];
    if !space.link.is_empty() {
        parts.push(block("font-size: 0.875rem; font-weight: 600; margin: 16px 0px 4px 0px;", text(t("azchat-invite-link"))));
        parts.push(
            block("font-size: 0.75rem; overflow-wrap: anywhere; color: system:secondary-text;", text(space.link.as_str()))
                .with_id(ids::MEMBERS_LINK),
        );
        parts.push(kit::note(&t("azchat-invite-note")));
        parts.push(buttons(vec![action_button(
            app,
            if s.link_copied { "azchat-link-copied" } else { "azchat-copy-link" },
            ids::MEMBERS_COPY,
            Action::CopyLink,
            ButtonType::Default,
        )]));
    }
    parts.push(if s.confirm_leave {
        column(
            "margin-top: 16px;",
            vec![
                block("font-size: 0.875rem; font-weight: 600;", text(t("azchat-leave-ask"))),
                buttons(vec![
                    action_button(app, "azchat-leave", ids::MEMBERS_LEAVE_NOW, Action::LeaveNow, ButtonType::Danger),
                    action_button(app, "azchat-cancel", ids::MEMBERS_LEAVE_KEEP, Action::LeaveKeep, ButtonType::Default),
                ]),
            ],
        )
    } else {
        buttons(vec![
            action_button(app, "azchat-leave", ids::MEMBERS_LEAVE, Action::Leave, ButtonType::Danger),
            action_button(app, "azchat-back", ids::NEW_CANCEL, Action::BackToConversation, ButtonType::Default),
        ])
    });
    parts.push(kit::note(&t("azchat-leave-note")));
    screen(ids::MEMBERS_SCREEN, "azchat-people", parts)
}

// ==== Report ====

fn report_screen(s: &ChatApp, app: &RefAny, form: &ReportForm) -> Dom {
    let message = s.current_log().and_then(|l| l.get(&form.message));
    let mut parts: Vec<Dom> = Vec::new();
    if let Some(m) = message {
        let quote: String = m.text.chars().take(QUOTE_CHARS).collect();
        parts.push(
            column(
                "padding: 8px 12px; margin-bottom: 12px; border-left: 3px solid rgba(128, 128, 128, 0.5);",
                vec![
                    block("font-size: 0.8125rem; font-weight: 700;", text(s.shown_name(m))),
                    block("font-size: 0.875rem; overflow-wrap: anywhere;", text(quote)),
                ],
            ),
        );
    }
    parts.push(block("font-size: 0.875rem; font-weight: 600; margin-bottom: 4px;", text(t("azchat-report-why"))));
    for i in 0..REPORT_REASONS {
        let words = format!("azchat-reason-{i}");
        let on = form.reason == i;
        let icon = if on { "radio_button_checked" } else { "radio_button_unchecked" };
        parts.push(clickable_as(
            flex_row(
                "padding: 6px 4px; font-size: 0.875rem;",
                vec![Dom::create_icon(AzString::from(icon)).with_css("font-size: 20px; margin-right: 8px;"), text(t(&words))],
            )
            .with_id(ids::reason_row(i)),
            &words,
            AccessibilityRole::RadioButton,
            actions::action_ref(app, Action::ReportReason(i)),
            actions::on_action,
        ));
    }
    parts.push(tick_row(form.block, "azchat-report-block", ids::REPORT_BLOCK, actions::action_ref(app, Action::ReportToggleBlock), AccessibilityRole::CheckButton));
    parts.push(kit::note(&t("azchat-report-note")));
    parts.push(buttons(vec![
        action_button(app, "azchat-report-send", ids::REPORT_SEND, Action::ReportSend, ButtonType::Primary),
        action_button(app, "azchat-cancel", ids::REPORT_CANCEL, Action::ReportCancel, ButtonType::Default),
    ]));
    screen(ids::REPORT_SCREEN, "azchat-report-title", parts)
}

// ==== Storage ====

fn storage_screen(s: &ChatApp, app: &RefAny) -> Dom {
    let place = if s.sample { t("azchat-storage-sample") } else { s.data_root.join("chat").display().to_string() };
    let drive = if s.backup.signed_in { t("azchat-drive-signed-in") } else { t("azchat-drive-not-signed-in") };
    let mut parts = vec![
        block("font-size: 0.875rem; font-weight: 600; margin: 4px 0px;", text(t("azchat-storage-device"))),
        kit::note(&t("azchat-storage-device-note")),
        block("font-size: 0.75rem; overflow-wrap: anywhere; color: system:secondary-text; margin-bottom: 12px;", text(place)),
        block("font-size: 0.875rem; font-weight: 600; margin: 4px 0px;", text(t("azchat-storage-drive"))),
        kit::note(&drive),
    ];
    if !s.backup.signed_in {
        parts.push(kit::note(&t("azchat-storage-no-drive-note")));
    } else if s.backup.has_key {
        parts.extend(backup_with_key(s, app));
    } else {
        parts.extend(backup_without_key(s, app));
    }
    parts.push(buttons(vec![action_button(app, "azchat-back", ids::NEW_CANCEL, Action::BackToConversation, ButtonType::Default)]));
    screen(ids::STORAGE_SCREEN, "azchat-storage-title", parts)
}

/// The backup has its key: the switch, what it did last, the key (hidden until asked for) and the commands.
fn backup_with_key(s: &ChatApp, app: &RefAny) -> Vec<Dom> {
    let last = if s.backup.last_ms == 0 {
        t("azchat-backup-never")
    } else {
        t_args("azchat-backup-last", &[("time", Arg::from(ui::clock_text(s.backup.last_ms, s.offset_secs)))])
    };
    let backup_switch = Switch::create(s.backup.on)
        .with_accessibility_name(label("azchat-set-backup"))
        .with_on_toggle(app.clone(), ui::on_backup as SwitchOnToggleCallbackType)
        .dom()
        .with_id(ids::STORAGE_BACKUP);
    let mut parts = vec![
        kit::row("azchat-set-backup", backup_switch),
        block("font-size: 0.8125rem; margin-top: 4px;", text(crate::ui_status::storage_words(&s.backup))).with_id(ids::STORAGE_STATUS),
        block("font-size: 0.75rem; color: system:secondary-text;", text(last)),
        kit::note(&t("azchat-backup-key-note")),
    ];
    if s.backup.reveal {
        if let Some(key) = s.history.as_ref() {
            parts.push(
                block("font-size: 0.8125rem; overflow-wrap: anywhere; margin-bottom: 8px;", text(key.text())).with_id(ids::BACKUP_KEY_TEXT),
            );
        }
    }
    parts.push(buttons(vec![
        action_button(app, "azchat-backup-copy-key", ids::BACKUP_COPY, Action::BackupCopyKey, ButtonType::Default),
        action_button(app, "azchat-backup-show-key", ids::BACKUP_SHOW, Action::BackupShowKey, ButtonType::Default),
    ]));
    parts.push(buttons(vec![
        action_button(app, "azchat-backup-now", ids::BACKUP_NOW, Action::BackupNow, ButtonType::Default),
        action_button(app, "azchat-backup-restore", ids::BACKUP_RESTORE, Action::BackupRestore, ButtonType::Default),
    ]));
    parts
}

/// The team drive is there but no key yet: start a new backup, or use the key of another device (its field opens).
fn backup_without_key(s: &ChatApp, app: &RefAny) -> Vec<Dom> {
    let mut parts = vec![
        kit::note(&t("azchat-backup-choose")),
        buttons(vec![
            action_button(app, "azchat-backup-start-new", ids::BACKUP_NEW, Action::BackupStartNew, ButtonType::Primary),
            action_button(app, "azchat-backup-have-key", ids::BACKUP_HAVE, Action::BackupHaveKey, ButtonType::Default),
        ]),
    ];
    if let Some(typed) = &s.backup.entering {
        let field = TextInput::create()
            .with_text(typed.as_str())
            .with_placeholder(label("azchat-backup-key-placeholder"))
            .with_accessibility_name(label("azchat-backup-key-field"))
            .with_on_text_input(app.clone(), on_key_text as TextInputOnTextInputCallbackType)
            .dom()
            .with_css(field_style())
            .with_id(ids::BACKUP_KEY_FIELD);
        parts.push(kit::row("azchat-backup-key-field", field));
        parts.push(buttons(vec![action_button(app, "azchat-backup-use-key", ids::BACKUP_USE, Action::BackupUseKey, ButtonType::Primary)]));
    }
    parts
}

extern "C" fn on_key_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<ChatApp>() {
        if s.backup.entering.is_some() {
            s.backup.entering = Some(state.get_text().as_str().to_string());
        }
    }
    ui::typed()
}

#[cfg(test)]
#[path = "ui_screens_test.rs"]
mod ui_screens_test;

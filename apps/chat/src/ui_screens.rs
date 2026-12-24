//! The dialogs over the conversation - a new team, channel or message, a link to join by, the invite link, the report of a message - and
//! the page of the storage and the backup, which takes the conversation's place.

use azul::{
    callbacks::{SwitchOnToggleCallbackType, TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType},
    dom::{AccessibilityRole, VirtualKeyCode},
    prelude::*,
    str::String as AzString,
    widgets::{OnTextInputReturn, Switch, TextInputState, TextInputValid},
};
use azul_appkit::{
    help::with_help,
    l10n::{label, t, t_args, Arg},
    look::NARROW,
    pieces::{self, block, clickable_as, text},
    ui as kit,
};
use azul_chat_core::space::SpaceKind;

use crate::{
    backup_run::{LastCopy, Standing},
    actions::{self, Action},
    field, ids,
    look::{button, div, face, icon, icon_button, words},
    over::pickable,
    ui::{self, BackupState, ChatApp, NewForm, NewKind, Reading, ReportForm, REPORT_REASONS},
    ui_messages::brief,
    ui_over::dialog_box,
};

/// The most people the picker lists at a time (the search narrows it).
const MAX_PICKER_ROWS: usize = 100;

/// The style of a text field in a row of the settings page (`kit::row`): it takes what is left of the row beside its label. On a phone
/// the row stacks (the label over the field), and a field that only grows along the row would be as wide as its text; it takes the width
/// of the row.
pub(crate) fn field_style() -> String {
    format!("flex-grow: 1; min-width: 0px; {NARROW} {{ width: 100%; }}")
}

fn buttons(children: Vec<Dom>) -> Dom {
    div("c-buttons", children).with_css("margin-top: 12px;")
}

// ==== The dialogs ====

/// The dialog that is open over the conversation, over its shade; nothing while there is none.
pub(crate) fn dialog(s: &ChatApp, app: &RefAny) -> Vec<Dom> {
    let (key, id, body) = match &s.reading {
        Reading::Conversation | Reading::Storage => return Vec::new(),
        Reading::New(form) => (title_of(form.kind), ids::NEW_SCREEN, new_form(s, app, form)),
        Reading::Join(link) => ("azchat-join-by-link", ids::JOIN_SCREEN, join_form(s, app, link)),
        Reading::Members => ("azchat-invite", ids::MEMBERS_SCREEN, invite(s, app)),
        Reading::Report(form) => ("azchat-report-title", ids::REPORT_SCREEN, report(s, app, form)),
    };
    let shade = clickable_as(
        div("c-over dim", Vec::new()),
        "azchat-close",
        AccessibilityRole::PushButton,
        actions::action_ref(app, Action::BackToConversation),
        actions::on_action,
    );
    let head = div(
        "c-dialoghead",
        vec![words("c-grow", t(key)), icon_button(app, "close", "azchat-close", "", ids::DIALOG_CLOSE, Action::BackToConversation)],
    );
    let mut inside = body;
    // what went wrong is said where the person looks
    let said = crate::ui_composer::said(s);
    if !said.is_empty() {
        inside.push(words("c-warn", said).with_id(ids::DIALOG_NOTICE));
    }
    vec![shade, dialog_box(s, 460.0, (s.window.1 * 0.14).max(24.0), vec![head, div("c-dialogbody", inside)]).with_id(id)]
}

fn answers(app: &RefAny, key: &str, id: AzString, action: Action) -> Dom {
    div("c-answers", vec![button(app, "azchat-cancel", "", ids::NEW_CANCEL, Action::BackToConversation), button(app, key, "go", id, action)])
}

fn title_of(kind: NewKind) -> &'static str {
    match kind {
        NewKind::Team => "azchat-new-team",
        NewKind::Channel | NewKind::Voice => "azchat-new-channel",
        NewKind::Message => "azchat-new-message",
    }
}

// ==== A new team, channel or message ====

fn new_form(s: &ChatApp, app: &RefAny, form: &NewForm) -> Vec<Dom> {
    let mut out = crate::my_name::rows(s, app);
    if form.kind == NewKind::Message {
        out.extend(picker(s, app, form));
        return out;
    }
    // a team has text and voice channels; a loose channel is one of text
    if form.kind != NewKind::Team && s.team.is_some() {
        let kinds = [(NewKind::Channel, "azchat-kind-text"), (NewKind::Voice, "azchat-kind-voice")];
        let picks = kinds
            .into_iter()
            .enumerate()
            .map(|(i, (kind, key))| {
                let dom = words(if kind == form.kind { "c-kind on" } else { "c-kind" }, t(key)).with_id(ids::kind_button(i));
                clickable_as(dom, key, AccessibilityRole::RadioButton, actions::action_ref(app, Action::SetNewKind(kind)), actions::on_action)
            })
            .collect();
        out.push(div("c-kinds", picks).with_id(ids::NEW_KIND));
    }
    out.push(words("c-label", t("azchat-new-name")));
    let sign = match form.kind {
        NewKind::Channel => Some("tag"),
        NewKind::Voice => Some("volume_up"),
        NewKind::Team | NewKind::Message => None,
    };
    let input = field::line(s, &form.name, "azchat-new-name", 1.0)
        .with_on_text_input(app.clone(), on_new_name as TextInputOnTextInputCallbackType)
        .with_on_virtual_key_down(app.clone(), on_new_key as TextInputOnVirtualKeyDownCallbackType)
        .dom()
        .with_class("c-field")
        .with_id(ids::NEW_NAME);
    let mut line: Vec<Dom> = sign.map(|name| icon(name).with_css("margin-right: 6px;")).into_iter().collect();
    line.push(input);
    out.push(div("c-input", line));
    out.push(answers(app, "azchat-create", ids::NEW_CREATE, Action::Create));
    out
}

/// The people a message can go to, with a search over them and a mark on the ones that are picked.
fn picker(s: &ChatApp, app: &RefAny, form: &NewForm) -> Vec<Dom> {
    let contacts = s.contacts();
    if contacts.is_empty() {
        return vec![
            words("c-text", t("azchat-no-directory")).with_id(ids::NEW_PEOPLE),
            answers(app, "azchat-create", ids::NEW_CREATE, Action::Create),
        ];
    }
    let input = field::line(s, &form.query, "azchat-pick-search", 1.0)
        .with_on_text_input(app.clone(), on_new_query as TextInputOnTextInputCallbackType)
        .dom()
        .with_class("c-field")
        .with_id(ids::NEW_SEARCH);
    let rows = pickable(&contacts, &form.query)
        .into_iter()
        .take(MAX_PICKER_ROWS)
        .enumerate()
        .map(|(i, c)| {
            let on = form.picked.contains(&c.id);
            let mut parts = vec![div("c-facebox", vec![face(s.pictures.face(&c.id), &c.name, &c.id, 30)]), words("c-personname c-grow c-cut", c.name.as_str())];
            if !c.reachable {
                parts.push(words("c-time", t("azchat-by-link")).with_css("margin-right: 8px;"));
            }
            let mark = if on { "check_circle" } else { "radio_button_unchecked" };
            parts.push(if on { icon(mark).with_css("color: #3d9be9;") } else { icon(mark) });
            clickable_as(
                div("c-person", parts).with_id(ids::person_row(i)),
                &c.name,
                AccessibilityRole::CheckButton,
                actions::action_ref(app, Action::PickPerson(i)),
                actions::on_action,
            )
        })
        .collect();
    vec![
        div("c-input", vec![icon("search").with_css("margin-right: 6px;"), input]),
        div("c-picklist", rows).with_id(ids::NEW_PEOPLE),
        answers(app, "azchat-create", ids::NEW_CREATE, Action::Create),
    ]
}

extern "C" fn on_new_name(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<ChatApp>() {
        if let Reading::New(form) = &mut s.reading {
            form.name = state.get_text().as_str().to_string();
        }
    }
    ui::typed()
}

/// Whether the key that is pressed is Enter.
pub(crate) fn is_enter(info: &CallbackInfo) -> bool {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    matches!(key, Some(VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter))
}

extern "C" fn on_new_key(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if !is_enter(&info) {
        return ui::typed();
    }
    let typed = state.get_text().as_str().to_string();
    let update = ui::with_app(&mut data, &mut info, |s, info, app| {
        if let Reading::New(form) = &mut s.reading {
            form.name = typed;
        }
        actions::run_on(s, info, app, Action::Create);
    });
    OnTextInputReturn { update, valid: TextInputValid::Yes }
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

fn join_form(s: &ChatApp, app: &RefAny, link: &str) -> Vec<Dom> {
    let input = field::line(s, link, "azchat-join-placeholder", 1.0)
        .with_on_text_input(app.clone(), on_join_text as TextInputOnTextInputCallbackType)
        .with_on_virtual_key_down(app.clone(), on_join_key as TextInputOnVirtualKeyDownCallbackType)
        .dom()
        .with_class("c-field")
        .with_id(ids::JOIN_FIELD);
    let mut out = crate::my_name::rows(s, app);
    out.extend([words("c-label", t("azchat-join-link")), div("c-input", vec![input]), answers(app, "azchat-join", ids::JOIN_RUN, Action::RunJoin)]);
    out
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
    if !is_enter(&info) {
        return ui::typed();
    }
    let typed = state.get_text().as_str().to_string();
    let update = ui::with_app(&mut data, &mut info, |s, info, app| {
        s.reading = Reading::Join(typed);
        actions::run_on(s, info, app, Action::RunJoin);
    });
    OnTextInputReturn { update, valid: TextInputValid::Yes }
}

// ==== The invite link ====

fn invite(s: &ChatApp, app: &RefAny) -> Vec<Dom> {
    let place = s.current_team().map(|t| t.name.clone()).or_else(|| s.current_space().map(|sp| s.title_of(sp))).unwrap_or_default();
    let Some(link) = actions::invite_link(s) else {
        return vec![words("c-text", t("azchat-invite-none"))];
    };
    // a message to somebody: nothing tells them of it but this link
    let picked = s.current_space().filter(|sp| sp.kind != SpaceKind::Channel);
    let names: Vec<String> =
        picked.into_iter().flat_map(|sp| &sp.people).filter(|p| p.device != s.me && !p.name.is_empty()).take(4).map(|p| p.name.clone()).collect();
    let note = if names.is_empty() { t("azchat-invite-note") } else { t_args("azchat-invite-send", &[("name", Arg::from(names.join(", ")))]) };
    vec![
        words("c-label", place),
        div("c-input", vec![pieces::selectable(words("c-grow c-cut", link.as_str())).with_id(ids::MEMBERS_LINK)]),
        words("c-time", note).with_css("margin: 8px 0px 0px 0px;"),
        div(
            "c-answers",
            vec![button(app, if s.link_copied { "azchat-link-copied" } else { "azchat-copy-link" }, "go", ids::MEMBERS_COPY, Action::CopyLink)],
        ),
    ]
}

// ==== Report ====

fn mark_row(app: &RefAny, on: bool, marks: (&str, &str), key: &str, id: AzString, role: AccessibilityRole, action: Action) -> Dom {
    let row = div("c-item", vec![icon(if on { marks.0 } else { marks.1 }), words("c-grow", t(key))]).with_id(id);
    clickable_as(row, key, role, actions::action_ref(app, action), actions::on_action)
}

fn report(s: &ChatApp, app: &RefAny, form: &ReportForm) -> Vec<Dom> {
    let mut parts: Vec<Dom> = Vec::new();
    if let Some(m) = s.current_log().and_then(|l| l.get(&form.message)) {
        let quote = div("c-said", vec![words(&format!("c-name c-ink{}", crate::look::tone_of(&m.sender)), s.shown_name(m)), words("c-text", brief(m))]);
        parts.push(div("c-hit", vec![quote]).with_css("margin: 4px 0px 10px 0px; cursor: default;"));
    }
    for i in 0..REPORT_REASONS {
        parts.push(mark_row(
            app,
            form.reason == i,
            ("radio_button_checked", "radio_button_unchecked"),
            &format!("azchat-reason-{i}"),
            ids::reason_row(i),
            AccessibilityRole::RadioButton,
            Action::ReportReason(i),
        ));
    }
    parts.push(div("c-itemline", Vec::new()));
    parts.push(mark_row(
        app,
        form.block,
        ("check_box", "check_box_outline_blank"),
        "azchat-report-block",
        ids::REPORT_BLOCK,
        AccessibilityRole::CheckButton,
        Action::ReportToggleBlock,
    ));
    parts.push(words("c-time", t("azchat-report-note")).with_css("margin: 8px 0px 0px 10px;"));
    parts.push(answers(app, "azchat-report-send", ids::REPORT_SEND, Action::ReportSend));
    parts
}

/// The words for where the chats are kept.
#[must_use]
pub(crate) fn storage_words(backup: &BackupState) -> String {
    match backup.standing() {
        Standing::NoDrive => t("azchat-status-local"),
        Standing::Off => t("azchat-status-backup-off"),
        Standing::NoKey => t("azchat-backup-no-key"),
        Standing::NotLooked => t("azchat-backup-not-looked"),
        Standing::Failed(why) => why.words(),
        Standing::Unkept => t("azchat-backup-unkept"),
        Standing::Unread(count) => t_args("azchat-backup-unread", &[("count", Arg::from(count))]),
        Standing::Behind(count) => t_args("azchat-backup-waiting", &[("count", Arg::from(count))]),
        Standing::Whole => t("azchat-status-backup-ok-words"),
    }
}

// ==== Storage ====

/// The storage and the backup: a page in the place of the conversation.
pub(crate) fn storage_page(s: &ChatApp, app: &RefAny) -> Dom {
    let place = if s.sample { t("azchat-storage-sample") } else { s.data_root.join("chat").display().to_string() };
    let drive = if s.backup.signed_in { t("azchat-drive-signed-in") } else { t("azchat-drive-not-signed-in") };
    let mut parts = vec![
        with_help(
            block("font-size: 0.875rem; font-weight: 600; margin: 4px 0px;", text(t("azchat-storage-device"))),
            "azchat-storage-device-note",
        ),
        block("font-size: 0.75rem; overflow-wrap: anywhere; color: system:secondary-text; margin-bottom: 12px;", text(place)),
        with_help(
            block("font-size: 0.875rem; font-weight: 600; margin: 4px 0px;", text(t("azchat-storage-drive"))),
            "azchat-storage-no-drive-note",
        ),
        kit::note(&drive),
    ];
    if s.backup.signed_in {
        parts.extend(if s.backup.has_key { backup_with_key(s, app) } else { backup_without_key(s, app) });
    }
    parts.extend(crate::ui_composer::notice_words(s));
    let head = div(
        "c-head",
        vec![
            icon_button(app, "arrow_back", "azchat-back", "", ids::NEW_CANCEL, Action::BackToConversation),
            words("c-headname", t("azchat-storage-title")).with_css("margin-left: 8px;"),
        ],
    );
    let page = div("c-page", vec![div("c-pageform", parts)]);
    div("c-main", vec![head, page]).with_id(ids::STORAGE_SCREEN)
}

/// The backup has its key: the switch, what it did last, the key (hidden until asked for) and the commands.
fn backup_with_key(s: &ChatApp, app: &RefAny) -> Vec<Dom> {
    let last = match s.backup.last {
        LastCopy::At { ms } | LastCopy::Partly { ms, .. } | LastCopy::Failed { before: Some(ms), .. } => Some(ms),
        LastCopy::NotLooked | LastCopy::Failed { before: None, .. } => None,
    };
    let backup_switch = Switch::create(s.backup.on)
        .with_accessibility_name(label("azchat-set-backup"))
        .with_on_toggle(app.clone(), ui::on_backup as SwitchOnToggleCallbackType)
        .dom()
        .with_id(ids::STORAGE_BACKUP);
    let mut parts = vec![
        kit::row("azchat-set-backup", backup_switch),
        block("font-size: 0.8125rem; margin-top: 4px;", text(storage_words(&s.backup))).with_id(ids::STORAGE_STATUS),
    ];
    if let Some(ms) = last {
        let copied = t_args("azchat-backup-last", &[("time", Arg::from(ui::clock_text(ms, s.clock.offset(ms))))]);
        parts.push(block("font-size: 0.75rem; color: system:secondary-text;", text(copied)));
    }
    parts.push(kit::note(&t("azchat-backup-key-note")));
    if s.backup.reveal {
        if let Some(key) = s.history.as_ref() {
            parts.push(
                block("font-size: 0.8125rem; overflow-wrap: anywhere; margin-bottom: 8px;", text(key.text())).with_id(ids::BACKUP_KEY_TEXT),
            );
        }
    }
    parts.push(buttons(vec![
        button(app, "azchat-backup-copy-key", "", ids::BACKUP_COPY, Action::BackupCopyKey),
        button(app, "azchat-backup-show-key", "", ids::BACKUP_SHOW, Action::BackupShowKey),
    ]));
    parts.push(buttons(vec![
        button(app, "azchat-backup-now", "", ids::BACKUP_NOW, Action::BackupNow),
        button(app, "azchat-backup-restore", "", ids::BACKUP_RESTORE, Action::BackupRestore),
    ]));
    parts
}

/// The team drive is there but no key yet: start a new backup, or use the key of another device (its field opens).
fn backup_without_key(s: &ChatApp, app: &RefAny) -> Vec<Dom> {
    let mut parts = vec![
        kit::note(&t("azchat-backup-choose")),
        buttons(vec![
            button(app, "azchat-backup-start-new", "go", ids::BACKUP_NEW, Action::BackupStartNew),
            button(app, "azchat-backup-have-key", "", ids::BACKUP_HAVE, Action::BackupHaveKey),
        ]),
    ];
    if let Some(typed) = &s.backup.entering {
        let input = field::line(s, typed, "azchat-backup-key-field", 0.9375)
            .with_on_text_input(app.clone(), on_key_text as TextInputOnTextInputCallbackType)
            .dom()
            .with_class("c-field")
            .with_id(ids::BACKUP_KEY_FIELD);
        parts.push(words("c-label", t("azchat-backup-key-field")));
        parts.push(div("c-input", vec![input]));
        parts.push(buttons(vec![button(app, "azchat-backup-use-key", "go", ids::BACKUP_USE, Action::BackupUseKey)]));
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

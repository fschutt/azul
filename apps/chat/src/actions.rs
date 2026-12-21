//! What a command does: a button of the band, the ribbon, the sidebar's rail, a screen, a key, or the toolbar under a message.
//! A command is an [`Action`] (a button carries one), a message's command is a [`MsgAction`] with the message it is about
//! (`MsgRef`). Both end in `run_on`, which changes the state; the window is built again afterwards.

use azul::{
    dialog::{ExportResult, FileDialog, FileOpenResult},
    dom::{DomId, DomNodeId},
    menu::{Menu, MenuItem, MenuItemState, MenuPopupPosition, StringMenuItem},
    option::{OptionFileTypeList, OptionString},
    prelude::*,
    str::String as AzString,
    vec::U8Vec,
    widgets::{SidebarState, TextInput},
};
use azul_appkit::l10n::{label, t, t_args, Arg};
use azul_chat_core::{
    backup::HistoryKey,
    limits,
    log::Log,
    people,
    space::{chat_link, read_chat_link, Person, Space, SpaceKind},
};
use azul_room_core::{
    crypto::{random_id, Invite},
    entry::{Attachment, Entry},
};

use crate::{
    attach, backup_run, ids,
    identity::{KeyringStep, HISTORY_ENTRY},
    nav::{self, Group},
    ui::{self, ChatApp, NewForm, Reading, ReportForm},
};

const ROOT: DomId = DomId { inner: 0 };

/// A command of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    NewConversation,
    /// The device's key is read from the keyring: the store opens (the start asked nothing).
    Unlock,
    SetNewKind(SpaceKind),
    CreateConversation,
    JoinByLink,
    RunJoin,
    ShowMembers,
    CopyLink,
    Call,
    ToggleMute,
    TogglePin,
    ToggleSidebar,
    ToggleThreadPane,
    OpenStorage,
    Escape,
    /// The next (`true`) or the previous conversation of the sidebar.
    StepConversation(bool),
    Send,
    CancelContext,
    SendThread,
    CloseThread,
    MarkRead,
    /// Asks whether the open conversation is left.
    Leave,
    /// The question's answers: left (its messages go from this device), or kept.
    LeaveNow,
    LeaveKeep,
    AcceptRequest,
    DeleteRequest,
    BlockRequest,
    ReportSend,
    ReportCancel,
    ReportToggleBlock,
    /// A reason of the report (its place in the list).
    ReportReason(usize),
    /// A person of the new-conversation picker: put in or taken out.
    PickPerson(usize),
    BackToConversation,
    Settings,
    /// The backup starts with a new history key.
    BackupStartNew,
    /// The person has the history key of another device: the field for it opens.
    BackupHaveKey,
    /// The key typed is used: the backup is restored with it.
    BackupUseKey,
    BackupCopyKey,
    BackupShowKey,
    /// A copy into the team drive now.
    BackupNow,
    /// The team drive's conversations are read into this device.
    BackupRestore,
    /// The list shows more of the older messages.
    LoadEarlier,
    /// The composer's Attach: a file is picked and sent inside a message when it is small enough.
    Attach,
    /// A name of the mention list is put in the draft.
    PickMention(usize),
}

/// A command that is about one message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MsgAction {
    /// The message is chosen: the toolbar stands under it.
    Choose,
    /// Its thread opens in the Preview.
    Thread,
    /// A reaction put on or taken back.
    React(String),
    ReactionPicker,
    Edit,
    AskDelete,
    Delete,
    KeepMessage,
    Copy,
    Report,
    /// A call card's Join: AzMeet opens the link.
    OpenCall,
    /// A file of the message (its place among them): saved where the person chooses, or found in the team drive's folder.
    OpenFile(usize),
    /// A search hit: the search closes and the message is shown.
    Jump,
}

/// What a button carries for an [`Action`].
pub(crate) struct ActionRef {
    pub app: RefAny,
    pub action: Action,
}

/// What a message's button carries.
pub(crate) struct MsgRef {
    pub app: RefAny,
    pub id: String,
    pub action: MsgAction,
}

/// The data a button or a menu item carries for `action`.
#[must_use]
pub(crate) fn action_ref(app: &RefAny, action: Action) -> RefAny {
    RefAny::new(ActionRef { app: app.clone(), action })
}

/// The data a message's button carries.
#[must_use]
pub(crate) fn msg_ref(app: &RefAny, id: &str, action: MsgAction) -> RefAny {
    RefAny::new(MsgRef { app: app.clone(), id: id.to_string(), action })
}

/// A button, a menu item or a sheet row of an [`Action`] was activated.
pub(crate) extern "C" fn on_action(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, action)) = data.downcast_ref::<ActionRef>().map(|r| (r.app.clone(), r.action)) else {
        return Update::DoNothing;
    };
    run(&mut app, &mut info, action)
}

/// A message or one of its buttons was activated.
pub(crate) extern "C" fn on_message_action(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, id, action)) = data.downcast_ref::<MsgRef>().map(|r| (r.app.clone(), r.id.clone(), r.action.clone())) else {
        return Update::DoNothing;
    };
    ui::with_app(&mut app, &mut info, |s, info, app| run_message(s, info, app, &id, action))
}

/// Runs `action` on the app `data`.
pub(crate) fn run(data: &mut RefAny, info: &mut CallbackInfo, action: Action) -> Update {
    ui::with_app(data, info, |s, info, app| run_on(s, info, app, action))
}

/// The text of the composer, kept while it is typed.
pub(crate) fn set_composer_text(info: &mut CallbackInfo, id: AzString, text: &str) {
    let node = info.get_node_id_by_id_attribute(ROOT, id);
    if node.into_raw() != 0 {
        TextInput::set_text_in(*info, DomNodeId { dom: ROOT, node }, AzString::from(text));
    }
}

/// Puts `text` on the clipboard.
pub(crate) fn copy_to_clipboard(info: &mut CallbackInfo, text: &str) {
    info.set_clipboard_content(azul_appkit::secret_clipboard::content_of(text, false));
}

/// A menu entry running `action`; `disabled` greys it.
#[must_use]
pub(crate) fn menu_item(app: &RefAny, words: &str, action: Action, disabled: bool) -> MenuItem {
    let mut item = StringMenuItem::create(label(words)).with_callback(action_ref(app, action), on_action);
    if disabled {
        item.menu_item_state = MenuItemState::Greyed;
    }
    MenuItem::String(item)
}

/// Opens `items` as a drop-down under the button that asked for it; where the pointer is when there is no button.
pub(crate) fn open_menu_below(info: &mut CallbackInfo, items: Vec<MenuItem>) {
    let menu = Menu::create(items).with_popup_position(MenuPopupPosition::BottomOfHitRect);
    if !info.open_menu_for_hit_node(menu.clone()) {
        info.open_menu(menu);
    }
}

/// `action` on the state; the window is built again afterwards.
#[allow(clippy::too_many_lines)] // one match: a command, its effect
pub(crate) fn run_on(s: &mut ChatApp, info: &mut CallbackInfo, _app: &RefAny, action: Action) {
    s.notice.clear();
    match action {
        Action::NewConversation => {
            s.mark_read();
            s.reading = Reading::New(NewForm { kind: SpaceKind::Channel, name: String::new(), picked: Default::default(), query: String::new() });
            s.focus = Some(ids::NEW_NAME);
            s.close_drawer();
        }
        Action::Unlock => crate::identity::unlock(s, info),
        Action::SetNewKind(kind) => {
            if let Reading::New(form) = &mut s.reading {
                form.kind = kind;
            }
        }
        Action::PickPerson(i) => {
            let contacts = s.contacts();
            let query = match &s.reading {
                Reading::New(form) => form.query.clone(),
                _ => String::new(),
            };
            let shown = people::matching(&contacts, &query);
            if let (Some(c), Reading::New(form)) = (shown.get(i), &mut s.reading) {
                if !form.picked.remove(&c.id) {
                    form.picked.insert(c.id.clone());
                }
            }
        }
        Action::CreateConversation => create_conversation(s, info),
        Action::JoinByLink => {
            s.mark_read();
            s.reading = Reading::Join(String::new());
            s.focus = Some(ids::JOIN_FIELD);
            s.close_drawer();
        }
        Action::RunJoin => join_by_link(s),
        Action::ShowMembers => {
            if s.current.is_some() {
                s.reading = Reading::Members;
                s.link_copied = false;
                s.confirm_leave = false;
            }
        }
        Action::CopyLink => {
            if let Some(link) = s.current_space().map(|sp| sp.link.clone()).filter(|l| !l.is_empty()) {
                copy_to_clipboard(info, &link);
                s.link_copied = true;
            }
        }
        Action::Call => {
            // A meeting is made through the room's service: a card with its link goes into the conversation, and AzMeet opens it.
            if let Some(link) = crate::engine::start_call(s) {
                open_meeting(s, &link);
            }
        }
        Action::ToggleMute => {
            if let Some(id) = s.current.clone() {
                if let Some(sp) = s.index.find_mut(&id) {
                    sp.muted = !sp.muted;
                }
                save_index(s);
            }
        }
        Action::TogglePin => {
            if let Some(id) = s.current.clone() {
                if let Some(sp) = s.index.find_mut(&id) {
                    sp.pinned = !sp.pinned;
                }
                save_index(s);
            }
        }
        Action::ToggleSidebar => {
            s.sidebar = if s.sidebar == SidebarState::Expanded { SidebarState::Rail } else { SidebarState::Expanded };
            ui::remember_sidebar(s, info);
        }
        Action::ToggleThreadPane => s.preview_open = !s.preview_open,
        Action::OpenStorage => {
            s.reading = Reading::Storage;
            s.close_drawer();
        }
        Action::Settings => azul_appkit::ui::open_settings(&s.kit, None),
        Action::Escape => escape(s),
        Action::BackToConversation => s.reading = Reading::Conversation,
        Action::StepConversation(forward) => step(s, forward),
        Action::Send => send_draft(s),
        Action::CancelContext => s.end_edit(),
        Action::SendThread => send_thread(s),
        Action::CloseThread => s.show_thread(None),
        Action::MarkRead => s.mark_read(),
        Action::Leave => s.confirm_leave = true,
        Action::LeaveKeep => s.confirm_leave = false,
        Action::LeaveNow => delete_current(s),
        Action::AcceptRequest => {
            if let Some(id) = s.current.clone() {
                s.index.accept(&id);
                save_index(s);
            }
        }
        Action::DeleteRequest => delete_current(s),
        Action::BlockRequest => {
            let people: Vec<String> = s
                .current_space()
                .map(|sp| sp.people.iter().filter(|p| p.device != s.me).map(|p| p.device.clone()).collect())
                .unwrap_or_default();
            for device in people {
                s.index.block(&device);
            }
            save_index(s);
            delete_current(s);
        }
        Action::ReportReason(i) => {
            if let Reading::Report(form) = &mut s.reading {
                form.reason = i.min(ui::REPORT_REASONS - 1);
            }
        }
        Action::ReportToggleBlock => {
            if let Reading::Report(form) = &mut s.reading {
                form.block = !form.block;
            }
        }
        Action::ReportSend => send_report(s),
        Action::ReportCancel => s.reading = Reading::Conversation,
        Action::BackupStartNew => backup_start_new(s, info),
        Action::BackupHaveKey => s.backup.entering = Some(String::new()),
        Action::BackupUseKey => backup_use_key(s, info, _app),
        Action::BackupCopyKey => {
            if let Some(key) = s.history.as_ref() {
                let text = key.text();
                info.set_clipboard_content(azul_appkit::secret_clipboard::content_of(&text, true));
                azul_appkit::secret_clipboard::clipboard_forget(info, &text);
                s.notice = t("azchat-backup-key-copied");
            }
        }
        Action::BackupShowKey => s.backup.reveal = !s.backup.reveal,
        Action::BackupNow => {
            if !backup_run::begin(s, info, _app, backup_run::Work::Push) {
                s.notice = t("azchat-backup-cannot");
            }
        }
        Action::BackupRestore => {
            if !backup_run::begin(s, info, _app, backup_run::Work::Restore) {
                s.notice = t("azchat-backup-cannot");
            }
        }
        Action::LoadEarlier => s.visible = (s.visible + ui::PAGE_ROWS).min(limits::MAX_LISTED),
        Action::Attach => open_attach_dialog(s, _app),
        Action::PickMention(i) => pick_mention(s, info, i),
    }
}

/// What Escape closes first: the question, the picker, the chosen message, the edit, the thread, the screen.
fn escape(s: &mut ChatApp) {
    if s.confirm_delete.take().is_some() {
        return;
    }
    if std::mem::take(&mut s.reaction_picker) {
        return;
    }
    if s.chosen.take().is_some() {
        return;
    }
    if s.editing.is_some() {
        s.end_edit();
        return;
    }
    if std::mem::take(&mut s.confirm_leave) {
        return;
    }
    if !matches!(s.reading, Reading::Conversation) {
        s.reading = Reading::Conversation;
        return;
    }
    if s.thread.is_some() {
        s.show_thread(None);
        return;
    }
    if !s.query.is_empty() {
        s.query.clear();
        s.fields_changed = true;
    }
}

/// The ids of the conversations in the order the sidebar lists them.
fn listed_ids(s: &ChatApp) -> Vec<String> {
    let f = ui::Facts::of(s);
    f.requests.iter().chain(f.channels.iter()).chain(f.direct.iter()).map(|r| r.id.clone()).collect()
}

fn step(s: &mut ChatApp, forward: bool) {
    let ids = listed_ids(s);
    if ids.is_empty() {
        return;
    }
    let at = s.current.as_ref().and_then(|c| ids.iter().position(|i| i == c));
    let next = match (at, forward) {
        (None, _) => 0,
        (Some(i), true) => (i + 1) % ids.len(),
        (Some(i), false) => (i + ids.len() - 1) % ids.len(),
    };
    s.mark_read();
    let id = ids[next].clone();
    s.open(&id);
}

/// Saves the index of the spaces (a state with no store keeps it in memory only).
pub(crate) fn save_index(s: &mut ChatApp) {
    if let Some(store) = s.store.as_ref() {
        if let Err(e) = store.write_index(&s.index) {
            s.notice = t_args("azchat-store-failed", &[("why", Arg::from(e.to_string()))]);
        }
    }
}

/// A new conversation from the form: a channel needs a name, a direct message one person, a group at least one.
fn create_conversation(s: &mut ChatApp, _info: &mut CallbackInfo) {
    let Reading::New(form) = s.reading.clone() else { return };
    let contacts = s.contacts();
    let picked: Vec<Person> = contacts
        .iter()
        .filter(|c| form.picked.contains(&c.id))
        .map(|c| Person { device: c.id.clone(), name: c.name.clone() })
        .collect();
    let (name, cap) = limits::cap_name(&form.name);
    if let Some(cap) = cap {
        s.notice = t_args(cap.limit.key(), &[("limit", Arg::from(cap.allowed))]);
    }
    // Without a directory nobody can be picked: the conversation is made and its link is sent to the people.
    let nobody_to_pick = contacts.is_empty();
    let ok = match form.kind {
        SpaceKind::Channel => !name.is_empty(),
        SpaceKind::Direct => picked.len() == 1 || (nobody_to_pick && picked.is_empty()),
        SpaceKind::Group => !picked.is_empty() || nobody_to_pick,
    };
    if !ok {
        s.notice = t(match form.kind {
            SpaceKind::Channel => "azchat-new-needs-name",
            SpaceKind::Direct => "azchat-new-needs-one-person",
            SpaceKind::Group => "azchat-new-needs-people",
        });
        return;
    }
    if form.kind != SpaceKind::Channel && picked.len() + 1 > limits::MAX_GROUP_PEOPLE {
        let cap = limits::Cap { limit: limits::Limit::GroupPeople, allowed: limits::MAX_GROUP_PEOPLE, asked: picked.len() + 1 };
        s.notice = t_args(cap.limit.key(), &[("limit", Arg::from(cap.allowed))]);
        return;
    }
    let Ok(room) = random_id() else {
        s.notice = t("azchat-no-random");
        return;
    };
    let Ok(invite) = Invite::generate(&room) else {
        s.notice = t("azchat-no-random");
        return;
    };
    let mut space = Space::new(&room, form.kind, if form.kind == SpaceKind::Channel { &name } else { "" });
    space.link = chat_link(&room, invite.secret());
    space.people = std::iter::once(Person { device: s.me.clone(), name: s.name.clone() }).chain(picked).collect();
    space.active = s.now_ms();
    if !s.index.put(space) {
        s.notice = t_args(limits::Limit::Spaces.key(), &[("limit", Arg::from(limits::MAX_SPACES))]);
        return;
    }
    s.logs.insert(room.clone(), Log::new());
    save_index(s);
    // kept up to date (and registered with the service) before it is opened: opening would join it without the registration
    crate::engine::track(s, &room, true);
    s.open(&room);
    s.close_drawer();
}

/// The link pasted into the join screen: the conversation is added (or opened, when it is here).
fn join_by_link(s: &mut ChatApp) {
    let Reading::Join(text) = s.reading.clone() else { return };
    let Some((room, secret)) = read_chat_link(&text) else {
        s.notice = t("azchat-link-invalid");
        return;
    };
    if s.index.find(&room).is_some() {
        s.open(&room);
        return;
    }
    let mut space = Space::new(&room, SpaceKind::Channel, "");
    space.link = secret.map(|k| chat_link(&room, &k)).unwrap_or_default();
    space.active = s.now_ms();
    space.people = vec![Person { device: s.me.clone(), name: s.name.clone() }];
    if !s.index.put(space) {
        s.notice = t_args(limits::Limit::Spaces.key(), &[("limit", Arg::from(limits::MAX_SPACES))]);
        return;
    }
    s.logs.insert(room.clone(), Log::new());
    save_index(s);
    s.open(&room);
    // a link without its key, or no meeting service: nothing was joined, and the notice says why
    if !s.net.enabled() {
        s.notice = t("azchat-no-server");
    } else if s.notice.is_empty() {
        s.notice = t("azchat-joined-link");
    }
}

/// The open conversation goes: its space, its segments and what was begun in it leave this device (the backup keeps its copies).
fn delete_current(s: &mut ChatApp) {
    s.confirm_leave = false;
    s.end_edit();
    s.show_thread(None);
    let Some(id) = s.current.take() else { return };
    s.draft.clear();
    s.fields_changed = true;
    s.drafts.remove(&id);
    s.net.leave(&id, s.now_ms());
    if s.unsent.remove(&id).is_some() {
        s.keep_unsent();
    }
    s.index.remove(&id);
    s.logs.remove(&id);
    if let Some(store) = s.store.as_mut() {
        if let Err(e) = store.forget(&id) {
            s.notice = t_args("azchat-store-failed", &[("why", Arg::from(e.to_string()))]);
        }
    }
    save_index(s);
    s.reading = Reading::Conversation;
    let next = listed_ids(s).into_iter().next();
    if let Some(next) = next {
        s.open(&next);
    }
}

/// The text a field holds as a message. None: there is nothing to send, or it is too long: it stays in the field and the notice says
/// so (it is never cut).
fn sendable(s: &mut ChatApp, typed: &str) -> Option<String> {
    let (text, cap) = limits::cap_message(typed);
    if let Some(cap) = cap {
        s.notice = t_args(cap.limit.key(), &[("limit", Arg::from(cap.allowed))]);
        return None;
    }
    (!text.is_empty()).then_some(text)
}

/// The composer's Send: a new message, or the edit of one.
pub(crate) fn send_draft(s: &mut ChatApp) {
    let typed = s.draft.clone();
    let Some(text) = sendable(s, &typed) else { return };
    let people_here: Vec<Person> = s.current_space().map(|sp| sp.people.clone()).unwrap_or_default();
    let id = match s.editing.clone() {
        Some(target) => {
            let id = s.write(Entry::edit(&target, &text, 0));
            if id.is_some() {
                println!("AZCHAT_EDITED {target}");
                s.end_edit();
            }
            id.map(|id| (id, true))
        }
        None => {
            let mut entry = Entry::message(&text, None, 0);
            entry.mentions = people::mentions_in(&text, &people_here);
            s.write(entry).map(|id| (id, false))
        }
    };
    if let Some((id, edited)) = id {
        println!("AZCHAT_SENT {id}");
        if !edited {
            s.draft.clear();
            s.fields_changed = true;
        }
        s.mark_read();
    }
}

/// The thread's Send: an answer to the open thread's message.
pub(crate) fn send_thread(s: &mut ChatApp) {
    let Some(root) = s.thread.clone() else { return };
    let typed = s.thread_draft.clone();
    let Some(text) = sendable(s, &typed) else { return };
    let people_here: Vec<Person> = s.current_space().map(|sp| sp.people.clone()).unwrap_or_default();
    let mut entry = Entry::message(&text, Some(&root), 0);
    entry.mentions = people::mentions_in(&text, &people_here);
    if let Some(id) = s.write(entry) {
        println!("AZCHAT_SENT {id}");
        s.thread_draft.clear();
        s.fields_changed = true;
    }
}

/// One message's command.
fn run_message(s: &mut ChatApp, info: &mut CallbackInfo, app: &RefAny, id: &str, action: MsgAction) {
    let message = s.current_log().and_then(|l| l.get(id)).cloned();
    let Some(message) = message else { return };
    let mine = message.sender == s.me;
    match action {
        MsgAction::Choose => {
            s.chosen = if s.chosen.as_deref() == Some(id) { None } else { Some(id.to_string()) };
            s.reaction_picker = false;
            s.confirm_delete = None;
        }
        MsgAction::Thread => {
            s.show_thread(Some(id.to_string()));
            s.preview_open = true;
            s.focus = (!s.phone).then_some(ids::THREAD_FIELD);
            println!("AZCHAT_THREAD {id}");
        }
        MsgAction::React(name) => {
            let on = !message.reactions.get(&name).is_some_and(|who| who.contains(&s.me));
            if s.write(Entry::react(id, &name, on, 0)).is_some() {
                println!("AZCHAT_REACTED {id} {name}");
            }
            s.reaction_picker = false;
        }
        MsgAction::ReactionPicker => s.reaction_picker = !s.reaction_picker,
        MsgAction::Edit => {
            if mine && !message.deleted && message.call.is_none() {
                begin_edit(s, id, &message.text);
            }
        }
        MsgAction::AskDelete => {
            if mine {
                s.confirm_delete = Some(id.to_string());
            }
        }
        MsgAction::KeepMessage => s.confirm_delete = None,
        MsgAction::Delete => {
            s.confirm_delete = None;
            if mine && s.write(Entry::delete(id, 0)).is_some() {
                println!("AZCHAT_DELETED {id}");
                s.chosen = None;
            }
        }
        MsgAction::Copy => copy_to_clipboard(info, &message.text),
        MsgAction::Report => {
            if !mine {
                s.reading = Reading::Report(ReportForm { message: id.to_string(), sender: message.sender.clone(), reason: 0, block: false });
            }
        }
        MsgAction::Jump => {
            s.query.clear();
            s.fields_changed = true;
            // an answer is shown in its thread, the thread's message is the one in the list
            let listed = match message.reply_to.clone() {
                Some(root) => {
                    s.show_thread(Some(root.clone()));
                    s.preview_open = true;
                    root
                }
                None => {
                    s.chosen = Some(id.to_string());
                    id.to_string()
                }
            };
            show_row(s, &listed);
        }
        MsgAction::OpenCall => {
            if let Some(link) = message.call.as_ref() {
                println!("AZCHAT_CALL {link}");
                open_meeting(s, link);
            }
        }
        MsgAction::OpenFile(i) => {
            if let Some(file) = message.files.get(i) {
                open_file(s, app, file);
            }
        }
    }
}

/// The message `id` is edited in the composer; what was typed there is kept until the edit ends.
pub(crate) fn begin_edit(s: &mut ChatApp, id: &str, text: &str) {
    if s.editing.is_none() {
        s.before_edit = std::mem::take(&mut s.draft);
    }
    s.editing = Some(id.to_string());
    s.draft = text.to_string();
    s.fields_changed = true;
    s.focus = Some(ids::COMPOSER_FIELD);
    s.reaction_picker = false;
}

/// Scrolls the list to the message `id`; the list shows more of the older messages when it is one of them.
pub(crate) fn show_row(s: &mut ChatApp, id: &str) {
    let Some((all, at)) = s.current_log().and_then(|l| {
        let rows = l.top_level(limits::MAX_LISTED);
        rows.iter().position(|m| m.id == id).map(|at| (rows.len(), at))
    }) else {
        return;
    };
    let from_end = all - at;
    while s.visible < from_end {
        s.visible = (s.visible + ui::PAGE_ROWS).min(limits::MAX_LISTED);
    }
    s.scroll = Some(ui::ScrollTo::Row(at - all.saturating_sub(s.visible)));
}

/// AzMeet opens the meeting of `link` (it registers the `azlin://meet` links); the notice says it when nothing opened.
fn open_meeting(s: &mut ChatApp, link: &str) {
    let opened = azul::url::Url::parse(link).into_result().is_ok_and(|url| url.open());
    if !opened {
        s.notice = t("azchat-call-not-opened");
    }
}

/// A file of a message: one that came inside it is saved where the person chooses; one of the team drive is found by its place there.
fn open_file(s: &mut ChatApp, app: &RefAny, file: &Attachment) {
    if file.data.is_empty() {
        s.notice = if file.link.is_empty() {
            t("azchat-file-not-sent")
        } else {
            t_args("azchat-file-in-drive", &[("name", Arg::from(file.link.clone()))])
        };
        return;
    }
    let Some(bytes) = azul_pim::data_uri::decode_base64(&file.data) else {
        s.notice = t("azchat-file-not-sent");
        return;
    };
    let _request = FileDialog::export_bytes(attach::save_name(&file.name).as_str(), "", U8Vec::from(bytes), app.clone(), on_file_saved);
}

extern "C" fn on_file_saved(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(saved) = ExportResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let notice = match (saved.saved_as.into_option(), saved.error.into_option()) {
        (Some(name), _) => t_args("azchat-file-saved", &[("name", Arg::from(name.as_str().to_string()))]),
        (None, Some(why)) => t_args("azchat-file-save-failed", &[("why", Arg::from(why.as_str().to_string()))]),
        (None, None) => return Update::DoNothing, // cancelled
    };
    ui::with_app(&mut data, &mut info, |s, _info, _| s.notice = notice)
}

/// The report of a message is made: kept on this device in `chat/reports.jsonl` (ids and the reason, no text); the sender is blocked
/// when the person asked for it.
fn send_report(s: &mut ChatApp) {
    let Reading::Report(form) = s.reading.clone() else { return };
    let line = format!(
        "{{\"room\":{:?},\"message\":{:?},\"sender\":{:?},\"reason\":{},\"blocked\":{},\"ts\":{}}}\n",
        s.current.clone().unwrap_or_default(),
        form.message,
        form.sender,
        form.reason,
        form.block,
        s.now_ms()
    );
    if !s.sample {
        let dir = s.data_root.join("chat");
        let written = std::fs::create_dir_all(&dir).and_then(|()| {
            use std::io::Write;
            std::fs::OpenOptions::new().create(true).append(true).open(dir.join("reports.jsonl")).and_then(|mut f| f.write_all(line.as_bytes()))
        });
        if let Err(e) = written {
            s.notice = t_args("azchat-store-failed", &[("why", Arg::from(e.to_string()))]);
            return;
        }
    }
    if form.block {
        s.index.block(&form.sender);
        save_index(s);
    }
    s.notice = t("azchat-report-kept");
    s.reading = Reading::Conversation;
}

/// What a sidebar row opens: the conversation at the tag's place.
pub(crate) fn conversation_of_tag(s: &ChatApp, tag: usize) -> Option<String> {
    let (group, i) = nav::target_of(tag)?;
    let f = ui::Facts::of(s);
    let rows = match group {
        Group::Requests => f.requests,
        Group::Channels => f.channels,
        Group::Direct => f.direct,
    };
    rows.get(i).map(|r| r.id.clone())
}

/// A name of the mention list replaces the partial name typed after the last `@`.
fn pick_mention(s: &mut ChatApp, info: &mut CallbackInfo, i: usize) {
    let people_here: Vec<Person> = s.current_space().map(|sp| sp.people.clone()).unwrap_or_default();
    let name = match crate::ui_composer::mention_candidates(&s.draft, &people_here, &s.me).get(i) {
        Some(p) => p.name.clone(),
        None => return,
    };
    let at = s.draft.rfind('@').unwrap_or(s.draft.len());
    s.draft.truncate(at);
    s.draft.push('@');
    s.draft.push_str(&name);
    s.draft.push(' ');
    let draft = s.draft.clone();
    set_composer_text(info, ids::COMPOSER_FIELD, &draft);
}

// ==== Attachments ====

/// Asks for a file; the answer is `on_attach_picked`.
fn open_attach_dialog(s: &mut ChatApp, app: &RefAny) {
    if s.current.is_none() {
        return;
    }
    let _request = FileDialog::open_file(label("azchat-attach-title"), OptionString::None, OptionFileTypeList::None, app.clone(), on_attach_picked);
}

extern "C" fn on_attach_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(picked) = FileOpenResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let Some(path) = picked.path.into_option() else {
        return Update::DoNothing; // cancelled
    };
    let path = std::path::PathBuf::from(path.as_string().as_str());
    ui::with_app(&mut data, &mut info, |s, _info, _| attach_file(s, &path))
}

/// A file inside the team drive's folder is shared by its link; any other file is sent inside the message when it is small enough
/// (`limits::fits_inline`), and a bigger one is refused with the limit named.
fn attach_file(s: &mut ChatApp, path: &std::path::Path) {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let size = match std::fs::metadata(path) {
        Ok(m) => m.len(),
        Err(e) => {
            s.notice = t_args("azchat-attach-failed", &[("why", Arg::from(e.to_string()))]);
            return;
        }
    };
    let (name, _) = limits::cap_name(&name);
    let mut entry = Entry::message("", None, 0);
    match attach::plan(path, size, s.drive_dir.as_deref()) {
        attach::Plan::Link(key) => entry.files = vec![attach::link_attachment(&key, size)],
        attach::Plan::TooBig => {
            s.notice = t_args(limits::Limit::File.key(), &[("limit", Arg::from(crate::nav::size_text(limits::MAX_INLINE_BYTES as u64)))]);
            return;
        }
        attach::Plan::Inline => {
            let bytes = match std::fs::read(path) {
                Ok(b) => b,
                Err(e) => {
                    s.notice = t_args("azchat-attach-failed", &[("why", Arg::from(e.to_string()))]);
                    return;
                }
            };
            entry.files = vec![Attachment { name, size, link: String::new(), data: azul_pim::data_uri::encode_base64(&bytes) }];
        }
    }
    if let Some(id) = s.write(entry) {
        println!("AZCHAT_SENT {id}");
        s.mark_read();
    }
}

/// "Start a new backup": a new history key is made and kept in the keyring; the first copy runs on the next tick.
fn backup_start_new(s: &mut ChatApp, info: &mut CallbackInfo) {
    match HistoryKey::generate() {
        Ok(key) => {
            keep_history_key(s, info, key);
            s.backup.entering = None;
            s.notice = t("azchat-backup-started");
        }
        Err(e) => s.notice = t_args("azchat-backup-failed", &[("why", Arg::from(e.to_string()))]),
    }
}

/// "Use this key": the key of another device is kept and the drive's conversations are read with it.
fn backup_use_key(s: &mut ChatApp, info: &mut CallbackInfo, app: &RefAny) {
    let typed = s.backup.entering.clone().unwrap_or_default();
    let Some(key) = HistoryKey::parse(&typed) else {
        s.notice = t("azchat-backup-key-invalid");
        return;
    };
    keep_history_key(s, info, key);
    s.backup.entering = None;
    if !backup_run::begin(s, info, app, backup_run::Work::Restore) {
        s.notice = t("azchat-backup-cannot");
    }
}

/// `key` is this device's history key from now on: it stays in the keyring (a device without one keeps it for this run).
fn keep_history_key(s: &mut ChatApp, info: &mut CallbackInfo, key: HistoryKey) {
    if s.keyring_step.is_none()
        && matches!(s.identity_source, Some(azul_room_core::identity::Source::Keyring))
        && s.gate.admit("store").is_ok()
    {
        info.keyring_store(HISTORY_ENTRY, key.text().as_str());
        s.keyring_step = Some(KeyringStep::HistoryStore);
    }
    s.history = Some(key);
    s.backup.has_key = true;
    s.backup.on = true;
}

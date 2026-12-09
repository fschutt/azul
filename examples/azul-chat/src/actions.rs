//! What a command does: a button of the band, the ribbon, the sidebar's rail, a screen, a key, or the toolbar under a message.
//! A command is an [`Action`] (a button carries one), a message's command is a [`MsgAction`] with the message it is about
//! (`MsgRef`). Both end in `run_on`, which changes the state; the window is built again afterwards.

use azul::{
    clipboard::ClipboardContent,
    dom::{DomId, DomNodeId, ScrollIntoViewOptions},
    option::{OptionString, OptionU8Vec},
    prelude::*,
    str::String as AzString,
    vec::{StringVec, StyledTextRunVec},
    widgets::{SidebarState, TextInput},
};
use azul_appkit::l10n::{t, t_args, Arg};
use azul_chat_core::{
    limits,
    log::Log,
    people,
    space::{chat_link, read_chat_link, Person, Space, SpaceKind, SpaceState},
};
use azul_room_core::{
    crypto::{random_id, Invite},
    entry::Entry,
};

use crate::{
    ids,
    nav::{self, Group},
    ui::{self, ChatApp, NewForm, Reading, ReportForm},
};

const ROOT: DomId = DomId { inner: 0 };

/// A command of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    NewConversation,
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
    Leave,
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
    ClearSearch,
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
    ui::with_app(&mut app, &mut info, |s, info, _| run_message(s, info, &id, action))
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
    info.set_clipboard_content(ClipboardContent {
        plain_text: AzString::from(text),
        styled_runs: StyledTextRunVec::create(),
        html: OptionString::None,
        files: StringVec::create(),
        image: OptionU8Vec::None,
        link: OptionString::None,
        concealed: false,
    });
}

/// `action` on the state; the window is built again afterwards.
#[allow(clippy::too_many_lines)] // one match: a command, its effect
pub(crate) fn run_on(s: &mut ChatApp, info: &mut CallbackInfo, _app: &RefAny, action: Action) {
    s.notice.clear();
    match action {
        Action::NewConversation => {
            s.mark_read();
            s.reading = Reading::New(NewForm { kind: SpaceKind::Channel, name: String::new(), picked: Default::default(), query: String::new() });
            s.close_drawer();
        }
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
            s.close_drawer();
        }
        Action::RunJoin => join_by_link(s),
        Action::ShowMembers => {
            if s.current.is_some() {
                s.reading = Reading::Members;
                s.link_copied = false;
            }
        }
        Action::CopyLink => {
            if let Some(link) = s.current_space().map(|sp| sp.link.clone()).filter(|l| !l.is_empty()) {
                copy_to_clipboard(info, &link);
                s.link_copied = true;
            }
        }
        Action::Call => {
            // A meeting is made through the room's service by the connection (azul-room-core); until it is up the button says so.
            s.notice = t("azchat-call-needs-connection");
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
        Action::Send => send_draft(s, info),
        Action::CancelContext => {
            s.editing = None;
            s.draft.clear();
            set_composer_text(info, ids::COMPOSER_FIELD, "");
        }
        Action::SendThread => send_thread(s, info),
        Action::CloseThread => s.thread = None,
        Action::MarkRead => s.mark_read(),
        Action::Leave => leave(s),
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
        Action::ClearSearch => s.query.clear(),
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
    if s.editing.take().is_some() {
        s.draft.clear();
        return;
    }
    if !matches!(s.reading, Reading::Conversation) {
        s.reading = Reading::Conversation;
        return;
    }
    if s.thread.take().is_some() {
        return;
    }
    s.query.clear();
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
    let ok = match form.kind {
        SpaceKind::Channel => !name.is_empty(),
        SpaceKind::Direct => picked.len() == 1,
        SpaceKind::Group => !picked.is_empty(),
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
    s.notice = t("azchat-joined-link");
}

/// The open conversation is left: its space and its segments go from this device (the backup keeps them).
fn leave(s: &mut ChatApp) {
    delete_current(s);
}

fn delete_current(s: &mut ChatApp) {
    let Some(id) = s.current.take() else { return };
    s.index.remove(&id);
    s.logs.remove(&id);
    if let Some(store) = s.store.as_mut() {
        if let Err(e) = store.forget(&id) {
            s.notice = t_args("azchat-store-failed", &[("why", Arg::from(e.to_string()))]);
        }
    }
    save_index(s);
    s.thread = None;
    s.reading = Reading::Conversation;
    let next = listed_ids(s).into_iter().next();
    if let Some(next) = next {
        s.open(&next);
    }
}

/// The composer's Send: a new message, or the edit of one.
fn send_draft(s: &mut ChatApp, info: &mut CallbackInfo) {
    let (text, cap) = limits::cap_message(&s.draft);
    if let Some(cap) = cap {
        s.notice = t_args(cap.limit.key(), &[("limit", Arg::from(cap.allowed))]);
    }
    if text.is_empty() {
        return;
    }
    let people_here: Vec<Person> = s.current_space().map(|sp| sp.people.clone()).unwrap_or_default();
    let id = match s.editing.take() {
        Some(target) => {
            let id = s.write(Entry::edit(&target, &text, 0));
            if id.is_some() {
                println!("AZCHAT_EDITED {target}");
            }
            id
        }
        None => {
            let mut entry = Entry::message(&text, None, 0);
            entry.mentions = people::mentions_in(&text, &people_here);
            s.write(entry)
        }
    };
    if let Some(id) = id {
        println!("AZCHAT_SENT {id}");
        s.draft.clear();
        set_composer_text(info, ids::COMPOSER_FIELD, "");
        s.mark_read();
    }
}

/// The thread's Send: an answer to the open thread's message.
fn send_thread(s: &mut ChatApp, info: &mut CallbackInfo) {
    let Some(root) = s.thread.clone() else { return };
    let (text, cap) = limits::cap_message(&s.thread_draft);
    if let Some(cap) = cap {
        s.notice = t_args(cap.limit.key(), &[("limit", Arg::from(cap.allowed))]);
    }
    if text.is_empty() {
        return;
    }
    let people_here: Vec<Person> = s.current_space().map(|sp| sp.people.clone()).unwrap_or_default();
    let mut entry = Entry::message(&text, Some(&root), 0);
    entry.mentions = people::mentions_in(&text, &people_here);
    if let Some(id) = s.write(entry) {
        println!("AZCHAT_SENT {id}");
        s.thread_draft.clear();
        set_composer_text(info, ids::THREAD_FIELD, "");
    }
}

/// One message's command.
fn run_message(s: &mut ChatApp, info: &mut CallbackInfo, id: &str, action: MsgAction) {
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
            s.thread = Some(id.to_string());
            s.preview_open = true;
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
                s.editing = Some(id.to_string());
                s.draft = message.text.clone();
                set_composer_text(info, ids::COMPOSER_FIELD, &message.text);
                s.reaction_picker = false;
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
        MsgAction::OpenCall => {
            if let Some(link) = message.call.as_ref() {
                println!("AZCHAT_CALL {link}");
                if let Ok(url) = azul::url::Url::parse(link.as_str()).into_result() {
                    // AzMeet registers the `azlin://meet` links: it opens the meeting.
                    let _ = url.open();
                }
                let _ = info;
            }
        }
    }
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

/// The group a conversation is listed in.
#[must_use]
pub(crate) fn group_of(sp: &Space) -> Group {
    match (sp.state, sp.kind) {
        (SpaceState::Request, _) => Group::Requests,
        (_, SpaceKind::Channel) => Group::Channels,
        _ => Group::Direct,
    }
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

/// Scrolls the message `id` into view (after a thread answer, a search hit).
pub(crate) fn show_message(info: &mut CallbackInfo, index: usize) {
    let node = info.get_node_id_by_id_attribute(ROOT, ids::message_row(index));
    if node.into_raw() != 0 {
        info.scroll_node_into_view(DomNodeId { dom: ROOT, node }, ScrollIntoViewOptions::nearest());
    }
}

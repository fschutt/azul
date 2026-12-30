//! What a command does: a button, a row of a menu, a key. A command is an [`Action`] (a button carries one), a message's command is a
//! [`MsgAction`] with the message it is about (`MsgRef`). Both end in `run_on` / `run_message`, which change the state; the window is
//! built again afterwards.

use azul::{
    dialog::{FileDialog, FileOpenResult},
    dom::{DomId, DomNodeId},
    option::{OptionFileTypeList, OptionString},
    prelude::*,
    str::String as AzString,
    widgets::{SidebarState, TextInput},
};
use azul_appkit::l10n::{label, t, t_args, Arg};
use azul_chat_core::{
    backup::HistoryKey,
    limits,
    log::Log,
    people,
    space::{chat_link, read_chat_link, read_meet_link, Person, Space, SpaceKind, SpaceState, MEET_PREFIX},
};
use azul_room_core::{
    crypto::{random_id, Invite},
    entry::{place, Attachment, Entry},
    posting::WayOut,
};
use azul_storage::file_name::FileName;

use crate::{
    attach, backup_run, ids,
    identity::{KeyringStep, HISTORY_ENTRY},
    list_window::ListWindow,
    nav,
    over::{At, MenuOf, Over},
    ui::{self, ChatApp, NewForm, NewKind, Reading, ReportForm, ScrollTo, Side},
};

const ROOT: DomId = DomId { inner: 0 };

/// A command of the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    /// The device's key is read from the keyring: the store opens (the start asked nothing).
    Unlock,
    /// The channels of a team are listed (none: the direct messages), and the conversation last open there opens.
    Team(Option<String>),
    /// Conversation (its id) opens.
    Open(String),
    /// The next (`true`) or the previous conversation of the column; the same among those with something new.
    StepConversation(bool),
    StepUnread(bool),
    /// A section of the column is folded or opened.
    Fold(&'static str),
    Menu(MenuOf),
    CloseOver,
    /// The jump field opens; Enter takes the row that is lit.
    Jump,
    JumpGo(usize),
    /// The search field takes the keys.
    Find,
    CloseSearch,
    New(NewKind),
    SetNewKind(NewKind),
    Create,
    /// A person of the picker: put in or taken out.
    PickPerson(usize),
    /// A tool of the bar: for the message the pointer is on.
    OnHovered(Box<MsgAction>),
    JoinByLink,
    /// The link of a conversation that was clicked outside the app: one that is here opens, another one is put into the form to join.
    OpenLink(String),
    RunJoin,
    /// The dialog with the invite link.
    ShowMembers,
    /// The invite link of this conversation: it opens for it.
    InviteTo(String),
    CopyLink,
    /// A call in the open conversation, with the camera on or off.
    Call(bool),
    /// A voice channel (its room) is entered in AzMeet.
    JoinVoice(String),
    /// Is this channel (a text or a voice channel, its room) taken from the team?
    RemoveChannel(String),
    RemoveChannelNow,
    ToggleMute,
    /// The same for a conversation of the column.
    MuteRow(String),
    PinRow(String),
    ReadRow(String),
    /// Every channel of the team that is shown is read.
    ReadTeam,
    ToggleSidebar,
    TogglePeople,
    TogglePins,
    CloseSide,
    ToggleMic,
    ToggleSound,
    OpenStorage,
    Settings,
    Shortcuts,
    Escape,
    Send,
    CancelContext,
    SendThread,
    CloseThread,
    MarkRead,
    /// The list goes to its end; to the line of the new messages.
    Latest,
    ToLine,
    /// Asks whether the conversation is left; it is left.
    Leave(String),
    LeaveNow,
    AcceptRequest,
    DeleteRequest,
    BlockRequest,
    /// The button of a line over the message field: what was not sent goes again, or this device registers again.
    TakeWay(WayOut),
    /// A message to a person: their conversation opens, or is made.
    WriteTo(String),
    Block(String),
    Unblock(String),
    ReportSend,
    ReportToggleBlock,
    /// A reason of the report (its place in the list).
    ReportReason(usize),
    BackToConversation,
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
    /// The composer's plus: a file is picked and sent inside a message when it is small enough.
    Attach,
    /// The signs open beside the field (the thread's, or the composer's); one is put in the text.
    Signs(bool),
    PutSign(usize),
    /// A name of the mention list is put in the draft.
    PickMention(usize),
    /// A voice message: the recording starts, is given up, is sent.
    Record,
    RecordDrop,
    RecordSend,
    /// A picture of the person: picked, or taken away.
    PickFace,
    DropFace,
}

/// A command that is about one message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MsgAction {
    /// The pointer is on it, in the list or in the open thread (`tool_bar.rs`).
    Hover,
    HoverInThread,
    /// Everything that can be done with it: a menu beside it, a sheet on a phone.
    More,
    /// The composer answers it: it is quoted.
    Quote,
    /// Its thread opens at the right.
    Thread,
    /// A reaction put on or taken back.
    React(String),
    /// The signs to put on it.
    ReactionPicker,
    /// It is pinned in the conversation, or not any more.
    Pin,
    Edit,
    AskDelete,
    Delete,
    Copy,
    Report,
    /// A call card's Join: AzMeet opens the link.
    OpenCall,
    /// A file of the message (its place among them): saved where the person chooses, or found in the team drive's folder.
    OpenFile(usize),
    /// A voice message among its files plays, or stops.
    Play(usize),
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
    let Some((mut app, action)) = data.downcast_ref::<ActionRef>().map(|r| (r.app.clone(), r.action.clone())) else {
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

/// A key on a message of the list: Up and Down go to the one before and after it, Enter opens what can be done with it.
pub(crate) extern "C" fn on_row_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    use azul::dom::VirtualKeyCode as K;
    let Some((mut app, id)) = data.downcast_ref::<MsgRef>().map(|r| (r.app.clone(), r.id.clone())) else {
        return Update::DoNothing;
    };
    let held = info.get_key_modifiers();
    if held.alt || held.primary_down() {
        return Update::DoNothing;
    }
    match info.get_current_keyboard_state().current_virtual_keycode.into_option() {
        Some(key @ (K::Up | K::Down)) => {
            info.prevent_default();
            ui::with_app_if(&mut app, &mut info, |s, _info, _| step_message(s, &id, key == K::Down))
        }
        Some(K::Return | K::NumpadEnter) => ui::with_app(&mut app, &mut info, |s, info, app| run_message(s, info, app, &id, MsgAction::More)),
        _ => Update::DoNothing,
    }
}

/// The keys go from message `id` of the list to the next (or the one before). Whether there is one.
fn step_message(s: &mut ChatApp, id: &str, forward: bool) -> bool {
    let to = s.current_log().and_then(|l| {
        let rows = l.top_level(limits::MAX_LISTED);
        let at = rows.iter().rposition(|m| m.id == id)?;
        let to = if forward { at + 1 } else { at.checked_sub(1)? };
        rows.get(to).map(|m| (to, m.id.clone()))
    });
    let Some((row, id)) = to else { return false };
    s.lit = Some(id);
    s.focus = Some(ids::message_row(row));
    if !(s.win.first..s.win.end).contains(&row) {
        go_to_row(s, row, ScrollTo::Row(row));
    }
    true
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

/// What was copied, for what is said when the clipboard has answered ([`copy_answered`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Copied {
    /// The link of the conversation.
    Link,
    /// The text of a message.
    Message,
    /// The key of the backup.
    BackupKey,
}

/// Puts `text` on the clipboard.
fn copy_to_clipboard(s: &mut ChatApp, info: &mut CallbackInfo, text: &str, what: Copied) {
    info.set_clipboard_content(azul_appkit::secret_clipboard::content_of(text, false));
    s.copying.asked(what);
}

/// The clipboard has answered the last copy: only now it is said that something is copied.
pub(crate) fn copy_answered(s: &mut ChatApp, info: &mut CallbackInfo) {
    let Some(heard) = s.copying.heard(info) else { return };
    if let Some(key) = azul_appkit::copying::trouble(heard.answer) {
        s.notice = t(key);
        return;
    }
    match heard.kept {
        Copied::Link => s.link_copied = true,
        // The menu closes, as for every other thing one does with a message.
        Copied::Message => {}
        Copied::BackupKey => s.notice = t("azchat-backup-key-copied"),
    }
}

/// Where a menu of the thing that was clicked opens: under it, its left edges in line.
fn beside(info: &CallbackInfo) -> At {
    info.get_hit_node_rect().into_option().map_or(At::default(), |r| At { x: r.origin.x, y: r.origin.y + r.size.height + 4.0 })
}

/// What a click on the reading of a conversation leaves: menus, the drawer and the people of a phone.
fn put_away(s: &mut ChatApp) {
    s.over = Over::Nothing;
    s.hover = None;
    s.people_over = false;
    s.close_drawer();
}

/// The device's key is here (or none can be had): what the person asked for before it was is done now.
pub(crate) fn go_on(s: &mut ChatApp, info: &mut CallbackInfo, app: &RefAny) {
    if s.identity.is_none() {
        return;
    }
    let Some(action) = s.then.take() else { return };
    // what was said about the key stays
    let said = s.notice.clone();
    run_on(s, info, app, action);
    if s.notice.is_empty() {
        s.notice = said;
    }
}

/// `action` on the state; the window is built again afterwards.
#[allow(clippy::too_many_lines)] // one match: a command, its effect
pub(crate) fn run_on(s: &mut ChatApp, info: &mut CallbackInfo, app: &RefAny, action: Action) {
    s.notice.clear();
    if s.waits_for_key() && matches!(action, Action::New(_) | Action::JoinByLink | Action::OpenLink(_) | Action::OpenStorage) {
        s.then = Some(action);
        crate::identity::unlock(s, info);
        go_on(s, info, app);
        return;
    }
    match action {
        Action::Unlock => crate::identity::unlock(s, info),
        Action::Team(team) => show_team(s, team),
        Action::Open(id) => {
            put_away(s);
            s.leave_behind();
            s.open(&id);
        }
        Action::StepConversation(forward) => step(s, forward, false),
        Action::StepUnread(forward) => step(s, forward, true),
        Action::Fold(section) => {
            if !s.folded.remove(section) {
                s.folded.insert(section);
            }
        }
        Action::Menu(of) => s.over = Over::Menu { of, at: beside(info) },
        Action::CloseOver => s.over = Over::Nothing,
        Action::Jump => {
            put_away(s);
            s.over = Over::Jump { query: String::new(), row: 0 };
            s.focus = Some(ids::JUMP_FIELD);
        }
        Action::JumpGo(row) => {
            if let Over::Jump { query, .. } = std::mem::take(&mut s.over) {
                let facts = ui::Facts::of(s);
                let id = nav::matching(&facts.rows, &query).get(row).map(|r| r.id.clone());
                if let Some(id) = id {
                    s.leave_behind();
                    s.open(&id);
                }
            }
        }
        Action::Find => {
            if s.phone {
                s.search_open = true;
            }
            s.focus = Some(ids::SEARCH);
        }
        Action::CloseSearch => {
            s.query.clear();
            s.search_open = false;
            s.fields_changed = true;
        }
        Action::New(kind) => {
            put_away(s);
            s.reading = Reading::New(NewForm::of(kind));
            let field = if kind == NewKind::Message { ids::NEW_SEARCH } else { ids::NEW_NAME };
            s.focus = Some(crate::my_name::ask(s).unwrap_or(field));
        }
        Action::SetNewKind(kind) => {
            if let Reading::New(form) = &mut s.reading {
                form.kind = kind;
            }
        }
        Action::PickPerson(i) => {
            let contacts = s.contacts();
            if let Reading::New(form) = &mut s.reading {
                if let Some(c) = crate::over::pickable(&contacts, &form.query).get(i) {
                    if !form.picked.remove(&c.id) {
                        form.picked.insert(c.id.clone());
                    }
                }
            }
        }
        Action::OnHovered(action) => {
            if let Some(id) = s.hover.as_ref().map(|h| h.id.clone()) {
                run_message(s, info, app, &id, *action);
            }
        }
        Action::Create => {
            crate::my_name::keep_asked(s, info);
            create(s);
        }
        Action::JoinByLink => {
            put_away(s);
            s.reading = Reading::Join(String::new());
            s.focus = Some(crate::my_name::ask(s).unwrap_or(ids::JOIN_FIELD));
        }
        Action::OpenLink(link) => open_link(s, link),
        Action::RunJoin => {
            crate::my_name::keep_asked(s, info);
            join_by_link(s);
        }
        Action::ShowMembers => show_link(s),
        Action::InviteTo(id) => {
            if s.current.as_ref() != Some(&id) {
                s.leave_behind();
                s.open(&id);
            }
            show_link(s);
        }
        Action::CopyLink => {
            if let Some(link) = invite_link(s) {
                s.link_copied = false;
                copy_to_clipboard(s, info, &link, Copied::Link);
            }
        }
        Action::Call(camera) => {
            // A meeting is made through the room's service: a card with its link goes into the conversation, and AzMeet opens it.
            if let Some(link) = crate::engine::start_call(s) {
                open_meeting(s, &link, Some(camera));
            }
        }
        Action::JoinVoice(room) => {
            s.over = Over::Nothing;
            let link = s.index.teams.iter().flat_map(|t| t.voice.iter()).find(|v| v.id == room).map(|v| v.link.clone());
            match link {
                Some(link) if s.net.enabled() => {
                    crate::engine::keep_meeting(s, &room, &link);
                    open_meeting(s, &link, None);
                }
                Some(_) => s.notice = t("azchat-call-needs-connection"),
                None => {}
            }
        }
        Action::RemoveChannel(room) => s.over = Over::RemoveChannel(room),
        Action::RemoveChannelNow => {
            if let Over::RemoveChannel(room) = std::mem::take(&mut s.over) {
                remove_channel(s, &room);
            }
        }
        Action::ToggleMute => {
            if let Some(id) = s.current.clone() {
                mute(s, &id);
            }
        }
        Action::TakeWay(way) => {
            if let Some(room) = s.current.clone() {
                s.net.take_way(&room, way);
            }
        }
        Action::MuteRow(id) => {
            s.over = Over::Nothing;
            mute(s, &id);
        }
        Action::PinRow(id) => {
            s.over = Over::Nothing;
            pin(s, &id);
        }
        Action::ReadRow(id) => {
            s.over = Over::Nothing;
            read_all(s, &[id]);
        }
        Action::ReadTeam => {
            s.over = Over::Nothing;
            let team = s.team.clone().unwrap_or_default();
            let ids: Vec<String> = s.index.spaces.iter().filter(|sp| sp.team == team).map(|sp| sp.id.clone()).collect();
            read_all(s, &ids);
        }
        Action::ToggleSidebar => {
            s.sidebar = if s.sidebar == SidebarState::Expanded { SidebarState::Rail } else { SidebarState::Expanded };
        }
        Action::TogglePeople => {
            if s.phone {
                s.people_over = !s.people_over;
            } else if s.side == Side::Pins || s.thread.is_some() || !s.query.trim().is_empty() {
                // something else stands in their place: it goes, and they come
                s.side = Side::People;
                s.show_thread(None);
                s.fields_changed |= !s.query.is_empty();
                s.query.clear();
                s.people_open = true;
                s.people_narrow = true;
            } else if s.window.0 < 1_000.0 {
                s.people_narrow = !s.people_narrow;
            } else {
                s.people_open = !s.people_open;
                let word = if s.people_open { "on" } else { "off" };
                azul_appkit::ui::set_value(&s.kit, info, "people", word);
            }
        }
        Action::TogglePins => {
            s.over = Over::Nothing;
            s.show_thread(None);
            s.fields_changed |= !s.query.is_empty();
            s.query.clear();
            s.side = if s.side == Side::Pins { Side::People } else { Side::Pins };
            s.people_over = s.phone && s.side == Side::Pins;
        }
        Action::CloseSide => {
            s.side = Side::People;
            s.people_over = false;
        }
        Action::ToggleMic => {
            s.mic_on = !s.mic_on;
            // who hears nothing says nothing: the microphone switched on brings the sound back
            s.sound_on |= s.mic_on;
            keep_devices(s, info);
        }
        Action::ToggleSound => {
            s.sound_on = !s.sound_on;
            if s.sound_on {
                s.mic_on = s.mic_before;
            } else {
                s.mic_before = std::mem::replace(&mut s.mic_on, false);
                s.voice.stop();
            }
            keep_devices(s, info);
        }
        Action::OpenStorage => {
            put_away(s);
            s.reading = Reading::Storage;
        }
        Action::Settings => {
            put_away(s);
            azul_appkit::ui::open_settings(&s.kit, None);
        }
        Action::Shortcuts => {
            put_away(s);
            azul_appkit::ui::open_settings(&s.kit, Some("Shortcuts"));
        }
        Action::Escape => {
            let back = info.is_system_back();
            if escape(s, back) && back {
                info.prevent_default();
            }
        }
        Action::BackToConversation => s.reading = Reading::Conversation,
        Action::Send => send_draft(s),
        Action::CancelContext => {
            if s.editing.is_some() {
                s.end_edit();
            } else {
                s.quote = None;
            }
        }
        Action::SendThread => send_thread(s),
        Action::CloseThread => s.show_thread(None),
        Action::MarkRead => {
            s.mark_read();
            s.line_above = false;
        }
        Action::Latest => to_end(s),
        Action::ToLine => {
            if let Some(row) = s.line_row() {
                go_to_row(s, row, ScrollTo::Line);
            }
        }
        Action::Leave(id) => s.over = Over::Leave(id),
        Action::LeaveNow => {
            if let Over::Leave(id) = std::mem::take(&mut s.over) {
                leave(s, &id);
            }
        }
        Action::AcceptRequest => {
            if let Some(id) = open_request(s) {
                s.index.accept(&id);
                save_index(s);
                crate::face::tell(s, &id);
                crate::engine::track(s, &id, false);
            }
        }
        Action::DeleteRequest => {
            if let Some(id) = open_request(s) {
                leave(s, &id);
            }
        }
        Action::BlockRequest if open_request(s).is_none() => {}
        Action::BlockRequest => {
            let people: Vec<String> = s
                .current_space()
                .map(|sp| sp.people.iter().filter(|p| p.device != s.me).map(|p| p.device.clone()).collect())
                .unwrap_or_default();
            for device in people {
                s.index.block(&device);
            }
            save_index(s);
            if let Some(id) = s.current.clone() {
                leave(s, &id);
            }
        }
        Action::WriteTo(device) => write_to(s, &device),
        Action::Block(device) => {
            s.over = Over::Nothing;
            s.index.block(&device);
            save_index(s);
        }
        Action::Unblock(device) => {
            s.over = Over::Nothing;
            unblock(s, &device);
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
        Action::BackupStartNew => backup_start_new(s, info),
        Action::BackupHaveKey => s.backup.entering = Some(String::new()),
        Action::BackupUseKey => backup_use_key(s, info, app),
        Action::BackupCopyKey => {
            if let Some(key) = s.history.as_ref() {
                let text = key.text();
                azul_appkit::secret_clipboard::clipboard_secret(info, &text, "azchat: the key of the backup is off the clipboard");
                s.copying.asked(Copied::BackupKey);
            }
        }
        Action::BackupShowKey => s.backup.reveal = !s.backup.reveal,
        Action::BackupNow => {
            if !backup_run::begin(s, info, app, backup_run::Work::Push) {
                s.notice = t("azchat-backup-cannot");
            }
        }
        Action::BackupRestore => {
            if !backup_run::begin(s, info, app, backup_run::Work::Restore) {
                s.notice = t("azchat-backup-cannot");
            }
        }
        Action::Attach => open_attach_dialog(s, app),
        Action::Signs(thread) => {
            let at = beside(info);
            s.over = Over::Signs { thread, at };
        }
        Action::PutSign(i) => put_sign(s, i),
        Action::PickMention(i) => pick_mention(s, i),
        Action::Record => crate::voice_run::start(s, info),
        Action::RecordDrop => s.voice.drop_recording(),
        Action::RecordSend => crate::voice_run::send(s),
        Action::PickFace => {
            let _request = FileDialog::open_file(label("azchat-set-face"), OptionString::None, OptionFileTypeList::None, app.clone(), on_face_picked);
        }
        Action::DropFace => crate::face::set(s, None),
    }
}

/// The microphone and the sound are kept in the settings.
fn keep_devices(s: &ChatApp, info: &mut CallbackInfo) {
    let word = |on: bool| if on { "on" } else { "off" };
    azul_appkit::ui::set_value(&s.kit, info, "mic", word(s.mic_on));
    azul_appkit::ui::set_value(&s.kit, info, "sound", word(s.sound_on));
}

/// The column shows team `team` (none: the direct messages) and opens the conversation that was open there last, the home otherwise.
fn show_team(s: &mut ChatApp, team: Option<String>) {
    let team = team.filter(|id| s.index.team(id).is_some());
    let key = team.clone().unwrap_or_default();
    let facts = ui::Facts::of(s);
    let last = s.last_open.get(&key).filter(|id| s.index.find(id).is_some_and(|sp| sp.state != SpaceState::Blocked)).cloned();
    let id = last.or_else(|| facts.column(team.as_deref()).next().map(|r| r.id.clone()));
    s.over = Over::Nothing;
    match id {
        // a phone keeps the drawer open: the person is on the way to a channel of the team, and nothing under the drawer is read
        _ if s.phone => {}
        Some(id) if s.current.as_ref() != Some(&id) => {
            s.leave_behind();
            s.open(&id);
        }
        _ => {}
    }
    s.team = team;
}

/// Goes to the end of the list and reads everything.
fn to_end(s: &mut ChatApp) {
    s.win = ListWindow::at_end();
    s.at_end = true;
    s.scroll = Some(ScrollTo::End);
    s.end_tries = ui::END_TRIES;
    s.keep_read();
}

/// Builds the list around `row` and scrolls to it.
fn go_to_row(s: &mut ChatApp, row: usize, how: ScrollTo) {
    let width = s.list_width();
    let ChatApp { logs, current, win, .. } = s;
    let Some(log) = current.as_ref().and_then(|room| logs.get(room)) else { return };
    let rows = log.top_level(limits::MAX_LISTED);
    win.go_to(row, rows.len(), |i| rows[i].id.as_str(), |i| crate::ui_messages::guess_height(rows[i], width));
    s.at_end = false;
    s.end_tries = 0;
    s.scroll = Some(how);
}

fn mute(s: &mut ChatApp, id: &str) {
    if let Some(sp) = s.index.find_mut(id) {
        sp.muted = !sp.muted;
    }
    save_index(s);
}

fn pin(s: &mut ChatApp, id: &str) {
    if let Some(sp) = s.index.find_mut(id) {
        sp.pinned = !sp.pinned;
    }
    save_index(s);
}

/// The conversations `ids` are read to their ends.
fn read_all(s: &mut ChatApp, ids: &[String]) {
    let now = s.now_ms();
    for id in ids {
        let Some(end) = s.logs.get(id).map(|log| log.marker_at_end(now)) else { continue };
        if let Some(sp) = s.index.find_mut(id) {
            let _ = sp.read_to(end, now); // drop: the list is written below either way
        }
    }
    if s.current.as_ref().is_some_and(|c| ids.contains(c)) {
        s.mark_read();
        s.line_above = false;
    }
    save_index(s);
}

/// A person who was blocked is not any more: their messages are shown again, and their direct messages are listed.
pub(crate) fn unblock(s: &mut ChatApp, device: &str) {
    s.index.unblock(device);
    for sp in &mut s.index.spaces {
        if sp.state == SpaceState::Blocked && sp.people.iter().any(|p| p.device == device) {
            sp.state = SpaceState::Active;
        }
    }
    save_index(s);
}

/// The direct message with `device` opens; it is made when there is none.
pub(crate) fn write_to(s: &mut ChatApp, device: &str) {
    put_away(s);
    let known = s
        .index
        .spaces
        .iter()
        .find(|sp| sp.kind == SpaceKind::Direct && sp.state == SpaceState::Active && sp.people.iter().any(|p| p.device == device))
        .map(|sp| sp.id.clone());
    if let Some(id) = known {
        s.leave_behind();
        s.open(&id);
        return;
    }
    let mut form = NewForm::of(NewKind::Message);
    form.picked.insert(device.to_string());
    s.reading = Reading::New(form);
    create(s);
}

/// What Escape closes first: what lies over the window, the recording, a dialog, the search, the edit, the quote, the thread, the pinned
/// messages. With nothing open the list goes to its end and is read. Answers whether something was open: a phone's `back` is an Escape
/// too, and without a step to take it leaves the app. It never drops what is being said into the microphone.
pub(crate) fn escape(s: &mut ChatApp, back: bool) -> bool {
    if s.over.is_open() {
        s.over = Over::Nothing;
        return true;
    }
    if s.voice.is_recording() {
        if !back {
            s.voice.drop_recording();
        }
        return true;
    }
    // a dialog lies over the field with the edit and the quote
    if !matches!(s.reading, Reading::Conversation) {
        s.reading = Reading::Conversation;
        return true;
    }
    if s.people_over || (s.phone && s.sidebar == SidebarState::Expanded) {
        put_away(s);
        return true;
    }
    if !s.query.is_empty() || s.search_open {
        s.query.clear();
        s.search_open = false;
        s.fields_changed = true;
        return true;
    }
    if s.editing.is_some() {
        s.end_edit();
        return true;
    }
    if s.quote.take().is_some() {
        return true;
    }
    if s.thread.is_some() {
        s.show_thread(None);
        return true;
    }
    if s.side == Side::Pins {
        s.side = Side::People;
        return true;
    }
    s.hit = None;
    s.mark_read();
    to_end(s);
    false
}

/// The next or the previous conversation of the column; `new`: of all of them, with something new.
fn step(s: &mut ChatApp, forward: bool, new: bool) {
    let facts = ui::Facts::of(s);
    let ids: Vec<String> = if new {
        facts.rows.iter().filter(|r| r.is_new() || s.current.as_ref() == Some(&r.id)).map(|r| r.id.clone()).collect()
    } else {
        facts.column(s.team.as_deref()).map(|r| r.id.clone()).collect()
    };
    if ids.is_empty() {
        return;
    }
    let at = s.current.as_ref().and_then(|c| ids.iter().position(|i| i == c));
    let next = match (at, forward) {
        (None, _) => 0,
        (Some(i), true) => (i + 1) % ids.len(),
        (Some(i), false) => (i + ids.len() - 1) % ids.len(),
    };
    if at == Some(next) {
        return;
    }
    s.leave_behind();
    let id = ids[next].clone();
    s.open(&id);
}

/// Saves the index of the spaces (a state with no store keeps it in memory only).
pub(crate) fn save_index(s: &mut ChatApp) {
    let Some(store) = s.store.as_ref() else { return };
    if let Err(e) = store.write_index(&s.index) {
        s.notice = t_args("azchat-store-failed", &[("why", Arg::from(e.to_string()))]);
    }
}

/// A room of its own for a new conversation: its id and the invite to it.
fn new_room(s: &mut ChatApp) -> Option<(String, Invite)> {
    let made = random_id().ok().and_then(|room| Invite::generate(&room).ok().map(|invite| (room, invite)));
    if made.is_none() {
        s.notice = t("azchat-no-random");
    }
    made
}

/// Adds a conversation made here and keeps it up to date. Its id; none when the device lists as many as it may.
fn add_space(s: &mut ChatApp, kind: SpaceKind, title: &str, team: &str, people: Vec<Person>) -> Option<String> {
    let (room, invite) = new_room(s)?;
    let mut space = Space::new(&room, kind, title);
    space.link = chat_link(&room, invite.secret());
    space.team = team.to_string();
    space.people = std::iter::once(Person { device: s.me.clone(), name: s.name.clone() }).chain(people).collect();
    space.active = s.now_ms();
    if !s.index.put(space) {
        s.notice = t_args(limits::Limit::Spaces.key(), &[("limit", Arg::from(limits::MAX_SPACES))]);
        return None;
    }
    s.logs.insert(room.clone(), Log::new());
    save_index(s);
    // kept up to date (and registered with the service) before it is opened: opening would join it without the registration
    crate::engine::track(s, &room, true);
    crate::face::tell(s, &room);
    Some(room)
}

/// What the form asks for is made: a team with its first channel, a text or a voice channel, a direct message or a group.
pub(crate) fn create(s: &mut ChatApp) {
    let Reading::New(form) = s.reading.clone() else { return };
    let (name, cap) = limits::cap_name(&form.name);
    if form.kind != NewKind::Message && name.is_empty() {
        s.notice = t("azchat-new-needs-name");
        return;
    }
    if let Some(cap) = cap {
        s.notice = t_args(cap.limit.key(), &[("limit", Arg::from(cap.allowed))]);
    }
    match form.kind {
        NewKind::Team => {
            if s.index.teams.len() >= limits::MAX_TEAMS {
                s.notice = t_args("azchat-limit-teams", &[("limit", Arg::from(limits::MAX_TEAMS))]);
                return;
            }
            let first = t("azchat-first-channel");
            let Some(home) = add_space(s, SpaceKind::Channel, &first, "", Vec::new()) else { return };
            s.write_in(&home, Entry::place(place::TEAM, &name, "", None, true, 0));
            s.write_in(&home, Entry::place(place::TOPIC, &first, "", None, true, 0));
            crate::engine::take_places(s, &home);
            s.open(&home);
        }
        NewKind::Channel => {
            let name = name.trim_start_matches('#').trim().to_string();
            let team = s.team.clone().unwrap_or_default();
            if !team.is_empty() && !has_room_for_channel(s, &team) {
                return;
            }
            let Some(room) = add_space(s, SpaceKind::Channel, &name, &team, Vec::new()) else { return };
            s.write_in(&room, Entry::place(place::TOPIC, &name, "", None, true, 0));
            if !team.is_empty() {
                // the new channel may have pushed the team's home out of the live ones: the others are told through the home
                crate::engine::track(s, &team, false);
                let link = s.index.find(&room).map(|sp| sp.link.clone()).unwrap_or_default();
                s.write_in(&team, Entry::place(place::TEXT, &name, "", Some(&link), true, 0));
                crate::engine::take_places(s, &team);
            }
            s.open(&room);
        }
        NewKind::Voice => {
            let Some(team) = s.team.clone().filter(|team| has_room_for_channel(s, team)) else { return };
            let Some((room, invite)) = new_room(s) else { return };
            let link = format!("{MEET_PREFIX}{room}#{}", invite.secret());
            s.net.register_meeting(&room, &invite.invite_key());
            crate::engine::track(s, &team, false);
            s.write_in(&team, Entry::place(place::VOICE, &name, "", Some(&link), true, 0));
            crate::engine::take_places(s, &team);
            s.reading = Reading::Conversation;
        }
        NewKind::Message => create_message(s, &form),
    }
}

/// Whether team `team` may get one more channel; the notice says when not.
fn has_room_for_channel(s: &mut ChatApp, team: &str) -> bool {
    let voice = s.index.team(team).map_or(0, |t| t.voice.len());
    let room = s.index.channels_of(team).len() + voice < limits::MAX_TEAM_CHANNELS;
    if !room {
        s.notice = t_args("azchat-limit-team-channels", &[("limit", Arg::from(limits::MAX_TEAM_CHANNELS))]);
    }
    room
}

fn create_message(s: &mut ChatApp, form: &NewForm) {
    let contacts = s.contacts();
    let picked: Vec<Person> =
        contacts.iter().filter(|c| form.picked.contains(&c.id)).map(|c| Person { device: c.id.clone(), name: c.name.clone() }).collect();
    // Without anybody to pick the conversation is made and its link is sent to the people.
    if picked.is_empty() && !contacts.is_empty() {
        s.notice = t("azchat-new-needs-people");
        return;
    }
    if picked.len() + 1 > limits::MAX_GROUP_PEOPLE {
        s.notice = t_args(limits::Limit::GroupPeople.key(), &[("limit", Arg::from(limits::MAX_GROUP_PEOPLE))]);
        return;
    }
    let kind = if picked.len() > 1 { SpaceKind::Group } else { SpaceKind::Direct };
    if let Some(room) = add_space(s, kind, "", "", picked) {
        s.open(&room);
        // nobody hears of it by itself: the link is what brings them in
        show_link(s);
    }
}

/// The invite link of the open conversation.
fn show_link(s: &mut ChatApp) {
    if s.current.is_some() {
        put_away(s);
        s.reading = Reading::Members;
        s.link_copied = false;
    }
}

/// The open conversation, when it is a stranger's request: only that is accepted or thrown away by the bar over it.
pub(crate) fn open_request(s: &ChatApp) -> Option<String> {
    s.current_space().filter(|sp| sp.state == SpaceState::Request).map(|sp| sp.id.clone())
}

/// The team that is shown no longer has the channel of `room`: everybody in the team is told, and it goes from here.
pub(crate) fn remove_channel(s: &mut ChatApp, room: &str) {
    let Some(team) = s.team.clone() else { return };
    let voice = s.index.team(&team).and_then(|t| t.voice.iter().find(|v| v.id == room)).map(|v| v.link.clone());
    let (what, link) = match voice {
        Some(link) => (place::VOICE, link),
        None => match s.index.find(room).filter(|sp| sp.team == team && sp.id != team) {
            Some(sp) => (place::TEXT, sp.link.clone()),
            None => return,
        },
    };
    crate::engine::track(s, &team, false);
    if s.write_in(&team, Entry::place(what, "", "", Some(&link), false, 0)).is_none() {
        return;
    }
    let was_open = s.current.as_deref() == Some(room);
    if what == place::TEXT {
        let_go(s, room);
    }
    crate::engine::take_places(s, &team);
    if was_open {
        s.open(&team);
    }
}

/// The link that lets another person in: the team's for a channel of a team, the conversation's own otherwise.
pub(crate) fn invite_link(s: &ChatApp) -> Option<String> {
    let sp = s.current_space()?;
    let home = if sp.team.is_empty() { None } else { s.index.find(&sp.team) };
    Some(home.unwrap_or(sp).link.clone()).filter(|l| !l.is_empty())
}

/// The conversation of a link that was clicked outside the app. One that is here opens. Joining another one shows this person to its
/// members, so the link is only put into the form: the person presses Join.
fn open_link(s: &mut ChatApp, link: String) {
    let known = read_chat_link(&link).map(|(room, _)| room).filter(|room| s.index.find(room).is_some());
    put_away(s);
    s.leave_behind();
    if let Some(room) = known {
        s.reading = Reading::Conversation;
        s.open(&room);
        return;
    }
    s.reading = Reading::Join(link);
    s.focus = Some(crate::my_name::ask(s).unwrap_or(ids::JOIN_RUN));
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
    // whoever made the link registers its room
    space.registered = s.net.server().to_string();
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
    crate::face::tell(s, &room);
    // a link without its key, or no meeting service: nothing was joined, and the notice says why
    if !s.net.enabled() {
        s.notice = t("azchat-no-server");
    } else if s.notice.is_empty() {
        s.notice = t("azchat-joined-link");
    }
}

/// Conversation `id` is left; the home of a team takes the whole team along.
pub(crate) fn leave(s: &mut ChatApp, id: &str) {
    let rooms = if s.index.team(id).is_some() { s.index.drop_team(id) } else { vec![id.to_string()] };
    let was_open = s.current.as_ref().is_some_and(|c| rooms.contains(c));
    for room in &rooms {
        let_go(s, room);
    }
    save_index(s);
    if !was_open {
        return;
    }
    let facts = ui::Facts::of(s);
    let team = s.team.clone().filter(|t| s.index.team(t).is_some());
    let next = facts.column(team.as_deref()).chain(facts.rows.iter()).next().map(|r| r.id.clone());
    s.team = team;
    if let Some(next) = next {
        s.open(&next);
    }
}

/// A conversation goes from this device: its space, its segments and what was begun in it (the backup keeps its copies).
pub(crate) fn let_go(s: &mut ChatApp, id: &str) {
    if s.current.as_deref() == Some(id) {
        s.end_edit();
        s.show_thread(None);
        s.draft.clear();
        s.quote = None;
        s.fields_changed = true;
        s.reading = Reading::Conversation;
        s.current = None;
    }
    s.drafts.remove(id);
    if s.unsent.remove(id).is_some() {
        s.keep_unsent();
    }
    s.net.leave(id, s.now_ms());
    s.index.remove(id);
    s.logs.remove(id);
    s.unkept.remove(id);
    s.unkept_changed();
    if let Some(store) = s.store.as_mut() {
        if let Err(e) = store.forget(id) {
            s.notice = t_args("azchat-store-failed", &[("why", Arg::from(e.to_string()))]);
        }
    }
}

/// The text a field holds as a message. None: there is nothing to send, or it is too long: it stays in the field and the notice says
/// so (it is never cut).
fn sendable(s: &mut ChatApp, typed: &str) -> Option<String> {
    let (text, cap) = limits::cap_message(&nav::with_signs(typed));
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
            entry.re = s.quote.clone();
            s.write(entry).map(|id| (id, false))
        }
    };
    if let Some((id, edited)) = id {
        println!("AZCHAT_SENT {id}");
        if !edited {
            s.draft.clear();
            s.quote = None;
            s.fields_changed = true;
            s.focus = Some(ids::COMPOSER_FIELD);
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
        s.thread_to_end = true;
    }
}

/// One message's command.
fn run_message(s: &mut ChatApp, info: &mut CallbackInfo, app: &RefAny, id: &str, action: MsgAction) {
    let message = s.current_log().and_then(|l| l.get(id)).cloned();
    let Some(message) = message else { return };
    let mine = message.sender == s.me;
    match action {
        MsgAction::Hover | MsgAction::HoverInThread => {}
        MsgAction::More => {
            let at = beside(info);
            s.over = Over::Menu { of: MenuOf::Message(id.to_string()), at };
        }
        MsgAction::Quote => {
            s.over = Over::Nothing;
            to_composer(s);
            s.end_edit();
            s.quote = Some(id.to_string());
            s.focus = Some(ids::COMPOSER_FIELD);
        }
        MsgAction::Thread => {
            put_away(s);
            s.query.clear();
            // an answer has no thread of its own: the one it is in
            s.show_thread(Some(message.reply_to.clone().unwrap_or_else(|| id.to_string())));
            s.focus = (!s.phone).then_some(ids::THREAD_FIELD);
            println!("AZCHAT_THREAD {id}");
        }
        MsgAction::React(name) => {
            let on = !message.reactions.get(&name).is_some_and(|who| who.contains(&s.me));
            if s.write(Entry::react(id, &name, on, 0)).is_some() {
                println!("AZCHAT_REACTED {id} {name}");
            }
            s.over = Over::Nothing;
        }
        MsgAction::ReactionPicker => {
            // from a menu the signs open where the menu was
            let at = match &s.over {
                Over::Menu { at, .. } => *at,
                _ => beside(info),
            };
            s.over = Over::React { message: id.to_string(), at };
        }
        MsgAction::Pin => {
            s.over = Over::Nothing;
            let on = !s.current_log().is_some_and(|l| l.is_pinned(id));
            s.write(Entry::pin(id, on, 0));
        }
        MsgAction::Edit => {
            if mine && !message.deleted && message.call.is_none() {
                s.over = Over::Nothing;
                to_composer(s);
                begin_edit(s, id, &message.text);
            }
        }
        MsgAction::AskDelete => {
            if mine {
                s.over = Over::Delete(id.to_string());
            }
        }
        MsgAction::Delete => {
            s.over = Over::Nothing;
            if mine && s.write(Entry::delete(id, 0)).is_some() {
                println!("AZCHAT_DELETED {id}");
            }
        }
        MsgAction::Copy => {
            s.over = Over::Nothing;
            copy_to_clipboard(s, info, &message.text, Copied::Message);
        }
        MsgAction::Report => {
            s.over = Over::Nothing;
            if !mine {
                s.reading = Reading::Report(ReportForm { message: id.to_string(), sender: message.sender.clone(), reason: 0, block: false });
            }
        }
        MsgAction::Jump => {
            put_away(s);
            s.query.clear();
            s.search_open = false;
            s.fields_changed = true;
            // an answer is shown in its thread, the thread's message is the one in the list
            let listed = match message.reply_to.clone() {
                Some(root) => {
                    s.show_thread(Some(root.clone()));
                    root
                }
                None => id.to_string(),
            };
            show_row(s, &listed);
            s.hit = Some(listed);
        }
        MsgAction::OpenCall => {
            if let Some(link) = message.call.as_ref() {
                println!("AZCHAT_CALL {}", azul_appkit::said::link(link));
                open_meeting(s, link, None);
            }
        }
        MsgAction::OpenFile(i) => {
            if let Some(file) = message.files.get(i) {
                open_file(s, app, file);
            }
        }
        MsgAction::Play(i) => {
            if let Some(file) = message.files.get(i) {
                crate::voice_run::play(s, info, app, id, i, file);
            }
        }
    }
}

/// The composer is written in next: a phone's thread is a page over it.
fn to_composer(s: &mut ChatApp) {
    if s.phone {
        s.show_thread(None);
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
}

/// Scrolls the list to the message `id`, wherever it is in it.
pub(crate) fn show_row(s: &mut ChatApp, id: &str) {
    let row = s.current_log().and_then(|l| l.top_level(limits::MAX_LISTED).iter().position(|m| m.id == id));
    if let Some(row) = row {
        go_to_row(s, row, ScrollTo::Row(row));
    }
}

/// AzMeet opens the meeting of `link` (it registers the `azlin://meet` links); the notice says it when nothing opened. The link says how
/// the person enters: with the microphone, the sound and the camera as they are set here, and under which name the voice channel's list
/// of people knows them (`net_voice.rs`).
///
/// The link of a call card is whatever its writer put there: only a meeting's is opened, never an address, a file or another program.
fn open_meeting(s: &mut ChatApp, link: &str, camera: Option<bool>) {
    if read_meet_link(link).is_none() {
        s.notice = t("azchat-call-not-opened");
        return;
    }
    let link = crate::net::entry_link(link, &s.me, s.mic_on, s.sound_on, camera);
    let opened = azul_appkit::files::open_link(&link).is_ok();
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
    let name = FileName::received(&file.name, "file");
    azul_appkit::share::save_received(app, "AzChat", &name, "", bytes, |app, info, answer| match answer.sentence() {
        Some(said) => ui::with_app(app, info, |s, _info, _| s.notice = said),
        None => Update::DoNothing,
    });
}

/// The report of a message is made: an email to the address for abuse opens in the person's mail program ([`azul_appkit::abuse`]); the
/// sender is blocked when the person asked for it. The form stays where no mail program opened.
fn send_report(s: &mut ChatApp) {
    let Reading::Report(form) = s.reading.clone() else { return };
    if form.block {
        s.index.block(&form.sender);
        save_index(s);
    }
    let report = report_of(s, &form);
    let opened = s.sample || azul_appkit::abuse::open(&report);
    if opened {
        s.reading = Reading::Conversation;
    }
    let words = if opened { azul_appkit::abuse::OPENED_KEY } else { azul_appkit::abuse::NO_MAIL_KEY };
    s.notice = t_args(words, &[("address", Arg::from(azul_appkit::abuse::ADDRESS))]);
}

/// What the email about a message says.
pub(crate) fn report_of(s: &ChatApp, form: &ReportForm) -> azul_appkit::abuse::Report {
    let message = s.current_log().and_then(|log| log.get(&form.message));
    azul_appkit::abuse::Report {
        app: "AzChat",
        reason: t(&format!("azchat-reason-{}", form.reason)),
        room: s.current.clone().unwrap_or_default(),
        person: form.sender.clone(),
        name: message.map(|m| s.shown_name(m)).unwrap_or_default(),
        message: form.message.clone(),
        text: message.map(|m| m.text.clone()).unwrap_or_default(),
        written_ms: message.map_or(0, |m| m.ts),
    }
}

/// Sign `i` is put at the end of the text that is written.
fn put_sign(s: &mut ChatApp, i: usize) {
    let Over::Signs { thread, .. } = std::mem::take(&mut s.over) else { return };
    let Some(mood) = nav::MOODS.get(i) else { return };
    let text = if thread { &mut s.thread_draft } else { &mut s.draft };
    if !text.is_empty() && !text.ends_with(char::is_whitespace) {
        text.push(' ');
    }
    text.push_str(&format!(":{}: ", mood.name));
    s.fields_changed = true;
    s.focus = Some(if thread { ids::THREAD_FIELD } else { ids::COMPOSER_FIELD });
}

/// A name of the mention list replaces the partial name typed after the last `@`.
fn pick_mention(s: &mut ChatApp, i: usize) {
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
    s.fields_changed = true;
    s.focus = Some(ids::COMPOSER_FIELD);
}

/// A picture for the person was picked.
extern "C" fn on_face_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let picked = FileOpenResult::downcast(result).into_option().and_then(|p| p.path.into_option());
    let Some(path) = picked.map(|p| std::path::PathBuf::from(p.as_string().as_str())) else {
        return Update::DoNothing; // cancelled
    };
    ui::with_app(&mut data, &mut info, |s, _info, _| match crate::face::read(&path) {
        Some(face) => crate::face::set(s, Some(face)),
        None => s.notice = t("azchat-face-unreadable"),
    })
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
    entry.re = s.quote.take();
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
            entry.files = vec![Attachment { name, size, data: azul_pim::data_uri::encode_base64(&bytes), ..Attachment::default() }];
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
        Err(e) => s.notice = backup_run::Why::from(e).words(),
    }
}

/// "Use this key": the key of another device is kept and the drive's conversations are read with it.
fn backup_use_key(s: &mut ChatApp, info: &mut CallbackInfo, app: &RefAny) {
    let typed = s.backup.entering.clone().unwrap_or_default();
    let Some(key) = HistoryKey::parse(&typed) else {
        s.notice = t("azchat-backup-key-invalid");
        return;
    };
    s.backup.entering = None;
    s.history = Some(key);
    // it is kept when it opened something of the drive; until then the field has it
    if !backup_run::begin(s, info, app, backup_run::Work::TryKey) {
        s.history = None;
        s.backup.entering = Some(typed);
        s.notice = t("azchat-backup-cannot");
    }
}

/// `key` is this device's history key from now on: it stays in the keyring (a device without one keeps it for this run).
pub(crate) fn keep_history_key(s: &mut ChatApp, info: &mut CallbackInfo, key: HistoryKey) {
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
    s.backup.forget_copy();
}

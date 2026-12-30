//! The data tree (`store.rs`): the settings, each meeting's record and chat in its folder, the room
//! list, written through azlin-appkit's file jobs.

use azul_pim::write_queue::MainClose;
use azul_storage::scratch::{refused_dir, Scratch};

use super::*;

/// The data root this run keeps its files in: azlin-appkit's (`--data-dir`, `AZLIN_DATA`, else
/// `<data dir>/Azlin`). `None` in a headless run that was given none: a test never touches the
/// user's files.
pub(crate) fn files_root() -> Option<&'static std::path::Path> {
    static ROOT: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        let flag = launch_args().kit.data_dir.as_deref();
        let given = flag.is_some() || std::env::var_os(azul_appkit::data::DATA_VAR).is_some();
        (devices_allowed() || given).then(|| store::data_root(flag))
    })
    .as_deref()
}

/// `meet/settings.json` as it was at start (the defaults without one), read once before any
/// window opens: what decides the name, the meeting server and the look before a kit exists.
pub(crate) fn saved_settings() -> &'static azul_appkit::AppSettings {
    static SAVED: std::sync::OnceLock<azul_appkit::AppSettings> = std::sync::OnceLock::new();
    SAVED.get_or_init(|| files_root().map(store::load_settings).unwrap_or_default())
}

/// A participant's azlin-appkit kit: the settings page and `meet/settings.json` (the kit reads it
/// now and writes it on every change). A headless run without a data root of its own
/// (`files_root` is `None`) gives the kit an empty folder of this process that only this user can
/// open, so a test never reads or writes the user's settings.
pub(crate) fn make_kit() -> RefAny {
    let mut kit_args = launch_args().kit.clone();
    if files_root().is_none() {
        let scratch = Scratch::new("meet").keep(&std::process::id().to_string());
        kit_args.data_dir = Some(scratch.unwrap_or_else(|_| refused_dir()));
    }
    let kit_ref = kit::create_kit(
        args::SPEC,
        ABOUT,
        &keys::SHORTCUTS,
        &ui::APP_CATEGORIES,
        kit_args,
    );
    for (what, license) in azlin_lookalike::CREDITS {
        kit::add_data_credit(&kit_ref, what, license);
    }
    kit_ref
}

/// What the kit's settings remember (`store::Prefs`).
pub(crate) fn kit_prefs(kit_ref: &RefAny) -> store::Prefs {
    let mut kit_ref = kit_ref.clone();
    kit_ref
        .downcast_ref::<kit::Kit>()
        .map(|k| store::Prefs::read(&k.settings))
        .unwrap_or_default()
}

/// Changes what AzMeet remembers besides the theme and the mode (`store::Prefs`) in the kit's
/// settings - the one copy, which the kit's own Appearance writes too; [`save_prefs`] writes it.
pub(crate) fn remember(s: &mut MeetState, change: impl FnOnce(&mut store::Prefs)) {
    let changed = {
        let mut kit_ref = s.kit.clone();
        let Some(mut k) = kit_ref.downcast_mut::<kit::Kit>() else {
            return;
        };
        let mut prefs = store::Prefs::read(&k.settings);
        let before = prefs.clone();
        change(&mut prefs);
        if prefs != before {
            prefs.write(&mut k.settings);
        }
        prefs != before
    };
    if changed {
        s.prefs_unsaved = true;
    }
}

/// Has the kit write `meet/settings.json` on its file thread (`AZMEET_SETTINGS_SAVED`) when
/// [`remember`] changed something since the last time. Not in a headless run without a data root
/// of its own (`files_root` is `None`): its kit only remembers.
pub(crate) fn save_prefs(s: &mut MeetState, info: &mut CallbackInfo) {
    if !std::mem::take(&mut s.prefs_unsaved) {
        return;
    }
    if files_root().is_some() {
        kit::save_settings(&s.kit, info);
    }
}

/// The folder name of the meeting this side is in: the meeting server's room id.
pub(crate) fn meeting_name(s: &MeetState) -> String {
    s.room
        .as_ref()
        .map(|room| room.room_id.clone())
        .unwrap_or_default()
}

/// The folder name of the call this side is in: its room's id, or the one folder of all direct calls. Empty outside a call.
pub(crate) fn call_folder(s: &MeetState) -> String {
    match &s.room {
        Some(room) if room.direct => store::DIRECT_CALLS_ROOM.to_string(),
        Some(_) | None => meeting_name(s),
    }
}

/// The folder name of the page that shows: the direct calls', or the open room's.
pub(crate) fn shown_folder(s: &MeetState) -> Option<String> {
    match ui_screen(s) {
        ui::UiScreen::Direct => Some(store::DIRECT_CALLS_ROOM.to_string()),
        _ => s.open_room.clone(),
    }
}

/// The record of the meeting just entered (`meeting.json`): this side first. Its link is the bare
/// one: the invite secret stays out of the plain files (`meet/rooms.json` keeps it sealed).
pub(crate) fn enter_record(s: &mut MeetState) {
    let (link, server) = match &s.room {
        Some(room) => (
            rooms::link_with_secret(&room.link, None),
            room.worker.clone(),
        ),
        None => (String::new(), String::new()),
    };
    s.record = Some(store::MeetingRecord {
        meeting: meeting_name(s),
        link,
        server,
        joined: azul_storage::time::now_unix(),
        people: vec![s.name.clone()],
    });
    s.unsaved.record = true;
}

/// Everyone met in this meeting goes into its record, once, by their member's name (a peer whose
/// announcement no member signed is not in the call).
pub(crate) fn note_people(s: &mut MeetState) {
    let names: Vec<String> = match &s.room {
        Some(room) => s
            .remotes
            .iter()
            .filter_map(|r| {
                room.peers
                    .iter()
                    .find(|p| p.node_id == r.node_id)
                    .map(|p| p.name.clone())
            })
            .collect(),
        None => Vec::new(),
    };
    let Some(record) = s.record.as_mut() else {
        return;
    };
    for name in names {
        if record.met(&name) {
            s.unsaved.record = true;
        }
    }
}

/// Writes what changed since the last call into the data tree, on the save thread (never here):
/// the meeting's record, each changed room's chat, the room list (the settings are the kit's:
/// [`save_prefs`]). Nothing in a run without a data root. Called on every pump: without a change
/// it returns at once.
pub(crate) fn flush_files(s: &mut MeetState, info: &mut CallbackInfo, app: &RefAny) {
    let mut unsaved = std::mem::take(&mut s.unsaved);
    let meeting = meeting_name(s);
    // The rooms whose earlier visit's files are on their way back, or do not read: written once they are in
    // (`on_history_read`), never the new ones over them.
    if unsaved.record && is_held_back(s, &meeting) {
        s.unsaved.record = true;
        unsaved.record = false;
    }
    let reading: Vec<String> = unsaved
        .chats
        .iter()
        .filter(|id| is_held_back(s, id))
        .cloned()
        .collect();
    for id in reading {
        unsaved.chats.remove(&id);
        s.unsaved.chats.insert(id);
    }
    if unsaved.index && s.blocked.has_index() {
        s.unsaved.index = true;
        unsaved.index = false;
    }
    let left: Vec<String> = s.kept_records.keys().filter(|id| !is_held_back(s, id)).cloned().collect();
    if !unsaved.record && unsaved.chats.is_empty() && !unsaved.index && left.is_empty() {
        return;
    }
    let mut files = Vec::new();
    // the meetings that this side left; one it is in again comes after them
    for id in &left {
        if let (Some(key), Some(record)) = (store::meeting_key(id), s.kept_records.remove(id)) {
            files.push(store::File { key, bytes: record.to_json().into_bytes(), written: None });
        }
    }
    if unsaved.record {
        if let (Some(key), Some(record)) = (store::meeting_key(&meeting), s.record.as_ref()) {
            files.push(store::File { key, bytes: record.to_json().into_bytes(), written: None });
        }
    }
    for id in &unsaved.chats {
        if let (Some(key), Some(chat)) = (store::chat_key(id), s.chats.get(id)) {
            let text = store::chat_file(chat.messages(), |m| chat.is_waiting(&m.id));
            let written = s.watch.kept(id).write(chat.given());
            files.push(store::File { key, bytes: text.into_bytes(), written: Some(written) });
        }
    }
    if unsaved.index {
        files.push(store::File { key: store::index_key(), bytes: s.index.to_json().into_bytes(), written: None });
    }
    keep(s, info, app, files);
}

/// Queues `files` for the data tree and starts writing. Nothing in a run without a data root.
pub(crate) fn keep(s: &mut MeetState, info: &mut CallbackInfo, app: &RefAny, files: Vec<store::File>) {
    let Some(root) = files_root() else {
        return;
    };
    if !files.is_empty() {
        s.files.put(files);
        s.files.start(info, root, app, on_saved);
    }
}

/// The line of the window: what was said last, and how it stands with the files for as long as it is so.
pub(crate) fn notice_shown(s: &MeetState) -> String {
    let close = match s.files.asked() {
        store::Asked::Nobody => None,
        store::Asked::Saving => Some(Text::key("azmeet-files-saving")),
        store::Asked::Told(count) => Some(close_without(count)),
    };
    let missing = match s.files.missing() {
        store::Missing::Nothing => None,
        store::Missing::Files { count, why } => Some(not_saved(*count, why)),
    };
    let blocked = s.blocked.first().map(unread_words);
    let lines = [Some(s.notice.clone()), close, missing, blocked];
    let said: Vec<String> = lines.iter().flatten().map(t_text).filter(|line| !line.is_empty()).collect();
    said.join(" ")
}

/// "rooms.json cannot be read. It is kept as .."
pub(crate) fn unread_words(unread: &store::Unread) -> Text {
    match &unread.aside {
        store::Aside::At(aside) => say("azmeet-file-unread-aside", &[("file", Arg::from(unread.key.clone())), ("aside", Arg::from(aside.clone()))]),
        store::Aside::InPlace => say("azmeet-file-unread", &[("file", Arg::from(unread.key.clone())), ("why", Arg::from(unread.why.clone()))]),
    }
}

/// Whether the files of `meeting` wait for the ones of an earlier visit: those are being read, or do not read.
pub(crate) fn is_held_back(s: &MeetState, meeting: &str) -> bool {
    s.reading_history.contains(meeting) || s.blocked.has_room(meeting)
}

/// What was not written yet, because of a file of an earlier visit or because the last sentence is not a line yet ([`flush_files`] and
/// `transcribe::flush` ran before).
pub(crate) fn held_back(s: &MeetState) -> store::HeldBack {
    let meeting = meeting_name(s);
    let record = s.unsaved.record.then_some(meeting.as_str());
    let transcript = s.transcription.has_unsaved().then(|| s.transcription.meeting());
    let mut blocked = usize::from(s.unsaved.index && s.blocked.has_index());
    let kept = s.kept_records.keys().map(String::as_str);
    for room in s.unsaved.chats.iter().map(String::as_str).chain(record).chain(transcript).chain(kept) {
        if s.reading_history.contains(room) {
            return store::HeldBack::Reading;
        }
        blocked += usize::from(s.blocked.has_room(room));
    }
    if s.transcription.is_finishing() {
        return store::HeldBack::Finishing;
    }
    if blocked == 0 { store::HeldBack::Nothing } else { store::HeldBack::Blocked(blocked) }
}

/// This side leaves its meeting: a record that is not written yet is written by the next [`flush_files`], or with the files of the
/// earlier visit when it waits for those.
pub(crate) fn keep_record(s: &mut MeetState) {
    let is_unsaved = std::mem::take(&mut s.unsaved.record);
    if let Some(record) = s.record.take().filter(|_| is_unsaved) {
        s.kept_records.insert(record.meeting.clone(), record);
    }
}

/// A room of the file that was opened again before the file was read: what only the file knew of it stays.
fn one_room(file: &roomlist::RoomEntry, ours: roomlist::RoomEntry) -> roomlist::RoomEntry {
    let mut departed = file.departed.clone();
    for (device, at) in ours.departed {
        let known = departed.entry(device).or_default();
        *known = at.max(*known);
    }
    roomlist::RoomEntry {
        joined: file.joined.min(ours.joined),
        read_seq: file.read_seq.max(ours.read_seq),
        invite: ours.invite.or_else(|| file.invite.clone()),
        departed,
        ..ours
    }
}

/// `meet/rooms.json` as it was read. The rooms that this run knows already stay.
pub(crate) fn take_index(s: &mut MeetState, read: store::Read<roomlist::RoomIndex>) {
    s.blocked.read_index(&read);
    match read {
        store::Read::Here(index) => {
            let ours = std::mem::replace(&mut s.index, index);
            for entry in ours.rooms {
                let entry = match s.index.get(&entry.device, &entry.room) {
                    Some(file) => one_room(file, entry),
                    None => entry,
                };
                s.index.upsert(entry);
            }
            s.index.verified.extend(ours.verified);
        }
        store::Read::New => {}
        // one that is still in its place is said for as long as it is ([`notice_shown`])
        store::Read::Unread(unread) if !s.blocked.has_index() => s.notice = unread_words(&unread),
        store::Read::Unread(_) => {}
    }
}

/// The list of the rooms was read again: its rooms and their chats come back.
extern "C" fn on_index_read(mut data: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(read) = msg.downcast_ref::<store::Read<roomlist::RoomIndex>>().map(|read| (*read).clone()) else {
        return Update::DoNothing;
    };
    if let Some(mut guard) = data.downcast_mut::<MeetState>() {
        let s = &mut *guard;
        take_index(s, read);
        if s.blocked.has_index() {
            return Update::DoNothing;
        }
        restore_rooms(s);
    }
    read_all_histories(&mut data, &mut info);
    Update::RefreshDom
}

/// Now and then: what did not land is tried again, what did not read is read again, and a close that waits is looked at. Answers whether
/// the window shows something else now.
fn look_at_files(s: &mut MeetState, info: &mut CallbackInfo, app: &RefAny) -> bool {
    let now = wall_ms();
    flush_files(s, info, app);
    if let (Some(root), true) = (files_root(), s.files.retry(now)) {
        s.files.start(info, root, app, on_saved);
    }
    let again = s.blocked.again(now);
    for room in again.rooms {
        read_history(s, info, app.clone(), &room);
    }
    if let (Some(root), true) = (files_root(), again.index) {
        store::read_index_again(info, root, app.clone(), on_index_read);
    }
    let held = held_back(s);
    let ended = match s.files.told_ends(now, held) {
        store::Landed::Changed => true,
        store::Landed::Same => false,
    };
    close_goes_on(s, info, now) || ended
}

/// What becomes of a close that waits. Answers whether the window says something else now.
fn close_goes_on(s: &mut MeetState, info: &mut CallbackInfo, now: u64) -> bool {
    match s.files.held(now, held_back(s)) {
        Some(MainClose::Close) => {
            println!("AZMEET_CLOSED_AFTER_WRITES");
            info.close_window();
            false
        }
        Some(MainClose::Tell) => true,
        Some(MainClose::Wait) | None => false,
    }
}

/// The words for a file that lies beside its place now. One that is still where it was is said for as long as it is ([`notice_shown`]).
fn kept_words(read: &store::Read<String>) -> Option<String> {
    match read {
        store::Read::New | store::Read::Here(_) => None,
        store::Read::Unread(unread) => match unread.aside {
            store::Aside::At(_) => Some(t_text(&unread_words(unread))),
            store::Aside::InPlace => None,
        },
    }
}

/// "3 files could not be saved: .."
fn not_saved(count: usize, why: &str) -> Text {
    say("azmeet-files-not-saved", &[("count", Arg::from(count)), ("why", Arg::from(why))])
}

/// "3 files are not saved. Close the window again to quit without them."
fn close_without(count: usize) -> Text {
    say("azmeet-files-close-without", &[("count", Arg::from(count))])
}

/// A batch came back: `AZMEET_SAVED <key>` per file written (for scripts), and what did not land is said in the window
/// ([`notice_shown`]). Answers whether the window shows something else now.
pub(crate) fn batch_landed(s: &mut MeetState, batch: store::Batch) -> bool {
    for key in &batch.result.done {
        println!("AZMEET_SAVED {key}");
    }
    for (write, why) in &batch.result.failed {
        eprintln!("[azmeet] not saved: {}: {why}", write.key());
    }
    let failed = s.notes.not_landed(&batch.result);
    let files = s.files.finish(batch);
    let saved = s.notes.landed();
    files == store::Landed::Changed || failed || saved
}

extern "C" fn on_saved(mut data: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(batch) = msg.downcast_mut::<Option<store::Batch>>().and_then(|mut batch| batch.take()) else {
        return Update::DoNothing;
    };
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let mut changed = batch_landed(s, batch);
    write_on(s, &mut info, &app);
    changed |= close_goes_on(s, &mut info, wall_ms());
    if changed { Update::RefreshDom } else { Update::DoNothing }
}

/// Starts what waits in the queue, or what is tried once more.
pub(crate) fn write_on(s: &mut MeetState, info: &mut CallbackInfo, app: &RefAny) {
    if let Some(root) = files_root() {
        s.files.start(info, root, app, on_saved);
    }
}

/// Reads the files an earlier visit to room `room` left (`meet/<room>/chat.jsonl` and
/// `meeting.json`) on a Thread; `on_history_read` lists that chat in its places.
pub(crate) fn read_history(s: &mut MeetState, info: &mut CallbackInfo, app: RefAny, room: &str) {
    let Some(root) = files_root() else {
        return;
    };
    if !s.reading_history.insert(room.to_string()) {
        return;
    }
    // what an earlier visit could not write yet is newer than what the disk has
    let waiting = s.files.waiting_of(room);
    store::read_meeting(info, root, room, waiting, app, on_history_read);
}

/// The earlier visit's files are in: its chat is listed in its places (`AZMEET_CHAT_RESTORED
/// <n>`, the messages the file held; one the meeting server still has is listed once), the
/// people it met join the record; then the files are written whole.
pub(crate) extern "C" fn on_history_read(mut data: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(store::Earlier { meeting, chat, record, transcript }) = msg.downcast_ref::<store::Earlier>().map(|e| (*e).clone()) else {
        return Update::DoNothing;
    };
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    s.reading_history.remove(&meeting);
    let files = [&chat, &record, &transcript];
    s.blocked.read(&meeting, &files);
    let aside: Vec<String> = files.iter().filter_map(|read| kept_words(read)).collect();
    if !aside.is_empty() {
        s.notice = Text::from(aside.join(" "));
    }
    let me = s
        .identity
        .as_ref()
        .map(|i| i.device().to_string())
        .unwrap_or_default();
    let text = chat.text().unwrap_or_default(); // drop: a file that does not read was said above
    let earlier = store::parse_chat(&text, &me);
    if !earlier.is_empty() {
        println!("AZMEET_CHAT_RESTORED {}", earlier.len());
        let in_the_file = earlier.len();
        if let Some(room) = s.chats.get_mut(&meeting) {
            restore_chat(room, earlier, &store::unsent_ids(&text));
            // (a file that has all of it stays as it is)
            if room.messages().len() != in_the_file {
                s.unsaved.chats.insert(meeting.clone());
            }
        }
    }
    let here = call_folder(s) == meeting;
    let mut people = record
        .text()
        .map(|text| store::record_people(&text))
        .unwrap_or_default(); // drop: a file that does not read was said above
    if let Some(kept) = s.kept_records.get_mut(&meeting) {
        for name in &people {
            kept.met(name);
        }
        people.clone_from(&kept.people);
    }
    if here {
        if let Some(current) = s.record.as_mut() {
            for name in people {
                if current.met(&name) {
                    s.unsaved.record = true;
                }
            }
        }
    }
    // The transcript of the earlier visit: the lines of this one follow it.
    if here {
        transcribe::earlier_read(s, &meeting, transcript.text().as_deref());
    }
    flush_files(s, &mut info, &app);
    Update::RefreshDom
}

/// Lists the messages of an earlier visit; the ones that had not left this device (`unsent`) go on their way again, under their ids.
pub(crate) fn restore_chat(room: &mut chatroom::ChatRoom, earlier: Vec<chatroom::RoomMessage>, unsent: &BTreeSet<String>) {
    let waiting: Vec<chatroom::RoomMessage> = earlier
        .iter()
        // one the meeting server has already (its copy was read first) did leave
        .filter(|m| m.mine && unsent.contains(&m.id) && !room.messages().iter().any(|here| here.id == m.id))
        .cloned()
        .collect();
    room.restore(earlier);
    for m in waiting {
        let mut entry = azul_room_core::entry::Entry::message(&m.text, None, m.ts);
        entry.name = m.name;
        room.requeue(&m.id, entry);
    }
}

/// The chats of the rooms this device is in, as an earlier run left them: read once this device's identity is here. Until a room's
/// file is read it is not written ([`flush_files`]), so what the meeting server no longer keeps is not lost with the first new message.
fn read_all_histories(data: &mut RefAny, info: &mut CallbackInfo) {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return;
    };
    let s = &mut *guard;
    let rooms: Vec<String> = s.chats.keys().cloned().collect();
    for room in rooms {
        read_history(s, info, app.clone(), &room);
    }
}

/// The answer to the leave request; nothing waits on it.
pub(crate) extern "C" fn on_left(data: RefAny, _info: CallbackInfo, result: RefAny) -> Update {
    let name = match reply_parts(data) {
        Some((mut app, _)) => match app.downcast_mut::<MeetState>() {
            Some(mut s) => {
                closing::told(&mut s);
                s.name.clone()
            }
            None => String::new(),
        },
        None => String::new(),
    };
    match http_answer(result) {
        Ok((200, _)) => {
            eprintln!("[azmeet] {name}: the meeting server no longer lists this participant")
        }
        Ok((404, _)) => eprintln!("[azmeet] {name}: the meeting had already ended on the server"),
        Ok((status, _)) => eprintln!(
            "[azmeet] {name}: the meeting server answered {status} to leaving; the record expires \
             by itself"
        ),
        Err(e) => eprintln!(
            "[azmeet] {name}: could not reach the meeting server to leave ({e}); the record \
             expires by itself"
        ),
    }
    Update::DoNothing
}

/// This computer's clock, milliseconds since 1970 (what the meeting server's times are in).
pub(crate) fn wall_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// This computer's time zone (seconds east of UTC) at `unix` seconds: summer time where it is
/// summer time then.
pub(crate) fn local_offset_at(unix: u64) -> i32 {
    use chrono::TimeZone;
    i64::try_from(unix)
        .ok()
        .and_then(|t| chrono::Local.timestamp_opt(t, 0).single())
        .map_or_else(
            || chrono::Local::now().offset().local_minus_utc(),
            |t| t.offset().local_minus_utc(),
        )
}

/// What the notice line says while no meetings service is set.
pub(crate) fn no_server_notice() -> Text {
    Text::key("azmeet-no-server")
}

/// The text of the key `key` with its arguments, said in the language of the layout pass that shows it.
pub(crate) fn say(key: &str, args: &[(&str, Arg)]) -> Text {
    let mut phrase = Phrase::new(key);
    for (name, value) in args {
        phrase = phrase.arg(name, value.clone());
    }
    Text::from(phrase)
}

/// A check of the meeting server (`GET /health`), counted and timed.
pub(crate) fn check_server(room: &mut RoomSession, now: u64) -> HttpJob {
    room.checks = room.checks.wrapping_add(1);
    room.checked_at = now;
    room.server_status = say("azmeet-asking-server", &[("server", Arg::from(&room.worker))]);
    HttpJob::health(room)
}

/// On the start screen, a meeting server that did not answer is asked again every
/// [`SERVER_RETRY_MS`]: an outage ends by itself, not with a restart.
pub(crate) fn server_retry(s: &mut MeetState) -> Option<HttpJob> {
    let room = s.room.as_mut()?;
    if room.stage != Stage::Start || room.server_ok || room.worker.is_empty() {
        return None;
    }
    let now = wall_ms();
    if now.saturating_sub(room.checked_at) < SERVER_RETRY_MS {
        return None;
    }
    Some(check_server(room, now))
}

/// The signer of this device's announcements in the call's room: its identity and the meeting
/// server's time, once the room's chat says this device is a member (the Worker takes an
/// announcement from a member only).
pub(crate) fn call_signer_ts(s: &MeetState) -> Option<u64> {
    let id = s.room.as_ref().map(|room| room.room_id.as_str())?;
    s.chats
        .get(id)
        .filter(|c| c.state == chatroom::Membership::Member)
        .map(|c| c.server_now(wall_ms()))
}

/// What [`refresh_ticket`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OwnTicket {
    AsBefore,
    Changed,
}

/// The ticket this endpoint announces names its addresses as they are now: the `Ready` event's
/// may predate its home relay (or a new network), and without the relay in the ticket a peer
/// behind NAT cannot be reached where no address lookup runs (azcloud's lesson, 10267afec). A
/// changed ticket is announced at once; a peer not connected yet dials the new one.
pub(crate) fn refresh_ticket(s: &mut MeetState) -> OwnTicket {
    let (Some(endpoint), Some(room)) = (s.endpoint.as_ref(), s.room.as_mut()) else {
        return OwnTicket::AsBefore;
    };
    if room.ticket.is_empty() {
        // Not ready yet: the `Ready` event brings the first one.
        return OwnTicket::AsBefore;
    }
    let now = endpoint.ticket().as_str().to_string();
    if now.is_empty() || now == room.ticket {
        return OwnTicket::AsBefore;
    }
    eprintln!("[azmeet] {}: this endpoint's addresses changed: announcing them", s.name);
    room.ticket = now;
    room.announced_at = None;
    OwnTicket::Changed
}

/// Every 2 seconds: in a room, announce when due (once this device is a member there), else read
/// the peers list; on the start screen, ask a meeting server that did not answer again now and
/// then.
pub(crate) extern "C" fn room_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let (job, chat_jobs, direct_changed) = match data.downcast_mut::<MeetState>() {
        Some(mut guard) => {
            let s = &mut *guard;
            // A direct call nobody took, a connection that never said hello.
            let direct_changed = direct_call::tick(s);
            // A bind that failed because the platform was not ready yet is tried again.
            retry_bind(s);
            let ticket = refresh_ticket(s);
            let address_changed = direct_call::on_own_ticket(s, ticket);
            // The one request for all rooms (`watch`, `chat_tick`) lists this endpoint and says who is there; a service that does not
            // know it is asked here.
            let covered = s.room.as_ref().is_some_and(|room| s.watch.covers(&room.worker, wall_ms()));
            let peers_changed = covered && watch::look_again(s);
            let ts = call_signer_ts(s);
            let signer = s.identity.as_ref().zip(ts).filter(|_| !covered);
            let job = s.room.as_mut().filter(|_| !covered).and_then(|room| room.next_job(signer));
            // A room view's chat between calls: its presence on the room's rendezvous.
            let chat_jobs = chat_link::next_jobs(s);
            // The battery of the statistics: asked now and then, the window changes when it did.
            let battery_changed = refresh_battery(s);
            (job.or_else(|| server_retry(s)), chat_jobs, direct_changed || address_changed || battery_changed || peers_changed)
        }
        None => (None, Vec::new(), false),
    };
    if let Some(job) = job {
        spawn_http(&mut info.callback_info, data.clone(), job);
    }
    for job in chat_jobs {
        spawn_http(&mut info.callback_info, data.clone(), job);
    }
    if direct_changed {
        TimerCallbackReturn::continue_and_refresh_dom()
    } else {
        TimerCallbackReturn::continue_unchanged()
    }
}

/// Every [`CHAT_TICK_MS`]: each room's next request (`ChatRoom::next_call`), on its Thread; and what the window shows that no
/// event brings (`call_ui::tick`: the clock, who speaks, the reactions that had their time).
pub(crate) extern "C" fn chat_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let focused = info.callback_info.get_current_window_state().window_focused;
    let (jobs, field, mut changed) = match data.downcast_mut::<MeetState>() {
        Some(mut guard) => {
            // The model that wrote notes goes after the idle time of the settings, and at once when a call needs the memory.
            let minutes = if write_notes::call_is_live(&guard) { 0 } else { azul_appkit::ai_page::settings_of_ref(&guard.kit).idle_minutes };
            guard.kept_writer.let_go_if_idle(azul_localai::keep::now_ms(), minutes);
            let mut jobs = watch::jobs(&mut guard, focused);
            jobs.extend(chat_jobs(&mut guard));
            jobs.extend(azlin_relay::look(&mut guard));
            let recorded = record_run::pump(&mut guard);
            (jobs, chat_field_change(&mut guard), call_ui::tick(&mut guard) || recorded)
        }
        None => (Vec::new(), None, false),
    };
    let app = data.clone();
    if let Some(mut s) = data.downcast_mut::<MeetState>() {
        changed |= read_what_shows(&mut s, focused);
        changed |= look_at_files(&mut s, &mut info.callback_info, &app);
        alerts::post(&mut s, &mut info.callback_info);
        // the link's timer looks at the transcript; a call shown without a link (a scenario's) has none
        if s.endpoint.is_none() {
            changed |= transcribe::pump_all(&mut s, &mut info.callback_info, &app);
        }
        // a call that ended by itself gives the screen back too
        if s.call.fullscreen && ui_screen(&s) != ui::UiScreen::Call && ui_screen(&s) != ui::UiScreen::Settings {
            call_ui::leave_fullscreen(&mut s, &mut info.callback_info);
        }
    }
    // Another room came on the screen: what was typed outranks the DOM, so its draft is set.
    if let Some(draft) = field {
        let dom = azul::dom::DomId { inner: 0 };
        let node = info.callback_info.get_node_id_by_id_attribute(dom, ids::CHAT_FIELD);
        if node.into_raw() != 0 {
            TextInput::set_text_in(info.callback_info, DomNodeId { dom, node }, AzString::from(draft.as_str()));
        }
    }
    for job in jobs {
        spawn_http(&mut info.callback_info, data.clone(), job);
    }
    if changed {
        TimerCallbackReturn::continue_and_refresh_dom()
    } else {
        TimerCallbackReturn::continue_unchanged()
    }
}

/// Whether the person took the meetings service out: then nothing is asked of any, also not of the ones that rooms of before name.
pub(crate) fn service_out(s: &MeetState) -> bool {
    s.room.as_ref().is_some_and(|room| room.server_out)
}

/// The requests the rooms send now: a message for somebody who is not connected, a key, a record. What is new in a room comes with the
/// one request for all of them (`watch`). With a service that does not know it, the room on screen is read every
/// [`CHAT_OPEN_SYNC_MS`], the others every [`CHAT_IDLE_SYNC_MS`] (their unread counts).
pub(crate) fn chat_jobs(s: &mut MeetState) -> Vec<HttpJob> {
    if service_out(s) {
        return Vec::new();
    }
    let open = active_room_id(s);
    let now = wall_ms();
    let Some(me) = s.identity.as_ref() else {
        return Vec::new();
    };
    let mut jobs = Vec::new();
    for (id, chat) in s.chats.iter_mut() {
        let every = if s.watch.covers(&chat.server, now) {
            if s.watch.names(id) || !chat.is_watchable() {
                chatroom::WATCHED
            } else {
                watch::SLOW_SYNC_MS
            }
        } else if open.as_deref() == Some(id.as_str()) {
            CHAT_OPEN_SYNC_MS
        } else {
            CHAT_IDLE_SYNC_MS
        };
        // A new room key is sealed to every member on the Thread that sends it, not here: this
        // is the timer of the window (CRYPTO-43c).
        match chat.next_work(me, now, every, true) {
            Some(chatroom::Work::Call(call)) => jobs.push(HttpJob::chat(chat, me, call, now)),
            Some(chatroom::Work::Key(job)) => jobs.push(HttpJob::chat_key(chat, me, job, now)),
            None => {}
        }
    }
    jobs
}

/// A room's answer: into its `ChatRoom`, and what that changed out to stdout, the files and the
/// window (`apply_chat_changes`).
pub(crate) extern "C" fn on_chat_answer(data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some((mut app, room, what)) = reply_chat(data) else {
        return Update::DoNothing;
    };
    let (status, body) = http_reply(result);
    let handle = app.clone();
    let (update, follow_up) = {
        let Some(mut guard) = app.downcast_mut::<MeetState>() else {
            return Update::DoNothing;
        };
        let s = &mut *guard;
        let changes = {
            let (Some(me), Some(chat)) = (s.identity.as_ref(), s.chats.get_mut(&room)) else {
                return Update::DoNothing;
            };
            chat.on_answer(me, &what, status, &body, wall_ms())
        };
        apply_chat_changes(s, &mut info, &handle, &room, changes)
    };
    if let Some(job) = follow_up {
        spawn_http(&mut info, handle, job);
    }
    update
}

/// The name of the member `device` of room `room`, as the window shows it.
pub(crate) fn chat_member_name(s: &MeetState, room: &str, device: &str) -> String {
    s.chats
        .get(room)
        .and_then(|c| c.member(device))
        .map(|m| member_name(&m.name))
        .unwrap_or_else(|| short_id(device).to_string())
}

/// What a room's answer changed: the lines for scripts (`AZMEET_CHAT`, `AZMEET_KEY`,
/// `AZMEET_MEMBER`, `AZMEET_HISTORY`, `AZMEET_ADMITTED`), what is on screen marked read, the files,
/// the room list, a knock let in entering its meeting, a room left forgotten. The window's
/// update, and a request to send.
pub(crate) fn apply_chat_changes(
    s: &mut MeetState,
    info: &mut CallbackInfo,
    app: &RefAny,
    id: &str,
    changes: chatroom::Changes,
) -> (Update, Option<HttpJob>) {
    for m in &changes.arrived {
        let name = member_name(&m.name);
        let text = said::words(&m.text);
        println!("AZMEET_CHAT {name}: {text}");
        eprintln!("[azmeet] {}: chat from {name}: {text}", s.name);
    }
    for k in &changes.keys {
        let by = if k.made_here {
            String::from("me")
        } else {
            chat_member_name(s, id, &k.sender)
        };
        println!(
            "AZMEET_KEY {id} epoch={} key={} members={} by={by}",
            k.epoch, k.key_id, k.members
        );
    }
    for (what, list) in [
        ("joined", &changes.joined),
        ("left", &changes.left),
        ("knocking", &changes.knocking),
    ] {
        for m in list.iter() {
            println!(
                "AZMEET_MEMBER {id} {what} {} {}",
                member_name(&m.name),
                m.safety_code
            );
        }
    }
    if let Some(n) = changes.history {
        println!("AZMEET_HISTORY {id} {n}");
    }
    if changes.admitted {
        println!("AZMEET_ADMITTED {id}");
    }
    if let Some(problem) = &changes.problem {
        eprintln!("[azmeet] {}: room {}: {problem}", s.name, short_id(id));
        if active_room_id(s).as_deref() == Some(id) {
            s.notice = problem.clone();
        }
    }
    read_what_shows(s, info.get_current_window_state().window_focused);
    if !changes.arrived.is_empty() || changes.history.is_some() || changes.shown {
        s.unsaved.chats.insert(id.to_string());
    }
    let mut follow_up = None;
    match s.chats.get(id).map(|c| c.state) {
        Some(chatroom::Membership::Left) => forget_room(s, id),
        Some(chatroom::Membership::Member) => {
            remember_room(s, id);
            follow_up = enter_admitted(s, info, app, id);
        }
        Some(_) => remember_room(s, id),
        None => {}
    }
    flush_files(s, info, app);
    let update = if changes.shown || follow_up.is_some() {
        Update::RefreshDom
    } else {
        Update::DoNothing
    };
    (update, follow_up)
}

/// The room whose chat is on the screen is read while the window is in use; behind another window its messages stay unread (and are
/// announced, `alerts`) until it is used again. True when messages were unread.
pub(crate) fn read_what_shows(s: &mut MeetState, focused: bool) -> bool {
    let room = s.open_room.clone().or_else(|| call_room_id(s).filter(|_| s.panel == SidePanel::Chat));
    let Some(id) = room.filter(|_| focused) else {
        return false;
    };
    let read = s.chats.get_mut(&id).is_some_and(chatroom::ChatRoom::mark_read);
    if read {
        remember_room(s, &id);
    }
    read
}

/// A knock was let in: the waiting room that asked enters its meeting now, with the link the
/// room's first key brought.
pub(crate) fn enter_admitted(
    s: &mut MeetState,
    info: &mut CallbackInfo,
    app: &RefAny,
    id: &str,
) -> Option<HttpJob> {
    let invite = s.chats.get(id).and_then(|c| c.invite().cloned())?;
    let room = s.room.as_mut()?;
    let waiting_here = room.waiting.as_ref().map(|found| found.room.as_str()) == Some(id);
    if room.stage != Stage::Waiting || !room.asked || !waiting_here {
        return None;
    }
    let mut found = room.waiting.take()?;
    found.invite = Some(invite);
    eprintln!("[azmeet] {}: let in: into the meeting", s.name);
    enter_room(s, info, app, found)
}

/// Room `id` was left: off the room list, out of memory, its view closed.
pub(crate) fn forget_room(s: &mut MeetState, id: &str) {
    if let Some(me) = s.identity.as_ref() {
        if s.index.remove(me.device(), id) {
            s.unsaved.index = true;
        }
    }
    s.chats.remove(id);
    s.watch.forget(id);
    if s.open_room.as_deref() == Some(id) {
        s.open_room = None;
        s.room_copied = false;
    }
    s.notice = Text::key("azmeet-left-room");
    println!("AZMEET_LEFT_ROOM {id}");
}

/// Makes a new room here - its id and its invite secret (CRYPTO.md section 4) - and registers it
/// with the meeting server; its waiting room (a chat room's view) opens with the answer
/// (`straight_in`: a meeting is entered at once - a script's). `times`: RFC 3339 start and end.
pub(crate) fn begin_new_room(
    data: &mut RefAny,
    info: &mut CallbackInfo,
    straight_in: bool,
    kind: chatroom::RoomKind,
    times: Option<(String, String)>,
) -> Update {
    let job = {
        let Some(mut guard) = data.downcast_mut::<MeetState>() else {
            return Update::DoNothing;
        };
        let s = &mut *guard;
        if s.identity.is_none() {
            s.notice = Text::key("azmeet-key-not-loaded");
            // The person asked for a meeting: the key is read now (the system may ask to unlock the keychain), and the meeting is
            // made once it is here (`autostart`).
            s.asked_new = Some(AskedNew { straight_in, kind, times });
            drop(guard);
            load_identity_asked(data, info);
            return Update::RefreshDom;
        }
        let Some(room) = s.room.as_mut() else {
            return Update::DoNothing;
        };
        if room.stage != Stage::Start || room.busy {
            return Update::DoNothing;
        }
        if room.worker.is_empty() {
            if kind == chatroom::RoomKind::Meeting {
                return open_local_meeting(s, Text::key("azmeet-preview-no-server"));
            }
            s.notice = no_server_notice();
            return Update::RefreshDom;
        }
        let invite = crypto::random_id()
            .ok()
            .and_then(|id| crypto::Invite::generate(&id).ok());
        let Some(invite) = invite else {
            s.notice = Text::key("azmeet-no-random");
            return Update::RefreshDom;
        };
        room.stage = Stage::Opening;
        room.busy = true;
        room.created = true;
        room.straight_in = straight_in;
        room.join_secret = None;
        room.entry = None;
        let minting = Minting { invite, kind, times };
        let job = HttpJob::create_room(room, &minting);
        room.minting = Some(minting);
        s.open_room = None;
        s.notice = Text::key(match kind {
            chatroom::RoomKind::Chat => "azmeet-making-chat-room",
            chatroom::RoomKind::Meeting => "azmeet-making-meeting",
        });
        job
    };
    spawn_http(info, data.clone(), job);
    Update::RefreshDom
}

/// Looks the meeting of `text` (a link or a code) up; its waiting room (a chat room's view) opens
/// with the answer (`straight_in`: a meeting is entered at once - a script's). A bare link of a
/// room this device is in uses the link it keeps.
pub(crate) fn begin_join(data: &mut RefAny, info: &mut CallbackInfo, text: &str, straight_in: bool) -> Update {
    let job = {
        let Some(mut guard) = data.downcast_mut::<MeetState>() else {
            return Update::DoNothing;
        };
        let s = &mut *guard;
        if s.identity.is_none() {
            s.notice = Text::key("azmeet-key-not-loaded");
            // The person asked for a meeting: the key is read now (the system may ask to unlock the keychain), and the meeting is
            // looked up once it is here (`autostart`).
            s.asked_link = Some(text.to_string());
            drop(guard);
            load_identity_asked(data, info);
            return Update::RefreshDom;
        }
        let Some(room) = s.room.as_mut() else {
            return Update::DoNothing;
        };
        if room.stage != Stage::Start || room.busy {
            return Update::DoNothing;
        }
        if room.worker.is_empty() {
            s.notice = no_server_notice();
            return Update::RefreshDom;
        }
        let Some(link) = rooms::read_room_link(text) else {
            s.notice = Text::key("azmeet-not-a-link");
            return Update::RefreshDom;
        };
        let kept = match &link.key {
            RoomKey::Id(id) => s
                .chats
                .get(id)
                .and_then(|c| c.invite().map(|i| i.secret().to_string())),
            RoomKey::Code(_) => None,
        };
        room.stage = Stage::Opening;
        room.busy = true;
        room.created = false;
        room.straight_in = straight_in;
        room.minting = None;
        room.join_secret = link.secret.clone().or(kept);
        room.keep_entry(&link);
        s.open_room = None;
        s.notice = Text::key("azmeet-looking-up");
        HttpJob::look_up(room, &link.key)
    };
    spawn_http(info, data.clone(), job);
    Update::RefreshDom
}

pub(crate) extern "C" fn on_new_meeting(mut data: RefAny, mut info: CallbackInfo) -> Update {
    begin_new_room(&mut data, &mut info, false, chatroom::RoomKind::Meeting, None)
}

pub(crate) extern "C" fn on_new_chat_room(mut data: RefAny, mut info: CallbackInfo) -> Update {
    begin_new_room(&mut data, &mut info, false, chatroom::RoomKind::Chat, None)
}

/// How long ago the start of a new meeting may be, in seconds.
const FORM_STOOD_OPEN_SECS: u64 = 10 * 60;

/// The times the "Schedule" form asks for: the start in this computer's time zone, the length in
/// minutes; RFC 3339 in UTC, as the Worker takes them.
pub(crate) fn schedule_times(start: &str, minutes: &str) -> Result<(String, String), String> {
    let today = local_offset_at(azul_storage::time::now_unix());
    let first_guess = rooms::parse_local_start(start, today)
        .ok_or_else(|| t("azmeet-schedule-bad-start"))?;
    // The offset of the day it starts on (summer time or not), not today's.
    let starts =
        rooms::parse_local_start(start, local_offset_at(first_guess)).unwrap_or(first_guess);
    let minutes = minutes
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|m| (1..=10_080).contains(m))
        .ok_or_else(|| t("azmeet-schedule-bad-length"))?;
    // (a form that stood open for a while still means "now")
    if starts.saturating_add(FORM_STOOD_OPEN_SECS) <= azul_storage::time::now_unix() {
        return Err(t("azmeet-schedule-past"));
    }
    Ok((
        azul_storage::time::iso8601(starts),
        azul_storage::time::iso8601(starts + minutes * 60),
    ))
}

/// "Schedule": a meeting with the form's start and length.
pub(crate) extern "C" fn on_schedule(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let times = {
        let Some(mut guard) = data.downcast_mut::<MeetState>() else {
            return Update::DoNothing;
        };
        let s = &mut *guard;
        let (start, minutes) = s
            .room
            .as_ref()
            .map(|room| (room.schedule_start.clone(), room.schedule_minutes.clone()))
            .unwrap_or_default();
        match schedule_times(&start, &minutes) {
            Ok(times) => times,
            Err(why) => {
                s.notice = Text::from(why);
                return Update::RefreshDom;
            }
        }
    };
    begin_new_room(
        &mut data,
        &mut info,
        false,
        chatroom::RoomKind::Meeting,
        Some(times),
    )
}

pub(crate) extern "C" fn on_schedule_start(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<MeetState>() {
        if let Some(room) = s.room.as_mut() {
            room.schedule_start = state.get_text().as_str().to_string();
        }
    }
    OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    }
}

pub(crate) extern "C" fn on_schedule_minutes(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<MeetState>() {
        if let Some(room) = s.room.as_mut() {
            room.schedule_minutes = state.get_text().as_str().to_string();
        }
    }
    OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    }
}

pub(crate) extern "C" fn on_join(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let text = data
        .downcast_ref::<MeetState>()
        .and_then(|s| s.room.as_ref().map(|room| room.join_text.clone()))
        .unwrap_or_default();
    begin_join(&mut data, &mut info, &text, false)
}

/// Enters the meeting `found`: from the waiting room's "Join now" / "Start meeting", or at once
/// for a script. This device joins the room's chat (its member record goes out); announcing
/// starts once it is a member (the announcement to send right away, when it can, is returned),
/// and the meeting's record and the chat of an earlier visit come in.
pub(crate) fn enter_room(
    s: &mut MeetState,
    info: &mut CallbackInfo,
    app: &RefAny,
    found: RoomInfo,
) -> Option<HttpJob> {
    // The endpoint is bound now, the first time a meeting is entered (not when the app starts); its ticket comes with its `Ready` event,
    // and the announcement waits for it (`first_job`, `next_job`).
    ensure_endpoint(s, false);
    ensure_chat(s, &found);
    let id = found.room.clone();
    if let Some(chat) = s.chats.get_mut(&id) {
        chat.join();
    }
    let times = found.starts_at.zip(found.ends_at);
    closing::call_begins(s);
    let room = s.room.as_mut()?;
    room.enter(found);
    println!("AZMEET_ROOM {}", room.room_id);
    println!("AZMEET_LINK {}", said::link(&room.link));
    if !room.code.is_empty() {
        println!("AZMEET_CODE {}", room.code);
    }
    if let Some((a, b)) = times {
        println!(
            "AZMEET_TIMES {} {}",
            azul_storage::time::iso8601(a),
            azul_storage::time::iso8601(b)
        );
    }
    eprintln!(
        "[azmeet] {}: in meeting {} ({})",
        s.name, room.code, room.room_id
    );
    s.notice = Text::default();
    s.link_status = String::from("waiting for others to join");
    s.open_room = None;
    s.room_copied = false;
    remember_room(s, &id);
    enter_record(s);
    // Back in a meeting this side was in before: its chat and people come back.
    read_history(s, info, app.clone(), &id);
    flush_files(s, info, app);
    // The name typed in the waiting room, should its field still have the focus.
    save_prefs(s, info);
    // The others hear this side's microphone and camera as the waiting room left them.
    network_changed(s, false);
    let ts = call_signer_ts(s);
    let signer = s.identity.as_ref().zip(ts);
    // The one request for all rooms announces this endpoint (`watch`).
    s.room.as_mut().filter(|room| !s.watch.covers(&room.worker, wall_ms()))?.first_job(signer)
}

/// The start screen opens NO device: a fresh install shows no permission dialog until the user
/// turns the camera or the microphone on (the switches of the start screen) or starts or joins a
/// meeting (here). Opening them at launch asked for the camera and the microphone before the user
/// had done anything that needed them.
///
/// A meeting was found or made: the microphone and the camera start as the settings' Meetings say
/// (on, unless "Join with the microphone off" / "... the camera off"). Not where they are a test
/// tone or a test pattern (a headless run, `--test-tone`, `--test-pattern`): those keep the state
/// their switches gave them, so a script knows what it gets.
///
/// `meeting`: the room it is about, for the words of the link that opened it (empty: a direct call, which has none).
pub(crate) fn apply_join_defaults(s: &mut MeetState, meeting: &str) {
    // a link switches off and never on: any page can hold one, and the settings are the person's
    let entry = s.room.as_ref().map(|room| room.entry_for(meeting)).unwrap_or_default();
    if entry.sound == Some(false) {
        s.deafened_by_link = !s.deafened;
        s.deafened = true;
    } else if std::mem::take(&mut s.deafened_by_link) {
        s.deafened = false;
    }
    if !devices_allowed() {
        return;
    }
    if !setting_on("AZMEET_TEST_TONE") {
        s.mic_on = !s.join_muted && entry.microphone != Some(false);
        sync_mic(s);
    }
    if !setting_on("AZMEET_TEST_PATTERN") {
        s.cam_on = !s.join_camera_off && entry.camera != Some(false);
    }
}

/// The waiting room's "Join now" / "Start meeting": into the meeting it shows; with only the
/// meeting's code, "Ask to join": a knock, and the meeting is entered once a member lets this
/// device in (`enter_admitted`).
pub(crate) extern "C" fn on_join_now(mut data: RefAny, mut info: CallbackInfo) -> Update {
    alerts::ask(&mut data, &mut info);
    let app = data.clone();
    let job = {
        let Some(mut guard) = data.downcast_mut::<MeetState>() else {
            return Update::DoNothing;
        };
        let s = &mut *guard;
        if let Some(room) = s.room.as_ref().filter(|room| room.preview) {
            // The preview's meeting exists only here: nobody could join it.
            s.notice = cannot_join_notice(room);
            return Update::RefreshDom;
        }
        let knock = s
            .room
            .as_ref()
            .filter(|room| room.stage == Stage::Waiting && !room.asked)
            .and_then(|room| room.waiting.as_ref())
            .filter(|found| found.invite.is_none())
            .map(|found| found.room.clone());
        if let Some(id) = knock {
            if let Some(chat) = s.chats.get_mut(&id) {
                chat.join();
            }
            if let Some(room) = s.room.as_mut() {
                room.asked = true;
            }
            remember_room(s, &id);
            println!("AZMEET_KNOCK {id}");
            s.notice = Text::key("azmeet-asked-to-join");
            return Update::RefreshDom;
        }
        let found = s
            .room
            .as_mut()
            .filter(|room| {
                room.stage == Stage::Waiting
                    && room.waiting.as_ref().is_some_and(|f| f.invite.is_some())
            })
            .and_then(|room| room.waiting.take());
        let Some(found) = found else {
            return Update::DoNothing;
        };
        enter_room(s, &mut info, &app, found)
    };
    if let Some(job) = job {
        spawn_http(&mut info, data.clone(), job);
    }
    Update::RefreshDom
}

/// The waiting room's Back: to the start screen without joining (a meeting this side made
/// expires on the server by itself; the devices close with the waiting room).
pub(crate) extern "C" fn on_waiting_back(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let Some(room) = s.room.as_mut().filter(|room| room.stage == Stage::Waiting) else {
        return Update::DoNothing;
    };
    // A new session: the answer to a read of this waiting room's peers still in flight is
    // ignored, whatever waiting room opens next.
    room.session = room.session.wrapping_add(1);
    room.stage = Stage::Start;
    room.waiting = None;
    room.entry = None;
    room.close_waiting();
    room.created = false;
    room.copied = false;
    close_devices(s);
    s.notice = Text::default();
    Update::RefreshDom
}

pub(crate) extern "C" fn on_join_text(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<MeetState>() {
        if let Some(room) = s.room.as_mut() {
            room.join_text = state.get_text().as_str().to_string();
        }
    }
    OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    }
}

/// `text` to the clipboard.
pub(crate) fn copy_text(info: &mut CallbackInfo, text: &str) {
    info.set_clipboard_content(ClipboardContent {
        plain_text: AzString::from(text),
        styled_runs: StyledTextRunVec::create(),
        html: OptionString::None,
        files: azul::vec::StringVec::create(),
        image: azul::option::OptionU8Vec::None,
        link: azul::option::OptionString::None,
        concealed: false,
    });
}

/// "Copy link" ("Share link" on a phone): the meeting's link with its invite secret (the waiting
/// room's before it is entered) to the clipboard, or to the system's share sheet.
pub(crate) extern "C" fn on_copy_link(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let (link, share) = {
        let Some(mut s) = data.downcast_mut::<MeetState>() else {
            return Update::DoNothing;
        };
        let share = ui_frame::phone_now(s.form, s.window_width);
        let Some(room) = s.room.as_mut() else {
            return Update::DoNothing;
        };
        let link = match &room.waiting {
            Some(found) if room.link.is_empty() => found.share_link(),
            _ => room.link.clone(),
        };
        if link.is_empty() {
            return Update::DoNothing;
        }
        (link, share)
    };
    let out = crate::share::hand_out_link(&mut info, &link, share);
    if let Some(mut s) = data.downcast_mut::<MeetState>() {
        if let Some(room) = s.room.as_mut() {
            room.copied = false;
        }
        match out {
            crate::share::LinkOut::Copying => s.copying.asked(crate::share::CopiedText::Meeting),
            crate::share::LinkOut::Shared => {}
        }
    }
    Update::RefreshDom
}

/// The times `--starts-at` / `--ends-at` ask for (both or neither).
pub(crate) fn launch_times() -> Option<(String, String)> {
    setting("AZMEET_STARTS_AT").zip(setting("AZMEET_ENDS_AT"))
}

/// `--open <link>`: the room view of that room - one this device is in at once, another looked
/// up and joined.
pub(crate) fn open_link(data: &mut RefAny, info: &mut CallbackInfo, text: &str) -> Update {
    let known = match rooms::parse_room_link(text) {
        Some(RoomKey::Id(id)) => data
            .downcast_mut::<MeetState>()
            .map(|mut s| {
                let here = s.chats.contains_key(&id);
                if here {
                    open_room_view(&mut s, &id, true);
                    // its "Join call" enters as the link says
                    if let (Some(room), Some(link)) = (s.room.as_mut(), rooms::read_room_link(text)) {
                        room.keep_entry(&link);
                    }
                }
                here
            })
            .unwrap_or(false),
        _ => false,
    };
    if known {
        return Update::RefreshDom;
    }
    begin_join(data, info, text, false)
}

/// Whether the command line asks for a step of its own (`--open`, `--join`, `--autocreate`, a call or
/// a waiting room): such a start is the person's command, so the device's key is read for it.
pub(crate) fn autostart_asked() -> bool {
    setting(args::OPEN_VAR).is_some()
        || setting(args::JOIN_VAR).is_some()
        || setting_on("AZMEET_AUTOCREATE")
        || matches!(launch_args().screen, args::Screen::Call | args::Screen::Waiting)
}

/// What the command line asked to start with, once this device's identity is loaded (nothing is
/// joined or made before): `--open <link>`, `--join <link>` / `--autocreate` / `--screen call`
/// (a meeting without a click, past the waiting room unless `--waiting-room`; a chat room with
/// `--chat-room`), `--screen waiting` (a new meeting's waiting room, or a preview of one when no
/// meeting server answers). Once.
pub(crate) fn autostart(data: &mut RefAny, info: &mut CallbackInfo) -> Update {
    let due = data
        .downcast_mut::<MeetState>()
        .is_some_and(|mut s| s.identity.is_some() && std::mem::take(&mut s.autostart_due));
    if !due {
        return Update::DoNothing;
    }
    read_all_histories(data, info);
    // a link the system asked the app to open before the identity was here comes first
    let asked = data.downcast_mut::<MeetState>().and_then(|mut s| s.asked_link.take());
    if let Some(link) = asked {
        return crate::share::open_asked(data, info, link);
    }
    let asked = data.downcast_mut::<MeetState>().and_then(|mut s| s.asked_new.take());
    if let Some(AskedNew { straight_in, kind, times }) = asked {
        return begin_new_room(data, info, straight_in, kind, times);
    }
    let straight_in = !setting_on("AZMEET_WAITING_ROOM");
    if let Some(link) = setting(args::OPEN_VAR) {
        return open_link(data, info, &link);
    }
    if let Some(link) = setting(args::JOIN_VAR) {
        if let Some(mut s) = data.downcast_mut::<MeetState>() {
            if let Some(room) = s.room.as_mut() {
                room.join_text = link.clone();
            }
        }
        return begin_join(data, info, &link, straight_in);
    }
    // The service is being asked as this runs: a meeting it does not make in the end is made
    // here (`open_local_meeting`), so a service that is set is tried.
    let has_server = data
        .downcast_ref::<MeetState>()
        .is_some_and(|s| s.room.as_ref().is_some_and(|room| !room.worker.is_empty()));
    let kind = if setting_on("AZMEET_CHAT_ROOM") {
        chatroom::RoomKind::Chat
    } else {
        chatroom::RoomKind::Meeting
    };
    match launch_args().screen {
        args::Screen::Call => begin_new_room(data, info, straight_in, kind, launch_times()),
        args::Screen::Waiting if has_server => {
            begin_new_room(data, info, false, kind, launch_times())
        }
        args::Screen::Waiting => preview_waiting_room(data),
        _ if setting_on("AZMEET_AUTOCREATE") => {
            begin_new_room(data, info, straight_in, kind, launch_times())
        }
        _ => Update::DoNothing,
    }
}

/// `--screen waiting` with no meeting server answering (a screenshot of the waiting room): the
/// meeting made here ([`open_local_meeting`]).
pub(crate) fn preview_waiting_room(data: &mut RefAny) -> Update {
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let notice = match s.room.as_ref() {
        Some(room) if room.stage == Stage::Start => preview_notice(room),
        _ => return Update::DoNothing,
    };
    open_local_meeting(s, notice)
}

/// A meeting made here, when no meetings service answers (none is set, it is down, or it did
/// not answer the creation): its waiting room with a code and a link made up here and nobody
/// in it. The camera preview, the microphone's level, the sound check, the devices and the
/// settings all work in it; only what needs the service - letting others join, announcing,
/// the peers list - says that it is unreachable, and "Retry" asks it again. stdout:
/// `AZMEET_WAITING <link>`, as for a real one.
pub(crate) fn open_local_meeting(s: &mut MeetState, notice: Text) -> Update {
    let Some(room) = s.room.as_mut() else {
        return Update::DoNothing;
    };
    let code = gen_link();
    let found = RoomInfo {
        room: code.clone(),
        link: format!("{}{code}", rooms::APP_LINK_PREFIX),
        code,
        kind: chatroom::RoomKind::Meeting,
        starts_at: None,
        ends_at: None,
        invite_key: None,
        invite: None,
    };
    println!("AZMEET_WAITING {}", said::link(&found.link));
    eprintln!(
        "[azmeet] {}: meeting {} made here: no meetings service answers at {}",
        s.name, found.code, room.worker
    );
    room.stage = Stage::Waiting;
    room.busy = false;
    room.created = true;
    room.copied = false;
    room.minting = None;
    let meeting = found.room.clone();
    room.waiting = Some(found);
    room.close_waiting();
    room.preview = true;
    s.notice = notice;
    apply_join_defaults(s, &meeting);
    Update::RefreshDom
}

/// The waiting room of a meeting made here: "Retry" asks the meetings service again to make
/// the meeting for real; while it still does not answer, the meeting stays the one made here.
pub(crate) extern "C" fn on_preview_retry(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let kind = {
        let Some(mut guard) = data.downcast_mut::<MeetState>() else {
            return Update::DoNothing;
        };
        let Some(room) = guard.room.as_mut().filter(|room| room.preview) else {
            return Update::DoNothing;
        };
        room.stage = Stage::Start;
        room.preview = false;
        room.waiting = None;
        chatroom::RoomKind::Meeting
    };
    begin_new_room(&mut data, &mut info, false, kind, None)
}

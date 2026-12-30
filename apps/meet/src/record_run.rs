//! Recording a call: what the window, the call and the disk do with it. Who is in it stands in `record.rs`, the sound in `record_tape.rs`.
//!
//! The file is `meet/<room>/recording/<n>.wav` in the person's own data folder (a direct call has no room: `meet/_direct-calls/`), and
//! `<n>.json` beside it says when it began, who was in it from when to when, and how much of whom is missing. The page of the room says the
//! last of these, and so does the sound file itself. A recording whose program was killed gets both when the page lists it next
//! ([`end_cut_ones`]). AzMeet sends neither file to anybody.

use std::{
    path::{Path, PathBuf},
    time::{Duration as Span, SystemTime},
};

use azul::dialog::{ShareRequest, ShareStatus};

use super::*;
use crate::{
    call_ui::About,
    record::{decode, encode, Answer, Own, Stays, Word},
    record_tape::{add_note, finish, sound_ms, write, End, Tape},
};

/// The folder of the direct calls: no room has this name (a room's begins with a letter or a digit).
const DIRECT: &str = "_direct-calls";
/// How long a recording is silent from its beginning before the window says so, ms.
const SILENT_FOR_MS: u64 = 5_000;
/// How long a question stands before a yes counts, ms: a click that was meant for the one before it says nothing about this one.
const QUESTION_STANDS_MS: u64 = 500;
/// A recording without an end whose sound stood still for this long is written by nobody any more: its writer gives it a turn every 20 ms.
const STANDS_STILL: Span = Span::from_secs(10);
/// The longest name in the strip at the top.
const NAME_AT_MOST: usize = 40;

/// The recording that is being written, and the last one until the window has said how it ended.
#[derive(Debug)]
pub(crate) struct Writing {
    file: PathBuf,
    /// What stands in the file beside the sound; the writer puts it there at the start, after each second in which it changed, and at the
    /// end.
    about: Arc<Mutex<String>>,
    /// Who is not in it ([`note`]), once it has ended: the writer puts it into the sound file.
    note: Arc<Mutex<String>>,
    /// How it ended, when the writer is through.
    done: Arc<Mutex<Option<End>>>,
    /// What the window said last of it, and to how many it is not shown.
    told: (OwnState, usize),
}

/// This device's recording, as the window has it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum OwnState {
    /// There is none.
    #[default]
    Off,
    Runs,
    /// It runs, and nothing that can be heard came on it for the first seconds: nobody agreed and the microphone gives nothing.
    NothingHeard,
    /// It is over, and the file is being finished.
    Finishing,
}

impl OwnState {
    /// The words the strip adds.
    #[must_use]
    pub(crate) const fn key(self) -> Option<&'static str> {
        match self {
            Self::NothingHeard => Some("azmeet-record-nothing-heard"),
            Self::Off | Self::Runs | Self::Finishing => None,
        }
    }

    /// It takes sound: the menu stops it.
    #[must_use]
    pub(crate) const fn is_on(self) -> bool {
        matches!(self, Self::Runs | Self::NothingHeard)
    }
}

/// How this device's recording is now.
fn own_state(s: &MeetState) -> OwnState {
    if s.recordings.own().is_none() {
        return if s.writing.is_some() { OwnState::Finishing } else { OwnState::Off };
    }
    let playout = s.playout.as_ref().map(|playout| lock(playout));
    match playout.as_ref().and_then(|playout| playout.tape.as_ref()) {
        Some(tape) if !tape.has_sound() && tape.at_ms() >= SILENT_FOR_MS => OwnState::NothingHeard,
        Some(_) | None => OwnState::Runs,
    }
}

/// The words that a connection did not take: they are said again, the last one of each subject.
#[derive(Debug, Default)]
pub(crate) struct Unsaid(Vec<(u64, Word)>);

impl Unsaid {
    fn keep(&mut self, handle: u64, word: Word) {
        let subject = |word: Word| match word {
            Word::Started(_) | Word::Ended(_) => 0,
            Word::Yes(_) | Word::No(_) => 1,
            Word::In(_) | Word::Out(..) => 2,
            Word::Seen(_) => 3,
        };
        self.0.retain(|(to, before)| *to != handle || subject(*before) != subject(word));
        self.0.push((handle, word));
    }
}

/// Says `word` to the peer behind `handle`, now or as soon as the connection takes it.
fn say(s: &mut MeetState, handle: u64, word: Word) {
    if s.unsaid.0.iter().any(|(to, _)| *to == handle) || !call_audio::takes_message(s, handle, &encode(word)) {
        s.unsaid.keep(handle, word);
    }
}

fn say_to_all(s: &mut MeetState, word: Word) {
    for handle in all_peers(s) {
        say(s, handle, word);
    }
}

/// What waited for a connection, in its order; what a connection does not take now waits on, with everything behind it.
fn say_again(s: &mut MeetState) {
    let mut full = Vec::new();
    for (handle, word) in std::mem::take(&mut s.unsaid.0) {
        if !s.remotes.iter().any(|r| r.handle == handle) {
            continue;
        }
        if full.contains(&handle) || !call_audio::takes_message(s, handle, &encode(word)) {
            full.push(handle);
            s.unsaid.0.push((handle, word));
        }
    }
}

/// A recording that lies on the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Kept {
    pub path: PathBuf,
    /// Its day and time, or its number where the file beside it does not say.
    pub title: String,
    /// Who is not in it, in words ([`note`]); empty when everybody is. Without the file beside it nobody knows, and it says so.
    pub note: String,
    /// The person pressed "Delete" and is asked whether it is to go.
    pub to_delete: bool,
}

/// The recordings of the room whose page was opened last, or of the direct calls.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Shelf {
    /// `None` when they are to be read again.
    room: Option<String>,
    kept: Vec<Kept>,
    /// The one that is asked about.
    to_delete: Option<PathBuf>,
}

impl Shelf {
    /// The recordings of `room`; none while another one's are here.
    #[must_use]
    pub(crate) fn of(&self, room: &str) -> Vec<Kept> {
        if self.room.as_deref() != Some(room) {
            return Vec::new();
        }
        self.kept.iter().map(|kept| Kept { to_delete: self.to_delete.as_ref() == Some(&kept.path), ..kept.clone() }).collect()
    }

    /// The recordings of the direct calls.
    #[must_use]
    pub(crate) fn of_direct_calls(&self) -> Vec<Kept> {
        self.of(DIRECT)
    }
}

/// The folder of a room's recordings, beside its chat; none in a run without files.
fn folder(room: &str) -> Option<PathBuf> {
    let key = store::meeting_folder(room)?;
    Some(azul_appkit::data::local_path(data_tree::files_root()?, &key).join("recording"))
}

/// The number of the next recording in `dir`: above every file that is there, also one whose other half is gone.
fn next_number(dir: &std::path::Path) -> u32 {
    let numbers = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|entry| entry.file_name().to_str()?.split('.').next()?.parse().ok());
    numbers.max().map_or(1, |highest: u32| highest.saturating_add(1))
}

/// The recordings in `dir`, the newest first.
#[must_use]
pub(crate) fn kept_in(dir: &std::path::Path) -> Vec<Kept> {
    let mut found: Vec<(u32, Kept)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let number: u32 = path.file_name()?.to_str()?.strip_suffix(".wav")?.parse().ok()?;
            let about = std::fs::read_to_string(path.with_extension("json")).ok().and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
            let note = about.as_ref().map_or_else(|| t("azmeet-record-note-unknown"), note);
            let begun = about.and_then(|about| about["started_unix_ms"].as_u64()).and_then(|ms| i64::try_from(ms).ok());
            let begun = begun.and_then(chrono::DateTime::from_timestamp_millis).map(|at| at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string());
            Some((number, Kept { path, title: begun.unwrap_or_else(|| number.to_string()), note, to_delete: false }))
        })
        .collect();
    found.sort_by_key(|(number, _)| std::cmp::Reverse(*number));
    found.into_iter().map(|(_, kept)| kept).collect()
}

/// Ends the recordings in `dir` whose program was killed: the sound file gets its length and its note, the file beside it the end and
/// how long the last voices were in it. `running` is the one that this program writes.
fn end_cut_ones(dir: &Path, running: Option<&Path>, now: SystemTime) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let sound = entry.path();
        if sound.extension().is_none_or(|kind| kind != "wav") || running == Some(sound.as_path()) {
            continue;
        }
        if let Err(e) = end_if_cut(&sound, now) {
            eprintln!("[azmeet] {}: the end of the recording is not written: {e}", sound.display());
        }
    }
}

fn end_if_cut(sound: &Path, now: SystemTime) -> std::io::Result<()> {
    let text = match std::fs::read_to_string(sound.with_extension("json")) {
        Ok(text) => text,
        // drop: without the file beside it nothing is known of the recording, and the page says so
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let mut about: serde_json::Value = serde_json::from_str(&text)?;
    if about["format"] != 1 || !about["ended_unix_ms"].is_null() {
        return Ok(());
    }
    // drop: a time in the future is one that another computer's clock wrote just now, so the file counts as new
    let stood = now.duration_since(std::fs::metadata(sound)?.modified()?).unwrap_or_default();
    if stood < STANDS_STILL {
        return Ok(());
    }
    let length = finish(sound, &note(&about))?;
    for voice in about["voices"].as_array_mut().into_iter().flatten() {
        for span in voice.get_mut("in").and_then(serde_json::Value::as_array_mut).into_iter().flatten() {
            if let Some(end) = span.get_mut(1).filter(|end| end.is_null()) {
                *end = length.into();
            }
        }
    }
    about["ended_unix_ms"] = about["started_unix_ms"].as_u64().unwrap_or(0).saturating_add(length).into();
    write_beside(sound, &Mutex::new(as_text(&about)), &mut String::new())
}

/// Reads the recordings when another room's page, or the page of the direct calls, was opened. True when the window changes.
pub(crate) fn look(s: &mut MeetState) -> bool {
    let shown = if ui_screen(s) == ui::UiScreen::Direct { Some(String::from(DIRECT)) } else { s.open_room.clone() };
    if s.shelf.room == shown {
        return false;
    }
    let dir = shown.as_deref().and_then(folder);
    if let Some(dir) = dir.as_deref() {
        end_cut_ones(dir, s.writing.as_ref().map(|writing| writing.file.as_path()), SystemTime::now());
    }
    let mut kept = dir.map(|dir| kept_in(&dir)).unwrap_or_default();
    // the one that is being written is listed when it is finished
    kept.retain(|kept| s.writing.as_ref().is_none_or(|writing| writing.file != kept.path));
    let changed = kept != s.shelf.kept || s.shelf.to_delete.is_some();
    s.shelf = Shelf { room: shown, kept, to_delete: None };
    changed
}

/// "Open" beside a recording: the system's player. A phone opens no file of another app by its path: there it is handed over.
pub(crate) extern "C" fn on_open(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, path)) = data.downcast_ref::<About<PathBuf>>().map(|a| (a.app.clone(), a.what.clone())) else {
        return Update::DoNothing;
    };
    if ui_frame::touch_platform() && info.can_share() {
        let request = ShareRequest::file(AzString::from(path.display().to_string())).with_open_with(true);
        if matches!(info.share(request), ShareStatus::Shown) {
            return Update::DoNothing;
        }
    }
    if azul_appkit::files::open_file(&path).is_ok() {
        return Update::DoNothing;
    }
    if let Some(mut s) = app.downcast_mut::<MeetState>() {
        s.notice = Phrase::new("azmeet-record-saved").arg("path", path.display().to_string()).into();
    }
    Update::RefreshDom
}

/// The window and the path behind a button of the shelf.
fn on_shelf(mut data: RefAny, change: impl FnOnce(&mut MeetState, PathBuf)) -> Update {
    let Some((mut app, path)) = data.downcast_ref::<About<PathBuf>>().map(|a| (a.app.clone(), a.what.clone())) else {
        return Update::DoNothing;
    };
    if let Some(mut s) = app.downcast_mut::<MeetState>() {
        change(&mut s, path);
    }
    Update::RefreshDom
}

/// "Delete" beside a recording: it asks.
pub(crate) extern "C" fn on_delete(data: RefAny, _info: CallbackInfo) -> Update {
    on_shelf(data, |s, path| s.shelf.to_delete = Some(path))
}

/// "Cancel" under that question.
pub(crate) extern "C" fn on_delete_no(data: RefAny, _info: CallbackInfo) -> Update {
    on_shelf(data, |s, _| s.shelf.to_delete = None)
}

/// "Delete" under it.
pub(crate) extern "C" fn on_delete_now(data: RefAny, _info: CallbackInfo) -> Update {
    on_shelf(data, |s, path| {
        s.shelf = Shelf::default();
        if let Err(e) = delete(&path) {
            s.notice = Phrase::new("azmeet-record-not-deleted").arg("why", e.to_string()).into();
        }
    })
}

/// Deletes the sound at `path` and the file beside it. The sound goes first: when the disk refuses it, the recording is still whole.
fn delete(path: &std::path::Path) -> std::io::Result<()> {
    for file in [path.to_path_buf(), path.with_extension("json")] {
        match std::fs::remove_file(&file) {
            Ok(()) => {}
            // drop: it is gone already, which was asked for
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// What the window shows of recordings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct View {
    /// This device's own.
    pub own: OwnState,
    /// Somebody records.
    pub runs: bool,
    /// Who records, for the red mark.
    pub mark: Vec<String>,
    /// While this device records: who is not in it (they said no, or nothing yet). Empty otherwise.
    pub missing: Vec<String>,
    /// While this device records: whose window has not said that it shows the mark. Empty otherwise.
    pub unaware: Vec<String>,
    /// Whose question is still open, the oldest first: key and name.
    pub asks: Vec<(u64, String)>,
    /// In whose recordings this person's voice is, and their keys. Empty: in none.
    pub inside: Vec<String>,
    pub inside_of: Vec<u64>,
    /// Who was told to leave the voice out and has not said yet that it is. Empty: nobody.
    pub leaving: Vec<String>,
    /// The voice is out of a recording that has what was said before.
    pub keeps_some: bool,
}

/// A participant as the strip names them: never nothing, and never so long that it pushes the rest away.
fn shown_name(name: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        return t(UNKNOWN_NAME);
    }
    let short: String = name.chars().take(NAME_AT_MOST).collect();
    if short.len() < name.len() { format!("{short}\u{2026}") } else { short }
}

#[must_use]
pub(crate) fn view(s: &MeetState) -> View {
    let own = s.recordings.own();
    let mut who: Vec<String> = own.iter().map(|_| t("azmeet-transcribe-you")).collect();
    let (mut asks, mut inside, mut inside_of, mut leaving) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut theirs: Vec<_> = s.recordings.theirs().collect();
    theirs.sort_by_key(|(_, theirs)| theirs.turn);
    let keeps_some = theirs.iter().any(|(_, theirs)| theirs.keeps_some());
    for (key, theirs) in theirs {
        let name = shown_name(&name_of(s, key));
        who.push(name.clone());
        match theirs.answer {
            Answer::NotYet => asks.push((key, name)),
            Answer::Yes => {
                inside.push(name);
                inside_of.push(key);
            }
            Answer::No if theirs.is_leaving() => leaving.push(name),
            Answer::No => {}
        }
    }
    let missing = own.iter().flat_map(|own| own.people.values()).filter(|said| said.here && !said.is_in()).map(|said| shown_name(&said.name)).collect();
    let unaware = s.recordings.unaware(sound_at(s)).map(|said| shown_name(&said.name)).collect();
    View {
        own: own_state(s),
        runs: !who.is_empty(),
        mark: who,
        missing,
        unaware,
        asks,
        inside,
        inside_of,
        leaving,
        keeps_some,
    }
}

/// The question the window shows, and since when.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Question {
    /// Whose recording, and its number.
    of: Option<(u64, u32)>,
    since_ms: u64,
}

impl Question {
    /// `first` is the question that is asked at `now_ms`.
    fn look(&mut self, first: Option<(u64, u32)>, now_ms: u64) {
        if self.of != first {
            *self = Question { of: first, since_ms: now_ms };
        }
    }

    /// A yes that is pressed at `now_ms` was meant for `asked`, a recording's person and number.
    fn is_meant(&self, asked: (u64, u32), now_ms: u64) -> bool {
        self.of == Some(asked) && now_ms >= self.since_ms.saturating_add(QUESTION_STANDS_MS)
    }
}

/// The question that is asked now: the oldest one without an answer.
fn first_question(s: &MeetState) -> Option<(u64, u32)> {
    let open = s.recordings.theirs().filter(|(_, theirs)| theirs.answer == Answer::NotYet);
    open.min_by_key(|(_, theirs)| theirs.turn).map(|(key, theirs)| (key, theirs.number))
}

/// Who records, besides this device, for the system's notice: the person, the number of the recording and the name.
pub(crate) fn recorders(s: &MeetState) -> Vec<(u64, u32, String)> {
    s.recordings.theirs().map(|(key, theirs)| (key, theirs.number, shown_name(&name_of(s, key)))).collect()
}

/// "Record this call" and "Stop recording".
pub(crate) extern "C" fn on_toggle(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    s.call.popup = None;
    if s.recordings.own().is_some() {
        stop(s);
    } else if let Err(why) = start(s) {
        s.notice = why;
    }
    Update::RefreshDom
}

/// Begins: a new file, everybody told and asked.
fn start(s: &mut MeetState) -> Result<(), Text> {
    if s.writing.is_some() {
        return Err(Text::key("azmeet-record-finishing"));
    }
    let direct = s.room.as_ref().is_some_and(|room| room.direct);
    let room = if direct { String::from(DIRECT) } else { data_tree::meeting_name(s) };
    let Some(dir) = folder(&room) else {
        return Err(Text::key("azmeet-record-no-files"));
    };
    let failed = |e: std::io::Error| Text::from(Phrase::new("azmeet-record-failed").arg("why", e.to_string()));
    std::fs::create_dir_all(&dir).map_err(failed)?;
    let file = dir.join(format!("{}.wav", next_number(&dir)));
    let (tape, turns) = Tape::new();
    let now = wall_ms();
    let people: Vec<(u64, String)> = s.remotes.iter().map(|r| (r.key, name_of(s, r.key))).collect();
    let Some(word) = s.recordings.start(now as u32, now, people) else {
        return Ok(());
    };
    s.writing = Some(Writing { file: file.clone(), about: Arc::default(), note: Arc::default(), done: Arc::default(), told: (OwnState::Runs, 0) });
    say_about(s);
    let Some((about, note, done)) = s.writing.as_ref().map(|writing| (writing.about.clone(), writing.note.clone(), writing.done.clone())) else {
        return Ok(());
    };
    let writer = std::thread::Builder::new().name(String::from("azmeet_recording")).spawn(move || {
        let mut there = String::new();
        let first = write_beside(&file, &about, &mut there);
        let end = first.and_then(|()| {
            // (a second that cannot be put beside the sound is in the text of the next one)
            let end = write(&file, &turns, &mut || drop(write_beside(&file, &about, &mut there)))?;
            write_beside(&file, &about, &mut there)?;
            // (one that ended by itself has no note yet: `pump` puts it there)
            if end == End::Stopped {
                write_note(&file, &note);
            }
            Ok(end)
        });
        *lock(&done) = Some(end.unwrap_or_else(End::from));
    });
    if let Err(e) = writer {
        s.writing = None;
        drop(s.recordings.stop(0));
        return Err(failed(e));
    }
    let play = s.play_audio;
    let speaker = s.speaker_name.clone();
    lock(s.playout.get_or_insert_with(|| start_playout(play, speaker))).tape = Some(tape);
    say_to_all(s, word);
    eprintln!("[azmeet] {}: records this call", s.name);
    Ok(())
}

/// The sound of a recording that ended by itself is `length` ms long: nobody is in it after that. What still waited for the writer then was
/// counted already, up to 5 s.
fn cut_at(writing: &Writing, length: u64) {
    let mut beside = lock(&writing.about);
    let Ok(mut about) = serde_json::from_str::<serde_json::Value>(&beside) else {
        // (there is none yet: the recording ended before its first second)
        return;
    };
    for voice in about["voices"].as_array_mut().into_iter().flatten() {
        let Some(spans) = voice.get_mut("in").and_then(serde_json::Value::as_array_mut) else { continue };
        spans.retain(|span| span[0].as_u64().is_some_and(|from| from < length));
        for end in spans.iter_mut().filter_map(|span| span.get_mut(1)) {
            if end.as_u64().is_none_or(|to| to > length) {
                *end = length.into();
            }
        }
    }
    *lock(&writing.note) = note(&about);
    *beside = as_text(&about);
}

/// Puts the text beside the sound when it is another than what is `there`: whole or not at all.
fn write_beside(sound: &std::path::Path, about: &Mutex<String>, there: &mut String) -> std::io::Result<()> {
    let text = lock(about).clone();
    if text != *there {
        let part = sound.with_extension("json.part");
        std::fs::write(&part, &text)?;
        std::fs::rename(&part, sound.with_extension("json"))?;
        *there = text;
    }
    Ok(())
}

/// Puts the note into the sound file, when there is one. Without a place for it on the disk it stands in the file beside the sound only.
fn write_note(sound: &std::path::Path, note: &Mutex<String>) {
    let note = lock(note).clone();
    if note.is_empty() {
        return;
    }
    if let Err(e) = add_note(sound, &note) {
        eprintln!("[azmeet] {}: no note in the file: {e}", sound.display());
    }
}

/// Where the sound of this device's recording is, ms.
fn sound_at(s: &MeetState) -> u64 {
    s.playout.as_ref().and_then(|playout| lock(playout).tape.as_ref().map(Tape::at_ms)).unwrap_or(0)
}

/// Ends the recording of this device: the writer finishes the file, everybody hears that it is over.
pub(crate) fn stop(s: &mut MeetState) {
    let at = sound_at(s);
    let Some((own, word)) = s.recordings.stop(at) else {
        return;
    };
    let tape = s.playout.as_ref().and_then(|playout| lock(playout).tape.take());
    if let Some(writing) = s.writing.as_ref() {
        let about = about(&s.name, &own, Some(wall_ms()), tape.as_ref());
        *lock(&writing.note) = note(&about);
        *lock(&writing.about) = as_text(&about);
    }
    // the writer's end of the tape: it writes what waits, and the text beside the sound
    drop(tape);
    say_to_all(s, word);
}

/// The file beside the sound. Times of the voices are ms of the sound; `lost_ms` of it are silence because the computer was too slow, and
/// `left_out_ms` because somebody spoke who did not agree. `in` is empty for those who were never recorded. `missing_ms` is how long
/// somebody spoke and was not recorded: before their yes and in the moment after it, after a no, or all the time.
fn about(me: &str, own: &Own, ended: Option<u64>, tape: Option<&Tape>) -> serde_json::Value {
    let voices: Vec<_> = own
        .people
        .iter()
        .map(|(key, said)| {
            let spans: Vec<_> = said.spans.iter().map(|(from, to)| serde_json::json!([from, to])).collect();
            serde_json::json!({ "name": said.name, "in": spans, "missing_ms": tape.map_or(0, |tape| tape.unheard_ms(*key)) })
        })
        .collect();
    serde_json::json!({
        "format": 1, "by": me, "started_unix_ms": own.started_unix_ms, "ended_unix_ms": ended, "voices": voices,
        "lost_ms": tape.map_or(0, Tape::lost_ms), "left_out_ms": tape.map_or(0, Tape::left_out_ms),
    })
}

fn as_text(about: &serde_json::Value) -> String {
    format!("{about:#}\n")
}

/// Who is not in a recording, how many seconds are missing of those who are, and how much is silent: from what stands beside the sound, in
/// the language of the window. Empty when nothing is missing.
fn note(about: &serde_json::Value) -> String {
    let seconds = |ms: &serde_json::Value| ms.as_u64().unwrap_or(0).div_ceil(1_000);
    let (mut nowhere, mut said) = (Vec::new(), Vec::new());
    for voice in about["voices"].as_array().into_iter().flatten() {
        let name = shown_name(voice["name"].as_str().unwrap_or_default());
        let recorded = voice["in"].as_array().is_some_and(|spans| !spans.is_empty());
        match (recorded, seconds(&voice["missing_ms"])) {
            (true, 0) => {}
            (false, 0) => nowhere.push(name),
            (true, missing) => said.push(t_args("azmeet-record-note-part", &[("name", Arg::from(name)), ("seconds", Arg::from(missing))])),
            (false, spoke) => nowhere.push(t_args("azmeet-record-note-spoke", &[("name", Arg::from(name)), ("seconds", Arg::from(spoke))])),
        }
    }
    if !nowhere.is_empty() {
        said.insert(0, t_args("azmeet-record-note-missing", &[("names", Arg::from(azul_appkit::l10n::and_list(nowhere)))]));
    }
    // (a single turn that was lost is nothing anybody hears)
    let lost = (about["lost_ms"].as_u64().unwrap_or(0) + 500) / 1_000;
    for (key, silent) in [("azmeet-record-note-others", seconds(&about["left_out_ms"])), ("azmeet-record-note-lost", lost)] {
        if silent > 0 {
            said.push(t_args(key, &[("seconds", Arg::from(silent))]));
        }
    }
    said.join(" ")
}

/// Keeps the text for the file beside the sound up to date, for a recording that ends by a fault, and tells the tape whose voices go on it.
/// Nothing while this device does not record.
fn say_about(s: &mut MeetState) {
    let Some(own) = s.recordings.own() else { return };
    let mut playout = s.playout.as_ref().map(|playout| lock(playout));
    let tape = playout.as_mut().and_then(|playout| playout.tape.as_mut());
    if let Some(writing) = s.writing.as_ref() {
        *lock(&writing.about) = as_text(&about(&s.name, own, None, tape.as_deref()));
    }
    if let Some(tape) = tape {
        tape.set_voices(&s.recordings.voices(), s.recordings.left_out());
    }
}

/// A message of the peer with key `key`, when it is about a recording: whether the window changes.
pub(crate) fn on_message(s: &mut MeetState, key: u64, bytes: &[u8]) -> Option<bool> {
    let word = decode(bytes)?;
    let at = sound_at(s);
    let changed = s.recordings.heard(key, word, at);
    if changed {
        let (first, now) = (first_question(s), now_ms(s));
        s.question.look(first, now);
        say_about(s);
        eprintln!("[azmeet] {}: {} says {word:?}", s.name, name_of(s, key));
    }
    if let (Word::Started(number), Some(handle)) = (word, handle_of(s, key)) {
        say(s, handle, Word::Seen(number));
    }
    // An answer is answered, also one that changes nothing: the window over there says "recorded" until it hears this.
    if matches!(word, Word::Yes(_) | Word::No(_)) {
        if let (Some(word), Some(handle)) = (s.recordings.reply(key), handle_of(s, key)) {
            say(s, handle, word);
        }
    }
    Some(changed)
}

/// A peer is in the call: it hears of a recording that runs, and is asked.
pub(crate) fn connected(s: &mut MeetState, handle: u64, key: u64) {
    let name = name_of(s, key);
    let at = sound_at(s);
    if let Some(word) = s.recordings.connected(key, &name, at) {
        say(s, handle, word);
        // back after a gap: their window asks anew, and says what is in the file already
        if let Some(word @ Word::Out(_, Stays::WhatWasSaid)) = s.recordings.reply(key) {
            say(s, handle, word);
        }
        say_about(s);
    }
}

/// A peer is gone.
pub(crate) fn left(s: &mut MeetState, key: u64) {
    let at = sound_at(s);
    s.recordings.left(key, at);
    say_about(s);
}

/// The person here is out of the call: their recording ends, and the others' are no longer theirs to know.
pub(crate) fn leave(s: &mut MeetState) {
    stop(s);
    s.recordings.forget_theirs();
}

/// This device's own microphone, while it records.
pub(crate) fn tap_mine(s: &MeetState, sample_rate: u32, channels: u16, samples: &[f32]) {
    if s.recordings.own().is_none() {
        return;
    }
    if let Some(tape) = s.playout.as_ref().map(|playout| lock(playout)).as_mut().and_then(|playout| playout.tape.as_mut()) {
        tape.push_mine(sample_rate, &audio::mix_to_mono(channels, samples));
    }
}

/// What waits is said, and the window says how a recording ended; one that ended by itself (a full disk) is over for everybody. True when the
/// window changes.
pub(crate) fn pump(s: &mut MeetState) -> bool {
    say_again(s);
    // the seconds in it grow without a word of anybody
    say_about(s);
    let looked = look(s);
    let first = first_question(s);
    let now = now_ms(s);
    s.question.look(first, now);
    let Some(end) = s.writing.as_ref().and_then(|writing| lock(&writing.done).take()) else {
        let now = (own_state(s), s.recordings.unaware(sound_at(s)).count());
        let changed = s.writing.as_mut().is_some_and(|writing| std::mem::replace(&mut writing.told, now) != now);
        return looked || changed;
    };
    // the page of the room lists it
    s.shelf.room = None;
    let runs = s.recordings.own().is_some();
    if runs {
        stop(s);
    }
    if runs || end != End::Stopped {
        // it ended by itself: who was in it until then is put beside it from here
        if let Some(writing) = s.writing.as_ref() {
            match sound_ms(&writing.file) {
                Ok(length) => cut_at(writing, length),
                Err(e) => eprintln!("[azmeet] {}: {}: how long is it: {e}", s.name, writing.file.display()),
            }
            if let Err(e) = write_beside(&writing.file, &writing.about, &mut String::new()) {
                eprintln!("[azmeet] {}: {}: {e}", s.name, writing.file.display());
            }
            write_note(&writing.file, &writing.note);
        }
    }
    let path = s.writing.take().map(|writing| writing.file.display().to_string()).unwrap_or_default();
    s.notice = match end {
        End::Stopped => Phrase::new("azmeet-record-saved").arg("path", path).into(),
        End::FileFull => Phrase::new("azmeet-record-full").arg("path", path).into(),
        End::DiskFull => Phrase::new("azmeet-record-disk-full").arg("path", path).into(),
        End::NotAllowed => Phrase::new("azmeet-record-not-allowed").arg("path", path).into(),
        End::Failed(why) => Phrase::new("azmeet-record-failed").arg("why", why).into(),
    };
    true
}

/// The answer to `About::what`, the keys of the people who record.
fn answer(mut data: RefAny, answer: Answer) -> Update {
    let Some((mut app, keys)) = data.downcast_ref::<About<Vec<u64>>>().map(|a| (a.app.clone(), a.what.clone())) else {
        return Update::DoNothing;
    };
    let Some(mut s) = app.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    for key in keys {
        let asked = s.recordings.theirs().find(|(of, _)| *of == key).map(|(_, theirs)| (key, theirs.number));
        if answer == Answer::Yes && !asked.is_some_and(|asked| s.question.is_meant(asked, now_ms(&s))) {
            continue;
        }
        if let (Some(word), Some(handle)) = (s.recordings.answer(key, answer), handle_of(&s, key)) {
            say(&mut s, handle, word);
        }
    }
    Update::RefreshDom
}

/// "Record my voice".
pub(crate) extern "C" fn on_yes(data: RefAny, _info: CallbackInfo) -> Update {
    answer(data, Answer::Yes)
}

/// "Not my voice", and later "Stop recording me".
pub(crate) extern "C" fn on_no(data: RefAny, _info: CallbackInfo) -> Update {
    answer(data, Answer::No)
}

/// Whether bytes of a connection that is not confirmed yet are worth keeping until it is: that a recording runs, what is in it of the
/// person here from before, and that it is over.
#[must_use]
pub(crate) fn is_about_recording(bytes: &[u8]) -> bool {
    matches!(decode(bytes), Some(Word::Started(_) | Word::Out(..) | Word::Ended(_)))
}

#[cfg(test)]
#[path = "record_run_test.rs"]
mod record_run_test;

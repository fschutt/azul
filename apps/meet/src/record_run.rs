//! Recording a call: what the window, the call and the disk do with it. Who is in it stands in `record.rs`, the sound in `record_tape.rs`.
//!
//! The file is `meet/<room>/recording/<n>.wav` in the person's own data folder, and `<n>.json` beside it says when it began, how long it is
//! and who was in it from when to when. Nothing of it leaves this computer.

use std::path::PathBuf;

use super::*;
use crate::{
    call_ui::About,
    record::{decode, encode, Own, Word},
    record_tape::{write, Tape},
};

/// The recording that is being written, and the last one until the window has said how it ended.
#[derive(Debug)]
pub(crate) struct Writing {
    file: PathBuf,
    /// What stands in the file beside the sound; the writer reads it when the sound is over.
    about: Arc<Mutex<String>>,
    /// The length in ms, or why it ended.
    done: Arc<Mutex<Option<Result<u64, String>>>>,
}

/// A recording that lies on the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Kept {
    pub path: PathBuf,
    /// Its day and time, or its number where the file beside it does not say.
    pub title: String,
}

/// The recordings of the room whose page was opened last.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Shelf {
    room: Option<String>,
    pub kept: Vec<Kept>,
}

/// The folder of a room's recordings; none in a run without files.
fn folder(room: &str) -> Option<PathBuf> {
    let root = data_tree::files_root().filter(|_| store::chat_key(room).is_some())?;
    Some(azul_appkit::data::local_path(root, store::APP_FOLDER).join(room).join("recording"))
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
            let begun = about.and_then(|about| about["started_unix_ms"].as_u64()).and_then(|ms| i64::try_from(ms).ok());
            let begun = begun.and_then(chrono::DateTime::from_timestamp_millis).map(|at| at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string());
            Some((number, Kept { path, title: begun.unwrap_or_else(|| number.to_string()) }))
        })
        .collect();
    found.sort_by_key(|(number, _)| std::cmp::Reverse(*number));
    found.into_iter().map(|(_, kept)| kept).collect()
}

/// Reads the recordings when another room's page was opened. True when the window changes.
pub(crate) fn look(s: &mut MeetState) -> bool {
    if s.shelf.room == s.open_room {
        return false;
    }
    let kept = s.open_room.as_deref().and_then(folder).map(|dir| kept_in(&dir)).unwrap_or_default();
    let changed = kept != s.shelf.kept;
    s.shelf = Shelf { room: s.open_room.clone(), kept };
    changed
}

/// "Open" beside a recording: the system's player.
pub(crate) extern "C" fn on_open(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, path)) = data.downcast_ref::<About<PathBuf>>().map(|a| (a.app.clone(), a.what.clone())) else {
        return Update::DoNothing;
    };
    let link = azul_appkit::files::file_url(&path);
    if azul::url::Url::parse(link.as_str()).into_result().is_ok_and(|url| url.open()) {
        return Update::DoNothing;
    }
    if let Some(mut s) = app.downcast_mut::<MeetState>() {
        s.notice = Phrase::new("azmeet-record-saved").arg("path", path.display().to_string()).into();
    }
    Update::RefreshDom
}

/// What the window shows of recordings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct View {
    /// This device records.
    pub on: bool,
    /// Who records, in words, for the red mark; empty: nobody.
    pub mark: String,
    /// While this device records: who is not in it (they said no, or nothing yet). Empty otherwise.
    pub missing: String,
    /// Whose question is still open: key and name.
    pub asks: Vec<(u64, String)>,
    /// In whose recording this person's voice is.
    pub inside: Vec<(u64, String)>,
}

#[must_use]
pub(crate) fn view(s: &MeetState) -> View {
    if ui_screen(s) != ui::UiScreen::Call {
        return View::default();
    }
    let own = s.recordings.own();
    let mut who: Vec<String> = own.iter().map(|_| t("azmeet-transcribe-you")).collect();
    let (mut asks, mut inside) = (Vec::new(), Vec::new());
    for (key, theirs) in s.recordings.theirs() {
        let name = name_of(s, key);
        who.push(name.clone());
        match theirs.answer {
            None => asks.push((key, name)),
            Some(true) => inside.push((key, name)),
            Some(false) => {}
        }
    }
    let list = |names: Vec<String>| if names.is_empty() { String::new() } else { azul_appkit::l10n::and_list(names) };
    let missing = own.iter().flat_map(|own| own.people.values()).filter(|said| said.here && !said.is_in()).map(|said| said.name.clone()).collect();
    View { on: own.is_some(), mark: list(who), missing: list(missing), asks, inside }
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
    let meeting = data_tree::meeting_name(s);
    // (a room's name that is no folder's name has no files either)
    let Some(dir) = folder(&meeting) else {
        return Err(Text::key("azmeet-record-no-files"));
    };
    if s.writing.is_some() {
        // the file of the one before is being finished
        return Ok(());
    }
    let failed = |e: std::io::Error| Text::from(Phrase::new("azmeet-record-failed").arg("why", e.to_string()));
    std::fs::create_dir_all(&dir).map_err(failed)?;
    let file = (1..10_000).map(|n| dir.join(format!("{n}.wav"))).find(|file| !file.exists()).ok_or_else(|| Text::key("azmeet-record-no-files"))?;
    let (tape, turns) = Tape::new();
    let writing = Writing { file: file.clone(), about: Arc::default(), done: Arc::default() };
    let (about, done) = (writing.about.clone(), writing.done.clone());
    std::thread::Builder::new()
        .name(String::from("azmeet_recording"))
        .spawn(move || {
            let result = write(&file, &turns).map_err(|e| e.to_string());
            let text = lock(&about).clone();
            let result = result.and_then(|ms| std::fs::write(file.with_extension("json"), text).map(|()| ms).map_err(|e| e.to_string()));
            *lock(&done) = Some(result);
        })
        .map_err(failed)?;
    let now = wall_ms();
    let people: Vec<(u64, String)> = s.remotes.iter().map(|r| (r.key, name_of(s, r.key))).collect();
    let Some(word) = s.recordings.start(now as u32, now, people) else {
        return Ok(());
    };
    let play = s.play_audio;
    lock(s.playout.get_or_insert_with(|| start_playout(play))).tape = Some(tape);
    s.writing = Some(writing);
    say_about(s);
    send_message_to(s, &all_peers(s), &encode(word));
    eprintln!("[azmeet] {}: records this call", s.name);
    Ok(())
}

/// Ends the recording of this device: the writer finishes the file, everybody hears that it is over.
pub(crate) fn stop(s: &mut MeetState) {
    let Some((own, word)) = s.recordings.stop(wall_ms()) else {
        return;
    };
    let tape = s.playout.as_ref().and_then(|playout| lock(playout).tape.take());
    if let Some(writing) = s.writing.as_ref() {
        *lock(&writing.about) = about_text(&s.name, &own, Some(wall_ms()), tape.as_ref().map_or(0, Tape::lost));
    }
    // the writer's end of the tape: it writes what waits, and the file beside the sound
    drop(tape);
    send_message_to(s, &all_peers(s), &encode(word));
}

/// The file beside the sound. Times of the voices are ms from the beginning.
fn about_text(me: &str, own: &Own, ended: Option<u64>, lost: u64) -> String {
    let voices: Vec<_> = own
        .people
        .values()
        .map(|said| serde_json::json!({ "name": said.name, "in": said.spans.iter().map(|(from, to)| serde_json::json!([from, to])).collect::<Vec<_>>() }))
        .collect();
    let text = serde_json::json!({
        "format": 1, "by": me, "started_unix_ms": own.started_unix_ms, "ended_unix_ms": ended, "voices": voices, "lost_ms": lost * 20,
    });
    format!("{text:#}\n")
}

/// Keeps the text for the file beside the sound up to date, for a recording that ends by a fault, and tells the tape whose voices go on it.
fn say_about(s: &mut MeetState) {
    let Some(own) = s.recordings.own() else { return };
    if let Some(writing) = s.writing.as_ref() {
        *lock(&writing.about) = about_text(&s.name, own, None, 0);
    }
    let voices = s.recordings.voices();
    if let Some(playout) = s.playout.as_ref() {
        if let Some(tape) = lock(playout).tape.as_mut() {
            tape.set_voices(voices);
        }
    }
}

/// A message of the peer with key `key`, when it is about a recording: whether the window changes.
pub(crate) fn on_message(s: &mut MeetState, key: u64, bytes: &[u8]) -> Option<bool> {
    let word = decode(bytes)?;
    let changed = s.recordings.heard(key, word, wall_ms());
    if changed {
        say_about(s);
        eprintln!("[azmeet] {}: {} says {word:?}", s.name, name_of(s, key));
    }
    Some(changed)
}

/// A peer is in the call: it hears of a recording that runs, and is asked.
pub(crate) fn connected(s: &mut MeetState, handle: u64, key: u64) {
    let name = name_of(s, key);
    if let Some(word) = s.recordings.connected(key, &name) {
        send_message_to(s, &[handle], &encode(word));
        say_about(s);
    }
}

/// A peer is gone.
pub(crate) fn left(s: &mut MeetState, key: u64) {
    s.recordings.left(key, wall_ms());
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

/// The window says how a recording ended, and one that ended by itself (a full disk) is over for everybody. True when it changes.
pub(crate) fn pump(s: &mut MeetState) -> bool {
    let looked = look(s);
    let Some(result) = s.writing.as_ref().and_then(|writing| lock(&writing.done).take()) else {
        return looked;
    };
    // the page of the room lists it
    s.shelf.room = None;
    let file = s.writing.take().map(|writing| writing.file).unwrap_or_default();
    stop(s);
    s.notice = match result {
        Ok(_) => Phrase::new("azmeet-record-saved").arg("path", file.display().to_string()).into(),
        Err(why) => Phrase::new("azmeet-record-failed").arg("why", why).into(),
    };
    true
}

/// The answer to `About::what`, a peer's key.
fn answer(mut data: RefAny, yes: bool) -> Update {
    let Some((mut app, key)) = data.downcast_ref::<About<u64>>().map(|a| (a.app.clone(), a.what)) else {
        return Update::DoNothing;
    };
    let Some(mut s) = app.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    if let Some(word) = s.recordings.answer(key, yes) {
        let handles: Vec<u64> = s.remotes.iter().filter(|r| r.key == key).map(|r| r.handle).collect();
        send_message_to(&s, &handles, &encode(word));
    }
    Update::RefreshDom
}

/// "Record my voice".
pub(crate) extern "C" fn on_yes(data: RefAny, _info: CallbackInfo) -> Update {
    answer(data, true)
}

/// "Not my voice", and later "Stop recording me".
pub(crate) extern "C" fn on_no(data: RefAny, _info: CallbackInfo) -> Update {
    answer(data, false)
}

/// Whether bytes of a connection that is not confirmed yet are worth keeping until it is.
#[must_use]
pub(crate) fn is_about_recording(bytes: &[u8]) -> bool {
    matches!(decode(bytes), Some(Word::Started(_)))
}

#[cfg(test)]
#[path = "record_run_test.rs"]
mod record_run_test;

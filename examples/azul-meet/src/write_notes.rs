//! "Write notes" in a room's view: `meet/<meeting>/transcript.jsonl` and `chat.jsonl` are read on a thread, the key sentences are
//! picked there (`notes::write` with [`Writer::KeySentences`]: cue words, no model, nothing invented), and `notes.md` is written on
//! the save thread. The window only shows how it went and the notes' first lines.
//!
//! The pieces that need no window (which lines the excerpt keeps, what a finished job says) are plain functions and are tested
//! without one.

use std::path::PathBuf;

use azul::task::{ThreadReceiveMsg, ThreadWriteBackMsg};
use azul_appkit::l10n::Voice;
use azul_localai::limits::Limits;
use azul_storage::{Drive, LocalDrive};

use super::*;
use crate::notes::{self, Writer};

/// Lines of the notes the room's view shows under the button, and the characters of each.
const EXCERPT_LINES: usize = 20;
const EXCERPT_CHARS: usize = 200;

/// What the notes are made from.
#[derive(Clone)]
pub(crate) enum Inputs {
    /// The meeting's files in the data tree at this root.
    Files(PathBuf),
    /// The texts of the two files, for a run that keeps none (a scenario's sample).
    Texts { transcript: String, chat: Option<String> },
}

/// One job for the thread.
#[derive(Clone)]
struct Job {
    meeting: String,
    title: String,
    inputs: Inputs,
    /// The language of the window, which the thread speaks too.
    voice: Voice,
}

/// What the thread made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Output {
    pub markdown: String,
    /// The transcript had no line: no file is written.
    pub empty: bool,
}

/// What the thread hands back.
#[derive(Clone)]
struct Done {
    meeting: String,
    result: Result<Output, String>,
}

/// What the room's view keeps of the notes.
#[derive(Default)]
pub(crate) struct Notes {
    /// The room the status below is about.
    room: String,
    busy: bool,
    status: Text,
    excerpt: Vec<String>,
}

impl Notes {
    #[must_use]
    pub(crate) fn busy(&self) -> bool {
        self.busy
    }

    /// The notes of `room` are being written.
    pub(crate) fn begin(&mut self, room: &str) {
        self.room = room.to_string();
        self.busy = true;
        self.status = Text::key("azmeet-notes-writing");
        self.excerpt.clear();
    }

    /// The notes of `room` are written, or why not.
    pub(crate) fn end(&mut self, room: &str, status: Text, excerpt: Vec<String>) {
        self.room = room.to_string();
        self.busy = false;
        self.status = status;
        self.excerpt = excerpt;
    }

    /// Nothing is said of any room.
    pub(crate) fn clear(&mut self) {
        *self = Notes::default();
    }
}

/// What the room's view shows of the notes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct View {
    pub busy: bool,
    /// How it went, or empty.
    pub status: String,
    /// The notes' first lines, or none.
    pub excerpt: Vec<String>,
}

/// The notes of `room` as the view shows them: only what is about this room.
#[must_use]
pub(crate) fn view(s: &MeetState, room: &str) -> View {
    if s.notes.room != room {
        return View::default();
    }
    View { busy: s.notes.busy, status: t_text(&s.notes.status), excerpt: s.notes.excerpt.clone() }
}

/// The first lines of the notes: not empty ones, cut to [`EXCERPT_CHARS`] characters, at most [`EXCERPT_LINES`] of them.
#[must_use]
pub(crate) fn excerpt(markdown: &str) -> Vec<String> {
    markdown
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(EXCERPT_LINES)
        .map(|line| {
            if line.chars().count() > EXCERPT_CHARS {
                let mut cut: String = line.chars().take(EXCERPT_CHARS).collect();
                cut.push('…');
                cut
            } else {
                line.to_string()
            }
        })
        .collect()
}

/// The notes from the texts of the two files, on the calling thread: the key sentences, in the language of the thread.
///
/// # Errors
///
/// The words of why the notes could not be written.
pub(crate) fn compose(title: &str, transcript: &str, chat: Option<&str>) -> Result<Output, String> {
    match notes::write(title, transcript, chat, Writer::KeySentences, &Limits::DEFAULT, &|| false, &mut |_| {}) {
        Ok(written) => Ok(Output { markdown: written.markdown, empty: written.empty }),
        Err(e) => Err(t(e.key())),
    }
}

/// Runs on the worker thread: reads the two files, writes the notes' text, hands both back.
extern "C" fn notes_thread(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some(job) = init.downcast_ref::<Job>().map(|job| (*job).clone()) else {
        return;
    };
    let _words = job.voice.adopt();
    let (transcript, chat) = match &job.inputs {
        Inputs::Files(root) => {
            let drive = LocalDrive::new(root.clone());
            let read = |key: Option<String>| {
                key.and_then(|k| drive.get(&k).ok()).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            };
            (read(notes::transcript_key(&job.meeting)), read(store::chat_key(&job.meeting)))
        }
        Inputs::Texts { transcript, chat } => (Some(transcript.clone()), chat.clone()),
    };
    let result = compose(&job.title, &transcript.unwrap_or_default(), chat.as_deref());
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
        on_done,
        RefAny::new(Done { meeting: job.meeting, result }),
    )));
}

/// The button: the notes of the room on screen are written. Nothing while another run goes on.
pub(crate) extern "C" fn on_write(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let Some(room) = s.open_room.clone() else {
        return Update::DoNothing;
    };
    let inputs = data_tree::files_root().map(|root| Inputs::Files(root.to_path_buf()));
    begin(s, &mut info, app, &room, inputs);
    Update::RefreshDom
}

/// Starts the notes of `room` on a thread from `inputs` (`None`: this run keeps no files, so there is nothing to read).
pub(crate) fn begin(s: &mut MeetState, info: &mut CallbackInfo, app: RefAny, room: &str, inputs: Option<Inputs>) {
    if s.notes.busy() {
        return;
    }
    let Some(inputs) = inputs else {
        s.notes.end(room, Text::key("azmeet-notes-no-folder"), Vec::new());
        return;
    };
    let title = s.chats.get(room).map_or_else(|| room.to_string(), |chat| room_title(chat.kind, &chat.code));
    s.notes.begin(room);
    let job = Job { meeting: room.to_string(), title, inputs, voice: Voice::here() };
    info.add_thread(ThreadId::unique(), Thread::create(RefAny::new(job), app, notes_thread));
}

/// The thread is done: the file is written (on the save thread), the room's view says how it went.
extern "C" fn on_done(mut data: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(done) = msg.downcast_ref::<Done>().map(|done| (*done).clone()) else {
        return Update::DoNothing;
    };
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    finish(&mut guard, &mut info, done);
    Update::RefreshDom
}

/// What a finished job leaves: the line the room's view shows, the notes' first lines, and the file to write.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Finished {
    pub status: Text,
    pub excerpt: Vec<String>,
    /// The key (under the data root) and the bytes of `notes.md`; `None` when nothing is to be written.
    pub file: Option<(String, Vec<u8>)>,
}

/// What a job's result comes to for the meeting `meeting`; `keeps_files` says whether this run has a data tree.
#[must_use]
pub(crate) fn finished(meeting: &str, result: Result<Output, String>, keeps_files: bool) -> Finished {
    let nothing = |status: Text| Finished { status, excerpt: Vec::new(), file: None };
    match result {
        Err(why) => nothing(data_tree::say("azmeet-notes-failed", &[("why", Arg::from(why))])),
        Ok(out) if out.empty => nothing(Text::key("azmeet-notes-empty")),
        Ok(out) => {
            let excerpt = excerpt(&out.markdown);
            match (keeps_files, notes::notes_key(meeting)) {
                (true, Some(key)) => Finished {
                    status: data_tree::say("azmeet-notes-written", &[("file", Arg::from(key.clone()))]),
                    excerpt,
                    file: Some((key, out.markdown.into_bytes())),
                },
                _ => Finished { status: Text::key("azmeet-notes-not-saved"), excerpt, file: None },
            }
        }
    }
}

/// The thread is done: the file is written (on the save thread), the room's view says how it went.
fn finish(s: &mut MeetState, info: &mut CallbackInfo, done: Done) {
    let Done { meeting, result } = done;
    match &result {
        Err(why) => eprintln!("[azmeet] notes of {meeting}: {why}"),
        Ok(out) if out.empty => println!("AZMEET_NOTES {meeting} empty"),
        Ok(out) => println!("AZMEET_NOTES {meeting} {}", out.markdown.len()),
    }
    let root = data_tree::files_root();
    let done = finished(&meeting, result, root.is_some());
    if let (Some(root), Some(file)) = (root, done.file) {
        store::save(info, root, vec![file]);
    }
    s.notes.end(&meeting, done.status, done.excerpt);
}

#[cfg(test)]
#[path = "write_notes_test.rs"]
mod write_notes_test;

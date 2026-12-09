//! "Write notes" in a room's view: `meet/<meeting>/transcript.jsonl` and `chat.jsonl` are read on a thread, the key sentences are
//! picked there (`notes::write` with [`Writer::KeySentences`]: cue words, no model, nothing invented), and `notes.md` is written on
//! the save thread. The window only shows how it went and the notes' first lines.
//!
//! The notes are written after a call, never during one. While a call is live the button is off and says why. The thread takes no
//! lock the call takes. A call that begins stops a run that is going on (the stop flag of its job); the notes written before stay.
//! The engine is the person's choice on the On-device AI page. Without a choice the key sentences are written, under the footer that
//! says no model picked them ([`write_notes`] takes a generator of this device when there is one). With a provider they allowed for
//! meeting notes, the transcript goes there on this thread ([`write_with_provider`](notes::write_with_provider)), the footer says so,
//! and the room's view shows the badge "Sent to <provider>".
//!
//! The pieces that need no window (which lines the excerpt keeps, what a finished job says) are plain functions and are tested
//! without one.

use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use azul::task::{ThreadReceiveMsg, ThreadWriteBackMsg};
use azul_appkit::l10n::Voice;
use azul_appkit::ai_remote;
use azul_localai::{
    ask::Generator,
    limits::Limits,
    remote::{Remote, RemoteError},
    remote_settings::Use,
    summary::Source,
};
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
    /// The provider the person allowed for meeting notes, read on the window's thread; `None` is this device.
    remote: Option<Remote>,
    /// Set by the window when a call begins: the thread leaves the work at its next step and writes nothing.
    stop: Arc<AtomicBool>,
}

/// What the thread made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Output {
    pub markdown: String,
    /// Who wrote it: the key sentences, or a model by its version. A model that failed leaves the key sentences here.
    pub source: Source,
    /// Where the transcript went, when a provider was asked.
    pub sent: Option<Sent>,
    /// The transcript had no line: no file is written.
    pub empty: bool,
}

/// What the thread hands back.
#[derive(Clone)]
struct Done {
    meeting: String,
    result: Result<Output, Failure>,
}

/// Why a run gave no notes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// A call began, and the run was stopped.
    Stopped,
    /// The words of what went wrong.
    Failed(String),
}

/// Where the transcript went: the provider the person allowed for meeting notes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Sent {
    /// The provider's name, as the person sees it.
    pub provider: String,
    /// How many requests left this device. The badge shows when there was one.
    pub requests: u64,
    /// Why the provider could not be used or stopped (no key, a refused key, no network): the notes are the key sentences then.
    pub error: Option<RemoteError>,
}

/// What the room's view keeps of the notes.
#[derive(Default)]
pub(crate) struct Notes {
    /// The room the status below is about.
    room: String,
    busy: bool,
    /// The stop flag of the run that goes on.
    stop: Option<Arc<AtomicBool>>,
    status: Text,
    excerpt: Vec<String>,
    /// "Sent to <provider>", when a request left this device.
    sent: Option<Text>,
    /// Why a provider could not be used.
    problem: Option<Text>,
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
        self.stop = None;
        self.status = Text::key("azmeet-notes-writing");
        self.excerpt.clear();
        self.sent = None;
        self.problem = None;
    }

    /// The run that goes on can be stopped with `flag`.
    fn hold(&mut self, flag: Arc<AtomicBool>) {
        self.stop = Some(flag);
    }

    /// Stops the run that goes on, if one does: the thread ends at its next step, and its result is not written. True when a run was
    /// told to stop.
    pub(crate) fn stop(&mut self) -> bool {
        match (&self.stop, self.busy) {
            (Some(flag), true) => {
                flag.store(true, Ordering::Relaxed);
                true
            }
            _ => false,
        }
    }

    /// The notes of `room` are written, or why not.
    pub(crate) fn end(&mut self, room: &str, status: Text, excerpt: Vec<String>) {
        self.room = room.to_string();
        self.busy = false;
        self.stop = None;
        self.status = status;
        self.excerpt = excerpt;
        self.sent = None;
        self.problem = None;
    }

    /// What a provider's run says besides how it went: the badge (when a request left) and why a provider was not used.
    pub(crate) fn provider(&mut self, sent: Option<Text>, problem: Option<Text>) {
        self.sent = sent;
        self.problem = problem;
    }

    /// Nothing is said of any room.
    pub(crate) fn clear(&mut self) {
        *self = Notes::default();
    }
}

/// What the room's view shows of the notes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct View {
    /// A call is live: the notes are written after it, and the button says so.
    pub blocked: bool,
    pub busy: bool,
    /// "Sent to <provider>" when the transcript went to one, or empty.
    pub sent: String,
    /// Why the provider the person allowed could not be used, or empty.
    pub problem: String,
    /// How it went, or empty.
    pub status: String,
    /// The notes' first lines, or none.
    pub excerpt: Vec<String>,
}

/// The notes of `room` as the view shows them: only what is about this room.
#[must_use]
pub(crate) fn view(s: &MeetState, room: &str) -> View {
    let blocked = call_is_live(s);
    if s.notes.room != room {
        return View { blocked, ..View::default() };
    }
    View {
        blocked,
        busy: s.notes.busy,
        sent: s.notes.sent.as_ref().map(t_text).unwrap_or_default(),
        problem: s.notes.problem.as_ref().map(t_text).unwrap_or_default(),
        status: t_text(&s.notes.status),
        excerpt: s.notes.excerpt.clone(),
    }
}

/// A call is live: this device waits to be let in, or is in the room.
#[must_use]
pub(crate) fn call_is_live(s: &MeetState) -> bool {
    matches!(s.room.as_ref().map(|room| room.stage), Some(Stage::Waiting | Stage::InRoom))
}

/// One turn of the call's timer: a call that began stops the run that goes on. Returns at once when no run goes on.
pub(crate) fn stop_for_call(s: &mut MeetState) {
    if s.notes.busy() && call_is_live(s) && s.notes.stop() {
        eprintln!("[azmeet] notes: a call began, the run is stopped");
    }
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

/// The writer for the notes: the model when the device has a generator, else the key sentences.
fn writer(generator: Option<&mut dyn Generator>) -> Writer<'_> {
    match generator {
        Some(generator) => Writer::Model(generator),
        None => Writer::KeySentences,
    }
}

/// THE call of notes: the summary of a meeting from its transcript (and chat) by `generator` through the trait of the store, or by the
/// key sentences when there is none. The answer says which engine wrote it. A generator that fails gives the key sentences
/// (`notes::write`). After a call only: the caller is the thread of "Write notes (after the call)".
///
/// # Errors
///
/// [`Failure::Stopped`] when `stop` said so; else the words of why the notes could not be written.
pub(crate) fn write_notes(
    title: &str,
    transcript: &str,
    chat: Option<&str>,
    generator: Option<&mut dyn Generator>,
    stop: &dyn Fn() -> bool,
) -> Result<Output, Failure> {
    // The key sentences take a moment and read no flag; a model's steps would. The flag is read before and after.
    if stop() {
        return Err(Failure::Stopped);
    }
    let written = notes::write(title, transcript, chat, writer(generator), &Limits::DEFAULT, stop, &mut |_| {});
    if stop() {
        return Err(Failure::Stopped);
    }
    match written {
        Ok(written) => Ok(Output { markdown: written.markdown, source: written.source, sent: None, empty: written.empty }),
        Err(azul_localai::ask::AiError::Cancelled) => Err(Failure::Stopped),
        Err(e) => Err(Failure::Failed(t(e.key()))),
    }
}

/// The notes written by the provider the person allowed for meeting notes: the transcript goes there, in pieces, on this thread. The
/// footer of the notes says where it went. A provider that cannot be used gives the key sentences, and `sent` says why
/// (`notes::write_with_provider`). After a call only, like [`write_notes`].
///
/// # Errors
///
/// [`Failure::Stopped`] when `stop` said so; else the words of why the notes could not be written.
pub(crate) fn write_notes_at(
    remote: &Remote,
    title: &str,
    transcript: &str,
    chat: Option<&str>,
    stop: &dyn Fn() -> bool,
) -> Result<Output, Failure> {
    if stop() {
        return Err(Failure::Stopped);
    }
    let sent = notes::write_with_provider(remote, title, transcript, chat, &Limits::DEFAULT, stop, &mut |_| {});
    if stop() {
        return Err(Failure::Stopped);
    }
    match sent {
        Ok(sent) => Ok(Output {
            markdown: sent.written.markdown,
            source: sent.written.source,
            sent: Some(Sent { provider: sent.provider, requests: sent.requests, error: sent.error }),
            empty: sent.written.empty,
        }),
        Err(azul_localai::ask::AiError::Cancelled) => Err(Failure::Stopped),
        Err(e) => Err(Failure::Failed(t(e.key()))),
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
    let stop = job.stop.clone();
    let stopped = move || stop.load(Ordering::Relaxed);
    let transcript = transcript.unwrap_or_default();
    let result = match &job.remote {
        // The person allowed a provider for meeting notes: the transcript goes there.
        Some(remote) => write_notes_at(remote, &job.title, &transcript, chat.as_deref(), &stopped),
        // No generator is configured on this device yet: the key sentences, in the language of the thread.
        None => write_notes(&job.title, &transcript, chat.as_deref(), None, &stopped),
    };
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
        on_done,
        RefAny::new(Done { meeting: job.meeting, result }),
    )));
}

/// The button: the notes of the room on screen are written. Nothing while another run goes on or a call is live.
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
    // The person's choice on the On-device AI page, read here on the window's thread; the thread only gets the answer.
    let remote = ai_remote::chosen_of(&s.kit, Use::Meet);
    begin(s, &mut info, app, &room, inputs, remote);
    Update::RefreshDom
}

/// Starts the notes of `room` on a thread from `inputs` (`None`: this run keeps no files, so there is nothing to read), written by
/// `remote` (the provider the person allowed for meeting notes) or on this device. Not while a run goes on, and not while a call is
/// live: the notes are written after the call.
pub(crate) fn begin(s: &mut MeetState, info: &mut CallbackInfo, app: RefAny, room: &str, inputs: Option<Inputs>, remote: Option<Remote>) {
    if s.notes.busy() || call_is_live(s) {
        return;
    }
    let Some(inputs) = inputs else {
        s.notes.end(room, Text::key("azmeet-notes-no-folder"), Vec::new());
        return;
    };
    let title = s.chats.get(room).map_or_else(|| room.to_string(), |chat| room_title(chat.kind, &chat.code));
    s.notes.begin(room);
    let stop = Arc::new(AtomicBool::new(false));
    s.notes.hold(stop.clone());
    let job = Job { meeting: room.to_string(), title, inputs, voice: Voice::here(), remote, stop };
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
    /// "Sent to <provider>": the transcript left this device.
    pub sent: Option<Text>,
    /// Why the provider the person allowed was not used (the notes are the key sentences then).
    pub problem: Option<Text>,
}

/// What a job's result comes to for the meeting `meeting`; `keeps_files` says whether this run has a data tree. A run that was
/// stopped writes nothing and leaves the notes of an earlier run as they are.
#[must_use]
pub(crate) fn finished(meeting: &str, result: Result<Output, Failure>, keeps_files: bool) -> Finished {
    let nothing = |status: Text| Finished { status, excerpt: Vec::new(), file: None, sent: None, problem: None };
    match result {
        Err(Failure::Stopped) => nothing(Text::key("azmeet-notes-stopped")),
        Err(Failure::Failed(why)) => nothing(data_tree::say("azmeet-notes-failed", &[("why", Arg::from(why))])),
        Ok(out) if out.empty => nothing(Text::key("azmeet-notes-empty")),
        Ok(out) => {
            let excerpt = excerpt(&out.markdown);
            // The badge only when a request left this device; the reason only when the provider was not used or stopped.
            let sent = out.sent.as_ref().filter(|sent| sent.requests > 0).map(|sent| ai_remote::sent_to(&sent.provider));
            let problem = out.sent.as_ref().and_then(|sent| sent.error.as_ref()).map(ai_remote::said);
            match (keeps_files, notes::notes_key(meeting)) {
                (true, Some(key)) => Finished {
                    status: data_tree::say("azmeet-notes-written", &[("file", Arg::from(key.clone()))]),
                    excerpt,
                    file: Some((key, out.markdown.into_bytes())),
                    sent,
                    problem,
                },
                _ => Finished { status: Text::key("azmeet-notes-not-saved"), excerpt, file: None, sent, problem },
            }
        }
    }
}

/// The thread is done: the file is written (on the save thread), the room's view says how it went.
fn finish(s: &mut MeetState, info: &mut CallbackInfo, done: Done) {
    let Done { meeting, result } = done;
    match &result {
        Err(Failure::Stopped) => eprintln!("[azmeet] notes of {meeting}: stopped"),
        Err(Failure::Failed(why)) => eprintln!("[azmeet] notes of {meeting}: {why}"),
        Ok(out) if out.empty => println!("AZMEET_NOTES {meeting} empty"),
        Ok(out) => match &out.sent {
            Some(sent) if sent.requests > 0 => println!("AZMEET_NOTES {meeting} {} sent-to {}", out.markdown.len(), sent.provider),
            _ => println!("AZMEET_NOTES {meeting} {}", out.markdown.len()),
        },
    }
    let root = data_tree::files_root();
    let done = finished(&meeting, result, root.is_some());
    if let (Some(root), Some(file)) = (root, done.file) {
        store::save(info, root, vec![file]);
    }
    s.notes.end(&meeting, done.status, done.excerpt);
    s.notes.provider(done.sent, done.problem);
}

#[cfg(test)]
#[path = "write_notes_test.rs"]
mod write_notes_test;

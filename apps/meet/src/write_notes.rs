//! "Write notes" in a room's view and on the page of the direct calls (`meet/_direct-calls/`): `meet/<meeting>/transcript.jsonl` and `chat.jsonl` are read on a thread, the key sentences are
//! picked there (`notes::write` with [`Writer::KeySentences`]: cue words, no model, nothing invented), and `notes.md` is written on
//! the save thread. The window only shows how it went and the notes' first lines.
//!
//! The notes are written after a call, never during one. While a call is live the button is off and says why. The thread takes no
//! lock the call takes. A call that begins stops a run that is going on (the stop flag of its job); the notes written before stay.
//! The engine is the person's choice on the On-device AI page. Without a choice the key sentences are written, under the footer that
//! says no model picked them. With a writer model installed on this computer (the Qwen3 files of the On-device AI page), the notes are
//! written by it ([`write_notes_here`]): the largest one that fits in the free memory, loaded when the text goes to it and freed when
//! the notes are done. A runtime or a model that cannot be loaded gives the key sentences, and the room's view says why. With a provider they allowed for
//! meeting notes, the transcript goes there on this thread ([`write_with_provider`](notes::write_with_provider)), the footer says so,
//! and the room's view shows the badge "Sent to <provider>".
//!
//! The pieces that need no window (which lines the excerpt keeps, what a finished job says) are plain functions and are tested
//! without one.

use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
};

use azul::task::{ThreadReceiveMsg, ThreadWriteBackMsg};
use azul_appkit::l10n::Voice;
use azul_appkit::ai_remote;
use azul_pim::write_queue::BatchResult;
use azul_localai::{
    ask::Generator,
    limits::Limits,
    remote::{Remote, RemoteError},
    remote_settings::Use,
    summary::Source,
};
use azul_storage::{keyring::KeyringStore, Drive, LocalDrive};

use super::*;
use crate::notes::{self, Writer};

/// Lines of the notes the room's view shows under the button, and the characters of each.
const EXCERPT_LINES: usize = 20;
const EXCERPT_CHARS: usize = 200;

/// What the notes are made from.
#[derive(Clone)]
pub(crate) enum Inputs {
    /// The meeting's files in the data tree at `root`, but for the ones still `waiting` to be written there.
    Files { root: PathBuf, waiting: store::Waiting },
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
    /// The keyring the provider's key is read from: it never asks the person, and it waits while the gate is closed.
    keyring: Arc<dyn KeyringStore>,
    /// The models folder of this computer (`None` in a `--sample` run: its model files are made up, nothing can be loaded from them),
    /// and what the device has free in memory now, read on the window's thread.
    models: Option<PathBuf>,
    free_mb: Option<u64>,
    /// The writer model, kept between two notes for the idle time of the settings.
    kept: KeptWriter,
    /// "Run long jobs only while charging", and the device runs on its battery.
    waits: bool,
    /// Set by the window when a call begins: the thread leaves the work at its next step and writes nothing.
    stop: Arc<AtomicBool>,
}

/// The place of the model that writes notes.
pub(crate) type KeptWriter = azul_localai::keep::Kept<azul_localai::local::LocalWriter>;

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
    /// Why the model of this device was not used, when one is installed and could not write: the notes are the key sentences then.
    local_problem: Option<String>,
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
    file: NotesFile,
    /// The newest write of notes that is on the disk (the files say it, `store::Told`), and how many there were.
    on_disk: Arc<AtomicU64>,
    writes: u64,
    excerpt: Vec<String>,
    /// "Sent to <provider>", when a request left this device.
    sent: Option<Text>,
    /// Why a provider could not be used.
    problem: Option<Text>,
}

/// The file of the last notes.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
enum NotesFile {
    /// None is to be written, or it is on the disk.
    #[default]
    Settled,
    /// It is being written, or could not be yet. An earlier write of the same notes can land before this one, `write`.
    Open { key: String, write: u64 },
}

impl Notes {
    /// The notes are done: the file to write. "Notes saved" is said when it is on the disk ([`Notes::landed`]).
    pub(crate) fn writes(&mut self, (key, bytes): (String, Vec<u8>)) -> store::File {
        self.writes += 1;
        self.file = NotesFile::Open { key: key.clone(), write: self.writes };
        store::File { key, bytes, written: Some((self.on_disk.clone(), self.writes)) }
    }

    /// Files were written. Answers whether the status says something else now.
    pub(crate) fn landed(&mut self) -> bool {
        let NotesFile::Open { key, write } = &self.file else {
            return false;
        };
        if self.on_disk.load(Ordering::Acquire) < *write {
            return false;
        }
        self.status = data_tree::say("azmeet-notes-written", &[("file", Arg::from(key.clone()))]);
        self.file = NotesFile::Settled;
        true
    }

    /// Files could not be written. Answers whether the status says something else now.
    pub(crate) fn not_landed(&mut self, result: &BatchResult) -> bool {
        let NotesFile::Open { key, .. } = &self.file else {
            return false;
        };
        let failed = result.failed.iter().find(|(write, _)| write.key() == key);
        if let Some((_, why)) = failed {
            self.status = data_tree::say("azmeet-notes-failed", &[("why", Arg::from(why.clone()))]);
        }
        failed.is_some()
    }

    #[must_use]
    pub(crate) fn busy(&self) -> bool {
        self.busy
    }

    /// The notes of `room` are being written.
    pub(crate) fn begin(&mut self, room: &str) {
        self.room = room.to_string();
        self.busy = true;
        self.stop = None;
        self.file = NotesFile::Settled;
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
        self.file = NotesFile::Settled;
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

/// A line of the notes as the window shows it: its words without the signs of Markdown, and the look that these ask for.
#[must_use]
pub(crate) fn shown(line: &str) -> (String, &'static str) {
    let line = line.trim().replace("**", "");
    let behind = line.trim_start_matches('#');
    if behind.len() < line.len() && behind.starts_with(' ') {
        return (behind.trim().to_string(), "font-weight: bold; margin-top: 4px;");
    }
    if let Some(item) = line.strip_prefix("- ") {
        return (format!("\u{2022} {item}"), "");
    }
    match line.strip_prefix('_').and_then(|rest| rest.strip_suffix('_')) {
        Some(words) => (words.to_string(), "font-style: italic;"),
        None => (line, ""),
    }
}

/// The writer for the notes: the model when the device has a generator, else the key sentences.
fn writer(generator: Option<&mut dyn Generator>) -> Writer<'_> {
    match generator {
        Some(generator) => Writer::Model(generator),
        None => Writer::KeySentences,
    }
}

/// The summary of a meeting from its transcript (and chat) by `generator` through the trait of the store, or by the key sentences when
/// there is none. The answer says which engine wrote it. A generator that fails gives the key sentences (`notes::write`). The thread of
/// "Write notes" calls [`write_notes_here`], which also says why a model of this computer did not write; the tests that
/// hand in a generator of their own call this one.
///
/// # Errors
///
/// [`Failure::Stopped`] when `stop` said so; else the words of why the notes could not be written.
#[cfg(test)]
pub(crate) fn write_notes(
    title: &str,
    transcript: &str,
    chat: Option<&str>,
    generator: Option<&mut dyn Generator>,
    stop: &dyn Fn() -> bool,
) -> Result<Output, Failure> {
    write_notes_checked(title, transcript, chat, generator, stop).map(|(output, _)| output)
}

/// The notes, and the key of the error of a model that was asked and failed (the notes are the key sentences then).
fn write_notes_checked(
    title: &str,
    transcript: &str,
    chat: Option<&str>,
    generator: Option<&mut dyn Generator>,
    stop: &dyn Fn() -> bool,
) -> Result<(Output, Option<&'static str>), Failure> {
    // The key sentences take a moment and read no flag; a model's steps would. The flag is read before and after.
    if stop() {
        return Err(Failure::Stopped);
    }
    let written = notes::write(title, transcript, chat, writer(generator), &Limits::DEFAULT, stop, &mut |_| {});
    if stop() {
        return Err(Failure::Stopped);
    }
    match written {
        Ok(written) => {
            let model_error = written.model_error;
            Ok((Output { markdown: written.markdown, source: written.source, sent: None, empty: written.empty }, model_error))
        }
        Err(azul_localai::ask::AiError::Cancelled) => Err(Failure::Stopped),
        Err(e) => Err(Failure::Failed(t(e.key()))),
    }
}

/// The notes written on this computer by the writer model in `models` (the models folder): the largest installed Qwen3 file that fits
/// in `free_mb` of free memory, loaded when the first piece of the transcript goes to it. With no writer installed the key sentences are
/// written, as before. A runtime or a model that cannot be loaded, or that fails while it writes, gives the key sentences too: the
/// second value says why (the sentence of the runtime), for the room's view. After a call only, like every call of notes.
///
/// # Errors
///
/// [`Failure::Stopped`] when `stop` said so; else the words of why the notes could not be written.
pub(crate) fn write_notes_here(
    (models, free_mb, kept): (&std::path::Path, Option<u64>, &KeptWriter),
    title: &str,
    transcript: &str,
    chat: Option<&str>,
    stop: &dyn Fn() -> bool,
) -> Result<(Output, Option<String>), Failure> {
    let store = azul_localai::store::ModelStore::at(models);
    kept.with(
        &azul_localai::keep::now_ms,
        |writer| writer.fits(&store, free_mb),
        || azul_localai::local::LocalWriter::of(&store, free_mb),
        |writer| write_with(writer, title, transcript, chat, stop),
        azul_localai::local::LocalWriter::is_good,
    )
}

/// [`write_notes_here`] with the model in hand, or with none (the key sentences, and no word of a model).
fn write_with(
    mut local: Option<&mut azul_localai::local::LocalWriter>,
    title: &str,
    transcript: &str,
    chat: Option<&str>,
    stop: &dyn Fn() -> bool,
) -> Result<(Output, Option<String>), Failure> {
    let generator = local.as_deref_mut().map(|writer| writer as &mut dyn Generator);
    let (output, model_error) = write_notes_checked(title, transcript, chat, generator, stop)?;
    let problem = local.as_ref().and_then(|writer| match (model_error, writer.problem()) {
        // A reason with words of its own (the runtime library is missing) is said in the language of this thread.
        (_, Some(_)) if writer.said().is_some() => writer.said().map(|said| {
            let args: Vec<(&str, Arg)> = said.args.iter().map(|(name, value)| (*name, Arg::from(value.as_str()))).collect();
            t_args(said.key, &args)
        }),
        (_, Some(why)) => Some(why.to_string()),
        (Some(key), None) => Some(t(key)),
        (None, None) => None,
    });
    Ok((output, problem))
}

/// The notes written by the provider the person allowed for meeting notes: the transcript goes there, in pieces, on this thread. The
/// footer of the notes says where it went. A provider that cannot be used gives the key sentences, and `sent` says why
/// (`notes::write_with_provider`). After a call only, like every call of notes.
///
/// # Errors
///
/// [`Failure::Stopped`] when `stop` said so; else the words of why the notes could not be written.
pub(crate) fn write_notes_at(
    remote: &Remote,
    keyring: &dyn KeyringStore,
    title: &str,
    transcript: &str,
    chat: Option<&str>,
    stop: &dyn Fn() -> bool,
) -> Result<Output, Failure> {
    if stop() {
        return Err(Failure::Stopped);
    }
    let sent = notes::write_with_provider(remote, keyring, title, transcript, chat, &Limits::DEFAULT, stop, &mut |_| {});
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
        Inputs::Files { root, waiting } => {
            let drive = LocalDrive::new(root.clone());
            let read = |key: Option<String>, waiting: &Option<String>| key.map_or(store::Read::New, |key| store::read_text(&drive, &key, waiting.clone()));
            let transcript = read(notes::transcript_key(&job.meeting), &waiting.transcript);
            (transcript, read(store::chat_key(&job.meeting), &waiting.chat).text())
        }
        Inputs::Texts { transcript, chat } => (store::Read::Here(transcript.clone()), chat.clone()),
    };
    let transcript = match transcript {
        store::Read::Here(text) => text,
        store::Read::New => String::new(),
        store::Read::Unread(unread) => {
            let failed = Err(Failure::Failed(t_text(&data_tree::unread_words(&unread))));
            answer(&mut sender, Done { meeting: job.meeting, result: failed, local_problem: None });
            return;
        }
    };
    let stop = job.stop.clone();
    let stopped = move || stop.load(Ordering::Relaxed);
    let (result, local_problem) = match &job.remote {
        // The person allowed a provider for meeting notes: the transcript goes there.
        Some(remote) => (write_notes_at(remote, job.keyring.as_ref(), &job.title, &transcript, chat.as_deref(), &stopped), None),
        // The person lets a model work on the charger only, and this device runs on its battery: the key sentences, and why.
        None if job.waits
            && job.models.as_deref().is_some_and(|models| {
                azul_localai::local::LocalWriter::of(&azul_localai::store::ModelStore::at(models), job.free_mb).is_some()
            }) =>
        {
            match write_notes_checked(&job.title, &transcript, chat.as_deref(), None, &stopped) {
                Ok((output, _)) => (Ok(output), Some(t("azmeet-notes-on-battery"))),
                Err(failure) => (Err(failure), None),
            }
        }
        // This computer: the writer model installed here, else the key sentences, in the language of the thread.
        None => {
            let written = match job.models.as_deref() {
                Some(models) => write_notes_here((models, job.free_mb, &job.kept), &job.title, &transcript, chat.as_deref(), &stopped),
                None => write_with(None, &job.title, &transcript, chat.as_deref(), &stopped),
            };
            match written {
                Ok((output, problem)) => (Ok(output), problem),
                Err(failure) => (Err(failure), None),
            }
        }
    };
    answer(&mut sender, Done { meeting: job.meeting, result, local_problem });
}

fn answer(sender: &mut ThreadSender, done: Done) {
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(on_done, RefAny::new(done))));
}

/// The button: the notes of the room on screen, or of the direct calls, are written. Nothing while another run goes on or a call is live.
pub(crate) extern "C" fn on_write(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let Some(room) = data_tree::shown_folder(s) else {
        return Update::DoNothing;
    };
    let inputs = data_tree::files_root().map(|root| Inputs::Files { root: root.to_path_buf(), waiting: s.files.waiting_of(&room) });
    // The person's choice on the On-device AI page, read here on the window's thread; the thread only gets the answer.
    let remote = ai_remote::chosen_of(&s.kit, Use::Meet);
    // The person asked for the notes: a provider's key may be read now (the thread never asks the person).
    if remote.is_some() {
        s.keyrings.gate().open("write the notes of a meeting");
    }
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
    let title = match s.chats.get(room) {
        Some(chat) => room_title(chat.kind, &chat.code),
        None if room == store::DIRECT_CALLS_ROOM => t("azmeet-direct-title"),
        None => room.to_string(),
    };
    s.notes.begin(room);
    let stop = Arc::new(AtomicBool::new(false));
    s.notes.hold(stop.clone());
    let sample = s.kit.clone().downcast_ref::<azul_appkit::ui::Kit>().is_some_and(|kit| kit.args.sample);
    let models = (!sample).then(|| azul_appkit::ai_page::models_root_of(&s.kit));
    let free_mb = azul_appkit::ai_page::free_ram_mb();
    let keyring = s.keyrings.background();
    let power = azul::sensor::BatteryState::query();
    let waits = azul_appkit::ai_page::settings_of_ref(&s.kit).waits(power.present, power.charging);
    let job = Job { meeting: room.to_string(), title, inputs, voice: Voice::here(), remote, keyring, models, free_mb, kept: s.kept_writer.clone(), waits, stop };
    info.add_thread(ThreadId::unique(), Thread::create(RefAny::new(job), app, notes_thread));
}

/// The thread is done: the file is written (on the save thread), the room's view says how it went.
extern "C" fn on_done(mut data: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(done) = msg.downcast_ref::<Done>().map(|done| (*done).clone()) else {
        return Update::DoNothing;
    };
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    finish(&mut guard, &mut info, &app, done);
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
                    // "saved" is said when the file is on the disk
                    status: Text::key("azmeet-notes-writing"),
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
fn finish(s: &mut MeetState, info: &mut CallbackInfo, app: &RefAny, done: Done) {
    let Done { meeting, result, local_problem } = done;
    if let Some(why) = &local_problem {
        eprintln!("[azmeet] notes of {meeting}: the model of this device was not used: {why}");
    }
    match &result {
        Err(Failure::Stopped) => eprintln!("[azmeet] notes of {meeting}: stopped"),
        Err(Failure::Failed(why)) => eprintln!("[azmeet] notes of {meeting}: {why}"),
        Ok(out) if out.empty => println!("AZMEET_NOTES {meeting} empty"),
        Ok(out) => match &out.sent {
            Some(sent) if sent.requests > 0 => println!("AZMEET_NOTES {meeting} {} sent-to {}", out.markdown.len(), sent.provider),
            _ => println!("AZMEET_NOTES {meeting} {}", out.markdown.len()),
        },
    }
    let done = finished(&meeting, result, data_tree::files_root().is_some());
    // A model of this device that could not write: the notes are the key sentences, and the room's view says why (a provider's reason
    // is shown instead when there is one: a run has one engine).
    let problem = done.problem.or_else(|| local_problem.map(|why| data_tree::say("azmeet-notes-local-problem", &[("why", Arg::from(why))])));
    s.notes.end(&meeting, done.status, done.excerpt);
    s.notes.provider(done.sent, problem);
    if let Some(file) = done.file {
        let file = s.notes.writes(file);
        data_tree::keep(s, info, app, vec![file]);
    }
}

#[cfg(test)]
#[path = "write_notes_test.rs"]
mod write_notes_test;

#[cfg(test)]
#[path = "write_notes_local_test.rs"]
mod write_notes_local_test;

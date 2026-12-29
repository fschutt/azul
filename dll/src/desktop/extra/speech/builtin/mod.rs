//! In-process built-in speech recognizer backed by Whistle (Cactus 4.1.4).
//!
//! Loaded at runtime from `libcactus.{dylib,so,dll}` (or statically linked via
//! `speech-engine-static`, required on iOS) and `whistle.cact` (16.9 MB, Apache-2.0,
//! 7 languages: en, de, fr, es, it, nl, pl; 0.013-0.035 real-time factor, ~53-80 MB RSS).
//!
//! Files are resolved from paths registered via `SpeechSession::set_builtin_files`, searched
//! beside the executable / bundle `Resources`, or downloaded on demand via [`ModelStore`]
//! (with consent, offline mode, cancel/resume, and SHA-256 verification). Neither the engine
//! nor the weights are bundled in default builds.

mod audio;
mod engine;
mod feeds;
pub(crate) mod model;
mod model_http;

use std::path::{Path, PathBuf};

use self::audio::{Endpointer, Progress, Resampler};
pub use self::{
    audio::{Vad, MODEL_RATE},
    engine::{CactusEngine, Engine, EngineError},
    model::{DownloadPolicy, FetchError, ModelFetch, ModelPhase, ModelSource, ModelState, ModelStore, NoNetwork, WHISTLE},
    model_http::LayoutFetch,
};
#[cfg(feature = "speech-engine-static")]
pub use self::engine::LinkedEngine;
use super::{
    feed::FeedSet,
    keeper::{MicKeeper, PREROLL_MS},
    recognizer::{Answer, EventKind, Kind, Listen, Outcome, Readiness, Recognizer, StreamOptions, STREAM_ENDPOINT_MS},
    vocabulary::Vocabulary,
};

/// What the app registered did, as a status the app can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinStatus {
    /// The engine and the model are loaded: the recognizer listens.
    Ready,
    /// There is no engine library where it was looked for.
    EngineMissing,
    /// The library is there but is not a Cactus engine this program can use.
    EngineIncompatible,
    /// There is no model file where it was looked for.
    ModelMissing,
    /// The engine does not take the model (damaged, not a `.cact`, or too large).
    ModelRejected,
}

/// Why a registration did not make a recognizer that is ready: the status and a sentence for the
/// user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub status: BuiltinStatus,
    pub message: String,
}

/// What listens and what limits it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tuning {
    /// Engine threads (0: the engine's choice, up to four). One keeps a window's rendering from
    /// being starved by a transcription.
    pub threads: u32,
    /// The largest model file taken, bytes.
    pub max_model_bytes: u64,
    /// The most keywords, and the longest one, characters.
    pub max_keywords: usize,
    pub max_keyword_chars: usize,
    /// How speech is told from the room.
    pub vad: Vad,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            threads: 1,
            max_model_bytes: 128 * 1024 * 1024,
            max_keywords: 200,
            max_keyword_chars: 64,
            vad: Vad::default(),
        }
    }
}

/// What delivers sound: opened when a call needs a microphone (the session's [`MicKeeper`] may keep
/// it open for the next call: the microphone indicator is on only while listening and for the time
/// the app allows after it).
pub trait MicrophoneSource: Send {
    /// Opens the microphone, returning `Denied` on permission refusal or `Unavailable` if absent.
    ///
    /// # Errors
    /// Returns `(Outcome, message)` on failure.
    fn open(&mut self) -> Result<Box<dyn Microphone>, (Outcome, String)>;
}

/// An open microphone.
pub trait Microphone: Send {
    /// The rate the samples come at, Hz.
    fn rate(&self) -> u32;

    /// Appends mono samples captured since the last call, waiting up to `wait_ms`; an empty `out` indicates silence.
    ///
    /// # Errors
    /// Returns an error message on device failure.
    fn read(&mut self, out: &mut Vec<f32>, wait_ms: u32) -> Result<(), String>;
}

impl From<Box<dyn MicrophoneSource>> for MicKeeper {
    /// Creates a keeper that opens the microphone per call without retaining it across calls.
    fn from(source: Box<dyn MicrophoneSource>) -> Self {
        Self::new(source)
    }
}

impl<S: MicrophoneSource + 'static> From<Box<S>> for MicKeeper {
    fn from(source: Box<S>) -> Self {
        Self::new(source)
    }
}

/// How long one read waits for sound, ms.
const READ_WAIT_MS: u32 = 100;
/// Duration of empty reads before treating the microphone as stalled, in milliseconds.
const STALL_MS: u64 = 3_000;

/// The languages the model knows.
const MODEL_LANGUAGES: [&str; 7] = ["en", "de", "fr", "es", "it", "nl", "pl"];

/// The model's code of a BCP 47 tag (`de-DE` is `de`), `None` for a language it does not know or
/// for the system's (empty): the engine then detects it.
#[must_use]
pub fn model_language(tag: &str) -> Option<&'static str> {
    let primary = tag.trim().split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
    MODEL_LANGUAGES.iter().copied().find(|code| *code == primary)
}

/// The file name of the engine library on `os` (`macos`, `linux`, `windows`, ...).
#[must_use]
pub fn engine_file_name(os: &str) -> &'static str {
    match os {
        "macos" | "ios" => "libcactus.dylib",
        "windows" => "libcactus.dll",
        _ => "libcactus.so",
    }
}

/// The model's file name.
pub const MODEL_FILE_NAME: &str = "whistle.cact";

/// Where the two files are looked for when the app names none, folders in order: the `speech` folder next to the
/// executable, and for a macOS app also next to the executable and in `Resources` (`Contents/MacOS/..`).
///
/// An engine that lies loose beside another program is not taken: a program that was started from the Downloads folder
/// would run a `libcactus.dll` that a web page saved there.
#[must_use]
pub fn default_places(exe_dir: &Path) -> Vec<PathBuf> {
    let speech = exe_dir.join("speech");
    if exe_dir.ends_with("Contents/MacOS") {
        vec![exe_dir.to_path_buf(), speech, exe_dir.join("../Resources"), exe_dir.join("../Resources/speech")]
    } else {
        vec![speech]
    }
}

/// The first of `places` that holds `name`.
fn find_in(places: &[PathBuf], name: &str) -> Option<PathBuf> {
    places.iter().map(|folder| folder.join(name)).find(|path| path.is_file())
}

/// The built-in recognizer.
pub struct Builtin {
    state: State,
    /// The microphone, opened for a call and kept for the next one for as long as the session says.
    keeper: MicKeeper,
    tuning: Tuning,
    /// What the model is asked to favour, kept to the limits; its words are marked in an answer.
    vocabulary: Vocabulary,
    /// The quietest the room was in the last call: the next call starts from it.
    floor: f32,
    /// Where the model is fetched to when it is not next to the program (set by the session); a
    /// recognizer without one only looks in the default places.
    store: Option<ModelStore>,
}

impl std::fmt::Debug for Builtin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = match &self.state {
            State::Ready(_) => "ready".to_string(),
            State::Refused(message) => format!("refused: {message}"),
            State::Discover(_) => "to be discovered".to_string(),
        };
        f.debug_struct("Builtin")
            .field("state", &state)
            .field("vocabulary", &self.vocabulary)
            .field("keeper", &self.keeper)
            .finish_non_exhaustive()
    }
}

enum State {
    /// Registered and loaded.
    Ready(Box<dyn Engine>),
    /// Not usable, and why (a sentence for the user).
    Refused(String),
    /// Uninitialized state; files are searched near `exe_dir` on first use.
    Discover(Option<PathBuf>),
}

impl Builtin {
    /// Creates a refused recognizer explaining how to register the built-in files.
    #[must_use]
    pub fn not_set_up(microphone: impl Into<MicKeeper>) -> Self {
        Self::refused(
            microphone,
            format!(
                "the built-in recognizer has no model: register {MODEL_FILE_NAME} and the speech engine \
                 library ({}) with set_builtin_files at the start (scripts/fetch_whistle.sh fetches them)",
                engine_file_name(std::env::consts::OS)
            ),
        )
    }

    /// A recognizer that looks for the files next to the executable (`exe_dir`) when it is first
    /// needed and refuses, saying where it looked, when they are not there.
    #[must_use]
    pub fn discover(exe_dir: Option<PathBuf>, microphone: impl Into<MicKeeper>, tuning: Tuning) -> Self {
        Self {
            state: State::Discover(exe_dir),
            keeper: microphone.into(),
            tuning,
            vocabulary: Vocabulary::default(),
            floor: 0.0004,
            store: None,
        }
    }

    /// A recognizer that cannot listen, for `message`.
    #[must_use]
    pub fn refused(microphone: impl Into<MicKeeper>, message: String) -> Self {
        Self {
            state: State::Refused(message),
            keeper: microphone.into(),
            tuning: Tuning::default(),
            vocabulary: Vocabulary::default(),
            floor: 0.0004,
            store: None,
        }
    }

    /// The same recognizer, with a model store: when the model is not next to the program it is the
    /// store's file, and the store fetches it as its policy says.
    #[must_use]
    pub fn with_store(mut self, store: ModelStore) -> Self {
        self.store = Some(store);
        self
    }

    /// Creates a recognizer from `engine` and `model` bytes.
    ///
    /// # Errors
    /// Returns [`Failure`] (`ModelRejected`) if the model exceeds size limits or fails to load.
    pub fn with_engine(
        mut engine: Box<dyn Engine>,
        model: &[u8],
        microphone: impl Into<MicKeeper>,
        tuning: Tuning,
    ) -> Result<Self, Failure> {
        if model.len() as u64 > tuning.max_model_bytes {
            return Err(Failure {
                status: BuiltinStatus::ModelRejected,
                message: format!(
                    "the model is {} bytes, more than the {} bytes taken",
                    model.len(),
                    tuning.max_model_bytes
                ),
            });
        }
        engine.set_threads(tuning.threads);
        engine.load(model).map_err(|why| Failure {
            status: BuiltinStatus::ModelRejected,
            message: format!("the speech engine does not take the model: {why}"),
        })?;
        Ok(Self {
            state: State::Ready(engine),
            keeper: microphone.into(),
            tuning,
            vocabulary: Vocabulary::default(),
            floor: 0.0004,
            store: None,
        })
    }

    /// The engine library at `engine_path` (empty: looked for in the default places of `exe_dir`,
    /// and in the process itself when the app linked it).
    fn open_engine(engine_path: &str, exe_dir: Option<&Path>) -> Result<Box<dyn Engine>, Failure> {
        if !engine_path.trim().is_empty() {
            return Ok(Box::new(
                CactusEngine::open(Path::new(engine_path.trim())).map_err(engine_failure)?,
            ));
        }
        Self::default_engine(exe_dir)
    }

    /// The engine when the app names no library: the one the program linked (a build of one's own
    /// with the vendor's static library, the only way on iOS).
    #[cfg(feature = "speech-engine-static")]
    // One signature for both versions of this function: the one that looks for a library can fail.
    #[allow(clippy::unnecessary_wraps)]
    fn default_engine(_exe_dir: Option<&Path>) -> Result<Box<dyn Engine>, Failure> {
        Ok(Box::new(LinkedEngine::new()))
    }

    /// The engine when the app names no library: the library in the default places of `exe_dir`, or
    /// the engine in the process when the app linked it by hand.
    #[cfg(not(feature = "speech-engine-static"))]
    fn default_engine(exe_dir: Option<&Path>) -> Result<Box<dyn Engine>, Failure> {
        let places = exe_dir.map(default_places).unwrap_or_default();
        let name = engine_file_name(std::env::consts::OS);
        match find_in(&places, name) {
            Some(path) => Ok(Box::new(CactusEngine::open(&path).map_err(engine_failure)?)),
            None => match CactusEngine::this() {
                Ok(engine) => Ok(Box::new(engine)),
                Err(_) => Err(Failure {
                    status: BuiltinStatus::EngineMissing,
                    message: format!(
                        "no speech engine library: {name} was not found in {} and the program has not linked it",
                        describe_places(&places)
                    ),
                }),
            },
        }
    }

    /// The model file at `model_path` (empty: looked for in the default places of `exe_dir`, then
    /// among the files of `store`), read, when it is not larger than the limit.
    fn read_model(
        model_path: &str,
        exe_dir: Option<&Path>,
        store: Option<&ModelStore>,
        tuning: &Tuning,
    ) -> Result<Vec<u8>, Failure> {
        let places = exe_dir.map(default_places).unwrap_or_default();
        let file = if model_path.trim().is_empty() {
            match (find_in(&places, MODEL_FILE_NAME), store) {
                (Some(file), _) => file,
                // Not next to the program: the store's file; a call that needs the model asks the store, whose
                // policy decides whether it fetches it, and its state says why there is none yet.
                (None, Some(store)) => {
                    let state = store.request();
                    state.path.ok_or(Failure { status: BuiltinStatus::ModelMissing, message: state.message })?
                }
                (None, None) => {
                    return Err(Failure {
                        status: BuiltinStatus::ModelMissing,
                        message: format!(
                            "no speech model: {MODEL_FILE_NAME} was not found in {}",
                            describe_places(&places)
                        ),
                    })
                }
            }
        } else {
            PathBuf::from(model_path.trim())
        };
        let size = std::fs::metadata(&file).map_err(|e| Failure {
            status: BuiltinStatus::ModelMissing,
            message: format!("the speech model {} cannot be read: {e}", file.display()),
        })?;
        if size.len() > tuning.max_model_bytes {
            return Err(Failure {
                status: BuiltinStatus::ModelRejected,
                message: format!(
                    "the speech model {} is {} bytes, more than the {} bytes taken",
                    file.display(),
                    size.len(),
                    tuning.max_model_bytes
                ),
            });
        }
        std::fs::read(&file).map_err(|e| Failure {
            status: BuiltinStatus::ModelMissing,
            message: format!("the speech model {} cannot be read: {e}", file.display()),
        })
    }

    /// Loads the engine library and model file from `engine_path` and `model_path` (falling back to `exe_dir` defaults or an already-linked engine when empty).
    ///
    /// # Errors
    /// Returns [`Failure`] describing missing or incompatible files.
    pub fn from_files(
        engine_path: &str,
        model_path: &str,
        exe_dir: Option<&Path>,
        microphone: impl Into<MicKeeper>,
        tuning: Tuning,
    ) -> Result<Self, Failure> {
        Self::from_files_with_store(engine_path, model_path, exe_dir, None, microphone, tuning)
    }

    /// Like [`Self::from_files`], also checking `store` when `model_path` is empty.
    ///
    /// # Errors
    /// Returns [`Failure`] describing missing or incompatible files.
    pub fn from_files_with_store(
        engine_path: &str,
        model_path: &str,
        exe_dir: Option<&Path>,
        store: Option<&ModelStore>,
        microphone: impl Into<MicKeeper>,
        tuning: Tuning,
    ) -> Result<Self, Failure> {
        let engine = Self::open_engine(engine_path, exe_dir)?;
        let bytes = Self::read_model(model_path, exe_dir, store, &tuning)?;
        Self::with_engine(engine, &bytes, microphone, tuning)
    }

    /// Loads the engine from `engine_path` with in-memory `model` bytes.
    ///
    /// # Errors
    /// Returns [`Failure`] describing missing or incompatible files.
    pub fn from_engine_and_bytes(
        engine_path: &str,
        model: &[u8],
        exe_dir: Option<&Path>,
        microphone: impl Into<MicKeeper>,
        tuning: Tuning,
    ) -> Result<Self, Failure> {
        let engine = Self::open_engine(engine_path, exe_dir)?;
        Self::with_engine(engine, model, microphone, tuning)
    }

    /// Attempts one-time discovery loading, transitioning to `Ready` or `Refused` (unless the model is pending consent/download in `store`, keeping `Discover` and returning its status message).
    fn load_discovered(&mut self) -> Option<String> {
        let State::Discover(exe_dir) = &self.state else {
            return None;
        };
        let loaded = Self::open_engine("", exe_dir.as_deref()).and_then(|mut engine| {
            let bytes = Self::read_model("", exe_dir.as_deref(), self.store.as_ref(), &self.tuning)?;
            if bytes.len() as u64 > self.tuning.max_model_bytes {
                return Err(Failure {
                    status: BuiltinStatus::ModelRejected,
                    message: "the speech model is larger than the limit".to_string(),
                });
            }
            engine.set_threads(self.tuning.threads);
            engine.load(&bytes).map_err(|why| Failure {
                status: BuiltinStatus::ModelRejected,
                message: format!("the speech engine does not take the model: {why}"),
            })?;
            Ok(engine)
        });
        match loaded {
            Ok(engine) => {
                self.state = State::Ready(engine);
                None
            }
            Err(failure) if failure.status == BuiltinStatus::ModelMissing && self.store.is_some() => Some(failure.message),
            Err(failure) => {
                self.state = State::Refused(failure.message);
                None
            }
        }
    }

    /// The words the model should favour (names, jargon): at most the limit, each kept to its
    /// length. Answers the word about what was cut. The words of an answer that are among them
    /// are marked `biased`.
    pub fn set_keywords(&mut self, words: &[String]) -> Option<String> {
        let (given, note) = Vocabulary::from_words(words, self.tuning.max_keywords, self.tuning.max_keyword_chars);
        // The model cannot write a compound (`CssError` came out in none of three voices) but writes
        // its words right when it is given them: an identifier is sent with its spoken parts.
        let (sent, left_out) = given.with_spoken_parts(self.tuning.max_keywords);
        self.vocabulary = sent;
        let note = note.or_else(|| {
            left_out.then(|| {
                format!(
                    "the vocabulary was cut to {} words (the spoken parts of identifiers are sent too and count)",
                    self.tuning.max_keywords
                )
            })
        });
        note.map(|note| format!("{}: {note}", Kind::Builtin.describe()))
    }
}

impl Builtin {
    /// Whether the program has the engine in it without a library to look for: the build links the
    /// static one, or the app linked `libcactus.a` by hand.
    fn engine_is_linked() -> bool {
        cfg!(feature = "speech-engine-static") || CactusEngine::this().is_ok()
    }
}

fn engine_failure(error: EngineError) -> Failure {
    Failure {
        status: match error {
            EngineError::NotLoaded { .. } => BuiltinStatus::EngineMissing,
            EngineError::Incompatible { .. } => BuiltinStatus::EngineIncompatible,
        },
        message: error.describe(),
    }
}

fn describe_places(places: &[PathBuf]) -> String {
    if places.is_empty() {
        "no folder (the executable's folder is unknown)".to_string()
    } else {
        places.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
    }
}

impl Recognizer for Builtin {
    fn kind(&self) -> Kind {
        Kind::Builtin
    }

    fn label(&self) -> String {
        "Whistle (built-in)".to_string()
    }

    fn readiness(&mut self) -> Readiness {
        match &self.state {
            State::Ready(_) => Readiness::Ready,
            State::Refused(message) => Readiness::Refused {
                outcome: Outcome::Unavailable,
                message: message.clone(),
            },
            // Without loading anything: are the files there? The model may be the store's.
            State::Discover(exe_dir) => {
                let places = exe_dir.as_deref().map(default_places).unwrap_or_default();
                let engine = find_in(&places, engine_file_name(std::env::consts::OS)).is_some() || Self::engine_is_linked();
                let model = find_in(&places, MODEL_FILE_NAME).is_some();
                if engine && model {
                    return Readiness::Ready;
                }
                // Check store readiness without triggering a download during status queries.
                if engine {
                    if let Some(store) = &self.store {
                        let state = store.state();
                        return if state.phase == ModelPhase::Present {
                            Readiness::Ready
                        } else {
                            Readiness::Refused { outcome: Outcome::Unavailable, message: state.message }
                        };
                    }
                }
                Readiness::Refused {
                    outcome: Outcome::Unavailable,
                    message: format!(
                        "the built-in recognizer is not set up: {} was not found in {} (register the files with \
                         set_builtin_files; scripts/fetch_whistle.sh fetches them)",
                        if !engine { engine_file_name(std::env::consts::OS) } else { MODEL_FILE_NAME },
                        describe_places(&places)
                    ),
                }
            }
        }
    }

    fn warm(&self) -> bool {
        matches!(self.state, State::Ready(_))
    }

    fn set_vocabulary(&mut self, words: &[String]) -> Option<String> {
        self.set_keywords(words)
    }

    fn listen(&mut self, call: &Listen<'_>) -> Answer {
        // One utterance of the stream: its first final, or why there is none. A cancel of the call is
        // a stop of the stream (the speech so far is answered, the microphone is let go).
        let first: std::cell::RefCell<Option<Answer>> = std::cell::RefCell::new(None);
        let options = StreamOptions {
            partials: false,
            // A call keeps the end-point it was measured with (a stream's default is shorter).
            endpoint_ms: self.tuning.vad.hangover_ms,
            max_ms: 0,
            max_utterances: 1,
            // A call hears all the microphone kept: speech that began before the call is not cut.
            pre_roll_ms: PREROLL_MS,
        };
        let never = || false;
        let mut one = *call;
        one.cancel = &never;
        let ended = self.run_stream(
            &one,
            &options,
            &|| (call.cancel)(),
            &|kind, answer| {
                if kind == EventKind::Final {
                    *first.borrow_mut() = Some(answer);
                }
            },
            false,
        );
        match first.into_inner() {
            Some(answer) => answer,
            None if matches!(ended.outcome, Outcome::Heard | Outcome::NothingHeard) => {
                Answer::none(Outcome::NothingHeard, "nothing was said")
            }
            None => ended,
        }
    }

    fn listen_stream(
        &mut self,
        call: &Listen<'_>,
        options: &StreamOptions,
        stop: &dyn Fn() -> bool,
        emit: &dyn Fn(EventKind, Answer),
    ) -> Answer {
        self.run_stream(call, options, stop, emit, true)
    }

    fn takes_feeds(&self) -> bool {
        true
    }

    fn listen_feeds(
        &mut self,
        call: &Listen<'_>,
        feeds: &FeedSet,
        options: &StreamOptions,
        stop: &dyn Fn() -> bool,
        emit: &dyn Fn(EventKind, &str, Answer),
    ) -> Answer {
        self.run_feeds(call, feeds, options, stop, emit)
    }
}

/// How often a growing utterance is decoded for a partial, ms of audio.
const PARTIAL_EVERY_MS: u64 = 500;
/// The least speech worth a partial, ms.
const PARTIAL_MIN_MS: u64 = 300;
/// A partial may cost this many times its own length of the time between two: at most a fifth of
/// the stream thread's time goes to partials.
const PARTIAL_BUDGET: u64 = 4;
/// How long a room without speech is before a stream says so, ms of audio.
const QUIET_MS: u64 = 3_000;
/// The longest utterance, ms of speech: the model takes 30 s, a longer one is cut here.
const MAX_UTTERANCE_MS: u64 = 25_000;
/// What a pause that ends an utterance may be asked to be, ms.
const MIN_ENDPOINT_MS: u32 = 200;
const MAX_ENDPOINT_MS: u32 = 3_000;

impl Builtin {
    /// What the engine makes of one utterance, with the words of the vocabulary marked: `Ok(None)`
    /// when it hears no words in it, `Err` with the answer that says why it could not.
    fn decode(&mut self, segment: &audio::Segment, code: &str, audio_began_unix_ms: u64) -> Result<Option<Answer>, Answer> {
        let State::Ready(engine) = &mut self.state else {
            return Err(Answer::none(Outcome::Unavailable, "the built-in recognizer is not set up"));
        };
        let reply = engine
            .transcribe(&segment.samples, code, &self.vocabulary.joined())
            .map_err(|why| Answer::none(Outcome::Failed, &format!("the speech engine failed: {why}")))?;
        let transcript = super::json::transcript(&reply).map_err(|why| {
            Answer::none(Outcome::Failed, &format!("the speech engine's answer could not be read: {why}"))
        })?;
        if transcript.text.is_empty() {
            return Ok(None);
        }
        let mut words = transcript.words;
        self.vocabulary.mark(&mut words);
        let mut answer = Answer::heard_words(words, &transcript.language, audio_began_unix_ms + segment.start_ms);
        answer.text = transcript.text;
        Ok(Some(answer))
    }

    /// Streams utterances using the end-pointer, emitting partials and finals until `stop`, `call.cancel`, timeout, or failure (`keep_on_stop` controls mic retention).
    fn run_stream(
        &mut self,
        call: &Listen<'_>,
        options: &StreamOptions,
        stop: &dyn Fn() -> bool,
        emit: &dyn Fn(EventKind, Answer),
        keep_on_stop: bool,
    ) -> Answer {
        if let Some(message) = self.load_discovered() {
            return Answer::none(Outcome::Unavailable, &message);
        }
        if let State::Refused(message) = &self.state {
            return Answer::none(Outcome::Unavailable, message);
        }
        let began_unix_ms = call.clock.unix_ms();
        let mut lease = match self.keeper.acquire() {
            Ok(lease) => lease,
            Err((outcome, message)) => return Answer::none(outcome, &message),
        };
        lease.trim_preroll(options.pre_roll_ms);
        let rate = lease.rate();
        let mut resampler = Resampler::new(rate);
        let mut vad = self.tuning.vad;
        vad.hangover_ms = if options.endpoint_ms > 0 { options.endpoint_ms } else { STREAM_ENDPOINT_MS }
            .clamp(MIN_ENDPOINT_MS, MAX_ENDPOINT_MS);
        let mut endpointer = Endpointer::with_floor(vad, self.floor);
        // What came in while nobody listened (a kept microphone) is heard first, and does not use up
        // the time the caller asked for.
        let preroll = std::mem::take(&mut lease.preroll);
        let preroll_ms = preroll.len() as u64 * 1000 / u64::from(rate.max(1));
        let budget_ms = u64::from(call.timeout_ms) + preroll_ms;
        // The audio began `preroll_ms` before the call did (what a kept microphone heard in between).
        let audio_began_unix_ms = began_unix_ms.saturating_sub(preroll_ms);
        let (code, mut note) = match (model_language(call.language), call.language.trim().is_empty()) {
            (Some(code), _) => (code, None),
            (None, true) => ("", None),
            (None, false) => (
                "",
                Some(format!(
                    "the built-in model does not know {}: the language was detected",
                    call.language.trim()
                )),
            ),
        };
        let mut raw = Vec::new();
        let mut last_sound_at = call.clock.now_ms();
        let mut flowed = false;
        if lease.warm {
            // The microphone was open before the call: its sound is flowing already.
            flowed = true;
            (call.flowing)();
        }
        let mut progress = if preroll.is_empty() {
            Progress::Waiting
        } else {
            endpointer.push(&resampler.process(&preroll))
        };
        let mut lease = Some(lease);
        let mut finals = 0u32;
        let mut last_partial_at = 0u64;
        let mut partial_cost_ms = 0u64;
        let mut quiet_since = 0u64;
        let mut cancelled = false;
        let mut engine_failed = false;
        let mut failure: Option<Answer> = None;
        let final_answer = |this: &mut Self, segment: audio::Segment, note: &mut Option<String>| -> Result<(), Answer> {
            match this.decode(&segment, code, audio_began_unix_ms)? {
                Some(mut answer) => {
                    if let Some(note) = note.take() {
                        answer.message = note;
                    }
                    emit(EventKind::Final, answer);
                }
                None => emit(EventKind::Quiet, Answer::none(Outcome::NothingHeard, "nothing was said")),
            }
            Ok(())
        };
        'stream: loop {
            // An utterance that ended: its final, and the next one begins.
            while progress == Progress::Done {
                let segment = endpointer.take();
                endpointer.next_utterance();
                quiet_since = endpointer.elapsed_ms();
                last_partial_at = 0;
                if let Some(segment) = segment {
                    finals += 1;
                    let last = options.max_utterances > 0 && finals >= options.max_utterances;
                    if last {
                        // The microphone is given back before the (heavier) transcription starts.
                        self.floor = endpointer.noise_floor();
                        if let Some(lease) = lease.take() {
                            lease.finish(true);
                        }
                    }
                    if let Err(answer) = final_answer(self, segment, &mut note) {
                        engine_failed = true;
                        failure = Some(answer);
                        break 'stream;
                    }
                    if last {
                        break 'stream;
                    }
                }
                progress = endpointer.push(&[]);
            }
            if (call.cancel)() {
                cancelled = true;
                break;
            }
            if stop() || endpointer.elapsed_ms() >= budget_ms {
                break;
            }
            if progress == Progress::Speaking && endpointer.speech_ms() >= MAX_UTTERANCE_MS {
                // Too long for the model: what there is is an utterance, the rest is the next.
                let segment = endpointer.finish();
                endpointer.next_utterance();
                progress = Progress::Waiting;
                quiet_since = endpointer.elapsed_ms();
                last_partial_at = 0;
                if let Some(segment) = segment {
                    finals += 1;
                    if let Err(answer) = final_answer(self, segment, &mut note) {
                        engine_failed = true;
                        failure = Some(answer);
                        break;
                    }
                    if options.max_utterances > 0 && finals >= options.max_utterances {
                        break;
                    }
                }
                continue;
            }
            raw.clear();
            let Some(held) = lease.as_mut() else {
                break;
            };
            if let Err(why) = held.microphone().read(&mut raw, READ_WAIT_MS) {
                failure = Some(Answer::none(Outcome::Failed, &format!("the microphone failed: {why}")));
                break;
            }
            if raw.is_empty() {
                call.clock.sleep_ms(10);
                if call.clock.now_ms().saturating_sub(last_sound_at) > STALL_MS {
                    failure = Some(Answer::none(Outcome::Failed, "the microphone delivers no sound"));
                    break;
                }
                continue;
            }
            last_sound_at = call.clock.now_ms();
            if !flowed {
                // The first sound of this call: a UI may say "speak now".
                flowed = true;
                (call.flowing)();
            }
            progress = endpointer.push(&resampler.process(&raw));
            if progress == Progress::Speaking
                && options.partials
                && endpointer.speech_ms() >= PARTIAL_MIN_MS
                && endpointer.elapsed_ms() >= last_partial_at + PARTIAL_EVERY_MS.max(partial_cost_ms * PARTIAL_BUDGET)
            {
                if let Some(segment) = endpointer.peek() {
                    let began = call.clock.now_ms();
                    last_partial_at = endpointer.elapsed_ms();
                    match self.decode(&segment, code, audio_began_unix_ms) {
                        Ok(Some(answer)) => emit(EventKind::Partial, answer),
                        Ok(None) => {}
                        Err(answer) => {
                            engine_failed = true;
                            failure = Some(answer);
                            break;
                        }
                    }
                    partial_cost_ms = call.clock.now_ms().saturating_sub(began);
                }
            } else if progress == Progress::Waiting && endpointer.elapsed_ms().saturating_sub(quiet_since) >= QUIET_MS {
                quiet_since = endpointer.elapsed_ms();
                emit(EventKind::Quiet, Answer::none(Outcome::NothingHeard, "nothing was said"));
            }
        }
        // Flush any remaining speech unless cancelled or the engine failed; retain the mic only when uncancelled and allowed.
        let tail = if cancelled || engine_failed { None } else { endpointer.finish() };
        self.floor = endpointer.noise_floor();
        if let Some(lease) = lease.take() {
            if failure.is_some() {
                drop(lease);
            } else {
                lease.finish(!cancelled && (keep_on_stop || !stop()));
            }
        }
        if let Some(segment) = tail {
            finals += 1;
            if let Err(answer) = final_answer(self, segment, &mut note) {
                failure.get_or_insert(answer);
            }
        }
        failure.unwrap_or_else(|| Answer::none(if finals > 0 { Outcome::Heard } else { Outcome::NothingHeard }, ""))
    }
}

#[cfg(test)]
#[path = "builtin_test.rs"]
mod builtin_test;

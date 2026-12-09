//! Recognizer trait and result types shared by platform, built-in, and scripted recognizers (`std`-only).

use std::{
    sync::Arc,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use super::feed::FeedSet;

/// Which recognizer. The order of the chain is the order of this list for a platform:
/// native first, then the built-in one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// The platform's own: `SFSpeechRecognizer`, WinRT, Android's, none on Linux.
    Native,
    /// The small model the app provides (Whistle through the Cactus engine).
    Builtin,
    /// A script: a test's or a headless run's stand-in.
    Scripted,
}

impl Kind {
    /// What a message calls it.
    #[must_use]
    pub const fn describe(self) -> &'static str {
        match self {
            Self::Native => "the system's recognizer",
            Self::Builtin => "the built-in recognizer",
            Self::Scripted => "the scripted recognizer",
        }
    }
}

/// Single recognized word with audio timestamps.
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub text: String,
    /// Milliseconds from the start of the audio.
    pub start_ms: u32,
    pub end_ms: u32,
    /// How sure the recognizer is of this word, 0 to 1.
    pub probability: f32,
    /// True if this word was boosted via vocabulary; consumers should not treat lower probabilities on biased words as low confidence.
    pub biased: bool,
}

impl Word {
    #[must_use]
    pub fn new(text: &str, start_ms: u32, end_ms: u32, probability: f32) -> Self {
        Self {
            text: text.to_string(),
            start_ms,
            end_ms,
            probability,
            biased: false,
        }
    }
}

/// How one try ended: the same five as the public `HeardStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Outcome {
    /// Something was understood.
    Heard,
    /// Listening window elapsed with no speech detected.
    NothingHeard,
    /// The user (or an administrator) said no to the microphone or to speech recognition.
    Denied,
    /// There is no recognizer here, or it is not set up: the message says what is missing.
    Unavailable,
    /// The recognizer broke: the message says how.
    Failed,
}

/// What one recognizer answered to one call.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub outcome: Outcome,
    /// What was understood (empty unless `Heard`).
    pub text: String,
    /// Human-readable reason when no speech was heard (empty on plain `Heard`).
    pub message: String,
    /// How sure the recognizer is, 0 to 1 (0 where it does not say).
    pub confidence: f32,
    /// The words with their times, where the recognizer says them (empty where it does not).
    pub words: Vec<Word>,
    /// Recognized BCP 47 language tag (empty if unknown).
    pub language: String,
    /// When the audio began, in milliseconds since the Unix epoch: with a word's time it gives
    /// the moment the word was said.
    pub started_unix_ms: u64,
}

impl Answer {
    /// An answer without text.
    #[must_use]
    pub fn none(outcome: Outcome, message: &str) -> Self {
        Self {
            outcome,
            text: String::new(),
            message: message.to_string(),
            confidence: 0.0,
            words: Vec::new(),
            language: String::new(),
            started_unix_ms: 0,
        }
    }

    /// What was understood, as words: the text is the words with single spaces, the confidence
    /// their mean probability.
    #[must_use]
    pub fn heard_words(words: Vec<Word>, language: &str, started_unix_ms: u64) -> Self {
        let text = words
            .iter()
            .map(|w| w.text.trim())
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let confidence = if words.is_empty() {
            0.0
        } else {
            words.iter().map(|w| clamp01(w.probability)).sum::<f32>() / words.len() as f32
        };
        Self {
            outcome: Outcome::Heard,
            text,
            message: String::new(),
            confidence,
            words,
            language: language.to_string(),
            started_unix_ms,
        }
    }
}

/// A probability or confidence kept to 0..1 (not-a-number is 0).
#[must_use]
pub fn clamp01(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// What tells the time and waits: the wall clock of a real run, a clock the test moves by hand.
pub trait Clock: Send + Sync {
    /// Milliseconds since the clock began (only differences mean anything).
    fn now_ms(&self) -> u64;
    /// Milliseconds since the Unix epoch.
    fn unix_ms(&self) -> u64;
    /// Waits `ms`.
    fn sleep_ms(&self, ms: u64);
}

/// The wall clock.
#[derive(Debug, Clone, Copy)]
pub struct SystemClock {
    began: Instant,
}

impl SystemClock {
    #[must_use]
    pub fn new() -> Self {
        Self { began: Instant::now() }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.began.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn unix_ms(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
    }

    fn sleep_ms(&self, ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

/// How often a wait looks at the cancel flag, ms.
pub const WAIT_SLICE_MS: u64 = 20;

/// What a recognizer is asked to do: listen for up to `timeout_ms` in `language`.
#[derive(Clone, Copy)]
pub struct Listen<'a> {
    /// A BCP 47 tag, or empty for the system's language.
    pub language: &'a str,
    /// The time to listen, already kept to the limits.
    pub timeout_ms: u32,
    pub clock: &'a dyn Clock,
    /// Whether the caller wants the call to end now.
    pub cancel: &'a dyn Fn() -> bool,
    /// Invoked once when audio begins flowing to the recognizer (not called if mic access is denied).
    pub flowing: &'a dyn Fn(),
}

impl std::fmt::Debug for Listen<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Listen")
            .field("language", &self.language)
            .field("timeout_ms", &self.timeout_ms)
            .finish_non_exhaustive()
    }
}

impl Listen<'_> {
    /// Waits `ms` on the clock, looking at the cancel flag between slices; returns the time
    /// waited, which is less than `ms` only when the call was cancelled.
    pub fn wait(&self, ms: u64) -> u64 {
        let mut waited = 0;
        while waited < ms {
            if (self.cancel)() {
                break;
            }
            let slice = WAIT_SLICE_MS.min(ms - waited);
            self.clock.sleep_ms(slice);
            waited += slice;
        }
        waited
    }
}

/// What a stream reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EventKind {
    /// Sound reaches the recognizer: the first event of a stream that could listen.
    Ready,
    /// What the utterance that is going on has come to so far.
    Partial,
    /// An utterance is over: its text and its words with their times.
    Final,
    /// A stretch of the room without speech.
    Quiet,
    /// Stream ended; `answer` reports the final outcome.
    Ended,
}

/// One thing a stream reports.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub kind: EventKind,
    /// Milliseconds since the stream began.
    pub at_ms: u64,
    /// What was heard (a partial: so far; a final: the utterance; an end: why and how).
    pub answer: Answer,
    /// Who gave it.
    pub by: Option<Kind>,
    /// Who was speaking: the label of the feed the sound came from (empty for a microphone).
    pub source: String,
}

/// Default silence duration (ms) that ends an utterance in a stream.
///
/// Measured on the built-in model (12 English 4 s clips, 12 German 18 s paragraphs): 600 ms
/// reaches the lowest English WER (5.8%) with minimal splitting; callers dictating long German
/// prose should prefer 800-1000 ms (15.5% / 13.3% vs. 17.2% at 600 ms). Single-call `listen` uses 800 ms.
pub const STREAM_ENDPOINT_MS: u32 = 600;

/// What a stream is asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamOptions {
    /// Report what an utterance has come to while it goes on.
    pub partials: bool,
    /// How long a pause ends an utterance, ms, kept to 200 .. 3000 (0: [`STREAM_ENDPOINT_MS`]).
    pub endpoint_ms: u32,
    /// How long the stream runs at most, ms (0: as long as the limits allow).
    pub max_ms: u32,
    /// How many utterances end the stream (0: until it is stopped or its time is up).
    pub max_utterances: u32,
    /// How much of what an open microphone heard before the stream began is handed to it, ms, at
    /// most the 2 s the microphone keeps (0: none). See [`STREAM_PRE_ROLL_MS`].
    pub pre_roll_ms: u32,
}

/// Default pre-roll audio (ms) handed from the mic's 2 s rolling buffer to capture speech immediately preceding stream start.
pub const STREAM_PRE_ROLL_MS: u32 = 1_000;

impl Default for StreamOptions {
    fn default() -> Self {
        Self {
            partials: true,
            endpoint_ms: 0,
            max_ms: 0,
            max_utterances: 0,
            pre_roll_ms: STREAM_PRE_ROLL_MS,
        }
    }
}

/// An answer that came sooner than this after the question was not waited for, ms.
const INSTANT_ANSWER_MS: u64 = 100;
/// How long the default stream pauses before it asks a recognizer that answered at once again, ms.
const INSTANT_ANSWER_PAUSE_MS: u64 = 250;

/// What a recognizer says about itself without listening.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Readiness {
    /// It can listen (it may ask the user for a permission first).
    Ready,
    /// It cannot, and why.
    Refused { outcome: Outcome, message: String },
}

/// Something that listens: the system's recognizer, the built-in model, a script.
pub trait Recognizer: Send {
    fn kind(&self) -> Kind;

    /// A name for a status line ("Speech framework", "Whistle").
    fn label(&self) -> String;

    /// Whether it can listen, asked without listening and without asking the user.
    fn readiness(&mut self) -> Readiness;

    /// Listens for up to `call.timeout_ms` and answers what was said. It looks at `call.cancel`
    /// at least every few hundred milliseconds and answers `NothingHeard` when it is set.
    fn listen(&mut self, call: &Listen<'_>) -> Answer;

    /// Streams utterances until `stop`, `call.cancel`, limits, or failure, invoking `call.flowing` and `emit`.
    ///
    /// Default implementation loops [`Self::listen`] (no partials); built-in and macOS native recognizers stream directly.
    fn listen_stream(
        &mut self,
        call: &Listen<'_>,
        options: &StreamOptions,
        stop: &dyn Fn() -> bool,
        emit: &dyn Fn(EventKind, Answer),
    ) -> Answer {
        let began = call.clock.now_ms();
        let budget = u64::from(call.timeout_ms);
        let mut finals = 0u32;
        loop {
            let used = call.clock.now_ms().saturating_sub(began);
            if stop() || (call.cancel)() || used >= budget || (options.max_utterances > 0 && finals >= options.max_utterances) {
                break;
            }
            let per_call = u32::try_from((budget - used).min(60_000)).unwrap_or(60_000).max(500);
            let asked = call.clock.now_ms();
            let answer = self.listen(&Listen {
                language: call.language,
                timeout_ms: per_call,
                clock: call.clock,
                cancel: call.cancel,
                flowing: call.flowing,
            });
            match answer.outcome {
                Outcome::Heard => {
                    finals += 1;
                    emit(EventKind::Final, answer);
                }
                Outcome::NothingHeard => emit(EventKind::Quiet, answer),
                _ => return answer,
            }
            // A `listen` that answers at once is not a microphone that waits for speech (a stand-in,
            // a recognizer that has a result ready): it is not asked again without a pause.
            if call.clock.now_ms().saturating_sub(asked) < INSTANT_ANSWER_MS {
                call.wait(INSTANT_ANSWER_PAUSE_MS);
            }
        }
        Answer::none(if finals > 0 { Outcome::Heard } else { Outcome::NothingHeard }, "")
    }

    /// Whether it can take sound that an app pushes ([`Self::listen_feeds`]) instead of listening to
    /// the microphone.
    fn takes_feeds(&self) -> bool {
        false
    }

    /// Recognizes the sound of `feeds`, one speaker after the other, until `stop`, `call.cancel`,
    /// the limits or a failure: `emit` gets the label of the feed with each event. A feed that was
    /// closed has its last utterance finished and is let go; feeds may be added while it runs.
    ///
    /// The default answers `Unavailable`: the recognizer listens to the device's microphone and
    /// has no way to be handed sound (a recognizer that can says so in [`Self::takes_feeds`]).
    fn listen_feeds(
        &mut self,
        _call: &Listen<'_>,
        _feeds: &FeedSet,
        _options: &StreamOptions,
        _stop: &dyn Fn() -> bool,
        _emit: &dyn Fn(EventKind, &str, Answer),
    ) -> Answer {
        Answer::none(
            Outcome::Unavailable,
            "this recognizer listens to the device's microphone and cannot take sound that is pushed to it",
        )
    }

    /// Whether it is initialised: its model is loaded, its recognizer made; what a first call
    /// would otherwise have to do first (a status, not a promise that a call will not wait).
    fn warm(&self) -> bool {
        false
    }

    /// Supplies vocabulary hints (names, jargon); returns a truncation notice if entries were dropped.
    fn set_vocabulary(&mut self, _words: &[String]) -> Option<String> {
        None
    }
}

/// The limits on what a caller may ask for: every input has a realistic least and most, a value
/// outside is kept to it and the answer says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Minimum listen duration (ms); shorter windows only capture transient clicks.
    pub min_listen_ms: u32,
    /// The longest time to listen in one call, ms.
    pub max_listen_ms: u32,
    /// The longest language tag.
    pub max_language_chars: usize,
    /// The longest a stream runs, ms: an hour.
    pub max_stream_ms: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            min_listen_ms: 500,
            max_listen_ms: 60_000,
            max_language_chars: 35,
            max_stream_ms: 3_600_000,
        }
    }
}

impl Limits {
    /// `ms` kept between the least and the most, and the word about it when it was changed.
    #[must_use]
    pub fn cap_listen_ms(&self, ms: u32) -> (u32, Option<String>) {
        if ms < self.min_listen_ms {
            (
                self.min_listen_ms,
                Some(format!(
                    "the listening time of {ms} ms is too short to hear anything: using {} ms",
                    self.min_listen_ms
                )),
            )
        } else if ms > self.max_listen_ms {
            (
                self.max_listen_ms,
                Some(format!(
                    "the listening time of {ms} ms is longer than one call may take: using {} ms",
                    self.max_listen_ms
                )),
            )
        } else {
            (ms, None)
        }
    }

    /// The language tag trimmed; one that is longer than any tag is not a tag, so the system's
    /// language is used, and the word about it.
    #[must_use]
    pub fn cap_language(&self, language: &str) -> (String, Option<String>) {
        let tag = language.trim();
        if tag.chars().count() > self.max_language_chars {
            (
                String::new(),
                Some(format!(
                    "the language tag is longer than {} characters: using the system's language",
                    self.max_language_chars
                )),
            )
        } else {
            (tag.to_string(), None)
        }
    }
}

/// A clock shared by a chain and its recognizers.
pub type SharedClock = Arc<dyn Clock>;

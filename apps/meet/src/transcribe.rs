//! Live transcription of a call, on this device.
//!
//! Nobody's voice is written down unless the person agreed on their own device ([`crate::transcript::Consent`]; the control
//! messages 10 and 11). The sound of a voice that agreed goes, as the call plays it, to a speech stream of its own
//! (`SpeechSession::start_feed_stream`: one feed per voice, one thread, one engine) and nowhere else. A voice that did not
//! agree never reaches a feed. The recognizer is the built-in one; a device that has none (the public build ships without it)
//! says so ([`Phase::Unavailable`]) and the call goes on.
//!
//! The call's timer takes the events out ([`Transcription::pump`]) and the finished utterances become lines of
//! `transcript.jsonl` ([`crate::transcript::Recorder`]). The whole file is written on the save thread after each line
//! ([`flush`]): a crash loses one line at most. Nothing here waits for the engine.
//!
//! The pieces that need no speech engine (which packets are new, what a line says, what the banner shows) are plain functions
//! and are tested without one.

use std::collections::BTreeMap;

use azul::{
    option::{OptionSpeechEvent, OptionSpeechWord},
    speech::{HeardStatus, SpeechEvent, SpeechEventKind, SpeechFeed, SpeechSession, SpeechStream, SpeechStreamOptions},
    vec::F32Vec,
};
use azul_localai::{limits::Limits, summary::parse_transcript};

use super::*;
use crate::direct::{EarlierText, VoiceAnswer};
use crate::transcript::{Appended, Consent, Recorder, Utterance};

/// How long a pause ends an utterance, ms: German prose is better at 800 and more (the stream's default is 600).
const ENDPOINT_MS: u32 = 800;
/// The longest label a feed takes is 64 characters; a name is cut to it here, so the file and the feed agree.
const MAX_LABEL_CHARS: usize = 64;

/// Whose sound it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Voice {
    /// This device's microphone.
    Me,
    /// A remote participant, by the key the call knows them by.
    Remote(u64),
}

impl Voice {
    /// The name the consent messages of this voice are kept under: `None` for this device's own voice.
    #[must_use]
    pub(crate) fn origin(self) -> Option<String> {
        match self {
            Voice::Me => None,
            Voice::Remote(key) => Some(key.to_string()),
        }
    }
}

/// Where the transcription stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Phase {
    /// Not transcribing.
    Idle,
    /// The stream was asked for and has not said that it listens.
    Starting,
    /// The stream listens.
    Listening,
    /// Nothing on this device takes a call's sound; the recognizer's own words, for the log.
    Unavailable(String),
}

/// One utterance of one voice, as the stream ended it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Said {
    /// The speaker's name: the label of the voice's feed.
    pub source: String,
    pub text: String,
    /// The language the recognizer used, or empty.
    pub language: String,
    /// When the audio began, ms since the Unix epoch.
    pub started_unix_ms: u64,
    /// The first word's start and the last word's end, ms from the audio's start (both 0 without words).
    pub first_ms: u32,
    pub last_ms: u32,
}

/// What the stream's events are, without the generated types.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ev {
    /// Sound reaches the recognizer.
    Ready,
    /// An utterance is over.
    Said(Said),
    /// The stream is over: whether it could listen at all, and its words.
    Ended { listened: bool, message: String },
}

/// A stream and the session it belongs to (the session must outlive the stream's thread), and the meeting its lines belong to.
struct Engine {
    /// First, so it is let go first: the session stays until the stream is done with it.
    stream: SpeechStream,
    #[allow(dead_code)]
    session: SpeechSession,
    meeting: String,
}

/// One voice's feed and the rate it was made for.
struct Lane {
    feed: SpeechFeed,
    rate: u32,
}

/// What one call has of transcription.
pub(crate) struct Transcription {
    consent: Consent,
    /// The button is on: this device writes the transcript.
    wants: bool,
    phase: Phase,
    engine: Option<Engine>,
    /// Streams that were told to stop and still hand over their last utterances.
    draining: Vec<Engine>,
    lanes: BTreeMap<Voice, Lane>,
    /// The newest packet number taken of each remote voice (a frame repeats the two before it).
    newest: BTreeMap<u64, u32>,
    recorder: Recorder,
    limits: Limits,
    /// `transcript.jsonl` as written so far.
    text: String,
    unsaved: bool,
    full: bool,
    /// The moment the recording began, ms since the Unix epoch, and the time the lines of an earlier visit already take.
    zero_unix_ms: u64,
    offset_us: u64,
    /// The meeting `text` belongs to (the folder of `transcript.jsonl`); empty before the first start.
    meeting: String,
    /// What the file of the call that goes on holds, by its meeting, while `text` is still the text of the call before.
    earlier: Option<(String, String)>,
    /// The call is over: what is left to finish is finished, then the state of the call is let go.
    left: bool,
    /// What the peers last heard of this device's consent.
    told: bool,
    /// When the streams were looked at last (`now_ms` of the call).
    polled_at: u64,
    /// The last lines, for the captions over the tiles: who, what, when they came.
    captions: std::collections::VecDeque<(String, String, std::time::Instant)>,
}

/// How many lines the captions show, how long a line stays, and its length at most (the end is kept).
const CAPTIONS: usize = 3;
const CAPTION_SECS: u64 = 9;
const CAPTION_CHARS: usize = 240;

impl Default for Transcription {
    fn default() -> Self {
        Self::new()
    }
}

impl Transcription {
    /// Nobody agreed, nothing runs.
    #[must_use]
    pub(crate) fn new() -> Self {
        let limits = Limits::DEFAULT;
        Self {
            consent: Consent::none(),
            wants: false,
            phase: Phase::Idle,
            engine: None,
            draining: Vec::new(),
            lanes: BTreeMap::new(),
            newest: BTreeMap::new(),
            recorder: Recorder::new(limits),
            limits,
            text: String::new(),
            unsaved: false,
            full: false,
            zero_unix_ms: 0,
            offset_us: 0,
            meeting: String::new(),
            earlier: None,
            left: false,
            told: false,
            polled_at: 0,
            captions: std::collections::VecDeque::new(),
        }
    }

    /// The last lines that are still worth reading: who, what.
    #[must_use]
    pub(crate) fn captions(&self) -> Vec<(String, String)> {
        self.captions
            .iter()
            .filter(|(_, _, at)| at.elapsed().as_secs() < CAPTION_SECS)
            .map(|(who, said, _)| (who.clone(), said.clone()))
            .collect()
    }

    /// `who` said `text`: a line of the captions.
    pub(crate) fn caption(&mut self, who: &str, text: &str) {
        while self.captions.len() >= CAPTIONS {
            self.captions.pop_front();
        }
        let skip = text.chars().count().saturating_sub(CAPTION_CHARS);
        self.captions.push_back((who.to_string(), text.chars().skip(skip).collect(), std::time::Instant::now()));
    }

    #[must_use]
    pub(crate) fn consent(&self) -> &Consent {
        &self.consent
    }

    /// This device writes the transcript.
    #[must_use]
    pub(crate) fn wants(&self) -> bool {
        self.wants
    }

    #[must_use]
    pub(crate) fn phase(&self) -> &Phase {
        &self.phase
    }

    /// The transcript file is full: nothing more is written.
    #[must_use]
    pub(crate) fn is_full(&self) -> bool {
        self.full
    }

    /// The person lets the others transcribe their voice, or no longer does.
    pub(crate) fn set_me(&mut self, on: bool) {
        self.consent.set_me(on);
        if !on {
            self.close_lane(Voice::Me);
        }
    }

    /// A consent message of a remote voice. True when what the call shows changed. A voice that said "off" is finished: what it
    /// was saying is delivered and its feed let go.
    pub(crate) fn peer_consent(&mut self, key: u64, kind: u8) -> bool {
        let origin = key.to_string();
        let before = self.consent.allows(Some(origin.as_str()));
        match self.consent.apply(&origin, kind) {
            Ok(Some(on)) => {
                if !on {
                    self.close_lane(Voice::Remote(key));
                }
                on != before
            }
            Ok(None) => false,
            Err(note) => {
                eprintln!("[azmeet] transcription: voice {key} not taken: {} of {}", note.asked, note.used);
                false
            }
        }
    }

    /// A participant left the call (or came back with new packet numbers): nothing of its voice is kept.
    pub(crate) fn forget_voice(&mut self, key: Option<u64>) {
        match key {
            Some(key) => {
                self.consent.forget(&key.to_string());
                self.close_lane(Voice::Remote(key));
                self.newest.remove(&key);
            }
            None => {
                let keys: Vec<u64> = self.lanes.keys().filter_map(|v| if let Voice::Remote(k) = v { Some(*k) } else { None }).collect();
                for key in keys {
                    self.close_lane(Voice::Remote(key));
                }
                self.newest.clear();
                let agreed: Vec<String> = self.consent.agreed().map(str::to_string).collect();
                for origin in agreed {
                    self.consent.forget(&origin);
                }
            }
        }
    }

    fn close_lane(&mut self, voice: Voice) {
        if let Some(lane) = self.lanes.remove(&voice) {
            lane.feed.close();
        }
    }

    /// The button: starts writing the transcript of `meeting`, or stops (the utterances that go on are finished first).
    pub(crate) fn toggle(&mut self, meeting: &str, now_unix_ms: u64) {
        if self.wants {
            self.stop();
        } else {
            self.start(meeting, now_unix_ms);
        }
    }

    /// Asks the recognizer for a stream. A device that has none answers within the next pump. The lines go to the file of `meeting`.
    pub(crate) fn start(&mut self, meeting: &str, now_unix_ms: u64) {
        if self.engine.is_some() || meeting.is_empty() {
            return;
        }
        if self.meeting != meeting {
            // Another meeting than the text in hand: nothing of the old one goes into the new file.
            if self.unsaved {
                eprintln!("[azmeet] transcript: lines of {} were not written when {meeting} began", self.meeting);
            }
            self.reset_text();
            self.meeting = meeting.to_string();
            self.resume_earlier();
        }
        self.left = false;
        if self.zero_unix_ms == 0 {
            self.zero_unix_ms = now_unix_ms;
        }
        self.wants = true;
        self.phase = Phase::Starting;
        self.engine = Some(start_engine(meeting));
    }

    /// Whether a stream that was told to stop still has its last utterances.
    #[must_use]
    pub(crate) fn is_finishing(&self) -> bool {
        !self.draining.is_empty()
    }

    /// Ends the stream after the utterances that go on; their lines arrive with the next pumps.
    pub(crate) fn stop(&mut self) {
        self.wants = false;
        let voices: Vec<Voice> = self.lanes.keys().copied().collect();
        for voice in voices {
            self.close_lane(voice);
        }
        if let Some(engine) = self.engine.take() {
            engine.stream.stop();
            self.draining.push(engine);
        }
        if !matches!(self.phase, Phase::Unavailable(_)) {
            self.phase = Phase::Idle;
        }
    }

    /// The call is over: the stream ends after its last utterances, and what the people agreed to ends with the call (they say it
    /// again in the next one). The text stays until the last lines are in and written ([`Transcription::pump`]).
    pub(crate) fn leave(&mut self) {
        self.stop();
        self.forget_voice(None);
        self.consent.set_me(false);
        self.told = false;
        self.left = true;
        self.earlier = None;
        self.phase = Phase::Idle;
    }

    /// The text and its clock are given up (the lines are in the file already, or the meeting changed).
    fn reset_text(&mut self) {
        self.text.clear();
        self.recorder = Recorder::new(self.limits);
        self.unsaved = false;
        self.full = false;
        self.zero_unix_ms = 0;
        self.offset_us = 0;
    }

    /// The transcript an earlier visit to `meeting` left (empty: none): new lines follow it, in time too. Lines of `meeting` that are in
    /// hand already are the newer ones and stay. While the text of another meeting is in hand, this one waits for its turn. The file is
    /// written whole, so a text that is forgotten here is gone from the disk with the next line.
    pub(crate) fn resume(&mut self, meeting: &str, existing: &str) {
        if self.meeting == meeting && !self.text.is_empty() {
            // Back in the call that was left a moment ago: its text is not let go.
            self.left = false;
            return;
        }
        if existing.trim().is_empty() {
            return;
        }
        if !self.text.is_empty() || (!self.meeting.is_empty() && self.meeting != meeting) {
            self.earlier = Some((meeting.to_string(), existing.to_string()));
            return;
        }
        let (lines, _) = parse_transcript(existing, &Limits { transcript_lines: usize::MAX, transcript_chars: usize::MAX, ..self.limits });
        self.offset_us = lines.iter().map(|l| l.t1_us).max().unwrap_or(0);
        self.recorder = Recorder::resume(self.limits, existing);
        self.full = false;
        self.meeting = meeting.to_string();
        self.text = existing.to_string();
        if !self.text.ends_with('\n') {
            self.text.push('\n');
        }
    }

    /// The text of the call before is gone: what the file of this one holds takes its place.
    fn resume_earlier(&mut self) {
        if let Some((meeting, text)) = self.earlier.take() {
            self.resume(&meeting, &text);
        }
    }

    /// For a scenario: the state the call shows while this device writes (`writing`) or while no recognizer takes the sound
    /// (`problem`), without a stream.
    pub(crate) fn show(&mut self, writing: bool, problem: bool) {
        self.wants = writing && !problem;
        self.phase = if problem {
            Phase::Unavailable("no recognizer".to_string())
        } else if writing {
            Phase::Listening
        } else {
            Phase::Idle
        };
    }

    /// Whether the streams are looked at now: something runs or is finishing, and `every_ms` passed since the last look.
    pub(crate) fn is_due(&mut self, now_ms: u64, every_ms: u64) -> bool {
        let busy = self.engine.is_some() || !self.draining.is_empty() || self.left;
        if !busy || now_ms.saturating_sub(self.polled_at) < every_ms {
            return false;
        }
        self.polled_at = now_ms;
        true
    }

    /// The meeting the text belongs to.
    #[must_use]
    pub(crate) fn meeting(&self) -> &str {
        &self.meeting
    }

    /// The person's own consent, as the call has it now. True when it changed and the peers have to hear it.
    pub(crate) fn sync_me(&mut self, me: bool) -> Option<bool> {
        if self.consent.me() != me {
            self.set_me(me);
        }
        (self.told != me).then(|| {
            self.told = me;
            me
        })
    }

    /// A packet numbering started over (the codec was switched): the next packet is new, whatever its number.
    pub(crate) fn restart_numbers(&mut self, key: u64) {
        self.newest.remove(&key);
    }

    /// Which of `packets` are new, as samples in order, and the newest number remembered. Opus frames are filtered already (one
    /// decoder order per voice); a PCM frame repeats the two packets before its own.
    pub(crate) fn fresh(&mut self, key: u64, packets: &[audio::Packet]) -> Vec<f32> {
        let mut out = Vec::new();
        for packet in packets {
            let newer = self.newest.get(&key).is_none_or(|last| packet.sequence.wrapping_sub(*last) as i32 > 0);
            if newer {
                self.newest.insert(key, packet.sequence);
                out.extend(audio::pcm_to_f32(&packet.samples));
            }
        }
        out
    }

    /// Whether the sound of `voice` may go to the recognizer now: this device writes, a stream runs, the voice agreed.
    #[must_use]
    pub(crate) fn takes(&self, voice: Voice) -> bool {
        self.wants && self.engine.is_some() && self.consent.allows(voice.origin().as_deref())
    }

    /// Gives `samples` (mono, `rate` Hz) of `voice` to its feed, made when the voice speaks for the first time (or when its rate
    /// changes: the codec was switched). `label` is the speaker's name.
    pub(crate) fn push(&mut self, voice: Voice, label: &str, rate: u32, samples: Vec<f32>) {
        if samples.is_empty() || !self.takes(voice) {
            return;
        }
        if self.lanes.get(&voice).is_none_or(|lane| lane.rate != rate) {
            self.close_lane(voice);
            let Some(engine) = self.engine.as_ref() else {
                return;
            };
            let label: String = label.chars().take(MAX_LABEL_CHARS).collect();
            let feed = SpeechFeed::create(label, rate);
            let why = engine.stream.add_feed(feed.clone());
            if !why.as_str().is_empty() {
                eprintln!("[azmeet] transcription: the voice was not taken: {}", why.as_str());
                return;
            }
            self.lanes.insert(voice, Lane { feed, rate });
        }
        if let Some(lane) = self.lanes.get(&voice) {
            lane.feed.push(F32Vec::from(samples));
        }
    }

    /// Takes the events the streams have: lines for the file, the phase. True when what the call shows changed. A stream that was
    /// told to stop hands over its last utterances first; when the call is over and nothing is left to take or to write, the
    /// text of the call is let go.
    pub(crate) fn pump(&mut self) -> bool {
        let mut events = Vec::new();
        if let Some(engine) = self.engine.as_ref() {
            events.extend(events_of(&engine.stream).into_iter().map(|e| (true, e)));
        }
        // A stream that is over has taken its last events with this poll (the running state is read first: one that ended
        // meanwhile is let go by the next pump).
        let draining = std::mem::take(&mut self.draining);
        for engine in draining {
            let running = engine.stream.is_running();
            let mine = engine.meeting == self.meeting;
            for event in events_of(&engine.stream) {
                // The lines of a meeting that is not the one in hand are not written into this one's file.
                if mine || !matches!(event, Ev::Said(_)) {
                    events.push((false, event));
                } else {
                    eprintln!("[azmeet] transcript: an utterance of {} came after the meeting changed", engine.meeting);
                }
            }
            if running {
                self.draining.push(engine);
            }
        }
        let mut changed = false;
        for (current, event) in events {
            match event {
                Ev::Ready => {
                    if current && self.phase == Phase::Starting {
                        self.phase = Phase::Listening;
                        changed = true;
                    }
                }
                Ev::Said(said) => changed |= self.take_said(&said),
                Ev::Ended { listened, message } => {
                    if !current {
                        continue;
                    }
                    let voices: Vec<Voice> = self.lanes.keys().copied().collect();
                    for voice in voices {
                        self.close_lane(voice);
                    }
                    self.engine = None;
                    if listened {
                        // The stream reached its time limit (an hour): the next one takes the voices again.
                        eprintln!("[azmeet] transcription: the stream ended after its time; a new one starts");
                        self.engine = Some(start_engine(&self.meeting));
                        self.phase = Phase::Starting;
                    } else {
                        eprintln!("[azmeet] transcription: no recognizer takes a call's sound: {message}");
                        self.wants = false;
                        self.phase = Phase::Unavailable(message);
                    }
                    changed = true;
                }
            }
        }
        if self.left && self.engine.is_none() && self.draining.is_empty() && !self.unsaved {
            self.reset_text();
            self.meeting.clear();
            self.left = false;
            self.resume_earlier();
        }
        changed
    }

    /// One utterance becomes a line of the file, when there is room. True when a line was added.
    pub(crate) fn take_said(&mut self, said: &Said) -> bool {
        self.caption(&said.source, &said.text);
        let began_us = said.started_unix_ms.saturating_sub(self.zero_unix_ms).saturating_mul(1000);
        let t0_us = self.offset_us + began_us + u64::from(said.first_ms) * 1000;
        let t1_us = if said.last_ms > said.first_ms {
            self.offset_us + began_us + u64::from(said.last_ms) * 1000
        } else {
            t0_us + 1_000_000
        };
        let appended = self.recorder.append(&Utterance { t0_us, t1_us, speaker: &said.source, text: &said.text, lang: &said.language });
        match appended {
            Appended::Line { json, cut } => {
                self.text.push_str(&json);
                self.unsaved = true;
                for note in cut {
                    eprintln!("[azmeet] transcript: {} cut ({} of {})", note.key, note.asked, note.used);
                }
                true
            }
            Appended::Full(note) => {
                eprintln!("[azmeet] transcript: {} ({} of {})", note.key, note.asked, note.used);
                self.full = true;
                true
            }
            Appended::Dropped => false,
        }
    }

    /// Whether lines were added that no write took yet.
    #[must_use]
    pub(crate) fn has_unsaved(&self) -> bool {
        self.unsaved
    }

    /// The file as it is now, once per change: `None` when nothing was added since the last call.
    pub(crate) fn take_unsaved(&mut self) -> Option<String> {
        std::mem::take(&mut self.unsaved).then(|| self.text.clone())
    }

    /// The file's lines so far.
    #[must_use]
    pub(crate) fn lines(&self) -> usize {
        self.recorder.lines()
    }
}

/// A stream for a call's sound: one thread, one engine, a feed per voice. The session is made here and lives as long as the
/// stream; the recognizer is found (and its model loaded) on the stream's thread, never here.
fn start_engine(meeting: &str) -> Engine {
    let session = SpeechSession::create();
    let stream = session.start_feed_stream(
        String::new(),
        SpeechStreamOptions { partials: false, endpoint_ms: ENDPOINT_MS, max_ms: 0, max_utterances: 0, pre_roll_ms: 0 },
    );
    Engine { stream, session, meeting: meeting.to_string() }
}

/// The events a stream has now, as plain values.
fn events_of(stream: &SpeechStream) -> Vec<Ev> {
    let batch = stream.poll_events();
    let mut out = Vec::new();
    for i in 0..batch.len() {
        if let OptionSpeechEvent::Some(event) = batch.c_get(i) {
            out.extend(plain(&event));
        }
    }
    out
}

/// What an event of the stream says, for the transcript.
fn plain(event: &SpeechEvent) -> Option<Ev> {
    match event.kind {
        SpeechEventKind::Ready => Some(Ev::Ready),
        SpeechEventKind::Final => {
            let text = event.heard.text.as_str().trim();
            if text.is_empty() {
                return None;
            }
            let (mut first, mut last) = (None, 0u32);
            for i in 0..event.heard.words.len() {
                if let OptionSpeechWord::Some(word) = event.heard.words.c_get(i) {
                    first.get_or_insert(word.start_ms);
                    last = last.max(word.end_ms);
                }
            }
            Some(Ev::Said(Said {
                source: event.source.as_str().to_string(),
                text: text.to_string(),
                language: event.heard.language.as_str().to_string(),
                started_unix_ms: event.heard.started_unix_ms,
                first_ms: first.unwrap_or(0),
                last_ms: last,
            }))
        }
        SpeechEventKind::Ended => Some(Ev::Ended {
            listened: matches!(event.heard.status, HeardStatus::Heard | HeardStatus::NothingHeard),
            message: event.heard.message.as_str().to_string(),
        }),
        SpeechEventKind::Partial | SpeechEventKind::Quiet => None,
    }
}

// ==== What the person answered ====

/// What the person answered to "Let the others transcribe your voice?" in each room: yes (`true`) or not now. A room is asked once;
/// the answer is remembered with the other settings ([`store::Prefs::transcribe_asked`]), newest last.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Answers {
    rooms: Vec<(String, bool)>,
}

impl Answers {
    /// The answers of the saved lines (`+room`, `-room`).
    #[must_use]
    pub(crate) fn from_saved(lines: &[String]) -> Self {
        let rooms = lines
            .iter()
            .filter_map(|line| match line.split_at_checked(1) {
                Some(("+", room)) if !room.is_empty() => Some((room.to_string(), true)),
                Some(("-", room)) if !room.is_empty() => Some((room.to_string(), false)),
                _ => None,
            })
            .collect();
        Self { rooms }
    }

    /// The lines to save.
    #[must_use]
    pub(crate) fn to_saved(&self) -> Vec<String> {
        self.rooms.iter().map(|(room, yes)| format!("{}{room}", if *yes { '+' } else { '-' })).collect()
    }

    /// The answer of `room`, or `None` when it was not asked.
    #[must_use]
    pub(crate) fn get(&self, room: &str) -> Option<bool> {
        self.rooms.iter().rev().find(|(r, _)| r == room).map(|(_, yes)| *yes)
    }

    /// Notes the answer of `room`; the oldest rooms fall off beyond [`store::MAX_ASKED`] (they are asked again).
    pub(crate) fn set(&mut self, room: &str, yes: bool) {
        self.rooms.retain(|(r, _)| r != room);
        self.rooms.push((room.to_string(), yes));
        let extra = self.rooms.len().saturating_sub(store::MAX_ASKED);
        self.rooms.drain(..extra);
    }
}

/// What the person answered in the call on the screen: to its room, or to this direct call.
fn answered(s: &MeetState) -> VoiceAnswer {
    if s.direct.in_call {
        return s.direct.voice;
    }
    match s.transcribe_answers.get(&data_tree::meeting_name(s)) {
        None => VoiceAnswer::NotAsked,
        Some(true) => VoiceAnswer::Allowed,
        Some(false) => VoiceAnswer::Refused,
    }
}

/// Whether this device lets the others transcribe its voice now: in a call, and the setting is on or the answer there was yes. The
/// settings can be open over the call, which takes nothing back.
#[must_use]
pub(crate) fn lets_others(s: &MeetState) -> bool {
    accepts_peers(s)
        && (s.transcribe_me || answered(s) == VoiceAnswer::Allowed)
}

/// The question of this room or direct call is asked now.
#[must_use]
pub(crate) fn asks(s: &MeetState) -> bool {
    ui_screen(s) == ui::UiScreen::Call
        && !s.transcribe_me
        && !s.remotes.is_empty()
        && answered(s) == VoiceAnswer::NotAsked
}

/// The person's answer to the question: remembered for the room, and for the next calls there. In a direct call it is for that call.
pub(crate) fn answer(s: &mut MeetState, yes: bool) {
    if s.direct.in_call {
        s.direct.voice = if yes { VoiceAnswer::Allowed } else { VoiceAnswer::Refused };
        sync_consent(s);
        return;
    }
    let room = data_tree::meeting_name(s);
    if room.is_empty() {
        return;
    }
    s.transcribe_answers.set(&room, yes);
    let saved = s.transcribe_answers.to_saved();
    data_tree::remember(s, |prefs| prefs.transcribe_asked = saved);
    sync_consent(s);
}

/// The setting "Let others transcribe my voice" changed.
pub(crate) fn set_setting(s: &mut MeetState, on: bool) {
    s.transcribe_me = on;
    data_tree::remember(s, |prefs| prefs.transcribe_me = on);
    sync_consent(s);
}

/// Brings this device's consent to what the setting and the room's answer say, and tells the peers when it changed. Called on
/// every pump and after each answer: it returns at once when nothing changed.
pub(crate) fn sync_consent(s: &mut MeetState) {
    let me = lets_others(s);
    if let Some(on) = s.transcription.sync_me(me) {
        send_message_to(s, &all_peers(s), &crate::transcript::encode_consent(on));
    }
}

/// A consent message of the peer with key `key`. True when the window changes.
pub(crate) fn on_consent(s: &mut MeetState, key: u64, kind: u8) -> bool {
    let changed = s.transcription.peer_consent(key, kind);
    if changed {
        eprintln!(
            "[azmeet] {}: {} {} transcribing their voice",
            s.name,
            name_of(s, key),
            if kind == crate::transcript::KIND_TRANSCRIPTION_ON { "allows" } else { "no longer allows" }
        );
    }
    changed
}

// ==== What the window shows ====

/// What the call's window shows of the transcription.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct View {
    /// There is a call: the button is shown.
    pub shown: bool,
    /// This device writes the transcript: the button is on.
    pub on: bool,
    /// The banner of the call: that transcription is on and whose voices are in it. Empty when nothing is on.
    pub banner: String,
    /// The sentence "No recognizer on this device accepts a call's sound", or empty.
    pub problem: String,
    /// The transcript file is full.
    pub full: bool,
    /// The question of this room is asked now: "Let the others transcribe your voice?"
    pub ask: bool,
}

/// The banner's words: who agreed (`names`, this device's own voice first as "you"), and whether this device writes. Nothing when
/// nobody agreed and this device does not write.
#[must_use]
pub(crate) fn banner(names: &[String], writing: bool) -> String {
    match (names.is_empty(), writing) {
        (true, false) => String::new(),
        (true, true) => t("azmeet-transcribe-banner-nobody"),
        (false, _) => {
            let list = azul_appkit::l10n::and_list(names.to_vec());
            t_args(if writing { "azmeet-transcribe-banner-here" } else { "azmeet-transcribe-banner" }, &[("names", Arg::from(list))])
        }
    }
}

/// What the window shows now.
#[must_use]
pub(crate) fn view(s: &MeetState) -> View {
    let tr = &s.transcription;
    let in_call = ui_screen(s) == ui::UiScreen::Call;
    // This device's own voice first, then the people of the call by name.
    let mut others: Vec<String> = Vec::new();
    for origin in tr.consent().agreed() {
        if let Ok(key) = origin.parse::<u64>() {
            if s.remotes.iter().any(|r| r.key == key) {
                others.push(name_of(s, key));
            }
        }
    }
    others.sort_by_key(|name| name.to_lowercase());
    let mut names: Vec<String> = Vec::new();
    if tr.consent().me() {
        names.push(t("azmeet-transcribe-you"));
    }
    names.extend(others);
    View {
        shown: in_call,
        on: tr.wants(),
        banner: if in_call && (tr.consent().any() || tr.wants()) { banner(&names, tr.wants()) } else { String::new() },
        problem: match tr.phase() {
            Phase::Unavailable(_) => t("azmeet-transcribe-no-recognizer"),
            _ => String::new(),
        },
        full: tr.is_full(),
        ask: asks(s),
    }
}

// ==== The taps in the call's audio ====

/// A frame of `origin`'s audio, decoded to `packets` at `sample_rate`: the packets that are new go to the voice's feed when it
/// agreed and this device writes. Called for every frame; it returns at once for everyone else.
pub(crate) fn tap_remote(s: &mut MeetState, origin: u64, sample_rate: u32, packets: &[audio::Packet]) {
    if !s.transcription.takes(Voice::Remote(origin)) {
        return;
    }
    let samples = s.transcription.fresh(origin, packets);
    if samples.is_empty() {
        return;
    }
    let name = name_of(s, origin);
    s.transcription.push(Voice::Remote(origin), &name, sample_rate, samples);
}

/// A chunk from this device's microphone (`channels` interleaved, `sample_rate` Hz): the person's own voice goes to its feed when
/// they let the others transcribe it, this device writes and the microphone is on.
pub(crate) fn tap_local(s: &mut MeetState, sample_rate: u32, channels: u16, samples: &[f32]) {
    if !s.mic_on || !s.transcription.takes(Voice::Me) {
        return;
    }
    let mono = audio::mix_to_mono(channels, samples);
    let name = s.name.clone();
    s.transcription.push(Voice::Me, &name, sample_rate, mono);
}

/// The consent message of this device, to the peers behind `handles`, when it lets the others transcribe its voice (a peer that
/// hears nothing transcribes nothing: the default is no).
pub(crate) fn send_consent(s: &MeetState, handles: &[u64]) {
    if s.transcription.consent().me() {
        send_message_to(s, handles, &crate::transcript::encode_consent(true));
    }
}

// ==== The pump and the files ====

/// How often the streams' events are taken, ms: an utterance is a line a moment after its pause, not at the pump's pace.
const POLL_EVERY_MS: u64 = 100;

/// One turn of the call's timer: this device's consent follows the setting and the room's answer, the streams' events become lines,
/// the lines are written. True when the window changes.
pub(crate) fn pump_all(s: &mut MeetState, info: &mut CallbackInfo, app: &RefAny) -> bool {
    sync_consent(s);
    if direct_text_is_missing(s) {
        s.direct.earlier_text = EarlierText::Asked;
        data_tree::read_history(s, info, app.clone(), store::DIRECT_CALLS_ROOM);
    }
    let now = now_ms(s);
    let mut changed = false;
    if s.transcription.is_due(now, POLL_EVERY_MS) {
        changed = s.transcription.pump();
    }
    flush(s, info, app);
    changed
}

/// A direct call began, and what the ones before left in their transcript is not asked for yet. (A room's is read when it is entered.)
fn direct_text_is_missing(s: &MeetState) -> bool {
    s.direct.in_call && s.direct.earlier_text == EarlierText::NotRead
}

/// Writes `transcript.jsonl` as it is when lines were added: the whole file, on the save thread (the next write replaces one that
/// waits), so a crash loses one line at most. Not while the files of an earlier visit are on their way back (they come first), and
/// nothing in a run without a data root.
pub(crate) fn flush(s: &mut MeetState, info: &mut CallbackInfo, app: &RefAny) {
    let meeting = s.transcription.meeting().to_string();
    if meeting.is_empty() || data_tree::is_held_back(s, &meeting) {
        return;
    }
    let Some(text) = s.transcription.take_unsaved() else {
        return;
    };
    if let Some(key) = crate::notes::transcript_key(&meeting) {
        data_tree::keep(s, info, app, vec![(key, text.into_bytes()).into()]);
    }
}

/// The transcript an earlier visit left has been read: new lines follow it.
pub(crate) fn earlier_read(s: &mut MeetState, meeting: &str, transcript: Option<&str>) {
    s.transcription.resume(meeting, transcript.unwrap_or_default());
}

// ==== The window's callbacks ====

/// The button of the bar and of the tools panel: this device starts writing the transcript of the call, or stops.
pub(crate) extern "C" fn on_toggle(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    toggle(&mut guard);
    Update::RefreshDom
}

/// Starts or stops, once the lines of the earlier visit are here.
fn toggle(s: &mut MeetState) {
    s.call.popup = None;
    let meeting = data_tree::call_folder(s);
    if s.blocked.has_room(&meeting) {
        // the line of the window says which file does not read
        eprintln!("[azmeet] {}: the transcript of the earlier visit does not read", s.name);
        return;
    }
    if direct_text_is_missing(s) || s.reading_history.contains(&meeting) {
        // The lines of the earlier visit are on their way: the new ones follow them, so the button waits a moment.
        eprintln!("[azmeet] {}: the transcript of the earlier visit is being read; try again in a moment", s.name);
        return;
    }
    s.transcription.toggle(&meeting, data_tree::wall_ms());
    eprintln!(
        "[azmeet] {}: transcription {} ({} lines so far)",
        s.name,
        if s.transcription.wants() { "on" } else { "off" },
        s.transcription.lines()
    );
}

/// "Allow" under the question: the room's voices may be transcribed on the others' devices, here and in the calls that follow.
pub(crate) extern "C" fn on_allow(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    answer(s, true);
    data_tree::save_prefs(s, &mut info);
    Update::RefreshDom
}

/// "Not now" under the question: the room is not asked again.
pub(crate) extern "C" fn on_decline(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    answer(s, false);
    data_tree::save_prefs(s, &mut info);
    Update::RefreshDom
}

/// The setting "Let others transcribe my voice".
pub(crate) extern "C" fn on_setting(mut data: RefAny, mut info: CallbackInfo, state: CheckBoxState) -> Update {
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    set_setting(s, state.checked);
    data_tree::save_prefs(s, &mut info);
    Update::RefreshDom
}

#[cfg(test)]
#[path = "transcribe_test.rs"]
mod transcribe_test;

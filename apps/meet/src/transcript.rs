//! The transcript of a call, kept on this device: whose voice may be written down, and the lines of `transcript.jsonl`.
//!
//! Nobody's voice is transcribed unless the person agreed on their own device. The speaker's device says so with a control
//! message (`KIND_TRANSCRIPTION_ON`, `KIND_TRANSCRIPTION_OFF`); [`Consent`] keeps who said it, and [`Consent::allows`] is asked
//! before any sound is given to a recognizer. A voice that did not agree is not in the file at all.
//!
//! The file is one JSON object per utterance, appended and flushed per line (a crash loses one line at most). The names are the ones
//! `azul_localai::summary::parse_transcript` reads: `t0_us`, `t1_us`, `speaker`, `text`, and `lang` when it is known.
//! Nothing here reads a clock, a file or the sound: the caller gives the times and writes the lines.

use std::collections::BTreeSet;

use azul_localai::limits::{cap_chars, Limits, Note};
use serde::Serialize;

/// The control message "this device lets the others transcribe its voice".
pub const KIND_TRANSCRIPTION_ON: u8 = 10;
/// The control message "this device does not".
pub const KIND_TRANSCRIPTION_OFF: u8 = 11;

/// The control message of a device that lets the others transcribe its voice (`on`), or no longer
/// does: one byte, the kind. An old AzMeet reads it as a message of no known kind and drops it
/// (the connection stays), and a device that never sends it is never transcribed.
#[must_use]
pub fn encode_consent(on: bool) -> Vec<u8> {
    vec![if on { KIND_TRANSCRIPTION_ON } else { KIND_TRANSCRIPTION_OFF }]
}

/// The kind of a consent message ([`KIND_TRANSCRIPTION_ON`] or [`KIND_TRANSCRIPTION_OFF`]), `None` for any other bytes.
/// Bytes after the kind are left alone: a later version may add some.
#[must_use]
pub fn decode_consent(bytes: &[u8]) -> Option<u8> {
    match bytes.first() {
        Some(&kind) if kind == KIND_TRANSCRIPTION_ON || kind == KIND_TRANSCRIPTION_OFF => Some(kind),
        _ => None,
    }
}

/// Characters of one utterance; a longer one is cut.
pub const MAX_UTTERANCE_CHARS: usize = 2_000;
/// Characters of a speaker's name in the file.
pub const MAX_SPEAKER_CHARS: usize = 80;
/// Voices of one call that can have agreed (a call has far fewer people).
pub const MAX_VOICES: usize = 256;

/// Whose voice may be transcribed on this device.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Consent {
    /// This device's own microphone: the person turned transcription on here.
    me: bool,
    /// The remote voices that said yes, by their origin in the call.
    agreed: BTreeSet<String>,
}

impl Consent {
    /// Nobody. The setting "Let others transcribe my voice" is off until the person turns it on.
    #[must_use]
    pub fn none() -> Self {
        Self::default()
    }

    /// The person turned transcription of their own microphone on or off on this device.
    pub fn set_me(&mut self, on: bool) {
        self.me = on;
    }

    /// A control message of `origin`. `Some(true)` for "on", `Some(false)` for "off". Any other kind changes nothing and gives `None`.
    ///
    /// # Errors
    ///
    /// A [`Note`] when the call has more voices than [`MAX_VOICES`]: the new voice stays out.
    pub fn apply(&mut self, origin: &str, kind: u8) -> Result<Option<bool>, Note> {
        match kind {
            KIND_TRANSCRIPTION_ON => {
                if !self.agreed.contains(origin) && self.agreed.len() >= MAX_VOICES {
                    return Err(Note { key: "ai-limit-voices", asked: self.agreed.len() as u64 + 1, used: MAX_VOICES as u64 });
                }
                self.agreed.insert(origin.to_string());
                Ok(Some(true))
            }
            KIND_TRANSCRIPTION_OFF => {
                self.agreed.remove(origin);
                Ok(Some(false))
            }
            _ => Ok(None),
        }
    }

    /// A voice that left the call is not remembered.
    pub fn forget(&mut self, origin: &str) {
        self.agreed.remove(origin);
    }

    /// May the sound of `origin` (`None`: this device's microphone) go to a recognizer?
    #[must_use]
    pub fn allows(&self, origin: Option<&str>) -> bool {
        match origin {
            None => self.me,
            Some(o) => self.agreed.contains(o),
        }
    }

    /// Whether this device's own voice may be transcribed.
    #[must_use]
    pub fn me(&self) -> bool {
        self.me
    }

    /// The origins that said yes, in order.
    pub fn agreed(&self) -> impl Iterator<Item = &str> {
        self.agreed.iter().map(String::as_str)
    }

    /// Whether anyone's voice, mine included, may be transcribed now: the call shows its banner while this is true.
    #[must_use]
    pub fn any(&self) -> bool {
        self.me || !self.agreed.is_empty()
    }
}

/// One utterance, as the recognizer ended it.
#[derive(Debug, Clone, Copy)]
pub struct Utterance<'a> {
    /// Microseconds from the start of the recording.
    pub t0_us: u64,
    pub t1_us: u64,
    pub speaker: &'a str,
    pub text: &'a str,
    /// The language the recognizer used (`en-US`), or empty.
    pub lang: &'a str,
}

/// What [`Recorder::append`] decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Appended {
    /// The line to append, with its newline; `cut` lists what was shortened (the text, the speaker's name).
    Line { json: String, cut: Vec<Note> },
    /// The file is full: the first time the note says so. Later utterances are `Dropped`.
    Full(Note),
    /// Nothing to write: no text, or the file is already full.
    Dropped,
}

#[derive(Serialize)]
struct Out<'a> {
    t0_us: u64,
    t1_us: u64,
    speaker: &'a str,
    text: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    lang: &'a str,
}

/// Counts what a transcript holds and makes the lines.
#[derive(Debug, Clone)]
pub struct Recorder {
    limits: Limits,
    lines: usize,
    chars: usize,
    full: bool,
}

impl Recorder {
    /// A new, empty file.
    #[must_use]
    pub fn new(limits: Limits) -> Self {
        Self { limits, lines: 0, chars: 0, full: false }
    }

    /// A file that is there already (a call that went on after a pause): its lines and characters count.
    #[must_use]
    pub fn resume(limits: Limits, existing: &str) -> Self {
        let (lines, _notes) = azul_localai::summary::parse_transcript(existing, &Limits { transcript_lines: usize::MAX, transcript_chars: usize::MAX, ..limits });
        let chars = lines.iter().map(|l| l.text.chars().count()).sum();
        let mut me = Self { limits, lines: lines.len(), chars, full: false };
        me.full = me.is_over(0);
        me
    }

    fn is_over(&self, more_chars: usize) -> bool {
        self.lines >= self.limits.transcript_lines || self.chars + more_chars > self.limits.transcript_chars
    }

    /// The lines the file holds so far.
    #[must_use]
    pub fn lines(&self) -> usize {
        self.lines
    }

    /// The line of `u`, when there is room.
    pub fn append(&mut self, u: &Utterance<'_>) -> Appended {
        let text = u.text.trim();
        if text.is_empty() || self.full {
            return Appended::Dropped;
        }
        let mut cut = Vec::new();
        let (text, note) = cap_chars("ai-limit-utterance", text, MAX_UTTERANCE_CHARS);
        cut.extend(note);
        let text = text.trim_end();
        let n = text.chars().count();
        if self.is_over(n) {
            self.full = true;
            return Appended::Full(Note { key: "ai-limit-transcript", asked: self.lines as u64 + 1, used: self.lines as u64 });
        }
        let (speaker, note) = cap_chars("ai-limit-speaker", u.speaker.trim(), MAX_SPEAKER_CHARS);
        cut.extend(note);
        let out = Out { t0_us: u.t0_us, t1_us: u.t1_us.max(u.t0_us), speaker, text, lang: u.lang.trim() };
        let Ok(mut json) = serde_json::to_string(&out) else { return Appended::Dropped };
        json.push('\n');
        self.lines += 1;
        self.chars += n;
        Appended::Line { json, cut }
    }
}

#[cfg(test)]
#[path = "transcript_test.rs"]
mod transcript_test;

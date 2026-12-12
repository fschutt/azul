//! The notes of a meeting, written on this device: `transcript.jsonl` and the chat in, `notes.md` out.
//!
//! Nothing here reads a file or opens a window. The app reads the two files on a thread, calls [`write`] on a thread and writes the
//! text it returns. Without a model (none installed, or the person did not ask for one) the notes are the key sentences, picked by
//! cue words, and the footer says so. With a model, a failure of the model (it is too large, it stops) gives the key sentences too,
//! and [`Written::model_error`] says why. A cancel gives nothing.
//!
//! The words are the shared Azlin words (`ai-summary-*` in azlin-appkit's resources), spoken in the language of the thread that calls.

use azul_appkit::{
    ai_remote,
    l10n::{t, t_args},
    phrase::Arg,
};
use azul_localai::{
    ask::{AiError, Generator},
    limits::{Limits, Note},
    remote::{Remote, RemoteError},
    summary::{extractive, parse_transcript, shared_links, summarize, to_markdown, Headings, Source, Step, Summary},
};
use azul_storage::keyring::KeyringStore;

use crate::store::{meeting_folder, parse_chat};

/// `meet/<meeting>/transcript.jsonl`, next to `chat.jsonl`.
pub const TRANSCRIPT_FILE: &str = "transcript.jsonl";
/// `meet/<meeting>/notes.md`.
pub const NOTES_FILE: &str = "notes.md";
/// Links of the chat that the notes list.
const MOST_LINKS: usize = 30;
/// Lines of each heading the key sentences take.
const PER_HEADING: usize = 8;

/// `meet/<meeting>/transcript.jsonl`.
#[must_use]
pub fn transcript_key(meeting: &str) -> Option<String> {
    meeting_folder(meeting).map(|folder| format!("{folder}{TRANSCRIPT_FILE}"))
}

/// `meet/<meeting>/notes.md`.
#[must_use]
pub fn notes_key(meeting: &str) -> Option<String> {
    meeting_folder(meeting).map(|folder| format!("{folder}{NOTES_FILE}"))
}

/// Who writes the notes.
pub enum Writer<'a> {
    /// Cue words, no model. Nothing is invented.
    KeySentences,
    /// A model that runs on this device.
    Model(&'a mut dyn Generator),
    /// A provider the person allowed for meeting notes: the transcript is sent to `name`. The footer says so.
    Provider {
        generator: &'a mut dyn Generator,
        /// The provider's name, as the person sees it.
        name: &'a str,
    },
}

/// What [`write`] made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    /// The text of `notes.md`.
    pub markdown: String,
    /// Who wrote it. A model that failed leaves [`Source::Extractive`] here.
    pub source: Source,
    /// The transcript had no line: the app writes no file.
    pub empty: bool,
    /// The key of the error of a model that was asked and failed (`AiError::key`).
    pub model_error: Option<&'static str>,
    /// The cuts that were made.
    pub notes: Vec<Note>,
}

fn say_note(note: &Note) -> String {
    t_args(note.key, &[("asked", Arg::from(note.asked)), ("used", Arg::from(note.used))])
}

/// The headings and the footer in the language of this thread, for the writer of `source`.
#[must_use]
pub fn headings(source: &Source) -> Headings {
    let footer = match source {
        Source::Extractive => t("ai-summary-footer-extractive"),
        Source::Model { version } => t_args("ai-summary-footer-model", &[("model", Arg::from(version.as_str()))]),
    };
    Headings {
        summary: t("ai-summary-heading-summary"),
        decisions: t("ai-summary-heading-decisions"),
        actions: t("ai-summary-heading-actions"),
        open: t("ai-summary-heading-open"),
        links: t("ai-summary-heading-links"),
        footer,
        unverified: t("ai-summary-heading-unverified"),
    }
}

/// Writes the notes of a meeting from the text of its `transcript.jsonl` and, when there is one, of its `chat.jsonl`.
///
/// `progress` hears each step of a model. `cancel` is read between steps.
///
/// # Errors
///
/// [`AiError::Cancelled`], and only that: any other failure of a model gives the key sentences.
pub fn write(
    title: &str,
    transcript: &str,
    chat: Option<&str>,
    writer: Writer<'_>,
    limits: &Limits,
    cancel: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(Step),
) -> Result<Written, AiError> {
    let (lines, mut notes) = parse_transcript(transcript, limits);
    if lines.is_empty() {
        let h = headings(&Source::Extractive);
        let markdown = format!("# {title}\n\n{}\n\n_{}_\n", t("ai-summary-nothing"), h.footer);
        return Ok(Written { markdown, source: Source::Extractive, empty: true, model_error: None, notes });
    }
    let mut model_error = None;
    let mut summary: Option<Summary> = None;
    let (generator, provider) = match writer {
        Writer::KeySentences => (None, None),
        Writer::Model(generator) => (Some(generator), None),
        Writer::Provider { generator, name } => (Some(generator), Some(name)),
    };
    if let Some(generator) = generator {
        match summarize(generator, &lines, limits, cancel, progress) {
            Ok(s) => summary = Some(s),
            Err(AiError::Cancelled) => return Err(AiError::Cancelled),
            Err(e) => model_error = Some(e.key()),
        }
    }
    let mut summary = summary.unwrap_or_else(|| extractive(&lines, PER_HEADING));
    notes.append(&mut summary.notes);
    if let Some(chat) = chat {
        let messages = parse_chat(chat, "");
        let texts: Vec<&str> = messages.iter().map(|m| m.text.as_str()).collect();
        summary.links = shared_links(&texts, MOST_LINKS);
    }
    let mut written_by = headings(&summary.source);
    if let (Some(name), Source::Model { version }) = (provider, &summary.source) {
        // A provider wrote it: the footer says where the transcript went. The version is `remote:<provider>:<model>`.
        let model = version.splitn(3, ':').nth(2).unwrap_or(version.as_str());
        written_by.footer = t_args("ai-summary-footer-remote", &[("model", Arg::from(model)), ("provider", Arg::from(name))]);
    }
    let mut markdown = to_markdown(title, &summary, &written_by);
    for note in &notes {
        markdown.push_str(&format!("\n> {}\n", say_note(note)));
    }
    Ok(Written { markdown, source: summary.source, empty: false, model_error, notes })
}

/// What [`write_with_provider`] made, and what left the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub written: Written,
    /// The provider's name, for the badge "Sent to <provider>".
    pub provider: String,
    /// How many requests left the device. The badge shows when there was one.
    pub requests: u64,
    /// Why the provider could not be used or stopped (no key, a refused key, no network): the notes are the key sentences then.
    pub error: Option<RemoteError>,
}

/// [`write`] with the provider the person allowed for meeting notes. Call it on a worker thread, after the call (never during it). The
/// key is read from `keyring` (the background one of the app: a job does not ask the person, and it waits while the gate is closed) and the transcript goes to the provider, in
/// pieces, as the model on this device would read it. A provider that cannot be used gives the key sentences and says why in
/// [`Sent::error`].
///
/// # Errors
///
/// [`AiError::Cancelled`], and only that.
pub fn write_with_provider(
    remote: &Remote,
    keyring: &dyn KeyringStore,
    title: &str,
    transcript: &str,
    chat: Option<&str>,
    limits: &Limits,
    cancel: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(Step),
) -> Result<Sent, AiError> {
    let run = ai_remote::with_engine(remote, keyring, |mut engine| {
        let written = write(title, transcript, chat, Writer::Provider { generator: &mut engine, name: &remote.name }, limits, cancel, progress);
        (written, engine.requests_sent(), engine.last_error())
    });
    match run {
        Ok((written, requests, last_error)) => {
            let written = written?;
            // A request that failed after others went out: the notes are the key sentences, and the error says why.
            let error = if written.model_error.is_some() { last_error } else { None };
            Ok(Sent { written, provider: remote.name.clone(), requests, error })
        }
        // No key, or no keyring: nothing was sent.
        Err(error) => {
            let written = write(title, transcript, chat, Writer::KeySentences, limits, cancel, progress)?;
            Ok(Sent { written, provider: remote.name.clone(), requests: 0, error: Some(error) })
        }
    }
}

#[cfg(test)]
#[path = "notes_test.rs"]
mod notes_test;
#[cfg(test)]
#[path = "notes_provider_test.rs"]
mod notes_provider_test;

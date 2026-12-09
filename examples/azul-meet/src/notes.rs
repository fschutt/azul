//! The notes of a meeting, written on this device: `transcript.jsonl` and the chat in, `notes.md` out.
//!
//! Nothing here reads a file or opens a window. The app reads the two files on a thread, calls [`write`] on a thread and writes the
//! text it returns. Without a model (none installed, or the person did not ask for one) the notes are the key sentences, picked by
//! cue words, and the footer says so. With a model, a failure of the model (it is too large, it stops) gives the key sentences too,
//! and [`Written::model_error`] says why. A cancel gives nothing.
//!
//! The words are the shared Azlin words (`ai-summary-*` in azul-appkit's resources), spoken in the language of the thread that calls.

use azul_appkit::{
    l10n::{t, t_args},
    phrase::Arg,
};
use azul_localai::{
    ask::{AiError, Generator},
    limits::{Limits, Note},
    summary::{extractive, parse_transcript, shared_links, summarize, to_markdown, Headings, Source, Step, Summary},
};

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
    if let Writer::Model(generator) = writer {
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
    let mut markdown = to_markdown(title, &summary, &headings(&summary.source));
    for note in &notes {
        markdown.push_str(&format!("\n> {}\n", say_note(note)));
    }
    Ok(Written { markdown, source: summary.source, empty: false, model_error, notes })
}

#[cfg(test)]
#[path = "notes_test.rs"]
mod notes_test;

//! A meeting transcript in, notes and a summary out.
//!
//! The transcript is cut into chunks of a few thousand words at the edge of a speaker's turn. A generator writes notes for every
//! chunk (decisions, action items with who and when, open questions), and one more pass merges the notes into the summary. A model of
//! 0.6B parameters writes weak summaries: [`unverified_terms`] finds the names and numbers in a summary that the transcript never
//! says, and [`extractive`] is the plain version that picks sentences by cue words and invents nothing.
//!
//! The prompts are files (`prompts/*.txt`), shared with the measurement scripts. The headings of the written summary are the app's
//! words ([`Headings`]), not the model's.

use std::ops::Range;

use serde::Deserialize;

use crate::{
    ask::{AiError, Generator, GenLimits},
    limits::{cap, Limits, Note},
};

pub static CHUNK_PROMPT: &str = include_str!("../prompts/chunk_notes.txt");
pub static MERGE_PROMPT: &str = include_str!("../prompts/merge_notes.txt");
pub static SYSTEM_PROMPT: &str = "You write accurate meeting notes from transcripts.";

/// One turn of a transcript: who said what, when (microseconds from the start of the recording).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub t0_us: u64,
    pub t1_us: u64,
    pub speaker: String,
    pub text: String,
}

#[derive(Deserialize)]
struct RawLine {
    t0_us: Option<u64>,
    t1_us: Option<u64>,
    speaker: Option<String>,
    text: Option<String>,
}

/// Reads a `transcript.jsonl`. A line that does not parse, has no text or is torn at the end is skipped. A line without a speaker
/// (AzReview's dictation) is "Speaker". More than the ceiling of lines or characters is cut, and the note says so.
#[must_use]
pub fn parse_transcript(text: &str, limits: &Limits) -> (Vec<Line>, Vec<Note>) {
    let mut lines = Vec::new();
    let mut chars = 0usize;
    let (mut skipped_lines, mut skipped_chars) = (0u64, 0u64);
    for raw in text.lines() {
        let Ok(r) = serde_json::from_str::<RawLine>(raw) else { continue };
        let Some(t) = r.text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()) else { continue };
        let n = t.chars().count();
        if lines.len() >= limits.transcript_lines || chars + n > limits.transcript_chars {
            skipped_lines += 1;
            skipped_chars += n as u64;
            continue;
        }
        chars += n;
        let t0 = r.t0_us.unwrap_or(0);
        lines.push(Line { t0_us: t0, t1_us: r.t1_us.unwrap_or(t0), speaker: r.speaker.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "Speaker".to_string()), text: t });
    }
    let mut notes = Vec::new();
    if skipped_lines > 0 {
        notes.push(Note { key: "ai-limit-transcript", asked: lines.len() as u64 + skipped_lines, used: lines.len() as u64 });
        let _ = skipped_chars;
    }
    (lines, notes)
}

/// `[m:ss] Speaker: text` for every line.
#[must_use]
pub fn render(lines: &[Line]) -> String {
    let mut out = String::new();
    for l in lines {
        let s = l.t0_us / 1_000_000;
        out.push_str(&format!("[{}:{:02}] {}: {}\n", s / 60, s % 60, l.speaker, l.text));
    }
    out
}

/// A run of lines that is summarised together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub lines: Range<usize>,
    pub words: usize,
}

/// What the label of a turn (a time, a name, a colon, a line break) costs in the budget of a chunk, counted in words. Many short turns
/// cost much more than their words: a measurement on a meeting of 7,400 words in 2,577 turns overran a context of 8,192 tokens when
/// only the words were counted.
const TURN_COST: usize = 8;

/// Cuts the transcript into chunks of about `limits.chunk_words` words, each turn costing [`TURN_COST`] more, at the end of a turn.
/// A turn longer than a chunk is a chunk of its own (`summarize` cuts such turns first, see [`split_long_turns`]). More chunks than
/// the ceiling are dropped from the end, and the note says so.
#[must_use]
pub fn chunks(lines: &[Line], limits: &Limits) -> (Vec<Chunk>, Option<Note>) {
    let mut out: Vec<Chunk> = Vec::new();
    let (mut start, mut words, mut weight) = (0usize, 0usize, 0usize);
    for (i, l) in lines.iter().enumerate() {
        let w = l.text.split_whitespace().count();
        if weight > 0 && weight + w + TURN_COST > limits.chunk_words {
            out.push(Chunk { lines: start..i, words });
            start = i;
            words = 0;
            weight = 0;
        }
        words += w;
        weight += w + TURN_COST;
    }
    if start < lines.len() {
        out.push(Chunk { lines: start..lines.len(), words });
    }
    let (keep, note) = cap("ai-limit-chunks", out.len(), limits.chunks);
    out.truncate(keep);
    (out, note)
}

/// Cuts a turn of more than `max_words` words into turns of that size at word edges, with the same speaker and time. A person who talks
/// for ten minutes without a break is one turn in the transcript, and one turn must still fit the model.
#[must_use]
pub fn split_long_turns(lines: &[Line], max_words: usize) -> Vec<Line> {
    let max_words = max_words.max(1);
    let mut out = Vec::with_capacity(lines.len());
    for l in lines {
        let words: Vec<&str> = l.text.split_whitespace().collect();
        if words.len() <= max_words {
            out.push(l.clone());
            continue;
        }
        for piece in words.chunks(max_words) {
            out.push(Line { t0_us: l.t0_us, t1_us: l.t1_us, speaker: l.speaker.clone(), text: piece.join(" ") });
        }
    }
    out
}

/// The prompt that asks for the notes of one chunk.
#[must_use]
pub fn chunk_prompt(index: usize, count: usize, text: &str) -> String {
    CHUNK_PROMPT.replace("{i}", &index.to_string()).replace("{n}", &count.to_string()).replace("{text}", text)
}

/// The prompt that merges notes.
#[must_use]
pub fn merge_prompt(notes: &str) -> String {
    MERGE_PROMPT.replace("{notes}", notes)
}

/// Who wrote the summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Cue words, no model.
    Extractive,
    /// A model, by its version string.
    Model { version: String },
}

/// The result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub summary: String,
    pub decisions: Vec<String>,
    pub actions: Vec<String>,
    pub open: Vec<String>,
    pub source: Source,
    /// Names and numbers in the text that the transcript does not contain: the person is told to check them.
    pub unverified: Vec<String>,
    pub notes: Vec<Note>,
    pub chunks: usize,
    /// Links that were shared in the meeting's chat, in the order they came. Found by a plain scan, never by a model.
    pub links: Vec<String>,
}

fn bullet(line: &str) -> String {
    let t = line.trim().trim_start_matches(['-', '*', '•']).trim();
    let t = t.trim_start_matches(|c: char| c.is_ascii_digit()).trim_start_matches(['.', ')']).trim();
    t.to_string()
}

/// Reads the model's text into sections. It looks for the four headings (any case, with a colon); anything before the first heading is
/// dropped. "none" under a heading is an empty section.
#[must_use]
pub fn parse_sections(text: &str) -> (String, Vec<String>, Vec<String>, Vec<String>) {
    let (mut summary, mut decisions, mut actions, mut open) = (String::new(), Vec::new(), Vec::new(), Vec::new());
    let mut section = 0u8;
    for raw in text.lines() {
        let line = raw.trim().trim_start_matches('#').trim().trim_matches('*').trim();
        let lower = line.to_lowercase();
        let heading = [("summary", 1u8), ("decisions", 2), ("action items", 3), ("open questions", 4)].into_iter().find(|(h, _)| lower.starts_with(h));
        let heading = heading.filter(|(h, _)| {
            let after = line[h.len()..].trim_start();
            after.is_empty() || after.starts_with([':', '*', '('])
        });
        if let Some((h, n)) = heading {
            section = n;
            let rest = line[h.len()..].trim_start_matches([':', '*']).trim();
            if !rest.is_empty() && !rest.starts_with('(') {
                if n == 1 {
                    summary.push_str(rest);
                } else {
                    push_item(&mut decisions, &mut actions, &mut open, n, rest);
                }
            }
            continue;
        }
        if line.is_empty() || section == 0 {
            continue;
        }
        if section == 1 {
            if !summary.is_empty() {
                summary.push(' ');
            }
            summary.push_str(line);
        } else {
            push_item(&mut decisions, &mut actions, &mut open, section, &bullet(line));
        }
    }
    (summary.trim().to_string(), decisions, actions, open)
}

fn push_item(decisions: &mut Vec<String>, actions: &mut Vec<String>, open: &mut Vec<String>, section: u8, item: &str) {
    let item = item.trim();
    if item.is_empty() || item.eq_ignore_ascii_case("none") || item.eq_ignore_ascii_case("none.") || item.eq_ignore_ascii_case("keine") {
        return;
    }
    match section {
        2 => decisions.push(item.to_string()),
        3 => actions.push(item.to_string()),
        4 => open.push(item.to_string()),
        _ => {}
    }
}

/// Numbers and capitalised words (not at the start of a sentence, not a heading) of `summary` that the transcript never says.
#[must_use]
pub fn unverified_terms(summary: &str, transcript: &str) -> Vec<String> {
    let heard: std::collections::HashSet<String> = transcript.split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
    let digits = |t: &str| -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = String::new();
        for c in t.chars().chain(std::iter::once(' ')) {
            if c.is_ascii_digit() || (!cur.is_empty() && (c == '.' || c == ',' || c == ':')) {
                cur.push(c);
            } else if !cur.is_empty() {
                out.push(cur.trim_end_matches(['.', ',', ':']).to_string());
                cur.clear();
            }
        }
        out
    };
    let said: Vec<String> = digits(transcript);
    let mut out: Vec<String> = Vec::new();
    for n in digits(summary) {
        if !n.is_empty() && !said.contains(&n) && !out.contains(&n) {
            out.push(n);
        }
    }
    let headings = ["summary", "decisions", "action", "items", "open", "questions", "none"];
    let is_word_char = |c: char| c.is_alphanumeric() || c == '\'' || c == '-';
    for line in summary.lines() {
        let mut words: Vec<(usize, &str)> = Vec::new();
        let mut start = None;
        for (at, c) in line.char_indices().chain(std::iter::once((line.len(), ' '))) {
            match (start, is_word_char(c)) {
                (None, true) => start = Some(at),
                (Some(s), false) => {
                    words.push((s, &line[s..at]));
                    start = None;
                }
                _ => {}
            }
        }
        for (i, (at, w)) in words.iter().copied().enumerate() {
            let first = w.chars().next().unwrap_or(' ');
            if i == 0 || !first.is_uppercase() || w.chars().count() < 2 || headings.contains(&w.to_lowercase().as_str()) {
                continue;
            }
            // "Dana: No one knows": the word after the colon of a speaker the transcript has is the start of a sentence, not a name.
            let after_label = line[..at].trim_end().ends_with(':') && words[i - 1].1.chars().next().is_some_and(char::is_uppercase) && heard.contains(&words[i - 1].1.to_lowercase());
            if after_label {
                continue;
            }
            if !heard.contains(&w.to_lowercase()) && !out.iter().any(|o| o == w) {
                out.push(w.to_string());
            }
        }
    }
    out
}

/// Progress of a summary: the step (a chunk's notes, or a merge) and how many there are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub done: usize,
    pub total: usize,
}

const MERGE_GROUP: usize = 6;

/// Summarises a transcript with a generator: notes for every chunk, then merges (in groups of six when there are many chunks) until
/// one summary is left.
///
/// # Errors
///
/// [`AiError`] from the generator (cancelled, too large, backend); what was written so far is dropped.
pub fn summarize(
    generator: &mut dyn Generator,
    lines: &[Line],
    limits: &Limits,
    cancel: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(Step),
) -> Result<Summary, AiError> {
    let cut = split_long_turns(lines, limits.chunk_words);
    let lines = cut.as_slice();
    let (parts, note) = chunks(lines, limits);
    let transcript = render(lines);
    let total = parts.len() + 1 + parts.len() / MERGE_GROUP;
    let mut done = 0;
    let notes_limits = GenLimits { max_prompt_tokens: 6000, max_new_tokens: limits.notes_tokens };
    let mut notes: Vec<String> = Vec::new();
    for (i, chunk) in parts.iter().enumerate() {
        if cancel() {
            return Err(AiError::Cancelled);
        }
        let prompt = chunk_prompt(i + 1, parts.len(), &render(&lines[chunk.lines.clone()]));
        let out = generator.generate(SYSTEM_PROMPT, &prompt, &notes_limits, cancel, &mut |_| crate::ask::Flow::Continue)?;
        notes.push(format!("Part {}:\n{}", i + 1, out.text.trim()));
        done += 1;
        progress(Step { done, total });
    }
    // many parts: merge groups of six into one set of notes, until a single pass takes them
    let merge_limits = GenLimits { max_prompt_tokens: 6000, max_new_tokens: limits.summary_tokens };
    while notes.len() > MERGE_GROUP {
        let mut next = Vec::new();
        for (g, group) in notes.chunks(MERGE_GROUP).enumerate() {
            if cancel() {
                return Err(AiError::Cancelled);
            }
            let out = generator.generate(SYSTEM_PROMPT, &merge_prompt(&group.join("\n\n")), &merge_limits, cancel, &mut |_| crate::ask::Flow::Continue)?;
            next.push(format!("Part {}:\n{}", g + 1, out.text.trim()));
            done += 1;
            progress(Step { done, total });
        }
        notes = next;
    }
    if cancel() {
        return Err(AiError::Cancelled);
    }
    let out = generator.generate(SYSTEM_PROMPT, &merge_prompt(&notes.join("\n\n")), &merge_limits, cancel, &mut |_| crate::ask::Flow::Continue)?;
    progress(Step { done: total, total });
    let (summary, decisions, actions, open) = parse_sections(&out.text);
    let all = format!("{summary}\n{}\n{}\n{}", decisions.join("\n"), actions.join("\n"), open.join("\n"));
    Ok(Summary {
        summary,
        decisions,
        actions,
        open,
        source: Source::Model { version: generator.version().to_string() },
        unverified: unverified_terms(&all, &transcript),
        notes: note.into_iter().collect(),
        chunks: parts.len(),
        links: Vec::new(),
    })
}

static DECISION_CUES: [&str; 12] = [
    "we will", "we'll", "we decided", "we agreed", "let's", "the decision", "we go with", "wir machen", "beschlossen", "einigen uns", "abgemacht", "wir nehmen",
];
static ACTION_CUES: [&str; 13] = [
    "i will", "i'll", "you will", "action item", "to do", "take care of", "look into", "by friday", "by monday", "ich mache", "ich schicke", "ich übernehme", "kümmere mich",
];
static OPEN_CUES: [&str; 7] = ["not sure", "we need to decide", "open question", "noch offen", "unklar", "weiß nicht", "müssen wir noch"];

/// Picks lines by cue words (decisions, action items, open questions): at most `per_heading` of each, 35 words at most per line.
/// It writes no summary sentence and invents nothing.
#[must_use]
pub fn extractive(lines: &[Line], per_heading: usize) -> Summary {
    let (mut decisions, mut actions, mut open) = (Vec::new(), Vec::new(), Vec::new());
    let cut = |l: &Line| format!("{}: {}", l.speaker, l.text.split_whitespace().take(35).collect::<Vec<_>>().join(" "));
    for l in lines.iter().filter(|l| l.text.split_whitespace().count() >= 6) {
        let lower = l.text.to_lowercase();
        let has = |cues: &[&str]| cues.iter().any(|c| lower.contains(c));
        if decisions.len() < per_heading && has(&DECISION_CUES) {
            decisions.push(cut(l));
        }
        if actions.len() < per_heading && has(&ACTION_CUES) {
            actions.push(cut(l));
        }
        if open.len() < per_heading && (lower.trim_end().ends_with('?') || has(&OPEN_CUES)) {
            open.push(cut(l));
        }
    }
    Summary { summary: String::new(), decisions, actions, open, source: Source::Extractive, unverified: Vec::new(), notes: Vec::new(), chunks: 0, links: Vec::new() }
}

/// The words of the written file, in the app's language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Headings {
    pub summary: String,
    pub decisions: String,
    pub actions: String,
    pub open: String,
    /// The heading over the links of the chat.
    pub links: String,
    /// "Written on this device by {model}. Check names and numbers against the transcript."
    pub footer: String,
    pub unverified: String,
}

/// The web links in `texts` (the lines of a meeting's chat): `http://` and `https://` only, the closing punctuation of a sentence cut off,
/// each link once, in the order they came, at most `max`. A plain scan: a link is never made up.
#[must_use]
pub fn shared_links(texts: &[&str], max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for text in texts {
        for word in text.split_whitespace() {
            let word = word.trim_start_matches(['(', '<', '"', '\'', '[']);
            if !(word.starts_with("https://") || word.starts_with("http://")) {
                continue;
            }
            let link = word.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '>', '"', '\'', ']']);
            // "https://" alone is not a link
            if link.len() > "https://".len() && !out.iter().any(|l| l == link) {
                if out.len() >= max {
                    return out;
                }
                out.push(link.to_string());
            }
        }
    }
    out
}

/// `summary.md`.
#[must_use]
pub fn to_markdown(title: &str, s: &Summary, h: &Headings) -> String {
    let mut out = format!("# {title}\n\n");
    let section = |out: &mut String, heading: &str, items: &[String]| {
        if !items.is_empty() {
            out.push_str(&format!("## {heading}\n\n"));
            for i in items {
                out.push_str(&format!("- {i}\n"));
            }
            out.push('\n');
        }
    };
    if !s.summary.is_empty() {
        out.push_str(&format!("## {}\n\n{}\n\n", h.summary, s.summary));
    }
    section(&mut out, &h.decisions, &s.decisions);
    section(&mut out, &h.actions, &s.actions);
    section(&mut out, &h.open, &s.open);
    section(&mut out, &h.links, &s.links);
    if !s.unverified.is_empty() {
        out.push_str(&format!("{}: {}\n\n", h.unverified, s.unverified.join(", ")));
    }
    out.push_str(&format!("_{}_\n", h.footer));
    out
}

#[cfg(test)]
#[path = "summary_test.rs"]
mod summary_test;

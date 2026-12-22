//! What a version of a file was made from. Every file the apps write into a shared folder carries a line
//! that says it: `"made": "<check> *<run>.<at> <run>.<at> ..."` in a JSON file, the property
//! `X-AZLIN-MADE` in a vCard. Two versions side by side then say what they are to each other ([`relate`]):
//! one made from the other, or both made from a third one, which is the base of their merge. No clock is
//! asked.
//!
//! Each write is an [`Event`]: a count that is higher than that of everything the version was made from, in
//! a run. The saves of one window of one file, one after the other, are one run, and a line names only the
//! newest event of each run: a page of typed notes, saved every few seconds, is one entry. A version that was
//! merged from two is named after what it holds, so that two devices that merge the same versions write the
//! same file.
//!
//! A file without the line was written by another program. One whose check does not fit its text was changed
//! by another program after an app wrote it: it is a version made from the one the line names.

use std::collections::BTreeMap;

use azul_storage::sigv4::sha256_hex;

use crate::content_line::fold;

/// The most runs the line of a file names: the ones with the oldest events are forgotten.
const MOST: usize = 32;
/// The end of a line that left out older runs.
const CUT: &str = " ~";
/// The hex digits of a run's name and of a check.
const DIGITS: usize = 12;
/// The key of a JSON file's line, and the property of a vCard's.
const JSON_KEY: &str = "\"made\"";
/// The vCard property ([`crate::content_line`] reads it as any other; a contact does not keep it).
pub const VCARD_PROPERTY: &str = "X-AZLIN-MADE";

/// One write of a file.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Event {
    /// Higher than that of every event the version was made from.
    at: u32,
    run: String,
}

/// The events a version was made from, its own included.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Line {
    /// The events no other one of the line was made from: one, or those of a file that only says that it
    /// holds several versions.
    heads: Vec<Event>,
    /// For each run its newest event; the older ones of the run are in it too.
    runs: BTreeMap<String, u32>,
    /// Older runs were left out: a version that is not named may be in it all the same.
    is_cut: bool,
}

/// A version of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// Its id: no other version has it, not even one with the same text made from others.
    pub id: String,
    /// The id of its text alone.
    pub text: String,
    pub line: Line,
    /// It says what it was made from.
    pub says: bool,
    /// Another program changed the text and kept the line: the check of that line.
    edited: Option<String>,
}

/// What a version `theirs` is to the version `known`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relation {
    /// The same text.
    Same,
    /// Made from `known`: it is newer.
    Newer,
    /// `known` was made from it: it says nothing new.
    Older,
    /// Neither was made from the other.
    Beside,
    /// `theirs` does not say (another program wrote it).
    Unsaid,
}

/// The events this window wrote of a file last.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Chain {
    last: Option<Event>,
    /// The last one of its own run, which nobody else adds to.
    own: Option<Event>,
    /// The number of the window: no other one has it.
    window: u64,
}

impl Chain {
    /// The same events, written by the window with this number.
    #[must_use]
    pub fn of_window(self, window: u64) -> Chain {
        Chain { window, ..self }
    }
}

fn digest(text: &str) -> String {
    let mut hash = sha256_hex(text.as_bytes());
    hash.truncate(DIGITS);
    hash
}

impl Line {
    fn of(event: Event) -> Line {
        Line { runs: BTreeMap::from([(event.run.clone(), event.at)]), heads: vec![event], is_cut: false }
    }

    fn has(&self, event: &Event) -> bool {
        self.runs.get(&event.run).is_some_and(|at| *at >= event.at)
    }

    /// Whether every version `other` names as its newest is in this line.
    #[must_use]
    pub fn holds(&self, other: &Line) -> bool {
        !other.heads.is_empty() && other.heads.iter().all(|event| self.has(event))
    }

    /// Whether every event that `one` and `two` share is in this line: a version with it is what both were made from,
    /// and not one before that.
    #[must_use]
    pub fn holds_all_of_both(&self, one: &Line, two: &Line) -> bool {
        one.runs.iter().all(|(run, at)| {
            let both = two.runs.get(run).map(|other| *at.min(other));
            both.is_none_or(|both| self.runs.get(run).is_some_and(|own| *own >= both))
        })
    }

    /// Whether the line names the newest events of `other`, or has left out such old ones: then it cannot say whether they
    /// are in it, and writing them into it is no use.
    #[must_use]
    pub fn says(&self, other: &Line) -> bool {
        let oldest = self.runs.iter().map(|(run, at)| Event { at: *at, run: run.clone() }).min();
        let is_left_out = |event: &Event| self.is_cut && oldest.as_ref().is_some_and(|oldest| event < oldest);
        !other.heads.is_empty() && other.heads.iter().all(|event| self.has(event) || is_left_out(event))
    }

    /// The highest count.
    fn top(&self) -> u32 {
        self.runs.values().copied().max().unwrap_or(0)
    }

    /// The line after one more event, which was made from all of it.
    fn then(&self, run: String) -> (Line, Event) {
        let event = Event { at: self.top().saturating_add(1), run };
        let mut line = self.clone();
        line.runs.insert(event.run.clone(), event.at);
        line.heads = vec![event.clone()];
        (line.short(), event)
    }

    /// Two lines as one, the same whichever is first. It may be longer than the one of a file.
    #[must_use]
    pub fn join(&self, other: &Line) -> Line {
        let mut out = Line::default();
        for (one, two) in [(self, other), (other, self)] {
            for (run, at) in &one.runs {
                let newest = out.runs.entry(run.clone()).or_default();
                *newest = (*newest).max(*at);
            }
            out.heads.extend(one.heads.iter().filter(|h| !two.has(h) || two.heads.contains(h)).cloned());
        }
        out.heads.sort();
        out.heads.dedup();
        out.is_cut = self.is_cut || other.is_cut;
        out
    }

    /// The line as a file says it. What is left out depends on nothing but the events: else two devices that name the
    /// same versions would write two lines, again and again.
    fn short(&self) -> Line {
        if self.runs.len() <= MOST {
            return self.clone();
        }
        let mut all: Vec<Event> = self.runs.iter().map(|(run, at)| Event { at: *at, run: run.clone() }).collect();
        all.sort_by(|x, y| y.cmp(x));
        all.truncate(MOST);
        Line {
            heads: self.heads.iter().filter(|event| all.contains(event)).cloned().collect(),
            runs: all.into_iter().map(|event| (event.run, event.at)).collect(),
            is_cut: true,
        }
    }

    /// The entries of the line, the newest first.
    fn text(&self) -> String {
        let mut all: Vec<Event> = self.runs.iter().map(|(run, at)| Event { at: *at, run: run.clone() }).collect();
        all.sort_by(|x, y| y.cmp(x));
        let entry = |event: &Event| {
            let mark = if self.heads.contains(event) { "*" } else { "" };
            format!("{mark}{}.{}", event.run, event.at)
        };
        let mut text = all.iter().map(entry).collect::<Vec<_>>().join(" ");
        if self.is_cut {
            text.push_str(CUT);
        }
        text
    }

    /// The entries `text` says; those that are none are left out.
    fn read<'a>(entries: impl Iterator<Item = &'a str>) -> Line {
        let mut line = Line::default();
        for entry in entries.take(MOST + 1) {
            if entry == CUT.trim() {
                line.is_cut = true;
                continue;
            }
            let (head, entry) = entry.strip_prefix('*').map_or((false, entry), |entry| (true, entry));
            let Some((run, at)) = entry.split_once('.') else {
                continue;
            };
            let Some(at) = at.parse::<u32>().ok().filter(|at| *at > 0) else {
                continue;
            };
            if run.is_empty() || run.len() > DIGITS + 1 || !run.bytes().all(|b| b.is_ascii_alphanumeric()) {
                continue;
            }
            line.runs.insert(run.to_string(), at);
            if head {
                line.heads.push(Event { at, run: run.to_string() });
            }
        }
        line.heads.sort();
        line
    }
}

fn is_vcard(text: &str) -> bool {
    text.get(..11).is_some_and(|start| start.eq_ignore_ascii_case("BEGIN:VCARD"))
}

/// The text without its line, and what the line says.
fn split(text: &str) -> (String, Option<String>) {
    let mut rest = String::with_capacity(text.len());
    let mut said: Option<String> = None;
    if is_vcard(text) {
        let mut inside = false;
        for line in text.split_inclusive('\n') {
            if inside && line.starts_with([' ', '\t']) {
                if let Some(said) = &mut said {
                    said.push_str(line[1..].trim_end_matches(['\r', '\n']));
                }
                continue;
            }
            inside = false;
            let name = line.split([':', ';']).next().unwrap_or_default();
            if name.eq_ignore_ascii_case(VCARD_PROPERTY) {
                inside = true;
                let value = line.split_once(':').map_or("", |(_, value)| value);
                said = Some(value.trim_end_matches(['\r', '\n']).to_string());
                continue;
            }
            rest.push_str(line);
        }
        return (rest, said);
    }
    for line in text.split_inclusive('\n') {
        let value = line
            .trim_start()
            .strip_prefix(JSON_KEY)
            .and_then(|v| v.trim_start().strip_prefix(':'))
            .and_then(|v| v.trim_start().strip_prefix('"'));
        match value {
            // The line stands alone, as `write` puts it.
            Some(value) if said.is_none() && value.trim_end().ends_with("\",") => {
                said = value.split('"').next().map(str::to_string);
            }
            _ => rest.push_str(line),
        }
    }
    (rest, said)
}

/// The text of a file without its line.
#[must_use]
pub fn text_of(bytes: &[u8]) -> Vec<u8> {
    match std::str::from_utf8(bytes) {
        Ok(text) => split(text).0.into_bytes(),
        Err(_) => bytes.to_vec(),
    }
}

/// The check of a version: it holds for this text with this line.
fn check(rest: &str, line: &Line) -> String {
    digest(&format!("{rest}\n{}", line.text()))
}

/// The version a file is.
#[must_use]
pub fn version_of(bytes: &[u8]) -> Version {
    let whole = String::from_utf8_lossy(bytes);
    let (rest, said) = split(&whole);
    let text = digest(&rest);
    let mut parts = said.as_deref().unwrap_or_default().split_ascii_whitespace();
    let said = parts.next().unwrap_or_default().to_string();
    let line = Line::read(parts);
    if line.heads.is_empty() {
        // Known by its text.
        let line = Line::of(Event { at: 1, run: format!("t{text}") });
        return Version { id: check(&rest, &line), text, line, says: false, edited: None };
    }
    let id = check(&rest, &line);
    if id == said {
        return Version { id, text, line, says: true, edited: None };
    }
    // Changed by another program since: made from the version the line names.
    let (line, _) = line.then(format!("e{}", digest(&format!("{rest}\n{said}"))));
    Version { id: check(&rest, &line), text, line, says: true, edited: Some(said) }
}

/// The line of the next version, `rest` made from the ones `line` names, and what this window wrote then.
fn next(rest: &str, line: &Line, chain: &Chain) -> (Line, Chain) {
    let line = &line.short();
    let one = line.heads.len() == 1;
    // Its own run goes on only when the last event of it is in the line: a line says that everything before
    // an event is in it too.
    let own = chain.own.as_ref().filter(|e| one && line.runs.get(&e.run) == Some(&e.at)).map(|e| e.run.clone());
    // The second save in a row starts one.
    let again = one && line.heads.first() == chain.last.as_ref();
    let own = own.or_else(|| again.then(|| digest(&format!("{}\n{rest}\n{}", chain.window, line.text()))));
    let is_own = own.is_some();
    // A merge, or the first save: named after what it holds.
    let run = own.unwrap_or_else(|| digest(&format!("{rest}\nmade from\n{}", line.text())));
    let (line, event) = line.then(run);
    let own = if is_own { Some(event.clone()) } else { chain.own.clone() };
    (line, Chain { last: Some(event), own, window: chain.window })
}

/// `bytes` with a line that says that it is a new version made from the ones `from` names. A file that is
/// neither JSON nor a vCard (or JSON on one line) has no place for it and stays as it is.
#[must_use]
pub fn made_from(bytes: &[u8], from: &Line) -> Vec<u8> {
    made_in(bytes, from, &Chain::default()).0
}

/// As [`made_from`], by a window that wrote `chain` of the file last; what it has written then.
#[must_use]
pub fn made_in(bytes: &[u8], from: &Line, chain: &Chain) -> (Vec<u8>, Chain) {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return (bytes.to_vec(), chain.clone());
    };
    let (line, chain) = next(&split(text).0, from, chain);
    (with_line(bytes, &line), chain)
}

/// `bytes`, the text of a version there is, with a line that names others too that are in it.
#[must_use]
pub fn with_line(bytes: &[u8], line: &Line) -> Vec<u8> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return bytes.to_vec();
    };
    let (rest, _) = split(text);
    let line = &line.short();
    let said = format!("{} {}", check(&rest, line), line.text());
    if is_vcard(&rest) {
        // The last line that is the end: a note may hold the words too.
        let mut at = 0;
        let mut end = None;
        for line in rest.split_inclusive('\n') {
            if line.trim_end().eq_ignore_ascii_case("END:VCARD") {
                end = Some(at);
            }
            at += line.len();
        }
        let Some(end) = end else {
            return bytes.to_vec();
        };
        return format!("{}{}\r\n{}", &rest[..end], fold(&format!("{VCARD_PROPERTY}:{said}")), &rest[end..]).into_bytes();
    }
    match rest.strip_prefix("{\n") {
        Some(body) if body.trim() != "}" => format!("{{\n  {JSON_KEY}: \"{said}\",\n{body}").into_bytes(),
        _ => bytes.to_vec(),
    }
}

/// What `theirs` is to `known`.
#[must_use]
pub fn relate(theirs: &Version, known: &Version) -> Relation {
    if theirs.id == known.id || theirs.text == known.text {
        return Relation::Same;
    }
    let (newer, older) = (known.is_before(theirs), theirs.is_before(known));
    // Two edits of a program that keeps the line it read: it does not say whether the second has the first.
    let kept_line = theirs.edited.is_some() && theirs.edited == known.edited;
    if newer {
        Relation::Newer
    } else if !theirs.says || kept_line {
        Relation::Unsaid
    } else if older {
        Relation::Older
    } else {
        Relation::Beside
    }
}

impl Version {
    /// Whether `other` was made from this version (and is another one). The events say it. Only when they say
    /// nothing at all, the text does: a program that writes no line had this one then.
    #[must_use]
    pub fn is_before(&self, other: &Version) -> bool {
        let (before, after) = (other.line.holds(&self.line), self.line.holds(&other.line));
        if before || after {
            return before && !after;
        }
        let had = |line: &Line, v: &Version| line.runs.contains_key(&format!("t{}", v.text));
        self.text != other.text && had(&other.line, self) && !had(&self.line, other)
    }

    /// Whether everything that was done in this version is in `other`, another one: what two devices merged from
    /// the same versions may differ in its text, but holds nothing the other one does not.
    #[must_use]
    pub fn is_held_by(&self, other: &Version) -> bool {
        self.id != other.id && (other.line.holds(&self.line) || self.is_before(other))
    }

    /// Whether the two hold the same events and are two texts all the same: two devices merged them, each for
    /// itself. No edit is in one and not in the other.
    #[must_use]
    pub fn is_twin_of(&self, other: &Version) -> bool {
        self.text != other.text && other.line.holds(&self.line) && self.line.holds(&other.line)
    }

    /// Whether `other` is this version or holds it.
    #[must_use]
    pub fn goes_on_in(&self, other: &Version) -> bool {
        self.id == other.id || self.is_held_by(other)
    }

    /// As [`Version::is_before`], by the events alone.
    #[must_use]
    pub fn is_named_by(&self, other: &Version) -> bool {
        other.line.holds(&self.line) && !self.line.holds(&other.line)
    }

    /// The count of its newest event: of two versions one made from the other has the higher one.
    #[must_use]
    pub fn at(&self) -> u32 {
        self.line.top()
    }
}

#[cfg(test)]
#[path = "lineage_test.rs"]
mod lineage_test;

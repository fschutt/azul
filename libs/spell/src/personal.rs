//! The words a person added: one plain text file for all apps, two of which may change it at once.
//!
//! ```text
//! # Azlin words 1
//! Azlin	1797890000000
//! -hauss	1797890100000
//! ```
//!
//! A line is a word; behind a tab the time of the last change in milliseconds since 1970. A `-` before the word says that it was taken
//! out. What a newer version writes behind the time stays there. A line a person writes by hand needs no time. To merge two lists, each word keeps its later line (in a draw the word stays), so
//! any two copies give the same list in any order, and a removed word does not come back from an old copy.

use std::{
    collections::{btree_map, BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use azul_storage::{
    durable::{self, Mode},
    lock::LockDir,
};

use crate::{
    case::{cap_of, lower, upper, Cap},
    error::SpellError,
    limits,
    store::read_capped,
    words::nfc,
};

const HEAD: &str = "# Azlin words 1";
/// The end of the year 9999: a later time is a mistake or a trick and counts as none.
const LAST_TIME: u64 = 253_402_300_799_999;
/// How long a change waits for the other app.
const LOCK_WAIT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Line {
    /// First, so that the later line is the greater one.
    time: u64,
    /// Then: in a draw the word stays.
    there: bool,
    /// What stands behind the time: a newer version may write it. Kept as it is, until this version changes the word.
    more: String,
}

/// A list of words with its history. Merging is commutative, associative and changes nothing the second time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PersonalWords {
    lines: BTreeMap<String, Line>,
    /// Lines that are no words: comments, and what a newer version may write. They are kept.
    other: BTreeSet<String>,
    /// Every word in capitals.
    capitals: BTreeSet<String>,
}

/// The word as the list keeps it, or why it cannot be one.
fn tidy(word: &str) -> Result<String, SpellError> {
    let word = nfc(word.trim()).replace('’', "'").replace('\u{ad}', "");
    let bad = word.chars().count() > limits::WORD_CHARS
        || word.starts_with(['-', '#'])
        || word.chars().any(|c| c.is_whitespace() || c.is_control())
        || !word.chars().any(char::is_alphabetic);
    if bad {
        return Err(SpellError::Word);
    }
    Ok(word)
}

impl PersonalWords {
    /// Reads the text of a list. A line that is no word is kept as it is.
    ///
    /// # Errors
    /// [`SpellError::TooMany`] past [`limits::PERSONAL_WORDS`] lines.
    pub fn read(text: &str) -> Result<PersonalWords, SpellError> {
        let mut out = PersonalWords::default();
        for line in text.strip_prefix('\u{feff}').unwrap_or(text).lines() {
            if line.trim().is_empty() || line == HEAD {
                continue;
            }
            let (word, time) = line.split_once('\t').unwrap_or((line, ""));
            let (time, more) = time.split_once('\t').unwrap_or((time, ""));
            let (word, there) = word.strip_prefix('-').map_or((word, true), |w| (w, false));
            let time = time.trim().parse().ok().filter(|t| *t <= LAST_TIME).unwrap_or(0);
            match tidy(word) {
                Ok(word) if !line.starts_with('#') => out.put(word, Line { time, there, more: more.to_string() }),
                _ => {
                    out.other.insert(line.to_string());
                }
            }
            if out.lines.len() + out.other.len() > limits::PERSONAL_WORDS {
                return Err(SpellError::TooMany { what: "words of your own", max: limits::PERSONAL_WORDS });
            }
        }
        out.index();
        Ok(out)
    }

    /// The text of the list: sorted, so the same list is the same file.
    #[must_use]
    pub fn write(&self) -> String {
        let mut out = String::from(HEAD);
        out.push('\n');
        for line in &self.other {
            out.push_str(line);
            out.push('\n');
        }
        for (word, line) in &self.lines {
            if !line.there {
                out.push('-');
            }
            out.push_str(word);
            if line.time > 0 || !line.more.is_empty() {
                out.push('\t');
                out.push_str(&line.time.to_string());
            }
            if !line.more.is_empty() {
                out.push('\t');
                out.push_str(&line.more);
            }
            out.push('\n');
        }
        out
    }

    fn put(&mut self, word: String, line: Line) {
        match self.lines.entry(word) {
            btree_map::Entry::Vacant(e) => {
                e.insert(line);
            }
            btree_map::Entry::Occupied(mut e) => {
                if line > *e.get() {
                    e.insert(line);
                }
            }
        }
    }

    fn index(&mut self) {
        self.capitals = self.words().map(upper).collect();
    }

    fn change(&mut self, word: &str, time: u64, there: bool) -> Result<(), SpellError> {
        let word = tidy(word)?;
        let before = self.lines.get(&word).map(|l| (l.time, l.there));
        if before.is_none() && self.lines.len() + self.other.len() >= limits::PERSONAL_WORDS {
            return Err(SpellError::TooMany { what: "words of your own", max: limits::PERSONAL_WORDS });
        }
        if before.is_some_and(|(_, was)| was == there) || (before.is_none() && !there) {
            return Ok(());
        }
        // later than the line before, also when the clock went back
        let time = time.min(LAST_TIME).max(before.map_or(0, |(time, _)| time.saturating_add(1)));
        self.lines.insert(word, Line { time, there, more: String::new() });
        self.index();
        Ok(())
    }

    /// Adds a word. `time`: milliseconds since 1970.
    ///
    /// # Errors
    /// [`SpellError::Word`] for a text that is no word, [`SpellError::TooMany`] when the list is full.
    pub fn add(&mut self, word: &str, time: u64) -> Result<(), SpellError> {
        self.change(word, time, true)
    }

    /// Takes a word out.
    ///
    /// # Errors
    /// As [`PersonalWords::add`].
    pub fn remove(&mut self, word: &str, time: u64) -> Result<(), SpellError> {
        self.change(word, time, false)
    }

    /// Takes in the changes of another copy.
    ///
    /// # Errors
    /// [`SpellError::TooMany`] when both together are too long; this list stays as it was.
    pub fn merge(&mut self, other: &PersonalWords) -> Result<(), SpellError> {
        let mut all = self.clone();
        for (word, line) in &other.lines {
            all.put(word.clone(), line.clone());
        }
        all.other.extend(other.other.iter().cloned());
        if all.lines.len() + all.other.len() > limits::PERSONAL_WORDS {
            return Err(SpellError::TooMany { what: "words of your own", max: limits::PERSONAL_WORDS });
        }
        all.index();
        *self = all;
        Ok(())
    }

    /// The words, sorted, without the removed ones.
    pub fn words(&self) -> impl Iterator<Item = &str> {
        self.lines.iter().filter(|(_, line)| line.there).map(|(word, _)| word.as_str())
    }

    fn has(&self, word: &str) -> bool {
        self.lines.get(word).is_some_and(|l| l.there)
    }

    /// Whether `word` is one of them: as written, at the start of a sentence, in capitals, with an English `'s`.
    #[must_use]
    pub fn accepts(&self, word: &str) -> bool {
        if self.lines.is_empty() {
            return false;
        }
        let word = nfc(word).replace('’', "'").replace('\u{ad}', "");
        let one = |w: &str| {
            self.has(w)
                || match cap_of(w) {
                    Cap::Init => self.has(&lower(w)),
                    Cap::All => self.capitals.contains(&upper(w)),
                    Cap::None | Cap::Mixed => false,
                }
        };
        one(&word) || word.strip_suffix("'s").or_else(|| word.strip_suffix("'S")).is_some_and(one)
    }
}

/// The list in its file. Every change reads the file again under a lock the other apps take too, so no change is lost.
#[derive(Debug, Clone)]
pub struct PersonalFile {
    path: PathBuf,
    locks: LockDir,
    words: PersonalWords,
    /// Time and length of the file as it was read last.
    seen: Option<(SystemTime, u64)>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).ok().and_then(|d| u64::try_from(d.as_millis()).ok()).unwrap_or(0)
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn load(path: &Path) -> Result<PersonalWords, SpellError> {
    let bytes = match read_capped(path, limits::PERSONAL_BYTES, "list of words") {
        Ok(bytes) => bytes,
        Err(SpellError::NotInstalled) => return Ok(PersonalWords::default()),
        Err(e) => return Err(e),
    };
    // a file that is no text is not ours to repair: nothing is written over it
    let text = crate::aff::Encoding::Utf8.decode(&bytes, "list of words")?;
    PersonalWords::read(&text)
}

impl PersonalFile {
    /// The list at `path`; a file that is not there is an empty list. `locks` is the folder every app of the person uses.
    ///
    /// # Errors
    /// The disk's, [`SpellError::NotText`] and [`SpellError::TooMany`].
    pub fn open(path: impl Into<PathBuf>, locks: LockDir) -> Result<PersonalFile, SpellError> {
        let path = path.into();
        let seen = stamp(&path);
        Ok(PersonalFile { words: load(&path)?, path, locks, seen })
    }

    #[must_use]
    pub fn words(&self) -> &PersonalWords {
        &self.words
    }

    /// Adds a word, on the disk too.
    ///
    /// # Errors
    /// Those of [`PersonalWords::add`], [`SpellError::Busy`] and the disk's. The word is not added then.
    pub fn add(&mut self, word: &str) -> Result<(), SpellError> {
        self.change(|words| words.add(word, now()))
    }

    /// Takes a word out, on the disk too.
    ///
    /// # Errors
    /// As [`PersonalFile::add`].
    pub fn remove(&mut self, word: &str) -> Result<(), SpellError> {
        self.change(|words| words.remove(word, now()))
    }

    /// Takes in another copy, for example one of another device.
    ///
    /// # Errors
    /// As [`PersonalFile::add`].
    pub fn merge(&mut self, other: &PersonalWords) -> Result<(), SpellError> {
        self.change(|words| words.merge(other))
    }

    /// Reads the file again when another app changed it; whether the words are others now. Cheap when nothing happened.
    ///
    /// # Errors
    /// Those of [`PersonalFile::open`]; the words stay as they were.
    pub fn refresh(&mut self) -> Result<bool, SpellError> {
        let seen = stamp(&self.path);
        if seen == self.seen {
            return Ok(false);
        }
        let mut words = self.words.clone();
        words.merge(&load(&self.path)?)?;
        self.seen = seen;
        let changed = words != self.words;
        self.words = words;
        Ok(changed)
    }

    fn change(&mut self, change: impl FnOnce(&mut PersonalWords) -> Result<(), SpellError>) -> Result<(), SpellError> {
        let name = format!("azlin-spell/{}", self.path.display());
        let _held = self.locks.lock_best_effort(&name, LOCK_WAIT).map_err(|e| {
            if e.is_busy() {
                SpellError::Busy
            } else {
                SpellError::Disk(e.to_string())
            }
        })?;
        let on_disk = load(&self.path)?;
        // what this app knows counts too: a sync may have put an older copy in place
        let mut words = self.words.clone();
        words.merge(&on_disk)?;
        change(&mut words)?;
        if words != on_disk {
            durable::replace(&self.path, words.write().as_bytes(), Mode::Private).map_err(|e| SpellError::disk(&e))?;
        }
        self.seen = stamp(&self.path);
        self.words = words;
        Ok(())
    }
}

#[cfg(test)]
#[path = "personal_test.rs"]
mod personal_test;

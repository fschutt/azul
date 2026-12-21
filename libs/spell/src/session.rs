//! What an editor uses: it hands over a paragraph and gets the marks of the words that are wrong.
//!
//! ```text
//! let mut session = Session::new(vec![german, english]);
//! let marks = session.check(&Paragraph { key: 7, text: "Das Hauss ist rot.", ..Paragraph::default() });
//! // marks[0].range is 4..9; a red line goes under it
//! let words = session.suggest(7, marks[0].id, &SuggestLimits::default());
//! ```
//!
//! * A paragraph is checked in the language that knows more of its words.
//! * A verdict is kept for each word, so a paragraph that changed by one word costs one look. Nothing is checked twice.
//! * A mark keeps its id while its word stays, wherever the text around it moves.
//!
//! A session belongs to one thread; the dictionaries in it are shared.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    sync::Arc,
};

use crate::{
    dict::{Dictionary, Verdict},
    hash::FastHash,
    limits,
    personal::PersonalWords,
    suggest::SuggestLimits,
    words::{is_camel, is_left_alone, words, Word, WordOptions},
};

/// A mark, the same while its word stays in the paragraph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MarkId(pub u64);

/// A word that is wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub id: MarkId,
    /// Its bytes in the text of the paragraph.
    pub range: Range<usize>,
    pub word: String,
}

/// A paragraph as the editor has it.
#[derive(Debug, Clone, Copy, Default)]
pub struct Paragraph<'a> {
    /// The editor's own name for it.
    pub key: u64,
    pub text: &'a str,
    /// Bytes that are no text: code, a field, a link.
    pub skip: &'a [Range<usize>],
    /// Where the person types right now: the word that ends or lies there is not marked yet. `None` when the caret only stands
    /// somewhere, or the mark would go when a person clicks on it.
    pub typing_at: Option<usize>,
}

#[derive(Debug, Default)]
struct State {
    text: String,
    skip: Vec<Range<usize>>,
    typing_at: Option<usize>,
    language: usize,
    marks: Vec<Mark>,
    /// The words and choices the marks were made with.
    generation: u64,
}

const UNKNOWN: u8 = 0;
const RIGHT: u8 = 1;
const WRONG: u8 = 2;
const UNSURE: u8 = 3;

/// The checker of one document.
#[derive(Debug, Default)]
pub struct Session {
    dictionaries: Vec<Arc<Dictionary>>,
    personal: PersonalWords,
    ignored: PersonalWords,
    options: WordOptions,
    paragraphs: HashMap<u64, State, FastHash>,
    verdicts: HashMap<String, [u8; limits::LANGUAGES], FastHash>,
    next_id: u64,
    generation: u64,
    looks: u64,
}

impl Session {
    /// A session with these languages, the preferred one first. More than [`limits::LANGUAGES`] are left out.
    #[must_use]
    pub fn new(dictionaries: Vec<Arc<Dictionary>>) -> Session {
        let mut out = Session::default();
        out.set_dictionaries(dictionaries);
        out
    }

    /// Other languages: a dictionary was loaded or removed.
    pub fn set_dictionaries(&mut self, mut dictionaries: Vec<Arc<Dictionary>>) {
        dictionaries.truncate(limits::LANGUAGES);
        self.dictionaries = dictionaries;
        self.verdicts.clear();
        self.paragraphs.values_mut().for_each(|p| p.language = 0);
        self.generation += 1;
    }

    /// The person's own words, after one was added or removed.
    pub fn set_personal(&mut self, words: PersonalWords) {
        self.personal = words;
        self.generation += 1;
    }

    /// Leaves `word` alone in this document until it is closed.
    pub fn ignore(&mut self, word: &str) {
        if self.ignored.add(word, 0).is_ok() {
            self.generation += 1;
        }
    }

    pub fn set_options(&mut self, options: WordOptions) {
        self.options = options;
        self.generation += 1;
    }

    /// The paragraph is gone from the document.
    pub fn forget(&mut self, key: u64) {
        self.paragraphs.remove(&key);
    }

    /// The marks of a paragraph as it was checked last.
    #[must_use]
    pub fn marks(&self, key: u64) -> &[Mark] {
        self.paragraphs.get(&key).map(|p| p.marks.as_slice()).unwrap_or_default()
    }

    /// The language a paragraph was checked in.
    #[must_use]
    pub fn language(&self, key: u64) -> Option<&str> {
        Some(self.dictionaries.get(self.paragraphs.get(&key)?.language)?.lang())
    }

    /// How many words were looked up in a dictionary since the session began.
    #[must_use]
    pub fn looks(&self) -> u64 {
        self.looks
    }

    /// Checks a paragraph. Call it when its text changed, when the person stops typing in it, and for every paragraph on the screen
    /// after [`Session::set_personal`], [`Session::ignore`] and [`Session::set_dictionaries`]; without a change it costs a comparison.
    pub fn check(&mut self, paragraph: &Paragraph<'_>) -> &[Mark] {
        let key = paragraph.key;
        let same = self.paragraphs.get(&key).is_some_and(|p| {
            p.generation == self.generation
                && p.typing_at == paragraph.typing_at
                && p.text == paragraph.text
                && p.skip == paragraph.skip
        });
        if !same {
            let old = self.paragraphs.remove(&key).unwrap_or_default();
            if self.paragraphs.len() >= limits::PARAGRAPHS {
                self.paragraphs.clear();
            }
            let new = self.fresh(paragraph, old);
            self.paragraphs.insert(key, new);
        }
        self.marks(key)
    }

    fn fresh(&mut self, paragraph: &Paragraph<'_>, old: State) -> State {
        let found = words(paragraph.text, self.options, paragraph.skip);
        let language = self.language_of(&found, old.language);
        let mut wrong: Vec<&Word<'_>> = Vec::new();
        if language < self.dictionaries.len() {
            for word in &found {
                // a word stays unmarked while it is typed
                let typing = paragraph.typing_at.is_some_and(|at| word.range.start < at && at <= word.range.end);
                if !typing && self.verdict(language, word) == Verdict::Wrong {
                    wrong.push(word);
                    if wrong.len() == limits::PARAGRAPH_MARKS {
                        break;
                    }
                }
            }
        }
        let marks = self.name(&old, paragraph.text, &wrong);
        State {
            text: paragraph.text.to_string(),
            skip: paragraph.skip.to_vec(),
            typing_at: paragraph.typing_at,
            language,
            marks,
            generation: self.generation,
        }
    }

    /// The dictionary that knows most of `found`. Between equals the one of before, then the first.
    fn language_of(&mut self, found: &[Word<'_>], before: usize) -> usize {
        let n = self.dictionaries.len();
        if n < 2 {
            return 0;
        }
        let mut hits = vec![0usize; n];
        for word in found {
            for (language, hits) in hits.iter_mut().enumerate() {
                if self.verdict(language, word) == Verdict::Right {
                    *hits += 1;
                }
            }
        }
        let best = hits.iter().copied().max().unwrap_or(0);
        if hits.get(before) == Some(&best) {
            return before;
        }
        hits.iter().position(|h| *h == best).unwrap_or(0)
    }

    fn verdict(&mut self, language: usize, word: &Word<'_>) -> Verdict {
        if self.personal.accepts(word.text) || self.ignored.accepts(word.text) {
            return Verdict::Right;
        }
        let verdict = self.look(language, word.text, word.hyphen_before, word.hyphen_after);
        if verdict != Verdict::Wrong {
            return verdict;
        }
        if word.dot_after && self.look(language, &format!("{}.", word.text), false, false) == Verdict::Right {
            return Verdict::Right;
        }
        if word.text.contains('-') {
            // US-Exporte, E-Mail, AzWriter-Datei: every part is right or is left alone by itself
            let last = word.text.split('-').count() - 1;
            let good = word.text.split('-').enumerate().all(|(i, part)| {
                is_left_alone(part, self.options)
                    || self.personal.accepts(part)
                    || self.ignored.accepts(part)
                    || self.look(language, part, false, i < last) != Verdict::Wrong
            });
            if good {
                return Verdict::Right;
            }
        }
        if is_camel(word.text) {
            // fileName: code, or a name
            return Verdict::Unsure;
        }
        verdict
    }

    /// The verdict of a dictionary, from memory when the word was there before.
    fn look(&mut self, language: usize, word: &str, before: bool, after: bool) -> Verdict {
        // half a word has a verdict of its own; no word has a line break in it
        let key = match (before, after) {
            (false, false) => word.to_string(),
            (true, false) => format!("\n{word}"),
            (false, true) => format!("\r{word}"),
            (true, true) => format!("\n\r{word}"),
        };
        let known = self.verdicts.get(&key).and_then(|v| v.get(language)).copied().unwrap_or(UNKNOWN);
        match known {
            RIGHT => return Verdict::Right,
            WRONG => return Verdict::Wrong,
            UNSURE => return Verdict::Unsure,
            _ => {}
        }
        let Some(dictionary) = self.dictionaries.get(language) else { return Verdict::Unsure };
        let verdict = dictionary.check_joined(word, before, after);
        self.looks += 1;
        if self.verdicts.len() >= limits::SESSION_WORDS && !self.verdicts.contains_key(&key) {
            self.verdicts.clear();
        }
        if let Some(slot) = self.verdicts.entry(key).or_insert([UNKNOWN; limits::LANGUAGES]).get_mut(language) {
            *slot = match verdict {
                Verdict::Right => RIGHT,
                Verdict::Wrong => WRONG,
                Verdict::Unsure => UNSURE,
            };
        }
        verdict
    }

    /// The marks of `wrong`: a word that was marked before keeps its id.
    fn name(&mut self, old: &State, text: &str, wrong: &[&Word<'_>]) -> Vec<Mark> {
        let (a, b) = (old.text.as_bytes(), text.as_bytes());
        let head = a.iter().zip(b).take_while(|(x, y)| x == y).count();
        let room = a.len().min(b.len()) - head;
        let tail = a.iter().rev().zip(b.iter().rev()).take(room).take_while(|(x, y)| x == y).count();
        // where the old marks are in the new text; those in the part that changed are found by their word
        let mut moved: HashMap<(usize, usize), MarkId, FastHash> = HashMap::default();
        let mut changed: HashMap<&str, Vec<MarkId>, FastHash> = HashMap::default();
        for mark in old.marks.iter().rev() {
            if mark.range.end <= head {
                moved.insert((mark.range.start, mark.range.end), mark.id);
            } else if mark.range.start >= a.len() - tail {
                let place = |at: usize| at + b.len() - a.len();
                moved.insert((place(mark.range.start), place(mark.range.end)), mark.id);
            } else {
                changed.entry(&mark.word).or_default().push(mark.id);
            }
        }
        let mut used: HashSet<MarkId, FastHash> = HashSet::default();
        let mut out: Vec<(Option<MarkId>, &Word<'_>)> = Vec::with_capacity(wrong.len());
        for word in wrong {
            let id = moved.get(&(word.range.start, word.range.end)).copied().filter(|id| used.insert(*id));
            out.push((id, word));
        }
        out.into_iter()
            .map(|(id, word)| {
                let id = id.or_else(|| changed.get_mut(word.text).and_then(Vec::pop)).unwrap_or_else(|| {
                    self.next_id += 1;
                    MarkId(self.next_id)
                });
                Mark { id, range: word.range.clone(), word: word.text.to_string() }
            })
            .collect()
    }

    /// Corrections for a mark, best first, in the language of its paragraph. It can take as long as `limits` says: call it when the
    /// person opens the menu, not for every mark.
    #[must_use]
    pub fn suggest(&self, key: u64, id: MarkId, limits: &SuggestLimits) -> Vec<String> {
        let Some(state) = self.paragraphs.get(&key) else { return Vec::new() };
        let (Some(mark), Some(dictionary)) =
            (state.marks.iter().find(|m| m.id == id), self.dictionaries.get(state.language))
        else {
            return Vec::new();
        };
        dictionary.suggest_with(&mark.word, self.personal.words(), limits)
    }
}

#[cfg(test)]
#[path = "session_test.rs"]
mod session_test;

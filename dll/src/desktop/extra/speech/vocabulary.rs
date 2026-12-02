//! Session speech-recognition vocabulary handling (`Vocabulary`).
//!
//! Normalizes user-supplied words/identifiers and chooses recognition hints per backend:
//! - System recognizers preserve compound identifiers (`CssError`, `snake_case`) directly.
//! - The built-in model (Whistle) receives identifiers plus their lowercased spoken parts
//!   via [`Vocabulary::with_spoken_parts`] because it transcribes split words more reliably.

use std::collections::HashSet;

use super::recognizer::Word;

/// The words a recognizer is asked to favour, kept to limits.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Vocabulary {
    /// Normalized entries as supplied by the application.
    entries: Vec<String>,
    /// The words of the entries, compared by [`key`].
    keys: HashSet<String>,
}

/// A word as it is compared: lower case, letters, digits and underscores only, so "Enum," is
/// "enum" and "unwrap_or_else" stays one word.
#[must_use]
pub fn key(word: &str) -> String {
    word.chars()
        .filter(|c| c.is_alphanumeric() || *c == '_')
        .flat_map(char::to_lowercase)
        .collect()
}

/// Returns whether `entry` looks like an identifier (`snake_case`, `CssError`, `HTTPRequest`),
/// excluding plain acronyms or single capitalized words like `CSS`, `JSON`, or `Rust`.
#[must_use]
pub fn looks_like_identifier(entry: &str) -> bool {
    let chars: Vec<char> = entry.chars().collect();
    if chars.contains(&'_') && chars.iter().any(|c| c.is_alphanumeric()) {
        return true;
    }
    for at in 1..chars.len() {
        let (before, here) = (chars[at - 1], chars[at]);
        if !here.is_uppercase() {
            continue;
        }
        if before.is_lowercase() {
            return true;
        }
        if before.is_uppercase() && at >= 2 && chars.get(at + 1).is_some_and(|next| next.is_lowercase()) {
            return true;
        }
    }
    false
}

/// Splits an identifier into lowercase space-separated spoken words (`CssError` -> `"css error"`,
/// `x86_64` -> `"x86 64"`), returning `None` for non-identifiers, phrases, or single words.
///
/// Digits stay attached to preceding letters; an uppercase letter after a digit starts a new word.
#[must_use]
pub fn spoken_parts(entry: &str) -> Option<String> {
    let entry = entry.trim();
    if entry.is_empty() || entry.split_whitespace().count() != 1 || !looks_like_identifier(entry) {
        return None;
    }
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = entry.chars().collect();
    for (at, &c) in chars.iter().enumerate() {
        if !c.is_alphanumeric() {
            // An underscore (or any other mark) ends the word.
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            continue;
        }
        let begins = at > 0
            && !current.is_empty()
            && c.is_uppercase()
            && (chars[at - 1].is_lowercase()
                || chars[at - 1].is_ascii_digit()
                || (chars[at - 1].is_uppercase() && chars.get(at + 1).is_some_and(|next| next.is_lowercase())));
        if begins {
            words.push(std::mem::take(&mut current));
        }
        current.extend(c.to_lowercase());
    }
    if !current.is_empty() {
        words.push(current);
    }
    (words.len() > 1).then(|| words.join(" "))
}

impl Vocabulary {
    /// Returns a copy inserting spoken parts after each identifier (if not already present),
    /// truncated to `max_entries`, along with whether any entries were omitted.
    #[must_use]
    pub fn with_spoken_parts(&self, max_entries: usize) -> (Self, bool) {
        let has = |list: &[String], text: &str| list.iter().any(|e| e.eq_ignore_ascii_case(text));
        let mut sent: Vec<String> = Vec::new();
        let mut left_out = false;
        for entry in &self.entries {
            if has(&sent, entry) {
                continue;
            }
            if sent.len() >= max_entries {
                left_out = true;
                break;
            }
            sent.push(entry.clone());
            if let Some(parts) = spoken_parts(entry) {
                if !has(&self.entries, &parts) && !has(&sent, &parts) {
                    if sent.len() >= max_entries {
                        left_out = true;
                        break;
                    }
                    sent.push(parts);
                }
            }
        }
        (Self::of(sent), left_out)
    }

    /// Sanitizes `words` to at most `max_entries` of `max_chars` characters (stripping control
    /// characters and empty entries), returning an optional truncation notice.
    #[must_use]
    pub fn from_words(words: &[String], max_entries: usize, max_chars: usize) -> (Self, Option<String>) {
        let mut entries = Vec::new();
        let mut cut = false;
        for word in words {
            let clean: String = word.chars().filter(|c| !c.is_control()).collect();
            let clean = clean.trim();
            if clean.is_empty() {
                continue;
            }
            if entries.len() >= max_entries {
                cut = true;
                break;
            }
            let clean: String = if clean.chars().count() > max_chars {
                cut = true;
                clean.chars().take(max_chars).collect()
            } else {
                clean.to_string()
            };
            entries.push(clean);
        }
        let note = cut.then(|| format!("the vocabulary was cut to {max_entries} words of at most {max_chars} characters"));
        (Self::of(entries), note)
    }

    fn of(entries: Vec<String>) -> Self {
        let keys = entries
            .iter()
            .flat_map(|entry| entry.split_whitespace())
            .map(key)
            .filter(|k| !k.is_empty())
            .collect();
        Self { entries, keys }
    }

    /// The first `count` entries (for a recognizer that takes fewer), and whether some were left
    /// out.
    #[must_use]
    pub fn first(&self, count: usize) -> (Self, bool) {
        if self.entries.len() <= count {
            return (self.clone(), false);
        }
        (Self::of(self.entries[..count].to_vec()), true)
    }

    /// Returns the cleaned vocabulary entries.
    #[must_use]
    pub fn entries(&self) -> &[String] {
        &self.entries
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// One entry a line, for an engine that takes its keywords as one text.
    #[must_use]
    pub fn joined(&self) -> String {
        self.entries.join("\n")
    }

    /// Whether `word` is a word of the vocabulary: its case and its punctuation do not matter,
    /// and a phrase of the vocabulary holds each of its words.
    #[must_use]
    pub fn marks(&self, word: &str) -> bool {
        let k = key(word);
        !k.is_empty() && self.keys.contains(&k)
    }

    /// Marks the words of an answer that are words of the vocabulary ([`Self::marks`]).
    pub fn mark(&self, words: &mut [Word]) {
        for word in words {
            word.biased |= self.marks(&word.text);
        }
    }

    /// Returns whether any entry (or word in a phrase) looks like an identifier ([`looks_like_identifier`]).
    #[must_use]
    pub fn has_identifier(&self) -> bool {
        self.entries
            .iter()
            .flat_map(|entry| entry.split_whitespace())
            .any(looks_like_identifier)
    }
}

#[cfg(test)]
#[path = "vocabulary_test.rs"]
mod vocabulary_test;

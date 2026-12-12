//! Complete word (`Alt+/`, Emacs' `dabbrev`): the word before the caret is completed from the words of the
//! open files, the ones nearest to the caret first, then from the names the index knows. Pressing the key
//! again takes the next one; after the last the word typed comes back. Plain Rust over lines; no window in it.

/// The most lines scanned of one file (outward from the caret's line).
pub const SCAN_LINES: usize = 20_000;

/// The most candidates one word gets.
pub const MAX_CANDIDATES: usize = 200;

/// The longest word (bytes) that is a candidate.
const MAX_WORD_BYTES: usize = 120;

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The word that ends at byte `col` of `line`: where it starts and the word. Empty when the caret does not
/// follow a word.
#[must_use]
pub fn word_before(line: &str, col: usize) -> (usize, &str) {
    let mut end = col.min(line.len());
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    let mut start = end;
    for (i, c) in line[..end].char_indices().rev() {
        if is_word(c) {
            start = i;
        } else {
            break;
        }
    }
    (start, &line[start..end])
}

/// The words of `line` (runs of letters, digits and `_`).
fn words_of(line: &str) -> impl Iterator<Item = &str> {
    line.split(|c: char| !is_word(c)).filter(|w| !w.is_empty() && w.len() <= MAX_WORD_BYTES)
}

/// Whether `word` completes `prefix`: it starts with it, in any case unless the prefix has a capital, and
/// is longer.
fn completes(prefix: &str, word: &str, fold: bool) -> bool {
    if word.len() <= prefix.len() || !word.is_char_boundary(prefix.len()) {
        return false;
    }
    let head = &word[..prefix.len()];
    if fold {
        head.to_lowercase() == prefix.to_lowercase()
    } else {
        head == prefix
    }
}

/// `word` as it is inserted: what was typed stays as it was typed, the rest is the word's.
#[must_use]
pub fn insertion(prefix: &str, word: &str) -> String {
    format!("{prefix}{}", &word[prefix.len().min(word.len())..])
}

/// A file whose words are looked at.
pub struct Source<'a> {
    /// Line `i` of the file.
    pub line: &'a dyn Fn(usize) -> String,
    pub count: usize,
    /// The line the scan starts from: the caret's, or the first for a file the caret is not in.
    pub focus: usize,
}

/// The lines of a source in the order they are looked at: the focus line, then the one before it, the one
/// after it, two before, two after, and so on; at most [`SCAN_LINES`].
fn order(count: usize, focus: usize) -> Vec<usize> {
    if count == 0 {
        return Vec::new();
    }
    let focus = focus.min(count - 1);
    let mut lines = vec![focus];
    let mut distance = 1;
    while lines.len() < SCAN_LINES && (distance <= focus || focus + distance < count) {
        if distance <= focus {
            lines.push(focus - distance);
        }
        if focus + distance < count && lines.len() < SCAN_LINES {
            lines.push(focus + distance);
        }
        distance += 1;
    }
    lines
}

/// The candidates for `prefix`: the words of `sources` (nearest to the focus first) that complete it, then the
/// `from_index` names; each once, as they are inserted, the word typed itself left out; at most
/// [`MAX_CANDIDATES`].
#[must_use]
pub fn candidates(prefix: &str, from_index: &[String], sources: &[Source<'_>]) -> Vec<String> {
    if prefix.is_empty() {
        return Vec::new();
    }
    let fold = !prefix.chars().any(char::is_uppercase);
    let mut out: Vec<String> = Vec::new();
    let add = |word: &str, out: &mut Vec<String>| {
        if out.len() < MAX_CANDIDATES && completes(prefix, word, fold) {
            let text = insertion(prefix, word);
            if !out.contains(&text) {
                out.push(text);
            }
        }
    };
    for source in sources {
        for line in order(source.count, source.focus) {
            let text = (source.line)(line);
            for word in words_of(&text) {
                add(word, &mut out);
            }
            if out.len() >= MAX_CANDIDATES {
                return out;
            }
        }
    }
    for name in from_index {
        add(name, &mut out);
    }
    out
}

/// Where a completion started and what it offers: pressing the key again goes on through it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cycle {
    /// The line and the byte column where the word starts.
    pub line: usize,
    pub start: usize,
    /// The word as it was typed.
    pub original: String,
    pub options: Vec<String>,
    /// The option shown: `None` while the word typed is.
    pub at: Option<usize>,
    /// What the line holds from `start` to the caret now.
    pub shown: String,
}

impl Cycle {
    /// A completion of the word `original` that starts at `start` of `line`.
    #[must_use]
    pub fn new(line: usize, start: usize, original: &str, options: Vec<String>) -> Cycle {
        Cycle { line, start, original: original.to_string(), options, at: None, shown: original.to_string() }
    }

    /// The next text to show: the next option; after the last, the word typed; and so on.
    pub fn advance(&mut self) -> &str {
        self.at = match self.at {
            None if self.options.is_empty() => None,
            None => Some(0),
            Some(i) if i + 1 < self.options.len() => Some(i + 1),
            Some(_) => None,
        };
        self.shown = match self.at {
            Some(i) => self.options[i].clone(),
            None => self.original.clone(),
        };
        &self.shown
    }

    /// Whether the caret still stands right after the text this completion put in: on the line, from `start`
    /// to `col` holding exactly what was shown.
    #[must_use]
    pub fn holds(&self, line: usize, text: &str, col: usize) -> bool {
        line == self.line && col == self.start + self.shown.len() && text.get(self.start..col) == Some(self.shown.as_str())
    }
}

#[cfg(test)]
#[path = "complete_test.rs"]
mod tests;

//! A long question on several pages.
//!
//! The dialog of a system shows a few lines and cuts the rest, and the rest could be what the person would say no to: the last host of a list, or the secret
//! behind it. So a long question is cut into pages that are shown whole, one after the other. Each has a button for the next page and one for no, and only
//! the last one takes the yes. Nobody reads page after page for ever, so a question of more than [`MOST_PAGES`] is not asked.
//!
//! A page is full by its lines too: thirty names of hosts have a line each, and the same letters in small words have a third of it. The lines can be counted
//! because a question has only letters whose width is known ([`crate::signs::written_out`]).

use std::fmt;

use crate::{
    dialog::Said,
    signs::{self, Width},
};

/// What the dialog of macOS shows whole. A question that fits is one page.
const WHOLE: Room = Room { signs: 300, lines: 9 };
/// A page of several is shorter: the last one also says for how many pages the yes is, and that can be two lines.
const PAGE: Room = Room { signs: 250, lines: 7 };
/// So many halves of a letter ([`Width::Halves`]) a line of a dialog has at least: 42 letters.
const LINE: usize = 84;
pub const MOST_PAGES: usize = 8;

/// The question has more pages than a person reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooLong {
    pub pages: usize,
}

impl fmt::Display for TooLong {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "this question has {} pages, and {MOST_PAGES} are the most that a person is asked to read", self.pages)
    }
}

/// One page, and where it stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    /// The first one is 1.
    pub number: usize,
    pub of: usize,
    pub text: String,
}

/// What a person did with a page that is not the last one.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turned {
    Next,
    No,
    NoAnswer,
    /// The system could not show it.
    NotShown,
}

/// A question, cut into pages. There is at least one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pages(Vec<String>);

impl Pages {
    pub fn of(question: &str) -> Result<Pages, TooLong> {
        let question = signs::question(question);
        if question.split(' ').fold(Filled::NOTHING, Filled::and).fits(WHOLE) {
            return Ok(Pages(vec![question]));
        }
        let pages = cut(&question);
        if pages.len() > MOST_PAGES { Err(TooLong { pages: pages.len() }) } else { Ok(Pages(pages)) }
    }

    pub fn count(&self) -> usize {
        self.0.len()
    }

    /// The pages that stand before the last one.
    pub fn before_the_last(&self) -> Vec<Page> {
        let all = self.0.iter().enumerate().map(|(at, text)| Page { number: at + 1, of: self.count(), text: text.clone() });
        all.take(self.count().saturating_sub(1)).collect()
    }

    pub fn last(&self) -> Page {
        Page { number: self.count(), of: self.count(), text: self.0.last().cloned().unwrap_or_default() }
    }

    /// The words of the dialog that takes the yes. They end the sentence "AzCI is trying to ...".
    pub fn reason(&self) -> String {
        let last = self.last();
        if last.of == 1 { last.text } else { format!("get your yes to all {0} pages. {0} of {0}: {1}", last.of, last.text) }
    }

    /// Shows page after page. `ask` gets the words of the last one, and nobody gives a yes but `ask`.
    pub fn turn(&self, show: &mut dyn FnMut(&Page) -> Turned, ask: &mut dyn FnMut(&str) -> Said) -> Said {
        for page in self.before_the_last() {
            match show(&page) {
                Turned::Next => {}
                Turned::No => return Said::No,
                Turned::NoAnswer => return Said::NoAnswer,
                Turned::NotShown => return Said::NotAsked,
            }
        }
        ask(&self.reason())
    }
}

/// So much a page has room for.
#[derive(Clone, Copy)]
struct Room {
    signs: usize,
    lines: usize,
}

/// So much of a page has words on it.
#[derive(Clone, Copy)]
struct Filled {
    signs: usize,
    lines: usize,
    /// Of the last line, as in [`Width::Halves`].
    halves: usize,
}

impl Filled {
    const NOTHING: Filled = Filled { signs: 0, lines: 1, halves: 0 };

    /// With one more word. One that has no room on the line any more starts a new one, and one that is longer than a line fills several.
    fn and(self, word: &str) -> Filled {
        let width: usize = word.chars().map(halves_of).sum();
        let before = match self.halves {
            0 => self,
            halves if halves + BLANK + width <= LINE => Filled { signs: self.signs + 1, halves: halves + BLANK, ..self },
            _ => Filled { signs: self.signs + 1, lines: self.lines + 1, halves: 0 },
        };
        word.chars().fold(before, Filled::and_sign)
    }

    fn and_sign(self, sign: char) -> Filled {
        let (signs, width) = (self.signs + 1, halves_of(sign));
        if self.halves + width <= LINE { Filled { signs, halves: self.halves + width, ..self } } else { Filled { signs, lines: self.lines + 1, halves: width } }
    }

    fn fits(self, room: Room) -> bool {
        self.signs <= room.signs && self.lines <= room.lines
    }
}

/// The blank between two words.
const BLANK: usize = 2;

fn halves_of(sign: char) -> usize {
    match signs::width(sign) {
        Width::Halves(halves) => halves,
        // a question has none of them
        Width::NotKnown => LINE,
    }
}

/// Cuts between two words, and where there is one behind the `;` between two lines of the question: the name of a host or of a secret stays in one piece. A word
/// that is longer than a page goes on on the next one. `question`: words with one blank between them.
fn cut(question: &str) -> Vec<String> {
    let (mut pages, mut rest) = (Vec::new(), question);
    while !rest.is_empty() {
        let (page, more) = rest.split_at(end_of_page(rest));
        pages.push(page.trim_end().to_string());
        rest = more.trim_start();
    }
    pages
}

/// Where the page ends that `rest` begins with.
fn end_of_page(rest: &str) -> usize {
    // no more than this has room, whatever comes after it
    let near = rest.char_indices().nth(PAGE.signs + 2).map_or(rest, |(at, _)| &rest[..at]);
    let (mut filled, mut end, mut line) = (Filled::NOTHING, 0, 0);
    for word in near.split_inclusive(' ') {
        filled = filled.and(word.trim_end());
        if !filled.fits(PAGE) {
            return match (line, end) {
                (_, 0) => part_of_a_word(near),
                // a page that is half empty for the sake of a line only makes more pages
                (line, end) if line * 4 >= end * 3 => line,
                (_, end) => end,
            };
        }
        end += word.len();
        if word.ends_with("; ") {
            line = end;
        }
    }
    end
}

/// As much of a word as a page has room for, when the word is longer than that.
fn part_of_a_word(word: &str) -> usize {
    let mut filled = Filled::NOTHING;
    for (at, sign) in word.char_indices() {
        filled = filled.and_sign(sign);
        if !filled.fits(PAGE) {
            return at;
        }
    }
    word.len()
}

#[cfg(test)]
#[path = "pages_test.rs"]
mod tests;

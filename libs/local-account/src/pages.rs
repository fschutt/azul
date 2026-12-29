//! A long question on several pages.
//!
//! The dialog of a system shows a few lines and cuts the rest, and the rest could be what the person would say no to: the last host of a list, or the secret
//! behind it. So a long question is cut into pages that are shown whole, one after the other. Each has a button for the next page and one for no, and only
//! the last one takes the yes. Nobody reads page after page for ever, so a question of more than [`MOST_PAGES`] is not asked.

use std::fmt;

use crate::dialog::Said;

/// So many characters the dialog of macOS shows whole. A question of no more is one page.
const MOST_CHARS: usize = 300;
/// A page of several is shorter: the last one also says for how many pages the yes is.
const PAGE_CHARS: usize = 250;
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
        let question = question.trim();
        if question.chars().count() <= MOST_CHARS {
            return Ok(Pages(vec![question.to_string()]));
        }
        let pages = cut(question);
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

/// Cuts between two words, and where there is one behind the `;` between two lines of the question: the name of a host or of a secret stays in one piece. A word
/// that is longer than a page goes on on the next one.
fn cut(question: &str) -> Vec<String> {
    let (mut pages, mut rest) = (Vec::new(), question);
    while !rest.is_empty() {
        let end = match rest.char_indices().nth(PAGE_CHARS) {
            None => rest.len(),
            Some((full, _)) => end_in(&rest[..full], rest[full..].starts_with(' ')),
        };
        let (page, more) = rest.split_at(end);
        pages.push(page.trim_end().to_string());
        rest = more.trim_start();
    }
    pages
}

/// Where a page ends that `full` would fill. `is_word_end`: a space comes after it.
fn end_in(full: &str, is_word_end: bool) -> usize {
    match (full.rfind("; "), full.rfind(' ')) {
        // a page that is half empty for the sake of a line only makes more pages
        (Some(at), _) if at * 4 >= full.len() * 3 => at + 1,
        _ if is_word_end => full.len(),
        (_, Some(at)) => at,
        (_, None) => full.len(),
    }
}

#[cfg(test)]
#[path = "pages_test.rs"]
mod tests;

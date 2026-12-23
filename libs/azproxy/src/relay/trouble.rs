//! The questions of the app that ended with an error, for the log of the site. An app says little of them: WordPress shows "Database Error" and nothing
//! else. So a line names the question, the number of the error and the way that the question took ([`Way`]).
//!
//! A question holds what a visitor typed, and so may the sentence of a database (`Duplicate entry 'a@b.c'`). Neither is noted: of the question the line has
//! the words and the names, with `?` for each value, and of the database the number and the state of its error.
//!
//! What is held and what is said is capped: an app whose database is gone fails at each question of each page.

use std::{
    collections::BTreeMap,
    ops::Range,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use super::backend::RelayError;
use crate::{
    answers::ahead::Reader,
    sqlgate::tokens::{placed, Rules, Token},
};

/// The same trouble is said again after this time.
const SAY_AGAIN: Duration = Duration::from_secs(600);
/// The most troubles that are told apart in that time; the others are counted.
const MOST_KINDS: usize = 24;
/// The bytes of a question that are looked at, and the letters of it in a line.
const MOST_READ: usize = 4 * 1024;
const MOST_SHOWN: usize = 300;
/// "Table doesn't exist", to somebody who asks whether it does.
const NO_SUCH_TABLE: u16 = 1146;
/// "You have an error in your SQL syntax".
const NOT_SQL: u16 = 1064;

/// Whose page asked, and so which code answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Way {
    /// A connection of its own ([`super::front::commands`]): a job, the shell, a form that is sent, a site without kept answers.
    App,
    /// A page for everybody, from the kept answers ([`super::everybody`]).
    Everybody,
    /// A visitor with a cart or a language.
    Visitor,
    /// Somebody who may be signed in, with questions that are asked ahead.
    Person,
}

impl Way {
    fn text(self) -> &'static str {
        match self {
            Way::App => "at its own connection",
            Way::Everybody => "for a page for everybody",
            Way::Visitor => "for the page of a visitor",
            Way::Person => "for the page of a person who may be signed in",
        }
    }
}

impl From<&Reader> for Way {
    fn from(reader: &Reader) -> Way {
        match reader {
            Reader::Everybody => Way::Everybody,
            Reader::Visitor => Way::Visitor,
            Reader::Person(_) => Way::Person,
        }
    }
}

/// How a question ended.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Fault {
    /// The database answered with this error.
    Database { code: u16, state: String },
    /// Nothing of an answer came ([`RelayError::code`]).
    NoAnswer(&'static str),
    /// The answer ended in the middle, or the app was gone.
    Cut,
    /// The database counted as gone, and nothing was kept for the question.
    Away,
    /// The relay does not pass it on.
    NotRun(&'static str),
}

impl Fault {
    /// The fault that an answer says: `packet` is one packet of the database, without its head.
    pub(super) fn in_packet(packet: &[u8]) -> Option<Fault> {
        let [0xFF, low, high, rest @ ..] = packet else { return None };
        let state = match rest {
            [b'#', state @ ..] if state.len() >= 5 => state[..5].iter().filter(|c| c.is_ascii_alphanumeric()).map(|c| char::from(*c)).collect(),
            _ => String::new(),
        };
        Some(Fault::Database { code: u16::from_le_bytes([*low, *high]), state })
    }

    fn text(&self) -> String {
        match self {
            Fault::Database { code, state } if state.is_empty() => format!("the database says error {code}"),
            Fault::Database { code, state } => format!("the database says error {code} ({state})"),
            Fault::NoAnswer(why) => format!("no answer of the database ({why})"),
            Fault::Cut => "its answer ended in the middle".to_string(),
            Fault::Away => "the database counts as gone, and no answer is kept".to_string(),
            Fault::NotRun(what) => format!("the relay does not run {what}"),
        }
    }
}

impl From<&RelayError> for Fault {
    fn from(error: &RelayError) -> Fault {
        Fault::NoAnswer(error.code())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Trouble {
    way: Way,
    fault: Fault,
    question: String,
}

#[derive(Default)]
struct Held {
    /// How often it was met since it was said, and when that was.
    kinds: BTreeMap<Trouble, (u64, Option<Instant>)>,
    /// Those that found no place.
    others: u64,
    others_said: Option<Instant>,
}

/// What went wrong at the database of one site and is not in its log yet.
#[derive(Default)]
pub(super) struct Troubles {
    held: Mutex<Held>,
}

impl Troubles {
    /// Notes that `question` ended with `fault`.
    pub(super) fn note(&self, way: Way, question: &[u8], fault: Fault) {
        // A value with a quote in it that an app put in as it was makes such an error, and the rest of the value is read as words.
        let until = if matches!(fault, Fault::Database { code: NOT_SQL, .. }) { Until::FirstValue } else { Until::End };
        let question = shape(question, until);
        // An installer asks for the columns of a table to see whether it has to make it.
        let looks = ["DESCRIBE ", "DESC ", "SHOW "].iter().any(|verb| question.get(..verb.len()).is_some_and(|start| start.eq_ignore_ascii_case(verb)));
        if looks && matches!(fault, Fault::Database { code: NO_SUCH_TABLE, .. }) {
            return;
        }
        let trouble = Trouble { way, fault, question };
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let has_place = held.kinds.len() < MOST_KINDS;
        match held.kinds.get_mut(&trouble) {
            Some((count, _)) => *count += 1,
            None if has_place => {
                held.kinds.insert(trouble, (1, None));
            }
            None => held.others += 1,
        }
    }

    /// The lines for the log at `now`: each trouble at once when it is new, and then every ten minutes while it goes on.
    pub(super) fn news(&self, now: Instant) -> Vec<String> {
        let rests = |said: Option<Instant>| said.is_some_and(|at| now.saturating_duration_since(at) < SAY_AGAIN);
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.kinds.retain(|_, (count, said)| *count > 0 || rests(*said));
        let mut lines = Vec::new();
        for (Trouble { way, fault, question }, (count, said)) in &mut held.kinds {
            if *count == 0 || rests(*said) {
                continue;
            }
            let times = if *count == 1 { String::new() } else { format!(", {count} times") };
            lines.push(format!("a question of the app failed {}{times}: {}: {question}", way.text(), fault.text()));
            (*count, *said) = (0, Some(now));
        }
        if held.others > 0 && !rests(held.others_said) {
            lines.push(format!("other questions of the app that failed: {}", held.others));
            (held.others, held.others_said) = (0, Some(now));
        }
        lines
    }
}

/// How much of a question is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Until {
    End,
    FirstValue,
}

/// The words and the names of a question, with `?` for each value. Where a value ends depends on what a backslash and `"` mean in the session, and that is
/// not known here: a question that reads differently shows its first word alone.
fn shape(question: &[u8], until: Until) -> String {
    let text = String::from_utf8_lossy(&question[..question.len().min(MOST_READ)]);
    let with = |backslash: bool| placed(&text, Rules { backslash, double_is_text: true, brackets: false, tidb_comments: false });
    let (tokens, other) = (with(true), with(false));
    let first = tokens.first().and_then(|(token, _)| token.word()).unwrap_or("?").to_string();
    if tokens != other {
        return format!("{first} (its values cannot be told from its words)");
    }
    let mut out = String::new();
    let mut before: Option<&Range<usize>> = None;
    for (token, place) in &tokens {
        if out.chars().count() >= MOST_SHOWN || (until == Until::FirstValue && out.ends_with('?')) {
            out.push_str(" ...");
            break;
        }
        // One space where the question had some, or a comment.
        if before.is_some_and(|before| before.end < place.start) {
            out.push(' ');
        }
        match token {
            Token::Mark | Token::Value => out.push('?'),
            Token::Word { quoted: false, .. } if is_number(&text[place.clone()]) => out.push('?'),
            Token::Word { .. } | Token::Dot | Token::Comma | Token::Open | Token::Close | Token::Other => out.extend(text[place.clone()].chars().filter(|c| !c.is_control()).take(64)),
        }
        before = Some(place);
    }
    if out.is_empty() { first } else { out }
}

/// Whether a word is a value that begins with a digit: `0x61`, `0b1`.
fn is_number(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_digit())
}

#[cfg(test)]
#[path = "trouble_test.rs"]
mod tests;

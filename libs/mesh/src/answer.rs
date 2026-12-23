//! What came of a command that several servers got: one row for each of them, and none can be left out.
//!
//! The class of fault this ends: a program says "done", or ends with 0, although a server refused, was never reached, did a part, or nobody
//! knows. So an answer is one of the variants of [`Answer`], one for each end that can really happen. The rows are made only by the function
//! that asks ([`Answers::ask`]), from the list of the servers, and there are two ways out: a complete `match` over [`Answers::rows`], or
//! [`Answers::finish`], which prints every row and gives the [`End`]. There is no conversion into a `bool` or a `Result`, and none may be added.
//! A sentence with "everybody" or "all" in it needs an [`AllDone`], and only [`Answers::all_done`] makes one.
//!
//! What a program asks its servers is its own business: `T` is what a server did (not what it noted down), and `W` is the enum of the causes of
//! that program ([`Cause`]), on which a reader matches. The text beside a cause is for people and is never read back.

use std::{
    fmt::{self, Write as _},
    io::{self, Write},
    panic::{catch_unwind, AssertUnwindSafe},
    thread,
};

/// How a whole command ended.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// Every server did all of it.
    Done,
    /// At least one did not, and of every one it is known.
    NotDone,
    /// Of at least one server it is not known. Ask again later.
    NotKnown,
}

impl End {
    /// The exit status of the program.
    #[must_use]
    pub const fn code(self) -> i32 {
        match self {
            End::Done => 0,
            End::NotDone => 1,
            End::NotKnown => 75,
        }
    }

    /// The end of two parts: what is not known wins, then what is not done.
    pub const fn and(self, other: End) -> End {
        match (self, other) {
            (End::NotKnown, _) | (_, End::NotKnown) => End::NotKnown,
            (End::NotDone, _) | (_, End::NotDone) => End::NotDone,
            (End::Done, End::Done) => End::Done,
        }
    }
}

/// The causes that a connection brings with it. The causes of every program have a place for them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Net {
    /// Nobody listens there, or no way leads there.
    Unreachable,
    /// No connection for another reason: no place, no socket.
    NoLink,
    /// The time ran out after the question had left.
    TimedOut,
    /// The connection broke after the question had left.
    LinkLost,
    /// An answer came, and this program does not know a word of it.
    Unreadable,
    /// This program ended early while it asked.
    AskingEnded,
}

/// Why something is not done: the enum of a program, one variant for each cause that a reader acts on.
pub trait Cause: Clone + fmt::Debug + PartialEq + From<Net> {
    /// The word of the cause in what the program prints for other programs. It never changes and is no sentence. A program that reads a word it
    /// does not know has a row that is not known to it.
    fn word(&self) -> &str;
}

impl Cause for Net {
    fn word(&self) -> &str {
        match self {
            Net::Unreachable => "unreachable",
            Net::NoLink => "no-link",
            Net::TimedOut => "timeout",
            Net::LinkLost => "link-lost",
            Net::Unreadable => "unreadable",
            Net::AskingEnded => "asking-ended",
        }
    }
}

/// A cause, and a sentence about it for people.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reason<W> {
    pub why: W,
    pub text: String,
}

impl<W> Reason<W> {
    #[must_use]
    pub fn new(why: W, text: impl Into<String>) -> Reason<W> {
        Reason { why, text: text.into() }
    }
}

/// A part that is not done while the rest is. The cause says which part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Left<W> {
    /// It is not done, and will not be without somebody.
    Undone(Reason<W>),
    /// It is still going on, or nobody could say how it stands.
    Open(Reason<W>),
}

impl<W> Left<W> {
    pub const fn end(&self) -> End {
        match self {
            Left::Undone(_) => End::NotDone,
            Left::Open(_) => End::NotKnown,
        }
    }

    #[must_use]
    pub const fn reason(&self) -> &Reason<W> {
        match self {
            Left::Undone(reason) | Left::Open(reason) => reason,
        }
    }
}

/// Whether a server that gave no answer can have got the question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sent {
    /// It never left: asking again, here or elsewhere, does nothing twice.
    No,
    /// It left, whole or in part, so the server may have done it. From that moment on it is never `No` again.
    Maybe,
}

/// What came of it on one server.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer<T, W = Net> {
    /// The server said so after it did it.
    Done(T),
    /// The server did `did`, and `left` is not done. `left` is never empty: [`Answer::with_left`] makes this.
    Partly { did: T, left: Vec<Left<W>> },
    /// It said no: nothing was changed.
    Refused(Reason<W>),
    /// It began, or this program did, and it did not work.
    Failed(Reason<W>),
    /// No answer came.
    NoAnswer { sent: Sent, reason: Reason<W> },
    /// Something came back, and what came of the command cannot be told from it.
    NotKnown(Reason<W>),
    /// This program left the server out.
    NotAsked(Reason<W>),
}

fn words_of<W>(left: &[Left<W>]) -> String {
    let one = |part: &Left<W>| match part {
        Left::Undone(reason) => format!("not done: {}", reason.text),
        Left::Open(reason) => format!("not known yet: {}", reason.text),
    };
    left.iter().map(one).collect::<Vec<_>>().join("; ")
}

fn end_of<W>(left: &[Left<W>]) -> End {
    left.iter().fold(End::Done, |end, part| end.and(part.end()))
}

impl<T, W: Cause> Answer<T, W> {
    /// [`Answer::Done`], or [`Answer::Partly`] when something is left.
    pub fn with_left(did: T, left: Vec<Left<W>>) -> Answer<T, W> {
        if left.is_empty() {
            Answer::Done(did)
        } else {
            Answer::Partly { did, left }
        }
    }

    /// Goes on with what the server did, for a command of two steps. A step that did not happen has no next one, and what the first step left
    /// stays left, whatever the second says: when the second gives nothing to hold it, it stands in the words, and what was open of the first
    /// keeps the whole not known. The server had the first step, so after it no row says that nothing was sent or that it was left out.
    pub fn then<U>(self, next: impl FnOnce(T) -> Answer<U, W>) -> Answer<U, W> {
        let (did, mut left) = match self {
            Answer::Done(did) => (did, Vec::new()),
            Answer::Partly { did, left } => (did, left),
            Answer::Refused(reason) => return Answer::Refused(reason),
            Answer::Failed(reason) => return Answer::Failed(reason),
            Answer::NoAnswer { sent, reason } => return Answer::NoAnswer { sent, reason },
            Answer::NotKnown(reason) => return Answer::NotKnown(reason),
            Answer::NotAsked(reason) => return Answer::NotAsked(reason),
        };
        let before = |reason: Reason<W>, left: &[Left<W>]| if left.is_empty() { reason } else { Reason { text: format!("{}; from the step before: {}", reason.text, words_of(left)), why: reason.why } };
        match (next(did), end_of(&left)) {
            (Answer::Done(did), _) => Answer::with_left(did, left),
            (Answer::Partly { did, left: more }, _) => {
                left.extend(more);
                Answer::Partly { did, left }
            }
            (Answer::Refused(reason) | Answer::Failed(reason) | Answer::NotAsked(reason) | Answer::NotKnown(reason), End::NotKnown) => Answer::NotKnown(before(reason, &left)),
            (Answer::NotKnown(reason), End::Done | End::NotDone) => Answer::NotKnown(before(reason, &left)),
            // The first step is done and the second is not: the command as a whole began and did not work.
            (Answer::Refused(reason) | Answer::Failed(reason) | Answer::NotAsked(reason), End::Done | End::NotDone) => Answer::Failed(before(reason, &left)),
            (Answer::NoAnswer { reason, .. }, _) => Answer::NoAnswer { sent: Sent::Maybe, reason: before(reason, &left) },
        }
    }

    /// How this row alone ended.
    pub fn end(&self) -> End {
        match self {
            Answer::Done(_) => End::Done,
            Answer::Partly { left, .. } => End::NotDone.and(end_of(left)),
            Answer::Refused(_) | Answer::Failed(_) | Answer::NotAsked(_) => End::NotDone,
            Answer::NoAnswer { .. } | Answer::NotKnown(_) => End::NotKnown,
        }
    }

    /// The word of this row in what the program prints for other programs.
    #[must_use]
    pub const fn word(&self) -> &'static str {
        match self {
            Answer::Done(_) => "done",
            Answer::Partly { .. } => "partly",
            Answer::Refused(_) => "refused",
            Answer::Failed(_) => "failed",
            Answer::NoAnswer { sent: Sent::No, .. } => "not-reached",
            Answer::NoAnswer { sent: Sent::Maybe, .. } => "no-answer",
            Answer::NotKnown(_) => "not-known",
            Answer::NotAsked(_) => "left-out",
        }
    }

    /// The sentence for people about what is wrong with this row; `None` when all of it is done.
    #[must_use]
    pub fn trouble(&self) -> Option<String> {
        match self {
            Answer::Done(_) => None,
            Answer::Partly { left, .. } => Some(words_of(left)),
            Answer::Refused(reason) => Some(format!("refused: {}", reason.text)),
            Answer::Failed(reason) => Some(format!("failed: {}", reason.text)),
            Answer::NoAnswer { sent: Sent::No, reason } => Some(format!("not reached, nothing was sent: {}", reason.text)),
            Answer::NoAnswer { sent: Sent::Maybe, reason } => Some(format!("no answer, it may be done: {}", reason.text)),
            Answer::NotKnown(reason) => Some(format!("not known: {}", reason.text)),
            Answer::NotAsked(reason) => Some(format!("left out: {}", reason.text)),
        }
    }
}

/// The proof that every server did all of it. A function that says "everybody" takes one.
#[derive(Debug)]
pub struct AllDone(());

/// The servers that did all of it, and the names of the others: whoever takes the first gets the second.
#[derive(Debug)]
pub struct Split<'a, T> {
    pub done: Vec<(&'a str, &'a T)>,
    pub others: Vec<&'a str>,
}

/// The answers to one command: exactly one row for each server that it was for.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answers<T, W = Net> {
    rows: Vec<(String, Answer<T, W>)>,
}

impl<T, W: Cause> Answers<T, W> {
    /// Asks one server after the other. One that fails does not stop the others.
    pub fn ask(servers: &[impl AsRef<str>], mut question: impl FnMut(&str) -> Answer<T, W>) -> Answers<T, W> {
        Answers { rows: servers.iter().map(|server| (server.as_ref().to_string(), question(server.as_ref()))).collect() }
    }

    /// Asks all servers at once, each in a thread: this takes as long as the slowest one. The rows have the order of `servers`.
    pub fn ask_at_once(servers: &[impl AsRef<str> + Sync], question: impl Fn(&str) -> Answer<T, W> + Sync) -> Answers<T, W>
    where
        T: Send,
        W: Send,
    {
        // The question may have been on its way when it panicked.
        let guarded = |name: &str| catch_unwind(AssertUnwindSafe(|| question(name))).unwrap_or_else(|_| Answer::NotKnown(Reason::new(Net::AskingEnded.into(), "this program ended early while it asked")));
        let guarded = &guarded;
        let rows = thread::scope(|scope| {
            let asked: Vec<_> = servers.iter().map(|server| (server.as_ref(), thread::Builder::new().spawn_scoped(scope, move || guarded(server.as_ref())))).collect();
            // Without a thread the question is put here: later than the others, and not left out.
            asked.into_iter().map(|(name, thread)| (name.to_string(), thread.map_or_else(|_| guarded(name), |thread| thread.join().unwrap_or_else(|_| Answer::NotKnown(Reason::new(Net::AskingEnded.into(), "this program ended early while it asked")))))).collect()
        });
        Answers { rows }
    }

    /// The next step of a command, for the servers that did the last one ([`Answer::then`]); the others keep their row.
    pub fn then<U>(self, mut next: impl FnMut(&str, T) -> Answer<U, W>) -> Answers<U, W> {
        let step = |(server, answer): (String, Answer<T, W>)| {
            let answer = answer.then(|did| next(&server, did));
            (server, answer)
        };
        Answers { rows: self.rows.into_iter().map(step).collect() }
    }

    /// Every row, for a complete `match`.
    #[must_use]
    pub fn rows(&self) -> &[(String, Answer<T, W>)] {
        &self.rows
    }

    #[must_use]
    pub fn split(&self) -> Split<'_, T> {
        let mut split = Split { done: Vec::new(), others: Vec::new() };
        for (server, answer) in &self.rows {
            match answer {
                Answer::Done(did) => split.done.push((server, did)),
                Answer::Partly { .. } | Answer::Refused(_) | Answer::Failed(_) | Answer::NoAnswer { .. } | Answer::NotKnown(_) | Answer::NotAsked(_) => split.others.push(server),
            }
        }
        split
    }

    /// The proof for a sentence with "everybody" in it.
    #[must_use]
    pub fn all_done(&self) -> Option<AllDone> {
        match self.end() {
            End::Done => Some(AllDone(())),
            End::NotDone | End::NotKnown => None,
        }
    }

    /// How the command ended: [`End::Done`] only when every row is [`Answer::Done`] and there is one.
    pub fn end(&self) -> End {
        let nobody = if self.rows.is_empty() { End::NotDone } else { End::Done };
        self.rows.iter().fold(nobody, |end, (_, answer)| end.and(answer.end()))
    }

    /// Prints a line for each server. `words` says what a server did.
    ///
    /// # Errors
    ///
    /// The output cannot be written.
    pub fn finish(&self, out: &mut dyn Write, mut words: impl FnMut(&T) -> String) -> io::Result<End> {
        for (server, answer) in &self.rows {
            let did = match answer {
                Answer::Done(did) | Answer::Partly { did, .. } => Some(words(did)),
                Answer::Refused(_) | Answer::Failed(_) | Answer::NoAnswer { .. } | Answer::NotKnown(_) | Answer::NotAsked(_) => None,
            };
            let line: Vec<String> = did.into_iter().chain(answer.trouble()).collect();
            writeln!(out, "{server}: {}", line.join("; "))?;
        }
        Ok(self.end())
    }

    /// Prints the object of [`Answers::to_json`].
    ///
    /// # Errors
    ///
    /// The output cannot be written.
    pub fn finish_json(&self, out: &mut dyn Write, json: impl FnMut(&T) -> String) -> io::Result<End> {
        writeln!(out, "{}", self.to_json(json))?;
        Ok(self.end())
    }

    /// One JSON object with a row for each server:
    /// `{"end":"not-known","exit":75,"servers":[{"server":"a","state":"done","did":...},{"server":"b","state":"no-answer","why":"link-lost","text":"..."}]}`.
    /// The states are those of [`Answer::word`], the causes those of [`Cause::word`]; `did` is what `json` makes of what the server did, which
    /// has to be JSON already.
    #[must_use]
    pub fn to_json(&self, mut json: impl FnMut(&T) -> String) -> String {
        let cause = |reason: &Reason<W>| format!("\"why\":{},\"text\":{}", quoted(reason.why.word()), quoted(&reason.text));
        let part = |left: &Left<W>| match left {
            Left::Undone(reason) => format!("{{\"state\":\"undone\",{}}}", cause(reason)),
            Left::Open(reason) => format!("{{\"state\":\"open\",{}}}", cause(reason)),
        };
        let row = |(server, answer): &(String, Answer<T, W>)| {
            let rest = match answer {
                Answer::Done(did) => format!("\"did\":{}", json(did)),
                Answer::Partly { did, left } => format!("\"did\":{},\"left\":[{}]", json(did), left.iter().map(part).collect::<Vec<_>>().join(",")),
                Answer::Refused(reason) | Answer::Failed(reason) | Answer::NoAnswer { reason, .. } | Answer::NotKnown(reason) | Answer::NotAsked(reason) => cause(reason),
            };
            format!("{{\"server\":{},\"state\":{},{rest}}}", quoted(server), quoted(answer.word()))
        };
        let rows: Vec<String> = self.rows.iter().map(row).collect();
        let end = match self.end() {
            End::Done => "done",
            End::NotDone => "not-done",
            End::NotKnown => "not-known",
        };
        format!("{{\"end\":\"{end}\",\"exit\":{},\"servers\":[{}]}}", self.end().code(), rows.join(","))
    }
}

/// `text` as a string of JSON.
fn quoted(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for one in text.chars() {
        match one {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            one if u32::from(one) < 0x20 => {
                // drop: writing into a String gives no error, its `write_str` is Ok(())
                let _ = write!(quoted, "\\u{:04x}", u32::from(one));
            }
            one => quoted.push(one),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
#[path = "answer_test.rs"]
mod tests;

//! What came of a command that several servers got: one row for each of them, and none can be left out.
//!
//! The class of fault this ends: a program says "done", or ends with 0, although a server refused, was never reached, did a part, or nobody
//! knows. So an answer is one of five things ([`Answer`]), the rows are made only by the function that asks ([`Answers::ask`]), from the list of
//! the servers, and there are two ways out: a complete `match` over [`Answers::rows`], or [`Answers::finish`], which prints every row and gives
//! the exit status. There is no conversion into a `bool` or a `Result`, and none may be added. A sentence with "everybody" or "all" in it needs
//! an [`AllDone`], and only [`Answers::all_done`] makes one.
//!
//! What a program asks its servers, and what `Done` holds, is its own business. `Done` is for what the server did, not for what it noted down.

use std::{
    fmt::{self, Write as _},
    io::{self, Write},
    panic::{catch_unwind, AssertUnwindSafe},
    thread,
};

/// Every server did all of it.
pub const ALL_DONE: i32 = 0;
/// At least one refused, failed, or did a part only, and of every one it is known.
pub const NOT_DONE: i32 = 1;
/// Of at least one server it is not known: it did not answer, or what it began has not ended yet. Ask again later.
pub const NOT_KNOWN: i32 = 75;

/// Why something was not done: a stable word for programs and a sentence for people.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Why {
    pub code: String,
    pub text: String,
}

impl Why {
    #[must_use]
    pub fn new(code: &str, text: impl Into<String>) -> Why {
        Why { code: code.to_string(), text: text.into() }
    }
}

impl fmt::Display for Why {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.text)
    }
}

/// A part that is not done while the rest is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Left {
    pub what: String,
    pub why: Why,
    /// It is certain that this part is not done. `false`: it is still going on, or nobody could say.
    pub sure: bool,
}

impl Left {
    /// This part is not done, and will not be without somebody.
    #[must_use]
    pub fn undone(what: impl Into<String>, why: Why) -> Left {
        Left { what: what.into(), why, sure: true }
    }

    /// This part is still going on, or nobody could say how it stands.
    #[must_use]
    pub fn unknown(what: impl Into<String>, why: Why) -> Left {
        Left { what: what.into(), why, sure: false }
    }
}

fn words_of(left: &[Left]) -> String {
    left.iter().map(|part| format!("{}, {}: {}", if part.sure { "not done" } else { "not known yet" }, part.what, part.why)).collect::<Vec<_>>().join("; ")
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
pub enum Answer<T> {
    /// The server said so after it did it.
    Done(T),
    /// The server did `did`, and `left` is not done. `left` is never empty: [`Answer::with_left`] makes this.
    Partly { did: T, left: Vec<Left> },
    /// It said no, or it failed: what it was asked for is not done.
    Refused(Why),
    /// No answer that this program can read.
    NoAnswer { sent: Sent, why: Why },
    /// This program did not ask it, and why.
    NotAsked(Why),
}

impl<T> Answer<T> {
    /// [`Answer::Done`], or [`Answer::Partly`] when something is left.
    pub fn with_left(did: T, left: Vec<Left>) -> Answer<T> {
        if left.is_empty() {
            Answer::Done(did)
        } else {
            Answer::Partly { did, left }
        }
    }

    /// Goes on with what the server did, for a command of two steps. A step that did not happen has no next one, and what the first step left
    /// stays left, whatever the second says: when the second gives nothing to hold it, it stands in the words, and what was not known of the
    /// first keeps the whole unknown. The server had the first step, so after it no row says that nothing was sent or that it was not asked.
    pub fn then<U>(self, next: impl FnOnce(T) -> Answer<U>) -> Answer<U> {
        let (did, mut left) = match self {
            Answer::Done(did) => (did, Vec::new()),
            Answer::Partly { did, left } => (did, left),
            Answer::Refused(why) => return Answer::Refused(why),
            Answer::NoAnswer { sent, why } => return Answer::NoAnswer { sent, why },
            Answer::NotAsked(why) => return Answer::NotAsked(why),
        };
        let sure = left.iter().all(|part| part.sure);
        let with_left = |why: Why, left: &[Left]| if left.is_empty() { why } else { Why { text: format!("{}; from the step before: {}", why.text, words_of(left)), code: why.code } };
        match next(did) {
            Answer::Done(did) => Answer::with_left(did, left),
            Answer::Partly { did, left: more } => {
                left.extend(more);
                Answer::Partly { did, left }
            }
            Answer::Refused(why) | Answer::NotAsked(why) if sure => Answer::Refused(with_left(why, &left)),
            Answer::Refused(why) | Answer::NotAsked(why) | Answer::NoAnswer { why, .. } => Answer::NoAnswer { sent: Sent::Maybe, why: with_left(why, &left) },
        }
    }

    /// The exit status of this row alone.
    #[must_use]
    pub fn status(&self) -> i32 {
        match self {
            Answer::Done(_) => ALL_DONE,
            Answer::Partly { left, .. } if left.iter().any(|part| !part.sure) => NOT_KNOWN,
            Answer::Partly { .. } | Answer::Refused(_) | Answer::NotAsked(_) => NOT_DONE,
            Answer::NoAnswer { .. } => NOT_KNOWN,
        }
    }

    /// The word of this row for programs.
    #[must_use]
    pub const fn state(&self) -> &'static str {
        match self {
            Answer::Done(_) => "done",
            Answer::Partly { .. } => "partly",
            Answer::Refused(_) => "refused",
            Answer::NoAnswer { sent: Sent::No, .. } => "not-reached",
            Answer::NoAnswer { sent: Sent::Maybe, .. } => "unknown",
            Answer::NotAsked(_) => "not-asked",
        }
    }

    /// What is wrong with this row, in words; `None` when all of it is done.
    #[must_use]
    pub fn trouble(&self) -> Option<String> {
        match self {
            Answer::Done(_) => None,
            Answer::Partly { left, .. } => Some(words_of(left)),
            Answer::Refused(why) => Some(format!("not done: {why}")),
            Answer::NoAnswer { sent: Sent::No, why } => Some(format!("not reached, nothing was sent: {why}")),
            Answer::NoAnswer { sent: Sent::Maybe, why } => Some(format!("no answer, it may be done: {why}")),
            Answer::NotAsked(why) => Some(format!("not asked: {why}")),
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
pub struct Answers<T> {
    rows: Vec<(String, Answer<T>)>,
}

/// A caller whose question panicked: the question may have been on its way.
fn ended<T>() -> Answer<T> {
    Answer::NoAnswer { sent: Sent::Maybe, why: Why::new("asking-ended", "this program ended early while it asked") }
}

impl<T> Answers<T> {
    /// Asks one server after the other. One that fails does not stop the others.
    pub fn ask(servers: &[impl AsRef<str>], mut question: impl FnMut(&str) -> Answer<T>) -> Answers<T> {
        Answers { rows: servers.iter().map(|server| (server.as_ref().to_string(), question(server.as_ref()))).collect() }
    }

    /// Asks all servers at once, each in a thread: this takes as long as the slowest one. The rows have the order of `servers`.
    pub fn ask_at_once(servers: &[impl AsRef<str> + Sync], question: impl Fn(&str) -> Answer<T> + Sync) -> Answers<T>
    where
        T: Send,
    {
        let question = &question;
        let rows = thread::scope(|scope| {
            let asked: Vec<_> = servers
                .iter()
                .map(|server| {
                    let name = server.as_ref();
                    // Without a thread the question is put here: later than the others, and not left out.
                    let running = thread::Builder::new().spawn_scoped(scope, move || catch_unwind(AssertUnwindSafe(|| question(name))));
                    (name, running)
                })
                .collect();
            asked.into_iter().map(|(name, running)| (name.to_string(), running.map_or_else(|_| question(name), |thread| thread.join().ok().and_then(Result::ok).unwrap_or_else(ended)))).collect()
        });
        Answers { rows }
    }

    /// The next step of a command, for the servers that did the last one ([`Answer::then`]); the others keep their row.
    pub fn then<U>(self, mut next: impl FnMut(&str, T) -> Answer<U>) -> Answers<U> {
        Answers { rows: self.rows.into_iter().map(|(server, answer)| {
            let answer = answer.then(|did| next(&server, did));
            (server, answer)
        }).collect() }
    }

    /// Every row, for a complete `match`.
    #[must_use]
    pub fn rows(&self) -> &[(String, Answer<T>)] {
        &self.rows
    }

    #[must_use]
    pub fn split(&self) -> Split<'_, T> {
        let mut split = Split { done: Vec::new(), others: Vec::new() };
        for (server, answer) in &self.rows {
            match answer {
                Answer::Done(did) => split.done.push((server, did)),
                Answer::Partly { .. } | Answer::Refused(_) | Answer::NoAnswer { .. } | Answer::NotAsked(_) => split.others.push(server),
            }
        }
        split
    }

    /// The proof for a sentence with "everybody" in it. None when no server was asked at all.
    #[must_use]
    pub fn all_done(&self) -> Option<AllDone> {
        (self.status() == ALL_DONE).then_some(AllDone(()))
    }

    /// The exit status: [`ALL_DONE`] only when every row is [`Answer::Done`] and there is one, [`NOT_KNOWN`] when of one server it is not known,
    /// else [`NOT_DONE`].
    #[must_use]
    pub fn status(&self) -> i32 {
        let worst = |all: i32, (_, answer): &(String, Answer<T>)| match (all, answer.status()) {
            (NOT_KNOWN, _) | (_, NOT_KNOWN) => NOT_KNOWN,
            (ALL_DONE, status) => status,
            (all, _) => all,
        };
        if self.rows.is_empty() { NOT_DONE } else { self.rows.iter().fold(ALL_DONE, worst) }
    }

    /// Prints a line for each server and gives the exit status. `words` says what a server did.
    ///
    /// # Errors
    ///
    /// The output cannot be written.
    pub fn finish(&self, out: &mut dyn Write, mut words: impl FnMut(&T) -> String) -> io::Result<i32> {
        for (server, answer) in &self.rows {
            let did = match answer {
                Answer::Done(did) | Answer::Partly { did, .. } => Some(words(did)),
                Answer::Refused(_) | Answer::NoAnswer { .. } | Answer::NotAsked(_) => None,
            };
            let line: Vec<String> = did.into_iter().chain(answer.trouble()).collect();
            writeln!(out, "{server}: {}", line.join("; "))?;
        }
        Ok(self.status())
    }

    /// Prints one JSON object with a row for each server and gives the exit status:
    /// `{"ok":false,"exit":75,"servers":[{"server":"a","state":"done","did":...},{"server":"b","state":"unknown","code":"...","why":"..."}]}`.
    /// The states are those of [`Answer::state`]; `did` is what `json` makes of what the server did, which has to be JSON already.
    ///
    /// # Errors
    ///
    /// The output cannot be written.
    pub fn finish_json(&self, out: &mut dyn Write, json: impl FnMut(&T) -> String) -> io::Result<i32> {
        writeln!(out, "{}", self.to_json(json))?;
        Ok(self.status())
    }

    /// The object of [`Answers::finish_json`].
    #[must_use]
    pub fn to_json(&self, mut json: impl FnMut(&T) -> String) -> String {
        let mut rows = Vec::with_capacity(self.rows.len());
        for (server, answer) in &self.rows {
            let mut row = format!("{{\"server\":{},\"state\":{}", quoted(server), quoted(answer.state()));
            let mut add = |name: &str, value: &str| {
                row.push_str(",\"");
                row.push_str(name);
                row.push_str("\":");
                row.push_str(value);
            };
            match answer {
                Answer::Done(did) => add("did", &json(did)),
                Answer::Partly { did, left } => {
                    add("did", &json(did));
                    let left: Vec<String> = left.iter().map(|part| format!("{{\"what\":{},\"code\":{},\"why\":{},\"sure\":{}}}", quoted(&part.what), quoted(&part.why.code), quoted(&part.why.text), part.sure)).collect();
                    add("left", &format!("[{}]", left.join(",")));
                }
                Answer::Refused(why) | Answer::NoAnswer { why, .. } | Answer::NotAsked(why) => {
                    add("code", &quoted(&why.code));
                    add("why", &quoted(&why.text));
                }
            }
            row.push('}');
            rows.push(row);
        }
        let status = self.status();
        format!("{{\"ok\":{},\"exit\":{status},\"servers\":[{}]}}", status == ALL_DONE, rows.join(","))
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

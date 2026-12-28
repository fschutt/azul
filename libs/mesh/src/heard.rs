//! Which servers confirmed a change, for a screen that goes on showing it after the command is over.
//!
//! [`Answers`] is the end of one command. A change is often several of them, and what is shown is about the servers: [`Heard`] holds what was
//! asked (`W`: this page is to go) and one standing for each server, made from the answers and from nothing else. A screen draws
//! [`Heard::stand`] with a complete `match`. Whatever may only happen when every server did it takes the proof [`Everybody`], and takes from it
//! WHAT was confirmed: there is no second argument that could name another page.
//!
//! **A proof is about the servers that were asked, at that time.** One that joined later was not asked, and may have the page: it is
//! not part of the "everybody". So the proof gives out its subject only against the servers there are now ([`Everybody::still`]); with a new one
//! among them the answer is [`Still::NotAsked`], and the change has to go to that server too. A server that left since then changes nothing.
//!
//! An `Ok(())` is no proof. (After each example that does not compile comes the same with another line, which does: so the forbidden line is
//! the reason.)
//!
//! ```compile_fail,E0308
//! use azlin_mesh::heard::Everybody;
//! struct Removal(String);
//! fn forget_page(_: &Everybody<'_, Removal>) {}
//! let result: Result<(), String> = Ok(());
//! if let Ok(done) = result {
//!     forget_page(&done);
//! }
//! ```
//!
//! ```
//! use azlin_mesh::heard::{Everybody, Heard, Stand};
//! struct Removal(String);
//! fn forget_page(_: &Everybody<'_, Removal>) {}
//! let result = Heard::nobody(Removal("a page".to_string()));
//! if let Stand::Everybody(done) = result.stand() {
//!     forget_page(&done);
//! }
//! ```
//!
//! Nor is a proof of something else (that a page is paused, where one is to go):
//!
//! ```compile_fail,E0308
//! use azlin_mesh::heard::Everybody;
//! struct Removal(String);
//! struct Pause(String);
//! fn forget_page(_: &Everybody<'_, Removal>) {}
//! fn paused(proof: &Everybody<'_, Pause>) {
//!     forget_page(proof);
//! }
//! ```
//!
//! ```
//! use azlin_mesh::heard::Everybody;
//! struct Removal(String);
//! struct Pause(String);
//! fn forget_page(_: &Everybody<'_, Removal>) {}
//! fn paused(proof: &Everybody<'_, Removal>) {
//!     forget_page(proof);
//! }
//! ```
//!
//! What it is about is not read without the servers of now:
//!
//! ```compile_fail,E0616
//! use azlin_mesh::heard::Everybody;
//! fn page<'a>(proof: &'a Everybody<'a, String>) -> &'a str {
//!     proof.what
//! }
//! ```
//!
//! ```
//! use azlin_mesh::heard::{Everybody, Still};
//! fn page<'a>(proof: &'a Everybody<'a, String>) -> &'a str {
//!     match proof.still(|_| vec!["edge-1"]) {
//!         Still::All(page) => page,
//!         Still::NotAsked(_) => "",
//!     }
//! }
//! ```
//!
//! And no list of names is what servers confirmed:
//!
//! ```compile_fail,E0451
//! let heard = azlin_mesh::heard::Heard { what: "a page", rows: Vec::new() };
//! ```
//!
//! ```
//! let heard = azlin_mesh::heard::Heard::nobody("a page");
//! ```

use crate::answer::{Answer, Answers, Cause, End, Left, Sent};

/// How one server stands to a change. The later one wins when a change has several commands: who missed one of them missed the change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum One {
    Confirmed,
    Unsure,
    Missed,
}

impl One {
    fn of<T, W: Cause>(answer: &Answer<T, W>) -> One {
        match answer {
            Answer::Done(_) => One::Confirmed,
            Answer::Partly { left, .. } if left.iter().all(|part| matches!(part, Left::Undone(_))) => One::Missed,
            Answer::Partly { .. } | Answer::NotKnown(_) | Answer::NoAnswer { sent: Sent::Maybe, .. } => One::Unsure,
            Answer::Refused(_) | Answer::Failed(_) | Answer::NotAsked(_) | Answer::NoAnswer { sent: Sent::No, .. } => One::Missed,
        }
    }
}

/// What the servers said to the change `W`. See the module. Without a server it says nothing: it is not "done".
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heard<W> {
    what: W,
    rows: Vec<(String, One)>,
}

/// How a change stands, for a complete `match`.
#[must_use]
#[derive(Debug)]
pub enum Stand<'a, W> {
    /// No server was asked.
    NobodyAsked,
    /// Every server that was asked confirmed it. This is the only place where the proof comes from.
    Everybody(Everybody<'a, W>),
    /// These confirmed it, and these others did not.
    Some { confirmed: Vec<&'a str>, missed: Vec<&'a str>, unsure: Vec<&'a str> },
    /// None confirmed it.
    Nobody { missed: Vec<&'a str>, unsure: Vec<&'a str> },
}

/// The proof that every server that was asked confirmed `W`. See the module: it says nothing of a server that joined since.
#[derive(Debug)]
pub struct Everybody<'a, W> {
    what: &'a W,
    asked: Vec<&'a str>,
}

/// Whether a proof still speaks for every server.
#[must_use]
#[derive(Debug, PartialEq, Eq)]
pub enum Still<'a, W> {
    /// It does, and this is what they confirmed.
    All(&'a W),
    /// These servers were not asked: they joined since.
    NotAsked(Vec<String>),
}

impl<'a, W> Everybody<'a, W> {
    /// What was confirmed, when every server that `now` names was asked: the servers there are now for this change.
    pub fn still<S: AsRef<str>>(&self, now: impl FnOnce(&W) -> Vec<S>) -> Still<'a, W> {
        let new: Vec<String> = now(self.what).iter().map(AsRef::as_ref).filter(|server| !self.asked.contains(server)).map(str::to_string).collect();
        if new.is_empty() {
            Still::All(self.what)
        } else {
            Still::NotAsked(new)
        }
    }
}

impl<W> Heard<W> {
    /// The change `what`, before a server was asked.
    pub fn nobody(what: W) -> Heard<W> {
        Heard { what, rows: Vec::new() }
    }

    /// Asks `servers`, one after the other, for `what`: the question gets it from here, so the answers are about it.
    pub fn ask<T, C: Cause>(what: W, servers: &[impl AsRef<str>], mut question: impl FnMut(&W, &str) -> Answer<T, C>) -> Heard<W> {
        let answers = Answers::ask(servers, |server| question(&what, server));
        Heard::nobody(what).and(&answers)
    }

    /// The answers to a command of this change. Who missed one command missed the change.
    pub fn and<T, C: Cause>(self, answers: &Answers<T, C>) -> Heard<W> {
        self.and_rows(answers.rows())
    }

    /// The same from the rows of a command that ran in another program part.
    pub fn and_rows<T, C: Cause>(mut self, rows: &[(String, Answer<T, C>)]) -> Heard<W> {
        for (server, answer) in rows {
            self.note(server, One::of(answer));
        }
        self
    }

    /// What was heard of a part of this change: one network of several.
    pub fn part<P>(mut self, part: &Heard<P>) -> Heard<W> {
        for (server, one) in &part.rows {
            self.note(server, *one);
        }
        self
    }

    fn note(&mut self, server: &str, one: One) {
        match self.rows.iter_mut().find(|(name, _)| name == server) {
            Some((_, had)) => *had = one.max(*had),
            None => self.rows.push((server.to_string(), one)),
        }
    }

    /// The servers of `all` that have no row were not asked: they missed it.
    pub fn among(mut self, all: &[impl AsRef<str>]) -> Heard<W> {
        for server in all {
            if !self.rows.iter().any(|(name, _)| name == server.as_ref()) {
                self.note(server.as_ref(), One::Missed);
            }
        }
        self
    }

    fn names(&self, wanted: One) -> Vec<&str> {
        self.rows.iter().filter(|(_, one)| *one == wanted).map(|(name, _)| name.as_str()).collect()
    }

    /// The servers that confirmed it.
    #[must_use]
    pub fn confirmed(&self) -> Vec<&str> {
        self.names(One::Confirmed)
    }

    /// The servers that did not do it: refused, failed, or never reached.
    #[must_use]
    pub fn missed(&self) -> Vec<&str> {
        self.names(One::Missed)
    }

    /// The servers that may have done it.
    #[must_use]
    pub fn unsure(&self) -> Vec<&str> {
        self.names(One::Unsure)
    }

    /// How the change stands.
    pub fn stand(&self) -> Stand<'_, W> {
        if self.rows.is_empty() {
            return Stand::NobodyAsked;
        }
        let (confirmed, missed, unsure) = (self.confirmed(), self.missed(), self.unsure());
        match (self.end(), confirmed.is_empty()) {
            (End::Done, _) => Stand::Everybody(Everybody { what: &self.what, asked: confirmed }),
            (End::NotDone | End::NotKnown, false) => Stand::Some { confirmed, missed, unsure },
            (End::NotDone | End::NotKnown, true) => Stand::Nobody { missed, unsure },
        }
    }

    /// How it ended: [`End::Done`] only when there is a server and every one confirmed it.
    pub fn end(&self) -> End {
        let nobody = if self.rows.is_empty() { End::NotDone } else { End::Done };
        self.rows.iter().fold(nobody, |end, (_, one)| {
            end.and(match one {
                One::Confirmed => End::Done,
                One::Unsure => End::NotKnown,
                One::Missed => End::NotDone,
            })
        })
    }
}

#[cfg(test)]
#[path = "heard_test.rs"]
mod heard_test;

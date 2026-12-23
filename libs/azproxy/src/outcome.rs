//! What came of a command on the servers it was for, in the words of azproxy: the rows of [`azlin_mesh::answer`] made from the failures of
//! this program, the summary line that a person reads, and the rows that a program reads which calls [`crate::cli::run`] itself.
//!
//! The exit status of a command that asked servers is 0 when every one did all of it, 75 when one did not answer or it is not known yet, and
//! 1 when one refused or failed ([`Answers::status`]). A failure before any server was asked (a wrong flag, no key) keeps its own status.

use std::{
    io::Write,
    sync::{Arc, Mutex, PoisonError},
};

use azdrive_cli::tools::exit::Failure;
pub use azlin_mesh::answer::{AllDone, Answer, Answers, Left, Sent, Why, ALL_DONE, NOT_DONE, NOT_KNOWN};

/// The code of a connection to a server that was never made: nothing was sent.
pub const SSH_UNREACHABLE: &str = "ssh-unreachable";
/// The code of a connection that broke, or ran out of time, after it was made: what was asked for may be done.
pub const SSH_LOST: &str = "ssh-lost";

/// The reason in a failure.
#[must_use]
pub fn why_of(failure: &Failure) -> Why {
    Why::new(&failure.code, failure.message.clone())
}

/// The row of a server for which the work ended with `failure`. A connection that was never made sent nothing; one that broke, or ran out of time,
/// may have left the server at work.
pub fn failed<T>(failure: &Failure) -> Answer<T> {
    let why = why_of(failure);
    match failure.code.as_str() {
        SSH_UNREACHABLE => Answer::NoAnswer { sent: Sent::No, why },
        SSH_LOST => Answer::NoAnswer { sent: Sent::Maybe, why },
        _ => Answer::Refused(why),
    }
}

/// The row of a server from what the call to it gave.
pub fn of<T>(result: Result<T, Failure>) -> Answer<T> {
    match result {
        Ok(did) => Answer::Done(did),
        Err(failure) => failed(&failure),
    }
}

/// The way back from a row to a failure, for a command that has one server and ends as every command of this program ends that went wrong. The
/// status is the one of the row.
///
/// # Errors
///
/// The trouble of the row, when there is any.
pub fn one<T>(answer: Answer<T>) -> Result<T, Failure> {
    let status = answer.status();
    let trouble = answer.trouble();
    match answer {
        Answer::Done(did) => Ok(did),
        Answer::Partly { left, .. } => Err(Failure::new(status, left.first().map_or("partly", |part| part.why.code.as_str()), trouble.unwrap_or_default())),
        Answer::Refused(why) => Err(Failure::new(status, &why.code, why.text)),
        Answer::NoAnswer { why, .. } | Answer::NotAsked(why) => Err(Failure::new(status, &why.code, trouble.unwrap_or(why.text))),
    }
}

/// The words for a group of rows in the summary line.
fn group_words<T>(answer: &Answer<T>) -> Option<&'static str> {
    match answer {
        Answer::Done(_) => None,
        Answer::Partly { left, .. } if left.iter().any(|part| !part.sure) => Some("not known yet"),
        Answer::Partly { .. } => Some("done in part"),
        Answer::Refused(_) => Some("not done"),
        Answer::NoAnswer { sent: Sent::No, .. } => Some("not reached, nothing was sent"),
        Answer::NoAnswer { sent: Sent::Maybe, .. } => Some("no answer, it may be done"),
        Answer::NotAsked(_) => Some("not asked"),
    }
}

/// `2 of 4 proxies took the file; not reached, nothing was sent: b; not done: c`: how many did all of it, and every other by its name.
/// `done` completes the sentence "N of M ...".
#[must_use]
pub fn summary<T>(answers: &Answers<T>, done: &str) -> String {
    let mut groups: Vec<(&str, Vec<&str>)> = Vec::new();
    for (server, answer) in answers.rows() {
        let Some(words) = group_words(answer) else { continue };
        match groups.iter_mut().find(|(have, _)| *have == words) {
            Some((_, names)) => names.push(server),
            None => groups.push((words, vec![server])),
        }
    }
    let rest: String = groups.iter().map(|(words, names)| format!("; {words}: {}", names.join(", "))).collect();
    format!("{} of {} {done}{rest}", answers.split().done.len(), answers.rows().len())
}

/// Writes the reason of every row that is not done, one line for each.
pub fn say_troubles<T>(answers: &Answers<T>, err: &mut dyn Write) {
    for (server, answer) in answers.rows() {
        if let Some(trouble) = answer.trouble() {
            // drop: a reader that went away ends no command that is under way, and the status says it too
            let _ = writeln!(err, "azproxy: {server}: {trouble}");
        }
    }
}

/// The rows of a command, for a program that calls [`crate::cli::run`] in its own process and wants to know which servers took it. A command that
/// works for several sites notes one round for each; a server that has a trouble in one of them keeps it.
#[derive(Clone, Debug, Default)]
pub struct Heard(Arc<Mutex<Vec<(String, Answer<()>)>>>);

impl Heard {
    /// Notes how it stands on every server after all steps of the command.
    pub fn note<T>(&self, answers: &Answers<T>) {
        let mut rows = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        for (server, answer) in answers.rows() {
            let row = match answer {
                Answer::Done(_) => Answer::Done(()),
                Answer::Partly { left, .. } => Answer::Partly { did: (), left: left.clone() },
                Answer::Refused(why) => Answer::Refused(why.clone()),
                Answer::NoAnswer { sent, why } => Answer::NoAnswer { sent: *sent, why: why.clone() },
                Answer::NotAsked(why) => Answer::NotAsked(why.clone()),
            };
            match rows.iter_mut().find(|(have, _)| have == server) {
                Some((_, have)) if matches!(have, Answer::Done(())) => *have = row,
                Some(_) => {}
                None => rows.push((server.clone(), row)),
            }
        }
    }

    /// The rows that were noted; none when the command ended before it asked a server.
    #[must_use]
    pub fn rows(&self) -> Vec<(String, Answer<()>)> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

#[cfg(test)]
#[path = "outcome_test.rs"]
mod tests;

//! What came of a command on the servers it was for, in the words of azproxy: the rows of [`azlin_mesh::answer`] made from the failures of
//! this program, the summary line that a person reads, and the rows that a program reads which calls [`crate::cli::run`] itself.
//!
//! The exit status of a command that asked servers is the one of its [`End`]: 0 when every one did all of it, 75 when one did not answer or it is
//! not known yet, and 1 when one refused or failed. A failure before any server was asked (a wrong flag, no key) keeps its own status.

use std::{
    io::Write,
    sync::{Arc, Mutex, PoisonError},
};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_mesh::answer;
pub use azlin_mesh::answer::{AllDone, End, Net, Sent};
use serde_json::{json, Value};

/// The code of a connection to a server that was never made: nothing was sent.
pub const SSH_UNREACHABLE: &str = "ssh-unreachable";
/// The code of a connection that broke, or ran out of time, after it was made: what was asked for may be done.
pub const SSH_LOST: &str = "ssh-lost";

/// The code of a site without a database.
pub const NO_DATABASE: &str = "no-database";
/// The code of a database that does not answer, or refuses the sign-in.
pub const DATABASE_CHECK: &str = "database-check";
/// The code of a log that was changed.
pub const LOG_BROKEN: &str = "log-broken";
/// The code of the settings of a mail server that cannot be right.
pub const MAIL_REFUSED: &str = "mail-refused";
/// The code of a server that took signed records and failed before it had applied all of them.
pub const HALF_APPLIED: &str = "half-applied";
/// The code of a server whose azproxy does not know the command.
pub const TOO_OLD: &str = "server-too-old";

/// Why a server did not do something, or did a part: the causes that a command or a program of ours acts on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cause {
    /// The connection.
    Net(Net),
    /// The memory that pinned sites may take is spoken for.
    PinBudget,
    /// The site needs more memory than the server gives it.
    MemoryFull,
    /// The azproxy of the server is older than this record.
    Unsupported,
    /// The app of the version would keep its database in a file, and the site has no database address ([`crate::app_database`]).
    NeedsDatabase,
    /// The server has no such site.
    NoSite,
    /// The version that a record names is not on the server.
    VersionMissing,
    /// azproxy does not run on the server.
    NoServer,
    /// The server makes the pages of the version first and goes live with it then.
    Preparing,
    /// The server has the order and still gives the version before.
    NotYet,
    /// The server has the order, and what it gives now nobody could see.
    NotSeen,
    /// The site takes new versions live at once, because the record that holds them back did not arrive.
    NotHeldBack,
    /// The next step of the command was not for this server.
    NotForIt,
    /// The app of the version is not started: these secrets of it are not set on the server.
    SecretUnset(Vec<String>),
    /// The app of the version is starting.
    AppStarts,
    /// The app of the version does not answer.
    AppDown,
    /// The site is closed until its setup has run, or until its database says that it has.
    NotSetUp,
    /// The site has no database on the server.
    NoDatabase,
    /// The database does not answer the server, or refuses it.
    DatabaseCheck,
    /// Approved statements of the site do not run on its database.
    StatementsFail,
    /// Nobody could ask the database whether the approved statements run.
    StatementsUnasked,
    /// Secrets of the site are still on the server, and the password that was to go may be one of them.
    SecretsStay,
    /// The log of the relay was changed by somebody else than the relay.
    LogBroken,
    /// The server took the records and failed before it had applied all of them: each one may be there.
    HalfApplied,
    /// The azproxy of the server is older than the command.
    TooOld,
    /// Another command works on this server.
    Busy,
    /// Nobody who answered knows whether the visitors of the site have to sign in: it does not go out open.
    AccessUnsure,
    /// The visitors of the site have to sign in, and the server has no settings for it.
    AccessMissing,
    /// The settings of a mail server cannot be right.
    MailRefused,
    /// This computer has no record of the server and cannot ask it.
    Stranger,
    /// A failure that ends a command and that no reader of a row acts on. Its word goes to scripts as it is, and a program that finds it treats
    /// the row by its variant alone.
    Unlisted(String),
}

impl Cause {
    /// The cause behind the code of a [`Failure`].
    #[must_use]
    pub fn of_code(code: &str) -> Cause {
        match code {
            SSH_UNREACHABLE => Cause::Net(Net::Unreachable),
            SSH_LOST => Cause::Net(Net::LinkLost),
            "pin-budget-exceeded" => Cause::PinBudget,
            "memory-full" => Cause::MemoryFull,
            "record-unsupported" => Cause::Unsupported,
            "site-needs-database" => Cause::NeedsDatabase,
            "server-busy" => Cause::Busy,
            "no-site" => Cause::NoSite,
            "secret-unset" => Cause::SecretUnset(Vec::new()),
            "app-starts" => Cause::AppStarts,
            "app-down" => Cause::AppDown,
            "not-set-up" => Cause::NotSetUp,
            NO_DATABASE => Cause::NoDatabase,
            DATABASE_CHECK => Cause::DatabaseCheck,
            "statements-fail" => Cause::StatementsFail,
            "statements-not-asked" => Cause::StatementsUnasked,
            "secrets-may-stay" => Cause::SecretsStay,
            LOG_BROKEN => Cause::LogBroken,
            HALF_APPLIED => Cause::HalfApplied,
            TOO_OLD => Cause::TooOld,
            "access-unsure" => Cause::AccessUnsure,
            "access-missing" => Cause::AccessMissing,
            MAIL_REFUSED => Cause::MailRefused,
            other => Cause::Unlisted(other.to_string()),
        }
    }
}

impl From<Net> for Cause {
    fn from(net: Net) -> Cause {
        Cause::Net(net)
    }
}

impl answer::Cause for Cause {
    fn word(&self) -> &str {
        match self {
            Cause::Net(Net::Unreachable) => SSH_UNREACHABLE,
            Cause::Net(Net::LinkLost) => SSH_LOST,
            Cause::Net(net) => answer::Cause::word(net),
            Cause::PinBudget => "pin-budget-exceeded",
            Cause::MemoryFull => "memory-full",
            Cause::Unsupported => "record-unsupported",
            Cause::NeedsDatabase => crate::app_database::NEEDS_ONE,
            Cause::NoSite => "no-site",
            Cause::VersionMissing => "version-missing",
            Cause::NoServer => "no-server",
            Cause::Preparing => "preparing",
            Cause::NotYet => "not-yet",
            Cause::NotSeen => "not-seen",
            Cause::NotHeldBack => "not-held-back",
            Cause::NotForIt => "not-for-it",
            Cause::SecretUnset(_) => "secret-unset",
            Cause::AppStarts => "app-starts",
            Cause::AppDown => "app-down",
            Cause::NotSetUp => "not-set-up",
            Cause::NoDatabase => NO_DATABASE,
            Cause::DatabaseCheck => DATABASE_CHECK,
            Cause::StatementsFail => "statements-fail",
            Cause::StatementsUnasked => "statements-not-asked",
            Cause::SecretsStay => "secrets-may-stay",
            Cause::LogBroken => LOG_BROKEN,
            Cause::HalfApplied => HALF_APPLIED,
            Cause::TooOld => TOO_OLD,
            Cause::Busy => "server-busy",
            Cause::AccessUnsure => "access-unsure",
            Cause::AccessMissing => "access-missing",
            Cause::MailRefused => MAIL_REFUSED,
            Cause::Stranger => "unknown-server",
            Cause::Unlisted(code) => code,
        }
    }
}

pub type Answer<T> = answer::Answer<T, Cause>;
pub type Answers<T> = answer::Answers<T, Cause>;
pub type Left = answer::Left<Cause>;
pub type Reason = answer::Reason<Cause>;

/// The row of a server for which the work ended with `failure`. A connection that was never made sent nothing; one that broke, or ran out of time,
/// may have left the server at work.
pub fn failed<T>(failure: &Failure) -> Answer<T> {
    let reason = Reason::new(Cause::of_code(&failure.code), failure.message.clone());
    match (&reason.why, failure.exit) {
        (Cause::Net(Net::Unreachable | Net::NoLink), _) => Answer::NoAnswer { sent: Sent::No, reason },
        (Cause::Net(Net::TimedOut | Net::LinkLost | Net::Unreadable | Net::AskingEnded), _) => Answer::NoAnswer { sent: Sent::Maybe, reason },
        // Another command holds the server: this one changed nothing.
        (Cause::Busy, _) => Answer::Refused(reason),
        (_, exit::TRY_LATER) => Answer::NotKnown(reason),
        (_, exit::REFUSED | exit::STORAGE_FULL | exit::EXISTS | exit::USAGE | exit::CANNOT_CREATE | exit::DENIED | exit::CONFIG) => Answer::Refused(reason),
        // Every other status, also one that is new: it began and did not work.
        (_, _) => Answer::Failed(reason),
    }
}

/// A part that a server did not do, as it stands in the JSON of its answer: `{"state":"undone","why":WORD,"text":TEXT}`, as in the rows.
#[must_use]
pub fn left_to_value(left: &Left) -> Value {
    use answer::Cause as _;
    let state = match left {
        Left::Undone(_) => "undone",
        Left::Open(_) => "open",
    };
    json!({ "state": state, "why": left.reason().why.word(), "text": left.reason().text })
}

/// Reads [`left_to_value`]. A state that this program does not know is one of which nobody knows how it stands.
fn left_of_value(value: &Value) -> Left {
    let reason = Reason::new(Cause::of_code(value["why"].as_str().unwrap_or("unsaid")), value["text"].as_str().unwrap_or("the server gave no reason"));
    match value["state"].as_str() {
        Some("undone") => Left::Undone(reason),
        _ => Left::Open(reason),
    }
}

/// The JSON of a server for a command that it did not do, for the computer that asked: it acts on `code` and shows `message`.
#[must_use]
pub fn failure_to_value(failure: &Failure) -> Value {
    json!({ "ok": false, "state": failed::<()>(failure).word(), "code": failure.code, "message": failure.message })
}

/// The row of a server from the JSON that its azproxy printed. `"ok"` says whether it did what it was asked, and `"left"` which part is not done
/// ([`left_to_value`]). Without `"ok"` there are `"state"`, `"code"` and `"message"`: `partly` is a look that found something wrong, and the rest are
/// the words of [`failed`]. An answer that does not say how it ended is not known.
pub fn of_value(value: Value) -> Answer<Value> {
    let reason = || Reason::new(Cause::of_code(value["code"].as_str().unwrap_or("unsaid")), value["message"].as_str().unwrap_or("the server gave no reason"));
    match (value["ok"].as_bool(), value["state"].as_str()) {
        (Some(true), _) => {
            let left = match &value["left"] {
                Value::Null => Vec::new(),
                Value::Array(parts) => parts.iter().map(left_of_value).collect(),
                other => vec![left_of_value(other)],
            };
            Answer::with_left(value, left)
        }
        (Some(false), Some("partly")) => {
            let left = vec![Left::Undone(reason())];
            Answer::Partly { did: value, left }
        }
        (Some(false), Some("refused")) => Answer::Refused(reason()),
        (Some(false), Some("failed")) => Answer::Failed(reason()),
        (Some(false), _) => Answer::NotKnown(reason()),
        (None, _) => Answer::NotKnown(Reason::new(Cause::Net(Net::Unreadable), "its answer does not say how the command ended")),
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
    use answer::Cause as _;
    let status = answer.end().code();
    let trouble = answer.trouble().unwrap_or_default();
    match answer {
        Answer::Done(did) => Ok(did),
        Answer::Partly { left, .. } => Err(Failure::new(status, left.first().map_or("partly", |part| part.reason().why.word()), trouble)),
        // The sentence of a refusal stands for itself, as in every other command.
        Answer::Refused(reason) | Answer::Failed(reason) => Err(Failure::new(status, reason.why.word(), reason.text)),
        Answer::NoAnswer { reason, .. } | Answer::NotKnown(reason) | Answer::NotAsked(reason) => Err(Failure::new(status, reason.why.word(), trouble)),
    }
}

/// Whether the server of a row has what was sent to it, or may have it: what this computer notes of the servers has to count it then.
#[must_use]
pub fn may_have<T>(answer: &Answer<T>) -> bool {
    match answer {
        Answer::Done(_) | Answer::Partly { .. } | Answer::NoAnswer { sent: Sent::Maybe, .. } | Answer::NotKnown(_) => true,
        Answer::Refused(_) | Answer::Failed(_) | Answer::NoAnswer { sent: Sent::No, .. } | Answer::NotAsked(_) => false,
    }
}

/// The rows again when at least one server has `what`, or may have it; else the failure of a command that changed nothing anywhere, with every row
/// in its sentence and the status of the rows.
///
/// # Errors
///
/// `code`, when it is known of every server that it does not have it.
pub fn somebody<T>(answers: Answers<T>, code: &str, what: &str) -> Result<Answers<T>, Failure> {
    if answers.rows().iter().any(|(_, answer)| may_have(answer)) {
        return Ok(answers);
    }
    let rows: Vec<String> = answers.rows().iter().map(|(server, answer)| format!("{server}: {}", answer.trouble().unwrap_or_default())).collect();
    Err(Failure::new(answers.end().code(), code, format!("no server took {what}; {}", rows.join("; "))))
}

/// The words for a group of rows in the summary line.
fn group_words<T>(answer: &Answer<T>) -> Option<&'static str> {
    match answer {
        Answer::Done(_) => None,
        Answer::Partly { left, .. } if left.iter().any(|part| matches!(part, Left::Open(_))) => Some("not known yet"),
        Answer::Partly { .. } => Some("done in part"),
        Answer::Refused(_) => Some("refused"),
        Answer::Failed(_) => Some("failed"),
        Answer::NoAnswer { sent: Sent::No, .. } => Some("not reached, nothing was sent"),
        Answer::NoAnswer { sent: Sent::Maybe, .. } => Some("no answer, it may be done"),
        Answer::NotKnown(_) => Some("not known"),
        Answer::NotAsked(_) => Some("left out"),
    }
}

/// `2 of 4 proxies took the file; not reached, nothing was sent: b; refused: c`: how many did all of it, and every other by its name.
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

/// `WHAT on a, b`, and the servers where it is not so or where nobody knows it by name, with `else_there`: what it means where it is not so. For a
/// sentence that somebody trusts, such as that a key is stopped.
#[must_use]
pub fn sentence<T>(answers: &Answers<T>, what: &str, else_there: &str) -> String {
    let done: Vec<&str> = answers.split().done.iter().map(|(server, _)| *server).collect();
    let (open, not): (Vec<_>, Vec<_>) = answers.rows().iter().filter(|(_, answer)| answer.end() != End::Done).partition(|(_, answer)| may_have(answer) && answer.end() == End::NotKnown);
    let names = |rows: &[&(String, Answer<T>)]| rows.iter().map(|(server, _)| server.as_str()).collect::<Vec<_>>().join(", ");
    let on = if done.is_empty() { format!("no server said that {what}") } else { format!("{what} on {}", done.join(", ")) };
    match (not.is_empty(), open.is_empty()) {
        (true, true) => on,
        (false, true) => format!("{on}, and NOT on {}: {else_there}", names(&not)),
        (true, false) => format!("{on}, and it is not known of {}. Where it is not so: {else_there}", names(&open)),
        (false, false) => format!("{on}, and NOT on {}, and it is not known of {}. Where it is not so: {else_there}", names(&not), names(&open)),
    }
}

/// The rows as a JSON object ([`azlin_mesh::answer::Answers::to_json`]), for a command that has more to say in the same object. What a server did
/// is `null`: the command says it for all of them.
#[must_use]
pub fn to_value<T>(answers: &Answers<T>) -> Value {
    to_value_with(answers, |_| Value::Null)
}

/// [`to_value`] with what `did` makes of what each server did.
#[must_use]
pub fn to_value_with<T>(answers: &Answers<T>, mut did: impl FnMut(&T) -> Value) -> Value {
    let text = answers.to_json(|one| did(one).to_string());
    serde_json::from_str(&text).unwrap_or_else(|error| json!({ "end": "not-known", "exit": End::NotKnown.code(), "servers": [], "text": format!("the rows cannot be shown: {error}") }))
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
                Answer::Refused(reason) => Answer::Refused(reason.clone()),
                Answer::Failed(reason) => Answer::Failed(reason.clone()),
                Answer::NoAnswer { sent, reason } => Answer::NoAnswer { sent: *sent, reason: reason.clone() },
                Answer::NotKnown(reason) => Answer::NotKnown(reason.clone()),
                Answer::NotAsked(reason) => Answer::NotAsked(reason.clone()),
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

//! Server functions: functions of a site that stay on the server and that its pages call as if they were local. `azproxy.json` names
//! them (`server_functions`): what each takes and gives, who may call it, which hosts it reaches and how much time and memory it has. A
//! price, a payment, a mail with a password, a write that needs a check live there. Their code is the PHP of the site, or a WebAssembly
//! program that the site brings; nothing of this module depends on which.
//!
//! **The browser belongs to the visitor, so a call may hold anything.** [`Functions::call`] is the one way in, for the line of a page and for
//! `POST /_azl/fn/NAME` ([`route`]) alike: the function is known, this visitor may call it, he calls it no more often than allowed, the
//! fields have their types ([`check`]), what the file does not name is dropped, and what belongs to the server comes from the token. Then the
//! app runner runs it in a sandbox that no other call has seen (`azrun::functions`), and its answer is held to the types as well.
//!
//! A webhook ([`Functions::hook`]) has no visitor: it gives the function the raw body and the headers it named, and the function checks the
//! signature.
//!
//! [`service`] keeps the runner in step with the versions that visitors see, and [`reach`] is the way out to the hosts of a function.

pub mod check;
pub mod rate;
pub mod reach;
pub mod route;
pub mod service;

use std::{
    collections::{BTreeMap, HashMap},
    net::IpAddr,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock, PoisonError, RwLock,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use azlin_metrics::tally::count::{self, times};
use azlin_sdt::sitemeta_web::{CodeProgram, Scheme, ServerFunction, Who};
use azrun::{
    bridge::{Link, NoAnswer},
    functions::pool::{Call, Done, Failure},
};
use serde_json::{json, Value};

use self::rate::Rates;
use crate::{
    address::address_key,
    relay::{
        audit::{AuditEvent, AuditLog, Decision},
        VisitorClaims,
    },
};

/// The most bytes of the input of a call, whatever the file of the site allows.
pub const MOST_INPUT: usize = azrun::functions::wire::MOST_INPUT;
/// One address may call this many times what one visitor may: several people sit behind one address.
const ADDRESS_FACTOR: u64 = 5;
/// The calls that one person, and one address without a sign-in, has open at the same moment: fewer than the places of a site in the runner, so
/// that nobody holds them all.
const OPEN_OF_PERSON: usize = 2;
const OPEN_OF_ADDRESS: usize = 3;
/// How long a call may wait for its turn, beside the time of the function.
const TURN: Duration = Duration::from_secs(6);
/// How long refusals of one kind are summed up before they become one entry of the audit log.
const TALLY_SECONDS: u64 = 60;
const MOST_TALLY: usize = 1000;

/// Why a call has no answer. [`CallError::message`] may be shown to the visitor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallError {
    /// Not in the file, or not for this visitor: the two are not told apart.
    Denied,
    /// A field is missing or has another type. The text names the field and what it has to be.
    Input(String),
    TooLarge,
    Limit { retry_after_s: u64 },
    Busy { retry_after_s: u64 },
    Timeout,
    /// The function says no, with its own sentence for the visitor.
    No(String),
    /// The answer is not what the file says.
    Output,
    Failed,
    /// The page is of a version whose functions are gone.
    Old,
    /// The app runner is not there: the call never ran.
    Away,
    /// The answer was lost on its way, and nobody knows whether the function ran. It says so, and not to try again: a payment may be on its way.
    Lost,
}

impl CallError {
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            CallError::Denied => "AZ_DENIED",
            CallError::Input(_) => "AZ_FN_INPUT",
            CallError::TooLarge => "AZ_TOO_LARGE",
            CallError::Limit { .. } => "AZ_LIMIT",
            CallError::Busy { .. } => "AZ_BUSY",
            CallError::Timeout => "AZ_TIMEOUT",
            CallError::No(_) => "AZ_FN_NO",
            CallError::Output => "AZ_FN_OUTPUT",
            CallError::Failed | CallError::Lost => "AZ_FN_FAILED",
            CallError::Old => "AZ_LEAVE",
            CallError::Away => "AZ_AWAY",
        }
    }

    #[must_use]
    pub fn message(&self) -> String {
        match self {
            CallError::Denied => "no such function for this visitor".to_string(),
            CallError::Input(why) | CallError::No(why) => why.clone(),
            CallError::TooLarge => "the input is too large".to_string(),
            CallError::Limit { retry_after_s } => format!("too many calls: try again in {retry_after_s} seconds"),
            CallError::Busy { retry_after_s } => format!("the server is busy: try again in {retry_after_s} seconds"),
            CallError::Timeout => "the function took too long and was ended".to_string(),
            CallError::Output | CallError::Failed => "the function failed".to_string(),
            CallError::Lost => "the answer was lost: look whether it was done before you try again".to_string(),
            CallError::Old => "a new version of this site is live: load the page again".to_string(),
            CallError::Away => "the server cannot run functions now".to_string(),
        }
    }

    #[must_use]
    pub fn retry_after_s(&self) -> Option<u64> {
        match self {
            CallError::Limit { retry_after_s } | CallError::Busy { retry_after_s } => Some(*retry_after_s),
            CallError::Away => Some(5),
            _ => None,
        }
    }

    /// The status of an answer over HTTP.
    #[must_use]
    pub fn status(&self) -> u16 {
        match self {
            CallError::Denied => 403,
            CallError::Input(_) => 400,
            CallError::TooLarge => 413,
            CallError::Limit { .. } => 429,
            CallError::Busy { .. } | CallError::Away => 503,
            CallError::Timeout => 504,
            CallError::No(_) => 422,
            CallError::Output | CallError::Failed | CallError::Lost => 502,
            CallError::Old => 409,
        }
    }
}

/// Who calls, for the limits.
enum Caller {
    /// Somebody who signed in, by the name of the person.
    Person(String),
    /// A visitor without a sign-in is his address.
    Guest,
    /// So is the sender of a webhook, which has measures of its own.
    Hook,
}

/// The answer to a webhook.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HookAnswer {
    pub status: u16,
    pub kind: String,
    pub body: Vec<u8>,
}

/// The functions of one version that visitors can be shown.
#[derive(Clone, Debug)]
pub struct Version {
    /// The digest that names the version ([`crate::site::Site::root`]).
    pub root: [u8; 32],
    pub number: u64,
    pub live: bool,
    pub list: Arc<Vec<ServerFunction>>,
}

/// Runs a call. The app runner does so; a test may have another one.
pub trait Runs: Send + Sync {
    /// Runs one call to its end.
    ///
    /// # Errors
    ///
    /// The outer one says that nobody answered.
    fn run(&self, call: &Call<'_>) -> Result<Result<Done, Failure>, NoAnswer>;
}

impl Runs for Link {
    fn run(&self, call: &Call<'_>) -> Result<Result<Done, Failure>, NoAnswer> {
        self.call_function(call)
    }
}

/// What a function did since the proxy started, for the graphs of the owner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Count {
    pub calls: u64,
    pub failed: u64,
    pub refused: u64,
    /// The time that calls with an answer took in the sandbox, added up.
    pub ran_ms: u64,
}

#[derive(Default)]
struct Books {
    people: Rates,
    guests: Rates,
    hooks: Rates,
    /// The calls that are open now, by who made them.
    open: HashMap<String, usize>,
    counts: BTreeMap<String, Count>,
    /// Refusals that wait to become one entry each: function and reason, and how many.
    tally: BTreeMap<(String, &'static str), u64>,
    tally_since: u64,
}

/// The server functions of a site, as its pages reach them.
pub struct Functions {
    /// The name the runner knows the site by.
    host: String,
    runs: Arc<dyn Runs>,
    versions: RwLock<Vec<Version>>,
    books: Mutex<Books>,
    audit: Option<AuditLog>,
    say: Arc<dyn Fn(&str) + Send + Sync>,
    /// The runner did not know a version: it was started again, and has to be told anew.
    lost: AtomicBool,
    /// The numbers of the site ([`crate::numbers`]): how many calls ran and failed, and how long they took.
    numbers: OnceLock<Arc<crate::numbers::Meter>>,
}

impl std::fmt::Debug for Functions {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "Functions({}, {} versions)", self.host, self.versions.read().unwrap_or_else(PoisonError::into_inner).len())
    }
}

/// A call that is open until this is dropped.
struct Open<'a> {
    functions: &'a Functions,
    who: String,
}

impl Drop for Open<'_> {
    fn drop(&mut self) {
        let mut books = self.functions.books.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = books.open.get_mut(&self.who) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                books.open.remove(&self.who);
            }
        }
    }
}

fn place_of(address: Option<IpAddr>) -> String {
    address.map_or_else(|| "?".to_string(), |address| address_key(address).to_string())
}

fn unix_now() -> Duration {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()
}

impl Functions {
    /// The functions of the site that the runner knows as `host`. `say` takes a line for the log of the site; no line holds a value.
    #[must_use]
    pub fn new(host: &str, runs: Arc<dyn Runs>, audit: Option<AuditLog>, say: Arc<dyn Fn(&str) + Send + Sync>) -> Functions {
        Functions { host: host.to_string(), runs, versions: RwLock::new(Vec::new()), books: Mutex::new(Books::default()), audit, say, lost: AtomicBool::new(false), numbers: OnceLock::new() }
    }

    /// Counts the calls in the numbers of the site.
    #[must_use]
    pub fn counted_in(self, numbers: Arc<crate::numbers::Meter>) -> Functions {
        let _ = self.numbers.set(numbers);
        self
    }

    /// The name the runner knows the site by.
    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Whether the runner has to be told the functions again; asks once.
    #[must_use]
    pub fn take_lost(&self) -> bool {
        self.lost.swap(false, Ordering::SeqCst)
    }

    /// Puts the versions that visitors can be shown in the place of the ones before.
    pub fn set_versions(&self, versions: Vec<Version>) {
        *self.versions.write().unwrap_or_else(PoisonError::into_inner) = versions;
    }

    /// Whether the site has a function that a page may call.
    #[must_use]
    pub fn any(&self) -> bool {
        self.versions.read().unwrap_or_else(PoisonError::into_inner).iter().any(|version| version.list.iter().any(|function| function.hook.is_none()))
    }

    fn version(&self, root: Option<[u8; 32]>) -> Option<Version> {
        let versions = self.versions.read().unwrap_or_else(PoisonError::into_inner);
        versions.iter().find(|version| root.map_or(version.live, |root| version.root == root)).cloned()
    }

    /// What each function did.
    #[must_use]
    pub fn counts(&self) -> BTreeMap<String, Count> {
        self.books.lock().unwrap_or_else(PoisonError::into_inner).counts.clone()
    }

    /// Runs a call of a page and waits for its answer, a JSON object. `root` is the version the page is of; `None` for the live one. The
    /// caller waits no longer than `until`.
    ///
    /// # Errors
    ///
    /// [`CallError`]; it may be shown to the visitor.
    pub fn call(&self, root: Option<[u8; 32]>, name: &str, input: &[u8], visitor: &VisitorClaims, until: Instant) -> Result<Vec<u8>, CallError> {
        let result = self.call_checked(root, name, input, visitor, until);
        self.note(name, result.as_ref().map(|(_, ran_ms)| *ran_ms));
        result.map(|(answer, _)| answer)
    }

    fn call_checked(&self, root: Option<[u8; 32]>, name: &str, input: &[u8], visitor: &VisitorClaims, until: Instant) -> Result<(Vec<u8>, u64), CallError> {
        let version = self.version(root).ok_or(CallError::Old)?;
        let function = version.list.iter().find(|function| function.name == name && function.hook.is_none()).ok_or(CallError::Denied)?;
        if !check::may_call(&function.who, visitor) {
            return Err(CallError::Denied);
        }
        let who = check::claim_of(visitor, "sub").map_or(Caller::Guest, |sub| Caller::Person(sub.to_string()));
        self.count_in(function, visitor.address, &who)?;
        if input.len() > MOST_INPUT.min(usize::try_from(function.limits.input_bytes).unwrap_or(usize::MAX)) {
            return Err(CallError::TooLarge);
        }
        let input = check::input(function, input, visitor).map_err(|wrong| CallError::Input(wrong.text()))?;
        let _open = self.enter(visitor.address, &who)?;
        let done = self.run(&version, function, &input, &check::identity(visitor), None, until)?;
        let answer = check::output(function, &done.answer).map_err(|wrong| {
            (self.say)(&format!("function {name}: the answer does not fit output of azproxy.json: {}", wrong.text()));
            CallError::Output
        })?;
        let answer = serde_json::to_vec(&answer).map_err(|_| CallError::Output)?;
        if answer.len() as u64 > function.limits.output_bytes {
            return Err(CallError::Output);
        }
        Ok((answer, done.ran_ms))
    }

    /// The headers that a webhook wants besides its body, and the most bytes of the body; `None` when there is no such webhook. It runs in the
    /// live version.
    #[must_use]
    pub fn hook_of(&self, name: &str) -> Option<(Vec<String>, usize)> {
        let version = self.version(None)?;
        let function = version.list.iter().find(|function| function.name == name)?;
        Some((function.hook.clone()?, MOST_INPUT.min(usize::try_from(function.limits.input_bytes).unwrap_or(usize::MAX))))
    }

    /// Runs a webhook: the raw body and the headers that it named (in lower case).
    ///
    /// # Errors
    ///
    /// [`CallError`].
    pub fn hook(&self, name: &str, headers: &[(String, String)], body: &[u8], address: Option<IpAddr>, until: Instant) -> Result<HookAnswer, CallError> {
        let result = self.hook_checked(name, headers, body, address, until);
        self.note(name, result.as_ref().map(|(_, ran_ms)| *ran_ms));
        result.map(|(answer, _)| answer)
    }

    fn hook_checked(&self, name: &str, headers: &[(String, String)], body: &[u8], address: Option<IpAddr>, until: Instant) -> Result<(HookAnswer, u64), CallError> {
        let version = self.version(None).ok_or(CallError::Denied)?;
        let function = version.list.iter().find(|function| function.name == name && function.hook.is_some()).ok_or(CallError::Denied)?;
        self.count_in(function, address, &Caller::Hook)?;
        let _open = self.enter(address, &Caller::Hook)?;
        let headers: serde_json::Map<String, Value> = headers.iter().map(|(name, value)| (name.clone(), json!(value))).collect();
        let done = self.run(&version, function, &json!({}), &json!({}), Some((&Value::Object(headers), body)), until)?;
        let status = done.answer.get("status").and_then(Value::as_u64).and_then(|status| u16::try_from(status).ok()).filter(|status| (200..=599).contains(status)).ok_or(CallError::Output)?;
        let kind = done.answer.get("type").and_then(Value::as_str).filter(|kind| kind.len() <= 128 && kind.bytes().all(|b| (0x20..0x7f).contains(&b))).unwrap_or("text/plain; charset=utf-8").to_string();
        Ok((HookAnswer { status, kind, body: done.body }, done.ran_ms))
    }

    /// Counts a call against the rate of the visitor and of the address.
    fn count_in(&self, function: &ServerFunction, address: Option<IpAddr>, who: &Caller) -> Result<(), CallError> {
        let now = u64::try_from(unix_now().as_millis()).unwrap_or(u64::MAX);
        let place = place_of(address);
        let (name, rate) = (function.name.as_str(), function.limits.rate);
        let mut books = self.books.lock().unwrap_or_else(PoisonError::into_inner);
        match who {
            Caller::Person(person) => books.people.take(name, &format!("u {person}"), rate, 1, now).and_then(|()| books.people.take(name, &format!("a {place}"), rate, ADDRESS_FACTOR, now)),
            Caller::Guest => books.guests.take(name, &place, rate, 1, now),
            Caller::Hook => books.hooks.take(name, &place, rate, 1, now),
        }
        .map_err(|retry_after_s| CallError::Limit { retry_after_s })
    }

    /// Opens a call, unless the caller has as many open as he may.
    fn enter(&self, address: Option<IpAddr>, who: &Caller) -> Result<Open<'_>, CallError> {
        let (who, most) = match who {
            Caller::Person(person) => (format!("u {person}"), OPEN_OF_PERSON),
            Caller::Guest => (format!("g {}", place_of(address)), OPEN_OF_ADDRESS),
            Caller::Hook => (format!("h {}", place_of(address)), OPEN_OF_ADDRESS),
        };
        let mut books = self.books.lock().unwrap_or_else(PoisonError::into_inner);
        let count = books.open.entry(who.clone()).or_default();
        if *count >= most {
            return Err(CallError::Busy { retry_after_s: 1 });
        }
        *count += 1;
        Ok(Open { functions: self, who })
    }

    fn run(&self, version: &Version, function: &ServerFunction, input: &Value, identity: &Value, hook: Option<(&Value, &[u8])>, until: Instant) -> Result<Done, CallError> {
        let time = Duration::from_millis(function.limits.time_ms);
        let turn = match function.code.program() {
            CodeProgram::Php => TURN,
            // After a restart of the runner a call waits for the compiler as long as the function may run, and then it has all of its time.
            CodeProgram::Module(_) => TURN.max(time + Duration::from_secs(1)),
        };
        let until = until.min(Instant::now() + turn + time);
        let call = Call { site: &self.host, version: version.number, name: &function.name, input, identity, hook, until };
        match self.runs.run(&call) {
            Ok(Ok(done)) => Ok(done),
            Ok(Err(failure)) => Err(match failure {
                // The runner was started again and has not been told yet: it is within two seconds.
                Failure::Gone => {
                    self.lost.store(true, Ordering::SeqCst);
                    CallError::Busy { retry_after_s: 2 }
                }
                Failure::Busy { retry_after_s } => CallError::Busy { retry_after_s },
                Failure::Timeout => CallError::Timeout,
                Failure::No(why) => CallError::No(why),
                Failure::TooLarge | Failure::Secret => CallError::Output,
                Failure::Memory | Failure::Failed(_) => CallError::Failed,
            }),
            Err(NoAnswer { sent, why }) => {
                (self.say)(&format!("function {}: {why}", function.name));
                Err(if sent { CallError::Lost } else { CallError::Away })
            }
        }
    }

    /// Writes down that a call was made: one entry for a call that ran, and refusals summed up by the minute. Never a value.
    fn note(&self, name: &str, result: Result<u64, &CallError>) {
        // A name that is not in the file comes from the request: it is no text for a log.
        let known = self.versions.read().unwrap_or_else(PoisonError::into_inner).iter().any(|version| version.list.iter().any(|function| function.name == name));
        let name = if known { name } else { "?" };
        let (ran, reason, decision) = match result {
            Ok(_) => (true, "ok", Decision::Allow),
            Err(error @ (CallError::Timeout | CallError::Output | CallError::Failed | CallError::Lost | CallError::Away)) => (true, error.code(), Decision::Error),
            Err(CallError::No(_)) => (true, "AZ_FN_NO", Decision::Allow),
            Err(error @ CallError::Busy { .. }) => (false, error.code(), Decision::Busy),
            Err(error) => (false, error.code(), Decision::Deny),
        };
        {
            let mut books = self.books.lock().unwrap_or_else(PoisonError::into_inner);
            let count = books.counts.entry(name.to_string()).or_default();
            count.calls += 1;
            match (ran, decision) {
                (true, Decision::Error) => count.failed += 1,
                (true, _) => count.ran_ms += result.unwrap_or(0),
                (false, _) => count.refused += 1,
            }
            if !ran {
                if books.tally.is_empty() {
                    books.tally_since = unix_now().as_secs();
                }
                if books.tally.len() < MOST_TALLY || books.tally.contains_key(&(name.to_string(), reason)) {
                    *books.tally.entry((name.to_string(), reason)).or_default() += 1;
                }
                return;
            }
        }
        if let Some(numbers) = self.numbers.get() {
            let lane = crate::numbers::lane_here();
            numbers.add(lane, count::FUNCTIONS, 1);
            numbers.add(lane, count::FUNCTIONS_FAILED, u64::from(decision == Decision::Error));
            if let Ok(ms) = result {
                numbers.time(lane, times::FUNCTION, ms.saturating_mul(1_000));
            }
        }
        self.write_down(name, reason, decision, 1);
    }

    fn write_down(&self, name: &str, reason: &str, decision: Decision, count: u64) {
        let Some(audit) = &self.audit else { return };
        let event = AuditEvent { site: self.host.clone(), alias: "functions".to_string(), stmt: name.to_string(), kind: "call".to_string(), decision, reason: reason.to_string(), count, rows: 0 };
        if let Err(why) = audit.append(&event, unix_now().as_secs()) {
            (self.say)(&format!("functions: the audit log cannot be written: {why}"));
        }
    }

    /// Brings the refusals that were summed up into the audit log, once a minute, and the log to the disk. The loop of the site calls it.
    pub fn tidy(&self, now: u64) {
        let waiting = {
            let mut books = self.books.lock().unwrap_or_else(PoisonError::into_inner);
            if books.tally.is_empty() || now.saturating_sub(books.tally_since) < TALLY_SECONDS { BTreeMap::new() } else { std::mem::take(&mut books.tally) }
        };
        for ((name, reason), count) in waiting {
            self.write_down(&name, reason, if reason == "AZ_BUSY" { Decision::Busy } else { Decision::Deny }, count);
        }
        if let Some(audit) = &self.audit {
            let _ = audit.flush();
        }
    }

    /// Whether a function of a version may connect to a host: its list in the signed file says so.
    ///
    /// # Errors
    ///
    /// The sentence for the log.
    pub fn may_reach(&self, asked: &reach::Asked) -> Result<reach::Speaks, String> {
        let versions = self.versions.read().unwrap_or_else(PoisonError::into_inner);
        let function = versions.iter().find(|version| version.number == asked.version).and_then(|version| version.list.iter().find(|function| function.name == asked.function));
        let mut listed = function.into_iter().flat_map(|function| &function.reach).filter(|reach| reach.host == asked.host && reach.port == asked.port).map(|reach| reach.scheme).peekable();
        if listed.peek().is_none() {
            return Err(format!("{}:{} is not in reach of azproxy.json", asked.host, asked.port));
        }
        // A host that is listed in both ways is one that the owner lets the function say anything to.
        Ok(if listed.any(|scheme| scheme == Scheme::Tcp) { reach::Speaks::Anything } else { reach::Speaks::Tls })
    }
}

/// Whether anybody may call the function, signed in or not.
#[must_use]
pub fn is_public(function: &ServerFunction) -> bool {
    function.hook.is_some() || function.who.contains(&Who::Anyone)
}

#[cfg(test)]
#[path = "functions_test.rs"]
mod tests;

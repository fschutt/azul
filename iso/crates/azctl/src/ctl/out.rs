//! `--json` (iso/docs/AZCTL-JSON.md): the machine mode the AzCtl GUI drives azctl through. Every
//! command builds its document first and renders the text a person reads from it ([`emit`]); under
//! `--json` the document goes to stdout instead, inside the envelope every document shares
//! (`contract`, `command`, `env`, `at`). Text for a person that a command prints on its way
//! ([`say_line`], the `say!` macro) goes to stderr while `--json` is on, so stdout carries nothing
//! but the document. Errors are documents too ([`print_error`]), with a kind the GUI can act on
//! ([`kind_of`]), and every paid or destructive command answers with an [`Action`]: its plan under
//! `--dry-run`, its outcome after `--yes`.

use std::sync::atomic::Ordering;

use serde::Serialize;
use serde_json::{json, Value};

use super::target::{Target, Targets};

/// The contract version every document carries.
pub const CONTRACT: u32 = 1;

/// The error kinds (AZCTL-JSON.md, "Error kinds") are one table: each row a constant, and [`KINDS`]
/// all of them in the table's order. The doc's table is checked against it
/// (`rf12_pin_error_kinds`), and AzCtl names a kind only through `azctl::api::kinds` (ARCH27
/// RF12: the kinds were kept in three places by hand).
macro_rules! error_kinds {
    ($($name:ident = $value:literal;)*) => {
        $(pub const $name: &str = $value;)*

        /// Every error kind, in AZCTL-JSON.md's order.
        pub const KINDS: [&str; [$($value),*].len()] = [$($name),*];
    };
}

error_kinds! {
    USAGE = "usage";
    NEEDS_CONFIRMATION = "needs_confirmation";
    NO_ENVIRONMENT = "no_environment";
    NOT_CONFIGURED = "not_configured";
    NOT_FOUND = "not_found";
    REFUSED = "refused";
    HOST_KEY = "host_key";
    UNREACHABLE = "unreachable";
    DENIED = "denied";
    FAILED = "failed";
}

// The machine mode, whether a document went out, and the envelope's command and environment
// belong to the run (`crate::ctx`): two runs in one process (the GUI's jobs) never share them.

/// Turns the machine mode on (`--json`).
pub fn set_json(on: bool) {
    crate::ctx::current().json.store(on, Ordering::Relaxed);
}

/// Whether this run prints JSON documents.
pub fn json() -> bool {
    crate::ctx::current().json.load(Ordering::Relaxed)
}

/// Whether a document went to stdout already.
pub fn emitted() -> bool {
    crate::ctx::current().emitted.load(Ordering::Relaxed)
}

fn print_document(doc: &str) {
    crate::ctx::current().emitted.store(true, Ordering::Relaxed);
    crate::ctx::out_line(doc);
}

/// The subcommand path of this run (`"rollout status"`), for the envelope.
pub fn set_command(command: &str) {
    if let Ok(mut c) = crate::ctx::current().envelope.lock() {
        c.0 = Some(command.to_string());
    }
}

/// The subcommand path of this run, as [`set_command`] set it (M13: a live action's audit row).
pub fn command() -> Option<String> {
    context().0
}

/// The environment this run works on, for the envelope.
pub fn set_env(env: &str) {
    if let Ok(mut c) = crate::ctx::current().envelope.lock() {
        c.1 = Some(env.to_string());
    }
}

fn context() -> (Option<String>, Option<String>) {
    crate::ctx::current()
        .envelope
        .lock()
        .map(|c| c.clone())
        .unwrap_or((None, None))
}

/// A line for the person at the terminal: stdout, or stderr under `--json`. It goes through the
/// scrubber's secret rules first ([`azlin_proto::scrub::scrub_secrets`], ARCH27 RF10): the AzCtl
/// GUI keeps these lines in its jobs' logs, and a token, a password or a seed in a progress line
/// (a database URL, a provider's answer) must not reach them. A secret the operator must see
/// goes in the command's document, never in a progress line.
pub fn say_line(line: &str) {
    let line = azlin_proto::scrub::scrub_secrets(line);
    if json() {
        crate::ctx::err_line(&line);
    } else {
        crate::ctx::out_line(&line);
    }
}

#[derive(Serialize)]
struct Envelope<'a, T: Serialize> {
    contract: u32,
    command: Option<&'a str>,
    env: Option<&'a str>,
    at: azlin_proto::units::UnixSecs<azlin_proto::units::OperatorClock>,
    #[serde(flatten)]
    body: &'a T,
}

/// `body` inside the envelope, as one line of JSON.
pub fn envelope<T: Serialize>(
    body: &T,
    command: Option<&str>,
    env: Option<&str>,
    at: azlin_proto::units::UnixSecs<azlin_proto::units::OperatorClock>,
) -> serde_json::Result<String> {
    serde_json::to_string(&Envelope {
        contract: CONTRACT,
        command,
        env,
        at,
        body,
    })
}

/// `body` inside this run's envelope.
pub fn document<T: Serialize>(body: &T) -> anyhow::Result<String> {
    let (command, env) = context();
    Ok(envelope(
        body,
        command.as_deref(),
        env.as_deref(),
        azlin_proto::units::UnixSecs::new(azinit::util::now()),
    )?)
}

/// The command's result: its JSON document under `--json`, else the text `text` renders from it.
pub fn emit<T: Serialize>(body: &T, text: impl FnOnce(&T) -> String) -> anyhow::Result<()> {
    if json() {
        print_document(&document(body)?);
    } else {
        crate::ctx::out_str(&text(body));
    }
    Ok(())
}

/// One line of a JSON-lines stream (`logs --follow`, `verify --loop`); nothing in text mode.
pub fn line<T: Serialize>(body: &T) -> anyhow::Result<()> {
    if json() {
        print_document(&document(body)?);
    }
    Ok(())
}

/// The plain text of a command that has no document of its own: `{"text": ...}` under `--json`.
pub fn emit_text(text: &str) -> anyhow::Result<()> {
    emit(&json!({ "text": text }), |_| text.to_string())
}

// ---- errors ------------------------------------------------------------------------------------------

/// An error with a kind the GUI acts on (AZCTL-JSON.md, "Error kinds").
#[derive(Debug)]
pub struct CtlError {
    pub kind: &'static str,
    pub message: String,
}

impl std::fmt::Display for CtlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CtlError {}

/// An error of `kind`.
pub fn err(kind: &'static str, message: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(CtlError {
        kind,
        message: message.into(),
    })
}

/// What a question becomes under `--json`, where nobody answers: run the plan, then `--yes`.
pub fn needs_confirmation(question: &str) -> anyhow::Error {
    err(
        NEEDS_CONFIRMATION,
        format!(
            "{question} (azctl asks this; see the plan with --dry-run, then run it with --yes)"
        ),
    )
}

/// Who did not answer, or refused (an error document's `peer`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Peer {
    /// The control database: Turso, or the local environment's own.
    ControlDb,
    /// Another address: a server, a provider's API.
    Other,
}

/// What went wrong, typed: the error kind and, when the error names one, who did not answer or
/// refused, at which address (`127.0.0.1:8080`, `azlin-live.turso.io`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trouble {
    pub kind: &'static str,
    pub peer: Option<Peer>,
    pub address: Option<String>,
}

impl Trouble {
    fn of(kind: &'static str) -> Trouble {
        Trouble {
            kind,
            peer: None,
            address: None,
        }
    }
}

/// `host:port` of `url` (the port only when the URL names one).
fn address_of(url: &reqwest::Url) -> Option<String> {
    let host = url.host_str()?;
    Some(match url.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_string(),
    })
}

/// The URL a transport error quotes (`error sending request for url (http://...)`).
fn quoted_url(message: &str) -> Option<reqwest::Url> {
    let rest = &message[message.find("url (")? + 5..];
    reqwest::Url::parse(&rest[..rest.find(')')?]).ok()
}

/// Whether `url` is the control database's: Turso's, or its pipeline (the local one's).
fn control_db_url(url: &reqwest::Url) -> bool {
    url.host_str().is_some_and(|h| h.ends_with(".turso.io"))
        || url.path().starts_with("/v2/pipeline")
}

/// What the control database's own error says: nobody answers, the credentials are refused, or the
/// database answered with an error of its own (`failed`).
fn control_db_trouble(h: &azlin_proto::hrana::HranaError) -> Trouble {
    use azlin_proto::hrana::HranaError;
    let kind = match h {
        HranaError::Transport(_) => UNREACHABLE,
        h if h.refused_credentials() => DENIED,
        _ => return Trouble::of(FAILED),
    };
    let address = match h {
        HranaError::Transport(m) => quoted_url(m).as_ref().and_then(address_of),
        _ => None,
    };
    Trouble {
        kind,
        peer: Some(Peer::ControlDb),
        address,
    }
}

/// The one mapping from errors to what the GUI says of them: a typed [`CtlError`] anywhere in
/// the chain, else what its cause says (Turso or a server not answering, credentials refused)
/// with who and where, else `failed`.
pub fn classify(e: &anyhow::Error) -> Trouble {
    use azlin_proto::hrana::HranaError;
    for cause in e.chain() {
        if let Some(c) = cause.downcast_ref::<CtlError>() {
            return Trouble::of(c.kind);
        }
        // M51: a database of another schema, refused before anything was read or written
        if cause.downcast_ref::<super::schema::Mismatch>().is_some() {
            return Trouble {
                kind: REFUSED,
                peer: Some(Peer::ControlDb),
                address: None,
            };
        }
        // M51: a trial or live control database without tables
        if cause.downcast_ref::<super::schema::NotSetUp>().is_some() {
            return Trouble {
                kind: NOT_CONFIGURED,
                peer: Some(Peer::ControlDb),
                address: None,
            };
        }
        if let Some(h) = cause.downcast_ref::<HranaError>() {
            return control_db_trouble(h);
        }
        // a typed read keeps the database's error inside its own error and shows it only through its
        // text (`q::Error::Db` has no `source`): without this a control plane nobody answers on read
        // as `failed`, not `unreachable`
        if let Some(azlin_proto::q::Error::Db(h)) = cause.downcast_ref::<azlin_proto::q::Error>() {
            return control_db_trouble(h);
        }
        if let Some(r) = cause.downcast_ref::<reqwest::Error>() {
            let kind = if r.is_connect() || r.is_timeout() {
                UNREACHABLE
            } else if matches!(r.status().map(|s| s.as_u16()), Some(401 | 403)) {
                DENIED
            } else {
                continue;
            };
            let peer = r.url().map(|u| {
                if control_db_url(u) {
                    Peer::ControlDb
                } else {
                    Peer::Other
                }
            });
            return Trouble {
                kind,
                peer,
                address: r.url().and_then(address_of),
            };
        }
        if let Some(io) = cause.downcast_ref::<std::io::Error>() {
            use std::io::ErrorKind;
            if matches!(
                io.kind(),
                ErrorKind::ConnectionRefused
                    | ErrorKind::ConnectionReset
                    | ErrorKind::ConnectionAborted
                    | ErrorKind::TimedOut
                    | ErrorKind::NotConnected
            ) {
                return Trouble::of(UNREACHABLE);
            }
        }
    }
    Trouble::of(FAILED)
}

/// The kind of `e` ([`classify`]).
pub fn kind_of(e: &anyhow::Error) -> &'static str {
    classify(e).kind
}

/// The body of an error document.
#[derive(Debug, Serialize)]
pub struct ErrorBody {
    pub error: ErrorFields,
}

#[derive(Debug, Serialize)]
pub struct ErrorFields {
    pub kind: &'static str,
    pub message: String,
    /// What the run had changed before it stopped ([`HalfDone`]); absent when nothing changed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub completed: Vec<String>,
    /// The command that finishes (or undoes) a run that stopped halfway.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    /// Who did not answer or refused ([`classify`]); absent when the error names nobody.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peer: Option<Peer>,
    /// Its address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
}

/// `e` as an error document's body. Its text goes through the scrubber's secret rules
/// ([`azlin_proto::scrub::scrub_secrets`], ARCH27 RF10): an error may quote a database URL with
/// its token, a provider's answer or a config line, and the document reaches the AzCtl GUI and
/// its logs.
pub fn error_body(e: &anyhow::Error) -> ErrorBody {
    use azlin_proto::scrub::scrub_secrets;
    let half = e.downcast_ref::<HalfDone>();
    let t = classify(e);
    ErrorBody {
        error: ErrorFields {
            kind: t.kind,
            message: scrub_secrets(&format!("{e:#}")),
            completed: half
                .map(|h| h.completed.iter().map(|c| scrub_secrets(c)).collect())
                .unwrap_or_default(),
            next: half.and_then(|h| h.next.as_deref().map(scrub_secrets)),
            peer: t.peer,
            address: t.address,
        },
    }
}

// ---- a loop that never gives up at the first failure --------------------------------------------------

/// Failures in a row after which a loop (`logs --follow`, `watch --interval`, `verify --loop`)
/// ends with its error.
pub const LOOP_GIVE_UP: u32 = 30;

/// The wait before the next round of a loop after `failures` failures in a row (2 s doubling, at
/// most a minute); `None` once [`LOOP_GIVE_UP`] is reached.
pub fn loop_wait(failures: u32) -> Option<std::time::Duration> {
    use std::time::Duration;
    if failures >= LOOP_GIVE_UP {
        return None;
    }
    let b = azlin_proto::retry::Backoff::doubling(
        Duration::from_secs(2),
        Duration::from_secs(60),
        u32::MAX,
    );
    Some(b.after_failures(failures.saturating_sub(1)))
}

/// A loop's failed round: said, a `gap` line under `--json` (the GUI's follow shows it), and
/// the wait before the next round; the error itself once the loop gives up.
pub fn loop_failed(
    what: &str,
    failures: u32,
    e: anyhow::Error,
) -> anyhow::Result<std::time::Duration> {
    let Some(wait) = loop_wait(failures) else {
        return Err(e.context(format!("{what}: {failures} rounds in a row failed")));
    };
    let message = azlin_proto::scrub::scrub_secrets(&format!("{e:#}"));
    say_line(&format!(
        "{what}: {message}; trying again in {} s",
        wait.as_secs()
    ));
    line(&json!({"type": "gap", "message": message, "retry_in_secs": wait.as_secs()}))?;
    Ok(wait)
}

// ---- a run that stops halfway -------------------------------------------------------------------------

/// What a run had changed when it stopped, in order, and the command that finishes it from there:
/// the context of its error, so the cause still decides the kind ([`kind_of`]) and the error
/// document lists both (`completed`, `next`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HalfDone {
    pub completed: Vec<String>,
    pub next: Option<String>,
}

impl std::fmt::Display for HalfDone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "stopped halfway; done before the failure: {}",
            self.completed.join("; ")
        )?;
        if let Some(n) = &self.next {
            write!(f, "; to finish: {n}")?;
        }
        Ok(())
    }
}

/// The record a long run keeps of what it changed ([`HalfDone`] on its error): a step goes in once
/// it is done, never before.
#[derive(Debug, Default)]
pub struct Progress {
    done: HalfDone,
}

impl Progress {
    pub fn new() -> Progress {
        Progress::default()
    }

    /// `step` changed something.
    pub fn did(&mut self, step: impl Into<String>) {
        self.done.completed.push(step.into());
    }

    /// `step` may have been done: it was sent and nothing says whether it took effect (the create
    /// of a billed virtual server that timed out). It is listed with the steps, in words that say
    /// so, so a run that stops reports it instead of leaving it out (REVIEW28 C2-10).
    pub fn maybe(&mut self, step: impl Into<String>) {
        self.done
            .completed
            .push(format!("MAY HAVE BEEN DONE: {}", step.into()));
    }

    /// The command that finishes the run from where it is now.
    pub fn next(&mut self, command: impl Into<String>) {
        self.done.next = Some(command.into());
    }

    /// The steps done so far (the tests read them; `fail` reads the field itself).
    #[cfg(test)]
    pub fn completed(&self) -> &[String] {
        &self.done.completed
    }

    /// `e` as the run's error: unchanged while nothing changed, else with what was done.
    pub fn fail(&self, e: anyhow::Error) -> anyhow::Error {
        if self.done.completed.is_empty() {
            return e;
        }
        e.context(self.done.clone())
    }

    /// `r`, its error through [`Progress::fail`].
    pub fn check<T>(&self, r: anyhow::Result<T>) -> anyhow::Result<T> {
        r.map_err(|e| self.fail(e))
    }
}

/// Prints `e` as this run's error document (stdout: the GUI reads one document either way).
pub fn print_error(e: &anyhow::Error) {
    match document(&error_body(e)) {
        Ok(doc) => print_document(&doc),
        Err(_) => print_document(&format!(
            "{{\"contract\":{CONTRACT},\"command\":null,\"env\":null,\"at\":0,\"error\":{{\"kind\":\"failed\",\"message\":\"the error could not be serialized\"}}}}"
        )),
    }
}

// ---- the action document --------------------------------------------------------------------------

/// What a paid or destructive command answers: its plan under `--dry-run` (nothing changed), its
/// outcome after `--yes` (AZCTL-JSON.md, "The action document").
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Action {
    pub action: String,
    pub dry_run: bool,
    pub summary: String,
    pub steps: Vec<String>,
    pub warnings: Vec<String>,
    pub costs_money: bool,
    /// Whether the action destroys something. Private (X-DELTA-OPS-CMD-32, ARCH29 C5a): the flag
    /// is set by [`Action::destructive`] and [`Action::destroying`] and nowhere else, so a
    /// destructive action always names what it destroys; read it with [`Action::is_destructive`].
    destructive: bool,
    /// What a destructive action acts on, as the confirm shows it (X-AR4-25); absent from the
    /// document of any other. Private like `destructive` (X-DELTA-STRUCT-KIT-13): the constructor
    /// guarantees that a destructive action has targets, and a public field let one be emptied
    /// after it was built (`a.targets = vec![]`, `.clear()`, `.retain(..)`), the state the
    /// constructor forbids; read it with [`Action::targets`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    targets: Vec<Target>,
    /// The command ran but not whole (a partial delete, a test message no channel took): the run
    /// exits 1, and the document says so; absent from the document of any other (RF34).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub degraded: bool,
    pub done: bool,
    pub details: Value,
    pub result: Value,
}

impl Action {
    /// The plan (`dry_run`) or the run of `action`, nothing done yet.
    pub fn new(action: &str, dry_run: bool, summary: impl Into<String>) -> Action {
        Action {
            action: action.to_string(),
            dry_run,
            summary: summary.into(),
            steps: Vec::new(),
            warnings: Vec::new(),
            costs_money: false,
            destructive: false,
            targets: Vec::new(),
            degraded: false,
            done: false,
            details: json!({}),
            result: Value::Null,
        }
    }

    /// This action marked as finished but not whole (REVIEW28 C6-6; ARCH28 RF34): the document says
    /// `degraded`, the text ends "done in part" and the run exits 1 ([`degraded`]). The warnings
    /// say what is missing.
    #[must_use]
    pub fn degraded(mut self) -> Action {
        self.degraded = true;
        crate::ctx::current()
            .degraded
            .store(true, Ordering::Relaxed);
        self
    }

    /// Whether the action destroys something (the field is private; [`Action::destructive`] and
    /// [`Action::destroying`] set it, each with the targets the confirm shows).
    #[must_use]
    pub fn is_destructive(&self) -> bool {
        self.destructive
    }

    /// What the action acts on, as the confirm shows it: at least one for a destructive action
    /// ([`Action::destructive`]), none for any other.
    #[must_use]
    pub fn targets(&self) -> &[Target] {
        &self.targets
    }

    /// The plan (`dry_run`) or the run of a destructive `action`: it names what it acts on. The
    /// only way to make an action `destructive` (the field is private to this module), and
    /// `targets` cannot be empty.
    pub fn destructive(
        action: &str,
        dry_run: bool,
        summary: impl Into<String>,
        targets: Targets,
    ) -> Action {
        let mut a = Action::new(action, dry_run, summary);
        a.destructive = true;
        a.targets = targets.into_vec();
        a
    }

    /// [`Action::destructive`] when the command found something to destroy, a plain action when
    /// it found none (a load-balancer sync that deletes no record, a firewall turned on).
    pub fn destroying(
        action: &str,
        dry_run: bool,
        summary: impl Into<String>,
        targets: Option<Targets>,
    ) -> Action {
        match targets {
            Some(t) => Action::destructive(action, dry_run, summary, t),
            None => Action::new(action, dry_run, summary),
        }
    }

    /// The run completed with `result`; a plan stays a plan (no result, not done).
    pub fn finish(&mut self, result: Value) {
        if self.dry_run {
            self.done = false;
            self.result = Value::Null;
        } else {
            self.done = true;
            self.result = result;
        }
    }

    /// The text a person reads: the summary, the numbered steps, the warnings, and for a plan
    /// that nothing changed.
    pub fn text(&self) -> String {
        let mut out = format!("{}\n", self.summary);
        for (i, s) in self.steps.iter().enumerate() {
            out.push_str(&format!("  {}. {s}\n", i + 1));
        }
        for w in &self.warnings {
            out.push_str(&format!("  warning: {w}\n"));
        }
        if self.costs_money {
            out.push_str("  this costs money\n");
        }
        if self.dry_run {
            out.push_str("(dry run: nothing was changed; run it with --yes)\n");
        } else if self.done {
            out.push_str("done\n");
        }
        out
    }
}

/// The text of an action: its plan, or what `line` makes of the run followed by the warnings it
/// raised - a warning that exists only in `--json` is one nobody at a terminal reads (REVIEW28
/// C6-6: a partial delete printed "done").
pub fn run_text(a: &Action, line: impl FnOnce(&Action) -> String) -> String {
    if a.dry_run {
        return a.text();
    }
    let mut text = line(a);
    if a.warnings.is_empty() {
        return text;
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    for w in &a.warnings {
        text.push_str(&format!("  warning: {w}\n"));
    }
    text
}

/// The line a run ends with when its command says nothing more: the summary and `done`, or - for
/// a run that finished but not whole - `done in part`, so the word never claims more than the
/// command knew. The only place `done` is written for an action.
pub fn done_line(a: &Action) -> String {
    if a.degraded {
        format!("{}: done in part - see the warnings\n", a.summary)
    } else {
        format!("{}: done\n", a.summary)
    }
}

/// Whether a command of this run finished but not whole ([`Action::degraded`]).
pub fn degraded() -> bool {
    crate::ctx::current().degraded.load(Ordering::Relaxed)
}

/// The exit code of a run whose command returned `code`: a run that finished but not whole exits
/// 1 where it would have exited 0 ([`Action::degraded`]).
pub fn exit_for(code: i32) -> i32 {
    if code == 0 && degraded() {
        1
    } else {
        code
    }
}

#[cfg(test)]
#[path = "out_tests.rs"]
mod tests;

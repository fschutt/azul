//! The real seam of the databases screen: SQL relay operations through `azproxy::cli::run` in this
//! process, mirroring [`crate::ws_pages_real`] and [`crate::ws_connect_real`].
//!
//! Secrets passed to [`AzproxyDatabases::set_secret`] travel strictly through an in-memory `Input`
//! backed by `Zeroizing<Vec<u8>>` inside [`AzproxyConnect::run`] — never in argv, never in the
//! environment, and redacted from stderr messages. No call here signs anything, so none needs the owner key.
//! Every call blocks; only a job runs it.
//!
//! The relay of a website runs on its servers: each call finds them (`azproxy site list`) and names one after the other.

use azproxy::outcome::{Answer, Cause, Left, Net, Reason, Sent};
use azworkspace_core::{
    databases::{read_address, valid_alias, valid_secret_name, valid_site_host},
    databases_backend::{
        AuditFormat, AuditSummary, AuditVerify, BindPlan, DatabasesBackend, DatabasesError, DbDelivery, DbHealth, SiteKinds, SiteNeed, SiteUse, StatementRow,
    },
    stalwart_plan::Secret,
    words::Words,
};
use serde_json::Value;

use crate::ws_connect_real::{AzproxyConnect, Ran};

/// The exit status `azproxy` returns when no server could be reached (sysexits `EX_TEMPFAIL`).
const TRY_LATER: i32 = 75;

/// Conservative cap for database URL validation inside direct backend calls.
const MAX_URL_BYTES: usize = 2048;

/// The most SQL statements read from one JSON response.
const MAX_STATEMENTS: usize = 1000;

/// The most audit entries read from one JSON response.
const MAX_AUDIT_ENTRIES: usize = 1000;

/// The most characters kept from a free-text message field in JSON output.
const MAX_TEXT_CHARS: usize = 300;

/// `azproxy` in this process, for the SQL relay of databases.
pub(crate) struct AzproxyDatabases {
    azproxy: AzproxyConnect,
}

/// What each server answered to a call, by its name.
type Answers = Vec<(String, Answer<Value>)>;

/// What came back from the servers of a website.
struct Told {
    answers: Answers,
    /// Who said nothing when it was asked for the website ([`Found::silent`]), and was told nothing.
    silent: Vec<String>,
}

impl AzproxyDatabases {
    /// Creates the backend using `azproxy`'s home, ssh folder, and owner keyring.
    pub(crate) fn new(azproxy: AzproxyConnect) -> AzproxyDatabases {
        AzproxyDatabases { azproxy }
    }

    fn keychain(&self) -> Result<azproxy::keychain::Keychain, DatabasesError> {
        self.azproxy.keychain().map_err(DatabasesError::Refused)
    }

    /// The networks, and the servers that are in none, as `azproxy site list` takes them.
    fn places(&self) -> Result<Vec<(&'static str, String)>, DatabasesError> {
        let home = self.azproxy.home().ok_or_else(|| DatabasesError::Failed("azproxy has no home folder".to_string()))?;
        let networks = home.network_names();
        let listed: Vec<String> = networks.iter().filter_map(|name| home.network(name).ok()).flat_map(|network| network.members).collect();
        let alone = home.names().into_iter().filter(|name| !listed.contains(name)).map(|name| ("--proxy", name));
        Ok(networks.into_iter().map(|name| ("--network", name)).chain(alone).collect())
    }

    /// The sites of one of the [`AzproxyDatabases::places`], in JSON.
    fn sites_of(&self, flag: &str, name: &str) -> Result<Ran, DatabasesError> {
        Ok(self.azproxy.run(self.keychain()?, &["site", "list", flag, name, "--json"].map(str::to_string), None))
    }

    /// The servers of the website `host`: a relay belongs to a server, so every command says which one it is for. A server of the
    /// website's network that does not answer is one of them: it misses the change, and is named.
    fn servers_of(&self, host: &str, reach: Reach) -> Result<Found, DatabasesError> {
        let mut found = Found::default();
        for (flag, name) in self.places()? {
            found.add(&name, serving(&self.sites_of(flag, &name)?.out, host, &name));
            match reach {
                Reach::Look if !found.servers.is_empty() => break,
                Reach::Look | Reach::Change | Reach::TakeBack => {}
            }
        }
        found.or_nobody(host)
    }

    /// Runs the relay command `args` on the servers of `host`, one after the other. `value` goes to its standard input.
    fn on_each(&self, host: &str, reach: Reach, args: &[String], value: Option<&Secret>) -> Result<Told, DatabasesError> {
        let found = self.servers_of(host, reach)?;
        let mut answers = Vec::new();
        for server in found.servers {
            let ran = self.azproxy.run(self.keychain()?, &on_server(args, &server), value);
            answers.push((server, answer_of(&ran)));
        }
        Ok(match reach {
            Reach::Look | Reach::Change => Told { answers, silent: found.silent },
            Reach::TakeBack => {
                let silent = |name: String| (name, Answer::NoAnswer { sent: Sent::No, reason: Reason::new(Cause::Net(Net::Unreachable), "it did not say which websites it has") });
                answers.extend(found.silent.into_iter().map(silent));
                Told { answers, silent: Vec::new() }
            }
        })
    }
}

/// Which servers of a website a command is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reach {
    /// The servers of the first network that has the website: each of them can tell.
    Look,
    /// The servers of every network that has it. A network that says nothing may have nothing to do with the website: it stops no change, and
    /// is named beside it.
    Change,
    /// The same, and a network that says nothing missed it: it may still have what is taken back.
    TakeBack,
}

/// What the networks and the single servers said about a website.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Found {
    /// The servers that have it, and the silent ones beside them.
    pub(crate) servers: Vec<String>,
    /// The networks and the single servers of which nobody knows whether they have it.
    pub(crate) silent: Vec<String>,
}

impl Found {
    /// The answer of the network or the server `name` ([`serving`]).
    pub(crate) fn add(&mut self, name: &str, answer: Option<Vec<String>>) {
        match answer {
            // a server can be in two networks: it is told once
            Some(servers) => {
                for server in servers {
                    if !self.servers.contains(&server) {
                        self.servers.push(server);
                    }
                }
            }
            None => self.silent.push(name.to_string()),
        }
    }

    /// The servers, or why there is none to tell. Nothing is said of the website while a server that may have it does not answer.
    pub(crate) fn or_nobody(self, host: &str) -> Result<Found, DatabasesError> {
        if !self.servers.is_empty() {
            return Ok(self);
        }
        Err(if self.silent.is_empty() { DatabasesError::Refused(Words::new("azworkspace-databases-no-server").arg("host", host)) } else { DatabasesError::Unreachable })
    }
}

/// `args` for one server, with an answer in JSON.
pub(crate) fn on_server(args: &[String], server: &str) -> Vec<String> {
    let mut words = args.to_vec();
    if !words.iter().any(|word| word == "--json" || word == "--export") {
        words.push("--json".to_string());
    }
    words.extend(["--proxy".to_string(), server.to_string()]);
    words
}

/// The servers that serve `host` in the JSON of `azproxy site list`, with the ones that did not answer when another one has it. `None`:
/// nobody answered. The list of one server has its `sites` only; `name` is its name.
pub(crate) fn serving(json: &[u8], host: &str, name: &str) -> Option<Vec<String>> {
    let value = serde_json::from_slice::<Value>(json).ok()?;
    let has = |list: &Value| list.get("sites").and_then(Value::as_array).is_some_and(|sites| sites.iter().any(|site| site.get("host").and_then(Value::as_str) == Some(host)));
    let Some(proxies) = value.get("proxies").and_then(Value::as_array).filter(|proxies| !proxies.is_empty()) else {
        value.get("sites")?;
        return Some(if has(&value) { vec![name.to_string()] } else { Vec::new() });
    };
    let answers = |proxy: &Value| proxy.get("reachable").and_then(Value::as_bool) == Some(true);
    if !proxies.iter().any(has) {
        return proxies.iter().all(answers).then(Vec::new);
    }
    Some(proxies.iter().filter(|proxy| has(proxy) || !answers(proxy)).filter_map(|proxy| proxy.get("name")?.as_str().map(str::to_string)).collect())
}

/// What the servers in the JSON of `azproxy site list` say of their websites and the databases of them, one entry for each server that has a
/// website, and how many servers said nothing.
pub(crate) fn uses_in(json: &[u8]) -> (Vec<SiteUse>, usize) {
    let Ok(value) = serde_json::from_slice::<Value>(json) else { return (Vec::new(), 1) };
    // the list of one server has its `sites` only
    let proxies = value.get("proxies").and_then(Value::as_array).filter(|proxies| !proxies.is_empty());
    let lists = proxies.map_or_else(|| vec![&value], |proxies| proxies.iter().collect());
    let silent = lists.iter().filter(|list| list.get("sites").and_then(Value::as_array).is_none() || list.get("reachable").and_then(Value::as_bool) == Some(false)).count();
    let sites = lists.into_iter().filter_map(|list| list.get("sites").and_then(Value::as_array)).flatten();
    let uses = sites.filter_map(|site| {
        let words: Option<Vec<&str>> = site.pointer("/services/databases").and_then(Value::as_array).map(|words| words.iter().filter_map(Value::as_str).collect());
        let need = SiteNeed::of_word(site.pointer("/services/database").and_then(Value::as_str));
        Some(SiteUse { host: site.get("host")?.as_str()?.to_ascii_lowercase(), need, kinds: SiteKinds::of_words(words.as_deref()) })
    });
    (uses.collect(), silent)
}

/// One entry for each website: what suits all its servers. While a server is silent, nobody knows whether it has a version that writes.
pub(crate) fn together(uses: Vec<SiteUse>, silent: usize) -> Vec<SiteUse> {
    let least = if silent > 0 { SiteNeed::NotSaid } else { SiteNeed::Reads };
    let mut all: Vec<SiteUse> = Vec::new();
    for site in uses {
        match all.iter_mut().find(|have| have.host == site.host) {
            Some(have) => {
                have.need = have.need.max(site.need);
                have.kinds = have.kinds.clone().and(site.kinds);
            }
            None => all.push(SiteUse { need: site.need.max(least), ..site }),
        }
    }
    all
}

/// The answer of the one server a command was for. A command that ended before it asked the server has no row for it.
pub(crate) fn answer_of(ran: &Ran) -> Answer<Value> {
    ran.said().into_iter().next().map_or_else(|| Answer::NotAsked(Reason::new(Cause::Unlisted("command-ended".to_string()), ran.why.clone())), |(_, answer)| answer)
}

/// What is wrong with the answer of one server; `None` when it did all of it.
fn error_of(server: &str, answer: &Answer<Value>) -> Option<DatabasesError> {
    let unsure = || Some(DatabasesError::Refused(Words::new("azworkspace-databases-unsure").arg("servers", server)));
    match answer {
        Answer::Done(_) => None,
        Answer::Partly { left, .. } if left.iter().any(|part| matches!(part, Left::Open(_))) => unsure(),
        Answer::Partly { left, .. } => Some(DatabasesError::Failed(texts_of(left))),
        Answer::NoAnswer { sent: Sent::No, .. } => Some(DatabasesError::Unreachable),
        Answer::NoAnswer { sent: Sent::Maybe, .. } | Answer::NotKnown(_) => unsure(),
        Answer::Refused(reason) | Answer::Failed(reason) | Answer::NotAsked(reason) => Some(DatabasesError::Failed(reason.text.clone())),
    }
}

fn texts_of(left: &[Left]) -> String {
    left.iter().map(|part| part.reason().text.as_str()).collect::<Vec<_>>().join("; ")
}

/// Whether nobody knows if the server has the change.
fn is_unsure(answer: &Answer<Value>) -> bool {
    match answer {
        Answer::Partly { left, .. } => left.iter().any(|part| matches!(part, Left::Open(_))),
        Answer::NoAnswer { sent: Sent::Maybe, .. } | Answer::NotKnown(_) => true,
        Answer::Done(_) | Answer::NoAnswer { sent: Sent::No, .. } | Answer::Refused(_) | Answer::Failed(_) | Answer::NotAsked(_) => false,
    }
}

/// The servers that did what they were asked and may have the password still, with the names of the secrets that are there.
fn may_have_password(answers: &Answers) -> Option<DatabasesError> {
    let mut servers: Vec<&str> = Vec::new();
    let mut secrets: Vec<&str> = Vec::new();
    for (server, answer) in answers {
        let Answer::Partly { did, left } = answer else { continue };
        if left.iter().any(|part| part.reason().why == Cause::SecretsStay) {
            servers.push(server);
            secrets.extend(did["secrets"].as_array().into_iter().flatten().filter_map(Value::as_str));
        }
    }
    secrets.sort_unstable();
    secrets.dedup();
    (!servers.is_empty()).then(|| DatabasesError::Refused(Words::new("azworkspace-databases-password-may-stay").arg("servers", servers.join(", ")).arg("secrets", secrets.join(", "))))
}

/// Whether every server took a change. The ones that did not are named, and so are the ones of which nobody knows it.
pub(crate) fn all_of(answers: Answers) -> Result<(), DatabasesError> {
    // First: a second try does not say it again.
    if let Some(stays) = may_have_password(&answers) {
        return Err(stays);
    }
    let count = answers.len();
    let not_done: Vec<(String, Answer<Value>)> = answers.into_iter().filter(|(server, answer)| error_of(server, answer).is_some()).collect();
    let Some((first, why)) = not_done.first() else { return Ok(()) };
    let names = || not_done.iter().map(|(server, _)| server.as_str()).collect::<Vec<_>>().join(", ");
    if not_done.iter().any(|(_, answer)| is_unsure(answer)) {
        return Err(DatabasesError::Refused(Words::new("azworkspace-databases-unsure").arg("servers", names())));
    }
    match error_of(first, why) {
        Some(error) if not_done.len() == count => Err(error),
        Some(_) | None => Err(DatabasesError::Refused(Words::new("azworkspace-databases-missed").arg("servers", names()))),
    }
}

/// The answer of the first server that gave one: the same for every server (the statements), or the log of that server.
pub(crate) fn first_of(answers: Answers) -> Result<Value, DatabasesError> {
    let mut why = DatabasesError::Unreachable;
    for (server, answer) in answers {
        let error = error_of(&server, &answer);
        match (answer, error) {
            // A log that somebody changed is shown, with the place where.
            (Answer::Done(value) | Answer::Partly { did: value, .. }, _) => return Ok(value),
            (_, error) => why = error.unwrap_or(why),
        }
    }
    Err(why)
}

/// The health of a database that every server of the website has to reach: the first server that does not reach it says why. What does not run
/// with a database that answers stands in the note.
pub(crate) fn worst_of(host: &str, alias: &str, answers: Answers) -> Result<DbHealth, DatabasesError> {
    let several = answers.len() > 1;
    let mut good: Option<DbHealth> = None;
    for (server, answer) in answers {
        let named = |message: String| if several { format!("{server}: {message}") } else { message };
        let bad = |message: String| DbHealth { host: host.to_string(), alias: alias.to_string(), ok: false, engine: None, latency_ms: None, note: None, message: Some(named(message)) };
        let error = error_of(&server, &answer);
        let (value, more) = match (answer, error) {
            (Answer::Done(value), _) => (value, None),
            (Answer::Partly { did, left }, _) => (did, Some(named(texts_of(&left)))),
            (_, Some(error)) if !several => return Err(error),
            (_, error) => return Ok(bad(error.map_or_else(String::new, |error| error.to_string()))),
        };
        let mut health: DbHealth = serde_json::from_value(value).map_err(|error| DatabasesError::Failed(format!("relay check: {error}")))?;
        cap_text(&mut health.message);
        if !health.ok {
            return Ok(bad(health.message.unwrap_or_default()));
        }
        let shown = good.get_or_insert(health);
        if let Some(more) = more {
            shown.note = Some(shown.note.take().map_or(more.clone(), |note| format!("{note}; {more}")));
        }
        cap_text(&mut shown.note);
    }
    good.ok_or(DatabasesError::Unreachable)
}

fn cap_text(text: &mut Option<String>) {
    if let Some(value) = text {
        if value.chars().count() > MAX_TEXT_CHARS {
            *value = value.chars().take(MAX_TEXT_CHARS).collect();
        }
    }
}

/// Why a command of azproxy ended that asks no server by itself, or has no row for one.
pub(crate) fn map_error(ran: &Ran) -> DatabasesError {
    if ran.status == TRY_LATER {
        return DatabasesError::Unreachable;
    }
    DatabasesError::Failed(ran.why.clone())
}

/// Which servers took a binding. When none did, why: not known before not reached.
pub(crate) fn delivery_of(answers: Answers) -> Result<DbDelivery, DatabasesError> {
    let mut delivery = DbDelivery::default();
    // First, as in [`all_of`]: the ones that are done do not make up for a password that may be left.
    if let Some(stays) = may_have_password(&answers) {
        return Err(stays);
    }
    let nobody = all_of(answers.clone());
    for (server, answer) in answers {
        match error_of(&server, &answer) {
            None => delivery.done.push(server),
            Some(_) => delivery.missed.push(server),
        }
    }
    if delivery.done.is_empty() {
        return Err(nobody.err().unwrap_or(DatabasesError::Unreachable));
    }
    Ok(delivery)
}

/// The same, with the ones that said nothing.
fn delivered(told: Told) -> Result<DbDelivery, DatabasesError> {
    let delivery = delivery_of(told.answers)?;
    Ok(DbDelivery { silent: told.silent, ..delivery })
}

/// Parses `azproxy relay statements --site HOST --json` (accepts `{"statements":[...]}` or `[...]`).
pub(crate) fn parse_statements(value: Value) -> Result<Vec<StatementRow>, DatabasesError> {
    let list = match value {
        Value::Array(items) => items,
        Value::Object(mut map) => match map.remove("statements") {
            Some(Value::Array(items)) => items,
            _ => return Err(DatabasesError::Failed("relay statements: missing statements array".to_string())),
        },
        _ => return Err(DatabasesError::Failed("relay statements: expected object or array".to_string())),
    };
    let mut rows = Vec::with_capacity(list.len().min(MAX_STATEMENTS));
    for item in list.into_iter().take(MAX_STATEMENTS) {
        let row: StatementRow = serde_json::from_value(item).map_err(|error| DatabasesError::Failed(format!("relay statement row: {error}")))?;
        rows.push(row);
    }
    Ok(rows)
}

/// Parses `azproxy relay audit --site HOST --limit N --json`.
pub(crate) fn parse_audit(value: Value) -> Result<AuditSummary, DatabasesError> {
    let mut summary: AuditSummary = serde_json::from_value(value).map_err(|error| DatabasesError::Failed(format!("relay audit: {error}")))?;
    summary.entries.truncate(MAX_AUDIT_ENTRIES);
    Ok(summary)
}

/// Parses `azproxy relay audit --site HOST --verify --json`.
pub(crate) fn parse_audit_verify(value: Value) -> Result<AuditVerify, DatabasesError> {
    let mut verify: AuditVerify = serde_json::from_value(value).map_err(|error| DatabasesError::Failed(format!("relay audit verify: {error}")))?;
    cap_text(&mut verify.message);
    Ok(verify)
}

impl DatabasesBackend for AzproxyDatabases {
    fn is_sample(&self) -> bool {
        false
    }

    fn uses(&self) -> Result<Vec<SiteUse>, DatabasesError> {
        // every network is asked: a binding goes to each that has the website, and one of them can have a version that writes
        let (mut uses, mut silent) = (Vec::new(), 0);
        for (flag, name) in self.places()? {
            let (said, nothing) = uses_in(&self.sites_of(flag, &name)?.out);
            uses.extend(said);
            silent += nothing;
        }
        if uses.is_empty() && silent > 0 {
            return Err(DatabasesError::Unreachable);
        }
        Ok(together(uses, silent))
    }

    fn bind(&self, plan: &BindPlan) -> Result<DbDelivery, DatabasesError> {
        if !valid_site_host(&plan.host) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-bind-host-invalid")));
        }
        if !valid_alias(&plan.alias) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-alias-invalid")));
        }
        if let Some(name) = &plan.secret_name {
            if !valid_secret_name(name) {
                return Err(DatabasesError::Refused(Words::new("azworkspace-databases-secret-name-invalid")));
            }
        }
        read_address(&plan.url, MAX_URL_BYTES).map_err(DatabasesError::Refused)?;
        delivered(self.on_each(&plan.host, Reach::Change, &plan.args(), None)?)
    }

    fn unbind(&self, host: &str) -> Result<DbDelivery, DatabasesError> {
        if !valid_site_host(host) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-bind-host-invalid")));
        }
        delivered(self.on_each(host, Reach::TakeBack, &BindPlan::unbind_args(host), None)?)
    }

    fn set_secret(&self, host: &str, name: &str, value: &Secret) -> Result<DbDelivery, DatabasesError> {
        if !valid_site_host(host) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-bind-host-invalid")));
        }
        if !valid_secret_name(name) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-secret-name-invalid")));
        }
        // `value` is passed strictly via in-memory stdin (`Zeroizing<Vec<u8>>`), never argv or env.
        delivered(self.on_each(host, Reach::Change, &BindPlan::set_secret_args(host, name), Some(value))?)
    }

    fn check(&self, host: &str, alias: &str) -> Result<DbHealth, DatabasesError> {
        if !valid_site_host(host) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-bind-host-invalid")));
        }
        if !valid_alias(alias) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-alias-invalid")));
        }
        worst_of(host, alias, self.on_each(host, Reach::Look, &BindPlan::check_args(host, alias), None)?.answers)
    }

    fn statements(&self, host: &str) -> Result<Vec<StatementRow>, DatabasesError> {
        if !valid_site_host(host) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-bind-host-invalid")));
        }
        parse_statements(first_of(self.on_each(host, Reach::Look, &BindPlan::statements_args(host), None)?.answers)?)
    }

    fn approve_statement(&self, host: &str, id: &str) -> Result<(), DatabasesError> {
        if !valid_site_host(host) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-bind-host-invalid")));
        }
        all_of(self.on_each(host, Reach::Change, &BindPlan::approve_args(host, id), None)?.answers)
    }

    fn disable_statement(&self, host: &str, id: &str) -> Result<(), DatabasesError> {
        if !valid_site_host(host) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-bind-host-invalid")));
        }
        // a server that says nothing may still run the statement: it is named
        all_of(self.on_each(host, Reach::TakeBack, &BindPlan::disable_args(host, id), None)?.answers)
    }

    fn audit_read(&self, host: &str, limit: usize) -> Result<AuditSummary, DatabasesError> {
        if !valid_site_host(host) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-bind-host-invalid")));
        }
        let capped = limit.min(MAX_AUDIT_ENTRIES);
        parse_audit(first_of(self.on_each(host, Reach::Look, &BindPlan::audit_args(host, capped), None)?.answers)?)
    }

    fn audit_verify(&self, host: &str) -> Result<AuditVerify, DatabasesError> {
        if !valid_site_host(host) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-bind-host-invalid")));
        }
        // every server has a log of its own: one that is broken is the answer
        let mut intact = None;
        for (server, answer) in self.on_each(host, Reach::Look, &BindPlan::audit_verify_args(host), None)?.answers {
            let error = error_of(&server, &answer);
            match (answer, error) {
                (Answer::Partly { did, .. }, _) => return parse_audit_verify(did),
                (Answer::Done(value), _) => {
                    let verify = parse_audit_verify(value)?;
                    if !verify.ok {
                        return Ok(verify);
                    }
                    intact.get_or_insert(verify);
                }
                (_, error) => return Err(error.unwrap_or(DatabasesError::Unreachable)),
            }
        }
        intact.ok_or(DatabasesError::Unreachable)
    }

    fn audit_export(&self, host: &str, format: AuditFormat) -> Result<String, DatabasesError> {
        if !valid_site_host(host) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-bind-host-invalid")));
        }
        // the log of the first server: the command takes one server at a time
        let server = self.servers_of(host, Reach::Look)?.servers.into_iter().next().ok_or(DatabasesError::Unreachable)?;
        let ran = self.azproxy.run(self.keychain()?, &on_server(&BindPlan::audit_export_args(host, format), &server), None);
        if ran.status != 0 {
            return Err(map_error(&ran));
        }
        Ok(String::from_utf8_lossy(&ran.out).into_owned())
    }
}

#[cfg(test)]
#[path = "ws_databases_real_test.rs"]
mod ws_databases_real_test;

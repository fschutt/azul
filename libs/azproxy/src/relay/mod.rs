//! The SQL relay of a site. It stands between the site and its database and holds the password of the database; nobody else does.
//!
//! Two ways lead to it, and they share nothing but the database:
//!
//! - The app of the site (its own server code, for example WordPress in the runner) speaks the MySQL protocol to [`front`]: each of its
//!   connections has one connection to the database, so transactions, `SET` and `FOUND_ROWS()` mean what they mean without a relay.
//! - A visitor's browser posts the handle of an approved statement to `/_azl/sql` ([`Relay::handle_http`]). It never sends SQL text. The
//!   statement runs with the values bound, on a session that MySQL and MariaDB themselves keep read only (libSQL has no such setting:
//!   there the kind of the approved statement is the one line), under limits for each visitor and each address, and with an entry in the
//!   audit log ([`audit`]).
//!
//! No `unsafe`, no `tokio`, no `ring`, and no raw SQL or secret values in errors, logs or the audit log.

pub mod audit;
pub mod backend;
#[cfg(feature = "server")]
pub mod client;
pub mod command;
pub mod dialect;
#[cfg(feature = "server")]
mod everybody;
#[cfg(feature = "server")]
pub mod front;
pub mod libsql;
pub mod mysql;
pub mod filter;
mod given;
mod places;
#[cfg(feature = "install")]
pub mod remote;
#[cfg(feature = "server")]
pub mod route;
#[cfg(feature = "server")]
pub mod service;
pub mod settings;
pub mod store;
#[cfg(feature = "server")]
mod trouble;
#[cfg(feature = "server")]
mod watch;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    net::IpAddr,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, PoisonError, RwLock,
    },
    time::{Duration, Instant},
};

use serde_json::{json, Value as Json};

use crate::answers::Answers;
use crate::sqlgate::{
    allowlist::{Allowlist, Arg, Denied, Kind, Rule},
    burst::{self, Admit, Lane},
    gives,
    normalize::{normalize, Dialect, Limits as NormLimits, Slot, Value as SqlValue},
    resultcache::{self, Tables},
    tokens,
};

use self::{
    audit::{AuditEvent, AuditLog, Decision},
    backend::{BackendConfig, BackendKind, BindValue, DbPool, QueryResult, RelayError, SqlBackend},
    libsql::LibSqlBackend,
    mysql::{Dialer, MySqlBackend, SessionRules},
    store::{BrowserAccess, RelayConfig, WritePolicy},
};

/// The folder of the proxy on every site. A file of the package under it (the list of its statements) is for the proxy and is not given out.
pub(crate) static FOLDER: &str = "/_azl/";

/// Whether `path` lies in the folder of the proxy, in any spelling that an app or a disk reads so (`//_azl/x`, `/x/../_azl/x`). What a browser
/// loads to run the site, and the few paths of the service worker, lie there too ([`crate::webclient::is_own`]): in the one spelling that they are
/// asked for. In any other one they are nobody's: an app would run the script that lies there for the browser, past the rules that close it.
#[must_use]
pub fn is_own(path: &str) -> bool {
    let folder = crate::edge::as_folder(path);
    folder.starts_with(FOLDER) && !crate::webclient::is_own(path)
}

/// The most bytes of the body of a request to `/_azl/sql`.
pub const MAX_REQUEST_BYTES: usize = 256 * 1024;
/// The window of the rate limits.
const WINDOW_MS: u64 = 10_000;
/// The most visitors, and the most addresses, whose requests are counted one by one; the ones beyond share one count.
const MAX_COUNTED: usize = 16_384;
/// One address may ask this many times what one visitor may: several people sit behind one address.
const ADDRESS_FACTOR: u64 = 5;
/// The most different lines that wait to be summed up in the audit log.
const MAX_TALLY: usize = 1_000;
/// How long requests of one kind are summed up before they become one entry.
const TALLY_MS: u64 = 60_000;
/// The transactions of visitors at the same moment: each holds a connection, and rows that others wait for.
const MOST_TRANSACTIONS: usize = 4;
/// And of one address among them; of IPv6 a /48 counts as one, because a line at home has many addresses.
const MOST_TRANSACTIONS_OF_ADDRESS: usize = 2;
/// How long one may take from its begin to its end.
pub const TRANSACTION_TIME: Duration = Duration::from_secs(10);

/// Who asks, as the caller has verified it. The relay itself trusts nothing that a request says about its sender.
#[derive(Clone, Debug, Default)]
pub struct VisitorClaims {
    /// The token of the visitor, verified; empty for a visitor who has none. It names whose limits and whose cached answers these are.
    pub token: Vec<u8>,
    /// Whether the visitor signed in. A token alone does not say so: a visitor who is not signed in has one too.
    pub signed_in: bool,
    /// Verified claim values available to `Rule::Set` and `Rule::Check`.
    pub claims: BTreeMap<String, SqlValue>,
    /// The token says that this visitor may write ([`WritePolicy::Claim`]).
    pub can_write: bool,
    /// The address of the visitor, for the limits.
    pub address: Option<IpAddr>,
}

impl VisitorClaims {
    /// Anonymous visitor with no token and no claims.
    #[must_use]
    pub fn anonymous() -> VisitorClaims {
        VisitorClaims::default()
    }

    fn claim(&self, name: &str) -> Option<SqlValue> {
        self.claims.get(name).cloned()
    }

    fn scope_key(&self) -> Vec<u8> {
        resultcache::scope_of(&self.token)
    }
}

/// Whether the value of a claim says yes: a site that reads its own users has the claim for everybody, with 0 for the ones who may not.
fn says_yes(value: Option<&SqlValue>) -> bool {
    match value {
        None => false,
        Some(SqlValue::Int(number)) => *number != 0,
        Some(SqlValue::Number(text)) => text.parse::<f64>().is_ok_and(|number| number != 0.0),
        Some(SqlValue::Bytes(bytes)) => !["", "0", "false", "no", "off", "n", "f"].iter().any(|no| bytes.eq_ignore_ascii_case(no.as_bytes())),
    }
}

/// Decoded JSON request to `/_azl/sql`.
#[derive(Clone, Debug, Default)]
pub struct RelayRequest {
    /// The handle of an approved statement.
    pub handle: String,
    pub args: Vec<BindValue>,
    pub alias: Option<String>,
}

impl RelayRequest {
    /// Parses `{handle | sql, args?, alias?}`.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::BadRequest`] if invalid JSON or missing both `handle` and `sql`.
    pub fn from_json_bytes(bytes: &[u8]) -> Result<RelayRequest, RelayError> {
        if bytes.len() > MAX_REQUEST_BYTES {
            return Err(RelayError::BadRequest("request body exceeds maximum size".to_string()));
        }
        let val: Json = serde_json::from_slice(bytes).map_err(|_| RelayError::BadRequest("request body is not valid JSON".to_string()))?;
        let obj = val.as_object().ok_or_else(|| RelayError::BadRequest("request body must be a JSON object".to_string()))?;
        // A visitor names an approved statement; SQL text has no way in.
        if obj.contains_key("sql") {
            return Err(RelayError::Denied { code: "AZ_DENIED_TEXT", message: "SQL text is not taken here: send the handle of an approved statement".to_string() });
        }
        let handle = match obj.get("handle") {
            Some(Json::String(s)) if !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric()) => s.clone(),
            _ => return Err(RelayError::BadRequest("the request needs \"handle\", the handle of an approved statement".to_string())),
        };
        let mut args = Vec::new();
        if let Some(raw_args) = obj.get("args") {
            let arr = raw_args.as_array().ok_or_else(|| RelayError::BadRequest("args must be a JSON array".to_string()))?;
            if arr.len() > 1024 {
                return Err(RelayError::BadRequest("too many arguments".to_string()));
            }
            for item in arr {
                args.push(BindValue::from_json(item)?);
            }
        }
        let alias = match obj.get("alias") {
            None | Some(Json::Null) => None,
            Some(Json::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
            Some(_) => return Err(RelayError::BadRequest("alias must be a non-empty string".to_string())),
        };
        Ok(RelayRequest { handle, args, alias })
    }
}

/// Self-contained HTTP response returned by [`Relay::handle_http`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayHttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl RelayHttpResponse {
    fn json(status: u16, body: &Json, retry_after_s: Option<u64>) -> RelayHttpResponse {
        let mut headers = vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            ("Cache-Control".to_string(), "no-store".to_string()),
        ];
        if let Some(secs) = retry_after_s {
            headers.push(("Retry-After".to_string(), secs.max(1).to_string()));
        }
        let bytes = serde_json::to_vec(body).unwrap_or_else(|_| b"{\"error\":\"AZ_INTERNAL\"}".to_vec());
        RelayHttpResponse { status, headers, body: bytes }
    }

    fn from_error(err: &RelayError) -> RelayHttpResponse {
        let body = json!({
            "error": err.code(),
            "message": err.visitor_text(),
        });
        // An expired or unknown token is a 401 where it is read (before the relay); here a refusal is a 403.
        RelayHttpResponse::json(err.http_status(), &body, err.retry_after_s())
    }
}

struct GateState {
    gate: burst::Gate,
    ready: HashSet<u64>,
    expired: HashMap<u64, u64>,
}

/// The requests of one visitor or one address in the window that runs now.
#[derive(Clone, Copy, Debug, Default)]
struct Count {
    since_ms: u64,
    asked: u64,
    active: usize,
}

/// Counts by key, at most [`MAX_COUNTED`] of them. When it is full, the ones whose window is over go (looked for once in a window, not at
/// each request); a key that still finds no room shares the count of all such keys, so a flood of new keys is limited too.
#[derive(Default)]
struct Counts {
    map: HashMap<Vec<u8>, Count>,
    cleaned_ms: u64,
}

impl Counts {
    /// The key under which `key` is counted, after its request was counted; `None` when it is over a limit.
    fn enter(&mut self, key: &[u8], now_ms: u64, most_asked: u64, most_active: usize) -> Option<Vec<u8>> {
        if self.map.len() >= MAX_COUNTED && !self.map.contains_key(key) && now_ms.saturating_sub(self.cleaned_ms) >= WINDOW_MS {
            self.cleaned_ms = now_ms;
            self.map.retain(|_, count| count.active > 0 || now_ms.saturating_sub(count.since_ms) < WINDOW_MS);
        }
        let key = if self.map.len() >= MAX_COUNTED && !self.map.contains_key(key) { Vec::new() } else { key.to_vec() };
        let count = self.map.entry(key.clone()).or_default();
        if now_ms.saturating_sub(count.since_ms) >= WINDOW_MS {
            *count = Count { since_ms: now_ms, asked: 0, active: count.active };
        }
        if count.asked >= most_asked || count.active >= most_active {
            return None;
        }
        count.asked += 1;
        count.active += 1;
        Some(key)
    }

    fn leave(&mut self, key: &[u8]) {
        if let Some(count) = self.map.get_mut(key) {
            count.active = count.active.saturating_sub(1);
        }
    }
}

#[derive(Default)]
struct RateState {
    visitors: Counts,
    addresses: Counts,
}

/// The requests that wait to become one entry of the audit log: statement, kind, decision and reason, with their count and their rows.
#[derive(Default)]
struct Tally {
    lines: BTreeMap<(String, &'static str, &'static str, &'static str), (u64, u64)>,
    since_ms: u64,
}

/// What a relay counted since it was started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RelayCounts {
    pub answered: u64,
    pub refused: u64,
    pub failed: u64,
}

/// What the signed packages of the site allow at most (`[relay]` of `sdt.toml`). The settings of the server can be tighter and never wider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackageLimits {
    pub write: bool,
    pub row_cap: usize,
    pub stmts_per_10s: u64,
    pub conns_per_token: usize,
}

impl PackageLimits {
    /// A package that says nothing.
    pub const NONE: PackageLimits = PackageLimits { write: true, row_cap: usize::MAX, stmts_per_10s: u64::MAX, conns_per_token: usize::MAX };

    /// The tighter of the two in each point.
    #[must_use]
    pub fn and(self, other: PackageLimits) -> PackageLimits {
        PackageLimits { write: self.write && other.write, row_cap: self.row_cap.min(other.row_cap), stmts_per_10s: self.stmts_per_10s.min(other.stmts_per_10s), conns_per_token: self.conns_per_token.min(other.conns_per_token) }
    }

    /// The limits that a package writes.
    #[must_use]
    pub fn of(relay: &azlin_sdt::sitemeta_run::Relay) -> PackageLimits {
        let count = |number: u64| usize::try_from(number).unwrap_or(usize::MAX);
        PackageLimits { write: relay.allow_write, row_cap: count(relay.row_cap), stmts_per_10s: relay.stmts_per_10s, conns_per_token: count(relay.conns_per_token) }
    }
}

/// Active per-site SQL relay instance.
pub struct Relay {
    config: RelayConfig,
    allowlist: RwLock<Allowlist>,
    /// The handles that the live versions of the site carry in their signed packages; `None` when none of them carries a list.
    offered: RwLock<Option<HashSet<String>>>,
    package: RwLock<PackageLimits>,
    backend: Arc<dyn SqlBackend>,
    gate: Mutex<GateState>,
    gate_wake: Condvar,
    cache: Mutex<resultcache::Cache>,
    rate: Mutex<RateState>,
    audit: Option<Arc<AuditLog>>,
    /// The answers that are kept for the pages of the app, which a visitor's write makes old too.
    answers: Option<Arc<Answers>>,
    tally: Mutex<Tally>,
    counts: Mutex<RelayCounts>,
    /// Whose transactions are open.
    transactions: Mutex<Vec<(Vec<u8>, Option<IpAddr>)>>,
    start: Instant,
    wall_clock: Box<dyn Fn() -> u64 + Send + Sync>,
}

struct ActiveGuard<'a> {
    rate: &'a Mutex<RateState>,
    visitor: Option<Vec<u8>>,
    address: Option<Vec<u8>>,
}

impl Drop for ActiveGuard<'_> {
    fn drop(&mut self) {
        let mut rate = self.rate.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(visitor) = &self.visitor {
            rate.visitors.leave(visitor);
        }
        if let Some(address) = &self.address {
            rate.addresses.leave(address);
        }
    }
}

struct TicketGuard<'a> {
    relay: &'a Relay,
    ticket: u64,
    running: bool,
    done: bool,
}

impl Drop for TicketGuard<'_> {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        let now_ms = self.relay.now_ms();
        let mut gs = self.relay.gate.lock().unwrap_or_else(PoisonError::into_inner);
        if self.running {
            gs.gate.finish(self.ticket, now_ms);
        } else {
            gs.gate.cancel(self.ticket);
            gs.ready.remove(&self.ticket);
            gs.expired.remove(&self.ticket);
        }
        let polled = gs.gate.poll(now_ms);
        for t in polled.start {
            gs.ready.insert(t);
        }
        for (t, retry) in polled.expired {
            gs.expired.insert(t, retry);
        }
        drop(gs);
        self.relay.gate_wake.notify_all();
    }
}

/// One connection that asks and changes nothing, for `check`.
///
/// # Errors
///
/// As [`build_pool_with`].
pub fn check_pool(cfg: &BackendConfig) -> Result<Arc<DbPool>, RelayError> {
    build_pool_with(cfg, 1, SessionRules { read_only: true, visitors: false, row_limit: backend::HARD_ROW_CAP })
}

/// Builds the pool of a configuration, whose sessions are set by `rules`.
///
/// # Errors
///
/// Returns [`RelayError::BadConfig`] for `BackendConfig::Mock`, or for TLS settings that cannot be used; a connection is made on first use.
pub fn build_pool_with(cfg: &BackendConfig, pool_max: usize, rules: SessionRules) -> Result<Arc<DbPool>, RelayError> {
    let (timeout, factory): (Duration, backend::BackendFactory) = match cfg {
        BackendConfig::LibSql { url, auth_token, allow_private, timeout } => {
            let (url, token, private, timeout) = (url.clone(), auth_token.clone(), *allow_private, *timeout);
            let reads = libsql::KnownReads::default();
            (timeout, Box::new(move || Ok(Box::new(LibSqlBackend::connect(&url, token.clone(), private, timeout)?.sharing(Arc::clone(&reads))) as Box<dyn SqlBackend>)))
        }
        BackendConfig::MySql { timeout, .. } => {
            let dialer = Dialer::of(cfg)?;
            (*timeout, Box::new(move || Ok(Box::new(MySqlBackend::open(&dialer, rules)?) as Box<dyn SqlBackend>)))
        }
        BackendConfig::Mock => return Err(RelayError::BadConfig("mock backend requires Relay::new with an explicit SqlBackend".to_string())),
    };
    Ok(Arc::new(DbPool::new(cfg.kind(), pool_max, timeout, factory)))
}

/// How the sessions of the visitors are set: no statement writes unless the owner lets approved ones do it, and then only the ones that are
/// approved as writes.
#[must_use]
pub fn visitor_rules(config: &RelayConfig) -> SessionRules {
    SessionRules { read_only: config.browser != BrowserAccess::Write || config.who_may_write == WritePolicy::ReadOnly, visitors: true, row_limit: config.row_cap }
}

/// A transaction of a visitor who may write: a connection of its own, for [`TRANSACTION_TIME`]. When it is dropped before its end, nothing
/// of it is saved.
pub struct VisitorTransaction {
    relay: Arc<Relay>,
    whose: (Vec<u8>, Option<IpAddr>),
    inner: Mutex<Option<Box<dyn backend::Transaction>>>,
    /// The tables that were written: the answers from them are dropped once more when everybody sees the change.
    wrote: Mutex<Vec<Tables>>,
    until: Instant,
    /// Whether its place among the open ones is given back.
    over: AtomicBool,
}

impl VisitorTransaction {
    /// Whether its time is over.
    #[must_use]
    pub fn is_late(&self) -> bool {
        Instant::now() >= self.until
    }

    /// Refuses everything once the time is over, and gives the connection back at once.
    fn in_time(&self) -> Result<(), RelayError> {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if self.is_late() {
            *inner = None;
        }
        if inner.is_some() { Ok(()) } else { Err(transaction_over()) }
    }

    fn execute(&self, kind: Kind, sql: &str, args: &[BindValue], row_cap: usize) -> Result<QueryResult, RelayError> {
        self.in_time()?;
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        // It is put back after a whole answer: after a panic in between the next statement would read the rest of this one.
        let mut open = inner.take().ok_or_else(transaction_over)?;
        let result = open.execute_in(kind, sql, args, row_cap);
        if !result.as_ref().is_err_and(RelayError::is_connection_error) {
            *inner = Some(open);
        }
        result
    }
}

/// An address of IPv4, or the /48 that an address of IPv6 is in.
fn near_of(ip: IpAddr) -> IpAddr {
    match crate::address::address_key(ip) {
        IpAddr::V6(v6) => {
            let mut octets = v6.octets();
            octets[6..].fill(0);
            IpAddr::V6(octets.into())
        }
        v4 => v4,
    }
}

fn transaction_over() -> RelayError {
    RelayError::Timeout("the transaction is over: its time ended, or the database closed it".to_string())
}

impl Drop for VisitorTransaction {
    fn drop(&mut self) {
        self.release();
    }
}

impl VisitorTransaction {
    fn release(&self) {
        if self.over.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut open = self.relay.transactions.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(at) = open.iter().position(|whose| *whose == self.whose) {
            open.swap_remove(at);
        }
    }
}

/// What [`Relay::resolve`] made of a request: the approved statement and the values it runs with.
struct Resolved {
    id: String,
    handle: String,
    /// With a mark for each value of a list.
    sql: String,
    args: Vec<BindValue>,
    /// What goes out of the answer, when the entry says it.
    given: Option<given::Given>,
    kind: Kind,
    tables: Tables,
    /// A value of the token is bound in it, so its answer is for this visitor alone.
    personal: bool,
}

impl Relay {
    /// Creates a new [`Relay`] with an explicit backend, allowlist, and optional audit log.
    #[must_use]
    pub fn new(config: RelayConfig, allowlist: Allowlist, backend: Arc<dyn SqlBackend>, audit: Option<Arc<AuditLog>>) -> Relay {
        let gate_settings = burst::Settings {
            max_running: config.max_running,
            max_queued_reads: config.max_read_queue,
            max_queued_writes: config.max_write_queue,
            deadline_ms: config.queue_deadline_ms,
            max_retry_after_s: 30,
        };
        let cache_bytes = config.cache_max_mb.saturating_mul(1024 * 1024);
        let cache_settings = resultcache::Settings {
            enabled: config.cache_enabled && config.cache_ttl_s > 0 && cache_bytes > 0,
            ttl_ms: config.cache_ttl_s.saturating_mul(1_000),
            max_entries: 2_000,
            max_bytes: cache_bytes,
            max_entry_bytes: (256 * 1024).min(cache_bytes),
        };
        Relay {
            config,
            allowlist: RwLock::new(allowlist),
            offered: RwLock::new(None),
            package: RwLock::new(PackageLimits::NONE),
            backend,
            gate: Mutex::new(GateState { gate: burst::Gate::new(gate_settings), ready: HashSet::new(), expired: HashMap::new() }),
            gate_wake: Condvar::new(),
            cache: Mutex::new(resultcache::Cache::new(cache_settings)),
            rate: Mutex::new(RateState::default()),
            audit,
            answers: None,
            tally: Mutex::new(Tally::default()),
            counts: Mutex::new(RelayCounts::default()),
            transactions: Mutex::default(),
            start: Instant::now(),
            wall_clock: Box::new(crate::clock::now),
        }
    }

    /// Sets a custom wall clock (seconds since 1970) for deterministic audit tests.
    #[must_use]
    pub fn with_wall_clock(mut self, clock: Box<dyn Fn() -> u64 + Send + Sync>) -> Relay {
        self.wall_clock = clock;
        self
    }

    /// Returns the relay configuration.
    #[must_use]
    pub fn config(&self) -> &RelayConfig {
        &self.config
    }

    /// Puts another list of approved statements in place (one was approved, or disabled); the next request reads it.
    pub fn set_allowlist(&self, list: Allowlist) {
        *self.allowlist.write().unwrap_or_else(PoisonError::into_inner) = list;
        self.cache.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }

    /// The same relay beside the answers for the pages of the app.
    #[must_use]
    pub fn beside(mut self, answers: Arc<Answers>) -> Relay {
        self.answers = Some(answers);
        self
    }

    #[must_use]
    pub fn answers(&self) -> Option<&Arc<Answers>> {
        self.answers.as_ref()
    }

    /// Names the handles that the versions of the site which visitors can be shown carry in their signed packages. A statement that no
    /// version carries is refused; `None` (no version carries a list) leaves every approved statement.
    pub fn set_offered(&self, handles: Option<HashSet<String>>) {
        *self.offered.write().unwrap_or_else(PoisonError::into_inner) = handles;
    }

    /// Sets what the versions that visitors can be shown allow at most.
    pub fn set_package_limits(&self, limits: PackageLimits) {
        *self.package.write().unwrap_or_else(PoisonError::into_inner) = limits;
    }

    fn package(&self) -> PackageLimits {
        *self.package.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// Checks backend connectivity.
    ///
    /// # Errors
    ///
    /// Returns a redacted [`RelayError`] if unreachable or authentication fails.
    pub fn check_backend(&self) -> Result<(), RelayError> {
        self.backend.check()
    }

    /// Returns cache counters snapshot.
    #[must_use]
    pub fn cache_counts(&self) -> resultcache::Counts {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner).counts
    }

    /// Returns burst gate counters snapshot.
    #[must_use]
    pub fn gate_counts(&self) -> burst::Counts {
        self.gate.lock().unwrap_or_else(PoisonError::into_inner).gate.counts
    }

    /// The requests since the start, by how they ended.
    #[must_use]
    pub fn counts(&self) -> RelayCounts {
        *self.counts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// The app of the site wrote through its own way: what visitors were answered from the tables of `sql` is dropped.
    pub fn app_wrote(&self, sql: &str) {
        let tables = resultcache::tables_of(sql);
        self.cache.lock().unwrap_or_else(PoisonError::into_inner).write(&tables);
    }

    /// Notes how a request ended. A write that ran becomes an entry at once; everything else is summed up for a minute, so that whoever
    /// can reach the relay cannot push the older entries out by asking a lot.
    ///
    /// # Errors
    ///
    /// The sentence of the disk, for a write.
    pub(crate) fn note(&self, stmt: &str, kind: &'static str, decision: Decision, reason: &'static str, rows: u64) -> Result<(), String> {
        {
            let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
            match decision {
                Decision::Allow => counts.answered += 1,
                Decision::Deny | Decision::Busy => counts.refused += 1,
                Decision::Error => counts.failed += 1,
            }
        }
        let Some(log) = &self.audit else { return Ok(()) };
        if kind == "write" && decision == Decision::Allow {
            return log.append(&self.event(stmt, kind, decision, reason, (1, rows)), (self.wall_clock)()).map(|_| ());
        }
        if self.tally(stmt, kind, decision, reason, rows) {
            self.flush_audit();
        }
        Ok(())
    }

    /// Notes a refusal in memory alone, for a caller that must not wait for the disk: the loop of the site brings it there.
    pub(crate) fn refused(&self, stmt: &str, kind: &'static str, decision: Decision, reason: &'static str) {
        self.counts.lock().unwrap_or_else(PoisonError::into_inner).refused += 1;
        if self.audit.is_some() {
            let _ = self.tally(stmt, kind, decision, reason, 0);
        }
    }

    /// Sums up how something ended. Returns whether the minute is over.
    fn tally(&self, stmt: &str, kind: &'static str, decision: Decision, reason: &'static str, rows: u64) -> bool {
        let mut tally = self.tally.lock().unwrap_or_else(PoisonError::into_inner);
        let key = (stmt.to_string(), kind, decision.word(), reason);
        if tally.lines.len() < MAX_TALLY || tally.lines.contains_key(&key) {
            let line = tally.lines.entry(key).or_default();
            line.0 += 1;
            line.1 = line.1.saturating_add(rows);
        } else {
            // Too many different ones: the statement is left out, the reason stays.
            tally.lines.entry(("-".to_string(), kind, decision.word(), reason)).or_default().0 += 1;
        }
        self.now_ms().saturating_sub(tally.since_ms) >= TALLY_MS
    }

    fn event(&self, stmt: &str, kind: &str, decision: Decision, reason: &str, (count, rows): (u64, u64)) -> AuditEvent {
        AuditEvent { site: self.config.site.clone(), alias: self.config.alias.clone(), stmt: stmt.to_string(), kind: kind.to_string(), decision, reason: reason.to_string(), count, rows }
    }

    /// Writes what was summed up, and brings the log to the disk. The loop of the site calls it every few seconds once a minute is full,
    /// and the end of the relay does.
    pub fn flush_audit(&self) {
        let Some(log) = &self.audit else { return };
        let lines = {
            let mut tally = self.tally.lock().unwrap_or_else(PoisonError::into_inner);
            tally.since_ms = self.now_ms();
            std::mem::take(&mut tally.lines)
        };
        for ((stmt, kind, decision, reason), sums) in lines {
            let decision = Decision::from_word(decision).unwrap_or(Decision::Error);
            // A failure is counted by the log and stands in the status.
            let _ = log.append(&self.event(&stmt, kind, decision, reason, sums), (self.wall_clock)());
        }
        let _ = log.flush();
    }

    /// Writes what was summed up when its minute is over, and brings what was written to the disk.
    pub(crate) fn tidy_audit(&self) {
        let over = {
            let tally = self.tally.lock().unwrap_or_else(PoisonError::into_inner);
            !tally.lines.is_empty() && self.now_ms().saturating_sub(tally.since_ms) >= TALLY_MS
        };
        if over {
            self.flush_audit();
        } else if let Some(log) = &self.audit {
            let _ = log.flush();
        }
    }

    /// Whether the audit log takes no entries now, and how many were lost.
    #[must_use]
    pub fn audit_trouble(&self) -> Option<u64> {
        self.audit.as_ref().filter(|log| log.is_down()).map(|log| log.failures())
    }

    fn check_limits(&self, scope: &[u8], has_token: bool, address: Option<IpAddr>, now_ms: u64) -> Result<ActiveGuard<'_>, RelayError> {
        let over = RelayError::RateLimited { retry_after_s: WINDOW_MS / 1000 };
        let package = self.package();
        let (asked, active) = (self.config.stmts_per_10s.min(package.stmts_per_10s), self.config.conns_per_token.min(package.conns_per_token));
        let mut rate = self.rate.lock().unwrap_or_else(PoisonError::into_inner);
        let address = match address {
            Some(ip) => {
                let key = crate::address::address_text(ip).into_bytes();
                Some(rate.addresses.enter(&key, now_ms, asked.saturating_mul(ADDRESS_FACTOR), active.saturating_mul(ADDRESS_FACTOR as usize)).ok_or_else(|| over.clone())?)
            }
            None => None,
        };
        // A visitor without a token is known by his address alone: one count for all of them would let one stop the others.
        let visitor = if address.is_some() && !has_token {
            None
        } else {
            let Some(visitor) = rate.visitors.enter(scope, now_ms, asked, active) else {
                if let Some(address) = &address {
                    rate.addresses.leave(address);
                }
                return Err(over);
            };
            Some(visitor)
        };
        Ok(ActiveGuard { rate: &self.rate, visitor, address })
    }

    fn check_write(&self, kind: Kind, visitor: &VisitorClaims) -> Result<(), RelayError> {
        if kind != Kind::Write {
            return Ok(());
        }
        let refuse = |message: &str| Err(RelayError::Denied { code: "AZ_DENIED_WRITE", message: message.to_string() });
        if self.config.browser != BrowserAccess::Write {
            return refuse("visitors do not write to this database");
        }
        if !self.package().write {
            return refuse("the package of this site lets no visitor write");
        }
        match self.config.who_may_write {
            WritePolicy::ReadOnly => return refuse("this database is read only"),
            WritePolicy::Authenticated if !visitor.signed_in => return refuse("sign in to write"),
            WritePolicy::Claim if !(visitor.signed_in && (visitor.can_write || says_yes(visitor.claim(&self.config.write_claim).as_ref()))) => return refuse("this visitor may not write"),
            _ => {}
        }
        if self.audit.as_ref().is_some_and(|log| log.is_down()) {
            // Nobody writes while no entry can say so. One entry is tried, so that this ends by itself when the disk has room again.
            self.flush_audit();
            if let Some(log) = self.audit.as_ref().filter(|log| log.append(&self.event("audit", "audit", Decision::Allow, "AZ_AUDIT_BACK", (1, 0)), (self.wall_clock)()).is_err()) {
                return Err(RelayError::Denied { code: "AZ_AUDIT_DOWN", message: format!("the audit log cannot be written ({} entries lost): nobody writes until it can", log.failures()) });
            }
        }
        Ok(())
    }

    fn acquire_gate(&self, lane: Lane) -> Result<TicketGuard<'_>, RelayError> {
        let now_ms = self.now_ms();
        let mut gs = self.gate.lock().unwrap_or_else(PoisonError::into_inner);
        match gs.gate.ask(lane, now_ms) {
            Admit::Run(ticket) => Ok(TicketGuard { relay: self, ticket, running: true, done: false }),
            Admit::Busy { retry_after_s } => Err(RelayError::Busy { retry_after_s }),
            Admit::Queued(ticket) => {
                let guard = TicketGuard { relay: self, ticket, running: false, done: false };
                let mut guard = guard;
                loop {
                    let now = self.now_ms();
                    let polled = gs.gate.poll(now);
                    for t in polled.start {
                        gs.ready.insert(t);
                    }
                    for (t, retry) in polled.expired {
                        gs.expired.insert(t, retry);
                    }
                    if gs.ready.remove(&ticket) {
                        guard.running = true;
                        return Ok(guard);
                    }
                    if let Some(retry_after_s) = gs.expired.remove(&ticket) {
                        guard.done = true;
                        return Err(RelayError::Busy { retry_after_s });
                    }
                    let wait = Duration::from_millis(25);
                    gs = self.gate_wake.wait_timeout(gs, wait).unwrap_or_else(PoisonError::into_inner).0;
                }
            }
        }
    }

    /// Runs one request of a visitor: limits, the approved statement, the values of the token, the rule of writing, the cache, the queue,
    /// the database, the cut of rows and secret columns, the audit log.
    ///
    /// # Errors
    ///
    /// Returns a [`RelayError`] with its HTTP status and `Retry-After`; a visitor is shown [`RelayError::visitor_text`].
    pub fn execute(&self, req: &RelayRequest, visitor: &VisitorClaims) -> Result<(QueryResult, bool), RelayError> {
        self.execute_with(None, req, visitor)
    }

    /// Begins a transaction for a visitor who may write: one at the same moment, and no more than [`MOST_TRANSACTIONS`] for the site. `count` is
    /// the caller's own limit, asked after it is clear that the visitor may write: strangers use up nothing of what a site has.
    ///
    /// # Errors
    ///
    /// [`RelayError::Denied`] for everybody else, [`RelayError::Busy`] when there are too many.
    pub fn begin(self: &Arc<Self>, visitor: &VisitorClaims, count: impl FnOnce() -> Result<(), RelayError>) -> Result<VisitorTransaction, RelayError> {
        let begun = self.check_limits(&visitor.scope_key(), !visitor.token.is_empty(), visitor.address, self.now_ms()).and_then(|_active| {
            self.check_write(Kind::Write, visitor)?;
            count()?;
            // The token is `SESSION.TIME`: a newer one is the same visitor. One who has none is his address.
            let session = visitor.token.iter().rposition(|byte| *byte == b'.').map_or(visitor.token.as_slice(), |end| &visitor.token[..end]);
            let whose = (session.to_vec(), visitor.address.map(near_of));
            let mut open = self.transactions.lock().unwrap_or_else(PoisonError::into_inner);
            let mine = open.iter().any(|(session, address)| *session == whose.0 && (!session.is_empty() || *address == whose.1));
            let near = open.iter().filter(|(_, address)| whose.1.is_some() && *address == whose.1).count();
            if open.len() >= MOST_TRANSACTIONS || mine || near >= MOST_TRANSACTIONS_OF_ADDRESS {
                return Err(RelayError::Busy { retry_after_s: 2 });
            }
            open.push(whose.clone());
            drop(open);
            // From here on the drop of it gives the place back.
            let made = VisitorTransaction { relay: Arc::clone(self), whose, inner: Mutex::new(None), wrote: Mutex::default(), until: Instant::now() + TRANSACTION_TIME, over: AtomicBool::new(false) };
            *made.inner.lock().unwrap_or_else(PoisonError::into_inner) = Some(self.backend.begin()?);
            Ok(made)
        });
        if let Err(error) = &begun {
            let _ = self.note("transaction", "session", if matches!(error, RelayError::Busy { .. } | RelayError::RateLimited { .. }) { Decision::Busy } else { Decision::Deny }, error.code(), 0);
        }
        begun
    }

    /// Saves a transaction, or takes it back.
    ///
    /// # Errors
    ///
    /// Why it was not saved. After an error of the connection nobody knows whether it was.
    pub fn end(&self, transaction: &VisitorTransaction, save: bool) -> Result<(), RelayError> {
        let inner = transaction.inner.lock().unwrap_or_else(PoisonError::into_inner).take().filter(|_| !transaction.is_late());
        let ended = match inner {
            Some(inner) => inner.end(save),
            None if save => Err(transaction_over()),
            None => Ok(()),
        };
        transaction.release();
        let wrote = std::mem::take(&mut *transaction.wrote.lock().unwrap_or_else(PoisonError::into_inner));
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        for tables in &wrote {
            cache.write(tables);
        }
        drop(cache);
        if let Some(answers) = &self.answers {
            wrote.iter().for_each(|tables| answers.wrote(tables));
        }
        let (decision, reason) = match &ended {
            Ok(()) => (Decision::Allow, if save { "AZ_OK_COMMIT" } else { "AZ_OK_ROLLBACK" }),
            Err(error) => (Decision::Error, error.code()),
        };
        let _ = self.note("transaction", "session", decision, reason, 0);
        ended
    }

    /// [`Relay::execute`], inside a transaction of the visitor when there is one: the same limits, the same list, the same rule of writing.
    ///
    /// # Errors
    ///
    /// As [`Relay::execute`].
    pub fn execute_with(&self, transaction: Option<&VisitorTransaction>, req: &RelayRequest, visitor: &VisitorClaims) -> Result<(QueryResult, bool), RelayError> {
        let mut told = (String::from("-"), "unknown");
        // The time first: a statement that is refused for another reason would leave the rows locked.
        let result = transaction.map_or(Ok(()), VisitorTransaction::in_time).and_then(|()| self.run(transaction, req, visitor, &mut told));
        let (stmt, kind) = told;
        let noted = match &result {
            Ok((rows, cached)) => self.note(&stmt, kind, Decision::Allow, if *cached { "AZ_OK_CACHE" } else { "AZ_OK" }, rows.rows.len() as u64 + rows.affected),
            Err(error) => {
                let decision = match error {
                    RelayError::Busy { .. } | RelayError::Full(_) | RelayError::RateLimited { .. } => Decision::Busy,
                    RelayError::Denied { .. } | RelayError::BadRequest(_) => Decision::Deny,
                    _ => Decision::Error,
                };
                self.note(&stmt, kind, decision, error.code(), 0)
            }
        };
        // The write is done and its entry is missing: the log counts it, and the next write is refused (`check_write`).
        let _ = noted;
        result
    }

    fn run(&self, transaction: Option<&VisitorTransaction>, req: &RelayRequest, visitor: &VisitorClaims, told: &mut (String, &'static str)) -> Result<(QueryResult, bool), RelayError> {
        if self.config.browser == BrowserAccess::Off {
            return Err(RelayError::Denied { code: "AZ_DENIED_BROWSER", message: "this site takes no statements of visitors".to_string() });
        }
        if req.alias.as_ref().is_some_and(|alias| *alias != self.config.alias) {
            return Err(RelayError::BadRequest("this site has no database of that name".to_string()));
        }
        let scope = visitor.scope_key();
        let _active = self.check_limits(&scope, !visitor.token.is_empty(), visitor.address, self.now_ms())?;
        let stmt = self.resolve(req, visitor)?;
        *told = (stmt.id.clone(), stmt.kind.word());
        self.check_write(stmt.kind, visitor)?;
        if stmt.kind == Kind::Session {
            // A setting of a driver: every statement runs on a session that is set already.
            return Ok((QueryResult::empty_ok(0, None), false));
        }
        // An answer that holds no value of the token is the same for every visitor.
        let owner = if stmt.personal { scope.as_slice() } else { b"".as_slice() };
        // Inside a transaction a visitor sees what he has written and nobody else does: nothing of that is kept, or taken from what is.
        let key = (stmt.kind == Kind::Read && transaction.is_none()).then(|| {
            let values: Vec<Vec<u8>> = stmt.args.iter().map(BindValue::cache_bytes).collect();
            // The same statement with other rules is another answer.
            let rules = stmt.given.as_ref().map_or(&[] as &[u8], |given| given.rules().as_bytes());
            let parts: Vec<&[u8]> = [owner, rules].into_iter().chain(values.iter().map(Vec::as_slice)).collect();
            resultcache::key_of(&stmt.id, &parts)
        }).flatten();
        let mark = {
            let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(resultcache::Lookup::Hit(bytes)) = key.as_ref().map(|key| cache.get(key, self.now_ms())) {
                if let Some(result) = serde_json::from_slice::<Json>(bytes).ok().and_then(|value| QueryResult::from_json(&value).ok()) {
                    return Ok((result, true));
                }
            }
            if stmt.kind == Kind::Write {
                cache.write(&stmt.tables);
            }
            cache.mark(&stmt.tables)
        };
        let _place = self.acquire_gate(if stmt.kind == Kind::Write { Lane::Write } else { Lane::Read })?;
        let row_cap = self.config.row_cap.min(self.package().row_cap);
        let ask = |sql: &str, args: &[BindValue]| match transaction {
            Some(transaction) => {
                if stmt.kind == Kind::Write {
                    transaction.wrote.lock().unwrap_or_else(PoisonError::into_inner).push(stmt.tables.clone());
                }
                transaction.execute(stmt.kind, sql, args, row_cap)
            }
            None => self.backend.execute_in(stmt.kind, sql, args, row_cap),
        };
        let result = match &stmt.given {
            Some(given) => given.answer(&stmt.sql, &stmt.args, row_cap, &ask),
            None => ask(&stmt.sql, &stmt.args),
        };
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if stmt.kind == Kind::Write {
            // Again after it ran, and also when it failed: a write that timed out may be done.
            cache.write(&stmt.tables);
            // One that fails while the database is away was not done.
            if let Some(answers) = self.answers.as_ref().filter(|answers| result.is_ok() || !answers.is_down()) {
                answers.wrote(&stmt.tables);
            }
        }
        let mut result = result?;
        result.apply_row_cap(row_cap);
        result.strip_secret_columns(&self.config.secret_columns);
        if let (Some(key), Ok(bytes)) = (&key, serde_json::to_vec(&result.to_json(false))) {
            cache.put_since(key, &bytes, &stmt.tables, mark, self.now_ms());
        }
        Ok((result, false))
    }

    /// The call that a text of a visitor stands for, on a site whose owner lets texts in (`browser_text`): the handle and the values, where
    /// `None` is a `?`. The call then goes through [`Relay::execute`] as if the visitor had sent the handle. A text that is refused counts as a
    /// statement, so nobody tries them without end.
    ///
    /// # Errors
    ///
    /// [`RelayError::Denied`] when the site takes no texts, or the text is none of the approved ones; [`RelayError::RateLimited`].
    pub fn named(&self, sql: &str, visitor: &VisitorClaims) -> Result<(String, Vec<Option<BindValue>>), RelayError> {
        let refused = |denied: Denied| {
            // The value that the owner wrote into a statement is nobody's business: the log knows which it was, the visitor does not.
            let shown = map_denied(if matches!(denied, Denied::Fixed { .. }) { Denied::Unknown } else { denied.clone() });
            let over = self.check_limits(&visitor.scope_key(), !visitor.token.is_empty(), visitor.address, self.now_ms()).err();
            self.refused("-", "unknown", if over.is_some() { Decision::Busy } else { Decision::Deny }, over.as_ref().map_or(denied.code(), RelayError::code));
            over.unwrap_or(shown)
        };
        if !self.config.browser_text {
            return Err(refused(Denied::TextOff));
        }
        let text = normalize(sql, store::dialect_of(self.config.engine), NormLimits::default()).map_err(|refusal| refused(Denied::Tokenize(refusal)))?;
        let (handle, values) = self.allowlist.read().unwrap_or_else(PoisonError::into_inner).call_of(&text).map_err(refused)?;
        let value = |slot| match slot {
            Slot::One(value) => Ok(Some(BindValue::from_sqlgate_value(&value))),
            Slot::Param => Ok(None),
            Slot::List(values) => given::text_of_list(&values).map(Some).ok_or_else(|| refused(Denied::Shape)),
        };
        Ok((handle, values.into_iter().map(value).collect::<Result<_, _>>()?))
    }

    /// The approved statement of a request, with the values of the request and of the token in their places.
    fn resolve(&self, req: &RelayRequest, visitor: &VisitorClaims) -> Result<Resolved, RelayError> {
        let unknown = || map_denied(Denied::UnknownHandle);
        if self.offered.read().unwrap_or_else(PoisonError::into_inner).as_ref().is_some_and(|handles| !handles.contains(&req.handle)) {
            return Err(unknown());
        }
        let marks = vec!["?"; req.args.len()].join(", ");
        let list = self.allowlist.read().unwrap_or_else(PoisonError::into_inner);
        let approved = list.check_text(&format!("CALL az_{}({marks})", req.handle), Dialect::default(), NormLimits::default(), &|name| visitor.claim(name)).map_err(map_denied)?;
        let mut given = req.args.iter();
        let missing = || RelayError::BadRequest("a value is missing for this statement".to_string());
        let mut args = Vec::with_capacity(approved.args.len());
        // A value that is not written in the approved text goes to MySQL as text ([`BindValue::as_text`]), and to SQLite, where a number
        // and a text are never equal, as it is. A count of rows is a number for both.
        let counts = tokens::counts_of_rows(&approved.entry.template);
        // How many values each slot has.
        let mut sizes = Vec::with_capacity(approved.args.len());
        let place = |slot: usize, value: BindValue| {
            if counts.get(slot) == Some(&true) {
                value.as_count()
            } else if self.backend.kind() == BackendKind::LibSql {
                Ok(value)
            } else {
                Ok(value.as_text())
            }
        };
        for (slot, (rule, arg)) in approved.entry.rules.iter().zip(&approved.args).enumerate() {
            let before = args.len();
            match (rule, arg) {
                (Rule::List | Rule::ListOf(_), Arg::FromExecute { .. }) => {
                    for value in given::list_of(given.next().ok_or_else(missing)?)? {
                        if matches!(rule, Rule::ListOf(allowed) if !allowed.iter().any(|one| value.matches_sqlgate_value(one))) {
                            return Err(map_denied(Denied::Value { slot }));
                        }
                        args.push(place(slot, value)?);
                    }
                }
                (Rule::OneOf(allowed), Arg::FromExecute { .. }) => {
                    let value = given.next().ok_or_else(missing)?;
                    if !allowed.iter().any(|one| value.matches_sqlgate_value(one)) {
                        return Err(map_denied(Denied::Value { slot }));
                    }
                    args.push(place(slot, value.clone())?);
                }
                (Rule::FixedList(_), Arg::List(values)) => args.extend(values.iter().map(BindValue::from_sqlgate_value)),
                (Rule::Set(_), Arg::Value(value)) => {
                    // The value of the token takes the place of what the client sent.
                    given.next().ok_or_else(missing)?;
                    args.push(place(slot, BindValue::from_sqlgate_value(value))?);
                }
                (_, Arg::Value(value)) => args.push(BindValue::from_sqlgate_value(value)),
                (_, Arg::FromExecute { check }) => {
                    let value = given.next().ok_or_else(missing)?;
                    // A value that has to be the one of the token is taken from the token.
                    let value = match check {
                        Some(expected) if !value.matches_sqlgate_value(expected) => return Err(map_denied(Denied::Bind { slot })),
                        Some(expected) => BindValue::from_sqlgate_value(expected),
                        None => value.clone(),
                    };
                    args.push(place(slot, value)?);
                }
                // A call carries a list as one text.
                (_, Arg::List(_)) => return Err(map_denied(Denied::Shape)),
            }
            sizes.push(args.len() - before);
        }
        let entry = approved.entry;
        let given = entry.gives.as_ref().map(|gives| given::Given::new(Arc::clone(gives), &entry.template, &sizes));
        Ok(Resolved {
            id: approved.entry.id.clone(),
            handle: approved.entry.handle.clone(),
            sql: gives::with_marks(entry.gives.as_ref().map_or(entry.template.as_str(), |gives| gives.sql()), &sizes),
            args,
            given,
            kind: approved.entry.kind,
            tables: entry.gives.as_ref().map_or_else(|| resultcache::tables_of(&entry.template), |gives| gives.tables()),
            personal: approved.entry.rules.iter().any(|rule| matches!(rule, Rule::Set(_) | Rule::Check(_))),
        })
    }

    /// Answers the body of a `POST /_azl/sql` of the visitor `visitor`, whose token the caller has verified.
    #[must_use]
    pub fn handle_http(&self, body: &[u8], visitor: &VisitorClaims) -> RelayHttpResponse {
        let answer = RelayRequest::from_json_bytes(body)
            .inspect_err(|error| {
                let _ = self.note("-", "unknown", Decision::Deny, error.code(), 0);
            })
            .and_then(|req| self.execute(&req, visitor));
        match answer {
            Ok((result, cached)) => RelayHttpResponse::json(200, &result.to_json(cached), None),
            Err(error) => RelayHttpResponse::from_error(&error),
        }
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.flush_audit();
    }
}

fn map_denied(denied: Denied) -> RelayError {
    let code = denied.code();
    let message = match denied {
        Denied::Tokenize(r) => r.to_string(),
        Denied::Unknown => "statement is not in the allowlist".to_string(),
        Denied::UnknownHandle => "statement handle is not registered".to_string(),
        Denied::TextOff => "raw SQL text is disabled; use statement handles".to_string(),
        Denied::Disabled => "statement is disabled".to_string(),
        Denied::Shape => "handle call argument count or shape mismatch".to_string(),
        Denied::Fixed { slot } => format!("fixed literal at slot {} cannot be changed", slot + 1),
        Denied::Value { slot } => format!("value {} is none of the ones this statement takes", slot + 1),
        Denied::Bind { slot } => format!("value at slot {} does not match visitor claim", slot + 1),
        Denied::NoClaim { claim } => format!("required visitor claim {claim} is missing"),
    };
    RelayError::Denied { code, message }
}

#[cfg(test)]
#[path = "relay_test.rs"]
mod tests;
#[cfg(test)]
#[path = "db_test.rs"]
mod db_tests;

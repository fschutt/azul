//! Per-site SQL relay: allowlist enforcement, token claim binding, result cache, burst queue,
//! backend execution (libSQL Hrana v2, pure-std MySQL v10, or mock), row cap & secret-column
//! stripping, hash-chained audit logging, `/_azl/sql` HTTP handler, and Unix domain socket server.
//!
//! No `unsafe`, no `tokio`, no `ring`, and no raw SQL or secret values in errors/logs/audit.

pub mod audit;
pub mod backend;
pub mod libsql;
pub mod mysql;
pub mod store;

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Condvar, Mutex, PoisonError, RwLock,
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::{json, Value as Json};

use crate::sqlgate::{
    allowlist::{statement_id, Allowlist, Arg, Denied, Kind},
    burst::{self, Admit, Lane},
    classify::{self, Classifier, Subject},
    normalize::{normalize, Dialect, Limits as NormLimits, Value as SqlValue},
    resultcache::{self, Tables},
};

use self::{
    audit::{AuditEvent, AuditLog, Decision},
    backend::{BackendConfig, BindValue, DbPool, QueryResult, RelayError, SqlBackend},
    libsql::LibSqlBackend,
    mysql::MySqlBackend,
    store::{RelayConfig, RelayMode, WritePolicy},
};

/// Maximum JSON request body accepted by `/_azl/sql` and the Unix socket server (256 KiB).
pub const MAX_REQUEST_BYTES: usize = 256 * 1024;
/// Maximum HTTP header block accepted on the Unix socket server (32 KiB).
const MAX_HEADER_BYTES: usize = 32 * 1024;
/// Maximum concurrent Unix socket worker threads.
const MAX_UNIX_CONNS: usize = 64;
/// Default socket read/write timeout.
const SOCKET_IO_TIMEOUT: Duration = Duration::from_secs(10);

/// Pre-verified visitor identity and claims bound to one request.
#[derive(Clone, Debug, Default)]
pub struct VisitorClaims {
    /// Opaque visitor token (hashed via `resultcache::scope_of` before use in caches/limiters).
    pub token: Vec<u8>,
    /// Verified claim values available to `Rule::Set` and `Rule::Check`.
    pub claims: BTreeMap<String, SqlValue>,
    /// Optional claim flag/name for `WritePolicy::Claim`.
    pub can_write: bool,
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

/// Decoded JSON request to `/_azl/sql` or the Unix relay socket.
#[derive(Clone, Debug, Default)]
pub struct RelayRequest {
    pub handle: Option<String>,
    pub sql: Option<String>,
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
        let handle = match obj.get("handle") {
            None | Some(Json::Null) => None,
            Some(Json::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
            Some(_) => return Err(RelayError::BadRequest("handle must be a non-empty string".to_string())),
        };
        let sql = match obj.get("sql") {
            None | Some(Json::Null) => None,
            Some(Json::String(s)) if !s.trim().is_empty() => Some(s.clone()),
            Some(_) => return Err(RelayError::BadRequest("sql must be a non-empty string".to_string())),
        };
        if handle.is_none() && sql.is_none() {
            return Err(RelayError::BadRequest("request must include handle or sql".to_string()));
        }
        if handle.is_some() && sql.is_some() {
            return Err(RelayError::BadRequest("request must include handle or sql, not both".to_string()));
        }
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
        Ok(RelayRequest { handle, sql, args, alias })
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
            "message": err.to_string(),
        });
        RelayHttpResponse::json(err.http_status(), &body, err.retry_after_s())
    }
}

struct GateState {
    gate: burst::Gate,
    ready: HashSet<u64>,
    expired: HashMap<u64, u64>,
}

struct RateState {
    /// Per-token-scope timestamps (ms since relay start) in the 10-second sliding window.
    windows: HashMap<Vec<u8>, VecDeque<u64>>,
    /// Per-token-scope active in-flight counts.
    active: HashMap<Vec<u8>, usize>,
    /// Per-token-scope first-seen timestamp (ms) for session lifetime enforcement.
    sessions: HashMap<Vec<u8>, u64>,
}

impl RateState {
    fn new() -> RateState {
        RateState { windows: HashMap::new(), active: HashMap::new(), sessions: HashMap::new() }
    }
}

/// Active per-site SQL relay instance.
pub struct Relay {
    config: RelayConfig,
    allow_unlisted_text: bool,
    allowlist: RwLock<Allowlist>,
    disabled: RwLock<HashSet<String>>,
    classifier: Mutex<Classifier>,
    backend: Arc<dyn SqlBackend>,
    gate: Mutex<GateState>,
    gate_wake: Condvar,
    cache: Mutex<resultcache::Cache>,
    rate: Mutex<RateState>,
    audit: Option<Arc<AuditLog>>,
    start: Instant,
    wall_clock: Box<dyn Fn() -> u64 + Send + Sync>,
}

struct ActiveGuard<'a> {
    rate: &'a Mutex<RateState>,
    scope: Vec<u8>,
}

impl Drop for ActiveGuard<'_> {
    fn drop(&mut self) {
        let mut st = self.rate.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = st.active.get_mut(&self.scope) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                st.active.remove(&self.scope);
            }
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

/// Builds a pooled [`SqlBackend`] from a parsed [`BackendConfig`].
///
/// # Errors
///
/// Returns [`RelayError::BadConfig`] for `BackendConfig::Mock` without a supplied backend, or connection errors on first use.
pub fn build_pool(cfg: &BackendConfig, pool_max: usize) -> Result<Arc<DbPool>, RelayError> {
    let kind = cfg.kind();
    let cfg_cloned = cfg.clone();
    let timeout = match &cfg_cloned {
        BackendConfig::LibSql { timeout, .. } | BackendConfig::MySql { timeout, .. } => *timeout,
        BackendConfig::Mock => return Err(RelayError::BadConfig("mock backend requires Relay::new with an explicit SqlBackend".to_string())),
    };
    let factory: backend::BackendFactory = Box::new(move || match &cfg_cloned {
        BackendConfig::LibSql { url, auth_token, allow_private, timeout } => {
            let client = LibSqlBackend::connect(url, auth_token.clone(), *allow_private, *timeout)?;
            Ok(Box::new(client) as Box<dyn SqlBackend>)
        }
        BackendConfig::MySql { host, port, user, password, database, tls, timeout } => {
            let client = MySqlBackend::connect(host, *port, user, password.clone(), database.as_deref(), tls, *timeout)?;
            Ok(Box::new(client) as Box<dyn SqlBackend>)
        }
        BackendConfig::Mock => Err(RelayError::BadConfig("mock backend cannot be pooled by factory".to_string())),
    });
    Ok(Arc::new(DbPool::new(kind, pool_max, timeout, factory)))
}

impl Relay {
    /// Creates a new [`Relay`] with an explicit backend, allowlist, and optional audit log.
    #[must_use]
    pub fn new(
        config: RelayConfig,
        allowlist: Allowlist,
        backend: Arc<dyn SqlBackend>,
        audit: Option<Arc<AuditLog>>,
    ) -> Relay {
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
            allow_unlisted_text: false,
            allowlist: RwLock::new(allowlist),
            disabled: RwLock::new(HashSet::new()),
            classifier: Mutex::new(Classifier::new(classify::Mode::Quick, classify::Limits::default())),
            backend,
            gate: Mutex::new(GateState { gate: burst::Gate::new(gate_settings), ready: HashSet::new(), expired: HashMap::new() }),
            gate_wake: Condvar::new(),
            cache: Mutex::new(resultcache::Cache::new(cache_settings)),
            rate: Mutex::new(RateState::new()),
            audit,
            start: Instant::now(),
            wall_clock: Box::new(crate::clock::now),
        }
    }

    /// Enables pass-through text mode for unmodified apps (e.g. WordPress) while still enforcing
    /// normalizer checks, classifier hard-deny rules, disabled deny-list, limits, row cap, and audit.
    #[must_use]
    pub fn with_unlisted_text(mut self, allow: bool) -> Relay {
        self.allow_unlisted_text = allow;
        self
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

    /// Adds a statement ID to the runtime deny-list immediately (takes effect for all subsequent queries).
    pub fn disable_statement(&self, id: &str) {
        self.disabled.write().unwrap_or_else(PoisonError::into_inner).insert(id.to_string());
        self.allowlist.write().unwrap_or_else(PoisonError::into_inner).disable(id);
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

    fn now_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    fn record_audit(&self, stmt: &str, kind: &str, decision: Decision, reason: &str, rows: u64) {
        if let Some(log) = &self.audit {
            let ts = (self.wall_clock)();
            let _ = log.append(
                &AuditEvent {
                    site: self.config.site.clone(),
                    alias: self.config.alias.clone(),
                    stmt: stmt.to_string(),
                    kind: kind.to_string(),
                    decision,
                    reason: reason.to_string(),
                    rows,
                },
                ts,
            );
        }
    }

    fn check_limits_and_session(&self, scope: &[u8], now_ms: u64) -> Result<ActiveGuard<'_>, RelayError> {
        let mut st = self.rate.lock().unwrap_or_else(PoisonError::into_inner);
        // Session lifetime check (only enforced for non-empty visitor tokens).
        if scope != resultcache::scope_of(&[]) {
            let life_ms = self.config.session_life_s.saturating_mul(1_000);
            let started = *st.sessions.entry(scope.to_vec()).or_insert(now_ms);
            if now_ms.saturating_sub(started) >= life_ms {
                return Err(RelayError::Denied {
                    code: "AZ_SESSION_EXPIRED",
                    message: "visitor token session lifetime exceeded".to_string(),
                });
            }
        }
        // Concurrency per token.
        let active_now = st.active.get(scope).copied().unwrap_or(0);
        if active_now >= self.config.conns_per_token {
            return Err(RelayError::RateLimited { retry_after_s: 1 });
        }
        // Statements per 10-second sliding window.
        let window_ms = 10_000u64;
        let deque = st.windows.entry(scope.to_vec()).or_default();
        while deque.front().is_some_and(|ts| now_ms.saturating_sub(*ts) >= window_ms) {
            deque.pop_front();
        }
        if deque.len() as u64 >= self.config.stmts_per_10s {
            return Err(RelayError::RateLimited { retry_after_s: 1 });
        }
        deque.push_back(now_ms);
        *st.active.entry(scope.to_vec()).or_insert(0) += 1;
        // Keep maps bounded so anonymous/churning tokens cannot exhaust memory.
        if st.windows.len() > 8_192 {
            st.windows.retain(|_, q| q.back().is_some_and(|ts| now_ms.saturating_sub(*ts) < window_ms));
        }
        if st.sessions.len() > 16_384 {
            let life_ms = self.config.session_life_s.saturating_mul(1_000);
            st.sessions.retain(|_, ts| now_ms.saturating_sub(*ts) < life_ms);
        }
        Ok(ActiveGuard { rate: &self.rate, scope: scope.to_vec() })
    }

    fn check_write_policy(&self, kind: Kind, visitor: &VisitorClaims) -> Result<(), RelayError> {
        if kind != Kind::Write {
            return Ok(());
        }
        match self.config.who_may_write {
            WritePolicy::Any => Ok(()),
            WritePolicy::ReadOnly => Err(RelayError::Denied {
                code: "AZ_DENIED_WRITE",
                message: "relay is configured read-only".to_string(),
            }),
            WritePolicy::Authenticated if !visitor.token.is_empty() => Ok(()),
            WritePolicy::Authenticated => Err(RelayError::Denied {
                code: "AZ_DENIED_WRITE",
                message: "writes require a visitor token".to_string(),
            }),
            WritePolicy::Claim if visitor.can_write || visitor.claim(&self.config.write_claim).is_some() => Ok(()),
            WritePolicy::Claim => Err(RelayError::Denied {
                code: "AZ_DENIED_WRITE",
                message: "visitor token lacks write permission".to_string(),
            }),
        }
    }

    fn acquire_gate(&self, lane: Lane) -> Result<TicketGuard<'_>, RelayError> {
        let now_ms = self.now_ms();
        let mut gs = self.gate.lock().unwrap_or_else(PoisonError::into_inner);
        match gs.gate.admit(lane, now_ms) {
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

    /// Executes one relay request through the full security, caching, burst-gating, and audit pipeline.
    ///
    /// # Errors
    ///
    /// Returns a redacted [`RelayError`] with appropriate HTTP status and `Retry-After`.
    pub fn execute(&self, req: &RelayRequest, visitor: &VisitorClaims) -> Result<(QueryResult, bool), RelayError> {
        if let Some(alias) = &req.alias {
            if alias != &self.config.alias {
                return Err(RelayError::BadRequest(format!("unknown relay alias {alias:?}")));
            }
        }
        let scope = visitor.scope_key();
        let now_ms = self.now_ms();
        let _active_guard = match self.check_limits_and_session(&scope, now_ms) {
            Ok(g) => g,
            Err(err) => {
                let dec = if matches!(err, RelayError::RateLimited { .. } | RelayError::Busy { .. }) { Decision::Busy } else { Decision::Deny };
                let stmt_ref = req.handle.as_deref().unwrap_or("text");
                self.record_audit(stmt_ref, "unknown", dec, err.code(), 0);
                return Err(err);
            }
        };

        // Step 1: Allowlist check (handle or text) + runtime disabled check + claim bind resolution.
        let (stmt_audit_id, exec_sql, exec_args, kind, tables) = self.resolve_statement(req, visitor).inspect_err(|err| {
            let stmt_ref = req.handle.as_deref().unwrap_or("text");
            self.record_audit(stmt_ref, "unknown", Decision::Deny, err.code(), 0);
        })?;

        // Step 2: Runtime deny-list check (handles both handle-mode and unlisted text-mode IDs).
        if self.disabled.read().unwrap_or_else(PoisonError::into_inner).contains(&stmt_audit_id) {
            let err = RelayError::Denied { code: "AZ_DENIED_DISABLED", message: "statement is disabled".to_string() };
            self.record_audit(&stmt_audit_id, kind.word(), Decision::Deny, err.code(), 0);
            return Err(err);
        }

        // Step 3: Write policy check.
        if let Err(err) = self.check_write_policy(kind, visitor) {
            self.record_audit(&stmt_audit_id, kind.word(), Decision::Deny, err.code(), 0);
            return Err(err);
        }

        // Session settings (e.g. SET NAMES utf8mb4) are answered directly without hitting the database.
        if kind == Kind::Session {
            self.record_audit(&stmt_audit_id, kind.word(), Decision::Allow, "AZ_OK_SESSION", 0);
            return Ok((QueryResult::empty_ok(0, None), false));
        }

        // Step 4: Result cache lookup for reads (scoped by visitor token digest).
        let cache_key = if kind == Kind::Read {
            let encoded_scope = scope.as_slice();
            let arg_bufs: Vec<Vec<u8>> = exec_args.iter().map(BindValue::cache_bytes).collect();
            let mut slices: Vec<&[u8]> = Vec::with_capacity(arg_bufs.len() + 1);
            slices.push(encoded_scope);
            for b in &arg_bufs {
                slices.push(b.as_slice());
            }
            resultcache::key_of(&stmt_audit_id, &slices)
        } else {
            None
        };
        if let Some(key) = &cache_key {
            let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            if let resultcache::Lookup::Hit(bytes) = cache.get(key, self.now_ms()) {
                if let Ok(json_val) = serde_json::from_slice::<Json>(bytes) {
                    if let Ok(result) = QueryResult::from_json(&json_val) {
                        let rows = result.rows.len() as u64;
                        self.record_audit(&stmt_audit_id, kind.word(), Decision::Allow, "AZ_OK_CACHE", rows);
                        return Ok((result, true));
                    }
                }
            }
        }

        // Step 5: Burst gate admission (write-first FIFO, 503 + Retry-After on overflow/deadline).
        let lane = match kind {
            Kind::Read | Kind::Session => Lane::Read,
            Kind::Write => Lane::Write,
        };
        let _ticket = match self.acquire_gate(lane) {
            Ok(t) => t,
            Err(err) => {
                self.record_audit(&stmt_audit_id, kind.word(), Decision::Busy, err.code(), 0);
                return Err(err);
            }
        };

        // Step 6: Execute against backend with structured parameterized args.
        let mut result = match self.backend.execute(&exec_sql, &exec_args, self.config.row_cap) {
            Ok(r) => r,
            Err(err) => {
                let dec = if matches!(err, RelayError::Busy { .. }) { Decision::Busy } else { Decision::Error };
                self.record_audit(&stmt_audit_id, kind.word(), dec, err.code(), 0);
                return Err(err);
            }
        };

        // Step 7: Enforce row cap & strip secret columns.
        result.apply_row_cap(self.config.row_cap);
        result.strip_secret_columns(&self.config.secret_columns);

        // Step 8: Store reads in result cache or invalidate affected tables on write.
        {
            let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            match kind {
                Kind::Read => {
                    if let Some(key) = &cache_key {
                        if let Ok(bytes) = serde_json::to_vec(&result.to_json(false)) {
                            cache.put(key, &bytes, &tables, self.now_ms());
                        }
                    }
                }
                Kind::Write => {
                    cache.write(&tables);
                }
                Kind::Session => {}
            }
        }

        // Step 9: Append hash-chained audit entry (using statement id/handle, never raw SQL).
        let row_count = result.rows.len() as u64;
        self.record_audit(&stmt_audit_id, kind.word(), Decision::Allow, "AZ_OK", row_count);
        Ok((result, false))
    }

    fn resolve_statement(
        &self,
        req: &RelayRequest,
        visitor: &VisitorClaims,
    ) -> Result<(String, String, Vec<BindValue>, Kind, Tables), RelayError> {
        let claims_fn = |name: &str| visitor.claim(name);
        if let Some(handle) = &req.handle {
            let marks = if req.args.is_empty() {
                String::new()
            } else {
                vec!["?"; req.args.len()].join(", ")
            };
            let call_sql = format!("CALL az_{handle}({marks})");
            let list = self.allowlist.read().unwrap_or_else(PoisonError::into_inner);
            let approved = list.check_text(&call_sql, Dialect::default(), NormLimits::default(), &claims_fn).map_err(map_denied)?;
            let mut exec_args = Vec::with_capacity(approved.args.len());
            let mut client_iter = req.args.iter();
            for (slot_idx, (rule, arg)) in approved.entry.rules.iter().zip(&approved.args).enumerate() {
                match (rule, arg) {
                    (crate::sqlgate::allowlist::Rule::Fixed(_), Arg::Value(v)) => {
                        exec_args.push(BindValue::from_sqlgate_value(v));
                    }
                    (crate::sqlgate::allowlist::Rule::Set(_), Arg::Value(v)) => {
                        // Consume the client slot and replace it with the token claim value.
                        let _ = client_iter.next();
                        exec_args.push(BindValue::from_sqlgate_value(v));
                    }
                    (_, Arg::FromExecute { check: None }) => {
                        let client_val = client_iter
                            .next()
                            .ok_or_else(|| RelayError::BadRequest("missing argument for statement".to_string()))?;
                        exec_args.push(client_val.clone());
                    }
                    (_, Arg::FromExecute { check: Some(expected) }) => {
                        let client_val = client_iter
                            .next()
                            .ok_or_else(|| RelayError::BadRequest("missing bound argument for statement".to_string()))?;
                        if !client_val.matches_sqlgate_value(expected) {
                            return Err(RelayError::Denied {
                                code: "AZ_DENIED_BIND",
                                message: format!("argument at slot {} does not match visitor claim", slot_idx + 1),
                            });
                        }
                        exec_args.push(client_val.clone());
                    }
                    (_, Arg::Value(v)) => exec_args.push(BindValue::from_sqlgate_value(v)),
                    (_, Arg::List(vs)) => {
                        for v in vs {
                            exec_args.push(BindValue::from_sqlgate_value(v));
                        }
                    }
                }
            }
            let tables = resultcache::tables_of(&approved.entry.template);
            return Ok((
                approved.entry.id.clone(),
                approved.entry.template.clone(),
                exec_args,
                approved.entry.kind,
                tables,
            ));
        }

        let sql = req.sql.as_deref().ok_or_else(|| RelayError::BadRequest("missing sql".to_string()))?;
        let norm = normalize(sql, Dialect::default(), NormLimits::default()).map_err(|r| RelayError::Denied {
            code: r.code(),
            message: r.to_string(),
        })?;
        // Always enforce classifier hard-deny rules (DROP, GRANT, INTO OUTFILE, system schemas, etc.).
        if let classify::Outcome::Decided(dec) = self.classifier.lock().unwrap_or_else(PoisonError::into_inner).decide(Subject::Sql(sql)) {
            if matches!(dec.source, classify::Source::Hard(_)) {
                let code = match dec.source {
                    classify::Source::Hard(c) => c,
                    _ => "AZ_DENIED_HARD",
                };
                return Err(RelayError::Denied { code, message: dec.reason });
            }
        }
        let check_res = {
            let list = self.allowlist.read().unwrap_or_else(PoisonError::into_inner);
            match list.check(&norm, &claims_fn) {
                Ok(approved) => {
                    let mut exec_args = Vec::with_capacity(approved.args.len());
                    let mut client_iter = req.args.iter();
                    for (slot_idx, (arg, slot)) in approved.args.iter().zip(&norm.slots).enumerate() {
                        match arg {
                            Arg::Value(v) => {
                                // Consume a client arg when the template had a `?` placeholder replaced by Rule::Set.
                                if matches!(slot, crate::sqlgate::normalize::Slot::Param) {
                                    let _ = client_iter.next();
                                }
                                exec_args.push(BindValue::from_sqlgate_value(v));
                            }
                            Arg::List(vs) => {
                                for v in vs {
                                    exec_args.push(BindValue::from_sqlgate_value(v));
                                }
                            }
                            Arg::FromExecute { check: None } => {
                                let client_val = client_iter
                                    .next()
                                    .ok_or_else(|| RelayError::BadRequest("missing argument for statement".to_string()))?;
                                exec_args.push(client_val.clone());
                            }
                            Arg::FromExecute { check: Some(expected) } => {
                                let client_val = client_iter
                                    .next()
                                    .ok_or_else(|| RelayError::BadRequest("missing bound argument for statement".to_string()))?;
                                if !client_val.matches_sqlgate_value(expected) {
                                    return Err(RelayError::Denied {
                                        code: "AZ_DENIED_BIND",
                                        message: format!("argument at slot {} does not match visitor claim", slot_idx + 1),
                                    });
                                }
                                exec_args.push(client_val.clone());
                            }
                        }
                    }
                    let tables = resultcache::tables_of(&approved.entry.template);
                    Ok((
                        approved.entry.id.clone(),
                        approved.entry.template.clone(),
                        exec_args,
                        approved.entry.kind,
                        tables,
                    ))
                }
                Err(denied) => Err(denied),
            }
        };
        match check_res {
            Ok(ok) => Ok(ok),
            Err(Denied::Unknown) if self.config.mode == RelayMode::Text && self.allow_unlisted_text => {
                // Unmodified-app text mode: execute normalized template with bound values (never raw multi-statement).
                let id = statement_id(&norm.template);
                let kind = Kind::guess(&norm.template);
                let mut exec_args = Vec::with_capacity(norm.slots.len());
                let mut client_iter = req.args.iter();
                for slot in &norm.slots {
                    match slot {
                        crate::sqlgate::normalize::Slot::One(v) => exec_args.push(BindValue::from_sqlgate_value(v)),
                        crate::sqlgate::normalize::Slot::Param => {
                            let val = client_iter
                                .next()
                                .ok_or_else(|| RelayError::BadRequest("missing argument for statement".to_string()))?;
                            exec_args.push(val.clone());
                        }
                        crate::sqlgate::normalize::Slot::List(vs) => {
                            for v in vs {
                                exec_args.push(BindValue::from_sqlgate_value(v));
                            }
                        }
                    }
                }
                let tables = resultcache::tables_of(&norm.template);
                Ok((id, norm.template, exec_args, kind, tables))
            }
            Err(denied) => Err(map_denied(denied)),
        }
    }

    /// Handles an HTTP request for `/_azl/sql`.
    #[must_use]
    pub fn handle_http(
        &self,
        method: &str,
        path: &str,
        _headers: &[(String, String)],
        body: &[u8],
        visitor: &VisitorClaims,
    ) -> RelayHttpResponse {
        let clean_path = path.split('?').next().unwrap_or(path);
        if clean_path != "/_azl/sql" {
            return RelayHttpResponse::json(404, &json!({ "error": "AZ_NOT_FOUND", "message": "not found" }), None);
        }
        if !method.eq_ignore_ascii_case("POST") {
            return RelayHttpResponse::json(405, &json!({ "error": "AZ_METHOD_NOT_ALLOWED", "message": "use POST /_azl/sql" }), None);
        }
        let req = match RelayRequest::from_json_bytes(body) {
            Ok(req) => req,
            Err(err) => return RelayHttpResponse::from_error(&err),
        };
        match self.execute(&req, visitor) {
            Ok((result, cached)) => RelayHttpResponse::json(200, &result.to_json(cached), None),
            Err(err) => RelayHttpResponse::from_error(&err),
        }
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
        Denied::Bind { slot } => format!("value at slot {} does not match visitor claim", slot + 1),
        Denied::NoClaim { claim } => format!("required visitor claim {claim} is missing"),
    };
    RelayError::Denied { code, message }
}

struct ActiveUnixCount(Arc<AtomicUsize>);

impl Drop for ActiveUnixCount {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Runs the per-site relay Unix domain socket server until `stop` becomes true.
///
/// Accepts three unambiguous framings on each connection:
/// 1. 4-byte big-endian length-prefixed JSON (`first_byte < 0x10`) -> responds with 4-byte BE length-prefixed JSON.
/// 2. Newline-delimited JSON (`first_byte == b'{'`) -> responds with JSON + `\n`.
/// 3. Minimal HTTP/1.1 (`POST /_azl/sql ...`) -> responds with HTTP/1.1 JSON response.
///
/// # Errors
///
/// Returns a readable sentence if another process already listens on `socket_path` or binding fails.
pub fn serve_unix_socket(socket_path: &Path, relay: Arc<Relay>, stop: Arc<AtomicBool>) -> Result<(), String> {
    if let Some(parent) = socket_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    if socket_path.exists() {
        if UnixStream::connect(socket_path).is_ok() {
            return Err(format!("{} is already in use by another relay", socket_path.display()));
        }
        fs::remove_file(socket_path).map_err(|e| format!("{}: cannot remove stale socket: {e}", socket_path.display()))?;
    }
    let listener = UnixListener::bind(socket_path).map_err(|e| format!("{}: {e}", socket_path.display()))?;
    let _ = fs::set_permissions(socket_path, fs::Permissions::from_mode(0o660));
    let _ = listener.set_nonblocking(true);

    let active = Arc::new(AtomicUsize::new(0));
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                if active.load(Ordering::SeqCst) >= MAX_UNIX_CONNS {
                    drop(stream);
                    continue;
                }
                active.fetch_add(1, Ordering::SeqCst);
                let counter = ActiveUnixCount(Arc::clone(&active));
                let relay_cloned = Arc::clone(&relay);
                let _ = thread::Builder::new().name("azl-relay-conn".to_string()).spawn(move || {
                    let _counter = counter;
                    handle_unix_connection(stream, &relay_cloned);
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(_) => {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
    let _ = fs::remove_file(socket_path);
    Ok(())
}

fn handle_unix_connection(mut stream: UnixStream, relay: &Relay) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(SOCKET_IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(SOCKET_IO_TIMEOUT));

    let mut first = [0u8; 1];
    if stream.read_exact(&mut first).is_err() {
        return;
    }
    if first[0] < 0x10 {
        // 4-byte BE length-prefixed JSON frame.
        let mut rest_len = [0u8; 3];
        if stream.read_exact(&mut rest_len).is_err() {
            return;
        }
        let len = u32::from_be_bytes([first[0], rest_len[0], rest_len[1], rest_len[2]]) as usize;
        if len == 0 || len > MAX_REQUEST_BYTES {
            let err_bytes = serde_json::to_vec(&json!({ "error": "AZ_BAD_REQUEST", "message": "invalid frame size" })).unwrap_or_default();
            let _ = write_len_prefixed(&mut stream, &err_bytes);
            return;
        }
        let mut body = vec![0u8; len];
        if stream.read_exact(&mut body).is_err() {
            return;
        }
        let resp = dispatch_socket_json(relay, &body, &VisitorClaims::anonymous());
        let _ = write_len_prefixed(&mut stream, &resp.body);
    } else if first[0] == b'{' {
        // Newline-delimited JSON.
        let mut line = Vec::with_capacity(256);
        line.push(b'{');
        let Ok(cloned) = stream.try_clone() else { return };
        let mut reader = BufReader::new(cloned);
        // Read capped until newline or EOF.
        let mut buf = Vec::new();
        if reader.by_ref().take((MAX_REQUEST_BYTES) as u64).read_until(b'\n', &mut buf).is_err() {
            return;
        }
        line.extend_from_slice(&buf);
        let trimmed = trim_ascii(&line);
        let resp = dispatch_socket_json(relay, trimmed, &VisitorClaims::anonymous());
        let _ = stream.write_all(&resp.body);
        let _ = stream.write_all(b"\n");
        let _ = stream.flush();
    } else {
        // Minimal HTTP/1.1.
        handle_unix_http(first[0], &mut stream, relay);
    }
}

fn write_len_prefixed(stream: &mut UnixStream, bytes: &[u8]) -> std::io::Result<()> {
    let len = (bytes.len() as u32).to_be_bytes();
    stream.write_all(&len)?;
    stream.write_all(bytes)?;
    stream.flush()
}

fn trim_ascii(bytes: &[u8]) -> &[u8] {
    let start = bytes.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(bytes.len());
    let end = bytes.iter().rposition(|b| !b.is_ascii_whitespace()).map_or(start, |i| i + 1);
    &bytes[start..end]
}

fn dispatch_socket_json(relay: &Relay, body: &[u8], base_visitor: &VisitorClaims) -> RelayHttpResponse {
    // Allow optional "token" string inside Unix socket JSON for per-visitor cache/rate scoping.
    let mut visitor = base_visitor.clone();
    if let Ok(Json::Object(map)) = serde_json::from_slice::<Json>(body) {
        if let Some(Json::String(tok)) = map.get("token") {
            visitor.token = tok.as_bytes().to_vec();
        }
    }
    relay.handle_http("POST", "/_azl/sql", &[], body, &visitor)
}

fn handle_unix_http(first_byte: u8, stream: &mut UnixStream, relay: &Relay) {
    let Ok(cloned) = stream.try_clone() else { return };
    let mut reader = BufReader::new(cloned);
    let mut head = Vec::with_capacity(512);
    head.push(first_byte);
    let mut line = Vec::new();
    let mut content_length = 0usize;
    loop {
        line.clear();
        let Ok(n) = reader.by_ref().take(MAX_HEADER_BYTES as u64).read_until(b'\n', &mut line) else { return };
        if n == 0 {
            return;
        }
        head.extend_from_slice(&line);
        if head.len() > MAX_HEADER_BYTES {
            return;
        }
        if head.ends_with(b"\r\n\r\n") || head.ends_with(b"\n\n") {
            break;
        }
    }
    let head_str = String::from_utf8_lossy(&head);
    let mut lines = head_str.lines();
    let Some(req_line) = lines.next() else { return };
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");
    let mut headers = Vec::new();
    let mut visitor = VisitorClaims::anonymous();
    for hline in lines {
        if hline.is_empty() {
            break;
        }
        if let Some((k, v)) = hline.split_once(':') {
            let key = k.trim();
            let val = v.trim();
            if key.eq_ignore_ascii_case("content-length") {
                content_length = match val.parse::<usize>() {
                    Ok(n) if n <= MAX_REQUEST_BYTES => n,
                    _ => return,
                };
            } else if key.eq_ignore_ascii_case("x-azl-token") {
                visitor.token = val.as_bytes().to_vec();
            } else if key.eq_ignore_ascii_case("authorization") {
                if let Some(tok) = val.strip_prefix("Bearer ").or_else(|| val.strip_prefix("bearer ")) {
                    visitor.token = tok.trim().as_bytes().to_vec();
                }
            }
            headers.push((key.to_string(), val.to_string()));
        }
    }
    let mut body = vec![0u8; content_length];
    if content_length > 0 && reader.read_exact(&mut body).is_err() {
        return;
    }
    let resp = relay.handle_http(method, path, &headers, &body, &visitor);
    let reason = match resp.status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        429 => "Too Many Requests",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let mut wire = format!("HTTP/1.1 {} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n", resp.status, resp.body.len());
    for (k, v) in &resp.headers {
        wire.push_str(&format!("{k}: {v}\r\n"));
    }
    wire.push_str("\r\n");
    let _ = stream.write_all(wire.as_bytes());
    let _ = stream.write_all(&resp.body);
    let _ = stream.flush();
}

#[cfg(test)]
#[path = "relay_test.rs"]
mod tests;

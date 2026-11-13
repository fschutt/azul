//! AzCtl's own stand-in for Turso: the part of Hrana over HTTP that the stack's clients send,
//! answered from SQLite, so a shipped AzCtl runs the local stack's databases without sqld.
//!
//! The clients are azlin-proto's `hrana::Client` (the nodes, azctl, the token server, the
//! watcher) and the meet Worker's own adapter: each call is one `POST /v2/pipeline` of
//! `execute` requests, or one `batch` whose step conditions make a transaction, ending with
//! `close`. That is what this server speaks, with `sequence` and `get_autocommit` beside it, and
//! `GET /health` and `GET /v2` for the checks. A token is checked as sqld checks it with
//! `--auth-jwt-key-file`: signed by the key (EdDSA), not expired, and `"a": "ro"` only reads.
//! A token with `fine_grained_permissions` (a node's, from the environment's seed) reaches only
//! the tables it names, with the actions it names, as Turso holds a node's token to them (M10,
//! C04): SQLite's authorizer refuses the rest when the statement is prepared.
//!
//! Where it differs from Turso:
//! - SQLite underneath, not libSQL: libSQL's own SQL (vector search, `ALTER COLUMN`) is not there;
//! - no streams between requests: the baton must be null, every pipeline is a stream of its own,
//!   and a transaction it leaves open is rolled back when it ends (as when sqld closes a stream);
//! - Hrana 2 over JSON only: `/v3` and protobuf answer 404, so a v3 client falls back to v2;
//! - one pipeline at a time: a pipeline runs whole before the next one starts;
//! - no stored statements, no `describe`, and no usage counts (`rows_read`, `rows_written` are 0).
//!
//! For a test that cuts the requests of an operation (RF16, the cut matrix; test builds only):
//! `CutPlan` numbers the pipelines the stand-in receives and cuts the one a test names - the
//! database fails it, its answer is lost, or it never arrives (`Cut`) - and `serve_cuts` serves
//! the stand-in behind it.
//!
//! `azctl local-db` serves it as a process of its own (`dev up` starts it for the control plane,
//! the stack for the apps' database): `--http-listen-addr`, `--db-path` (a folder, its data in
//! [`DATA_FILE`]) or `--memory`, and `--auth-jwt-key-file`, sqld's own flags.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use base64::Engine;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::types::{Value as SqlValue, ValueRef};
use serde_json::{json, Value as Json};

/// The database file in the folder `--db-path` names.
pub const DATA_FILE: &str = "data.sqlite";

/// The longest request body it reads: a restore's batches of rows stay far below it.
const MAX_BODY: usize = 64 * 1024 * 1024;

/// How long past its expiry a token is still taken: sqld's leeway.
const LEEWAY_SECS: i64 = 60;

/// How long a statement waits for another connection's lock on the file (an operator's
/// `sqlite3` looking at it) before it fails as busy.
const BUSY_WAIT: Duration = Duration::from_secs(5);

/// One answer: its status, its content type and its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl Reply {
    fn json(status: u16, v: &Json) -> Reply {
        Reply {
            status,
            content_type: "application/json",
            body: v.to_string().into_bytes(),
        }
    }

    fn text(status: u16, text: &str) -> Reply {
        Reply {
            status,
            content_type: "text/plain; charset=utf-8",
            body: text.as_bytes().to_vec(),
        }
    }
}

/// What a handler answers: a reply, or none at all - the connection is closed with nothing sent,
/// as when a network or a process dies in the middle of a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Reply(Reply),
    /// Only a test's cut plan answers this way.
    #[cfg_attr(not(test), allow(dead_code))]
    Hangup,
}

/// What a test does to one request of an operation (ARCH28 RF16, AR1-8): the three things a
/// network and a database do to a request, and the clean case.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cut {
    /// The stand-in answers.
    Pass,
    /// The request reaches the database, whose last statement fails as a database fails: a
    /// transaction (a batch) is rolled back whole, and the independent statements of a pipeline
    /// before the failed one stay written.
    Fail,
    /// The request is run and its answer never arrives: the connection closes with nothing sent.
    Lose,
    /// The request never reaches the database: the connection closes with nothing sent.
    Drop,
}

/// The requests of a test, numbered, and the one that is cut. Only a pipeline (`POST /v2/pipeline`)
/// is a request of an operation: the version probe and the health check are not numbered, and a
/// `Tx` is one request however many statements it holds.
#[cfg(test)]
#[derive(Debug, Default)]
pub struct CutPlan {
    state: Mutex<PlanState>,
}

#[cfg(test)]
#[derive(Debug, Default)]
struct PlanState {
    /// The pipelines received since the plan was made.
    seen: usize,
    /// The ordinal (from 1) of the request to cut, and how; once.
    cut: Option<(usize, Cut)>,
    /// The cuts that fired, in order: a matrix that cut nothing proves nothing.
    fired: Vec<Cut>,
}

#[cfg(test)]
impl CutPlan {
    pub fn new() -> Arc<CutPlan> {
        Arc::new(CutPlan::default())
    }

    fn state(&self) -> std::sync::MutexGuard<'_, PlanState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How many pipelines were received since the plan was made.
    pub fn requests(&self) -> usize {
        self.state().seen
    }

    /// The `n`-th request from now on (from 1) is cut as `how` says, once. A cut already waiting
    /// is replaced.
    pub fn cut_request(&self, n: usize, how: Cut) {
        let mut st = self.state();
        let at = st.seen + n;
        st.cut = Some((at, how));
    }

    /// The cuts that fired since the plan was made, in order.
    pub fn fired(&self) -> Vec<Cut> {
        self.state().fired.clone()
    }

    /// Counts one more request and says what is done to it.
    fn next(&self) -> Cut {
        let mut st = self.state();
        st.seen += 1;
        match st.cut {
            Some((at, how)) if at == st.seen => {
                st.cut = None;
                st.fired.push(how);
                how
            }
            _ => Cut::Pass,
        }
    }
}

/// What a token lets its holder do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    ReadWrite,
    ReadOnly,
}

/// The tables a token with `fine_grained_permissions` reaches, each with the actions it may do
/// there (Turso's names: `data_read`, `data_add`, `data_update`, `data_delete`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Grants {
    tables: BTreeMap<String, Vec<String>>,
}

impl Grants {
    /// The claim's rules, `[{"t": [tables], "a": [actions]}, ...]`; a claim of another shape is
    /// no token this stand-in takes.
    pub(crate) fn from_claim(claim: &Json) -> Result<Grants, String> {
        let bad = || {
            "Authentication failed: the token's fine_grained_permissions do not read".to_string()
        };
        let mut g = Grants::default();
        for rule in claim.as_array().ok_or_else(bad)? {
            let names = |k: &str| -> Result<Vec<String>, String> {
                rule.get(k)
                    .and_then(Json::as_array)
                    .ok_or_else(bad)?
                    .iter()
                    .map(|v| v.as_str().map(String::from).ok_or_else(bad))
                    .collect()
            };
            let actions = names("a")?;
            for t in names("t")? {
                let held = g.tables.entry(t).or_default();
                for a in &actions {
                    if !held.contains(a) {
                        held.push(a.clone());
                    }
                }
            }
        }
        Ok(g)
    }

    fn allows(&self, table: &str, action: &str) -> bool {
        self.tables
            .get(table)
            .is_some_and(|a| a.iter().any(|x| x == action))
    }

    /// Whether a statement may do `what` (an authorizer's question while SQLite prepares it):
    /// its reads and writes only on the tables the token names, with their actions; never a
    /// change of the schema. What a trigger or a view of the schema does on its own counts as the
    /// schema's, and SQLite's own tables are everyone's.
    pub(crate) fn decide(
        &self,
        what: AuthAction<'_>,
        accessor: Option<&str>,
    ) -> Result<(), String> {
        if accessor.is_some() {
            return Ok(());
        }
        let need = |table: &str, action: &str| -> Result<(), String> {
            if table.starts_with("sqlite_") || self.allows(table, action) {
                Ok(())
            } else {
                Err(format!(
                    "Authorization forbidden: the token may not {action} on the table {table}"
                ))
            }
        };
        match what {
            AuthAction::Read { table_name, .. } => need(table_name, "data_read"),
            // a table read without a column (`count(*)`): SQLite names no column
            AuthAction::Unknown {
                code: rusqlite::ffi::SQLITE_READ,
                arg1: Some(table_name),
                ..
            } => need(table_name, "data_read"),
            AuthAction::Insert { table_name, .. } => need(table_name, "data_add"),
            AuthAction::Update { table_name, .. } => need(table_name, "data_update"),
            AuthAction::Delete { table_name, .. } => need(table_name, "data_delete"),
            AuthAction::Select
            | AuthAction::Function { .. }
            | AuthAction::Transaction { .. }
            | AuthAction::Savepoint { .. }
            | AuthAction::Recursive
            | AuthAction::Pragma { .. } => Ok(()),
            other => Err(format!(
                "Authorization forbidden: the token changes no schema ({other:?})"
            )),
        }
    }
}

thread_local! {
    /// Why the authorizer refused the statement being prepared on this thread: the message of
    /// its error ([`sql_error`]), which SQLite itself only calls "not authorized".
    static REFUSED: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The database and the key its tokens are signed with.
pub struct Standin {
    /// The one connection. A pipeline holds it from its first request to its last, so the
    /// transaction of one batch never interleaves with another's.
    conn: Mutex<rusqlite::Connection>,
    /// The key a token must be signed with; none: every request is let in, as sqld without a key
    /// file lets them in.
    key: Option<ed25519_dalek::VerifyingKey>,
}

impl Standin {
    /// The database in the folder `dir` (made when it is not there), or in memory without one.
    ///
    /// # Errors
    /// The folder cannot be made, or SQLite cannot open the file.
    pub fn open(
        dir: Option<&Path>,
        key: Option<ed25519_dalek::VerifyingKey>,
    ) -> anyhow::Result<Standin> {
        let conn = match dir {
            Some(d) => {
                std::fs::create_dir_all(d)?;
                let c = rusqlite::Connection::open(d.join(DATA_FILE))?;
                // sqld keeps its files in WAL mode too; the pragma answers with the mode as a row
                c.query_row("pragma journal_mode = wal", [], |_| Ok(()))?;
                c
            }
            None => rusqlite::Connection::open_in_memory()?,
        };
        conn.busy_timeout(BUSY_WAIT)?;
        Ok(Standin {
            conn: Mutex::new(conn),
            key,
        })
    }

    /// The answer to one HTTP request: `authorization` is the request's header as sent.
    pub fn handle(
        &self,
        method: &str,
        path: &str,
        authorization: Option<&str>,
        body: &[u8],
    ) -> Reply {
        let path = path.split('?').next().unwrap_or_default();
        match (method, path) {
            ("GET", "/health") => Reply::text(200, "ok"),
            ("GET", "/version") => Reply::text(200, "azctl local-db, a stand-in for Turso"),
            // the version probe of Hrana's clients
            ("GET", "/v2") => Reply::text(200, ""),
            ("POST", "/v2/pipeline") => self.pipeline_request(authorization, body, false),
            _ => Reply::text(404, "not found"),
        }
    }

    /// [`Standin::handle`] behind a `CutPlan`: the request's ordinal decides what is done to it
    /// (see `Cut`). A request that is no pipeline is answered as it is, and not numbered.
    #[cfg(test)]
    pub fn handle_planned(
        &self,
        plan: &CutPlan,
        method: &str,
        path: &str,
        authorization: Option<&str>,
        body: &[u8],
    ) -> Answer {
        let is_pipeline = method == "POST" && path.split('?').next() == Some("/v2/pipeline");
        if !is_pipeline {
            return Answer::Reply(self.handle(method, path, authorization, body));
        }
        match plan.next() {
            Cut::Pass => Answer::Reply(self.handle(method, path, authorization, body)),
            Cut::Fail => Answer::Reply(self.pipeline_request(authorization, body, true)),
            Cut::Lose => {
                // applied, and nobody hears of it
                let _applied = self.handle(method, path, authorization, body);
                Answer::Hangup
            }
            Cut::Drop => Answer::Hangup,
        }
    }

    fn pipeline_request(&self, authorization: Option<&str>, body: &[u8], fail_last: bool) -> Reply {
        let (access, grants) = match self.access(authorization) {
            Ok(a) => a,
            Err(why) => return Reply::json(401, &json!({ "error": why })),
        };
        let req: Json = match serde_json::from_slice(body) {
            Ok(v) => v,
            Err(e) => {
                return Reply::json(
                    400,
                    &json!({ "error": format!("the body is no JSON: {e}") }),
                )
            }
        };
        if req.get("baton").is_some_and(|b| !b.is_null()) {
            return Reply::json(
                400,
                &json!({ "error": "the local stand-in keeps no stream between requests: send the baton as null" }),
            );
        }
        let Some(requests) = req.get("requests").and_then(Json::as_array) else {
            return Reply::json(400, &json!({ "error": "a pipeline needs its requests" }));
        };
        let results = self.pipeline(access, grants, requests, fail_last);
        Reply::json(
            200,
            &json!({ "baton": null, "base_url": null, "results": results }),
        )
    }

    /// What the request's token allows: reads or writes, and the tables it reaches when it
    /// names them.
    fn access(&self, authorization: Option<&str>) -> Result<(Access, Option<Grants>), String> {
        let Some(key) = &self.key else {
            return Ok((Access::ReadWrite, None));
        };
        let token = authorization
            .and_then(|h| h.trim().strip_prefix("Bearer "))
            .map(str::trim)
            .ok_or("Authentication failed: a Bearer token is required")?;
        let claims = verify_jwt(token, key)?;
        let exp = claims
            .get("exp")
            .and_then(|e| e.as_i64().or_else(|| e.as_f64().map(|f| f as i64)));
        if let Some(exp) = exp {
            if exp + LEEWAY_SECS < azinit::util::now() {
                return Err("Authentication failed: the token has expired".to_string());
            }
        }
        let grants = claims
            .get("fine_grained_permissions")
            .map(Grants::from_claim)
            .transpose()?;
        let access = match claims.get("a").and_then(Json::as_str) {
            Some("ro") => Access::ReadOnly,
            _ => Access::ReadWrite,
        };
        Ok((access, grants))
    }

    /// Runs `requests` in order on the connection: one result each. With `grants`, SQLite's
    /// authorizer holds every statement of the pipeline to them. With `fail_last`, the database
    /// fails the last statement of the pipeline as a failing database does (`Cut::Fail`).
    fn pipeline(
        &self,
        access: Access,
        grants: Option<Grants>,
        requests: &[Json],
        fail_last: bool,
    ) -> Vec<Json> {
        let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let held = grants.is_some();
        if let Some(g) = grants {
            let installed = conn.authorizer(Some(move |ctx: AuthContext<'_>| {
                match g.decide(ctx.action, ctx.accessor) {
                    Ok(()) => Authorization::Allow,
                    Err(why) => {
                        REFUSED.with(|r| *r.borrow_mut() = Some(why));
                        Authorization::Deny
                    }
                }
            }));
            if let Err(e) = installed {
                let error = sql_error(&e);
                return requests
                    .iter()
                    .map(|_| json!({ "type": "error", "error": error }))
                    .collect();
            }
        }
        // the last request that carries a statement: the one a failing database fails
        let doomed = fail_last
            .then(|| {
                requests.iter().rposition(|r| {
                    matches!(
                        r.get("type").and_then(Json::as_str),
                        Some("execute" | "batch")
                    )
                })
            })
            .flatten();
        let out = requests
            .iter()
            .enumerate()
            .map(
                |(i, r)| match request(&conn, access, r, doomed == Some(i)) {
                    Ok(response) => json!({ "type": "ok", "response": response }),
                    Err(error) => json!({ "type": "error", "error": error }),
                },
            )
            .collect();
        if held {
            // the next pipeline's token is its own
            let _ = conn.authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
            REFUSED.with(|r| r.borrow_mut().take());
        }
        // the stream ends with its pipeline: what it left open goes, as when sqld closes a stream
        if !conn.is_autocommit() {
            let _ = conn.execute_batch("rollback");
        }
        out
    }
}

/// The claims of `token` when `key` signed it.
fn verify_jwt(token: &str, key: &ed25519_dalek::VerifyingKey) -> Result<Json, String> {
    let bad = |why: &str| format!("Authentication failed: {why}");
    let mut parts = token.split('.');
    let (Some(header), Some(claims), Some(sig), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(bad("the token is no JWT"));
    };
    let decode = |part: &str| -> Option<Json> {
        azlin_proto::b64url_decode(part).and_then(|b| serde_json::from_slice(&b).ok())
    };
    let alg = decode(header).and_then(|h| h.get("alg").and_then(Json::as_str).map(String::from));
    if alg.as_deref() != Some("EdDSA") {
        return Err(bad("the token is not signed with EdDSA"));
    }
    let sig = azlin_proto::b64url_decode(sig)
        .and_then(|s| ed25519_dalek::Signature::from_slice(&s).ok())
        .ok_or_else(|| bad("the token's signature does not read"))?;
    key.verify_strict(format!("{header}.{claims}").as_bytes(), &sig)
        .map_err(|_| bad("the token is not signed by this database's key"))?;
    decode(claims).ok_or_else(|| bad("the token's claims do not read"))
}

/// The key in a public key file as sqld reads it (`--auth-jwt-key-file`: PEM, an Ed25519
/// SubjectPublicKeyInfo).
///
/// # Errors
/// No PEM, or not an Ed25519 public key.
pub fn public_key_of_pem(pem: &str) -> anyhow::Result<ed25519_dalek::VerifyingKey> {
    let body: String = pem
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("-----"))
        .collect();
    let der = azlin_proto::b64_decode(&body)
        .ok_or_else(|| anyhow::anyhow!("the public key file holds no PEM"))?;
    let raw: [u8; 32] = der
        .get(der.len().saturating_sub(32)..)
        .and_then(|r| r.try_into().ok())
        .ok_or_else(|| anyhow::anyhow!("the public key file holds no Ed25519 key"))?;
    let key = ed25519_dalek::VerifyingKey::from_bytes(&raw)
        .map_err(|_| anyhow::anyhow!("the public key file holds no Ed25519 key"))?;
    // the whole file must be the key's SubjectPublicKeyInfo, not just end in 32 bytes
    anyhow::ensure!(
        azlin_proto::keys::ed::spki_der(&key) == der,
        "the public key file holds no Ed25519 public key"
    );
    Ok(key)
}

/// A Hrana error object.
fn error(message: impl Into<String>) -> Json {
    json!({ "message": message.into() })
}

/// SQLite's error as Hrana names it: SQLite's own words (the callers ask `HranaError::kind`, which
/// reads "no such table", "UNIQUE" and "duplicate column" from them in one place) and its code.
fn sql_error(e: &rusqlite::Error) -> Json {
    let code = match e.sqlite_error_code() {
        Some(rusqlite::ErrorCode::ConstraintViolation) => "SQLITE_CONSTRAINT",
        Some(rusqlite::ErrorCode::DatabaseBusy) => "SQLITE_BUSY",
        Some(rusqlite::ErrorCode::ReadOnly) => "SQLITE_READONLY",
        Some(rusqlite::ErrorCode::AuthorizationForStatementDenied) => {
            // the authorizer's reason: the table and the action the token lacks
            let why = REFUSED.with(|r| r.borrow_mut().take());
            return json!({
                "message": why.unwrap_or_else(|| e.to_string()),
                "code": "SQLITE_AUTH",
            });
        }
        _ => "SQLITE_ERROR",
    };
    json!({ "message": e.to_string(), "code": code })
}

/// The error of a statement a failing disk fails (`Cut::Fail`): not run.
fn io_failure() -> Json {
    json!({ "message": "SQLite error: disk I/O error", "code": "SQLITE_IOERR" })
}

/// One request of a pipeline: its response, or its error. With `fail`, its statement - a batch's
/// last one before its COMMIT - is failed instead of run.
fn request(
    conn: &rusqlite::Connection,
    access: Access,
    r: &Json,
    fail: bool,
) -> Result<Json, Json> {
    match r.get("type").and_then(Json::as_str) {
        Some("execute") => {
            let stmt = r
                .get("stmt")
                .ok_or_else(|| error("an execute request needs its stmt"))?;
            if fail {
                return Err(io_failure());
            }
            Ok(json!({ "type": "execute", "result": execute(conn, access, stmt)? }))
        }
        Some("batch") => {
            let steps = r
                .pointer("/batch/steps")
                .and_then(Json::as_array)
                .ok_or_else(|| error("a batch request needs its steps"))?;
            Ok(json!({ "type": "batch", "result": batch(conn, access, steps, fail) }))
        }
        Some("sequence") => {
            let sql = r
                .get("sql")
                .and_then(Json::as_str)
                .ok_or_else(|| error("a sequence needs its sql: stored statements are not supported by the local stand-in"))?;
            if access == Access::ReadOnly {
                return Err(error(
                    "Authorization forbidden: a read-only token runs no sequence here",
                ));
            }
            conn.execute_batch(sql).map_err(|e| sql_error(&e))?;
            Ok(json!({ "type": "sequence" }))
        }
        Some("get_autocommit") => {
            Ok(json!({ "type": "get_autocommit", "is_autocommit": conn.is_autocommit() }))
        }
        Some("close") => Ok(json!({ "type": "close" })),
        Some(other) => Err(error(format!(
            "the request {other} is not supported by the local stand-in for Turso"
        ))),
        None => Err(error("a request without a type")),
    }
}

/// The parameter `name` stands for: as given, else with each of SQLite's prefixes.
fn parameter(st: &rusqlite::Statement<'_>, name: &str) -> Result<Option<usize>, rusqlite::Error> {
    if let Some(i) = st.parameter_index(name)? {
        return Ok(Some(i));
    }
    for prefix in [":", "@", "$"] {
        if let Some(i) = st.parameter_index(&format!("{prefix}{name}"))? {
            return Ok(Some(i));
        }
    }
    Ok(None)
}

/// One statement: its columns, its rows, what it changed.
fn execute(conn: &rusqlite::Connection, access: Access, stmt: &Json) -> Result<Json, Json> {
    let sql = stmt.get("sql").and_then(Json::as_str).ok_or_else(|| {
        error(
            "a statement needs its sql: stored statements are not supported by the local stand-in",
        )
    })?;
    let want_rows = stmt
        .get("want_rows")
        .and_then(Json::as_bool)
        .unwrap_or(true);
    let mut st = conn.prepare(sql).map_err(|e| sql_error(&e))?;
    let readonly = st.readonly();
    if access == Access::ReadOnly && !readonly {
        return Err(json!({
            "message": "Authorization forbidden: a read-only token cannot write",
            "code": "SQLITE_AUTH",
        }));
    }
    for (i, a) in stmt
        .get("args")
        .and_then(Json::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        st.raw_bind_parameter(i + 1, to_sql(a)?)
            .map_err(|e| sql_error(&e))?;
    }
    for n in stmt
        .get("named_args")
        .and_then(Json::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let name = n.get("name").and_then(Json::as_str).unwrap_or_default();
        let index = parameter(&st, name)
            .map_err(|e| sql_error(&e))?
            .ok_or_else(|| error(format!("the statement has no parameter named {name}")))?;
        st.raw_bind_parameter(index, to_sql(n.get("value").unwrap_or(&Json::Null))?)
            .map_err(|e| sql_error(&e))?;
    }
    let cols: Vec<String> = st.column_names().into_iter().map(String::from).collect();
    let before = conn.total_changes();
    let mut rows_out: Vec<Json> = Vec::new();
    {
        let mut rows = st.raw_query();
        while let Some(row) = rows.next().map_err(|e| sql_error(&e))? {
            let mut values = Vec::with_capacity(cols.len());
            for i in 0..cols.len() {
                values.push(to_json(row.get_ref(i).map_err(|e| sql_error(&e))?));
            }
            if want_rows {
                rows_out.push(Json::Array(values));
            }
        }
    }
    // `changes` names the last INSERT, UPDATE or DELETE: only this statement's when it changed rows
    let changed = if conn.total_changes() > before {
        conn.changes()
    } else {
        0
    };
    let rowid = conn.last_insert_rowid();
    Ok(json!({
        "cols": cols.iter().map(|c| json!({ "name": c, "decltype": null })).collect::<Vec<_>>(),
        "rows": rows_out,
        "affected_row_count": changed,
        "last_insert_rowid": if readonly || rowid == 0 { Json::Null } else { Json::String(rowid.to_string()) },
        "rows_read": 0,
        "rows_written": 0,
        "query_duration_ms": 0.0,
    }))
}

/// The step of a batch a failing database fails: the last one before its COMMIT (a batch of the
/// Hrana client is `BEGIN`, its statements, `COMMIT`, `ROLLBACK`), else its last.
fn last_statement(steps: &[Json]) -> Option<usize> {
    let commit = steps.iter().position(|s| {
        s.pointer("/stmt/sql")
            .and_then(Json::as_str)
            .is_some_and(|sql| sql.trim().eq_ignore_ascii_case("commit"))
    });
    match commit {
        Some(at) => at.checked_sub(1),
        None => steps.len().checked_sub(1),
    }
}

/// The steps of a batch in order, each only when its condition holds: what each answered or why
/// it failed (both null for a step that did not run). With `fail_last`, the step
/// [`last_statement`] names fails instead of running (`Cut::Fail`): the steps after it that
/// depend on it are skipped, and the batch's ROLLBACK runs.
fn batch(conn: &rusqlite::Connection, access: Access, steps: &[Json], fail_last: bool) -> Json {
    let mut results: Vec<Json> = Vec::with_capacity(steps.len());
    let mut errors: Vec<Json> = Vec::with_capacity(steps.len());
    let doomed = fail_last.then(|| last_statement(steps)).flatten();
    for (i, step) in steps.iter().enumerate() {
        let runs = match step.get("condition") {
            None | Some(Json::Null) => Ok(true),
            Some(c) => condition(conn, c, &results, &errors),
        };
        let (result, err) = match runs {
            Ok(true) if doomed == Some(i) => (Json::Null, io_failure()),
            Ok(true) => match step.get("stmt") {
                Some(s) => match execute(conn, access, s) {
                    Ok(r) => (r, Json::Null),
                    Err(e) => (Json::Null, e),
                },
                None => (Json::Null, error("a step needs its stmt")),
            },
            Ok(false) => (Json::Null, Json::Null),
            Err(e) => (Json::Null, e),
        };
        results.push(result);
        errors.push(err);
    }
    json!({ "step_results": results, "step_errors": errors })
}

/// Whether the condition `c` holds after the steps answered so far.
fn condition(
    conn: &rusqlite::Connection,
    c: &Json,
    results: &[Json],
    errors: &[Json],
) -> Result<bool, Json> {
    let step = || -> Result<usize, Json> {
        c.get("step")
            .and_then(Json::as_u64)
            .and_then(|i| usize::try_from(i).ok())
            .filter(|i| *i < results.len())
            .ok_or_else(|| error("a condition names a step before its own"))
    };
    let conds = || -> Result<&Vec<Json>, Json> {
        c.get("conds")
            .and_then(Json::as_array)
            .ok_or_else(|| error("an and or an or needs its conds"))
    };
    match c.get("type").and_then(Json::as_str) {
        Some("ok") => Ok(results.get(step()?).is_some_and(|r| !r.is_null())),
        Some("error") => Ok(errors.get(step()?).is_some_and(|e| !e.is_null())),
        Some("not") => {
            let inner = c.get("cond").ok_or_else(|| error("a not needs its cond"))?;
            Ok(!condition(conn, inner, results, errors)?)
        }
        Some("and") => {
            for x in conds()? {
                if !condition(conn, x, results, errors)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        Some("or") => {
            for x in conds()? {
                if condition(conn, x, results, errors)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        Some("is_autocommit") => Ok(conn.is_autocommit()),
        other => Err(error(format!(
            "the condition {} is not supported by the local stand-in",
            other.unwrap_or("without a type")
        ))),
    }
}

/// A Hrana value as SQLite takes it.
fn to_sql(v: &Json) -> Result<SqlValue, Json> {
    let bad = || error(format!("a value that does not read: {v}"));
    Ok(match v.get("type").and_then(Json::as_str) {
        None | Some("null") => SqlValue::Null,
        Some("integer") => {
            let x = v.get("value").ok_or_else(bad)?;
            SqlValue::Integer(
                x.as_str()
                    .and_then(|s| s.parse().ok())
                    .or_else(|| x.as_i64())
                    .ok_or_else(bad)?,
            )
        }
        Some("float") => {
            let x = v.get("value").ok_or_else(bad)?;
            SqlValue::Real(
                x.as_f64()
                    .or_else(|| x.as_str().and_then(|s| s.parse().ok()))
                    .ok_or_else(bad)?,
            )
        }
        Some("text") => SqlValue::Text(
            v.get("value")
                .and_then(Json::as_str)
                .ok_or_else(bad)?
                .to_string(),
        ),
        Some("blob") => SqlValue::Blob(
            v.get("base64")
                .and_then(Json::as_str)
                .and_then(azlin_proto::b64_decode)
                .ok_or_else(bad)?,
        ),
        Some(_) => return Err(bad()),
    })
}

/// A SQLite value as Hrana writes it: integers as text (JSON numbers lose them past 2^53),
/// blobs as base64 without padding, as sqld writes them.
fn to_json(v: ValueRef<'_>) -> Json {
    match v {
        ValueRef::Null => json!({ "type": "null" }),
        ValueRef::Integer(i) => json!({ "type": "integer", "value": i.to_string() }),
        ValueRef::Real(f) => json!({ "type": "float", "value": f }),
        ValueRef::Text(t) => json!({ "type": "text", "value": String::from_utf8_lossy(t) }),
        ValueRef::Blob(b) => json!({
            "type": "blob",
            "base64": base64::engine::general_purpose::STANDARD_NO_PAD.encode(b),
        }),
    }
}

/// Serves `db` on `listener` until the process ends: one task per connection, the database work
/// off the runtime's threads.
pub async fn serve(listener: tokio::net::TcpListener, db: Arc<Standin>) -> anyhow::Result<()> {
    serve_with(
        listener,
        Arc::new(
            move |method: &str, path: &str, auth: Option<&str>, body: &[u8]| {
                db.handle(method, path, auth, body)
            },
        ),
    )
    .await
}

/// [`serve`] with `handle` answering each request (`method`, `path`, the `authorization` header,
/// the body) as [`Standin::handle`] does: a test's database in front of stand-ins.
pub async fn serve_with<H>(listener: tokio::net::TcpListener, handle: Arc<H>) -> anyhow::Result<()>
where
    H: Fn(&str, &str, Option<&str>, &[u8]) -> Reply + Send + Sync + 'static,
{
    serve_answers(
        listener,
        Arc::new(
            move |method: &str, path: &str, auth: Option<&str>, body: &[u8]| {
                Answer::Reply((*handle)(method, path, auth, body))
            },
        ),
    )
    .await
}

/// [`serve`] behind a `CutPlan` (RF16): the request a test names is cut, and a request whose
/// answer is lost or that never arrives gets no reply at all - the connection closes, as when a
/// network dies.
#[cfg(test)]
pub async fn serve_cuts(
    listener: tokio::net::TcpListener,
    db: Arc<Standin>,
    plan: Arc<CutPlan>,
) -> anyhow::Result<()> {
    serve_answers(
        listener,
        Arc::new(
            move |method: &str, path: &str, auth: Option<&str>, body: &[u8]| {
                db.handle_planned(&plan, method, path, auth, body)
            },
        ),
    )
    .await
}

/// [`serve_with`] where a handler may also answer nothing ([`Answer::Hangup`]).
pub async fn serve_answers<H>(
    listener: tokio::net::TcpListener,
    handle: Arc<H>,
) -> anyhow::Result<()>
where
    H: Fn(&str, &str, Option<&str>, &[u8]) -> Answer + Send + Sync + 'static,
{
    use bytes::Bytes;
    use http_body_util::{BodyExt, Full};
    use hyper::body::Incoming;
    use hyper::{Request, Response};

    loop {
        let (stream, _) = listener.accept().await?;
        let db = handle.clone();
        tokio::spawn(async move {
            let svc = hyper::service::service_fn(move |req: Request<Incoming>| {
                let db = db.clone();
                async move {
                    let method = req.method().to_string();
                    let path = req.uri().path().to_string();
                    let auth = req
                        .headers()
                        .get(hyper::header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .map(String::from);
                    let body = http_body_util::Limited::new(req.into_body(), MAX_BODY)
                        .collect()
                        .await
                        .map(|b| b.to_bytes().to_vec());
                    let answered = match body {
                        Ok(b) => tokio::task::spawn_blocking(move || {
                            (*db)(&method, &path, auth.as_deref(), &b)
                        })
                        .await
                        .unwrap_or_else(|e| {
                            Answer::Reply(Reply::text(500, &format!("the request failed: {e}")))
                        }),
                        Err(_) => Answer::Reply(Reply::text(413, "the request is too large")),
                    };
                    let Answer::Reply(reply) = answered else {
                        // no reply: the service fails and the connection is closed unanswered
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::ConnectionAborted,
                            "the connection was cut",
                        ));
                    };
                    let answer = Response::builder()
                        .status(reply.status)
                        .header(hyper::header::CONTENT_TYPE, reply.content_type)
                        .body(Full::new(Bytes::from(reply.body)))
                        .unwrap_or_else(|e| {
                            log::error!("local-db: an answer could not be built: {e}");
                            let mut r =
                                Response::new(Full::new(Bytes::from_static(b"internal error")));
                            *r.status_mut() = hyper::StatusCode::INTERNAL_SERVER_ERROR;
                            r
                        });
                    Ok::<_, std::io::Error>(answer)
                }
            });
            if let Err(e) = hyper::server::conn::http1::Builder::new()
                .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                .await
            {
                log::debug!("local-db: {e}");
            }
        });
    }
}

/// `azctl local-db --http-listen-addr 127.0.0.1:8080 (--db-path DIR | --memory)
/// [--auth-jwt-key-file FILE]`: the stand-in as a process of its own.
pub async fn main(args: Vec<String>) -> anyhow::Result<i32> {
    let mut listen: Option<String> = None;
    let mut dir: Option<std::path::PathBuf> = None;
    let mut memory = false;
    let mut key_file: Option<std::path::PathBuf> = None;
    let mut i = 0;
    while let Some(flag) = args.get(i) {
        if flag == "--memory" {
            memory = true;
            i += 1;
            continue;
        }
        let value = args
            .get(i + 1)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("local-db: {flag} needs a value"))?;
        match flag.as_str() {
            "--http-listen-addr" => listen = Some(value),
            "--db-path" => dir = Some(value.into()),
            "--auth-jwt-key-file" => key_file = Some(value.into()),
            other => anyhow::bail!("local-db: unknown argument {other}"),
        }
        i += 2;
    }
    let listen = listen.ok_or_else(|| anyhow::anyhow!("local-db: --http-listen-addr is needed"))?;
    anyhow::ensure!(
        memory != dir.is_some(),
        "local-db: either --db-path <folder> or --memory"
    );
    azinit::util::logging::init("[local-db] ", azinit::util::logging::level_from_env(), true);
    let key = match &key_file {
        Some(f) => {
            let pem = std::fs::read_to_string(f)
                .map_err(|e| anyhow::anyhow!("local-db: {}: {e}", f.display()))?;
            Some(
                public_key_of_pem(&pem)
                    .map_err(|e| anyhow::anyhow!("local-db: {}: {e}", f.display()))?,
            )
        }
        None => None,
    };
    let db = Arc::new(Standin::open(dir.as_deref(), key)?);
    let listener = tokio::net::TcpListener::bind(&listen)
        .await
        .map_err(|e| anyhow::anyhow!("local-db: {listen}: {e}"))?;
    log::info!(
        "a stand-in for Turso on http://{listen} ({}), tokens {}",
        dir.as_ref().map_or_else(
            || "in memory".to_string(),
            |d| d.join(DATA_FILE).display().to_string()
        ),
        if key_file.is_some() {
            "checked"
        } else {
            "not checked"
        }
    );
    serve(listener, db).await?;
    Ok(0)
}

#[cfg(test)]
#[path = "localdb_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "localdb_cuts_tests.rs"]
mod cuts_tests;

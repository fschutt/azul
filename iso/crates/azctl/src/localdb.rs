//! AzCtl's own stand-in for Turso: the part of Hrana over HTTP that the stack's clients send,
//! answered from SQLite, so a shipped AzCtl runs the local stack's databases without sqld.
//!
//! The clients are azlin-proto's `hrana::Client` (the nodes, azctl, the token server, the
//! watcher) and the meet Worker's own adapter: each call is one `POST /v2/pipeline` of
//! `execute` requests, or one `batch` whose step conditions make a transaction, ending with
//! `close`. That is what this server speaks, with `sequence` and `get_autocommit` beside it, and
//! `GET /health` and `GET /v2` for the checks. A token is checked as sqld checks it with
//! `--auth-jwt-key-file`: signed by the key (EdDSA), not expired, and `"a": "ro"` only reads - a
//! pipeline with a statement that writes is refused WHOLE, with HTTP 403 and sqld's own words
//! ([`FORBIDDEN_WRITE`]), before any of its requests runs. That is everything the open-source sqld
//! enforces, and so everything this stand-in enforces by default (ARCH31-4a; the pair test
//! `arch31_4a_the_stand_in_answers_as_sqld_does` sends the same pipelines to both).
//!
//! The per-table claim of a node's token (`fine_grained_permissions`, from the environment's seed;
//! M10, C04) is NOT read by sqld, so a node token is a whole-database read-write token there - DDL,
//! `drives` and `checkouts` included (X-DELTA-ARCH31-1, run on sqld 0.24.31) - and it is one here.
//! The claim is the owner's model of what Turso Cloud might enforce, which nobody has seen enforced
//! (C04's run): `Standin::turso_model` (the flag `--turso-model`) holds a token to its claim with
//! SQLite's authorizer, labelled the Turso model and off by default. A test that passes because the
//! model refused a node proves the model, never the provider.
//!
//! Where it differs from Turso:
//! - SQLite underneath, not libSQL: libSQL's own SQL (vector search, `ALTER COLUMN`) is not there;
//! - no streams between requests: the baton must be null, every pipeline is a stream of its own,
//!   and a transaction it leaves open is rolled back when it ends (as when sqld closes a stream);
//! - Hrana 2 over JSON only: `/v3` and protobuf answer 404, so a v3 client falls back to v2;
//! - one pipeline at a time: a pipeline runs whole before the next one starts;
//! - the words of a 401 are its own (`Authentication failed: ..`; sqld's are ``Unauthorized: `The JWT has expired` ``): the status
//!   is the same, and the words of a refused write are sqld's;
//! - no stored statements, no `describe`, and no usage counts (`rows_read`, `rows_written` are 0);
//! - no namespaces: sqld addresses one by the first label of the Host header and reads a `p` claim
//!   (`{"p": {"ro": {"ns": [..]}}}`), and an unscoped `a: rw` token reaches every namespace there; this
//!   serves one database per process and reads no `p` claim (ARCH31R finding 11): a self-hosted split of
//!   the control database is one server and one key per database;
//! - no file functions: sqld has the shell's `readfile`, `writefile`, `fsdir` and `lsmode` built in and
//!   answers them to every token, a read-only one included (ARCH31R-1: it reads and writes the server's
//!   files); this has none, so it is STRICTER than sqld there, and what sqld does is told by
//!   `ctl/sqld_proof_tests.rs` alone.
//!
//! For a test that cuts the requests of an operation (RF16, the cut matrix; test builds only):
//! `CutPlan` numbers the pipelines the stand-in receives and cuts the one a test names - the
//! database fails it, its answer is lost, or it never arrives (`Cut`) - and `serve_cuts` serves
//! the stand-in behind it.
//!
//! Fault injection (the de-sync suite D1-D16, ARCH29 9.10.10, `planning/architecture.md` 4.1 and 4.2): the
//! simulation builds its faulty Turso on this stand-in, and what it needs is already where it will be added:
//! - `Standin::handle` is the ONE entry of a request. `handle_planned` and `CutPlan` already number the
//!   pipelines and fail the one a test names (`Fail`), lose its answer (`Lose`) or never deliver it
//!   (`Drop`): a dropped write, a lost answer. A duplicated write is `handle` called twice with one body; a
//!   delay or a reordering is a wrapper of the handler `serve_answers` takes (`Fn(method, path,
//!   authorization, body) -> Answer`); a database gone for a day is a handler that answers `Answer::Hangup`
//!   or 503;
//! - `Standin::access` is the ONE place a token is judged (signature, expiry, `a`, and in the Turso model the
//!   claim): a revocation at a random moment is a check there against a set of revoked tokens, a rotation of
//!   all tokens a second key beside the first;
//! - the whole database is ONE connection behind the lock of `Standin::pipeline`, held from a pipeline's first
//!   request to its last: a snapshot rolled back is SQLite's backup of that connection taken and restored
//!   under the same lock, so no pipeline sees half of it;
//! - one `Standin` is one database: the eight databases of the architecture are eight stand-ins with eight
//!   keys, which is also how a token of database X is refused on database Y.
//!
//! `azctl local-db` serves it as a process of its own (`dev up` starts it for the control plane,
//! the stack for the apps' database): `--http-listen-addr`, `--db-path` (a folder, its data in
//! [`DATA_FILE`]) or `--memory`, and `--auth-jwt-key-file`, sqld's own flags.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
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

/// What sqld answers a request of a read-only token that would write: HTTP 403 for the whole request
/// (`{"error": ..}`), whatever else its pipeline holds, with the namespace it names (`default`: the
/// one sqld serves without `--enable-namespaces`). The words are sqld's, typo included; the Hrana
/// client reads the status, not the words.
pub const FORBIDDEN_WRITE: &str =
    "Authorization forbidden: Current session doesn't not have Write permission to namespace default";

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
    /// change of the schema. What a trigger of the schema does on its own counts as the schema's,
    /// and SQLite's own tables are everyone's.
    ///
    /// SQLite says for whom it asks (`accessor`): the trigger, but also the view or the named
    /// subquery that the statement reads through. In `with x as (select euros from checkouts)
    /// select euros from x` that is `x`, a name the sender chose. So only a trigger counts that the
    /// sender did not name ([`Schema::triggers`]), and the tables behind a view or a subquery need
    /// their grants.
    fn decide(
        &self,
        schema: &Schema,
        what: AuthAction<'_>,
        accessor: Option<&str>,
    ) -> Result<(), String> {
        if accessor.is_some_and(|a| schema.triggers.contains(a)) {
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
            } if schema.has_table(table_name) => need(table_name, "data_read"),
            // the same question about a named subquery (`with x as (..) select count(*) from x`):
            // what the subquery reads is asked about by itself
            AuthAction::Unknown {
                code: rusqlite::ffi::SQLITE_READ,
                arg1: Some(_),
                ..
            } => Ok(()),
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

/// What the authorizer has to know of the database's schema before a pipeline runs. A token with
/// grants changes no schema, so it stays true to the end of the pipeline.
#[derive(Debug, Default)]
struct Schema {
    /// The tables and the views, in lower case.
    tables: BTreeSet<String>,
    /// The triggers whose name no statement of the pipeline holds. A statement never needs the name
    /// of a trigger; one that holds it may have given it to a subquery of its own.
    triggers: BTreeSet<String>,
}

impl Schema {
    fn of(conn: &rusqlite::Connection, requests: &[Json]) -> Result<Schema, rusqlite::Error> {
        let mut texts = Vec::new();
        requests.iter().for_each(|r| sql_texts(r, &mut texts));
        // SQLite reads a name with a quote in it from another text than the name
        let plain = |name: &str| name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        let mut schema = Schema::default();
        let mut st = conn.prepare("select type, name from sqlite_master")?;
        let mut rows = st.query([])?;
        while let Some(row) = rows.next()? {
            let (kind, name): (String, String) = (row.get(0)?, row.get(1)?);
            let lower = name.to_ascii_lowercase();
            match kind.as_str() {
                "table" | "view" => {
                    schema.tables.insert(lower);
                }
                "trigger" if plain(&name) && !texts.iter().any(|t| t.contains(&lower)) => {
                    schema.triggers.insert(name);
                }
                _ => {}
            }
        }
        Ok(schema)
    }

    fn has_table(&self, name: &str) -> bool {
        name.to_ascii_lowercase().starts_with("sqlite_")
            || self.tables.contains(&name.to_ascii_lowercase())
    }
}

/// Every statement's text in `v`, a request of a pipeline, in lower case.
fn sql_texts(v: &Json, out: &mut Vec<String>) {
    match v {
        Json::Object(fields) => {
            for (name, value) in fields {
                match value {
                    Json::String(text) if name == "sql" => out.push(text.to_ascii_lowercase()),
                    value => sql_texts(value, out),
                }
            }
        }
        Json::Array(values) => values.iter().for_each(|v| sql_texts(v, out)),
        Json::Null | Json::Bool(_) | Json::Number(_) | Json::String(_) => {}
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
    /// The Turso model: a token's `fine_grained_permissions` are read and enforced. Off: they are
    /// not read at all, as sqld does not read them.
    turso_model: bool,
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
            turso_model: false,
        })
    }

    /// The same stand-in with Turso's per-table claim enforced (`on`): a token with
    /// `fine_grained_permissions` reaches only the tables it names with the actions it names, and a
    /// claim that does not read is no token. This is the owner's MODEL of Turso Cloud (C04), not
    /// what the pinned sqld does; off, the claim is ignored and the stand-in answers as sqld does.
    #[must_use]
    pub fn turso_model(mut self, on: bool) -> Standin {
        self.turso_model = on;
        self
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
        // sqld judges a read-only token before it runs anything: one statement that writes refuses
        // the whole HTTP request, the reads before it unanswered
        if access == Access::ReadOnly && self.writes_in(requests) {
            return Reply::json(403, &json!({ "error": FORBIDDEN_WRITE }));
        }
        let results = self.pipeline(grants, requests, fail_last);
        Reply::json(
            200,
            &json!({ "baton": null, "base_url": null, "results": results }),
        )
    }

    /// What the request's token allows: reads or writes, and, in the Turso model only, the tables it
    /// reaches when it names them.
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
        // sqld reads no such claim: only the Turso model does
        let grants = if self.turso_model {
            claims
                .get("fine_grained_permissions")
                .map(Grants::from_claim)
                .transpose()?
        } else {
            None
        };
        // sqld: `ro` reads; `rw` and NO claim at all are full access (a mint that forgets `a` hands out the
        // whole database); any other value is no token (it fails closed: 401)
        let access =
            match claims.get("a") {
                None => Access::ReadWrite,
                Some(a) => match a.as_str() {
                    Some("ro") => Access::ReadOnly,
                    Some("rw") => Access::ReadWrite,
                    _ => return Err(
                        "Authentication failed: the token's access claim is no value sqld knows"
                            .to_string(),
                    ),
                },
            };
        Ok((access, grants))
    }

    /// Whether a request of `requests` holds a statement that writes: what a read-only token is
    /// refused (see [`sql_writes`]). Batches count every step whatever its condition, as sqld judges
    /// the statements and not the run.
    fn writes_in(&self, requests: &[Json]) -> bool {
        let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        requests
            .iter()
            .any(|r| match r.get("type").and_then(Json::as_str) {
                Some("execute") => r
                    .pointer("/stmt/sql")
                    .and_then(Json::as_str)
                    .is_some_and(|sql| sql_writes(&conn, sql)),
                Some("batch") => r
                    .pointer("/batch/steps")
                    .and_then(Json::as_array)
                    .is_some_and(|steps| {
                        steps.iter().any(|s| {
                            s.pointer("/stmt/sql")
                                .and_then(Json::as_str)
                                .is_some_and(|sql| sql_writes(&conn, sql))
                        })
                    }),
                Some("sequence") => r
                    .get("sql")
                    .and_then(Json::as_str)
                    .is_some_and(|sql| sequence_writes(&conn, sql)),
                _ => false,
            })
    }

    /// Runs `requests` in order on the connection: one result each. With `grants` (the Turso model),
    /// SQLite's authorizer holds every statement of the pipeline to them. With `fail_last`, the
    /// database fails the last statement of the pipeline as a failing database does (`Cut::Fail`).
    fn pipeline(&self, grants: Option<Grants>, requests: &[Json], fail_last: bool) -> Vec<Json> {
        let mut conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let held = grants.is_some();
        if let Some(g) = grants {
            let installed = Schema::of(&conn, requests).and_then(|schema| {
                conn.authorizer(Some(move |ctx: AuthContext<'_>| {
                    match g.decide(&schema, ctx.action, ctx.accessor) {
                        Ok(()) => Authorization::Allow,
                        Err(why) => {
                            REFUSED.with(|r| *r.borrow_mut() = Some(why));
                            Authorization::Deny
                        }
                    }
                }))
            });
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
            .map(|(i, r)| match request(&conn, r, doomed == Some(i)) {
                Ok(response) => json!({ "type": "ok", "response": response }),
                Err(error) => json!({ "type": "error", "error": error }),
            })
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
fn request(conn: &rusqlite::Connection, r: &Json, fail: bool) -> Result<Json, Json> {
    match r.get("type").and_then(Json::as_str) {
        Some("execute") => {
            let stmt = r
                .get("stmt")
                .ok_or_else(|| error("an execute request needs its stmt"))?;
            if fail {
                return Err(io_failure());
            }
            Ok(json!({ "type": "execute", "result": execute(conn, stmt)? }))
        }
        Some("batch") => {
            let steps = r
                .pointer("/batch/steps")
                .and_then(Json::as_array)
                .ok_or_else(|| error("a batch request needs its steps"))?;
            Ok(json!({ "type": "batch", "result": batch(conn, steps, fail) }))
        }
        Some("sequence") => {
            let sql = r
                .get("sql")
                .and_then(Json::as_str)
                .ok_or_else(|| error("a sequence needs its sql: stored statements are not supported by the local stand-in"))?;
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
fn execute(conn: &rusqlite::Connection, stmt: &Json) -> Result<Json, Json> {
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
fn batch(conn: &rusqlite::Connection, steps: &[Json], fail_last: bool) -> Json {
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
                Some(s) => match execute(conn, s) {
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

/// Whether `sql` writes, as the stand-in judges a read-only token's statement: SQLite's own answer
/// when it prepares (`sqlite3_stmt_readonly`: `begin`, `commit` and `savepoint` are reads, a
/// `with .. insert` and a `pragma user_version = 7` are not), else the statement's words - sqld
/// judges the TEXT before it looks for a table, so an insert into a table that is not there is
/// refused as a write too (run on sqld 0.24.31).
fn sql_writes(conn: &rusqlite::Connection, sql: &str) -> bool {
    match conn.prepare(sql) {
        Ok(st) => !st.readonly(),
        Err(_) => words_write(sql),
    }
}

/// Whether the words of a statement that does not prepare say it writes: it is a read only when it
/// starts as one (`select`, `explain`, `values`, a transaction's control) or is a `with` that names
/// no write verb.
fn words_write(sql: &str) -> bool {
    let mut rest = sql;
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix("--") {
            rest = after.split_once('\n').map_or("", |(_, r)| r);
        } else if let Some(after) = rest.strip_prefix("/*") {
            rest = after.split_once("*/").map_or("", |(_, r)| r);
        } else {
            break;
        }
    }
    let lower = rest.to_ascii_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .collect();
    match words.first().copied() {
        Some("select" | "explain" | "values" | "begin" | "commit" | "end" | "rollback") => false,
        Some("savepoint" | "release") => false,
        Some("with") => words
            .iter()
            .any(|w| matches!(*w, "insert" | "update" | "delete" | "replace")),
        // nothing, or a verb that changes data or the schema
        _ => true,
    }
}

/// Whether a `sequence`'s SQL holds a statement that writes: each statement between `;` by itself
/// (a `;` inside a string cuts it wrong, which only ever refuses more).
fn sequence_writes(conn: &rusqlite::Connection, sql: &str) -> bool {
    sql.split(';')
        .filter(|s| !s.trim().is_empty())
        .any(|s| sql_writes(conn, s))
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
/// [--auth-jwt-key-file FILE [--turso-model]]`: the stand-in as a process of its own.
/// `--turso-model` (needs the key file: the claims are in the tokens) holds a token to its
/// `fine_grained_permissions`, the owner's model of Turso Cloud and not what sqld does.
pub async fn main(args: Vec<String>) -> anyhow::Result<i32> {
    let mut listen: Option<String> = None;
    let mut dir: Option<std::path::PathBuf> = None;
    let mut memory = false;
    let mut turso_model = false;
    let mut key_file: Option<std::path::PathBuf> = None;
    let mut i = 0;
    while let Some(flag) = args.get(i) {
        if flag == "--memory" {
            memory = true;
            i += 1;
            continue;
        }
        if flag == "--turso-model" {
            turso_model = true;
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
    anyhow::ensure!(
        !turso_model || key_file.is_some(),
        "local-db: --turso-model holds a token to its claims, so it needs --auth-jwt-key-file"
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
    let db = Arc::new(Standin::open(dir.as_deref(), key)?.turso_model(turso_model));
    crate::this_computer_only("local-db --http-listen-addr", &listen)?;
    let listener = tokio::net::TcpListener::bind(&listen)
        .await
        .map_err(|e| anyhow::anyhow!("local-db: {listen}: {e}"))?;
    log::info!(
        "a stand-in for Turso on http://{listen} ({}), tokens {}",
        dir.as_ref().map_or_else(
            || "in memory".to_string(),
            |d| d.join(DATA_FILE).display().to_string()
        ),
        match (key_file.is_some(), turso_model) {
            (false, _) => "not checked",
            (true, false) => "checked (the claim of a node's token is not read, as sqld does not)",
            (true, true) => "checked, held to their claims (the Turso model, not sqld)",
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

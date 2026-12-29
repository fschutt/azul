//! A real SQLite under the token server's tests (TESTREVIEW27): Hrana's pipeline - `execute`, the
//! transaction `batch` with its step conditions, `close` - answered by rusqlite in memory, with
//! the schema files applied. Unlike [`crate::tests::Scripted`], which answers by a script,
//! the SQL runs: `insert or ignore`, `where status = ...`, `changes()`, UNIQUE and NOT NULL, the
//! transactions' checks (`hrana::Check`) and their rollbacks.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use azlin_proto::hrana::{Client, HttpPost};
use azlin_proto::outcome::MayHaveApplied;
use rusqlite::types::{Value as SqlValue, ValueRef};
use serde_json::{json, Value as J};

use crate::Service;

/// What a test does between two requests of an operation.
type Work = Box<dyn FnOnce() + Send>;

/// One in-memory database; clones share it. Every statement it ran, in order, in `sent`.
#[derive(Clone)]
pub(crate) struct Sqlite {
    conn: Arc<Mutex<rusqlite::Connection>>,
    pub sent: Arc<Mutex<Vec<String>>>,
    /// The statements containing one of these fail as a database failure would (the
    /// transaction they are in rolls back), each once: after the number of matching statements
    /// it lets pass first.
    faults: Arc<Mutex<Vec<(String, usize)>>>,
    /// Another writer's statements, run (and committed) right before the first request that
    /// sends a statement containing the needle: the write a test interleaves between one
    /// request's read and its write. Each once.
    interleaved: Arc<Mutex<Vec<(String, String)>>>,
    /// The first request sending a statement containing the needle meets a transport failure,
    /// each once: after the database ran it (`true`: the answer was lost) or before (`false`:
    /// the request never arrived).
    transport: Arc<Mutex<Vec<(String, bool)>>>,
    /// The first batch with a statement containing the needle is refused at its `BEGIN
    /// IMMEDIATE`, each once: as sqld answers when a checkpoint holds the write slot for longer
    /// than its busy timeout - step 0 errors, nothing after it runs, ROLLBACK finds no
    /// transaction (REVIEW28 P1-1).
    begin_refused: Arc<Mutex<Vec<String>>>,
    /// In the first batch with a statement containing the needle, COMMIT really runs but is
    /// reported failed ("disk I/O error"): the ROLLBACK that follows finds no transaction to end,
    /// as when the engine fails after it committed (REVIEW28 P1-2).
    commit_lies: Arc<Mutex<Vec<String>>>,
    /// How many requests (Hrana pipelines, one POST each) the database was sent, every one of
    /// them: the ordinal of the cut matrix ([`Sqlite::cut_request`]).
    requests: Arc<Mutex<usize>>,
    /// The request, by its ordinal, that is cut as `How` says (once): RF16's cut matrix.
    cut: Arc<Mutex<Option<(usize, How)>>>,
    /// From the request of this ordinal on, none arrives ([`Sqlite::dies_at`]).
    dead: Arc<Mutex<Option<usize>>>,
    /// What runs right before the request of this ordinal, once ([`Sqlite::before_request`]).
    before: Arc<Mutex<Option<(usize, Work)>>>,
    /// The cuts that fired, in order: a matrix that cut nothing proves nothing.
    fired: Arc<Mutex<Vec<How>>>,
    /// The size of the largest answer the database gave, in bytes of JSON, since it was made or since
    /// [`Sqlite::reset_largest`] (X-DELTA-OFFSITE5-2: the shape matrix asserts every read is small).
    largest: Arc<Mutex<usize>>,
}

/// How a request of an operation is cut by [`Sqlite::cut_request`] (RF16, AR1-8): the three
/// things a network and a database do to a request, one at every request of an operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum How {
    /// The request reaches the database, whose last statement fails as a database fails: a
    /// transaction is rolled back whole, and the independent statements of a pipeline before the
    /// failed one stay written.
    Fails,
    /// The request is run and committed, its answer never arrives.
    AnswerLost,
    /// The request never reaches the database.
    NeverArrives,
}

impl How {
    /// Every way, for the matrix.
    pub(crate) const ALL: [How; 3] = [How::Fails, How::AnswerLost, How::NeverArrives];
}

/// The token master of the servers in these tests, generation 0.
pub(crate) fn master_of_these_tests() -> azlin_proto::master::MasterKey {
    azlin_proto::master::MasterKey::new(0, [7; 32])
}

impl Sqlite {
    /// A database with the schema files applied (the tax tables, `tax_journal` and `books_journal` among them, are `biz.sql`'s).
    pub(crate) fn new() -> Sqlite {
        let conn = rusqlite::Connection::open_in_memory().expect("an in-memory database");
        conn.execute_batch(crate::SCHEMA_SQL)
            .expect("the schema files");
        // and the version `azctl schema apply` writes after them (the tick compares it)
        conn.execute(
            "insert into schema_meta(id, epoch, version, applied_at) values(1, ?1, ?2, 1)",
            [
                azlin_proto::hrana::SCHEMA_EPOCH,
                azlin_proto::hrana::SCHEMA_VERSION,
            ],
        )
        .expect("schema_meta");
        // the first generation of the token master of these tests, as `azctl` writes it before any
        // row that is signed: without it the server takes no row
        conn.execute(
            "insert into master_generations(gen, pubkey, activated_at, created_at) values(0, ?1, 1, 1)",
            [master_of_these_tests().public_b64()],
        )
        .expect("master_generations");
        Sqlite {
            conn: Arc::new(Mutex::new(conn)),
            sent: Arc::default(),
            faults: Arc::default(),
            interleaved: Arc::default(),
            transport: Arc::default(),
            begin_refused: Arc::default(),
            commit_lies: Arc::default(),
            requests: Arc::default(),
            cut: Arc::default(),
            before: Arc::default(),
            dead: Arc::default(),
            fired: Arc::default(),
            largest: Arc::default(),
        }
    }

    /// Signs every row the servers trust as `azctl` signs what it writes: a test that inserts such
    /// rows with SQL calls it after that. A row that has a signature keeps to its rules.
    pub(crate) fn sign_rows(&self) {
        let master = master_of_these_tests();
        let client = Client::new(self.clone(), "http://127.0.0.1:1", None);
        let held = std::slice::from_ref(&master);
        crate::tests::ready(azlin_proto::rowsig::resign_all(
            &client, held, &master, 1, true,
        ))
        .expect("the rows are signed");
    }

    /// Runs `sql` with `values` bound as SQLite stores them: a REAL infinity stays one, a BLOB a BLOB, a text with a NUL its
    /// NUL (the JSON of [`Sqlite::stmt`] makes an infinity a NULL). A test's own rows, written as a node token writes them:
    /// the table's refusal (a `not null`, a unique key) is the error.
    pub(crate) fn exec_values(
        &self,
        sql: &str,
        values: &[azlin_proto::hrana::Value],
    ) -> Result<(), String> {
        use azlin_proto::hrana::Value;
        let params: Vec<SqlValue> = values
            .iter()
            .map(|v| match v {
                Value::Null => SqlValue::Null,
                Value::Integer(i) => SqlValue::Integer(*i),
                Value::Float(f) => SqlValue::Real(*f),
                Value::Text(t) => SqlValue::Text(t.clone()),
                Value::Blob(b) => SqlValue::Blob(b.clone()),
            })
            .collect();
        self.conn
            .lock()
            .unwrap()
            .execute(sql, rusqlite::params_from_iter(params))
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// The largest answer the database gave since it was made (or since [`Sqlite::reset_largest`]), in bytes of JSON.
    pub(crate) fn largest_answer(&self) -> usize {
        *self.largest.lock().unwrap()
    }

    /// Forgets the largest answer so far.
    pub(crate) fn reset_largest(&self) {
        *self.largest.lock().unwrap() = 0;
    }

    /// How many requests the database was sent since it was made.
    pub(crate) fn requests(&self) -> usize {
        *self.requests.lock().unwrap()
    }

    /// The `n`-th request from now on (from 1) is cut as `how` says, once (RF16): the matrix runs
    /// an operation once clean to count its requests and then once per request and way.
    pub(crate) fn cut_request(&self, n: usize, how: How) {
        let at = self.requests() + n;
        *self.cut.lock().unwrap() = Some((at, how));
    }

    /// The `n`th request from now and all after it never arrive, until [`Sqlite::revive`]: the run
    /// that sends them is dead, and it cleans nothing up.
    pub(crate) fn dies_at(&self, n: usize) {
        *self.dead.lock().unwrap() = Some(self.requests() + n);
    }

    pub(crate) fn revive(&self) {
        *self.dead.lock().unwrap() = None;
    }

    /// Right before the `n`th request from now, `work` runs whole: another isolate's operation
    /// between two requests of this one.
    pub(crate) fn before_request(&self, n: usize, work: impl FnOnce() + Send + 'static) {
        let at = self.requests() + n;
        *self.before.lock().unwrap() = Some((at, Box::new(work)));
    }

    /// Whether the work of [`Sqlite::before_request`] ran; one that did not is dropped.
    pub(crate) fn met(&self) -> bool {
        self.before.lock().unwrap().take().is_none()
    }

    /// The cuts that fired since the database was made, in order.
    pub(crate) fn fired(&self) -> Vec<How> {
        self.fired.lock().unwrap().clone()
    }

    /// The first batch with a statement containing `needle` is refused at its `BEGIN IMMEDIATE`
    /// (once): nothing of it runs, and the database says so as sqld does.
    pub(crate) fn refuse_begin_once(&self, needle: &str) {
        self.begin_refused.lock().unwrap().push(needle.to_string());
    }

    /// In the first batch with a statement containing `needle`, the COMMIT goes in but is reported
    /// as failed with a disk error (once): the transaction is written, the caller cannot tell.
    pub(crate) fn commit_fails_after_committing_once(&self, needle: &str) {
        self.commit_lies.lock().unwrap().push(needle.to_string());
    }

    /// Another writer's `sql` (statements, committed) runs right before the first request that
    /// sends a statement containing `needle` (once).
    pub(crate) fn interleave(&self, needle: &str, sql: &str) {
        self.interleaved
            .lock()
            .unwrap()
            .push((needle.to_string(), sql.to_string()));
    }

    /// The first request sending a statement containing `needle` is run and committed, but its
    /// answer never arrives (once): the database did it, the server cannot tell (ARCH27 K2-16).
    pub(crate) fn lose_answer_once(&self, needle: &str) {
        self.transport
            .lock()
            .unwrap()
            .push((needle.to_string(), true));
    }

    /// The first request sending a statement containing `needle` never reaches the database
    /// (once): a transport failure before anything ran.
    pub(crate) fn drop_request_once(&self, needle: &str) {
        self.transport
            .lock()
            .unwrap()
            .push((needle.to_string(), false));
    }

    /// `rows` (as the script's answers give them: `(column, value)`, plain JSON values)
    /// inserted into `table`.
    pub(crate) fn insert_rows(&self, table: &str, rows: &[crate::tests::Row]) {
        let conn = self.conn.lock().unwrap();
        for row in rows {
            let cols: Vec<&str> = row.iter().map(|(c, _)| *c).collect();
            let marks = vec!["?"; cols.len()].join(", ");
            let sql = format!("insert into {table}({}) values({marks})", cols.join(", "));
            let mut st = conn.prepare(&sql).unwrap_or_else(|e| panic!("{sql}: {e}"));
            for (i, (_, v)) in row.iter().enumerate() {
                st.raw_bind_parameter(i + 1, plain_sql(v))
                    .unwrap_or_else(|e| panic!("{sql}: {e}"));
            }
            st.raw_execute().unwrap_or_else(|e| panic!("{sql}: {e}"));
        }
    }

    /// Runs `sql` directly: SQLite's error, if it refuses.
    pub(crate) fn try_exec(&self, sql: &str) -> Result<(), String> {
        self.conn
            .lock()
            .unwrap()
            .execute_batch(sql)
            .map_err(|e| e.to_string())
    }

    /// Runs `s` directly, with its arguments (a test's own rows, as the server writes them).
    pub(crate) fn stmt(&self, s: &azlin_proto::hrana::Stmt) {
        let conn = self.conn.lock().unwrap();
        let mut st = conn
            .prepare(&s.sql)
            .unwrap_or_else(|e| panic!("{}: {e}", s.sql));
        for (i, a) in s.args.iter().enumerate() {
            st.raw_bind_parameter(i + 1, to_sql(&a.to_json()))
                .unwrap_or_else(|e| panic!("{}: {e}", s.sql));
        }
        st.raw_execute()
            .unwrap_or_else(|e| panic!("{}: {e}", s.sql));
    }

    /// Panics when an interleaved writer, a fault or a transport failure queued on it has not
    /// fired: a needle that stopped matching would leave a race test passing as a clean run,
    /// which gives the same rows (TESTREVIEW27 guards_sqlite_tests.rs:457).
    pub(crate) fn assert_spent(&self) {
        let needles = |l: &[(String, String)]| l.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
        let interleaved = needles(&self.interleaved.lock().unwrap());
        let faults: Vec<String> = self
            .faults
            .lock()
            .unwrap()
            .iter()
            .map(|(n, _)| n.clone())
            .collect();
        let transport: Vec<String> = self
            .transport
            .lock()
            .unwrap()
            .iter()
            .map(|(n, _)| n.clone())
            .collect();
        let refused = self.begin_refused.lock().unwrap().clone();
        let lies = self.commit_lies.lock().unwrap().clone();
        assert!(
            interleaved.is_empty()
                && faults.is_empty()
                && transport.is_empty()
                && refused.is_empty()
                && lies.is_empty(),
            "never fired - another writer at {interleaved:?}, a fault at {faults:?}, a transport failure at {transport:?}, a refused BEGIN at {refused:?}, a lying COMMIT at {lies:?}"
        );
    }

    /// Every row change the database made since it was opened (a test's own included): the same
    /// before and after a request that wrote nothing.
    pub(crate) fn changes(&self) -> u64 {
        self.conn.lock().unwrap().total_changes()
    }

    /// The tables with a row holding `text` in a text column: where a value the server must never
    /// store (a payer's email) would be.
    pub(crate) fn tables_holding(&self, text: &str) -> Vec<String> {
        let conn = self.conn.lock().unwrap();
        let names: Vec<String> = {
            let mut st = conn
                .prepare("select name from sqlite_master where type = 'table'")
                .expect("the tables");
            let names = st
                .query_map([], |r| r.get::<_, String>(0))
                .expect("the tables")
                .map(|r| r.expect("a table name"))
                .collect();
            names
        };
        let mut found = Vec::new();
        for t in names {
            let mut st = conn
                .prepare(&format!("select * from \"{t}\""))
                .unwrap_or_else(|e| panic!("{t}: {e}"));
            let n = st.column_count();
            let mut rows = st.raw_query();
            'rows: while let Some(row) = rows.next().unwrap_or_else(|e| panic!("{t}: {e}")) {
                for i in 0..n {
                    if let Ok(ValueRef::Text(v)) = row.get_ref(i) {
                        if String::from_utf8_lossy(v).contains(text) {
                            found.push(t.clone());
                            break 'rows;
                        }
                    }
                }
            }
        }
        found
    }

    /// The next statement containing `needle` fails (once).
    pub(crate) fn fail_once(&self, needle: &str) {
        self.fail_nth(needle, 1);
    }

    /// The `nth` statement (from 1) containing `needle` from now on fails (once): a batch's
    /// second event, a request's second write of one kind.
    pub(crate) fn fail_nth(&self, needle: &str, nth: usize) {
        let pass = nth.saturating_sub(1);
        self.faults.lock().unwrap().push((needle.to_string(), pass));
    }

    /// Runs `sql` directly (a test's own rows), panicking on an error.
    pub(crate) fn exec(&self, sql: &str) {
        self.conn
            .lock()
            .unwrap()
            .execute_batch(sql)
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }

    /// The first column of every row `sql` answers, as text (NULL as `None`).
    pub(crate) fn column(&self, sql: &str) -> Vec<Option<String>> {
        let conn = self.conn.lock().unwrap();
        let mut st = conn.prepare(sql).unwrap_or_else(|e| panic!("{sql}: {e}"));
        let rows = st
            .query_map([], |r| {
                Ok(match r.get_ref(0)? {
                    ValueRef::Null => None,
                    ValueRef::Integer(i) => Some(i.to_string()),
                    ValueRef::Real(f) => Some(f.to_string()),
                    ValueRef::Text(t) => Some(String::from_utf8_lossy(t).into_owned()),
                    ValueRef::Blob(b) => Some(azlin_proto::b64(b)),
                })
            })
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        rows.map(|r| r.unwrap()).collect()
    }

    /// `select count(*)` of `sql`'s rows (`from ... where ...`).
    pub(crate) fn count(&self, from_where: &str) -> i64 {
        let sql = format!("select count(*) {from_where}");
        self.column(&sql)
            .first()
            .cloned()
            .flatten()
            .and_then(|n| n.parse().ok())
            .unwrap_or_else(|| panic!("{sql}: no count"))
    }

    /// The fault `sql` meets, taken once (a fault still letting statements pass counts this one).
    fn fault(&self, sql: &str) -> bool {
        let mut faults = self.faults.lock().unwrap();
        match faults.iter().position(|(f, _)| sql.contains(f.as_str())) {
            Some(i) if faults[i].1 > 0 => {
                faults[i].1 -= 1;
                false
            }
            Some(i) => {
                faults.remove(i);
                true
            }
            None => false,
        }
    }

    fn execute(&self, conn: &rusqlite::Connection, stmt: &J) -> Result<J, J> {
        let sql = stmt["sql"].as_str().unwrap_or_default();
        self.sent.lock().unwrap().push(sql.to_string());
        if self.fault(sql) {
            return Err(json!({"message": "injected: the database failed this statement"}));
        }
        let error = |e: rusqlite::Error| json!({ "message": e.to_string() });
        let mut st = conn.prepare(sql).map_err(error)?;
        let args = stmt["args"].as_array().cloned().unwrap_or_default();
        for (i, a) in args.iter().enumerate() {
            st.raw_bind_parameter(i + 1, to_sql(a)).map_err(error)?;
        }
        let cols: Vec<String> = st.column_names().into_iter().map(String::from).collect();
        let before = conn.total_changes();
        let mut out = Vec::new();
        {
            let mut rows = st.raw_query();
            while let Some(row) = rows.next().map_err(error)? {
                let mut values = Vec::with_capacity(cols.len());
                for i in 0..cols.len() {
                    let value = row.get_ref(i).map_err(error)?;
                    // what the pinned sqld answers for a text that is no UTF-8 is not known (an error, a replacement
                    // character, a panic): the stand-in refuses the statement, the harshest of them, so a read that selects such
                    // a column as it is fails here (X-DELTA-OFFSITE6-6)
                    if matches!(value, ValueRef::Text(t) if std::str::from_utf8(t).is_err()) {
                        return Err(json!({"message": "a text that is no UTF-8 in the answer"}));
                    }
                    values.push(to_json(value));
                }
                out.push(J::Array(values));
            }
        }
        let changed = if conn.total_changes() > before {
            conn.changes()
        } else {
            0
        };
        let rowid = conn.last_insert_rowid();
        Ok(json!({
            "cols": cols.iter().map(|c| json!({ "name": c })).collect::<Vec<_>>(),
            "rows": out,
            "affected_row_count": changed,
            "last_insert_rowid": if rowid == 0 { J::Null } else { J::String(rowid.to_string()) },
        }))
    }

    /// A batch: each step only when its condition holds, as sqld runs it. `fail_step`: the step
    /// that fails as a database fails it instead of running (the cut matrix).
    fn batch(&self, conn: &rusqlite::Connection, steps: &[J], fail_step: Option<usize>) -> J {
        // the queued one-off scenarios whose needle one of this batch's statements contains
        let sqls: Vec<&str> = steps
            .iter()
            .map(|s| s["stmt"]["sql"].as_str().unwrap_or_default())
            .collect();
        let take = |list: &Mutex<Vec<String>>| {
            let mut list = list.lock().unwrap();
            let at = list
                .iter()
                .position(|n| sqls.iter().any(|q| q.contains(n.as_str())));
            at.map(|i| list.remove(i)).is_some()
        };
        if take(&self.begin_refused) {
            // as sqld answers: step 0 errors, every later step and COMMIT are skipped, and
            // ROLLBACK runs and has no transaction to end
            let k = steps.len();
            let mut errors = vec![J::Null; k];
            errors[0] =
                json!({"message": "SQLite error: database is locked", "code": "SQLITE_BUSY"});
            errors[k - 1] = json!({"message": "SQLite error: cannot rollback - no transaction is active", "code": "SQLITE_ERROR"});
            return json!({ "step_results": vec![J::Null; k], "step_errors": errors });
        }
        let lies = take(&self.commit_lies);
        let mut results: Vec<J> = Vec::with_capacity(steps.len());
        let mut errors: Vec<J> = Vec::with_capacity(steps.len());
        for (at, step) in steps.iter().enumerate() {
            let runs = match step.get("condition") {
                None | Some(J::Null) => true,
                Some(c) => holds(c, &results, &errors),
            };
            let (result, error) = if runs && fail_step == Some(at) {
                self.sent
                    .lock()
                    .unwrap()
                    .push(step["stmt"]["sql"].as_str().unwrap_or_default().to_string());
                (J::Null, injected())
            } else if runs {
                match self.execute(conn, &step["stmt"]) {
                    Ok(r) => (r, J::Null),
                    Err(e) => (J::Null, e),
                }
            } else {
                (J::Null, J::Null)
            };
            // a COMMIT that went in, reported failed: the ROLLBACK after it then runs for real
            // and finds no transaction ("cannot rollback - no transaction is active")
            let (result, error) = if lies && step["stmt"]["sql"] == "COMMIT" && error.is_null() {
                (
                    J::Null,
                    json!({"message": "SQLite error: disk I/O error", "code": "SQLITE_IOERR"}),
                )
            } else {
                (result, error)
            };
            results.push(result);
            errors.push(error);
        }
        json!({ "step_results": results, "step_errors": errors })
    }

    /// The pipeline `body` run. `fail_last`: its last statement - the last of its last request,
    /// a batch's last step before COMMIT - fails as a database fails it instead of running (the
    /// cut matrix, [`How::Fails`]).
    fn pipeline(&self, body: &[u8], fail_last: bool) -> J {
        let v: J = serde_json::from_slice(body).unwrap_or_default();
        let conn = self.conn.lock().unwrap();
        // another writer's statements first, when this request sends what they wait for
        let text = String::from_utf8_lossy(body);
        let due = {
            let mut list = self.interleaved.lock().unwrap();
            let at = list
                .iter()
                .position(|(needle, _)| text.contains(needle.as_str()));
            at.map(|i| list.remove(i).1)
        };
        if let Some(sql) = due {
            conn.execute_batch(&sql)
                .unwrap_or_else(|e| panic!("the interleaved writer's {sql}: {e}"));
        }
        let mut results = Vec::new();
        let requests = v["requests"].as_array().cloned().unwrap_or_default();
        let last = requests
            .iter()
            .rposition(|r| matches!(r["type"].as_str(), Some("execute") | Some("batch")));
        for (at, r) in requests.into_iter().enumerate() {
            let cut = fail_last && last == Some(at);
            let answer = match r["type"].as_str() {
                Some("execute") if cut => {
                    let sql = r["stmt"]["sql"].as_str().unwrap_or_default();
                    self.sent.lock().unwrap().push(sql.to_string());
                    Err(injected())
                }
                Some("execute") => self
                    .execute(&conn, &r["stmt"])
                    .map(|result| json!({"type": "execute", "result": result})),
                Some("batch") => {
                    let steps = r["batch"]["steps"].as_array().cloned().unwrap_or_default();
                    // BEGIN, the statements, COMMIT, ROLLBACK: the last statement is three from the end
                    let fail_step = cut.then(|| steps.len().saturating_sub(3));
                    Ok(json!({"type": "batch", "result": self.batch(&conn, &steps, fail_step)}))
                }
                _ => Ok(json!({"type": "close"})),
            };
            results.push(match answer {
                Ok(response) => json!({"type": "ok", "response": response}),
                Err(error) => json!({"type": "error", "error": error}),
            });
        }
        // a transaction a batch left open ends with its stream, as on sqld
        if !conn.is_autocommit() {
            let _ = conn.execute_batch("ROLLBACK");
        }
        json!({ "results": results })
    }
}

/// The error of a statement a cut makes the database fail.
fn injected() -> J {
    json!({"message": "injected: the database failed this statement"})
}

/// Whether the batch condition `c` holds after the steps answered so far.
fn holds(c: &J, results: &[J], errors: &[J]) -> bool {
    let step = || c["step"].as_u64().map(|i| i as usize);
    match c["type"].as_str() {
        Some("ok") => step().is_some_and(|i| results.get(i).is_some_and(|r| !r.is_null())),
        Some("error") => step().is_some_and(|i| errors.get(i).is_some_and(|e| !e.is_null())),
        Some("not") => !holds(&c["cond"], results, errors),
        Some("and") => c["conds"]
            .as_array()
            .is_some_and(|a| a.iter().all(|x| holds(x, results, errors))),
        Some("or") => c["conds"]
            .as_array()
            .is_some_and(|a| a.iter().any(|x| holds(x, results, errors))),
        _ => false,
    }
}

fn to_sql(v: &J) -> SqlValue {
    match v["type"].as_str() {
        Some("integer") => v["value"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .or_else(|| v["value"].as_i64())
            .map_or(SqlValue::Null, SqlValue::Integer),
        Some("float") => v["value"].as_f64().map_or(SqlValue::Null, SqlValue::Real),
        Some("text") => SqlValue::Text(v["value"].as_str().unwrap_or_default().to_string()),
        Some("blob") => v["base64"]
            .as_str()
            .and_then(azlin_proto::b64_decode)
            .map_or(SqlValue::Null, SqlValue::Blob),
        _ => SqlValue::Null,
    }
}

/// A plain JSON value (a script's row) as SQLite's.
fn plain_sql(v: &J) -> SqlValue {
    match v {
        J::Null => SqlValue::Null,
        J::Bool(b) => SqlValue::Integer(i64::from(*b)),
        J::Number(n) => n
            .as_i64()
            .map(SqlValue::Integer)
            .or_else(|| n.as_f64().map(SqlValue::Real))
            .unwrap_or(SqlValue::Null),
        J::String(s) => SqlValue::Text(s.clone()),
        other => SqlValue::Text(other.to_string()),
    }
}

fn to_json(v: ValueRef<'_>) -> J {
    match v {
        ValueRef::Null => json!({ "type": "null" }),
        ValueRef::Integer(i) => json!({ "type": "integer", "value": i.to_string() }),
        ValueRef::Real(f) => json!({ "type": "float", "value": f }),
        ValueRef::Text(t) => json!({ "type": "text", "value": String::from_utf8_lossy(t) }),
        ValueRef::Blob(b) => json!({ "type": "blob", "base64": azlin_proto::b64(b) }),
    }
}

impl HttpPost for Sqlite {
    fn post_json<'a>(
        &'a self,
        _url: &'a str,
        _bearer: Option<&'a str>,
        body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        // the ordinal of this request, and the matrix's cut when it is due
        let ordinal = {
            let mut n = self.requests.lock().unwrap();
            *n += 1;
            *n
        };
        if self.dead.lock().unwrap().is_some_and(|at| ordinal >= at) {
            return Box::pin(async { Err("injected: this run is dead".to_string()) });
        }
        let work = {
            let mut before = self.before.lock().unwrap();
            let due = before.as_ref().is_some_and(|(at, _)| *at == ordinal);
            before.take_if(|_| due).map(|(_, work)| work)
        };
        if let Some(work) = work {
            work();
        }
        let cut_by_ordinal = {
            let mut cut = self.cut.lock().unwrap();
            match *cut {
                Some((at, how)) if at == ordinal => {
                    *cut = None;
                    self.fired.lock().unwrap().push(how);
                    Some(how)
                }
                _ => None,
            }
        };
        match cut_by_ordinal {
            Some(How::NeverArrives) => {
                return Box::pin(async { Err("injected: the request never arrived".to_string()) })
            }
            Some(How::AnswerLost) => {
                let _ran = self.pipeline(&body, false);
                return Box::pin(async { Err("injected: the answer was lost".to_string()) });
            }
            Some(How::Fails) => {
                let answer = serde_json::to_vec(&self.pipeline(&body, true)).unwrap_or_default();
                return Box::pin(async move { Ok((200, answer)) });
            }
            None => {}
        }
        let cut = {
            let text = String::from_utf8_lossy(&body);
            let mut list = self.transport.lock().unwrap();
            let at = list.iter().position(|(n, _)| text.contains(n.as_str()));
            at.map(|i| list.remove(i).1)
        };
        match cut {
            Some(false) => {
                return Box::pin(async { Err("injected: the request never arrived".to_string()) })
            }
            Some(true) => {
                let _ran = self.pipeline(&body, false);
                return Box::pin(async { Err("injected: the answer was lost".to_string()) });
            }
            None => {}
        }
        let answer = serde_json::to_vec(&self.pipeline(&body, false)).unwrap_or_default();
        {
            let mut largest = self.largest.lock().unwrap();
            *largest = (*largest).max(answer.len());
        }
        // sqld refuses an answer above its limit, as the pinned one does (`--max-response-size`): ten rows of a megabyte
        // are an error of the whole read (X-DELTA-OFFSITE5-2)
        if answer.len() > azlin_proto::release::SQLD_MAX_RESPONSE_BYTES.to_usize() {
            return Box::pin(async {
                Ok((500, br#"{"message":"Response is too large"}"#.to_vec()))
            });
        }
        Box::pin(async move { Ok((200, answer)) })
    }
}

/// The token of drive `d_x`'s owner family `f_p` that [`seed_drive`] makes.
pub(crate) const TOKEN: &str = crate::drives::pending_tests::TOKEN;

/// Drive `d_x` (bucket `d-x` on block 1) in `status`, paid until `period_until`, with its owner's
/// family `f_p` at [`TOKEN`]: the rows as the server writes them, signed and MAC'd by the test
/// server's master, at `t`.
pub(crate) fn seed_drive(db: &Sqlite, status: &str, period_until: i64, t: i64) {
    use azlin_proto::control::{Bucket, ReadOnlyWhy};
    use azlin_proto::rowsig::{self, FamilyRow};
    let master = azlin_proto::master::MasterKey::new(0, [7; 32]);
    let key = azlin_proto::keys::BoxKey::generate();
    db.exec(&format!(
        "insert into blocks(id, name, endpoint, box_pubkey, k, m, backend, created_at) values(1, 'b1', 'http://127.0.0.1:9000', '{}', 2, 1, 'local', 1)",
        key.public_b64()
    ));
    db.sign_rows();
    let bucket = Bucket {
        name: "d-x".into(),
        block_id: 1,
        quota_bytes: azlin_proto::units::ByteSize::gib(1),
        read_only: false,
        canary: false,
        created_at: t - 86_400,
        deleted_at: None,
        retention_days: azlin_proto::units::Days::new(14),
        lockdown_until: None,
        ban_until: None,
        read_only_reason: ReadOnlyWhy::Unpaid,
    };
    db.stmt(&rowsig::bucket_insert(&master, &bucket));
    db.exec(&format!(
        "insert into drives(id, bucket, block_id, tier, quota_bytes, status, period_until, created_at) values('d_x', 'd-x', 1, '100GB', {}, '{status}', {period_until}, {})",
        1i64 << 30,
        t - 86_400
    ));
    let family = FamilyRow {
        family: "f_p".into(),
        drive: "d_x".into(),
        member: "owner".into(),
        current_hash: crate::token_hash(TOKEN),
        generation: 0,
        used_hashes: String::new(),
        created_at: t - 86_400,
        last_used_at: Some(t - 86_400),
        revoked_at: None,
        current_used: true,
    };
    db.stmt(&azlin_proto::private::rows::family_insert(&master, &family));
    db.exec(&format!(
        "insert into drive_members(drive, member, role, added_at) values('d_x', 'owner', 'owner', {})",
        t - 86_400
    ));
}

/// The entitlement [`seed_drive`] gives drive `d_x`: `status`, paid until `period_until`.
pub(crate) fn seeded(status: &str, period_until: i64) -> azlin_proto::rowsig::DriveFields {
    azlin_proto::rowsig::DriveFields {
        id: "d_x".into(),
        bucket: "d-x".into(),
        tier: "100GB".into(),
        quota_bytes: azlin_proto::units::ByteSize::from_i64(1i64 << 30).unwrap_or_default(),
        status: status.into(),
        period_until: Some(azlin_proto::units::UnixSecs::new(period_until)),
        recovery_keys: azlin_proto::rowsig::RecoveryKeys::NeverHad,
    }
}

/// The SQL of the write that makes drive `d_x` look like `f` at `version`, MAC'd as the token
/// server MACs it (WO-1): another request's change landing between a read and a write
/// ([`Sqlite::interleave`]), or a drive row the server wrote earlier. A raw `update` of a row that
/// has a version would leave a MAC that no longer verifies.
pub(crate) fn signed_drive_sql(f: &azlin_proto::rowsig::DriveFields, version: i64) -> String {
    let master = azlin_proto::master::MasterKey::new(0, [7; 32]);
    let mac = azlin_proto::rowsig::row_mac(&master, &azlin_proto::rowsig::drive_msg(f, version));
    format!(
        "update drives set tier = '{}', quota_bytes = {}, status = '{}', period_until = {}, had_recovery_key = {}, version = {version}, mac = '{mac}' where id = '{}'",
        f.tier,
        f.quota_bytes.get(),
        f.status,
        f.period_until.map_or("null".to_string(), |p| p.get().to_string()),
        f.recovery_keys.stored(),
        f.id
    )
}

/// A second drive `d_y` (bucket `d-y` on block 1, the block [`seed_drive`] made) in `status`, paid
/// until `period_until`, with its owner's member: the rows as the server writes them, signed by the
/// test server's master, at `t`. For the tests of a sweep over several drives.
pub(crate) fn seed_second_drive(db: &Sqlite, status: &str, period_until: i64, t: i64) {
    use azlin_proto::control::{Bucket, ReadOnlyWhy};
    let master = azlin_proto::master::MasterKey::new(0, [7; 32]);
    let bucket = Bucket {
        name: "d-y".into(),
        block_id: 1,
        quota_bytes: azlin_proto::units::ByteSize::gib(1),
        read_only: false,
        canary: false,
        created_at: t - 86_400,
        deleted_at: None,
        retention_days: azlin_proto::units::Days::new(14),
        lockdown_until: None,
        ban_until: None,
        read_only_reason: ReadOnlyWhy::Unpaid,
    };
    db.stmt(&azlin_proto::rowsig::bucket_insert(&master, &bucket));
    db.exec(&format!(
        "insert into drives(id, bucket, block_id, tier, quota_bytes, status, period_until, created_at) values('d_y', 'd-y', 1, '100GB', {}, '{status}', {period_until}, {})",
        1i64 << 30,
        t - 86_400
    ));
    db.exec(&format!(
        "insert into drive_members(drive, member, role, added_at) values('d_y', 'owner', 'owner', {})",
        t - 86_400
    ));
}

/// Bucket `name` made read-only for a reason only a newer build knows: this build cannot change
/// the row ([`azlin_proto::rowsig::BucketRow::change`] refuses it, it would lose the reason), so
/// every write of that drive's bucket fails while the other drives' go on.
pub(crate) fn unwritable_bucket(db: &Sqlite, name: &str) {
    db.exec(&format!(
        "update buckets set read_only = 1, read_only_reason = 'from_a_newer_build' where name = '{name}'"
    ));
}

/// The bucket `d-x` changed by `change` as the server changes it (signed, its holds kept).
pub(crate) fn change_bucket(
    svc: &Service<Sqlite>,
    change: impl Fn(&mut azlin_proto::control::Bucket, &mut azlin_proto::control::Holds),
) {
    let master = azlin_proto::master::MasterKey::new(0, [7; 32]);
    let done = crate::tests::ready(azlin_proto::rowsig::update_bucket(
        &svc.db, &master, "d-x", change,
    ));
    assert_eq!(done.ok(), Some(true), "the bucket changed");
}

/// A token server on a fresh [`Sqlite`] selling from `ladders` (signed or not): the price
/// tests' operator key, its signed map and this year's issuer keys in place, as
/// [`crate::price_tests::priced`] has them on a script.
pub(crate) fn priced_sqlite(
    ladders: &[(azlin_proto::prices::Ladder, bool)],
) -> (Service<Sqlite>, Sqlite) {
    let (svc, db) = sqlite_service();
    for (needle, rows) in crate::price_tests::priced_answers(ladders) {
        db.insert_rows(needle.trim_start_matches("from "), &rows);
    }
    {
        let mut cfg = svc.cfg.lock().unwrap();
        let year = cfg.year;
        for id in crate::tiers::known_tier_ids() {
            cfg.issuer_keys
                .insert(format!("{id}/{year}"), "a key".into());
        }
    }
    (svc.with_prices(crate::price_tests::prices_cfg()), db)
}

/// A token server on a fresh [`Sqlite`], and the database.
pub(crate) fn sqlite_service() -> (Service<Sqlite>, Sqlite) {
    let db = Sqlite::new();
    let cfg = crate::tests::service(false).config();
    let svc = Service::new(Client::new(db.clone(), "http://127.0.0.1:1", None), cfg);
    (svc, db)
}

/// The stand-in runs Hrana as Turso does: a transaction's check that does not hold rolls back
/// what came before it, a compare-and-set that changed nothing is refused, and a UNIQUE conflict
/// is the database's error.
#[test]
fn the_sqlite_stand_in_runs_transactions_and_their_checks() {
    use azlin_proto::hrana::{Check, Stmt, Tx, TxError};
    let (svc, db) = sqlite_service();
    db.exec(
        "create table t (id integer primary key, v integer not null); insert into t values (1, 1);",
    );
    use crate::tests::ready;
    let mut tx = Tx::new();
    tx.push(Stmt::new("update t set v = 2 where id = 1", vec![]));
    tx.cas(
        Stmt::new("update t set v = 3 where id = 1 and v = 9", vec![]),
        "stale",
    );
    let refused = ready(svc.db.commit(&tx));
    assert!(
        matches!(refused, Err(TxError::Refused(ref w)) if w == "stale"),
        "{refused:?}"
    );
    assert_eq!(
        db.column("select v from t"),
        vec![Some("1".into())],
        "rolled back"
    );
    let mut tx = Tx::new();
    tx.check(
        Check::Exists(
            "select 1 from t where v = ?".into(),
            azlin_proto::args![1i64],
        ),
        "there",
    )
    .push(Stmt::new("update t set v = 5 where id = 1", vec![]));
    ready(svc.db.commit(&tx)).unwrap();
    assert_eq!(db.column("select v from t"), vec![Some("5".into())]);
    let dup = ready(svc.db.execute("insert into t values (1, 7)", vec![]));
    let msg = format!("{:?}", dup.unwrap_err());
    assert!(msg.contains("UNIQUE"), "{msg}");
    db.fail_once("update t");
    let failed = ready(svc.db.execute("update t set v = 6", vec![]));
    assert!(failed.is_err(), "the injected fault fires once");
    ready(svc.db.execute("update t set v = 6", vec![])).unwrap();
    assert_eq!(db.count("from t where v = 6"), 1);
    // the second matching statement fails, the first and the third run
    db.fail_nth("update t", 2);
    ready(svc.db.execute("update t set v = 7", vec![])).unwrap();
    assert!(ready(svc.db.execute("update t set v = 8", vec![])).is_err());
    ready(svc.db.execute("update t set v = 9", vec![])).unwrap();
    assert_eq!(db.count("from t where v = 9"), 1);
    // an answer lost after the database ran it, and a request that never arrived
    db.lose_answer_once("set v = 10");
    let lost = ready(svc.db.execute("update t set v = 10", vec![]));
    assert!(lost.is_err_and(|e| e.may_have_applied()), "maybe applied");
    assert_eq!(db.count("from t where v = 10"), 1, "and it was");
    db.drop_request_once("set v = 11");
    let dropped = ready(svc.db.execute("update t set v = 11", vec![]));
    assert!(
        dropped.is_err_and(|e| e.may_have_applied()),
        "maybe applied"
    );
    assert_eq!(db.count("from t where v = 11"), 0, "but it was not");
}

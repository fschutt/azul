//! The database of a run: an SQLite file (turso, pure Rust, the engine azul's own `Db` runs on) with the
//! tables `samples` (one row for each sample), `events` (one row for each event) and `steps` (one row for each
//! step: min, mean and max of CPU and memory, and the time in each wait class). Numbers, node names and
//! program names only.
//!
//! turso's IO is synchronous inside the process, so its futures complete without a reactor and a busy-polling
//! `block_on` is enough.

use std::{
    fs,
    future::Future,
    path::{Path, PathBuf},
    pin::pin,
    task::{Context, Poll, Waker},
};

use turso::{params::Params, Builder, Connection, Database, Value};

use crate::{
    metrics::{Event, Kind, Sample, FIELDS},
    metrics_flow::Sink,
    metrics_report::{EventRow, RunData, SampleRow, StepSummary},
};

/// What the table `meta` names as the format.
pub const FORMAT: &str = "azci.metrics 1";

fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(out) = future.as_mut().poll(&mut context) {
            return out;
        }
        std::hint::spin_loop();
    }
}

/// The columns of the table `steps`, in the order of [`step_values`].
static STEP_COLUMNS: [(&str, &str); 41] = [
    ("node", "TEXT"),
    ("job", "INTEGER"),
    ("step", "INTEGER"),
    ("program", "TEXT"),
    ("queued_ms", "INTEGER"),
    ("chosen_ms", "INTEGER"),
    ("start_ms", "INTEGER"),
    ("end_ms", "INTEGER"),
    ("exit_code", "INTEGER"),
    ("wall_ms", "INTEGER"),
    ("cpu_ms", "INTEGER"),
    ("cpu_pct_min", "REAL"),
    ("cpu_pct_mean", "REAL"),
    ("cpu_pct_max", "REAL"),
    ("rss_kb_min", "REAL"),
    ("rss_kb_mean", "REAL"),
    ("rss_kb_max", "REAL"),
    ("rss_peak_kb", "INTEGER"),
    ("wasm_kb_max", "INTEGER"),
    ("procs_max", "INTEGER"),
    ("threads_max", "INTEGER"),
    ("runnable_max", "INTEGER"),
    ("minflt", "INTEGER"),
    ("majflt", "INTEGER"),
    ("rd_bytes", "INTEGER"),
    ("wr_bytes", "INTEGER"),
    ("rchar", "INTEGER"),
    ("wchar", "INTEGER"),
    ("inodes_free_min", "INTEGER"),
    ("disk_free_kb_min", "INTEGER"),
    ("net_in", "INTEGER"),
    ("net_out", "INTEGER"),
    ("sampler_cpu_ms", "INTEGER"),
    ("samples", "INTEGER"),
    ("wait_queue_ms", "INTEGER"),
    ("wait_tool_ms", "INTEGER"),
    ("wait_cache_ms", "INTEGER"),
    ("wait_needs_ms", "INTEGER"),
    ("wait_idle_ms", "INTEGER"),
    ("wait_total_ms", "INTEGER"),
    ("workarounds", "TEXT"),
];

fn int(n: u64) -> Value {
    Value::Integer(i64::try_from(n).unwrap_or(i64::MAX))
}

fn optional(n: Option<u64>) -> Value {
    n.map_or(Value::Null, int)
}

fn text(s: &str) -> Value {
    Value::Text(s.to_string())
}

fn step_values(s: &StepSummary) -> Vec<Value> {
    let waits: u64 = s.wait_ms.iter().sum();
    vec![
        text(&s.node),
        int(s.job),
        optional(s.step.map(|n| n as u64)),
        text(&s.program),
        optional(s.queued_ms),
        optional(s.chosen_ms),
        int(s.start_ms),
        int(s.end_ms),
        s.exit.map_or(Value::Null, Value::Integer),
        int(s.wall_ms),
        int(s.cpu_ms),
        Value::Real(s.cpu_pct.min),
        Value::Real(s.cpu_pct.mean),
        Value::Real(s.cpu_pct.max),
        Value::Real(s.rss_kb.min),
        Value::Real(s.rss_kb.mean),
        Value::Real(s.rss_kb.max),
        int(s.rss_peak_kb),
        optional(s.wasm_kb_max),
        int(u64::from(s.procs_max)),
        int(u64::from(s.threads_max)),
        int(u64::from(s.runnable_max)),
        int(s.minflt),
        int(s.majflt),
        int(s.rd_bytes),
        int(s.wr_bytes),
        int(s.rchar),
        int(s.wchar),
        optional(s.inodes_free_min),
        optional(s.disk_free_kb_min),
        int(s.net_in),
        int(s.net_out),
        int(s.sampler_cpu_ms),
        int(s.samples as u64),
        int(s.wait_ms[0]),
        int(s.wait_ms[1]),
        int(s.wait_ms[2]),
        int(s.wait_ms[3]),
        int(s.wait_ms[4]),
        int(waits),
        text(&s.workarounds.iter().map(|(id, keeps)| format!("{id}:{keeps}")).collect::<Vec<_>>().join(",")),
    ]
}

fn integer(value: &Value) -> i64 {
    match value {
        Value::Integer(n) => *n,
        Value::Real(r) => *r as i64,
        _ => 0,
    }
}

fn unsigned(value: &Value) -> u64 {
    u64::try_from(integer(value)).unwrap_or(0)
}

fn maybe(value: &Value) -> Option<u64> {
    match value {
        Value::Null => None,
        other => Some(unsigned(other)),
    }
}

#[cfg(test)]
fn real(value: &Value) -> f64 {
    match value {
        Value::Real(r) => *r,
        Value::Integer(n) => *n as f64,
        _ => 0.0,
    }
}

fn string(value: &Value) -> String {
    match value {
        Value::Text(t) => t.clone(),
        _ => String::new(),
    }
}

/// One database, open.
pub struct Db {
    path: PathBuf,
    _database: Database,
    connection: Connection,
}

impl Db {
    fn error(path: &Path, why: impl std::fmt::Display) -> String {
        format!("{}: {why}", path.display())
    }

    /// Opens the database at `path`, and makes it, with its folder, if it is not there.
    pub fn open(path: &Path) -> Result<Db, String> {
        if let Some(folder) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            fs::create_dir_all(folder).map_err(|e| Db::error(path, e))?;
        }
        let name = path.to_str().ok_or_else(|| Db::error(path, "the path is not UTF-8"))?;
        let database = block_on(Builder::new_local(name).build()).map_err(|e| Db::error(path, e))?;
        let connection = database.connect().map_err(|e| Db::error(path, e))?;
        let db = Db { path: path.to_path_buf(), _database: database, connection };
        db.execute("CREATE TABLE IF NOT EXISTS meta (key TEXT NOT NULL, value TEXT NOT NULL)", Vec::new())?;
        match db.meta("format")? {
            Some(format) if format != FORMAT => return Err(Db::error(path, format!("this is a database of format {format:?}"))),
            Some(_) => {}
            None => db.set_meta("format", FORMAT)?,
        }
        let fields: String = FIELDS.iter().map(|f| format!(", {f} INTEGER NOT NULL")).collect();
        db.execute(&format!("CREATE TABLE IF NOT EXISTS samples (node TEXT NOT NULL, job INTEGER NOT NULL, step INTEGER, n INTEGER NOT NULL{fields})"), Vec::new())?;
        db.execute(
            "CREATE TABLE IF NOT EXISTS events (node TEXT NOT NULL, job INTEGER NOT NULL, step INTEGER, n INTEGER NOT NULL, \
             t_ms INTEGER NOT NULL, kind TEXT NOT NULL, value INTEGER NOT NULL, program TEXT NOT NULL)",
            Vec::new(),
        )?;
        let columns: Vec<String> = STEP_COLUMNS.iter().map(|(name, kind)| format!("{name} {kind}")).collect();
        db.execute(&format!("CREATE TABLE IF NOT EXISTS steps ({})", columns.join(", ")), Vec::new())?;
        Ok(db)
    }

    /// Opens a database that is there.
    pub fn open_existing(path: &Path) -> Result<Db, String> {
        if !path.is_file() {
            return Err(Db::error(path, "there is no such file"));
        }
        Db::open(path)
    }

    fn execute(&self, sql: &str, params: Vec<Value>) -> Result<u64, String> {
        block_on(self.connection.execute(sql, Params::Positional(params))).map_err(|e| Db::error(&self.path, e))
    }

    fn rows(&self, sql: &str) -> Result<Vec<Vec<Value>>, String> {
        let mut rows = block_on(self.connection.query(sql, Params::Positional(Vec::new()))).map_err(|e| Db::error(&self.path, e))?;
        let mut out = Vec::new();
        while let Some(row) = block_on(rows.next()).map_err(|e| Db::error(&self.path, e))? {
            out.push((0..row.column_count()).map(|i| row.get_value(i).unwrap_or(Value::Null)).collect());
        }
        Ok(out)
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>, String> {
        let rows = block_on(self.connection.query("SELECT value FROM meta WHERE key = ?", Params::Positional(vec![text(key)])))
            .map_err(|e| Db::error(&self.path, e))?;
        let mut rows = rows;
        match block_on(rows.next()).map_err(|e| Db::error(&self.path, e))? {
            Some(row) => Ok(row.get_value(0).ok().map(|v| string(&v))),
            None => Ok(None),
        }
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<(), String> {
        self.execute("DELETE FROM meta WHERE key = ?", vec![text(key)])?;
        self.execute("INSERT INTO meta (key, value) VALUES (?, ?)", vec![text(key), text(value)])?;
        Ok(())
    }

    /// Runs `work` in one transaction: all of it or none.
    fn transaction(&self, work: impl FnOnce(&Db) -> Result<(), String>) -> Result<(), String> {
        self.execute("BEGIN", Vec::new())?;
        match work(self) {
            Ok(()) => self.execute("COMMIT", Vec::new()).map(|_| ()),
            Err(why) => {
                let _ = self.execute("ROLLBACK", Vec::new());
                Err(why)
            }
        }
    }

    /// The rows of the table `steps`, as they were written.
    #[cfg(test)]
    pub fn steps(&self) -> Result<Vec<StepSummary>, String> {
        use crate::metrics_report::Spread;
        let names: Vec<&str> = STEP_COLUMNS.iter().map(|(name, _)| *name).collect();
        let rows = self.rows(&format!("SELECT {} FROM steps", names.join(", ")))?;
        let mut steps: Vec<StepSummary> = rows
            .iter()
            .map(|r| StepSummary {
                node: string(&r[0]),
                job: unsigned(&r[1]),
                step: maybe(&r[2]).map(|n| n as usize),
                program: string(&r[3]),
                queued_ms: maybe(&r[4]),
                chosen_ms: maybe(&r[5]),
                start_ms: unsigned(&r[6]),
                end_ms: unsigned(&r[7]),
                exit: match &r[8] {
                    Value::Null => None,
                    other => Some(integer(other)),
                },
                wall_ms: unsigned(&r[9]),
                cpu_ms: unsigned(&r[10]),
                cpu_pct: Spread { min: real(&r[11]), mean: real(&r[12]), max: real(&r[13]) },
                rss_kb: Spread { min: real(&r[14]), mean: real(&r[15]), max: real(&r[16]) },
                rss_peak_kb: unsigned(&r[17]),
                wasm_kb_max: maybe(&r[18]),
                procs_max: u32::try_from(unsigned(&r[19])).unwrap_or(u32::MAX),
                threads_max: u32::try_from(unsigned(&r[20])).unwrap_or(u32::MAX),
                runnable_max: u32::try_from(unsigned(&r[21])).unwrap_or(u32::MAX),
                minflt: unsigned(&r[22]),
                majflt: unsigned(&r[23]),
                rd_bytes: unsigned(&r[24]),
                wr_bytes: unsigned(&r[25]),
                rchar: unsigned(&r[26]),
                wchar: unsigned(&r[27]),
                inodes_free_min: maybe(&r[28]),
                disk_free_kb_min: maybe(&r[29]),
                net_in: unsigned(&r[30]),
                net_out: unsigned(&r[31]),
                sampler_cpu_ms: unsigned(&r[32]),
                samples: unsigned(&r[33]) as usize,
                wait_ms: [unsigned(&r[34]), unsigned(&r[35]), unsigned(&r[36]), unsigned(&r[37]), unsigned(&r[38])],
                workarounds: string(&r[40])
                    .split(',')
                    .filter_map(|pair| pair.split_once(':').map(|(id, keeps)| (id.to_string(), keeps.to_string())))
                    .collect(),
            })
            .collect();
        steps.sort_by(|a, b| (&a.node, a.job).cmp(&(&b.node, b.job)));
        Ok(steps)
    }
}

impl Sink for Db {
    fn name(&self) -> String {
        self.path.display().to_string()
    }

    fn add(&mut self, samples: &[SampleRow], events: &[EventRow]) -> Result<(), String> {
        if samples.is_empty() && events.is_empty() {
            return Ok(());
        }
        let marks = vec!["?"; FIELDS.len() + 4].join(", ");
        let sample_sql = format!("INSERT INTO samples (node, job, step, n, {}) VALUES ({marks})", FIELDS.join(", "));
        self.transaction(|db| {
            for row in samples {
                let mut values = vec![text(&row.node), int(row.job), optional(row.step.map(|s| s as u64)), int(row.n)];
                values.extend(row.sample.to_array().iter().map(|n| Value::Integer(*n)));
                db.execute(&sample_sql, values)?;
            }
            for row in events {
                let values = vec![
                    text(&row.node),
                    int(row.job),
                    optional(row.step.map(|s| s as u64)),
                    int(row.n),
                    int(row.event.t_ms),
                    text(row.event.kind.name()),
                    Value::Integer(row.event.value),
                    text(&row.event.program),
                ];
                db.execute("INSERT INTO events (node, job, step, n, t_ms, kind, value, program) VALUES (?, ?, ?, ?, ?, ?, ?, ?)", values)?;
            }
            Ok(())
        })
    }

    fn load(&mut self) -> Result<RunData, String> {
        let mut data = RunData { run: self.meta("run")?.unwrap_or_default(), ..RunData::default() };
        let sql = format!("SELECT node, job, step, n, {} FROM samples", FIELDS.join(", "));
        for r in self.rows(&sql)? {
            let numbers: Vec<i64> = r[4..].iter().map(integer).collect();
            let Some(sample) = Sample::from_array(&numbers) else { continue };
            data.samples.push(SampleRow { node: string(&r[0]), job: unsigned(&r[1]), step: maybe(&r[2]).map(|n| n as usize), n: unsigned(&r[3]), sample });
        }
        for r in self.rows("SELECT node, job, step, n, t_ms, kind, value, program FROM events")? {
            let Some(kind) = Kind::parse(&string(&r[5])) else { continue };
            data.events.push(EventRow {
                node: string(&r[0]),
                job: unsigned(&r[1]),
                step: maybe(&r[2]).map(|n| n as usize),
                n: unsigned(&r[3]),
                event: Event { t_ms: unsigned(&r[4]), kind, value: integer(&r[6]), program: string(&r[7]) },
            });
        }
        data.samples.sort_by(|a, b| (&a.node, a.job, a.n).cmp(&(&b.node, b.job, b.n)));
        data.events.sort_by(|a, b| (&a.node, a.job, a.n).cmp(&(&b.node, b.job, b.n)));
        Ok(data)
    }

    fn write_steps(&mut self, steps: &[StepSummary]) -> Result<(), String> {
        let marks = vec!["?"; STEP_COLUMNS.len()].join(", ");
        let names: Vec<&str> = STEP_COLUMNS.iter().map(|(name, _)| *name).collect();
        let sql = format!("INSERT INTO steps ({}) VALUES ({marks})", names.join(", "));
        self.transaction(|db| {
            db.execute("DELETE FROM steps", Vec::new())?;
            for step in steps {
                db.execute(&sql, step_values(step))?;
            }
            Ok(())
        })?;
        // what is in the log of the database goes into the file, so that the file alone is the run; a database that
        // does not know the pragma keeps it in its log, which is read the same
        let _ = self.rows("PRAGMA wal_checkpoint(TRUNCATE)");
        Ok(())
    }
}

#[cfg(test)]
#[path = "metrics_db_test.rs"]
mod tests;

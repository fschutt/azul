//! `azinit logship` sends the node's logs to Turso: the durable log ring (`ring.rs`) as `node_logs`
//! chunks, and each boot's status (`status.rs`) as a `node_boot` row.
//!
//! It runs as a child of init, not inside it. Shipping needs DNS, TCP, TLS and HTTP, and PID 1 must
//! not inherit their panics, hangs and allocations. It is not part of s3d either, because s3d is
//! what is down when the logs matter most. init only writes files and logship only reads them, so
//! logship never blocks init. When logship crashes, init restarts it, and it goes on from what
//! Turso already has.
//!
//! It has a user of its own and sees neither the data disks nor node.toml: init reads its settings out
//! of node.toml ([`settings_of`]) and writes them to its standard input, and binds the rings of the data
//! disks where it may read them ([`ring_roots`]).

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use azlin_proto::hrana::{HranaError, Stmt};
use azlin_proto::Secret;

use super::ring::{Level, Record};
use crate::contract::started::{LogDatabase, LogSettings, Started};
use crate::util::http::ControlClient;
use crate::util::safe_fs;

/// A chunk holds at most this many lines ...
pub const CHUNK_LINES: usize = 256;
/// ... and at most this many bytes of NDJSON.
pub const CHUNK_BYTES: azlin_proto::units::ByteSize = azlin_proto::units::ByteSize::new(48 * 1024);
/// `node_logs` rows are kept this long (each node prunes its own).
pub const LOGS_KEPT_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(7 * 86_400);
/// `node_boot` rows are kept this long.
pub const BOOTS_KEPT_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(90 * 86_400);

/// The settings of logship in the node.toml `text`; none without a node id or a token. It also works on
/// a node.toml that does not parse as a whole, like a broken `[[net]]` table or a key from a newer
/// release, because that is exactly when the logs matter most.
pub fn settings_of(text: &str) -> Option<LogSettings> {
    let mut found = match toml::from_str::<toml::Table>(text) {
        Ok(table) => Found::in_table(&table),
        Err(_) => Found::in_lines(text),
    };
    let node_id = u64::try_from(found.node_id?).ok()?;
    let own = found
        .logs_address
        .take()
        .zip(token(found.logs_token.take()));
    let database = match own {
        Some((address, token)) => LogDatabase::Own { address, token },
        None => LogDatabase::Shared {
            control_url: found.control_url,
            token: token(found.control_token)?,
        },
    };
    Some(LogSettings {
        node_id,
        database,
        control_roots: found.control_roots,
    })
}

/// A token that is not empty.
fn token(read: Option<Secret<String>>) -> Option<Secret<String>> {
    let read = read?;
    let text = read.expose().trim();
    (!text.is_empty()).then(|| text.into())
}

/// The values of node.toml that logship is made of, as far as they read.
#[derive(Default)]
struct Found {
    node_id: Option<i64>,
    control_token: Option<Secret<String>>,
    control_url: Option<String>,
    control_roots: Vec<String>,
    logs_address: Option<String>,
    logs_token: Option<Secret<String>>,
}

impl Found {
    fn in_table(t: &toml::Table) -> Found {
        let text = |v: Option<&toml::Value>| v.and_then(toml::Value::as_str).map(String::from);
        let roots = t.get("tls").and_then(|v| v.get("control_roots"));
        let roots = roots.and_then(toml::Value::as_array);
        let logs = |key: &str| text(t.get("logs").and_then(|v| v.get(key)));
        Found {
            node_id: t.get("node_id").and_then(toml::Value::as_integer),
            control_token: text(t.get("control_token")).map(Secret::new),
            control_url: text(t.get("control_url")),
            control_roots: roots
                .map(|a| a.iter().filter_map(|r| text(Some(r))).collect())
                .unwrap_or_default(),
            logs_address: logs("address"),
            logs_token: logs("token").map(Secret::new),
        }
    }

    /// The text is not even valid TOML: the keys are looked for line by line, each below its heading.
    fn in_lines(text: &str) -> Found {
        let mut found = Found::default();
        let mut heading = "";
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                heading = line;
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            let quoted = || {
                let inside = value.strip_prefix('"')?.strip_suffix('"')?;
                Some(inside.to_string())
            };
            match (heading, key.trim()) {
                ("", "node_id") => found.node_id = value.parse().ok(),
                ("", "control_token") => found.control_token = quoted().map(Secret::new),
                ("", "control_url") => found.control_url = quoted(),
                ("[logs]", "address") => found.logs_address = quoted(),
                ("[logs]", "token") => found.logs_token = quoted().map(Secret::new),
                _ => {}
            }
        }
        found
    }
}

/// One `node_logs` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    /// The ring sequence number of the first line. It is part of the row's primary key, so a chunk
    /// sent twice is ignored.
    pub seq: u64,
    /// The sequence number of the last line. After a restart, logship asks Turso for the highest
    /// `last_seq` of the boot and goes on after it.
    pub last_seq: u64,
    /// Unix seconds of the first line. The retention deletes rows by it.
    pub at: i64,
    /// Unix seconds of the last line.
    pub last_at: i64,
    /// The worst level of any line in it, stored in its own column.
    pub level: Level,
    /// The records as NDJSON, one per line, at most [`CHUNK_BYTES`].
    pub lines: String,
}

/// `records` (in order) as chunks of at most [`CHUNK_LINES`] lines and [`CHUNK_BYTES`] bytes.
pub fn chunks(records: &[Record]) -> Vec<Chunk> {
    let mut out = Vec::new();
    let mut cur: Option<Chunk> = None;
    let mut n = 0usize;
    for r in records {
        let line = r.to_json();
        let at = r.at_ms.div_euclid(1000);
        let full = cur.as_ref().is_some_and(|c| {
            n >= CHUNK_LINES || c.lines.len() + line.len() + 1 > CHUNK_BYTES.to_usize()
        });
        if full {
            out.extend(cur.take());
            n = 0;
        }
        let c = cur.get_or_insert_with(|| Chunk {
            seq: r.seq,
            last_seq: r.seq,
            at,
            last_at: at,
            level: r.level,
            lines: String::new(),
        });
        c.last_seq = r.seq;
        c.last_at = at;
        c.level = c.level.min(r.level);
        c.lines.push_str(&line);
        c.lines.push('\n');
        n += 1;
    }
    out.extend(cur);
    out
}

/// How fast logship ships. It is fast during the first 30 minutes of a boot and while an upgrade or
/// a rollback is under way, when fresh logs matter most, and normal otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Fast,
    Normal,
}

impl Mode {
    pub fn of(upgrade: Option<&str>, boot_age: Duration) -> Mode {
        let upgrading = upgrade.is_some_and(|u| {
            u.starts_with("pending:") || u.starts_with("handover:") || u.starts_with("rollback:")
        });
        if upgrading || boot_age < Duration::from_secs(30 * 60) {
            Mode::Fast
        } else {
            Mode::Normal
        }
    }
    /// How long logship sleeps between rounds.
    pub fn every(self) -> Duration {
        match self {
            Mode::Fast => Duration::from_secs(2),
            Mode::Normal => Duration::from_secs(15),
        }
    }
    /// The budget's refill rate in bytes per minute, and its cap (the largest burst).
    fn rate(self) -> (f64, f64) {
        match self {
            Mode::Fast => (1024.0 * 1024.0, 4.0 * 1024.0 * 1024.0),
            Mode::Normal => (256.0 * 1024.0, 1024.0 * 1024.0),
        }
    }
}

/// A byte budget (a token bucket), so a burst of log lines cannot swamp Turso. Over the budget only
/// warnings and errors go; the rest is counted.
#[derive(Debug, Clone)]
pub struct Budget {
    /// Bytes that may still be sent. [`Budget::refill`] adds to it, [`Budget::select`] spends it.
    /// Warnings and errors sent over the budget take it below zero, down to `-DEBT_MAX`.
    tokens: f64,
}

/// Warnings and errors that still go over the budget, per round.
pub const URGENT_OVER_BUDGET: usize = 200;
/// How far below zero those may take the budget. The debt is paid back before info lines go again.
const DEBT_MAX: f64 = 4.0 * 1024.0 * 1024.0;

impl Default for Budget {
    fn default() -> Self {
        Budget { tokens: 0.0 }
    }
}

impl Budget {
    /// Adds what `elapsed` earns at `mode`'s rate, up to the burst cap.
    pub fn refill(&mut self, mode: Mode, elapsed: Duration) {
        let (per_minute, burst) = mode.rate();
        self.tokens = (self.tokens + per_minute * elapsed.as_secs_f64() / 60.0).min(burst);
    }

    /// Picks what of `records` to send. Records go in order while the budget lasts. After that only
    /// warnings and errors go, at most [`URGENT_OVER_BUDGET`] per round. The rest is counted as
    /// skipped; those lines stay in the node's ring.
    pub fn select(&mut self, records: Vec<Record>) -> (Vec<Record>, u64) {
        let mut go = Vec::new();
        let mut skipped = 0u64;
        let mut over = false;
        let mut urgent = 0usize;
        for r in records {
            let cost = (r.message.len() + 64) as f64;
            if !over && self.tokens >= cost {
                self.tokens -= cost;
                go.push(r);
                continue;
            }
            over = true;
            if r.level <= Level::Warn && urgent < URGENT_OVER_BUDGET {
                self.tokens = (self.tokens - cost).max(-DEBT_MAX);
                urgent += 1;
                go.push(r);
            } else {
                skipped += 1;
            }
        }
        (go, skipped)
    }
}

/// `boot.json` as it goes into `node_boot`. `status.rs` writes the file; [`boot_stmt`] sends every
/// field.
#[derive(Debug, Clone, PartialEq)]
pub struct BootStatus {
    /// The boot key. With the node id it is the row's primary key.
    pub boot_id: String,
    /// Unix seconds when the boot started.
    pub started_at: i64,
    /// Unix seconds when the file was written. [`boot_status`] picks the newest copy by it, and the
    /// retention deletes rows by it.
    pub updated_at: i64,
    /// How far the boot got, one of the phases in `status.rs`.
    pub phase: String,
    /// The running release's version.
    pub release: String,
    /// The boot slot from the kernel command line (`azlin.slot`). None when it is not set.
    pub slot: Option<String>,
    /// The upgrade state, like `pending:<version>`. None when there was no upgrade in this boot.
    /// [`Mode::of`] ships fast while an upgrade or a rollback is under way.
    pub upgrade: Option<String>,
    /// init's newest warning in this boot, if any.
    pub last_error: Option<String>,
    /// Whether the clock was set (by SNTP, or SNTP is off). Before that, the times in the logs
    /// may be wrong.
    pub clock_ok: bool,
    /// Lines the ring took in this boot.
    pub lines: i64,
    /// Lines the ring lost in this boot.
    pub dropped: i64,
}

pub fn parse_status(json: &str) -> Option<BootStatus> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let text = |k: &str| v.get(k).and_then(|x| x.as_str()).map(String::from);
    let int = |k: &str| v.get(k).and_then(|x| x.as_i64());
    Some(BootStatus {
        boot_id: text("boot_id")?,
        started_at: int("started_at")?,
        updated_at: int("updated_at")?,
        phase: text("phase")?,
        release: text("release")?,
        slot: text("slot"),
        upgrade: text("upgrade"),
        last_error: text("last_error"),
        clock_ok: v.get("clock_ok").and_then(|x| x.as_bool()).unwrap_or(false),
        lines: int("lines").unwrap_or(0),
        dropped: int("dropped").unwrap_or(0),
    })
}

/// The `node_logs` inserts for `chunks`. A chunk sent twice is ignored, because the primary key is
/// (node, boot, seq).
pub fn log_stmts(node_id: u64, boot: &str, chunks: &[Chunk]) -> Vec<Stmt> {
    chunks
        .iter()
        .map(|c| {
            Stmt::new(
                format!("insert or ignore into node_logs(node_id, boot_id, seq, last_seq, at, last_at, level, lines, received_at) values(?1,?2,?3,?4,?5,?6,?7,?8,{})", azlin_proto::control::DB_NOW_SQL),
                azlin_proto::args![
                    node_id,
                    boot,
                    c.seq,
                    c.last_seq,
                    c.at,
                    c.last_at,
                    c.level.as_str(),
                    c.lines.clone()
                ],
            )
        })
        .collect()
}

/// The `node_boot` upsert of `st`.
/// The hourly retention at `now`: this node's log chunks older than
/// [`LOGS_KEPT_SECS`] and its boot rows not updated for [`BOOTS_KEPT_SECS`]. Other nodes' rows
/// are theirs to delete.
pub fn retention_stmts(
    node_id: u64,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::NodeClock>,
) -> [Stmt; 2] {
    let now = now.get();
    [
        Stmt::new(
            "delete from node_logs where node_id = ? and at < ?",
            azlin_proto::args![node_id, now - LOGS_KEPT_SECS.to_i64()],
        ),
        Stmt::new(
            "delete from node_boot where node_id = ? and updated_at < ?",
            azlin_proto::args![node_id, now - BOOTS_KEPT_SECS.to_i64()],
        ),
    ]
}

pub fn boot_stmt(node_id: u64, st: &BootStatus) -> Stmt {
    Stmt::new(
        format!(
            "insert into node_boot(node_id, boot_id, started_at, updated_at, phase, release, slot, upgrade, last_error, clock_ok, lines, dropped, received_at) \
             values(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,{}) on conflict(node_id, boot_id) do update set updated_at=excluded.updated_at, phase=excluded.phase, \
             release=excluded.release, slot=excluded.slot, upgrade=excluded.upgrade, last_error=excluded.last_error, clock_ok=excluded.clock_ok, \
             lines=excluded.lines, dropped=excluded.dropped, received_at=excluded.received_at",
            azlin_proto::control::DB_NOW_SQL
        ),
        azlin_proto::args![
            node_id,
            st.boot_id.clone(),
            st.started_at,
            st.updated_at,
            st.phase.clone(),
            st.release.clone(),
            st.slot.clone(),
            st.upgrade.clone(),
            st.last_error.clone(),
            st.clock_ok,
            st.lines,
            st.dropped
        ],
    )
}

/// The ring's root directories: the one on tmpfs, then each data disk's, sorted. init binds those of the
/// disks below [`DISK_RINGS`](crate::contract::files::DISK_RINGS), each under the label of its disk.
pub fn ring_roots() -> Vec<PathBuf> {
    ring_roots_in(
        Path::new(super::ring::TMP_ROOT),
        Path::new(crate::contract::files::DISK_RINGS),
    )
}

/// [`ring_roots`] for the tmpfs ring `tmp` and the folder `disks` with one ring for each disk.
pub(crate) fn ring_roots_in(tmp: &Path, disks: &Path) -> Vec<PathBuf> {
    let mut roots = vec![tmp.to_path_buf()];
    if let Ok(rd) = std::fs::read_dir(disks) {
        #[expect(
            clippy::disallowed_methods,
            reason = "X-ARCH30-3A-17 B a disk's log ring whose folder cannot be looked at is left out of this round's list: the list is only read to ship lines, nothing is deleted or marked shipped for it, and the next round looks again"
        )]
        let mut disks: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        disks.sort();
        roots.extend(disks);
    }
    roots
}

/// The boots in the rings: boot key -> its directories (a boot can have one on tmpfs and one on a
/// disk), and the keys oldest first.
fn boots_on_disk() -> (HashMap<String, Vec<PathBuf>>, Vec<String>) {
    boots_in(&ring_roots())
}

/// [`boots_on_disk`] in the ring roots `roots`.
pub(crate) fn boots_in(roots: &[PathBuf]) -> (HashMap<String, Vec<PathBuf>>, Vec<String>) {
    let mut map: HashMap<String, Vec<PathBuf>> = HashMap::new();
    let mut order: Vec<(u64, String)> = Vec::new();
    for root in roots {
        for dir in super::ring::boot_dirs(root) {
            let Some(boot) = super::ring::boot_of(&dir).map(String::from) else {
                continue;
            };
            if !map.contains_key(&boot) {
                order.push((super::ring::order_of(&dir).unwrap_or(0), boot.clone()));
            }
            map.entry(boot).or_default().push(dir);
        }
    }
    order.sort();
    (map, order.into_iter().map(|(_, b)| b).collect())
}

/// The running boot: the newest directory of the tmpfs ring (tmpfs holds this boot only).
fn current_boot() -> Option<String> {
    current_boot_in(Path::new(super::ring::TMP_ROOT))
}

/// [`current_boot`] of the tmpfs ring `tmp`.
pub(crate) fn current_boot_in(tmp: &Path) -> Option<String> {
    let dirs = super::ring::boot_dirs(tmp);
    dirs.last()
        .and_then(|d| super::ring::boot_of(d.as_path()))
        .map(String::from)
}

/// The newest `boot.json` of a boot's directories.
pub(crate) fn boot_status(dirs: &[PathBuf]) -> Option<(String, BootStatus)> {
    dirs.iter()
        .filter_map(|d| {
            let bytes = safe_fs::read_regular(&d.join(super::ring::STATUS_FILE), 64 * 1024).ok()?;
            let text = String::from_utf8(bytes).ok()?;
            let st = parse_status(&text)?;
            Some((text, st))
        })
        .max_by_key(|(_, st)| st.updated_at)
}

/// Prints one of logship's own lines on stderr. init forwards stderr into the ring.
fn say(level: &str, msg: &str) {
    // stderr is init's pipe; when that is gone there is nobody to tell
    let _ = writeln!(
        std::io::stderr(),
        "{}",
        say_line(
            azlin_proto::units::UnixSecs::new(crate::util::now()),
            level,
            msg
        )
    );
}

/// One of logship's own lines, without its newline: the time, the level in five columns, `logship:`
/// and the text - the shape of every line of the binary's log, which init reads the level from.
pub(crate) fn say_line(
    now: azlin_proto::units::UnixSecs<azlin_proto::units::NodeClock>,
    level: &str,
    msg: &str,
) -> String {
    format!(
        "{} {level:<5} logship: {msg}",
        azlin_proto::time::rfc3339(now.get())
    )
}

/// What logship knows about shipping one boot.
#[derive(Default)]
struct BootState {
    /// The sequence number of the last line Turso has, or that was skipped. None until Turso was
    /// asked: the first round of a boot asks for its highest `last_seq`.
    cursor: Option<u64>,
    /// The `boot.json` text sent last, so an unchanged status is not sent again.
    status_sent: Option<String>,
    /// When `status_sent` was sent. An earlier boot's status goes at most once a minute.
    status_sent_at: Option<Instant>,
}

struct Shipper {
    /// The node's id. Every row and every query is keyed by it.
    node_id: u64,
    /// The HTTP client for the database. None in a build without a control URL. init starts logship
    /// again when the token was renewed.
    client: Option<ControlClient>,
    /// Shipping state per boot key.
    boots: HashMap<String, BootState>,
    /// Limits the bytes per minute that go to Turso.
    budget: Budget,
    /// When the budget was refilled last.
    refilled: Instant,
    /// Lines over the budget that were not shipped since the last warning about them.
    skipped: u64,
    /// When logship last warned about skipped lines. It warns at most every 5 minutes.
    skipped_told: Instant,
    /// When `upkeep` last deleted old rows (hourly). None: not yet.
    pruned: Option<Instant>,
    /// When `upkeep` last wrote the block's addresses for init's scrubber (hourly). None: not yet.
    allowed: Option<Instant>,
}

/// Records of a boot after `after` from all its directories, in order, at most `limit`.
pub(crate) fn records_after(dirs: &[PathBuf], after: u64, limit: usize) -> Vec<Record> {
    let mut recs: Vec<Record> = dirs
        .iter()
        .flat_map(|d| super::ring::read_records_after(d, after, limit))
        .collect();
    recs.sort_by_key(|r| r.seq);
    recs.dedup_by_key(|r| r.seq);
    recs.truncate(limit);
    recs
}

/// At most this many lines of one boot per round.
const ROUND_LINES: usize = 1000;

impl Shipper {
    fn new(settings: &LogSettings) -> Shipper {
        let client = settings.database.address().map(|url| {
            crate::util::http::control_client_trusting(
                &url,
                Some(settings.database.token().expose_owned()),
                None,
                &settings.control_roots,
            )
        });
        Shipper {
            node_id: settings.node_id,
            client,
            boots: HashMap::new(),
            budget: Budget::default(),
            refilled: Instant::now(),
            skipped: 0,
            skipped_told: Instant::now(),
            pruned: None,
            allowed: None,
        }
    }

    async fn run(&mut self) {
        let mut backoff = Duration::from_secs(2);
        loop {
            let wait = match self.round().await {
                Ok(mode) => {
                    backoff = Duration::from_secs(2);
                    mode.every()
                }
                Err(e) => {
                    say("WARN", &format!("{e}; next try in {} s", backoff.as_secs()));
                    let w = backoff;
                    backoff = (backoff * 2).min(Duration::from_secs(300));
                    w
                }
            };
            tokio::time::sleep(wait).await;
        }
    }

    async fn round(&mut self) -> Result<Mode, String> {
        let client = self.client.clone().ok_or("no control URL in this build")?;
        let (dirs, order) = boots_on_disk();
        let current = current_boot();
        let current_status = current
            .as_ref()
            .and_then(|b| dirs.get(b))
            .and_then(|d| boot_status(d.as_slice()));
        let boot_age = Duration::from_micros(super::sys::boottime_us());
        let mode = Mode::of(
            current_status
                .as_ref()
                .and_then(|(_, st)| st.upgrade.as_deref()),
            boot_age,
        );
        self.budget.refill(mode, self.refilled.elapsed());
        self.refilled = Instant::now();
        // The running boot first, then the earlier ones, oldest first.
        let mut boots: Vec<String> = current.iter().cloned().collect();
        boots.extend(order.into_iter().filter(|b| Some(b) != current.as_ref()));
        for boot in boots {
            let Some(boot_dirs) = dirs.get(&boot) else {
                continue;
            };
            self.ship_boot(
                &client,
                &boot,
                boot_dirs,
                current.as_deref() == Some(boot.as_str()),
            )
            .await?;
        }
        if self.skipped > 0 && self.skipped_told.elapsed() >= Duration::from_secs(300) {
            say(
                "WARN",
                &format!(
                    "{} line(s) over the shipping budget were not shipped (they stay in the node's log ring)",
                    self.skipped
                ),
            );
            self.skipped = 0;
            self.skipped_told = Instant::now();
        }
        self.upkeep(&client).await;
        Ok(mode)
    }

    async fn ship_boot(
        &mut self,
        client: &ControlClient,
        boot: &str,
        dirs: &[PathBuf],
        current: bool,
    ) -> Result<(), String> {
        let state = self.boots.entry(boot.to_string()).or_default();
        let after = match state.cursor {
            Some(c) => c,
            None => {
                let rows = client
                    .query(
                        "select coalesce(max(last_seq), 0) as n from node_logs where node_id = ? and boot_id = ?",
                        azlin_proto::args![self.node_id, boot],
                    )
                    .await
                    .map_err(turso_error)?;
                let n = rows.first().map(|r| r.i64("n")).unwrap_or(0).max(0) as u64;
                state.cursor = Some(n);
                n
            }
        };
        let recs = records_after(dirs, after, ROUND_LINES);
        let last = recs.last().map(|r| r.seq).unwrap_or(after);
        let oldest = (crate::util::now() - LOGS_KEPT_SECS.to_i64()) * 1000;
        // A line older than the retention would only be deleted again, so it is not sent. A line
        // from before the clock was set has a time below TIME_FLOOR and no age to judge by; it
        // is sent.
        let floor = super::parse::TIME_FLOOR * 1000;
        let fresh: Vec<Record> = recs
            .into_iter()
            .filter(|r| r.at_ms < floor || r.at_ms >= oldest)
            .collect();
        let (go, skipped) = self.budget.select(fresh);
        self.skipped += skipped;
        let mut stmts = log_stmts(self.node_id, boot, &chunks(&go));
        let status = boot_status(dirs);
        let state = self.boots.entry(boot.to_string()).or_default();
        let status_due = status.as_ref().is_some_and(|(text, _)| {
            state.status_sent.as_deref() != Some(text.as_str())
                && (current
                    || state.status_sent.is_none()
                    || state
                        .status_sent_at
                        .is_none_or(|t| t.elapsed() >= Duration::from_secs(60)))
        });
        if let (true, Some((_, st))) = (status_due, status.as_ref()) {
            stmts.push(boot_stmt(self.node_id, st));
        }
        if !stmts.is_empty() {
            client.execute_many(&stmts).await.map_err(turso_error)?;
        }
        let state = self.boots.entry(boot.to_string()).or_default();
        state.cursor = Some(last);
        if status_due {
            state.status_sent = status.map(|(text, _)| text);
            state.status_sent_at = Some(Instant::now());
        }
        if current {
            if let Err(e) = mark_shipped_in(Path::new(super::ring::SHIPPED_FILE), boot, last) {
                say("WARN", &format!("{}: {e}", super::ring::SHIPPED_FILE));
            }
        }
        Ok(())
    }

    /// Hourly chores. Deletes this node's rows that are past their retention, and writes the
    /// addresses of the block's nodes to [`ALLOW_FILE`] for init's scrubber. Those addresses are
    /// our own servers, not customers, so they may stay readable in the logs.
    async fn upkeep(&mut self, client: &ControlClient) {
        let hour = Duration::from_secs(3600);
        if self.pruned.is_none_or(|t| t.elapsed() >= hour) {
            self.pruned = Some(Instant::now());
            let stmts = retention_stmts(
                self.node_id,
                azlin_proto::units::UnixSecs::new(crate::util::now()),
            );
            if let Err(e) = client.execute_many(&stmts).await {
                say("WARN", &format!("retention: {}", turso_error(e)));
            }
        }
        if self.allowed.is_none_or(|t| t.elapsed() >= hour) {
            self.allowed = Some(Instant::now());
            let rows = client
                .query(
                    "select ipv4, ipv6, cluster_addr from nodes where block_id = (select block_id from nodes where id = ?)",
                    azlin_proto::args![self.node_id],
                )
                .await;
            match rows {
                Ok(rows) => {
                    let mut ips: Vec<String> = Vec::new();
                    for r in rows.iter() {
                        for col in ["ipv4", "ipv6", "cluster_addr"] {
                            if let Some(ip) = host_ip(&r.str(col)) {
                                ips.push(ip.to_string());
                            }
                        }
                    }
                    ips.sort();
                    ips.dedup();
                    let body = ips.join("\n") + "\n";
                    if let Err(e) = crate::util::durable::DurableFile::new(
                        Path::new(super::LOGSHIP_DIR).join(ALLOW_FILE),
                    )
                    .replace(body.as_bytes())
                    {
                        say("WARN", &format!("{}/{ALLOW_FILE}: {e}", super::LOGSHIP_DIR));
                    }
                }
                Err(e) => say(
                    "WARN",
                    &format!("the block's addresses: {}", turso_error(e)),
                ),
            }
        }
    }
}

/// Tells the ring's writer, in the marker file `path` ([`super::ring::SHIPPED_FILE`]), that logship
/// has the lines of `boot` up to `last`: the lines it pushes out of a full ring after that are not
/// lost.
pub(crate) fn mark_shipped_in(path: &Path, boot: &str, last: u64) -> std::io::Result<()> {
    crate::util::durable::DurableFile::new(path)
        .replace(super::ring::shipped_line(boot, last).as_bytes())
}

/// The address in a `nodes` column: `1.2.3.4`, `2a01::2/64`, `host:port`, `[v6]:port`.
fn host_ip(v: &str) -> Option<std::net::IpAddr> {
    let v = v.trim();
    let v = v.split('/').next().unwrap_or(v);
    if let Ok(ip) = v.parse() {
        return Some(ip);
    }
    let (host, _) = v.trim_start_matches('[').rsplit_once(':')?;
    host.trim_end_matches(']').parse().ok()
}

/// The block's node addresses for init's scrubber, in logship's directory.
pub const ALLOW_FILE: &str = "allow";

/// A Turso error as the line logship says it (class C, display only, X-AR3-N6): a database that
/// lacks a table or a column logship uses is told with the way out. The round fails either way - the
/// cursor stays where it was and the backoff doubles, so nothing is shipped as "no rows" - and this
/// only words the line. The database layer says what the error is ([`HranaError::is_schema_gap`], a
/// pipeline's failed statement seen through its [`HranaError::Partial`]); the English is not searched.
fn turso_error(e: HranaError) -> String {
    if e.is_schema_gap() {
        return "the control database lacks a table or a column logship uses (node_logs, node_boot, nodes: azctl schema apply)".into();
    }
    format!("Turso: {e}")
}

/// `azinit logship`, from `init::locks::begin` on: runs until init ends it.
pub async fn main(started: Started<LogSettings>) -> anyhow::Result<i32> {
    // `init` is the line to it, open for as long as this runs
    let Started {
        settings,
        locks,
        handed: _,
        init: _init,
    } = started;
    let with = match settings.database {
        LogDatabase::Own { .. } => "a token of its own",
        LogDatabase::Shared { .. } => "the token of the node (node.toml has no [logs])",
    };
    say(
        "INFO",
        &format!("shipping the log ring with {with}; {locks}"),
    );
    Shipper::new(&settings).run().await;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::init::ring::Source;
    use azlin_proto::hrana::Value;

    fn rec(seq: u64, level: Level, len: usize) -> Record {
        Record {
            seq,
            at_ms: 1_790_000_000_000 + (seq as i64) * 1000,
            boot_us: seq,
            source: Source::Init,
            level,
            message: "m".repeat(len),
        }
    }

    /// X-AR3-N6, class C (display only): a statement that names a table or a column the database
    /// lacks (alone, or as the failed statement of a batch) is told with `azctl schema apply`; any
    /// other error keeps its own words. The round fails either way ([`Shipper::run`] backs off and
    /// keeps the cursor).
    #[test]
    fn x_ar3_n6_logship_words_a_schema_gap_by_its_kind_and_any_other_error_as_it_is() {
        let stmt = |m: &str| HranaError::Stmt(m.into(), "select 1".into());
        for gap in [
            "SQLite error: no such table: node_logs",
            "SQLite error: no such column: last_seq",
            "table node_boot has no column named status",
        ] {
            let said = turso_error(stmt(gap));
            assert!(said.contains("azctl schema apply"), "{gap}: {said}");
            let partial = HranaError::Partial {
                at: 1,
                of: 2,
                cause: Box::new(stmt(gap)),
            };
            assert!(
                turso_error(partial).contains("azctl schema apply"),
                "{gap}: a batch's failed statement"
            );
        }
        for other in ["database is locked", "near \"selct\": syntax error"] {
            let said = turso_error(stmt(other));
            assert!(
                said.starts_with("Turso: ") && !said.contains("schema apply"),
                "{other}: {said}"
            );
        }
        assert!(turso_error(HranaError::Http(503, "x".into())).starts_with("Turso: "));
    }

    fn shared(node_id: u64, token: &str, control_url: Option<&str>) -> Option<LogSettings> {
        Some(LogSettings {
            node_id,
            database: LogDatabase::Shared {
                control_url: control_url.map(String::from),
                token: token.to_string().into(),
            },
            control_roots: vec![],
        })
    }

    #[test]
    fn the_token_and_node_id_come_out_of_a_node_toml_that_does_not_parse() {
        let good = "node_id = 4\nseed = \"base64:AAAA\"\ncontrol_token = \"eyJx\"\n";
        assert_eq!(settings_of(good), shared(4, "eyJx", None));
        // [[net]] as a table instead of an array: NodeToml refuses it, logship still reports
        let broken = "node_id = 5\ncontrol_token = \"eyJy\"\ncontrol_url = \"http://10.0.0.1:8080\"\n[net]\niface = 3\n";
        assert!(azlin_proto::node_toml::NodeToml::parse(broken).is_err());
        let url = Some("http://10.0.0.1:8080");
        assert_eq!(settings_of(broken), shared(5, "eyJy", url));
        // no TOML at all
        let torn = format!("{broken}iface = \"eth0\ncontrol_token = \"of another table\"\n");
        assert!(toml::from_str::<toml::Table>(&torn).is_err());
        assert_eq!(settings_of(&torn), shared(5, "eyJy", url));
        assert_eq!(settings_of("control_token = \"x\"\n"), None, "no node id");
        assert_eq!(settings_of("node_id = 1\n"), None, "no token");
        assert_eq!(settings_of("node_id = 1\ncontrol_token = \" \"\n"), None);
        assert_eq!(settings_of("node_id = -1\ncontrol_token = \"x\"\n"), None);
        assert_eq!(settings_of("not toml at all ["), None);
    }

    /// With a `[logs]` of its own logship never gets the token of the node: also not out of a file that
    /// does not parse.
    #[test]
    fn with_a_token_of_its_own_the_token_of_the_node_stays_with_init() {
        let text = "node_id = 4\nseed = \"base64:AAAA\"\ncontrol_token = \"of the node\"\n[logs]\naddress = \"libsql://logs.example.com\"\ntoken = \"of the log\"\n";
        for text in [text.to_string(), format!("{text}[torn\n")] {
            let settings = settings_of(&text).unwrap();
            assert_eq!(
                settings.database,
                LogDatabase::Own {
                    address: "libsql://logs.example.com".into(),
                    token: "of the log".to_string().into(),
                },
                "{text}"
            );
            let given = crate::contract::started::settings_text(&settings).unwrap();
            let given = String::from_utf8(given).unwrap();
            assert!(!given.contains("of the node"), "{given}");
        }
    }

    #[test]
    fn chunks_are_bounded_carry_their_range_and_worst_level_and_read_back() {
        let mut recs: Vec<Record> = (1..=600).map(|i| rec(i, Level::Info, 10)).collect();
        recs[300] = rec(301, Level::Error, 10);
        let cs = chunks(&recs);
        assert_eq!(cs.len(), 3, "256 + 256 + 88 lines");
        assert_eq!((cs[0].seq, cs[0].last_seq), (1, 256));
        assert_eq!((cs[1].seq, cs[1].last_seq), (257, 512));
        assert_eq!((cs[2].seq, cs[2].last_seq), (513, 600));
        assert_eq!(cs[1].level, Level::Error);
        assert_eq!(cs[0].level, Level::Info);
        assert_eq!(cs[0].at, 1_790_000_001);
        assert_eq!(cs[0].last_at, 1_790_000_256);
        let back: Vec<Record> = cs
            .iter()
            .flat_map(|c| c.lines.lines().filter_map(Record::from_json))
            .collect();
        assert_eq!(back, recs);
        // big lines: the byte cap cuts first
        let big: Vec<Record> = (1..=40).map(|i| rec(i, Level::Info, 4000)).collect();
        let cs = chunks(&big);
        assert!(
            cs.iter().all(|c| c.lines.len() <= CHUNK_BYTES.to_usize()),
            "a chunk over its cap"
        );
        assert!(cs.len() >= 4);
        assert!(chunks(&[]).is_empty());
    }

    #[test]
    fn shipping_is_fast_at_boot_and_during_an_upgrade() {
        let min = Duration::from_secs(60);
        assert_eq!(Mode::of(None, 5 * min), Mode::Fast);
        assert_eq!(Mode::of(None, 31 * min), Mode::Normal);
        assert_eq!(Mode::of(Some("pending:v2"), 300 * min), Mode::Fast);
        assert_eq!(Mode::of(Some("handover:v2"), 300 * min), Mode::Fast);
        assert_eq!(Mode::of(Some("promoted:v2"), 300 * min), Mode::Normal);
        assert_eq!(Mode::of(Some("rollback:v2"), 300 * min), Mode::Fast);
    }

    #[test]
    fn over_the_budget_only_warnings_and_errors_go_and_the_rest_is_counted() {
        let mut b = Budget::default();
        b.refill(Mode::Normal, Duration::from_secs(60));
        let small: Vec<Record> = (1..=10).map(|i| rec(i, Level::Info, 100)).collect();
        let (go, skipped) = b.select(small.clone());
        assert_eq!((go.len(), skipped), (10, 0), "within the budget");
        // a flood: 10 MiB of info lines with a few warnings in it
        let mut flood: Vec<Record> = (11..=2610).map(|i| rec(i, Level::Info, 4000)).collect();
        flood[5] = rec(16, Level::Warn, 50);
        flood[2000] = rec(2011, Level::Error, 50);
        let (go, skipped) = b.select(flood);
        assert!(go.iter().any(|r| r.level == Level::Warn));
        assert!(go.iter().any(|r| r.level == Level::Error));
        assert!(skipped > 2000, "{skipped} skipped");
        let shipped: usize = go.iter().map(|r| r.message.len()).sum();
        assert!(
            shipped < 2 * 1024 * 1024,
            "{shipped} bytes went past the budget"
        );
        // the budget refills
        b.refill(Mode::Normal, Duration::from_secs(600));
        let (go, skipped) = b.select(small);
        assert_eq!((go.len(), skipped), (10, 0));
    }

    #[test]
    fn a_boot_status_reads_back_and_goes_into_one_upsert() {
        let json = r#"{"node_id":3,"boot_id":"6c2e-1","started_at":100,"updated_at":160,"phase":"serving","release":"v0.9.3","slot":"b","upgrade":"pending:v0.9.3","last_error":null,"clock_ok":true,"lines":1840,"dropped":2}"#;
        let st = parse_status(json).expect("a status");
        assert_eq!(st.phase, "serving");
        assert_eq!(st.slot.as_deref(), Some("b"));
        assert_eq!(st.upgrade.as_deref(), Some("pending:v0.9.3"));
        assert_eq!(st.last_error, None);
        assert!(st.clock_ok);
        assert_eq!((st.lines, st.dropped), (1840, 2));
        let s = boot_stmt(3, &st);
        assert!(s.sql.starts_with("insert into node_boot("));
        assert!(s.sql.contains("on conflict(node_id, boot_id) do update"));
        assert_eq!(s.args.len(), 12);
        assert_eq!(parse_status("{}"), None);
        assert_eq!(parse_status("garbage"), None);
    }

    fn run(db: &rusqlite::Connection, stmt: &Stmt) -> rusqlite::Result<usize> {
        use rusqlite::types::Value as V;
        let params: Vec<V> = stmt
            .args
            .iter()
            .map(|v| match v {
                Value::Null => V::Null,
                Value::Integer(i) => V::Integer(*i),
                Value::Float(f) => V::Real(*f),
                Value::Text(s) => V::Text(s.clone()),
                Value::Blob(b) => V::Blob(b.clone()),
            })
            .collect();
        db.execute(&stmt.sql, rusqlite::params_from_iter(params))
    }

    /// What logship sends runs against the control database's schema (schema/control.sql): the
    /// tables, their keys (a repeated chunk is ignored, a boot's row is updated) and the retention.
    #[test]
    fn logships_statements_run_against_the_control_schema() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(azlin_proto::schema::CTL_SET).unwrap();
        let recs: Vec<Record> = (1..=300).map(|i| rec(i, Level::Info, 20)).collect();
        let cs = chunks(&recs);
        for s in log_stmts(7, "boot-x", &cs) {
            assert_eq!(run(&db, &s).unwrap(), 1);
        }
        // shipped again after a restart: ignored
        for s in log_stmts(7, "boot-x", &cs) {
            assert_eq!(run(&db, &s).unwrap(), 0);
        }
        let n: i64 = db
            .query_row(
                "select coalesce(max(last_seq), 0) from node_logs where node_id = ?1 and boot_id = ?2",
                rusqlite::params![7, "boot-x"],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 300);
        let mut st = parse_status(r#"{"boot_id":"boot-x","started_at":100,"updated_at":160,"phase":"net","release":"v1","slot":"a","upgrade":null,"last_error":"eth0: no DHCP lease","clock_ok":false,"lines":10,"dropped":0}"#).unwrap();
        run(&db, &boot_stmt(7, &st)).unwrap();
        st.phase = "serving".into();
        st.updated_at = 200;
        st.last_error = None;
        run(&db, &boot_stmt(7, &st)).unwrap();
        let (phase, updated, err, count): (String, i64, Option<String>, i64) = db
            .query_row(
                "select phase, updated_at, last_error, (select count(*) from node_boot) from node_boot where node_id = 7 and boot_id = 'boot-x'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(
            (phase.as_str(), updated, err, count),
            ("serving", 200, None, 1)
        );
        // the retention deletes the old chunks: the first one (its lines at 1_790_000_001..256)
        let t = 1_790_000_000 + LOGS_KEPT_SECS.to_i64() + 2;
        let gone = run(
            &db,
            &retention_stmts(7, azlin_proto::units::UnixSecs::new(t))[0],
        )
        .unwrap();
        assert_eq!(gone, 1, "the first chunk (its lines at 1_790_000_001..256)");
    }

    /// REVIEW28 B2-7: a boot row and a log chunk are stamped by the control database's clock
    /// (`received_at`) beside the node's: a machine whose clock says 1970 (its RTC never set, the
    /// boot of `clock_ok = false`) is still heard now, and the watcher ages its boot by the receipt.
    /// A chunk sent again keeps its first receipt; a boot row's moves with every update.
    #[test]
    fn b2_7_boot_rows_and_log_chunks_are_stamped_by_the_database() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(azlin_proto::schema::CTL_SET).unwrap();
        let recs: Vec<Record> = (1..=3).map(|i| rec(i, Level::Info, 20)).collect();
        for s in log_stmts(7, "boot-x", &chunks(&recs)) {
            run(&db, &s).unwrap();
        }
        let st = parse_status(r#"{"boot_id":"boot-x","started_at":100,"updated_at":160,"phase":"net","release":"v1","slot":"a","upgrade":null,"last_error":null,"clock_ok":false,"lines":3,"dropped":0}"#).unwrap();
        run(&db, &boot_stmt(7, &st)).unwrap();
        let now = crate::util::now();
        for table in ["node_logs", "node_boot"] {
            let received: i64 = db
                .query_row(&format!("select received_at from {table}"), [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert!(
                (received - now).abs() <= 5,
                "{table}: received_at is {received}, the database's clock ({now})"
            );
        }
        let (started, updated): (i64, i64) = db
            .query_row("select started_at, updated_at from node_boot", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((started, updated), (100, 160), "the node's own stamps stay");
        // the update moves the receipt with the row
        db.execute("update node_boot set received_at = 5", [])
            .unwrap();
        run(&db, &boot_stmt(7, &st)).unwrap();
        let again: i64 = db
            .query_row("select received_at from node_boot", [], |r| r.get(0))
            .unwrap();
        assert!(
            (again - now).abs() <= 5,
            "{again}: the update stamps it anew"
        );
    }

    /// TESTREVIEW27 logship.rs:971: the retention the node runs (not a copy of its SQL) deletes
    /// this node's old log chunks and boot rows, and nothing of another node's or of its own
    /// fresh ones - a statement that lost `node_id = ?` would delete node 8's rows too.
    #[test]
    fn retention_deletes_only_this_nodes_old_rows() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(azlin_proto::schema::CTL_SET).unwrap();
        let month = 30 * 86_400;
        let now = 1_790_000_000 + month + 10;
        let old: Vec<Record> = (1..=300).map(|i| rec(i, Level::Info, 20)).collect();
        let old = chunks(&old);
        assert!(old.len() >= 2, "{}", old.len());
        let fresh: Vec<Record> = (1..=3)
            .map(|i| {
                let mut r = rec(i, Level::Info, 20);
                r.at_ms += month * 1000;
                r
            })
            .collect();
        let fresh = chunks(&fresh);
        for node in [7u64, 8] {
            for s in log_stmts(node, "boot-old", &old) {
                assert_eq!(run(&db, &s).unwrap(), 1);
            }
        }
        for s in log_stmts(7, "boot-new", &fresh) {
            assert_eq!(run(&db, &s).unwrap(), 1);
        }
        let mut st = parse_status(r#"{"boot_id":"boot-old","started_at":100,"updated_at":160,"phase":"serving","release":"v1","slot":"a","upgrade":null,"last_error":null,"clock_ok":true,"lines":10,"dropped":0}"#).unwrap();
        run(&db, &boot_stmt(7, &st)).unwrap();
        run(&db, &boot_stmt(8, &st)).unwrap();
        st.boot_id = "boot-new".into();
        st.started_at = now - 120;
        st.updated_at = now - 60;
        run(&db, &boot_stmt(7, &st)).unwrap();
        let mut deleted = 0;
        for s in retention_stmts(7, azlin_proto::units::UnixSecs::new(now)) {
            deleted += run(&db, &s).unwrap();
        }
        let count = |table: &str, node: u64, boot: &str| -> i64 {
            db.query_row(
                &format!("select count(*) from {table} where node_id = ?1 and boot_id = ?2"),
                rusqlite::params![node as i64, boot],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(
            count("node_logs", 7, "boot-old"),
            0,
            "node 7's old chunks go"
        );
        assert_eq!(
            count("node_logs", 8, "boot-old"),
            old.len() as i64,
            "node 8's chunks are node 8's to delete"
        );
        assert_eq!(count("node_logs", 7, "boot-new"), fresh.len() as i64);
        assert_eq!(
            count("node_boot", 7, "boot-old"),
            0,
            "node 7's old boot goes"
        );
        assert_eq!(count("node_boot", 8, "boot-old"), 1);
        assert_eq!(count("node_boot", 7, "boot-new"), 1);
        assert_eq!(deleted, old.len() + 1);
    }

    #[test]
    fn log_chunks_go_in_as_inserts_a_repeat_ignores() {
        let recs: Vec<Record> = (1..=3).map(|i| rec(i, Level::Info, 5)).collect();
        let cs = chunks(&recs);
        let stmts = log_stmts(7, "boot-x", &cs);
        assert_eq!(stmts.len(), 1);
        assert!(stmts[0].sql.starts_with("insert or ignore into node_logs("));
        assert_eq!(stmts[0].args.len(), 8);
        assert_eq!(stmts[0].args[1], Value::Text("boot-x".into()));
        assert_eq!(stmts[0].args[6], Value::Text("info".into()));
    }
}

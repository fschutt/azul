//! `azinit logship` (REVIEW-INIT-2026-10.md I6): ships the durable log ring (`ring.rs`) and the boot
//! status (`status.rs`) to Turso as `node_logs` chunks and `node_boot` rows.
//!
//! A child of init, not part of it: shipping needs DNS, TCP, TLS and HTTP, whose panics, hangs and
//! allocations PID 1 must not inherit (`panic = "abort"`), and not part of s3d, which is what is down
//! when the logs matter. init only writes files; logship reads them, so it never blocks init, and when
//! it crashes init restarts it and it goes on from what Turso has.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use azlin_proto::hrana::{HranaError, Stmt};

use super::ring::{Level, Record};
use crate::util::http::ControlClient;
use crate::util::safe_fs;

/// A chunk holds at most this many lines ...
pub const CHUNK_LINES: usize = 256;
/// ... and at most this many bytes of NDJSON.
pub const CHUNK_BYTES: usize = 48 * 1024;
/// `node_logs` rows are kept this long (each node prunes its own).
pub const LOGS_KEPT_SECS: i64 = 7 * 86_400;
/// `node_boot` rows are kept this long.
pub const BOOTS_KEPT_SECS: i64 = 90 * 86_400;

/// What logship needs of node.toml.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShipConfig {
    pub node_id: u64,
    pub token: String,
    /// node.toml's `control_url` (counts only in a dev build, as in s3d).
    pub control_url: Option<String>,
}

/// node.toml's node id, Turso token and control URL, also from a node.toml that does not parse as a
/// whole (a broken `[[net]]`, a key a newer release wrote): exactly when its logs matter most.
pub fn ship_config(text: &str) -> Option<ShipConfig> {
    let (node_id, token, control_url) = match toml::from_str::<toml::Table>(text) {
        Ok(t) => (
            t.get("node_id").and_then(|v| v.as_integer()),
            t.get("control_token")
                .and_then(|v| v.as_str())
                .map(String::from),
            t.get("control_url")
                .and_then(|v| v.as_str())
                .map(String::from),
        ),
        // not even TOML: the three top-level keys line by line
        Err(_) => {
            let mut found = (None, None, None);
            for line in text.lines() {
                let Some((k, v)) = line.split_once('=') else {
                    continue;
                };
                let v = v.trim();
                let quoted = || {
                    v.strip_prefix('"')
                        .and_then(|v| v.strip_suffix('"'))
                        .map(String::from)
                };
                match k.trim() {
                    "node_id" => found.0 = v.parse::<i64>().ok(),
                    "control_token" => found.1 = quoted(),
                    "control_url" => found.2 = quoted(),
                    _ => {}
                }
            }
            found
        }
    };
    let node_id = u64::try_from(node_id?).ok()?;
    let token = token?.trim().to_string();
    if token.is_empty() {
        return None;
    }
    Some(ShipConfig {
        node_id,
        token,
        control_url,
    })
}

/// The control URL, chosen as s3d chooses it (s3d/mod.rs: the compiled-in one; node.toml's in a dev
/// build or an image without one). Twin of s3d's choice (review O6).
pub fn control_url(cfg: &ShipConfig) -> Option<String> {
    if crate::s3d::dev_build() {
        cfg.control_url
            .clone()
            .or_else(|| crate::s3d::CONTROL_URL.map(String::from))
    } else {
        crate::s3d::CONTROL_URL.map(String::from)
    }
}

/// One `node_logs` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub seq: u64,
    pub last_seq: u64,
    /// Unix seconds of its first and last line.
    pub at: i64,
    pub last_at: i64,
    /// The worst line in it.
    pub level: Level,
    /// NDJSON, one record per line.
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
        let full = cur
            .as_ref()
            .is_some_and(|c| n >= CHUNK_LINES || c.lines.len() + line.len() + 1 > CHUNK_BYTES);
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

/// How fast logship ships: fast during the first 30 minutes of a boot and while an upgrade is pending
/// or being handed over, normal otherwise.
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
    /// Bytes a minute (and the burst) the budget allows.
    fn rate(self) -> (f64, f64) {
        match self {
            Mode::Fast => (1024.0 * 1024.0, 4.0 * 1024.0 * 1024.0),
            Mode::Normal => (256.0 * 1024.0, 1024.0 * 1024.0),
        }
    }
}

/// A byte budget (a token bucket): over it, only warnings and errors go, the rest is counted.
#[derive(Debug, Clone)]
pub struct Budget {
    tokens: f64,
}

/// Warnings and errors that still go over the budget, per round.
pub const URGENT_OVER_BUDGET: usize = 200;
/// How far into debt those take the budget.
const DEBT_MAX: f64 = 4.0 * 1024.0 * 1024.0;

impl Default for Budget {
    fn default() -> Self {
        Budget { tokens: 0.0 }
    }
}

impl Budget {
    /// `elapsed` since the last refill, at `mode`'s rate.
    pub fn refill(&mut self, mode: Mode, elapsed: Duration) {
        let (per_minute, burst) = mode.rate();
        self.tokens = (self.tokens + per_minute * elapsed.as_secs_f64() / 60.0).min(burst);
    }

    /// What of `records` fits: in order, as long as the budget lasts; after that only warnings and
    /// errors (at most [`URGENT_OVER_BUDGET`] a round), the rest counted as skipped (it stays in the
    /// node's ring).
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

/// `boot.json` as it goes into `node_boot`.
#[derive(Debug, Clone, PartialEq)]
pub struct BootStatus {
    pub boot_id: String,
    pub started_at: i64,
    pub updated_at: i64,
    pub phase: String,
    pub release: String,
    pub slot: Option<String>,
    pub upgrade: Option<String>,
    pub last_error: Option<String>,
    pub clock_ok: bool,
    pub lines: i64,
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

/// The `node_logs` inserts of `chunks` (a repeat is ignored: the primary key is node, boot, seq).
pub fn log_stmts(node_id: u64, boot: &str, chunks: &[Chunk]) -> Vec<Stmt> {
    chunks
        .iter()
        .map(|c| {
            Stmt::new(
                "insert or ignore into node_logs(node_id, boot_id, seq, last_seq, at, last_at, level, lines) values(?1,?2,?3,?4,?5,?6,?7,?8)",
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
pub fn boot_stmt(node_id: u64, st: &BootStatus) -> Stmt {
    Stmt::new(
        "insert into node_boot(node_id, boot_id, started_at, updated_at, phase, release, slot, upgrade, last_error, clock_ok, lines, dropped) \
         values(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12) on conflict(node_id, boot_id) do update set updated_at=excluded.updated_at, phase=excluded.phase, \
         release=excluded.release, slot=excluded.slot, upgrade=excluded.upgrade, last_error=excluded.last_error, clock_ok=excluded.clock_ok, \
         lines=excluded.lines, dropped=excluded.dropped",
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

/// Where the rings are: tmpfs and every data disk's.
pub fn ring_roots() -> Vec<PathBuf> {
    let mut roots = vec![PathBuf::from(super::ring::TMP_ROOT)];
    if let Ok(rd) = std::fs::read_dir(super::disks::DATA_ROOT) {
        let mut disks: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path().join(super::ring::DISK_DIR))
            .filter(|p| p.is_dir())
            .collect();
        disks.sort();
        roots.extend(disks);
    }
    roots
}

/// The boots on disk: key -> its directories (a boot can have one on tmpfs and one on a disk), and
/// the keys oldest first.
fn boots_on_disk() -> (HashMap<String, Vec<PathBuf>>, Vec<String>) {
    let mut map: HashMap<String, Vec<PathBuf>> = HashMap::new();
    let mut order: Vec<(u64, String)> = Vec::new();
    for root in ring_roots() {
        for dir in super::ring::boot_dirs(&root) {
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
    let dirs = super::ring::boot_dirs(Path::new(super::ring::TMP_ROOT));
    dirs.last()
        .and_then(|d| super::ring::boot_of(d.as_path()))
        .map(String::from)
}

/// The newest `boot.json` of a boot's directories.
fn boot_status(dirs: &[PathBuf]) -> Option<(String, BootStatus)> {
    dirs.iter()
        .filter_map(|d| {
            let bytes = safe_fs::read_regular(&d.join(super::ring::STATUS_FILE), 64 * 1024).ok()?;
            let text = String::from_utf8(bytes).ok()?;
            let st = parse_status(&text)?;
            Some((text, st))
        })
        .max_by_key(|(_, st)| st.updated_at)
}

/// A line of logship's own (stderr: init forwards it into the ring).
fn say(level: &str, msg: &str) {
    let _ = writeln!(
        std::io::stderr(),
        "{} {level:<5} logship: {msg}",
        azlin_proto::time::rfc3339(crate::util::now())
    ); // stderr is init's pipe; when that is gone there is nobody to tell
}

#[derive(Default)]
struct BootState {
    /// The last line Turso has (or that was skipped); none: not asked yet.
    cursor: Option<u64>,
    /// The `boot.json` text upserted last.
    status_sent: Option<String>,
    status_sent_at: Option<Instant>,
}

struct Shipper {
    node_toml: PathBuf,
    cfg: Option<ShipConfig>,
    client: Option<ControlClient>,
    /// The URL and token the client was built with.
    client_for: Option<(String, String)>,
    config_read: Option<Instant>,
    boots: HashMap<String, BootState>,
    budget: Budget,
    refilled: Instant,
    skipped: u64,
    skipped_told: Instant,
    pruned: Option<Instant>,
    allowed: Option<Instant>,
}

/// Records of a boot after `after` from all its directories, in order, at most `limit`.
fn records_after(dirs: &[PathBuf], after: u64, limit: usize) -> Vec<Record> {
    let mut recs: Vec<Record> = dirs
        .iter()
        .flat_map(|d| super::ring::read_records_after(d, after, limit))
        .collect();
    recs.sort_by_key(|r| r.seq);
    recs.dedup_by_key(|r| r.seq);
    recs.truncate(limit);
    recs
}

/// The lines a round reads of one boot.
const ROUND_LINES: usize = 1000;

impl Shipper {
    fn new(node_toml: PathBuf) -> Shipper {
        Shipper {
            node_toml,
            cfg: None,
            client: None,
            client_for: None,
            config_read: None,
            boots: HashMap::new(),
            budget: Budget::default(),
            refilled: Instant::now(),
            skipped: 0,
            skipped_told: Instant::now(),
            pruned: None,
            allowed: None,
        }
    }

    /// node.toml again every minute (a renewed Turso token lands there, s3d/node_token.rs).
    fn load_config(&mut self) {
        if self
            .config_read
            .is_some_and(|t| t.elapsed() < Duration::from_secs(60))
        {
            return;
        }
        self.config_read = Some(Instant::now());
        let text = match safe_fs::read_regular_string(&self.node_toml, 1 << 20) {
            Ok(t) => t,
            Err(e) => {
                say("WARN", &format!("{}: {e}", self.node_toml.display()));
                return;
            }
        };
        let Some(cfg) = ship_config(&text) else {
            say(
                "WARN",
                "node.toml has no node id or no Turso token: nothing can be shipped",
            );
            self.cfg = None;
            return;
        };
        let url = control_url(&cfg);
        match url {
            Some(url) => {
                let key = (url.clone(), cfg.token.clone());
                if self.client_for.as_ref() != Some(&key) {
                    self.client = Some(crate::util::http::control_client(
                        &url,
                        Some(cfg.token.clone()),
                    ));
                    self.client_for = Some(key);
                }
            }
            None => {
                self.client = None;
                self.client_for = None;
            }
        }
        self.cfg = Some(cfg);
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
        self.load_config();
        let cfg = self
            .cfg
            .clone()
            .ok_or("no node.toml with a node id and a Turso token")?;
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
        // this boot first, then the earlier ones, oldest first
        let mut boots: Vec<String> = current.iter().cloned().collect();
        boots.extend(order.into_iter().filter(|b| Some(b) != current.as_ref()));
        for boot in boots {
            let Some(boot_dirs) = dirs.get(&boot) else {
                continue;
            };
            self.ship_boot(
                &client,
                &cfg,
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
        self.upkeep(&client, &cfg).await;
        Ok(mode)
    }

    async fn ship_boot(
        &mut self,
        client: &ControlClient,
        cfg: &ShipConfig,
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
                        azlin_proto::args![cfg.node_id, boot],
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
        let oldest = (crate::util::now() - LOGS_KEPT_SECS) * 1000;
        // past the retention Turso would prune it again; a line from before the clock was set
        // (before 2026) has no age to judge by and goes
        let floor = super::parse::TIME_FLOOR * 1000;
        let fresh: Vec<Record> = recs
            .into_iter()
            .filter(|r| r.at_ms < floor || r.at_ms >= oldest)
            .collect();
        let (go, skipped) = self.budget.select(fresh);
        self.skipped += skipped;
        let mut stmts = log_stmts(cfg.node_id, boot, &chunks(&go));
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
            stmts.push(boot_stmt(cfg.node_id, st));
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
            let shipped = format!("{boot} {last}\n");
            if let Err(e) =
                safe_fs::write_atomic(Path::new(super::ring::SHIPPED_FILE), shipped.as_bytes())
            {
                say("WARN", &format!("{}: {e}", super::ring::SHIPPED_FILE));
            }
        }
        Ok(())
    }

    /// Once an hour: the node's own rows past their retention go; the block's node addresses go to
    /// init for the scrubber (they are infrastructure, not customers).
    async fn upkeep(&mut self, client: &ControlClient, cfg: &ShipConfig) {
        let hour = Duration::from_secs(3600);
        if self.pruned.is_none_or(|t| t.elapsed() >= hour) {
            self.pruned = Some(Instant::now());
            let t = crate::util::now();
            let stmts = [
                Stmt::new(
                    "delete from node_logs where node_id = ? and at < ?",
                    azlin_proto::args![cfg.node_id, t - LOGS_KEPT_SECS],
                ),
                Stmt::new(
                    "delete from node_boot where node_id = ? and updated_at < ?",
                    azlin_proto::args![cfg.node_id, t - BOOTS_KEPT_SECS],
                ),
            ];
            if let Err(e) = client.execute_many(&stmts).await {
                say("WARN", &format!("retention: {}", turso_error(e)));
            }
        }
        if self.allowed.is_none_or(|t| t.elapsed() >= hour) {
            self.allowed = Some(Instant::now());
            let rows = client
                .query(
                    "select ipv4, ipv6, cluster_addr from nodes where block_id = (select block_id from nodes where id = ?)",
                    azlin_proto::args![cfg.node_id],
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
                    if let Err(e) = safe_fs::write_atomic(
                        &Path::new(super::LOGSHIP_DIR).join(ALLOW_FILE),
                        body.as_bytes(),
                    ) {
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

fn turso_error(e: HranaError) -> String {
    match e {
        HranaError::Stmt(msg, _) if msg.contains("no such table") => {
            "the control database has no node_logs / node_boot tables yet (azctl schema apply)"
                .into()
        }
        e => format!("Turso: {e}"),
    }
}

/// `azinit logship [--node-toml <path>]`: runs until killed.
pub async fn main(args: Vec<String>) -> anyhow::Result<i32> {
    let mut node_toml = PathBuf::from(super::NODE_TOML);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--node-toml" {
            if let Some(p) = it.next() {
                node_toml = PathBuf::from(p);
            }
        }
    }
    say(
        "INFO",
        &format!("shipping the log ring of {}", node_toml.display()),
    );
    Shipper::new(node_toml).run().await;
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

    #[test]
    fn the_token_and_node_id_come_out_of_a_node_toml_that_does_not_parse() {
        let good = "node_id = 4\nseed = \"base64:AAAA\"\ncontrol_token = \"eyJx\"\n";
        assert_eq!(
            ship_config(good),
            Some(ShipConfig {
                node_id: 4,
                token: "eyJx".into(),
                control_url: None
            })
        );
        // [[net]] as a table instead of an array: NodeToml refuses it, logship still reports
        let broken = "node_id = 5\ncontrol_token = \"eyJy\"\ncontrol_url = \"http://10.0.0.1:8080\"\n[net]\niface = 3\n";
        assert!(azlin_proto::node_toml::NodeToml::parse(broken).is_err());
        assert_eq!(
            ship_config(broken),
            Some(ShipConfig {
                node_id: 5,
                token: "eyJy".into(),
                control_url: Some("http://10.0.0.1:8080".into())
            })
        );
        assert_eq!(ship_config("control_token = \"x\"\n"), None, "no node id");
        assert_eq!(ship_config("node_id = 1\n"), None, "no token");
        assert_eq!(ship_config("node_id = -1\ncontrol_token = \"x\"\n"), None);
        assert_eq!(ship_config("not toml at all ["), None);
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
            cs.iter().all(|c| c.lines.len() <= CHUNK_BYTES),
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
        db.execute_batch(include_str!("../../../../schema/control.sql"))
            .unwrap();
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
        // the retention deletes only this node's old rows
        let t = 1_790_000_000 + LOGS_KEPT_SECS + 2;
        let gone = run(
            &db,
            &Stmt::new(
                "delete from node_logs where node_id = ? and at < ?",
                azlin_proto::args![7u64, t - LOGS_KEPT_SECS],
            ),
        )
        .unwrap();
        assert_eq!(gone, 1, "the first chunk (its lines at 1_790_000_001..256)");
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

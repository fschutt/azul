//! `azinit logship` (REVIEW-INIT-2026-10.md I6): ships the durable log ring (`ring.rs`) and the boot
//! status (`status.rs`) to Turso as `node_logs` chunks and `node_boot` rows.
//!
//! A child of init, not part of it: shipping needs DNS, TCP, TLS and HTTP, whose panics, hangs and
//! allocations PID 1 must not inherit (`panic = "abort"`), and not part of s3d, which is what is down
//! when the logs matter. init only writes files; logship reads them, so it never blocks init, and when
//! it crashes init restarts it and it goes on from what Turso has.

use std::path::{Path, PathBuf};
use std::time::Duration;

use azlin_proto::hrana::{Stmt, Value};

use super::ring::{Level, Record};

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
    let _ = text;
    None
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
    let _ = records;
    Vec::new()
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
        let _ = (upgrade, boot_age);
        Mode::Normal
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

impl Default for Budget {
    fn default() -> Self {
        Budget { tokens: 0.0 }
    }
}

impl Budget {
    /// `elapsed` since the last refill, at `mode`'s rate.
    pub fn refill(&mut self, mode: Mode, elapsed: Duration) {
        let _ = (mode, elapsed, self.tokens);
    }

    /// What of `records` fits: all of them, or only the warnings and errors (the rest counted).
    pub fn select(&mut self, records: Vec<Record>) -> (Vec<Record>, u64) {
        (records, 0)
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
    let _ = json;
    None
}

/// The `node_logs` inserts of `chunks` (a repeat is ignored: the primary key is node, boot, seq).
pub fn log_stmts(node_id: u64, boot: &str, chunks: &[Chunk]) -> Vec<Stmt> {
    let _ = (node_id, boot, chunks);
    Vec::new()
}

/// The `node_boot` upsert of `st`.
pub fn boot_stmt(node_id: u64, st: &BootStatus) -> Stmt {
    let _ = (node_id, st);
    Stmt::new("", vec![Value::Null])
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

/// `azinit logship --node-toml <path>`.
pub async fn main(args: Vec<String>) -> anyhow::Result<i32> {
    let _ = (args, Path::new("/"));
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::init::ring::Source;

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

//! Append-only, hash-chained JSONL audit log for a site's SQL relay (`sites/<host>/relay/audit.jsonl`, mode `0600`).
//!
//! Each line records `seq`, `ts`, `site`, `alias`, `stmt` (handle or statement id — never raw SQL or secret values),
//! `kind`, `decision` (`allow` | `deny` | `error` | `busy`), `reason`, `rows`, `prev_hash`, and `hash`.
//! `hash` is computed using `azul_crypto::hash::hash_parts(HashRole::Id.alg(), ...)` over length-prefixed canonical fields.

use std::{
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use azdrive_cli::tools::perm;
use azlin_sdt::text::hex;
use azul_crypto::hash::{hash_parts, HashRole};
use serde_json::{json, Value as Json};

/// Default maximum size of one audit segment before rotating (16 MiB).
pub const DEFAULT_MAX_BYTES: u64 = 16 * 1024 * 1024;
/// Default number of rotated segments kept (`audit.jsonl.1` .. `.N`).
pub const DEFAULT_MAX_SEGMENTS: usize = 5;
/// Domain separator for audit entry hashes.
const HASH_DOMAIN: &[u8] = b"azl-relay-audit-v1\0";
/// Maximum byte length of sanitized text fields in an audit record.
const MAX_FIELD_BYTES: usize = 256;

/// Outcome recorded for one relay request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Deny,
    Error,
    Busy,
}

impl Decision {
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Decision::Allow => "allow",
            Decision::Deny => "deny",
            Decision::Error => "error",
            Decision::Busy => "busy",
        }
    }

    #[must_use]
    pub fn from_word(word: &str) -> Option<Decision> {
        match word {
            "allow" => Some(Decision::Allow),
            "deny" => Some(Decision::Deny),
            "error" => Some(Decision::Error),
            "busy" => Some(Decision::Busy),
            _ => None,
        }
    }
}

/// Unhashed fields supplied by the relay when appending an audit line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditEvent {
    pub site: String,
    pub alias: String,
    /// Statement handle or digest id (never raw SQL text or secret values).
    pub stmt: String,
    pub kind: String,
    pub decision: Decision,
    pub reason: String,
    pub rows: u64,
}

/// One persisted, hash-chained audit record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditRecord {
    pub seq: u64,
    pub ts: u64,
    pub site: String,
    pub alias: String,
    pub stmt: String,
    pub kind: String,
    pub decision: Decision,
    pub reason: String,
    pub rows: u64,
    pub prev_hash: String,
    pub hash: String,
}

/// Summary returned by [`verify`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifyReport {
    pub entries: u64,
    pub first_seq: u64,
    pub last_seq: u64,
    pub head_hash: String,
}

/// Failure returned when an audit log chain fails verification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditTamper {
    pub line: u64,
    pub seq: Option<u64>,
    pub reason: String,
}

impl std::fmt::Display for AuditTamper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.seq {
            Some(seq) => write!(f, "audit tamper at line {} (seq {seq}): {}", self.line, self.reason),
            None => write!(f, "audit tamper at line {}: {}", self.line, self.reason),
        }
    }
}

impl std::error::Error for AuditTamper {}

/// Hex genesis `prev_hash` (all zeros matching the digest width of `HashRole::Id`).
#[must_use]
pub fn genesis_hash() -> String {
    "0".repeat(HashRole::Id.alg().digest_len() * 2)
}

fn clean_field(text: &str) -> String {
    let mut out = String::with_capacity(text.len().min(MAX_FIELD_BYTES));
    for ch in text.chars() {
        if out.len() + ch.len_utf8() > MAX_FIELD_BYTES {
            break;
        }
        if ch.is_control() {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out
}

fn compute_hash(
    seq: u64,
    ts: u64,
    site: &str,
    alias: &str,
    stmt: &str,
    kind: &str,
    decision: Decision,
    reason: &str,
    rows: u64,
    prev_hash: &str,
) -> String {
    let seq_b = seq.to_be_bytes();
    let ts_b = ts.to_be_bytes();
    let rows_b = rows.to_be_bytes();
    let fields: [&[u8]; 10] = [
        &seq_b,
        &ts_b,
        site.as_bytes(),
        alias.as_bytes(),
        stmt.as_bytes(),
        kind.as_bytes(),
        decision.word().as_bytes(),
        reason.as_bytes(),
        &rows_b,
        prev_hash.as_bytes(),
    ];
    let mut lens: [[u8; 4]; 10] = [[0; 4]; 10];
    for (idx, field) in fields.iter().enumerate() {
        lens[idx] = (field.len() as u32).to_be_bytes();
    }
    let parts: [&[u8]; 21] = [
        HASH_DOMAIN,
        &lens[0], fields[0],
        &lens[1], fields[1],
        &lens[2], fields[2],
        &lens[3], fields[3],
        &lens[4], fields[4],
        &lens[5], fields[5],
        &lens[6], fields[6],
        &lens[7], fields[7],
        &lens[8], fields[8],
        &lens[9], fields[9],
    ];
    hex(&hash_parts(HashRole::Id.alg(), &parts).bytes)
}

impl AuditRecord {
    fn to_json_line(&self) -> String {
        json!({
            "seq": self.seq,
            "ts": self.ts,
            "site": self.site,
            "alias": self.alias,
            "stmt": self.stmt,
            "kind": self.kind,
            "decision": self.decision.word(),
            "reason": self.reason,
            "rows": self.rows,
            "prev_hash": self.prev_hash,
            "hash": self.hash,
        })
        .to_string()
    }

    fn from_json_line(line: &str) -> Result<AuditRecord, String> {
        let val: Json = serde_json::from_str(line).map_err(|e| format!("invalid JSON: {e}"))?;
        let obj = val.as_object().ok_or("record is not a JSON object")?;
        let seq = obj.get("seq").and_then(Json::as_u64).ok_or("missing seq")?;
        let ts = obj.get("ts").and_then(Json::as_u64).ok_or("missing ts")?;
        let site = obj.get("site").and_then(Json::as_str).ok_or("missing site")?.to_string();
        let alias = obj.get("alias").and_then(Json::as_str).ok_or("missing alias")?.to_string();
        let stmt = obj.get("stmt").and_then(Json::as_str).ok_or("missing stmt")?.to_string();
        let kind = obj.get("kind").and_then(Json::as_str).ok_or("missing kind")?.to_string();
        let decision_word = obj.get("decision").and_then(Json::as_str).ok_or("missing decision")?;
        let decision = Decision::from_word(decision_word).ok_or("unknown decision")?;
        let reason = obj.get("reason").and_then(Json::as_str).ok_or("missing reason")?.to_string();
        let rows = obj.get("rows").and_then(Json::as_u64).ok_or("missing rows")?;
        let prev_hash = obj.get("prev_hash").and_then(Json::as_str).ok_or("missing prev_hash")?.to_string();
        let hash = obj.get("hash").and_then(Json::as_str).ok_or("missing hash")?.to_string();
        Ok(AuditRecord { seq, ts, site, alias, stmt, kind, decision, reason, rows, prev_hash, hash })
    }

    fn expected_hash(&self) -> String {
        compute_hash(self.seq, self.ts, &self.site, &self.alias, &self.stmt, &self.kind, self.decision, &self.reason, self.rows, &self.prev_hash)
    }
}

struct AuditState {
    seq: u64,
    prev_hash: String,
    bytes: u64,
}

/// Thread-safe append-only hash-chained JSONL audit log.
pub struct AuditLog {
    path: PathBuf,
    max_bytes: u64,
    max_segments: usize,
    state: Mutex<AuditState>,
}

impl AuditLog {
    /// Opens (or creates) an audit log at `path`, resuming sequence number and chain hash if present.
    ///
    /// # Errors
    ///
    /// Returns a readable sentence if the parent folder cannot be created or the existing log tail is unreadable/corrupt.
    pub fn open(path: impl Into<PathBuf>, max_bytes: u64, max_segments: usize) -> Result<AuditLog, String> {
        let path = path.into();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            perm::make_private_dir(parent).map_err(|f| f.message)?;
        }
        let max_bytes = if max_bytes == 0 { DEFAULT_MAX_BYTES } else { max_bytes };
        let max_segments = max_segments.clamp(1, 100);
        let (seq, prev_hash, bytes) = if path.exists() {
            let meta = fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let bytes = meta.len();
            let file = fs::File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let mut last: Option<String> = None;
            for line in BufReader::new(file).lines() {
                let line = line.map_err(|e| format!("{}: {e}", path.display()))?;
                if !line.trim().is_empty() {
                    last = Some(line);
                }
            }
            match last {
                Some(line) => {
                    let rec = AuditRecord::from_json_line(&line).map_err(|e| format!("{}: corrupt tail: {e}", path.display()))?;
                    (rec.seq, rec.hash, bytes)
                }
                None => (0, genesis_hash(), bytes),
            }
        } else {
            (0, genesis_hash(), 0)
        };
        Ok(AuditLog { path, max_bytes, max_segments, state: Mutex::new(AuditState { seq, prev_hash, bytes }) })
    }

    /// Path of the active audit JSONL file.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends one event, rotating if the active file would exceed `max_bytes`.
    /// Chain continuity (`seq` and `prev_hash`) is preserved across rotation.
    ///
    /// # Errors
    ///
    /// Returns a readable sentence on I/O error.
    pub fn append(&self, event: &AuditEvent, ts: u64) -> Result<AuditRecord, String> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let seq = state.seq.saturating_add(1);
        let site = clean_field(&event.site);
        let alias = clean_field(&event.alias);
        let stmt = clean_field(&event.stmt);
        let kind = clean_field(&event.kind);
        let reason = clean_field(&event.reason);
        let hash = compute_hash(seq, ts, &site, &alias, &stmt, &kind, event.decision, &reason, event.rows, &state.prev_hash);
        let record = AuditRecord {
            seq,
            ts,
            site,
            alias,
            stmt,
            kind,
            decision: event.decision,
            reason,
            rows: event.rows,
            prev_hash: state.prev_hash.clone(),
            hash,
        };
        let mut line = record.to_json_line();
        line.push('\n');
        let line_len = line.len() as u64;
        if state.bytes > 0 && state.bytes.saturating_add(line_len) > self.max_bytes {
            self.rotate()?;
            state.bytes = 0;
        }
        let mut file = open_append_private(&self.path).map_err(|e| format!("{}: {e}", self.path.display()))?;
        file.write_all(line.as_bytes()).map_err(|e| format!("{}: {e}", self.path.display()))?;
        let _ = file.sync_data();
        state.seq = seq;
        state.prev_hash = record.hash.clone();
        state.bytes = state.bytes.saturating_add(line_len);
        Ok(record)
    }

    fn rotate(&self) -> Result<(), String> {
        let segment = |idx: usize| -> PathBuf {
            let name = self.path.file_name().map_or_else(|| "audit.jsonl".to_string(), |n| n.to_string_lossy().to_string());
            self.path.with_file_name(format!("{name}.{idx}"))
        };
        let oldest = segment(self.max_segments);
        if oldest.exists() {
            let _ = fs::remove_file(&oldest);
        }
        for idx in (1..self.max_segments).rev() {
            let from = segment(idx);
            if from.exists() {
                let to = segment(idx + 1);
                fs::rename(&from, &to).map_err(|e| format!("{}: {e}", from.display()))?;
            }
        }
        if self.path.exists() {
            let first = segment(1);
            fs::rename(&self.path, &first).map_err(|e| format!("{}: {e}", self.path.display()))?;
        }
        Ok(())
    }
}

#[cfg(unix)]
fn open_append_private(path: &Path) -> std::io::Result<fs::File> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let existed = path.exists();
    let file = OpenOptions::new().create(true).append(true).mode(0o600).open(path)?;
    if !existed {
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(file)
}

#[cfg(not(unix))]
fn open_append_private(path: &Path) -> std::io::Result<fs::File> {
    OpenOptions::new().create(true).append(true).open(path)
}

/// Reads and verifies the entire hash chain in `path`, requiring sequence continuity starting at seq 1 and genesis hash.
///
/// # Errors
///
/// Returns [`AuditTamper`] naming the first invalid line/sequence.
pub fn verify(path: &Path) -> Result<VerifyReport, AuditTamper> {
    verify_from(path, 1, &genesis_hash())
}

/// Verifies a segment file starting from an expected sequence number and previous hash.
///
/// # Errors
///
/// Returns [`AuditTamper`] naming the first invalid line/sequence.
pub fn verify_from(path: &Path, expected_first_seq: u64, expected_first_prev: &str) -> Result<VerifyReport, AuditTamper> {
    let file = fs::File::open(path).map_err(|e| AuditTamper { line: 0, seq: None, reason: format!("cannot open audit file: {e}") })?;
    let mut expected_seq = expected_first_seq;
    let mut expected_prev = expected_first_prev.to_string();
    let mut entries = 0u64;
    let mut first_seq = 0u64;
    let mut last_seq = 0u64;
    for (idx, line_res) in BufReader::new(file).lines().enumerate() {
        let line_no = (idx + 1) as u64;
        let line = line_res.map_err(|e| AuditTamper { line: line_no, seq: None, reason: format!("read error: {e}") })?;
        if line.trim().is_empty() {
            continue;
        }
        let rec = AuditRecord::from_json_line(&line).map_err(|reason| AuditTamper { line: line_no, seq: None, reason })?;
        if rec.seq != expected_seq {
            return Err(AuditTamper { line: line_no, seq: Some(rec.seq), reason: format!("expected seq {expected_seq}, got {}", rec.seq) });
        }
        if rec.prev_hash != expected_prev {
            return Err(AuditTamper { line: line_no, seq: Some(rec.seq), reason: "prev_hash does not match prior entry hash".to_string() });
        }
        let expected_hash = rec.expected_hash();
        if rec.hash != expected_hash {
            return Err(AuditTamper { line: line_no, seq: Some(rec.seq), reason: "entry hash mismatch".to_string() });
        }
        if entries == 0 {
            first_seq = rec.seq;
        }
        last_seq = rec.seq;
        expected_prev = rec.hash;
        expected_seq = expected_seq.saturating_add(1);
        entries += 1;
    }
    Ok(VerifyReport { entries, first_seq, last_seq, head_hash: expected_prev })
}

/// Loads all records from `path`.
///
/// # Errors
///
/// Returns a readable sentence if the file cannot be read or contains invalid JSONL.
pub fn read_records(path: &Path) -> Result<Vec<AuditRecord>, String> {
    let file = fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut records = Vec::new();
    for (idx, line_res) in BufReader::new(file).lines().enumerate() {
        let line = line_res.map_err(|e| format!("{}: line {}: {e}", path.display(), idx + 1))?;
        if line.trim().is_empty() {
            continue;
        }
        records.push(AuditRecord::from_json_line(&line).map_err(|e| format!("{}: line {}: {e}", path.display(), idx + 1))?);
    }
    Ok(records)
}

/// Exports the audit log as a pretty-printed JSON array.
///
/// # Errors
///
/// Returns a readable sentence if reading or parsing fails.
pub fn export_json(path: &Path) -> Result<String, String> {
    let records = read_records(path)?;
    let arr: Vec<Json> = records
        .iter()
        .map(|rec| {
            json!({
                "seq": rec.seq,
                "ts": rec.ts,
                "site": rec.site,
                "alias": rec.alias,
                "stmt": rec.stmt,
                "kind": rec.kind,
                "decision": rec.decision.word(),
                "reason": rec.reason,
                "rows": rec.rows,
                "prev_hash": rec.prev_hash,
                "hash": rec.hash,
            })
        })
        .collect();
    serde_json::to_string_pretty(&arr).map_err(|e| format!("cannot format audit JSON: {e}"))
}

fn csv_cell(value: &str) -> String {
    // Defend against spreadsheet formula injection (=, +, -, @, tab, CR).
    let needs_prefix = value.starts_with(['=', '+', '-', '@', '\t', '\r']);
    let escaped_inner = if needs_prefix {
        format!("'{}", value.replace('"', "\"\""))
    } else {
        value.replace('"', "\"\"")
    };
    if needs_prefix || value.contains([',', '"', '\n', '\r']) {
        format!("\"{escaped_inner}\"")
    } else {
        escaped_inner
    }
}

/// Exports the audit log as RFC 4180 CSV with spreadsheet formula-injection neutralization.
///
/// # Errors
///
/// Returns a readable sentence if reading or parsing fails.
pub fn export_csv(path: &Path) -> Result<String, String> {
    let records = read_records(path)?;
    let mut out = String::from("seq,ts,site,alias,stmt,kind,decision,reason,rows,prev_hash,hash\n");
    for rec in &records {
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{},{}\n",
            rec.seq,
            rec.ts,
            csv_cell(&rec.site),
            csv_cell(&rec.alias),
            csv_cell(&rec.stmt),
            csv_cell(&rec.kind),
            rec.decision.word(),
            csv_cell(&rec.reason),
            rec.rows,
            csv_cell(&rec.prev_hash),
            csv_cell(&rec.hash),
        ));
    }
    Ok(out)
}

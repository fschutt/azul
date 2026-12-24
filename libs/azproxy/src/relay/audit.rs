//! Append-only, hash-chained JSONL audit log for a site's SQL relay (`sites/<host>/relay/audit.jsonl`, mode `0600`).
//!
//! Each line records `seq`, `ts`, `site`, `alias`, `stmt` (handle or statement id — never raw SQL or secret values),
//! `kind`, `decision` (`allow` | `deny` | `error` | `busy`), `reason`, `count` (how many requests the line stands for), `rows`,
//! `prev_hash`, and `hash`. `hash` is computed using `azul_crypto::hash::hash_parts(HashRole::Id.alg(), ...)` over length-prefixed
//! canonical fields.
//!
//! The log is a chain of segments: `audit.jsonl.N` (the oldest) to `audit.jsonl.1`, then `audit.jsonl`. `audit.jsonl.anchor` says where the
//! chain begins (the entry before the oldest segment that is kept) and what its newest entry was at the last sync, so that a missing
//! segment and a cut end are seen. It is a file beside the log, not a signature: who can write as the proxy can write both.
//!
//! A write that fails (a full disk) leaves no half line: the file is cut back, and the failure is counted ([`AuditLog::failures`]).

use std::{
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex, PoisonError,
    },
    time::{Duration, Instant},
};

use azdrive_cli::tools::perm;
use azlin_sdt::text::hex;
use azul_crypto::hash::{hash_parts, HashRole};
use serde_json::{json, Value as Json};

/// Default maximum size of one audit segment before rotating (16 MiB).
pub const DEFAULT_MAX_BYTES: u64 = 16 * 1024 * 1024;
/// Default number of rotated segments kept (`audit.jsonl.1` .. `.N`).
pub const DEFAULT_MAX_SEGMENTS: usize = 5;
/// The most segments of a log.
const HARD_MAX_SEGMENTS: usize = 100;
/// Domain separator for the hashes of the entries.
const HASH_DOMAIN: &[u8] = b"azl-relay-audit-v2\0";
/// The longest time an entry waits for the disk (writes of the site do not wait at all).
const SYNC_EVERY: Duration = Duration::from_millis(50);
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
    /// The requests this entry stands for: reads and refusals are summed up.
    pub count: u64,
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
    pub count: u64,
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
    (count, rows): (u64, u64),
    prev_hash: &str,
) -> String {
    let seq_b = seq.to_be_bytes();
    let ts_b = ts.to_be_bytes();
    let mut rows_b = [0u8; 16];
    rows_b[..8].copy_from_slice(&count.to_be_bytes());
    rows_b[8..].copy_from_slice(&rows.to_be_bytes());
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
            "count": self.count,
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
        let count = obj.get("count").and_then(Json::as_u64).ok_or("missing count")?;
        let rows = obj.get("rows").and_then(Json::as_u64).ok_or("missing rows")?;
        let prev_hash = obj.get("prev_hash").and_then(Json::as_str).ok_or("missing prev_hash")?.to_string();
        let hash = obj.get("hash").and_then(Json::as_str).ok_or("missing hash")?.to_string();
        Ok(AuditRecord { seq, ts, site, alias, stmt, kind, decision, reason, count, rows, prev_hash, hash })
    }

    fn expected_hash(&self) -> String {
        compute_hash(self.seq, self.ts, &self.site, &self.alias, &self.stmt, &self.kind, self.decision, &self.reason, (self.count, self.rows), &self.prev_hash)
    }
}

struct AuditState {
    seq: u64,
    prev_hash: String,
    bytes: u64,
    /// The open file of the newest segment; `None` before the first entry and after a failure.
    file: Option<fs::File>,
    /// Entries that are written and not synced, and when the last sync was.
    unsynced: bool,
    synced: Instant,
}

/// Where the kept part of the chain begins, and its newest entry at the last sync.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Anchor {
    first_seq: u64,
    first_prev: String,
    head_seq: u64,
    head_hash: String,
}

impl Anchor {
    fn start() -> Anchor {
        Anchor { first_seq: 1, first_prev: genesis_hash(), head_seq: 0, head_hash: genesis_hash() }
    }

    fn path(log: &Path) -> PathBuf {
        log.with_file_name(format!("{}.anchor", log.file_name().map_or_else(|| "audit.jsonl".to_string(), |name| name.to_string_lossy().to_string())))
    }

    /// The anchor of a log; the start of a chain for a log that has none.
    fn load(log: &Path) -> Result<Anchor, String> {
        let path = Anchor::path(log);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Anchor::start()),
            Err(error) => return Err(format!("{}: {error}", path.display())),
        };
        let value: Json = serde_json::from_str(&text).map_err(|_| format!("{} is damaged", path.display()))?;
        let read = || Some(Anchor { first_seq: value["first_seq"].as_u64()?, first_prev: value["first_prev"].as_str()?.to_string(), head_seq: value["head_seq"].as_u64()?, head_hash: value["head_hash"].as_str()?.to_string() });
        read().ok_or_else(|| format!("{} is damaged", path.display()))
    }

    fn save(&self, log: &Path) -> Result<(), String> {
        // The folder of a site that was removed is not made again.
        if !log.parent().is_some_and(Path::is_dir) {
            return Err(format!("the folder of {} is gone", log.display()));
        }
        let text = json!({ "first_seq": self.first_seq, "first_prev": self.first_prev, "head_seq": self.head_seq, "head_hash": self.head_hash }).to_string();
        perm::write_file(&Anchor::path(log), text.as_bytes(), 0o600, true).map_err(|failure| failure.message)
    }
}

/// The segment `number` of a log (0 is the newest).
fn segment(log: &Path, number: usize) -> PathBuf {
    if number == 0 {
        return log.to_path_buf();
    }
    let name = log.file_name().map_or_else(|| "audit.jsonl".to_string(), |name| name.to_string_lossy().to_string());
    log.with_file_name(format!("{name}.{number}"))
}

/// The segments that exist, the oldest first.
fn segments(log: &Path) -> Vec<PathBuf> {
    (0..=HARD_MAX_SEGMENTS).rev().map(|number| segment(log, number)).filter(|path| path.is_file()).collect()
}

/// Thread-safe append-only hash-chained JSONL audit log.
pub struct AuditLog {
    path: PathBuf,
    max_bytes: u64,
    max_segments: usize,
    state: Mutex<AuditState>,
    failed: AtomicU64,
    /// Whether the last entry could not be written.
    down: AtomicBool,
}

impl AuditLog {
    /// Opens (or creates) an audit log at `path` and goes on where its chain ends. A last line that was cut short (the machine lost its
    /// power, the disk was full) is taken out into a file beside the log (`audit.jsonl.cut`), and an entry says so. Never more than this
    /// one line: other lines that cannot be read stay where they are, for [`verify_all`] to name.
    ///
    /// # Errors
    ///
    /// Returns a readable sentence if the parent folder cannot be created or the log cannot be read.
    pub fn open(path: impl Into<PathBuf>, max_bytes: u64, max_segments: usize) -> Result<AuditLog, String> {
        let path = path.into();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            perm::make_private_dir(parent).map_err(|f| f.message)?;
        }
        let anchor = Anchor::load(&path)?;
        let (mut seq, mut prev_hash) = (anchor.head_seq, anchor.head_hash.clone());
        let (mut bytes, mut torn) = (0u64, false);
        for (at, file) in segments(&path).iter().rev().enumerate() {
            let text = fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
            let newest = *file == path;
            let line_before = |end: usize| text[..end.saturating_sub(1)].iter().rposition(|byte| *byte == b'\n').map_or(0, |at| at + 1);
            let entry = |start: usize, end: usize| std::str::from_utf8(&text[start..end]).ok().and_then(|line| AuditRecord::from_json_line(line.trim_end()).ok());
            // The end of the whole lines. What follows it, or a last line that is no entry, was torn.
            let mut end = text.iter().rposition(|byte| *byte == b'\n').map_or(0, |at| at + 1);
            if newest && end == text.len() && end > 0 && entry(line_before(end), end).is_none() {
                end = line_before(end);
            }
            if newest {
                if end < text.len() {
                    // On a full disk the line is lost; the log goes on all the same.
                    let _ = keep_cut(file, &text[end..]);
                    let cut = OpenOptions::new().write(true).open(file).and_then(|file| file.set_len(end as u64).and_then(|()| file.sync_all()));
                    cut.map_err(|e| format!("{}: {e}", file.display()))?;
                    torn = true;
                }
                bytes = end as u64;
            }
            // The chain goes on from the last entry that can be read.
            let (mut to, mut last) = (end, None);
            while to > 0 && last.is_none() {
                let start = line_before(to);
                last = entry(start, to);
                to = start;
            }
            if let Some(record) = last {
                (seq, prev_hash) = (record.seq, record.hash);
                break;
            }
            if at >= 1 {
                break;
            }
        }
        let log = AuditLog {
            path,
            max_bytes: if max_bytes == 0 { DEFAULT_MAX_BYTES } else { max_bytes },
            max_segments: max_segments.clamp(1, HARD_MAX_SEGMENTS),
            state: Mutex::new(AuditState { seq, prev_hash, bytes, file: None, unsynced: false, synced: Instant::now() }),
            failed: AtomicU64::new(0),
            down: AtomicBool::new(false),
        };
        // The anchor remembers a newer entry than the last one that is there: the end was cut off, and the next anchor would forget it.
        if let Some(missing) = anchor.head_seq.checked_sub(seq).filter(|missing| *missing > 0) {
            let event = AuditEvent { site: String::new(), alias: String::new(), stmt: "audit".to_string(), kind: "audit".to_string(), decision: Decision::Error, reason: "AZ_AUDIT_CUT".to_string(), count: missing, rows: 0 };
            let _ = log.append(&event, crate::clock::now());
        }
        if torn {
            let event = AuditEvent { site: String::new(), alias: String::new(), stmt: "audit".to_string(), kind: "audit".to_string(), decision: Decision::Error, reason: "AZ_AUDIT_TORN".to_string(), count: 1, rows: 0 };
            // On a full disk this fails, and the log says of itself that it is down.
            let _ = log.append(&event, crate::clock::now());
        }
        Ok(log)
    }

    /// Path of the active audit JSONL file.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The entries that could not be written since the log was opened.
    #[must_use]
    pub fn failures(&self) -> u64 {
        self.failed.load(Ordering::Relaxed)
    }

    /// Whether the last entry could not be written: the relay then lets nobody write until one can be.
    #[must_use]
    pub fn is_down(&self) -> bool {
        self.down.load(Ordering::Relaxed)
    }

    /// Appends one event, rotating if the active file would exceed `max_bytes`.
    /// Chain continuity (`seq` and `prev_hash`) is preserved across rotation. The entry of a write is on the disk when this returns; the
    /// others follow within [`SYNC_EVERY`] of the next entry or with [`AuditLog::flush`].
    ///
    /// # Errors
    ///
    /// Returns a readable sentence on I/O error; the log is then as it was before.
    pub fn append(&self, event: &AuditEvent, ts: u64) -> Result<AuditRecord, String> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let result = self.append_in(&mut state, event, ts);
        self.down.store(result.is_err(), Ordering::Relaxed);
        if result.is_err() {
            self.failed.fetch_add(1, Ordering::Relaxed);
        }
        result
    }

    fn append_in(&self, state: &mut AuditState, event: &AuditEvent, ts: u64) -> Result<AuditRecord, String> {
        let seq = state.seq.saturating_add(1);
        let site = clean_field(&event.site);
        let alias = clean_field(&event.alias);
        let stmt = clean_field(&event.stmt);
        let kind = clean_field(&event.kind);
        let reason = clean_field(&event.reason);
        let hash = compute_hash(seq, ts, &site, &alias, &stmt, &kind, event.decision, &reason, (event.count, event.rows), &state.prev_hash);
        let record = AuditRecord { seq, ts, site, alias, stmt, kind, decision: event.decision, reason, count: event.count, rows: event.rows, prev_hash: state.prev_hash.clone(), hash };
        let mut line = record.to_json_line();
        line.push('\n');
        let io = |error: std::io::Error| format!("{}: {error}", self.path.display());
        if state.file.is_some() && super::store::fs_missing(&self.path) {
            // The file was taken away: what is written to it now nobody finds. The chain goes on in a new one.
            (state.file, state.bytes) = (None, 0);
        }
        if state.bytes > 0 && state.bytes.saturating_add(line.len() as u64) > self.max_bytes {
            self.sync_in(state)?;
            state.file = None;
            self.rotate(state)?;
            state.bytes = 0;
        }
        if state.file.is_none() {
            state.file = Some(open_append_private(&self.path).map_err(io)?);
        }
        let Some(file) = state.file.as_mut() else { return Err("the audit log is not open".to_string()) };
        if let Err(error) = write_whole(file, line.as_bytes(), state.bytes) {
            state.file = None;
            return Err(io(error));
        }
        state.seq = seq;
        state.prev_hash = record.hash.clone();
        state.bytes = state.bytes.saturating_add(line.len() as u64);
        state.unsynced = true;
        if event.kind == "write" || state.synced.elapsed() >= SYNC_EVERY {
            self.sync_in(state)?;
        }
        Ok(record)
    }

    fn sync_in(&self, state: &mut AuditState) -> Result<(), String> {
        if let (true, Some(file)) = (state.unsynced, state.file.as_ref()) {
            file.sync_data().map_err(|error| format!("{}: {error}", self.path.display()))?;
        }
        state.unsynced = false;
        state.synced = Instant::now();
        Ok(())
    }

    /// Brings every entry to the disk and notes the newest one in the anchor.
    ///
    /// # Errors
    ///
    /// Returns a readable sentence on I/O error.
    pub fn flush(&self) -> Result<(), String> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let anchor = Anchor::load(&self.path)?;
        self.sync_in(&mut state)?;
        if anchor.head_seq == state.seq {
            return Ok(());
        }
        Anchor { head_seq: state.seq, head_hash: state.prev_hash.clone(), ..anchor }.save(&self.path)
    }

    /// Makes room for a new segment. The anchor moves before the oldest segment goes: after a stop in between, [`verify_all`] passes over
    /// what the anchor has left behind, and the next rotation removes it. A damaged line stops nothing here, or nobody could write again.
    fn rotate(&self, state: &AuditState) -> Result<(), String> {
        let mut anchor = Anchor::load(&self.path)?;
        (anchor.head_seq, anchor.head_hash) = (state.seq, state.prev_hash.clone());
        for number in (self.max_segments..=HARD_MAX_SEGMENTS).rev() {
            let oldest = segment(&self.path, number);
            if oldest.is_file() {
                // The next segment says where it begins; the end of this one does too, when its last line can be read.
                let next = (0..number).rev().map(|number| segment(&self.path, number)).find(|path| path.is_file());
                let first = next.and_then(|next| readable(&next).unwrap_or_default().into_iter().next()).map(|first| (first.seq, first.prev_hash));
                let last = || readable(&oldest).unwrap_or_default().pop().map(|last| (last.seq.saturating_add(1), last.hash));
                if let Some(begin) = first.or_else(last) {
                    (anchor.first_seq, anchor.first_prev) = begin;
                }
                anchor.save(&self.path)?;
                fs::remove_file(&oldest).map_err(|e| format!("{}: {e}", oldest.display()))?;
            }
        }
        anchor.save(&self.path)?;
        for number in (0..self.max_segments).rev() {
            let from = segment(&self.path, number);
            if from.exists() {
                fs::rename(&from, segment(&self.path, number + 1)).map_err(|e| format!("{}: {e}", from.display()))?;
            }
        }
        Ok(())
    }
}

/// A file that can be cut back.
trait Cut: Write {
    fn cut_to(&mut self, bytes: u64) -> std::io::Result<()>;
}

impl Cut for fs::File {
    fn cut_to(&mut self, bytes: u64) -> std::io::Result<()> {
        self.set_len(bytes)
    }
}

/// Writes one line, or nothing: half a line would be glued to the next entry.
fn write_whole(file: &mut impl Cut, line: &[u8], length: u64) -> std::io::Result<()> {
    file.write_all(line).inspect_err(|_| {
        let _ = file.cut_to(length);
    })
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
    azul_storage::durable::open_private(path, OpenOptions::new().create(true).append(true))
}

/// Verifies the whole log: every segment that is kept as one chain, from the place its anchor names to the newest entry.
///
/// # Errors
///
/// Returns [`AuditTamper`] naming the first line that does not follow, a segment that is missing, or an end that was cut off.
pub fn verify_all(path: &Path) -> Result<VerifyReport, AuditTamper> {
    // The proxy may make room while this reads: the segments have other names then, and what was read is no chain.
    let heads = || segments(path).iter().map(|file| head_of(file)).collect::<Vec<_>>();
    for _ in 0..3 {
        let before = heads();
        let found = verify_once(path);
        if found.is_ok() || heads() == before {
            return found;
        }
    }
    verify_once(path)
}

/// The start of a segment, which no other one has: the hash of its first entry is in it.
fn head_of(file: &Path) -> Vec<u8> {
    let mut head = Vec::new();
    // A file that is gone has none.
    let _ = fs::File::open(file).and_then(|file| file.take(1024).read_to_end(&mut head));
    head
}

fn verify_once(path: &Path) -> Result<VerifyReport, AuditTamper> {
    let damaged = |reason: String| AuditTamper { line: 0, seq: None, reason };
    // The anchor is read first: what is written while this runs only makes the log longer.
    let anchor = Anchor::load(path).map_err(damaged)?;
    let mut total = VerifyReport { entries: 0, first_seq: anchor.first_seq, last_seq: anchor.first_seq.saturating_sub(1), head_hash: anchor.first_prev.clone() };
    let mut head_seen = anchor.head_seq <= total.last_seq;
    for file in segments(path) {
        // What lies before the anchor was to be removed by a rotation that did not end.
        let behind = if total.entries == 0 { anchor.first_seq } else { 0 };
        let report = verify_part(&file, (total.last_seq.saturating_add(1), &total.head_hash), behind, &mut |record| head_seen |= record.seq == anchor.head_seq && record.hash == anchor.head_hash)?;
        total = VerifyReport { entries: total.entries + report.entries, first_seq: total.first_seq, last_seq: report.last_seq.max(total.last_seq), head_hash: report.head_hash };
    }
    if !head_seen {
        return Err(AuditTamper { line: 0, seq: Some(total.last_seq.saturating_add(1)), reason: format!("the log ends at {} and it was at {} once: its end was cut off or written again", total.last_seq, anchor.head_seq) });
    }
    Ok(total)
}

/// Reads and verifies the hash chain in the one file `path`, requiring sequence continuity starting at seq 1 and genesis hash.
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
    verify_part(path, (expected_first_seq, expected_first_prev), 0, &mut |_| {})
}

/// Verifies one segment that begins at `first` (its number and the hash before it). Entries at its start with a number below `behind` are
/// passed over.
fn verify_part(path: &Path, first: (u64, &str), behind: u64, each: &mut dyn FnMut(&AuditRecord)) -> Result<VerifyReport, AuditTamper> {
    let file = fs::File::open(path).map_err(|e| AuditTamper { line: 0, seq: None, reason: format!("cannot open audit file: {e}") })?;
    let (mut expected_seq, mut expected_prev) = (first.0, first.1.to_string());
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
        if entries == 0 && rec.seq < behind {
            continue;
        }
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
        each(&rec);
        last_seq = rec.seq;
        expected_prev = rec.hash;
        expected_seq = expected_seq.saturating_add(1);
        entries += 1;
    }
    Ok(VerifyReport { entries, first_seq, last_seq, head_hash: expected_prev })
}

/// Loads the records of every segment of the log `path`, the oldest first.
///
/// # Errors
///
/// Returns a readable sentence if the file cannot be read or contains invalid JSONL.
pub fn read_records(path: &Path) -> Result<Vec<AuditRecord>, String> {
    let mut records = Vec::new();
    for file in segments(path) {
        records.extend(read_segment(&file)?);
    }
    Ok(records)
}

/// The newest `limit` entries, the newest first.
///
/// # Errors
///
/// Returns a readable sentence if a segment cannot be read. A damaged line is left out: [`verify_all`] names it.
pub fn newest(path: &Path, limit: usize) -> Result<Vec<AuditRecord>, String> {
    let mut out: Vec<AuditRecord> = Vec::new();
    for file in segments(path).into_iter().rev() {
        out.extend(readable(&file)?.into_iter().rev().take(limit - out.len()));
        if out.len() >= limit {
            break;
        }
    }
    Ok(out)
}

/// The entries of a segment that can be read.
fn readable(path: &Path) -> Result<Vec<AuditRecord>, String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(bytes.split(|byte| *byte == b'\n').filter_map(|line| std::str::from_utf8(line).ok()).filter_map(|line| AuditRecord::from_json_line(line).ok()).collect())
}

/// Puts what is cut from the end of a log into a file beside it.
fn keep_cut(log: &Path, cut: &[u8]) -> std::io::Result<()> {
    let name = log.file_name().map_or_else(|| "audit.jsonl".to_string(), |name| name.to_string_lossy().to_string());
    let mut file = open_append_private(&log.with_file_name(format!("{name}.cut")))?;
    file.write_all(cut)?;
    file.write_all(b"\n")?;
    file.sync_all()
}

fn read_segment(path: &Path) -> Result<Vec<AuditRecord>, String> {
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

/// The records up to the entry `until` (all of them for `None`): an export in parts reads the same text each time.
fn up_to(path: &Path, until: Option<u64>) -> Result<Vec<AuditRecord>, String> {
    let mut records = read_records(path)?;
    records.retain(|record| until.is_none_or(|until| record.seq <= until));
    Ok(records)
}

/// Exports the audit log as a pretty-printed JSON array.
///
/// # Errors
///
/// Returns a readable sentence if reading or parsing fails.
pub fn export_json(path: &Path, until: Option<u64>) -> Result<String, String> {
    let records = up_to(path, until)?;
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
                "count": rec.count,
                "rows": rec.rows,
                "prev_hash": rec.prev_hash,
                "hash": rec.hash,
            })
        })
        .collect();
    serde_json::to_string_pretty(&arr).map_err(|e| format!("cannot format audit JSON: {e}"))
}

pub(crate) fn csv_cell(value: &str) -> String {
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
pub fn export_csv(path: &Path, until: Option<u64>) -> Result<String, String> {
    let records = up_to(path, until)?;
    let mut out = String::from("seq,ts,site,alias,stmt,kind,decision,reason,count,rows,prev_hash,hash\n");
    for rec in &records {
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{},{},{}\n",
            rec.seq,
            rec.ts,
            csv_cell(&rec.site),
            csv_cell(&rec.alias),
            csv_cell(&rec.stmt),
            csv_cell(&rec.kind),
            rec.decision.word(),
            csv_cell(&rec.reason),
            rec.count,
            rec.rows,
            csv_cell(&rec.prev_hash),
            csv_cell(&rec.hash),
        ));
    }
    Ok(out)
}

#[cfg(test)]
#[path = "audit_test.rs"]
mod tests;

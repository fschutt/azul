//! The documents a node's admin port answers with (`/admin/status`, `/admin/offsite`, ...): one
//! type for the node that writes them and for azctl and its test harness that read them (ARCH27
//! RF1). Before these, the node built the documents with `json!` and every reader picked fields
//! by name from a `serde_json::Value`: a field the node never wrote read as absent, and a check
//! built on it passed (the OOM drill read `started_at`, the backup drill passed a failed restore
//! because it ignored `error`).
//!
//! Rules for changing a document here (a rollout runs nodes and an azctl of two releases):
//! - a new field gets `#[serde(default)]`, so a newer azctl reads an older node;
//! - a field is never renamed or given another meaning: add the new one, drop the old one once
//!   no node of a release that wrote it runs;
//! - with the `strict-docs` feature (azctl's `dev`, the tests) a document with a field its type
//!   does not have is refused, so the harness catches a node and a type that drifted apart;
//!   without it (a shipped azctl) such a field is passed over.

use serde::{Deserialize, Serialize};

/// The off-site restore (`POST /admin/offsite/restore`) as `/admin/offsite` `restore` and
/// `/admin/status` `store_v1.offsite.restore` report it. `state` names the variant on the wire.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub enum RestoreState {
    /// No restore ran since the node started.
    #[default]
    Idle,
    /// Asked for; the task is starting.
    Starting,
    /// Reading the copy's groups, snapshots and bucket directories.
    Listing,
    /// Writing objects back; the counts so far.
    Writing(RestoreProgress),
    /// Ran to its end. Objects that could not be written are in `failed`: a restore with any is
    /// not a whole one ([`RestoreState::passes`]).
    Done(RestoreReport),
    /// Stopped before its end (the copy could not be listed, a snapshot or a bucket directory
    /// could not be read): what it wrote so far stays, the rest is not there.
    Failed { error: String },
}

impl RestoreState {
    /// Whether the restore has ended, either way.
    pub fn ended(&self) -> bool {
        matches!(self, RestoreState::Done(_) | RestoreState::Failed { .. })
    }

    /// Whether one is running (a second `POST /admin/offsite/restore` is refused meanwhile).
    pub fn running(&self) -> bool {
        matches!(
            self,
            RestoreState::Starting | RestoreState::Listing | RestoreState::Writing(_)
        )
    }

    /// The wire name of the state (`"writing"`).
    pub fn name(&self) -> &'static str {
        match self {
            RestoreState::Idle => "idle",
            RestoreState::Starting => "starting",
            RestoreState::Listing => "listing",
            RestoreState::Writing(_) => "writing",
            RestoreState::Done(_) => "done",
            RestoreState::Failed { .. } => "failed",
        }
    }

    /// The report of a restore that ran to its end; None while one runs, before any, and after
    /// one that failed.
    pub fn report(&self) -> Option<&RestoreReport> {
        match self {
            RestoreState::Done(r) => Some(r),
            _ => None,
        }
    }

    /// Whether the restore put the whole copy back: it ran to its end, nothing failed, and
    /// every live object of the copy is here (written now, or kept as a newer version a client
    /// wrote meanwhile). Ok with a line for the operator, else Err saying what is missing.
    pub fn passes(&self) -> Result<String, String> {
        match self {
            RestoreState::Done(r) => r.passes(),
            RestoreState::Failed { error } => Err(format!("the restore failed: {error}")),
            other => Err(format!("the restore has not ended ({})", other.name())),
        }
    }
}

/// A running restore's counts, as it publishes them at the start of each bucket directory and
/// every 100 objects.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct RestoreProgress {
    /// Bucket directories finished, of `of_dirs`.
    pub dirs: u64,
    pub of_dirs: u64,
    /// Objects written, of the `total` found so far.
    pub done: u64,
    pub total: u64,
    pub bytes: u64,
    /// Keys that had a version already and kept it.
    pub kept: u64,
    /// Objects that could not be written (each logged).
    pub failed: u64,
    /// How long the restore has been writing, milliseconds (0 before its first object).
    #[serde(default)]
    pub writing_ms: u64,
}

/// What a restore that ran to its end did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct RestoreReport {
    /// Objects written back, of the `total` live objects the copy holds.
    pub done: u64,
    pub total: u64,
    pub bytes: u64,
    /// Keys that had a version already (a client wrote it while the restore ran, or an earlier
    /// run put it back): kept, not written over with the copy's older one.
    pub kept: u64,
    /// `bucket/key: why` of each object that could not be written.
    pub failed: Vec<String>,
    /// Each bucket the copy holds, with the moment its newest data is from: what the restore's
    /// announcement names to the devices.
    pub buckets: Vec<RestoredBucket>,
    /// How long listing the copy took, and writing the objects back, milliseconds (R44: the
    /// writing is parallel, its time is what a regression shows in).
    #[serde(default)]
    pub listing_ms: u64,
    #[serde(default)]
    pub writing_ms: u64,
}

impl RestoreReport {
    /// See [`RestoreState::passes`].
    pub fn passes(&self) -> Result<String, String> {
        let here = self.done.saturating_add(self.kept);
        if self.failed.is_empty() && here == self.total {
            Ok(format!(
                "{} of {} objects written back, {} kept as newer",
                self.done, self.total, self.kept
            ))
        } else {
            Err(format!(
                "{} of {} objects written back, {} kept as newer, {} failed{}",
                self.done,
                self.total,
                self.kept,
                self.failed.len(),
                self.failed
                    .first()
                    .map(|f| format!(" (the first: {f})"))
                    .unwrap_or_default()
            ))
        }
    }
}

/// One bucket of a restore's report.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct RestoredBucket {
    pub bucket: String,
    /// The newest write of the bucket in the copy, unix seconds.
    pub as_of: Option<i64>,
}

/// The node's off-site copier and restore: `/admin/offsite`, and `store_v1.offsite` in
/// `/admin/status`. The copier's fields are None before its first round (and on a node that is
/// not its group's leader, which does not copy).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct OffsiteStatus {
    /// The copy's base URL without its credentials; None when no copy is configured.
    pub target: Option<String>,
    /// The age of the oldest version not copied yet.
    pub lag_secs: Option<i64>,
    /// A version waits for the copier (None: the node cannot say). Exact where the lag is an
    /// age in whole seconds: a version written this second waits with a lag of 0.
    pub waiting: Option<bool>,
    /// The last round's error.
    pub last_error: Option<String>,
    /// Totals since the copy began.
    pub copied_objects: Option<u64>,
    pub copied_bytes: Option<u64>,
    /// The newest Raft snapshot in the copy.
    pub snapshot_index: Option<u64>,
    /// Versions the copier set aside because their bytes did not read; each round tries them.
    pub unreadable: Option<u64>,
    /// When the copier's last round ended.
    pub updated_at: Option<i64>,
    /// The audit of the copy.
    pub audit: Option<OffsiteAudit>,
    /// The running or the last restore.
    #[serde(default)]
    pub restore: RestoreState,
}

/// The copier's audit of the copy: whether a pass runs, and the last finished one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct OffsiteAudit {
    pub running: bool,
    /// Versions the running pass checked so far.
    pub checked: u64,
    pub last: Option<AuditPass>,
}

/// One finished audit pass (also the running pass's counts in the copier's state file).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct AuditPass {
    pub started_at: i64,
    pub done_at: i64,
    /// Versions whose place in the copy was checked.
    pub checked: u64,
    /// Versions read back whole, and their bytes.
    pub read_back: u64,
    pub read_bytes: u64,
    /// Gaps found, and how many of them were written again.
    pub found: u64,
    pub rewritten: u64,
    /// The first gaps (the node lists a bounded number).
    pub gaps: Vec<AuditGap>,
}

/// One gap the audit found. Paths in the copy carry no keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct AuditGap {
    /// The object's file in the copy, under its group's directory.
    pub path: String,
    pub version: u64,
    pub kind: GapKind,
    /// Written again from this server; false when its bytes could not be read here (then it
    /// stays listed, and the next pass tries again).
    pub rewritten: bool,
}

/// What is wrong with one version's place in the copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GapKind {
    /// The object's file is not listed.
    Missing,
    /// The file is there but its sidecar is not: a restore would not find the object.
    NoSidecar,
    /// The bytes read back are not the version's (a short, long or changed file), or the
    /// sidecar names another object.
    Damaged(String),
}

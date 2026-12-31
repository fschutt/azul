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

use std::collections::BTreeMap;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::control::Placement;
use crate::disklife::burnin::Phase;
use crate::disklife::health::TestOutcome;
use crate::disklife::DiskRow;
use crate::inventory::BurnInResult;
use crate::master::{Refusal, TrustMode};
use crate::placement::liveness::{Liveness, Subject};
use crate::placement::sign::MapRefusal;
use crate::units::{ByteSize, Days, Millis, Secs, UnixSecs};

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
    pub bytes: ByteSize,
    /// Keys that had a version already and kept it.
    pub kept: u64,
    /// Objects that could not be written (each logged).
    pub failed: u64,
    /// How long the restore has been writing, milliseconds (0 before its first object).
    #[serde(default)]
    pub writing_ms: Millis,
}

/// What a restore that ran to its end did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct RestoreReport {
    /// Objects written back, of the `total` live objects the copy holds.
    pub done: u64,
    pub total: u64,
    pub bytes: ByteSize,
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
    pub listing_ms: Millis,
    #[serde(default)]
    pub writing_ms: Millis,
    /// What the restore could not verify, one line each, naming a group of the copy and never a
    /// key: no snapshot of it checks (every deletion since each object was copied came back, the
    /// operator accepted that), or the snapshot its deletions come from is far older than the
    /// copy's last round. A restore with any is not whole (REVIEW28 B4-2: it reported 0 failed).
    #[serde(default)]
    pub unverified: Vec<String>,
    /// The snapshots of the copy the restore passed over as damaged or torn, `group: name: why`
    /// (information: an older one was taken).
    #[serde(default)]
    pub passed_over: Vec<String>,
    /// What the restore could not put back or could not verify, by kind and group: the one
    /// vocabulary for it (RF34; a finding adds an entry here, never a sibling field and never a
    /// clause of `passes`). `unverified` and `passed_over` above are two kinds of it in the shape
    /// B4-2 first wrote them in; [`RestoreReport::all_shortfalls`] reads all three.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shortfalls: Vec<Shortfall>,
    /// How many objects could not be written, however many `failed` lists: it keeps the first
    /// [`FAILED_SHOWN`] ([`RestoreReport::note_failed`]). 0 in a report from before the field;
    /// [`RestoreReport::failed_count`] reads both.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub failed_total: u64,
    /// The copy's last round that changed anything, by the node's clock: the earliest of the groups that
    /// hold objects. The deletions the copy's snapshot records stop there, and a deletion the server made
    /// after it is in no sidecar and no snapshot, so it comes back whatever the snapshot's age says: the
    /// "whole" line of [`RestoreReport::passes`] measures its bound from this round and names it
    /// (X-DELTA-OFFSITE4-2). None in a report from before the field and in one of a copy that lists no
    /// object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_round: Option<UnixSecs<crate::units::NodeClock>>,
    /// When the snapshot was made that the rows of this storage came from. Its word about deleted files counts and not the one of the newest
    /// snapshot. None: this storage did not begin with a copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows_of: Option<UnixSecs<crate::units::NodeClock>>,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// The most failed objects a [`RestoreReport`] lists by name; `failed_total` counts them all.
pub const FAILED_SHOWN: usize = 100;
/// The most lines a [`Shortfall`] keeps of the things it counts (ids and hashes, never a key).
pub const SHORTFALL_FIRST: usize = 20;
/// The most entries a [`RestoreReport`] keeps per restore. Past it a new (kind, group) is counted
/// in its kind's entry for the whole copy (`group: None`), so the report is bounded however many
/// groups the copy has.
pub const SHORTFALL_ENTRIES: usize = 256;

/// What a restore could not put back or could not verify (RF34, class K31): the vocabulary of a
/// composite result that is whole, degraded or failed. A restore with any kind that
/// [`blocks_whole`](ShortfallKind::blocks_whole) is not a whole one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortfallKind {
    /// Objects the restore could not write back (a list of them is `failed`; this counts the ones
    /// a finding reports by group).
    ObjectsFailed,
    /// Objects the copy lists whose files are not in it.
    ObjectsMissing,
    /// Versions the copier set aside because their bytes did not read: the copy lacks them.
    VersionsSetAside,
    /// A group whose deletions no snapshot of the copy confirms: every deletion since each of its
    /// objects was copied came back (the operator may accept that, and it is still reported).
    DeletionsUnverified,
    /// A snapshot of the copy the restore passed over as damaged or torn, and took an older good
    /// one: information for the operator, no loss.
    SnapshotPassedOver,
    /// The snapshot a group's deletions come from is far older than the copy's last round.
    SnapshotOlderThanCopy,
    /// Sidecars (the file beside an object that names it) that could not be read.
    SidecarUnreadable,
    /// A kind a newer node wrote and this build does not know: it cannot say what is missing, so
    /// the restore is not whole.
    #[serde(other)]
    Unknown,
}

impl ShortfallKind {
    /// Every kind, in the order `passes` names them.
    pub const ALL: [ShortfallKind; 8] = [
        ShortfallKind::DeletionsUnverified,
        ShortfallKind::SnapshotOlderThanCopy,
        ShortfallKind::ObjectsMissing,
        ShortfallKind::VersionsSetAside,
        ShortfallKind::SidecarUnreadable,
        ShortfallKind::ObjectsFailed,
        ShortfallKind::Unknown,
        ShortfallKind::SnapshotPassedOver,
    ];

    /// Whether a restore with this shortfall is not whole. Only a snapshot passed over for an
    /// older good one is no loss.
    #[must_use]
    pub const fn blocks_whole(self) -> bool {
        !matches!(self, ShortfallKind::SnapshotPassedOver)
    }

    /// The name on the wire.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            ShortfallKind::ObjectsFailed => "objects_failed",
            ShortfallKind::ObjectsMissing => "objects_missing",
            ShortfallKind::VersionsSetAside => "versions_set_aside",
            ShortfallKind::DeletionsUnverified => "deletions_unverified",
            ShortfallKind::SnapshotPassedOver => "snapshot_passed_over",
            ShortfallKind::SnapshotOlderThanCopy => "snapshot_older_than_copy",
            ShortfallKind::SidecarUnreadable => "sidecar_unreadable",
            ShortfallKind::Unknown => "unknown",
        }
    }

    /// What its count counts, after the number.
    #[must_use]
    pub const fn what(self) -> &'static str {
        match self {
            ShortfallKind::ObjectsFailed => "object(s) could not be written back",
            ShortfallKind::ObjectsMissing => "object(s) the copy lists are not in it",
            ShortfallKind::VersionsSetAside => {
                "version(s) the copier set aside are not in the copy"
            }
            ShortfallKind::DeletionsUnverified => "group(s) with deletions the copy cannot confirm",
            ShortfallKind::SnapshotPassedOver => "snapshot(s) passed over for an older one",
            ShortfallKind::SnapshotOlderThanCopy => {
                "group(s) took their deletions from a snapshot far older than the copy"
            }
            ShortfallKind::SidecarUnreadable => "sidecar(s) could not be read",
            ShortfallKind::Unknown => "shortfall(s) of a kind this build does not know",
        }
    }
}

/// One kind of shortfall in one group of the copy, with how many and the first few. A restore
/// writes ONE event per (kind, group) with the count, never one per object, and `first` holds ids
/// and hashes, never an object key (B4-6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct Shortfall {
    pub kind: ShortfallKind,
    /// The group of the copy (a directory of it) the shortfall is in; none: the copy as a whole.
    #[serde(default)]
    pub group: Option<String>,
    /// How many of them (objects, versions, snapshots, sidecars, groups).
    #[serde(default)]
    pub count: u64,
    /// The first [`SHORTFALL_FIRST`] of them, a line each.
    #[serde(default)]
    pub first: Vec<String>,
}

impl Shortfall {
    /// An entry of `kind` for `group` that counts nothing yet.
    #[must_use]
    pub fn new(kind: ShortfallKind, group: Option<&str>) -> Shortfall {
        Shortfall {
            kind,
            group: group.map(str::to_string),
            count: 0,
            first: Vec::new(),
        }
    }

    /// One more of it; the first [`SHORTFALL_FIRST`] keep their line.
    pub fn note(&mut self, line: impl Into<String>) {
        self.count = self.count.saturating_add(1);
        if self.first.len() < SHORTFALL_FIRST {
            self.first.push(line.into());
        }
    }

    /// One more of `kind` in `group`, in the entry of `list` for that pair (made when there is
    /// none). Past [`SHORTFALL_ENTRIES`] entries a new group is counted in the kind's entry for
    /// the whole copy.
    pub fn record(
        list: &mut Vec<Shortfall>,
        kind: ShortfallKind,
        group: Option<&str>,
        line: impl Into<String>,
    ) {
        let same = |s: &Shortfall, g: Option<&str>| s.kind == kind && s.group.as_deref() == g;
        let at = match list.iter().position(|s| same(s, group)) {
            Some(i) => i,
            None => {
                let group = if list.len() >= SHORTFALL_ENTRIES {
                    None
                } else {
                    group
                };
                match list.iter().position(|s| same(s, group)) {
                    Some(i) => i,
                    None => {
                        list.push(Shortfall::new(kind, group));
                        list.len() - 1
                    }
                }
            }
        };
        if let Some(entry) = list.get_mut(at) {
            entry.note(line);
        }
    }

    /// What an operator reads for the first of it: `group: line`.
    #[must_use]
    pub fn lead(&self) -> Option<String> {
        match (&self.group, self.first.first()) {
            (Some(g), Some(l)) => Some(format!("{g}: {l}")),
            (Some(g), None) => Some(g.clone()),
            (None, Some(l)) => Some(l.clone()),
            (None, None) => None,
        }
    }
}

/// `n` shortfalls of `kind` in a line: `3 object(s) the copy lists are not in it (the first: ..)`;
/// none when `all` has no entry of that kind.
fn shortfall_line(kind: ShortfallKind, all: &[Shortfall]) -> Option<String> {
    let of: Vec<&Shortfall> = all.iter().filter(|s| s.kind == kind).collect();
    let first = of.first()?;
    let n = of.iter().fold(0u64, |a, s| a.saturating_add(s.count));
    Some(match first.lead() {
        Some(lead) => format!("{n} {} (the first: {lead})", kind.what()),
        None => format!("{n} {}", kind.what()),
    })
}

/// A legacy line `group: why` as an entry of `kind`.
fn fold_legacy(list: &mut Vec<Shortfall>, kind: ShortfallKind, line: &str) {
    match line.split_once(": ") {
        Some((group, why)) => Shortfall::record(list, kind, Some(group), why),
        None => Shortfall::record(list, kind, None, line),
    }
}

impl AuditPass {
    /// A version read back: `bytes` read, verified the way `method` says. The one place the counts
    /// move, so `read_back` is always `by_blake3 + by_md5` and a size alone never counts as
    /// verified.
    pub fn count_read(&mut self, method: VerifyMethod, bytes: ByteSize) {
        self.read_bytes = self.read_bytes.saturating_add(bytes);
        let count = match method {
            VerifyMethod::Blake3 => &mut self.by_blake3,
            VerifyMethod::Md5 => &mut self.by_md5,
            VerifyMethod::SizeOnly => &mut self.size_only,
        };
        *count = count.saturating_add(1);
        if method.verifies() {
            self.read_back = self.read_back.saturating_add(1);
        }
    }
}

/// How much older than the copy's last round the snapshot a restore takes its deletions from may be
/// before the report may not call the restore whole: three times the hour in which the copier takes the
/// next snapshot while the node applies entries (azinit offsite `SNAPSHOT_EVERY`). A restore that
/// IS called whole still brings back the deletions made since that snapshot: up to this long before the
/// copy's last round, and every deletion the server made after that round
/// ([`RestoreReport::passes`] says so and names the round; X-DELTA-NODE5-7, X-DELTA-OFFSITE4-2).
pub const SNAPSHOT_STALE: Secs = Secs::hours(3);

impl RestoreReport {
    /// See [`RestoreState::passes`]: the ONE exit of the CLI, the drill, the GUI and the
    /// announcement (RF34). Nothing else reads `failed` or a shortfall to say "whole".
    pub fn passes(&self) -> Result<String, String> {
        let here = self.done.saturating_add(self.kept);
        // a restore of nothing passed over nothing (TESTREVIEW27 drill_tests.rs:98)
        if self.total == 0 {
            return Err("the copy listed no object to restore".into());
        }
        let all = self.all_shortfalls();
        let mut why: Vec<String> = ShortfallKind::ALL
            .iter()
            .filter(|k| k.blocks_whole() && **k != ShortfallKind::ObjectsFailed)
            .filter_map(|k| shortfall_line(*k, &all))
            .collect();
        let failed = self.failed_count();
        if failed == 0 && here == self.total && why.is_empty() {
            if let Some(at) = self.rows_of {
                return Ok(format!(
                    "{} of {} objects written back, {} kept as newer; the storage is the one of {}: what was deleted after that is there again",
                    self.done,
                    self.total,
                    self.kept,
                    crate::time::rfc3339(at.get())
                ));
            }
            // Whole, and what whole means: the deletions the copy's snapshot does not record come back. The
            // bound names its base. The snapshot is at most SNAPSHOT_STALE older than the copy's LAST round,
            // which moves only when a round changed something: a copier that could not reach its target for
            // days leaves it days before the loss, and every deletion the server made after it is in no
            // sidecar and no snapshot, so it comes back too (X-DELTA-OFFSITE4-2).
            let round = match self.last_round {
                Some(at) => format!(
                    "the copy's last round at {}",
                    crate::time::rfc3339(at.get())
                ),
                None => "the copy's last round".to_string(),
            };
            return Ok(format!(
                "{} of {} objects written back, {} kept as newer; deletions made since the copy's snapshot come back: up to {} h before {round}, and every deletion the server made after that round",
                self.done,
                self.total,
                self.kept,
                SNAPSHOT_STALE.get() / 3600
            ));
        }
        if failed > 0 || here != self.total {
            why.push(format!(
                "{} of {} objects written back, {} kept as newer, {failed} failed{}",
                self.done,
                self.total,
                self.kept,
                self.first_failed()
                    .map(|f| format!(" (the first: {f})"))
                    .unwrap_or_default()
            ));
        }
        Err(why.join("; "))
    }

    /// Every shortfall of the restore in the one vocabulary: `shortfalls`, and the lines of
    /// `unverified` (deletions unverified) and `passed_over` (snapshots passed over) as entries.
    #[must_use]
    pub fn all_shortfalls(&self) -> Vec<Shortfall> {
        let mut out = self.shortfalls.clone();
        for line in &self.unverified {
            fold_legacy(&mut out, ShortfallKind::DeletionsUnverified, line);
        }
        for line in &self.passed_over {
            fold_legacy(&mut out, ShortfallKind::SnapshotPassedOver, line);
        }
        out
    }

    /// How many objects could not be written: the larger of `failed_total` and the list, and the
    /// objects shortfalls of that kind count.
    #[must_use]
    pub fn failed_count(&self) -> u64 {
        let listed = u64::try_from(self.failed.len()).unwrap_or(u64::MAX);
        let by_group = self
            .shortfalls
            .iter()
            .filter(|s| s.kind == ShortfallKind::ObjectsFailed)
            .fold(0u64, |a, s| a.saturating_add(s.count));
        self.failed_total.max(listed).saturating_add(by_group)
    }

    /// An object that could not be written: counted, and listed while fewer than
    /// [`FAILED_SHOWN`] are (a restore of a million failures is a report of a few kilobytes).
    pub fn note_failed(&mut self, line: impl Into<String>) {
        self.failed_total = self.failed_total.saturating_add(1);
        if self.failed.len() < FAILED_SHOWN {
            self.failed.push(line.into());
        }
    }

    /// The first failed object's line, wherever the report keeps it.
    fn first_failed(&self) -> Option<String> {
        self.failed.first().cloned().or_else(|| {
            self.shortfalls
                .iter()
                .find(|s| s.kind == ShortfallKind::ObjectsFailed)
                .and_then(Shortfall::lead)
        })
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
    pub lag_secs: Option<Secs>,
    /// A version waits for the copier (None: the node cannot say). Exact where the lag is an
    /// age in whole seconds: a version written this second waits with a lag of 0.
    pub waiting: Option<bool>,
    /// The last round's error.
    pub last_error: Option<String>,
    /// Totals since the copy began.
    pub copied_objects: Option<u64>,
    pub copied_bytes: Option<ByteSize>,
    /// The newest Raft snapshot in the copy.
    pub snapshot_index: Option<u64>,
    /// How old that snapshot is, by the node's own clock (a span, not a stamp), counted from the time
    /// the node cut it (from its upload for one that records no cut time): none when the copy has
    /// none, it carries no time, or its time is ahead of the node's clock (X-DELTA-NODE5-12,
    /// X-DELTA-OFFSITE4-3).
    #[serde(default)]
    pub snapshot_age_secs: Option<Secs>,
    /// Whether a restore now would take its deletions from a snapshot too old to call it whole:
    /// older than the stale limit while the node applied entries since, or none for that long
    /// (whatever the node answered the copier's asks). The node's judgement, which the page and the
    /// drill read as well; none before the copier's first round.
    #[serde(default)]
    pub snapshot_stale: Option<bool>,
    /// What the node answered the copier's last ask for a snapshot, while asks fail: its refusal, or
    /// that it accepted the ask and cut nothing (X-DELTA-OFFSITE4-3).
    #[serde(default)]
    pub snapshot_ask_error: Option<String>,
    /// Versions the copier set aside because their bytes did not read here or the target
    /// refuses them; each round tries them. The copy lacks them (REVIEW28 B4-3).
    pub unreadable: Option<u64>,
    /// When the oldest of them was first set aside.
    #[serde(default)]
    pub unreadable_since: Option<UnixSecs>,
    /// The bytes they hold.
    #[serde(default)]
    pub unreadable_bytes: Option<ByteSize>,
    /// How many of them the target refuses (the others do not read here).
    #[serde(default)]
    pub refused: Option<u64>,
    /// Purged versions that still wait to leave the copy: the server's purge log past the
    /// copier's place in it. The copy keeps a purged version for a grace period (14 days) before
    /// it forgets it (REVIEW28 B4-5); a wrong purge is stopped by a hold.
    #[serde(default)]
    pub purges_waiting: Option<u64>,
    /// The copier applies no purge to the copy now: the operator's hold, or this server's clock
    /// sync fails (a clock that runs ahead would age every purge past its grace).
    #[serde(default)]
    pub purge_hold: Option<bool>,
    /// When the copier's last round ended.
    pub updated_at: Option<UnixSecs>,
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
    /// When the audit last read the whole copy back: a rotation of its read-back reached the end
    /// (REVIEW28 B4-1). None until the first one.
    #[serde(default)]
    pub swept_at: Option<UnixSecs>,
}

/// How the audit verified the bytes of a version it read back (REVIEW28 X-AR3-NC4: the audit
/// counted one "read back" whether it had compared BLAKE3 hashes, the MD5 an ETag is, or only the
/// size, so a version no hash vouched for read as verified as any other).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerifyMethod {
    /// Each chunk's bytes matched the BLAKE3 the metadata holds for it (placed chunks; for a
    /// version too big to read whole, the chunks the pass picked).
    Blake3,
    /// The bytes matched the MD5 the version's ETag is (a single-part upload).
    Md5,
    /// The file is as long as the version says and nothing more is known of its bytes: no chunk
    /// hashes, and an ETag that is no MD5 (a multipart upload's). NOT verified.
    SizeOnly,
}

impl VerifyMethod {
    /// Every method, strongest first.
    pub const ALL: [VerifyMethod; 3] = [
        VerifyMethod::Blake3,
        VerifyMethod::Md5,
        VerifyMethod::SizeOnly,
    ];

    /// The name on the wire.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            VerifyMethod::Blake3 => "blake3",
            VerifyMethod::Md5 => "md5",
            VerifyMethod::SizeOnly => "size_only",
        }
    }

    /// Whether a hash of the bytes vouched for them: only a size does not.
    #[must_use]
    pub const fn verifies(self) -> bool {
        !matches!(self, VerifyMethod::SizeOnly)
    }
}

/// One finished audit pass (also the running pass's counts in the copier's state file).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct AuditPass {
    pub started_at: UnixSecs,
    pub done_at: UnixSecs,
    /// Versions whose place in the copy was checked.
    pub checked: u64,
    /// Versions read back whose bytes a hash vouched for ([`VerifyMethod::verifies`]): the sum of
    /// `by_blake3` and `by_md5`. A version compared by its size alone is `size_only`, not here.
    pub read_back: u64,
    /// The bytes read back, by every method.
    pub read_bytes: ByteSize,
    /// Of `read_back`: by the BLAKE3 of their chunks.
    #[serde(default)]
    pub by_blake3: u64,
    /// Of `read_back`: by the MD5 their ETag is.
    #[serde(default)]
    pub by_md5: u64,
    /// Versions read back and compared by their size alone: no hash vouches for their bytes.
    #[serde(default)]
    pub size_only: u64,
    /// Gaps found, and how many of them were written again.
    pub found: u64,
    pub rewritten: u64,
    /// The first gaps (the node lists a bounded number).
    pub gaps: Vec<AuditGap>,
    /// Big versions with no chunk hashes to check slices of their bytes against: listed by name
    /// only, not read back.
    #[serde(default)]
    pub unverified: u64,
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

// ---------------------------------------------------------------------------------------------
// `GET /admin/status`
// ---------------------------------------------------------------------------------------------

/// `GET /admin/status`: what the node is, how its metadata group and stores stand, and what the
/// test hooks set. The heartbeat's `node_status` row is a different, smaller document
/// (`control::NodeStatus`). `Default` is a node that reports nothing, for tests to fill in; a
/// reader never stands it in for a status it did not get.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct NodeAdminStatus {
    pub node_id: u64,
    pub name: String,
    /// The release s3d runs (`dev` in a build without one).
    pub release: String,
    /// A build for local work and tests (the `dev` feature, or no compiled-in control URL):
    /// release-only properties do not hold on it (K9-5: the scripts read a field nothing wrote).
    #[serde(default)]
    pub dev_build: bool,
    /// The node.toml s3d read at start; None where nothing recorded it (K9-3).
    #[serde(default)]
    pub node_toml: Option<String>,
    /// The public half of its strong box key (`keys::Seed::strong_public`): what `azctl secrets
    /// rotate box-keys` writes into the node's row. A node of an older release names none.
    #[serde(default)]
    pub strong_box_pubkey: String,
    /// Whether it serves clients (`/health`), and why not.
    pub ready: bool,
    pub reason: String,
    /// `POST /admin/drain` asked it to stop serving.
    pub draining: bool,
    /// Seconds since s3d started: a restart shows as a smaller number than before.
    pub uptime_secs: Secs,
    /// Its role in its metadata group's Raft.
    pub role: RaftRole,
    pub term: u64,
    pub leader: Option<u64>,
    pub applied_index: Option<u64>,
    pub last_log_index: Option<u64>,
    /// Its slot in its block, and the block's layout.
    pub slot: u32,
    pub layout: Layout,
    /// The nodes of the control snapshot.
    pub peers: Vec<Peer>,
    /// The block store's data disks.
    pub disks: Vec<BlockDisk>,
    /// "S3 over iroh": the endpoint's id and bound addresses (none without the feature).
    pub iroh_id: Option<String>,
    pub iroh_addrs: Vec<String>,
    /// The block store's disks: bytes used and their size.
    pub disk_used: u64,
    pub disk_total: u64,
    /// What meta.db holds; `None` when meta.db could not be read (never a 0).
    pub stored_bytes: Option<ByteSize>,
    pub objects: Option<u64>,
    pub tombstones: Option<i64>,
    pub garbage_bytes: Option<ByteSize>,
    /// Pieces of this slot (`_block`: of the whole block) marked missing; -1 when meta.db could
    /// not count them.
    pub missing_pieces: i64,
    pub missing_pieces_block: i64,
    /// The block store's repair: bytes left and bytes per second.
    pub repair_bytes_left: u64,
    pub repair_rate: u64,
    /// The block store's slot audit.
    pub audit: SlotAudit,
    /// The control snapshot: when it was fetched, whether it is fresh, the last fetch's error.
    pub control_fetched_at: UnixSecs,
    pub control_fresh: bool,
    pub control_error: Option<String>,
    /// S3 requests and errors since start, connections open now.
    pub requests: u64,
    pub errors: u64,
    pub s3_connections: u64,
    /// The test hooks' disk faults as set (`POST /admin/fault`), by disk label.
    pub faults: BTreeMap<String, DiskFault>,
    /// The test hooks with the counters that prove what they did.
    pub fault_state: FaultState,
    /// node.toml's dev clock offset, seconds.
    pub clock_offset: i64,
    /// Which token-master generations the node trusts.
    pub master_trust: MasterTrustStatus,
    /// The cluster map the node holds; None before placed storage.
    pub cluster_map: Option<HeldMap>,
    /// The S3 port's certificates.
    pub tls: TlsStatus,
    /// Where this block's pieces live; None for a node without a block.
    #[serde(default)]
    pub placement: Option<Placement>,
    /// The node's resolver.
    pub dns: DnsStatus,
    /// Placed storage: the map epoch, the shard disks, the metadata files, the off-site copy.
    pub store_v1: StoreV1,
    /// Piece bytes this node's disks took and gave since s3d started.
    pub store_io: StoreIo,
    /// init's node firewall, vSwitch VLAN and clock; None in process mode or before init wrote
    /// its status.
    pub net: Option<NetStatus>,
    /// The admin token's life.
    pub admin_token: AdminTokenLife,
    /// How s3d split the RAM, the object cache's figures, the memory-pressure guard: shown to
    /// the operator as they are. No code reads them; give one a type here before reading it
    /// (the admin documents' gate refuses a field read from a `Value`).
    pub memory: serde_json::Value,
    pub object_cache: serde_json::Value,
    pub memory_pressure: serde_json::Value,
    /// The release floor: the highest version this node ran, and a lower one allowed once.
    pub release_floor: ReleaseFloor,
    /// What the heartbeat's secondary statements are doing: the ones that fail beat after beat
    /// (ARCH28 AR3-7). A node of an older release has none to show.
    #[serde(default)]
    pub heartbeat: HeartbeatStatus,
    /// The ids ([`crate::shape::OVERRIDES`]) of the overrides of production this node runs with: a
    /// `[dev]` knob, a test flag, a variable, a node.toml key the dev stack sets, `intervals-dev` for a
    /// dev build's loop intervals. A production node reports none; a harness prints them first in
    /// every suite, and a result is only as good as the shape it was obtained in (ARCH28 RF29,
    /// REVIEW28 X-AR4-10). A node of an older release has none to show.
    #[serde(default)]
    pub shape: Vec<String>,
    /// How it stands to the log of its metadata group. None: a node of an older release, or one that keeps no notes about entries. AzCtl
    /// takes that as "no answer".
    #[serde(default)]
    pub meta_log: Option<MetaLog>,
    /// Whether it knows what time it is, and what waits because it does not. None: a node of an older release.
    #[serde(default)]
    pub time_check: Option<crate::time_doc::TimeCheck>,
}

/// `GET /admin/status` `heartbeat` (ARCH28 AR3-7, REVIEW28 X-AR3-D18): the node's report to the
/// control database is one statement and seven secondary ones, each a request of its own so that a
/// database without a column keeps the heartbeat whole. A secondary statement that fails used to
/// be one log line per process lifetime and then nothing; the ones that fail now are listed here,
/// and the third failed beat in a row of one raises a `heartbeat_signal` event, once per spell.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct HeartbeatStatus {
    /// The secondary statements whose latest beat failed, with how long they have.
    #[serde(default)]
    pub signals_failing: Vec<SignalFailing>,
}

/// One secondary statement of the heartbeat that is failing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct SignalFailing {
    /// What it writes: `received_at`, `token_until`, `conditions`, `raft_protocol`, `map_epoch`,
    /// `bucket_frozen` or `pg_health`.
    pub name: String,
    /// Beats in a row it has failed.
    pub beats: u32,
    /// What the database made of it, in the failure vocabulary (`rejected`, `denied`, `busy`,
    /// `not_sent`, `no_answer`).
    pub answer: String,
    /// The database lacks a table or a column it names: the schema is behind this release
    /// (`azctl schema apply`).
    #[serde(default)]
    pub schema_gap: bool,
}

/// A node's role in its metadata group's Raft.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RaftRole {
    Leader,
    #[default]
    Follower,
    Candidate,
    Learner,
    Shutdown,
}

impl RaftRole {
    /// Its wire name (`leader`), as `node_status.role` has it too.
    pub fn as_str(self) -> &'static str {
        match self {
            RaftRole::Leader => "leader",
            RaftRole::Follower => "follower",
            RaftRole::Candidate => "candidate",
            RaftRole::Learner => "learner",
            RaftRole::Shutdown => "shutdown",
        }
    }
}

/// A block's erasure code: `k` data pieces, `m` parity pieces.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct Layout {
    pub k: u32,
    pub m: u32,
}

/// A node of the control snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct Peer {
    pub id: i64,
    pub slot: u32,
    pub name: String,
    pub cluster_addr: String,
    pub public_url: String,
    /// Whether it answers this node's requests.
    #[serde(default)]
    pub link: PeerLink,
}

/// Whether a node answers the requests of the node that gives its status.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeerLink {
    /// The node that gives the status: it asks itself nothing.
    ThisNode,
    /// The list of servers has no id for it that is its own, so there are no links to it and none from it.
    NotListed,
    /// Nothing was asked of it yet.
    NotAsked,
    /// It was asked, and has not answered since this node started.
    NeverAnswered,
    /// The last request was answered.
    Answers,
    /// It answered before, and the last request had no answer.
    Doubtful,
    /// It answered before, and several requests in a row had no answer.
    Silent,
    /// It was silent and answers again, not often enough yet to count on it.
    Returning,
    /// The node has not read its list of servers yet. A word that this build does not know is read as this.
    #[default]
    #[serde(other)]
    NotKnown,
}

/// One data disk of the block store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct BlockDisk {
    /// The data directory's name (`azlin-data3`).
    pub label: String,
    pub dir: String,
    /// A write failed: it takes no more pieces.
    pub failed: bool,
    /// Its pieces are being moved off it.
    pub evacuating: bool,
}

/// The block store's slot audit: which pieces of the slot are absent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct SlotAudit {
    /// A newcomer before its first full pass.
    pub newcomer: bool,
    pub first_pass_done: bool,
    pub running: bool,
    /// Passes finished since start.
    pub passes: u64,
    /// The running pass's counts.
    pub checked: u64,
    pub absent: u64,
    /// The last finished pass's counts and when it ended.
    pub last_checked: u64,
    pub last_absent: u64,
    pub last_errors: u64,
    pub last_pass_at: UnixSecs,
}

/// The token-master generations the node trusts (`/admin/status` `master_trust`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct MasterTrustStatus {
    pub mode: TrustMode,
    /// The trusted generations, oldest first.
    pub trusted: Vec<u32>,
    pub newest: Option<u32>,
    pub keys: Vec<TrustedKey>,
    /// Generations it does not trust, and why.
    pub refused: Vec<Refusal>,
    /// How long an older generation stays trusted after a newer one is activated, seconds.
    pub overlap_secs: Secs,
}

impl Default for MasterTrustStatus {
    /// A node that trusts nothing.
    fn default() -> Self {
        MasterTrustStatus {
            mode: TrustMode::Unanchored,
            trusted: Vec::new(),
            newest: None,
            keys: Vec::new(),
            refused: Vec::new(),
            overlap_secs: Secs::new(0),
        }
    }
}

/// One trusted generation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct TrustedKey {
    pub gen: u32,
    pub key_id: String,
    pub activated_at: UnixSecs,
    /// When it stops being trusted (its successor's activation plus the overlap); None while it
    /// is the newest.
    pub retires_at: Option<UnixSecs>,
}

/// The cluster map the node holds (`/admin/status` `cluster_map`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct HeldMap {
    pub cluster: String,
    pub epoch: Option<u64>,
    pub hash: Option<String>,
    /// A verified map is installed: placement uses it.
    pub usable: bool,
    /// node.toml anchors the map keys.
    pub anchored: bool,
    /// Two valid maps with one number were seen, and the root key has not said which one counts: the node takes no later map and deletes
    /// nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispute: Option<crate::placement::sign::Dispute>,
    pub last_poll: MapPoll,
}

/// What the node's last map poll found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct MapPoll {
    /// When the poll ran.
    pub at: UnixSecs,
    /// The epoch taken by this poll, if any.
    pub took: Option<u64>,
    /// The rows refused, and why.
    pub refused: Vec<MapRefusal>,
    /// The poll could not read Turso.
    pub error: Option<String>,
}

/// One certificate the S3 port serves, or why it serves none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct CertStatus {
    pub loaded: bool,
    pub expired: Option<bool>,
    /// The end-entity certificate's `notAfter`, unix seconds.
    pub not_after: Option<i64>,
    pub expires_in_days: Option<Days>,
    /// SHA-256 (hex) of the end-entity certificate.
    pub fingerprint: Option<String>,
    /// The host names it was checked for.
    pub names: Option<Vec<String>>,
    /// Why the last row was refused.
    pub refused: Option<String>,
}

/// `/admin/status` `tls`: the block's certificate (its fields at the top), each custom domain's,
/// the node's own name's, and node.toml's `[tls]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct TlsStatus {
    pub loaded: bool,
    pub expired: Option<bool>,
    pub not_after: Option<i64>,
    pub expires_in_days: Option<Days>,
    pub fingerprint: Option<String>,
    pub names: Option<Vec<String>>,
    pub refused: Option<String>,
    /// Each custom domain's certificate.
    pub domains: BTreeMap<String, CertStatus>,
    /// The certificate of the node's own name.
    pub own: CertStatus,
    /// node.toml `[tls] enabled` and `plain_port`.
    pub enabled: bool,
    pub plain_port: Option<u16>,
}

impl TlsStatus {
    /// The block's certificate as one [`CertStatus`].
    pub fn block(&self) -> CertStatus {
        CertStatus {
            loaded: self.loaded,
            expired: self.expired,
            not_after: self.not_after,
            expires_in_days: self.expires_in_days,
            fingerprint: self.fingerprint.clone(),
            names: self.names.clone(),
            refused: self.refused.clone(),
        }
    }
}

/// `/admin/status` `dns`: the node's resolver.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct DnsStatus {
    /// Names served from a stale answer.
    pub stale_names: Vec<StaleName>,
    /// The operator's own zones (an NXDOMAIN there keeps the stale answer).
    pub own_zones: Vec<String>,
    /// The resolver's tiers, in order.
    pub tiers: Vec<String>,
    pub lookups: u64,
    pub cached: u64,
    pub stale: u64,
    pub failed: u64,
    /// Answers by tier.
    pub answered_by: BTreeMap<String, u64>,
    /// Names in the cache.
    pub names: u64,
    pub last_error: Option<String>,
}

/// A name served stale (`dns.stale_names`, `azctl dns stale`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct StaleName {
    /// The name as the cache keys it.
    pub name: String,
    /// The addresses served for it.
    pub addrs: Vec<IpAddr>,
    /// When a tier last answered it (unix seconds).
    pub answered_at: UnixSecs,
    /// Since when it is served stale.
    pub stale_since: i64,
    /// A tier said the name does not exist.
    pub nxdomain: bool,
    /// The name is in the operator's own zones.
    pub own: bool,
    /// What the tiers said last.
    pub error: String,
}

/// How the node stands to the log of its metadata group.
///
/// An entry that stops a node three times is left alone, and no later one is applied. The operator then has it passed over
/// (`azctl meta skip`) or tried again (`azctl meta retry`). AzCtl reads this document of every node first: an entry that one node has
/// applied is not passed over by the others.
///
/// Example: entry 50 stopped node 2, and the operator signed that it is passed over. Until node 2 comes to it, `skips` names entry 50.
/// Afterwards `state` names it among those passed over, `stuck` is empty and `applied` goes on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct MetaLog {
    /// The last entry that is in its meta.db.
    pub applied: u64,
    /// The entry that it leaves alone.
    pub stuck: Option<LogEntryName>,
    /// The entries that it passes over when it comes to them: the operator's signed word is on its disk.
    pub skips: Vec<LogEntryName>,
    /// What stands about the group in its meta.db. None: it could not be read. AzCtl takes that as "no answer", because an entry that was
    /// passed over would else look like an applied one.
    pub state: Option<GroupState>,
    /// The writes that this node put into the log while it led the group.
    pub writes: LogWrites,
}

/// The part of [`MetaLog`] that a node reads from its meta.db.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct GroupState {
    /// The servers that are sent the log, with and without a vote. AzCtl asks every one of them, also one that the map does not name any more.
    pub servers: Vec<u64>,
    /// The entries that this node has passed over, the newest first.
    pub passed_over: Vec<LogEntryName>,
}

/// One entry of the log of a metadata group. After a restore another entry can stand at the same number, so the hash belongs to its name.
/// It is also the body of `POST /admin/meta/retry`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct LogEntryName {
    pub index: u64,
    /// `azlin_metasafety::EntryHash`: 96 hexadecimal digits.
    pub entry: String,
}

/// How a node puts writes together into entries of the log, since it started.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct LogWrites {
    /// The entries that it wrote.
    pub batches: u64,
    /// The requests in them.
    pub requests: u64,
    /// The most requests that waited at one moment.
    pub max_queued: u32,
    /// The most requests that went out within one second.
    pub peak_per_second: u32,
    /// How many requests waited how long. The first number counts those that did not wait, the second those that waited 1 ms, the third
    /// 2 to 3 ms, the fourth 4 to 7 ms, and so on.
    pub waits: Vec<u64>,
}

/// `POST /admin/meta/skip`: the operator's signed word that one entry is passed over (`azctl meta skip`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct MetaSkipRequest {
    /// The text of `azlin_metasafety::SignedSkip::to_bytes`.
    pub signed: String,
}

/// What a node did with the word of [`MetaSkipRequest`]. `state` names the variant on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub enum MetaSkipAnswer {
    /// It is on the disk, and the node passes the entry over when it comes to it.
    Waits,
    /// The same word was there already.
    WaitedAlready,
    /// The node is past this entry. Whether it applied it or passed it over stands in its [`MetaLog`].
    BehindUs { applied: u64 },
}

/// What a node did with the order to try an entry again. `state` names the variant on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub enum MetaRetryAnswer {
    /// It tries the entry when its Raft core starts the next time, within half a minute.
    TriesAgain,
    /// The operator's word that the entry is passed over is there: the node does not try it.
    SkipWaits,
    /// It does not leave this entry alone.
    NotStuck { applied: u64 },
}

/// `/admin/status` `store_v1`: placed storage.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct StoreV1 {
    /// The newest map epoch the node accepted.
    pub map_epoch: Option<u64>,
    /// The node serves S3 from placed storage (it holds a published map naming its disks).
    pub placed: bool,
    /// The shard disks; None without placed storage.
    pub disks: Option<Vec<ShardDiskStats>>,
    /// Where the metadata group keeps its files.
    pub meta: MetaFiles,
    pub offsite: OffsiteStatus,
    /// The delete queues' last pass here.
    pub gc: GcStatus,
    /// What this node counts up, down or in maintenance: the group's table with this server's
    /// own disks as it sees them now.
    pub liveness: Vec<LivenessEntry>,
}

/// One shard disk of placed storage: what it did and how it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct ShardDiskStats {
    /// The map's id of the disk.
    pub disk: u32,
    /// Its directory's name: what `/admin/fault` takes.
    pub label: String,
    /// A write or sync failed: it takes no more shards.
    pub failed: bool,
    /// The last new volume found no room.
    pub full: bool,
    /// Bytes of puts in its queue or being written right now.
    pub queued_bytes: ByteSize,
    /// The most that ever were at once since start.
    pub queued_peak_bytes: ByteSize,
    /// Shards appended since start.
    pub puts: u64,
    /// Payload bytes appended since start.
    pub written_bytes: ByteSize,
    /// Batches synced since start.
    pub batches: u64,
    /// The index lies on a rotating disk (no SSD) and is kept in RAM; None where that cannot be
    /// told (not Linux).
    pub index_on_hdd: Option<bool>,
    /// Where the index came from when the disk opened.
    pub opened: IndexOpened,
    /// The read side.
    pub read: ReadStats,
    /// Why the disk takes no shards (no valid burn-in marker of this node); None when it may.
    pub burnin: Option<String>,
    /// Live shards on the disk as last counted (each status request, each look of the disk
    /// monitor); None before the first count. A failed disk keeps its last count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shards: Option<u64>,
}

/// Where a disk's index came from when the disk opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndexOpened {
    /// The index was there and intact; it caught up with the volumes if a crash left needles.
    Kept,
    /// The index was lost or broken and came back from its copy on the disk, then caught up.
    FromCopy,
    /// The index was built from the volumes (a new disk, or no usable copy).
    Rebuilt,
}

/// What a disk's reader did since it started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct ReadStats {
    /// Reads answered.
    pub reads: u64,
    /// `pread` calls: fewer than reads when close ones were merged.
    pub preads: u64,
    /// Bytes read from the disk.
    pub bytes: ByteSize,
    /// Reads that joined the one before them.
    pub merged: u64,
    /// Volume files opened with `FADV_RANDOM` taken by the kernel.
    pub advised: u64,
    /// Reads whose bytes failed their check.
    pub corrupt: u64,
    /// `pread`s that failed with an I/O error: the disk's own count, which process mode's disk
    /// monitor reads in place of the kernel's.
    pub io_errors: u64,
    /// The milliseconds the `pread`s took, as the kernel counts the time spent reading in
    /// `/sys/block/<d>/stat`: process mode's disk monitor judges a disk's read times by it.
    pub read_ms: Millis,
    /// `pread`s that took longer than the reader's timeout, answered or failed: the disk
    /// monitor's read timeouts.
    pub timeouts: u64,
    /// Reads waiting right now.
    pub queued: u64,
}

/// Where the metadata group keeps its files on this node.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct MetaFiles {
    /// The directory of the Raft log, the state and the snapshots (on the SSD when there is one).
    pub primary: String,
    /// The directory of the log's synchronous second copy (on a data disk); None without an SSD.
    pub mirror: Option<String>,
    /// The log's copies as the node sees them.
    pub copies: Vec<LogCopy>,
    /// The newest verified snapshot and the one before it.
    pub snapshots: Snapshots,
}

/// One copy of the Raft log.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct LogCopy {
    pub name: String,
    /// Its `raft.db`.
    pub path: String,
    /// It failed and is left out until it is rebuilt.
    pub failed: bool,
    /// Writes it took (its generation); None when it could not be read.
    pub writes: Option<u64>,
    /// Entries it holds; None when they could not be counted.
    pub entries: Option<i64>,
}

/// The newest verified snapshot and the one before it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct Snapshots {
    pub current: Option<SnapshotInfo>,
    pub previous: Option<SnapshotInfo>,
}

/// A verified snapshot: its file in the snapshot directory, the log index it covers, its hash.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct SnapshotInfo {
    pub file: String,
    pub index: Option<u64>,
    /// Hex BLAKE3 of the file when it was made; None for snapshots from before hashes.
    pub blake3: Option<String>,
}

/// The delete queues' pass (garbage collection of shards).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct GcStatus {
    /// Seconds between passes.
    pub every_secs: Secs,
    /// The last pass; None before the first.
    pub last: Option<GcPass>,
}

/// One pass over the delete queues.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct GcPass {
    pub at: UnixSecs,
    /// Chunk ids this pass's page of the queues named (a pass reads a page of them).
    pub queued: u64,
    /// Shards dropped from this server's disks.
    pub dropped: u64,
    /// What went wrong on the way (each tried again next pass).
    pub errors: u64,
}

/// One subject of the liveness overlay and its state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct LivenessEntry {
    pub subject: Subject,
    pub state: Liveness,
}

/// Piece bytes this node's disks took and gave since s3d started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct StoreIo {
    pub written: u64,
    pub read: u64,
}

/// The admin token's life (B01: azctl renews it after a third).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct AdminTokenLife {
    pub set_at: UnixSecs,
    pub expires_at: UnixSecs,
}

/// The release floor (`azctl rollback`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct ReleaseFloor {
    /// The highest ordered version this node ran; None before the first.
    pub highest: Option<String>,
    /// A lower version the operator allowed once; used up when it runs.
    pub allow: Option<String>,
}

// ---------------------------------------------------------------------------------------------
// init's network status (`/run/azlin/health/netx.json`, `/admin/status` `net`)
// ---------------------------------------------------------------------------------------------

/// init's status of the network extras: its node firewall, the vSwitch VLAN and its clock. init
/// writes it ([`NetStatus`] is the file's type), s3d shows it as `/admin/status` `net` and turns
/// its changes into events.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct NetStatus {
    pub firewall: FirewallStatus,
    pub vswitch: VswitchStatus,
    #[serde(default)]
    pub time: TimeStatus,
    /// The upgrade this boot is in; a status from before the field reads as no upgrade.
    #[serde(default)]
    pub upgrade: UpgradeStatus,
    /// What this server was switched on from.
    #[serde(default)]
    pub started_by: StartedBy,
    /// When init wrote it, unix seconds.
    #[serde(default)]
    pub at: Option<UnixSecs>,
}

/// The node firewall's state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FirewallState {
    /// node.toml switches it off.
    #[default]
    Off,
    /// Its rules are applied.
    On,
    /// It should be on, but its rules did not apply.
    Failed,
}

/// The vSwitch VLAN's state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VlanState {
    /// node.toml has no `[vswitch]`.
    #[default]
    Off,
    /// The VLAN interface is up with its address.
    Up,
    /// It should be up, but did not come up.
    Failed,
}

/// init's node firewall.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct FirewallStatus {
    pub state: FirewallState,
    pub enabled: bool,
    pub applied: bool,
    pub error: Option<String>,
    /// The block's peers it lets in on the cluster port.
    pub peers: u64,
    /// Ports open to anyone.
    pub tcp_any: Vec<u16>,
    pub udp_any: Vec<u16>,
    /// Who may reach the admin port (`address/prefix`); empty: anyone.
    pub admin_from: Vec<String>,
    pub warnings: Vec<String>,
    /// Only the minimal table is in the kernel (the full ruleset was refused): the node is `failed`
    /// and filtered all the same, the iroh port closed. s3d's events say which of the two it is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub minimal: bool,
    /// Since when it is `failed` (unix seconds), as init counts it: init outlives s3d, so a
    /// restarted s3d does not start the `firewall` alert's 10 minutes over (K4-10). Written in
    /// init's status file only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_since: Option<i64>,
}

/// init's vSwitch VLAN. Off: only `state`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct VswitchStatus {
    pub state: VlanState,
    #[serde(default)]
    pub iface: Option<String>,
    #[serde(default)]
    pub uplink: Option<String>,
    #[serde(default)]
    pub vlan_id: Option<u16>,
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub mtu: Option<u16>,
    #[serde(default)]
    pub error: Option<String>,
}

/// init's word on the upgrade this boot is in (X-DELTA-NODE2-4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct UpgradeStatus {
    /// This boot runs a release that came by kexec and is not promoted yet: the cold-boot default is
    /// still the release before it, and init reboots into that one when this one fails (a crash loop,
    /// hung starts, its deadline). s3d does not tell its Raft group it speaks a protocol the release
    /// before it cannot read while this is set.
    #[serde(default)]
    pub pending: bool,
}

/// What a server was switched on from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StartedBy {
    /// Its own disk.
    #[default]
    Disk,
    /// The ISO that set it up, which then started the release on the disk: the ISO is still in the drive,
    /// and somebody has to take it out.
    Iso,
}

/// init's clock.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct TimeStatus {
    /// Since when init's SNTP sync fails; None while it works.
    #[serde(default)]
    pub sync_failed_since: Option<i64>,
}

// ---------------------------------------------------------------------------------------------
// `GET /admin/disks`, `GET /admin/disks/life`, `GET /admin/events`
// ---------------------------------------------------------------------------------------------

/// `GET /admin/disks`: the block store's data disks with their usage, and its evacuations and
/// rebalances.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct DisksDoc {
    pub disks: Vec<DiskUsage>,
    /// Evacuations running or ended since start.
    pub evacuations: Vec<DiskMove>,
    /// Labels of the disks evacuated since start.
    pub evacuated: Vec<String>,
    pub rebalancing: bool,
    pub last_rebalance: Option<DiskMove>,
}

/// One data disk of the block store with its usage.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct DiskUsage {
    pub label: String,
    pub dir: String,
    pub failed: bool,
    pub evacuating: bool,
    pub used: u64,
    pub total: u64,
}

/// How an evacuation or a rebalance is going.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct DiskMove {
    /// The disk's label, or `*` for a rebalance.
    pub label: String,
    /// Pieces moved and recorded so far.
    pub moved: u64,
    /// Bytes moved so far.
    pub bytes: ByteSize,
    /// A second evacuation of a disk is refused while one runs.
    pub state: MoveState,
    /// Why it failed.
    pub error: Option<String>,
    /// Unix seconds when it started.
    pub started_at: UnixSecs,
}

/// Where an evacuation or a rebalance is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MoveState {
    #[default]
    Running,
    Done,
    Error,
}

/// `GET /admin/disks/life`: the disk monitor's rows and every burn-in since start.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct DiskLifeDoc {
    pub disks: Vec<DiskRow>,
    pub burnins: Vec<BurnInView>,
}

/// A burn-in as `/admin/disks/life` shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct BurnInView {
    pub run_id: String,
    pub label: String,
    pub tag: String,
    pub phase: Phase,
    pub phase_permille: u32,
    /// How far the whole run is.
    pub permille: u32,
    pub started_at: UnixSecs,
    pub updated_at: UnixSecs,
    /// Seconds left at the run's pace; None before any progress and after the end.
    pub eta_secs: Option<Secs>,
    pub target: u64,
    pub written: u64,
    pub verified: u64,
    pub mismatches: u64,
    pub read_errors: u64,
    pub write_errors: u64,
    pub slow_reads: u64,
    pub max_read_ms: Millis,
    pub write_mbps: Option<u32>,
    pub read_mbps: Option<u32>,
    pub short_test: Option<TestOutcome>,
    pub long_test: Option<TestOutcome>,
    /// How it ended; None while it runs.
    pub result: Option<BurnInResult>,
    /// Why it failed or was aborted.
    pub reason: String,
}

/// One entry of `GET /admin/events` (the node's events not shipped yet, scrubbed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct NodeEventDoc {
    pub at: UnixSecs,
    pub level: String,
    pub kind: String,
    pub message: String,
}

// ---------------------------------------------------------------------------------------------
// The test hooks: `POST /admin/fault` and `/admin/status` `faults`, `fault_state`
// ---------------------------------------------------------------------------------------------

/// `POST /admin/fault` (test hooks only): every field is optional, a request names what it
/// sets. A field the request does not know is refused (400), so a misspelled fault is an error,
/// never a no-op (ARCH27 K13); a disk the node does not have is refused (404).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FaultRequest {
    /// Every fault, crash point, tracking and power cut off; the clock and the control age
    /// back to node.toml's.
    pub clear: bool,
    /// The control snapshot is this much older than it is.
    pub control_age_secs: Option<Secs>,
    /// The cluster port drops every peer's requests.
    pub blackhole_peers: Option<bool>,
    /// One disk's faults: `disk` + `fault`.
    pub disk: Option<String>,
    pub fault: Option<DiskFault>,
    /// Several disks' faults, by label.
    pub disks: BTreeMap<String, DiskFault>,
    /// Arms a crash point on the write path.
    pub crash_at: Option<CrashArm>,
    /// Tracks the files written since their last sync (for a power cut).
    pub track_unsynced: Option<bool>,
    /// The hourly SMART report and the disk monitor read the disks now.
    pub smart_report_now: bool,
    /// Corrupts the parity of the next N chunks the S3 front codes.
    pub corrupt_parity: Option<u64>,
    /// Sets the node's clock offset, seconds.
    pub clock_offset: Option<i64>,
    /// Every write is refused.
    pub refuse_writes: Option<bool>,
    /// Marks a data disk failed (the label).
    pub mark_disk_failed: Option<String>,
    /// The power goes right after the next write, before its sync.
    pub power_cut_at_write: Option<PowerCut>,
    /// The power goes now: no answer.
    pub power_cut: Option<PowerCut>,
}

/// The faults of one disk, as `/admin/fault` takes them and `/admin/status` shows them. Every
/// field is off by default, so a request names only what it wants.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DiskFault {
    /// Every write fails.
    pub fail_writes: bool,
    /// Every read fails.
    pub fail_reads: bool,
    /// Every write fails with "no space left on device".
    pub enospc: bool,
    /// Each needle read and each write batch waits this long first (a fixed latency; `latency`
    /// adds a distribution on top).
    pub slow_io_ms: Option<Millis>,
    /// Flip one bit in the next N reads from this disk.
    pub bitflip_reads: u64,
    /// Pulled while running: every read and write fails with `NotFound`. Also set when the disk
    /// vanishes mid-write.
    pub removed: bool,
    /// Reads that touch bad byte ranges, or a share of all reads, fail with EIO.
    pub read_eio: Option<EioRule>,
    /// The same for writes: nothing of a failed write lands.
    pub write_eio: Option<EioRule>,
    /// The wait before each I/O, drawn from a distribution.
    pub latency: Option<Latency>,
    /// The disk gets slower with every I/O and then dies: every I/O fails with EIO from then on.
    pub slow_then_dead: Option<SlowThenDead>,
    /// fdatasync answers success without syncing. Everything written since the last real sync
    /// is lost at the next power cut.
    pub lying_fsync: bool,
    /// One write lands only in part.
    pub torn_write: Option<TornWrite>,
    /// Writes land at another offset than asked, and the disk says they worked.
    pub misdirected: Option<Misdirect>,
    /// Flip one bit in the next N writes on their way to the platter: the bytes on disk differ
    /// from the ones the checksum was computed over.
    pub bitflip_writes: u64,
    /// The disk fills after this many more bytes: every write past it fails with ENOSPC.
    pub enospc_after_bytes: Option<ByteSize>,
    /// The disk vanishes (ENODEV) in the middle of the write after this many: half of that write
    /// lands, then every I/O fails as with `removed`.
    pub vanish_after_writes: Option<u64>,
    /// Seeds the generator behind the rate-based faults: the same seed and the same I/Os give
    /// the same faults.
    pub seed: u64,
    /// Every read and every write fails with EMFILE: the process has no file descriptor left.
    /// The server's shortage, never the disk's (R05, IoClass::Shortage): no disk may fail for it.
    pub fd_shortage: bool,
    /// Every `fdatasync` of the disk fails with this error while the writes before it landed: a
    /// full file system at the group commit's flush, or a disk that fails the flush (X-DELTA-EDGE
    /// T29). Writes, reads and the rest of the disk are as they were.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fsync_error: Option<DiskError>,
    /// The creation of a new volume fails: the rollover meeting a full file system, with the
    /// half-made file the production code has to take away (X-DELTA-EDGE T30).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub create_error: Option<CreateFault>,
}

/// The error a [`DiskFault`]'s `fsync_error` or `create_error` answers with: what a full disk and
/// a failing disk give, in the words of the errno.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiskError {
    /// ENOSPC, "no space left on device": the disk is full, not failed.
    #[default]
    Enospc,
    /// EIO: the disk's own I/O error, which fails the disk.
    Eio,
}

/// The creation of a volume fails with `error` once `after_creates` creations went through: the
/// first volume of a disk is made, the rollover into the next is refused.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CreateFault {
    /// Creations to let through before the first failure (0: every creation fails).
    pub after_creates: u64,
    /// What the failing creations answer.
    pub error: DiskError,
}

/// Which I/Os of a disk fail with EIO: those touching a range, plus a random share.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EioRule {
    /// Byte ranges `[start, end)` of a volume file that fail, like bad sectors. They stay bad
    /// while the fault is set.
    pub ranges: Vec<(u64, u64)>,
    /// Only the volume file with this name (`v00000001.dat`); None: every file of the disk.
    pub volume: Option<String>,
    /// Besides the ranges, this many I/Os per million fail at random.
    pub per_million: u32,
}

/// The wait before each I/O: `base_ms`, plus up to `jitter_ms` uniformly, plus `spike_ms` for
/// `spike_per_million` of the I/Os (the long tail a disk with weak areas shows).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Latency {
    pub base_ms: Millis,
    pub jitter_ms: Millis,
    pub spike_per_million: u32,
    pub spike_ms: Millis,
}

/// A gradual failure: the n-th I/O waits `start_ms + step_ms * (n / every)`; after `dead_after`
/// I/Os the disk is dead.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SlowThenDead {
    pub start_ms: Millis,
    pub step_ms: Millis,
    pub every: u64,
    pub dead_after: u64,
}

/// The write after `after_writes` writes lands only in part: `keep_bytes` of it (a random prefix
/// when None) and then the write fails with EIO, or the node crashes right there (`crash`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TornWrite {
    pub after_writes: u64,
    pub keep_bytes: Option<ByteSize>,
    pub crash: bool,
}

/// Every `every`-th write lands `shift_bytes` after (or with `backward`, before) where it was asked
/// to go.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Misdirect {
    pub every: u64,
    pub shift_bytes: ByteSize,
    /// The write lands `shift_bytes` before the asked offset instead of after it.
    pub backward: bool,
}

/// An armed crash point: the node dies the `after + 1`-th time the write path reaches `point`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CrashArm {
    /// One of the node's crash points (`before_append`, ..., `after_commit`).
    pub point: String,
    /// Passes to let through before the crash.
    pub after: u64,
}

/// How a power cut cuts.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PowerCut {
    /// Keep a random sector-aligned part of each unsynced tail, with its last sector scrambled,
    /// instead of cutting at the last real sync.
    pub torn_tail: bool,
    /// Seeds the torn tails.
    pub seed: u64,
}

/// `/admin/status` `fault_state`: the test hooks with the counters that prove what they did. A
/// scenario that injects a fault waits for its counter to move before it judges the outcome
/// (ARCH27 RF11: a fault proves it fired).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct FaultState {
    /// Each disk with a fault, by label.
    pub disks: BTreeMap<String, DiskFaultState>,
    pub crash_at: Option<CrashArm>,
    pub track_unsynced: bool,
    pub unsynced_files: u64,
    pub refuse_writes: bool,
    /// Chunks whose parity the S3 front still corrupts.
    pub corrupt_parity: u64,
    pub abort_on_crash: bool,
    /// Cluster calls the `blackhole_peers` fault refused since the node started: the partition's
    /// proof that it cut something.
    #[serde(default)]
    pub blackholed_calls: u64,
}

/// One disk's fault and its counters since it was set.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct DiskFaultState {
    /// The fault as it stands now: the counts in it go down as faults are used up.
    pub fault: DiskFault,
    /// Writes through the fault layer since it was set.
    pub writes: u64,
    /// I/Os whose delay was asked for.
    pub ios: u64,
    /// Bytes written.
    pub bytes: ByteSize,
    /// The disk died (`slow_then_dead` ran out).
    pub dead: bool,
    /// Reads and writes the fault failed.
    pub failed_reads: u64,
    pub failed_writes: u64,
    /// I/Os the fault changed (failed, delayed, flipped, torn, misdirected, vanished, a sync it
    /// lied about): a scenario's proof that its fault fired. A write let through unchanged is
    /// no hit, so a fault on a disk nobody touched proves nothing.
    #[serde(default)]
    pub hits: u64,
    /// The hits, by what the fault did (ARCH28 RF15 step 4): a scenario proves the KIND of fault it
    /// set by the matching counter. `hits` alone let the base delay of a latency fault stand for
    /// its spikes. I/Os that waited (a base delay, jitter, a spike or a `slow_then_dead` step).
    #[serde(default)]
    pub delays: u64,
    /// The waits that carried a latency spike (`spike_per_million` fell and `spike_ms` is not 0).
    #[serde(default)]
    pub spikes: u64,
    /// I/Os answered with an error: a refused read, write or sync, a torn write, a vanished disk.
    #[serde(default)]
    pub errors: u64,
    /// Bits flipped in a read or in a write.
    #[serde(default)]
    pub flips: u64,
}

impl DiskFaultState {
    /// I/Os the fault touched in any way: what a scenario's proof that the fault fired counts.
    pub fn touched(&self) -> u64 {
        self.writes
            .saturating_add(self.ios)
            .saturating_add(self.failed_reads)
            .saturating_add(self.failed_writes)
    }
}

// ---------------------------------------------------------------------------------------------
// Answers of `POST /admin/...`
// ---------------------------------------------------------------------------------------------

/// `POST /admin/remote-reconcile`: the chunk objects of the remote store the pass looked at and
/// the orphans it deleted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct RemoteReconcile {
    pub seen: u64,
    pub deleted: u64,
}

/// `POST /admin/compact`'s body: in a build with the test hooks, how many seconds of raw events
/// stay raw (`0`: all of them fold now); ignored elsewhere.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactRequest {
    #[serde(default)]
    pub raw_secs: Option<Secs>,
}

/// `POST /admin/compact`: what one compaction pass did (the daily loop logs it too).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct CompactionOutcome {
    /// Raw events folded into `event_rollups`.
    pub events_folded: u64,
    /// Raw events written to an archive in the ops bucket.
    pub events_archived: u64,
    /// The archive object keys written.
    pub archives: Vec<String>,
    /// Hourly `block_stats` rollup rows written.
    pub stats_hourly: u64,
    /// Daily `block_stats` rollup rows written.
    pub stats_daily: u64,
    /// Daily `disk_health` rows written.
    pub disks_daily: u64,
    /// Raw rows deleted after they were folded.
    pub deleted_rows: u64,
    /// What could not be done, with the reason: a day whose archive failed, an old archive that
    /// would not delete.
    pub skipped: Vec<String>,
}

/// The JSON body of a refused `/admin/pg/` or `/admin/offsite/` request (other admin paths
/// refuse in plain text).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct AdminRefusal {
    pub error: String,
}

/// `POST /admin/pg/repair` and `/admin/pg/scrub`: the request was taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct OkAnswer {
    pub ok: bool,
}

/// `POST /admin/pg/disk`'s body: one page of the live shards a disk holds. The page starts at
/// group `after_pg` (the last answer's `next_pg`), and with `after_chunk` and `after_pos` (its
/// `next_chunk` and `next_pos`: the page ended inside the group) after that shard of it.
/// One type for both sides (azctl sends it, the node reads it): the cursor's field names were a
/// literal in each (REVIEW28 B6-9).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PgDiskRequest {
    pub disk: u32,
    /// Shards in the page; 200 when absent, at most 2000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_pg: Option<u32>,
    /// The chunk id (32 hex digits) of the shard the page resumes after.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_chunk: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_pos: Option<u8>,
}

/// `POST /admin/pg/disk`: the live shards a disk holds, a page at a time over its non-empty
/// groups, with the totals from the disk's digests.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct PgDiskList {
    pub disk: u32,
    /// The map epoch the node answered under.
    pub epoch: u64,
    /// Live shards on the disk, and the groups that hold any.
    pub total_shards: u64,
    pub groups: u64,
    /// Entries in this page; more follow from `next_pg`.
    pub shown: u64,
    pub more: bool,
    /// Where the next page starts: this group, after the shard `next_chunk` / `next_pos` names
    /// when it has them (a group with more shards on the disk than a page), else at its first.
    pub next_pg: Option<u32>,
    /// The chunk id (hex) of the last shown shard of `next_pg` when the page ended inside it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_chunk: Option<String>,
    /// Its position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_pos: Option<u8>,
    pub entries: Vec<PgDiskEntry>,
    /// Groups that could not be listed.
    pub errors: Vec<String>,
}

/// One shard of [`PgDiskList`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct PgDiskEntry {
    pub pg: u32,
    /// The chunk id, hex.
    pub chunk: String,
    /// Which shard of the chunk.
    pub pos: u8,
    pub len: u32,
    /// The epoch it was placed under.
    pub epoch: u64,
    /// The bucket id its chunk belongs to.
    pub bucket: u64,
}

/// `POST /admin/pg/object`: an object's newest version and its chunks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct PgObjectDoc {
    pub bucket: String,
    pub key: String,
    pub version: u64,
    pub size: ByteSize,
    pub created_at: UnixSecs,
    pub deleted_at: Option<UnixSecs>,
    pub chunks: Vec<PgObjectChunk>,
}

/// One chunk of [`PgObjectDoc`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct PgObjectChunk {
    /// The chunk id, hex.
    pub chunk: String,
    pub pg: u32,
    pub len: u32,
    pub epoch: u64,
    /// Placed storage holds it (not the block store).
    pub placed: bool,
}

/// `POST /admin/pg/index`: a disk's index in short.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct PgIndexDoc {
    pub disk: u32,
    pub rows: u64,
    /// BLAKE3 (hex) of the index's canonical dump.
    pub blake3: String,
}

/// `POST /admin/control-token`: the node uses the token the operator signed, until `until`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct ControlTokenAnswer {
    pub in_use: bool,
    pub until: Option<i64>,
}

/// `POST /admin/disks/rescan`: what a rescan found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct DiskRescan {
    /// Data disks that appeared since start, by label.
    pub added: Vec<String>,
    /// Failed shard disks that answer again and were taken back, by map id.
    pub returned: Vec<u32>,
    /// Failed shard disks that were not taken back, with why (still away, another disk, still
    /// opening: the index of a full disk takes a while to rebuild).
    pub not_back: Vec<(u32, String)>,
}

/// `POST /admin/offsite/locate`: whether the copy holds an object's newest version (one byte of
/// its file is asked for, in this server's group directory). `present` is None when this node
/// has no `[offsite]` url or the target did not answer; `detail` says which.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct OffsiteLocate {
    /// The copy's base URL; None without an `[offsite]` url.
    pub target: Option<String>,
    pub version: u64,
    /// The object's file under the target's base URL.
    pub path: Option<String>,
    pub present: Option<bool>,
    pub detail: String,
}

/// `POST /admin/disks/burnin`: the burn-in started, or (a blank disk, `format`) init formats the
/// disk as the next data disk first and the burn-in starts once it is mounted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum BurnInAnswer {
    Started {
        run_id: String,
        label: String,
        tag: String,
        /// The bay the disk sits in (empty when not known).
        slot: String,
    },
    Formatting {
        /// The kernel's name of the blank disk.
        formatting: String,
        label: String,
        tag: String,
    },
}

impl BurnInAnswer {
    /// The data label the disk has, or will have once formatted.
    pub fn label(&self) -> &str {
        match self {
            BurnInAnswer::Started { label, .. } | BurnInAnswer::Formatting { label, .. } => label,
        }
    }

    /// The disk's tag.
    pub fn tag(&self) -> &str {
        match self {
            BurnInAnswer::Started { tag, .. } | BurnInAnswer::Formatting { tag, .. } => tag,
        }
    }
}

/// `POST /admin/disks/burnin-abort`: the burn-in of this disk stops.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct BurnInAborting {
    pub aborting: String,
}

// ---------------------------------------------------------------------------------------------
// the bodies of the POST routes (RF27, class K22)
// ---------------------------------------------------------------------------------------------
//
// Eight routes of the node's admin API parsed `serde_json::Value` by hand and read a body that did
// not parse as the defaults: `{"bucket": 5}` was the bucket "" and `{"vswitch": ...}` without its
// key REMOVED the vSwitch (REVIEW28 B2-11). A body here is a type: what it does not have is a
// 400, a field that is not there is an error and never a default, and only [`Patch`] says
// "leave it as it is". azctl sends these types too, so a field one side renames does not compile
// on the other. A newer azctl's extra key is passed over by a shipped node (the `strict-docs`
// feature and the tests refuse it, as for the documents above).

/// A change to one setting of a request: leave it, set it, or clear it. ABSENCE NEVER MEANS CLEAR:
/// a body that does not name the field leaves it alone, and only an explicit `null` clears it.
/// Read a field of this type with `#[serde(default)]`, written with `skip_serializing_if =
/// "Patch::is_unchanged"`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Patch<T> {
    /// The key is not in the body.
    #[default]
    Unchanged,
    /// The key has a value.
    Set(T),
    /// The key is `null`.
    Clear,
}

impl<T> Patch<T> {
    /// Whether the body does not name the field.
    pub fn is_unchanged(&self) -> bool {
        matches!(self, Patch::Unchanged)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Patch<T> {
    /// Only called for a key that is in the body (an absent one takes `Default`): `null` clears.
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match Option::<T>::deserialize(d)? {
            Some(v) => Patch::Set(v),
            None => Patch::Clear,
        })
    }
}

impl<T: Serialize> Serialize for Patch<T> {
    /// `Unchanged` is never written (`skip_serializing_if`): writing it as `null` would turn "leave
    /// it" into "clear it", so a field without the skip fails here.
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Patch::Unchanged => Err(serde::ser::Error::custom(
                "a Patch::Unchanged field needs skip_serializing_if = \"Patch::is_unchanged\"",
            )),
            Patch::Set(v) => v.serialize(s),
            Patch::Clear => s.serialize_none(),
        }
    }
}

/// A POST body of the admin API as its typed request: a JSON OBJECT, read as `T`. serde reads a
/// struct from an array as well, field by field in order, so the object-shaped types of this module
/// took `[null]` for `{"vswitch": null}` (which removed the vSwitch: the explicit-null rule of
/// [`Patch`] held for the object form only), `[true]` for `{"enabled": true}` and `["d-x", true]` for
/// a bucket and `early` (X-DELTA-NODE-DATA-17). A body whose first byte, after JSON's whitespace, is
/// not `{` is refused with the words "the body must be a JSON object"; a body that is an object is
/// `serde_json::from_slice`'s. Every route that reads a typed body reads it through this (the
/// boundary gate, `boundary_every_body_is_read_as_an_object`, fails on a bare `from_slice(body)`).
pub fn parse_object<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, serde_json::Error> {
    let first = body
        .iter()
        .find(|b| !matches!(b, b' ' | b'\t' | b'\n' | b'\r'));
    if first != Some(&b'{') {
        return Err(<serde_json::Error as serde::de::Error>::custom(
            "the body must be a JSON object",
        ));
    }
    serde_json::from_slice(body)
}

macro_rules! routes {
    ($($(#[$doc:meta])* $variant:ident = $method:literal $path:literal;)*) => {
        /// A route of the node's admin API (ARCH28 RF27 step 4, REVIEW28 X-AR4-6): the one table of
        /// what the admin port answers, with its method and path. The router (`s3d::status::route`,
        /// and the placement groups' `pg::admin::handle`) answers exactly these, and a path written
        /// anywhere else in the code names one of them (`boundary_tests`): a typo in a route used to
        /// be a 404 found by a run.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Route {
            $($(#[$doc])* $variant,)*
        }

        impl Route {
            /// Every route, in the order of the table.
            pub const ALL: &'static [Route] = &[$(Route::$variant,)*];

            /// The HTTP method.
            #[must_use]
            pub const fn method(self) -> &'static str {
                match self {
                    $(Route::$variant => $method,)*
                }
            }

            /// The path, as the request line carries it.
            #[must_use]
            pub const fn path(self) -> &'static str {
                match self {
                    $(Route::$variant => $path,)*
                }
            }
        }
    };
}

routes! {
    /// `GET /admin/status`: [`NodeAdminStatus`].
    Status = "GET" "/admin/status";
    /// `GET /admin/logs`: the node's log ring.
    Logs = "GET" "/admin/logs";
    /// `POST /admin/admin-token`: a rotation, or a renewal the token master signed ([`AdminTokenRequest`], [`RenewRequest`]).
    AdminToken = "POST" "/admin/admin-token";
    /// `POST /admin/firewall`: node.toml's `[firewall]` ([`FirewallRequest`]).
    Firewall = "POST" "/admin/firewall";
    /// `POST /admin/vswitch`: node.toml's `[vswitch]` ([`VswitchRequest`]).
    Vswitch = "POST" "/admin/vswitch";
    /// `POST /admin/master-keys`: the token-master anchors ([`MasterKeysRequest`]).
    MasterKeys = "POST" "/admin/master-keys";
    /// `POST /admin/control-token`: a Turso token the operator signed.
    ControlToken = "POST" "/admin/control-token";
    /// `POST /admin/allow-downgrade`: one version below the release floor ([`AllowDowngradeRequest`]).
    AllowDowngrade = "POST" "/admin/allow-downgrade";
    /// `POST /admin/drain`.
    Drain = "POST" "/admin/drain";
    /// `POST /admin/undrain`.
    Undrain = "POST" "/admin/undrain";
    /// `GET /admin/disks`.
    Disks = "GET" "/admin/disks";
    /// `POST /admin/disks/evacuate` ([`EvacuateRequest`]).
    DisksEvacuate = "POST" "/admin/disks/evacuate";
    /// `POST /admin/disks/rebalance`.
    DisksRebalance = "POST" "/admin/disks/rebalance";
    /// `GET /admin/disks/life`.
    DisksLife = "GET" "/admin/disks/life";
    /// `POST /admin/disks/burnin`.
    DisksBurnin = "POST" "/admin/disks/burnin";
    /// `POST /admin/disks/burnin-abort`.
    DisksBurninAbort = "POST" "/admin/disks/burnin-abort";
    /// `POST /admin/disks/rescan`.
    DisksRescan = "POST" "/admin/disks/rescan";
    /// `POST /admin/gc-now`.
    GcNow = "POST" "/admin/gc-now";
    /// `POST /admin/retention`.
    Retention = "POST" "/admin/retention";
    /// `POST /admin/purge-moved` ([`PurgeMovedRequest`]).
    PurgeMoved = "POST" "/admin/purge-moved";
    /// `POST /admin/purge-archived` ([`PurgeArchivedRequest`]).
    PurgeArchived = "POST" "/admin/purge-archived";
    /// `POST /admin/repair-now`.
    RepairNow = "POST" "/admin/repair-now";
    /// `POST /admin/audit`.
    Audit = "POST" "/admin/audit";
    /// `POST /admin/compact` ([`CompactRequest`]).
    Compact = "POST" "/admin/compact";
    /// `POST /admin/remote-reconcile`.
    RemoteReconcile = "POST" "/admin/remote-reconcile";
    /// `POST /admin/cold-export` ([`ColdExportRequest`]).
    ColdExport = "POST" "/admin/cold-export";
    /// `GET /admin/offsite`.
    Offsite = "GET" "/admin/offsite";
    /// `POST /admin/offsite/repair` ([`KeyRequest`]).
    OffsiteRepair = "POST" "/admin/offsite/repair";
    /// `POST /admin/offsite/locate` ([`KeyRequest`]).
    OffsiteLocate = "POST" "/admin/offsite/locate";
    /// `POST /admin/offsite/restore`.
    OffsiteRestore = "POST" "/admin/offsite/restore";
    /// `POST /admin/offsite/begin`: this empty server becomes the first one of a storage that comes back from its copy ([`RestoreBeginRequest`],
    /// [`RestoreBeginAnswer`]).
    OffsiteBegin = "POST" "/admin/offsite/begin";
    /// `POST /admin/snapshot`.
    Snapshot = "POST" "/admin/snapshot";
    /// `POST /admin/meta/skip`: the operator signed that one entry of the metadata group is passed over ([`MetaSkipRequest`], [`MetaSkipAnswer`]).
    MetaSkip = "POST" "/admin/meta/skip";
    /// `POST /admin/meta/retry`: the node tries the entry again that it leaves alone ([`LogEntryName`], [`MetaRetryAnswer`]).
    MetaRetry = "POST" "/admin/meta/retry";
    /// `POST /admin/fault`: the test hooks ([`FaultRequest`]); a node without them answers 404.
    Fault = "POST" "/admin/fault";
    /// `GET /admin/events`: the pending events, read and not taken.
    Events = "GET" "/admin/events";
    /// `POST /admin/image`: an image pushed whole (`azctl image push`): a JSON line ([`ImagePushHead`]), then the kernel.
    Image = "POST" "/admin/image";
    /// `GET /admin/pg/status`.
    PgStatus = "GET" "/admin/pg/status";
    /// `POST /admin/pg/check`.
    PgCheck = "POST" "/admin/pg/check";
    /// `POST /admin/pg/locate`.
    PgLocate = "POST" "/admin/pg/locate";
    /// `POST /admin/pg/disk`.
    PgDisk = "POST" "/admin/pg/disk";
    /// `POST /admin/pg/object`.
    PgObject = "POST" "/admin/pg/object";
    /// `POST /admin/pg/repair`.
    PgRepair = "POST" "/admin/pg/repair";
    /// `POST /admin/pg/scrub`.
    PgScrub = "POST" "/admin/pg/scrub";
    /// `POST /admin/pg/compact`.
    PgCompact = "POST" "/admin/pg/compact";
    /// `POST /admin/pg/index`.
    PgIndex = "POST" "/admin/pg/index";
}

impl Route {
    /// The prefix of every admin path: the router sends anything else to `/health` or a 404.
    pub const PREFIX: &'static str = "/admin/";
    /// The prefix of the placement groups' routes (answered by `pg::admin::handle`).
    pub const PG_PREFIX: &'static str = "/admin/pg/";

    /// The route a request names; none for a method and path no route has.
    #[must_use]
    pub fn parse(method: &str, path: &str) -> Option<Route> {
        Route::ALL
            .iter()
            .copied()
            .find(|r| r.method() == method && r.path() == path)
    }
}

/// `POST /admin/offsite/begin`: all servers of the storage are gone, and this empty one begins with a snapshot of the copy. The operator has read
/// the same snapshot on his computer. He signed what it holds, and names here everything that he has read: a server that finds something else
/// changes nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct RestoreBeginRequest {
    /// The directory of the group whose snapshot it is, as the copy names it. It ends in `/`.
    pub group: String,
    /// The number of the snapshot: the last entry of the log that is in it.
    pub snapshot: u64,
    /// The BLAKE3 of the opened snapshot, in hex.
    pub blake3: String,
    /// The BLAKE3 of the list of erased accounts and removed devices that lies beside the copies, in hex.
    pub journal: String,
    /// The record of the restore with the signatures of the operator (`azlin_wire::verbs::SignedRestore`), in hex.
    pub record: String,
}

/// What the server has prepared. It starts again after this answer and begins with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct RestoreBeginAnswer {
    /// The number of the restore.
    pub number: u64,
    pub accounts: u64,
    pub spaces: u64,
    /// The spaces that the signed table does not cover. The operator saw them before he signed.
    pub left_out: u64,
    /// The erased accounts, and the devices and people who stay out although the snapshot is older.
    pub stay_out: u64,
}

/// `POST /admin/vswitch`: `{"vswitch": {..}}` sets node.toml's `[vswitch]`, `{"vswitch": null}`
/// removes it. A body that names no `vswitch` is [`Patch::Unchanged`], and the route answers 400
/// (it used to remove the section: B2-11).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct VswitchRequest {
    #[serde(default, skip_serializing_if = "Patch::is_unchanged")]
    pub vswitch: Patch<crate::node_toml::Vswitch>,
}

/// `POST /admin/firewall`: node.toml's `[firewall]` changed. `enabled` is needed (a firewall is
/// neither on nor off by omission); `admin_from` replaces the ranges the admin port is open to
/// (absent or `null` keeps the node's own; read as [`crate::netops::AdminFrom`] for the node's
/// build); `lock_out` says the operator means a list that holds no range with the address of the
/// request (`azctl firewall set --lock-out`; the GUI never sends it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct FirewallRequest {
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin_from: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lock_out: bool,
}

/// `POST /admin/purge-moved`: the old copy of a moved bucket is purged through Raft by the
/// block's leader; `early` purges before the move's grace has passed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct PurgeMovedRequest {
    pub bucket: String,
    #[serde(default)]
    pub early: bool,
}

/// `POST /admin/purge-archived`: the live copy of a locked bucket whose files were exported to
/// offline storage and read back there is purged by the block's leader.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct PurgeArchivedRequest {
    pub bucket: String,
}

/// `POST /admin/cold-export`: the cold bundles are exported now; `all` includes what is not due.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct ColdExportRequest {
    #[serde(default)]
    pub all: bool,
}

/// `POST /admin/offsite/repair` and `POST /admin/offsite/locate`: one object of the copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct KeyRequest {
    pub bucket: String,
    pub key: String,
}

/// `POST /admin/disks/evacuate`: the data disk with this label is emptied onto the others.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct EvacuateRequest {
    pub label: String,
}

/// `POST /admin/admin-token`: the SHA-256 (hex) of the admin token the node takes from now on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct AdminTokenRequest {
    pub sha256: String,
}

/// `POST /admin/admin-token/renew`: the token master's signature over the new token's hash
/// ([`crate::admin_token::Renewal`]), for a node whose token expired or was lost.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct RenewRequest {
    pub renewal: crate::admin_token::Renewal,
    pub sha256: String,
}

/// `POST /admin/master-keys`: the token-master anchors (`g<N>:<base64 public key>`) the node trusts
/// from now on; at least one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct MasterKeysRequest {
    pub keys: Vec<String>,
}

/// `POST /admin/allow-downgrade` (`azctl rollback --permission`): the node may go to `version`, one
/// version below its release floor, with the permission a trusted release key signed for exactly
/// that version (`azctl release allow-downgrade <version>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct AllowDowngradeRequest {
    pub version: String,
    pub permission: String,
}

/// `POST /admin/control-token` (`azctl node token give`): a Turso token the operator hands the node,
/// signed by a token-master generation the node trusts (`sig`, base64, over
/// [`crate::master::control_token_message`] of the node and the token). All three are needed; the
/// body was a `serde_json::Value` whose missing or mistyped keys were read as empty (X-DELTA-NODE-DATA-18).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct ControlTokenRequest {
    /// The Turso token: a [`Secret`](crate::secret::Secret), so the derived `Debug` shows
    /// `<redacted>` and the value is written only through `exposed` (ARCH27 RF10: the secret gate
    /// reads a field named like a token; it held a plain `String` when the request became a type).
    #[serde(serialize_with = "crate::secret::exposed")]
    pub token: crate::secret::Secret<String>,
    /// The token-master generation that signed it.
    pub gen: u32,
    /// The signature, base64.
    pub sig: String,
}

/// One stored approver list of a pushed image (`approver_sets(seq, doc, sigs)`): the node walks
/// the chain of them from the one it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct ApproverListRow {
    pub seq: u64,
    pub doc: String,
    pub sigs: String,
}

/// The first line of `POST /admin/image` (`azctl image push`, a fix during a control-plane outage):
/// the image's manifest with its signatures, the phone approvals of a release image and the
/// approver lists they rest on; the kernel's bytes follow the line. The node runs on it the checks
/// it runs on an image from the control database. A key the line lacks that is not a list is an
/// error, not an empty string: `version`, `image_slug` and `manifest` are needed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct ImagePushHead {
    pub image_slug: String,
    pub version: String,
    pub manifest: String,
    #[serde(default)]
    pub sigs: Vec<String>,
    #[serde(default)]
    pub approvals: Vec<String>,
    #[serde(default)]
    pub approvers: Vec<ApproverListRow>,
}

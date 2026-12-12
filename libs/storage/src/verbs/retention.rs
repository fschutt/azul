//! Backup names and retention: how a backup object is named, which ones to keep, and a prune that
//! removes only objects this tool made.
//!
//! A backup is `<set folder>/<UTC stamp>.<kind>.azb`: `backups/postgres-shop/20261209T031500Z.pgdump.azb`.
//! The stamp sorts as time does. An object is OURS when its name has exactly this shape AND its
//! first four bytes are the stream magic `AZBK`. A prune looks at both, so a file somebody else put
//! in the same folder is never removed, even if its name looks right.
//!
//! The keep rules are restic's. Newest first: `last` keeps the newest N objects; `daily` keeps the
//! newest object of each of the last N days that have one; `weekly` (ISO weeks), `monthly` and
//! `yearly` likewise. An object any rule keeps stays. The newest object always stays. A policy
//! with no rule is refused: it would remove everything.

use serde::Serialize;

use super::{check_key, remove::Failure, Control, OpsError, OpsErrorKind};
use crate::{
    ctl::Ctl,
    ops,
    time::{amz_date, civil_from_days, days_from_civil},
    ByteRange, Drive, DriveError,
};

/// The extension of a backup object.
pub static EXTENSION: &str = "azb";
/// The first four bytes of a backup object (the sealed stream's magic).
pub static MAGIC: [u8; 4] = *b"AZBK";
/// The longest kind word in a name.
pub const KIND_CHARS_MAX: usize = 16;

/// The parts of a backup's name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupName {
    /// The folder that holds the set, without a trailing `/`.
    pub set: String,
    /// The time in the stamp, seconds since 1970.
    pub created: u64,
    /// What the bytes are: `pgdump`, `sql`, `sqlite`, `archive`, `rdb`, `raw`, ...
    pub kind: String,
}

/// The key of a backup: `<set>/<stamp>.<kind>.azb`.
#[must_use]
pub fn object_key(set: &str, created: u64, kind: &str) -> String {
    format!("{}/{}.{}.{EXTENSION}", set.trim_end_matches('/'), amz_date(created), kind)
}

fn stamp_seconds(stamp: &str) -> Option<u64> {
    let bytes = stamp.as_bytes();
    if bytes.len() != 16 || bytes.get(8) != Some(&b'T') || bytes.get(15) != Some(&b'Z') {
        return None;
    }
    let number = |from: usize, to: usize| -> Option<u32> {
        let slice = stamp.get(from..to)?;
        if !slice.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        slice.parse().ok()
    };
    let year = i64::from(number(0, 4)?);
    let (month, day) = (number(4, 6)?, number(6, 8)?);
    let (hour, minute, second) = (number(9, 11)?, number(11, 13)?, number(13, 15)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let total = days * 86_400 + i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second);
    let seconds = u64::try_from(total).ok()?;
    // A date that does not exist (February 30) does not come back the same.
    (amz_date(seconds) == stamp).then_some(seconds)
}

/// The parts of a key, or `None` when it is not named like a backup.
#[must_use]
pub fn parse_name(key: &str) -> Option<BackupName> {
    let (set, file) = key.rsplit_once('/')?;
    if set.is_empty() {
        return None;
    }
    let stem = file.strip_suffix(&format!(".{EXTENSION}"))?;
    let (stamp, kind) = stem.split_once('.')?;
    if kind.is_empty()
        || kind.len() > KIND_CHARS_MAX
        || !kind.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    {
        return None;
    }
    Some(BackupName {
        set: set.to_string(),
        created: stamp_seconds(stamp)?,
        kind: kind.to_string(),
    })
}

/// How many of each kind to keep. A rule of 0 is off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeepPolicy {
    pub last: u32,
    pub daily: u32,
    pub weekly: u32,
    pub monthly: u32,
    pub yearly: u32,
}

impl KeepPolicy {
    /// Whether no rule is on.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.last == 0 && self.daily == 0 && self.weekly == 0 && self.monthly == 0 && self.yearly == 0
    }
}

/// A backup the plan looks at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub key: String,
    pub created: u64,
}

/// What the plan says about one backup.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Decision {
    pub key: String,
    pub created: u64,
    pub keep: bool,
    /// Which rules keep it: `newest`, `last`, `daily`, `weekly`, `monthly`, `yearly`.
    pub reasons: Vec<String>,
}

fn iso_week_id(days: i64) -> i64 {
    // 1970-01-01 was a Thursday: day 0 is weekday 3 with Monday as 0.
    let weekday = (days + 3).rem_euclid(7);
    let thursday = days - weekday + 3;
    let (year, _, _) = civil_from_days(thursday);
    let week = (thursday - days_from_civil(year, 1, 1)) / 7 + 1;
    year * 100 + week
}

fn bucket(kind: &str, created: u64) -> i64 {
    let days = i64::try_from(created / 86_400).unwrap_or(0);
    let (year, month, _) = civil_from_days(days);
    match kind {
        "daily" => days,
        "weekly" => iso_week_id(days),
        "monthly" => year * 100 + i64::from(month),
        _ => year,
    }
}

/// Which of `items` to keep. Pure: it reads no drive and no clock. The answer is newest first.
///
/// # Errors
///
/// `Usage` for a policy with no rule.
pub fn plan_prune(items: &[Candidate], policy: &KeepPolicy) -> Result<Vec<Decision>, OpsError> {
    if policy.is_empty() {
        return Err(OpsError::usage(
            "no keep rule is set, and that would remove every backup. Give --keep-last, --keep-daily, --keep-weekly, --keep-monthly or --keep-yearly",
        ));
    }
    let mut sorted: Vec<&Candidate> = items.iter().collect();
    sorted.sort_by(|a, b| b.created.cmp(&a.created).then_with(|| b.key.cmp(&a.key)));
    let mut reasons: Vec<Vec<String>> = vec![Vec::new(); sorted.len()];
    if let Some(first) = reasons.first_mut() {
        first.push("newest".to_string());
    }
    for (index, row) in reasons.iter_mut().enumerate() {
        if (index as u64) < u64::from(policy.last) {
            row.push("last".to_string());
        }
    }
    for (kind, count) in [
        ("daily", policy.daily),
        ("weekly", policy.weekly),
        ("monthly", policy.monthly),
        ("yearly", policy.yearly),
    ] {
        if count == 0 {
            continue;
        }
        let mut seen = 0u32;
        let mut current: Option<i64> = None;
        for (index, item) in sorted.iter().enumerate() {
            let id = bucket(kind, item.created);
            if current != Some(id) {
                if seen >= count {
                    break;
                }
                seen += 1;
                current = Some(id);
                if let Some(row) = reasons.get_mut(index) {
                    row.push(kind.to_string());
                }
            }
        }
    }
    Ok(sorted
        .into_iter()
        .zip(reasons)
        .map(|(item, why)| Decision {
            key: item.key.clone(),
            created: item.created,
            keep: !why.is_empty(),
            reasons: why,
        })
        .collect())
}

/// The backups in the folder `set`, by name only (the magic is not read).
///
/// # Errors
///
/// What the drive answers to the listing.
pub fn list_backups(drive: &dyn Drive, set: &str) -> Result<Vec<Candidate>, OpsError> {
    let folder = format!("{}/", set.trim_end_matches('/'));
    check_key(&folder)?;
    let mut found = Vec::new();
    for info in ops::list_all(drive, &folder)? {
        let Some(name) = parse_name(&info.key) else {
            continue;
        };
        if name.set == folder.trim_end_matches('/') {
            found.push(Candidate {
                key: info.key,
                created: name.created,
            });
        }
    }
    Ok(found)
}

/// Whether the object starts with the stream magic: the second half of "ours".
///
/// # Errors
///
/// What the drive answers, except that a missing object is `false`.
pub fn is_ours(drive: &dyn Drive, key: &str) -> Result<bool, OpsError> {
    match drive.get_range(key, ByteRange::new(0, Some(MAGIC.len() as u64 - 1))) {
        Ok(first) => Ok(first == MAGIC),
        Err(DriveError::NotFound { .. } | DriveError::InvalidRange { .. }) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// What a prune did, or with `dry_run` would do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PruneReport {
    /// The set folder.
    pub set: String,
    pub dry_run: bool,
    pub kept: Vec<Decision>,
    /// The backups to remove (dry run) or that were removed.
    pub pruned: Vec<Decision>,
    /// Keys the plan wanted to remove and that were left because they are not ours.
    pub skipped_not_ours: Vec<String>,
    /// Keys the drive refused to remove.
    pub failed: Vec<Failure>,
}

/// Removes the backups of `set` that no rule of `policy` keeps. Only objects that are named like a
/// backup and start with the stream magic are removed. With `dry_run` nothing is removed.
///
/// # Errors
///
/// `Usage` for an empty policy, `Cancelled`, and what the drive answers to the listing. A key the
/// drive will not remove is in `failed`; the rest goes on.
pub fn prune(
    drive: &dyn Drive,
    set: &str,
    policy: &KeepPolicy,
    dry_run: bool,
    control: &Control<'_>,
) -> Result<PruneReport, OpsError> {
    let candidates = list_backups(drive, set)?;
    let decisions = plan_prune(&candidates, policy)?;
    let (kept, doomed): (Vec<Decision>, Vec<Decision>) = decisions.into_iter().partition(|d| d.keep);
    let mut report = PruneReport {
        set: set.trim_end_matches('/').to_string(),
        dry_run,
        kept,
        pruned: Vec::new(),
        skipped_not_ours: Vec::new(),
        failed: Vec::new(),
    };
    control.set_total(doomed.len() as u64);
    for (done, decision) in doomed.into_iter().enumerate() {
        control.stopped()?;
        if !is_ours(drive, &decision.key)? {
            report.skipped_not_ours.push(decision.key);
            continue;
        }
        if dry_run {
            report.pruned.push(decision);
            continue;
        }
        match drive.delete(&decision.key) {
            Ok(()) => report.pruned.push(decision),
            Err(error) => report.failed.push(Failure {
                path: decision.key,
                message: error.to_string(),
            }),
        }
        control.bytes(done as u64 + 1);
    }
    if !report.failed.is_empty() && report.pruned.is_empty() && !dry_run {
        let first = report.failed.first().map(|f| f.message.clone()).unwrap_or_default();
        return Err(OpsError::new(OpsErrorKind::Other, format!("no backup could be removed: {first}")));
    }
    Ok(report)
}

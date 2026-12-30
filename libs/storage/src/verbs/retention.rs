//! Backup names and retention: how a backup object is named, which ones to keep, and a prune that
//! removes only objects this tool made.
//!
//! A backup is `<set folder>/<UTC stamp>.<kind>.azb`: `backups/postgres-shop/20261209T031500Z.pgdump.azb`.
//! The stamp sorts as time does. An object is OURS when its name has exactly this shape AND its
//! first four bytes are the stream magic `AZBK`. A prune looks at both, so a file somebody else put
//! in the same folder is never removed, even if its name looks right.
//!
//! Who made a backup is sealed inside it, and a server that holds only the public key cannot open
//! its own. So a server leaves a record beside each backup, in the open: `<UTC stamp>.<kind>.<mark>.by`.
//! The mark is a hash and names nobody. The record is written after its backup: a backup without a
//! record belongs to nobody, and so does one with the records of two servers. A run removes the
//! backups of its own mark only ([`Whose`]), and each server's backups are counted apart, so the
//! newest of one server never takes the place of another's. A cloned machine has the mark of the one it
//! was made from: so the computer also keeps the names of what it made ([`Own`]), and counts and removes
//! nothing else.
//!
//! The keep rules are restic's. Newest first: `last` keeps the newest N objects; `daily` keeps the
//! newest object of each of the last N days that have one; `weekly` (ISO weeks), `monthly` and
//! `yearly` likewise. An object any rule keeps stays. The newest object always stays. A policy
//! with no rule is refused: it would remove everything.

use std::collections::{BTreeMap, HashMap, HashSet};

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

/// The extension of the record that says whose a backup is.
pub static RECORD_EXTENSION: &str = "by";
/// The digits of a server's mark.
pub const MARK_CHARS: usize = 16;

/// How far the time in a backup's name may be from the time the drive took it: an upload that runs for
/// long, a clock that is wrong.
pub const NAME_AND_ARRIVAL_SECS: u64 = 2 * 86_400;

/// The mark in the record of a run that cannot tell its server from another one: a container that keeps
/// nothing between two runs. No run removes such a backup.
pub static NOBODY: &str = "0000000000000000";

/// The mark in the record of a copy of a damaged database, and of a backup that was made without the commands it asked for. Such
/// copies are counted among themselves, and no run removes one: they must not take the place of a good backup.
pub static DAMAGED: &str = "ffffffffffffffff";

/// Whether `text` is a mark: 16 lowercase hexadecimal digits.
#[must_use]
pub fn is_mark(text: &str) -> bool {
    text.len() == MARK_CHARS && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Whether the program that made a backup could check what is in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    /// The check had an answer, or a backup of this kind has none: a dump that fails is not stored.
    Answered,
    /// There was no answer, so what is in the backup may be damaged. Example: SQLite calls the schema of a
    /// newer SQLite malformed, and one damaged letter in a schema gives the same words.
    NoAnswer,
}

/// The word in the name of the record of a backup whose check had no answer.
static UNCHECKED: &str = "unchecked";

/// The key of the record beside the backup at `key`: `<set>/<stamp>.<kind>.<mark>.by`. `None` when
/// `key` is not named like a backup or `mark` is not one.
#[must_use]
pub fn record_key(key: &str, mark: &str) -> Option<String> {
    record_key_of(key, mark, Check::Answered)
}

/// As [`record_key`]. A backup whose check had no answer has the record `<set>/<stamp>.<kind>.<mark>.unchecked.by`.
#[must_use]
pub fn record_key_of(key: &str, mark: &str, check: Check) -> Option<String> {
    parse_name(key)?;
    let stem = key.strip_suffix(&format!(".{EXTENSION}"))?;
    is_mark(mark).then(|| match check {
        Check::Answered => format!("{stem}.{mark}.{RECORD_EXTENSION}"),
        Check::NoAnswer => format!("{stem}.{mark}.{UNCHECKED}.{RECORD_EXTENSION}"),
    })
}

/// The backup a record is of and the mark in it. The list of the packs of a folder backup
/// (`<stamp>.dir.<mark>.<whole|part>.refs`) is such a record too.
#[must_use]
pub fn parse_record(key: &str) -> Option<(String, String)> {
    let (set, file) = key.rsplit_once('/')?;
    let parts: Vec<&str> = file.split('.').collect();
    let (stamp, kind, mark) = match parts.as_slice() {
        [stamp, kind, mark, end] if *end == RECORD_EXTENSION => (stamp, kind, mark),
        [stamp, kind, mark, word, end] if *word == UNCHECKED && *end == RECORD_EXTENSION => (stamp, kind, mark),
        [stamp, kind, mark, _, "refs"] => (stamp, kind, mark),
        _ => return None,
    };
    let backup = format!("{set}/{stamp}.{kind}.{EXTENSION}");
    (parse_name(&backup).is_some() && is_mark(mark)).then(|| (backup, (*mark).to_string()))
}

/// The folder backup that a list of packs with `part` in its name is of: `<stamp>.dir.<mark>.part.refs`.
fn lacks_something(key: &str) -> Option<String> {
    let (set, file) = key.rsplit_once('/')?;
    match file.split('.').collect::<Vec<&str>>().as_slice() {
        [stamp, kind, _, "part", "refs"] => Some(format!("{set}/{stamp}.{kind}.{EXTENSION}")),
        _ => None,
    }
}

/// What the name of a record ([`parse_record`]) says about the check of its backup.
fn check_in(record: &str) -> Check {
    if record.ends_with(&format!(".{UNCHECKED}.{RECORD_EXTENSION}")) {
        Check::NoAnswer
    } else {
        Check::Answered
    }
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
    /// The mark of the server that made it; `None` when no record says it, or two say it differently.
    pub by: Option<String>,
    /// Several servers left a record of it. It is one of theirs and nobody can say whose, so no rule
    /// counts it or removes it: among the backups without a server it would push out, or be pushed out by,
    /// those of all the others. The same holds for a backup with two records of one server that differ in
    /// the check: a run leaves one, so somebody else wrote the other.
    pub disputed: bool,
    /// One of its records says that it is no good one ([`DAMAGED`]). It stays that way when somebody puts another
    /// record beside it: `by` says nothing then.
    pub damaged: bool,
    /// When the drive took it, if the drive says so.
    pub arrived: Option<u64>,
    /// The bytes on the drive.
    pub size: u64,
    /// `false` for a folder backup that lacks something that could not be read: a list of its packs
    /// says `part`.
    pub whole: bool,
    /// Whether the check of the backup had an answer, as its record says.
    pub check: Check,
}

impl Candidate {
    /// Whether the drive took it at another time than its name says. A server that only adds backups
    /// chooses their names: whoever took it over could name some for the days to come, and the rules
    /// would keep those and remove the good ones.
    #[must_use]
    pub fn misdated(&self) -> bool {
        self.arrived.is_some_and(|at| at.abs_diff(self.created) > NAME_AND_ARRIVAL_SECS)
    }
}

/// What the plan says about one backup.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Decision {
    pub key: String,
    pub created: u64,
    pub keep: bool,
    /// Which rules keep it: `newest`, `last`, `daily`, `weekly`, `monthly`, `yearly`, and `checked` for the
    /// last one whose check had an answer, when a newer one had none.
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
/// The last backup whose check had an answer always stays. The newer ones may all be copies of a damaged
/// database, and nobody could say so. One is enough: the check of a healthy database can be without an
/// answer for ever, and its old backups have to go.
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
    let last_checked = sorted.iter().position(|item| item.check == Check::Answered);
    if let Some(row) = last_checked.filter(|index| *index > 0).and_then(|index| reasons.get_mut(index)) {
        row.push("checked".to_string());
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

/// The backups in the folder `set`, by name only (the magic is not read), each with the mark of the
/// server that made it when exactly one record says so.
///
/// # Errors
///
/// What the drive answers to the listing.
pub fn list_backups(drive: &dyn Drive, set: &str) -> Result<Vec<Candidate>, OpsError> {
    let folder = format!("{}/", set.trim_end_matches('/'));
    check_key(&folder)?;
    let mut found = Vec::new();
    // `None`: records that say different things.
    let mut marks: HashMap<String, Option<(String, Check)>> = HashMap::new();
    let mut incomplete: HashSet<String> = HashSet::new();
    let mut unchecked: HashSet<String> = HashSet::new();
    let mut damaged: HashSet<String> = HashSet::new();
    for info in ops::list_all(drive, &folder)? {
        if let Some(backup) = lacks_something(&info.key) {
            incomplete.insert(backup);
        }
        if let Some((backup, mark)) = parse_record(&info.key) {
            let said = (mark, check_in(&info.key));
            if said.1 == Check::NoAnswer {
                unchecked.insert(backup.clone());
            }
            if said.0 == DAMAGED {
                damaged.insert(backup.clone());
            }
            marks
                .entry(backup)
                .and_modify(|one| *one = one.take().filter(|other| *other == said))
                .or_insert(Some(said));
            continue;
        }
        let Some(name) = parse_name(&info.key) else {
            continue;
        };
        if name.set == folder.trim_end_matches('/') {
            found.push(Candidate {
                key: info.key,
                created: name.created,
                by: None,
                disputed: false,
                damaged: false,
                arrived: info.modified,
                size: info.size,
                whole: true,
                check: Check::Answered,
            });
        }
    }
    for item in &mut found {
        if let Some(mark) = marks.remove(&item.key) {
            item.disputed = mark.is_none();
            item.by = mark.map(|(mark, _)| mark);
        }
        item.whole = !incomplete.contains(&item.key);
        item.damaged = damaged.contains(&item.key);
        if unchecked.contains(&item.key) {
            item.check = Check::NoAnswer;
        }
    }
    Ok(found)
}

/// What a set holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SetSummary {
    pub backups: u64,
    /// The bytes of everything in the folder of the set.
    pub bytes: u64,
    /// When the newest backup was made; 0 in an empty set.
    pub newest: u64,
    /// The set has backups that no run removes: something writes to it that cannot tell its own
    /// ([`NOBODY`]), or the records of one say different things.
    pub only_grows: bool,
}

/// Counts what is in the folder `set`.
///
/// # Errors
///
/// What the drive answers to the listing.
pub fn summary(drive: &dyn Drive, set: &str) -> Result<SetSummary, OpsError> {
    let folder = format!("{}/", set.trim_end_matches('/'));
    check_key(&folder)?;
    let mut sum = SetSummary::default();
    let mut marks: HashMap<String, (String, Check)> = HashMap::new();
    for info in ops::list_all(drive, &folder)? {
        sum.bytes = sum.bytes.saturating_add(info.size);
        if let Some((backup, mark)) = parse_record(&info.key) {
            let said = (mark, check_in(&info.key));
            sum.only_grows |= said.0 == NOBODY || marks.get(&backup).is_some_and(|other| *other != said);
            marks.insert(backup, said);
        }
        if let Some(name) = parse_name(&info.key).filter(|name| name.set == folder.trim_end_matches('/')) {
            sum.backups += 1;
            sum.newest = sum.newest.max(name.created);
        }
    }
    Ok(sum)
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
    /// The backups the rules did not look at: another server's, another kind, or nobody's.
    pub left_alone: Vec<String>,
    /// The bytes of those on the drive.
    pub left_bytes: u64,
    /// Those of them that arrived at another time than their names say ([`Candidate::misdated`]).
    pub misdated: Vec<String>,
    /// How many of the kept and removed ones say no server ([`Whose::Everyone`]): they are counted as one
    /// server's.
    pub without_server: u64,
    /// Keys the drive refused to remove.
    pub failed: Vec<Failure>,
}

/// What a server knows as its own backups.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Own {
    /// The mark in their records.
    pub mark: String,
    /// Their keys, as the computer kept them. `None`: the user gave the server its mark and answers for
    /// it, so the mark is enough (a container has no place to keep names).
    pub made: Option<HashSet<String>>,
    /// The key of the backup that was just stored: it stays, also when another one has a later name (two
    /// runs in one minute, or a clock that was wrong once).
    pub new: Option<String>,
}

impl Own {
    /// Whether the backup is one of these.
    #[must_use]
    pub fn holds(&self, item: &Candidate) -> bool {
        item.by.as_deref() == Some(self.mark.as_str()) && self.made.as_ref().is_none_or(|made| made.contains(&item.key))
    }
}

/// Whose backups a prune looks at. The rest is left as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whose<'a> {
    /// The backups of one server and of one kind: what the keep rules of a run may remove.
    Run { own: &'a Own, kind: &'a str },
    /// The backups that one of these holds: a computer may have several ids, one for each user.
    These(&'a [Own]),
    /// Every backup, also one without a record: only when the user asks for it. Not one that several
    /// servers left a record of, nor one that arrived at another time than its name says: here the names
    /// and the records on the drive are all there is, where a server knows the names of its own.
    Everyone,
}

impl Whose<'_> {
    /// Whether `key` was stored just now by the run that asks.
    fn is_new(self, key: &str) -> bool {
        matches!(self, Whose::Run { own, .. } if own.new.as_deref() == Some(key))
    }

    fn holds(self, item: &Candidate, kind: &str) -> bool {
        if item.disputed {
            return false;
        }
        match self {
            Whose::Run { own, kind: wanted } => kind == wanted && own.holds(item),
            Whose::These(all) => all.iter().any(|own| own.holds(item)),
            Whose::Everyone => !item.misdated(),
        }
    }
}

/// The backups in groups that the rules are applied to one by one: a server's backups of one kind, the
/// whole ones and the ones that lack something apart. So an incomplete backup never takes the place of
/// a whole one.
type Groups = BTreeMap<(Option<String>, String, bool), Vec<Candidate>>;

/// Removes the backups of `set` that `whose` holds and no rule of `policy` keeps. The rules count the
/// backups of each server and of each kind apart. Only objects that are named like a backup and start
/// with the stream magic are removed, then their record. With `dry_run` nothing is removed.
///
/// # Errors
///
/// `Usage` for an empty policy, `Cancelled`, and what the drive answers to the listing. A key the
/// drive will not remove is in `failed`; the rest goes on.
pub fn prune(
    drive: &dyn Drive,
    set: &str,
    policy: &KeepPolicy,
    whose: Whose<'_>,
    dry_run: bool,
    control: &Control<'_>,
) -> Result<PruneReport, OpsError> {
    let mut groups = Groups::new();
    let (mut left_alone, mut left_bytes, mut without_server) = (Vec::new(), 0u64, 0u64);
    let mut misdated = Vec::new();
    let mut unchecked: HashSet<String> = HashSet::new();
    for item in list_backups(drive, set)? {
        let kind = parse_name(&item.key).map(|n| n.kind).unwrap_or_default();
        if whose.holds(&item, &kind) {
            if item.check == Check::NoAnswer {
                unchecked.insert(item.key.clone());
            }
            without_server += u64::from(item.by.as_deref().is_none_or(|by| by == NOBODY));
            groups.entry((item.by.clone(), kind, item.whole)).or_default().push(item);
        } else {
            left_bytes = left_bytes.saturating_add(item.size);
            if whose == Whose::Everyone && item.misdated() {
                misdated.push(item.key.clone());
            }
            left_alone.push(item.key);
        }
    }
    let (mut kept, mut doomed) = (Vec::new(), Vec::new());
    // The rules are checked also when there is nothing to remove.
    plan_prune(&[], policy)?;
    for ((by, _, _), group) in &groups {
        for mut decision in plan_prune(group, policy)? {
            if whose.is_new(&decision.key) && !decision.keep {
                decision.keep = true;
                decision.reasons.push("new".to_string());
            }
            if decision.keep {
                kept.push(decision);
            } else {
                doomed.push((decision, by.as_deref()));
            }
        }
    }
    let mut report = PruneReport {
        set: set.trim_end_matches('/').to_string(),
        dry_run,
        kept,
        pruned: Vec::new(),
        skipped_not_ours: Vec::new(),
        left_alone,
        left_bytes,
        misdated,
        without_server,
        failed: Vec::new(),
    };
    control.set_total(doomed.len() as u64);
    for (done, (decision, by)) in doomed.into_iter().enumerate() {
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
            Ok(()) => {
                // A record that stays says something about a backup that is gone: that harms nothing.
                let check = if unchecked.contains(&decision.key) { Check::NoAnswer } else { Check::Answered };
                if let Some(record) = by.and_then(|mark| record_key_of(&decision.key, mark, check)) {
                    let _ = drive.delete(&record);
                }
                report.pruned.push(decision);
            }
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

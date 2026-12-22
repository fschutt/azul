//! The bucket mirror's steps (ARCH29 9.12.2 B1, lane ARCH31-4P unit U3b): what the truth of a drive, in `accounts`, makes the nodes' bucket row, in `ctl`, become. The two
//! cannot change in one transaction any more (planning/architecture.md 4.1: no transaction spans two databases), so the change is written down in `accounts`, in the same transaction as
//! the drive's own, as a closed list of [`Step`]s in the transactional outbox (`mirror_outbox`), each a MAC'd [`Row`]; the flush finds them again and applies them to the verified bucket row.
//!
//! This module is the part that names no table and does no I/O: the steps and their wire form, the MAC of an outbox row and its judgement ([`Row::judge`]: a row nobody holding a master
//! signed, a replayed old one and one from the future are refused), what a step does to a bucket row ([`apply`]) and what a step that loosens or destroys is checked against before it is
//! applied ([`recheck`], 4PD2-2, 4PD3-8): the outbox is a command channel into the signing key, so a writer of `accounts` who inserts a row steers nothing, and a replayed restrict cannot
//! hold a paid drive. The statements that read and write `mirror_outbox` are `private::outbox`.

use crate::control::{Bucket, Holds, ReadOnlyWhy};
use crate::master::MasterKey;
use crate::rowsig::{mac_ok, row_mac, Msg};
use crate::units::{ByteSize, DbClock, Secs, UnixSecs, WorkerClock};

/// How old a row's `since` may be (the accounts database's own clock): the MAC binds `since`, so a replayed old row is stale (4PD2-2).
pub const MAX_AGE: Secs = Secs::new(7 * 86_400);

/// How long after it is due a `LockDue` timer is kept (4PD3B-4: moot and replayed rows must leave; a flood of replayed old rows drains at 100 a tick and, being old, sorts behind the real due rows).
pub const TIMER_MAX_AGE: Secs = Secs::new(31 * 86_400);

/// How far ahead of the database's clock a row's `since` may be: a clock that is wrong is no reason to apply a row early, and a MAC over a time in the future is a forger's (4PD2-2).
pub const MAX_SKEW: Secs = Secs::new(600);

/// The holds a step moves: the ones whose truth is the drive row. An operator's freeze and a bucket move's `Moving` are `ctl`-only holds that AzCtl sets and never a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The period is not paid ([`ReadOnlyWhy::Unpaid`]).
    Unpaid,
    /// The drive is locked, its files may be offline ([`ReadOnlyWhy::Archived`]).
    Archived,
    /// A recovery lockdown is announced ([`ReadOnlyWhy::LockdownPending`]).
    LockdownPending,
}

impl Why {
    /// The bucket row's reason for it.
    #[must_use]
    pub const fn readonly(self) -> ReadOnlyWhy {
        match self {
            Why::Unpaid => ReadOnlyWhy::Unpaid,
            Why::Archived => ReadOnlyWhy::Archived,
            Why::LockdownPending => ReadOnlyWhy::LockdownPending,
        }
    }

    const fn word(self) -> &'static str {
        match self {
            Why::Unpaid => "unpaid",
            Why::Archived => "archived",
            Why::LockdownPending => "lockdown",
        }
    }
}

/// One step of the mirror: a closed list, so a row that names anything else is a row no flusher applies. Times are the token server's clock ([`WorkerClock`]): the ban's end and the
/// deletion it marks come from the drive row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// `why` holds the bucket read-only.
    Hold(Why),
    /// `why` holds it no longer (every other hold stays).
    Lift(Why),
    /// The ban is lifted: `ban_until` is cleared ONLY if it is still `until`, so a newer explicit ban's step is not undone (4PD3-7), and `deleted_at` is taken back ONLY if it is `until`.
    /// The one step a re-derivation from the drive row could not recompute, because the unban clears the columns it would read.
    Unban { until: UnixSecs<WorkerClock> },
    /// The bucket is marked deleted at `at` (the end of a ban's grace, a retired pool slot): the destructive timer, never first (B1 rule 3).
    Delete { at: UnixSecs<WorkerClock> },
    /// Deletes and overwrites are refused until this time; never shortens an earlier one.
    LockdownUntil(UnixSecs<WorkerClock>),
    /// The credentials of the drive are cut off (the revocation rows, the access-key revocations, the received shares' revocations), re-derived by the builders that made them.
    Revoke { at: UnixSecs<WorkerClock> },
    /// The quota is the MAC'd drive row's, derived at the flush and never carried: a replayed old row cannot restore a larger one (4PD3-8).
    Quota,
    /// A MAC'd TIMER, not a bucket step: the ban's grace ends at `until` and the sweep consumes the row (4PD3-9). A flush ignores it.
    LockDue { until: UnixSecs<WorkerClock> },
}

impl Step {
    /// The row's `step` and `arg` columns.
    #[must_use]
    pub fn wire(&self) -> (String, Option<i64>) {
        match *self {
            Step::Hold(w) => (format!("hold_{}", w.word()), None),
            Step::Lift(w) => (format!("lift_{}", w.word()), None),
            Step::Unban { until } => ("unban".into(), Some(until.get())),
            Step::Delete { at } => ("delete".into(), Some(at.get())),
            Step::LockdownUntil(t) => ("lockdown_until".into(), Some(t.get())),
            Step::Revoke { at } => ("revoke".into(), Some(at.get())),
            Step::Quota => ("quota".into(), None),
            Step::LockDue { until } => ("lock_due".into(), Some(until.get())),
        }
    }

    /// The step of a row's `step` and `arg` columns; none for a name this build does not know and for an `arg` that the kind does not have or lacks (the bound per kind, 4PD3-6).
    #[must_use]
    pub fn from_wire(step: &str, arg: Option<i64>) -> Option<Step> {
        let time = |a: Option<i64>| a.map(UnixSecs::<WorkerClock>::new);
        let why = |word: &str| match word {
            "unpaid" => Some(Why::Unpaid),
            "archived" => Some(Why::Archived),
            "lockdown" => Some(Why::LockdownPending),
            _ => None,
        };
        match (step, arg) {
            ("unban", a @ Some(_)) => Some(Step::Unban { until: time(a)? }),
            ("delete", a @ Some(_)) => Some(Step::Delete { at: time(a)? }),
            ("lockdown_until", a @ Some(_)) => Some(Step::LockdownUntil(time(a)?)),
            ("revoke", a @ Some(_)) => Some(Step::Revoke { at: time(a)? }),
            ("lock_due", a @ Some(_)) => Some(Step::LockDue { until: time(a)? }),
            ("quota", None) => Some(Step::Quota),
            (s, None) => {
                if let Some(w) = s.strip_prefix("hold_") {
                    return why(w).map(Step::Hold);
                }
                s.strip_prefix("lift_").and_then(why).map(Step::Lift)
            }
            _ => None,
        }
    }

    /// Whether the step's argument is sane at `now` on the token server's clock (4PD3-6, a bound PER KIND): a lockdown's delete pause may be as far ahead as `pause` (days, by design), the end of a
    /// deletion, a revocation or an unban at most [`MAX_SKEW`]; the kinds without an argument, and the timer (the end of a ban's grace), have no bound here. A row out of bounds is judged like a
    /// forged one: quarantined and paged, never applied.
    #[must_use]
    pub fn within(&self, now: UnixSecs<WorkerClock>, pause: Secs) -> bool {
        let ahead = |t: UnixSecs<WorkerClock>, by: Secs| t <= now.plus(by).plus(MAX_SKEW);
        match *self {
            Step::LockdownUntil(t) => ahead(t, pause),
            Step::Delete { at } | Step::Revoke { at } => ahead(at, Secs::new(0)),
            Step::Unban { until } => ahead(until, Secs::new(0)),
            Step::Hold(_) | Step::Lift(_) | Step::Quota | Step::LockDue { .. } => true,
        }
    }

    /// A timer, not a bucket step: the flush, the pending reads and the audit leave it alone.
    #[must_use]
    pub const fn is_timer(&self) -> bool {
        matches!(self, Step::LockDue { .. })
    }

    /// A step that gives more than the row gave: re-checked against the drive before it is applied (4PD3-8, `Quota` included).
    #[must_use]
    pub const fn loosens(&self) -> bool {
        matches!(self, Step::Lift(_) | Step::Unban { .. } | Step::Quota)
    }

    /// A step that cannot be undone by a later write of the same row: re-checked as well.
    #[must_use]
    pub const fn destroys(&self) -> bool {
        matches!(self, Step::Delete { .. } | Step::Revoke { .. })
    }
}

/// What an outbox row's MAC covers (its own domain, `mirror_step`: no table of the schema signs the same bytes): the drive, the step and its argument, the row's own random `nonce` (so two rows of one step are two rows, and a row cannot be re-inserted under another
/// id), and `since`. A writer of `accounts` cannot make a row, nor change one (4PD2-2).
#[must_use]
pub fn row_msg(drive: &str, step: &Step, nonce: &str, since: UnixSecs<DbClock>) -> Vec<u8> {
    let (name, arg) = step.wire();
    Msg::new("mirror_step")
        .text(drive)
        .text(&name)
        .opt_int(arg)
        .text(nonce)
        .int(since.get())
        .bytes()
}

/// The MAC of a new row, by `master` (AzCtl signs its own rows with the master it holds).
#[must_use]
pub fn sign(
    master: &MasterKey,
    drive: &str,
    step: &Step,
    nonce: &str,
    since: UnixSecs<DbClock>,
) -> String {
    row_mac(master, &row_msg(drive, step, nonce, since))
}

/// What the flush finds of a row it read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Judged {
    /// A held generation signed it and its time is sane: apply it (after [`recheck`]).
    Genuine,
    /// No held generation signed it: quarantined (`tries = 100`), paged once, never applied.
    Forged,
    /// Signed, and older than [`MAX_AGE`]: a replay; refused like a forgery.
    Stale,
    /// Signed, and ahead of the database's clock by more than [`MAX_SKEW`]: refused like a forgery.
    FromTheFuture,
}

/// An outbox row as read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: i64,
    pub drive: String,
    pub step: Step,
    /// Stamped with the accounts database's own clock ([`crate::stamps::STAMPS`]).
    pub since: UnixSecs<DbClock>,
    pub nonce: String,
    pub mac: String,
    /// How often a flush failed on it; at [`QUARANTINE`] it is no longer tried.
    pub tries: u32,
}

/// The `tries` of a row that is no longer applied: a MAC failure, so it neither retries nor starves the page.
pub const QUARANTINE: u32 = 100;

impl Row {
    /// Whether `held` (the generations the server holds that are not retired) signed this row, and whether its time is sane at `now` on the database's clock.
    #[must_use]
    pub fn judge(&self, held: &[MasterKey], now: UnixSecs<DbClock>) -> Judged {
        if !mac_ok(
            held,
            &row_msg(&self.drive, &self.step, &self.nonce, self.since),
            Some(self.mac.as_str()),
        ) {
            return Judged::Forged;
        }
        // a timer's `since` is the end of a ban's grace (`LockDue`): ahead of the clock while the ban runs, and swept for up to 31 days after it is due (4PD3B-4)
        let (max_age, may_be_ahead) = if self.step.is_timer() {
            (TIMER_MAX_AGE, true)
        } else {
            (MAX_AGE, false)
        };
        match now.since(self.since) {
            Some(age) if age > max_age => Judged::Stale,
            Some(_) => Judged::Genuine,
            None if !may_be_ahead && self.since.distance(now) > MAX_SKEW => Judged::FromTheFuture,
            None => Judged::Genuine,
        }
    }
}

/// What a step did to a bucket row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Effect {
    /// The bucket row changed.
    pub changed: bool,
    /// The step asks for the drive's credentials to be cut off as of this time (the revocation rows are not the bucket row's: the flush writes them with the builders that made them).
    pub revoke: Option<UnixSecs<WorkerClock>>,
}

/// What `step` does to the bucket row `bucket` and its `holds`; `quota` is the MAC'd drive row's quota, which only [`Step::Quota`] reads. Every step is idempotent (a hold set twice, `Unban`
/// guarded by equality), so a repeated or raced flush converges.
pub fn apply(
    step: &Step,
    bucket: &mut Bucket,
    holds: &mut Holds,
    quota: Option<ByteSize>,
) -> Effect {
    let mut effect = Effect {
        changed: false,
        revoke: None,
    };
    match *step {
        Step::Hold(w) => {
            effect.changed = !holds.has(w.readonly());
            holds.hold(w.readonly());
        }
        Step::Lift(w) => {
            effect.changed = holds.has(w.readonly());
            holds.lift(w.readonly());
        }
        Step::Unban { until } => {
            if bucket.ban_until == Some(until.get()) {
                bucket.ban_until = None;
                effect.changed = true;
            }
            if bucket.deleted_at == Some(until.get()) {
                bucket.deleted_at = None;
                effect.changed = true;
            }
        }
        Step::Delete { at } => {
            if bucket.deleted_at.is_none() {
                bucket.deleted_at = Some(at.get());
                effect.changed = true;
            }
        }
        Step::LockdownUntil(t) => {
            if bucket.lockdown_until.is_none_or(|have| have < t.get()) {
                bucket.lockdown_until = Some(t.get());
                effect.changed = true;
            }
        }
        Step::Revoke { at } => effect.revoke = Some(at),
        Step::Quota => {
            if let Some(q) = quota {
                if bucket.quota_bytes != q {
                    bucket.quota_bytes = q;
                    effect.changed = true;
                }
            }
        }
        Step::LockDue { .. } => {}
    }
    effect
}

/// A verified ban (its MAC checked, its `locked_at` read from the MAC'd message).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ban {
    /// The end of the grace.
    pub until: UnixSecs<WorkerClock>,
    /// The ban has been locked (the bucket is marked deleted at `until`).
    pub locked: bool,
}

/// What the drive row, as its MAC vouches for it, and its verified ban say NOW: what a step is re-checked against.
#[derive(Debug, Clone, Copy)]
pub struct Facts<'a> {
    /// `active`, `read_only`, `archived`, `restore_pending`, `retired`, `pool`.
    pub status: &'a str,
    /// Paid until, as the MAC'd row says.
    pub paid_until: Option<UnixSecs<WorkerClock>>,
    /// The verified ban, none when the drive has none.
    pub ban: Option<Ban>,
    /// A recovery lockdown is announced and not ended.
    pub lockdown_pending: bool,
    pub now: UnixSecs<WorkerClock>,
}

impl Facts<'_> {
    fn locked(&self) -> bool {
        matches!(self.status, "archived" | "restore_pending")
    }

    fn lapsed(&self) -> bool {
        self.paid_until.is_none_or(|p| p <= self.now)
    }
}

/// Whether `step` may be applied given `facts`: a step that loosens or destroys is applied only while what justified it still stands, and a restrict only while the drive is not
/// in the state it would hold against, so a replayed row cannot hold a paid drive or lift a hold the drive has again (4PD3-8). `Err` is the reason, for the event; such a row is deleted
/// (a quarantine is for a MAC failure only: a refused row left pending would be re-evaluated and re-paged by every later flush).
///
/// # Errors
/// The words of the justification that is gone.
pub fn recheck(step: &Step, facts: &Facts<'_>) -> Result<(), &'static str> {
    let ok = |cond: bool, why: &'static str| if cond { Ok(()) } else { Err(why) };
    match *step {
        Step::Hold(Why::Unpaid) => ok(
            facts.status == "read_only" || (facts.status == "active" && facts.lapsed()),
            "the drive is not read-only or lapsed",
        ),
        Step::Hold(Why::Archived) => ok(facts.locked(), "the drive is not locked"),
        Step::Hold(Why::LockdownPending) => ok(facts.lockdown_pending, "no lockdown is announced"),
        Step::Lift(Why::Unpaid) => ok(
            facts.status == "active" && !facts.lapsed(),
            "the drive is not active with its period ahead",
        ),
        Step::Lift(Why::Archived) => ok(!facts.locked(), "the drive is still locked"),
        Step::Lift(Why::LockdownPending) => {
            ok(!facts.lockdown_pending, "a lockdown is still announced")
        }
        Step::Unban { .. } => ok(facts.ban.is_none(), "the drive is banned again"),
        Step::Delete { at } => ok(
            facts.status == "retired" || facts.ban.is_some_and(|b| b.until == at && b.locked),
            "no locked ban of this end and the drive is not retired",
        ),
        Step::Revoke { at } => ok(
            facts.ban.is_some_and(|b| b.until <= at) || at <= facts.now,
            "no ban that has ended and the time is ahead",
        ),
        Step::LockdownUntil(_) | Step::Quota | Step::LockDue { .. } => Ok(()),
    }
}

/// How many pending rows of one drive a request reads (4PD3-8: quarantined rows cannot make a request read an unbounded list), and how many the tick's pass takes.
pub const DRIVE_PAGE: usize = 50;
/// The tick's page of pending rows, by `(tries, id)`: a row that keeps failing sinks behind fresh ones instead of starving them.
pub const TICK_PAGE: usize = 100;
/// After this many failures a row pages (`mirror-stuck`) and is tried at most once an hour; it is never dropped.
pub const STUCK_AFTER: u32 = 3;

/// Why a row was not applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cause {
    /// Quarantined for its MAC, its age or its time ([`Judged`]).
    Judged(Judged),
    /// Quarantined for an argument out of its kind's bound ([`Step::within`]).
    Unbounded,
    /// Deleted with an event: what justified the step is gone ([`recheck`]).
    Unjustified(&'static str),
}

/// What a flush of one drive's pending rows does (pure: the read of the rows and the writes are the caller's). Rows are taken in `id` order, so a repeated or raced flush converges and a later
/// row is never applied before an earlier one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// The rows to apply to the bucket row, in order.
    pub apply: Vec<Row>,
    /// Rows to quarantine (`tries = 100`: neither retried nor starving the page) and page ONCE (`mirror-forged`), never applied.
    pub quarantine: Vec<(Row, Cause)>,
    /// Rows to DELETE with an event saying why: a refused row left pending would be re-evaluated and re-paged by every later flush.
    pub refuse: Vec<(Row, Cause)>,
    /// Rows left alone: timers (the ban sweep's) and rows already quarantined.
    pub skipped: usize,
}

/// Sorts `rows` into what a flush does with them: apply, quarantine, refuse, skip. `now_db` is the accounts database's clock (the rows' `since`), `pause` the longest lockdown delete pause, `facts` the
/// MAC'd drive row and its verified ban as they are NOW (`facts.now` is the token server's clock, the arguments' own).
#[must_use]
pub fn plan(
    rows: &[Row],
    held: &[MasterKey],
    now_db: UnixSecs<DbClock>,
    pause: Secs,
    facts: &Facts<'_>,
) -> Plan {
    let mut sorted: Vec<&Row> = rows.iter().collect();
    sorted.sort_by_key(|r| r.id);
    let mut plan = Plan::default();
    for r in sorted {
        if r.step.is_timer() || r.tries >= QUARANTINE {
            plan.skipped += 1;
            continue;
        }
        match r.judge(held, now_db) {
            Judged::Genuine => {}
            other => {
                plan.quarantine.push((r.clone(), Cause::Judged(other)));
                continue;
            }
        }
        if !r.step.within(facts.now, pause) {
            plan.quarantine.push((r.clone(), Cause::Unbounded));
            continue;
        }
        match recheck(&r.step, facts) {
            Ok(()) => plan.apply.push(r.clone()),
            Err(why) => plan.refuse.push((r.clone(), Cause::Unjustified(why))),
        }
    }
    plan
}

/// What applying a plan's rows to a bucket row did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    /// The bucket row changed (and is to be signed and written, once, by compare-and-set on the signature read first).
    pub changed: bool,
    /// The times the drive's credentials are to be cut off as of (the revocation rows are written with the builders that made them).
    pub revokes: Vec<UnixSecs<WorkerClock>>,
}

/// Applies the rows of `plan` in order to the bucket row and its holds: ONE combined change, so there is no intermediate row and no "restrict part first" to get wrong (B1 rule 4).
pub fn apply_plan(
    plan: &Plan,
    bucket: &mut Bucket,
    holds: &mut Holds,
    quota: Option<ByteSize>,
) -> Outcome {
    let mut out = Outcome::default();
    for r in &plan.apply {
        let e = apply(&r.step, bucket, holds, quota);
        out.changed |= e.changed;
        out.revokes.extend(e.revoke);
    }
    out
}

/// What the census audit (the slow backstop, B1) is given for one drive: the drive as its MAC vouches for it, whether pending bucket-step rows exist (the outbox's, not the audit's), whether the
/// ban's `LockDue` timer row exists, and the drive's own lockdown clock.
#[derive(Debug, Clone, Copy)]
pub struct Census<'a> {
    pub facts: Facts<'a>,
    /// The drive's lockdown clock as the verified row says it.
    pub lockdown_until: Option<UnixSecs<WorkerClock>>,
    /// Pending, non-timer outbox rows of the drive exist: the flush's, not the audit's.
    pub pending: bool,
    /// The ban's `LockDue` row exists (genuine and not quarantined).
    pub lock_due: bool,
}

/// A restrict the audit applies where the verified drive row implies one the bucket lacks (a lost restrict nobody retried).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repair {
    /// The hold the drive's state implies.
    Hold(Why),
    /// The ban the verified drive row carries (a ban is the explicit writers' ctl step, so there is no outbox step to find again).
    Ban { until: UnixSecs<WorkerClock> },
    /// The lockdown the drive's clock implies.
    Lockdown { until: UnixSecs<WorkerClock> },
}

/// What the audit only SAYS (an event): it lifts nothing, ever.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Report {
    /// The bucket is STRICTER than the drive row (an explicit restrict whose accounts step never ran, a leftover): `mirror-orphan-restrict`. A loosening is the outbox's alone, MAC'd and re-checked.
    OrphanRestrict(&'static str),
    /// A verified, unlocked ban without its `LockDue` row, or with a quarantined one: `ban-unscheduled`.
    BanUnscheduled,
}

/// The audit's verdict on one drive.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Audit {
    pub repairs: Vec<Repair>,
    pub reports: Vec<Report>,
}

/// The audit of one drive's bucket (ARCH29 9.12.2 B1, "the census audit"): it repairs ONLY toward restriction, reports a bucket that is stricter than the drive and lifts nothing; it skips a drive with
/// pending bucket-step rows (the flush's); it never touches an operator's freeze or a bucket move's hold and sets or clears no `deleted_at`.
#[must_use]
pub fn audit(c: &Census<'_>, bucket: &Bucket, holds: &Holds) -> Audit {
    let mut out = Audit::default();
    if c.pending {
        return out;
    }
    let f = &c.facts;
    // the holds the drive's state implies, against the holds the bucket has
    let implied = [
        (
            Why::Unpaid,
            f.status == "read_only" || (f.status == "active" && f.lapsed()),
            "an unpaid hold on a drive that is paid",
        ),
        (
            Why::Archived,
            f.locked(),
            "a lock on a drive that is not locked",
        ),
        (
            Why::LockdownPending,
            f.lockdown_pending,
            "a lockdown notice on a drive that has none",
        ),
    ];
    for (why, implies, orphan) in implied {
        let has = holds.has(why.readonly());
        if implies && !has {
            out.repairs.push(Repair::Hold(why));
        } else if has && !implies {
            out.reports.push(Report::OrphanRestrict(orphan));
        }
    }
    // the ban
    match (f.ban, bucket.ban_until) {
        (Some(b), have) if have != Some(b.until.get()) => {
            out.repairs.push(Repair::Ban { until: b.until })
        }
        (None, Some(_)) => out
            .reports
            .push(Report::OrphanRestrict("a ban on a drive that has none")),
        _ => {}
    }
    if f.ban.is_some_and(|b| !b.locked) && !c.lock_due {
        out.reports.push(Report::BanUnscheduled);
    }
    // the lockdown clock: a bucket without the drive's clock is repaired, a clock the drive does not have is reported
    match (c.lockdown_until, bucket.lockdown_until) {
        (Some(t), have) if have.is_none_or(|h| h < t.get()) => {
            out.repairs.push(Repair::Lockdown { until: t })
        }
        (None, Some(h)) if h > f.now.get() => out.reports.push(Report::OrphanRestrict(
            "a lockdown on a drive that has none",
        )),
        _ => {}
    }
    out
}

#[cfg(test)]
#[path = "tests/bucket_tests.rs"]
mod tests;

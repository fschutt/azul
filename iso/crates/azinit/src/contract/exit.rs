//! How an s3d run ends, as init reads it (REVIEW28 B5-4, X-AR4-1; ARCH28 RF28 step 5). `azinit
//! s3d` returned 1 for every error: a node.toml that does not parse, a control plane that never
//! answered, a data directory that is not this node's and a panic alike, and init recorded every
//! exit in one `CrashWindow` and rolled the release back after five. The rollback is meant for a
//! release that crashes; an environment fault set it off too.
//!
//! The codes are sysexits(3): [`EX_SOFTWARE`] (70), [`EX_TEMPFAIL`] (75), [`EX_CONFIG`] (78).
//! [`ExitClass`] is what init makes of a code. The list of causes that exit 75 or 78 is short on
//! purpose: a release fault that returns one of them is not counted toward the crash-loop rollback.
//! What none of the exits can reach is the deadline of a pending release ([`PendingWatch`]): a
//! release kexec'd but not yet promoted that has not served for its soak within
//! [`pending_deadline`] of the hand-over is rolled back whatever it exits with, or whether it
//! exits at all (X-DELTA-NODE-INIT-5).

use std::time::{Duration, Instant};

use azlin_proto::units::Secs;

/// A fault of the release: a start step that hangs for ever (`s3d::StartWatch`) ends the process
/// with it. It counts toward init's rollback, and it is never 75: a start that hangs for ever is
/// the release's fault and has to reach the rollback (AR4 corrects verify-B7-2's 75).
pub const EX_SOFTWARE: i32 = 70;
/// The environment is not ready: the control plane never answered, the data directories are not
/// there (init starts s3d without one while no disk is mounted), not this node's or do not open, or
/// state the disks keep does not read (a marker, the audit mark, the Raft log's purge point, a state
/// file: an operator repairs it, and the release that meets it again fails the same way).
/// Restarting later may work; the release is not at fault.
pub const EX_TEMPFAIL: i32 = 75;
/// node.toml is wrong: it does not read or does not parse. (A wrong command line is a fault of
/// the release that built it, [`EX_FAILED`]: init makes the arguments.)
pub const EX_CONFIG: i32 = 78;
/// A program did not close its locks (the list of files and ports, or the filter of system calls), or
/// something stood open behind them. It has read nothing from outside and it does not go on. A fault
/// of the release: an update that loses the locks goes back by itself.
pub const EX_LOCKS: i32 = 77;
/// What every other error returns (an old s3d returns it for all of them): a fault of the release.
pub const EX_FAILED: i32 = 1;

/// What init makes of the exit of an s3d run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitClass {
    /// Exit 0: s3d ended on purpose.
    Clean,
    /// 75 or 78: a fault of the environment or the configuration. It restarts with its backoff and
    /// is said (`s3d-environment-exit`); it never counts toward a rollback.
    Environment,
    /// Anything else, a signal (none), [`EX_SOFTWARE`] and [`EX_LOCKS`] included: a fault of the release. It
    /// counts toward the crash loop that rolls the release back.
    ReleaseFault,
}

impl ExitClass {
    /// The class of an exit code (`None`: the process was killed by a signal).
    pub fn of(code: Option<i32>) -> ExitClass {
        match code {
            Some(0) => ExitClass::Clean,
            Some(EX_TEMPFAIL | EX_CONFIG) => ExitClass::Environment,
            _ => ExitClass::ReleaseFault,
        }
    }
}

/// Why the start of a program failed, when the cause has a code of its own: carried in the error
/// chain of the start, so `main` can turn it into the code init reads ([`code_of`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// node.toml is wrong, or there is none to run on: [`EX_CONFIG`].
    Config(String),
    /// The machine or the network is not as the node needs it: [`EX_TEMPFAIL`].
    Environment(String),
    /// The program could not close its locks: [`EX_LOCKS`].
    Locks(String),
}

impl Fault {
    /// A configuration fault as an error.
    pub fn config(why: impl std::fmt::Display) -> anyhow::Error {
        anyhow::Error::new(Fault::Config(why.to_string()))
    }

    /// An environment fault as an error.
    pub fn environment(why: impl std::fmt::Display) -> anyhow::Error {
        anyhow::Error::new(Fault::Environment(why.to_string()))
    }

    /// `err` (everything it says) as an environment fault.
    pub fn environment_err(err: anyhow::Error) -> anyhow::Error {
        Fault::environment(format!("{err:#}"))
    }

    /// Locks that do not close, as an error.
    pub fn locks(why: impl std::fmt::Display) -> anyhow::Error {
        anyhow::Error::new(Fault::Locks(why.to_string()))
    }

    /// The exit code of the fault.
    pub fn code(&self) -> i32 {
        match self {
            Fault::Config(_) => EX_CONFIG,
            Fault::Environment(_) => EX_TEMPFAIL,
            Fault::Locks(_) => EX_LOCKS,
        }
    }
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fault::Config(why) | Fault::Environment(why) | Fault::Locks(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Fault {}

/// The exit code of an error that ended a run: its [`Fault`]'s, else [`EX_FAILED`].
pub fn code_of(err: &anyhow::Error) -> i32 {
    err.chain()
        .find_map(|cause| cause.downcast_ref::<Fault>())
        .map_or(EX_FAILED, Fault::code)
}

/// How a run of a role ends: its code, or the error said on stderr and [`code_of`] it. The
/// binary's `main` ends every role through it, so the code init reads is this function's.
pub fn finish(result: anyhow::Result<i32>) -> i32 {
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("{}", error_line(&e));
            code_of(&e)
        }
    }
}

/// The line a role that ended in `e` says on stderr: `error: ` and the chain. init reads it as an
/// error of the child ([`crate::init::parse::s3d_level`]).
pub fn error_line(e: &anyhow::Error) -> String {
    format!("error: {e:#}")
}

/// How long one step of s3d's start may go without progress before s3d ends itself with
/// [`EX_SOFTWARE`] (`s3d::START_STEP_BUDGET` is this).
pub const START_STEP_BUDGET_SECS: Secs = Secs::mins(20);
/// How long s3d must have answered 200 without a break for init to promote a pending release,
/// when the kernel line (`azlin.soak`) says nothing.
pub const DEFAULT_SOAK: Secs = Secs::new(600);

/// How long after its hand-over a pending release has to have served for its soak, or it is rolled
/// back: twice the start step's budget (a start that made no progress ends itself after one budget
/// and its restart has one more) plus the soak itself - 50 minutes with the defaults. A release
/// whose s3d exits 75 or 78 at every start (a state file the new decoder rejects, no data
/// directory) or starts and answers 503 for ever is never a crash loop to the window below (75
/// and 78 are not counted, a live process does not exit), and before this deadline nothing
/// rolled it back at all: the cold-boot default stayed the old slot and nothing rebooted into it
/// (X-DELTA-NODE-INIT-5). The ceiling it implies: a release whose start needs longer than this,
/// progress or no progress, is not promoted - the old release is the one that serves.
pub const fn pending_deadline(soak: Secs) -> Secs {
    START_STEP_BUDGET_SECS
        .saturating_mul(2)
        .saturating_add(soak)
}

/// A release whose s3d fails this many starts ...
pub const CRASH_LOOP_STARTS: usize = 5;
/// ... within this long crash-loops: init rolls back to the other slot (`init::upgrade`).
pub const CRASH_LOOP_WINDOW_SECS: Secs = Secs::new(600);
/// A release whose start HANGS this many times ...
pub const HANG_STARTS: usize = 3;
/// ... within this long is given up in the same way. A hung start ends by itself only after the
/// start step's budget without progress (20 minutes, [`START_STEP_BUDGET_SECS`], exit [`EX_SOFTWARE`]) or by init's
/// liveness kill (three at most, then init is blind), so five of them never fit in the ten minutes
/// of [`CRASH_LOOP_WINDOW_SECS`]: a release that hangs was never rolled back (REVIEW28
/// X-DELTA-NODE-DATA-5). Three hangs are an hour of an unserved node at the least.
pub const HANG_WINDOW_SECS: Secs = Secs::hours(3);

/// The child's last failed starts, for the crash-loop check: init's reading of the exits of s3d.
/// Only a fault of the release counts ([`ExitClass::ReleaseFault`]); an exit of the environment
/// restarts s3d with its backoff and never rolls the release back (REVIEW28 B5-4).
#[derive(Debug, Default, Clone)]
pub struct CrashWindow {
    /// init's monotonic seconds of the last failed starts, oldest first, at most
    /// [`CRASH_LOOP_STARTS`]. The main loop rolls the release back when [`CrashWindow::count`]
    /// reaches that limit.
    failures: std::collections::VecDeque<Secs>,
    /// The last starts that HUNG (an exit [`EX_SOFTWARE`], or a kill by init's liveness probe),
    /// oldest first, at most [`HANG_STARTS`]: a second, longer window, since a hung start takes
    /// minutes to end ([`HANG_WINDOW_SECS`]).
    hangs: std::collections::VecDeque<Secs>,
}

impl CrashWindow {
    /// A failed start at `at`, counted as a fault of the release (a spawn that failed).
    pub fn record(&mut self, at: Secs) {
        self.failures.push_back(at);
        while self.failures.len() > CRASH_LOOP_STARTS {
            self.failures.pop_front();
        }
    }

    /// An exit of s3d at `at` with `code` (none: a signal). Whether it counted: only a fault of
    /// the release does. An exit [`EX_SOFTWARE`] is a start that hung and is recorded as one too.
    pub fn record_exit(&mut self, at: Secs, code: Option<i32>) -> bool {
        let counts = ExitClass::of(code) == ExitClass::ReleaseFault;
        if counts {
            self.record(at);
        }
        if code == Some(EX_SOFTWARE) {
            self.record_hang(at);
        }
        counts
    }

    /// A start that hung, ended at `at` (by its own watch, or by init's liveness kill).
    pub fn record_hang(&mut self, at: Secs) {
        self.hangs.push_back(at);
        while self.hangs.len() > HANG_STARTS {
            self.hangs.pop_front();
        }
    }

    /// The hung starts within [`HANG_WINDOW_SECS`] before `now`.
    pub fn hang_count(&self, now: Secs) -> usize {
        self.hangs
            .iter()
            .filter(|t| now.saturating_sub(**t) <= HANG_WINDOW_SECS)
            .count()
    }

    /// Whether the release crash-loops at `now` - [`CRASH_LOOP_STARTS`] failed starts within
    /// [`CRASH_LOOP_WINDOW_SECS`] ([`RollbackWhy::Crashes`]), or [`HANG_STARTS`] hung ones within
    /// [`HANG_WINDOW_SECS`] ([`RollbackWhy::Hangs`]) - and how many starts the rule counted. The main
    /// loop asks it ([`rollback_reason`]); `init::upgrade::rollback_decision` decides whether the
    /// slot is one to roll back.
    pub fn rollback_due(&self, now: Secs) -> Option<RollbackWhy> {
        let failed = self.count(now);
        if failed >= CRASH_LOOP_STARTS {
            return Some(RollbackWhy::Crashes(failed));
        }
        let hung = self.hang_count(now);
        (hung >= HANG_STARTS).then_some(RollbackWhy::Hangs(hung))
    }

    /// The failures within [`CRASH_LOOP_WINDOW_SECS`] before `now`.
    pub fn count(&self, now: Secs) -> usize {
        self.failures
            .iter()
            .filter(|t| now.saturating_sub(**t) <= CRASH_LOOP_WINDOW_SECS)
            .count()
    }
}

/// A release kexec'd and not promoted yet: the version, and how long s3d has to serve healthily
/// (`azlin.soak`) for the promotion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    /// The release.
    pub version: String,
    /// The soak.
    pub soak: Secs,
}

/// What the upgrade's bookkeeping ([`crate::init`]'s `after_boot`) found of the ESP's `pending` file
/// (X-DELTA-NODE3-5). Three answers, because the third is not the second: an unreadable file is not
/// "nothing is pending" - the answer was `None` once for the whole boot, so a release that was
/// pending ran with no deadline, no promotion thread and, since X-DELTA-NODE2-4, no pending word to
/// its Raft group, and the next power cut booted the old release over a log it cannot decode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bookkeeping {
    /// This boot's release is pending its promotion: its deadline is watched.
    Found(Pending),
    /// Nothing is pending: no promotion is recorded, the other slot came up (its record was cleared),
    /// or there is no ESP to record one on.
    Nothing,
    /// The ESP, or its `pending` file, did not read: whether this boot's release is pending is NOT
    /// known. It is asked again ([`BOOKKEEPING_RECHECK`]), and until it is known the node counts as
    /// pending for the word it tells its group ([`Upgrade::unknown`]): the safe side, which keeps
    /// entries of a newer format out of its log.
    Unknown,
}

/// Why a release is rolled back: what set the decision off, the first input of the one table
/// `init::upgrade::rollback_decision` decides from (ARCH29 C8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RollbackWhy {
    /// s3d fails its starts: this many within [`CRASH_LOOP_WINDOW_SECS`]
    /// ([`CrashWindow::rollback_due`]).
    Crashes(usize),
    /// s3d's start hangs: this many hung starts within [`HANG_WINDOW_SECS`]
    /// ([`CrashWindow::rollback_due`]).
    Hangs(usize),
    /// A pending release that has not served for its soak: `after` seconds since the hand-over,
    /// past the `deadline` ([`pending_deadline`]).
    NeverHealthy { after: Secs, deadline: Secs },
}

impl std::fmt::Display for RollbackWhy {
    /// What the log line of a rollback says happened.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RollbackWhy::Crashes(n) => write!(
                f,
                "s3d failed {n} starts within {} s",
                CRASH_LOOP_WINDOW_SECS.get()
            ),
            RollbackWhy::Hangs(n) => write!(
                f,
                "s3d's start hung {n} times within {} s",
                HANG_WINDOW_SECS.get()
            ),
            RollbackWhy::NeverHealthy { after, deadline } => write!(
                f,
                "s3d did not serve for its soak {} s after the hand-over (its deadline is {} s)",
                after.get(),
                deadline.get()
            ),
        }
    }
}

/// The main loop's watch over a pending release: it made its soak, or it is overdue. Kept in memory
/// by the loop; the promotion itself is the promotion thread's (`init::upgrade`).
#[derive(Debug, Clone)]
pub struct PendingWatch {
    soak: Secs,
    /// s3d has answered 200 for the soak once: the release is as good as promoted, and a later
    /// outage is the crash-loop rule's and the promoted release's rules, not this deadline's.
    made_soak: bool,
}

impl PendingWatch {
    /// The watch over `p`.
    pub fn new(p: &Pending) -> PendingWatch {
        PendingWatch {
            soak: p.soak,
            made_soak: false,
        }
    }

    /// Whether the pending release is overdue: `boot_age` is how long ago the hand-over was (the
    /// kernel's time since it started), `healthy_for` how long s3d has answered 200 without a
    /// break (none: it does not now). A release that served for its soak once is not overdue any
    /// more, whatever happens to it later.
    pub fn overdue(&mut self, boot_age: Secs, healthy_for: Option<Secs>) -> Option<RollbackWhy> {
        if self.made_soak {
            return None;
        }
        if healthy_for.is_some_and(|h| h >= self.soak) {
            self.made_soak = true;
            return None;
        }
        let deadline = pending_deadline(self.soak);
        (boot_age > deadline).then_some(RollbackWhy::NeverHealthy {
            after: boot_age,
            deadline,
        })
    }
}

/// Why the release is rolled back now, if it is - the decision the main loop makes at every pass:
/// s3d crash-looping first (the window's rule, `now` on init's monotonic clock), else a pending
/// release past its deadline (`boot_age` and `healthy_for` as [`PendingWatch::overdue`] takes them).
pub fn rollback_reason(
    crashes: Option<&CrashWindow>,
    pending: Option<&mut PendingWatch>,
    now: Secs,
    boot_age: Secs,
    healthy_for: Option<Secs>,
) -> Option<RollbackWhy> {
    crashes
        .and_then(|w| w.rollback_due(now))
        .or_else(|| pending.and_then(|w| w.overdue(boot_age, healthy_for)))
}

/// How long after a rollback was asked for the loop asks again: a rollback that answers "stay"
/// (nothing to roll back to, a quiet period after the last one, no record of the promotion) is not
/// the end of the matter - the quiet period passes, a node that crash-loops for a day is still
/// crash-looping - and a job that never answered must not hold the rollback off for ever either. The
/// facts are read from the ESP again each time, so a mark that changed is seen; the cost is a few
/// small reads on the worker and one line in the log. X-DELTA-NODE2-2: the answer of the first ask
/// used to be final for the life of the boot.
pub const ROLLBACK_RECHECK: Duration = Duration::from_secs(600);

/// How long after the bookkeeping answered [`Bookkeeping::Unknown`] the loop asks again. Not at every
/// pass: a pass is a few tenths of a second to five seconds, the bookkeeping comes before every other
/// disk job in the loop (the rollback, s3d's requests for mounts and formats, the reconcilers), and an
/// ESP that never reads would hold the one disk worker for itself for good (X-DELTA-NODE3-5).
pub const BOOKKEEPING_RECHECK: Duration = Duration::from_secs(30);

/// What the main loop keeps of the upgrade between its passes: the bookkeeping of the release this
/// boot runs, its watch while it is pending its promotion, and when the rollback was last asked for.
/// The loop's decisions about them are these methods, so the order they happen in is tested
/// (X-DELTA-NODE2-3, X-DELTA-NODE2-2).
#[derive(Debug)]
pub struct Upgrade {
    /// The upgrade's bookkeeping (`init::upgrade::after_boot`) was not taken by the worker yet.
    /// It is due from the loop's first pass, whatever s3d is doing: a pending release that never gets
    /// s3d started (a node.toml its parser refuses, a gate that does not open) still needs its
    /// deadline, and the deadline is built from what the bookkeeping reads (X-DELTA-NODE2-3).
    bookkeeping_due: bool,
    /// The release this boot runs while it is pending its promotion (the bookkeeping found it).
    watch: Option<PendingWatch>,
    /// The last bookkeeping could not tell whether a release is pending ([`Bookkeeping::Unknown`]):
    /// the node counts as pending until it can, and the bookkeeping is asked again.
    unknown: bool,
    /// Not before: when the bookkeeping is asked again after an unknown answer.
    bookkeeping_not_before: Option<Instant>,
    /// When the rollback job was last handed to the worker; none: never.
    rollback_asked_at: Option<Instant>,
}

impl Default for Upgrade {
    fn default() -> Upgrade {
        Upgrade::new()
    }
}

impl Upgrade {
    /// The state at the loop's first pass: the bookkeeping is due, nothing is watched.
    pub fn new() -> Upgrade {
        Upgrade {
            bookkeeping_due: true,
            watch: None,
            unknown: false,
            bookkeeping_not_before: None,
            rollback_asked_at: None,
        }
    }

    /// Whether the bookkeeping job is to be handed to the worker at `at`: it was never taken, or its last
    /// answer was [`Bookkeeping::Unknown`] and [`BOOKKEEPING_RECHECK`] has passed.
    pub fn bookkeeping_due(&self, at: Instant) -> bool {
        self.bookkeeping_due && self.bookkeeping_not_before.is_none_or(|t| at >= t)
    }

    /// The bookkeeping job was offered to the worker: whether it took it (a busy worker leaves it
    /// due for the next pass).
    pub fn bookkeeping_asked(&mut self, taken: bool) {
        if taken {
            self.bookkeeping_due = false;
        }
    }

    /// The bookkeeping's answer at `at`: the pending release this boot runs, whose deadline is watched
    /// from now; nothing pending; or not known, which leaves the bookkeeping due again after
    /// [`BOOKKEEPING_RECHECK`] and makes the node count as pending until it is.
    pub fn bookkeeping_done(&mut self, found: Bookkeeping, at: Instant) {
        match found {
            Bookkeeping::Found(p) => {
                self.watch = Some(PendingWatch::new(&p));
                self.unknown = false;
            }
            Bookkeeping::Nothing => self.unknown = false,
            Bookkeeping::Unknown => {
                self.unknown = true;
                self.bookkeeping_due = true;
                self.bookkeeping_not_before = Some(at + BOOKKEEPING_RECHECK);
            }
        }
    }

    /// Whether the last bookkeeping could not tell if this boot's release is pending: the node tells
    /// its group it is pending meanwhile (the status word init writes for s3d: `init::status`).
    pub fn unknown(&self) -> bool {
        self.unknown
    }

    /// Why the release is rolled back now, if it is and the loop may ask for it ([`rollback_reason`]
    /// at every pass: the watch learns that the release served its soak whether or not anyone asks).
    /// After an ask the loop waits [`ROLLBACK_RECHECK`] before it asks again, whatever the job
    /// answered. `crashes` is s3d's window of failed starts (none while s3d never started), `now` init's
    /// monotonic seconds, `boot_age` the kernel's time since it started, `healthy_for` how long s3d
    /// has answered 200 without a break, `at` the loop's clock.
    pub fn rollback_due(
        &mut self,
        crashes: Option<&CrashWindow>,
        now: Secs,
        boot_age: Secs,
        healthy_for: Option<Secs>,
        at: Instant,
    ) -> Option<RollbackWhy> {
        let why = rollback_reason(crashes, self.watch.as_mut(), now, boot_age, healthy_for)?;
        let waits = self
            .rollback_asked_at
            .is_some_and(|t| at.saturating_duration_since(t) < ROLLBACK_RECHECK);
        (!waits).then_some(why)
    }

    /// The rollback job was offered to the worker at `at`: whether it took it. A refused offer is
    /// made again at the next pass.
    pub fn rollback_asked(&mut self, taken: bool, at: Instant) {
        if taken {
            self.rollback_asked_at = Some(at);
        }
    }
}

/// How often init says - in its log and in its boot status - that it still has no node.toml
/// (X-NODE-INIT-AWAIT-1).
pub const CONFIG_WAIT_SAY: Secs = Secs::mins(10);

/// How long init waits for node.toml before it gives the boot up with a reboot. For all of it the
/// sources - the disks, and the metadata service once the network is up - are looked at again and
/// again (`init::config_source`): a medium that enumerates late, an ESP whose mount failed once or a
/// second volume that holds the file is found by the looks, and one that only a fresh boot finds is
/// found by the reboot. A node that has no node.toml for ever reboots every hour, in plain sight
/// (its phase, its log, its uptime), where it idled for ever with a boot status that said "kernel"
/// and nothing that told an operator what it waited for. The number is the owner's to change.
pub const CONFIG_WAIT_DEADLINE: Secs = Secs::hours(1);

/// What init does at one tick of its wait for node.toml ([`ConfigWait::at`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigStep {
    /// Nothing new: the wait goes on.
    Wait,
    /// Say that it is waiting and show it - the boot status's phase, one warning in the log - with how
    /// long it has waited.
    Say { waited: Secs },
    /// The deadline: the wait is over, the boot is given up with a reboot that looks again.
    GiveUp { waited: Secs },
}

impl ConfigStep {
    /// The words the log carries for this step; none for [`ConfigStep::Wait`].
    pub fn words(&self) -> Option<String> {
        match self {
            ConfigStep::Wait => None,
            ConfigStep::Say { waited } => Some(format!(
                "waiting for node.toml for {} min: it is looked for on every disk and, once the network is up, at the metadata service, again and again; the boot is given up with a reboot after {} min",
                waited.get() / 60,
                CONFIG_WAIT_DEADLINE.get() / 60
            )),
            ConfigStep::GiveUp { waited } => Some(format!(
                "no node.toml in {} min: the boot is given up and the node reboots to look again",
                waited.get() / 60
            )),
        }
    }
}

/// init's wait for node.toml, as a state: when it began and when it last said so. The decision of what
/// to do at each tick is [`ConfigWait::at`] - said at once (the phase and the warning are there from
/// the first pass), again every [`CONFIG_WAIT_SAY`], and over at [`CONFIG_WAIT_DEADLINE`] - so the
/// order is tested on the host and `init::await_config_from` only acts on it (X-NODE-INIT-AWAIT-1:
/// it waited for ever, with no state and no end).
#[derive(Debug)]
pub struct ConfigWait {
    began: Secs,
    said_at: Option<Secs>,
}

impl ConfigWait {
    /// The wait begins at `now` (init's monotonic clock).
    pub fn begin(now: Secs) -> ConfigWait {
        ConfigWait {
            began: now,
            said_at: None,
        }
    }

    /// What to do at `now`. A clock that is before the beginning (it is monotonic: this guards a
    /// misuse) is no wait yet.
    pub fn at(&mut self, now: Secs) -> ConfigStep {
        let waited = Secs::new(now.get().saturating_sub(self.began.get()));
        if waited >= CONFIG_WAIT_DEADLINE {
            return ConfigStep::GiveUp { waited };
        }
        let due = self
            .said_at
            .is_none_or(|t| now.get().saturating_sub(t.get()) >= CONFIG_WAIT_SAY.get());
        if due {
            self.said_at = Some(now);
            ConfigStep::Say { waited }
        } else {
            ConfigStep::Wait
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// X-NODE-INIT-AWAIT-1: init's wait for node.toml has a visible state and an end. It says so at once
    /// (the phase and the warning are there from the first pass, not after ten minutes of silence), again
    /// every ten minutes - with how long it has waited - and gives the boot up with a reboot an hour in; and
    /// it stays given up. The decision is this type's; `init::await_config_from` (Linux-only, one `match`
    /// in the closure `until_settled` calls between two looks) acts on it. The old wait had no state and no
    /// end: `until_settled` ticked for ever.
    #[test]
    fn x_node_init_await_1_the_wait_for_node_toml_says_so_and_ends_at_its_deadline() {
        let mut w = ConfigWait::begin(Secs::new(100));
        let secs = Secs::new;
        // said at the first tick, quiet between
        assert_eq!(w.at(secs(100)), ConfigStep::Say { waited: secs(0) });
        for t in [101, 250, 699] {
            assert_eq!(w.at(secs(t)), ConfigStep::Wait, "at {t}");
        }
        // again after ten minutes, and every ten minutes after that
        assert_eq!(w.at(secs(700)), ConfigStep::Say { waited: secs(600) });
        assert_eq!(w.at(secs(701)), ConfigStep::Wait);
        assert_eq!(w.at(secs(1300)), ConfigStep::Say { waited: secs(1200) });
        // a tick that comes late says it once, not once for each ten minutes it missed
        assert_eq!(w.at(secs(2500)), ConfigStep::Say { waited: secs(2400) });
        assert_eq!(w.at(secs(2501)), ConfigStep::Wait);
        // the deadline: an hour after the beginning, whatever was said last
        assert_eq!(
            w.at(secs(100 + CONFIG_WAIT_DEADLINE.get() - 1)),
            ConfigStep::Say { waited: secs(3599) }
        );
        let over = ConfigStep::GiveUp {
            waited: CONFIG_WAIT_DEADLINE,
        };
        assert_eq!(w.at(secs(100 + CONFIG_WAIT_DEADLINE.get())), over);
        assert_eq!(
            w.at(secs(100 + CONFIG_WAIT_DEADLINE.get() + 1)),
            ConfigStep::GiveUp {
                waited: secs(CONFIG_WAIT_DEADLINE.get() + 1)
            },
            "a given-up wait stays given up and counts on"
        );
        assert_eq!(
            w.at(secs(100_000)),
            ConfigStep::GiveUp {
                waited: secs(99_900)
            }
        );
        // the words: none for a wait that goes on, the minutes for the rest
        assert_eq!(ConfigStep::Wait.words(), None);
        let said = ConfigStep::Say { waited: secs(600) }.words().unwrap();
        assert!(said.contains("waiting for node.toml for 10 min"), "{said}");
        assert!(said.contains("after 60 min"), "{said}");
        let gave_up = over.words().unwrap();
        assert!(gave_up.contains("no node.toml in 60 min"), "{gave_up}");
        // a clock before the beginning is no wait yet
        let mut early = ConfigWait::begin(Secs::new(500));
        assert_eq!(early.at(secs(10)), ConfigStep::Say { waited: secs(0) });
    }

    /// A pending release as the bookkeeping reports it: v3, ten minutes of soak.
    fn pending_v3() -> Pending {
        Pending {
            version: "3.0.0".into(),
            soak: Secs::new(600),
        }
    }

    /// X-DELTA-NODE2-3: the pending release's deadline is built from what the upgrade's bookkeeping
    /// reads, and the loop asked for the bookkeeping only after it had started s3d. A release whose
    /// node.toml its parser refuses (the old release took it) never gets s3d started: no bookkeeping,
    /// no watch, no deadline, and the cold-boot default - the old release - is never rebooted into:
    /// one node of three dark until an operator resets it, the whole service on a one-node cluster.
    /// The loop's decisions, in the order its passes make them, with no s3d (no window of failed
    /// starts, no gate that opened): the bookkeeping is due at the FIRST pass, it reads the pending
    /// release, the 50-minute deadline passes and the rollback is due (init's decision for a pending
    /// slot, a reboot into the old default, is `init::upgrade`'s, tested there). RED by the fix
    /// reverted (the bookkeeping due only after s3d started): the first assertion fails.
    #[test]
    fn x_delta_node2_3_a_pending_release_whose_s3d_never_starts_is_rolled_back_at_its_deadline() {
        let mut up = Upgrade::new();
        let at = Instant::now();
        // the first pass: s3d is not started and cannot be (node = None); the worker is idle
        assert!(
            up.bookkeeping_due(at),
            "the bookkeeping waits for s3d to start: no pending release is ever read"
        );
        // a busy worker refuses it: still due at the next pass
        up.bookkeeping_asked(false);
        assert!(up.bookkeeping_due(at));
        up.bookkeeping_asked(true);
        assert!(!up.bookkeeping_due(at), "asked once");
        up.bookkeeping_done(Bookkeeping::Found(pending_v3()), at);
        // ten minutes in: nothing to roll back yet; no s3d means no window of failed starts
        let min = |m: u64| Secs::new(m * 60);
        assert_eq!(up.rollback_due(None, min(10), min(10), None, at), None);
        // fifty minutes and a second, s3d never served: the deadline
        let why = up
            .rollback_due(None, min(51), min(51), None, at)
            .expect("the pending release's deadline did not fire without s3d");
        assert!(matches!(why, RollbackWhy::NeverHealthy { .. }), "{why:?}");
        // nothing pending (the other slot came up, or no ESP): nothing to watch, no deadline
        let mut none = Upgrade::new();
        none.bookkeeping_asked(true);
        none.bookkeeping_done(Bookkeeping::Nothing, at);
        assert_eq!(none.rollback_due(None, min(90), min(90), None, at), None);
    }

    /// X-DELTA-NODE3-5: `after_boot` answered "nothing pending" when the ESP's `pending` file did not
    /// read (a FAT volume that fails one read at init's first pass) and the loop took the answer for the
    /// whole boot: the pending release ran with no deadline (no watch), no promotion thread (it was never
    /// promoted, the cold-boot default stayed the old release) and, since X-DELTA-NODE2-4, no pending
    /// word, so the node told its group it speaks protocol 7 and logged entries the old release cannot
    /// decode - and the next power cut booted that release over such a log. Now the answer has a third
    /// word: `Unknown` leaves the bookkeeping due (asked again after [`BOOKKEEPING_RECHECK`], not at every
    /// pass: it comes before every other disk job in the loop, and an ESP that never reads would hold the
    /// worker for itself), and the node counts as pending for the word it tells its group until it knows.
    /// The second look reads the file: the release is pending, its deadline is watched from then on.
    /// RED by the fix reverted (an unreadable file answered `Nothing`): the node does not count as pending.
    #[test]
    fn x_delta_node3_5_an_unreadable_pending_file_is_asked_again_and_counts_as_pending() {
        let t0 = Instant::now();
        let min = |m: u64| Secs::new(m * 60);
        let mut up = Upgrade::new();
        assert!(up.bookkeeping_due(t0), "due at the first pass");
        up.bookkeeping_asked(true);
        up.bookkeeping_done(Bookkeeping::Unknown, t0);
        assert!(
            up.unknown(),
            "an unreadable file was taken for nothing pending: the node tells its group protocol 7"
        );
        // not asked at every pass: the jobs behind it in the loop get the worker meanwhile
        assert!(!up.bookkeeping_due(t0), "asked again at once");
        assert!(!up.bookkeeping_due(t0 + BOOKKEEPING_RECHECK - Duration::from_secs(1)));
        // asked again once the recheck has passed; a busy worker refuses and it is offered at the next pass
        let later = t0 + BOOKKEEPING_RECHECK;
        assert!(up.bookkeeping_due(later), "never asked again");
        up.bookkeeping_asked(false);
        assert!(up.bookkeeping_due(later + Duration::from_secs(1)));
        // no deadline is armed while nothing is known: there is no release to watch
        assert_eq!(up.rollback_due(None, min(90), min(90), None, later), None);
        // taken, and the ESP reads again: the release is pending, the node is no longer "unknown"
        // (init's mark of the pending release now tells the word), and its deadline is watched
        up.bookkeeping_asked(true);
        up.bookkeeping_done(Bookkeeping::Found(pending_v3()), later);
        assert!(!up.unknown());
        assert!(!up.bookkeeping_due(later + BOOKKEEPING_RECHECK), "answered");
        assert!(matches!(
            up.rollback_due(None, min(51), min(51), None, later),
            Some(RollbackWhy::NeverHealthy { .. })
        ));
        // unknown at the first look and nothing pending at the second: counted pending until then only
        let mut other = Upgrade::new();
        other.bookkeeping_asked(true);
        other.bookkeeping_done(Bookkeeping::Unknown, t0);
        assert!(other.unknown());
        other.bookkeeping_asked(true);
        other.bookkeeping_done(Bookkeeping::Nothing, later);
        assert!(!other.unknown());
        assert!(!other.bookkeeping_due(later + BOOKKEEPING_RECHECK * 10));
        // unknown at every look: asked every recheck, for as long as it takes - never given up
        let mut never = Upgrade::new();
        for i in 0..5u32 {
            let at = t0 + BOOKKEEPING_RECHECK * i;
            assert!(never.bookkeeping_due(at), "look {i}");
            never.bookkeeping_asked(true);
            never.bookkeeping_done(Bookkeeping::Unknown, at);
            assert!(never.unknown(), "look {i}");
        }
    }

    /// X-DELTA-NODE2-2, the loop's half: `rolled_back = jobs.rollback(reason)` was true as soon as
    /// the job was ACCEPTED, so an answer of "stay" (a quiet period after the last rollback, no
    /// promotion record, nothing in the other slot) was final: the deadline and every later crash
    /// loop of the boot were never looked at again. The rollback is asked again after
    /// [`ROLLBACK_RECHECK`], whatever the job answered; a refused offer (the worker was busy) is made
    /// again at the next pass; and a job that never answers does not hold the rollback off for ever.
    /// RED by the fix reverted (the first offer a latch for the boot): the second ask never comes.
    #[test]
    fn x_delta_node2_2_a_rollback_that_stayed_is_asked_again_after_the_recheck() {
        let min = |m: u64| Secs::new(m * 60);
        let t0 = Instant::now();
        let mut up = Upgrade::new();
        up.bookkeeping_asked(true);
        up.bookkeeping_done(Bookkeeping::Found(pending_v3()), t0);
        assert!(
            up.rollback_due(None, min(51), min(51), None, t0).is_some(),
            "due at the deadline"
        );
        // the worker is busy: the offer is refused, and the next pass offers it again
        up.rollback_asked(false, t0);
        assert!(up.rollback_due(None, min(51), min(51), None, t0).is_some());
        // taken: the job answers "stay" some seconds later (the loop records nothing of it)
        up.rollback_asked(true, t0);
        let soon = t0 + Duration::from_secs(60);
        assert_eq!(
            up.rollback_due(None, min(52), min(52), None, soon),
            None,
            "asked again at every pass: a job on the worker and a log line four times a second"
        );
        let later = t0 + ROLLBACK_RECHECK;
        assert!(
            up.rollback_due(None, min(61), min(61), None, later)
                .is_some(),
            "a rollback that stayed is final for the boot"
        );
        // the same for the other cause: s3d's crash loop (five failed starts)
        let mut crashes = CrashWindow::default();
        for t in 0..5 {
            crashes.record_exit(Secs::new(100 + t), Some(EX_FAILED));
        }
        let mut loops = Upgrade::new();
        let why = loops.rollback_due(Some(&crashes), Secs::new(110), Secs::new(110), None, t0);
        assert_eq!(why, Some(RollbackWhy::Crashes(5)));
        loops.rollback_asked(true, t0);
        assert_eq!(
            loops.rollback_due(Some(&crashes), Secs::new(111), Secs::new(111), None, soon),
            None
        );
        assert!(loops
            .rollback_due(Some(&crashes), Secs::new(112), Secs::new(112), None, later)
            .is_some());
    }

    #[test]
    fn five_failed_starts_within_ten_minutes_are_a_crash_loop() {
        let mut w = CrashWindow::default();
        for t in [0, 60, 120, 180] {
            w.record(Secs::new(t));
        }
        assert_eq!(w.count(Secs::new(200)), 4);
        w.record(Secs::new(240));
        assert_eq!(w.count(Secs::new(250)), CRASH_LOOP_STARTS);
        assert_eq!(
            w.count(Secs::new(60 + CRASH_LOOP_WINDOW_SECS.get() + 1)),
            3,
            "older failures fall out of the window"
        );
        for t in 300..400 {
            w.record(Secs::new(t));
        }
        assert!(w.failures.len() <= CRASH_LOOP_STARTS, "bounded");
    }

    /// X-DELTA-NODE-INIT-5, through `rollback_reason`, the question the main loop asks at every
    /// pass: a pending release whose s3d exits 75 and 78 at every start (a state file the new
    /// decoder rejects, no data directory) is no crash loop to the window - those exits are not
    /// counted - and one that starts and answers 503 for ever has no exit to count; neither was
    /// ever rolled back, and the old slot stayed the cold-boot default with nothing to reboot into
    /// it. A pending release that has not served for its soak twice the start budget plus the soak
    /// after the hand-over (50 minutes) is rolled back; one that served for its soak once is not
    /// judged by the deadline again; and the crash-loop rule still goes first.
    #[test]
    fn x_delta_node_init_5_a_pending_release_that_never_serves_is_rolled_back_whatever_it_exits_with(
    ) {
        let min = |m: u64| Secs::new(m * 60);
        let pending = Pending {
            version: "2.0.0".into(),
            soak: DEFAULT_SOAK,
        };
        assert_eq!(
            pending_deadline(DEFAULT_SOAK),
            min(50),
            "2 x 20 min + the 10 min soak"
        );
        let now = |boot_age: Secs| boot_age; // init's clock and the kernel's start together
                                             // (a) s3d exits 75 and 78 by turns, thirty times in the first hour: the window never
                                             // counts one, and the deadline is the only way out
        let mut exits = CrashWindow::default();
        for i in 0..30u64 {
            let code = if i % 2 == 0 { EX_TEMPFAIL } else { EX_CONFIG };
            assert!(!exits.record_exit(Secs::new(i * 100), Some(code)));
        }
        assert_eq!(
            exits.rollback_due(min(49)),
            None,
            "environment exits are never a crash loop"
        );
        let mut watch = PendingWatch::new(&pending);
        let ask = |w: &mut PendingWatch, age: Secs, healthy: Option<Secs>| {
            rollback_reason(Some(&exits), Some(w), now(age), age, healthy)
        };
        assert_eq!(ask(&mut watch, min(49), None), None, "before the deadline");
        assert_eq!(ask(&mut watch, min(50), None), None, "at it: not yet past");
        assert_eq!(
            ask(&mut watch, min(50).saturating_add(Secs::new(1)), None),
            Some(RollbackWhy::NeverHealthy {
                after: min(50).saturating_add(Secs::new(1)),
                deadline: min(50)
            })
        );
        // (b) alive and answering 503: no exit at all, no window; the same
        let mut alive = PendingWatch::new(&pending);
        assert_eq!(
            rollback_reason(None, Some(&mut alive), min(30), min(30), None),
            None
        );
        assert!(matches!(
            rollback_reason(None, Some(&mut alive), min(51), min(51), None),
            Some(RollbackWhy::NeverHealthy { .. })
        ));
        // 200s that never add up to the soak (9 minutes, then 503, again and again) are not enough
        let mut flapping = PendingWatch::new(&pending);
        assert_eq!(flapping.overdue(min(20), Some(min(9))), None);
        assert!(flapping.overdue(min(51), Some(min(9))).is_some());
        // a release that served for its soak once is not judged by the deadline again: its later
        // outage is the crash-loop rule's (and, once promoted, the promoted release's rules)
        let mut served = PendingWatch::new(&pending);
        assert_eq!(served.overdue(min(15), Some(DEFAULT_SOAK)), None);
        assert_eq!(
            served.overdue(min(600), None),
            None,
            "ten hours later, down"
        );
        // a pending release before any s3d exists (no window yet) is watched all the same
        assert!(rollback_reason(
            None,
            Some(&mut PendingWatch::new(&pending)),
            min(60),
            min(60),
            None
        )
        .is_some());
        // no pending release: only the window speaks
        assert_eq!(
            rollback_reason(Some(&exits), None, min(600), min(600), None),
            None
        );
        let mut crashing = CrashWindow::default();
        for t in [0, 60, 120, 180, 240] {
            crashing.record_exit(Secs::new(t), Some(EX_FAILED));
        }
        let mut late = PendingWatch::new(&pending);
        assert_eq!(
            rollback_reason(
                Some(&crashing),
                Some(&mut late),
                Secs::new(250),
                min(60),
                None
            ),
            Some(RollbackWhy::Crashes(CRASH_LOOP_STARTS)),
            "a crash loop is the window's, even past the deadline"
        );
        // a longer soak (the kernel line asks for more) lengthens the deadline with it
        assert_eq!(pending_deadline(min(30)), min(70));
    }

    /// ARCH29 C8, the trigger half of the rollback table (the slot half is `init::upgrade`'s
    /// `rollback_decision`): what the main loop asks at every pass - the window's counts and, for a
    /// release not promoted yet, its age since the hand-over and its health - and the reason it comes
    /// to. Every row is a state of the loop; the soak is 10 minutes, so the deadline is 50.
    #[test]
    fn x_delta_node_init_5_c8_the_trigger_table_of_the_main_loop() {
        let min = |m: u64| Secs::new(m * 60);
        let pending = Pending {
            version: "2.0.0".into(),
            soak: DEFAULT_SOAK,
        };
        let nh = |age: u64| {
            Some(RollbackWhy::NeverHealthy {
                after: min(age),
                deadline: min(50),
            })
        };
        let now = min(120);
        let window = |failed: usize, hung: usize, environment: usize| {
            let mut w = CrashWindow::default();
            for i in 0..failed {
                w.record_exit(now.saturating_sub(Secs::new(i as u64)), Some(EX_FAILED));
            }
            for i in 0..hung {
                w.record_hang(now.saturating_sub(min(i as u64 + 1)));
            }
            for i in 0..environment {
                let code = if i % 2 == 0 { EX_TEMPFAIL } else { EX_CONFIG };
                w.record_exit(now.saturating_sub(Secs::new(i as u64)), Some(code));
            }
            w
        };
        let crashes = Some(RollbackWhy::Crashes(5));
        let hangs = Some(RollbackWhy::Hangs(3));
        #[rustfmt::skip]
        #[allow(clippy::type_complexity)]
        let table: Vec<(&str, usize, usize, usize, bool, u64, Option<u64>, Option<RollbackWhy>)> = vec![
            // what the row is,                          failed, hung, 75/78, pending?, minutes since the hand-over, minutes of 200s in a row, the reason
            ("quiet",                                       0,    0,    0,   false,    5,    None,    None),
            ("four failed starts",                          4,    0,    0,   false,    5,    None,    None),
            ("five failed starts",                          5,    0,    0,   false,    5,    None,    crashes),
            ("two hung starts",                             0,    2,    0,   false,   70,    None,    None),
            ("three hung starts",                           0,    3,    0,   false,   70,    None,    hangs),
            ("failed starts first",                         5,    3,    0,   false,   70,    None,    crashes),
            ("exits 75 and 78 are no loop",                 0,    0,   30,   false,   70,    None,    None),
            ("not pending, any age",                        0,    0,    0,   false,  600,    None,    None),
            ("pending, young",                              0,    0,    0,   true,    49,    None,    None),
            ("pending, at its deadline",                    0,    0,    0,   true,    50,    None,    None),
            ("pending, past it",                            0,    0,    0,   true,    51,    None,    nh(51)),
            ("pending, past it, 9 minutes of health",       0,    0,    0,   true,    51, Some(9),    nh(51)),
            ("pending, past it, the soak made",             0,    0,    0,   true,    51, Some(10),   None),
            ("pending, past it, exiting 75 and 78",         0,    0,   30,   true,    60,    None,    nh(60)),
            ("pending, past it, a crash loop",              5,    0,    0,   true,    60,    None,    crashes),
            ("pending, past it, hung starts",               0,    3,    0,   true,    60,    None,    hangs),
        ];
        for (what, failed, hung, environment, watched, age, healthy, want) in table {
            let w = window(failed, hung, environment);
            let mut watch = PendingWatch::new(&pending);
            let got = rollback_reason(
                Some(&w),
                watched.then_some(&mut watch),
                now,
                min(age),
                healthy.map(min),
            );
            assert_eq!(got, want, "{what}");
        }
        // no s3d yet (no window): a pending release is watched all the same; nothing pending, nothing
        let mut watch = PendingWatch::new(&pending);
        assert_eq!(
            rollback_reason(None, Some(&mut watch), now, min(51), None),
            nh(51)
        );
        assert_eq!(rollback_reason(None, None, now, min(600), None), None);
    }

    /// What the log line of a rollback says happened: the three causes in words, each with the window
    /// it was counted in (a hang was "failed 3 starts" before, which is not what three hours of
    /// hung starts are).
    #[test]
    fn x_delta_node_init_5_c8_a_rollback_says_what_set_it_off() {
        assert_eq!(
            RollbackWhy::Crashes(5).to_string(),
            "s3d failed 5 starts within 600 s"
        );
        assert_eq!(
            RollbackWhy::Hangs(3).to_string(),
            "s3d's start hung 3 times within 10800 s"
        );
        let never = RollbackWhy::NeverHealthy {
            after: Secs::new(3060),
            deadline: Secs::new(3000),
        };
        assert_eq!(
            never.to_string(),
            "s3d did not serve for its soak 3060 s after the hand-over (its deadline is 3000 s)"
        );
    }

    /// REVIEW28 X-DELTA-NODE-DATA-5, through the question the main loop asks: a start that hangs
    /// ends the process after its 20-minute budget (exit 70), so the failures sit 20 minutes apart
    /// and never five in ten minutes - the rollback of a release that hangs was gone. Three hung
    /// starts within three hours are a crash loop now; two are not; one that is older than the
    /// window is not counted; and failed starts that did not hang keep the old rule.
    #[test]
    fn x_delta_node_data_5_three_hung_starts_in_three_hours_roll_a_release_back() {
        let min = |m: u64| Secs::new(m * 60);
        let mut w = CrashWindow::default();
        // a start that hangs: the watch ends it at 20 minutes, the restart waits 2 s, the next hangs
        assert!(
            w.record_exit(min(20), Some(EX_SOFTWARE)),
            "a fault of the release"
        );
        assert_eq!(w.rollback_due(min(20)), None, "one hang");
        w.record_exit(min(40), Some(EX_SOFTWARE));
        assert_eq!(w.count(min(40)), 1, "the ten-minute window never sees two");
        assert_eq!(w.rollback_due(min(40)), None, "two hangs");
        w.record_exit(min(60), Some(EX_SOFTWARE));
        assert_eq!(w.count(min(60)), 1, "...and still not five");
        assert_eq!(
            w.rollback_due(min(60)),
            Some(RollbackWhy::Hangs(3)),
            "three hangs in an hour"
        );
        // the first of three is older than three hours
        assert_eq!(
            w.rollback_due(
                min(20)
                    .saturating_add(HANG_WINDOW_SECS)
                    .saturating_add(Secs::new(1))
            ),
            None
        );
        // exits that are no hang do not feed it
        let mut other = CrashWindow::default();
        for (i, code) in [Some(EX_FAILED), None, Some(EX_FAILED), None]
            .into_iter()
            .enumerate()
        {
            other.record_exit(min(20 * (i as u64 + 1)), code);
        }
        assert_eq!(other.hang_count(min(80)), 0);
        assert_eq!(
            other.rollback_due(min(80)),
            None,
            "four failures an hour: not a loop"
        );
        // the old rule is unchanged: five failed starts in ten minutes
        let mut quick = CrashWindow::default();
        for t in [0, 60, 120, 180, 240] {
            quick.record_exit(Secs::new(t), Some(EX_FAILED));
        }
        assert_eq!(
            quick.rollback_due(Secs::new(250)),
            Some(RollbackWhy::Crashes(CRASH_LOOP_STARTS))
        );
        // hangs from liveness kills (a signal, recorded as a hang by the supervisor) count alike
        let mut killed = CrashWindow::default();
        for m in [1, 3, 7] {
            killed.record_exit(min(m), None);
            killed.record_hang(min(m));
        }
        assert_eq!(
            killed.rollback_due(min(8)),
            Some(RollbackWhy::Hangs(3)),
            "three kills of a hung start"
        );
        // bounded
        for m in 100..200 {
            killed.record_hang(min(m));
        }
        assert!(killed.hangs.len() <= HANG_STARTS);
    }
}

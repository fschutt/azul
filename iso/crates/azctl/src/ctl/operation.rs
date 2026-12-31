//! One destructive run at a time, and the proof that it is still the one (ARCH28 RF22, AR1-1;
//! REVIEW28 C1-1, C1-6, X-AR1-7).
//!
//! A long run that changes things - a node provision, a node move, a site drain, a node replace,
//! a bucket move - holds a lease of the control database for its whole length, so two operators,
//! or a run beside the remains of a crashed one, never interleave their steps. Before this module
//! five of the long commands took none, and the ones that did judged it by a flag a background
//! task set: a run that stalled (a closed laptop) for longer than its lease still believed it held
//! it, and its cleanup deleted what the run that took over had made.
//!
//! - [`OpKind`] names the kinds of run, and with a target the lease (`node-provision:n7`); the
//!   command table's `lease` column ([`super::command_spec`]) names the same kinds.
//! - [`Operation::begin`] takes the lease and renews it in the background. A command's lease is
//!   taken by its ADMISSION, before its arm runs ([`super::command_spec::Admitted`], ARCH29 C5b):
//!   the arm is handed the run (`Admitted::op`) and the one who admitted it gives the lease back
//!   when the run is over, whatever the run came to. A command that another command runs inside
//!   itself (`site drain` moves buckets, `overflow up` provisions nodes, a replace re-keys blocks),
//!   or that a harness runs as a function, takes the lease of THAT command's row through
//!   [`super::command_spec::within`]. Nothing else calls `begin`: no arm, no library function
//!   (`operation_tests::arch29_c5b_no_lease_is_begun_outside_operation_and_the_admission`).
//!   [`Operation::still`] is the cheap question a loop asks between its steps: the renewal has not
//!   seen the lease taken, and the run was not stalled for longer than the lease lasts, by the
//!   wall clock (a stall is time the monotonic clock may not count).
//! - [`Operation::own`] is the proof a destructive step takes ([`Owned`]): one transaction that
//!   reads the lease row, by the database's clock, and the checks the step names (the row it
//!   deletes under still names the source, the knob is still the one this run wrote). A failed
//!   read is a loss too: nothing is deleted on a guess.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;

use azinit::util::http::ControlClient;
use azlin_proto::hrana::{Check, Tx, TxError};
use azlin_proto::lease::{self, Lease, Taken};
use azlin_proto::units::{OperatorClock, Secs, UnixSecs};

use super::control::Ctl;
use super::out;

/// The kinds of run, declared once: the enum and [`OpKind::ALL`] come out of the same list, so a
/// kind cannot be in the one and missing from the other (X-DELTA-STRUCT-KIT-12: `ALL` was a second
/// list beside the enum, and the test that said it failed while `ALL` lacked a kind compared `ALL`
/// with the places it was listed at itself, so a ninth kind that nobody added to `ALL` passed).
macro_rules! op_kinds {
    ($($(#[$doc:meta])* $kind:ident,)*) => {
        /// What a run is, for the lease it holds. Every kind of run the command table names a lease
        /// for (`command_spec::COMMANDS`,
        /// `operation_tests::every_kind_of_run_is_a_lease_of_the_command_table`).
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum OpKind {
            $($(#[$doc])* $kind,)*
        }

        impl OpKind {
            /// Every kind, in the order of the enum: the one list [`OpKind::of_lease`] (the
            /// admission that takes a row's lease by its name) and the tests' `ALL` both read.
            const EVERY: [OpKind; [$(OpKind::$kind),*].len()] = [$(OpKind::$kind),*];

            /// Every kind, in the order of the enum. The cut matrices and the leases of the command
            /// table are keyed by it (`rf5_gate_tests::every_kind_of_run_has_a_cut_row`): a new kind
            /// reaches them here.
            #[cfg(test)]
            pub const ALL: [OpKind; [$(OpKind::$kind),*].len()] = OpKind::EVERY;
        }
    };
}

op_kinds! {
    /// `bucket move`: the copy passes, the switch, the sweep, the cleanup.
    BucketMove,
    /// `node replace`: the old node leaves, the new one is provisioned.
    NodeReplace,
    /// `node provision` and `node move`: a node set up on a server (a move is the same node
    /// set up on another), keyed by the node's name.
    NodeProvision,
    /// `site drain`.
    SiteDrain,
    /// `secrets rotate token-master`, and the finish of one that was interrupted: one rotation at
    /// a time for the environment (no target).
    TokenMaster,
    /// `rollout start` and `rollback` (which pre-empts it): one at a time for the environment (no
    /// target). It excludes [`OpKind::TokenMaster`]: a rollout signs every row the nodes trust
    /// with the keychain's generation, and a rotation that retires a generation meanwhile would
    /// leave rows signed by the one it retires.
    Rollout,
    /// `block rekey`: the block's new key, keyed by the block's name.
    BlockRekey,
    /// `backup restore` (the control database), `offsite restore` (a server from the copy), and `meta skip` and `meta retry` (the log of
    /// a cluster goes on): keyed by what is restored (`database`, `server:<name>`, `log:<cluster>`).
    Restore,
}

impl OpKind {
    /// The lease's name before its target: the `lease` of the commands that take it
    /// ([`super::command_spec::CommandSpec::lease`]).
    #[must_use]
    pub const fn lease_name(self) -> &'static str {
        match self {
            OpKind::BucketMove => "bucket-move",
            OpKind::NodeReplace => "node-replace",
            OpKind::NodeProvision => "node-provision",
            OpKind::SiteDrain => "site-drain",
            OpKind::TokenMaster => "token-master",
            OpKind::Rollout => "rollout",
            OpKind::BlockRekey => "block-rekey",
            OpKind::Restore => "restore",
        }
    }

    /// How long the lease lasts without a renewal: a crashed run's ends then.
    #[must_use]
    pub const fn ttl(self) -> Secs {
        match self {
            OpKind::BucketMove | OpKind::BlockRekey => Secs::mins(15),
            OpKind::NodeReplace
            | OpKind::NodeProvision
            | OpKind::SiteDrain
            | OpKind::TokenMaster
            | OpKind::Rollout
            | OpKind::Restore => Secs::mins(30),
        }
    }

    /// Whether a run of this kind may take the lease over from the run that holds it
    /// ([`Operation::begin_preempting`]): a `rollback` is the way out of a rollout that goes wrong,
    /// and does not wait for it.
    #[must_use]
    pub const fn preempts(self) -> bool {
        matches!(self, OpKind::Rollout)
    }

    /// The kinds that must not run beside this one, whatever their targets: a run of this kind
    /// refuses to start while the lease of one of them is held, and the other way round.
    #[must_use]
    pub const fn excludes(self) -> &'static [OpKind] {
        match self {
            OpKind::TokenMaster => &[OpKind::Rollout],
            OpKind::Rollout => &[OpKind::TokenMaster],
            _ => &[],
        }
    }

    /// The lease of this kind on `target` (`bucket-move:d-x`, `node-provision:n7`); a kind with no
    /// target (`token-master`, `rollout`) is its bare name.
    #[must_use]
    pub fn lease_for(self, target: &str) -> String {
        if target.is_empty() {
            self.lease_name().to_string()
        } else {
            format!("{}:{target}", self.lease_name())
        }
    }

    /// The kind whose lease is called `name` (`bucket-move`): how the `lease` column of the command
    /// table ([`super::command_spec::CommandSpec::lease`]) reaches the kind that holds it. `None`
    /// for a name that is no kind: the table names a lease nothing can take.
    #[must_use]
    pub fn of_lease(name: &str) -> Option<OpKind> {
        OpKind::EVERY.into_iter().find(|k| k.lease_name() == name)
    }
}

/// Why a run can no longer say it holds its lease. Every one stops the run before its next
/// destructive step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lost {
    /// Another run holds the lease now (it ended while this one stalled, and the other took it).
    Taken(String),
    /// This run was stopped for longer than its lease lasts (the computer slept, the process was
    /// suspended): another run may have taken the lease and finished, so this one stops.
    Stalled(String),
    /// A condition the step rests on does not hold any more (what the caller's check said).
    Changed(String),
    /// The database did not answer: whether the run still owns what it is about to change is not
    /// known, and nothing is changed on a guess.
    Unknown(String),
}

impl std::fmt::Display for Lost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Lost::Taken(lease) => write!(
                f,
                "{lease} is held by another run now: this run stops, it changes nothing more"
            ),
            Lost::Stalled(lease) => write!(
                f,
                "this run was stopped for longer than its lease on {lease} lasts: it stops, it changes nothing more"
            ),
            Lost::Changed(why) => write!(f, "changed meanwhile: {why}"),
            Lost::Unknown(why) => write!(
                f,
                "could not tell whether the run still owns what it changes ({why}): it stops"
            ),
        }
    }
}

impl std::error::Error for Lost {}

/// What the lease check of [`Operation::own`] says when the lease is not this run's.
const NOT_OURS: &str = "the lease is not this run's any more";

/// A run that holds its lease. Renewed in the background every third of its time; ended with
/// [`Operation::end`] whatever the outcome, and by its drop when the run is cut short.
pub struct Operation {
    kind: OpKind,
    name: String,
    lease: Lease,
    db: ControlClient,
    ttl: Secs,
    /// A renewal found the lease taken by another run.
    gone: Arc<AtomicBool>,
    /// The last renewal that landed, in seconds on this computer's wall clock
    /// ([`OperatorClock`]): the stall is judged against the same clock, never the database's.
    renewed: Arc<AtomicI64>,
    renewal: tokio::task::JoinHandle<()>,
}

fn operator_now() -> UnixSecs<OperatorClock> {
    UnixSecs::new(azinit::util::now())
}

impl Operation {
    /// Takes the lease of `kind` on `target` for this run.
    ///
    /// # Errors
    /// Refused (`refused`) while another run holds it, with who and until when; the database's
    /// own error when the lease cannot be read.
    pub async fn begin(ctl: &Ctl, kind: OpKind, target: &str) -> anyhow::Result<Operation> {
        let name = kind.lease_for(target);
        let ttl = kind.ttl();
        let holder = lease::holder(&super::control::operator());
        let op = match lease::take(&ctl.client, &name, &holder, ttl.to_i64()).await? {
            Taken::Ours(l) => Operation::keep(kind, name, l, ctl.client.clone(), ttl),
            Taken::Held { holder, until } => {
                return Err(out::err(
                    out::REFUSED,
                    format!(
                        "{name} is held by another run ({holder}) until {}: let it finish, or run this again after that time (a crashed run's lease ends there)",
                        azlin_proto::time::rfc3339(until)
                    ),
                ))
            }
        };
        op.refuse_beside_excluded(ctl).await?;
        Ok(op)
    }

    /// [`Operation::begin`] that takes the lease over from the run that holds it, for a kind that
    /// [`OpKind::preempts`] (a `rollback` does not wait for the rollout it is the way out of): the
    /// run that held it finds the lease taken at its next proof ([`Operation::own`]) and stops,
    /// and its background renewal finds it at its next turn.
    ///
    /// # Errors
    /// The kind does not pre-empt; the database's own error; an excluded kind's lease is held.
    pub async fn begin_preempting(
        ctl: &Ctl,
        kind: OpKind,
        target: &str,
    ) -> anyhow::Result<Operation> {
        anyhow::ensure!(
            kind.preempts(),
            "{} does not pre-empt a run that holds its lease",
            kind.lease_name()
        );
        let name = kind.lease_for(target);
        let ttl = kind.ttl();
        let holder = lease::holder(&super::control::operator());
        let now = azlin_proto::control::DB_NOW_SQL;
        ctl.client
            .execute(
                &format!(
                    "insert into leases(name, holder, until, taken_at) values(?, ?, {now} + ?, {now}) \
                     on conflict(name) do update set holder = excluded.holder, until = excluded.until, taken_at = excluded.taken_at"
                ),
                azlin_proto::args![name.as_str(), holder.as_str(), ttl.to_i64()],
            )
            .await?;
        let l = Lease {
            name: name.clone(),
            holder,
        };
        let op = Operation::keep(kind, name, l, ctl.client.clone(), ttl);
        op.refuse_beside_excluded(ctl).await?;
        Ok(op)
    }

    /// [`Operation::begin`] in a database that has a schema, and no lease at all in one that has
    /// none: the disaster restore goes into a new, empty database, which has no `leases` table to
    /// take the lease in, and nothing else runs against a database with no tables, so there is
    /// nothing to exclude (`backup restore`, [`super::command_spec::LeaseMode::AdmissionIfSetUp`]).
    /// `None` is that and nothing else: a database that cannot say whether it has the table is an
    /// error.
    ///
    /// # Errors
    /// The database cannot be asked; otherwise as [`Operation::begin`].
    pub async fn begin_if_set_up(
        ctl: &Ctl,
        kind: OpKind,
        target: &str,
    ) -> anyhow::Result<Option<Operation>> {
        let has_leases = ctl
            .client
            .query(
                "select count(*) as n from sqlite_master where type = 'table' and name = 'leases'",
                vec![],
            )
            .await?
            .first()
            .is_some_and(|r| r.i64("n") > 0);
        if !has_leases {
            return Ok(None);
        }
        Operation::begin(ctl, kind, target).await.map(Some)
    }

    /// Refuses (and gives this run's lease back) while the lease of a kind this one excludes is
    /// held, by the database's clock. Taken first and looked at second: of two runs that start at
    /// once, at least one sees the other's lease.
    async fn refuse_beside_excluded(&self, ctl: &Ctl) -> anyhow::Result<()> {
        for other in self.kind.excludes() {
            let prefix = format!("{}%", other.lease_name());
            let held = ctl
                .client
                .query(
                    &format!(
                        "select name, holder, until from leases where name like ? and until >= {} limit 1",
                        azlin_proto::control::DB_NOW_SQL
                    ),
                    azlin_proto::args![prefix.as_str()],
                )
                .await;
            let held = match held {
                Ok(rows) => rows
                    .first()
                    .map(|r| (r.str("name"), r.str("holder"), r.i64("until"))),
                Err(e) => {
                    self.end_ref().await;
                    return Err(e.into());
                }
            };
            if let Some((name, holder, until)) = held {
                self.end_ref().await;
                return Err(out::err(
                    out::REFUSED,
                    format!(
                        "{name} is held by another run ({holder}) until {}: a {} does not run beside it (let it finish, or run this again after that time)",
                        azlin_proto::time::rfc3339(until),
                        self.kind.lease_name()
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Gives the lease up without consuming the run (the refusal of [`Operation::begin`]).
    async fn end_ref(&self) {
        self.renewal.abort();
        let _ = self.lease.release(&self.db).await;
    }

    fn keep(kind: OpKind, name: String, lease: Lease, db: ControlClient, ttl: Secs) -> Operation {
        let gone = Arc::new(AtomicBool::new(false));
        let renewed = Arc::new(AtomicI64::new(operator_now().get()));
        let every = std::time::Duration::from_secs((ttl.get() / 3).max(1));
        let (l, d, g, r) = (lease.clone(), db.clone(), gone.clone(), renewed.clone());
        let renewal = tokio::spawn(async move {
            loop {
                tokio::time::sleep(every).await;
                match l.renew(&d, ttl.to_i64()).await {
                    Ok(true) => r.store(operator_now().get(), Ordering::SeqCst),
                    // another run took it after it ended: this run's writes stop
                    Ok(false) => {
                        g.store(true, Ordering::SeqCst);
                        return;
                    }
                    // the database did not answer: the next turn asks again, and the time since
                    // the last renewal that landed is what `still` judges
                    Err(_) => {}
                }
            }
        });
        Operation {
            kind,
            name,
            lease,
            db,
            ttl,
            gone,
            renewed,
            renewal,
        }
    }

    /// The lease's name.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// The check that the lease is this run's now, by the database's clock, for a write of the
    /// run's own transaction.
    #[must_use]
    pub fn held(&self) -> Check {
        self.lease.held()
    }

    /// Whether the run may go on, without asking the database: no renewal saw the lease taken,
    /// and the last renewal that landed is younger than the lease lasts. A run stopped for longer
    /// than that (the computer slept) is lost even before its renewal could say so, and a clock
    /// that stepped back past the last renewal is not trusted either.
    ///
    /// # Errors
    /// [`Lost::Taken`] or [`Lost::Stalled`].
    pub fn still(&self) -> Result<(), Lost> {
        if self.gone.load(Ordering::SeqCst) {
            return Err(Lost::Taken(self.name.clone()));
        }
        let last = UnixSecs::<OperatorClock>::new(self.renewed.load(Ordering::SeqCst));
        match operator_now().since(last) {
            Some(age) if age < self.ttl => Ok(()),
            _ => Err(Lost::Stalled(self.name.clone())),
        }
    }

    /// [`Operation::still`] and [`crate::ctx::checkpoint`] in one: the place a step ends and the
    /// next, destructive one begins. The run goes on only while the lease is its own and nobody
    /// asked it to stop (REVIEW28 RF22, RF31).
    ///
    /// # Errors
    /// The lease was lost, or the run was cancelled.
    pub fn checkpoint(&self) -> anyhow::Result<()> {
        self.still()?;
        crate::ctx::checkpoint()
    }

    /// The proof a destructive step takes: one transaction that reads the lease row (this run's
    /// holder, not ended, by the database's clock) and each of `checks` (a condition, and what is
    /// said when it does not hold), writing nothing. Nothing destructive happens on any other
    /// answer than `Ok`, a failed read included.
    ///
    /// # Errors
    /// [`Lost`], by what did not hold.
    pub async fn own<'a>(
        &'a self,
        ctl: &Ctl,
        checks: Vec<(Check, String)>,
    ) -> Result<Owned<'a>, Lost> {
        self.still()?;
        let mut tx = Tx::new();
        tx.check(self.lease.held(), NOT_OURS);
        for (check, why) in checks {
            tx.check(check, why);
        }
        match ctl.client.commit(&tx).await {
            Ok(_) => Ok(Owned { op: self }),
            Err(TxError::Refused(why)) if why == NOT_OURS => Err(Lost::Taken(self.name.clone())),
            Err(TxError::Refused(why)) => Err(Lost::Changed(why)),
            Err(TxError::Failed(e)) => Err(Lost::Unknown(e.to_string())),
        }
    }

    /// Gives the lease up (only this run's: one another run took over stays) and stops renewing
    /// it. A lease that cannot be given back ends by itself. Production gives a run's lease back
    /// through [`super::command_spec::Admitted::end`]; the tests that begin a run of their own end it
    /// here.
    #[cfg(test)]
    pub async fn end(self) {
        self.release().await;
    }

    /// [`Operation::end`] of a run that is held by reference: the admission hands its lease to the
    /// arm as `&Operation` and gives it back itself, once, when the run is over
    /// ([`super::command_spec::Admitted::end`]).
    pub(super) async fn release(&self) {
        self.renewal.abort();
        if let Err(e) = self.lease.release(&self.db).await {
            say!(
                "  the lease {} could not be given back ({e}): it ends by itself",
                self.name
            );
        }
    }

    /// The renewal lagging behind by `by`, for a test of the stall.
    #[cfg(test)]
    pub(crate) fn stalled_for_test(&self, by: Secs) {
        let back = operator_now().minus(by).get();
        self.renewed.store(back, Ordering::SeqCst);
    }
}

impl Drop for Operation {
    fn drop(&mut self) {
        self.renewal.abort();
    }
}

/// The lease a run that always holds one is handed, or the refusal of a run that holds none: its
/// row names a lease and its admission took none (a plan reaches no such function), so it does not
/// run without it.
///
/// # Errors
/// `op` is none.
pub(super) fn require(op: Option<&Operation>) -> anyhow::Result<&Operation> {
    op.ok_or_else(|| {
        out::err(
            out::FAILED,
            "this run holds no lease, and the command needs the one its row names in the command table (ctl/command_spec.rs): nothing was changed",
        )
    })
}

/// [`Operation::checkpoint`] of a run that holds one; a plan holds no lease and still honours
/// the cancel.
///
/// # Errors
/// The loss of the lease, in words, or the cancel.
pub fn checkpoint(op: Option<&Operation>) -> anyhow::Result<()> {
    match op {
        Some(op) => op.checkpoint(),
        None => crate::ctx::checkpoint(),
    }
}

/// The proof that a destructive step runs under the lease of the run that makes it, and that what
/// it rests on held a moment ago ([`Operation::own`]). Private fields, not `Clone`, no serde: a
/// function that takes `&Owned` cannot be called without one (`delete_all`).
#[derive(Debug)]
pub struct Owned<'a> {
    op: &'a Operation,
}

impl Owned<'_> {
    /// The proof again, on what the database says now: the lease row and `checks`. Asked before
    /// each batch of a destructive step that has many (`delete_all` deletes a hundred keys at a
    /// time), so a run that lost the lease between two batches deletes no further batch.
    ///
    /// # Errors
    /// [`Lost`], as [`Operation::own`].
    pub async fn reprove(&self, ctl: &Ctl, checks: Vec<(Check, String)>) -> Result<(), Lost> {
        self.op.own(ctl, checks).await.map(|_| ())
    }
}

impl std::fmt::Debug for Operation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Operation")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
#[path = "operation_tests.rs"]
mod tests;

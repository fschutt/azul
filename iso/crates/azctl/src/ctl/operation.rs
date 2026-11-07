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
//! - [`Operation::begin`] takes the lease and renews it in the background.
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

/// What a run is, for the lease it holds. The kinds of the commands that have moved to
/// [`Operation`]; the token master's rotation, release rollouts and rollbacks, block rekeys and
/// restores add theirs when their lanes do (the command table already names their leases:
/// `operation_tests::LEASES_NOT_YET_MOVED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpKind {
    /// `bucket move`: the copy passes, the switch, the sweep, the cleanup.
    BucketMove,
    /// `node replace`: the old node leaves, the new one is provisioned.
    NodeReplace,
    /// `node provision` and `node move`: a node set up on a server (a move is the same node
    /// set up on another), keyed by the node's name.
    NodeProvision,
    /// `site drain`.
    SiteDrain,
}

impl OpKind {
    /// Every kind.
    #[cfg(test)]
    pub const ALL: [OpKind; 4] = [
        OpKind::BucketMove,
        OpKind::NodeReplace,
        OpKind::NodeProvision,
        OpKind::SiteDrain,
    ];

    /// The lease's name before its target: the `lease` of the commands that take it
    /// ([`super::command_spec::CommandSpec::lease`]).
    #[must_use]
    pub const fn lease_name(self) -> &'static str {
        match self {
            OpKind::BucketMove => "bucket-move",
            OpKind::NodeReplace => "node-replace",
            OpKind::NodeProvision => "node-provision",
            OpKind::SiteDrain => "site-drain",
        }
    }

    /// How long the lease lasts without a renewal: a crashed run's ends then.
    #[must_use]
    pub const fn ttl(self) -> Secs {
        match self {
            OpKind::BucketMove => Secs::mins(15),
            OpKind::NodeReplace | OpKind::NodeProvision | OpKind::SiteDrain => Secs::mins(30),
        }
    }

    /// The lease of this kind on `target` (`bucket-move:d-x`, `node-provision:n7`).
    #[must_use]
    pub fn lease_for(self, target: &str) -> String {
        format!("{}:{target}", self.lease_name())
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
        let holder = lease::holder(&super::drives::operator());
        match lease::take(&ctl.client, &name, &holder, ttl.to_i64()).await? {
            Taken::Ours(l) => Ok(Operation::keep(kind, name, l, ctl.client.clone(), ttl)),
            Taken::Held { holder, until } => Err(out::err(
                out::REFUSED,
                format!(
                    "{name} is held by another run ({holder}) until {}: let it finish, or run this again after that time (a crashed run's lease ends there)",
                    azlin_proto::time::rfc3339(until)
                ),
            )),
        }
    }

    /// [`Operation::begin`] for a run, none for a plan: a plan changes nothing and holds nothing.
    ///
    /// # Errors
    /// As [`Operation::begin`].
    pub async fn begin_unless_plan(
        ctl: &Ctl,
        kind: OpKind,
        target: &str,
        plan: bool,
    ) -> anyhow::Result<Option<Operation>> {
        if plan {
            return Ok(None);
        }
        Operation::begin(ctl, kind, target).await.map(Some)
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
    /// it. A lease that cannot be given back ends by itself.
    pub async fn end(self) {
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

/// [`Operation::end`] of a run that holds one; a plan holds none.
pub async fn end(op: Option<Operation>) {
    if let Some(op) = op {
        op.end().await;
    }
}

/// [`Operation::still`] of a run that holds one, as an error a step boundary returns with `?`.
///
/// # Errors
/// The loss, in words.
pub fn still(op: Option<&Operation>) -> anyhow::Result<()> {
    match op {
        Some(op) => Ok(op.still()?),
        None => Ok(()),
    }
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

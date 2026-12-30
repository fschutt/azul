//! The regular work of the registry: what is due because time went by.
//!
//! The leader sends it, and the time is that of the entry, so every voter ends the same holds and
//! forgets the same revocations. Each part sees what the ones before it did. A part that finds a
//! contradiction in the registry says so and changes nothing; the others go on. Example: one
//! damaged account must not keep an old key of the group alive.

use crate::account::{sweep_accounts, sweep_invitations, AccountSweep, InvitationSweep};
use crate::apply::Applied;
use crate::devices::{self, sweep_holds, sweep_revocations};
use crate::error::{ApplyError, StoreError};
use crate::events::{DerivedEvent, Effect};
use crate::keys::{sweep_keys, KeySweep};
use crate::store::{Overlay, PageLimit, RegistryRead};

use super::sync::{sweep_sync, SyncSwept};
use super::team_log::due::{settle_due, TeamsSettled};
use super::{fault_of_the_order, Broken, Entry};

/// The order to do the regular work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TickCmd {
    /// How many rows each part looks at. What is left over is done in the next one.
    pub limit: PageLimit,
}

/// What one part did, or the contradiction that it found.
pub type Part<T> = Result<T, Broken>;

/// What was done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ticked {
    /// Orders in the team logs that waited and count now.
    pub teams: Part<TeamsSettled>,
    /// New devices whose waiting time is over, and those that nobody confirmed.
    pub holds: Part<devices::SweepReport>,
    /// Revocations that nobody can ask for any more.
    pub revocations: Part<devices::SweepReport>,
    /// Paid plans that nobody can fetch any more.
    pub invitations: Part<InvitationSweep>,
    /// Accounts whose next step was due, and those whose data goes now.
    pub accounts: Part<AccountSweep>,
    /// Keys of the group whose time is over.
    pub keys: Part<KeySweep>,
    /// Old heads, deleted objects, orders that waited and records that lie in a pack, whose time is over.
    pub sync: Part<SyncSwept>,
}

/// The parts so far.
struct Work<'a, V: RegistryRead> {
    seen: Overlay<'a, V>,
    events: Vec<DerivedEvent>,
    effects: Vec<Effect>,
}

impl<V: RegistryRead> Work<'_, V> {
    /// Takes the changes of one part over.
    fn take<T>(&mut self, part: Result<Applied<T>, ApplyError>) -> Result<Part<T>, StoreError> {
        match part {
            Ok(applied) => {
                self.seen.push(&applied.changes);
                self.events.extend(applied.events);
                self.effects.extend(applied.effects);
                Ok(Ok(applied.reply))
            }
            Err(ApplyError::Invariant(broken)) => Ok(Err(broken.into())),
            // A list that is too long is found again in the next run. The other parts go on.
            Err(ApplyError::Store(why)) => Ok(Err(fault_of_the_order(why)?.into())),
        }
    }
}

/// Does the regular work at the time of the entry.
///
/// # Errors
/// The store did not answer: then no part counts.
pub fn tick(
    view: &impl RegistryRead,
    entry: &Entry<'_>,
    cmd: &TickCmd,
) -> Result<Applied<Ticked>, ApplyError> {
    let ctx = &entry.ctx;
    let mut work = Work {
        seen: Overlay::new(view),
        events: Vec::new(),
        effects: Vec::new(),
    };
    // First the logs: they say which new devices count now, and the holds after them see it.
    let part = settle_due(&work.seen, entry, cmd.limit);
    let teams = work.take(part)?;
    let part = sweep_holds(&work.seen, ctx, cmd.limit);
    let holds = work.take(part)?;
    let part = sweep_revocations(&work.seen, ctx, cmd.limit);
    let revocations = work.take(part)?;
    let part = sweep_invitations(&work.seen, ctx, cmd.limit);
    let invitations = work.take(part)?;
    let part = sweep_accounts(&work.seen, ctx, cmd.limit);
    let accounts = work.take(part)?;
    let part = sweep_keys(&work.seen, ctx);
    let keys = work.take(part)?;
    let part = sweep_sync(&work.seen, ctx, cmd.limit);
    let sync = work.take(part)?;
    Ok(Applied {
        changes: work.seen.into_changes(),
        events: work.events,
        effects: work.effects,
        reply: Ticked {
            teams,
            holds,
            revocations,
            invitations,
            accounts,
            keys,
            sync,
        },
    })
}

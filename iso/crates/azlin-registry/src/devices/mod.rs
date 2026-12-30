//! The rows of the devices: who asks to be let in, and what happens to a device that is out.
//!
//! Which device belongs to whom is decided by the team log alone. Its entries are signed by the people of the account, and
//! [`crate::dispatch::team_log`] writes their rows. This module does the two things that no entry says:
//!
//! - [`begin`]: a new device gives its keys before anybody has let it in. Example: Anna installs the app on her new laptop. Its
//!   row says `Pending`, and it can do nothing until an entry of her phone says that it is hers.
//! - [`sweep_begins`]: a device that nobody lets in is forgotten after some days.
//!
//! | file | what |
//! |---|---|
//! | `enroll` | a new device asks |
//! | `revoke` | a device and a person are taken out: the rows, the lines and the events. The team log uses it |
//! | `sweeps` | the regular work: devices that nobody let in, and revocations that nobody can ask for any more |
//! | `limits` | how many devices of one person there may be |
//! | `refusal` | [`DeviceRefusal`] |

pub mod limits;
pub mod refusal;

mod enroll;
mod revoke;
mod sweeps;

use crate::apply::Applied;

pub use enroll::{begin, Begun, DeviceKeys, EnrollBegin, Vouched};
pub use limits::{
    devices_cap, DEVICES_PER_MEMBER_HARD_MAX, MAX_PENDING_PER_MEMBER, PENDING_BEGIN_TTL,
};
pub use refusal::DeviceRefusal;
pub use sweeps::{sweep_begins, sweep_revocations, BeginSweep, RevocationSweep};

// The team log takes devices and people out with these steps.
pub(crate) use revoke::{
    device_event, device_revoked_events, log_change, revoke_device, revoke_member, Cut,
};

/// What became of a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceOutcome<T> {
    /// It is done, or it was done before.
    Done(T),
    /// Refused: no change, no event, no effect.
    Refused(DeviceRefusal),
}

/// A refusal: no change, no event, no effect.
fn refused<T>(refusal: DeviceRefusal) -> Applied<DeviceOutcome<T>> {
    Applied::nothing(DeviceOutcome::Refused(refusal))
}

/// A step that was fine and changes nothing, because it was done before.
fn unchanged<T>(reply: T) -> Applied<DeviceOutcome<T>> {
    Applied::nothing(DeviceOutcome::Done(reply))
}

#[cfg(test)]
mod tests;

//! New accounts and new devices, as far as the server asks something of its own about them. Who may do what says
//! `azlin_teamlog::admit`, for the server and for every device that reads the log.

use azlin_teamlog::Op;

/// Whether these entries do what the message `device_remove` is for: one entry takes devices out, and the next key of the
/// person can come behind it.
///
/// Anna locks her phone from her laptop. Both entries go in with one change, so there is no moment in which the phone is
/// out and the newest key is one that it has. When she signs out on the laptop itself, there is no second entry: the
/// laptop would know the key that it makes.
///
/// Whose key it is and whether it is the next one says `admit`. This question is about the message alone: a change that
/// takes a device out and lets another one in goes through the message for the whole log, with the rights of that one.
pub(super) fn takes_out_only(ops: &[&Op]) -> bool {
    matches!(
        ops,
        [Op::DeviceRemove { .. }] | [Op::DeviceRemove { .. }, Op::MemberRekey { .. }]
    )
}

#[cfg(test)]
#[path = "enroll_test.rs"]
mod tests;

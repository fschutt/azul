//! Whether one computer asks with the key of a device, or two.
//!
//! Every question of a device names the credential that the device got last. The row of the device keeps
//! two things: which credential the last question named, and which one was given for it. That is enough to
//! see a copy of the key. Somebody has copied the key file of Anna's laptop, and both ask:
//!
//! ```text
//!   laptop   names 4   gets 5
//!   copy     names 4   gets 6     the same as a lost answer, so nothing is said yet
//!   laptop   names 5   gets 7     the row says "named 4, gave 6": two computers have asked
//! ```
//!
//! | the question names | [`Match`] |
//! |---|---|
//! | the credential that was given last | `Current`: the answer came |
//! | the same one as the question before it | `LostAnswer`: that answer never came |
//! | something else, or none although the device had one | `Reused` |
//! | whatever it is, when the row knows no credential or the registry was restored from a backup since | `First` |
//!
//! `Reused` is never a refusal. It puts the day into the row (`twice_on`), and the person sees it in the
//! list of the devices. A refusal would lock out the laptop together with the copy, or the laptop alone. It
//! would also hit people whose key nobody has copied: a folder that came back from a backup names an old
//! credential, a program that was given a new folder names none. And a question that a server gets to late,
//! after the one that the device sent next, looks the same.

use azlin_regbase::{CredentialNonce, DayStart};
use azlin_seams::RestoreEpoch;

use crate::rows::{DeviceRow, LastGiven};

/// What the credential that a question names says about the one who asks.
///
/// Caller: [`classify`], [`after`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Match {
    /// There is nothing to compare it with: the device is new, or the registry was restored from a backup and
    /// does not know the credentials that were given out after that backup.
    First,
    /// The credential that was given last.
    Current,
    /// The same one as the question before it named: the answer to that question was lost.
    LostAnswer,
    /// Any other one, or none at all: another computer has asked with this key too.
    Reused,
}

/// Compares the credential that a question names with the row of the device. `restores` is how often the
/// registry was restored until now.
///
/// Caller: [`after`].
#[must_use]
pub fn classify(
    row: Option<&LastGiven>,
    named: Option<CredentialNonce>,
    restores: RestoreEpoch,
) -> Match {
    match row {
        None => Match::First,
        Some(row) if row.restores != restores => Match::First,
        Some(row) if named == Some(row.gave) => Match::Current,
        Some(row) if named == row.named => Match::LostAnswer,
        Some(_) => Match::Reused,
    }
}

/// The row of a device to which `gives` is given out `today`, for a question that named `named`.
///
/// Caller: [`apply_refresh`](super::apply_refresh).
#[must_use]
pub fn after(
    row: DeviceRow,
    named: Option<CredentialNonce>,
    gives: CredentialNonce,
    restores: RestoreEpoch,
    today: DayStart,
) -> DeviceRow {
    let twice_on = match classify(row.last_given.as_ref(), named, restores) {
        Match::Reused => Some(today),
        Match::First | Match::Current | Match::LostAnswer => row.twice_on,
    };
    DeviceRow {
        last_given: Some(LastGiven {
            named,
            gave: gives,
            restores,
        }),
        twice_on,
        last_seen: today,
        ..row
    }
}

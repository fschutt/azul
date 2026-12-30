//! Whether one computer asks with the key of a device, or two.
//!
//! Every question of a device names the credential that the device got last. The row of the device keeps
//! two things: which credential the last question named, and which one was given for it. That is enough to
//! see a copy of the key. Somebody has copied the key file of Anna's laptop, and both ask:
//!
//! ```text
//!   laptop   names 4   gets 5
//!   copy     names 4   gets 6     the same as a lost answer, so nothing is said yet. 5 opens nothing any more
//!   laptop   names 5   gets 7     the row says "named 4, gave 6": two computers have asked
//! ```
//!
//! A question also has a number: how often the device has asked with the same last credential. It asks one
//! server, gives up, and asks another one. When the first server gets to its question after all, the number
//! shows that it is the older one:
//!
//! ```text
//!   laptop   names 4, question 1   (the server is slow)
//!   laptop   names 4, question 2   gets 5
//!   (the slow server)  names 4, question 1   the row is at question 2 already, so nothing changes
//! ```
//!
//! Without the number that would look like a lost answer, and 5 would open nothing any more.
//!
//! | the question names | [`Match`] |
//! |---|---|
//! | the credential that was given last | `Current`: the answer came |
//! | the same one as the question before it, with a higher number | `LostAnswer`: that answer never came |
//! | the same one, with the same or a lower number | `NotTheNewest`: a later question was answered already |
//! | the same one, and the row is at the highest number that there is | `NumbersUsedUp` |
//! | something else, or none although the device had one | `Reused` |
//! | whatever it is, when the row knows no credential or the registry was restored from a backup since | `First` |
//!
//! `Reused` is never a refusal. It puts the day into the row (`twice_on`), and the person sees it in the
//! list of the devices. A refusal would lock out the laptop together with the copy, or the laptop alone. It
//! would also hit people whose key nobody has copied: a folder that came back from a backup names an old
//! credential, a program that was given a new folder names none. And a late question that names an older
//! credential than the row does looks the same.
//!
//! Only `LostAnswer` makes a credential worthless ([`LastGiven::lost`]). `Reused` does not: the laptop and
//! the copy would throw each other out in turns. `NumbersUsedUp` does not either. A server can tell a device
//! that the highest number is taken, and nobody signs that. When it repeats the question that the device signs
//! then, the row gets another credential each time, and the one that the device holds has to stay good.
//!
//! But `NumbersUsedUp` puts the day into the row, like `Reused`. No device gets to that number by counting: a
//! server has lied to it, or somebody with a copy of the key has asked with that number, because the credential
//! of the copy then stays good when the laptop asks.

use azlin_keys::Span;
use azlin_regbase::{CredentialNonce, DayStart};
use azlin_seams::RestoreEpoch;

use crate::rows::{DeviceRow, LastGiven, LostCredential};

/// How many lost credentials the row of a device keeps.
pub const MAX_LOST: usize = 4;

/// How long it keeps one. A credential is good for twelve hours at most, so it is over long before.
pub const LOST_FOR: Span = Span::days(2);

/// What a question of a device says about the ones before it. The device has signed it.
///
/// Caller: [`classify`], [`after`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Asked {
    /// The credential that the device got last. `None`: it has none.
    pub named: Option<CredentialNonce>,
    /// How often it has asked with this one, this question included.
    pub attempt: u32,
}

impl Asked {
    /// A question that names this credential, with this number.
    #[must_use]
    pub const fn new(named: Option<CredentialNonce>, attempt: u32) -> Asked {
        Asked { named, attempt }
    }
}

/// What a question says about the one who asks.
///
/// Caller: [`classify`], [`after`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Match {
    /// There is nothing to compare it with: the device is new, or the registry was restored from a backup and
    /// does not know the credentials that were given out after that backup.
    First,
    /// It names the credential that was given last.
    Current,
    /// It names the same one as the question before it: the answer to that question was lost.
    LostAnswer,
    /// It is that question once more, or an older one.
    NotTheNewest {
        /// The number of the question that was answered last.
        attempt: u32,
    },
    /// It names the same one as the question before it, and there is no higher number. From here on each
    /// question counts, so that nobody is shut out. The person sees the day, because something is wrong.
    NumbersUsedUp,
    /// It names any other one, or none at all: another computer has asked with this key too.
    Reused,
}

/// Compares a question with the row of the device. `restores` is how often the registry was restored until
/// now.
///
/// Caller: [`after`].
#[must_use]
pub fn classify(row: Option<&LastGiven>, asked: Asked, restores: RestoreEpoch) -> Match {
    let Some(row) = row else {
        return Match::First;
    };
    if row.restores != restores {
        return Match::First;
    }
    if asked.named == Some(row.gave) {
        return Match::Current;
    }
    if asked.named != row.named {
        return Match::Reused;
    }
    if row.attempt == u32::MAX {
        return Match::NumbersUsedUp;
    }
    if asked.attempt <= row.attempt {
        return Match::NotTheNewest {
            attempt: row.attempt,
        };
    }
    Match::LostAnswer
}

/// What a question makes of the row of a device.
///
/// Caller: [`apply_refresh`](super::apply_refresh).
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum After {
    /// The device gets the new credential, and this is its row then.
    Gives(DeviceRow),
    /// It gets none, and the row stays as it is.
    NotTheNewest {
        /// The number of the question that was answered last.
        attempt: u32,
    },
}

/// The device asks `today`, and `gives` is the credential that the leader has ready for it.
///
/// Caller: [`apply_refresh`](super::apply_refresh).
pub fn after(
    row: DeviceRow,
    asked: Asked,
    gives: CredentialNonce,
    restores: RestoreEpoch,
    today: DayStart,
) -> After {
    let mut lost = still_lost(row.last_given.as_ref(), today);
    let mut attempt = asked.attempt;
    let mut twice_on = row.twice_on;
    match classify(row.last_given.as_ref(), asked, restores) {
        Match::First | Match::Current => {}
        Match::LostAnswer => {
            let never_came = row.last_given.as_ref().map(|given| LostCredential {
                credential: given.gave,
                on: today,
            });
            lost.extend(never_came);
            let too_many = lost.len().saturating_sub(MAX_LOST);
            lost.drain(..too_many);
        }
        Match::NotTheNewest { attempt } => return After::NotTheNewest { attempt },
        Match::NumbersUsedUp => {
            attempt = u32::MAX;
            twice_on = Some(today);
        }
        Match::Reused => twice_on = Some(today),
    }
    After::Gives(DeviceRow {
        last_given: Some(LastGiven {
            named: asked.named,
            attempt,
            gave: gives,
            restores,
            lost,
        }),
        twice_on,
        last_seen: today,
        ..row
    })
}

/// The lost credentials of a row that are not older than [`LOST_FOR`].
fn still_lost(row: Option<&LastGiven>, today: DayStart) -> Vec<LostCredential> {
    row.into_iter()
        .flat_map(|given| &given.lost)
        .filter(|lost| match today.days_since(lost.on) {
            Some(passed) => passed < LOST_FOR,
            // The day lies ahead: the clock of the servers was set back.
            None => true,
        })
        .cloned()
        .collect()
}

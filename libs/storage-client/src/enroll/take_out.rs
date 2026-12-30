//! Taking a device out, or all but this one.

use azlin_keys::member::KeyBundle;
use azlin_seams::{DeviceId, Entropy, Stamp};
use azlin_teamlog::{NextMemberKeys, Op, TeamState, Which, Wipe};

use super::own_keys::{public_of, NoKeys};

/// Which devices of one's own go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whom {
    /// This one. Example: the old tablet that Anna gives to her brother.
    One(DeviceId),
    /// Every device but the one that signs. Example: the phone is stolen, and nobody knows whether the thief has let
    /// another one in already. "Lock everything else" takes that one out too.
    AllOthers,
}

/// Why nothing was made.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoLock {
    /// This device is not in the log, or it was taken out itself.
    #[error("this device is not in the account any more")]
    NotIn,
    /// It named itself. It would draw the next keys of the person and know them, so it would be out in name only.
    #[error("a device cannot take itself out; another device of yours does it")]
    Itself,
    /// The device belongs to somebody else, or there is none with this id.
    #[error("this is no device of yours")]
    NotYours,
    /// Every number of a key is used.
    #[error("there are no more numbers for keys")]
    Full,
    #[error(transparent)]
    Keys(#[from] NoKeys),
}

/// The two orders of one change: the devices go, and the person gets her next keys. The servers take both or none.
/// With the first one alone the phone would be out of the list and could still open everything new, because it has the
/// keys of the person.
#[derive(Debug)]
pub struct TakeOut {
    orders: [Op; 2],
    person: KeyBundle,
}

impl TakeOut {
    /// Makes both orders, for the device `me` of the person whose devices go.
    ///
    /// # Errors
    ///
    /// See [`NoLock`].
    pub fn draw(
        log: &TeamState,
        me: &DeviceId,
        whom: Whom,
        wipe: Wipe,
        now: Stamp,
        ent: &mut dyn Entropy,
    ) -> Result<TakeOut, NoLock> {
        let own = log
            .device(me)
            .filter(|device| device.state.is_active_at(now))
            .ok_or(NoLock::NotIn)?;
        let which = match whom {
            Whom::One(device) if device == *me => return Err(NoLock::Itself),
            Whom::One(device) => match log.device(&device) {
                Some(other) if other.member == own.member => Which::One { device },
                Some(_) | None => return Err(NoLock::NotYours),
            },
            Whom::AllOthers => Which::AllBut {
                member: own.member,
                device: *me,
            },
        };
        let member = log.member(&own.member).ok_or(NoLock::NotIn)?;
        let epoch = member.key_epoch.next().ok_or(NoLock::Full)?;
        let person = KeyBundle::generate(ent).map_err(NoKeys::from)?;
        let keys = public_of(&person)?;
        Ok(TakeOut {
            orders: [
                Op::DeviceRemove { which, wipe },
                Op::MemberRekey {
                    member: own.member,
                    keys: NextMemberKeys { epoch, keys },
                },
            ],
            person,
        })
    }

    /// The orders, in the order in which they stand in the log.
    #[must_use]
    pub const fn orders(&self) -> &[Op; 2] {
        &self.orders
    }

    /// The next keys of the person. They are sealed to every device that stays and to every way back in.
    #[must_use]
    pub const fn person(&self) -> &KeyBundle {
        &self.person
    }
}

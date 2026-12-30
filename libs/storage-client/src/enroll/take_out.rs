//! Taking a device out, all but this one, or this one itself.

use azlin_keys::strong::KeyBundle;
use azlin_regbase::{Place, ReadList};
use azlin_seams::{DeviceId, Entropy, Hash48, MemberId};
use azlin_teamlog::{entry_hash, Op, TooLong, Which, Wipe};
use azlin_wire::verbs::TeamChange;

use super::{
    entry::{shown, Inside, NoEntry, Shown, Signed, WithKey},
    person::only_entries,
    renew::NextKey,
};

/// Which other devices of one's own go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whom {
    /// This one. Example: the old tablet that Anna gives to her brother.
    One(DeviceId),
    /// Every device but the one that signs. Example: the phone is stolen, and nobody knows whether the thief has let
    /// another one in already. "Lock everything else" takes that one out too.
    AllOthers,
}

impl Whom {
    /// The devices of `member`, the person of this device, as the order names them.
    fn of(self, member: MemberId, inside: &Inside<'_>) -> Result<Which, NoLock> {
        let me = inside.me.id();
        match self {
            Whom::One(device) if device == me => Err(NoLock::Itself),
            Whom::One(device) => match inside.log.device(&device) {
                Some(other) if other.member == member => Ok(Which::One { device }),
                Some(_) | None => Err(NoLock::NotYours),
            },
            Whom::AllOthers => Ok(Which::AllBut { member, device: me }),
        }
    }
}

/// Locks devices of one's own while the servers do not know the time. The person gets no new key with it.
///
/// Example: the servers cannot reach a time server since eleven, and at three Anna's phone is stolen. The end of the log still
/// says 11:59. Her laptop must not seal a new key by it, because somebody could be out since. The lock cannot wait, so it goes
/// alone: from this moment on no server gives the phone anything. The next key of Anna is due then, nobody seals anything new
/// to the one of today, and the first device of hers that is awake makes it when the servers know the time again
/// ([`Renewed::make`](super::Renewed::make)).
///
/// Nothing is deleted on the locked devices: that waits for a day without a passkey, and no wait begins without a time.
///
/// # Errors
///
/// See [`NoLock`]. When the end of the log is from this moment, the rules refuse it, because then a lock has a new key behind it
/// ([`TakeOut::make`]).
pub fn lock_without_new_key(
    inside: &Inside<'_>,
    whom: Whom,
    ent: &mut dyn Entropy,
) -> Result<TeamChange, NoLock> {
    let which = whom.of(inside.own()?.member, inside)?;
    let wipe = Wipe::Keep;
    let signed = inside.sign(vec![Op::DeviceRemove { which, wipe }], ent)?;
    Ok(only_entries(signed.entries).map_err(NoEntry::from)?)
}

/// Why nothing was made.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoLock {
    #[error(transparent)]
    Entry(#[from] NoEntry),
    /// It named itself. That is [`SignOut`], with other steps: this device would draw the next keys of the person and
    /// know them, so it would be out in name only.
    #[error("to take out this device, sign out on it")]
    Itself,
    /// The device belongs to somebody else, or there is none with this id.
    #[error("this is no device of yours")]
    NotYours,
}

/// One change in which other devices go and the person gets her next keys. With the first of the two entries alone the
/// phone would be out of the list and could still open everything new, because it has the keys of the person.
#[derive(Debug)]
pub struct TakeOut {
    change: TeamChange,
    person: KeyBundle,
}

impl TakeOut {
    /// Makes the change.
    ///
    /// # Errors
    ///
    /// See [`NoLock`].
    pub fn make(
        inside: &WithKey<'_>,
        whom: Whom,
        wipe: Wipe,
        ent: &mut dyn Entropy,
    ) -> Result<TakeOut, NoLock> {
        let member = inside.own()?.member;
        let which = whom.of(member, inside)?;
        let next = NextKey::draw(inside, &member, ent)?;
        let orders = vec![Op::DeviceRemove { which, wipe }, next.order()];
        let (change, person) = next.change(inside, orders, ent)?;
        Ok(TakeOut { change, person })
    }

    #[must_use]
    pub const fn change(&self) -> &TeamChange {
        &self.change
    }

    /// The next keys of the person. This device keeps them, beside the ones before, until it has read its entries in
    /// the log. Then the ones before are needed no longer: the link in the envelopes opens them.
    #[must_use]
    pub const fn person(&self) -> &KeyBundle {
        &self.person
    }
}

/// "Sign out on this computer": a device takes out itself.
///
/// The steps, in this order:
///
/// 1. The entry goes out alone. No next key of the person goes with it, because this device would know that key. Her
///    next device makes one.
/// 2. The servers refuse it when nobody could come back in: no other device of hers counts, and no way back does.
/// 3. The device reads its entry in the log ([`SignOut::done`]) and gets [`MayForget`]. Only then it deletes its keys.
///    If it deleted them before, a server that kept the entry back would leave a device in the list that somebody with a
///    copy of its disk can still use, and that nobody knows of.
#[derive(Debug)]
pub struct SignOut {
    change: TeamChange,
    hash: Hash48,
}

/// This device is out, and its keys may go.
#[derive(Debug, PartialEq, Eq)]
pub struct MayForget(());

impl SignOut {
    /// Signs the entry.
    ///
    /// # Errors
    ///
    /// This device is not in the account, or nobody could come back in after it.
    pub fn make(
        inside: &Inside<'_>,
        wipe: Wipe,
        ent: &mut dyn Entropy,
    ) -> Result<SignOut, NoEntry> {
        inside.own()?;
        let which = Which::One {
            device: inside.me.id(),
        };
        let Signed { entries, .. } = inside.sign(vec![Op::DeviceRemove { which, wipe }], ent)?;
        let hash = entries
            .last()
            .map(|entry| entry_hash(entry.entry.as_bytes()))
            .ok_or(TooLong)?;
        let change = only_entries(entries)?;
        Ok(SignOut { change, hash })
    }

    #[must_use]
    pub const fn change(&self) -> &TeamChange {
        &self.change
    }

    /// Looks for the entry in what was read, at the place that the server named.
    ///
    /// # Errors
    ///
    /// It is not there, or not yet.
    pub fn done(&self, said: &Place, read: &impl ReadList) -> Result<MayForget, Shown> {
        match shown(&self.hash, said, read) {
            Shown::InTheLog => Ok(MayForget(())),
            other => Err(other),
        }
    }
}

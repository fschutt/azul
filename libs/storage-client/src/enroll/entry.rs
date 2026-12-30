//! The next entries of a team log, and what the log says about them afterwards.

use std::collections::BTreeSet;

use azlin_keys::{
    member::KeyBundle,
    strong::person::{PersonWrap, WrapName},
};
use azlin_regbase::{Fits, Place, ReadList};
use azlin_seams::{AccountId, ChainSeq, Entropy, Hash48, RestoreEpoch, Span, Stamp};
use azlin_teamlog::{
    canonical_of, entry_bytes, entry_hash, DecodedEntry, Device, Op, SentEntry, Signer, TeamState,
    TooLong, TEAM_LOG_DOMAIN,
};

use super::own_keys::{NoKeys, OwnDevice};

/// Why there is no next entry.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoEntry {
    /// The log has no first entry. Only the device that opens the account writes that one.
    #[error("the account has no log yet")]
    Empty,
    /// Every number is used.
    #[error("the log of the account is full")]
    Full,
    /// This device is not in the log, or it was taken out.
    #[error("this device is not in the account any more")]
    NotIn,
    /// The log names no way back for this person. Each person has one from the first day.
    #[error("the log names no way back for this person")]
    NoWayBack,
    #[error(transparent)]
    TooLong(#[from] TooLong),
    #[error(transparent)]
    Keys(#[from] NoKeys),
}

/// What goes into one change of the team log. The servers take all of it or none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parts {
    /// The signed entries, in their order.
    pub entries: Vec<SentEntry>,
    /// The key of the person, sealed to each of her devices and ways back that has no envelope yet.
    pub envelopes: Vec<PersonWrap>,
}

/// A device of the account, with what it has read.
#[derive(Clone, Copy)]
pub struct Inside<'a> {
    pub log: &'a TeamState,
    pub me: &'a OwnDevice,
    /// The newest keys of the person.
    pub person: &'a KeyBundle,
    /// The envelopes that the servers have for her. Empty when this device does not know: then all are made again.
    pub stored: &'a BTreeSet<WrapName>,
    pub now: Stamp,
}

impl<'a> Inside<'a> {
    /// The row of this device in the log.
    pub(super) fn own(&self) -> Result<&'a Device, NoEntry> {
        self.log
            .device(&self.me.id())
            .filter(|device| device.state.is_active_at(self.now))
            .ok_or(NoEntry::NotIn)
    }

    /// Signs the orders, one entry after the other, behind everything that was read.
    pub(super) fn sign(
        &self,
        orders: Vec<Op>,
        ent: &mut dyn Entropy,
    ) -> Result<Vec<SentEntry>, NoEntry> {
        sign_all(Spot::after(self.log)?, self.me, self.now, orders, ent)
    }
}

/// The place of the next entry.
pub(super) struct Spot {
    account: AccountId,
    seq: ChainSeq,
    prev: Hash48,
    epoch: RestoreEpoch,
}

impl Spot {
    /// The first place of a new log.
    pub(super) const fn first(account: AccountId) -> Spot {
        Spot {
            account,
            seq: ChainSeq::MIN,
            prev: Hash48::ZERO,
            epoch: RestoreEpoch::ZERO,
        }
    }

    fn after(log: &TeamState) -> Result<Spot, NoEntry> {
        Ok(Spot {
            account: log.account(),
            seq: log.tip().next_seq().ok_or(NoEntry::Full)?,
            prev: log.head().ok_or(NoEntry::Empty)?.hash,
            epoch: log.tip().epoch(),
        })
    }
}

/// Signs the orders with the key of `me`. Each entry names the hash of the one before it.
pub(super) fn sign_all(
    mut spot: Spot,
    me: &OwnDevice,
    at: Stamp,
    orders: Vec<Op>,
    ent: &mut dyn Entropy,
) -> Result<Vec<SentEntry>, NoEntry> {
    let key = me.signing_key()?;
    let mut signed = Vec::with_capacity(orders.len());
    for op in orders {
        let entry = entry_bytes(&DecodedEntry {
            account: spot.account,
            seq: spot.seq,
            prev: spot.prev,
            at,
            epoch: spot.epoch,
            signer: Signer::Device(me.id()),
            op,
        })?;
        let text = canonical_of(&entry).ok_or(TooLong)?;
        let signatures = key
            .sign(&TEAM_LOG_DOMAIN, text, ent)
            .map_err(NoKeys::from)?;
        spot.seq = spot.seq.next().ok_or(NoEntry::Full)?;
        spot.prev = entry_hash(&entry);
        signed.push(SentEntry {
            entry,
            signatures: signatures.as_bytes().to_vec(),
            cosigners: Vec::new(),
            passkeys: Vec::new(),
            names: None,
        });
    }
    Ok(signed)
}

/// Whether an entry that this device sent is in the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    /// It was read back, under a head that the servers signed. Now the screen says "locked".
    InTheLog,
    /// Not read so far. The screen says "the server has not confirmed it".
    NotYet,
    /// Another entry stands at its place, or the server named one that this device did not send. The server is
    /// wrong or was broken into, and the phone is not locked.
    NotThere,
}

/// What the log says about the entry `mine` that a server says it took at `said`.
///
/// `read` is what this device has read of the log. It holds only entries that stand under a signed head: an entry that
/// a server merely answers with is not in it.
#[must_use]
pub fn shown(mine: &Hash48, said: &Place, read: &impl ReadList) -> Shown {
    if said.hash != *mine {
        return Shown::NotThere;
    }
    match said.fits(read) {
        Fits::Same => Shown::InTheLog,
        Fits::NotReadYet | Fits::NotKnown => Shown::NotYet,
        Fits::OtherHash | Fits::LostWithRestore => Shown::NotThere,
    }
}

/// How long an entry may take from the device into the log before the person is told.
pub const IN_TIME: Span = Span::minutes(10);

/// When an entry came into the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrived {
    InTime,
    /// So much later. What the phone signed in between counts, and the screen says so.
    Late(Span),
}

/// Compares the time at which a device sent a removal with the time that the servers wrote beside it.
///
/// Example: Anna locks her phone at 14:02, and the log says 16:30. For two and a half hours somebody kept her order
/// back, and whoever has the phone could work. Both times are the servers' signed time, so a wrong clock on the wall
/// changes nothing.
#[must_use]
pub fn arrived(sent: Stamp, stamped: Stamp) -> Arrived {
    match stamped.elapsed_since(sent) {
        Some(late) if late > IN_TIME => Arrived::Late(late),
        Some(_) | None => Arrived::InTime,
    }
}

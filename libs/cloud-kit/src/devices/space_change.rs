//! Another entry in the member list of a space, signed by this computer.
//!
//! It goes the same way as a change of the team ([`change`](super::change)): this computer reads the list to its end, signs behind the last
//! entry, and says "done" when the entry stands in the list that it has read and checked. Before it sends anything it lets the rules judge
//! the entry, the same ones that every server and every other device goes by. So a person who does not manage the space hears it at once.

use std::fmt;

use azlin_client::{
    enroll::{shown, NoKeys, OwnDevice, Shown},
    signed_in::{read_space, BadList, List, MemberList, NoSpaceKey, TeamLog, WhyNot},
    AddsToSpace,
};
use azlin_regbase::Place;
use azlin_seams::{Entropy, Hash48, OsEntropy, SpaceId, Stamp};
use azlin_spaces::{write_entry, EntryText, SpaceOp, SpaceRefusal, SPACE_CHAIN_DOMAIN};
use azlin_wire::{
    values::{List as Row, Setting, Signatures, SpaceEntryBytes},
    verbs::{EntryAdded, SpaceChange, SpaceEntry, SpaceRow, WrappedKey},
};
use azul_storage::runtime::block_on;

use super::{
    change::{may_be_there, LOOKS, LOOK_AGAIN, TRIES},
    fault::Fault,
    this_device::{HowNew, ThisDevice},
};

/// Why the list of a space did not get an entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotChanged {
    /// The rules of the space do not take it, so it was not sent. Example: this person may read the space and does not manage it.
    Refused(SpaceRefusal),
    /// This computer does not have the key of the space, and the entry needs it.
    NoKey(NoSpaceKey),
    Fault(Fault),
}

impl fmt::Display for NotChanged {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotChanged::Refused(why) => write!(f, "the space does not allow this: {why}"),
            NotChanged::NoKey(why) => why.fmt(f),
            NotChanged::Fault(why) => why.fmt(f),
        }
    }
}

impl std::error::Error for NotChanged {}

impl NotChanged {
    /// Why the rules do not take an entry. Everything else that a list can be refused for is a fault of a server or of this computer.
    pub(super) fn by_list(space: SpaceId, why: BadList) -> NotChanged {
        match why {
            BadList::Entry {
                why: WhyNot::Space(why),
                ..
            } => NotChanged::Refused(why),
            why => NotChanged::Fault(Fault::BadList {
                list: List::Space(space),
                why,
            }),
        }
    }
}

impl From<Fault> for NotChanged {
    fn from(why: Fault) -> NotChanged {
        NotChanged::Fault(why)
    }
}

impl From<NoKeys> for NotChanged {
    fn from(why: NoKeys) -> NotChanged {
        NotChanged::Fault(why.into())
    }
}

/// What this program made and cannot send. It does not happen with the orders that it knows.
pub(super) fn too_long() -> NotChanged {
    NotChanged::Fault(Fault::Computer(String::from(
        "the entry for the list of the space is too long",
    )))
}

/// An order for the list of a space, with the sealed keys that the servers want to have with it.
pub(super) struct SpaceOrder {
    pub op: SpaceOp,
    pub keys: Vec<WrappedKey>,
}

/// Both signed lists, read to their ends, and who signs behind them.
pub(super) struct Behind<'a> {
    pub team: &'a TeamLog,
    pub list: &'a MemberList,
    pub me: &'a OwnDevice,
    pub now: Stamp,
}

impl Behind<'_> {
    /// Signs the order and gives the list as it stands afterwards.
    pub(super) fn sign(
        &self,
        order: SpaceOrder,
        ent: &mut dyn Entropy,
    ) -> Result<(SpaceChange, MemberList), NotChanged> {
        let space = self.list.space();
        let ends = (self.team.place(), self.list.place(), self.list.next());
        let (Some(team), Some(last), Some(seq)) = ends else {
            // The space has no first entry, or no number is left.
            return Err(NotChanged::NoKey(NoSpaceKey::NoneNamed));
        };
        let text = EntryText {
            space,
            seq,
            prev: last.hash,
            epoch: last.restores,
            signer: self.me.id(),
            team,
            op: order.op,
        };
        let written = write_entry(&text).map_err(|_| too_long())?;
        let signatures = self
            .me
            .signing_key()?
            .sign(&SPACE_CHAIN_DOMAIN, &written, ent)
            .map_err(NoKeys::from)?;
        let bytes = text.preimage().map_err(|_| too_long())?;
        let entry = SpaceEntry {
            entry: SpaceEntryBytes::new(bytes).ok_or_else(too_long)?,
            signatures: Signatures::new(signatures.as_bytes().to_vec()).ok_or_else(too_long)?,
            cosigners: Row::new(Vec::new()).ok_or_else(too_long)?,
            passkeys: Row::new(Vec::new()).ok_or_else(too_long)?,
        };
        let mut after = self.list.clone();
        let row = SpaceRow {
            seq,
            time: self.now,
            entry: entry.clone(),
        };
        after
            .take(&[row], self.team, self.now)
            .map_err(|why| NotChanged::by_list(space, why))?;
        let change = SpaceChange {
            entry,
            keys: Row::new(order.keys).ok_or_else(too_long)?,
            ends: Setting::Unset,
            guests: Setting::Unset,
        };
        Ok((change, after))
    }
}

impl ThisDevice {
    /// Brings one entry into the list of a space.
    ///
    /// `order` gets the list as it is now and says what is still to do. `None`: it stands there already. So a change whose answer got lost is
    /// not made twice: the next round reads it.
    ///
    /// # Errors
    ///
    /// The change was not made, or it cannot be found in the list ([`Fault::NotConfirmed`]).
    pub(super) fn changes_space<Q: AddsToSpace>(
        &self,
        space: SpaceId,
        ask: Q,
        order: impl Fn(&Behind<'_>) -> Result<Option<SpaceOrder>, NotChanged>,
    ) -> Result<(), NotChanged> {
        for _ in 0..TRIES {
            let (team, list) = self.lists_now(space)?;
            let behind = Behind {
                team: &team,
                list: &list,
                me: self.own(),
                now: self.now()?,
            };
            let Some(order) = order(&behind)? else {
                return Ok(());
            };
            let (change, after) = behind.sign(order, &mut OsEntropy)?;
            let sent =
                self.asked(|| Ok(block_on(self.client().change_space(ask.clone(), &change))??));
            match sent {
                Ok(added) => {
                    let mine = after.place().ok_or(Fault::NotConfirmed)?.hash;
                    return self.stands_in(space, &mine, &added.to_check());
                }
                Err(Fault::NoAnswer(why)) if may_be_there(&why) => {}
                Err(why) => return Err(why.into()),
            }
        }
        Err(Fault::TooManyTries.into())
    }

    /// Both lists with everything that is in them now. [`ThisDevice::space`] is content with what was read some seconds ago, and an entry
    /// has to stand behind the last one.
    pub(super) fn lists_now(&self, space: SpaceId) -> Result<(TeamLog, MemberList), Fault> {
        let mut list = self.space(space, HowNew::Minutes)?.list.clone();
        let mut team = self.team()?;
        self.asked(|| Ok(block_on(read_space(self.client(), &mut list, &mut team))??))?;
        Ok((team, list))
    }

    /// Waits until the entry with the hash `mine` stands in the list.
    pub(super) fn stands_in(
        &self,
        space: SpaceId,
        mine: &Hash48,
        added: &EntryAdded,
    ) -> Result<(), NotChanged> {
        for look in 1..=LOOKS {
            let (_, list) = self.lists_now(space)?;
            let said = Place {
                seq: added.seq,
                hash: added.hash,
                restores: list.place().ok_or(Fault::NotConfirmed)?.restores,
            };
            match shown(mine, &said, &list) {
                Shown::InTheLog => return Ok(()),
                Shown::NotThere => return Err(Fault::NotConfirmed.into()),
                Shown::NotYet if look < LOOKS => std::thread::sleep(LOOK_AGAIN),
                Shown::NotYet => {}
            }
        }
        Err(Fault::NotConfirmed.into())
    }
}

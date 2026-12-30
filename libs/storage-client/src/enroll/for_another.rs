//! What an owner or an administrator does with the devices of somebody else.
//!
//! *Example.* Anna has lost everything in a fire: the laptop, the phone and the paper. Bob is an owner too. He meets her, his
//! phone reads the code of her new laptop, both compare the six words, and his phone signs that the laptop comes in as hers
//! ([`Vouched::let_in_for`]) and that her old devices are out. Without a passkey of his that waits for a day, and every owner
//! and administrator can stop it.
//!
//! Bob does not have the key of Anna, so he cannot give it to the laptop. The laptop makes the next one
//! ([`Renewed::anew`](super::Renewed::anew)).
//!
//! Who may do this for whom is decided in `azlin_teamlog::admit`: an owner for everybody, an administrator for everybody who is
//! no owner and no administrator, each of them after a week in the role, and as many of them as the account asks for.

use azlin_regbase::Place;
use azlin_seams::{DeviceId, Entropy, MemberId};
use azlin_teamlog::{Actor, Op, Which, Wipe};
use azlin_wire::{values::Setting, verbs::TeamChange};

use super::{
    entry::{Inside, NoEntry},
    join::{NotLetIn, Vouched},
    note::DeviceNote,
    person::only_entries,
    way_back::OldDevices,
};

/// Which devices of somebody else go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theirs {
    /// This one.
    One(DeviceId),
    /// Every device of this person.
    All(MemberId),
}

/// Why nothing was done for the other person. Nothing was signed that anybody could use.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoHelp {
    /// It is a device of the person who signs. There her key has to go along, or the next one: `Vouched::let_in` and `TakeOut`.
    #[error("this is a device of your own")]
    Yourself,
    /// The log has no device with this id.
    #[error("the account has no such device")]
    NotThere,
    /// The keys in the code are none.
    #[error("the keys of the new device cannot be used")]
    Keys,
    #[error(transparent)]
    Entry(#[from] NoEntry),
}

impl From<NotLetIn> for NoHelp {
    fn from(why: NotLetIn) -> NoHelp {
        match why {
            NotLetIn::Entry(why) => NoHelp::Entry(why),
            NotLetIn::Keys => NoHelp::Keys,
        }
    }
}

impl Vouched {
    /// What lets this device in as a device of `member`, who is somebody else. `old` says what becomes of the devices that she has:
    /// whoever does not know where they are takes them out with the same change.
    ///
    /// No key goes with it. When another device of hers is still there, that one seals her key to the new one
    /// ([`missing_wraps`](super::missing_wraps)). When none is left, the new one makes the next key
    /// ([`Renewed::anew`](super::Renewed::anew)), and only when her old devices went out **with this change or before it** it may
    /// make a new paper at once.
    ///
    /// The new device hears how long the list of the account is, so no server can show it an older one. It hears nothing about the
    /// spaces of the person who signs, because their numbers do not concern anybody else.
    ///
    /// # Errors
    ///
    /// See [`NoHelp`].
    pub fn let_in_for(
        &self,
        member: &MemberId,
        old: OldDevices,
        inside: &Inside<'_>,
        ent: &mut dyn Entropy,
    ) -> Result<TeamChange, NoHelp> {
        if inside.own()?.member == *member {
            return Err(NoHelp::Yourself);
        }
        let mut orders = Vec::with_capacity(2);
        match old {
            OldDevices::Stay => {}
            OldDevices::Out { wipe } => {
                let which = Which::All { member: *member };
                // Somebody who has taken all of them out already gets no entry for it: the rules refuse one that does nothing.
                if takes_one_out(inside, &which)? {
                    orders.push(Op::DeviceRemove { which, wipe });
                }
            }
        }
        let note = DeviceNote {
            team: end_of(inside)?,
            spaces: Vec::new(),
        };
        let (joins, note) = self.order_for(member, inside, &note, ent)?;
        orders.push(joins);
        let signed = inside.sign(orders, ent)?;
        let mut change = only_entries(signed.entries).map_err(NoEntry::from)?;
        change.note = Setting::Is(note);
        Ok(change)
    }
}

/// The change that takes devices of somebody else out. It counts at once.
///
/// This person makes no next key for her, because he does not have hers. One of her devices that stay makes it, or the new one
/// that is let in for her. From this entry on every device sees that it is due.
///
/// # Errors
///
/// See [`NoHelp`].
pub fn take_out_for(
    whom: Theirs,
    wipe: Wipe,
    inside: &Inside<'_>,
    ent: &mut dyn Entropy,
) -> Result<TeamChange, NoHelp> {
    let own = inside.own()?.member;
    let (member, which) = match whom {
        Theirs::One(device) => {
            let found = inside.log.device(&device).ok_or(NoHelp::NotThere)?;
            (found.member, Which::One { device })
        }
        Theirs::All(member) => (member, Which::All { member }),
    };
    if member == own {
        return Err(NoHelp::Yourself);
    }
    let signed = inside.sign(vec![Op::DeviceRemove { which, wipe }], ent)?;
    Ok(only_entries(signed.entries).map_err(NoEntry::from)?)
}

/// Whether an order of this device takes at least one device out. A device that waits stays when those who bring it in stand
/// higher.
pub(super) fn takes_one_out(inside: &Inside<'_>, which: &Which) -> Result<bool, NoEntry> {
    let own = inside.own()?;
    let by = Actor::Device {
        device: own.id,
        member: own.member,
    };
    Ok(!inside.log.devices_hit_by(which, &by, inside.now).is_empty())
}

/// The last entry that this device has read.
fn end_of(inside: &Inside<'_>) -> Result<Place, NoEntry> {
    let last = inside.log.head().ok_or(NoEntry::Empty)?;
    Ok(Place {
        seq: last.seq,
        hash: last.hash,
        restores: inside.log.tip().epoch(),
    })
}

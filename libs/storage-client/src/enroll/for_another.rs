//! What an owner or an administrator does with the devices of somebody else.
//!
//! *Example.* Anna has lost everything in a fire: the laptop, the phone and the paper. Bob is an owner too.
//!
//! 1. He takes all her devices out ([`take_out_for`]), because nobody knows where they are. That counts at once.
//! 2. They meet, his phone reads the code of her new laptop, both compare the six words, and his phone signs that the laptop comes
//!    in as hers ([`Vouched::let_in_for`]). With his passkey it is in at once. Without one it waits for a day, and until then every
//!    device of the account shows it and can stop it.
//! 3. Bob does not have the key of Anna, so he cannot give it to the laptop. The laptop makes the next one
//!    ([`Renewed::anew`](super::Renewed::anew)).
//!
//! In this order the laptop may also make a new paper for her at once. When her devices go after the laptop came, a new paper
//! waits for 30 days.
//!
//! Who may do this for whom is decided in `azlin_teamlog::admit`: an owner for everybody, an administrator for everybody who is
//! neither, each of them after a week in the role, and as many of them as the account asks for. So each of the two is an
//! [`AdminOrder`], which a second person can sign too.

use azlin_seams::{DeviceId, Entropy, MemberId};
use azlin_teamlog::{Actor, Op, Which, Wipe};

use super::{
    entry::{Inside, NoEntry},
    join::{NotLetIn, Vouched},
    note::DeviceNote,
    rules::AdminOrder,
};

/// Which devices of somebody else go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theirs {
    /// This one.
    One(DeviceId),
    /// Every device of this person.
    All(MemberId),
}

/// Why nothing was done for the other person.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoHelp {
    /// It is a device of the person who signs. There her key has to go along, or the next one: `Vouched::let_in` and `TakeOut`.
    #[error("this is a device of your own")]
    Yourself,
    /// The log has no such device, or none of the devices of this person is left. A program that wants to be sure that they are out
    /// can go on.
    #[error("there is no such device in the account")]
    NoneThere,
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
    /// The order that lets this device in as a device of `member`, who is somebody else.
    ///
    /// No key goes with it. When another device of hers is still there, that one seals her key to the new one
    /// ([`missing_wraps`](super::missing_wraps)). When none is left, the new one makes the next key
    /// ([`Renewed::anew`](super::Renewed::anew)).
    ///
    /// The new device hears how long the list of the account is, so no server can show it an older one. It hears nothing about the
    /// spaces of the person who signs, because their numbers do not concern anybody else. Its name goes along as in
    /// [`Vouched::let_in`].
    ///
    /// # Errors
    ///
    /// See [`NoHelp`].
    pub fn let_in_for(
        &self,
        member: &MemberId,
        inside: &Inside<'_>,
        ent: &mut dyn Entropy,
    ) -> Result<AdminOrder, NoHelp> {
        if inside.own()?.member == *member {
            return Err(NoHelp::Yourself);
        }
        let note = DeviceNote {
            team: inside.end()?,
            spaces: Vec::new(),
        };
        let (joins, note) = self.order_for(*member, inside, &note, ent)?;
        Ok(AdminOrder::make(inside, joins, ent)?.with_note(note))
    }
}

/// The order that takes devices of somebody else out. It counts at once. What `wipe` says about their files waits for a day without
/// a passkey, when they are to be deleted.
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
) -> Result<AdminOrder, NoHelp> {
    let own = inside.own()?.member;
    let (member, which) = match whom {
        Theirs::One(device) => {
            let found = inside.log.device(&device).ok_or(NoHelp::NoneThere)?;
            (found.member, Which::One { device })
        }
        Theirs::All(member) => (member, Which::All { member }),
    };
    if member == own {
        return Err(NoHelp::Yourself);
    }
    if !takes_one_out(inside, &which)? {
        return Err(NoHelp::NoneThere);
    }
    Ok(AdminOrder::make(
        inside,
        Op::DeviceRemove { which, wipe },
        ent,
    )?)
}

/// Whether an order of this device takes at least one device out.
///
/// Somebody above the person takes out everything that she has, also a device that her paper brings in. A device of her own does not
/// reach that one, because her paper stands above it.
pub(super) fn takes_one_out(inside: &Inside<'_>, which: &Which) -> Result<bool, NoEntry> {
    let own = inside.own()?;
    let by = Actor::Device {
        device: own.id,
        member: own.member,
    };
    Ok(!inside.log.devices_hit_by(which, &by, inside.now).is_empty())
}

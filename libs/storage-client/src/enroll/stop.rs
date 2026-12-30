//! Ending an order that waits, and saying no to a device that asks to be let in.
//!
//! *Example.* Somebody has found Anna's paper and brings his tablet in with it. The entry is in the log, and it counts in two
//! days. Her phone shows it at once: "a new device comes in on Friday at 14:02. Stop?" She says stop, her phone signs that, and
//! the tablet never comes in.
//!
//! Who may end what is decided in `azlin_teamlog::admit`:
//!
//! | what waits | who ends it |
//! |---|---|
//! | a device, a set of ways back | whoever stands higher than those who asked: a device, two contacts, the paper, a second owner |
//! | taking an owner out, suspending him, or giving him less rights | he himself, or who asked for it |
//! | the end of the account | an owner or an admin, with a device or with the paper |
//! | everything else | who asked for it, whom it is about, every owner and every admin |
//!
//! So a thief with Anna's phone cannot keep her paper from working: a phone stands below a paper. She can stop with the paper
//! what the thief does with the phone.

use azlin_regbase::Place;
use azlin_seams::{Entropy, Stamp};
use azlin_teamlog::{Op, PublicKeys, TeamState};
use azlin_wire::verbs::TeamChange;

use super::{
    entry::{Inside, NoEntry},
    join::{NotLetIn, SeenCode},
    person::only_entries,
    way_back::WayBack,
};

/// Who ends the order.
#[derive(Clone, Copy)]
pub enum StopsIt<'a> {
    /// A device of the account.
    Device(&'a Inside<'a>),
    /// The paper of a person, or two contacts. Example: the thief has Anna's only phone and lets his tablet in with it. Anna
    /// has her paper.
    Way {
        way: &'a WayBack,
        /// The log as it is at `now` ([`TeamLog::at`](crate::signed_in::TeamLog::at)), read a moment ago.
        log: &'a TeamState,
        now: Stamp,
    },
}

/// Why nothing was stopped.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoStop {
    /// The order counts already, or somebody else has ended it. What counts is taken back with an order of its own. Example: the
    /// tablet is in, and Anna takes it out.
    #[error("this does not wait any more")]
    NotWaiting,
    /// [`NoEntry::Refused`]: those who asked for it stand higher, or the signer has nothing to do with it.
    #[error(transparent)]
    Entry(#[from] NoEntry),
}

/// The change that ends the order which stands at the place `entry` of the log. It counts at once, and nobody is asked for a
/// passkey.
///
/// A program that shows an order which waits can call this before it shows a button: a refusal says that this person cannot stop
/// it. Nothing is sent by it.
///
/// # Errors
///
/// See [`NoStop`].
pub fn stop(
    by: StopsIt<'_>,
    entry: &Place,
    ent: &mut dyn Entropy,
) -> Result<TeamChange, NoStop> {
    let log = match by {
        StopsIt::Device(inside) => &inside.log,
        StopsIt::Way { log, .. } => log,
    };
    if !log.waiting().any(|waiting| waiting.place == *entry) {
        return Err(NoStop::NotWaiting);
    }
    let orders = vec![Op::Stop { entry: *entry }];
    let signed = match by {
        StopsIt::Device(inside) => {
            inside.own()?;
            inside.sign(orders, ent)?
        }
        StopsIt::Way { way, log, now } => way.signs(log, now, orders, ent)?,
    };
    Ok(only_entries(signed.entries).map_err(NoEntry::from)?)
}

/// The change that says no to a device which nobody has let in. Its keys cannot come in afterwards, unless somebody says yes who
/// stands higher than the person of this device.
///
/// *Example.* Anna's phone reads a code, and the six words on the other screen are different ones. Somebody has put his own code
/// there. She says no, and when the same code is shown to her laptop an hour later, the laptop does not let it in either.
///
/// # Errors
///
/// The device is in the log already ([`stop`] ends its wait, and `TakeOut` takes it out), or this person has said no to it
/// before.
pub fn refuse(
    inside: &Inside<'_>,
    code: &SeenCode,
    ent: &mut dyn Entropy,
) -> Result<TeamChange, NotLetIn> {
    inside.own()?;
    let code = code.code();
    let keys = PublicKeys::from_columns(code.keys.clone()).map_err(|_| NotLetIn::Keys)?;
    let order = Op::DeviceRefuse {
        device: code.device,
        key: keys.signer_id(),
    };
    let signed = inside.sign(vec![order], ent)?;
    Ok(only_entries(signed.entries).map_err(NoEntry::from)?)
}

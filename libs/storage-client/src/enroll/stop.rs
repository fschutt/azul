//! Ending an order that waits, and saying no to a device that asks to be let in.
//!
//! *Example.* Somebody has found Anna's paper and brings his tablet in with it. The entry is in the log, and it counts in two
//! days. All her devices show it at once: "a new device comes in on Friday at 14:02. Stop?" Bob is the second owner. He says
//! stop, his phone signs that, and the tablet never comes in.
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
//! A phone stands below a paper. So a thief with Anna's phone cannot stop what her paper does, and with the paper she stops what
//! the thief does with the phone.

use azlin_regbase::Place;
use azlin_seams::{Entropy, Stamp};
use azlin_teamlog::{Op, PublicKeys, TeamState};
use azlin_wire::verbs::TeamChange;

use super::{
    entry::{Inside, NoEntry},
    join::{NotLetIn, SeenCode},
    person::only_entries,
    rules::AdminOrder,
    way_back::WayBack,
};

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

/// Ends the order that stands at the place `entry` of the log. A stop counts at once, and nobody is asked for a passkey.
///
/// One device is enough in nearly all cases. When a second owner stops a device that a person has brought in with her paper, it
/// takes as many people as to let one in, and [`AdminOrder::needs`] says so.
///
/// A program that shows an order which waits can call this before it shows a button: a refusal says that this person cannot stop
/// it. Nothing is sent by it.
///
/// # Errors
///
/// See [`NoStop`].
pub fn stop(
    entry: &Place,
    inside: &Inside<'_>,
    ent: &mut dyn Entropy,
) -> Result<AdminOrder, NoStop> {
    let order = ends(&inside.log, entry)?;
    Ok(AdminOrder::make(inside, order, ent)?)
}

impl WayBack {
    /// The same with the paper of a person, or with two contacts. Example: somebody has Anna's only phone, and orders new ways back
    /// for her, so that her paper ends. That waits for 30 days, and Anna has her paper.
    ///
    /// `log` is the log as it is at `now` ([`TeamLog::at`](crate::signed_in::TeamLog::at)).
    ///
    /// # Errors
    ///
    /// See [`NoStop`].
    pub fn stop(
        &self,
        entry: &Place,
        log: &TeamState,
        now: Stamp,
        ent: &mut dyn Entropy,
    ) -> Result<TeamChange, NoStop> {
        let order = ends(log, entry)?;
        let signed = self.signs(log, now, vec![order], ent)?;
        Ok(only_entries(signed.entries).map_err(NoEntry::from)?)
    }
}

fn ends(log: &TeamState, entry: &Place) -> Result<Op, NoStop> {
    if log.waiting().any(|waiting| waiting.place == *entry) {
        Ok(Op::Stop { entry: *entry })
    } else {
        Err(NoStop::NotWaiting)
    }
}

/// Says no to a device which nobody has let in. Its keys cannot come in afterwards, unless somebody says yes who stands higher than
/// the person of this device.
///
/// *Example.* Anna's phone reads a code, and the six words on the other screen are different ones: somebody has put his own code
/// there. She says no. When the same code is shown to her laptop an hour later, the laptop does not let it in either.
///
/// # Errors
///
/// The device is in the log already ([`stop()`] ends its wait, and `TakeOut` takes it out), or this person has said no to it
/// before.
pub fn refuse(
    code: &SeenCode,
    inside: &Inside<'_>,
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

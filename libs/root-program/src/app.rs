//! The lock down from the side of the app: give the order, connect anew under the new rules, and say yes.

use std::{collections::BTreeSet, time::Duration};

use azlin_orders::{
    frame::{self, Undo},
    send::{Known, Sender, Sent, Way},
    Ended, Rng,
};

use crate::{Done, Listener, No, Order, Port};

/// How long the app waits before each new try to get in. sshd is away for a moment while it reads its settings, and a mobile connection can be gone for
/// longer. All of it is well below the five minutes that the server waits.
static PAUSES: [Duration; 5] = [Duration::ZERO, Duration::from_secs(2), Duration::from_secs(5), Duration::from_secs(15), Duration::from_secs(30)];

/// What came of a lock down.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LockedDown<E> {
    /// The app got in under the new rules and said yes, so they stay.
    Holds { open: BTreeSet<Port>, shut_out: Vec<Listener> },
    /// The order was not carried out. What the server says is in it.
    Not(Sent<Done, No, E>),
    /// The new rules were made, and the server has its old ones again.
    WentBack,
    /// The new rules were made, and the app did not get in under them. The server brings the old ones back by itself, within some minutes.
    ShutOut,
    /// The server cannot bring its old rules back. It tries again each minute.
    Stuck,
}

/// Whether the new rules stay.
enum Standing {
    Stay,
    WentBack,
    Stuck,
    Open,
}

/// Asks what became of the change.
fn standing<W: Way>(sender: &Sender<'_, W>, known: &mut Known, rng: &mut dyn Rng) -> Standing {
    match sender.frame::<Order>(known, frame::Order::Look, &[], rng) {
        Sent::Ended(Ended::Done(frame::Done::Looked(looked))) => match looked.undo {
            Undo::Quiet => Standing::Stay,
            Undo::Waits { .. } => Standing::Open,
            Undo::CameBack { .. } => Standing::WentBack,
            Undo::Fails { .. } => Standing::Stuck,
        },
        // no answer to the question, so it is still open
        Sent::Ended(_) | Sent::NotStarted(_) | Sent::NotSealed(_) | Sent::NoProgram | Sent::NoNumber => Standing::Open,
    }
}

/// Locks a server down. `open` are the ports that stay open beside SSH. `wait` lets time pass.
///
/// The number in `known` rises with each order, so the caller stores it whatever the answer is.
pub fn lock_down<W: Way>(sender: &Sender<'_, W>, known: &mut Known, open: BTreeSet<Port>, rng: &mut dyn Rng, wait: &mut dyn FnMut(Duration)) -> LockedDown<W::Error> {
    let (open, shut_out) = match sender.own(known, Order::LockDown { open }, &[], rng) {
        Sent::Ended(Ended::Done(Done::LockedDown { open, shut_out })) => (open, shut_out),
        not => return LockedDown::Not(not),
    };
    // an order that had to be sent twice has the second number, and that one is in `known`
    let of = known.last;
    for pause in PAUSES {
        wait(pause);
        if let Sent::Ended(Ended::Done(frame::Done::Kept)) = sender.frame::<Order>(known, frame::Order::Keep { of }, &[], rng) {
            return LockedDown::Holds { open, shut_out };
        }
        // the yes can have arrived although its answer did not
        match standing(sender, known, rng) {
            Standing::Stay => return LockedDown::Holds { open, shut_out },
            Standing::WentBack => return LockedDown::WentBack,
            Standing::Stuck => return LockedDown::Stuck,
            Standing::Open => {}
        }
    }
    LockedDown::ShutOut
}

#[cfg(all(test, unix))]
#[path = "app_test.rs"]
mod app_test;

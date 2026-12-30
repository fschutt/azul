//! The changes that could shut the app out, from its side: give the order, connect anew under the new rules, and say yes.

use std::{collections::BTreeSet, time::Duration};

use azlin_orders::{
    frame::{self, Undo},
    send::{Known, Sender, Sent, Way},
    Ended, Number, Rng,
};

use crate::{
    accounts::{self, KeyPrint, Opens},
    Done, Listener, No, Order, Port,
};

/// How long the app waits before each new try to get in. sshd is away for a moment while it reads its settings, and a mobile connection can be gone for
/// longer. All of it is well below the five minutes that the server waits.
static PAUSES: [Duration; 5] = [Duration::ZERO, Duration::from_secs(2), Duration::from_secs(5), Duration::from_secs(15), Duration::from_secs(30)];

/// What came of a lock down.
#[must_use]
#[derive(Clone, Debug, PartialEq)]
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

/// What came of the order that a key opens this program only.
#[must_use]
#[derive(Clone, Debug, PartialEq)]
pub enum OnlyOrders<E> {
    /// The app signed in with the key and said yes.
    Holds,
    Not(Sent<Done, No, E>),
    /// These three are as in [`LockedDown`].
    WentBack,
    ShutOut,
    Stuck,
}

/// What came of the yes.
enum Confirmed {
    Holds,
    WentBack,
    ShutOut,
    Stuck,
}

/// Whether the new rules stay.
enum Standing {
    Stay,
    WentBack,
    Stuck,
    Open,
}

/// Asks what became of the change of the order `of`.
fn standing<W: Way>(sender: &Sender<'_, W>, known: &mut Known, of: Number, rng: &mut dyn Rng) -> Standing {
    match sender.frame::<Order>(known, frame::Order::Look, &[], rng) {
        Sent::Ended(Ended::Done(frame::Done::Looked(looked))) => match looked.undo {
            Undo::Quiet => Standing::Stay,
            Undo::Waits { .. } => Standing::Open,
            Undo::CameBack { of: back } if back == of => Standing::WentBack,
            // that was an earlier change. This order found everything as it wants it, so there is no yes to wait for
            Undo::CameBack { .. } => Standing::Stay,
            Undo::Fails { .. } => Standing::Stuck,
        },
        // no answer to the question, so it is still open
        Sent::Ended(_) | Sent::NotStarted(_) | Sent::NotSealed(_) | Sent::NoProgram | Sent::NoNumber => Standing::Open,
    }
}

/// Says yes over a new connection to the change of the order that was sent last.
fn confirm<W: Way>(sender: &Sender<'_, W>, known: &mut Known, rng: &mut dyn Rng, wait: &mut dyn FnMut(Duration)) -> Confirmed {
    // an order that had to be sent twice has the second number, and that one is in `known`
    let of = known.last;
    for pause in PAUSES {
        wait(pause);
        if let Sent::Ended(Ended::Done(frame::Done::Kept)) = sender.frame::<Order>(known, frame::Order::Keep { of }, &[], rng) {
            return Confirmed::Holds;
        }
        // the yes can have arrived although its answer did not
        match standing(sender, known, of, rng) {
            Standing::Stay => return Confirmed::Holds,
            Standing::WentBack => return Confirmed::WentBack,
            Standing::Stuck => return Confirmed::Stuck,
            Standing::Open => {}
        }
    }
    Confirmed::ShutOut
}

/// Locks a server down. `open` are the ports that stay open beside SSH. `wait` lets time pass.
///
/// The number in `known` rises with each order, so the caller stores it whatever the answer is.
pub fn lock_down<W: Way>(sender: &Sender<'_, W>, known: &mut Known, open: BTreeSet<Port>, rng: &mut dyn Rng, wait: &mut dyn FnMut(Duration)) -> LockedDown<W::Error> {
    let (open, shut_out) = match sender.own(known, Order::LockDown { open }, &[], rng) {
        Sent::Ended(Ended::Done(Done::LockedDown { open, shut_out })) => (open, shut_out),
        not => return LockedDown::Not(not),
    };
    match confirm(sender, known, rng, wait) {
        Confirmed::Holds => LockedDown::Holds { open, shut_out },
        Confirmed::WentBack => LockedDown::WentBack,
        Confirmed::ShutOut => LockedDown::ShutOut,
        Confirmed::Stuck => LockedDown::Stuck,
    }
}

/// From now on `key`, which the app signs in with, starts this program only. When the app does not get in with it any more, the server takes that back by
/// itself. `wait` and `known` are as in [`lock_down`].
pub fn only_orders<W: Way>(sender: &Sender<'_, W>, known: &mut Known, key: KeyPrint, rng: &mut dyn Rng, wait: &mut dyn FnMut(Duration)) -> OnlyOrders<W::Error> {
    let order = Order::Accounts(accounts::Order::KeyOpens { key, opens: Opens::OnlyOrders });
    match sender.own(known, order, &[], rng) {
        Sent::Ended(Ended::Done(Done::Accounts(accounts::Done::KeyOpens(Opens::OnlyOrders)))) => {}
        not => return OnlyOrders::Not(not),
    }
    match confirm(sender, known, rng, wait) {
        Confirmed::Holds => OnlyOrders::Holds,
        Confirmed::WentBack => OnlyOrders::WentBack,
        Confirmed::ShutOut => OnlyOrders::ShutOut,
        Confirmed::Stuck => OnlyOrders::Stuck,
    }
}

#[cfg(all(test, unix))]
#[path = "app_test.rs"]
mod app_test;

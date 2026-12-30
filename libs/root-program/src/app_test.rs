//! The app and the program together. The way between them is a function call, and each call is a new connection.

use std::cell::Cell;

use azlin_orders::{
    send::{Command, Input, Login, Reached},
    Number, OsRng,
};

use super::*;
use crate::{
    server::bed::{Bed, Sshd},
    FirewallNo, Protocol, SshdNo,
};

/// Which connections work, by their number: the first is the order, the second the first yes.
struct Wire<'a> {
    bed: &'a Bed,
    made: Cell<u32>,
    works: &'a dyn Fn(u32) -> Line,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Line {
    Good,
    Closed,
    LosesTheAnswer,
}

impl Way for Wire<'_> {
    type Error = &'static str;

    fn start(&self, command: Command, input: Input<'_>) -> Reached<&'static str> {
        assert_eq!(command.text(), "/usr/local/bin/azlin-root order");
        self.made.set(self.made.get() + 1);
        let line = (self.works)(self.made.get());
        if line == Line::Closed {
            return Reached::NotStarted("no way in");
        }
        self.bed.owned.bed.later(Duration::from_secs(1));
        let printed = self.bed.owned.take(&input.whole().unwrap()).line().unwrap().into_bytes();
        if line == Line::LosesTheAnswer { Reached::Broke("cut") } else { Reached::Ran { code: 0, printed } }
    }
}

/// Locks the server down, and lets the time on it pass while the app waits.
fn run(bed: &Bed, works: &dyn Fn(u32) -> Line) -> LockedDown<&'static str> {
    let wire = Wire { bed, made: Cell::new(0), works };
    let mut known = Known { server: bed.owned.server, last: Number::NONE, changed: Number::NONE };
    let sender = Sender { way: &wire, login: Login::Root, keys: &bed.owned.keys, name: "Anna" };
    lock_down(&sender, &mut known, BTreeSet::new(), &mut OsRng, &mut |time| bed.owned.bed.later(time))
}

fn holds(end: &LockedDown<&'static str>) -> usize {
    let LockedDown::Holds { open, shut_out } = end else { panic!("{end:?}") };
    assert_eq!(*open, BTreeSet::from([Port { protocol: Protocol::Tcp, number: 22 }]));
    shut_out.len()
}

#[test]
fn a_new_connection_says_yes() {
    let bed = Bed::new("app-yes");
    assert_eq!(holds(&run(&bed, &|_| Line::Good)), 1);
    assert_eq!(bed.owned.timer(), Ok(Undo::Quiet));
}

#[test]
fn a_connection_that_comes_late_or_loses_the_answer_is_enough() {
    let bed = Bed::new("app-late");
    assert_eq!(holds(&run(&bed, &|number| if (2..6).contains(&number) { Line::Closed } else { Line::Good })), 1);
    let bed = Bed::new("app-lost");
    assert_eq!(holds(&run(&bed, &|number| if number == 2 { Line::LosesTheAnswer } else { Line::Good })), 1);
}

#[test]
fn who_is_shut_out_hears_it_and_the_server_is_as_before() {
    let bed = Bed::new("app-out");
    assert_eq!(run(&bed, &|number| if number == 1 { Line::Good } else { Line::Closed }), LockedDown::ShutOut);
    bed.owned.bed.later(Duration::from_secs(300));
    assert!(matches!(bed.owned.timer(), Ok(Undo::CameBack { .. })));
    assert!(bed.server.kernel.borrow().is_none());
}

/// A lock down went back, and the key opened only orders before. Nothing waits for a yes then, and what came back is not this order.
#[test]
fn a_change_of_before_that_went_back_is_not_this_one() {
    let bed = Bed::new("app-before");
    assert_eq!(run(&bed, &|number| if number == 1 { Line::Good } else { Line::Closed }), LockedDown::ShutOut);
    bed.owned.bed.later(Duration::from_secs(300));
    let Ok(Undo::CameBack { of }) = bed.owned.timer() else { panic!("no undo") };
    let wire = Wire { bed: &bed, made: Cell::new(0), works: &|_| Line::Good };
    let mut known = Known { server: bed.owned.server, last: Number::NONE, changed: Number::NONE };
    let sender = Sender { way: &wire, login: Login::Root, keys: &bed.owned.keys, name: "Anna" };
    assert!(matches!(standing(&sender, &mut known, of, &mut OsRng), Standing::WentBack));
    assert!(matches!(standing(&sender, &mut known, Number::new(999), &mut OsRng), Standing::Stay));
}

#[test]
fn an_order_that_is_not_carried_out_says_why() {
    let bed = Bed::new("app-not");
    bed.server.sshd.set(Sshd::KeyAndPassword);
    assert_eq!(run(&bed, &|_| Line::Good), LockedDown::Not(Sent::Ended(Ended::No(No::Sshd(SshdNo::NoKeys)))));
    bed.lacks("nft");
    bed.fail("systemd-run");
    bed.server.sshd.set(Sshd::Usual);
    assert_eq!(run(&bed, &|_| Line::Good), LockedDown::Not(Sent::Ended(Ended::No(No::Firewall(FirewallNo::NoNft)))));
    assert_eq!(run(&bed, &|_| Line::Closed), LockedDown::Not(Sent::NotStarted("no way in")));
}

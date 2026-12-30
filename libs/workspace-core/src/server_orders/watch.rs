//! The orders for the graphs: how a server stands, what waits in its mail queue, and what it wrote down while this app was closed.
//!
//! What the server does with them is in `azlin_root::watch`. What the app makes of the answers is in [`crate::metrics`].

pub use azlin_root::watch::{
    reputation::{Deliveries, Knock, Reports, Reputation, Sender},
    Done, History, Mail, Measured, Order, Server, Timer,
};
pub use azlin_root::names::DnsName;
use azlin_root::watch::No;

use super::{drive::Looked, Known, OwnedServer, Rng};
use crate::words::{Outcome, Words};

/// One server that the app asks for its graphs. The window has one for each server that it has a key for, and a test has one that it made up.
pub trait Asks: Send + Sync {
    /// Gives this order.
    ///
    /// # Errors
    ///
    /// The words of the connection, `azworkspace-orders-<reason>`, or `azworkspace-monitor-install-<reason>`.
    fn watch(&self, order: Order) -> Outcome<Done>;

    /// What the two services do that copy the mail to the drive ([`OwnedServer::look_drive`]).
    ///
    /// # Errors
    ///
    /// As [`Asks::watch`].
    fn look_drive(&self) -> Outcome<Looked>;

    /// # Errors
    ///
    /// As [`Asks::watch`].
    fn look(&self, server: Server) -> Outcome<Vec<Measured>> {
        let Done::Looked(numbers) = self.watch(Order::Look { server })? else { return Err(unreadable()) };
        Ok(numbers)
    }

    /// `host` is the name that the certificate of the mail server is for.
    ///
    /// # Errors
    ///
    /// As [`Asks::watch`].
    fn look_mail(&self, host: DnsName) -> Outcome<Mail> {
        let Done::Mail(mail) = self.watch(Order::LookMail { host })? else { return Err(unreadable()) };
        Ok(mail)
    }

    /// What others make of the mail of `domain`. `names` are asked in the DNS from the server.
    ///
    /// # Errors
    ///
    /// As [`Asks::watch`].
    fn look_reputation(&self, names: Vec<DnsName>, domain: DnsName) -> Outcome<Reputation> {
        let count = names.len();
        let Done::Reputation(found) = self.watch(Order::LookReputation { names, domain })? else { return Err(unreadable()) };
        if found.names.len() == count { Ok(found) } else { Err(unreadable()) }
    }

    /// Whether the server reaches these mail servers at port 25.
    ///
    /// # Errors
    ///
    /// As [`Asks::watch`].
    fn knock(&self, hosts: Vec<DnsName>) -> Outcome<Vec<Knock>> {
        let count = hosts.len();
        let Done::Knocked(knocked) = self.watch(Order::Knock { hosts })? else { return Err(unreadable()) };
        if knocked.len() == count { Ok(knocked) } else { Err(unreadable()) }
    }

    /// One page of what the server wrote down after `since`, in seconds since 1970.
    ///
    /// # Errors
    ///
    /// As [`Asks::watch`].
    fn history(&self, since: u64) -> Outcome<History> {
        let Done::History(history) = self.watch(Order::History { since })? else { return Err(unreadable()) };
        Ok(history)
    }

    /// # Errors
    ///
    /// As [`Asks::watch`].
    fn timer(&self) -> Outcome<Timer> {
        let Done::Timer(timer) = self.watch(Order::Timer)? else { return Err(unreadable()) };
        Ok(timer)
    }

    /// From now on the server writes its numbers down once a minute.
    ///
    /// # Errors
    ///
    /// As [`Asks::watch`].
    fn set_timer(&self) -> Outcome<()> {
        let Done::TimerSet = self.watch(Order::SetTimer)? else { return Err(unreadable()) };
        Ok(())
    }
}

/// The server answered, and nothing in the answer can be used.
#[must_use]
pub fn unreadable() -> Words {
    Words::new("azworkspace-gap-answer-unreadable")
}

/// Why a server gave no numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Silent {
    /// No connection came about.
    Unreachable,
    /// It took the connection, and its answer did not come.
    NoAnswer,
    /// This computer could not ask, for example because its keyring is closed, or the server said no. That tells nothing about how the server is.
    NotAsked,
}

impl Silent {
    /// By the words of [`Asks::watch`].
    #[must_use]
    pub fn of(words: &Words) -> Silent {
        if words.key.starts_with("azworkspace-ssh-") {
            Silent::Unreachable
        } else if words.key == "azworkspace-orders-no-answer" {
            Silent::NoAnswer
        } else {
            Silent::NotAsked
        }
    }
}

impl OwnedServer<'_> {
    /// Gives an order for the graphs.
    ///
    /// # Errors
    ///
    /// The words of the connection, `azworkspace-orders-<reason>`, or `azworkspace-monitor-install-<reason>`.
    pub fn watch(&self, known: &mut Known, order: Order, rng: &mut dyn Rng) -> Outcome<Done> {
        let sent = self.with(|sender| sender.own(known, azlin_root::Order::Watch(order), &[], rng));
        match self.done(sent, |no| self.of_watch_no(no))? {
            azlin_root::Done::Watch(done) => Ok(done),
            azlin_root::Done::Around(_)
            | azlin_root::Done::LockedDown { .. }
            | azlin_root::Done::PortOpen { .. }
            | azlin_root::Done::PortClosed
            | azlin_root::Done::UpdatesOn
            | azlin_root::Done::Mail(_)
            | azlin_root::Done::Drive(_)
            | azlin_root::Done::Accounts(_) => Err(self.no_answer()),
        }
    }

    fn of_watch_no(&self, no: azlin_root::No) -> Words {
        match no {
            azlin_root::No::Watch(No::NoProgram) => Words::new("azworkspace-monitor-install-no-program"),
            azlin_root::No::Watch(No::OldProgram) => Words::new("azworkspace-monitor-install-old-program"),
            other => self.refused(&other),
        }
    }
}

#[cfg(test)]
#[path = "watch_test.rs"]
mod watch_test;

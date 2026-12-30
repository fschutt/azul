//! The work behind the orders.

mod accounts;
#[cfg(test)]
pub(crate) mod bed;
pub mod drive;
mod firewall;
pub mod mail;
pub mod outside;
mod packages;
mod programs;
mod sshd;
pub mod system;
mod updates;
mod watch;

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_known::Read;
use azlin_orders::{
    server::{
        sockets::{self, Use},
        Again, Carried, CarriedBy, Desk, NoUndo, NotAgain, NotChanged, Place, Right, Work,
    },
    Left, OsRng,
};
use serde::{Deserialize, Serialize};

use self::{
    firewall::{Rules, Written, RULES},
    sshd::ADDITION,
    system::System,
    updates::NotOn,
};
use crate::{Around, Done, FirewallNo, Listener, No, Order, Port, Protocol, Seen, SshdNo, UndoNo, UpdatesNo};

/// How long the owner has for the yes to new rules. The timer looks once a minute.
const LIMIT: Duration = Duration::from_secs(5 * 60);

/// The program. A test gives it another system, another `/proc` and another mail server.
pub struct Root {
    pub system: Box<dyn System>,
    pub mail: Box<dyn mail::MailServer>,
    pub proc: PathBuf,
}

impl Root {
    /// On the server that this process runs on.
    #[must_use]
    pub fn here() -> Root {
        let proc = PathBuf::from("/proc");
        Root { system: Box::new(system::Real), mail: Box::new(mail::Real { proc: proc.clone() }), proc }
    }
}

/// What is done after old settings came back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum After {
    /// sshd reads its settings again.
    Sshd,
    /// The kernel gets the rules that are on the disk, or none.
    Firewall,
}

impl From<SshdNo> for No {
    fn from(no: SshdNo) -> No {
        No::Sshd(no)
    }
}

impl From<FirewallNo> for No {
    fn from(no: FirewallNo) -> No {
        No::Firewall(no)
    }
}

impl From<UpdatesNo> for No {
    fn from(no: UpdatesNo) -> No {
        No::Updates(no)
    }
}

fn undo_no(no: NoUndo) -> UndoNo {
    match no {
        NoUndo::File(_) => UndoNo::OldSettings,
        NoUndo::NotRecorded => UndoNo::NotRecorded,
        NoUndo::Timer(_) => UndoNo::NoTimer,
        NoUndo::NoClock => UndoNo::NoClock,
    }
}

impl From<NoUndo> for No {
    fn from(no: NoUndo) -> No {
        No::Undo(undo_no(no))
    }
}

impl Again for Root {
    type Again = After;

    fn again(&mut self, what: &After, place: &Place) -> Result<(), NotAgain> {
        match what {
            After::Sshd => sshd::reload(&*self.system).map_err(|_| NotAgain),
            After::Firewall => firewall::follow(&*self.system, place).map_err(|_| NotAgain),
        }
    }
}

fn seen<T>(value: Option<T>) -> Seen<T> {
    value.map_or(Seen::NotKnown, Seen::Known)
}

/// What listens for the outside. A program that listens only for this server itself (127.0.0.1) is not in the list.
fn listeners(proc: &Path) -> Read<Vec<Listener>> {
    let outside = sockets::sockets(proc).map(|all| all.into_iter().filter(|socket| socket.does == Use::Listens && !socket.address.is_loopback()).collect::<Vec<_>>());
    outside.and_then(|outside| {
        sockets::holders(proc).map(|names| {
            let listener = |socket: &sockets::Socket| Listener {
                port: Port {
                    protocol: match socket.protocol {
                        sockets::Protocol::Tcp => Protocol::Tcp,
                        sockets::Protocol::Udp => Protocol::Udp,
                    },
                    number: socket.port,
                },
                program: seen(names.get(&socket.inode).cloned()),
            };
            // one program often listens twice, for IPv4 and for IPv6
            outside.iter().map(listener).collect::<BTreeSet<_>>().into_iter().collect()
        })
    })
}

impl Root {
    fn look_around(&self, place: &Place) -> Around {
        let system = &*self.system;
        Around {
            listens: match listeners(&self.proc) {
                Read::Known(listens) => Seen::Known(listens),
                Read::NotThere | Read::NotKnown(_) => Seen::NotKnown,
            },
            sign_in: seen(sshd::sign_in(system, place).ok()),
            firewall: firewall::stands(system, place),
            others: seen(firewall::others(system, place)),
            updates: seen(updates::stand(system)),
            restart: seen(updates::restart(system, place)),
        }
    }

    /// Changes both, the sign-in and the firewall, in one step that goes back as a whole.
    fn lock_down(&self, open: BTreeSet<Port>, desk: &Desk<'_, Root>) -> Result<Done, No> {
        let (system, place) = (&*self.system, desk.place());
        let Read::Known(mut ssh) = desk.way_in() else { return Err(No::OwnPort) };
        let Read::Known(listens) = listeners(&self.proc) else { return Err(No::ListenersNotKnown) };
        // somebody else may come in at another port of sshd
        ssh.extend(sshd::ready(system, place)?);
        let rules = Rules { ssh, open };
        let file = rules.file()?;
        match firewall::rules(place) {
            Read::NotThere | Read::Known(Ok(_)) => {}
            Read::Known(Err(no)) => return Err(no.into()),
            Read::NotKnown(_) => return Err(FirewallNo::NotWritten.into()),
        }
        // this one may install a package, so it comes after everything that can refuse
        firewall::ready(system)?;

        let mut change = desk.with_undo(&[Path::new(ADDITION), Path::new(RULES)], vec![After::Sshd, After::Firewall], LIMIT)?;
        // from here on every error leaves `change` open, and the order loop puts the old files back before it answers
        firewall::at_start(system, place)?;
        change.put(Path::new(RULES), &file).map_err(|_: NotChanged| FirewallNo::NotWritten)?;
        change.put(Path::new(ADDITION), &sshd::addition()).map_err(|_: NotChanged| SshdNo::NotWritten)?;
        firewall::load(system, place)?;
        sshd::take_up(system, place)?;
        change.made()?;
        let open = rules.all();
        Ok(Done::LockedDown { shut_out: listens.into_iter().filter(|listener| !open.contains(&listener.port)).collect(), open })
    }

    /// Writes other rules. When the kernel does not take them, the old file is back before the answer, also one from an older version of this program:
    /// what this version writes was just refused.
    fn change_rules(&self, place: &Place, old: &Written, new: &Rules) -> Result<(), CarriedBy<Root>> {
        let file = new.file().map_err(|no| Carried::No(no.into()))?;
        if place.put(Path::new(RULES), &file).is_err() {
            return Err(Carried::No(FirewallNo::NotWritten.into()));
        }
        let Err(why) = firewall::load(&*self.system, place) else { return Ok(()) };
        let back = place.put(Path::new(RULES), &old.file()).map_err(|_| FirewallNo::NotWritten).and_then(|()| firewall::load(&*self.system, place));
        let left = match back {
            Ok(()) => Left::AsBefore,
            Err(_) => Left::NotKnown,
        };
        Err(Carried::Stopped { why: why.into(), left })
    }

    fn rules(place: &Place) -> Result<Written, No> {
        match firewall::rules(place) {
            Read::Known(written) => written.map_err(No::Firewall),
            Read::NotThere => Err(No::NotLockedDown),
            Read::NotKnown(_) => Err(FirewallNo::NotWritten.into()),
        }
    }

    fn open_port(&self, port: Port, place: &Place) -> CarriedBy<Root> {
        let old = match Root::rules(place) {
            Ok(written) => written,
            Err(no) => return Carried::No(no),
        };
        match listeners(&self.proc) {
            Read::Known(listens) if listens.iter().any(|listener| listener.port == port) => {}
            Read::Known(_) => return Carried::No(No::NobodyListens),
            Read::NotThere | Read::NotKnown(_) => return Carried::No(No::ListenersNotKnown),
        }
        let mut new = old.rules.clone();
        new.open.insert(port);
        match self.change_rules(place, &old, &new) {
            Err(carried) => carried,
            Ok(()) => Carried::Done(Done::PortOpen { others: seen(firewall::others(&*self.system, place)) }),
        }
    }

    fn close_port(&self, port: Port, place: &Place) -> CarriedBy<Root> {
        let old = match Root::rules(place) {
            Ok(written) => written,
            Err(no) => return Carried::No(no),
        };
        if port.protocol == Protocol::Tcp && old.rules.ssh.contains(&port.number) {
            return Carried::No(No::IsSsh);
        }
        let mut new = old.rules.clone();
        new.open.remove(&port);
        match self.change_rules(place, &old, &new) {
            Ok(()) => Carried::Done(Done::PortClosed),
            Err(carried) => carried,
        }
    }
}

impl Work for Root {
    type Orders = Order;
    /// The largest one of all orders here. Nothing else of a file is looked at before its digest fits the signed order.
    const FILE_MOST: u64 = crate::mail::program::FILE_MOST;

    fn rights(order: &Order) -> &'static [Right] {
        match order {
            // also to read the rules of the kernel one has to be allowed to change them
            Order::LookAround | Order::LockDown { .. } | Order::OpenPort { .. } => &[Right::Network, Right::LookIntoOthers],
            Order::ClosePort { .. } => &[Right::Network],
            Order::SecurityUpdates => &[],
            Order::Mail(order) => mail::rights(order),
            Order::Drive(order) => drive::rights(order),
            Order::Accounts(order) => accounts::rights(order),
            Order::Watch(order) => watch::rights(order),
        }
    }

    fn carry_out(&mut self, order: Order, desk: &mut Desk<'_, Root>) -> CarriedBy<Root> {
        match order {
            Order::LookAround => Carried::Done(Done::Around(self.look_around(desk.place()))),
            // the order loop knows whether the change was begun, and then says what became of it
            Order::LockDown { open } => self.lock_down(open, desk).map_or_else(Carried::No, Carried::Done),
            Order::OpenPort { port } => self.open_port(port, desk.place()),
            Order::ClosePort { port } => self.close_port(port, desk.place()),
            Order::SecurityUpdates => match updates::switch_on(&*self.system, desk.place()) {
                Ok(()) => Carried::Done(Done::UpdatesOn),
                Err(NotOn { why, left: Left::AsBefore }) => Carried::No(why.into()),
                Err(NotOn { why, left }) => Carried::Stopped { why: why.into(), left },
            },
            Order::Mail(order) => match mail::carry_out(order, mail::Here { server: &*self.mail, system: &*self.system, place: desk.place(), proc: &self.proc }, desk.file(), &mut OsRng) {
                Carried::Done(done) => Carried::Done(Done::Mail(done)),
                Carried::No(no) => Carried::No(No::Mail(no)),
                Carried::Stopped { why, left } => Carried::Stopped { why: No::Mail(why), left },
                Carried::NotSeen => Carried::NotSeen,
            },
            Order::Drive(order) => match drive::carry_out(order, &*self.system, desk.place(), desk.file()) {
                Carried::Done(done) => Carried::Done(Done::Drive(done)),
                Carried::No(no) => Carried::No(No::Drive(no)),
                Carried::Stopped { why, left } => Carried::Stopped { why: No::Drive(why), left },
                Carried::NotSeen => Carried::NotSeen,
            },
            Order::Accounts(order) => match accounts::carry_out(order, self, desk) {
                Carried::Done(done) => Carried::Done(Done::Accounts(done)),
                Carried::No(no) => Carried::No(No::Accounts(no)),
                Carried::Stopped { why, left } => Carried::Stopped { why: No::Accounts(why), left },
                Carried::NotSeen => Carried::NotSeen,
            },
            Order::Watch(order) => match watch::carry_out(&order, &*self.mail, &*self.system, desk.place()) {
                Carried::Done(done) => Carried::Done(Done::Watch(done)),
                Carried::No(no) => Carried::No(No::Watch(no)),
                Carried::Stopped { why, left } => Carried::Stopped { why: No::Watch(why), left },
                Carried::NotSeen => Carried::NotSeen,
            },
        }
    }
}

#[cfg(test)]
#[path = "server_test.rs"]
mod server_test;

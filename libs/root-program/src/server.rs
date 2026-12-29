//! The work behind the orders.

#[cfg(test)]
pub(crate) mod bed;
mod firewall;
pub mod mail;
mod packages;
mod sshd;
pub mod system;
mod updates;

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
    firewall::{Rules, RULES},
    sshd::ADDITION,
    system::System,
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

impl From<NoUndo> for No {
    fn from(no: NoUndo) -> No {
        No::Undo(match no {
            NoUndo::File(_) => UndoNo::OldSettings,
            NoUndo::NotRecorded => UndoNo::NotRecorded,
            NoUndo::Timer(_) => UndoNo::NoTimer,
            NoUndo::NoClock => UndoNo::NoClock,
        })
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
        ssh.extend(listens.iter().filter(|listener| listener.port.protocol == Protocol::Tcp && listener.program == Seen::Known("sshd".to_string())).map(|listener| listener.port.number));
        let rules = Rules { ssh, open };
        let file = rules.file()?;
        match firewall::rules(place) {
            Read::NotThere | Read::Known(Ok(_)) => {}
            Read::Known(Err(no)) => return Err(no.into()),
            Read::NotKnown(_) => return Err(FirewallNo::NotWritten.into()),
        }
        // this one may install a package, so it comes after everything that can refuse
        sshd::ready(system, place)?;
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

    /// Writes other rules. When the kernel does not take them, the old ones are back before the answer.
    fn change_rules(&self, place: &Place, old: &Rules, new: &Rules) -> Result<(), CarriedBy<Root>> {
        let (file, before) = match (new.file(), old.file()) {
            (Ok(file), Ok(before)) => (file, before),
            (Err(no), _) | (_, Err(no)) => return Err(Carried::No(no.into())),
        };
        if place.put(Path::new(RULES), &file).is_err() {
            return Err(Carried::No(FirewallNo::NotWritten.into()));
        }
        let Err(why) = firewall::load(&*self.system, place) else { return Ok(()) };
        let back = place.put(Path::new(RULES), &before).map_err(|_| FirewallNo::NotWritten).and_then(|()| firewall::load(&*self.system, place));
        let left = match back {
            Ok(()) => Left::AsBefore,
            Err(_) => Left::NotKnown,
        };
        Err(Carried::Stopped { why: why.into(), left })
    }

    fn rules(place: &Place) -> Result<Rules, No> {
        match firewall::rules(place) {
            Read::Known(rules) => rules.map_err(No::Firewall),
            Read::NotThere => Err(No::NotLockedDown),
            Read::NotKnown(_) => Err(FirewallNo::NotWritten.into()),
        }
    }

    fn open_port(&self, port: Port, place: &Place) -> CarriedBy<Root> {
        let old = match Root::rules(place) {
            Ok(rules) => rules,
            Err(no) => return Carried::No(no),
        };
        match listeners(&self.proc) {
            Read::Known(listens) if listens.iter().any(|listener| listener.port == port) => {}
            Read::Known(_) => return Carried::No(No::NobodyListens),
            Read::NotThere | Read::NotKnown(_) => return Carried::No(No::ListenersNotKnown),
        }
        let mut new = old.clone();
        new.open.insert(port);
        match (self.change_rules(place, &old, &new), firewall::others(&*self.system, place)) {
            (Err(carried), _) => carried,
            (Ok(()), Some(others)) => Carried::Done(Done::PortOpen { others }),
            // it is open here, and whether another firewall keeps it out is not known
            (Ok(()), None) => Carried::NotSeen,
        }
    }

    fn close_port(&self, port: Port, place: &Place) -> CarriedBy<Root> {
        let old = match Root::rules(place) {
            Ok(rules) => rules,
            Err(no) => return Carried::No(no),
        };
        if port.protocol == Protocol::Tcp && old.ssh.contains(&port.number) {
            return Carried::No(No::IsSsh);
        }
        let mut new = old.clone();
        new.open.remove(&port);
        match self.change_rules(place, &old, &new) {
            Ok(()) => Carried::Done(Done::PortClosed),
            Err(carried) => carried,
        }
    }
}

impl Work for Root {
    type Orders = Order;
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    /// No order brings a file yet.
    const FILE_MOST: u64 = 0;

    fn rights(order: &Order) -> &'static [Right] {
        match order {
            // also to read the rules of the kernel one has to be allowed to change them
            Order::LookAround | Order::LockDown { .. } | Order::OpenPort { .. } => &[Right::Network, Right::LookIntoOthers],
            Order::ClosePort { .. } => &[Right::Network],
            Order::SecurityUpdates => &[],
            Order::Mail(order) => mail::rights(order),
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
                Err(no @ (UpdatesNo::OtherSystem | UpdatesNo::NotWritten)) => Carried::No(no.into()),
                Err(no @ (UpdatesNo::NotInstalled | UpdatesNo::NotOn)) => Carried::Stopped { why: no.into(), left: Left::Changed },
            },
            Order::Mail(order) => match mail::carry_out(order, &*self.mail, &*self.system, desk.place(), &mut OsRng) {
                Carried::Done(done) => Carried::Done(Done::Mail(done)),
                Carried::No(no) => Carried::No(No::Mail(no)),
                Carried::Stopped { why, left } => Carried::Stopped { why: No::Mail(why), left },
                Carried::NotSeen => Carried::NotSeen,
            },
        }
    }
}

#[cfg(test)]
#[path = "server_test.rs"]
mod server_test;

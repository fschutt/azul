//! A server that takes the orders of this workspace: the app brings the program `azlin-root` there, looks how the server stands, and locks it down.
//!
//! No shell script is sent. The orders are values of [`Order`], signed with the key of the workspace, and each answer is a type. This module turns the
//! answers into sentences.
//!
//! ```ignore
//! let server = OwnedServer { ssh, target, keys: &signing_keys, name: "Anna, laptop", program: &|processor| fetch(processor), limit };
//! let Taken { mut known, program, signers, disk } = server.take_orders(kept, &mut OsRng)?;   // the caller keeps `known`, and shows `signers.unknown()`
//! let around = server.look_around(&mut known, &mut OsRng)?;        // what listens, for the person to choose from
//! let locked = server.lock_down(&mut known, open, &mut OsRng, &mut std::thread::sleep)?;
//! let opened = server.open_ports(&mut known, &installed.reached_by.ports(), &mut OsRng);   // after a program was installed
//! ```

pub mod access;
pub mod accounts;
pub mod drive;
pub mod mail;
pub mod ports;
pub mod program;
pub mod relays;
pub mod signers;
pub mod watch;
pub mod ways_in;

use std::{collections::BTreeSet, fmt::Debug, time::Duration};

use azlin_orders::{
    frame,
    ready::{ready, Ready, Stays},
    send::{Brought, Login, Sender, Sent},
    ClaimNo, Ended, Left, Refusal, Rng, Role,
};
pub use azlin_orders::{
    send::{Known, Processor},
    Number, ServerId,
};
use azlin_root::{
    app::{lock_down, LockedDown},
    Done, FirewallNo, No, Order, SshdNo,
};
pub use azlin_root::{Around, Firewall, Listener, OtherFirewall, Port, Protocol, Restart, Seen, SignIn, Updates};
use azul_crypto::sig::SigningKeys;

use self::signers::Signers;
use crate::{
    orders::ToServer,
    ssh::{SshTransport, Target},
    words::{Outcome, Words},
};

/// One server of the workspace.
pub struct OwnedServer<'a> {
    pub ssh: &'a dyn SshTransport,
    pub target: &'a Target,
    /// The signing key of this computer. The server takes orders only of the keys in its list.
    pub keys: &'a SigningKeys,
    /// How this computer is called in the list of a server that it sets up, for example `Anna, laptop`.
    pub name: &'a str,
    /// Gets the program for a processor, for example from the signed release.
    pub program: &'a dyn Fn(Processor) -> Outcome<Vec<u8>>,
    /// How long one order may take. A lock down can install a package first, which takes minutes.
    pub limit: Duration,
}

/// A server that takes the orders of this workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Taken {
    /// The caller keeps it with the server.
    pub known: Known,
    pub program: ProgramThere,
    pub signers: Signers,
    pub disk: Disk,
}

/// Whether the server still has everything that was changed on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disk {
    AsBefore,
    /// It names an older order as the last one than it did before: somebody put an old copy of its disk back. What was changed since then is gone.
    OlderCopy,
}

/// What the look says about the disk, compared with what this app knew when it began. The number goes into `known`, so that the next look compares with it.
fn disk(kept: Option<Known>, known: &mut Known, looked: &frame::Looked) -> Disk {
    known.changed = match &looked.last {
        frame::LastOrder::Was(last) => last.number,
        frame::LastOrder::None => Number::NONE,
    };
    match kept {
        Some(kept) if kept.server == known.server && known.changed < kept.changed => Disk::OlderCopy,
        Some(_) | None => Disk::AsBefore,
    }
}

/// Why a server does not take the orders of this computer.
enum NotTaken {
    /// It takes orders, and the key of this computer is not in its list.
    OtherKeys(Words),
    Not(Words),
}

impl From<NotTaken> for Words {
    fn from(not: NotTaken) -> Words {
        match not {
            NotTaken::OtherKeys(words) | NotTaken::Not(words) => words,
        }
    }
}

/// What a server does with the key of today when it takes the orders of one of before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewKey {
    /// It puts it in the place of the old one.
    TakesOver,
    /// Another computer has the key of today too, so no server learns it from here.
    NotAlone,
}

/// Which key of this computer a server takes.
pub enum Signs {
    /// The one of today.
    Now,
    /// Still this one of before.
    Before { keys: Box<SigningKeys>, stays: Stay },
}

/// Why a server still takes a key of before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stay {
    /// It was not asked to change it ([`NewKey::NotAlone`]).
    NotAsked,
    /// It did not change it.
    Refused(Words),
}

/// Which program a server has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProgramThere {
    Newest,
    /// It has the same orders as the newest one, so the server can be used. `says` is for the person, and `why` the reason that it was not replaced.
    Old { says: Words, why: Words },
}

/// A server after its lock down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Locked {
    /// What can be reached from outside.
    pub open: BTreeSet<Port>,
    /// What listens there and can be reached no more.
    pub shut_out: Vec<Listener>,
}

/// What came of ports that were to open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opened {
    /// The server was not locked down, or somebody took that back: no firewall of ours keeps anything shut.
    NotLockedDown,
    Tried(Tried),
}

/// Ports that were to open, by what became of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tried {
    /// They can be reached from outside now.
    pub open: BTreeSet<Port>,
    /// No program listens there, so they stay shut.
    pub silent: BTreeSet<Port>,
    /// Other firewalls on the server. They can still keep the open ones shut.
    pub others: Seen<BTreeSet<OtherFirewall>>,
    /// An error says why it stopped before the last port. The ports in neither set are as they were, or the answer about them was lost.
    pub rest: Outcome<()>,
}

impl OwnedServer<'_> {
    fn with<T>(&self, work: impl FnOnce(&Sender<'_, ToServer<'_>>) -> T) -> T {
        let way = ToServer { ssh: self.ssh, target: self.target, limit: self.limit };
        work(&Sender { way: &way, login: Login::of(&self.target.user), keys: self.keys, name: self.name })
    }

    fn words(&self, key: &str) -> Words {
        Words::new(key).arg("host", self.target.host.as_str())
    }

    /// Something that a person cannot do much about. The reason is for somebody who looks into it.
    fn refused(&self, why: &dyn Debug) -> Words {
        self.words("azworkspace-orders-refused").arg("reason", format!("{why:?}"))
    }

    fn no_answer(&self) -> Words {
        self.words("azworkspace-orders-no-answer")
    }

    fn of_refusal(&self, refusal: &Refusal) -> Words {
        match refusal {
            Refusal::NotSigned => self.words("azworkspace-orders-other-owner"),
            Refusal::NotAllowed { needs: Role::Owner } => self.words("azworkspace-orders-only-owner"),
            Refusal::Busy => self.words("azworkspace-orders-busy"),
            Refusal::Waiting { .. } => self.words("azworkspace-orders-waiting"),
            Refusal::NoRoom => self.words("azworkspace-orders-no-room"),
            Refusal::ReadOnly => self.words("azworkspace-orders-read-only"),
            Refusal::DiskFailed => self.words("azworkspace-orders-disk-failed"),
            Refusal::NotRoot
            | Refusal::NotClaimed
            | Refusal::OtherServer
            | Refusal::OtherProgram { .. }
            | Refusal::OtherVersion { .. }
            | Refusal::Used { .. }
            | Refusal::TooFar { .. }
            | Refusal::NotAllowed { needs: Role::Admin }
            | Refusal::Unreadable(_)
            | Refusal::OtherFile { .. }
            | Refusal::State(_)
            | Refusal::RightsStay => self.refused(refusal),
        }
    }

    fn of_no(&self, no: No) -> Words {
        match no {
            No::Sshd(SshdNo::NoAdditions) => self.words("azworkspace-password-off-no-dropin"),
            No::Sshd(SshdNo::Broken | SshdNo::Refused) => self.words("azworkspace-password-off-invalid"),
            No::Sshd(SshdNo::StillPassword) => self.words("azworkspace-password-off-still-on"),
            No::Sshd(SshdNo::NotReloaded) => self.words("azworkspace-password-off-reload-failed"),
            No::Sshd(SshdNo::NoKeys) => self.words("azworkspace-lock-no-keys"),
            No::Firewall(FirewallNo::NoNft) => self.words("azworkspace-lock-no-nft"),
            No::Firewall(FirewallNo::ChangedByHand) => self.words("azworkspace-lock-by-hand"),
            No::ListenersNotKnown => self.words("azworkspace-lock-ports-not-known"),
            // `open_ports` reads `NobodyListens` and `NotLockedDown` itself, and nobody sends an order that `IsSsh` answers
            No::OwnPort
            | No::Sshd(SshdNo::NotThere | SshdNo::NotWritten | SshdNo::Accounts)
            | No::Firewall(FirewallNo::TooManyPorts | FirewallNo::NotWritten | FirewallNo::Refused | FirewallNo::NotAtStart)
            | No::Undo(_)
            | No::IsSsh
            | No::NobodyListens
            | No::NotLockedDown
            | No::Updates(_)
            | No::Mail(_)
            | No::Drive(_)
            | No::Accounts(_)
            | No::Watch(_) => self.refused(&no),
        }
    }

    /// The answer of a server that did what was wanted, or the sentence for the person.
    fn done<D, N: Debug>(&self, sent: Sent<D, N, Words>, of_no: impl Fn(N) -> Words) -> Outcome<D> {
        Err(match sent {
            Sent::Ended(Ended::Done(done)) => return Ok(done),
            Sent::Ended(Ended::Refused(refusal)) => self.of_refusal(&refusal),
            Sent::Ended(Ended::No(why) | Ended::Stopped { why, left: Left::AsBefore }) => of_no(why),
            Sent::Ended(Ended::Stopped { why, left: Left::Changed | Left::NotKnown }) => self.words("azworkspace-orders-half").arg("reason", format!("{why:?}")),
            Sent::Ended(Ended::NotKnown(_)) => self.no_answer(),
            Sent::NotStarted(words) => words,
            Sent::NotSealed(why) => self.refused(&why),
            Sent::NoProgram => self.refused(&"NoProgram"),
            Sent::NoNumber => self.refused(&"NoNumber"),
        })
    }

    fn of_brought(&self, brought: Brought<Words>) -> Words {
        match brought {
            Brought::NotStarted(words) | Brought::Broke(words) => words,
            Brought::NotCopied { code } => self.words("azworkspace-orders-not-copied").arg("code", code),
            Brought::Claim(Ended::No(ClaimNo::OtherOwner)) => self.words("azworkspace-orders-other-owner"),
            Brought::Claim(Ended::No(why) | Ended::Stopped { why, .. }) => self.refused(&why),
            Brought::Claim(Ended::Refused(refusal)) => self.of_refusal(&refusal),
            Brought::Claim(Ended::Done(_) | Ended::NotKnown(_)) => self.no_answer(),
            Brought::TooLong => self.refused(&"TooLong"),
        }
    }

    /// Makes the server take the orders of this workspace: the program is copied there when it is missing, and replaced when it is older than this app.
    ///
    /// `kept` is what the workspace remembers of the server. Without it the program is asked, so nothing is lost with it.
    ///
    /// # Errors
    ///
    /// The words of the connection, those of the source of the program, or `azworkspace-orders-<reason>`.
    pub fn take_orders(&self, kept: Option<Known>, rng: &mut dyn Rng) -> Outcome<Taken> {
        Ok(self.take(kept, rng)?)
    }

    /// The same for a computer that had other signing keys `before`, the newest first. They are read only when the server does not know the one of today.
    ///
    /// # Errors
    ///
    /// Those of [`OwnedServer::take_orders`] and of `before`.
    pub fn take_orders_since(&self, before: &dyn Fn() -> Outcome<Vec<SigningKeys>>, new: NewKey, kept: Option<Known>, rng: &mut dyn Rng) -> Outcome<(Taken, Signs)> {
        let nobody = match self.take(kept, rng) {
            Ok(taken) => return Ok((taken, Signs::Now)),
            Err(NotTaken::Not(words)) => return Err(words),
            Err(NotTaken::OtherKeys(words)) => words,
        };
        for keys in before()? {
            let was = OwnedServer { keys: &keys, ..*self };
            let mut taken = match was.take(kept, rng) {
                Ok(taken) => taken,
                Err(NotTaken::OtherKeys(_)) => continue,
                Err(NotTaken::Not(words)) => return Err(words),
            };
            let stays = match new {
                NewKey::NotAlone => Stay::NotAsked,
                NewKey::TakesOver => match was.change_key(&mut taken.known, &taken.signers, self.keys, rng) {
                    Ok(signers) => return Ok((Taken { signers, ..taken }, Signs::Now)),
                    Err(words) => Stay::Refused(words),
                },
            };
            return Ok((taken, Signs::Before { keys: Box::new(keys), stays }));
        }
        Err(nobody)
    }

    fn take(&self, kept: Option<Known>, rng: &mut dyn Rng) -> Result<Taken, NotTaken> {
        let of_look = |sent: Sent<frame::Done, frame::No, Words>| match self.done(sent, |why| self.refused(&why)) {
            // an answer to another question
            Ok(_) => self.no_answer(),
            Err(words) => words,
        };
        Err(NotTaken::Not(match self.with(|sender| ready::<Order, _, _>(sender, kept, self.program, rng)) {
            Ready::Takes { mut known, looked, .. } => {
                let disk = disk(kept, &mut known, &looked);
                return Ok(Taken { known, program: ProgramThere::Newest, signers: Signers::of(looked, self.keys), disk });
            }
            Ready::TakesOld { mut known, looked, why } => {
                let why = match why {
                    Stays::NoFile(words) => words,
                    Stays::NoNewer => self.words("azworkspace-orders-file-older"),
                    Stays::NotTaken(no) => self.refused(&no),
                    Stays::Refused(refusal) => self.of_refusal(&refusal),
                };
                let program = ProgramThere::Old { says: self.words("azworkspace-orders-old-program").arg("version", looked.program.version), why };
                let disk = disk(kept, &mut known, &looked);
                return Ok(Taken { known, program, signers: Signers::of(looked, self.keys), disk });
            }
            Ready::NotBrought(Brought::Claim(Ended::No(ClaimNo::OtherOwner))) | Ready::NotLooked(Sent::Ended(Ended::Refused(Refusal::NotSigned))) => {
                return Err(NotTaken::OtherKeys(self.words("azworkspace-orders-other-owner")));
            }
            Ready::NotStarted(words) | Ready::NoFile(words) => words,
            Ready::NoAnswer => self.no_answer(),
            Ready::OtherMachine => self.words("azworkspace-orders-other-machine"),
            Ready::NotBrought(brought) => self.of_brought(brought),
            Ready::NotLooked(sent) | Ready::NotReplaced(sent) => of_look(sent),
            Ready::AppOlder { .. } => self.words("azworkspace-orders-app-older"),
            Ready::FileOlder { .. } => self.words("azworkspace-orders-file-older"),
        }))
    }

    /// How the server stands. Nothing is changed.
    ///
    /// # Errors
    ///
    /// The words of the connection or `azworkspace-orders-<reason>`.
    pub fn look_around(&self, known: &mut Known, rng: &mut dyn Rng) -> Outcome<Around> {
        match self.done(self.with(|sender| sender.own(known, Order::LookAround, &[], rng)), |no| self.of_no(no))? {
            Done::Around(around) => Ok(around),
            Done::LockedDown { .. } | Done::PortOpen { .. } | Done::PortClosed | Done::UpdatesOn | Done::Mail(_) | Done::Drive(_) | Done::Accounts(_) | Done::Watch(_) => Err(self.no_answer()),
        }
    }

    /// Sign-in with a key only, and a firewall that lets in SSH and the ports `open`. The app signs in once more under the new rules; when that fails,
    /// the server goes back to its old ones by itself. `wait` lets time pass between two tries.
    ///
    /// # Errors
    ///
    /// The words of the connection, `azworkspace-orders-<reason>`, `azworkspace-lock-<reason>`, or those of the sign-in with a password.
    pub fn lock_down(&self, known: &mut Known, open: BTreeSet<Port>, rng: &mut dyn Rng, wait: &mut dyn FnMut(Duration)) -> Outcome<Locked> {
        Err(match self.with(|sender| lock_down(sender, known, open, rng, wait)) {
            LockedDown::Holds { open, shut_out } => return Ok(Locked { open, shut_out }),
            LockedDown::Not(sent) => match self.done(sent, |no| self.of_no(no)) {
                Ok(_) => self.no_answer(),
                Err(words) => words,
            },
            LockedDown::WentBack => self.words("azworkspace-lock-back"),
            LockedDown::ShutOut => self.words("azworkspace-lock-shut-out"),
            LockedDown::Stuck => self.words("azworkspace-lock-stuck"),
        })
    }

    /// Lets these ports in, for programs that listen there already. On a server without the firewall of a lock down nothing is shut, so nothing happens.
    pub fn open_ports(&self, known: &mut Known, ports: &BTreeSet<Port>, rng: &mut dyn Rng) -> Opened {
        let mut tried = Tried { open: BTreeSet::new(), silent: BTreeSet::new(), others: Seen::Known(BTreeSet::new()), rest: Ok(()) };
        for &port in ports {
            let done = match self.with(|sender| sender.own(known, Order::OpenPort { port }, &[], rng)) {
                Sent::Ended(Ended::No(No::NotLockedDown)) => return Opened::NotLockedDown,
                Sent::Ended(Ended::No(No::NobodyListens)) => {
                    tried.silent.insert(port);
                    continue;
                }
                sent => self.done(sent, |no| self.of_no(no)),
            };
            match done {
                Ok(Done::PortOpen { others }) => {
                    tried.open.insert(port);
                    tried.others = others;
                }
                Ok(Done::Around(_) | Done::LockedDown { .. } | Done::PortClosed | Done::UpdatesOn | Done::Mail(_) | Done::Drive(_) | Done::Accounts(_) | Done::Watch(_)) => {
                    tried.rest = Err(self.no_answer());
                    break;
                }
                Err(words) => {
                    tried.rest = Err(words);
                    break;
                }
            }
        }
        Opened::Tried(tried)
    }

    /// The server installs its security updates by itself from now on.
    ///
    /// # Errors
    ///
    /// The words of the connection or `azworkspace-orders-<reason>`.
    pub fn security_updates(&self, known: &mut Known, rng: &mut dyn Rng) -> Outcome<()> {
        match self.done(self.with(|sender| sender.own(known, Order::SecurityUpdates, &[], rng)), |no| self.of_no(no))? {
            Done::UpdatesOn => Ok(()),
            Done::Around(_) | Done::LockedDown { .. } | Done::PortOpen { .. } | Done::PortClosed | Done::Mail(_) | Done::Drive(_) | Done::Accounts(_) | Done::Watch(_) => Err(self.no_answer()),
        }
    }
}

#[cfg(test)]
#[path = "server_orders_test.rs"]
mod server_orders_test;

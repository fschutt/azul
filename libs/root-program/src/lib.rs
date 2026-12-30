//! What the app of the owner can tell a server to do as root.
//!
//! [`Order`] is the whole list. An order names what is wanted and never how: there is no variant for a command, a script or a path. The app and the
//! program are built from this one type, so an order that the program does not know cannot be written in the app.
//!
//! A new server gets these, in this order:
//!
//! ```text
//! LookAround                       what can be reached from outside, and how one signs in
//! LockDown { open: [] }            sign-in with a key only, and a firewall that lets SSH in and nothing else
//! (the app connects anew)
//! frame::Order::Keep               without it, the old settings are back after five minutes
//! SecurityUpdates                  the system installs them by itself from now on
//! ... a program is installed, and its port opens with OpenPort ...
//! ```
//!
//! [`app`] has these steps for the app. The work behind the orders is in `server`, which runs on the server only.
//!
//! Nearly all orders of this list are for admins too. They put no file, no unit and no rule there whose content the order chooses: each writes what the
//! program has in itself, with ports, addresses and names of accounts filled in. Another program and another list of keys are for an owner
//! ([`azlin_orders::frame`]), and so are the program of the mail server and the password of its administrator ([`mail::program`]).

#![deny(unsafe_code)]

pub mod accounts;
pub mod app;
pub mod drive;
pub mod mail;
pub mod names;
#[cfg(unix)]
pub mod server;
pub mod watch;

use std::collections::BTreeSet;

use azlin_orders::{Attached, Does, OrderSet, Release, Role};
pub use azlin_orders::{Seen, Shown};
use serde::{Deserialize, Serialize};

/// The orders of this program. The ones that every program has (look, keep, another version, another owner) are in [`azlin_orders::frame`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Order {
    /// How the server stands. Nothing is changed.
    LookAround,
    /// Sign-in with a key only, and a firewall that lets in SSH and the ports `open`, and nothing else. It goes back by itself without a yes.
    ///
    /// On a new server `open` is empty. On one that already does something the app shows the person what [`Order::LookAround`] found, and the person
    /// says what stays open.
    LockDown { open: BTreeSet<Port> },
    /// Lets one more port in. Something has to listen there already: a port opens with its service, and not before.
    OpenPort { port: Port },
    /// Closes a port again, for example because its service goes.
    ClosePort { port: Port },
    /// The system installs its security updates by itself from now on.
    SecurityUpdates,
    /// Something about the mail server.
    Mail(mail::Order),
    /// Something about the copy of the mail in the drive.
    Drive(drive::Order),
    /// Something about the accounts of the server and the keys that sign in to them.
    Accounts(accounts::Order),
    /// A look at the server for the graphs of the app.
    Watch(watch::Order),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Protocol {
    Tcp,
    Udp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Port {
    pub protocol: Protocol,
    pub number: u16,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Done {
    Around(Around),
    /// The new rules hold, and wait for the yes of a new connection.
    LockedDown {
        /// What the firewall lets in. The ports of SSH are among them.
        open: BTreeSet<Port>,
        /// What listens and cannot be reached any more.
        shut_out: Vec<Listener>,
    },
    /// The firewall lets it in now. `others` are firewalls that this program did not set up. They can still keep it out.
    PortOpen { others: Seen<BTreeSet<OtherFirewall>> },
    PortClosed,
    UpdatesOn,
    Mail(mail::Done),
    Drive(drive::Done),
    Accounts(accounts::Done),
    Watch(watch::Done),
}

/// How the server stands. Each part says for itself when it could not be read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Around {
    /// What can be reached from outside when no firewall stands before it.
    pub listens: Seen<Vec<Listener>>,
    pub sign_in: Seen<SignIn>,
    pub firewall: Firewall,
    pub others: Seen<BTreeSet<OtherFirewall>>,
    pub updates: Seen<Updates>,
    pub restart: Seen<Restart>,
}

/// A program that waits for connections or packets from outside.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Listener {
    pub port: Port,
    /// The name of the program as it calls itself. The app shows it as text and trusts it with nothing.
    pub program: Seen<String>,
}

/// How a person can sign in over SSH.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SignIn {
    KeyOnly,
    /// At least one account can sign in with a password.
    Password,
}

/// The firewall of this program.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Firewall {
    /// The server was never locked down.
    None,
    On {
        open: BTreeSet<Port>,
    },
    /// Its rules are written down, and the kernel does not have them. Another program can have cleared all rules.
    Off {
        open: BTreeSet<Port>,
    },
    /// It is on, and the kernel has other rules than this program would write now: an order was cut off after the file and before the kernel, somebody
    /// changed them in the kernel, or an older version of the program wrote them. `open` is what is written down. The next order about a port brings all
    /// of it together.
    Differs {
        open: BTreeSet<Port>,
    },
    NotKnown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OtherFirewall {
    Ufw,
    Firewalld,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Updates {
    On,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Restart {
    /// An update that is installed works only after a restart.
    Needed,
    NotNeeded,
}

/// Why an order was not carried out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum No {
    /// The port of the owner's own connection was not found, so a firewall could shut the owner out.
    OwnPort,
    Sshd(SshdNo),
    Firewall(FirewallNo),
    Undo(UndoNo),
    /// What listens on this server could not be read.
    ListenersNotKnown,
    /// Nothing listens at this port from outside.
    NobodyListens,
    /// The port of SSH does not close.
    IsSsh,
    /// The server is not locked down, so no firewall of this program is there.
    NotLockedDown,
    Updates(UpdatesNo),
    Mail(mail::No),
    Drive(drive::No),
    Accounts(accounts::No),
    Watch(watch::No),
}

/// What is wrong with the settings for signing in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SshdNo {
    /// There is no OpenSSH server.
    NotThere,
    /// It refuses its own settings, also without a change of ours.
    Broken,
    /// It does not read the folder for additions, `/etc/ssh/sshd_config.d`.
    NoAdditions,
    /// The addition could not be written.
    NotWritten,
    /// It refuses its settings with the addition.
    Refused,
    /// An account can still sign in with a password, or in another way that is no key.
    StillPassword,
    /// Sign-in with a key is off, or a key alone is not enough. Without passwords nobody would get in.
    NoKeys,
    /// The accounts of the server could not be read.
    Accounts,
    /// It did not take the new settings.
    NotReloaded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FirewallNo {
    /// The program `nft` is not on the server, and its package could not be installed.
    NoNft,
    /// More ports than anybody needs open.
    TooManyPorts,
    /// The rules on the server are not the ones that this program wrote.
    ChangedByHand,
    NotWritten,
    /// The kernel did not take the rules.
    Refused,
    /// It would not come back after a restart of the server.
    NotAtStart,
}

/// Why old settings could not be kept for the way back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UndoNo {
    /// The settings of today cannot be read.
    OldSettings,
    NotRecorded,
    /// Nothing would bring them back: the server has no systemd, or it did not take the timer.
    NoTimer,
    NoClock,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UpdatesNo {
    /// Not a system that this program knows: it knows Debian, Ubuntu and the ones made from them.
    OtherSystem,
    /// The package that installs updates could not be installed.
    NotInstalled,
    NotWritten,
    /// It is set up, and the system says that it does not run.
    NotOn,
}

impl OrderSet for Order {
    const NAME: &'static str = "azlin-root";
    const VERSION: u32 = 2;
    const RELEASE: Release = Release::read(env!("CARGO_PKG_VERSION")).unwrap();
    type Done = Done;
    type No = No;

    fn word(&self) -> &'static str {
        match self {
            Order::LookAround => "look-around",
            Order::LockDown { .. } => "lock-down",
            Order::OpenPort { .. } => "open-port",
            Order::ClosePort { .. } => "close-port",
            Order::SecurityUpdates => "security-updates",
            Order::Mail(order) => order.word(),
            Order::Drive(order) => order.word(),
            Order::Accounts(order) => order.word(),
            Order::Watch(order) => order.word(),
        }
    }

    fn least(&self) -> Role {
        match self {
            // reads
            Order::LookAround => Role::Admin,
            // the text of the settings and of the rules is in this program. An order fills in port numbers
            Order::LockDown { .. } | Order::OpenPort { .. } | Order::ClosePort { .. } => Role::Admin,
            // one package of the system itself, and its settings from this program
            Order::SecurityUpdates => Role::Admin,
            Order::Mail(order) => order.least(),
            Order::Drive(order) => order.least(),
            Order::Accounts(order) => order.least(),
            Order::Watch(order) => order.least(),
        }
    }

    fn does(&self) -> Does {
        match self {
            Order::LookAround => Does::Looks,
            Order::LockDown { .. } | Order::OpenPort { .. } | Order::ClosePort { .. } | Order::SecurityUpdates => Does::Changes,
            Order::Mail(order) => order.does(),
            Order::Drive(order) => order.does(),
            Order::Accounts(order) => order.does(),
            Order::Watch(order) => order.does(),
        }
    }

    fn attached(&self) -> Attached {
        match self {
            Order::Mail(order) => order.attached(),
            Order::Drive(order) => order.attached(),
            Order::LookAround
            | Order::LockDown { .. }
            | Order::OpenPort { .. }
            | Order::ClosePort { .. }
            | Order::SecurityUpdates
            | Order::Accounts(_)
            | Order::Watch(_) => Attached::Nothing,
        }
    }
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;

//! The orders for the graphs of the app: how the server stands right now, and what it wrote down while the app was closed.
//!
//! ```text
//! Look { server: Mail }        the processor, the memory, the disks, the services: the numbers of azlin_metrics::host
//! LookMail { host }            the queue of the mail server, and the end of its certificate
//! LookReputation { names, .. } what others make of the mail of this server
//! Knock { hosts }              whether these mail servers can be reached at port 25
//! SetTimer                     from now on `azdrive monitor sample` writes the numbers of `Look` down once a minute
//! Timer                        whether it does
//! History { since }            what it wrote
//! ```

pub mod reputation;

use std::collections::BTreeMap;

use azlin_metrics::{Kind, Sample};
use azlin_orders::{Does, Role};
use serde::{Deserialize, Serialize};

use self::reputation::{Knock, Reputation};
use crate::{names::DnsName, Seen, Shown};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Order {
    Look { server: Server },
    /// `host` is the name that the certificate of the mail server is for.
    LookMail { host: DnsName },
    /// The addresses of `names`, which can be asked in a block list, the mail that left in the last 24 hours, and the reports of others about `domain`.
    LookReputation { names: Vec<DnsName>, domain: DnsName },
    /// Calls these mail servers at port 25 and waits for their greeting. Many companies keep that port closed on the way out of a new server.
    Knock { hosts: Vec<DnsName> },
    /// The numbers that are newer than `since`, in seconds since 1970. A long history comes in pages.
    History { since: u64 },
    Timer,
    /// Once more on a server that has the timer brings its units to what this program has.
    SetTimer,
}

/// What the server is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Server {
    /// Its mail ports and the services of the mail are looked at too.
    Mail,
    Other,
}

impl Order {
    #[must_use]
    pub fn word(&self) -> &'static str {
        match self {
            Order::Look { .. } => "watch-look",
            Order::LookMail { .. } => "watch-look-mail",
            Order::LookReputation { .. } => "watch-look-reputation",
            Order::Knock { .. } => "watch-knock",
            Order::History { .. } => "watch-history",
            Order::Timer => "watch-timer",
            Order::SetTimer => "watch-set-timer",
        }
    }

    /// Who may give it at least.
    #[must_use]
    pub fn least(&self) -> Role {
        match self {
            // read numbers and names of services
            Order::Look { .. } | Order::LookMail { .. } | Order::History { .. } | Order::Timer => Role::Admin,
            // read numbers and addresses. Admins choose which names are asked and which mail servers are called, and no word of theirs goes there
            Order::LookReputation { .. } | Order::Knock { .. } => Role::Admin,
            // the account and the units are in this program, and the units start a program that is on the server already
            Order::SetTimer => Role::Admin,
        }
    }

    /// Whether it changes the server.
    #[must_use]
    pub fn does(&self) -> Does {
        match self {
            Order::Look { .. } | Order::LookMail { .. } | Order::LookReputation { .. } | Order::Knock { .. } | Order::History { .. } | Order::Timer => Does::Looks,
            Order::SetTimer => Does::Changes,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Done {
    /// What could not be read is not in the list.
    Looked(Vec<Measured>),
    Mail(Mail),
    Reputation(Reputation),
    /// One entry for each host of the order, in the same order.
    Knocked(Vec<Knock>),
    History(History),
    Timer(Timer),
    /// It is on.
    TimerSet,
}

/// One number of a look, with the names of `azlin_metrics::model`. The app checks it like a number from anywhere else.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Measured {
    /// For example `server.disk.used.pct`.
    pub name: String,
    /// For example `mount` and `/`.
    pub labels: BTreeMap<String, String>,
    pub kind: Kind,
    pub value: f64,
}

impl From<Sample> for Measured {
    fn from(sample: Sample) -> Measured {
        Measured { name: sample.key.name, labels: sample.key.labels.into_iter().collect(), kind: sample.kind, value: sample.value }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mail {
    /// The messages that wait until they can leave.
    pub waiting: Seen<u64>,
    /// When the certificate ends, as `openssl` prints it: `Mar  9 10:00:00 2027 GMT`.
    pub certificate_ends: Seen<Shown>,
    /// The clock of the server, in seconds since 1970.
    pub now: Seen<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum History {
    /// `azdrive` is not on this server.
    NoProgram,
    /// Its `azdrive` does not know this question.
    OldProgram,
    /// The timer was never set up.
    NoTimer,
    /// The text of `azdrive monitor dump`, which [`azlin_metrics::dump`] describes. It says itself whether there is more.
    Page(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Timer {
    NoProgram,
    OldProgram,
    NoTimer,
    /// It is set up and has written nothing yet.
    Empty,
    /// It wrote nothing in the last ten minutes. `newest` is in seconds since 1970, by the clock of the server.
    Stale { newest: u64 },
    Alive { newest: u64 },
}

/// Why an order for the graphs was not carried out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum No {
    /// `azdrive` is not on this server.
    NoProgram,
    /// Its `azdrive` cannot write the numbers down.
    OldProgram,
    /// What was written down, or whether anything was, could not be read.
    NotRead,
    /// The order has more names or hosts than one order may have.
    TooMany,
    /// The part of this program that asks computers elsewhere did not run, or did not answer.
    NoAnswer,
    /// The account for the timer, its group or its folder could not be made.
    NoAccount,
    NotWritten,
    /// systemd did not start the timer.
    NotStarted,
}

#[cfg(test)]
#[path = "watch_test.rs"]
mod watch_test;

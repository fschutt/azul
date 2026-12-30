//! Which ports of a server stay open after a lock down: the lines that a person ticks.
//!
//! The server says what listens ([`azlin_root::Around`]). Ports for websites and mail are ticked from the start, and everything else closes unless the
//! person ticks it, for example a database that nobody meant to be public. On a server that was locked down before, the ticks are what is open now.

use std::collections::{BTreeMap, BTreeSet};

use azlin_root::{Around, Firewall, OtherFirewall, Port, Protocol, Seen};

use crate::stalwart_plan::MAIL_PORTS;

/// How much of the name of a program is shown.
const NAME_MAX: usize = 40;

/// What a port is usually for. The number says it. The name that a program gives itself is shown, and nothing is decided by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Usual {
    Web,
    Mail,
    Other,
}

impl Usual {
    #[must_use]
    pub fn of(port: Port) -> Usual {
        match (port.protocol, port.number) {
            (Protocol::Tcp, 80 | 443) | (Protocol::Udp, 443) => Usual::Web,
            (Protocol::Tcp, 25 | 465 | 587 | 993) => Usual::Mail,
            (Protocol::Tcp | Protocol::Udp, _) => Usual::Other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stays {
    Open,
    Shut,
}

impl Stays {
    /// The other one, for a press on the line.
    #[must_use]
    pub fn turned(self) -> Stays {
        match self {
            Stays::Open => Stays::Shut,
            Stays::Shut => Stays::Open,
        }
    }
}

/// One line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub port: Port,
    /// What listens there. Empty when nothing does, or when the server could not say.
    pub program: String,
    pub usual: Usual,
    pub stays: Stays,
}

/// The lines for a server whose SSH answers on the port `ssh`, which stays open whatever is ticked. `NotKnown`: the server could not say what listens,
/// so nobody can say what would close.
#[must_use]
pub fn rows(around: &Around, ssh: u16) -> Seen<Vec<Row>> {
    let Seen::Known(listens) = &around.listens else { return Seen::NotKnown };
    let open_now = match &around.firewall {
        Firewall::On { open } | Firewall::Off { open } | Firewall::Differs { open } => Some(open),
        Firewall::None | Firewall::NotKnown => None,
    };
    // one program often listens twice, for the old and for the new kind of address
    let mut named: BTreeMap<Port, String> = BTreeMap::new();
    for listener in listens {
        let name = named.entry(listener.port).or_default();
        if let (true, Seen::Known(program)) = (name.is_empty(), &listener.program) {
            *name = program.chars().filter(|c| !c.is_control()).take(NAME_MAX).collect();
        }
    }
    for port in open_now.into_iter().flatten() {
        named.entry(*port).or_default();
    }
    named.remove(&Port { protocol: Protocol::Tcp, number: ssh });
    let stays = |port: Port| match (open_now, Usual::of(port)) {
        (Some(open), _) if open.contains(&port) => Stays::Open,
        (Some(_), _) | (None, Usual::Other) => Stays::Shut,
        (None, Usual::Web | Usual::Mail) => Stays::Open,
    };
    Seen::Known(named.into_iter().map(|(port, program)| Row { port, program, usual: Usual::of(port), stays: stays(port) }).collect())
}

/// The ports that were ticked.
#[must_use]
pub fn ticked(rows: &[Row]) -> BTreeSet<Port> {
    rows.iter().filter(|row| row.stays == Stays::Open).map(|row| row.port).collect()
}

/// Ticks ports that opened after the lines were made. Without that, a lock down with the old ticks would shut them again.
pub fn note_open(rows: &mut Vec<Row>, open: &BTreeSet<Port>) {
    for &port in open {
        match rows.iter_mut().find(|row| row.port == port) {
            Some(row) => row.stays = Stays::Open,
            None => rows.push(Row { port, program: String::new(), usual: Usual::of(port), stays: Stays::Open }),
        }
    }
    rows.sort_by_key(|row| row.port);
}

/// The ports of a mail server.
#[must_use]
pub fn mail() -> BTreeSet<Port> {
    MAIL_PORTS.iter().map(|&(number, _)| Port { protocol: Protocol::Tcp, number }).collect()
}

/// The name of another firewall, as its own command calls it.
#[must_use]
pub fn firewall_name(other: OtherFirewall) -> &'static str {
    match other {
        OtherFirewall::Ufw => "ufw",
        OtherFirewall::Firewalld => "firewalld",
    }
}

/// The ports as the person reads them: `80, 443, 53/udp`.
#[must_use]
pub fn text(ports: &BTreeSet<Port>) -> String {
    let one = |port: &Port| match port.protocol {
        Protocol::Tcp => port.number.to_string(),
        Protocol::Udp => format!("{}/udp", port.number),
    };
    ports.iter().map(one).collect::<Vec<String>>().join(", ")
}

#[cfg(test)]
#[path = "ports_test.rs"]
mod ports_test;

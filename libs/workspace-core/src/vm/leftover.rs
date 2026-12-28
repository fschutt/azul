//! Finds DNS names that still point to a deleted server.
//!
//! Example: `mail.example.org` points to 192.0.2.7, and the server with that address is deleted. The provider rents 192.0.2.7 to its next
//! customer, who then receives everything that is sent to `mail.example.org`. So the app remembers the names when a server is deleted and asks
//! DNS for them every few hours. A name leaves the list when its record is gone or points to another address.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::{
    admin_model::{Server, Workspace},
    dns::{DnsLookup, Kind},
    words::Words,
};

/// The most names that are remembered. When there are more, the oldest ones are dropped.
const MOST: usize = 200;

/// One DNS name that pointed to a server which was deleted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Leftover {
    /// For example `mail.example.org`.
    pub name: String,
    /// The domain of the workspace that the name belongs to, for example `example.org`. `None` when the domain is managed somewhere else.
    pub zone: Option<String>,
    /// The address of the deleted server.
    pub address: IpAddr,
    /// What DNS answered last.
    pub seen: Seen,
}

/// What is known about a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Seen {
    /// DNS has yet to be asked.
    NotYet,
    /// The name still points to the address.
    StillThere,
}

/// The result of one DNS lookup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Points {
    /// The name points to the address of the deleted server.
    ToIt,
    /// The name points to another address, or its record is gone.
    Elsewhere,
    /// DNS gave no answer, so the name stays on the list.
    NoAnswer,
}

impl Leftover {
    /// Asks DNS whether the name still points to the address of the deleted server.
    pub fn look(&self, dns: &dyn DnsLookup) -> Points {
        let kind = if self.address.is_ipv4() { Kind::A } else { Kind::Aaaa };
        match dns.lookup(&self.name, kind) {
            Ok(found) if found.iter().any(|value| value.trim().parse() == Ok(self.address)) => Points::ToIt,
            Ok(_) => Points::Elsewhere,
            Err(_) => Points::NoAnswer,
        }
    }

    /// The warning for the window: which name still points to which address.
    #[must_use]
    pub fn words(&self) -> Words {
        Words::new("azworkspace-vm-leftover").arg("name", &self.name).arg("address", self.address)
    }
}

/// The IP addresses that the workspace has for a server.
fn addresses_of(server: &Server) -> Vec<IpAddr> {
    [Some(server.host.as_str()), server.ipv4.as_deref()].into_iter().flatten().filter_map(|text| text.trim_matches(['[', ']']).parse().ok()).collect()
}

impl Workspace {
    /// Remembers the DNS names of the server `id`. Called just before the server is removed from the workspace.
    pub(crate) fn remember_names_of(&mut self, id: &str) {
        let Some(server) = self.server(id) else { return };
        let addresses = addresses_of(server);
        for name in self.on_server(id).names() {
            let zone = self.domains.iter().map(|domain| &domain.name).filter(|zone| name == **zone || name.strip_suffix(zone.as_str()).is_some_and(|rest| rest.ends_with('.'))).max_by_key(|zone| zone.len()).cloned();
            for address in &addresses {
                if !self.leftovers.iter().any(|left| left.name == name && left.address == *address) {
                    self.leftovers.push(Leftover { name: name.clone(), zone: zone.clone(), address: *address, seen: Seen::NotYet });
                }
            }
        }
        let over = self.leftovers.len().saturating_sub(MOST);
        self.leftovers.drain(..over);
    }

    /// Takes over the answers of DNS. A name is dropped when it points somewhere else, and also when its address belongs to a server of this
    /// workspace again, for example because the provider gave the same address to a new one.
    pub fn note_leftovers(&mut self, looked: &[(Leftover, Points)]) {
        let ours: Vec<IpAddr> = self.servers.iter().flat_map(addresses_of).collect();
        self.leftovers.retain_mut(|left| {
            let found = looked.iter().find(|(asked, _)| asked.name == left.name && asked.address == left.address).map(|(_, points)| *points);
            match found {
                Some(Points::Elsewhere) => return false,
                Some(Points::ToIt) => left.seen = Seen::StillThere,
                Some(Points::NoAnswer) | None => {}
            }
            !ours.contains(&left.address)
        });
    }
}

#[cfg(test)]
#[path = "leftover_test.rs"]
mod leftover_test;

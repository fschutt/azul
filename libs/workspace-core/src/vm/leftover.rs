//! The DNS names of a server that left the list. Its address goes back to the provider, who gives it to somebody else: a name that still
//! points there is his from then on. So the names are written down when the server goes, DNS is asked again and again, and a name leaves the
//! list as soon as it points somewhere else or nowhere.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::{
    admin_model::{Server, Workspace},
    dns::{DnsLookup, Kind},
    words::Words,
};

/// The most names that are remembered: the oldest go first.
const MOST: usize = 200;

/// One name that pointed to a server which is gone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Leftover {
    /// `mail.example.org`.
    pub name: String,
    /// The domain of the workspace the name is in; `None`: it is in none.
    pub zone: Option<String>,
    /// The address of the server that is gone.
    pub address: IpAddr,
    /// What the last look found.
    pub seen: Seen,
}

/// What a look at a name found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Seen {
    /// Nobody looked yet.
    NotYet,
    /// The name still points to the address.
    StillThere,
}

/// What one look came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Points {
    ToIt,
    Elsewhere,
    /// DNS did not answer.
    NoAnswer,
}

impl Leftover {
    /// Whether the name still points to the address of the server that is gone.
    pub fn look(&self, dns: &dyn DnsLookup) -> Points {
        let kind = if self.address.is_ipv4() { Kind::A } else { Kind::Aaaa };
        match dns.lookup(&self.name, kind) {
            Ok(found) if found.iter().any(|value| value.trim().parse() == Ok(self.address)) => Points::ToIt,
            Ok(_) => Points::Elsewhere,
            Err(_) => Points::NoAnswer,
        }
    }

    /// The line that says it.
    #[must_use]
    pub fn words(&self) -> Words {
        Words::new("azworkspace-vm-leftover").arg("name", &self.name).arg("address", self.address)
    }
}

/// The addresses the list knows of a server.
fn addresses_of(server: &Server) -> Vec<IpAddr> {
    [Some(server.host.as_str()), server.ipv4.as_deref()].into_iter().flatten().filter_map(|text| text.trim_matches(['[', ']']).parse().ok()).collect()
}

impl Workspace {
    /// Writes down the names of the server `id`, which is about to leave the list.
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

    /// Notes what a look found: a name that points somewhere else is settled, and one whose address belongs to a server of the list again.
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

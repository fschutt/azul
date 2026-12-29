//! An endpoint id and an address that leads to it, checked against each other.
//!
//! The messages of a direct call bring both as two texts: "I am Carl, this is my address", "Carl has this id and that address".
//! Whoever sends them can write what they like, for example Carl's id with Dora's address. Then "Call" next to Carl's name dials
//! Dora, and Dora's computer hears from everybody who wanted Carl. So the rest of the program gets no such pair of texts. It gets a
//! [`Reachable`], and that is made in one place only: the id in it is the one that the address names.

use azul::iroh::IrohEndpoint;

/// An endpoint id and an address that leads to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reachable {
    id: String,
    address: String,
}

/// Whether an address that somebody says belongs to an endpoint id does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Claim {
    /// It names this id.
    Fits(Reachable),
    /// It names another endpoint.
    NamesAnother,
    /// It is no address.
    NamesNobody,
}

impl Reachable {
    /// The endpoint that `address` (a ticket or a bare endpoint id) names; `None` when it is no address. `reader` only reads the
    /// text, it dials nobody.
    #[must_use]
    pub fn in_address(reader: &IrohEndpoint, address: &str) -> Option<Self> {
        let address = address.trim();
        let id = reader.id_in_ticket(address).as_str().to_string();
        (!id.is_empty()).then(|| Self { id, address: address.to_string() })
    }

    /// Whether `address` leads to the endpoint `id`, as somebody says.
    #[must_use]
    pub fn claimed(reader: &IrohEndpoint, id: &str, address: &str) -> Claim {
        match Self::in_address(reader, address) {
            Some(named) if named.is(id) => Claim::Fits(named),
            Some(_) => Claim::NamesAnother,
            None => Claim::NamesNobody,
        }
    }

    /// The endpoint id: 64 hex digits in lower case.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The address: a ticket, or the bare id.
    #[must_use]
    pub fn address(&self) -> &str {
        &self.address
    }

    /// Whether `id` is this endpoint's, also in capital letters or with a space around it.
    #[must_use]
    pub fn is(&self, id: &str) -> bool {
        self.id.eq_ignore_ascii_case(id.trim())
    }
}

impl Claim {
    /// The address that was claimed when it fits, else `known`, one that was checked before.
    #[must_use]
    pub fn or(self, known: Reachable) -> Reachable {
        match self {
            Claim::Fits(who) => who,
            Claim::NamesAnother | Claim::NamesNobody => known,
        }
    }
}

#[cfg(test)]
#[path = "reachable_test.rs"]
pub(crate) mod reachable_test;

//! The list of "Get a server": one line for each vendor of [`super::vendors`], with its two lights
//! for the role of the server, in the order the person chose ([`Sort`]). The app prefers no vendor:
//! the order is on the page, and the same input always gives the same list.
//!
//! The list is data and no call is made here. The lights come from [`super::lights`], the facts
//! about the network from [`super::unblock`].

use super::{
    lights::{lights, Lights, Probe, Role},
    unblock::Unblock,
    vendors::{Vendor, VENDORS},
};

/// What the list is sorted by. Equal lines go by name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    /// The lowest price without tax first.
    #[default]
    Price,
    Name,
    /// The better outbound light first, then the better inbound one: what fits the role best.
    Network,
}

/// Every order, as the page shows them.
pub const SORTS: [Sort; 3] = [Sort::Price, Sort::Name, Sort::Network];

impl Sort {
    /// The words key of its name.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Sort::Price => "azworkspace-vendor-sort-price",
            Sort::Name => "azworkspace-vendor-sort-name",
            Sort::Network => "azworkspace-vendor-sort-network",
        }
    }
}

/// One line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub vendor: &'static Vendor,
    /// What is known of its network, and the lights that follow from it.
    pub network: &'static Unblock,
    pub lights: Lights,
}

/// The list for `role`. `probe_of` gives what was measured on a server at the vendor with this id.
#[must_use]
pub fn lines(role: Role, sort: Sort, probe_of: &dyn Fn(&str) -> Probe) -> Vec<Line> {
    let mut all: Vec<Line> = VENDORS
        .iter()
        .filter_map(|vendor| vendor.network().map(|network| Line { vendor, network, lights: lights(network, role, &probe_of(vendor.id)) }))
        .collect();
    all.sort_by(|a, b| {
        let first = match sort {
            Sort::Price => a.vendor.plan.net_euro_cents().cmp(&b.vendor.plan.net_euro_cents()),
            Sort::Name => std::cmp::Ordering::Equal,
            Sort::Network => {
                let of = |line: &Line| (line.lights.outbound.light.severity(), line.lights.inbound.light.severity());
                of(a).cmp(&of(b))
            }
        };
        first.then_with(|| a.vendor.name.to_lowercase().cmp(&b.vendor.name.to_lowercase()))
    });
    all
}

#[cfg(test)]
#[path = "list_test.rs"]
mod list_test;

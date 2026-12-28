//! The list of "Add server": one line for each vendor of [`super::vendors`], with its two lights
//! for the role of the server, in the order the person chose ([`Sort`]). The app prefers no vendor:
//! the order is on the page, and the same input always gives the same list. While nobody chose, a
//! list for a mail server starts with the vendors that let mail out first ([`Sort::usual`]), and
//! every line says when that is ([`MailOut`]), before a person pays there.
//!
//! The list is data and no call is made here. The lights come from [`super::lights`], the facts
//! about the network from [`super::unblock`].

use super::{
    lights::{lights, Light, Lights, Probe, Role},
    unblock::{Unblock, UnblockWay},
    vendors::{FirstWay, Vendor, VENDORS},
};

/// What the list is sorted by. Equal lines go by name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    /// The lowest price without tax first.
    #[default]
    Price,
    Name,
    /// What fits the role best: for a mail server who lets mail out first, for the others the better outbound light; then the better
    /// inbound light.
    Network,
}

/// Every order, as the page shows them.
pub const SORTS: [Sort; 3] = [Sort::Price, Sort::Name, Sort::Network];

impl Sort {
    /// The words key of its name, in a list for `role`.
    #[must_use]
    pub const fn key(self, role: Role) -> &'static str {
        match (self, role) {
            (Sort::Price, _) => "azworkspace-vendor-sort-price",
            (Sort::Name, _) => "azworkspace-vendor-sort-name",
            (Sort::Network, Role::Mail) => "azworkspace-vendor-sort-mail",
            (Sort::Network, Role::Pages | Role::Runner) => "azworkspace-vendor-sort-network",
        }
    }

    /// The order of a list for `role` that nobody sorted yet.
    #[must_use]
    pub const fn usual(role: Role) -> Sort {
        match role {
            Role::Mail => Sort::Network,
            Role::Pages | Role::Runner => Sort::Price,
        }
    }
}

/// When a new server at a vendor sends mail to the servers of others, the soonest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MailOut {
    /// From the first minute.
    AtOnce,
    /// The person takes a block out of the vendor's panel.
    BySwitch,
    /// The support opens it when asked.
    OnRequest,
    /// The first month and its invoice come first, then a request.
    AfterMonth,
    /// No page says it.
    NotKnown,
    /// Not at all.
    Never,
}

impl MailOut {
    /// What the light of the port and the way to open it say together.
    #[must_use]
    pub const fn of(light: Light, way: UnblockWay) -> MailOut {
        match (light, way) {
            (Light::Open, _) => MailOut::AtOnce,
            (Light::Closed, _) | (Light::ClosedAtFirst, UnblockWay::NotAtAll) => MailOut::Never,
            (Light::ClosedAtFirst, UnblockWay::PanelRule { .. } | UnblockWay::CheckboxAfterIdentity) => MailOut::BySwitch,
            (Light::ClosedAtFirst, UnblockWay::Ticket | UnblockWay::Phone) => MailOut::OnRequest,
            (Light::ClosedAtFirst, UnblockWay::WaitThenRequest) => MailOut::AfterMonth,
            (Light::NotKnown, _) | (Light::ClosedAtFirst, UnblockWay::NotNeeded | UnblockWay::Unknown) => MailOut::NotKnown,
        }
    }

    /// The words key of the sentence.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            MailOut::AtOnce => "azworkspace-vendor-mail-at-once",
            MailOut::BySwitch => "azworkspace-vendor-mail-by-switch",
            MailOut::OnRequest => "azworkspace-vendor-mail-on-request",
            MailOut::AfterMonth => "azworkspace-vendor-mail-after-month",
            MailOut::NotKnown => "azworkspace-vendor-mail-not-known",
            MailOut::Never => "azworkspace-vendor-mail-never",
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

impl Line {
    /// When a new server there sends mail.
    #[must_use]
    pub const fn mail_out(&self) -> MailOut {
        MailOut::of(self.lights.outbound.light, self.network.way.value)
    }

    /// The line of one vendor. `probe` is what was measured on a server there.
    #[must_use]
    pub fn of(vendor: &'static Vendor, role: Role, probe: &Probe) -> Option<Line> {
        vendor.network().map(|network| Line { vendor, network, lights: lights(network, role, probe) })
    }
}

/// Whether a server of the vendor can do `role`: websites and mail need Linux.
fn runs(vendor: &Vendor, role: Role) -> bool {
    match (vendor.first, role) {
        (FirstWay::Windows, Role::Mail | Role::Pages) => false,
        (FirstWay::Windows, Role::Runner) | (FirstWay::Key { .. } | FirstWay::Password { .. } | FirstWay::NotSaid, _) => true,
    }
}

/// The list for `role`. `probe_of` gives what was measured on a server at the vendor with this id.
#[must_use]
pub fn lines(role: Role, sort: Sort, probe_of: &dyn Fn(&str) -> Probe) -> Vec<Line> {
    let mut all: Vec<Line> = VENDORS.iter().filter(|vendor| runs(vendor, role)).filter_map(|vendor| Line::of(vendor, role, &probe_of(vendor.id))).collect();
    all.sort_by(|a, b| {
        let first = match sort {
            Sort::Price => a.vendor.plan.net_euro_cents().cmp(&b.vendor.plan.net_euro_cents()),
            Sort::Name => std::cmp::Ordering::Equal,
            Sort::Network => {
                let inbound = |line: &Line| line.lights.inbound.light.severity();
                let outbound = match role {
                    Role::Mail => a.mail_out().cmp(&b.mail_out()),
                    Role::Pages | Role::Runner => a.lights.outbound.light.severity().cmp(&b.lights.outbound.light.severity()),
                };
                outbound.then_with(|| inbound(a).cmp(&inbound(b)))
            }
        };
        first.then_with(|| a.vendor.name.to_lowercase().cmp(&b.vendor.name.to_lowercase()))
    });
    all
}

#[cfg(test)]
#[path = "list_test.rs"]
mod list_test;

//! The guided path: a provider with no programming interface to order through (BuyVM). The app
//! opens the right order page in the user's own browser, tells the user how to put the key into
//! the new server, and takes the address of the server back ([`parse_server_address`]); from there
//! the install is the same as for a server the app ordered itself.
//!
//! The plans and the page addresses are read from the public order pages of
//! `my.frantech.ca` on 2026-12-09 (see `docs/buyvm-stock.md` of the testbeds). The numbers of the
//! plans change: the stock watcher ([`super::stock`]) reads the live ones, and these are the
//! fallback for the link.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use crate::{
    limits::Limits,
    registrar::Money,
    words::{Outcome, Words},
};

/// The shop BuyVM sells in.
pub static BUYVM_SHOP: &str = "https://my.frantech.ca";
/// The only host the app opens for BuyVM or reads the stock of.
pub static BUYVM_HOST: &str = "my.frantech.ca";

/// A place BuyVM sells servers in: one group of the shop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuidedRegion {
    /// Our short name.
    pub id: &'static str,
    pub city: &'static str,
    /// Two capital letters.
    pub country: &'static str,
    /// The number of the group of plans in the shop (`cart.php?gid=`).
    pub gid: u32,
}

/// The places BuyVM sells KVM servers in today (the shop, 2026-12-09). The marketing site still
/// names others (Luxembourg, Piscataway): the shop is what can be ordered.
pub static BUYVM_REGIONS: [GuidedRegion; 4] = [
    GuidedRegion { id: "las-vegas", city: "Las Vegas", country: "US", gid: 37 },
    GuidedRegion { id: "new-york", city: "New York", country: "US", gid: 38 },
    GuidedRegion { id: "miami", city: "Miami", country: "US", gid: 48 },
    GuidedRegion { id: "switzerland", city: "Switzerland", country: "CH", gid: 39 },
];

/// One plan of the shop, as the page showed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuidedPlan {
    /// The place: an `id` of [`BUYVM_REGIONS`].
    pub region: &'static str,
    pub memory_mb: u32,
    pub disk_gb: u32,
    /// US dollars per month, as the page showed it.
    pub price_usd: &'static str,
    /// The number of the plan in the shop (`cart.php?a=add&pid=`).
    pub pid: u32,
}

/// The plans up to 4 GB: the ones a small mail server fits in. The 512 MB plan is too small for
/// the mail server and is not listed. Prices and numbers read from the shop on 2026-12-09.
pub static BUYVM_PLANS: [GuidedPlan; 12] = [
    GuidedPlan { region: "las-vegas", memory_mb: 1024, disk_gb: 20, price_usd: "5.00", pid: 1411 },
    GuidedPlan { region: "las-vegas", memory_mb: 2048, disk_gb: 40, price_usd: "10.00", pid: 1402 },
    GuidedPlan { region: "las-vegas", memory_mb: 4096, disk_gb: 80, price_usd: "20.00", pid: 1403 },
    GuidedPlan { region: "new-york", memory_mb: 1024, disk_gb: 20, price_usd: "5.00", pid: 1413 },
    GuidedPlan { region: "new-york", memory_mb: 2048, disk_gb: 40, price_usd: "10.00", pid: 1414 },
    GuidedPlan { region: "new-york", memory_mb: 4096, disk_gb: 80, price_usd: "20.00", pid: 1415 },
    GuidedPlan { region: "miami", memory_mb: 1024, disk_gb: 20, price_usd: "5.00", pid: 1501 },
    GuidedPlan { region: "miami", memory_mb: 2048, disk_gb: 40, price_usd: "10.00", pid: 1502 },
    GuidedPlan { region: "miami", memory_mb: 4096, disk_gb: 80, price_usd: "20.00", pid: 1503 },
    GuidedPlan { region: "switzerland", memory_mb: 1024, disk_gb: 20, price_usd: "5.00", pid: 1423 },
    GuidedPlan { region: "switzerland", memory_mb: 2048, disk_gb: 40, price_usd: "10.00", pid: 1424 },
    GuidedPlan { region: "switzerland", memory_mb: 4096, disk_gb: 80, price_usd: "20.00", pid: 1425 },
];

/// The region with this id.
#[must_use]
pub fn region(id: &str) -> Option<&'static GuidedRegion> {
    BUYVM_REGIONS.iter().find(|r| r.id == id)
}

/// The page of a group of plans: every plan of one place, with its stock.
#[must_use]
pub fn group_url(gid: u32) -> String {
    format!("{BUYVM_SHOP}/cart.php?gid={gid}")
}

/// The link that puts one plan into the cart.
#[must_use]
pub fn order_url(pid: u32) -> String {
    format!("{BUYVM_SHOP}/cart.php?a=add&pid={pid}")
}

/// The plan the link of the guided path opens: the smallest of at least `min_memory_mb` in the
/// region.
#[must_use]
pub fn plan_for(region_id: &str, min_memory_mb: u32) -> Option<&'static GuidedPlan> {
    BUYVM_PLANS.iter().filter(|p| p.region == region_id && p.memory_mb >= min_memory_mb).min_by_key(|p| p.memory_mb)
}

/// The price of a plan as an amount.
#[must_use]
pub fn plan_price(plan: &GuidedPlan) -> Money {
    Money::parse(plan.price_usd).unwrap_or(Money::from_units(0))
}

/// Why an address cannot be a server on the internet, as a word for the message.
pub(super) fn private_kind_v4(address: Ipv4Addr) -> Option<&'static str> {
    let [a, b, _, _] = address.octets();
    if address.is_unspecified() {
        Some("unspecified")
    } else if address.is_loopback() {
        Some("loopback")
    } else if address.is_private() {
        Some("private")
    } else if address.is_link_local() {
        Some("link-local")
    } else if address.is_multicast() || address.is_broadcast() {
        Some("multicast")
    } else if a == 100 && (64..=127).contains(&b) {
        Some("shared")
    } else if a >= 240 {
        Some("reserved")
    } else {
        None
    }
}

fn private_kind_v6(address: Ipv6Addr) -> Option<&'static str> {
    let first = address.segments()[0];
    if address.is_unspecified() {
        Some("unspecified")
    } else if address.is_loopback() {
        Some("loopback")
    } else if address.is_multicast() {
        Some("multicast")
    } else if first & 0xffc0 == 0xfe80 {
        Some("link-local")
    } else if first & 0xfe00 == 0xfc00 {
        Some("private")
    } else {
        None
    }
}

/// The address a user pasted as the one of the new server. Spaces around it are ignored. An
/// address that cannot be a server on the internet (private, loopback, link-local, shared,
/// multicast) is refused with its kind, so that a pasted `192.168.1.5` is told to the user
/// instead of being tried.
///
/// # Errors
///
/// `azworkspace-vm-ip-too-long`, `azworkspace-vm-ip-not-address` (a name, a port, text) or
/// `azworkspace-vm-ip-private` with the kind.
pub fn parse_server_address(text: &str, limits: &Limits) -> Outcome<IpAddr> {
    let text = text.trim();
    if text.chars().count() > limits.host_chars {
        return Err(Words::new("azworkspace-vm-ip-too-long").arg("max", limits.host_chars));
    }
    let shown: String = text.chars().filter(|c| !c.is_control()).take(64).collect();
    let Ok(address) = text.parse::<IpAddr>() else {
        return Err(Words::new("azworkspace-vm-ip-not-address").arg("text", shown));
    };
    let kind = match address {
        IpAddr::V4(v4) => private_kind_v4(v4),
        IpAddr::V6(v6) => private_kind_v6(v6),
    };
    match kind {
        Some(kind) => Err(Words::new("azworkspace-vm-ip-private").arg("address", address).arg("kind", kind)),
        None => Ok(address),
    }
}

#[cfg(test)]
#[path = "guided_test.rs"]
mod guided_test;

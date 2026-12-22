//! The words of ordering a server: the providers, the places and sizes they sell, what a
//! server costs, and what a running server looks like. No call is made here.

use std::net::{Ipv4Addr, Ipv6Addr};

use serde::{Deserialize, Serialize};

use crate::registrar::Money;

/// A company that sells servers. The first four have a programming interface the app can order
/// through; the others only have the guided path (a page to open, an address to paste back).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderId {
    Hetzner,
    Vultr,
    DigitalOcean,
    Linode,
    BuyVm,
}

/// The providers the app orders from by itself, in the order the picker prefers them.
pub static API_PROVIDERS: [ProviderId; 4] = [ProviderId::Hetzner, ProviderId::Vultr, ProviderId::DigitalOcean, ProviderId::Linode];

/// The providers that only have the guided path.
pub static GUIDED_PROVIDERS: [ProviderId; 1] = [ProviderId::BuyVm];

impl ProviderId {
    /// The short name in files and keys: `hetzner`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            ProviderId::Hetzner => "hetzner",
            ProviderId::Vultr => "vultr",
            ProviderId::DigitalOcean => "digitalocean",
            ProviderId::Linode => "linode",
            ProviderId::BuyVm => "buyvm",
        }
    }

    /// The name the user knows it by.
    #[must_use]
    pub const fn display(self) -> &'static str {
        match self {
            ProviderId::Hetzner => "Hetzner Cloud",
            ProviderId::Vultr => "Vultr",
            ProviderId::DigitalOcean => "DigitalOcean",
            ProviderId::Linode => "Linode (Akamai)",
            ProviderId::BuyVm => "BuyVM",
        }
    }

    /// The page of the provider that lists the servers of an account: there a server is cancelled, and it costs money until then.
    #[must_use]
    pub const fn console(self) -> &'static str {
        match self {
            ProviderId::Hetzner => "https://console.hetzner.com/",
            ProviderId::Vultr => "https://my.vultr.com/",
            ProviderId::DigitalOcean => "https://cloud.digitalocean.com/droplets",
            ProviderId::Linode => "https://cloud.linode.com/linodes",
            ProviderId::BuyVm => "https://my.frantech.ca/",
        }
    }

    /// The provider whose short name is `text`.
    #[must_use]
    pub fn parse(text: &str) -> Option<ProviderId> {
        API_PROVIDERS.iter().chain(GUIDED_PROVIDERS.iter()).copied().find(|id| id.as_str() == text.trim())
    }

    /// Whether the app can order a server there by itself.
    #[must_use]
    pub fn has_api(self) -> bool {
        API_PROVIDERS.contains(&self)
    }
}

/// The system the server starts with. The app installs the mail server on top of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageWish {
    Debian12,
    Ubuntu2404,
}

impl ImageWish {
    /// The name shown to the user.
    #[must_use]
    pub const fn display(self) -> &'static str {
        match self {
            ImageWish::Debian12 => "Debian 12",
            ImageWish::Ubuntu2404 => "Ubuntu 24.04",
        }
    }
}

/// Where a server stands: a city and a country (two capital letters).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Region {
    /// The provider's own id (`fsn1`, `fra`).
    pub id: String,
    pub city: String,
    pub country: String,
}

impl Region {
    /// The place as one line: `Falkenstein (DE)`, or the city alone when the provider's list
    /// does not say the country.
    #[must_use]
    pub fn place(&self) -> String {
        if self.country.is_empty() {
            self.city.clone()
        } else {
            format!("{} ({})", self.city, self.country)
        }
    }
}

/// The smallest memory a small mail server runs in, in MB.
pub const FIT_MIN_MB: u32 = 1024;
/// The largest memory the picker offers, in MB: a bigger machine is not a small mail server.
pub const FIT_MAX_MB: u32 = 4096;
/// The smallest disk the picker offers, in GB.
pub const FIT_MIN_DISK_GB: u32 = 20;
/// The most offers one provider's list is cut to.
pub const MAX_OFFERS: usize = 300;

impl SizeInfo {
    /// Whether this size fits a small mail server: 1 to 4 GB of memory, at least 20 GB of disk and
    /// one processor.
    #[must_use]
    pub fn fits_mail(&self) -> bool {
        (FIT_MIN_MB..=FIT_MAX_MB).contains(&self.memory_mb) && self.disk_gb >= FIT_MIN_DISK_GB && self.cpus >= 1
    }
}

/// The processor family of a size. The mail server runs on both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Arch {
    X86,
    Arm,
    Unknown,
}

/// One size a provider sells.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizeInfo {
    /// The provider's own id (`cx22`, `vc2-1c-1gb`).
    pub id: String,
    pub cpus: u32,
    pub memory_mb: u32,
    pub disk_gb: u32,
    pub arch: Arch,
}

/// Whether the price shown has the tax in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tax {
    /// The provider says the price has no tax: it is added.
    Excluded,
    /// The tax is in the price.
    Included,
    /// The documentation does not say.
    Unknown,
}

/// What a server costs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Price {
    /// Per month, the most one month costs.
    pub monthly: Money,
    /// Three capital letters.
    pub currency: String,
    /// Per hour, when the provider bills by the hour.
    pub hourly: Option<Money>,
    pub tax: Tax,
}

/// Whether a size can be had at a place right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stock {
    InStock,
    OutOfStock,
    /// The provider's list does not say.
    Unknown,
}

/// One size at one place: what the picker shows and the order is made from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub provider: ProviderId,
    pub region: Region,
    pub size: SizeInfo,
    pub price: Price,
    pub stock: Stock,
    /// An IPv4 address comes with the server at no extra price.
    pub ipv4_included: bool,
}

impl Offer {
    /// What identifies the offer: the same provider, place and size.
    #[must_use]
    pub fn key(&self) -> OfferKey {
        OfferKey { provider: self.provider, region: self.region.id.clone(), size: self.size.id.clone() }
    }
}

/// The identity of an offer.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OfferKey {
    pub provider: ProviderId,
    pub region: String,
    pub size: String,
}

/// The request to make one server. The name and the label are the app's: they make the server
/// findable after a lost answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateRequest {
    /// The server's name at the provider: `azlin-` and six hexadecimal digits.
    pub name: String,
    pub region: String,
    pub size: String,
    pub image: ImageWish,
    /// The public key, one line (`ssh-ed25519 AAAA... comment`). Never a password.
    pub ssh_public_key: String,
    /// The cloud-config of the order ([`super::cloud_init`]): the host key the first connection
    /// has to show. A secret. `None` for a provider that takes no user data.
    pub user_data: Option<crate::stalwart_plan::Secret>,
}

/// Where a server is in its life, as the provider says it, in the words the app needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerState {
    /// Being made: the provider's `initializing`, `new`, `pending`, `provisioning`, `booting`.
    Creating,
    /// Up.
    Running,
    /// Switched off by the user or the provider.
    Stopped,
    /// The provider says it went wrong: its word, cut.
    Broken(String),
    /// Being deleted.
    Deleting,
}

/// A server as a poll sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerView {
    /// The provider's id, as text.
    pub id: String,
    pub name: String,
    pub state: ServerState,
    pub ipv4: Option<Ipv4Addr>,
    pub ipv6: Option<Ipv6Addr>,
}

impl ServerView {
    /// Up and has an IPv4 address: the point where the install can begin to connect.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.state == ServerState::Running && self.ipv4.is_some()
    }
}

/// What the token may do, as far as a harmless call shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenState {
    /// The token works and may write.
    Works,
    /// The token works and may only read: it cannot order.
    ReadOnly,
}

/// Where the app stands with the reverse name of the address.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RdnsState {
    /// Not tried yet.
    Open,
    /// Set to this name.
    Set(String),
    /// The provider needs the address record of the name first. Tried again later.
    NeedsForwardRecord,
    /// The user sets it in the provider's panel (or by a ticket): the check list says how.
    Manual,
    /// The provider refused: its word, cut.
    Refused(String),
}

/// What setting the reverse name came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rdns {
    Set,
    NeedsForwardRecord,
    /// No call for it: the panel or a ticket.
    NotByApi,
}

/// What deleting a server came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deleted {
    /// The provider took it.
    Done,
    /// The provider knows no such server: it is gone.
    AlreadyGone,
}

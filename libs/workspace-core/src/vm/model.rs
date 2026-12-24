//! The providers whose servers the app may delete, and what a delete came to. No call is made here.

use serde::{Deserialize, Serialize};

/// A provider an earlier version of the app ordered servers at. The list of the servers that were
/// ordered ([`super::ordered`]) names them, and so does the entry of a token in the keyring.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderId {
    Hetzner,
    Vultr,
    DigitalOcean,
    Linode,
    BuyVm,
}

/// All of them.
pub static PROVIDERS: [ProviderId; 5] = [ProviderId::Hetzner, ProviderId::Vultr, ProviderId::DigitalOcean, ProviderId::Linode, ProviderId::BuyVm];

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
        PROVIDERS.iter().copied().find(|id| id.as_str() == text.trim())
    }
}

/// What deleting a server came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deleted {
    /// The provider took it.
    Done,
    /// The provider knows no such server: it is gone.
    AlreadyGone,
}

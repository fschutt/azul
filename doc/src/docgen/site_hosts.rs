//! What of ours is online: `doc/site_hosts.toml`, the hosts that the pages of the site may link and the offers they make.
//!
//! The data of each app holds the address of its web version (`web` in api.json). A page shows the `Web` link only when that host is
//! in the list of the hosts that answer. `scripts/check_site_links.py` reads the same file and refuses a link to any other host
//! below our own domain, so the list is the one switch: the host of a web version goes in when it is online, and the link is there.

use indexmap::IndexMap;
use serde_derive::Deserialize;

use crate::api::AppCopy;

static HOSTS: &str = include_str!("../../site_hosts.toml");

/// The part of the file that the pages need. The rest is for the check of the links.
#[derive(Debug, Deserialize)]
struct File {
    own: Own,
    #[serde(default)]
    offers: Offers,
}

/// What the pages sell or offer as a service of ours. A page shows it when it is `true`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Offers {
    /// Runs of WASM CI on our machines: the prices and the estimator on `/ci`.
    pub cloud_ci: bool,
}

#[derive(Debug, Deserialize)]
struct Own {
    /// The hosts below our domains that answer.
    up: Vec<String>,
}

/// The hosts of ours that answer, and what the pages offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteHosts {
    up: Vec<String>,
    pub offers: Offers,
}

impl SiteHosts {
    /// The file of the checkout, or the copy in the binary.
    ///
    /// # Errors
    /// The file is not valid.
    pub fn embedded() -> Result<SiteHosts, String> {
        SiteHosts::parse(&crate::live_templates::data("site_hosts.toml", HOSTS))
    }

    /// Reads the list from the text of the file.
    ///
    /// # Errors
    /// The text is no TOML, or it has no list `up` below `[own]`.
    pub fn parse(text: &str) -> Result<SiteHosts, String> {
        toml::from_str::<File>(text).map(|file| SiteHosts { up: file.own.up, offers: file.offers }).map_err(|e| format!("doc/site_hosts.toml: {e}"))
    }

    /// True when the host of `address` (`https://mail.azlin.io`) is in the list.
    pub fn answers(&self, address: &str) -> bool {
        let host = address.split_once("://").map_or(address, |(_, rest)| rest);
        let host = host.split(['/', '?', '#', ':']).next().unwrap_or(host);
        self.up.iter().any(|up| up.eq_ignore_ascii_case(host))
    }

    /// The copy of the apps as the pages show it: without the address of a web version that does not answer.
    pub fn shown(&self, apps: &IndexMap<String, AppCopy>) -> IndexMap<String, AppCopy> {
        let mut out = apps.clone();
        for copy in out.values_mut() {
            copy.web = copy.web.take().filter(|web| self.answers(web));
        }
        out
    }
}

#[cfg(test)]
#[path = "site_hosts_test.rs"]
mod site_hosts_test;

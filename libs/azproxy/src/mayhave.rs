//! What another server of a network may have of the sites that are here. This is the one place that decides it: `crate::peers::shares` makes every
//! answer from a [`Peer`] or from a [`Shared`], and neither of them gives out the folder of this server or of a site.
//!
//! Example: this server is in the network `agency`, and it has the site `intranet.clinic.example` from the time when it was in `clinic`. A server of
//! `agency` asks which versions are live here, and for the file of that site. It hears the same as for a name that does not exist.
//!
//! * A site belongs to a network by a word that the owner signed: the text that puts it there ([`crate::netsite`]), or a release for that network
//!   ([`crate::released`]). A site that the owner gave to this server alone is told to no other one.
//! * Both texts say the id of the network, and it has to be the one of the list that this server holds now ([`ServerList::is_of`]). A server that was moved goes on
//!   showing the sites that it has, and nothing of them goes to the servers of its new network, nor comes from them: no file, no page, no secret, no certificate.
//!   Settings or deploy keys that name a server of the new network change nothing about that.
//! * A site with settings goes only to the servers that these settings name. Another server of its network hears that the site is closed, so that it
//!   does not show to everybody what is for some, and it gets no version, no key and no certificate.

use std::path::PathBuf;

use zeroize::Zeroizing;

use crate::{
    certshare,
    deploykey::{share as deploys, take},
    limits::Limits,
    netsite,
    records::ForServer,
    released,
    serverlist::{LinkId, ServerList},
    store::{rooms, Store, SIGNED_FILE},
    visitor::{access, access::Access, share as visitors},
};

/// What an answer holds. It is wiped after it was sent: it can be the key of a certificate.
pub type Bytes = Zeroizing<Vec<u8>>;

/// A server that asked: the signed list of the network names the key that it proved on its link.
pub struct Peer<'a> {
    proxy: &'a Store,
    /// The signed list of the network.
    list: &'a ServerList,
    /// The fingerprint of its key, which is its name inside azproxy.
    id: String,
    now: u64,
}

/// A site that the server `peer` may have.
pub struct Shared<'a> {
    peer: &'a Peer<'a>,
    host: &'a str,
    site: Store,
    /// The settings that say who may see the site. They name the server.
    access: Option<Box<Access>>,
}

/// What a server may have of one site.
pub enum MayHave<'a> {
    /// It is answered as for a name that does not exist.
    Nothing,
    /// That only some visitors may see the site, and no more.
    ThatItIsClosed,
    Site(Shared<'a>),
}

/// What the owner signed about a site and a network.
enum Word {
    /// The site is on the network. `closed`: only some visitors may see it.
    On { closed: bool },
    /// The owner said nothing that binds the two.
    Silent,
    /// The owner took the site away from the network.
    Away,
    /// There is a word, and it cannot be read now: it could be the one that takes the site away.
    NotRead,
}

/// Whether a site is one of the network whose list this server holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfNetwork {
    Yes,
    /// It is of another network, or of this server alone, or the owner took it away.
    No,
    /// The word of the owner is there and cannot be read. Nothing of the site is handed over then, and this server does not take the site for one that it runs alone either.
    NotRead,
}

/// The settings that say who may see a site, as another server has to go by them.
enum Settings {
    /// There are none: everybody may see the site.
    Open,
    NameTheServer(Box<Access>),
    /// They name other servers, or cannot be read, or are not here yet.
    NameOthers,
}

fn word(proxy: &Store, list: &ServerList, host: &str) -> Word {
    match netsite::held_in(proxy, list, host) {
        Ok(Some(text)) if text.gone => Word::Away,
        Ok(Some(text)) => Word::On { closed: text.closed },
        Ok(None) if released::held(proxy, host).is_some_and(|release| list.is_of(&release.network, &release.origin)) => Word::On { closed: false },
        // A release that is there and cannot be read may be one for this network.
        Ok(None) if released::held(proxy, host).is_none() && released::is_there(proxy, host) => Word::NotRead,
        Ok(None) => Word::Silent,
        Err(_) => Word::NotRead,
    }
}

/// Whether `host` is a site of the network whose list this server holds.
#[must_use]
pub fn of_network(proxy: &Store, list: &ServerList, host: &str) -> OfNetwork {
    match word(proxy, list, host) {
        Word::On { .. } => OfNetwork::Yes,
        Word::Silent | Word::Away => OfNetwork::No,
        Word::NotRead => OfNetwork::NotRead,
    }
}

/// Whether something of `host` may go to another server of the network or come from one, whatever it is.
#[must_use]
pub fn is_shared(proxy: &Store, list: &ServerList, host: &str) -> bool {
    match of_network(proxy, list, host) {
        OfNetwork::Yes => true,
        OfNetwork::No | OfNetwork::NotRead => false,
    }
}

fn settings(site: &Store, server: &ForServer, now: u64) -> Settings {
    match access::held(site, now) {
        Ok(Some(access)) if access.servers.contains(server) => Settings::NameTheServer(Box::new(access)),
        Ok(Some(_)) | Err(_) => Settings::NameOthers,
        // The site had settings once: it is closed until they are back.
        Ok(None) if access::is_marked(site) => Settings::NameOthers,
        Ok(None) => Settings::Open,
    }
}

impl<'a> Peer<'a> {
    /// The server that proved the key `link` on its link, when `list`, the one that this server holds now, names it. Nobody once this server went into another
    /// network: the program of before gives nothing more in the second until it ends.
    #[must_use]
    pub fn of(proxy: &'a Store, list: &'a ServerList, link: &LinkId, now: u64) -> Option<Peer<'a>> {
        if !matches!(rooms::counts(proxy), Ok(true)) {
            return None;
        }
        let id = list.members.iter().find(|member| member.link == *link)?.id.clone();
        Some(Peer { proxy, list, id, now })
    }

    /// What this server may have of `host`.
    #[must_use]
    pub fn may_have(&'a self, host: &'a str) -> MayHave<'a> {
        let Ok(site) = self.proxy.site(host) else { return MayHave::Nothing };
        let access = match (word(self.proxy, self.list, host), settings(&site, &ForServer::in_network(self.id.clone(), self.list.origin), self.now)) {
            (Word::Away | Word::Silent | Word::NotRead, _) => return MayHave::Nothing,
            // With `closed: true` and no settings: they are still to come, and only they say for whom the site is.
            (Word::On { .. }, Settings::NameOthers) | (Word::On { closed: true }, Settings::Open) => return MayHave::ThatItIsClosed,
            (Word::On { .. }, Settings::NameTheServer(access)) => Some(access),
            (Word::On { closed: false }, Settings::Open) => None,
        };
        MayHave::Site(Shared { peer: self, host, site, access })
    }

    /// `host`, when the server may have it.
    #[must_use]
    pub fn site(&'a self, host: &'a str) -> Option<Shared<'a>> {
        match self.may_have(host) {
            MayHave::Site(site) => Some(site),
            MayHave::Nothing | MayHave::ThatItIsClosed => None,
        }
    }

    /// What is live here, one line each: `HOST VERSION` for a site whose signed file is kept, `access HOST DIGEST` for its settings,
    /// `deploys HOST DIGEST` for its deploy keys, `cert HOST DIGEST END` for its certificate, `out HOST DIGEST` for each
    /// certificate whose key a server has that was taken out, and `closed HOST` alone for one of the network whose
    /// settings do not name the server that asks. A server that does not know a line reads no version in it and goes on. While a version of a
    /// deploy key is live, `HOST VERSION` is the last one of the owner: the other one is signed by the key, and what the owner let comes before it.
    #[must_use]
    pub fn live_text(&self) -> String {
        let hosts = self.proxy.site_names();
        // It names and hands out no certificate while the settings of this server cannot be read.
        let limits = limits_of(self.proxy);
        let (mut text, mut certificates) = (String::new(), String::new());
        for host in &hosts {
            let site = match self.may_have(host) {
                MayHave::Nothing => continue,
                MayHave::ThatItIsClosed => {
                    text.push_str(&format!("closed {host}\n"));
                    continue;
                }
                MayHave::Site(site) => site,
            };
            if site.access.is_some() {
                let Some(bytes) = site.settings() else {
                    // The sign-outs cannot be read now. Without the settings the site is told as a closed one.
                    text.push_str(&format!("closed {host}\n"));
                    continue;
                };
                text.push_str(&format!("access {host} {}\n", visitors::digest(&bytes)));
            }
            if let Some(bytes) = site.deploys() {
                text.push_str(&format!("deploys {host} {}\n", deploys::digest(&bytes)));
            }
            if let Some((version, _)) = site.version() {
                text.push_str(&format!("{host} {version}\n"));
            }
            certificates.extend(limits.as_ref().and_then(|limits| certshare::line(self.proxy, host, self.list, limits)));
            certificates.extend(certshare::out_lines(self.proxy, host, self.list, self.now));
        }
        text + &certificates
    }

    /// The sites that the owner put on the network or took away from it, and when he signed each. This and the next ones are the words of the owner
    /// about this network alone: each server of the network hears them, also of a site that is closed.
    #[must_use]
    pub fn site_words(&self) -> String {
        netsite::list_text(self.proxy, self.list)
    }

    /// The signed text about one of them. One that cannot be read is said by the look of this server.
    #[must_use]
    pub fn site_word(&self, host: &str) -> Option<String> {
        netsite::held_text(&self.proxy, self.list, host).ok()?
    }

    /// The sites with a release of the network, and when each was issued.
    #[must_use]
    pub fn releases(&self) -> String {
        released::list_text(self.proxy, self.list)
    }

    #[must_use]
    pub fn release(&self, host: &str) -> Option<String> {
        released::held(&self.proxy, host).filter(|release| self.list.is_of(&release.network, &release.origin))?;
        released::held_text(&self.proxy, host)
    }

    /// The sites with a word of the owner about a pause on the network.
    #[must_use]
    pub fn pauses(&self) -> String {
        crate::pause::list_text(self.proxy, self.list)
    }

    #[must_use]
    pub fn pause(&self, host: &str) -> Option<String> {
        crate::pause::held_in(&self.proxy, self.list, host)?;
        crate::pause::held_text(&self.proxy, host)
    }
}

impl Shared<'_> {
    /// The version that is offered and the name of its folder, when its signed file is kept.
    fn version(&self) -> Option<(u64, String)> {
        take::of_owner(&self.site).filter(|(_, name)| self.site.versions_dir().join(name).join(SIGNED_FILE).is_file())
    }

    /// The signed file of the version `version`, when it is the one that is offered.
    #[must_use]
    pub fn file(&self, version: u64) -> Option<PathBuf> {
        let (_, name) = self.version().filter(|(offered, _)| *offered == version)?;
        Some(self.site.versions_dir().join(name).join(SIGNED_FILE))
    }

    /// The settings that say who may see the site, with the sign-outs and the passkeys.
    #[must_use]
    pub fn settings(&self) -> Option<Bytes> {
        visitors::given(&self.site, self.access.as_deref()?, self.peer.now).map(Zeroizing::new)
    }

    /// The list of the deploy keys, and the tickets of their versions, when the list names the server.
    #[must_use]
    pub fn deploys(&self) -> Option<Bytes> {
        deploys::export(&self.site, &self.peer.id, self.peer.now).map(Zeroizing::new)
    }

    /// The package of the build `root` of a deploy key, when the list of the keys names the server.
    #[must_use]
    pub fn build(&self, root: &[u8; 32]) -> Option<PathBuf> {
        deploys::package(&self.site, &self.peer.id, root, self.peer.now)
    }

    /// The certificate with its key. `None` when this server hands none out.
    #[must_use]
    pub fn certificate(&self) -> Option<Bytes> {
        let Peer { proxy, list, now, .. } = self.peer;
        let own = crate::control::proxy_fingerprint(proxy).ok().and_then(|id| list.member(&id));
        certshare::export(proxy, self.host, list, own, &limits_of(proxy)?, *now)
    }
}

/// The limits of this server; `None` when they cannot be read.
fn limits_of(proxy: &Store) -> Option<Limits> {
    let mut limits = Limits::default();
    crate::control::load_limits(proxy, &mut limits).ok()?;
    Some(limits)
}

#[cfg(test)]
#[path = "mayhave_test.rs"]
mod tests;

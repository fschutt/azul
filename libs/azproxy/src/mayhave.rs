//! What another server of a network may have of the sites that are here. This is the one place that decides it: [`crate::catchup`] makes every
//! answer from a [`Peer`] or from a [`Shared`], and neither of them gives out the folder of this server or of a site.
//!
//! Example: this server is in the networks `agency` and `clinic`, and the owner put `intranet.clinic.example` on `clinic`. A server of `agency`
//! asks which versions are live here, and for the file of that site. It hears the same as for a name that does not exist.
//!
//! * A site belongs to a network by a word that the owner signed: the text that puts it there ([`crate::netsite`]), or a release for that network
//!   ([`crate::released`]). A site that the owner gave to this server alone is told to no other one.
//! * A server that the owner named in the settings of a site (who may see it), or in the list of its deploy keys, serves the site too. It may
//!   have the site also when no text puts it on the network.
//! * A site with settings goes only to the servers that these settings name. Another server of its network hears that the site is closed, so that it
//!   does not show to everybody what is for some, and it gets no version, no key and no certificate.

use std::{fs, net::IpAddr};

use azdrive_cli::tools::exit::Failure;
use azul_crypto::Rng;
use zeroize::Zeroizing;

use crate::{
    catchup::{MOST_FILE_BYTES, SIGNED_FILE},
    certshare,
    deploykey::{list, share as deploys, take},
    limits::Limits,
    netsite,
    proxylist::{self, ProxyList},
    records::fingerprint,
    released,
    store::Store,
    visitor::{access, access::Access, share as visitors},
};

/// What an answer holds. It is wiped after it was sealed: it can be the key of a certificate.
pub type Bytes = Zeroizing<Vec<u8>>;

/// A server that asked: the signed list of the network names its key, and the question came from one of its addresses.
pub struct Peer<'a> {
    proxy: &'a Store,
    network: &'a str,
    key: &'a [u8],
    /// The fingerprint of `key`.
    id: String,
    /// The signed list of the network.
    list: ProxyList,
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
    /// The owner took the site away from the network, or his word cannot be read: it could be that one.
    Away,
}

/// The settings that say who may see a site, as another server has to go by them.
enum Settings {
    /// There are none: everybody may see the site.
    Open,
    NameTheServer(Box<Access>),
    /// They name other servers, or cannot be read, or are not here yet.
    NameOthers,
}

fn word(proxy: &Store, network: &str, host: &str) -> Word {
    match netsite::held(proxy.root(), network, host) {
        Ok(Some(text)) if text.gone => Word::Away,
        Ok(Some(text)) => Word::On { closed: text.closed },
        Ok(None) if released::held(proxy.root(), host).is_some_and(|release| release.network == network) => Word::On { closed: false },
        Ok(None) => Word::Silent,
        Err(_) => Word::Away,
    }
}

fn settings(site: &Store, id: &str, now: u64) -> Settings {
    match access::held(site, now) {
        Ok(Some(access)) if access.servers.iter().any(|server| server == id) => Settings::NameTheServer(Box::new(access)),
        Ok(Some(_)) | Err(_) => Settings::NameOthers,
        // The site had settings once: it is closed until they are back.
        Ok(None) if access::is_marked(site) => Settings::NameOthers,
        Ok(None) => Settings::Open,
    }
}

impl<'a> Peer<'a> {
    /// The server with the public key `key`, when this server is in `network`, the signed list of it names that key, and `client` is one of the
    /// addresses that the list gives for it. `None` says no more than that: whoever asks does not hear which of the three it was.
    #[must_use]
    pub fn of(proxy: &'a Store, network: &'a str, key: &'a [u8], client: Option<IpAddr>, now: u64) -> Option<Peer<'a>> {
        let list = proxylist::held(proxy.root(), network).ok()??;
        let id = fingerprint(key);
        if !list.members.iter().any(|member| member.id == id && client.is_some_and(|ip| member.addresses.contains(&ip))) {
            return None;
        }
        Some(Peer { proxy, network, key, id, list, now })
    }

    /// What this server may have of `host`.
    #[must_use]
    pub fn may_have(&'a self, host: &'a str) -> MayHave<'a> {
        let Ok(site) = self.proxy.site(host) else { return MayHave::Nothing };
        let access = match (word(self.proxy, self.network, host), settings(&site, &self.id, self.now)) {
            (Word::Away, _) | (Word::Silent, Settings::NameOthers) => return MayHave::Nothing,
            // With `closed: true` and no settings: they are still to come, and only they say for whom the site is.
            (Word::On { .. }, Settings::NameOthers) | (Word::On { closed: true }, Settings::Open) => return MayHave::ThatItIsClosed,
            (Word::On { .. } | Word::Silent, Settings::NameTheServer(access)) => Some(access),
            (Word::On { closed: false }, Settings::Open) => None,
            (Word::Silent, Settings::Open) => {
                if !list::held(&site, self.now).ok().flatten().is_some_and(|keys| keys.servers.iter().any(|server| *server == self.id)) {
                    return MayHave::Nothing;
                }
                None
            }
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
    /// `deploys HOST DIGEST` for its deploy keys, `cert HOST DIGEST END` for its certificate, and `closed HOST` alone for one of the network whose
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
            certificates.extend(limits.as_ref().and_then(|limits| certshare::line(self.proxy, host, self.network, limits)));
        }
        text + &certificates
    }

    /// The sites that the owner put on the network or took away from it, and when he signed each. This and the next ones are the words of the owner
    /// about this network alone: each server of the network hears them, also of a site that is closed.
    #[must_use]
    pub fn site_words(&self) -> String {
        netsite::list_text(self.proxy, self.network)
    }

    /// The signed text about one of them. One that cannot be read is said by the look of this server.
    #[must_use]
    pub fn site_word(&self, host: &str) -> Option<String> {
        netsite::held_text(self.proxy.root(), self.network, host).ok()?
    }

    /// The sites with a release of the network, and when each was issued.
    #[must_use]
    pub fn releases(&self) -> String {
        released::list_text(self.proxy, self.network)
    }

    #[must_use]
    pub fn release(&self, host: &str) -> Option<String> {
        released::held(self.proxy.root(), host).filter(|release| release.network == self.network)?;
        released::held_text(self.proxy.root(), host)
    }

    /// The sites with a word of the owner about a pause on the network.
    #[must_use]
    pub fn pauses(&self) -> String {
        crate::pause::list_text(self.proxy, self.network)
    }

    #[must_use]
    pub fn pause(&self, host: &str) -> Option<String> {
        crate::pause::held_text(self.proxy.root(), self.network, host)
    }
}

impl Shared<'_> {
    /// The version that is offered and the name of its folder, when its signed file is kept.
    fn version(&self) -> Option<(u64, String)> {
        take::of_owner(&self.site).filter(|(_, name)| self.site.versions_dir().join(name).join(SIGNED_FILE).is_file())
    }

    /// The signed file of the version `version`, when it is the one that is offered, and not too big.
    #[must_use]
    pub fn file(&self, version: u64) -> Option<Bytes> {
        let (_, name) = self.version().filter(|(offered, _)| *offered == version)?;
        let path = self.site.versions_dir().join(name).join(SIGNED_FILE);
        if fs::metadata(&path).ok()?.len() > MOST_FILE_BYTES {
            return None;
        }
        fs::read(path).ok().map(Zeroizing::new)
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
    pub fn build(&self, root: &[u8; 32]) -> Option<Bytes> {
        deploys::package(&self.site, &self.peer.id, root, self.peer.now).map(Zeroizing::new)
    }

    /// The certificate with its key, signed by this server for the one that asked. `None` when this server hands none out.
    ///
    /// # Errors
    ///
    /// As [`certshare::signed`].
    pub fn certificate(&self, rng: &mut dyn Rng) -> Result<Option<Bytes>, Failure> {
        let Peer { proxy, network, key, list, now, .. } = self.peer;
        let own = proxy.bridge_public().ok().map(|key| fingerprint(&key)).and_then(|id| list.members.iter().find(|member| member.id == id));
        let Some(bytes) = limits_of(proxy).and_then(|limits| certshare::export(proxy, self.host, network, own, &limits, *now)) else { return Ok(None) };
        certshare::signed(proxy, network, self.host, key, &bytes, rng, *now).map(Some)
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

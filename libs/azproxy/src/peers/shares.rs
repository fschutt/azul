//! What this server hands to the others of its network: what the owner signed about the sites, the settings, the deploy keys, the certificates, and the signed
//! files of versions. [`super::takes`] is the other side. Which site a server may have decides [`crate::mayhave`], for each question, and for a file again
//! at every piece of it.
//!
//! ```text
//! give live                      give sites      give releases      give pauses
//! give access HOST               give site HOST  give release HOST  give pause HOST
//! give deploys HOST              give certificate HOST
//! give file HOST VERSION         give build HOST ROOT
//! ```
//!
//! The last two answer with the digest and the size of the file, `DIGEST SIZE`; the file itself goes over the network crate, piece by piece
//! ([`azlin_mesh::files`]), so that no server holds a large one in memory. The digest alone opens nothing: a server that knows it from somewhere else and may not have
//! the site hears that there is no such file.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
    time::SystemTime,
};

use azlin_mesh::{
    files::May,
    kept::{Agreement, Kept},
    net::Net,
    Digest, Id,
};
use azlin_sdt::text::{hex, unhex};
use zeroize::Zeroizing;

use super::peer::lock;
use crate::{
    clock::Clock,
    mayhave::{Bytes, Peer, Shared},
    serverlist::ServerList,
    store::{valid_site_name, Store},
};

/// The first word of these questions.
pub static WORD: &str = "give";
/// The first record of an answer: the body has what was asked for.
pub static OK: &str = "ok";
/// This server does not have it, or the one that asks may not have it. Which of the two it is, is not said.
pub static NONE: &str = "none";
/// This server has just started and no other one has confirmed its list yet: whoever asks may have been taken out meanwhile.
pub static WAIT: &str = "wait";
/// This server has it and cannot read it.
static UNREAD: &str = "unread";
/// The question has words that this version does not know.
static ODD: &str = "odd";

/// The most files that are given at the same time. The one that was asked for the longest ago gives way.
const MOST_GIVEN: usize = 1024;

/// Which file of a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    /// The one of a version of the owner.
    Version(u64),
    /// The package that was uploaded with a deploy key, by the root of its build.
    Build([u8; 32]),
}

impl What {
    /// Where it is, when the server that asks may have it now.
    fn path(self, site: &Shared<'_>) -> Option<PathBuf> {
        match self {
            What::Version(version) => site.file(version),
            What::Build(root) => site.build(&root),
        }
    }
}

/// By what a file is known to be another one.
type Stamp = (Option<SystemTime>, u64);

/// A file that lies on the shelf of the network.
#[derive(Clone, Debug)]
struct Given {
    id: Digest,
    host: String,
    what: What,
    path: PathBuf,
    stamp: Stamp,
}

/// The files that this server gives, and why.
pub struct Shares {
    store: Store,
    clock: Clock,
    /// The one that was asked for last is the last.
    given: Mutex<Vec<Given>>,
    /// One file is read at a time: several servers that want the same one at the same moment get the digest that the first question made.
    reading: Mutex<()>,
}

/// The servers of the network as `kept` has them now; `None` when nobody knows them.
pub(super) fn list_of(kept: &Kept) -> Option<ServerList> {
    ServerList::of(kept.held().known()?.list()).ok()
}

impl Shares {
    #[must_use]
    pub fn new(store: &Store, clock: &Clock) -> Shares {
        Shares { store: store.clone(), clock: Clock::clone(clock), given: Mutex::default(), reading: Mutex::default() }
    }

    /// Whether the server `from` may have the file `id` now. It is the rule of the shelf ([`azlin_mesh::files::Rule`]).
    pub fn may(&self, kept: &Kept, from: &Id, id: &Digest) -> May {
        let given: Vec<Given> = lock(&self.given).iter().filter(|given| given.id == *id).cloned().collect();
        let Some(list) = list_of(kept).filter(|_| !given.is_empty()) else { return May::Not };
        let Some(peer) = Peer::of(&self.store, &list, from, (self.clock)()) else { return May::Not };
        if given.iter().any(|given| peer.site(&given.host).and_then(|site| given.what.path(&site)).is_some_and(|path| path == given.path)) {
            May::Have
        } else {
            May::Not
        }
    }

    /// What the server `from` hears to the question with the words `words`, those behind [`WORD`]: the first record and the body.
    #[must_use]
    pub fn answer(&self, net: &Net, from: &Id, words: &[&str]) -> (&'static str, Bytes) {
        let but = |word| (word, Bytes::default());
        match net.kept().agreement(net.me().id()) {
            Agreement::NotConfirmed => return but(WAIT),
            Agreement::Agree | Agreement::Differ | Agreement::Alone => {}
        }
        let Some(list) = list_of(net.kept()) else { return but(WAIT) };
        let Some(peer) = Peer::of(&self.store, &list, from, (self.clock)()) else { return but(NONE) };
        let text = |text: String| Some(Zeroizing::new(text.into_bytes()));
        let found = match *words {
            ["live"] => text(peer.live_text()),
            ["sites"] => text(peer.site_words()),
            ["releases"] => text(peer.releases()),
            ["pauses"] => text(peer.pauses()),
            [_, host, ..] if !valid_site_name(host) => return but(ODD),
            ["site", host] => peer.site_word(host).and_then(text),
            ["release", host] => peer.release(host).and_then(text),
            ["pause", host] => peer.pause(host).and_then(text),
            ["access", host] => peer.site(host).and_then(|site| site.settings()),
            ["deploys", host] => peer.site(host).and_then(|site| site.deploys()),
            ["certificate", host] => peer.site(host).and_then(|site| site.certificate()),
            ["file", host, version] => match version.parse() {
                Ok(version) => return self.file(net, &peer, host, What::Version(version)),
                Err(_) => return but(ODD),
            },
            ["build", host, root] => match unhex::<32>(root) {
                Some(root) => return self.file(net, &peer, host, What::Build(root)),
                None => return but(ODD),
            },
            _ => return but(ODD),
        };
        found.map_or_else(|| but(NONE), |body| (OK, body))
    }

    /// Lays a file on the shelf, and says which one it is.
    fn file(&self, net: &Net, peer: &Peer<'_>, host: &str, what: What) -> (&'static str, Bytes) {
        let Some(path) = peer.site(host).and_then(|site| what.path(&site)) else { return (NONE, Bytes::default()) };
        match self.lay(net, host, what, &path) {
            Ok((id, size)) => (OK, Zeroizing::new(format!("{} {size}", hex(&id)).into_bytes())),
            Err(_) => (UNREAD, Bytes::default()),
        }
    }

    fn lay(&self, net: &Net, host: &str, what: What, path: &Path) -> io::Result<(Digest, u64)> {
        let _one = lock(&self.reading);
        let about = fs::metadata(path)?;
        let stamp: Stamp = (about.modified().ok(), about.len());
        let known = {
            let mut given = lock(&self.given);
            let at = given.iter().position(|given| given.host == host && given.what == what);
            at.map(|at| given.remove(at))
        };
        // The shelf has one place for a digest. The same file of another site may lie there, and that one may go before this one.
        let is_only_here = |id: &Digest| !lock(&self.given).iter().any(|given| given.id == *id);
        // This server may have fetched the same file itself since, and taken it off the shelf after that.
        let id = match known {
            Some(known) if known.path == path && known.stamp == stamp && is_only_here(&known.id) && net.shelf.ids(net.network()).contains(&known.id) => known.id,
            Some(old) => {
                self.take_off(net, &old.id);
                net.shelf.put(net.network(), path)?
            }
            None => net.shelf.put(net.network(), path)?,
        };
        let old = {
            let mut given = lock(&self.given);
            given.push(Given { id, host: host.to_string(), what, path: path.to_path_buf(), stamp });
            (given.len() > MOST_GIVEN).then(|| given.remove(0))
        };
        old.iter().for_each(|old| self.take_off(net, &old.id));
        Ok((id, about.len()))
    }

    /// Takes a file off the shelf that is given for no site any more.
    fn take_off(&self, net: &Net, id: &Digest) {
        if !lock(&self.given).iter().any(|given| given.id == *id) {
            net.shelf.take_off(net.network(), id);
        }
    }
}

#[cfg(test)]
#[path = "shares_test.rs"]
mod tests;

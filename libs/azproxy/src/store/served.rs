//! Which copy of a site its visitors get on a server that was moved to another network.
//!
//! The folder of the new network is empty at first ([`super::rooms`]). The sites in the folder from before go on for their visitors until the owner publishes them
//! in the new network. For each host this module says which of the two copies answers.
//!
//! Example: `shop.example.org` runs on a server that the owner moves from `main` to `side`.
//!
//! * After the move the copy of `main` answers: its versions, its sign-in, its app.
//! * The owner publishes the shop in `side`. When the first version is live there and the settings of its sign-in are there too, the copy of `side` answers. The
//!   file `over/shop.example.org` in the folder of `side` says so from then on, and the copy of `main` never answers again: neither while the new one is paused nor
//!   after it was taken away.
//! * When the owner pauses the shop in `side` before that, the copy of `main` is paused. What makes a site stricter holds for the copy of before too, and what
//!   opens something holds in the network of now alone ([`OldSite::shut`]).
//!
//! A copy of before gets no new version, no order of another server and no new secret. It gives nothing to other servers: whatever they ask for is looked up in the
//! folder of now.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use azdrive_cli::tools::{exit::{self, Failure}, perm};
use azlin_sdt::{
    sitemeta::SiteMeta,
    sitemeta_run::{Mount, MountSource, PreviewMode},
};

use super::{live_of, rooms::{Base, OldRoom, RoomName}, valid_site_name, Store};
use crate::{netsite, pause, peers::{seat::{self, Seat}, secrets}, visitor::access};

/// The folder of the marks in the folder of a network.
static OVER: &str = "over";
static OVER_TEXT: &str = "azproxy-over 1\n";
/// The folder of the answers of the owner about what the copy of before holds.
static START: &str = "start";

fn over_file(store: &Store, host: &str) -> PathBuf {
    store.room_root().join(OVER).join(host)
}

/// Whether no copy of `host` from before this folder answers any more.
///
/// # Errors
///
/// An IO failure (74) for a mark that cannot be looked at.
pub fn is_over(store: &Store, host: &str) -> Result<bool, Failure> {
    let path = over_file(store, host);
    match fs::symlink_metadata(&path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(Failure::io(&path.display().to_string(), &error)),
    }
}

/// Ends the copies of `host` from before the folder of `store`: it is written before the first version of now answers, and when the owner takes the site away.
///
/// # Errors
///
/// As [`Store::site`], and an IO failure (74).
pub fn end_before(store: &Store, host: &str) -> Result<(), Failure> {
    // The one folder of a test has none before it.
    if store.room_name().is_none() || is_over(store, host)? {
        return Ok(());
    }
    store.site(host)?;
    perm::make_private_dir(&store.room_root().join(OVER))?;
    perm::write_file(&over_file(store, host), OVER_TEXT.as_bytes(), 0o600, true)
}

/// What is written down on this server about the files of the copy of before. For a server in a network the owner says it in the text of the site
/// ([`crate::netsite::Start`]), and only how far the copy is ([`crate::takeover`]) is noted here.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    /// The owner of a server without a network wants the site to have them. They are not copied yet.
    FromBefore,
    Empty,
    /// The files are being copied, and the app of the copy of before does not run.
    Copying,
    /// The copy failed, and the app of before runs again until the next try.
    NotCopied,
    /// The uploads and the secrets that azproxy made for the app were copied.
    Brought,
}

/// All of them, for the reader of the note.
static STARTS: [Start; 5] = [Start::FromBefore, Start::Empty, Start::Copying, Start::NotCopied, Start::Brought];

impl Start {
    fn word(self) -> &'static str {
        match self {
            Start::FromBefore => "from-before",
            Start::Empty => "empty",
            Start::Copying => "copying",
            Start::NotCopied => "not-copied",
            Start::Brought => "brought",
        }
    }
}

fn start_file(store: &Store, host: &str) -> PathBuf {
    store.room_root().join(START).join(host)
}

/// What is noted about `host`, `None` when nothing is.
///
/// # Errors
///
/// An IO failure (74), and a config failure (78) for a file with other words.
pub fn start_of(store: &Store, host: &str) -> Result<Option<Start>, Failure> {
    let path = start_file(store, host);
    if !path.exists() {
        return Ok(None);
    }
    let text = Store::read_text(&path)?;
    STARTS.into_iter().find(|start| start.word() == text.trim()).map(Some).ok_or_else(|| Failure::config("start-unread", format!("{} says none of {}", path.display(), STARTS.map(Start::word).join(", "))))
}

/// How long ago the note about `host` was written; `None` without one, and for a clock that was set back since.
#[must_use]
pub fn since_noted(store: &Store, host: &str) -> Option<std::time::Duration> {
    fs::metadata(start_file(store, host)).and_then(|meta| meta.modified()).ok()?.elapsed().ok()
}

/// Notes the answer of the owner, or that the files are here.
///
/// # Errors
///
/// As [`Store::site`], and an IO failure (74).
pub fn note_start(store: &Store, host: &str, start: Start) -> Result<(), Failure> {
    store.site(host)?;
    perm::make_private_dir(&store.room_root().join(START))?;
    perm::write_file(&start_file(store, host), format!("{}\n", start.word()).as_bytes(), 0o600, true)
}

/// Why the copy of now does not answer yet, although it has a folder.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Waits {
    ForItsFirstVersion,
    /// Only some visitors may see the site, and the settings that say who are not here.
    ForItsSignIn,
    /// Its app needs these secrets, which only a person can give it: the password of a database, or one that he had set in the network before.
    ForItsSecrets(Vec<String>),
    /// The copy of before holds uploads, or secrets that azproxy made for its app: the owner says whether the new site takes them over.
    ForTheAnswerAboutTheUploads,
    /// The owner said that the site takes them over, and they are not copied yet.
    ForTheUploads,
    /// A file cannot be read, and it could say one of these.
    NotRead(String),
}

impl Waits {
    /// What the owner does about it.
    #[must_use]
    pub fn words(&self, host: &str) -> String {
        match self {
            Waits::ForItsFirstVersion => format!("{host} has no version in this network yet"),
            Waits::ForItsSignIn => format!("only some visitors may see {host}, and the settings that say who are not in this network yet: run azproxy access set --site {host}"),
            Waits::ForItsSecrets(names) => {
                let set: Vec<String> = names.iter().map(|name| format!("azproxy set --site {host} --secret {name}")).collect();
                format!("the app of {host} needs {} in this network too: {}", names.join(", "), set.join("; "))
            }
            Waits::ForTheUploads => format!("the files of {host} from the network before are copied"),
            Waits::ForTheAnswerAboutTheUploads => format!("the site from before has files of its visitors or secrets of its app: azproxy site uploads {host} --from-before takes them over, and azproxy site uploads {host} --empty begins without them"),
            Waits::NotRead(why) => format!("a file of {host} cannot be read: {why}"),
        }
    }
}

/// The copy of a site in the folder of a network that the server went out of.
#[derive(Clone, Debug)]
pub struct OldSite {
    host: String,
    site: Store,
    /// The folders after it, the one of now first. What makes the site stricter in any of them holds here.
    after: Vec<Store>,
}

/// Which copy of a site answers.
#[derive(Clone, Debug)]
pub enum Copy {
    Now(Store),
    Before(Box<OldSite>),
}

impl Copy {
    /// The folder of the site.
    #[must_use]
    pub fn site(&self) -> &Store {
        match self {
            Copy::Now(site) => site,
            Copy::Before(old) => &old.site,
        }
    }
}

/// The copies of the sites of a server, as its folders are at the moment.
pub struct Served {
    now: Store,
    older: Vec<OldRoom>,
}

impl Served {
    /// # Errors
    ///
    /// As [`Base::old`]. Nobody may take that for a server without copies of before.
    pub fn look(store: &Store) -> Result<Served, Failure> {
        let older = if store.room_name().is_none() { Vec::new() } else { Base::new(store.base_root()).old()? };
        // A command that looks after a move sees the folder it was opened in: what came later is not before it.
        let own = store.room_name().map_or(0, |name| name.number());
        Ok(Served { now: store.proxy(), older: older.into_iter().filter(|room| room.name().number() < own).collect() })
    }

    /// The copy that answers for each host, or the reason why nobody knows it.
    #[must_use]
    pub fn copies(&self) -> BTreeMap<String, Result<Copy, Failure>> {
        let mut hosts = self.now.site_names();
        hosts.extend(self.older.iter().flat_map(OldRoom::site_names));
        hosts.into_iter().filter_map(|host| self.copy(&host).transpose().map(|copy| (host, copy))).collect()
    }

    /// The copy that answers for `host`; `None` when no copy does.
    ///
    /// # Errors
    ///
    /// A failure for a mark or a word of the owner that cannot be read: it could say that the site is gone.
    pub fn copy(&self, host: &str) -> Result<Option<Copy>, Failure> {
        let site = self.now.site(host)?;
        let now = || site.root().is_dir().then(|| Copy::Now(site.clone()));
        // Most servers were never moved.
        if self.older.is_empty() {
            return Ok(now());
        }
        let Some(old) = self.before(host)? else { return Ok(now()) };
        Ok(match waits(&self.now, host, &old) {
            None => now(),
            Some(_) => Some(Copy::Before(Box::new(old))),
        })
    }

    /// The copy of before that answers as long as the one of now does not; `None` when the time of all of them is over.
    ///
    /// # Errors
    ///
    /// As [`Served::copy`].
    pub fn before(&self, host: &str) -> Result<Option<OldSite>, Failure> {
        if !valid_site_name(host) || ends(&self.now, host)? {
            return Ok(None);
        }
        let mut after = vec![self.now.clone()];
        // One that never answered: the server went on before it could note that.
        let mut unmarked = None;
        for room in &self.older {
            let site = room.store().site(host)?;
            let is_live = live_of(&site).is_some();
            let is_the_last = ends(room.store(), host)?;
            let old = || OldSite { host: host.to_string(), site: site.clone(), after: after.clone() };
            if is_live && is_the_last {
                return Ok(Some(old()));
            }
            if is_live && unmarked.is_none() {
                unmarked = Some(old());
            }
            if is_the_last {
                break;
            }
            after.push(room.store().clone());
        }
        Ok(unmarked)
    }

    /// The copy of before whose time is over, and whose files or mail server no site took over: the owner began without them, or the server was off when he was
    /// asked. `None` when there is none.
    ///
    /// # Errors
    ///
    /// As [`start_of`].
    pub fn left(&self, host: &str) -> Result<Option<OldSite>, Failure> {
        let mut after = vec![self.now.clone()];
        for room in &self.older {
            // Everything before it was taken over.
            if start_of(after.last().unwrap_or(&self.now), host)? == Some(Start::Brought) {
                return Ok(None);
            }
            let site = room.store().site(host)?;
            if live_of(&site).is_some() {
                let old = OldSite { host: host.to_string(), site, after: after.clone() };
                if old.has_its_files_here() || old.had_mail() {
                    return Ok(Some(old));
                }
            }
            after.push(room.store().clone());
        }
        Ok(None)
    }

    /// The folders in which the certificate of `host` is looked for: the one of the site of now, then the ones of before, the last one first. The old one is shown
    /// until there is a new one.
    #[must_use]
    pub fn certificates(&self, host: &str) -> Vec<Store> {
        std::iter::once(&self.now).chain(self.older.iter().map(OldRoom::store)).filter_map(|store| store.site(host).ok()).collect()
    }

    /// The copies of before that answer now.
    #[must_use]
    pub fn that_answer(&self) -> Vec<OldSite> {
        let hosts: BTreeSet<String> = self.older.iter().flat_map(OldRoom::site_names).collect();
        let found = hosts.iter().filter_map(|host| self.copy(host).ok().flatten());
        found.filter_map(|copy| match copy {
            Copy::Now(_) => None,
            Copy::Before(old) => Some(*old),
        }).collect()
    }

    /// The hosts that lie in folders of before, and for each whether that copy answers now.
    #[must_use]
    pub fn hosts_of_before(&self) -> BTreeMap<String, bool> {
        let hosts = self.older.iter().flat_map(OldRoom::site_names);
        hosts.map(|host| (host.clone(), matches!(self.copy(&host), Ok(Some(Copy::Before(_)))))).collect()
    }

    /// The folder of every network, to list or to keep what a server has: the one of now without a name, then the ones that the server went out of.
    #[must_use]
    pub fn folders(&self) -> Vec<(Option<RoomName>, Store)> {
        std::iter::once((None, self.now.clone())).chain(self.older.iter().map(|room| (Some(room.name()), room.store().clone()))).collect()
    }

    /// The folders that the server went out of, the last one first, for the order that takes copies away ([`crate::control`]).
    pub(crate) fn to_clean(&self) -> impl Iterator<Item = &Store> {
        self.older.iter().map(OldRoom::store)
    }
}

/// Whether the folder of `store` ends the copies of `host` from before it: by its mark, or by the word of the owner that the site is gone from this network.
fn ends(store: &Store, host: &str) -> Result<bool, Failure> {
    Ok(is_over(store, host)? || netsite::is_gone(store, host)?)
}

/// Why the copy of now does not answer for `host` yet. `None` when it is whole.
pub fn waits(now: &Store, host: &str, old: &OldSite) -> Option<Waits> {
    let not_read = |failure: Failure| Some(Waits::NotRead(failure.message));
    let site = match now.site(host) {
        Ok(site) => site,
        Err(failure) => return not_read(failure),
    };
    let current = match site.current() {
        Ok(Some(current)) => current,
        Ok(None) => return Some(Waits::ForItsFirstVersion),
        Err(failure) => return not_read(failure),
    };
    let asks = match crate::site::meta_if_any(&current) {
        Ok(meta) => meta.is_some_and(|meta| meta.access.is_some()),
        Err(failure) => return not_read(failure),
    };
    let is_closed = match netsite::is_closed(now, host) {
        Ok(closed) => closed,
        Err(failure) => return not_read(failure),
    };
    match access::held_text(&site) {
        Ok(None) if asks || is_closed || access::is_marked(&site) => return Some(Waits::ForItsSignIn),
        Ok(_) => {}
        Err(failure) => return not_read(failure),
    }
    match lacking(now, host, &current, old) {
        Ok(names) if names.is_empty() => {}
        Ok(names) => return Some(Waits::ForItsSecrets(names)),
        Err(failure) => return not_read(failure),
    }
    waits_for_files(now, host, old).unwrap_or_else(not_read)
}

/// The secrets that the version in `current` needs here and that nobody but a person can give it.
fn lacking(now: &Store, host: &str, current: &Path, old: &OldSite) -> Result<Vec<String>, Failure> {
    let names = crate::site::meta_if_any(current)?.and_then(|meta| meta.run).map(|run| run.secrets).unwrap_or_default();
    let own = crate::control::proxy_fingerprint(now)?;
    let seat = Seat::read(now, host).map_err(|why| Failure::new(exit::IO, "io", why))?;
    // The app runs on another server, and that one needs them.
    if names.is_empty() || seat.is_some_and(|seat| seat.server != own) {
        return Ok(Vec::new());
    }
    secrets::lacks(now, host, &names, &old.site.proxy())
}

/// Whether the site waits for the files of the copy of before, or for the word of the owner about them.
fn waits_for_files(now: &Store, host: &str, old: &OldSite) -> Result<Option<Waits>, Failure> {
    let noted = start_of(now, host)?;
    if noted == Some(Start::Brought) {
        return Ok(None);
    }
    let wait = match (netsite::start_of(now, host)?, noted) {
        (Some(netsite::Start::Empty), _) | (None, Some(Start::Empty)) => return Ok(None),
        // The ones of another server count, and they come from there.
        (Some(netsite::Start::FromBefore(server)), _) if server != crate::control::proxy_fingerprint(now)? => return Ok(None),
        (Some(netsite::Start::FromBefore(_)), _) | (None, Some(Start::FromBefore | Start::Copying | Start::NotCopied | Start::Brought)) => Waits::ForTheUploads,
        (None, None) => Waits::ForTheAnswerAboutTheUploads,
    };
    Ok(old.has_something_to_take_over()?.then_some(wait))
}

/// Whether the owner has still to say what happens to the files and the secrets of the copy of before.
///
/// # Errors
///
/// As [`OldSite::has_something_to_take_over`], and for an answer that cannot be read.
pub fn waits_for_the_answer(now: &Store, host: &str, old: &OldSite) -> Result<bool, Failure> {
    Ok(waits_for_files(now, host, old)? == Some(Waits::ForTheAnswerAboutTheUploads))
}

/// Why visitors of `host` get the copy from a network before although a version is in place in the network of now; `None` when they do not.
///
/// # Errors
///
/// As [`is_former`].
pub fn still_former(store: &Store, host: &str) -> Result<Option<Waits>, Failure> {
    let served = Served::look(store)?;
    Ok(match served.copy(host)? {
        Some(Copy::Before(old)) => waits(store, host, &old),
        Some(Copy::Now(_)) | None => None,
    })
}

/// Whether visitors of `host` get a copy from a network before on this server.
///
/// # Errors
///
/// A folder or a mark that cannot be read: nobody may take that for a no.
pub fn is_former(store: &Store, host: &str) -> Result<bool, Failure> {
    Ok(matches!(Served::look(store)?.copy(host)?, Some(Copy::Before(_))))
}

/// Why this server has no site `host` for an order: a copy from before is no site of the network of now, and takes no order that opens or changes something.
#[must_use]
pub fn no_site(store: &Store, host: &str) -> Failure {
    let is_former = match is_former(store, host) {
        Ok(is_former) => is_former,
        Err(failure) => return failure,
    };
    Failure::new(exit::REFUSED, "no-site", if is_former {
        format!("{host} is shown here by the copy from the network before, which can only be paused, closed or taken away. Publish the site in this network first (azproxy deploy FOLDER --site {host}), or take the copy away: azproxy site remove {host} --from-before")
    } else {
        format!("this server has no site {host}: publish it first (azproxy deploy FOLDER --site {host})")
    })
}

/// How a copy of before runs its app.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OldApp {
    /// It runs here. `jobs`: its jobs on a clock too, because no other server of the network from before can run them.
    Runs { jobs: bool },
    /// Not here, and why.
    Stopped(String),
}

/// Whether the app of a version keeps files that visitors made. A cache, which a preview begins without, is none.
#[must_use]
pub fn app_keeps_files(meta: &SiteMeta) -> bool {
    let is_kept = |mount: &Mount| matches!(&mount.source, MountSource::Persist { version_scope: false, preview, .. } if *preview != PreviewMode::Empty);
    meta.run.as_ref().is_some_and(|run| run.mounts.iter().any(is_kept))
}

impl OldSite {
    #[must_use]
    pub fn site(&self) -> &Store {
        &self.site
    }

    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    /// The folder of the same site in the network that the server is in, whether or not it is there.
    #[must_use]
    pub fn site_of_now(&self) -> Option<Store> {
        self.after.first()?.site(&self.host).ok()
    }

    /// The own folder and the ones after it.
    fn all(&self) -> Vec<Store> {
        self.after.iter().cloned().chain(std::iter::once(self.site.proxy())).collect()
    }

    /// Whether a pause of any site is known here. A copy whose version is not loaded yet does not say which other names it has.
    #[must_use]
    pub fn knows_a_pause(&self) -> bool {
        self.all().iter().any(pause::any)
    }

    /// Whether the settings of ACME for the host in the folder of now take the place of the ones here.
    #[must_use]
    pub fn orders_no_certificate(&self) -> bool {
        self.after.iter().filter_map(|store| store.site(&self.host).ok()).any(|site| site.acme_file().is_file())
    }

    /// Why visitors get nothing of this copy now, `None` when they get it. A visitor sees it when its own rules let him and every word of the owner in the folders
    /// after it does. Its own rules are asked at each request; the words are looked at here. One that cannot be read is no yes.
    #[must_use]
    pub fn shut(&self, names: &[String], now: u64) -> Option<String> {
        let is_paused = |store: &Store| names.iter().chain(std::iter::once(&self.host)).any(|name| pause::stops(store, name));
        if self.all().iter().any(is_paused) {
            return Some("the owner paused it".to_string());
        }
        self.after.iter().find_map(|store| self.shut_by(store, now))
    }

    fn shut_by(&self, store: &Store, now: u64) -> Option<String> {
        let unread = |failure: Failure| Some(format!("who may see it is not known: {}", failure.message));
        let own = match access::held(&self.site, now) {
            Ok(own) => own,
            Err(failure) => return unread(failure),
        };
        match netsite::is_closed(store, &self.host) {
            Ok(true) if own.is_none() => return Some("only some visitors may see it, and this copy is open to everybody".to_string()),
            Ok(true | false) => {}
            Err(failure) => return unread(failure),
        }
        let site = match store.site(&self.host) {
            Ok(site) => site,
            Err(failure) => return unread(failure),
        };
        match access::held(&site, now) {
            Err(failure) => unread(failure),
            Ok(None) if access::is_marked(&site) => Some("the settings of its sign-in are not here".to_string()),
            Ok(None) => None,
            Ok(Some(word)) if own.as_ref().is_some_and(|own| own.settings.lets_in_no_more_than(&word.settings)) || word.settings.lets_everybody_in() => None,
            Ok(Some(_)) => Some("the settings of its sign-in in the network of now are stricter than the ones of this copy".to_string()),
        }
    }

    /// The last time at which the owner signed everybody out in the folders after this one, 0 for never.
    #[must_use]
    pub fn signed_out(&self, now: u64) -> u64 {
        let held = self.after.iter().filter_map(|store| access::held(&store.site(&self.host).ok()?, now).ok()?);
        held.map(|access| access.signed_out).max().unwrap_or(0)
    }

    /// The files of its app that visitors made, and the secrets that azproxy made for it: without them the new site shows no picture of the old one, and reads
    /// nothing that the app encrypted.
    ///
    /// # Errors
    ///
    /// An IO failure (74) for a folder that cannot be read: nobody may take that for a site without them.
    pub fn has_something_to_take_over(&self) -> Result<bool, Failure> {
        Ok(self.keeps_files() || !secrets::made(&self.site.proxy(), &self.host)?.is_empty())
    }

    /// Whether its app keeps files that visitors made. A cache, which a preview begins without, is none.
    #[must_use]
    pub fn keeps_files(&self) -> bool {
        self.of_its_app(&app_keeps_files)
    }

    /// What `asks` finds in the head of its live version. One that cannot be read may name anything: true.
    fn of_its_app(&self, asks: &dyn Fn(&SiteMeta) -> bool) -> bool {
        let Ok(Some(dir)) = self.site.current() else { return false };
        crate::site::meta_if_any(&dir).map_or(true, |meta| meta.is_some_and(|meta| asks(&meta)))
    }

    /// Whether this server runs the app of this copy. The other servers of the network from before may run it as well, and they are not asked any more. So an app
    /// that keeps files runs here only when that network had given it to this server. That is asked first, also of a server that was alone at the end.
    ///
    /// Example: the files of the shop were on eu2. The owner took eu2 out of the network, and moved eu1 out of it later. The shop runs on eu2 with its files; if eu1
    /// started it too, two shops would work on one database and send each mail twice.
    pub fn app(&self, name: &str) -> OldApp {
        match self.after.first().map(|now| self.is_closed_for_writing(now)) {
            Some(Ok(Some(why))) => OldApp::Stopped(why.to_string()),
            Some(Err(failure)) => OldApp::Stopped(failure.message),
            Some(Ok(None)) | None => self.app_there(name),
        }
    }

    /// Why nothing more may be written to its files, `None` when it may. What it wrote would be missing in the network of now.
    ///
    /// Example: eu2 was off when the shop went to the network `side`, and the owner said that it begins without what eu2 has. When eu2 is there again, it shows
    /// its old copy for the few seconds until it has the new version. An order that a visitor placed there would be in no shop.
    fn is_closed_for_writing(&self, now: &Store) -> Result<Option<&'static str>, Failure> {
        match start_of(now, &self.host)? {
            Some(Start::Copying) => return Ok(Some("its files are copied into the network of now")),
            Some(Start::Brought) => return Ok(Some("its files were copied into the network of now")),
            Some(Start::FromBefore | Start::Empty | Start::NotCopied) | None => {}
        }
        let begins_without_it = match netsite::start_of(now, &self.host)? {
            Some(netsite::Start::Empty) => true,
            Some(netsite::Start::FromBefore(server)) => server != crate::control::proxy_fingerprint(now)?,
            None => false,
        };
        Ok((begins_without_it && crate::released::is_there(now, &self.host)).then_some("the site is live in the network of now, without the files of this copy"))
    }

    /// Whether the files of its app lie on this server, whatever the network of now says about them.
    #[must_use]
    pub fn has_its_files_here(&self) -> bool {
        self.keeps_files() && matches!(self.app_there(&self.host), OldApp::Runs { .. })
    }

    /// Whether its app had a mail server, and the site of now has none.
    #[must_use]
    pub fn had_mail(&self) -> bool {
        use crate::outside::settings::{stand, Is};
        stand(&self.site.proxy(), &self.host).is() != Is::NotSetUp && self.after.first().is_some_and(|now| stand(now, &self.host).is() == Is::NotSetUp)
    }

    /// [`OldSite::app`] by the word of its own network alone.
    fn app_there(&self, name: &str) -> OldApp {
        let store = self.site.proxy();
        let own = match crate::control::proxy_fingerprint(&store) {
            Ok(own) => own,
            Err(failure) => return OldApp::Stopped(failure.message),
        };
        match Seat::read(&store, name) {
            Ok(Some(seat)) if seat.server == own => return OldApp::Runs { jobs: true },
            Ok(Some(seat)) => return OldApp::Stopped(format!("its files are on another server of the network from before (id {})", seat.server)),
            Ok(None) => {}
            Err(why) => return OldApp::Stopped(why),
        }
        let alone = match crate::serverlist::mine(&store) {
            Ok(None) => true,
            Ok(Some(list)) => list.members.iter().all(|member| member.id == own),
            Err(failure) => return OldApp::Stopped(failure.message),
        };
        if alone || !self.of_its_app(&|meta| !seat::tied_folders(&store, name, meta).is_empty()) {
            return OldApp::Runs { jobs: alone };
        }
        OldApp::Stopped("the network from before had not said which server has its files".to_string())
    }
}

#[cfg(test)]
#[path = "served_test.rs"]
pub(crate) mod tests;

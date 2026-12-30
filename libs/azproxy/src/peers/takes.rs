//! A server of a network that was off when a version was deployed takes it from the others, so it does not stay behind until the next deploy. Each server keeps the
//! signed file of each version it took ([`crate::store::keep_signed`]), and asks every other one now and then what it has ([`super::shares`]):
//!
//! 1. which sites the owner put on the network ([`crate::netsite`]). A server that does not have one of them makes it and takes its live version;
//! 2. who may see a site ([`crate::visitor::share`]), before any version of it: a version is not shown before the rule that closes it;
//! 3. the pauses, and what the owner released ([`crate::released`]), so that a version that waits here for a rollout (the mode staged) is live when
//!    the owner made it live for the network;
//! 4. the deploy keys of a site ([`crate::deploykey::share`]), the certificates ([`crate::certshare`]), and the versions that are newer than the ones here.
//!
//! What comes is taken as if the owner had sent it: the signature, and the publisher that the site is pinned to. Another server can hold this one back by not
//! answering, and never give it a file that the owner's publisher did not sign. Only sites that are here or that the owner put on the network are taken, only a version
//! newer than the live one, and never for a site that follows a link (it asks the link itself).

use std::{
    fmt, fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_mesh::{files::NotFetched, Digest};
use azlin_sdt::text::{hex, unhex};
use zeroize::Zeroizing;

use crate::{
    certshare,
    deploykey::ticket::Signed,
    limits::Limits,
    mayhave,
    netsite, released,
    serverlist::ServerList,
    store::{keeps, live_of, rooms, valid_site_name, Store, SHARED},
};

/// The most bytes of the list of what is live on another server.
const MOST_LIVE_BYTES: u64 = 256 * 1024;
/// The most bytes of the words that say which file it is.
const MOST_FILE_WORDS: u64 = 256;
/// The time another server has for a short answer.
const PEER_TIME: Duration = Duration::from_secs(10);
/// The time it has for a file, and for an answer before which it reads one.
const FILE_TIME: Duration = Duration::from_secs(300);
/// [`Takes::each`] of a server that runs.
pub(super) const LOOK_TIME: Duration = Duration::from_secs(60);
/// A version that was refused is asked for again after this many seconds: what stood against it (no app runner, no room, no approval) may be
/// gone then, and a large file is not sent every minute until that.
const REFUSED_SECONDS: u64 = 6 * 3600;
/// The files that were refused of one site, of which the last ones are remembered.
const MOST_REFUSED: usize = 64;
/// The most lines of a server that are read for certificates.
const MOST_SITES_TOLD: usize = 4 * netsite::MOST;

/// Why another server gave no answer to a question.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotGiven {
    /// It does not have it, or this server may not have it.
    NotThere,
    /// It has just started, and knows nobody yet who confirms its list.
    Later,
    /// There was no answer, or one that this version cannot read.
    NoAnswer(String),
}

impl fmt::Display for NotGiven {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotGiven::NotThere => out.write_str("it does not have it, or not for this server"),
            NotGiven::Later => out.write_str("it has just started and waits for another server"),
            NotGiven::NoAnswer(why) => out.write_str(why),
        }
    }
}

/// Another server of the network that holds the same list as this one: it was compared a moment ago.
pub trait Partner {
    fn name(&self) -> &str;
    /// The fingerprint of its key, which is its name inside azproxy.
    fn id(&self) -> &str;
    /// Asks for what [`super::shares`] hands out: `words` without the first one.
    ///
    /// # Errors
    ///
    /// Why it gave nothing.
    fn ask(&self, words: &str, most: u64, wait: Duration) -> Result<Zeroizing<Vec<u8>>, NotGiven>;
    /// Fetches a file of at most `most` bytes to the place `to`.
    ///
    /// # Errors
    ///
    /// Why it is not there. What came of it may lie beside `to`, and the next try goes on with it.
    fn fetch(&self, id: &Digest, to: &Path, most: u64, deadline: Instant) -> Result<(), NotFetched>;
}

/// A number that is another one at every look, also when the looks come every full minute.
fn turn(now: u64) -> usize {
    let hash = azul_crypto::hash::blake3_256(&now.to_be_bytes());
    usize::from(u16::from_be_bytes([hash[0], hash[1]]))
}

fn refused_file(site: &Store) -> PathBuf {
    site.state_dir().join("peer-refused")
}

/// A file that was refused: the version it was named as, the server that gave it, and which file it was.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RefusedFile {
    version: u64,
    server: String,
    id: Digest,
    at: u64,
}

impl RefusedFile {
    fn line(&self) -> String {
        format!("{} {} {} {}\n", self.version, self.server, hex(&self.id), self.at)
    }

    fn read(line: &str) -> Option<RefusedFile> {
        let words: Vec<&str> = line.split(' ').collect();
        let [version, server, id, at] = words.as_slice() else { return None };
        Some(RefusedFile { version: version.parse().ok()?, server: (*server).to_string(), id: unhex::<48>(id)?, at: at.parse().ok()? })
    }
}

/// The files of `site` that were refused a short time ago.
fn refused(site: &Store, now: u64) -> Vec<RefusedFile> {
    let text = fs::read_to_string(refused_file(site)).unwrap_or_default();
    text.lines().filter_map(RefusedFile::read).filter(|file| now.abs_diff(file.at) < REFUSED_SECONDS).collect()
}

fn note_refused(site: &Store, file: RefusedFile, now: u64) {
    // The owner may have taken the site away while the file came: no folder is made for it again.
    if !site.state_dir().is_dir() {
        return;
    }
    let mut files = refused(site, now);
    files.push(file);
    let text: String = files.iter().skip(files.len().saturating_sub(MOST_REFUSED)).map(RefusedFile::line).collect();
    // drop: a note that cannot be written costs only that the file is sent again
    let _ = azdrive_cli::tools::perm::write_file(&refused_file(site), text.as_bytes(), 0o600, true);
}

/// Whether the server `server` gave a file for this version that was refused a short time ago. Another server may have the true one.
fn was_refused(site: &Store, server: &str, version: u64, now: u64) -> bool {
    refused(site, now).iter().any(|file| file.version == version && file.server == server)
}

/// Why a file did not come.
enum NotBrought {
    Why(String),
    /// This very file came for this version from another server a short time ago, and it was refused.
    RefusedBefore,
}

impl From<String> for NotBrought {
    fn from(why: String) -> NotBrought {
        NotBrought::Why(why)
    }
}

impl From<&str> for NotBrought {
    fn from(why: &str) -> NotBrought {
        NotBrought::Why(why.to_string())
    }
}

/// What came of a file that another server was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Came {
    Taken,
    Refused,
    Nothing,
}

/// What another server said in one look.
struct Heard<'a> {
    peer: &'a dyn Partner,
    /// The lines of its answer, the site whose turn it is first.
    told: Vec<String>,
    /// The sites whose settings it named and did not hand over: nothing else of them is taken from it in this look, and from no other server
    /// as long as this one has no settings of them.
    shut: Vec<String>,
}

/// The look of one server at what the others have.
pub struct Takes<'a> {
    pub store: &'a Store,
    pub limits: &'a Limits,
    /// The signed list of the network. Only what is about the sites of this network is asked for and taken.
    pub list: &'a ServerList,
    /// The fingerprint of the key of this server.
    pub own: &'a str,
    pub partners: &'a [&'a dyn Partner],
    /// After this time a server is asked for no further file in one look: the other ones have their turn. What is left comes with the next look.
    pub each: Duration,
}

fn text_of(bytes: &[u8]) -> Result<String, String> {
    std::str::from_utf8(bytes).map(str::to_string).map_err(|_| "it is not text".to_string())
}

/// The time that the server with the name `id` has used up in `spent`.
fn spent_by(spent: &[(&str, Duration)], id: &str) -> Duration {
    spent.iter().filter(|(have, _)| *have == id).map(|(_, time)| *time).sum()
}

impl Takes<'_> {
    /// Whether `host` is a site of the network, and this server is still in that network. A site that it has from another one stays as it is, whatever a server says
    /// about a site of that name.
    fn is_shared(&self, host: &str) -> bool {
        matches!(rooms::counts(self.store), Ok(true)) && mayhave::is_shared(self.store, self.list, host)
    }

    fn over(&self, peer: &dyn Partner, rest: &str) -> String {
        format!("{} took over {} seconds: {rest}", peer.name(), self.each.as_secs())
    }

    /// One look at every other server. One line for each thing taken and each one refused. `spoke` hears each site of which another server said what it knows of its
    /// deploy keys.
    #[must_use]
    pub fn look(&self, now: u64, spoke: &mut dyn FnMut(&str)) -> Vec<String> {
        let mut lines = Vec::new();
        let mut done: Vec<String> = Vec::new();
        // The sites of which a release was taken in this look.
        let mut released: Vec<String> = Vec::new();
        // First the words of all servers: who may see a site, and what the owner released. A server that a stranger took over can hold back a version that
        // the owner withdrew; the others name the later release, and it holds before the first file is fetched or shown.
        let mut heard: Vec<Heard<'_>> = Vec::new();
        // The sites that a server says are for some visitors only.
        let mut closed: Vec<String> = Vec::new();
        for peer in self.partners {
            let Ok(text) = peer.ask("live", MOST_LIVE_BYTES, PEER_TIME) else { continue };
            heard.extend(self.words(*peer, &String::from_utf8_lossy(&text), now, &mut closed, &mut released, &mut lines));
        }
        lines.extend(released::settle_all(self.store));
        let unsettled: Vec<&String> = heard.iter().flat_map(|told| &told.shut).filter(|host| self.store.site(host).is_ok_and(|site| matches!(crate::visitor::access::held_text(&site), Ok(None)))).collect();
        lines.extend(netsite::settle_all(self.store, self.limits, now));
        // Which keys are good is asked of all servers before the first file as well: a key that was stopped is over before a large file has come. And
        // after the releases of all: a version that waited here and was let live and taken back meanwhile does not go live.
        let mut wanted: Vec<Vec<Signed>> = Vec::new();
        for told in &heard {
            let shut: Vec<&str> = told.shut.iter().chain(unsettled.iter().copied()).map(String::as_str).collect();
            wanted.push(self.deploy_lists(told, &shut, now, spoke, &mut lines));
        }
        lines.extend(self.firsts(&heard, &closed, &mut done, now));
        lines.extend(self.certificates(&heard, now));
        for told in &heard {
            let shut: Vec<&str> = told.shut.iter().chain(unsettled.iter().copied()).map(String::as_str).collect();
            self.versions(told, &shut, &mut done, now, &mut lines);
            // After each server, so that a slow one does not hold up what the one before it brought.
            lines.extend(released::settle_all(self.store));
        }
        // After the versions of the owner from all servers, and what he released of them: the ones of the keys are held against his newest one.
        for (told, wanted) in heard.iter().zip(&wanted) {
            lines.extend(self.deploy_versions(told.peer, wanted, now));
        }
        lines.extend(released::settle_all(self.store));
        lines.extend(released.iter().filter_map(|host| released::waits(self.store, host)));
        lines
    }

    /// The words of the owner and the settings that one server has. `None` when its time was over before all settings were asked for: its versions wait for the next look.
    fn words<'p>(&self, peer: &'p dyn Partner, text: &str, now: u64, closed: &mut Vec<String>, released: &mut Vec<String>, lines: &mut Vec<String>) -> Option<Heard<'p>> {
        let mut settings: Vec<&str> = Vec::new();
        let mut shut: Vec<String> = Vec::new();
        let since = Instant::now();
        // Each look begins at another site, so that a large one whose file never comes in time does not keep its turn from the rest.
        let mut told: Vec<&str> = text.lines().collect();
        let sites = told.len().max(1);
        told.rotate_left(turn(now) % sites);
        lines.extend(self.sites(peer, since, now));
        closed.extend(told.iter().filter_map(|line| line.strip_prefix("closed ").or_else(|| line.strip_prefix("access ")?.split(' ').next())).map(str::to_string));
        // Who may see a site is asked before its versions, for all sites: a version is not shown before the rule that closes it.
        for line in &told {
            let Some((host, digest)) = line.strip_prefix("access ").and_then(|rest| rest.split_once(' ')) else { continue };
            if settings.contains(&host) {
                continue;
            }
            if since.elapsed() > self.each {
                lines.push(self.over(peer, "the rest waits for the next look"));
                return None;
            }
            settings.push(host);
            match self.access(peer, host, digest, now) {
                Ok(said) => lines.extend(said),
                Err(why) => {
                    lines.push(format!("{why}. Its versions are not taken from {} until that works: they could be for some visitors only", peer.name()));
                    shut.push(host.to_string());
                }
            }
        }
        lines.extend(self.pauses(peer, now));
        lines.extend(self.releases(peer, &shut, since, now, released));
        Some(Heard { peer, told: told.into_iter().map(str::to_string).collect(), shut })
    }

    /// Asks which sites the owner put on the network, and takes the texts that are newer than the ones held here. What they say is done at once: who may see a site is
    /// asked after it, before any file.
    fn sites(&self, peer: &dyn Partner, since: Instant, now: u64) -> Vec<String> {
        let Ok(text) = peer.ask("sites", MOST_LIVE_BYTES, PEER_TIME) else { return Vec::new() };
        let text = String::from_utf8_lossy(&text).to_string();
        let mut lines = Vec::new();
        let mut asked: Vec<&str> = Vec::new();
        let mut refused: Vec<String> = Vec::new();
        for line in text.lines().take(netsite::MOST) {
            let Some((host, issued)) = line.split_once(' ') else { continue };
            let Ok(issued) = issued.parse::<u64>() else { continue };
            if asked.contains(&host) || !valid_site_name(host) {
                continue;
            }
            match netsite::is_wanted(&self.store, self.list, host, issued) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(failure) => {
                    lines.extend(netsite::say_once(self.store, host, format!("{host}: the word of the network is not followed: {}", failure.message)));
                    continue;
                }
            }
            if since.elapsed() > self.each {
                lines.push(self.over(peer, "its other sites wait for the next look"));
                break;
            }
            asked.push(host);
            let Ok(bytes) = peer.ask(&format!("site {host}"), released::MAX_RELEASE_BYTES as u64, PEER_TIME) else { continue };
            match text_of(&bytes).and_then(|text| netsite::accept(self.store, &text, now).map_err(|failure| failure.message)) {
                Ok(netsite::Taken::Same(_)) => {}
                Ok(taken) => lines.push(format!("{}, from {}", taken.line(), peer.name())),
                Err(why) => refused.push(format!("{host}: {why}")),
            }
        }
        if let Some(first) = refused.first() {
            lines.push(format!("sites of {} that are refused: {}. {first}", peer.name(), refused.len()));
        }
        lines.extend(netsite::settle_all(self.store, self.limits, now));
        lines
    }

    /// The versions that one server has and this one has not, each site once, whether its file came or not: so that server cannot hold this loop with one name
    /// said often.
    fn versions(&self, told: &Heard<'_>, shut: &[&str], done: &mut Vec<String>, now: u64, lines: &mut Vec<String>) {
        let mut asked: Vec<&str> = Vec::new();
        let since = Instant::now();
        for line in told.told.iter().map(String::as_str) {
            let Some((host, version)) = line.split_once(' ') else { continue };
            let Ok(version) = version.parse::<u64>() else { continue };
            if asked.contains(&host) || shut.contains(&host) || done.iter().any(|seen| seen == host) || !self.store.site_names().iter().any(|name| name == host) {
                continue;
            }
            let Ok(site) = self.store.site(host) else { continue };
            if site.place().is_ok() || live_of(&site).is_some_and(|(have, _)| have >= version) || keeps(&site, version) || netsite::waits_for_first(&site) || !self.is_shared(host) || was_refused(&site, told.peer.id(), version, now) {
                continue;
            }
            // Another server brings new versions of a site, never the first word on whose site it is.
            asked.push(host);
            let Ok(Some(pinned)) = crate::status::load_publisher(&site) else {
                lines.push(format!("{host}: version {version} of {} is not taken: no publisher is pinned to this site yet", told.peer.name()));
                continue;
            };
            if since.elapsed() > self.each {
                lines.push(self.over(told.peer, "its other versions wait for the next look"));
                break;
            }
            let (came, line) = self.version(told.peer, &site, host, version, pinned, now);
            match came {
                Came::Taken => done.push(host.to_string()),
                // The next server that has it is asked in this look.
                Came::Refused | Came::Nothing => {}
            }
            lines.extend(line);
        }
    }

    /// The first version of each site that is new here: the highest one that a server shows, or the next one when that does not come. A server that
    /// a stranger took over must not bring a new server an old version while the others show a newer one.
    fn firsts(&self, heard: &[Heard<'_>], closed: &[String], done: &mut Vec<String>, now: u64) -> Vec<String> {
        let mut lines = Vec::new();
        let mut waiting: Vec<(&str, u64, &Heard<'_>)> = Vec::new();
        for told in heard {
            let mut seen: Vec<&str> = Vec::new();
            for line in &told.told {
                let Some((host, version)) = line.split_once(' ') else { continue };
                let Ok(version) = version.parse::<u64>() else { continue };
                if seen.contains(&host) || told.shut.iter().any(|name| name == host) || !self.store.site(host).is_ok_and(|site| netsite::waits_for_first(&site) && !keeps(&site, version) && self.is_shared(host) && !was_refused(&site, told.peer.id(), version, now)) {
                    continue;
                }
                seen.push(host);
                waiting.push((host, version, told));
            }
        }
        waiting.sort_by(|left, right| right.1.cmp(&left.1));
        // Each server has its own time: one that names a high version and sends it slowly holds up nobody but itself.
        let mut spent: Vec<(&str, Duration)> = Vec::new();
        for (host, version, told) in waiting {
            if done.iter().any(|name| name == host) {
                continue;
            }
            if let Some(why) = netsite::not_yet(self.store, host, closed.iter().any(|name| name == host)) {
                lines.extend(netsite::say_once(self.store, host, why));
                continue;
            }
            let peer = told.peer.id();
            if spent_by(&spent, peer) > self.each {
                lines.push(format!("{host}: {}, or for another server", self.over(told.peer, "this site waits for the next look")));
                continue;
            }
            let Ok(site) = self.store.site(host) else { continue };
            let Ok(Some(pinned)) = crate::status::load_publisher(&site) else { continue };
            let since = Instant::now();
            let (came, line) = self.version(told.peer, &site, host, version, pinned, now);
            spent.push((peer, since.elapsed()));
            lines.extend(line);
            match came {
                Came::Taken => {
                    done.push(host.to_string());
                    lines.extend(netsite::settle(self.store, self.limits, host, now).unwrap_or_else(|failure| Some(format!("{host}: {}", failure.message))));
                }
                Came::Refused | Came::Nothing => {}
            }
        }
        // A server that the settings of a site do not name hears that it is closed, and no version of it. The log says why nothing comes.
        for host in closed.iter().take(MOST_SITES_TOLD).filter(|host| self.store.site(host).is_ok_and(|site| netsite::waits_for_first(&site))) {
            lines.extend(netsite::not_yet(self.store, host, true).and_then(|why| netsite::say_once(self.store, host, why)));
        }
        lines
    }

    /// Asks a server for the file of one version and takes it. The line for the log says what came of it; there is none for a file that was refused before.
    fn version(&self, peer: &dyn Partner, site: &Store, host: &str, version: u64, publisher: [u8; 32], now: u64) -> (Came, Option<String>) {
        let known = refused(site, now);
        let (id, file) = match self.bring(peer, &format!("file {host} {version}"), site, self.limits.sdt.container_bytes, &|id| known.iter().any(|file| file.id == *id && file.version == version)) {
            Ok(file) => file,
            Err(NotBrought::RefusedBefore) => return (Came::Nothing, None),
            Err(NotBrought::Why(why)) => return (Came::Nothing, Some(format!("{host}: version {version} of {} did not come: {why}", peer.name()))),
        };
        let taken = self.take(site, &file, version, publisher, now);
        // drop: what stays is taken away with the uploads that did not end
        let _ = fs::remove_file(&file);
        match taken {
            Ok(words) => (Came::Taken, Some(format!("{host}: version {version} taken from {} ({words})", peer.name()))),
            Err(failure) => {
                note_refused(site, RefusedFile { version, server: peer.id().to_string(), id, at: now }, now);
                (Came::Refused, Some(format!("{host}: version {version} of {} refused: {}", peer.name(), failure.message)))
            }
        }
    }

    /// Fetches the file that the question `words` is about into the folder of `site` for files that come. It is not held in memory. `was_refused` knows the files that are not
    /// fetched again.
    fn bring(&self, peer: &dyn Partner, words: &str, site: &Store, most: u64, was_refused: &dyn Fn(&Digest) -> bool) -> Result<(Digest, PathBuf), NotBrought> {
        let deadline = Instant::now() + FILE_TIME;
        let said = peer.ask(words, MOST_FILE_WORDS, FILE_TIME).map_err(|why| why.to_string())?;
        let said = text_of(&said)?;
        let (id, size) = said.split_once(' ').and_then(|(id, size)| Some((unhex::<48>(id)?, size.parse::<u64>().ok()?))).ok_or("it does not say which file it is")?;
        if size > most {
            return Err(format!("it has {size} bytes, and this server takes at most {most}").into());
        }
        if was_refused(&id) {
            return Err(NotBrought::RefusedBefore);
        }
        // The folder of the site is never made here: it is gone when the owner removed the site meanwhile.
        if !site.root().is_dir() {
            return Err("the site was taken away".into());
        }
        let folder = site.incoming_dir();
        match fs::create_dir(&folder) {
            Ok(()) => {}
            // drop: the folder is there, which is all that is wanted
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(format!("{}: {error}", folder.display()).into()),
        }
        let name = format!("{SHARED}{}.sdt", hex(&id[..16]));
        let mut here = 0u64;
        // At most one file that did not come whole stays for each site, and the next try goes on with it. A server that names another file at every look does not
        // fill the disk.
        for entry in fs::read_dir(&folder).map_err(|error| format!("{}: {error}", folder.display()))? {
            let entry = entry.map_err(|error| format!("{}: {error}", folder.display()))?;
            let other = entry.file_name().to_string_lossy().to_string();
            if other.starts_with(&name) {
                // It has its whole length from the start. What counts is what the disk holds of it.
                here = here.saturating_add(entry.metadata().map_or(0, |about| about.blocks().saturating_mul(512)));
            } else if other.starts_with(SHARED) {
                fs::remove_file(entry.path()).map_err(|error| format!("{}: {error}", entry.path().display()))?;
            }
        }
        // The disk belongs to all sites. What is here of the file already takes no more room.
        crate::deploykey::room::check(site, size.saturating_sub(here), self.limits).map_err(|failure| failure.message)?;
        let to = folder.join(name);
        // Not `most`: the room was looked at for the size that was named.
        peer.fetch(&id, &to, size, deadline).map_err(|why| why.to_string())?;
        Ok((id, to))
    }

    /// Takes a signed file into the site as a push is taken, when the site is still the one that the file was asked for, and the file is the version that was named.
    fn take(&self, site: &Store, file: &Path, named: u64, publisher: [u8; 32], now: u64) -> Result<String, Failure> {
        if !site.root().is_dir() {
            return Err(Failure::new(exit::REFUSED, "site-gone", "the site was taken away while the file was on its way"));
        }
        let said = crate::push::version_in(file, self.limits);
        // Else a server could name a high number, give an old version, and do that again at every look.
        if let Some((other, _)) = said.filter(|(version, _)| *version != named) {
            return Err(Failure::new(exit::REFUSED, "other-version", format!("it is version {other}")));
        }
        // In the mode auto a version is live as soon as it is taken, and a server that a stranger took over still has the one that went.
        let gone = site.site_name().and_then(|host| released::held(&self.store, &host)).filter(|release| release.percent == 0).map(|release| release.new);
        let auto = || crate::plan::Plan::load(site).is_ok_and(|plan| plan.mode == crate::plan::Mode::Auto);
        if gone.is_some() && auto() && said.map(|(_, root)| root) == gone {
            return Err(Failure::new(exit::REFUSED, "taken-back", "the owner took this version back"));
        }
        crate::push::accept_from_peer(site, self.limits, now, file, publisher).map(|accepted| crate::push::describe(&accepted))
    }

    /// The certificates that this server lacks, or that end later on another one: from the server whose certificate ends last.
    fn certificates(&self, heard: &[Heard<'_>], now: u64) -> Vec<String> {
        let mut lines = Vec::new();
        let mut offers: Vec<(&str, u64, &dyn Partner)> = Vec::new();
        for told in heard {
            for (host, leaf) in told.told.iter().take(MOST_SITES_TOLD).filter_map(|line| certshare::read_out_line(line)).filter(|(host, _)| valid_site_name(host) && self.is_shared(host)) {
                let noted = self.store.site(host).and_then(|site| crate::cert_out::hear(&site, host, &leaf, self.limits, now));
                lines.extend(noted.err().map(|failure| format!("{host}: what {} says about the key of the certificate is not written down: {}", told.peer.name(), failure.message)));
            }
            let named = told.told.iter().take(MOST_SITES_TOLD).filter_map(|line| certshare::read_line(line));
            offers.extend(named.filter(|(host, digest, end)| valid_site_name(host) && self.is_shared(host) && certshare::wants(self.store, host, self.list, digest, *end, now)).map(|(host, _, end)| (host, end, told.peer)));
        }
        offers.sort_by(|left, right| right.1.cmp(&left.1));
        let mut done: Vec<&str> = Vec::new();
        let mut asked: Vec<(&str, &str)> = Vec::new();
        // Each server has its own time: one that names a certificate that ends late and is slow holds up nobody but itself.
        let mut spent: Vec<(&str, Duration)> = Vec::new();
        for (host, _, peer) in offers {
            if done.contains(&host) || asked.contains(&(host, peer.id())) || spent_by(&spent, peer.id()) > self.each {
                continue;
            }
            asked.push((host, peer.id()));
            let since = Instant::now();
            let answer = peer.ask(&format!("certificate {host}"), certshare::most_bytes(self.limits), PEER_TIME);
            spent.push((peer.id(), since.elapsed()));
            let Ok(bytes) = answer else { continue };
            match certshare::take(self.store, host, self.list, &bytes, self.limits, now) {
                Ok(shared) => {
                    done.push(host);
                    match shared {
                        certshare::Shared::Taken(line) => lines.push(format!("{line}, from {}", peer.name())),
                        certshare::Shared::OursIsAsGood => {}
                    }
                }
                // The next server that has one is asked.
                Err(failure) => lines.extend(netsite::say_once(self.store, host, format!("{host}: the certificate of {} is refused: {}", peer.name(), failure.message))),
            }
        }
        lines
    }

    /// Asks for the pauses, and takes those that were said after the ones held here.
    fn pauses(&self, peer: &dyn Partner, now: u64) -> Vec<String> {
        let Ok(text) = peer.ask("pauses", MOST_LIVE_BYTES, PEER_TIME) else { return Vec::new() };
        let (text, here, since) = (String::from_utf8_lossy(&text).to_string(), self.store.site_names(), Instant::now());
        let mut lines = Vec::new();
        let mut asked: Vec<&str> = Vec::new();
        for (host, issued) in text.lines().take(released::MOST_RELEASES).filter_map(|line| line.split_once(' ')) {
            let Ok(issued) = issued.parse::<u64>() else { continue };
            let old = issued < released::marks(&self.store, host).take;
            if old || asked.contains(&host) || !here.iter().any(|name| name == host) || crate::pause::held_in(&self.store, self.list, host).is_some_and(|held| held.issued >= issued) {
                continue;
            }
            if since.elapsed() > self.each {
                break;
            }
            asked.push(host);
            let Ok(bytes) = peer.ask(&format!("pause {host}"), crate::pause::MAX_BYTES as u64, PEER_TIME) else { continue };
            match text_of(&bytes).and_then(|text| crate::pause::accept(self.store, &text, now).map_err(|failure| failure.message)) {
                Ok(Some(pause)) => lines.push(format!("{}, heard from {}", crate::pause::line(&pause), peer.name())),
                Ok(None) => {}
                Err(why) => lines.push(format!("{host}: the pause that {} names is refused: {why}", peer.name())),
            }
        }
        lines
    }

    /// Asks for the releases, and takes those that are newer than the ones held here. Each site once, and nothing more when the time of the server is over.
    fn releases(&self, peer: &dyn Partner, shut: &[String], since: Instant, now: u64, released: &mut Vec<String>) -> Vec<String> {
        let Ok(text) = peer.ask("releases", MOST_LIVE_BYTES, PEER_TIME) else { return Vec::new() };
        let text = String::from_utf8_lossy(&text).to_string();
        let here = self.store.site_names();
        let mut lines = Vec::new();
        let mut asked: Vec<&str> = Vec::new();
        // One line for all that is refused, whatever the server sends.
        let mut refused: Vec<String> = Vec::new();
        for line in text.lines().take(released::MOST_RELEASES) {
            let Some((host, issued, database)) = released::read_line(line) else { continue };
            // One that is too old to be taken is not asked for at every look.
            let too_old = now > issued.saturating_add(self.limits.record_days.saturating_mul(86_400));
            if too_old || asked.contains(&host) || shut.iter().any(|name| name == host) || !here.iter().any(|name| name == host) {
                continue;
            }
            if issued < released::marks(&self.store, host).take || released::held(&self.store, host).is_some_and(|held| held.issued >= issued) {
                self.note_database(host, issued, database, &mut lines);
                continue;
            }
            if since.elapsed() > self.each {
                lines.push(self.over(peer, "its other releases wait for the next look"));
                break;
            }
            asked.push(host);
            let Ok(bytes) = peer.ask(&format!("release {host}"), released::MAX_RELEASE_BYTES as u64, PEER_TIME) else { continue };
            let taken = text_of(&bytes).and_then(|text| released::accept(self.store, &text, now, self.limits.record_days).map_err(|failure| failure.message));
            self.note_database(host, issued, database, &mut lines);
            match taken {
                // It named a later one and handed over the one that is here: there is no news, whatever it names in the next look.
                Ok(released::Taken::Same(_)) => {}
                Ok(taken) => {
                    lines.push(format!("{}, from {}", taken.line(), peer.name()));
                    released.push(taken.release().host.clone());
                }
                Err(why) => refused.push(format!("{host}: {why}")),
            }
        }
        if let Some(first) = refused.first() {
            lines.push(format!("releases of {} that are refused: {}. {first}", peer.name(), refused.len()));
        }
        lines
    }

    /// Remembers what a server says about the database of `host` beside its release.
    fn note_database(&self, host: &str, issued: u64, database: released::Database, lines: &mut Vec<String>) {
        match database {
            released::Database::OnAFile => {}
            released::Database::NotOnAFile => {
                if let Err(failure) = released::note_address(self.store, host, issued) {
                    lines.push(format!("{host}: that its database is at an address was not kept: {}", failure.message));
                }
            }
        }
    }

    /// Asks for the deploy keys of the sites where the other server holds something else than this one, and takes the newer lists. Gives the tickets of
    /// the versions that it has. Each site once.
    fn deploy_lists(&self, told: &Heard<'_>, shut: &[&str], now: u64, spoke: &mut dyn FnMut(&str), lines: &mut Vec<String>) -> Vec<Signed> {
        let (peer, since) = (told.peer, Instant::now());
        let here = self.store.site_names();
        let mut asked: Vec<&str> = Vec::new();
        let mut tickets = Vec::new();
        for line in &told.told {
            let Some((host, digest)) = line.strip_prefix("deploys ").and_then(|rest| rest.split_once(' ')) else { continue };
            if asked.contains(&host) || shut.contains(&host) || !here.iter().any(|name| name == host) || !self.is_shared(host) {
                continue;
            }
            let Ok(site) = self.store.site(host) else { continue };
            asked.push(host);
            if crate::deploykey::share::export(&site, self.own, now).is_some_and(|ours| crate::deploykey::share::digest(&ours) == digest) {
                spoke(host);
                continue;
            }
            if since.elapsed() > self.each {
                lines.push(self.over(peer, "its other deploy keys wait for the next look"));
                break;
            }
            let Ok(bytes) = peer.ask(&format!("deploys {host}"), crate::deploykey::share::MOST_BYTES, FILE_TIME) else { continue };
            match crate::deploykey::share::take(self.store, host, &bytes, self.limits, now) {
                Ok((said, found)) => {
                    spoke(host);
                    lines.extend(said.into_iter().map(|line| format!("{line} (from {})", peer.name())));
                    tickets.extend(found);
                }
                Err(failure) => lines.push(format!("deploy keys of {host}: what {} gave is refused: {}", peer.name(), failure.message)),
            }
        }
        tickets
    }

    /// Fetches the versions of deploy keys that this server wants.
    fn deploy_versions(&self, peer: &dyn Partner, tickets: &[Signed], now: u64) -> Vec<String> {
        let (mut lines, since) = (Vec::new(), Instant::now());
        for signed in tickets {
            let (host, version) = (signed.ticket.site.as_str(), signed.ticket.version);
            // The owner may have taken it away since its tickets came.
            let Some(site) = self.store.site(host).ok().filter(|_| self.is_shared(host)) else { continue };
            match crate::deploykey::share::wants(&site, signed, now) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(failure) => {
                    lines.push(format!("{host}: the versions of deploy keys are not looked at: {}", failure.message));
                    continue;
                }
            }
            if since.elapsed() > self.each {
                lines.push(self.over(peer, "its other versions of deploy keys wait for the next look"));
                break;
            }
            if let Err(failure) = crate::deploykey::share::fits(&site, signed, self.limits, now) {
                lines.push(format!("{host}: version {version} of {}, uploaded with a deploy key, is not fetched: {}", peer.name(), failure.message));
                continue;
            }
            let most = signed.ticket.bytes.min(self.limits.sdt.container_bytes);
            let line = match self.bring(peer, &format!("build {host} {}", hex(&signed.ticket.build)), &site, most, &|_| false) {
                Err(NotBrought::Why(why)) => format!("did not come: {why}"),
                Err(NotBrought::RefusedBefore) => continue,
                Ok((_, file)) => match crate::deploykey::share::take_package(&site, &file, signed, self.limits, now) {
                    Ok(words) => words,
                    Err(failure) => format!("is refused: {}", failure.message),
                },
            };
            lines.push(format!("{host}: version {version} of {}, uploaded with a deploy key: {line}", peer.name()));
        }
        lines
    }

    /// Asks for the access settings, sign-outs and passkeys of a site when their digest is not the one of this server. The error is a line
    /// for the log: this server does not know who may see the site by the word of that server.
    fn access(&self, peer: &dyn Partner, host: &str, digest: &str, now: u64) -> Result<Vec<String>, String> {
        if !self.store.site_names().iter().any(|name| name == host) || !self.is_shared(host) {
            return Ok(Vec::new());
        }
        let ours = self.store.site(host).ok().and_then(|site| crate::visitor::share::export(&site, self.own, now)).map(|bytes| crate::visitor::share::digest(&bytes));
        if ours.as_deref() == Some(digest) {
            return Ok(Vec::new());
        }
        let bytes = peer.ask(&format!("access {host}"), crate::visitor::share::MOST_BYTES, FILE_TIME).map_err(|why| format!("access of {host}: {} did not answer: {why}", peer.name()))?;
        match crate::visitor::share::take(self.store, host, &bytes, now) {
            Ok(taken) => Ok(taken.into_iter().map(|line| format!("{line} (from {})", peer.name())).collect()),
            Err(failure) => Err(format!("access of {host}: what {} gave is refused: {}", peer.name(), failure.message)),
        }
    }
}

#[cfg(test)]
#[path = "takes_test.rs"]
pub(crate) mod tests;

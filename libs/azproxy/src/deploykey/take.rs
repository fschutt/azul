//! What a server does with the upload of a deploy key, whether it came through the door ([`super::door`]) or from another server of the site
//! ([`super::share`]). The files of a site, in `sites/HOST/deploy/`:
//!
//! * `keys.txt`: the signed list ([`super::list`]).
//! * `tickets/`: the signed tickets of what is here: the previews that are open, the versions that wait for a person, the live one. A ticket
//!   whose key was stopped is gone with the next look, and its preview with it.
//! * `let.txt`: what the owner let on the site last: the root of that version and what it asks for.
//! * `previews.txt`: the previews of the keys, in the form of the plan. They are beside the plan of the owner and not in it: they take no
//!   place of his, and a build that only a key named is never one that the owner named.
//! * `uses.txt`: the uploads of the last day, and the last one of each key.
//!
//! **What may go live.** A version of a key asks for nothing that the owner did not let on the site ([`let_by_owner`]). What the owner let is
//! a version that came another way than by a key, a version of a key that he let live by name (`azproxy deploy-key approve`), or one that a
//! rollout of his names. It is never the live version of a key, so many small steps get no further than one.
//!
//! **The way back is the owner's.** A number that was live here once is over for every key ([`Store::floor`]), and a build that the owner took back
//! is over on every server that has his word for it, also on one that never had it live: neither another server, nor a yes of before, nor whoever
//! kept the ticket brings that version back.
//!
//! **A number is one build.** The programs of an app go by the number of their version, so a key gets no number that another build here has, and
//! a version of the owner takes the place of a preview with its number ([`make_room`]).
//!
//! **What a preview reaches.** The program of an app and the functions of a site work with its secrets and its data, for a preview too. And a
//! preview is on the address of the site: its script has the session of whoever opens it. So a preview is for keys that may go live when it, or
//! what the owner let on the site, runs a program there, or when visitors sign in there.

use std::{
    fs,
    net::IpAddr,
    path::{Path, PathBuf},
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::{
    asks::{self, Asks, Group},
    sdtfile::{self, OpenOptions, SdtFile},
    sitemeta::SiteMeta,
    source::ReadAt,
    text::{hex, unhex},
    FileSource, Limits as SdtLimits,
};

use super::{
    list::{self, Key, Keys},
    short,
    ticket::{self, Do, Signed},
};
use crate::{
    adopt::{lock_adoption, Adopter, Already, Outcome},
    app_database::Holds,
    limits::Limits,
    plan::{Grant, Plan, MAX_GRANTS},
    site::Live,
    status::Seen,
    store::{live_of, Store, SIGNED_FILE},
    visitor::access,
};

/// The file in the folder of a version that a key brought: the id of the key, and what the version is for.
pub static KEY_FILE: &str = "deploy-key.txt";
/// The first line of `uses.txt`.
const USES_HEADER: &str = "azproxy-deploy-uses 1";
/// The most uploads of a key in 24 hours.
pub const MOST_USES: usize = 200;
/// How far the number of an upload may be above the next one: another server of the site may have had more previews. A key cannot use the
/// numbers up that the owner needs.
pub const NUMBER_ROOM: u64 = 1_000;
/// The versions that wait for a person at the same moment: the last ones.
pub const MOST_WAITING: usize = 4;
/// The seconds a ticket without its version stays: the version is on its way.
const GRACE_SECONDS: u64 = 3_600;
const DAY: u64 = 86_400;
const MAX_FILE_BYTES: u64 = 1024 * 1024;

fn failure(code: &'static str, words: impl Into<String>) -> Failure {
    Failure::new(exit::REFUSED, code, words)
}

fn tickets_dir(site: &Store) -> PathBuf {
    list::dir(site).join("tickets")
}

/// The previews of the keys, as a plan that has nothing else.
#[must_use]
pub fn previews_file(site: &Store) -> PathBuf {
    list::dir(site).join("previews.txt")
}

/// Whether the version in the folder `version` came with a key. When the disk does not say it, it did: such a version may do less than one of the owner.
#[must_use]
pub fn is_of_key(version: &Path) -> bool {
    version.join(KEY_FILE).try_exists().unwrap_or(true)
}

/// What [`KEY_FILE`] says of a version that `signed` brought: a line for each thing that it was taken for.
#[must_use]
pub(crate) fn mark(signed: &Signed) -> String {
    format!("{} {}\n", hex(&signed.key), signed.ticket.what.word())
}

/// Whether the version in the folder `version` was taken for one of `whats` from the key that signed `signed`. A ticket alone opens nothing.
fn was_taken_for(version: &Path, signed: &Signed, whats: &[Do]) -> bool {
    let text = Store::read_text(&version.join(KEY_FILE)).unwrap_or_default();
    whats.iter().any(|what| text.lines().any(|line| line == format!("{} {}", hex(&signed.key), what.word())))
}

/// Adds what the version in the folder `version` was taken for now: the same package may come for a preview first and for live later.
pub(crate) fn add_mark(version: &Path, signed: &Signed, what: Do) -> Result<(), Failure> {
    if was_taken_for(version, signed, &[what]) {
        return Ok(());
    }
    let text = Store::read_text(&version.join(KEY_FILE)).unwrap_or_default();
    perm::write_file(&version.join(KEY_FILE), format!("{text}{} {}\n", hex(&signed.key), what.word()).as_bytes(), 0o600, true)
}

/// Whether the version in the folder `version` came with a key and was never for every visitor: a preview, or one that waits for a person. It is
/// no version that a site goes on to or back to.
#[must_use]
pub fn is_beside(version: &Path) -> bool {
    let file = version.join(KEY_FILE);
    file.try_exists().unwrap_or(true) && !Store::read_text(&file).is_ok_and(|text| text.lines().any(|line| line.ends_with(" live")))
}

/// The names of the versions that a site goes on to or back to: without the ones that are beside it ([`is_beside`]), and without the ones of a key
/// that is stopped, unless that one is live.
#[must_use]
pub fn versions_of_the_site(site: &Store, now: u64) -> Vec<String> {
    let live = live_of(site).map(|(_, name)| name);
    let keys = list::held(site, now).ok().flatten();
    let good = |name: &String| {
        let dir = site.versions_dir().join(name);
        !is_beside(&dir) && key_that_brought(&dir).is_none_or(|id| keys.as_ref().is_some_and(|keys| keys.key(&id).is_some()))
    };
    site.versions().into_iter().filter(|name| Some(name) == live.as_ref() || good(name)).collect()
}

/// The key that brought the version in the folder `version`.
#[must_use]
pub fn key_that_brought(version: &Path) -> Option<[u8; 32]> {
    unhex(Store::read_text(&version.join(KEY_FILE)).ok()?.split(' ').next()?)
}

/// Whether the owner took the build back: his rollout, or his release for the network, gives everybody another one in its place.
fn was_taken_back(site: &Store, build: &[u8; 32]) -> Result<bool, Failure> {
    let planned = Plan::load(site)?.rollout.is_some_and(|rollout| rollout.percent == 0 && rollout.new == *build);
    let released = site.site_name().and_then(|host| crate::released::held(site, &host)).is_some_and(|release| release.percent == 0 && release.new == *build);
    Ok(planned || released)
}

/// Before a version of the owner with this number is put into its place: a preview of a key, or a version that waits, which has the same number
/// goes away. The lock of the adoption is held.
pub(crate) fn make_room(site: &Store, version: u64, build: &[u8; 32]) -> Result<(), Failure> {
    for name in site.versions() {
        let dir = site.versions_dir().join(&name);
        let Some((number, root)) = name.split_once('-') else { continue };
        if number.parse() != Ok(version) || root == hex(build) || !is_beside(&dir) {
            continue;
        }
        let open: Vec<Grant> = grants(site).into_iter().filter(|grant| hex(&grant.root) != root).collect();
        write_previews(site, &open)?;
        for signed in tickets(site).iter().filter(|signed| hex(&signed.ticket.build) == root) {
            let _ = fs::remove_file(tickets_dir(site).join(signed.file_name()));
        }
        fs::remove_dir_all(&dir).map_err(|error| Failure::io(&dir.display().to_string(), &error))?;
    }
    Ok(())
}

/// Why a version that goes live at once cannot do so now: the owner gives a share of the visitors another one.
fn share_is_on(plan: &Plan) -> Option<String> {
    let percent = plan.rollout.as_ref().map(|rollout| rollout.percent).filter(|percent| (1..100).contains(percent))?;
    Some(format!("{percent} percent of the visitors get a new version, and the owner finishes that first (deploy-share-on)"))
}

/// Makes the version `name` the live one of a site in any mode. What a finished rollout said is what is live, so it goes with that. The lock of the
/// adoption is held.
pub(crate) fn put_live(site: &Store, name: &str) -> Result<(), Failure> {
    Plan::update(site, |plan| {
        if let Some(why) = share_is_on(plan) {
            return Err(failure("refused", why));
        }
        site.set_current(name)?;
        plan.rollout = None;
        site.note_waits(None)?;
        Ok(())
    })
}

/// The previews that the keys of the site have open. A file that cannot be read is none: a preview that is lost is made again.
#[must_use]
pub fn grants(site: &Store) -> Vec<Grant> {
    let file = previews_file(site);
    if !file.is_file() {
        return Vec::new();
    }
    Store::read_text(&file).ok().and_then(|text| Plan::parse(&text).ok()).map(|plan| plan.grants).unwrap_or_default()
}

/// Every ticket of the site, the newest first.
#[must_use]
pub fn tickets(site: &Store) -> Vec<Signed> {
    let read = |path: PathBuf| perm::read_capped(&path, ticket::MAX_BYTES as u64).ok().and_then(|bytes| String::from_utf8(bytes).ok()).and_then(|text| ticket::read(&text).ok());
    let mut found: Vec<Signed> = fs::read_dir(tickets_dir(site)).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|kind| kind == "txt")).take(256).filter_map(read).collect();
    found.sort_by(|a, b| (b.ticket.issued, &b.text).cmp(&(a.ticket.issued, &a.text)));
    found
}

/// The roots of the versions that the keys need on the disk: the open previews, what waits for a person, and the version that the owner let last,
/// which a server that was off needs before the ones that came after it.
#[must_use]
pub fn needed(site: &Store) -> Vec<[u8; 32]> {
    if !tickets_dir(site).is_dir() {
        return Vec::new();
    }
    let waiting = tickets(site).into_iter().filter(|signed| signed.ticket.what == Do::Ask).map(|signed| signed.ticket.build);
    grants(site).into_iter().map(|grant| grant.root).chain(waiting).chain(let_root(site)).collect()
}

/// The version that this server offers the others as the publisher's: the live one, or the last one of the owner while a deploy key's is live.
#[must_use]
pub fn of_owner(site: &Store) -> Option<(u64, String)> {
    let (version, name) = live_of(site)?;
    if !is_of_key(&site.versions_dir().join(&name)) {
        return Some((version, name));
    }
    let dir = site.version_dir(&let_root(site)?).filter(|dir| !is_of_key(dir))?;
    let name = dir.file_name()?.to_str()?.to_string();
    Some((name.split_once('-')?.0.parse().ok()?, name))
}

/// The key of `keys` that `signed` is of, when it may ask for this. The end of a key counts by the time of the ticket, so that what a server
/// took in time is taken by the others later; the door asks for a ticket of now.
///
/// # Errors
///
/// `deploy-stopped`, `deploy-ended` or `deploy-may-not`, in words for whoever has the key.
pub fn key_of<'a>(keys: &'a Keys, signed: &Signed) -> Result<&'a Key, Failure> {
    let key = keys.key(&signed.key).ok_or_else(|| failure("deploy-stopped", "this deploy key is stopped, or it was never one of this site"))?;
    if signed.ticket.issued >= key.until {
        return Err(failure("deploy-ended", format!("the deploy key {} ended on {}: make a new one (azproxy deploy-key create)", key.name, crate::http::http_date(key.until))));
    }
    if !key.may.allows(signed.ticket.what) {
        return Err(failure("deploy-may-not", format!("the deploy key {} may {}, and this upload is for {}", key.name, key.may.word(), signed.ticket.what.word())));
    }
    Ok(key)
}

/// Whether a program of the site runs on the server.
fn runs_on_server(meta: &SiteMeta) -> bool {
    meta.run.is_some() || !meta.web.functions.is_empty()
}

/// Whether the live version leaves something in the browsers of its visitors that its worker answers from ([`crate::webclient`]). A preview is on
/// the same address: a script of it could write there, and would still answer when the preview and its key are over.
fn stays_in_browsers(site: &Store, limits: &SdtLimits) -> bool {
    let Ok(Some(dir)) = site.current() else { return false };
    let options = OpenOptions { limits: limits.clone(), program_version: env!("CARGO_PKG_VERSION").to_string(), publisher: None };
    let meta = FileSource::open(&dir.join(SIGNED_FILE)).ok().and_then(|source| sdtfile::open(&source, &options).ok()).map(|file| file.meta);
    meta.is_none_or(|meta| keeps_in_browsers(&meta))
}

fn keeps_in_browsers(meta: &SiteMeta) -> bool {
    meta.web.app || meta.web.php_in_browser()
}

/// Whether visitors have something on the site that a script of a preview would reach: a program of what the owner let there, an app that runs in
/// their browser, or a sign-in.
fn acts_for_visitors(site: &Store, approved: &Asks, limits: &SdtLimits, now: u64) -> bool {
    let program = approved.of_group(Group::App).any(|ask| matches!(ask.word(0), "program" | "module" | "command" | "function" | "browser")) || approved.of_group(Group::Secret).next().is_some();
    let sign_in = match access::held(site, now) {
        Ok(None) => access::is_marked(site),
        Ok(Some(held)) => held.settings.mode != access::Mode::Anonymous,
        Err(_) => true,
    };
    program || sign_in || stays_in_browsers(site, limits)
}

fn let_file(site: &Store) -> PathBuf {
    list::dir(site).join("let.txt")
}

/// What `let.txt` holds.
fn kept_let(site: &Store) -> Option<([u8; 32], Asks)> {
    let text = String::from_utf8(perm::read_capped(&let_file(site), asks::MAX_TEXT_BYTES as u64 + 128).ok()?).ok()?;
    let (first, rest) = text.split_once('\n')?;
    Some((unhex(first.strip_prefix("build ")?)?, Asks::from_text(rest).ok()?))
}

/// The root of the version that the owner let last.
fn let_root(site: &Store) -> Option<[u8; 32]> {
    use std::io::{BufRead, BufReader, Read};
    let mut first = String::new();
    BufReader::new(fs::File::open(let_file(site)).ok()?.take(128)).read_line(&mut first).ok()?;
    unhex(first.trim_end().strip_prefix("build ")?)
}

/// What the owner let on the site: what the version asks for that he put there last. The live version is looked at first, and when it is his, it
/// is kept as the measure for the versions of the keys after it. `None` when there never was one that can be read.
///
/// # Errors
///
/// An IO failure (74), a plan that is damaged (78).
pub fn let_by_owner(site: &Store, keys: &Keys, limits: &SdtLimits) -> Result<Option<Asks>, Failure> {
    let kept = kept_let(site);
    let plan = Plan::load(site)?;
    // A rollout is the word of the owner from the moment it is in the plan; the loop of the site makes it the live version a moment later.
    let rolled = plan.rollout.as_ref().and_then(|rollout| if rollout.percent == 100 { Some(rollout.new) } else { rollout.old }).and_then(|root| site.version_dir(&root));
    let Some(dir) = rolled.map_or_else(|| site.current(), |dir| Ok(Some(dir)))? else { return Ok(kept.map(|(_, asks)| asks)) };
    let Ok(live) = Live::read(&dir) else { return Ok(kept.map(|(_, asks)| asks)) };
    let named = keys.yes_to(&live.root).is_some() || plan.rolls(&live.root);
    if kept.as_ref().is_some_and(|(root, _)| *root == live.root) || (is_of_key(&dir) && !named) {
        return Ok(kept.map(|(_, asks)| asks));
    }
    let read = || -> Option<Asks> {
        let source = FileSource::open(&dir.join(SIGNED_FILE)).ok()?;
        let options = OpenOptions { limits: limits.clone(), program_version: env!("CARGO_PKG_VERSION").to_string(), publisher: None };
        let file = sdtfile::open(&source, &options).ok().filter(|file| file.build_id == live.root)?;
        asks::of(&file, &source).ok()
    };
    // A newer version of the owner that cannot be read is no reason to go on with what he let before it.
    let Some(asks) = read() else { return Ok(None) };
    perm::make_private_dir(&list::dir(site))?;
    perm::write_file(&let_file(site), format!("build {}\n{}", hex(&live.root), asks.to_text()).as_bytes(), 0o600, true)?;
    Ok(Some(asks))
}

/// Whether the file that came with the ticket `signed` may go on the site. The inner error is the sentence that says why not.
///
/// # Errors
///
/// A failure of the disk, or a list of keys that is damaged.
pub(crate) fn admits<R: ReadAt + ?Sized>(site: &Store, file: &SdtFile, source: &R, signed: &Signed, limits: &SdtLimits, now: u64) -> Result<Result<(), String>, Failure> {
    let Some(keys) = list::held(site, now)? else { return Ok(Err("this site has no deploy keys (deploy-stopped)".to_string())) };
    let key = match key_of(&keys, signed) {
        Ok(key) => key,
        Err(refusal) => return Ok(Err(format!("{} ({})", refusal.message, refusal.code))),
    };
    let ticket = &signed.ticket;
    let version = file.meta.generated.as_ref().map_or(0, |generated| generated.version);
    if file.sig.publisher != signed.key || file.build_id != ticket.build || version != ticket.version {
        return Ok(Err("the file is not the one that the ticket names (deploy-other-file)".to_string()));
    }
    if ticket.what == Do::Preview && key.may != list::May::Live && runs_on_server(&file.meta) {
        return Ok(Err(format!("a preview of this site starts its program on the server, with the secrets and the data of the site: that takes a key that may go live, and {} may {} (deploy-app-preview)", key.name, key.may.word())));
    }
    if ticket.what == Do::Preview && key.previews == 0 {
        return Ok(Err(format!("the deploy key {} may have no previews (deploy-may-not)", key.name)));
    }
    if site.versions().iter().any(|name| name.split_once('-').is_some_and(|(number, root)| number.parse() == Ok(version) && root != hex(&ticket.build))) {
        return Ok(Err(format!("another version here has the number {version} (deploy-number-taken)")));
    }
    if ticket.what != Do::Preview && was_taken_back(site, &ticket.build)? {
        return Ok(Err(format!("the owner took version {version} back (deploy-behind)")));
    }
    let floor = site.floor()?;
    if ticket.what != Do::Preview && version <= floor {
        return Ok(Err(format!("version {version} is not above {floor}, which was live here already (deploy-behind)")));
    }
    if ticket.what == Do::Ask {
        return Ok(Ok(()));
    }
    if let Some(why) = share_is_on(&Plan::load(site)?).filter(|_| ticket.what == Do::Live) {
        return Ok(Err(why));
    }
    let Some(approved) = let_by_owner(site, &keys, limits)? else {
        return Ok(Err("the server has no version of the owner to compare with: put one there yourself (azproxy deploy FOLDER), and the key can go on from it (deploy-nothing-let)".to_string()));
    };
    if ticket.what == Do::Preview && key.may != list::May::Live && acts_for_visitors(site, &approved, limits, now) {
        return Ok(Err(format!("a preview is on the address of the site, and visitors have a sign-in or an app there: that takes a key that may go live, and {} may {} (deploy-app-preview)", key.name, key.may.word())));
    }
    let wanted = match asks::of(file, source) {
        Ok(wanted) => wanted,
        Err(error) => return Ok(Err(format!("{} ({})", error.detail, error.code))),
    };
    let new = wanted.new_over(&approved);
    if new.is_empty() {
        return Ok(Ok(()));
    }
    Ok(Err(format!("version {version} asks for something new, and a deploy key does not decide that: {}. Put it there yourself, or send it with --ask (deploy-asks-new)", crate::approval::named(&new))))
}

/// What became of an upload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Done {
    Live,
    Preview,
    /// It waits for a person.
    Waits,
    /// It is the live version already.
    Same,
}

impl Done {
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Done::Live => "live",
            Done::Preview => "preview",
            Done::Waits => "waits",
            Done::Same => "same",
        }
    }

    /// `None` for a word that this program does not know.
    #[must_use]
    pub fn of_word(word: &str) -> Option<Done> {
        [Done::Live, Done::Preview, Done::Waits, Done::Same].into_iter().find(|done| done.word() == word)
    }
}

/// Whether the server of an upload answers with what became of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    Now,
    /// It makes the pages of the version and then answers with it.
    Prepares,
    /// It did not answer with it within the wait.
    Soon,
    /// No server runs for the site.
    NoServer,
}

impl Shown {
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Shown::Now => "now",
            Shown::Prepares => "prepares",
            Shown::Soon => "soon",
            Shown::NoServer => "no-server",
        }
    }

    /// `None` for a word that this program does not know.
    #[must_use]
    pub fn of_word(word: &str) -> Option<Shown> {
        [Shown::Now, Shown::Prepares, Shown::Soon, Shown::NoServer].into_iter().find(|shown| shown.word() == word)
    }
}

fn write_ticket(site: &Store, signed: &Signed) -> Result<PathBuf, Failure> {
    perm::make_private_dir(&list::dir(site))?;
    perm::make_private_dir(&tickets_dir(site))?;
    let path = tickets_dir(site).join(signed.file_name());
    perm::write_file(&path, signed.text.as_bytes(), 0o600, true)?;
    Ok(path)
}

/// Takes the package `file` that came with `signed` into the site, by the rules of [`crate::adopt`] and of [`admits`]. The signature of the
/// ticket was checked.
///
/// # Errors
///
/// `refused` (2) with the sentence that says why, and the failures of the disk.
pub fn take_in(site: &Store, limits: &Limits, now: u64, file: &Path, signed: &Signed) -> Result<Done, Failure> {
    if Store::is_there(&site.place_file())? {
        return Err(failure("refused", "this site follows a link and takes no upload (deploy-follows)"));
    }
    let current = site.current()?.and_then(|dir| Live::read(&dir).ok());
    let size = fs::metadata(file).map_err(|error| Failure::io(&file.display().to_string(), &error))?.len();
    let adopter = Adopter { store: site, limits, publisher: Some(signed.key), what: "the upload", remember: false, stage: false, now, already: Already::NotKnown, key: Some(signed) };
    let outcome = adopter.adopt(file, &Seen { size, etag: None, modified: None }, current.as_ref());
    let done = match (outcome, signed.ticket.what) {
        (Ok(Outcome::Switched(version)), _) => {
            let status = crate::status::Status { checked: now, state: crate::status::State::Serving, version: version.version, root: Some(version.root), note: format!("version {} is live (uploaded with a deploy key)", version.version) };
            let _ = status.save(site);
            Ok(Done::Live)
        }
        (Ok(Outcome::Staged(_)), Do::Preview) | (Ok(Outcome::Unchanged), Do::Preview) => Ok(Done::Preview),
        (Ok(Outcome::Staged(_)), _) => Ok(Done::Waits),
        (Ok(Outcome::Unchanged), _) => Ok(Done::Same),
        (Ok(Outcome::Refused(why)), _) => Err(failure("refused", why)),
        (Ok(_), _) => Err(Failure::new(exit::FAILED, "upload", "the file could not be read as a whole")),
        (Err(error), _) => Err(error),
    };
    // Only now: a ticket is for something that was taken, and the folder of the version says for what.
    if done.is_ok() {
        write_ticket(site, signed)?;
    }
    // The previews and what waits are put in order now; what is said about it is said again by the loop of the site.
    let _ = settle(site, limits, now);
    done
}

/// Brings the files of the keys in line with the list: takes away the tickets that are over, writes the previews, and makes a version live that
/// waited for the yes of the owner. One line for each version that went live or could not.
pub fn settle(site: &Store, limits: &Limits, now: u64) -> Vec<String> {
    settle_now(site, limits, now).unwrap_or_else(|failure| vec![format!("the deploy keys are not looked at: {}", failure.message)])
}

/// [`settle`] for a command of the owner, which says that the previews of a stopped key are closed.
///
/// # Errors
///
/// The files were not brought in line: the loop of the site tries it again.
pub fn settle_now(site: &Store, limits: &Limits, now: u64) -> Result<Vec<String>, Failure> {
    if !list::dir(site).is_dir() {
        // A site without deploy keys has files from the other servers of its network.
        clean_incoming(site);
        return Ok(Vec::new());
    }
    settle_all(site, limits, now)
}

fn settle_all(site: &Store, limits: &Limits, now: u64) -> Result<Vec<String>, Failure> {
    let folder = list::dir(site);
    let _held = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&folder.join("settle"))).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))?;
    let mut lines = Vec::new();
    let keys = match list::held(site, now) {
        Ok(keys) => keys,
        // No key works and no preview is shown until the list is good again; the tickets stay for that.
        Err(refusal) => {
            write_previews(site, &[])?;
            return Err(refusal);
        }
    };
    let all = tickets(site);
    if let Some(keys) = &keys {
        lines.extend(all.iter().filter_map(|signed| let_live(site, keys, signed, limits, now).unwrap_or_else(|failure| Some(format!("version {} of a deploy key is not made live: {}", signed.ticket.version, failure.message)))));
    }
    let live = site.current()?.and_then(|dir| Live::read(&dir).ok());
    // The measure goes with the live version: after a rollback it is the one that the owner went back to.
    if let (Some(keys), Some(live)) = (keys.as_ref().filter(|keys| !keys.keys.is_empty()), &live) {
        if let_root(site) != Some(live.root) {
            let _ = let_by_owner(site, keys, &limits.sdt)?;
        }
    }
    let measure = let_root(site);
    // What was live once does not wait any more.
    let top = site.floor()?.max(live.as_ref().map_or(0, |live| live.version));
    // A sign-in or an app that came after the preview closes it, as it would have refused it.
    let guarded = all.iter().any(|signed| signed.ticket.what == Do::Preview) && kept_let(site).is_none_or(|(_, asks)| acts_for_visitors(site, &asks, &limits.sdt, now));
    let mut open: Vec<Grant> = Vec::new();
    let mut of_key: Vec<[u8; 32]> = Vec::new();
    let mut waiting = 0usize;
    for signed in &all {
        let ticket = &signed.ticket;
        let folder = site.version_dir(&ticket.build);
        let here = folder.is_some();
        let taken_for = |whats: &[Do]| folder.as_ref().is_some_and(|dir| was_taken_for(dir, signed, whats));
        // A build that the owner took back waits for nobody and is handed to nobody.
        let back = ticket.what != Do::Preview && was_taken_back(site, &ticket.build)?;
        let is_live = live.as_ref().is_some_and(|live| live.root == ticket.build);
        let older = ticket.version <= top;
        let stays = match keys.as_ref().and_then(|keys| key_of(keys, signed).ok()) {
            None => false,
            Some(_) if back => false,
            Some(_) if !here && now > ticket.issued.saturating_add(GRACE_SECONDS) => false,
            Some(key) => match (ticket.what, &ticket.link) {
                (Do::Preview, Some(link)) if link.until > now && (key.may == list::May::Live || !guarded) => {
                    let mine = of_key.iter().filter(|id| **id == key.id).count() as u64;
                    let room = open.len() < MAX_GRANTS && mine < key.previews;
                    if room && taken_for(&[Do::Preview, Do::Live]) {
                        open.push(Grant { root: ticket.build, token: link.token, until: link.until });
                        of_key.push(key.id);
                    }
                    room
                }
                // What the owner let before the live version: a server that was off needs it first. After a rollback it is above the live one.
                (Do::Ask, _) if is_live || (measure == Some(ticket.build) && live.as_ref().is_some_and(|live| live.version >= ticket.version)) => true,
                (Do::Ask, _) if !older => {
                    waiting += 1;
                    waiting <= MOST_WAITING
                }
                (Do::Live, _) if is_live || !here => true,
                _ => false,
            },
        };
        if !stays {
            let _ = fs::remove_file(tickets_dir(site).join(signed.file_name()));
        }
    }
    write_previews(site, &open)?;
    clean_incoming(site);
    Ok(lines)
}

/// Takes away the packages of uploads, and the files from other servers, that did not come whole and that nobody has gone on with for a day.
fn clean_incoming(site: &Store) {
    for entry in fs::read_dir(site.incoming_dir()).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let old = entry.metadata().and_then(|meta| meta.modified()).ok().and_then(|time| time.elapsed().ok()).is_some_and(|age| age.as_secs() >= DAY);
        if old && (name.starts_with("upload-") || name.starts_with(crate::store::SHARED)) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn write_previews(site: &Store, open: &[Grant]) -> Result<(), Failure> {
    let path = previews_file(site);
    if open.is_empty() {
        return match fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(Failure::io(&path.display().to_string(), &error)),
            _ => Ok(()),
        };
    }
    let text = Plan { grants: open.to_vec(), ..Plan::default() }.to_text();
    if Store::read_text(&path).ok().as_deref() == Some(text.as_str()) {
        return Ok(());
    }
    perm::write_file(&path, text.as_bytes(), 0o600, true)
}

/// Makes the version of `signed` live when it waited for a person and the owner let it by name.
fn let_live(site: &Store, keys: &Keys, signed: &Signed, limits: &Limits, now: u64) -> Result<Option<String>, Failure> {
    let ticket = &signed.ticket;
    let Ok(key) = key_of(keys, signed) else { return Ok(None) };
    let (Do::Ask, Some(yes)) = (ticket.what, keys.yes_to(&ticket.build)) else { return Ok(None) };
    let Some(dir) = site.version_dir(&ticket.build).filter(|dir| was_taken_for(dir, signed, &[Do::Ask])) else { return Ok(None) };
    if site.version_number(&ticket.build) != Some(ticket.version) || was_taken_back(site, &ticket.build)? {
        return Ok(None);
    }
    let _lock = lock_adoption(site)?;
    let live = site.current()?.and_then(|dir| Live::read(&dir).ok());
    if live.is_some_and(|live| live.version >= ticket.version) || site.floor()? >= ticket.version {
        return Ok(None);
    }
    match crate::app_database::holds_version(site, &dir)? {
        Holds::Nothing => {}
        holds @ Holds::NoAddress { .. } => return Err(failure(crate::app_database::NEEDS_ONE, holds.to_string())),
    }
    // Only once, before it goes live: this reads the package.
    if asks_of(site, signed).is_none_or(|asks| asks_digest(&asks) != yes.asks) {
        return Err(failure("deploy-other-asks", "it asks for something else than what the owner was shown when he let it live"));
    }
    let name = dir.file_name().and_then(|name| name.to_str()).ok_or_else(|| Failure::config("version-folder", "a version has no folder name"))?;
    put_live(site, name)?;
    site.note_floor(ticket.version, false)?;
    // From here on it is a version like the others that were live.
    add_mark(&dir, signed, Do::Live)?;
    // From here on it is what the owner let.
    let _ = let_by_owner(site, keys, &limits.sdt)?;
    let number = ticket.version.to_string();
    crate::changes::note_or_say(site.base_root(), now, &crate::changes::Change { who: &who(key), what: crate::changes::what::VERSION, site: &keys.site, name: &number, more: "let live by the owner" });
    Ok(Some(format!("version {number} of the deploy key {} is live: the owner let it", key.name)))
}

/// A key as the log of changes names it.
#[must_use]
pub fn who(key: &Key) -> String {
    format!("deploy key {} {}", short(&key.id), key.name)
}

/// The name of the key that signed `signed`, for the log of changes.
pub(crate) fn who_signed(site: &Store, signed: &Signed, now: u64) -> String {
    let keys = list::held(site, now).ok().flatten();
    keys.as_ref().and_then(|keys| keys.key(&signed.key)).map_or_else(|| format!("deploy key {}", short(&signed.key)), who)
}

/// Everything that the version of `signed` asks for, read from its checked package.
#[must_use]
pub fn asks_of(site: &Store, signed: &Signed) -> Option<Asks> {
    let source = FileSource::open(&site.version_dir(&signed.ticket.build)?.join(SIGNED_FILE)).ok()?;
    let options = OpenOptions { limits: SdtLimits::default(), program_version: env!("CARGO_PKG_VERSION").to_string(), publisher: Some(signed.key) };
    let file = sdtfile::open(&source, &options).ok().filter(|file| file.build_id == signed.ticket.build)?;
    asks::of(&file, &source).ok()
}

/// The digest of a set of asks: what a yes names, and what each server compares with what it finds itself.
#[must_use]
pub fn asks_digest(asks: &Asks) -> [u8; 32] {
    azul_crypto::hash::blake3_256(asks.to_text().as_bytes())
}

fn dealt_file(site: &Store) -> PathBuf {
    list::dir(site).join("dealt.txt")
}

/// The tickets of other servers that this one has dealt with in the last hour, whatever became of them: their packages are not fetched again.
#[must_use]
pub fn dealt_with(site: &Store, now: u64) -> Vec<String> {
    let text = perm::read_capped(&dealt_file(site), MAX_FILE_BYTES).ok().and_then(|bytes| String::from_utf8(bytes).ok()).unwrap_or_default();
    text.lines().filter_map(|line| line.split_once(' ')).filter(|(at, _)| at.parse::<u64>().is_ok_and(|at| at <= now && now < at.saturating_add(GRACE_SECONDS))).map(|(_, name)| name.to_string()).collect()
}

/// Notes a ticket for [`dealt_with`].
///
/// # Errors
///
/// An IO failure (74).
pub fn deal_with(site: &Store, signed: &Signed, now: u64) -> Result<(), Failure> {
    let path = dealt_file(site);
    perm::make_private_dir(&list::dir(site))?;
    let text = perm::read_capped(&path, MAX_FILE_BYTES).ok().and_then(|bytes| String::from_utf8(bytes).ok()).unwrap_or_default();
    let mut lines: Vec<&str> = text.lines().filter(|line| line.split_once(' ').and_then(|(at, _)| at.parse::<u64>().ok()).is_some_and(|at| now < at.saturating_add(GRACE_SECONDS))).collect();
    let new = format!("{now} {}", signed.file_name());
    lines.push(&new);
    let from = lines.len().saturating_sub(MOST_USES);
    perm::write_file(&path, format!("{}\n", lines[from..].join("\n")).as_bytes(), 0o600, true)
}

/// One upload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Use {
    pub at: u64,
    pub key: [u8; 32],
    pub nonce: [u8; 16],
    pub what: Do,
    pub bytes: u64,
    pub version: u64,
    pub commit: String,
    pub from: Option<IpAddr>,
}

impl Use {
    fn line(&self) -> String {
        let or_dash = |text: String| if text.is_empty() { "-".to_string() } else { text };
        format!("{} {} {} {} {} {} {} {}", self.at, hex(&self.key), hex(&self.nonce), self.what.word(), self.bytes, self.version, or_dash(self.commit.clone()), or_dash(self.from.map_or_else(String::new, |ip| ip.to_string())))
    }

    fn parse(line: &str) -> Option<Use> {
        let parts: Vec<&str> = line.split(' ').collect();
        let [at, key, nonce, what, bytes, version, commit, from] = parts.as_slice() else { return None };
        Some(Use { at: at.parse().ok()?, key: unhex(key)?, nonce: unhex(nonce)?, what: Do::from_word(what)?, bytes: bytes.parse().ok()?, version: version.parse().ok()?, commit: if *commit == "-" { String::new() } else { (*commit).to_string() }, from: from.parse().ok() })
    }
}

fn uses_file(site: &Store) -> PathBuf {
    list::dir(site).join("uses.txt")
}

/// The uploads that are remembered, the oldest first. A line that cannot be read is left out: it is a count and not a right.
#[must_use]
pub fn uses(site: &Store) -> Vec<Use> {
    let text = perm::read_capped(&uses_file(site), MAX_FILE_BYTES).ok().and_then(|bytes| String::from_utf8(bytes).ok()).unwrap_or_default();
    text.lines().skip(1).filter_map(Use::parse).collect()
}

/// Books an upload before its bytes are read: it counts for the day whether it ends well or not.
///
/// # Errors
///
/// `deploy-again` for a ticket that was used here, `deploy-day` when the key has had its share of 24 hours, an IO failure (74).
pub fn book(site: &Store, key: &Key, new: Use) -> Result<(), Failure> {
    let path = uses_file(site);
    perm::make_private_dir(&list::dir(site))?;
    let _held = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&path)).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))?;
    let mut all = uses(site);
    if all.iter().any(|used| used.nonce == new.nonce && used.key == new.key) {
        return Err(failure("deploy-again", "this ticket was used already"));
    }
    let today = |used: &&Use| used.at.saturating_add(DAY) > new.at;
    let (count, bytes) = all.iter().filter(today).filter(|used| used.key == new.key).fold((0usize, new.bytes), |(count, sum), used| (count + 1, sum.saturating_add(used.bytes)));
    if bytes > key.mb_day.saturating_mul(1024 * 1024) {
        return Err(failure("deploy-day", format!("the deploy key {} has uploaded as much as it may in 24 hours ({} MiB)", key.name, key.mb_day)));
    }
    if count >= MOST_USES {
        return Err(failure("deploy-day", format!("the deploy key {} has made {MOST_USES} uploads in 24 hours, and that is the most", key.name)));
    }
    let now = new.at;
    all.push(new);
    let last = |used: &Use| all.iter().rev().find(|other| other.key == used.key).is_some_and(|other| other.nonce == used.nonce);
    let lines: Vec<String> = all.iter().filter(|used| used.at.saturating_add(DAY) > now || last(used)).map(Use::line).collect();
    perm::write_file(&path, format!("{USES_HEADER}\n{}\n", lines.join("\n")).as_bytes(), 0o600, true)
}

/// The number that the next version of the site gets.
///
/// # Errors
///
/// A floor that is damaged (78).
pub fn next_version(site: &Store) -> Result<u64, Failure> {
    let here = site.versions().iter().filter_map(|name| name.split_once('-').and_then(|(number, _)| number.parse::<u64>().ok())).max();
    Ok(here.max(live_of(site).map(|(version, _)| version)).unwrap_or(0).max(site.floor()?).saturating_add(1))
}

#[cfg(all(test, unix))]
#[path = "take_test.rs"]
mod tests;

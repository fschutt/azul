//! What the owner released on a network: which version of a site its visitors get, in one small signed text for each site. A server that was
//! off, or not reached, when a rollout was signed hears it from the others, so that it does not keep a version for ever that the owner
//! replaced or took back.
//!
//! A rollout record ([`crate::records`]) is an order to ONE server and says nothing about the others: `deploy --percent 100 --proxy n1` is
//! how an owner tries a version on one server. So the servers never hand records on. A release names the NETWORK; the owner's computer
//! signs one when a rollout or a rollback goes to a network (`deploy`, `rollback` with `--network`), and only then.
//!
//! ```text
//! azproxy-release 1
//! network main
//! origin <the id of the network, 32 hexadecimal digits>
//! site pages.example.org
//! new <root of the new version, 64 hexadecimal digits>
//! old <root of the old version, or ->
//! percent 100
//! issued 1800000000
//! sig HEX
//! ```
//!
//! * The signature is the one of the control key, over every byte before the line `sig`, with the domain [`DOMAIN`]. Who hands a release on
//!   does not matter, so a server that was taken over by a stranger can hold a release back, and never make one.
//! * A server takes a release of a network whose signed list it holds and which it is a member of ([`accept`]). It keeps the one that was
//!   issued last (`<state>/releases/HOST.txt`); an older one is refused, and so is another one of the same second.
//! * [`settle`] puts it into the plan of the site ([`crate::plan`]), as a record would, when it is newer than the rollout the plan has, the site
//!   is in the mode staged, and the versions it needs are here. Until then it waits, and each look at the peers tries again.
//! * A release is followed once, and never after a later word of the owner, whatever the clocks said when the two were signed ([`Marks`]). A
//!   site that was taken away leaves the time of that behind, so that a release from before does not come back to a site that is made again.
//! * Visitors never go back to an older version by a release that was held back and handed out late: a release takes a version back only when
//!   it names that very version as the one that goes, and that one is live here.

use std::{
    fs,
    path::{Path, PathBuf},
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::text::{hex, unhex, unhex_vec};
use azul_crypto::{
    sig::{self, SigSet, SigningKeys, VerifyKeys},
    Policy, Rng,
};

use crate::{
    app_database::Address,
    control,
    limits::Limits,
    plan::{Mode, Plan, Rollout},
    records::{Refusal, MAX_SIGNATURE_HEX, MAX_SKEW_SECONDS},
    serverlist::{self, Origin, ServerList},
    store::{live_of, valid_site_name, Store},
};

/// The first line of a release.
pub const RELEASE_HEADER: &str = "azproxy-release 1";
/// The domain of the signature: a signature of a release is no signature of a list, a record or a file.
pub const DOMAIN: &str = "azproxy-release-1";
/// The most bytes of a release with its signature.
pub const MAX_RELEASE_BYTES: usize = 40 * 1024;
/// The most releases that a server names to a peer, and that it reads from one.
pub const MOST_RELEASES: usize = 256;

/// Where the app of a site keeps its database, by the servers that took a rollout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Database {
    /// In a file on a server, as it did before. A server that gets the site for the first time goes on with that.
    OnAFile,
    /// At an address, or the app has none. A server without the address keeps the version back ([`crate::app_database`]).
    NotOnAFile,
}

impl Database {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Database::OnAFile => "file",
            Database::NotOnAFile => "-",
        }
    }

    fn of(word: &str) -> Option<Database> {
        [Database::OnAFile, Database::NotOnAFile].into_iter().find(|database| database.word() == word)
    }
}

/// What the visitors of a site get, for every server of a network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub network: String,
    /// The id of the network ([`crate::serverlist::ServerList::origin`]): the name alone does not say which one is meant.
    pub origin: Origin,
    pub host: String,
    pub new: [u8; 32],
    /// The version that the rest gets. At 100 percent it is the one that goes, when the computer of the owner knows it.
    pub old: Option<[u8; 32]>,
    /// The share of the visitors that gets the new version.
    pub percent: u8,
    pub database: Database,
    /// Seconds since 1970 when the owner signed it, or one second after the release before it, when the clock was ahead then.
    pub issued: u64,
}

fn malformed(text: impl Into<String>) -> Refusal {
    Refusal::new("release-malformed", text)
}

impl Release {
    /// The text that is signed: everything before the line `sig`.
    #[must_use]
    pub fn body(&self) -> String {
        format!(
            "{RELEASE_HEADER}\nnetwork {}\norigin {}\nsite {}\nnew {}\nold {}\npercent {}\ndatabase {}\nissued {}\n",
            self.network,
            hex(&self.origin),
            self.host,
            hex(&self.new),
            self.old.as_ref().map_or_else(|| "-".to_string(), |old| hex(old)),
            self.percent,
            self.database.word(),
            self.issued
        )
    }

    /// Reads a body. Nothing is checked of a signature here.
    ///
    /// # Errors
    ///
    /// `release-malformed` for a text that is not exactly this shape.
    pub fn parse_body(text: &str) -> Result<Release, Refusal> {
        let mut lines = text.lines();
        if lines.next() != Some(RELEASE_HEADER) {
            return Err(malformed(format!("a release starts with the line {RELEASE_HEADER:?}")));
        }
        let mut field = |name: &str| -> Result<&str, Refusal> { lines.next().and_then(|line| line.strip_prefix(name)).and_then(|rest| rest.strip_prefix(' ')).ok_or_else(|| malformed(format!("the next line is \"{name} VALUE\""))) };
        let network = field("network")?.to_string();
        let origin = unhex::<16>(field("origin")?).ok_or_else(|| malformed("the id of a network is 32 hexadecimal digits"))?;
        let host = field("site")?.to_string();
        let root = |text: &str| unhex::<32>(text).ok_or_else(|| malformed("a version is named by its root: 64 hexadecimal digits"));
        let new = root(field("new")?)?;
        let old = match field("old")? {
            "-" => None,
            text => Some(root(text)?),
        };
        let percent = field("percent")?.parse::<u8>().ok().filter(|percent| *percent <= 100).ok_or_else(|| malformed("the share is a whole number from 0 to 100"))?;
        let database = Database::of(field("database")?).ok_or_else(|| malformed("the database is \"file\" or \"-\""))?;
        let issued = field("issued")?.parse::<u64>().map_err(|_| malformed("the time of signing is a whole number"))?;
        if !crate::home::valid_name(&network) {
            return Err(malformed(format!("{network:?} cannot name a network")));
        }
        if !valid_site_name(&host) {
            return Err(malformed(format!("{host:?} cannot name a site")));
        }
        if old == Some(new) {
            return Err(malformed("the new and the old version are the same"));
        }
        if old.is_none() && percent != 100 {
            return Err(malformed("a release with no old version is at 100 percent"));
        }
        let release = Release { network, origin, host, new, old, percent, database, issued };
        // The one way to write it: a number with a zero in front, a line more or a capital digit is refused.
        if release.body() != text {
            return Err(malformed("the release is not written the one way a release is written"));
        }
        Ok(release)
    }
}

/// A body signed with the control key: the body and the line `sig HEX`. The domain keeps a signature of one kind of text from being one of another.
///
/// # Errors
///
/// The words of the signature role when it refuses (the random source, the policy).
pub(crate) fn sign_body(domain: &str, body: &str, keys: &SigningKeys, now: u64, rng: &mut dyn Rng) -> Result<String, String> {
    let set = sig::sign(&Policy::strongest().at(now), keys, domain, body.as_bytes(), rng).map_err(|error| format!("the text could not be signed: {error:?}"))?;
    Ok(format!("{body}sig {}\n", hex(&set.to_bytes())))
}

/// The body of a text that [`sign_body`] made, when its signature is one of `owner` for `domain`.
///
/// # Errors
///
/// A sentence for a text that is too long, has no signature, or one that does not verify.
pub(crate) fn open_body<'a>(domain: &str, owner: &VerifyKeys, text: &'a str, now: u64) -> Result<&'a str, String> {
    let (body, signature) = split_signed(text).map_err(|refusal| refusal.text)?;
    let policy = Policy::strongest().at(now);
    let bytes = unhex_vec(signature).ok_or("the signature is not hexadecimal text")?;
    let set = SigSet::from_bytes(&bytes, &policy.limits).map_err(|_| "the signature is not a signature set")?;
    if set.suite != owner.suite || !sig::verify(&policy, owner, domain, body.as_bytes(), &set).is_verified() {
        return Err("the signature does not verify against the owner key this server trusts".to_string());
    }
    Ok(body)
}

/// The body of a signed text, its signature not looked at.
pub(crate) fn body_of(text: &str) -> Option<&str> {
    split_signed(text).ok().map(|(body, _)| body)
}

/// The release signed: its body and the line `sig HEX`.
///
/// # Errors
///
/// `release-signature` when the signature role refuses (the random source, the policy).
pub fn sign(release: &Release, keys: &SigningKeys, now: u64, rng: &mut dyn Rng) -> Result<String, Refusal> {
    sign_body(DOMAIN, &release.body(), keys, now, rng).map_err(|why| Refusal::new("release-signature", why))
}

/// The body and the hexadecimal signature of a signed release.
fn split_signed(text: &str) -> Result<(&str, &str), Refusal> {
    if text.len() > MAX_RELEASE_BYTES {
        return Err(Refusal::new("release-too-large", format!("a signed text is at most {MAX_RELEASE_BYTES} bytes")));
    }
    let trimmed = text.strip_suffix('\n').ok_or_else(|| malformed("a signed text ends with a line break"))?;
    let at = trimmed.rfind('\n').map_or(0, |at| at + 1);
    let signature = trimmed[at..].strip_prefix("sig ").ok_or_else(|| malformed("the last line of a signed text is \"sig HEX\""))?;
    if signature.is_empty() || signature.len() > MAX_SIGNATURE_HEX {
        return Err(Refusal::new("release-too-large", format!("a signature is from 1 to {MAX_SIGNATURE_HEX} hexadecimal digits")));
    }
    Ok((&text[..at], signature))
}

/// Checks the signature of a release against the owner key, then reads it.
///
/// # Errors
///
/// `release-signature` for a signature that does not verify, `release-future` for one dated more than a day ahead of `now`, and the
/// refusals of [`Release::parse_body`].
pub fn open(owner: &VerifyKeys, text: &str, now: u64) -> Result<Release, Refusal> {
    split_signed(text)?;
    let body = open_body(DOMAIN, owner, text, now).map_err(|why| Refusal::new("release-signature", why))?;
    let release = Release::parse_body(body)?;
    if release.issued > now.saturating_add(MAX_SKEW_SECONDS) {
        return Err(Refusal::new("release-future", format!("the release is dated {} seconds ahead of the clock of this server (the most is {MAX_SKEW_SECONDS})", release.issued - now)));
    }
    Ok(release)
}

/// The folder of the releases in the state folder of a server.
#[must_use]
pub fn dir(root: &Path) -> PathBuf {
    root.join("releases")
}

fn file(root: &Path, host: &str) -> PathBuf {
    dir(root).join(format!("{host}.txt"))
}

/// The signed text of the release of `host` that the server holds, when it holds one and the name can be a site.
#[must_use]
pub fn held_text(root: &Path, host: &str) -> Option<String> {
    if !valid_site_name(host) {
        return None;
    }
    String::from_utf8(perm::read_capped(&file(root, host), MAX_RELEASE_BYTES as u64).ok()?).ok()
}

/// The release of `host` that the server holds (read without the signature, which was checked when it was taken). A file that is damaged
/// counts as none: the next one of the owner or of a peer takes its place.
#[must_use]
pub fn held(root: &Path, host: &str) -> Option<Release> {
    let text = held_text(root, host)?;
    let (body, _) = split_signed(&text).ok()?;
    Release::parse_body(body).ok()
}

/// Whether a file with a release is here, also one that cannot be read.
#[must_use]
pub fn is_there(root: &Path, host: &str) -> bool {
    valid_site_name(host) && file(root, host).exists()
}

/// What a server remembers for a site beside the release it holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    /// A release that was issued before this is not followed: it was followed already, or an order of the owner came after it.
    pub follow: u64,
    /// A release that was issued before this is not even taken: the site was taken away after it.
    pub take: u64,
    /// What the release of this time, or one before it, says about a database in a file does not count: a server of the network has an address.
    pub address: u64,
}

/// In a folder of their own: a lock lies beside its file under the name without the ending, and [`forget`] holds the lock of the release while
/// it raises the marks.
fn marks_file(root: &Path, host: &str) -> PathBuf {
    dir(root).join("marks").join(format!("{host}.txt"))
}

/// The marks of `host`; zeros when there are none.
#[must_use]
pub fn marks(root: &Path, host: &str) -> Marks {
    let text = if valid_site_name(host) { perm::read_capped(&marks_file(root, host), 200).ok().and_then(|bytes| String::from_utf8(bytes).ok()).unwrap_or_default() } else { String::new() };
    let number = |name: &str| text.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(' ')?.parse::<u64>().ok()).unwrap_or(0);
    Marks { follow: number("follow"), take: number("take"), address: number("address") }
}

/// Raises the marks of `host`: they never go down.
fn raise(store: &Store, host: &str, to: Marks) -> Result<(), Failure> {
    let path = marks_file(store.root(), host);
    perm::make_private_dir(&dir(store.root()).join("marks"))?;
    let _lock = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&path)).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))?;
    let before = marks(store.root(), host);
    let after = Marks { follow: before.follow.max(to.follow), take: before.take.max(to.take), address: before.address.max(to.address) };
    if after == before {
        return Ok(());
    }
    perm::write_file(&path, format!("follow {}\ntake {}\naddress {}\n", after.follow, after.take, after.address).as_bytes(), 0o600, true)
}

/// The owner gave this server an order for `host` (a rollout record): no release from before counts after it. That is also one that is held
/// here and dated later: the clock of the owner was ahead when it was signed, and the order came after it all the same.
///
/// # Errors
///
/// An IO failure (74).
pub fn ordered(store: &Store, host: &str, issued: u64) -> Result<(), Failure> {
    let held = held(store.root(), host).map_or(0, |release| release.issued);
    raise(store, host, Marks { follow: held.max(issued).saturating_add(1), ..Marks::default() })
}

/// `HOST ISSUED DATABASE` for each site of this server with a release of the network of `list`, one line each, at most [`MOST_RELEASES`]. The last word is
/// [`Database`] as it is on this server now: the owner may have given it an address after the release.
#[must_use]
pub fn list_text(proxy: &Store, list: &ServerList) -> String {
    let mut text = String::new();
    for release in proxy.site_names().iter().filter_map(|host| held(proxy.root(), host)).filter(|release| list.is_of(&release.network, &release.origin)).take(MOST_RELEASES) {
        // Also what another server said: it may be away when a new one asks.
        let database = match crate::app_database::address_of(proxy, &release.host) {
            Address::Missing => database_of(proxy.root(), &release.host),
            Address::Known | Address::Unreadable => Database::NotOnAFile,
        };
        text.push_str(&format!("{} {} {}\n", release.host, release.issued, database.word()));
    }
    text
}

/// A line of [`list_text`].
#[must_use]
pub fn read_line(line: &str) -> Option<(&str, u64, Database)> {
    let mut words = line.split(' ');
    let (host, issued, database) = (words.next()?, words.next()?.parse().ok()?, Database::of(words.next()?)?);
    words.next().is_none().then_some((host, issued, database))
}

/// What the release that is held for `host` says about the database of the site. [`Database::OnAFile`] only as long as no server of the network
/// said that it has an address: this server would begin with an empty file then.
#[must_use]
pub fn database_of(root: &Path, host: &str) -> Database {
    match held(root, host) {
        Some(release) if release.issued > marks(root, host).address => release.database,
        Some(_) | None => Database::NotOnAFile,
    }
}

/// A server of the network has the database of `host` at an address, and it holds the release of the time `issued`. That counts for this very
/// release alone, so what a member says stops no later one.
///
/// # Errors
///
/// An IO failure (74).
pub fn note_address(store: &Store, host: &str, issued: u64) -> Result<(), Failure> {
    match held(store.root(), host) {
        Some(release) if release.issued == issued && release.database == Database::OnAFile => raise(store, host, Marks { address: issued, ..Marks::default() }),
        Some(_) | None => Ok(()),
    }
}

/// What a server did with a release it was given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Taken {
    /// It is the one the server holds now.
    New(Release),
    /// The server holds this very release already.
    Same(Release),
}

impl Taken {
    #[must_use]
    pub fn release(&self) -> &Release {
        match self {
            Taken::New(release) | Taken::Same(release) => release,
        }
    }

    /// The line of `azproxy apply` and of the log.
    #[must_use]
    pub fn line(&self) -> String {
        let release = self.release();
        let word = if matches!(self, Taken::New(_)) { "taken" } else { "held already" };
        format!("release of {} on the network {} ({} of 100 visitors get the new version): {word}", release.host, release.network, release.percent)
    }
}

/// Checks a signed release and keeps it when it was issued after the one that is held. The file is read, compared and written under a lock.
///
/// # Errors
///
/// A refusal (2) for a server that trusts no owner key, a release that does not verify, one of a network this server is no member of, one that
/// is older than `record_days` (as a record is) or than the one held (`release-older`), and another one of the same second
/// (`release-conflict`); an IO failure (74).
pub fn accept(store: &Store, text: &str, now: u64, record_days: u64) -> Result<Taken, Failure> {
    let refused = |code: &'static str, words: String| Failure::new(exit::REFUSED, code, words);
    let owner = control::read_trusted(store)?.ok_or_else(|| refused("no-owner-control-key", "this server trusts no owner key yet: run azproxy trust with the public control key of the owner".to_string()))?;
    let release = open(&owner, text, now).map_err(|refusal| Failure::new(exit::REFUSED, refusal.code, refusal.text))?;
    serverlist::has_to_be_in(store, &release.network, &release.origin, "release-network")?;
    if now > release.issued.saturating_add(record_days.saturating_mul(86_400)) {
        return Err(refused("release-expired", format!("the release was signed more than {record_days} days ago (the setting record-days): the owner deploys again")));
    }
    let root = store.root();
    perm::make_private_dir(&dir(root))?;
    let path = file(root, &release.host);
    let _lock = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&path)).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))?;
    let too_early = |why: &str, dated: u64| format!("the release of {} is not taken: {why}, dated {dated}", release.host);
    let take = marks(root, &release.host).take;
    if release.issued < take {
        return Err(refused("release-older", too_early("the site was taken away after it", take - 1)));
    }
    if let Some(before) = held(root, &release.host) {
        if before.issued > release.issued {
            return Err(refused("release-older", too_early("this server holds a later one", before.issued)));
        }
        if before == release {
            return Ok(Taken::Same(release));
        }
        if before.issued == release.issued {
            return Err(refused("release-conflict", too_early("this server holds another one of the same second", before.issued)));
        }
    }
    perm::write_file(&path, text.as_bytes(), 0o600, true)?;
    Ok(Taken::New(release))
}

/// The rollout that `release` asks of the site `site` now, `None` when there is nothing to do or a version is not here yet.
fn wanted(site: &Store, plan: &Plan, release: &Release, marks: Marks) -> Option<Rollout> {
    if plan.mode != Mode::Staged || release.issued < marks.follow || plan.rollout.as_ref().is_some_and(|rollout| rollout.issued >= release.issued) {
        return None;
    }
    let number = |root: &[u8; 32]| -> Option<u64> {
        let dir = site.version_dir(root)?;
        dir.file_name()?.to_str()?.split_once('-')?.0.parse().ok()
    };
    let live = live_of(site);
    let live_number = live.as_ref().map_or(0, |(version, _)| *version);
    let is_live = |root: &[u8; 32]| live.as_ref().is_some_and(|(_, name)| name.ends_with(&format!("-{}", hex(root))));
    let whole = |root: [u8; 32]| Rollout { new: root, old: None, percent: 100, issued: release.issued };
    match (release.percent, release.old) {
        (100, gone) => (number(&release.new)? >= live_number || gone.as_ref().is_some_and(is_live)).then(|| whole(release.new)),
        // Taken back: everybody gets the old version, whether the new one ever came here or not.
        (0, Some(old)) => {
            let old_number = number(&old)?;
            if number(&release.new).is_some() && (is_live(&release.new) || old_number >= live_number) {
                Some(Rollout { new: release.new, old: Some(old), percent: 0, issued: release.issued })
            } else {
                (old_number >= live_number).then(|| whole(old))
            }
        }
        // A share. The peers hand out the version that is live, and that is the old one: a server that does not have the new one shows the
        // old one to everybody, and hears of the new one when the owner gives it to all.
        (percent, Some(old)) => {
            let old_number = number(&old)?;
            let here = number(&release.new).is_some();
            if old_number < live_number && !(here && is_live(&release.new)) {
                return None;
            }
            Some(if here { Rollout { new: release.new, old: Some(old), percent, issued: release.issued } } else { whole(old) })
        }
        (_, None) => None,
    }
}

/// Puts the release that this server holds for `host` into the plan of the site, when the plan has nothing newer and the versions are here.
/// The line for the log when the plan changed.
///
/// # Errors
///
/// A config failure (78) for a plan file that is damaged; an IO failure (74).
pub fn settle(store: &Store, host: &str) -> Result<Option<String>, Failure> {
    let Some(release) = held(store.root(), host) else { return Ok(None) };
    let site = store.site(host)?;
    let asks = |plan: &Plan| wanted(&site, plan, &release, marks(store.root(), host));
    // Looked at without the lock first: the plan is written only when it changes, because the loop of the site wakes up when it is.
    if !site.root().is_dir() || asks(&Plan::load(&site)?).is_none() {
        return Ok(None);
    }
    // The marks are read under the lock of the plan, and an order of the owner raises them under it.
    let changed = Plan::update(&site, |plan| {
        let rollout = asks(plan);
        let changed = rollout.is_some();
        if changed {
            plan.rollout = rollout;
        }
        Ok(changed)
    })?;
    if changed {
        raise(store, host, Marks { follow: release.issued.saturating_add(1), ..Marks::default() })?;
    }
    Ok(changed.then(|| format!("{host}: the release of the owner for the network {} is followed ({} of 100 visitors get the new version)", release.network, release.percent)))
}

/// [`settle`] for every site of this server. One line for each plan that changed or could not be changed.
#[must_use]
pub fn settle_all(store: &Store) -> Vec<String> {
    store.site_names().iter().filter_map(|host| settle(store, host).unwrap_or_else(|failure| Some(format!("{host}: the release of the owner is not followed: {}", failure.message)))).collect()
}

/// Why the release that is held for `host` is not followed yet, for the log. `None` when it was followed, or an order came after it, or the
/// site takes every version at once.
#[must_use]
pub fn waits(store: &Store, host: &str) -> Option<String> {
    let release = held(store.root(), host)?;
    let site = store.site(host).ok()?;
    let plan = Plan::load(&site).ok()?;
    if plan.mode != Mode::Staged || release.issued < marks(store.root(), host).follow || plan.rollout.as_ref().is_some_and(|rollout| rollout.issued >= release.issued) {
        return None;
    }
    let needed = if release.percent == 100 { Some(release.new) } else { release.old };
    let why = match live_of(&site) {
        Some((live, _)) if needed.is_some_and(|root| site.version_dir(&root).is_some()) => format!("version {live} is live here, which is newer and is not the one that goes"),
        _ => "the version it names is not here".to_string(),
    };
    Some(format!("{host}: the release of the owner for the network {} is not followed: {why}", release.network))
}

/// `azproxy apply` with a release: takes it and follows it.
///
/// # Errors
///
/// As [`accept`] and [`settle`].
pub fn apply(store: &Store, text: &str, now: u64) -> Result<Vec<String>, Failure> {
    let mut limits = Limits::default();
    control::load_limits(store, &mut limits)?;
    let taken = accept(store, text, now, limits.record_days)?;
    let mut lines = vec![taken.line()];
    lines.extend(settle(store, &taken.release().host)?);
    Ok(lines)
}

/// Removes the release of a site that is taken away by an order of the time `issued`. The time stays, so that a site of the same name that
/// comes later starts without the release, also when another server still has it.
///
/// # Errors
///
/// An IO failure (74).
pub fn forget(store: &Store, host: &str, issued: u64) -> Result<(), Failure> {
    let path = file(store.root(), host);
    perm::make_private_dir(&dir(store.root()))?;
    let _lock = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&path)).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))?;
    let gone = held(store.root(), host).map_or(0, |release| release.issued).max(issued).saturating_add(1);
    raise(store, host, Marks { follow: gone, take: gone, ..Marks::default() })?;
    match fs::remove_file(&path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(Failure::io(&path.display().to_string(), &error)),
        _ => Ok(()),
    }
}

#[cfg(feature = "install")]
pub use owner::{after_last, note_order, tell};
#[cfg(feature = "install")]
pub(crate) use owner::tell_all;

#[cfg(feature = "install")]
mod owner {
    use std::io::Write;

    use azdrive_cli::tools::{
        exit::{self, Failure},
        perm,
    };
    use azul_crypto::Rng;
    use azworkspace_core::ssh::SshTransport;

    use super::{sign, Release, MAX_RELEASE_BYTES, MAX_SKEW_SECONDS};
    use crate::home::Home;

    fn last_file(home: &Home, host: &str) -> std::path::PathBuf {
        home.dir().join("releases").join(format!("{host}.txt"))
    }

    /// The release of `host` that this computer signed last.
    pub(super) fn last(home: &Home, host: &str) -> Option<Release> {
        let bytes = perm::read_capped(&last_file(home, host), MAX_RELEASE_BYTES as u64).ok()?;
        Release::parse_body(&String::from_utf8(bytes).ok()?).ok()
    }

    fn order_file(home: &Home, host: &str) -> std::path::PathBuf {
        home.dir().join("releases").join("orders").join(format!("{host}.txt"))
    }

    /// The time for a new order of the owner about `host`: after the last release and the last order that this computer signed, also when the clock
    /// was ahead then. Without that a server that hears of the release only later would follow it after the order that came after it, and one
    /// that got an order of its own would not follow the release that came after that.
    #[must_use]
    pub fn after_last(home: &Home, host: &str, now: u64) -> u64 {
        let order = perm::read_capped(&order_file(home, host), 40).ok().and_then(|bytes| String::from_utf8(bytes).ok()?.trim().parse::<u64>().ok());
        let before = last(home, host).map(|release| release.issued).max(order);
        before.filter(|before| *before <= now.saturating_add(MAX_SKEW_SECONDS)).map_or(now, |before| now.max(before.saturating_add(1)))
    }

    /// Writes down that this computer signed an order (a rollout record) about `host` with the time `dated`. The records and the release of one
    /// command have the same time, so this comes after both.
    pub fn note_order(home: &Home, host: &str, dated: u64) {
        let file = order_file(home, host);
        // A note that cannot be written counts only when the clock was ahead as well.
        let _ = [home.dir().join("releases"), home.dir().join("releases").join("orders")].iter().try_for_each(|folder| perm::make_private_dir(folder)).and_then(|()| perm::write_file(&file, format!("{dated}\n").as_bytes(), 0o600, true));
    }

    /// The time in the refusal of a server that holds something later ([`super::accept`]). It is the word of that server and nothing more.
    fn dated(line: &str) -> Option<u64> {
        line.split_once(" is not taken: ")?.1.rsplit_once(", dated ")?.1.trim().parse().ok()
    }

    /// Signs `release` with the control key of this computer and gives it to `servers`, one after the other over ssh. A server that does not take
    /// it (an older azproxy does not know releases) is a line on `err`. Returns the release as it was signed, and the servers that hold it: they
    /// tell the others.
    ///
    /// Its time is after the one of the release before it, also when the clock of this computer was set back in between, or another computer of
    /// the owner has a clock that is ahead. Never more than a day ahead, whatever a server says: the others would refuse the text, and a server
    /// that a stranger took over could keep it and hand it out on that day, long after the owner took the version back. At 100 percent the
    /// release names the version that goes, when it is known.
    ///
    /// # Errors
    ///
    /// A failure when the release cannot be signed or written down.
    pub fn tell(ssh: &dyn SshTransport, home: &Home, release: &Release, servers: &[String], now: u64, rng: &mut dyn Rng, err: &mut dyn Write) -> Result<(Release, Vec<String>), Failure> {
        let keys = home.control_keys(false)?;
        let mut release = release.clone();
        if let Some(before) = last(home, &release.host) {
            // One that is dated further ahead than a server takes was taken by none.
            if before.issued <= now.saturating_add(MAX_SKEW_SECONDS) {
                release.issued = release.issued.max(before.issued.saturating_add(1));
            }
            // while a share of the visitors gets a version, the old one is the one that the servers show and hand out
            let shown = if before.percent == 100 { Some(before.new) } else { before.old };
            release.old = release.old.or(shown);
        }
        release.old = release.old.filter(|old| *old != release.new);
        let path = last_file(home, &release.host);
        if let Some(parent) = path.parent() {
            perm::make_private_dir(parent)?;
        }
        let first = release.issued;
        let told = tell_all(ssh, home, servers, now, first, rng, &mut |issued, rng| {
            release.issued = issued;
            let text = sign(&release, &keys.keys, now, rng).map_err(|refusal| Failure::new(exit::FAILED, refusal.code, refusal.text))?;
            perm::write_file(&path, release.body().as_bytes(), 0o600, true)?;
            Ok(text)
        })?;
        for (name, why) in &told.not {
            let _ = writeln!(err, "azproxy: {name} does not pass this release on to a server that was off ({why})");
        }
        Ok((release, told.names))
    }

    /// Who holds a text that [`tell_all`] gave out, and why the others do not.
    pub(crate) struct Told {
        pub names: Vec<String>,
        pub not: Vec<(String, String)>,
    }

    /// Gives a signed text to `servers`, one after the other over ssh. `text` signs it for a time, `issued` at first. When a server holds
    /// something later, it is signed once more with the time after that: this command is the last word of the owner, whatever the clocks say.
    ///
    /// # Errors
    ///
    /// What `text` said.
    pub(crate) fn tell_all(ssh: &dyn SshTransport, home: &Home, servers: &[String], now: u64, issued: u64, rng: &mut dyn Rng, text: &mut dyn FnMut(u64, &mut dyn Rng) -> Result<String, Failure>) -> Result<Told, Failure> {
        let ahead = now.saturating_add(MAX_SKEW_SECONDS);
        let mut issued = issued;
        let mut again = true;
        loop {
            let signed = text(issued, rng)?;
            let (mut told, mut later) = (Told { names: Vec::new(), not: Vec::new() }, None);
            for name in servers {
                // What the delivery says step by step is said already for the records of the same servers.
                let mut said = Vec::new();
                if let Err(failure) = crate::issue::deliver(ssh, home, name, &signed, false, rng, &mut said, &mut Vec::new()) {
                    let said = String::from_utf8_lossy(&said).into_owned();
                    later = later.max(said.lines().filter_map(dated).filter(|dated| *dated < ahead).max());
                    told.not.push((name.clone(), said.lines().last().map_or(failure.message, str::to_string)));
                } else {
                    told.names.push(name.clone());
                }
            }
            match later {
                Some(later) if again => {
                    again = false;
                    issued = later.saturating_add(1);
                }
                _ => return Ok(told),
            }
        }
    }
}

#[cfg(test)]
#[path = "released_test.rs"]
mod tests;

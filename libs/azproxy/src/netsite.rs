//! Which sites a network has: one small signed text for each. A server that joins the network, or was off when a site was put on the others,
//! hears of the site from them ([`crate::peers::takes`]), makes it, and takes its version, so that nobody has to give it to that server
//! again. Its certificate comes from them as well ([`crate::certshare`]).
//!
//! ```text
//! azproxy-network-site 1
//! network main
//! origin <the id of the network, 32 hexadecimal digits>
//! site pages.example.org
//! publisher <the key whose versions the site takes, 64 hexadecimal digits>
//! mode staged
//! closed no
//! approval -
//! state here
//! issued 1800000000
//! sig HEX
//! ```
//!
//! * The signature is the one of the control key, with the domain [`DOMAIN`]. The computer of the owner signs one when it puts a site on a
//!   network (`deploy` with `--network`) and when it takes the site away from it (`site remove` with `--network`), and only then: a site that
//!   the owner gave to ONE server stays there. A server that a stranger took over can hold a text back, and never make one.
//! * A server takes a text of a network whose signed list it holds and which it is a member of ([`accept`]). It keeps the one that was issued
//!   last (`<state>/network-sites/NETWORK/HOST.txt`), also the word that the site is gone: a server that was off must not bring it back.
//! * The id says which network of that name is meant. A server that was moved, or whose network was founded again, goes on with the sites that it has, and hands
//!   nothing of them to the servers of the network where it is now ([`crate::mayhave`]).
//! * A server is in one network. The texts of the one that it was in before stay beside the new ones: they keep a site here of which the new network says nothing.
//! * A text or a mark that cannot be read is not the same as none: nothing is made and nothing is taken away then, and the log says it.
//! * The text does not end after `record-days`, as an order does: a server that joins in two years has to know what the network serves.
//! * `closed yes`: only some visitors may see the site. The settings that say who name their servers, so a new server gets them from the
//!   owner, and shows nothing until they are there. The other servers say so too, for settings that were made after this text.
//! * `approval`: the build that an admin let on the site ([`crate::approval`]); a new server takes no other one.
//! * A site that the owner took away from one server does not come back to it by an earlier text ([`forget`]).

use std::{
    fs,
    path::{Path, PathBuf},
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::text::{hex, unhex};
use azul_crypto::{
    sig::{SigningKeys, VerifyKeys},
    Rng,
};

use crate::{
    approval,
    control,
    limits::Limits,
    plan::{Mode, Plan},
    records::{ApprovedBuild, Refusal, MAX_SKEW_SECONDS},
    released,
    serverlist::{self, Origin, ServerList},
    status::{load_publisher, save_publisher},
    store::{live_of, valid_site_name, Store},
};

/// The first line of the text.
pub const HEADER: &str = "azproxy-network-site 1";
/// The domain of the signature: a signature of such a text is no signature of anything else.
pub const DOMAIN: &str = "azproxy-network-site-1";
/// The most texts that a server names to a peer, and that it reads from one: more than a server has sites.
pub const MOST: usize = 512;

/// One site of a network, as the owner signed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkSite {
    pub network: String,
    /// The id of the network ([`crate::serverlist::ServerList::origin`]): the name alone does not say which one is meant.
    pub origin: Origin,
    pub host: String,
    /// The key that signs the versions of the site.
    pub publisher: [u8; 32],
    pub mode: Mode,
    /// Only some visitors may see it.
    pub closed: bool,
    pub approval: Option<ApprovedBuild>,
    /// The owner took the site away from the network.
    pub gone: bool,
    /// Seconds since 1970 when the owner signed it, or later than the text before it.
    pub issued: u64,
}

fn malformed(text: impl Into<String>) -> Refusal {
    Refusal::new("network-site-malformed", text)
}

fn yes_no(value: bool) -> &'static str {
    if value {
        "yes"
    } else {
        "no"
    }
}

impl NetworkSite {
    /// The text that is signed: everything before the line `sig`.
    #[must_use]
    pub fn body(&self) -> String {
        format!(
            "{HEADER}\nnetwork {}\norigin {}\nsite {}\npublisher {}\nmode {}\nclosed {}\napproval {}\nstate {}\nissued {}\n",
            self.network,
            hex(&self.origin),
            self.host,
            hex(&self.publisher),
            self.mode.word(),
            yes_no(self.closed),
            self.approval.as_ref().map_or_else(|| "-".to_string(), approval::word_of),
            if self.gone { "gone" } else { "here" },
            self.issued
        )
    }

    /// Reads a body. Nothing is checked of a signature here.
    ///
    /// # Errors
    ///
    /// `network-site-malformed` for a text that is not exactly this shape.
    pub fn parse_body(text: &str) -> Result<NetworkSite, Refusal> {
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return Err(malformed(format!("the text of a site of a network starts with the line {HEADER:?}")));
        }
        let mut field = |name: &str| -> Result<&str, Refusal> { lines.next().and_then(|line| line.strip_prefix(name)).and_then(|rest| rest.strip_prefix(' ')).ok_or_else(|| malformed(format!("the next line is \"{name} VALUE\""))) };
        let one_of = |value: &str, yes: &str, no: &str| match value {
            value if value == yes => Ok(true),
            value if value == no => Ok(false),
            _ => Err(malformed(format!("{value:?} is neither {yes} nor {no}"))),
        };
        let network = field("network")?.to_string();
        let origin = unhex::<16>(field("origin")?).ok_or_else(|| malformed("the id of a network is 32 hexadecimal digits"))?;
        let host = field("site")?.to_string();
        let publisher = unhex::<32>(field("publisher")?).ok_or_else(|| malformed("the publisher is a key: 64 hexadecimal digits"))?;
        let mode = if one_of(field("mode")?, Mode::Staged.word(), Mode::Auto.word())? { Mode::Staged } else { Mode::Auto };
        let closed = one_of(field("closed")?, "yes", "no")?;
        let approval = match field("approval")? {
            "-" => None,
            word => Some(approval::of_word(word).ok_or_else(|| malformed("an approval is \"PUBLISHER ROOT later\" or \"PUBLISHER ROOT single\""))?),
        };
        let gone = one_of(field("state")?, "gone", "here")?;
        let issued = field("issued")?.parse::<u64>().map_err(|_| malformed("the time of signing is a whole number"))?;
        if !crate::home::valid_name(&network) {
            return Err(malformed(format!("{network:?} cannot name a network")));
        }
        if !valid_site_name(&host) {
            return Err(malformed(format!("{host:?} cannot name a site")));
        }
        let site = NetworkSite { network, origin, host, publisher, mode, closed, approval, gone, issued };
        // The one way to write it: a number with a zero in front, a line more or a capital digit is refused.
        if site.body() != text {
            return Err(malformed("the text is not written the one way it is written"));
        }
        Ok(site)
    }

    /// Whether this text says what `other` says, whenever the two were signed.
    #[must_use]
    pub fn says_the_same(&self, other: &NetworkSite) -> bool {
        NetworkSite { issued: other.issued, ..self.clone() } == *other
    }
}

/// The text signed: its body and the line `sig HEX`.
///
/// # Errors
///
/// `network-site-signature` when the signature role refuses.
pub fn sign(site: &NetworkSite, keys: &SigningKeys, now: u64, rng: &mut dyn Rng) -> Result<String, Refusal> {
    released::sign_body(DOMAIN, &site.body(), keys, now, rng).map_err(|why| Refusal::new("network-site-signature", why))
}

/// Checks the signature of a text against the owner key, then reads it.
///
/// # Errors
///
/// `network-site-signature` for a signature that does not verify, `network-site-future` for a text dated more than a day ahead, and the
/// refusals of [`NetworkSite::parse_body`].
pub fn open(owner: &VerifyKeys, text: &str, now: u64) -> Result<NetworkSite, Refusal> {
    let body = released::open_body(DOMAIN, owner, text, now).map_err(|why| Refusal::new("network-site-signature", why))?;
    let site = NetworkSite::parse_body(body)?;
    if site.issued > now.saturating_add(MAX_SKEW_SECONDS) {
        return Err(Refusal::new("network-site-future", format!("the text is dated {} seconds ahead of the clock of this server (the most is {MAX_SKEW_SECONDS})", site.issued - now)));
    }
    Ok(site)
}

/// The folder of the texts in the state folder of a server.
#[must_use]
pub fn dir(store: &Store) -> PathBuf {
    store.room_root().join("network-sites")
}

fn file(store: &Store, network: &str, host: &str) -> PathBuf {
    dir(store).join(network).join(format!("{host}.txt"))
}

/// What lies where a text or a note should be. A file that cannot be read is an error and none of these: nobody knows then what it says, and
/// nothing is taken away because of it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Found<T> {
    Nothing,
    Good(T),
    /// A file that is not written as such a one is.
    Damaged,
}

fn read(path: &Path, max: u64) -> Result<Found<String>, Failure> {
    match perm::read_capped(path, max) {
        Ok(bytes) => Ok(String::from_utf8(bytes).map_or(Found::Damaged, Found::Good)),
        Err(failure) => match failure.code.as_str() {
            "file-missing" => Ok(Found::Nothing),
            "file-too-big" => Ok(Found::Damaged),
            _ => Err(failure),
        },
    }
}

/// The text of `host` in `network` with its signature, and what it says (read without the signature, which was checked when it was taken).
fn look(store: &Store, network: &str, host: &str) -> Result<Found<(String, NetworkSite)>, Failure> {
    if !crate::home::valid_name(network) || !valid_site_name(host) {
        return Ok(Found::Nothing);
    }
    let text = match read(&file(store, network, host), released::MAX_RELEASE_BYTES as u64)? {
        Found::Good(text) => text,
        Found::Nothing => return Ok(Found::Nothing),
        Found::Damaged => return Ok(Found::Damaged),
    };
    let site = released::body_of(&text).and_then(|body| NetworkSite::parse_body(body).ok()).filter(|site| site.host == host && site.network == network);
    Ok(site.map_or(Found::Damaged, |site| Found::Good((text, site))))
}

/// The signed text that the server holds for `host` in the network of `list`, when it holds one.
///
/// # Errors
///
/// As [`held_in`].
pub fn held_text(store: &Store, list: &ServerList, host: &str) -> Result<Option<String>, Failure> {
    whole(store, &list.network, host).map(|found| found.filter(|(_, site)| list.is_of(&site.network, &site.origin)).map(|(text, _)| text))
}

/// What the server holds for `host` in the network of `list`. A text of another network that has the same name is none.
///
/// # Errors
///
/// A failure (74) for a file that cannot be read, and for a damaged one: the next text of the owner or of a peer takes its place.
pub fn held_in(store: &Store, list: &ServerList, host: &str) -> Result<Option<NetworkSite>, Failure> {
    Ok(held(store, &list.network, host)?.filter(|site| list.is_of(&site.network, &site.origin)))
}

/// What the server holds for `host` under the name `network`, whichever network of that name is meant.
fn held(store: &Store, network: &str, host: &str) -> Result<Option<NetworkSite>, Failure> {
    whole(store, network, host).map(|found| found.map(|(_, site)| site))
}

fn whole(store: &Store, network: &str, host: &str) -> Result<Option<(String, NetworkSite)>, Failure> {
    match look(store, network, host)? {
        Found::Nothing => Ok(None),
        Found::Good(both) => Ok(Some(both)),
        Found::Damaged => Err(damaged(&file(store, network, host), "the next text of the owner, or of another server, takes its place. When none comes: azproxy site remove HOST --proxy NAME, with the name of this server, and then a deploy")),
    }
}

fn damaged(path: &Path, then: &str) -> Failure {
    Failure::new(exit::IO, "network-site-damaged", format!("{} is damaged: {then}", path.display()))
}

/// The names in a folder that `good` takes, sorted; none when there is no such folder.
fn names(folder: &Path, good: &dyn Fn(&str) -> Option<String>) -> Result<Vec<String>, Failure> {
    let failed = |error: &std::io::Error| Failure::io(&folder.display().to_string(), error);
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(failed(&error)),
    };
    let mut names: Vec<String> = Vec::new();
    for entry in entries {
        names.extend(entry.map_err(|error| failed(&error))?.file_name().to_str().and_then(good));
    }
    names.sort();
    Ok(names)
}

/// The networks whose texts the server holds.
fn networks(store: &Store) -> Result<Vec<String>, Failure> {
    names(&dir(store), &|name| crate::home::valid_name(name).then(|| name.to_string()))
}

/// The hosts of the texts of `network` that the server holds.
fn hosts_of(store: &Store, network: &str) -> Result<Vec<String>, Failure> {
    names(&dir(store).join(network), &|name| name.strip_suffix(".txt").filter(|host| valid_site_name(host)).map(str::to_string))
}

/// The hosts of the texts that the server holds, sorted.
///
/// # Errors
///
/// A failure (74) for a folder that cannot be read.
pub fn hosts(store: &Store) -> Result<Vec<String>, Failure> {
    let mut hosts: Vec<String> = Vec::new();
    for network in networks(store)? {
        hosts.extend(hosts_of(store, &network)?);
    }
    hosts.sort();
    hosts.dedup();
    Ok(hosts)
}

/// The texts that say whether `host` is on this server, the one that was issued last first. The word of the network that the server is in puts aside the older words of
/// the networks before: a site that is taken away there goes, also when a network from before has it still. A later word of one of those stays. Example: `blog` took
/// the site away in June, the owner put it on `shop` in August, and in December this server moves from `shop` to `blog`. The site stays.
///
/// An error when one of them is not known: what the others say is not the whole then.
fn that_count(store: &Store, host: &str) -> Result<Vec<NetworkSite>, Failure> {
    let mut texts = held_everywhere(store, host)?;
    if let Some(list) = serverlist::mine(store)? {
        let is_of_it = |text: &NetworkSite| list.is_of(&text.network, &text.origin);
        if let Some(word) = texts.iter().find(|text| is_of_it(text)).map(|text| text.issued) {
            texts.retain(|text| is_of_it(text) || text.issued > word);
        }
    }
    Ok(texts)
}

/// The texts of `host` in all networks that this server was in, the one that was issued last first.
fn held_everywhere(store: &Store, host: &str) -> Result<Vec<NetworkSite>, Failure> {
    let mut texts: Vec<NetworkSite> = Vec::new();
    for network in networks(store)? {
        texts.extend(held(store, &network, host)?);
    }
    texts.sort_by_key(|text| std::cmp::Reverse(text.issued));
    Ok(texts)
}

/// `HOST ISSUED` for the texts of the network of `list` that this server holds, one line each: the sites that are there, then those that are gone, the last
/// ones first, at most [`MOST`]. One that cannot be read is not offered to a peer; [`settle_all`] says why.
#[must_use]
pub fn list_text(proxy: &Store, list: &ServerList) -> String {
    let root = proxy.root();
    let mut texts: Vec<NetworkSite> = hosts_of(store, &list.network).unwrap_or_default().iter().filter_map(|host| held_in(store, list, host).ok().flatten()).collect();
    texts.sort_by_key(|site| (site.gone, std::cmp::Reverse(site.issued)));
    texts.iter().take(MOST).map(|site| format!("{} {}\n", site.host, site.issued)).collect()
}

/// Whether this server asks a peer for its text of `host`, issued at `issued`: it is later than the one held here, and than the order that took the
/// site away from here. A damaged text is asked for anew, and so is one of another network with the same name.
///
/// # Errors
///
/// A failure (74) when this server cannot read what it holds.
pub fn is_wanted(store: &Store, list: &ServerList, host: &str, issued: u64) -> Result<bool, Failure> {
    if issued < marks(store, host)?.take {
        return Ok(false);
    }
    Ok(match look(store, &list.network, host)? {
        Found::Good((_, held)) => held.issued < issued || !list.is_of(&held.network, &held.origin),
        Found::Nothing | Found::Damaged => true,
    })
}

/// What a server remembers for a host beside its texts, whatever the network.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    /// A text that was issued before this is not taken: the site was taken away from this server after it.
    pub take: u64,
    /// A word that the site is gone that was issued before this was followed already: the site that is here now came after it.
    pub done: u64,
}

fn marks_file(store: &Store, host: &str) -> PathBuf {
    store.room_root().join("network-site-marks").join(format!("{host}.txt"))
}

fn look_marks(store: &Store, host: &str) -> Result<Found<Marks>, Failure> {
    if !valid_site_name(host) {
        return Ok(Found::Nothing);
    }
    let text = match read(&marks_file(store, host), 200)? {
        Found::Good(text) => text,
        Found::Nothing => return Ok(Found::Nothing),
        Found::Damaged => return Ok(Found::Damaged),
    };
    let number = |name: &str| text.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(' ')?.parse::<u64>().ok());
    Ok(number("take").zip(number("done")).map_or(Found::Damaged, |(take, done)| Found::Good(Marks { take, done })))
}

/// The marks of `host`; zeros when there are none.
///
/// # Errors
///
/// A failure (74) for a file that cannot be read, and for a damaged one.
pub fn marks(store: &Store, host: &str) -> Result<Marks, Failure> {
    match look_marks(store, host)? {
        Found::Nothing => Ok(Marks::default()),
        Found::Good(marks) => Ok(marks),
        Found::Damaged => Err(damaged(&marks_file(store, host), "no word of a network changes the site until the owner takes it away from this server: azproxy site remove HOST --proxy NAME, with the name of this server")),
    }
}

/// Who raises the marks of a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    /// The word of a network: marks that cannot be read stay as they are, and it is not followed.
    Network,
    /// An order of the owner to this server. It is later than all that was noted, so marks that cannot be read are written anew.
    Order,
}

/// Raises the marks of `host`: they never go down.
fn raise(store: &Store, host: &str, to: Marks, by: By) -> Result<(), Failure> {
    let path = marks_file(store, host);
    perm::make_private_dir(&store.room_root().join("network-site-marks"))?;
    let _lock = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&path)).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))?;
    let before = match (look_marks(store, host), by) {
        (Ok(Found::Good(marks)), By::Network | By::Order) => marks,
        (Ok(Found::Nothing | Found::Damaged), By::Network | By::Order) | (Err(_), By::Order) => Marks::default(),
        (Err(failure), By::Network) => return Err(failure),
    };
    let after = Marks { take: before.take.max(to.take), done: before.done.max(to.done) };
    if after == before {
        return Ok(());
    }
    perm::write_file(&path, format!("take {}\ndone {}\n", after.take, after.done).as_bytes(), 0o600, true)
}

/// What a server did with a text it was given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Taken {
    /// It is the one the server holds now.
    New(NetworkSite),
    /// The server holds this very text already.
    Same(NetworkSite),
}

impl Taken {
    #[must_use]
    pub fn site(&self) -> &NetworkSite {
        match self {
            Taken::New(site) | Taken::Same(site) => site,
        }
    }

    /// The line of `azproxy apply` and of the log.
    #[must_use]
    pub fn line(&self) -> String {
        let site = self.site();
        let word = if matches!(self, Taken::New(_)) { "taken" } else { "held already" };
        format!("{} {} the network {}: {word}", site.host, if site.gone { "is out of" } else { "is a site of" }, site.network)
    }
}

/// Checks a signed text and keeps it when it was issued after the one that is held. The file is read, compared and written under a lock.
///
/// # Errors
///
/// A refusal (2) for a server that trusts no owner key, a text that does not verify, one of a network this server is no member of, one that is
/// older than the one held (`network-site-older`), and another one of the same second (`network-site-conflict`); an IO failure (74).
pub fn accept(store: &Store, text: &str, now: u64) -> Result<Taken, Failure> {
    let refused = |code: &'static str, words: String| Failure::new(exit::REFUSED, code, words);
    let owner = control::read_trusted(store)?.ok_or_else(|| refused("no-owner-control-key", "this server trusts no owner key yet: run azproxy trust with the public control key of the owner".to_string()))?;
    let site = open(&owner, text, now).map_err(|refusal| Failure::new(exit::REFUSED, refusal.code, refusal.text))?;
    serverlist::has_to_be_in(store, &site.network, &site.origin, "network-site-network")?;
    let root = store.root();
    perm::make_private_dir(&dir(store))?;
    perm::make_private_dir(&dir(store).join(&site.network))?;
    let path = file(store, &site.network, &site.host);
    let _lock = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&path)).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))?;
    let too_early = |why: &str, dated: u64| format!("the text of {} is not taken: {why}, dated {dated}", site.host);
    let take = marks(store, &site.host)?.take;
    if site.issued < take {
        return Err(refused("network-site-older", too_early("the site was taken away from this server after it", take - 1)));
    }
    // A damaged text is replaced, and so is one of another network with this name: the two were signed on different computers, and their times say nothing.
    match look(store, &site.network, &site.host)? {
        Found::Good((_, before)) if before.origin == site.origin => {
            if before.issued > site.issued {
                return Err(refused("network-site-older", too_early("this server holds a later one", before.issued)));
            }
            if before == site {
                return Ok(Taken::Same(site));
            }
            if before.issued == site.issued {
                return Err(refused("network-site-conflict", too_early("this server holds another one of the same second", before.issued)));
            }
        }
        Found::Good(_) | Found::Nothing | Found::Damaged => {}
    }
    perm::write_file(&path, text.as_bytes(), 0o600, true)?;
    Ok(Taken::New(site))
}

/// The note in the folder of a site that was made here by a text of the network: nothing of it is live yet.
fn first_file(site: &Store) -> PathBuf {
    site.root().join("from-network")
}

/// Whether `site` was made by a text of the network and waits for its first version.
#[must_use]
pub fn waits_for_first(site: &Store) -> bool {
    first_file(site).is_file() && live_of(site).is_none()
}

/// Does what the texts that are held for `host` say: makes the site when a network has it, or takes it away when none has it any more. The line
/// for the log when something changed.
///
/// # Errors
///
/// The refusal of [`crate::store::room_for`]; an IO failure (74), also for a text or a mark that cannot be read: nothing was changed then.
pub fn settle(store: &Store, limits: &Limits, host: &str, now: u64) -> Result<Option<String>, Failure> {
    let mut texts = that_count(store, host)?;
    if texts.iter().any(|text| !text.gone) {
        // One that could not be read when the owner took the site away from this server lies there still.
        let take = marks(store, host)?.take;
        texts.retain(|text| text.gone || text.issued >= take);
    }
    let Some(last) = texts.first() else { return Ok(None) };
    let site = store.site(host)?;
    let there = site.root().is_dir();
    let Some(text) = texts.iter().find(|text| !text.gone) else {
        if last.issued < marks(store, host)?.done {
            return Ok(None);
        }
        if !there {
            // It is followed: a site of that name that the owner puts here later stays.
            followed(store, host)?;
            return Ok(None);
        }
        let said = control::remove_site(store, host, now, last.issued)?;
        return Ok(Some(format!("{said}: the owner took it away from the network {}", last.network)));
    };
    // A site that is here without a version and without a publisher was begun and not finished: the power may have gone.
    if !there || (load_publisher(&site)?.is_none() && live_of(&site).is_none()) {
        crate::store::room_for(store, host, limits)?;
        // First what the site may take, then the site.
        if let Some(build) = text.approval.as_ref() {
            if approval::load(store, host)?.is_none() {
                approval::set(store, host, Some(build), &limits.sdt)?;
            }
        }
        let site = store.ensure_site(host)?;
        perm::write_file(&first_file(&site), b"", 0o600, true)?;
        save_publisher(&site, &text.publisher)?;
        return Ok(Some(format!("{host}: a new site here, by the word of the owner for the network {}", text.network)));
    }
    if first_file(&site).is_file() && live_of(&site).is_some() {
        // The first version goes live at once, for the others show it already; from then on the site is as on them.
        if text.mode == Mode::Staged {
            Plan::update(&site, |plan| {
                plan.mode = Mode::Staged;
                Ok(())
            })?;
        }
        fs::remove_file(first_file(&site)).map_err(|error| Failure::io(&first_file(&site).display().to_string(), &error))?;
    }
    Ok(None)
}

/// [`settle`] for every text that this server holds. A failure is said once, not at every look.
#[must_use]
pub fn settle_all(store: &Store, limits: &Limits, now: u64) -> Vec<String> {
    let hosts = match hosts(store) {
        Ok(hosts) => hosts,
        Err(failure) => return say_once(store, "-all", format!("the sites of the networks are not known: {}", failure.message)).into_iter().collect(),
    };
    hosts
        .iter()
        .filter_map(|host| match settle(store, limits, host, now) {
            Ok(line) => line,
            Err(failure) => say_once(store, host, format!("{host}: the word of the network is not followed: {}", failure.message)),
        })
        .collect()
}

/// Why a site that waits for its first version must not take one yet, `None` when it may. `closed` says that a server of the network named
/// settings of its visitors.
#[must_use]
pub fn not_yet(store: &Store, host: &str, closed: bool) -> Option<String> {
    let site = store.site(host).ok()?;
    let texts = match held_everywhere(store, host) {
        Ok(texts) => texts,
        Err(failure) => return Some(format!("{host}: who may see it is not known: {}", failure.message)),
    };
    let closed = closed || texts.iter().any(|text| !text.gone && text.closed);
    // Settings that cannot be read are not none.
    let known = !matches!(crate::visitor::access::held_text(&site), Ok(None));
    (closed && !known).then(|| format!("{host}: only some visitors may see it, and this server is not in the settings that say who: the owner deploys it to the network once more"))
}

/// The line, when it is not the one that was said last about `host`: a look comes every minute, and the reason stays for days.
#[must_use]
pub fn say_once(store: &Store, host: &str, line: String) -> Option<String> {
    let path = said_file(store, host);
    if fs::read_to_string(&path).is_ok_and(|before| before == line) {
        return None;
    }
    // drop: a note that cannot be written costs only that the line comes again
    let _ = perm::make_private_dir(&store.room_root().join("network-site-said")).and_then(|()| perm::write_file(&path, line.as_bytes(), 0o600, true));
    Some(line)
}

fn said_file(store: &Store, host: &str) -> PathBuf {
    store.room_root().join("network-site-said").join(format!("{host}.txt"))
}

/// `azproxy apply` with such a text: takes it and does what it says.
///
/// # Errors
///
/// As [`accept`] and [`settle`].
pub fn apply(store: &Store, text: &str, now: u64) -> Result<Vec<String>, Failure> {
    let mut limits = Limits::default();
    control::load_limits(store, &mut limits)?;
    let taken = accept(store, text, now)?;
    let mut lines = vec![taken.line()];
    lines.extend(settle(store, &limits, &taken.site().host, now)?);
    Ok(lines)
}

/// The site is taken away from this server by an order of the time `issued`: no text from before brings it back. The word that it is gone from
/// a network stays, for the servers that did not hear it, and so does a text that cannot be read: it may be such a word, and the order holds all the
/// same. Called before the folder of the site goes, [`followed`] after it.
///
/// # Errors
///
/// An IO failure (74).
pub fn forget(store: &Store, host: &str, issued: u64) -> Result<(), Failure> {
    let root = store.root();
    // drop: a note that stays costs only that one line is not said a second time
    let _ = fs::remove_file(said_file(store, host));
    // First the mark, then the texts: a text that a server hands over in between is refused as an earlier one.
    let networks = networks(store)?;
    let mut last = issued;
    for network in &networks {
        match look(store, network, host) {
            Ok(Found::Good((_, text))) => last = last.max(text.issued),
            // drop: the order holds all the same, and a text that cannot be read stays where it is
            Ok(Found::Nothing | Found::Damaged) | Err(_) => {}
        }
    }
    raise(store, host, Marks { take: last.saturating_add(1), done: 0 }, By::Order)?;
    for network in networks {
        let path = file(store, &network, host);
        let _lock = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&path)).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))?;
        match look(store, &network, host) {
            Ok(Found::Good((_, text))) if text.gone => continue,
            Err(_) => continue,
            Ok(Found::Good(_) | Found::Nothing | Found::Damaged) => {}
        }
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(Failure::io(&path.display().to_string(), &error)),
        }
    }
    Ok(())
}

/// The site is away: the words that it is gone are followed, and a site of that name that comes later stays. Only once the folder is away, so
/// that a server whose power goes in between takes it away at the next look.
///
/// # Errors
///
/// An IO failure (74).
pub fn followed(store: &Store, host: &str) -> Result<(), Failure> {
    let root = store.root();
    let mut last = None;
    for network in networks(store)? {
        match look(store, &network, host) {
            Ok(Found::Good((_, text))) if text.gone => last = last.max(Some(text.issued)),
            // drop: one that cannot be read is followed once it can be
            Ok(Found::Good(_) | Found::Nothing | Found::Damaged) | Err(_) => {}
        }
    }
    let Some(last) = last else { return Ok(()) };
    raise(store, host, Marks { done: last.saturating_add(1), take: 0 }, By::Network)
}

#[cfg(feature = "install")]
pub use owner::{forget_last, last, note, tell};

#[cfg(feature = "install")]
mod owner {
    use std::io::Write;

    use azdrive_cli::tools::{
        exit::{self, Failure},
        perm,
    };
    use azul_crypto::Rng;
    use azworkspace_core::ssh::SshTransport;

    use super::{damaged, read, sign, Found, NetworkSite};
    use crate::{home::Home, records::MAX_SKEW_SECONDS, released, serverlist};

    fn last_file(home: &Home, network: &str, host: &str) -> std::path::PathBuf {
        home.dir().join("network-sites").join(network).join(format!("{host}.txt"))
    }

    /// The text of `host` for `network` that this computer signed last and that a server took. The word that the site is gone is noted when no server
    /// took it too. A text of another network with this name, one from before, does not say that the site is on this one. That the owner took a site away counts
    /// until he puts it on a network again.
    ///
    /// # Errors
    ///
    /// A failure (74) when the note is there and cannot be read: it may say that the site was taken away.
    pub fn last(home: &Home, network: &str, host: &str) -> Result<Option<NetworkSite>, Failure> {
        let Some(site) = noted(home, network, host)? else { return Ok(None) };
        let list = serverlist::saved(home, network)?.list();
        Ok((site.gone || list.is_none_or(|list| list.is_of(&site.network, &site.origin))).then_some(site))
    }

    /// The note of what was said last under the name `network`.
    fn noted(home: &Home, network: &str, host: &str) -> Result<Option<NetworkSite>, Failure> {
        let path = last_file(home, network, host);
        let site = match read(&path, released::MAX_RELEASE_BYTES as u64)? {
            Found::Nothing => return Ok(None),
            Found::Good(text) => NetworkSite::parse_body(&text).ok().filter(|site| site.network == network && site.host == host),
            Found::Damaged => None,
        };
        site.map(Some).ok_or_else(|| damaged(&path, "the next deploy of the site to the network writes it anew"))
    }

    /// The next text of `host` for `network` is signed whatever it says: a server lost the site by an order of its own. The note that the site was
    /// taken away from the network stays: without it the next install would put the site on the network again.
    ///
    /// # Errors
    ///
    /// A failure (74) for a note that cannot be read, which may say that the site is gone, and for one that cannot be removed.
    pub fn forget_last(home: &Home, network: &str, host: &str) -> Result<(), Failure> {
        let path = last_file(home, network, host);
        if last(home, network, host)?.is_some_and(|site| site.gone) {
            return Ok(());
        }
        match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(Failure::io(&path.display().to_string(), &error)),
            Ok(()) | Err(_) => Ok(()),
        }
    }

    /// Writes down what this computer said last of a site.
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn note(home: &Home, site: &NetworkSite) -> Result<(), Failure> {
        for folder in [home.dir().join("network-sites"), home.dir().join("network-sites").join(&site.network)] {
            perm::make_private_dir(&folder)?;
        }
        perm::write_file(&last_file(home, &site.network, &site.host), site.body().as_bytes(), 0o600, true)
    }

    /// Signs `site` with the control key of this computer and gives it to `servers`; they tell the others. Nothing is signed when the servers
    /// hold a text that says the same. That a site is gone is said each time: the note of it does not say that a server took it. Its time is after the one of the text before it and after every order of this second.
    ///
    /// `None`: nothing was to be said. Else the servers that hold it now; a server that does not take it is a line on `err`.
    ///
    /// # Errors
    ///
    /// A failure when the text cannot be signed or written down.
    pub fn tell(ssh: &dyn SshTransport, home: &Home, site: &NetworkSite, servers: &[String], now: u64, rng: &mut dyn Rng, err: &mut dyn Write) -> Result<Option<Vec<String>>, Failure> {
        // A damaged note is written anew by what is said now.
        let before = noted(home, &site.network, &site.host).unwrap_or_else(|failure| {
            let _ = writeln!(err, "azproxy: {}", failure.message);
            None
        });
        if !site.gone && before.as_ref().is_some_and(|before| site.says_the_same(before)) {
            return Ok(None);
        }
        let keys = home.control_keys(false)?;
        // One that is dated further ahead than a server takes was taken by none.
        let after = before.filter(|before| before.issued <= now.saturating_add(MAX_SKEW_SECONDS)).map_or(0, |before| before.issued.saturating_add(1));
        let mut site = NetworkSite { issued: site.issued.max(now).saturating_add(1).max(after), ..site.clone() };
        let first = site.issued;
        let told = released::tell_all(ssh, home, servers, now, first, rng, &mut |issued, rng| {
            site.issued = issued;
            sign(&site, &keys.keys, now, rng).map_err(|refusal| Failure::new(exit::FAILED, refusal.code, refusal.text))
        })?;
        for (name, why) in &told.not {
            let _ = writeln!(err, "azproxy: {name} does not tell the others of this site ({why})");
        }
        if !told.names.is_empty() || site.gone {
            note(home, &site)?;
        }
        Ok(Some(told.names))
    }
}

#[cfg(test)]
#[path = "netsite_test.rs"]
mod tests;

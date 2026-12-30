//! Certificates whose key a server has that was taken out of the network.
//!
//! All servers of a network show the same certificate of a website, so each of them has its key. One that is taken out keeps what it has: whoever runs it could go on
//! as the website, wherever he can put himself between a visitor and the network. So a removal gives every website a certificate with a new key, and the old ones are
//! taken back at the authority.
//!
//! Example: `three` goes out of `main` with 40 websites.
//!
//! 1. Each server that stays reads the list without `three` at its next pass and writes down that the certificates that it has are out ([`look`]).
//! 2. The server that orders the certificate of a website asks for a new one, at a place of the website in the next 40 minutes ([`order_due`]): the authority takes a
//!    limited number of orders. When that server is gone or gets none, the next one does it six hours later.
//! 3. The others hear of the new certificate and take it, although their own is good for weeks ([`crate::certshare`]).
//! 4. An hour after the change each server asks the authority to take the old certificate back ([`revoke_due`]). One is enough, and the others hear that it is done. The
//!    request is signed with the key of the certificate itself (RFC 8555, section 7.6): the account that ordered it is ended by then ([`crate::acme_change`]).
//!
//! A certificate that was renewed last week is good for some more weeks too, and the server that went has its key. So a server keeps each certificate of the authority
//! until it ends: `sites/HOST/tls/known/LEAF.pem`, mode 0600. When a server is taken out, these are taken back as well.
//!
//! A server that has an old list still takes the one that went for a member and hands it the new certificate. As soon as it has the new list it counts its own
//! certificate as out and tells the others (`out HOST LEAF` in the list of what it has live), which have the same one. It says so until that certificate ends, also when
//! it has a new one itself: a server that was off meanwhile still shows the old one. Such a word counts once for each removal: a server that a stranger took over
//! cannot make the others order without an end.
//!
//! `sites/HOST/state/cert-out.txt` holds what is known. A certificate that a person put there has no authority that this server could ask: it is marked, and
//! `azproxy status` says what to do.

use std::path::PathBuf;

use azdrive_cli::tools::{exit::Failure, perm};
use azlin_sdt::text::{hex, unhex};
use zeroize::Zeroizing;

use crate::{
    acme::{self, Client, Revoked},
    acme_site::{self, Settings, DAY},
    certs,
    limits::Limits,
    serverlist::{Origin, ServerList},
    store::Store,
    tls::Policy,
};

const HEADER: &str = "azproxy-cert-out 1";
/// The key of a new account comes from the computer of the owner after the new list, and an order with the old one would fail.
const FIRST: u64 = 300;
/// The seconds between the orders of two websites of a server.
const APART: u64 = 60;
/// The most seconds over which the orders of a server are spread.
const MOST_SPREAD: u64 = 3 * DAY;
/// The seconds after which the next server does what the one before it did not.
const NEXT_SERVER: u64 = 6 * 3600;
/// The seconds from the change to the end of the old certificate: the other servers take the new one in that time.
const LATER: u64 = 3600;
/// The seconds after which a request to take a certificate back is made again.
const AGAIN: u64 = 6 * 3600;
/// The most certificates that a note names. A website has two at a time, seldom three.
const MOST: usize = 16;

/// Who said that a key is out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    /// The server list of this server.
    List,
    /// Another server of the network.
    Peer,
}

/// Where a certificate is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stand {
    /// Only servers of the network have its key.
    Good,
    /// It is in use, and a server that went has its key, since this time.
    Out { since: u64, from: From },
    /// It is not in use any more, a server that went has its key, and the authority is asked at this time to take it back.
    ToRevoke { at: u64 },
    /// The authority took it back, or this server has nobody to ask.
    Over,
}

/// One certificate that is still good for some time.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Known {
    /// The SHA-256 of the certificate.
    leaf: [u8; 32],
    /// Seconds since 1970 at which it ends.
    end: u64,
    stand: Stand,
    /// The directory of the authority that gave it.
    directory: Option<String>,
}

/// How many servers were ever taken out of a network. The number of one network only rises, and it says nothing about another one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Removals {
    /// The network. Its name does not say which one it is: one that was deleted and founded again has the same.
    pub origin: Origin,
    pub count: usize,
}

/// What a server knows about the certificates of a website.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    /// The removals when this was written.
    removals: Removals,
    /// The number of removals of this network at which the word of another server counted last.
    heard_at: Option<usize>,
    certificates: Vec<Known>,
}

fn file(site: &Store) -> PathBuf {
    site.state_dir().join("cert-out.txt")
}

/// What another server said, until the next pass reads it. A file of its own, so that two threads do not write one.
fn heard_file(site: &Store) -> PathBuf {
    site.state_dir().join("cert-out-heard")
}

fn copy_file(site: &Store, leaf: &[u8; 32]) -> PathBuf {
    site.tls_dir().join("known").join(format!("{}.pem", hex(leaf)))
}

fn remove_if_there(path: &PathBuf) -> Result<(), Failure> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(Failure::io(&path.display().to_string(), &error)),
        Ok(()) | Err(_) => Ok(()),
    }
}

impl Stand {
    fn words(self) -> String {
        match self {
            Stand::Good => "good".to_string(),
            Stand::Out { since, from: From::List } => format!("out-by-list {since}"),
            Stand::Out { since, from: From::Peer } => format!("out-by-peer {since}"),
            Stand::ToRevoke { at } => format!("to-revoke {at}"),
            Stand::Over => "over".to_string(),
        }
    }

    fn parse(text: &str) -> Option<Stand> {
        let (word, time) = text.split_once(' ').map_or((text, None), |(word, time)| (word, time.parse::<u64>().ok()));
        match (word, time) {
            ("good", None) => Some(Stand::Good),
            ("out-by-list", Some(since)) => Some(Stand::Out { since, from: From::List }),
            ("out-by-peer", Some(since)) => Some(Stand::Out { since, from: From::Peer }),
            ("to-revoke", Some(at)) => Some(Stand::ToRevoke { at }),
            ("over", None) => Some(Stand::Over),
            _ => None,
        }
    }

    /// Whether a server that went has the key.
    const fn is_out(self) -> bool {
        match self {
            Stand::Good => false,
            Stand::Out { .. } | Stand::ToRevoke { .. } | Stand::Over => true,
        }
    }
}

impl Note {
    fn to_text(&self) -> String {
        let heard = self.heard_at.map_or_else(|| "-".to_string(), |at| at.to_string());
        let line = |known: &Known| format!("{} {} {} {}\n", hex(&known.leaf), known.end, known.directory.as_deref().unwrap_or("-"), known.stand.words());
        format!("{HEADER}\nremovals {} {}\nheard {heard}\n{}", self.removals.count, hex(&self.removals.origin), self.certificates.iter().map(line).collect::<String>())
    }

    fn parse(text: &str) -> Option<Note> {
        let mut lines = text.strip_suffix('\n')?.lines();
        lines.next().filter(|line| *line == HEADER)?;
        let (count, origin) = lines.next()?.strip_prefix("removals ")?.split_once(' ')?;
        let removals = Removals { origin: unhex::<16>(origin)?, count: count.parse().ok()? };
        let heard_at = match lines.next()?.strip_prefix("heard ")? {
            "-" => None,
            at => Some(at.parse().ok()?),
        };
        let one = |line: &str| {
            let mut words = line.splitn(4, ' ');
            let (leaf, end, directory) = (unhex::<32>(words.next()?)?, words.next()?.parse().ok()?, words.next()?);
            Some(Known { leaf, end, directory: (directory != "-").then(|| directory.to_string()), stand: Stand::parse(words.next()?)? })
        };
        Some(Note { removals, heard_at, certificates: lines.map(one).collect::<Option<Vec<Known>>>()? })
    }

    fn find(&self, leaf: &[u8; 32]) -> Option<&Known> {
        self.certificates.iter().find(|known| known.leaf == *leaf)
    }
}

/// A note as the disk has it.
enum Read {
    Nothing,
    Note(Note),
    Damaged,
}

fn read(site: &Store) -> Read {
    match Store::read_text(&file(site)) {
        Ok(text) => Note::parse(&text).map_or(Read::Damaged, Read::Note),
        Err(failure) if failure.code == "file-missing" => Read::Nothing,
        Err(_) => Read::Damaged,
    }
}

fn note_of(site: &Store) -> Option<Note> {
    match read(site) {
        Read::Note(note) => Some(note),
        Read::Nothing | Read::Damaged => None,
    }
}

fn save(site: &Store, note: &Note) -> Result<(), Failure> {
    perm::make_private_dir(&site.state_dir())?;
    perm::write_file(&file(site), note.to_text().as_bytes(), 0o600, true)
}

/// Whether a server that went has the key of the certificate `leaf`.
#[must_use]
pub fn is_out(site: &Store, leaf: &[u8; 32]) -> bool {
    note_of(site).is_some_and(|note| note.find(leaf).is_some_and(|known| known.stand.is_out()))
}

/// The certificate that the website showed at the last look, when a server that went has its key.
#[must_use]
pub fn shown_out(site: &Store) -> Option<[u8; 32]> {
    note_of(site)?.certificates.iter().find(|known| matches!(known.stand, Stand::Out { .. })).map(|known| known.leaf)
}

/// The certificates of the website whose keys a server has that went, for the other servers: the one in use, and the ones of before that have not ended at `now`.
/// Another server may still show one of these.
#[must_use]
pub fn told_out(site: &Store, now: u64) -> Vec<[u8; 32]> {
    let Some(note) = note_of(site) else { return Vec::new() };
    note.certificates.iter().filter(|known| known.stand.is_out() && known.end > now).map(|known| known.leaf).collect()
}

/// Another server of the network says that a server that went has the key of the certificate `leaf`. It counts for the one that is in use here, at the next pass.
/// The others name the ones of before too. There is room for one word, so one about a certificate that is not in use here is not written down.
///
/// # Errors
///
/// An IO failure (74).
pub fn hear(site: &Store, host: &str, leaf: &[u8; 32], limits: &Limits, now: u64) -> Result<(), Failure> {
    let Some(note) = note_of(site) else { return Ok(()) };
    if note.heard_at == Some(note.removals.count) || note.find(leaf).is_none_or(|known| known.stand != Stand::Good) || acme_site::leaf_of_site(site, host, limits, now) != Some(*leaf) {
        return Ok(());
    }
    perm::write_file(&heard_file(site), format!("{}\n", hex(leaf)).as_bytes(), 0o600, true)
}

/// Whether a pass has to look at a website whose files did not change: another server said something, or a time has come.
#[must_use]
pub fn has_work(site: &Store, now: u64) -> bool {
    heard_file(site).is_file() || note_of(site).is_some_and(|note| note.certificates.iter().any(|known| known.end <= now))
}

/// Compares what is noted about `host` with the certificate that is there now and with the number of servers that were ever taken out of the network. The lines are
/// for the log.
///
/// Example: the note has 3 removals of `main`, and this server is in `shop` now, from which nobody went. The note then has 0 of `shop`, and the first server that goes
/// from there counts.
///
/// # Errors
///
/// An IO failure (74).
pub fn look(site: &Store, host: &str, removals: Removals, limits: &Limits, now: u64) -> Result<Vec<String>, Failure> {
    let bundle = match perm::read_capped(&site.bundle_file(), certs::bundle_cap(limits) as u64) {
        Ok(bundle) => Zeroizing::new(bundle),
        // Without a certificate nothing is out.
        Err(_) => return Ok(Vec::new()),
    };
    // One that does not serve is said by the look at the certificate itself.
    let Ok(loaded) = certs::check(&bundle, limits, Policy::Hybrid, now, Some(host)) else { return Ok(Vec::new()) };
    if loaded.facts.self_issued {
        return Ok(Vec::new());
    }
    let (leaf, mut lines) = (loaded.leaf_sha256, Vec::new());
    let before = read(site);
    let mut note = match &before {
        Read::Note(note) => note.clone(),
        Read::Nothing => Note { removals, heard_at: None, certificates: Vec::new() },
        // What was out is not known any more, so the one in use counts as out.
        Read::Damaged => Note { removals, heard_at: None, certificates: vec![Known { leaf, end: loaded.facts.not_after, stand: Stand::Out { since: now, from: From::List }, directory: directory_of(site) }] },
    };
    let is_same_network = removals.origin == note.removals.origin;
    let has_removal = is_same_network && removals.count > note.removals.count;
    for known in &mut note.certificates {
        let is_shown = known.leaf == leaf;
        known.stand = match known.stand {
            Stand::Good if has_removal && is_shown => {
                lines.push(format!("{host}: a server that was taken out of the network has the key of the certificate: {}", if known.directory.is_some() { "a new one is ordered" } else { "it needs a new one" }));
                Stand::Out { since: now, from: From::List }
            }
            Stand::Good if has_removal => Stand::ToRevoke { at: now + LATER },
            Stand::Out { .. } if !is_shown => Stand::ToRevoke { at: now + LATER },
            // Somebody put it back.
            Stand::ToRevoke { .. } | Stand::Over if is_shown => Stand::Out { since: now, from: From::List },
            stand => stand,
        };
    }
    if is_same_network {
        note.removals.count = note.removals.count.max(removals.count);
    } else {
        note.removals = removals;
        note.heard_at = None;
    }
    if note.find(&leaf).is_none() {
        let directory = directory_of(site);
        note.certificates.push(Known { leaf, end: loaded.facts.not_after, stand: Stand::Good, directory });
    }
    let heard = Store::read_text(&heard_file(site)).ok().and_then(|text| unhex::<32>(text.trim()));
    if let Some(known) = note.certificates.iter_mut().find(|known| heard == Some(known.leaf) && known.leaf == leaf && known.stand == Stand::Good) {
        if note.heard_at != Some(note.removals.count) {
            known.stand = Stand::Out { since: now, from: From::Peer };
            note.heard_at = Some(note.removals.count);
            lines.push(format!("{host}: another server says that one that was taken out of the network has the key of the certificate: a new one is needed"));
        }
    }
    // The oldest go first. A website has more than a few only when somebody changes its certificate again and again.
    note.certificates.sort_by_key(|known| std::cmp::Reverse((known.leaf == leaf, known.end)));
    let (stay, go): (Vec<Known>, Vec<Known>) = note.certificates.into_iter().enumerate().map(|(at, known)| (at < MOST && known.end > now, known)).fold((Vec::new(), Vec::new()), |(mut stay, mut go), (stays, known)| {
        if stays { stay.push(known) } else { go.push(known) }
        (stay, go)
    });
    note.certificates = stay;
    if note.find(&leaf).is_some_and(|known| known.directory.is_some()) && !copy_file(site, &leaf).is_file() {
        for folder in [site.tls_dir(), site.tls_dir().join("known")] {
            perm::make_private_dir(&folder)?;
        }
        perm::write_file(&copy_file(site, &leaf), &bundle, 0o600, true)?;
    }
    match &before {
        Read::Note(before) if *before == note => {}
        Read::Note(_) | Read::Nothing | Read::Damaged => save(site, &note)?,
    }
    for known in go {
        remove_if_there(&copy_file(site, &known.leaf))?;
    }
    remove_if_there(&heard_file(site))?;
    Ok(lines)
}

/// The authority of the website, when it is kept by one.
fn directory_of(site: &Store) -> Option<String> {
    Settings::load(site).ok().map(|settings| settings.directory)
}

/// The place of this server among the ones that may order the certificate of `host`: 0 for the first. The one that ordered so far is the first as long as it is in the
/// network, and the others come in the order of [`crate::orderer`].
fn place(site: &Store, host: &str, list: &ServerList, own: &str) -> u64 {
    // Without such a file this server orders.
    let Some(orderer) = acme_site::orderer_of_site(site) else { return 0 };
    let names: Vec<&str> = list.members.iter().map(|member| member.name.as_str()).collect();
    let is_there = names.contains(&orderer.as_str());
    let others: Vec<&str> = crate::orderer::ranked(&names, host).into_iter().filter(|name| *name != orderer).collect();
    let at = others.iter().position(|name| *name == own).unwrap_or(others.len());
    (at + usize::from(is_there)) as u64
}

/// The time at which this server orders a new certificate, because a server that went has the key of the one in use. `None` when nobody has. `in_use` is the digest
/// of the certificate in the file of the website, `sites` says how many websites this server has.
///
/// The note alone does not say which one is in use: when the state folder cannot be written, the new certificate is in its place and the note still has the old one as
/// the one that is shown. Each pass would order one more, and the authority gives five in a week.
#[must_use]
pub fn order_due(site: &Store, host: &str, list: &ServerList, own: &str, sites: usize, in_use: &[u8; 32]) -> Option<u64> {
    let since = match note_of(site)?.find(in_use)?.stand {
        Stand::Out { since, .. } => since,
        Stand::Good | Stand::ToRevoke { .. } | Stand::Over => return None,
    };
    let span = (sites as u64).saturating_mul(APART).min(MOST_SPREAD);
    // By the website alone: all servers have the same order of the websites.
    Some(since + FIRST + acme_site::spread(host.as_bytes(), span) + NEXT_SERVER * place(site, host, list, own))
}

/// Asks the authorities to take back what is due. A line for the log for each certificate that was taken back or was not.
///
/// # Errors
///
/// An IO failure (74).
pub fn revoke_due(site: &Store, host: &str, limits: &Limits, connect: crate::acme_serve::Connect<'_>, sleep: &dyn Fn(u64), now: u64) -> Result<Vec<String>, Failure> {
    let Some(mut note) = note_of(site) else { return Ok(Vec::new()) };
    let mut lines = Vec::new();
    for known in &mut note.certificates {
        let Stand::ToRevoke { at } = known.stand else { continue };
        if at > now {
            continue;
        }
        let copy = copy_file(site, &known.leaf);
        let Some(directory) = known.directory.clone().filter(|_| copy.is_file()) else {
            known.stand = Stand::Over;
            continue;
        };
        known.stand = match revoke(&copy, &directory, limits, connect, sleep, now) {
            Ok(Revoked::Now) => {
                lines.push(format!("{host}: {} has taken the certificate {} back, whose key a server has that was taken out", acme::host_name(&directory), &hex(&known.leaf)[..16]));
                Stand::Over
            }
            Ok(Revoked::Before) => Stand::Over,
            Err(failure) => {
                lines.push(format!("{host}: {} has not taken the certificate {} back: {}. It is asked again in 6 h", acme::host_name(&directory), &hex(&known.leaf)[..16], failure.message));
                Stand::ToRevoke { at: now + AGAIN }
            }
        };
    }
    if note_of(site).as_ref() != Some(&note) {
        save(site, &note)?;
    }
    // The key is of no use any more.
    for known in note.certificates.iter().filter(|known| known.stand == Stand::Over) {
        remove_if_there(&copy_file(site, &known.leaf))?;
    }
    Ok(lines)
}

fn revoke(copy: &PathBuf, directory: &str, limits: &Limits, connect: crate::acme_serve::Connect<'_>, sleep: &dyn Fn(u64), now: u64) -> Result<Revoked, Failure> {
    let bundle = Zeroizing::new(perm::read_capped(copy, certs::bundle_cap(limits) as u64)?);
    let (chain, key) = certs::split_bundle(&bundle, limits)?;
    let key = Zeroizing::new(key);
    let key = acme::key_from_pem(&String::from_utf8_lossy(&key), "the key of the certificate")?;
    let transport = connect(directory, now).map_err(|why| Failure::new(azdrive_cli::tools::exit::TRY_LATER, "acme-unreachable", why))?;
    let settings = acme::Settings { directory: directory.to_string(), email: None, agree_terms: false, dns_wait: 0 };
    Client::new(&*transport, &key, settings, sleep)?.revoke(&chain)
}

/// What the status of the certificate adds. `None` when no server that went has the key of the one in use.
#[must_use]
pub fn words(site: &Store, host: &str) -> Option<String> {
    let note = note_of(site)?;
    let known = note.certificates.iter().find(|known| matches!(known.stand, Stand::Out { .. }))?;
    let next = if known.directory.is_some() && site.acme_file().is_file() { "a new one with a new key is ordered by itself".to_string() } else { format!("put a new one with a new key in place: azproxy cert {host} --cert FILE --key FILE") };
    Some(format!("A server that was taken out of the network has the key of this certificate: {next}."))
}

#[cfg(test)]
#[path = "cert_out_test.rs"]
mod tests;

//! The signed proxy list of a network: which servers are in it, the fingerprint of the key of each, the id of its key for links, its addresses and its place. The
//! owner's computer writes it at `azproxy install --network NAME` and `azproxy remove NAME`, signs it with the control key and gives it
//! to every server of the network; each server keeps the list with the highest serial that the owner signed, and asks the other
//! servers of the list for a newer one every `poll-seconds`, so a list reaches a server that was off when it was given.
//!
//! ```text
//! azproxy-proxy-list 2
//! network main
//! serial 4
//! issued 1800000000
//! proxy fra1 id 3f9a0c...(32 hex) link 51c7...(96 hex) addr 203.0.113.10 addr 2001:db8::10 place 50.11,8.68 label Frankfurt
//! proxy sfo1 id 9b21e4... link 0d44... addr 198.51.100.7 place 37.77,-122.42
//! sig HEX
//! ```
//!
//! The signature covers every byte before the line `sig`, with the domain [`DOMAIN`], and is checked before the body is read. A server
//! takes a list whose serial is higher than the one it holds; the same serial is taken only with the same bytes, so a second list of the
//! same number (signed twice by mistake) is refused and the first one stays. A peer is asked at
//! `http://ADDRESS/.well-known/azproxy-list/NETWORK` on port 80 (the port of the redirect listener): plain HTTP is enough because a
//! list that the owner did not sign is never taken, and one with a lower serial is never taken either.

use std::{
    fs,
    net::IpAddr,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::text::{hex, unhex_vec};
use azul_crypto::{
    sig::{self, SigSet, SigningKeys, VerifyKeys},
    Policy, Rng,
};
use azul_storage::{CallLimits, ExpectedBody, HttpCall, Method, RequestTimeout, Transport};

/// The id of a server on the links between the servers of a network.
pub use azlin_mesh::Id as LinkId;

use crate::{
    control,
    limits::Limits,
    position::Position,
    records::{Refusal, MAX_SIGNATURE_HEX, MAX_SKEW_SECONDS},
    server::Clock,
    store::Store,
};

/// The first line of a list.
pub const LIST_HEADER: &str = "azproxy-proxy-list 2";
/// How the first line starts in every version.
const FORM: &str = "azproxy-proxy-list ";
/// The code of the failure for a list of another version ([`Kept::OtherForm`]).
pub const OTHER_FORM: &str = "list-other-form";
/// The domain of the signature: a signature of a list is no signature of a record or a file.
pub const DOMAIN: &str = "azproxy-proxy-list-1";
/// The most bytes of a list with its signature.
pub const MAX_LIST_BYTES: usize = 64 * 1024;
/// The most servers in one list.
pub const MAX_PROXIES: usize = 64;
/// The most addresses of one server.
pub const MAX_ADDRESSES: usize = 4;
/// The most lists a server holds (one for each network it is in).
pub const MAX_LISTS: usize = 16;
/// The path under which a server gives its lists to its peers.
pub static PATH_PREFIX: &str = "/.well-known/azproxy-list/";
/// The seconds a peer has to answer.
pub const PEER_SECONDS: u64 = 10;
/// How long the first look after a start waits for the peers, which are all asked at once ([`ListPuller::first_look`]).
const FIRST_LOOK: Duration = Duration::from_secs(2);

/// One server of a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    /// The name of the server on the owner's computer.
    pub name: String,
    /// The fingerprint of the key of the server (`records::fingerprint`, 32 hexadecimal digits).
    pub id: String,
    /// The id of the key with which it says on a link who it is ([`crate::store::Store::link_key`]).
    pub link: azlin_mesh::Id,
    /// The addresses the server is reached at.
    pub addresses: Vec<IpAddr>,
    /// Where it was declared to be.
    pub place: Option<Position>,
    /// The port its peers ask it on (its redirect listener), when it is not 80.
    pub port: Option<u16>,
}

/// The list of a network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxyList {
    pub network: String,
    /// Rises with every list the owner signs for the network.
    pub serial: u64,
    /// Seconds since 1970 when it was signed.
    pub issued: u64,
    /// The servers, in the order of their names.
    pub members: Vec<Member>,
}

fn malformed(text: impl Into<String>) -> Refusal {
    Refusal::new("list-malformed", text)
}

fn number(text: &str, what: &str) -> Result<u64, Refusal> {
    if text.is_empty() || text.len() > 20 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(malformed(format!("the {what} is a whole number")));
    }
    text.parse().map_err(|_| malformed(format!("the {what} is a whole number")))
}

impl Member {
    /// The line of the member in the list.
    #[must_use]
    pub fn line(&self) -> String {
        let mut line = format!("proxy {} id {} link {}", self.name, self.id, self.link);
        for address in &self.addresses {
            line.push_str(&format!(" addr {address}"));
        }
        if let Some(port) = self.port {
            line.push_str(&format!(" port {port}"));
        }
        if let Some(place) = &self.place {
            line.push_str(&format!(" place {}", place.coordinates()));
            if let Some(label) = &place.label {
                line.push_str(&format!(" label {label}"));
            }
        }
        line
    }

    /// Reads the line of a member.
    ///
    /// # Errors
    ///
    /// `list-malformed` naming the part that is wrong.
    pub fn from_line(line: &str) -> Result<Member, Refusal> {
        let rest = line.strip_prefix("proxy ").ok_or_else(|| malformed("a server line starts with \"proxy NAME\""))?;
        let (fields, label) = match rest.split_once(" label ") {
            Some((fields, label)) => (fields, Some(label)),
            None => (rest, None),
        };
        let mut words = fields.split(' ');
        let name = words.next().unwrap_or_default();
        if !crate::home::valid_name(name) {
            return Err(malformed(format!("{name:?} cannot name a server")));
        }
        if words.next() != Some("id") {
            return Err(malformed(format!("the line of {name} has \"id HEX\" after the name")));
        }
        let id = words.next().unwrap_or_default();
        if id.len() != crate::records::FINGERPRINT_DIGITS || !id.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(malformed(format!("the id of {name} is {} lower case hexadecimal digits", crate::records::FINGERPRINT_DIGITS)));
        }
        if words.next() != Some("link") {
            return Err(malformed(format!("the line of {name} has \"link HEX\" after the id")));
        }
        let link = words.next().and_then(azlin_mesh::Id::parse).ok_or_else(|| malformed(format!("the link id of {name} is 96 lower case hexadecimal digits")))?;
        let mut member = Member { name: name.to_string(), id: id.to_string(), link, addresses: Vec::new(), place: None, port: None };
        let mut place: Option<&str> = None;
        while let Some(key) = words.next() {
            let value = words.next().ok_or_else(|| malformed(format!("the line of {name} ends with {key:?} and no value")))?;
            match key {
                "addr" if place.is_none() => {
                    if member.addresses.len() == MAX_ADDRESSES {
                        return Err(malformed(format!("a server has at most {MAX_ADDRESSES} addresses")));
                    }
                    let address: IpAddr = value.parse().map_err(|_| malformed(format!("{value:?} is no address")))?;
                    if member.addresses.contains(&address) {
                        return Err(malformed(format!("the address {address} is named twice")));
                    }
                    member.addresses.push(address);
                }
                "port" if place.is_none() && member.port.is_none() => {
                    member.port = Some(value.parse::<u16>().ok().filter(|port| *port != 0 && *port != 80).ok_or_else(|| malformed(format!("the port of {name} is from 1 to 65535 and not 80 (80 is written as no port)")))?);
                }
                "place" if place.is_none() => place = Some(value),
                _ => return Err(malformed(format!("the line of {name} has {key:?} where it has addr, port, place or label, in that order"))),
            }
        }
        member.place = match (place, label) {
            (Some(place), label) => Some(Position::parse(place, label).map_err(|failure| malformed(failure.message))?),
            (None, Some(_)) => return Err(malformed(format!("the line of {name} has a label and no place"))),
            (None, None) => None,
        };
        // The one way to write the line: anything else (two spaces, a label with spaces around it) is refused.
        if member.line() != line {
            return Err(malformed(format!("the line of {name} is not written the one way a server line is written")));
        }
        Ok(member)
    }
}

impl ProxyList {
    /// The text that is signed: everything before the line `sig`.
    #[must_use]
    pub fn body(&self) -> String {
        let mut text = format!("{LIST_HEADER}\nnetwork {}\nserial {}\nissued {}\n", self.network, self.serial, self.issued);
        for member in &self.members {
            text.push_str(&member.line());
            text.push('\n');
        }
        text
    }

    /// Reads a body (the text before the line `sig`). Nothing is checked of a signature here.
    ///
    /// # Errors
    ///
    /// `list-too-large` over a cap, `list-malformed` for a text that is not exactly this shape.
    pub fn parse_body(text: &str) -> Result<ProxyList, Refusal> {
        if text.len() > MAX_LIST_BYTES {
            return Err(Refusal::new("list-too-large", format!("a list is at most {MAX_LIST_BYTES} bytes")));
        }
        if !text.ends_with('\n') {
            return Err(malformed("a list ends with a line break"));
        }
        let mut lines = text.lines();
        if lines.next() != Some(LIST_HEADER) {
            return Err(malformed(format!("a list starts with the line {LIST_HEADER:?}")));
        }
        let mut field = |name: &str| -> Result<&str, Refusal> { lines.next().and_then(|line| line.strip_prefix(name)).and_then(|rest| rest.strip_prefix(' ')).ok_or_else(|| malformed(format!("the next line is \"{name} VALUE\""))) };
        let network = field("network")?.to_string();
        if !crate::home::valid_name(&network) {
            return Err(malformed(format!("{network:?} cannot name a network")));
        }
        let serial = number(field("serial")?, "serial")?;
        let issued = number(field("issued")?, "time of signing")?;
        let mut members: Vec<Member> = Vec::new();
        for line in lines {
            if members.len() == MAX_PROXIES {
                return Err(Refusal::new("list-too-large", format!("a list has at most {MAX_PROXIES} servers")));
            }
            let member = Member::from_line(line)?;
            if let Some(last) = members.last() {
                if last.name >= member.name {
                    return Err(malformed("the servers are listed once each, in the order of their names"));
                }
            }
            if members.iter().any(|other| other.id == member.id || other.link == member.link) {
                return Err(malformed(format!("the id of {} is the id of another server", member.name)));
            }
            members.push(member);
        }
        let list = ProxyList { network, serial, issued, members };
        if list.body() != text {
            return Err(malformed("the list is not written the one way a list is written"));
        }
        Ok(list)
    }

    /// The member whose key has the fingerprint `id`.
    #[must_use]
    pub fn member(&self, id: &str) -> Option<&Member> {
        self.members.iter().find(|member| member.id == id)
    }
}

/// The list signed: its body and the line `sig HEX`.
///
/// # Errors
///
/// `list-signature` when the signature role refuses (the random source, the policy).
pub fn sign(list: &ProxyList, keys: &SigningKeys, now: u64, rng: &mut dyn Rng) -> Result<String, Refusal> {
    let body = list.body();
    let set = sig::sign(&Policy::strongest().at(now), keys, DOMAIN, body.as_bytes(), rng).map_err(|error| Refusal::new("list-signature", format!("the list could not be signed: {error:?}")))?;
    Ok(format!("{body}sig {}\n", hex(&set.to_bytes())))
}

/// The body and the hexadecimal signature of a signed list.
///
/// # Errors
///
/// `list-too-large` over the cap, `list-malformed` for a text whose last line is not `sig HEX`.
pub fn split_signed(text: &str) -> Result<(&str, &str), Refusal> {
    if text.len() > MAX_LIST_BYTES {
        return Err(Refusal::new("list-too-large", format!("a list is at most {MAX_LIST_BYTES} bytes")));
    }
    let trimmed = text.strip_suffix('\n').ok_or_else(|| malformed("a list ends with a line break"))?;
    let at = trimmed.rfind('\n').map_or(0, |at| at + 1);
    let signature = trimmed[at..].strip_prefix("sig ").ok_or_else(|| malformed("the last line of a list is \"sig HEX\""))?;
    if signature.is_empty() || signature.len() > MAX_SIGNATURE_HEX {
        return Err(Refusal::new("list-too-large", format!("a signature is from 1 to {MAX_SIGNATURE_HEX} hexadecimal digits")));
    }
    Ok((&text[..at], signature))
}

/// Checks the signature of a list against the owner key, then reads it.
///
/// # Errors
///
/// `list-signature` for a signature that does not verify, `list-future` for a list signed more than a day ahead of `now`, and the
/// refusals of [`ProxyList::parse_body`].
pub fn open(owner: &VerifyKeys, text: &str, now: u64) -> Result<ProxyList, Refusal> {
    let (body, signature) = split_signed(text)?;
    let policy = Policy::strongest().at(now);
    let bytes = unhex_vec(signature).ok_or_else(|| Refusal::new("list-signature", "the signature is not hexadecimal text"))?;
    let set = SigSet::from_bytes(&bytes, &policy.limits).map_err(|_| Refusal::new("list-signature", "the signature is not a signature set"))?;
    if set.suite != owner.suite || !sig::verify(&policy, owner, DOMAIN, body.as_bytes(), &set).is_verified() {
        return Err(Refusal::new("list-signature", "the signature does not verify against the owner key this server trusts"));
    }
    let list = ProxyList::parse_body(body)?;
    if list.issued > now.saturating_add(MAX_SKEW_SECONDS) {
        return Err(Refusal::new("list-future", format!("the list is dated {} seconds ahead of the clock of this server (the most is {MAX_SKEW_SECONDS})", list.issued - now)));
    }
    Ok(list)
}

/// The folder of the lists in the state folder of a server.
#[must_use]
pub fn dir(root: &Path) -> PathBuf {
    root.join("proxylist")
}

fn file(root: &Path, network: &str) -> PathBuf {
    dir(root).join(format!("{network}.txt"))
}

/// The signed text of the list of `network` that the server holds; `None` when it holds none, or the name can be no network.
///
/// # Errors
///
/// The failure of a file that is there and cannot be read: nobody may take it for no list.
fn read_bytes(root: &Path, network: &str) -> Result<Option<Vec<u8>>, Failure> {
    if !crate::home::valid_name(network) {
        return Ok(None);
    }
    match perm::read_capped(&file(root, network), MAX_LIST_BYTES as u64) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(failure) if failure.code == "file-missing" => Ok(None),
        Err(failure) => Err(failure),
    }
}

/// The signed text of the list of `network` that the server holds, when it holds one and it can be read.
#[must_use]
pub fn held_text(root: &Path, network: &str) -> Option<String> {
    read_bytes(root, network).ok().flatten().and_then(|bytes| String::from_utf8(bytes).ok())
}

/// What the file with the list of a network holds, on a server or on the computer of the owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kept {
    /// There is no such file.
    Nothing,
    List(ProxyList),
    /// The list of another version of azproxy. Nothing of it is read. The next list that the owner signs takes its place.
    OtherForm,
    /// No list at all, and why.
    Damaged(String),
}

/// Why the list of a network that is there says nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unread {
    /// It is of another version of azproxy ([`Kept::OtherForm`]). The owner signs a new one when all servers have this version.
    OtherForm,
    /// It cannot be read ([`Kept::Damaged`]).
    Damaged,
}

impl Unread {
    /// The end of the name of the file that is put beside the list that took its place.
    const fn beside(self) -> &'static str {
        match self {
            Unread::OtherForm => "other-form",
            Unread::Damaged => "damaged",
        }
    }
}

impl Kept {
    /// Reads what stands in `path` (without the signature).
    fn read(bytes: Option<Vec<u8>>, path: &Path) -> Kept {
        let Some(bytes) = bytes else { return Kept::Nothing };
        let Ok(text) = String::from_utf8(bytes) else { return Kept::Damaged(format!("{} is not text", path.display())) };
        let form = |line: &str| line.strip_prefix(FORM).is_some_and(|number| (1..=9).contains(&number.len()) && number.bytes().all(|byte| byte.is_ascii_digit()));
        if text.lines().next().is_some_and(|line| line != LIST_HEADER && form(line)) {
            return Kept::OtherForm;
        }
        split_signed(&text).and_then(|(body, _)| ProxyList::parse_body(body)).map_or_else(|refusal| Kept::Damaged(format!("{}: {refusal}", path.display())), Kept::List)
    }

    /// The list, for a caller to whom one that says nothing is as good as none.
    #[must_use]
    pub fn list(self) -> Option<ProxyList> {
        match self {
            Kept::List(list) => Some(list),
            Kept::Nothing | Kept::OtherForm | Kept::Damaged(_) => None,
        }
    }
}

/// What the server holds for `network` (read without the signature, which was checked when it was taken).
///
/// # Errors
///
/// The failure of a file that cannot be read.
pub fn kept(root: &Path, network: &str) -> Result<Kept, Failure> {
    Ok(Kept::read(read_bytes(root, network)?, &file(root, network)))
}

/// The list of `network` that the server holds.
///
/// # Errors
///
/// As [`kept`], and a config failure (78) for a damaged list, or for one of another version of azproxy ([`OTHER_FORM`]).
pub fn held(root: &Path, network: &str) -> Result<Option<ProxyList>, Failure> {
    match kept(root, network)? {
        Kept::Nothing => Ok(None),
        Kept::List(list) => Ok(Some(list)),
        Kept::Damaged(why) => Err(Failure::config("list-damaged", why)),
        Kept::OtherForm => Err(Failure::config(OTHER_FORM, format!("the server list of {network} is of another version of azproxy: this server gets a new one when all servers of {network} are updated, and talks to no other server until then"))),
    }
}

/// The networks whose list the server holds, in the order of their names, at most [`MAX_LISTS`]; none when they cannot be read.
#[must_use]
pub fn networks(root: &Path) -> Vec<String> {
    read_networks(root).unwrap_or_default()
}

/// Like [`networks`], for a caller who must not take a folder that cannot be read for a server without a network.
///
/// # Errors
///
/// An IO failure (74).
pub fn read_networks(root: &Path) -> Result<Vec<String>, Failure> {
    let folder = dir(root);
    let wrong = |error: &std::io::Error| Failure::io(&folder.display().to_string(), error);
    let entries = match fs::read_dir(&folder) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries.map_err(|error| wrong(&error))?,
    };
    let mut names: Vec<String> = Vec::new();
    for entry in entries {
        let Ok(name) = entry.map_err(|error| wrong(&error))?.file_name().into_string() else { continue };
        names.extend(name.strip_suffix(".txt").filter(|name| crate::home::valid_name(name)).map(str::to_string));
    }
    names.sort();
    names.truncate(MAX_LISTS);
    Ok(names)
}

/// What a server did with a list it was given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Taken {
    /// The list is the one the server holds now; `was` is the serial it held before.
    New { network: String, serial: u64, was: Option<u64> },
    /// The list took the place of a file that said nothing. That one lies beside it, as `NETWORK.other-form` or `NETWORK.damaged`.
    InPlaceOf { network: String, serial: u64, was: Unread },
    /// The server holds this very list already.
    Same { network: String, serial: u64 },
}

impl Taken {
    /// The line of `azproxy apply` and of the log.
    #[must_use]
    pub fn line(&self) -> String {
        match self {
            Taken::New { network, serial, was: Some(was) } => format!("proxy list of {network}: serial {serial} taken (it held {was})"),
            Taken::New { network, serial, was: None } => format!("proxy list of {network}: serial {serial} taken (the first one)"),
            Taken::InPlaceOf { network, serial, was: Unread::OtherForm } => format!("proxy list of {network}: serial {serial} taken, in place of the list of another version"),
            Taken::InPlaceOf { network, serial, was: Unread::Damaged } => format!("proxy list of {network}: serial {serial} taken, in place of a damaged one"),
            Taken::Same { network, serial } => format!("proxy list of {network}: serial {serial} held already"),
        }
    }
}

/// Checks a signed list against the owner key the server trusts and keeps it when its serial is higher than the one held. The file is
/// read, compared and written under a lock, so a list from a peer and one from the owner cannot cross.
///
/// # Errors
///
/// A refusal (2) for a server that trusts no owner key yet, a list that does not verify, an older list (`list-older`) or another list of
/// the same serial (`list-conflict`); a config failure (78) for a held list that is damaged; an IO failure (74).
pub fn accept(store: &Store, text: &str, now: u64) -> Result<Taken, Failure> {
    let owner = control::read_trusted(store)?.ok_or_else(|| Failure::new(exit::REFUSED, "no-owner-control-key", "this server trusts no owner key yet: run azproxy trust with the public control key of the owner"))?;
    let list = open(&owner, text, now).map_err(|refusal| Failure::new(exit::REFUSED, refusal.code, refusal.text))?;
    let root = store.root();
    perm::make_private_dir(&dir(root))?;
    let path = file(root, &list.network);
    let _lock = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&path)).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))?;
    let was = match kept(root, &list.network)? {
        Kept::Nothing => None,
        Kept::List(held) => Some(held.serial),
        // Its number says nothing about the one of the new list, which is of the owner whom this server trusts, or it had not come this far.
        unread @ (Kept::OtherForm | Kept::Damaged(_)) => {
            let was = if unread == Kept::OtherForm { Unread::OtherForm } else { Unread::Damaged };
            if let Some(old) = read_bytes(root, &list.network)? {
                perm::write_file(&path.with_extension(was.beside()), &old, 0o600, true)?;
            }
            perm::write_file(&path, text.as_bytes(), 0o600, true)?;
            return Ok(Taken::InPlaceOf { network: list.network, serial: list.serial, was });
        }
    };
    match was {
        Some(serial) if serial > list.serial => {
            return Err(Failure::new(exit::REFUSED, "list-older", format!("the list of {} has serial {}, and this server holds serial {serial}: a list is taken only when its serial is higher", list.network, list.serial)));
        }
        Some(serial) if serial == list.serial => {
            return if held_text(root, &list.network).as_deref() == Some(text) {
                Ok(Taken::Same { network: list.network, serial })
            } else {
                Err(Failure::new(exit::REFUSED, "list-conflict", format!("the list of {} has serial {serial}, the serial of the list this server holds, and other content: the one held stays. Sign the list again with a higher serial", list.network)))
            };
        }
        _ => {}
    }
    perm::write_file(&path, text.as_bytes(), 0o600, true)?;
    Ok(Taken::New { network: list.network, serial: list.serial, was })
}

/// The answer of the redirect listener to `GET PATH_PREFIX NETWORK`: `None` when the path is not of a list, `Some(None)` when the
/// server holds no list of that name (a 404), and the signed text otherwise.
#[must_use]
pub fn answer(root: &Path, path: &str) -> Option<Option<String>> {
    let network = path.strip_prefix(PATH_PREFIX)?;
    Some(held_text(root, network))
}

/// `http://ADDRESS[:PORT]`: where a peer is asked (its redirect listener; port 80 when it names none).
#[must_use]
pub fn peer_base(address: IpAddr, port: Option<u16>) -> String {
    let port = port.map_or_else(String::new, |port| format!(":{port}"));
    match address {
        IpAddr::V4(v4) => format!("http://{v4}{port}"),
        IpAddr::V6(v6) => format!("http://[{v6}]{port}"),
    }
}

/// The address of the list of `network` on a peer at `address` and `port`.
#[must_use]
pub fn peer_url(address: IpAddr, port: Option<u16>, network: &str) -> String {
    format!("{}{PATH_PREFIX}{network}", peer_base(address, port))
}

/// How a server asks its peers: at the addresses that the owner signed, also when they are of a private network (servers of one provider
/// often share one). The guard of public links (`link-private`) is for addresses that a stranger may have written.
#[must_use]
pub fn peer_transport() -> azdrive_cli::transport::UreqTransport {
    azdrive_cli::transport::UreqTransport::for_links(true)
}

/// What the first look after a start found ([`ListPuller::first_look`]).
#[derive(Debug, Default)]
pub struct FirstLook {
    pub asked: usize,
    pub answered: usize,
    pub lines: Vec<String>,
}

/// Asks the peers of the lists a server holds for newer ones.
pub struct ListPuller<'a> {
    pub store: &'a Store,
    pub limits: &'a Limits,
    pub transport: &'a dyn Transport,
}

impl ListPuller<'_> {
    /// The signed text of the list of `network` that a peer at `address` holds, when it answers with one.
    fn ask(&self, address: IpAddr, port: Option<u16>, network: &str, time: Duration) -> Option<String> {
        let call = HttpCall {
            method: Method::Get,
            url: peer_url(address, port, network),
            headers: Vec::new(),
            body: Vec::new(),
            content_type: String::new(),
            limits: CallLimits { timeout: RequestTimeout::Overall(time), answer: ExpectedBody::Json { max: MAX_LIST_BYTES as u64 } },
        };
        let reply = self.transport.send(&call).ok()?;
        if reply.status != 200 || reply.body.len() > MAX_LIST_BYTES {
            return None;
        }
        String::from_utf8(reply.body).ok()
    }

    /// Takes the list that `peer` has answered with when its serial is higher than the one held here. Returns the line about it when it was taken or refused.
    fn take(&self, network: &str, peer: &str, text: &str, now: u64) -> Option<String> {
        // Only the serial is read before the signature: a peer that holds the same or an older list costs no check.
        let serial = split_signed(text).ok().and_then(|(body, _)| body.lines().nth(2).and_then(|line| line.strip_prefix("serial ")).and_then(|serial| serial.parse::<u64>().ok()))?;
        // A list that can no longer be read has no serial to compare with: only the owner replaces it.
        let Ok(Some(held)) = held(self.store.root(), network) else { return None };
        if serial <= held.serial {
            return None;
        }
        match accept(self.store, text, now) {
            Ok(taken @ (Taken::New { .. } | Taken::InPlaceOf { .. })) => Some(format!("{} from {peer}", taken.line())),
            Ok(Taken::Same { .. }) => None,
            Err(failure) => Some(format!("proxy list of {network}: {peer} offered serial {serial}, refused: {}", failure.message)),
        }
    }

    /// The look before this server answers the others for the first time ([`crate::peers::hub::Hub::open_door`]): it may have been off while a server was taken out. It asks for the
    /// lists alone, every address of every peer at once, and takes [`FIRST_LOOK`] at most. Returns how many peers were asked, how many answered, and the lines.
    #[must_use]
    pub fn first_look(&self, now: u64) -> FirstLook {
        let mut look = FirstLook::default();
        let Ok(own) = control::proxy_fingerprint(self.store) else { return look };
        let lists: Vec<ProxyList> = networks(self.store.root()).iter().filter_map(|network| held(self.store.root(), network).ok().flatten()).collect();
        thread::scope(|scope| {
            let mut asked = Vec::new();
            for list in &lists {
                for peer in list.members.iter().filter(|member| member.id != own) {
                    let threads: Vec<_> = peer.addresses.iter().map(|address| scope.spawn(move || self.ask(*address, peer.port, &list.network, FIRST_LOOK))).collect();
                    asked.push((list, peer, threads));
                }
            }
            look.asked = asked.len();
            for (list, peer, threads) in asked {
                let answers: Vec<String> = threads.into_iter().filter_map(|thread| thread.join().ok().flatten()).collect();
                look.answered += usize::from(!answers.is_empty());
                look.lines.extend(answers.iter().filter_map(|text| self.take(&list.network, &peer.name, text, now)));
            }
        });
        look
    }

    /// One round: each list the server holds, each peer of it (every member but this server), each address of the peer until one
    /// answers. A list with a higher serial is taken. Returns one line for each list that was taken and each list a peer offered that
    /// was refused.
    #[must_use]
    pub fn look(&self, now: u64) -> Vec<String> {
        self.look_and_tell(now, &mut |_| {})
    }

    /// [`ListPuller::look`], which tells `heard` each site of which another server said what it knows of its deploy keys.
    #[must_use]
    pub fn look_and_tell(&self, now: u64, heard: &mut dyn FnMut(&str)) -> Vec<String> {
        let mut lines = Vec::new();
        let Ok(own) = control::proxy_fingerprint(self.store) else { return lines };
        for network in networks(self.store.root()) {
            let Ok(Some(list)) = held(self.store.root(), &network) else { continue };
            for peer in list.members.iter().filter(|member| member.id != own) {
                let Some(text) = peer.addresses.iter().find_map(|address| self.ask(*address, peer.port, &network, Duration::from_secs(PEER_SECONDS))) else { continue };
                lines.extend(self.take(&network, &peer.name, &text, now));
            }
        }
        // Then the versions: a server that was off takes what the others went live with ([`crate::catchup`]).
        lines.extend(crate::catchup::CatchUp { store: self.store, limits: self.limits, transport: self.transport }.look_and_tell(now, heard));
        lines
    }

    /// Looks every `poll-seconds` (spread by a fifth either way) until `stop` is set, and says on `log` what each look took.
    pub fn run(&self, clock: &Clock, stop: &AtomicBool, log: &mut dyn FnMut(&str)) {
        self.run_and_tell(clock, stop, &mut |_, _| {}, log);
    }

    /// [`ListPuller::run`], which calls `heard` after each round with the sites of which another server said what it knows of their deploy keys.
    pub fn run_and_tell(&self, clock: &Clock, stop: &AtomicBool, heard: &mut dyn FnMut(&[String], &mut dyn FnMut(&str)), log: &mut dyn FnMut(&str)) {
        let mut round = 0u64;
        while !stop.load(Ordering::SeqCst) {
            round = round.wrapping_add(1);
            let mut spoken: Vec<String> = Vec::new();
            for line in self.look_and_tell(clock(), &mut |host| spoken.push(host.to_string())) {
                log(&line);
            }
            heard(&spoken, log);
            let wait = self.limits.wait_spread(0, crate::limits::seed_of(&dir(self.store.root()), round));
            for _ in 0..wait.saturating_mul(10) {
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

#[cfg(feature = "install")]
pub use owner::{after_update, build, publish, publish_change, publish_now, saved, undelivered, without_link, AfterUpdate, Published};

#[cfg(feature = "install")]
mod owner {
    use std::{io::Write, net::IpAddr};

    use azdrive_cli::tools::{
        exit::{self, Failure},
        perm,
    };
    use azlin_sdt::network::Network;
    use azul_crypto::Rng;
    use azworkspace_core::ssh::SshTransport;

    use super::{sign, Kept, Member, ProxyList, MAX_ADDRESSES, MAX_LIST_BYTES};
    use crate::{home::Home, mesh::Resolve};

    fn file(home: &Home, network: &str) -> std::path::PathBuf {
        home.dir().join("lists").join(format!("{network}.txt"))
    }

    /// What this computer signed last for `network`.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a file that is no list.
    pub fn saved(home: &Home, network: &str) -> Result<Kept, Failure> {
        let path = file(home, network);
        if !path.is_file() {
            return Ok(Kept::Nothing);
        }
        let bytes = perm::read_capped(&path, MAX_LIST_BYTES as u64)?;
        match Kept::read(Some(bytes), &path) {
            Kept::Damaged(why) => Err(Failure::config("list-damaged", why)),
            kept @ (Kept::Nothing | Kept::List(_) | Kept::OtherForm) => Ok(kept),
        }
    }

    /// The file that names the servers that did not take the list signed last, one in a line. It goes when all of them have it.
    fn undelivered_file(home: &Home, network: &str) -> std::path::PathBuf {
        home.dir().join("lists").join(format!("{network}.undelivered"))
    }

    /// The servers that did not take the list of `network` that was signed last. The next change of the network signs and gives one, and so
    /// does `network add` with a server that is a member already. A server that missed two changes may know nobody that is still in, so
    /// that the others cannot hand it the list.
    #[must_use]
    pub fn undelivered(home: &Home, network: &str) -> Vec<String> {
        std::fs::read_to_string(undelivered_file(home, network)).map(|text| text.lines().map(str::to_string).collect()).unwrap_or_default()
    }

    fn save_undelivered(home: &Home, network: &str, names: &[String]) -> Result<(), Failure> {
        let path = undelivered_file(home, network);
        if !names.is_empty() {
            return perm::write_file(&path, (names.join("\n") + "\n").as_bytes(), 0o600, true);
        }
        match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(Failure::io(&path.display().to_string(), &error)),
            _ => Ok(()),
        }
    }

    /// The list of `network` as this computer knows it now: each member with the fingerprint of its key, the addresses of the host of its
    /// login (looked up when it is a name) and its place. The serial is one above the last one signed here.
    ///
    /// # Errors
    ///
    /// A failure for a member with no record on this computer, or a record or place file that cannot be read.
    pub fn build(home: &Home, network: &Network, resolve: Resolve, now: u64) -> Result<ProxyList, Failure> {
        let mut members = Vec::with_capacity(network.members.len());
        for name in &network.members {
            let record = home.record(name)?;
            let (_, host) = crate::home::split_login(&record.login)?;
            let mut addresses: Vec<IpAddr> = host.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>().map_or_else(|_| resolve(host), |address| vec![address]);
            addresses.truncate(MAX_ADDRESSES);
            let link = record.link.ok_or_else(|| Failure::new(exit::REFUSED, "no-link-key", format!("the azproxy of {name} is of a version that this list does not know: update it (azproxy update --network {}), or take it out as well (azproxy remove {name})", network.name)))?;
            members.push(Member { name: name.clone(), id: crate::records::fingerprint(&record.bridge_public), link, addresses, place: home.place(name)?, port: record.peer_port });
        }
        members.sort_by(|left, right| left.name.cmp(&right.name));
        // Each server says its keys itself. One that says those of another would make a list that every server refuses, and so nobody could be taken out.
        for (at, member) in members.iter().enumerate() {
            if let Some(twin) = members[..at].iter().find(|other| other.id == member.id || other.link == member.link) {
                return Err(Failure::new(exit::REFUSED, "twin-key", format!("{} and {} say that they have the same key, and no list names both. Take out the one that is wrong: azproxy network remove {} NAME", twin.name, member.name, network.name)));
            }
        }
        let serial = saved(home, &network.name)?.list().map_or(1, |list| list.serial.saturating_add(1));
        Ok(ProxyList { network: network.name.clone(), serial, issued: now, members })
    }

    /// What [`publish`] did.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Published {
        pub list: ProxyList,
        /// The servers that hold the list now.
        pub given: Vec<String>,
        /// The servers that did not take it, each with the reason.
        pub failed: Vec<(String, String)>,
    }

    impl Published {
        /// The line that says what happened.
        #[must_use]
        pub fn line(&self) -> String {
            let count = self.list.members.len();
            let mut line = format!("proxy list of {}: serial {}, {count} server{}", self.list.network, self.list.serial, if count == 1 { "" } else { "s" });
            if !self.given.is_empty() {
                line.push_str(&format!("; given to {}", self.given.join(", ")));
            }
            for (name, why) in &self.failed {
                line.push_str(&format!("; {name} did not take it ({why}){}", if self.given.is_empty() { "" } else { ", and gets it from a server that has it when it asks one" }));
            }
            // Nobody has it, so nobody can hand it on: what the list says is not so on any server.
            if self.given.is_empty() && !self.failed.is_empty() {
                line.push_str("; no server has this list, and a server that was taken out keeps its access until one has");
            }
            line.push('\n');
            line
        }
    }

    /// The members of `network` that have not said the id of their key for links: their azproxy is of a version without one.
    ///
    /// # Errors
    ///
    /// A member with no record on this computer, or a damaged one.
    pub fn without_link(home: &Home, network: &Network) -> Result<Vec<String>, Failure> {
        let mut without = Vec::new();
        for name in &network.members {
            if home.record(name)?.link.is_none() {
                without.push(name.clone());
            }
        }
        Ok(without)
    }

    /// What became of the signed list of a network after servers of it were updated ([`after_update`]).
    #[derive(Clone, Debug)]
    pub enum AfterUpdate {
        /// Every server holds the list that says how the servers are now, or this computer has no key to sign one.
        Same,
        /// A new one was signed. [`Published::failed`] names the servers that do not have it.
        Signed(Published),
        /// These servers are to be updated first. Until then every server keeps the list it has, which an older azproxy can read.
        WaitsFor(Vec<String>),
        NotSigned(Failure),
    }

    /// Signs the list of `network` anew when there is none, when it is of another version of azproxy, when a server has another key now, or when a server did
    /// not take the last one, and gives it to all of them.
    #[allow(clippy::too_many_arguments)]
    pub fn after_update(ssh: &dyn SshTransport, home: &Home, network: &Network, resolve: Resolve, now: u64, rng: &mut dyn Rng, err: &mut dyn Write) -> AfterUpdate {
        let mut look = || -> Result<AfterUpdate, Failure> {
            let is_same = match saved(home, &network.name)? {
                // Without the key of the owner this computer never signs one.
                Kept::Nothing if home.control_keys(false).is_err() => return Ok(AfterUpdate::Same),
                Kept::Nothing | Kept::OtherForm | Kept::Damaged(_) => false,
                Kept::List(list) => {
                    let mut same = undelivered(home, &network.name).is_empty();
                    for member in &list.members {
                        same &= !network.members.contains(&member.name) || home.record(&member.name)?.link == Some(member.link);
                    }
                    same
                }
            };
            if is_same {
                return Ok(AfterUpdate::Same);
            }
            let waits_for = without_link(home, network)?;
            if !waits_for.is_empty() {
                return Ok(AfterUpdate::WaitsFor(waits_for));
            }
            publish(ssh, home, network, resolve, now, rng, err).map(AfterUpdate::Signed)
        };
        look().unwrap_or_else(AfterUpdate::NotSigned)
    }

    /// [`publish`] for a program that calls it in its own process: names are looked up by the system, the time and the random
    /// source are the ones of this computer.
    ///
    /// # Errors
    ///
    /// As [`publish`].
    pub fn publish_now(ssh: &dyn SshTransport, home: &Home, network: &Network) -> Result<Published, Failure> {
        publish(ssh, home, network, crate::mesh::system_resolve, crate::clock::now(), &mut azul_crypto::rng::OsRng, &mut std::io::sink())
    }

    /// Signs the list of `network` with the control key of this computer, keeps it in `lists/NETWORK.txt` and gives it to every server of
    /// the network over ssh, one after the other. A server that fails does not stop the others; it is a part of the line, and the servers
    /// that hold the list give it to it at their next look.
    ///
    /// # Errors
    ///
    /// A failure when the list cannot be made or signed, or the file cannot be written.
    #[allow(clippy::too_many_arguments)]
    pub fn publish(ssh: &dyn SshTransport, home: &Home, network: &Network, resolve: Resolve, now: u64, rng: &mut dyn Rng, err: &mut dyn Write) -> Result<Published, Failure> {
        let list = build(home, network, resolve, now)?;
        // What no server would take is not signed, and does not lie here in the place of the list that they have.
        ProxyList::parse_body(&list.body()).map_err(|refusal| Failure::new(exit::REFUSED, refusal.code, refusal.text))?;
        // Never made here: a key that no server trusts signs a list that every server refuses. `install` makes the key and brings it along.
        let keys = home.control_keys(false)?;
        let text = sign(&list, &keys.keys, now, rng).map_err(|refusal| Failure::new(exit::FAILED, refusal.code, refusal.text))?;
        let path = file(home, &network.name);
        if let Some(parent) = path.parent() {
            perm::make_private_dir(parent)?;
        }
        // Written before the list: a command that is stopped between the two, or before a server took it, is made up for by the next one.
        save_undelivered(home, &network.name, &network.members)?;
        perm::write_file(&path, text.as_bytes(), 0o600, true)?;
        let (mut given, mut failed) = (Vec::new(), Vec::new());
        for name in &network.members {
            let mut lines = Vec::new();
            match crate::issue::deliver(ssh, home, name, &text, false, rng, &mut lines, err) {
                Ok(_) => given.push(name.clone()),
                Err(failure) => failed.push((name.clone(), failure.message)),
            }
        }
        save_undelivered(home, &network.name, &failed.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>())?;
        Ok(Published { list, given, failed })
    }

    /// [`publish`] after servers joined or left. The ones in `left` are given the new list too, which names them no more: a server that is
    /// told lets its links to the others go at once, and when the last servers leave together, their list is the empty one, so that they do
    /// not go on as a network of their own. `None` for a network that has no server and lost none, or never had a list.
    ///
    /// # Errors
    ///
    /// As [`publish`]. A server in `left` that cannot be told is a line, no failure: the others refuse it.
    #[allow(clippy::too_many_arguments)]
    pub fn publish_change(ssh: &dyn SshTransport, home: &Home, network: &Network, left: &[&str], resolve: Resolve, now: u64, rng: &mut dyn Rng, out: &mut dyn Write, err: &mut dyn Write) -> Result<Option<Published>, Failure> {
        // Nobody holds a list that was never signed, so the last server that leaves needs no empty one.
        if network.members.is_empty() && (left.is_empty() || saved(home, &network.name)? == Kept::Nothing) {
            return Ok(None);
        }
        let published = publish(ssh, home, network, resolve, now, rng, err)?;
        let mut say = |line: String| out.write_all(line.as_bytes()).map_err(|error| Failure::io("the output", &error));
        say(published.line())?;
        let text = String::from_utf8(perm::read_capped(&file(home, &network.name), MAX_LIST_BYTES as u64)?).map_err(|_| Failure::config("list-damaged", "the list that was signed is not text"))?;
        for name in left {
            let mut lines = Vec::new();
            match crate::issue::deliver(ssh, home, name, &text, false, rng, &mut lines, err) {
                Ok(_) => say(format!("{name} knows that it is out\n"))?,
                Err(failure) => say(format!("{name} was not told that it is out ({}){}\n", failure.message, if published.given.is_empty() { "" } else { "; the others refuse it" }))?,
            }
        }
        Ok(Some(published))
    }
}

#[cfg(test)]
#[path = "proxylist_test.rs"]
mod tests;

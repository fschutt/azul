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
    io::Read as _,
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
    clock::Clock,
    control,
    limits::Limits,
    position::Position,
    records::{Refusal, MAX_SIGNATURE_HEX, MAX_SKEW_SECONDS},
    store::Store,
};

/// The first line of a list.
pub const LIST_HEADER: &str = "azproxy-proxy-list 2";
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

/// What [`open`] calls a list that the owner signed and that is dated ahead of the clock here.
pub static LIST_FUTURE: &str = "list-future";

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
        return Err(Refusal::new(LIST_FUTURE, format!("the list is dated {} seconds ahead of the clock here (the most is {MAX_SKEW_SECONDS})", list.issued - now)));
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
    start_of(&file(root, network))
}

/// What stands in `path`, and `None` when there is no such file. Of one that is longer than a list may be only the start: one byte more than a
/// list has, so that it reads as damaged ([`Kept::read`]).
fn start_of(path: &Path) -> Result<Option<Vec<u8>>, Failure> {
    let wrong = |error: &std::io::Error| Failure::io(&path.display().to_string(), error);
    let file = match fs::File::open(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        file => file.map_err(|error| wrong(&error))?,
    };
    let mut bytes = Vec::new();
    file.take(MAX_LIST_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(|error| wrong(&error))?;
    Ok(Some(bytes))
}

/// The signed text of the list of `network` that the server holds, when it holds one and it can be read.
#[must_use]
pub fn held_text(root: &Path, network: &str) -> Option<String> {
    read_bytes(root, network).ok().flatten().filter(|bytes| bytes.len() <= MAX_LIST_BYTES).and_then(|bytes| String::from_utf8(bytes).ok())
}

/// What the file with the list of a network holds, on a server or on the computer of the owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kept {
    /// There is no such file.
    Nothing,
    List(ProxyList),
    /// It is no list, and why. The next list that the owner signs takes its place ([`set_aside`]).
    Damaged(String),
}

/// Puts what stood in `path` beside it, as `NETWORK.damaged`, before a signed list takes its place.
fn set_aside(path: &Path, old: &[u8]) -> Result<(), Failure> {
    perm::write_file(&path.with_extension("damaged"), old, 0o600, true)
}

impl Kept {
    /// Reads what stands in `path` (without the signature).
    fn read(bytes: Option<Vec<u8>>, path: &Path) -> Kept {
        let Some(bytes) = bytes else { return Kept::Nothing };
        if bytes.len() > MAX_LIST_BYTES {
            return Kept::Damaged(format!("{} is longer than a list", path.display()));
        }
        let Ok(text) = String::from_utf8(bytes) else { return Kept::Damaged(format!("{} is not text", path.display())) };
        split_signed(&text).and_then(|(body, _)| ProxyList::parse_body(body)).map_or_else(|refusal| Kept::Damaged(format!("{}: {refusal}", path.display())), Kept::List)
    }

    /// The list, for a caller to whom one that says nothing is as good as none.
    #[must_use]
    pub fn list(self) -> Option<ProxyList> {
        match self {
            Kept::List(list) => Some(list),
            Kept::Nothing | Kept::Damaged(_) => None,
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
/// As [`kept`], and a config failure (78) for a damaged list.
pub fn held(root: &Path, network: &str) -> Result<Option<ProxyList>, Failure> {
    match kept(root, network)? {
        Kept::Nothing => Ok(None),
        Kept::List(list) => Ok(Some(list)),
        Kept::Damaged(why) => Err(Failure::config("list-damaged", why)),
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
    /// The list took the place of a damaged one, which lies beside it as `NETWORK.damaged`.
    InPlaceOfDamaged { network: String, serial: u64 },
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
            Taken::InPlaceOfDamaged { network, serial } => format!("proxy list of {network}: serial {serial} taken, in place of a damaged one"),
            Taken::Same { network, serial } => format!("proxy list of {network}: serial {serial} held already"),
        }
    }
}

/// Checks a signed list against the owner key the server trusts and keeps it when its serial is higher than the one held, or when the one held
/// is damaged. The file is read, compared and written under a lock, so a list from a peer and one from the owner cannot cross. It goes by the
/// network that the text names: who asked a peer for one network looks at that first ([`ListPuller::take`]).
///
/// # Errors
///
/// A refusal (2) for a server that trusts no owner key yet, a list that does not verify, an older list (`list-older`) or another list of
/// the same serial (`list-conflict`); an IO failure (74).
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
        Kept::Damaged(_) => {
            if let Some(old) = read_bytes(root, &list.network)? {
                set_aside(&path, &old)?;
            }
            perm::write_file(&path, text.as_bytes(), 0o600, true)?;
            return Ok(Taken::InPlaceOfDamaged { network: list.network, serial: list.serial });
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
        // Only the network and the serial are read before the signature: a peer that holds the same or an older list costs no check.
        let (body, _) = split_signed(text).ok()?;
        let mut head = body.lines().skip(1);
        let named = head.next()?.strip_prefix("network ")?;
        let serial = head.next()?.strip_prefix("serial ")?.parse::<u64>().ok()?;
        // Every list that the owner ever signed is good for its own network. An old one of a network whose list is damaged or missing here has no
        // serial to be held against, so it comes in only as the answer to a question for that network, or from the owner.
        if named != network {
            return Some(format!("proxy list of {network}: {peer} answered with the list of another network, refused"));
        }
        // A list that can no longer be read has no serial to compare with: only the owner replaces it.
        let Ok(Some(held)) = held(self.store.root(), network) else { return None };
        if serial <= held.serial {
            return None;
        }
        match accept(self.store, text, now) {
            Ok(taken @ (Taken::New { .. } | Taken::InPlaceOfDamaged { .. })) => Some(format!("{} from {peer}", taken.line())),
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
                    let threads: Vec<_> = peer.addresses.iter().map(|address| scope.spawn(move || azlin_contain::on_this_thread(|| self.ask(*address, peer.port, &list.network, FIRST_LOOK)))).collect();
                    asked.push((list, peer, threads));
                }
            }
            look.asked = asked.len();
            for (list, peer, threads) in asked {
                let answers: Vec<String> = threads.into_iter().filter_map(|thread| thread.join().ok().and_then(Result::ok).flatten()).collect();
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
pub use owner::{build, catch_up, is_settled, last_change, members, publish_change, publish_now, publish_quietly, renew, saved, is_leaving, undelivered, will_leave, will_leave_no_more, About, CaughtUp, Change, Found, Newest, Published, Renewed, TakenOver, Turn};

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
    use crate::{
        fleet::Holding,
        home::{proxy_failure, Home},
        mesh::Resolve,
    };

    fn file(home: &Home, network: &str) -> std::path::PathBuf {
        home.dir().join("lists").join(format!("{network}.txt"))
    }

    /// What this computer signed last for `network`.
    ///
    /// # Errors
    ///
    /// The failure of a file that cannot be read.
    pub fn saved(home: &Home, network: &str) -> Result<Kept, Failure> {
        let path = file(home, network);
        Ok(Kept::read(super::start_of(&path)?, &path))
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
        save_names(&undelivered_file(home, network), names)
    }

    /// The file that names the servers that a person took out of the network, one in a line. It goes when every server has a list without them: a list that
    /// was not signed, that nobody took, or that a newer one of another computer replaces loses no removal.
    fn leaving_file(home: &Home, network: &str) -> std::path::PathBuf {
        home.dir().join("lists").join(format!("{network}.leaving"))
    }

    fn leaving(home: &Home, network: &str) -> Result<Vec<String>, Failure> {
        let path = leaving_file(home, network);
        match std::fs::read_to_string(&path) {
            Ok(text) => Ok(text.lines().map(str::to_string).collect()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(Failure::io(&path.display().to_string(), &error)),
        }
    }

    /// Whether `server` was taken out of `network` here, and not every server has a list without it yet ([`will_leave`]).
    #[must_use]
    pub fn is_leaving(home: &Home, network: &str, server: &str) -> bool {
        leaving(home, network).is_ok_and(|names| names.iter().any(|name| name == server))
    }

    /// Notes that the servers `names` were taken out of `network`: the next lists go without them, until every server has one. [`catch_up`] for a command that
    /// puts such a server in takes its note away.
    ///
    /// # Errors
    ///
    /// The disk.
    pub fn will_leave(home: &Home, network: &str, names: &[&str]) -> Result<(), Failure> {
        let mut all = leaving(home, network)?;
        all.extend(names.iter().map(ToString::to_string));
        save_leaving(home, network, all)
    }

    /// Takes the notes of [`will_leave`] away: no list names these servers.
    ///
    /// # Errors
    ///
    /// The disk.
    pub fn will_leave_no_more(home: &Home, network: &str) -> Result<(), Failure> {
        save_leaving(home, network, Vec::new())
    }

    /// Where the last change of a network is.
    #[must_use]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Change {
        /// A server has it, and hands it on to the ones that do not; or nothing was changed.
        OnServers,
        /// On this computer only. A server that was taken out keeps its access, and one that was put in is refused.
        HereOnly,
    }

    /// Where the last change of `network` is, from the notes on this computer: no server is asked.
    ///
    /// # Errors
    ///
    /// The disk.
    pub fn last_change(home: &Home, network: &str) -> Result<Change, Failure> {
        let (out, missed) = (leaving(home, network)?, undelivered(home, network));
        let stay: Vec<String> = members(home, network).into_iter().filter(|server| !out.contains(server)).collect();
        // It matters when somebody is there to hear of it.
        let somebody = !stay.is_empty() || out.iter().any(|server| home.record(server).is_ok());
        // A list that every server took ends the notes, and one that a server missed names it as undelivered: with notes and no such name none was signed.
        let nobody_has_it = if missed.is_empty() { !out.is_empty() } else { stay.iter().all(|server| missed.contains(server)) };
        Ok(if somebody && nobody_has_it { Change::HereOnly } else { Change::OnServers })
    }

    fn save_leaving(home: &Home, network: &str, mut names: Vec<String>) -> Result<(), Failure> {
        names.sort();
        names.dedup();
        save_names(&leaving_file(home, network), &names)
    }

    /// One name in a line; without names the file goes.
    fn save_names(path: &std::path::Path, names: &[String]) -> Result<(), Failure> {
        if let (false, Some(parent)) = (names.is_empty(), path.parent()) {
            perm::make_private_dir(parent)?;
        }
        if !names.is_empty() {
            return perm::write_file(path, (names.join("\n") + "\n").as_bytes(), 0o600, true);
        }
        match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(Failure::io(&path.display().to_string(), &error)),
            _ => Ok(()),
        }
    }

    /// Which server a command is about, for the question to the servers of the network ([`catch_up`]).
    #[derive(Clone, Copy, Debug)]
    pub enum About<'a> {
        Network,
        /// These are asked as well, when this computer has a login for them, and what this computer knows of them counts: they were installed just now, or the
        /// person named them.
        Servers(&'a [&'a str]),
        /// The servers that the command takes out. They are asked as well: they may hold the newest list.
        Leaving(&'a [&'a str]),
        /// This one is not asked: the person takes it out without asking it.
        Without(&'a str),
    }

    /// What the servers said before a list is signed.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum Found {
        /// This computer has no key of the owner. It can neither check a list nor sign one, so it asked nobody.
        NotAsked,
        /// None of these servers, which could say who is in the network now, answered. Nothing is signed: nobody would take the list, and it would go before a
        /// newer one that the servers may hold.
        Nobody(Vec<String>),
        /// No server that answered holds a list that is newer than the one here.
        NothingNewer,
        Newer(TakenOver),
    }

    /// A newer list that the owner signed on another computer, or on this one before it lost its copy. It is the one here now.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct TakenOver {
        /// The server that held it.
        pub from: String,
        pub issued: u64,
        /// The servers in it that the network did not have here.
        pub joined: Vec<String>,
        /// The servers that the network had here and that are in it no more.
        pub left: Vec<String>,
        /// The servers in it for which this computer has no login, or another key. They stay in the network as the list says it.
        pub foreign: Vec<String>,
    }

    /// The proof that the servers of a network were asked for their lists ([`catch_up`]): without it nothing is signed.
    #[must_use]
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct CaughtUp {
        pub found: Found,
        /// The servers that did not say which list they hold, each with the reason.
        pub silent: Vec<(String, String)>,
        pub newest: Newest,
        /// The servers that only one of two lists with the same number names. Two computers signed them at the same time, and nobody can say whether such a
        /// server was put in by the one or taken out by the other: the next list goes without it.
        pub disputed: Vec<String>,
        /// The servers that the next list goes without: the disputed ones, and the ones that were taken out here ([`will_leave`]).
        pub leaves: Vec<String>,
        /// The servers of the list that hold none, or one that nobody can read: they are alone until they are given one.
        pub bare: Vec<String>,
        /// The servers that the command is about ([`About::Servers`]): what this computer knows of them now is what the next list says.
        pub fresh: Vec<String>,
        /// Nobody else changes the network until the list is signed or this goes.
        pub turn: Turn,
    }

    /// The turn of a program to change a network ([`Home::turn`]).
    #[derive(Clone, Debug, Default)]
    pub struct Turn(Option<std::sync::Arc<crate::lock::HomeLock>>);

    /// What was found is the same whoever holds the turn.
    impl PartialEq for Turn {
        fn eq(&self, _other: &Turn) -> bool {
            true
        }
    }

    impl Eq for Turn {}

    /// The lists with the highest number that the servers and this computer hold.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Newest {
        /// One, or none at all.
        One,
        /// Two computers signed at the same time, and the servers do not agree until a higher number comes. The one that was signed last stands.
        Several,
    }

    impl CaughtUp {
        /// Whether the next list says of the server `member` what the last one says. Another computer may know better where a server is, and how it is set up.
        /// Only one that answers where this computer looks for it is listed anew: one that the command names, and one with another key here.
        fn stands(&self, home: &Home, member: &Member) -> bool {
            self.silent.iter().any(|(server, _)| *server == member.name) || (!self.fresh.contains(&member.name) && is_known(home, member))
        }
    }

    impl TakenOver {
        fn line(&self, network: &str) -> String {
            let mut line = format!("network {network}: {} holds a newer server list than this computer had ({}), and this computer goes on from it.", self.from, crate::changes::stamp(self.issued));
            for (names, words) in [(&self.joined, "New here"), (&self.left, "No longer in it"), (&self.foreign, "In the network, without a login here or with another key")] {
                if !names.is_empty() {
                    line.push_str(&format!(" {words}: {}.", names.join(", ")));
                }
            }
            line.push('\n');
            line
        }
    }

    /// The names of the servers in the network `name` as this computer knows it now: the ones of the list, and the ones that joined here and that no list names yet.
    #[must_use]
    pub fn members(home: &Home, name: &str) -> Vec<String> {
        let mut members = home.network(name).map(|network| network.members).unwrap_or_default();
        members.extend(saved(home, name).ok().and_then(Kept::list).iter().flat_map(names).cloned());
        members.sort();
        members.dedup();
        members
    }

    /// Whether this computer has a record of the server `member`: the name with the same keys.
    fn is_known(home: &Home, member: &Member) -> bool {
        home.record(&member.name).is_ok_and(|record| crate::records::fingerprint(&record.bridge_public) == member.id && record.link == member.link)
    }

    /// Whether the server that this computer knows under the name of `member` is another machine: it has another key.
    fn is_another_machine(home: &Home, member: &Member) -> bool {
        home.record(&member.name).is_ok_and(|record| crate::records::fingerprint(&record.bridge_public) != member.id)
    }

    /// The refusal to put a machine into the network `network` under the name of the server `member`, which another computer put in.
    fn name_is_taken(network: &str, member: &Member) -> Failure {
        let name = &member.name;
        let at = member.addresses.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
        let at = if at.is_empty() { String::new() } else { format!(" at {at}") };
        Failure::new(exit::REFUSED, "name-taken", format!("the network {network} has another server {name}{at}, with another key. It stays in the network, and this one was not put in. Next: azproxy install USER@SERVER --name NEWNAME --network {network}   (when the other {name} is gone for good: azproxy network remove {network} {name}, then the same command again)"))
    }

    /// The refusal to sign while the servers `ahead` hold a list that is dated ahead of the clock of this computer.
    fn clock_is_behind(network: &str, ahead: &[String]) -> Failure {
        let which = ahead.join(", ");
        Failure::new(exit::TRY_LATER, "clock-behind", format!("{which} holds a server list of {network} that is dated ahead of the clock of this computer. No server list was signed and nothing was changed. Next: set the clock of this computer, then the same command again"))
    }

    fn names(list: &ProxyList) -> impl Iterator<Item = &String> {
        list.members.iter().map(|member| &member.name)
    }

    /// [`Found::Nobody`] in a sentence, with what to do.
    fn nobody_says(home: &Home, name: &str, mine: &Kept, servers: &[String]) -> Failure {
        let copy = match mine {
            Kept::Damaged(_) => format!("the server list of {name} on this computer is damaged, and "),
            Kept::Nothing | Kept::List(_) => String::new(),
        };
        let which = servers.join(", ");
        let words = match servers.iter().find(|server| !is_leaving(home, name, server)) {
            // The same command again would ask nobody.
            Some(first) if !servers.iter().any(|server| home.record(server).is_ok()) => {
                format!("this computer has no login for the servers that could say who is in {name} now ({which}), so no server list was signed. Next: azproxy install USER@SERVER --name {first} --network {name}")
            }
            _ => format!("no server that could say who is in {name} now answers ({which}), so no server list was signed. Next: the same command again when one of them answers. For a server that is gone for good: azproxy remove NAME --forget"),
        };
        Failure::new(exit::TRY_LATER, "nobody-says", copy + &words)
    }

    /// The servers that could say who is in the network now, when none of them did. `named`: the servers that the command is about.
    fn who_was_silent(home: &Home, network: &Network, mine: &Kept, named: &[&str], skipped: Option<&str>, answered: &[String]) -> Option<Vec<String>> {
        let is_named = |server: &String| named.contains(&server.as_str());
        let mut all: Vec<String> = members(home, &network.name).into_iter().filter(|server| Some(server.as_str()) != skipped).collect();
        // Without a list here, the word of a server that joins now, or leaves, is none about the others.
        if matches!(mine, Kept::List(_)) || all.iter().all(is_named) {
            all.extend(named.iter().map(ToString::to_string));
        } else {
            all.retain(|server| !is_named(server));
        }
        all.sort();
        all.dedup();
        (!all.is_empty() && !all.iter().any(|server| answered.contains(server))).then_some(all)
    }

    /// Asks the servers of the network `name` for their lists, before this computer changes who is in it or signs a list. The newest list that the owner signed
    /// takes the place of the one here, and the network here gets the servers of it: a computer that knows a part of the servers, or an old backup of one,
    /// signs nobody out and brings nobody back. A server that joined here, and that no list was signed with yet, stays.
    ///
    /// The servers of the network here and the ones the command is about are asked; when there is no list here, all that this computer has a login for.
    /// A server that does not answer is named on `err` and stops nothing: it gets the next list from the others when it is back. When none answers, the change
    /// holds on this computer and no list is signed ([`Found::Nobody`]).
    ///
    /// # Errors
    ///
    /// A name that cannot be a network, a damaged file of the network, the disk. A server that the command puts in under the name of another machine of the
    /// network (2, `name-taken`), and a list that is dated ahead of the clock here beside an older one (75, `clock-behind`): nothing was changed then.
    pub fn catch_up(ssh: &dyn SshTransport, home: &Home, name: &str, about: About<'_>, now: u64, out: &mut dyn Write, err: &mut dyn Write) -> Result<CaughtUp, Failure> {
        let turn = Turn(Some(std::sync::Arc::new(home.turn(name)?)));
        let there = home.network_names().iter().any(|known| known == name);
        let mut network = if there { home.network(name)? } else { Network::new(name).map_err(|error| proxy_failure(&error))? };
        let (named, skipped): (&[&str], Option<&str>) = match about {
            About::Network => (&[], None),
            About::Servers(names) | About::Leaving(names) => (names, None),
            About::Without(name) => (&[], Some(name)),
        };
        let fresh = named.iter().map(ToString::to_string).collect();
        let mut caught = CaughtUp { found: Found::NotAsked, silent: Vec::new(), newest: Newest::One, disputed: Vec::new(), leaves: leaving(home, name)?, bare: Vec::new(), fresh, turn };
        // The names of servers that a person took out here before: another machine may have them.
        let free = caught.leaves.clone();
        // What a person says of a server now goes before what was said of it earlier.
        if let About::Servers(names) = about {
            caught.leaves.retain(|server| !names.contains(&server.as_str()));
        }
        let Ok(keys) = home.control_keys(false) else {
            save_leaving(home, name, caught.leaves.clone())?;
            return Ok(caught);
        };
        caught.found = Found::NothingNewer;
        let key = keys.keys.verify_keys();
        let mine = saved(home, name)?;
        // Without a list here nobody knows who is in the network, and every server that this computer has a login for may hold one.
        let every = if let Kept::List(_) = mine { Vec::new() } else { home.names() };
        let mut servers: Vec<String> = Vec::new();
        for server in network.members.iter().cloned().chain(named.iter().map(ToString::to_string)).chain(every) {
            if !servers.contains(&server) && Some(server.as_str()) != skipped && home.record(&server).is_ok() {
                servers.push(server);
            }
        }
        // The lists with the highest number so far, the one here among them; the first is the one that was signed last.
        let mut best: Vec<(Option<String>, String, ProxyList)> = Vec::new();
        if let Kept::List(list) = &mine {
            best.push((None, String::new(), list.clone()));
        }
        // Whether a server gave a list that the owner signed.
        let mut heard = false;
        // The servers whose list is dated ahead of the clock here.
        let mut ahead: Vec<String> = Vec::new();
        let mut at = 0;
        while let Some(server) = servers.get(at).cloned() {
            at += 1;
            let (text, list) = match crate::fleet::read_list(ssh, home, &server, name, &key, now) {
                Ok(Holding::List { text, list }) => {
                    heard = true;
                    (text, list)
                }
                Ok(Holding::NoList) => {
                    caught.bare.push(server);
                    continue;
                }
                Err(failure) => {
                    if failure.code == super::LIST_FUTURE {
                        ahead.push(server.clone());
                    }
                    let later = if network.members.contains(&server) || named.contains(&server.as_str()) { ", and it gets the new list from the others when it is back" } else { "" };
                    // drop: a reader that went away ends no command that is under way
                    let _ = writeln!(err, "azproxy: {server} did not say which server list of {name} it holds ({}). This goes on without it{later}", failure.message);
                    caught.silent.push((server, failure.message));
                    continue;
                }
            };
            let top = best.first().map_or(0, |(_, _, list)| list.serial);
            if list.serial < top || best.iter().any(|(_, _, have)| *have == list) {
                continue;
            }
            // Another computer may have put a server in that this one knows, and that one may hold a list that is newer still.
            let more: Vec<String> = list.members.iter().filter(|member| !servers.contains(&member.name) && Some(member.name.as_str()) != skipped && is_known(home, member)).map(|member| member.name.clone()).collect();
            servers.extend(more);
            if list.serial > top {
                best.clear();
            }
            let place = best.iter().position(|(_, _, have)| have.issued < list.issued).unwrap_or(best.len());
            best.insert(place, (Some(server), text, list));
        }
        // One server holds an older list, another one a newer one that cannot be judged here: a list that is signed now goes over it, or loses against it.
        if heard && !ahead.is_empty() {
            return Err(clock_is_behind(name, &ahead));
        }
        let before = network.clone();
        // Joined here, and no list was signed with it yet.
        let waits = |server: &String| matches!(&mine, Kept::List(mine) if !names(mine).any(|name| name == server));
        // A name that another machine has in the network is not free, whoever put that one in. A server that this computer had in the network itself may
        // come back with another key: it was set up anew.
        if let About::Servers(_) = about {
            let is_ours = |server: &String| free.contains(server) || (before.members.contains(server) && !waits(server));
            let of_others = best.iter().flat_map(|(_, _, list)| &list.members).find(|member| named.contains(&member.name.as_str()) && !is_ours(&member.name) && is_another_machine(home, member));
            if let Some(member) = of_others {
                return Err(name_is_taken(name, member));
            }
        }
        // A list that the owner signed counts, whoever holds it.
        if !heard {
            if let Some(silent) = who_was_silent(home, &before, &mine, named, skipped, &caught.bare) {
                caught.found = Found::Nobody(silent);
            }
        }
        let earlier: Vec<&str> = caught.leaves.iter().map(String::as_str).filter(|server| !named.contains(server)).collect();
        if !earlier.is_empty() {
            let which = earlier.join(", ");
            // drop: a reader that went away ends no command that is under way
            let _ = writeln!(err, "azproxy: {which} was taken out of {name} before, and not every server has a list without it. The next one goes without {which}. To have it in the network: azproxy network add {name} {}", earlier.join(" "));
        }
        let Some((from, text, list)) = best.first() else {
            caught.bare.clear();
            for server in &caught.leaves {
                network.remove(server).map_err(|error| proxy_failure(&error))?;
            }
            if network != before {
                home.save_network(&network)?;
            }
            save_leaving(home, name, caught.leaves.clone())?;
            return Ok(caught);
        };
        caught.bare.retain(|server| names(list).any(|name| name == server));
        if best.len() > 1 {
            caught.newest = Newest::Several;
        }
        for (_, _, other) in &best {
            let only = |one: &ProxyList, two: &ProxyList| -> Vec<String> { one.members.iter().filter(|member| !two.members.iter().any(|have| have.id == member.id || have.name == member.name)).map(|member| member.name.clone()).collect() };
            caught.disputed.extend(only(list, other).into_iter().chain(only(other, list)));
        }
        caught.disputed.sort();
        caught.disputed.dedup();
        caught.disputed.retain(|server| !named.contains(&server.as_str()));
        caught.leaves.extend(caught.disputed.iter().cloned());
        caught.leaves.sort();
        caught.leaves.dedup();
        let is_new = from.is_some();
        for server in &before.members {
            let stays = match list.members.iter().find(|member| member.name == *server) {
                Some(member) => !is_new || named.contains(&server.as_str()) || is_known(home, member),
                None => !is_new || waits(server),
            };
            if !stays || caught.leaves.contains(server) {
                network.remove(server).map_err(|error| proxy_failure(&error))?;
            }
        }
        for member in list.members.iter().filter(|member| is_new && !caught.leaves.contains(&member.name)) {
            if is_known(home, member) || (named.contains(&member.name.as_str()) && home.record(&member.name).is_ok()) {
                network.add(&member.name).map_err(|error| proxy_failure(&error))?;
            }
        }
        // The list is written last: what stops before it does all of this again, and what stopped after it could take a server that another computer took
        // out for one that joined here.
        save_leaving(home, name, caught.leaves.clone())?;
        if network != before || (is_new && !there) {
            home.save_network(&network)?;
        }
        if is_new {
            let path = file(home, name);
            if let Some(parent) = path.parent() {
                perm::make_private_dir(parent)?;
            }
            if let Kept::Damaged(_) = mine {
                super::set_aside(&path, &super::start_of(&path)?.unwrap_or_default())?;
            }
            // Who missed the list of before does not matter any more.
            save_undelivered(home, name, &[])?;
            perm::write_file(&path, text.as_bytes(), 0o600, true)?;
        }
        if !caught.disputed.is_empty() {
            let which = caught.disputed.join(", ");
            // drop: as above
            let _ = writeln!(err, "azproxy: two computers of yours signed a server list of {name} with the same number, and only one of them names {which}. The next list goes without {which}. To have it in the network: azproxy network add {name} {}", caught.disputed.join(" "));
        }
        if let Some(from) = from {
            let taken = TakenOver {
                from: from.clone(),
                issued: list.issued,
                joined: names(list).filter(|name| !before.members.contains(name) && !caught.leaves.contains(name) && Some(name.as_str()) != skipped).cloned().collect(),
                left: before.members.iter().filter(|server| !names(list).any(|name| name == *server) && !waits(server)).cloned().collect(),
                foreign: names(list).filter(|name| !network.members.contains(name) && !caught.leaves.contains(name) && Some(name.as_str()) != skipped).cloned().collect(),
            };
            out.write_all(taken.line(name).as_bytes()).map_err(|error| Failure::io("the output", &error))?;
            caught.found = Found::Newer(taken);
        }
        Ok(caught)
    }

    /// The address in a login that names no host but an address.
    fn address_in(host: &str) -> Option<IpAddr> {
        host.trim_start_matches('[').trim_end_matches(']').parse().ok()
    }

    /// What this computer knows of the server `name` now: the fingerprints of its keys, the addresses of the host of the login (looked up when it is a name), the
    /// place and the port. `last` is what the last list says of it: when the name cannot be looked up now, the addresses in it stay, and so does the place that
    /// another computer gave it.
    fn entry(home: &Home, name: &str, last: Option<&Member>, resolve: Resolve) -> Result<Member, Failure> {
        let record = home.record(name)?;
        let (_, host) = crate::home::split_login(&record.login)?;
        let mut addresses: Vec<IpAddr> = address_in(host).map_or_else(|| resolve(host), |address| vec![address]);
        // The answers of a look-up come in any order.
        addresses.sort_unstable();
        addresses.dedup();
        addresses.truncate(MAX_ADDRESSES);
        if let (true, Some(last)) = (addresses.is_empty(), last) {
            addresses.clone_from(&last.addresses);
        }
        let place = home.place(name)?.or_else(|| last.and_then(|last| last.place.clone()));
        Ok(Member { name: name.to_string(), id: crate::records::fingerprint(&record.bridge_public), link: record.link, addresses, place, port: record.peer_port })
    }

    /// The next list of `network`: the last one, without the servers in `leaves`, with the ones that joined here. Only the command that takes a server out takes
    /// it out: one that the network does not have here stays. Which servers are listed as this computer knows them now ([`entry`]), and which stand as they were,
    /// says [`CaughtUp::stands`]. The serial is one above the last one.
    ///
    /// # Errors
    ///
    /// A failure for a member with no record on this computer, or a record or place file that cannot be read.
    pub fn build(home: &Home, network: &Network, caught: &CaughtUp, leaves: &[&str], resolve: Resolve, now: u64) -> Result<ProxyList, Failure> {
        let (serial, last) = match saved(home, &network.name)? {
            Kept::List(list) => (list.serial.saturating_add(1), list.members),
            // A damaged one counts as none. The servers were asked, and one of them that answered holds none ([`Found::Nobody`]).
            Kept::Nothing | Kept::Damaged(_) => (1, Vec::new()),
        };
        let stands = |member: &&Member| !network.members.contains(&member.name) || caught.stands(home, member);
        let mut members: Vec<Member> = last.iter().filter(|member| !leaves.contains(&member.name.as_str())).filter(stands).cloned().collect();
        for name in &network.members {
            if !members.iter().any(|member| member.name == *name) {
                members.push(entry(home, name, last.iter().find(|member| member.name == *name), resolve)?);
            }
        }
        members.sort_by(|left, right| left.name.cmp(&right.name));
        // Each server says its keys itself. One that says those of another would make a list that every server refuses, and so nobody could be taken out.
        for (at, member) in members.iter().enumerate() {
            if let Some(twin) = members[..at].iter().find(|other| other.id == member.id || other.link == member.link) {
                return Err(Failure::new(exit::REFUSED, "twin-key", format!("{} and {} say that they have the same key, and no list names both. Take out the one that is wrong: azproxy network remove {} NAME", twin.name, member.name, network.name)));
            }
        }
        Ok(ProxyList { network: network.name.clone(), serial, issued: now, members })
    }

    /// The text of the list that was signed last.
    fn text_of(path: &std::path::Path) -> Result<String, Failure> {
        String::from_utf8(perm::read_capped(path, MAX_LIST_BYTES as u64)?).map_err(|_| Failure::config("list-damaged", "the list that was signed is not text"))
    }

    /// What [`publish`] did.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Published {
        pub list: ProxyList,
        /// The servers that hold the list now.
        pub given: Vec<String>,
        /// The servers that did not take it, each with the reason. When nobody took it, the ones without a login here are among them.
        pub failed: Vec<(String, String)>,
        /// The servers in it for which this computer has no login: they take it from the others.
        pub others: Vec<String>,
        pub caught: CaughtUp,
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
            if !self.others.is_empty() && !self.given.is_empty() {
                line.push_str(&format!("; {} without a login on this computer: from the other servers", self.others.join(", ")));
            }
            // Nobody has it, so nobody can hand it on: what the list says is not so on any server.
            if self.given.is_empty() && !self.list.members.is_empty() {
                line.push_str("; no server has this list, and a server that was taken out keeps its access until one has");
            }
            line.push('\n');
            line
        }
    }

    /// What became of the signed list of a network after a server of it was installed ([`renew`]).
    #[derive(Clone, Debug)]
    pub enum Renewed {
        /// Every server holds the list that says how the servers are now, or this computer has no key to sign one.
        Same,
        /// A new one was signed. [`Published::failed`] names the servers that do not have it.
        Signed(Published),
        NotSigned(Failure),
    }

    /// Whether the list says of the server `member` what this computer knows: its keys, and for one in `fresh` the addresses, the place and the port too.
    fn is_as_known(home: &Home, member: &Member, fresh: &[String], resolve: Resolve) -> bool {
        is_known(home, member) && (!fresh.contains(&member.name) || entry(home, &member.name, Some(member), resolve).is_ok_and(|now| now == *member))
    }

    /// Whether `list` names each server of `network` as this computer knows it ([`is_as_known`]). The list may name more servers: this computer does not know them.
    #[must_use]
    fn is_current(home: &Home, network: &Network, list: &ProxyList, fresh: &[String], resolve: Resolve) -> bool {
        network.members.iter().all(|name| list.members.iter().any(|member| member.name == *name && is_as_known(home, member, fresh, resolve)))
    }

    /// Whether the servers of `network` have the list that says how things are now, so that none is signed.
    ///
    /// # Errors
    ///
    /// The failure of a file that cannot be read.
    pub fn is_settled(home: &Home, network: &Network, caught: &CaughtUp, resolve: Resolve) -> Result<bool, Failure> {
        if let Found::Nobody(_) = caught.found {
            return Ok(false);
        }
        Ok(match saved(home, &network.name)? {
            Kept::Nothing => network.members.is_empty(),
            Kept::Damaged(_) => false,
            Kept::List(list) => caught.newest == Newest::One && caught.leaves.is_empty() && caught.bare.is_empty() && undelivered(home, &network.name).is_empty() && is_current(home, network, &list, &caught.fresh, resolve),
        })
    }

    /// Asks the servers of the network `name` for their lists after `server` of it was installed, and signs the list anew when there is none, when it is
    /// damaged, when it does not name the servers as they are now ([`is_current`]), or when a server did not take the last one. All of them get it.
    #[allow(clippy::too_many_arguments)]
    pub fn renew(ssh: &dyn SshTransport, home: &Home, name: &str, server: &str, resolve: Resolve, now: u64, rng: &mut dyn Rng, out: &mut dyn Write, err: &mut dyn Write) -> Renewed {
        let mut look = || -> Result<Renewed, Failure> {
            let caught = catch_up(ssh, home, name, About::Servers(&[server]), now, out, err)?;
            let network = home.network(name)?;
            // Without the key of the owner this computer never signs one.
            let is_not_mine = caught.found == Found::NotAsked && saved(home, name)? == Kept::Nothing;
            if is_not_mine || is_settled(home, &network, &caught, resolve)? {
                return Ok(Renewed::Same);
            }
            publish(ssh, home, &network, caught, &[], resolve, now, rng, err).map(Renewed::Signed)
        };
        look().unwrap_or_else(Renewed::NotSigned)
    }

    /// Signs the list of the network `name` anew and gives it to its servers, for a program that calls it in its own process: names are looked up by the
    /// system, the time and the random source are the ones of this computer. The servers are asked for their lists first. The ones that were taken out
    /// ([`will_leave`]) are asked and told too, as by the command that took them out: a change that nobody had is made up for.
    ///
    /// # Errors
    ///
    /// As [`catch_up`] and [`publish`].
    pub fn publish_now(ssh: &dyn SshTransport, home: &Home, name: &str) -> Result<Published, Failure> {
        let now = crate::clock::now();
        let left = leaving(home, name)?;
        let left: Vec<&str> = left.iter().map(String::as_str).collect();
        let caught = catch_up(ssh, home, name, About::Leaving(&left), now, &mut std::io::sink(), &mut std::io::sink())?;
        let published = publish_quietly(ssh, home, &home.network(name)?, caught, &[])?;
        tell(ssh, home, name, &left, &published, &mut azul_crypto::rng::OsRng, &mut std::io::sink(), &mut std::io::sink())?;
        Ok(published)
    }

    /// [`publish`] with the time and the random source of this computer, and nobody who reads along.
    ///
    /// # Errors
    ///
    /// As [`publish`].
    pub fn publish_quietly(ssh: &dyn SshTransport, home: &Home, network: &Network, caught: CaughtUp, leaves: &[&str]) -> Result<Published, Failure> {
        publish(ssh, home, network, caught, leaves, crate::mesh::system_resolve, crate::clock::now(), &mut azul_crypto::rng::OsRng, &mut std::io::sink())
    }

    /// Signs the list of `network` with the control key of this computer, keeps it in `lists/NETWORK.txt` and gives it to every server of
    /// the network over ssh, one after the other. When it would say what the last one says, and servers still take that one, it is given again: a command that is
    /// typed until every server answers does not count the number up past the list that a silent one holds. A server that fails does not stop the others; it is a
    /// part of the line, and the servers that hold the list give it to it at their next look.
    ///
    /// # Errors
    ///
    /// A failure when the list cannot be made or signed, or the file cannot be written; `nobody-says` (75) after [`Found::Nobody`].
    #[allow(clippy::too_many_arguments)]
    fn publish(ssh: &dyn SshTransport, home: &Home, network: &Network, caught: CaughtUp, leaves: &[&str], resolve: Resolve, now: u64, rng: &mut dyn Rng, err: &mut dyn Write) -> Result<Published, Failure> {
        let last = saved(home, &network.name)?;
        let out: Vec<&str> = leaves.iter().copied().chain(caught.leaves.iter().map(String::as_str)).collect();
        // Written before the list: a command that is stopped between the two, or before a server took it, is made up for by the next one.
        let stay: Vec<String> = members(home, &network.name).into_iter().chain(network.members.iter().cloned()).filter(|server| !out.contains(&server.as_str())).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        save_undelivered(home, &network.name, &stay)?;
        if let Found::Nobody(silent) = &caught.found {
            return Err(nobody_says(home, &network.name, &last, silent));
        }
        let mut list = build(home, network, &caught, &out, resolve, now)?;
        // What no server would take is not signed, and does not lie here in the place of the list that they have.
        ProxyList::parse_body(&list.body()).map_err(|refusal| Failure::new(exit::REFUSED, refusal.code, refusal.text))?;
        // Never made here: a key that no server trusts signs a list that every server refuses. `install` makes the key and brings it along.
        let keys = home.control_keys(false)?;
        let path = file(home, &network.name);
        let same = match &last {
            Kept::List(last) if last.members == list.members && caught.newest == Newest::One => {
                let text = text_of(&path)?;
                // One that was signed with a key of before, or while the clock of this computer was ahead, is refused by every server.
                match super::open(&keys.keys.verify_keys(), &text, now) {
                    Ok(last) => Some((last, text)),
                    // drop: it is signed anew, and that one says all that this one said
                    Err(_) => None,
                }
            }
            Kept::List(_) | Kept::Nothing | Kept::Damaged(_) => None,
        };
        let text = match same {
            Some((last, text)) => {
                list = last;
                text
            }
            None => {
                let text = sign(&list, &keys.keys, now, rng).map_err(|refusal| Failure::new(exit::FAILED, refusal.code, refusal.text))?;
                if let Some(parent) = path.parent() {
                    perm::make_private_dir(parent)?;
                }
                if let Kept::Damaged(_) = last {
                    super::set_aside(&path, &super::start_of(&path)?.unwrap_or_default())?;
                }
                perm::write_file(&path, text.as_bytes(), 0o600, true)?;
                text
            }
        };
        let (mut given, mut failed) = (Vec::new(), Vec::new());
        for name in &network.members {
            let mut lines = Vec::new();
            // One that did not say anything when it was asked stands as it was ([`CaughtUp::stands`]), and may be there again now. The name of another one is
            // not looked up a second time: the answers may be others now.
            let was_silent = caught.silent.iter().any(|(server, _)| server == name);
            let is_listed_now = !was_silent || list.members.iter().any(|member| member.name == *name && is_as_known(home, member, &caught.fresh, resolve));
            match crate::issue::deliver(ssh, home, name, &text, false, rng, &mut lines, err) {
                Ok(_) if is_listed_now => given.push(name.clone()),
                Ok(_) => failed.push((name.clone(), "it stands in it as it was before".to_string())),
                Err(failure) => failed.push((name.clone(), failure.message)),
            }
        }
        let others: Vec<String> = names(&list).filter(|name| !network.members.contains(name)).cloned().collect();
        // Nobody has the list, so nobody hands it on to them.
        if given.is_empty() {
            failed.extend(others.iter().map(|name| (name.clone(), "this computer has no login for it".to_string())));
        }
        save_undelivered(home, &network.name, &failed.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>())?;
        // One that did not take it may hold a newer list that still names them, and that one would come back here.
        if failed.is_empty() {
            save_leaving(home, &network.name, Vec::new())?;
        }
        Ok(Published { list, given, failed, others, caught: CaughtUp { turn: Turn::default(), ..caught } })
    }

    /// [`publish`] after servers joined or left. The ones in `left` are given the new list too, which names them no more: a server that is
    /// told lets its links to the others go at once, and when the last servers leave together, their list is the empty one, so that they do
    /// not go on as a network of their own. `None` for a network that has no server and lost none, or never had a list.
    ///
    /// # Errors
    ///
    /// As [`publish`]. A server in `left` that cannot be told is a line, no failure: the others refuse it.
    #[allow(clippy::too_many_arguments)]
    pub fn publish_change(ssh: &dyn SshTransport, home: &Home, network: &Network, caught: CaughtUp, left: &[&str], resolve: Resolve, now: u64, rng: &mut dyn Rng, out: &mut dyn Write, err: &mut dyn Write) -> Result<Option<Published>, Failure> {
        // Nobody holds a list that was never signed, so the last server that leaves needs no empty one.
        if network.members.is_empty() && (left.is_empty() || (saved(home, &network.name)? == Kept::Nothing && !matches!(caught.found, Found::Nobody(_)))) {
            return Ok(None);
        }
        let published = publish(ssh, home, network, caught, left, resolve, now, rng, err)?;
        out.write_all(published.line().as_bytes()).map_err(|error| Failure::io("the output", &error))?;
        tell(ssh, home, &network.name, left, &published, rng, out, err)?;
        Ok(Some(published))
    }

    /// Gives the servers in `left` the list that was `published`, which names them no more. A line for each.
    #[allow(clippy::too_many_arguments)]
    fn tell(ssh: &dyn SshTransport, home: &Home, network: &str, left: &[&str], published: &Published, rng: &mut dyn Rng, out: &mut dyn Write, err: &mut dyn Write) -> Result<(), Failure> {
        if left.is_empty() {
            return Ok(());
        }
        let mut say = |line: String| out.write_all(line.as_bytes()).map_err(|error| Failure::io("the output", &error));
        let text = text_of(&file(home, network))?;
        for name in left {
            let mut lines = Vec::new();
            match crate::issue::deliver(ssh, home, name, &text, false, rng, &mut lines, err) {
                Ok(_) => say(format!("{name} knows that it is out\n"))?,
                Err(failure) => say(format!("{name} was not told that it is out ({}){}\n", failure.message, if published.given.is_empty() { "" } else { "; the others refuse it" }))?,
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "proxylist_test.rs"]
mod tests;

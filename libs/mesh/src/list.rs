//! The signed list of a network: which servers are in it, how each is reached, and the id of its keys. The owner signs it; the servers hand
//! it on among themselves.
//!
//! ```text
//! azlin-servers 2
//! kind proxy
//! network main
//! serial 4
//! issued 1800000000
//! origin 5b1f..(32 digits)
//! before 77aa..(96 digits) 41c0.. 9e02..
//! server fra1 3f9a..(96 digits) 203.0.113.10:443 [2001:db8::10]:443 | place 50.11,8.68 Frankfurt
//! server sfo1 9b21.. 198.51.100.7:443
//! removed c07d..(96 digits) 3
//! sig HEX
//! ```
//!
//! The signature covers every byte before the line `sig`, and it is checked before anything of the body is believed. There is one way to write
//! the part that is signed: a text that says the same in another way is refused. What stands after ` | ` belongs to the program.
//!
//! **A list is of one kind** ([`NetworkKind`]): a program takes the lists of its own kind only. The owner of a CI network and of a proxy network may be one person
//! with one key, and still no list of the one says who is in the other.
//!
//! **Which list holds** is decided by the serial alone: a server takes a higher one and never goes back. The time in `issued` is for people to read. No clock
//! decides anything here: a server whose clock is wrong would refuse the list that takes a thief out, or its own.
//!
//! **A removal is for ever.** The id of a server that was taken out stays in the list as `removed`, with the serial of the list that took it out, and no list
//! names it as a server again: one that comes back makes new keys, so it has a new id.
//!
//! **A network has an origin**, a random number from the day when it was founded. Another network of the same owner and name, one from before, is another
//! network: its lists have higher numbers, and none of them counts.
//!
//! **Two changes at once.** When two computers of the owner sign the next list at the same moment, one of the two changes is lost. So a list names the ones
//! that it was made from in `before` (their digests, the last one first). Who holds number 5 and gets another number 5 keeps his ([`News::Conflict`]); who
//! gets number 6 that was not made from his number 5 takes it, for all must end with the same list, and hears that a change was lost ([`News::LostChange`]).
//! The program must say both to the owner. A removal is never lost with it: a list that takes out a server which the newest one does not name as removed is kept
//! beside that one ([`Known`]) and handed on with it, until the owner signs the next.

use std::{
    collections::BTreeSet,
    fmt,
    net::{IpAddr, SocketAddr},
};

use azul_crypto::{
    policy::Policy,
    sig::{self, sigset_len, SigSet, SigningKeys, VerifyKeys},
    CryptoError, Rng,
};

use crate::{digest, hex, unhex, valid_name, Digest, Id, NetworkKind, SUITE};

/// A new version of the format changes the number here, and neither the word nor [`DOMAIN`]. By these two an older program knows that the owner signed a file which it
/// cannot read, and leaves it as it is ([`salvage`]).
static HEADER: &str = "azlin-servers 2";
/// The domain of the signature: a signature for something else never verifies here.
pub const DOMAIN: &str = "azlin-servers-1";
/// The most servers of a list, addresses of a server, bytes of a note, and bytes of a list with its signature.
pub const MOST_SERVERS: usize = 64;
pub const MOST_ADDRESSES: usize = 4;
pub const MOST_NOTE: usize = 400;
pub const MOST_BYTES: usize = 128 * 1024;
/// How many lists before it a list names.
pub const MOST_BEFORE: usize = 8;
/// The most servers that a list names as removed. After that nobody can be taken out any more, so [`List::removals_left`] is to be said to the owner in time.
pub const MOST_REMOVED: usize = 512;
/// The most older lists that are kept beside the newest one, and the bytes of all together.
const MOST_FORKS: usize = 31;
pub const MOST_KNOWN_BYTES: usize = 1024 * 1024;

/// What is wrong with a list that is not written as one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wrong {
    NotText,
    /// More than [`MOST_BYTES`].
    TooLong,
    /// The line break at the end is not there: a part of it is missing.
    NoEnd,
    /// The last line is no signature.
    NoSignature,
    /// It does not start as a list of this version does.
    Header,
    /// The line with this word is missing.
    NoLine(&'static str),
    /// What stands behind this word is no number.
    NoNumber(&'static str),
    /// A list before it is not named by 96 hexadecimal digits.
    NoDigest,
    /// A line after the head that is not one of a server.
    NoServerLine,
    /// The kind of the network is none that this version knows.
    Kind(String),
    NetworkName(String),
    ServerName(String),
    /// The id of this server is not written as one.
    ServerId(String),
    /// This is no address with a port.
    Address { server: String, address: String },
    /// More than [`MOST_BEFORE`].
    ManyBefore,
    /// More than [`MOST_SERVERS`].
    ManyServers,
    /// This server has more than [`MOST_ADDRESSES`].
    ManyAddresses(String),
    /// The note of this server is longer than [`MOST_NOTE`], or no single line.
    Note(String),
    /// A server is there twice, or not in the order of the names.
    Order,
    /// Two servers with one id.
    SameId(String, String),
    /// The network has no origin.
    NoOrigin,
    /// More than [`MOST_REMOVED`].
    ManyRemoved,
    /// A line `removed` that is not written as one, is there twice, or is not in the order of the ids.
    NoRemoval,
    /// This server was taken out before, and that is for ever: it comes back with new keys.
    WasRemoved(String),
    /// It says the same as a list, and in another way than the one way to write it.
    OtherWriting,
}

impl fmt::Display for Wrong {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Wrong::NotText => out.write_str("it is no text"),
            Wrong::TooLong => write!(out, "it has more than {MOST_BYTES} bytes"),
            Wrong::NoEnd => out.write_str("it does not end with a line break"),
            Wrong::NoSignature => out.write_str("the last line is no signature"),
            Wrong::Header => write!(out, "it does not start with {HEADER:?}"),
            Wrong::NoLine(word) => write!(out, "there is no line {word:?}"),
            Wrong::NoNumber(word) => write!(out, "the {word} is no number"),
            Wrong::NoDigest => out.write_str("a list before it is named by 96 hexadecimal digits"),
            Wrong::NoServerLine => out.write_str("a line after the head starts with \"server\""),
            Wrong::Kind(word) => write!(out, "{word:?} is no kind of a network"),
            Wrong::NetworkName(name) => write!(out, "{name:?} cannot name a network"),
            Wrong::ServerName(name) => write!(out, "{name:?} cannot name a server"),
            Wrong::ServerId(name) => write!(out, "the id of {name:?} is 96 hexadecimal digits"),
            Wrong::Address { server, address } => write!(out, "{address:?} of {server:?} is no address with a port"),
            Wrong::ManyBefore => write!(out, "a list names at most {MOST_BEFORE} lists before it"),
            Wrong::ManyServers => write!(out, "a network has at most {MOST_SERVERS} servers"),
            Wrong::ManyAddresses(name) => write!(out, "{name} has more than {MOST_ADDRESSES} addresses"),
            Wrong::Note(name) => write!(out, "the note of {name} is one line of at most {MOST_NOTE} bytes"),
            Wrong::Order => out.write_str("each server is listed once, in the order of the names"),
            Wrong::SameId(one, other) => write!(out, "{one} and {other} have the same id"),
            Wrong::NoOrigin => out.write_str("a network is known by 32 hexadecimal digits from the day when it was founded"),
            Wrong::ManyRemoved => write!(out, "a list names at most {MOST_REMOVED} servers that were taken out: found a new network"),
            Wrong::NoRemoval => out.write_str("a server that was taken out is named once by its id and a number, in the order of the ids"),
            Wrong::WasRemoved(name) => write!(out, "{name} was taken out of the network before and stays out: make new keys on it, then add it again"),
            Wrong::OtherWriting => out.write_str("it is not written the one way a list is written"),
        }
    }
}

/// Why a list is not taken, or not signed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// It is not written as a list is written.
    Malformed(Wrong),
    /// The owner did not sign it.
    NotSigned,
    /// It has the name of this network and is one from before, or one that was founded twice.
    OtherOrigin,
    /// It is the list of a network of another kind, for example the one of the CI for a proxy.
    OtherKind(NetworkKind),
    /// It is the list of another network.
    OtherNetwork(String),
    /// The file of the list was taken away here, so this server has left the network. Only the owner brings it back ([`crate::kept::Kept::offer`]).
    NoNetwork,
    /// The one that is held is newer.
    Older { serial: u64, held: u64 },
    /// The owner signs with keys of suite 3, and these are others.
    OtherSuite,
    /// It could not be signed.
    NotMade(CryptoError),
}

impl fmt::Display for Refused {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Malformed(why) => write!(out, "the list of servers cannot be read: {why}"),
            Refused::NotSigned => out.write_str("the list of servers is not signed by the owner"),
            Refused::OtherOrigin => out.write_str("this is the list of another network with the same name: one from before, or it was founded twice"),
            Refused::OtherKind(kind) => write!(out, "this is the list of a network of the kind {kind}"),
            Refused::OtherNetwork(name) => write!(out, "this is the list of the network {name}"),
            Refused::NoNetwork => out.write_str("this server has left the network"),
            Refused::Older { serial, held } => write!(out, "the list of servers has the number {serial}, and number {held} is here already"),
            Refused::OtherSuite => out.write_str("the owner signs a list of servers with keys of suite 3"),
            Refused::NotMade(error) => write!(out, "the list of servers could not be signed: {error}"),
        }
    }
}

impl std::error::Error for Refused {}

impl From<Wrong> for Refused {
    fn from(wrong: Wrong) -> Refused {
        Refused::Malformed(wrong)
    }
}

/// One server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    pub name: String,
    pub id: Id,
    /// Where it is reached, the best first. None for a machine that is found in another way.
    pub addresses: Vec<SocketAddr>,
    /// What the program keeps about it, in one line. Empty for nothing.
    pub note: String,
}

impl Server {
    fn line(&self) -> String {
        let mut line = format!("server {} {}", self.name, self.id);
        for address in &self.addresses {
            line.push_str(&format!(" {address}"));
        }
        if !self.note.is_empty() {
            line.push_str(&format!(" | {}", self.note));
        }
        line
    }

    fn parse(line: &str) -> Result<Server, Wrong> {
        let (fields, note) = line.split_once(" | ").unwrap_or((line, ""));
        let mut words = fields.split(' ');
        let (first, name, id) = (words.next(), words.next().unwrap_or_default(), words.next().unwrap_or_default());
        if first != Some("server") {
            return Err(Wrong::NoServerLine);
        }
        let id = Id::parse(id).ok_or_else(|| Wrong::ServerId(name.to_string()))?;
        let addresses = words.map(|word| word.parse().map_err(|_| Wrong::Address { server: name.to_string(), address: word.to_string() })).collect::<Result<Vec<SocketAddr>, Wrong>>()?;
        Ok(Server { name: name.to_string(), id, addresses, note: note.to_string() })
    }
}

/// A server that was taken out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Removed {
    pub id: Id,
    /// The serial of the list that took it out.
    pub serial: u64,
}

impl Removed {
    fn parse(line: &str) -> Option<Removed> {
        let (id, serial) = line.strip_prefix("removed ")?.split_once(' ')?;
        Some(Removed { id: Id::parse(id)?, serial: serial.parse().ok()? })
    }
}

/// What came of taking a server out of a list.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TakenOut {
    /// It was this one.
    Server(Server),
    /// No server has the name.
    NotThere,
}

/// The servers of a network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct List {
    pub kind: NetworkKind,
    pub network: String,
    /// Rises with every list that the owner signs.
    pub serial: u64,
    /// Seconds since 1970 when it was signed, by the clock of the owner. For people.
    pub issued: u64,
    /// Random, from the first list on ([`crate::kept::Kept::found`]).
    pub origin: [u8; 16],
    /// The digests of the lists it was made from, the last one first ([`MOST_BEFORE`] at most).
    pub before: Vec<Digest>,
    /// In the order of their names.
    pub servers: Vec<Server>,
    /// In the order of their ids. [`crate::kept::Kept::change`] adds every server that the change took out, or gave a new id.
    pub removed: Vec<Removed>,
}

impl List {
    /// The list of a network of this kind without servers, before the first one is signed.
    #[must_use]
    pub fn new(kind: NetworkKind, network: &str) -> List {
        List { kind, network: network.to_string(), serial: 0, issued: 0, origin: [0; 16], before: Vec::new(), servers: Vec::new(), removed: Vec::new() }
    }

    #[must_use]
    pub fn server(&self, id: &Id) -> Option<&Server> {
        self.servers.iter().find(|server| server.id == *id)
    }

    /// Whether a server of the list has this address, for a listener that gives its servers a limit of their own. It proves nothing about who calls. An IPv4
    /// address that a listener for both kinds writes as an IPv6 one (`::ffff:203.0.113.10`) is the same address.
    #[must_use]
    pub fn has_address(&self, address: IpAddr) -> bool {
        self.server_at(address).is_some()
    }

    /// The server of the list that has this address; the first one, when several do.
    #[must_use]
    pub fn server_at(&self, address: IpAddr) -> Option<&Server> {
        self.servers.iter().find(|server| server.addresses.iter().any(|have| have.ip().to_canonical() == address.to_canonical()))
    }

    /// How many servers can still be taken out in the life of this network. Said to the owner in time: below 100, he founds a new one.
    #[must_use]
    pub fn removals_left(&self) -> usize {
        MOST_REMOVED.saturating_sub(self.removed.len())
    }

    /// Puts a server in, in place of the one that has its name.
    pub fn put(&mut self, server: Server) {
        self.servers.retain(|have| have.name != server.name);
        let at = self.servers.partition_point(|have| have.name < server.name);
        self.servers.insert(at, server);
    }

    /// Takes the server of this name out.
    pub fn take_out(&mut self, name: &str) -> TakenOut {
        self.servers.iter().position(|have| have.name == name).map_or(TakenOut::NotThere, |at| TakenOut::Server(self.servers.remove(at)))
    }

    fn body(&self) -> String {
        let mut text = format!("{HEADER}\nkind {}\nnetwork {}\nserial {}\nissued {}\norigin {}\nbefore", self.kind, self.network, self.serial, self.issued, hex(&self.origin));
        for digest in &self.before {
            text.push(' ');
            text.push_str(&hex(digest));
        }
        text.push('\n');
        for server in &self.servers {
            text.push_str(&server.line());
            text.push('\n');
        }
        for removed in &self.removed {
            text.push_str(&format!("removed {} {}\n", removed.id, removed.serial));
        }
        text
    }

    #[must_use]
    pub fn is_removed(&self, id: &Id) -> bool {
        self.removed.binary_search_by(|removed| removed.id.cmp(id)).is_ok()
    }

    /// The list that the owner signs next when he wants `wanted` in place of `held`; `None` when there is no number after the one of `held`. Only the servers
    /// of `wanted` count.
    #[must_use]
    pub fn follow(held: Option<&Known>, wanted: List, now: u64) -> Option<List> {
        let Some(held) = held else { return Some(List { serial: 1, issued: now, before: Vec::new(), removed: Vec::new(), ..wanted }) };
        let newest = &held.newest.list;
        let serial = newest.serial.checked_add(1)?;
        let before = std::iter::once(newest.digest()).chain(newest.before.iter().copied()).take(MOST_BEFORE).collect();
        let gone = held.list.servers.iter().filter(|server| wanted.server(&server.id).is_none()).map(|server| Removed { id: server.id, serial });
        let mut removed: Vec<Removed> = held.list.removed.iter().copied().chain(gone).collect();
        removed.sort_by_key(|removed| removed.id);
        Some(List { kind: newest.kind, network: newest.network.clone(), serial, issued: now, origin: newest.origin, before, servers: wanted.servers, removed })
    }

    /// Which list this is, by all that it says.
    #[must_use]
    pub fn digest(&self) -> Digest {
        digest("azlin-servers-list-1", self.body().as_bytes())
    }

    /// What must hold for every list, one that is read and one that is about to be signed.
    fn check(&self) -> Result<(), Wrong> {
        if !valid_name(&self.network) {
            return Err(Wrong::NetworkName(self.network.clone()));
        }
        if self.origin == [0; 16] {
            return Err(Wrong::NoOrigin);
        }
        if self.before.len() > MOST_BEFORE {
            return Err(Wrong::ManyBefore);
        }
        if self.servers.len() > MOST_SERVERS {
            return Err(Wrong::ManyServers);
        }
        if self.removed.len() > MOST_REMOVED {
            return Err(Wrong::ManyRemoved);
        }
        if self.removed.windows(2).any(|pair| pair[0].id >= pair[1].id) {
            return Err(Wrong::NoRemoval);
        }
        for (at, server) in self.servers.iter().enumerate() {
            let name = &server.name;
            if !valid_name(name) {
                return Err(Wrong::ServerName(name.clone()));
            }
            if server.addresses.len() > MOST_ADDRESSES {
                return Err(Wrong::ManyAddresses(name.clone()));
            }
            if server.note.len() > MOST_NOTE || server.note.trim() != server.note || server.note.chars().any(char::is_control) {
                return Err(Wrong::Note(name.clone()));
            }
            let others = self.servers.iter().skip(at + 1);
            for other in others {
                if other.name <= *name {
                    return Err(Wrong::Order);
                }
                if other.id == server.id {
                    return Err(Wrong::SameId(name.clone(), other.name.clone()));
                }
            }
            if self.is_removed(&server.id) {
                return Err(Wrong::WasRemoved(name.clone()));
            }
        }
        Ok(())
    }

    fn parse(body: &str) -> Result<List, Wrong> {
        let mut lines = body.lines();
        if lines.next() != Some(HEADER) {
            return Err(Wrong::Header);
        }
        let mut field = |name: &'static str| lines.next().and_then(|line| line.strip_prefix(name)?.strip_prefix(' ')).ok_or(Wrong::NoLine(name));
        let kind = field("kind")?;
        let kind = NetworkKind::parse(kind).ok_or_else(|| Wrong::Kind(kind.to_string()))?;
        let network = field("network")?.to_string();
        let mut number = |name: &'static str| field(name)?.parse::<u64>().map_err(|_| Wrong::NoNumber(name));
        let (serial, issued) = (number("serial")?, number("issued")?);
        let origin = field("origin").map(unhex)?.and_then(|origin| origin.try_into().ok()).ok_or(Wrong::NoOrigin)?;
        let before = lines.next().and_then(|line| line.strip_prefix("before")).ok_or(Wrong::NoLine("before"))?;
        let before = before.split(' ').skip(1).take(MOST_BEFORE + 1).map(|word| unhex(word)?.try_into().ok()).collect::<Option<Vec<Digest>>>().ok_or(Wrong::NoDigest)?;
        let (mut servers, mut removed) = (Vec::new(), Vec::new());
        for line in lines.take(MOST_SERVERS + MOST_REMOVED + 1) {
            if line.starts_with("removed ") {
                removed.push(Removed::parse(line).ok_or(Wrong::NoRemoval)?);
            } else {
                servers.push(Server::parse(line)?);
            }
        }
        let list = List { kind, network, serial, issued, origin, before, servers, removed };
        list.check()?;
        if list.body() != body {
            return Err(Wrong::OtherWriting);
        }
        Ok(list)
    }
}

/// A list with the text that the owner signed: servers hand the text on as it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signed {
    list: List,
    text: String,
}

impl Signed {
    /// Signs `list` with the keys of the owner.
    ///
    /// # Errors
    ///
    /// [`Refused::Malformed`] for a list that no server would take, [`Refused::OtherSuite`], [`Refused::NotMade`].
    pub fn sign(list: List, owner: &SigningKeys, rng: &mut dyn Rng) -> Result<Signed, Refused> {
        list.check()?;
        if owner.suite() != SUITE {
            return Err(Refused::OtherSuite);
        }
        let body = list.body();
        let set = sig::sign(&Policy::strongest(), owner, DOMAIN, body.as_bytes(), rng).map_err(Refused::NotMade)?;
        let text = format!("{body}sig {}\n", hex(&set.to_bytes()));
        if text.len() > MOST_BYTES {
            return Err(Wrong::TooLong.into());
        }
        Ok(Signed { list, text })
    }

    /// Reads a signed list: the signature first, then the rest.
    ///
    /// # Errors
    ///
    /// Every [`Refused`] but the ones that compare it with a list that is held.
    pub fn open(text: &str, owner: &VerifyKeys) -> Result<Signed, Refused> {
        Ok(Signed { list: List::parse(signed_body(text, owner)?)?, text: text.to_string() })
    }

    #[must_use]
    pub fn list(&self) -> &List {
        &self.list
    }

    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }
}

/// The part of `text` that `owner` signed, which may still be a list that this version cannot read.
fn signed_body<'a>(text: &'a str, owner: &VerifyKeys) -> Result<&'a str, Refused> {
    if text.len() > MOST_BYTES {
        return Err(Wrong::TooLong.into());
    }
    let lines = text.strip_suffix('\n').ok_or(Wrong::NoEnd)?;
    let at = lines.rfind('\n').map_or(0, |at| at + 1);
    let (body, last) = lines.split_at(at);
    let signature = last.strip_prefix("sig ").and_then(unhex).ok_or(Wrong::NoSignature)?;
    let policy = Policy::strongest();
    let set = SigSet::from_bytes(&signature, &policy.limits).map_err(|_| Refused::NotSigned)?;
    // No more than the signature: whoever hands a list on could put something of his own behind it.
    let is_whole = sigset_len(SUITE).is_ok_and(|length| signature.len() == length) && set.to_bytes() == signature;
    if owner.suite != SUITE || set.suite != SUITE || !is_whole || !sig::verify(&policy, owner, DOMAIN, body.as_bytes(), &set).is_verified() {
        return Err(Refused::NotSigned);
    }
    Ok(body)
}

/// The serial that a text says, unchecked: enough to see that it is not worth a check of its signature.
#[must_use]
pub fn said_serial(text: &str) -> Option<u64> {
    text.lines().nth(3)?.strip_prefix("serial ")?.parse().ok()
}

/// The network that a text says, unchecked: a program that is given a list looks for the file of that network, and [`crate::kept::Kept::offer`] checks it there.
#[must_use]
pub fn said_network(text: &str) -> Option<&str> {
    text.lines().nth(2)?.strip_prefix("network ").filter(|name| crate::valid_name(name))
}

/// What a server knows: the newest list, and the older ones that take out a server which the newest does not name as removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Known {
    newest: Signed,
    /// The newest first.
    forks: Vec<Signed>,
    list: List,
}

impl Known {
    /// `newest`, and of `others` the ones that are needed for their removals.
    fn of(newest: Signed, mut others: Vec<Signed>) -> Known {
        others.sort_by_key(|signed| std::cmp::Reverse((signed.list.serial, signed.list.digest())));
        let (mut list, mut forks) = (newest.list.clone(), Vec::new());
        for other in others {
            let more: Vec<Removed> = other.list.removed.iter().filter(|removed| !list.is_removed(&removed.id)).copied().collect();
            if !more.is_empty() {
                list.removed.extend(more);
                list.removed.sort_by_key(|removed| removed.id);
                forks.push(other);
            }
        }
        let removed: BTreeSet<Id> = list.removed.iter().map(|removed| removed.id).collect();
        list.servers.retain(|server| !removed.contains(&server.id));
        Known { newest, forks, list }
    }

    /// What the owner knows who signed the next list: it names every removal, so no older one is needed.
    pub(crate) fn alone(newest: Signed) -> Known {
        Known::of(newest, Vec::new())
    }

    /// The newest list as the owner signed it. Who is a member says [`Known::list`].
    #[must_use]
    pub const fn newest(&self) -> &Signed {
        &self.newest
    }

    /// The list that holds: the newest one without the servers that an older one takes out.
    #[must_use]
    pub const fn list(&self) -> &List {
        &self.list
    }

    /// The servers of the newest list that are kept out because an older one takes them out: two changes were made at once, and one of them removed these. The
    /// owner must hear it. The next change makes it good.
    #[must_use]
    pub fn kept_out(&self) -> Vec<&Server> {
        self.newest.list.servers.iter().filter(|server| self.list.is_removed(&server.id)).collect()
    }

    /// The signed texts, the newest first.
    #[must_use]
    pub fn text(&self) -> String {
        std::iter::once(&self.newest).chain(&self.forks).map(Signed::text).collect()
    }

    /// As many of the signed texts as fit into `most` bytes, the newest first.
    #[must_use]
    pub fn text_within(&self, most: usize) -> String {
        let mut text = String::new();
        for signed in std::iter::once(&self.newest).chain(&self.forks) {
            if text.len() + signed.text().len() > most {
                break;
            }
            text.push_str(signed.text());
        }
        text
    }

    #[must_use]
    pub fn stand(&self) -> Stand {
        // The ids alone: two servers that know the same removals from different lists agree.
        let removed = self.list.removed.iter().flat_map(|removed| removed.id.bytes().iter().copied());
        Stand { serial: self.newest.list.serial, digest: digest("azlin-servers-stand-1", &self.newest.list.digest().into_iter().chain(removed).collect::<Vec<u8>>()) }
    }
}

/// What a server knows, in 56 bytes: what servers tell each other all the time, so that the lists themselves travel only when they are needed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stand {
    pub serial: u64,
    digest: Digest,
}

impl Stand {
    /// The one of a server that has no list.
    pub const NONE: Stand = Stand { serial: 0, digest: [0; 48] };

    #[must_use]
    pub fn of(known: Option<&Known>) -> Stand {
        known.map_or(Stand::NONE, Known::stand)
    }

    #[must_use]
    pub fn bytes(&self) -> [u8; 56] {
        let mut bytes = [0u8; 56];
        bytes[..8].copy_from_slice(&self.serial.to_be_bytes());
        bytes[8..].copy_from_slice(&self.digest);
        bytes
    }

    #[must_use]
    pub fn read(bytes: &[u8; 56]) -> Stand {
        let (serial, digest) = bytes.split_at(8);
        Stand { serial: serial.iter().fold(0, |serial, byte| serial << 8 | u64::from(*byte)), digest: std::array::from_fn(|at| digest[at]) }
    }

    #[must_use]
    pub fn text(&self) -> String {
        hex(&self.bytes())
    }

    /// `None` for a text that is none.
    #[must_use]
    pub fn parse(text: &str) -> Option<Stand> {
        Some(Stand::read(&unhex(text)?.try_into().ok()?))
    }
}

/// What a server says to one that says how it stands.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Told {
    /// Both know the same.
    Same,
    /// The other one has a list with a higher number. It is only heard: the other one gives the list, and somebody who only says so changes nothing.
    Older(Stand),
    /// This server has no list.
    HasNone,
    /// What is known here, with something that the other one does not know, or another list with the same number.
    List(String),
}

/// What a server that knows `held` says to one that says that it stands at `said`.
pub fn tell(held: Option<&Known>, said: Stand) -> Told {
    let Some(held) = held else { return Told::HasNone };
    let own = held.stand();
    if own == said {
        Told::Same
    } else if said.serial > own.serial {
        Told::Older(own)
    } else {
        Told::List(held.text())
    }
}

/// What a list that was offered changes.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum News {
    /// Nothing: it was here already.
    Same,
    /// It holds from now on.
    Newer,
    /// It holds from now on, and it was not made from the one that was here: two changes were made at once, and one of them is lost. The owner must hear it.
    LostChange,
    /// It holds from now on. It is so much newer that nobody can say whether it was made from the one that was here: the owner looks at his servers.
    NewerNotKnown,
    /// Nothing: it has the number of the one that is here and says something else. Each server keeps its own until the owner signs the next. He must hear it.
    Conflict { serial: u64 },
    /// It is not newer, and takes out a server that the one that holds does not name as removed. That counts from now on.
    Removal,
}

/// What is known after a list was offered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Taken {
    pub held: Known,
    pub news: News,
    /// Where the one stands that offered it.
    pub theirs: Stand,
}

/// The texts of signed lists that stand one after the other, each up to the end of its line `sig`.
fn split(texts: &str) -> Result<Vec<&str>, Refused> {
    let (mut found, mut rest) = (Vec::new(), texts);
    while !rest.is_empty() {
        let at = if rest.starts_with("sig ") { 0 } else { rest.find("\nsig ").ok_or(Wrong::NoSignature)? + 1 };
        let end = at + rest[at..].find('\n').ok_or(Wrong::NoEnd)? + 1;
        let (one, more) = rest.split_at(end);
        if found.len() > MOST_FORKS {
            return Err(Wrong::TooLong.into());
        }
        found.push(one);
        rest = more;
    }
    if found.is_empty() {
        return Err(Wrong::NoEnd.into());
    }
    Ok(found)
}

/// Whether a text says, unchecked, that it takes out a server which `list` does not name as removed. When it does not, an older one is not worth a check of its
/// signature.
fn says_more(text: &str, list: &List) -> bool {
    text.lines().filter(|line| line.starts_with("removed ")).take(MOST_REMOVED).any(|line| Removed::parse(line).is_none_or(|removed| !list.is_removed(&removed.id)))
}

/// Whether a text says, unchecked, that it is a list of the network with this origin. One of another network is never an older one, whatever its number is: a
/// network that was founded again begins with number 1.
fn says_origin(text: &str, origin: &[u8; 16]) -> bool {
    text.lines().nth(5).and_then(|line| line.strip_prefix("origin ")) == Some(hex(origin).as_str())
}

/// What `newer` changes for somebody who holds `held`. Of a list that is further back than the ones it names, nobody can say whether it was made from it.
fn news_of(held: &List, newer: &List) -> News {
    match usize::try_from(newer.serial - held.serial - 1) {
        Ok(back) if back < MOST_BEFORE => {
            if newer.before.get(back) == Some(&held.digest()) {
                News::Newer
            } else {
                News::LostChange
            }
        }
        Ok(_) | Err(_) => News::NewerNotKnown,
    }
}

/// Judges the text `offered` (one signed list, or the newest one with older ones behind it) against what is known. The one place that decides which list holds.
///
/// # Errors
///
/// Why nothing of it is taken; what is held stays then.
pub fn judge(held: Option<&Known>, offered: &str, kind: NetworkKind, network: &str, owner: &VerifyKeys) -> Result<Taken, Refused> {
    let (mut known, mut news, mut theirs) = (held.cloned(), News::Same, Vec::new());
    let texts = split(offered)?;
    let highest = texts.iter().filter_map(|text| said_serial(text)).max().unwrap_or(0);
    for text in &texts {
        if let Some(known) = &known {
            if [&known.newest].into_iter().chain(&known.forks).any(|have| have.text == *text) {
                theirs.extend([&known.newest].into_iter().chain(&known.forks).filter(|have| have.text == *text).cloned());
                continue;
            }
            // Before the work of a signature: a true one is no better.
            let newest = &known.newest.list;
            if said_serial(text).is_some_and(|serial| serial < newest.serial) && says_origin(text, &newest.origin) && !says_more(text, &known.list) {
                continue;
            }
        }
        let signed = Signed::open(text, owner)?;
        if signed.list.kind != kind {
            return Err(Refused::OtherKind(signed.list.kind));
        }
        if signed.list.network != network {
            return Err(Refused::OtherNetwork(signed.list.network));
        }
        if known.as_ref().is_some_and(|known| known.newest.list.origin != signed.list.origin) {
            return Err(Refused::OtherOrigin);
        }
        theirs.push(signed.clone());
        known = Some(match known {
            None => {
                news = News::Newer;
                Known::of(signed, Vec::new())
            }
            Some(before) if signed.list.serial > before.newest.list.serial => {
                news = news_of(&before.newest.list, &signed.list);
                let Known { newest, mut forks, .. } = before;
                forks.push(newest);
                Known::of(signed, forks)
            }
            Some(before) => {
                let count = before.list.removed.len();
                let Known { newest, mut forks, .. } = before;
                forks.push(signed);
                let now = Known::of(newest, forks);
                if now.list.removed.len() > count && news == News::Same {
                    news = News::Removal;
                }
                now
            }
        });
    }
    let Some(known) = known else { return Err(Wrong::NoEnd.into()) };
    // What the other one knows is what it gave, its newest list first.
    let mut theirs = theirs.into_iter();
    let theirs = theirs.next().map(|newest| Known::of(newest, theirs.collect()));
    let (own, stand) = (known.stand(), Stand::of(theirs.as_ref()));
    if news == News::Same && stand != own {
        if theirs.is_some_and(|theirs| theirs.newest.list.serial == own.serial && theirs.newest.list != known.newest.list) {
            news = News::Conflict { serial: own.serial };
        } else if highest < own.serial {
            return Err(Refused::Older { serial: highest, held: own.serial });
        }
    }
    Ok(Taken { held: known, news, theirs: stand })
}

/// What can still be read of the text of a damaged file: every list in it that is whole and signed, taken together. One damaged byte spoils the list in which it
/// is, and no other. `None` when there is none.
///
/// # Errors
///
/// The file is not ours to replace: it says that it is of another kind of network, or the owner signed a list in it that belongs to another network or that
/// this version cannot read (a newer version of this program wrote it).
pub(crate) fn salvage(damaged: &str, kind: NetworkKind, network: &str, owner: &VerifyKeys) -> Result<Option<Known>, Refused> {
    // Every signature is as long as the others. So its end is known also when the byte that is damaged is the line break behind it.
    let length = "sig ".len() + 2 * sigset_len(SUITE).unwrap_or(0);
    let mut known: Option<Known> = None;
    for (start, _) in damaged.match_indices("azlin-servers ").take(MOST_FORKS + 1) {
        let rest = &damaged[start..];
        if let Some(other) = rest.lines().nth(1).and_then(|line| NetworkKind::parse(line.strip_prefix("kind ")?)).filter(|said| *said != kind) {
            return Err(Refused::OtherKind(other));
        }
        let Some(signature) = rest.find("\nsig ").map(|at| at + 1) else { break };
        let Some(one) = rest.get(..signature + length).map(|text| format!("{text}\n")) else { continue };
        if signed_body(&one, owner).is_err() {
            continue;
        }
        match judge(known.as_ref(), &one, kind, network, owner) {
            Ok(taken) => known = Some(taken.held),
            Err(Refused::Older { .. }) => {}
            Err(refused) => return Err(refused),
        }
    }
    Ok(known)
}

#[cfg(test)]
#[path = "list_test.rs"]
mod tests;

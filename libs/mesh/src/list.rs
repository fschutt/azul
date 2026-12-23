//! The signed list of a network: which servers are in it, how each is reached, and the id of its keys. The owner signs it; the servers hand
//! it on among themselves.
//!
//! ```text
//! azlin-servers 1
//! network main
//! serial 4
//! issued 1800000000
//! before 77aa..(96 digits) 41c0.. 9e02..
//! server fra1 3f9a..(96 digits) 203.0.113.10:443 [2001:db8::10]:443 | place 50.11,8.68 Frankfurt
//! server sfo1 9b21.. 198.51.100.7:443
//! sig HEX
//! ```
//!
//! The signature covers every byte before the line `sig`, and it is checked before anything of the body is believed. There is one way to write
//! the part that is signed: a text that says the same in another way is refused. What stands after ` | ` belongs to the program.
//!
//! **Which list holds** is decided by the serial alone: a server takes a higher one and never goes back. The time in `issued` is for people to read. No clock
//! decides anything here: a server whose clock is wrong would refuse the list that takes a thief out, or its own.
//!
//! **Two changes at once.** When two computers of the owner sign the next list at the same moment, one of the two changes is lost, and a server that was taken
//! out could be back. So a list names the ones that it was made from in `before` (their digests, the last one first). Who holds number 5 and gets another
//! number 5 keeps his ([`Refused::Conflict`]); who gets number 6 that was not made from his number 5 takes it, for all must end with the same list, and
//! hears that a change was lost ([`News::LostChange`]). The program must say both to the owner.

use std::{
    fmt,
    net::{IpAddr, SocketAddr},
};

use azul_crypto::{
    policy::Policy,
    sig::{self, sigset_len, SigSet, SigningKeys, VerifyKeys},
    CryptoError, Rng,
};

use crate::{digest, hex, unhex, valid_name, Digest, Id, SUITE};

static HEADER: &str = "azlin-servers 1";
/// The domain of the signature: a signature for something else never verifies here.
pub const DOMAIN: &str = "azlin-servers-1";
/// The most servers of a list, addresses of a server, bytes of a note, and bytes of a list with its signature.
pub const MOST_SERVERS: usize = 64;
pub const MOST_ADDRESSES: usize = 4;
pub const MOST_NOTE: usize = 200;
pub const MOST_BYTES: usize = 128 * 1024;
/// How many lists before it a list names.
pub const MOST_BEFORE: usize = 8;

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
    /// It is the list of another network.
    OtherNetwork(String),
    /// The one that is held is newer.
    Older { serial: u64, held: u64 },
    /// The one that is held has this serial and another content.
    Conflict { serial: u64 },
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
            Refused::OtherNetwork(name) => write!(out, "this is the list of the network {name}"),
            Refused::Older { serial, held } => write!(out, "the list of servers has the number {serial}, and number {held} is here already"),
            Refused::Conflict { serial } => write!(out, "there are two different lists of servers with the number {serial}: the one that is here stays. Change the network once more, then all have the same list"),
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
    pub network: String,
    /// Rises with every list that the owner signs.
    pub serial: u64,
    /// Seconds since 1970 when it was signed, by the clock of the owner. For people.
    pub issued: u64,
    /// The digests of the lists it was made from, the last one first ([`MOST_BEFORE`] at most).
    pub before: Vec<Digest>,
    /// In the order of their names.
    pub servers: Vec<Server>,
}

impl List {
    /// The list of a network without servers, before the first one is signed.
    #[must_use]
    pub fn new(network: &str) -> List {
        List { network: network.to_string(), serial: 0, issued: 0, before: Vec::new(), servers: Vec::new() }
    }

    #[must_use]
    pub fn server(&self, id: &Id) -> Option<&Server> {
        self.servers.iter().find(|server| server.id == *id)
    }

    /// Whether a server of the list has this address, for a listener that gives its servers a limit of their own. It proves nothing about who calls. An IPv4
    /// address that a listener for both kinds writes as an IPv6 one (`::ffff:203.0.113.10`) is the same address.
    #[must_use]
    pub fn has_address(&self, address: IpAddr) -> bool {
        self.servers.iter().flat_map(|server| &server.addresses).any(|have| have.ip().to_canonical() == address.to_canonical())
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
        let mut text = format!("{HEADER}\nnetwork {}\nserial {}\nissued {}\nbefore", self.network, self.serial, self.issued);
        for digest in &self.before {
            text.push(' ');
            text.push_str(&hex(digest));
        }
        text.push('\n');
        for server in &self.servers {
            text.push_str(&server.line());
            text.push('\n');
        }
        text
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
        if self.before.len() > MOST_BEFORE {
            return Err(Wrong::ManyBefore);
        }
        if self.servers.len() > MOST_SERVERS {
            return Err(Wrong::ManyServers);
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
        }
        Ok(())
    }

    fn parse(body: &str) -> Result<List, Wrong> {
        let mut lines = body.lines();
        if lines.next() != Some(HEADER) {
            return Err(Wrong::Header);
        }
        let mut field = |name: &'static str| lines.next().and_then(|line| line.strip_prefix(name)?.strip_prefix(' ')).ok_or(Wrong::NoLine(name));
        let network = field("network")?.to_string();
        let mut number = |name: &'static str| field(name)?.parse::<u64>().map_err(|_| Wrong::NoNumber(name));
        let (serial, issued) = (number("serial")?, number("issued")?);
        let before = lines.next().and_then(|line| line.strip_prefix("before")).ok_or(Wrong::NoLine("before"))?;
        let before = before.split(' ').skip(1).take(MOST_BEFORE + 1).map(|word| unhex(word)?.try_into().ok()).collect::<Option<Vec<Digest>>>().ok_or(Wrong::NoDigest)?;
        let servers = lines.take(MOST_SERVERS + 1).map(Server::parse).collect::<Result<Vec<Server>, Wrong>>()?;
        let list = List { network, serial, issued, before, servers };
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
        Ok(Signed { list: List::parse(body)?, text: text.to_string() })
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

/// The serial that a text says, unchecked: enough to see that it is not worth a check of its signature.
#[must_use]
pub fn said_serial(text: &str) -> Option<u64> {
    text.lines().nth(2)?.strip_prefix("serial ")?.parse().ok()
}

/// Which list a server holds, in 56 bytes: what servers tell each other all the time, so that the list itself travels only when it is needed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stand {
    pub serial: u64,
    digest: Digest,
}

impl Stand {
    /// Of the list that is held, or of none.
    #[must_use]
    pub fn of(held: Option<&Signed>) -> Stand {
        held.map_or(Stand { serial: 0, digest: [0; 48] }, |held| Stand { serial: held.list.serial, digest: held.list.digest() })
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
}

/// The list to give to a server that says it holds `said`: the one that is held here when it is newer, or when it has the same serial and another
/// content, so that the other one sees the [`Refused::Conflict`] and says it. A higher number is only heard: whoever has such a list gives it when it hears
/// ours, and somebody who only says so changes nothing.
#[must_use]
pub fn better(held: Option<&Signed>, said: Stand) -> Option<&Signed> {
    held.filter(|signed| signed.list.serial > said.serial || (signed.list.serial == said.serial && Stand::of(held) != said))
}

/// What a list that was offered changes.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum News {
    /// Nothing: it was here already.
    Same,
    /// It holds from now on.
    Newer,
    /// It holds from now on, and it was not made from the one that was here: two changes were made at once, and one of them is lost. The owner must
    /// hear it, for a server that he took out may be back.
    LostChange,
}

/// The list that holds after one was offered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Taken {
    pub held: Signed,
    pub news: News,
}

/// Judges the text `offered` against the list that is `held`. The one place that decides which of two lists holds.
///
/// # Errors
///
/// Why it is not taken; what is held stays then.
pub fn judge(held: Option<&Signed>, offered: &str, network: &str, owner: &VerifyKeys) -> Result<Taken, Refused> {
    if let Some(held) = held {
        if held.text == offered {
            return Ok(Taken { held: held.clone(), news: News::Same });
        }
        // An older list is refused by the number it says, before the work of a signature: a true one is no better.
        if let Some(serial) = said_serial(offered).filter(|serial| *serial < held.list.serial) {
            return Err(Refused::Older { serial, held: held.list.serial });
        }
    }
    let signed = Signed::open(offered, owner)?;
    let list = &signed.list;
    if list.network != network {
        return Err(Refused::OtherNetwork(list.network.clone()));
    }
    let Some(held) = held else { return Ok(Taken { held: signed, news: News::Newer }) };
    if list.serial < held.list.serial {
        return Err(Refused::Older { serial: list.serial, held: held.list.serial });
    }
    if list.serial == held.list.serial {
        // The signature is made with randomness: the same list signed twice has two texts and says one thing.
        return if *list == held.list { Ok(Taken { held: held.clone(), news: News::Same }) } else { Err(Refused::Conflict { serial: list.serial }) };
    }
    // Of a list that is further back than the ones it names, nobody can say whether it was made from it.
    let back = usize::try_from(list.serial - held.list.serial - 1).unwrap_or(usize::MAX);
    let is_from_held = back >= MOST_BEFORE || list.before.get(back) == Some(&held.list.digest());
    Ok(Taken { held: signed, news: if is_from_held { News::Newer } else { News::LostChange } })
}

#[cfg(test)]
#[path = "list_test.rs"]
mod tests;

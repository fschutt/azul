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
    Rng,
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

/// Why a list is not taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// It is not written as a list is written.
    Malformed(String),
    /// The owner did not sign it.
    NotSigned,
    /// It is the list of another network.
    OtherNetwork(String),
    /// The one that is held is newer.
    Older { serial: u64, held: u64 },
    /// The one that is held has this serial and another content.
    Conflict { serial: u64 },
}

impl fmt::Display for Refused {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Malformed(why) => write!(out, "the list of servers cannot be read: {why}"),
            Refused::NotSigned => out.write_str("the list of servers is not signed by the owner"),
            Refused::OtherNetwork(name) => write!(out, "this is the list of the network {name}"),
            Refused::Older { serial, held } => write!(out, "the list of servers has the number {serial}, and number {held} is here already"),
            Refused::Conflict { serial } => write!(out, "there are two different lists of servers with the number {serial}: the one that is here stays. Change the network once more, then all have the same list"),
        }
    }
}

impl std::error::Error for Refused {}

fn malformed(why: impl Into<String>) -> Refused {
    Refused::Malformed(why.into())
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

    fn parse(line: &str) -> Result<Server, Refused> {
        let (fields, note) = line.split_once(" | ").unwrap_or((line, ""));
        let mut words = fields.split(' ');
        let (first, name, id) = (words.next(), words.next().unwrap_or_default(), words.next().unwrap_or_default());
        if first != Some("server") {
            return Err(malformed("a line after the head starts with \"server\""));
        }
        let id = Id::parse(id).ok_or_else(|| malformed(format!("the id of {name:?} is 96 hexadecimal digits")))?;
        let addresses = words.map(|word| word.parse().map_err(|_| malformed(format!("{word:?} is no address with a port")))).collect::<Result<Vec<SocketAddr>, Refused>>()?;
        Ok(Server { name: name.to_string(), id, addresses, note: note.to_string() })
    }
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

    /// Takes the server of this name out. Whether there was one.
    pub fn take_out(&mut self, name: &str) -> bool {
        let before = self.servers.len();
        self.servers.retain(|have| have.name != name);
        self.servers.len() != before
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
    fn check(&self) -> Result<(), Refused> {
        if !valid_name(&self.network) {
            return Err(malformed(format!("{:?} cannot name a network", self.network)));
        }
        if self.before.len() > MOST_BEFORE {
            return Err(malformed(format!("a list names at most {MOST_BEFORE} lists before it")));
        }
        if self.servers.len() > MOST_SERVERS {
            return Err(malformed(format!("a network has at most {MOST_SERVERS} servers")));
        }
        for (at, server) in self.servers.iter().enumerate() {
            let name = &server.name;
            if !valid_name(name) {
                return Err(malformed(format!("{name:?} cannot name a server")));
            }
            if server.addresses.len() > MOST_ADDRESSES {
                return Err(malformed(format!("{name} has more than {MOST_ADDRESSES} addresses")));
            }
            if server.note.len() > MOST_NOTE || server.note.trim() != server.note || server.note.chars().any(char::is_control) {
                return Err(malformed(format!("the note of {name} is one line of at most {MOST_NOTE} bytes")));
            }
            let others = self.servers.iter().skip(at + 1);
            for other in others {
                if other.name <= *name {
                    return Err(malformed("each server is listed once, in the order of the names"));
                }
                if other.id == server.id {
                    return Err(malformed(format!("{name} and {} have the same id", other.name)));
                }
            }
        }
        Ok(())
    }

    fn parse(body: &str) -> Result<List, Refused> {
        let mut lines = body.lines();
        if lines.next() != Some(HEADER) {
            return Err(malformed(format!("it does not start with {HEADER:?}")));
        }
        let mut field = |name: &str| lines.next().and_then(|line| line.strip_prefix(name)?.strip_prefix(' ')).ok_or_else(|| malformed(format!("there is no line {name:?}")));
        let network = field("network")?.to_string();
        let mut number = |name: &str| field(name)?.parse::<u64>().map_err(|_| malformed(format!("the {name} is no number")));
        let (serial, issued) = (number("serial")?, number("issued")?);
        let before = lines.next().and_then(|line| line.strip_prefix("before")).ok_or_else(|| malformed("there is no line \"before\""))?;
        let before = before.split(' ').skip(1).take(MOST_BEFORE + 1).map(|word| unhex(word)?.try_into().ok()).collect::<Option<Vec<Digest>>>().ok_or_else(|| malformed("a list before it is named by 96 hexadecimal digits"))?;
        let servers = lines.take(MOST_SERVERS + 1).map(Server::parse).collect::<Result<Vec<Server>, Refused>>()?;
        let list = List { network, serial, issued, before, servers };
        list.check()?;
        if list.body() != body {
            return Err(malformed("it is not written the one way a list is written"));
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
    /// [`Refused::Malformed`] for a list that no server would take, keys of another suite, or when the system gives no randomness.
    pub fn sign(list: List, owner: &SigningKeys, rng: &mut dyn Rng) -> Result<Signed, Refused> {
        list.check()?;
        if owner.suite() != SUITE {
            return Err(malformed("the owner signs with keys of suite 3"));
        }
        let body = list.body();
        let set = sig::sign(&Policy::strongest(), owner, DOMAIN, body.as_bytes(), rng).map_err(|error| malformed(format!("it could not be signed: {error}")))?;
        let text = format!("{body}sig {}\n", hex(&set.to_bytes()));
        if text.len() > MOST_BYTES {
            return Err(malformed(format!("a list has at most {MOST_BYTES} bytes")));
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
            return Err(malformed(format!("it has more than {MOST_BYTES} bytes")));
        }
        let lines = text.strip_suffix('\n').ok_or_else(|| malformed("it does not end with a line break"))?;
        let at = lines.rfind('\n').map_or(0, |at| at + 1);
        let (body, last) = lines.split_at(at);
        let signature = last.strip_prefix("sig ").and_then(unhex).ok_or_else(|| malformed("the last line is no signature"))?;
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

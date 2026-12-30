//! The servers of a network, as azproxy knows them. The list itself is the one of the crate `azlin_mesh` ([`azlin_mesh::list`]): the owner's computer signs it
//! with the control key when a server is put into the network or taken out of it, and the servers hand it on among themselves. Which list holds, that a
//! removal is for ever, and how the file is kept are decided there ([`azlin_mesh::kept`]). Here stands what azproxy reads out of it, and which network a server
//! is in.
//!
//! ```text
//! server fra1 51c7...(96 hex) 203.0.113.10:80 [2001:db8::10]:80 | key 3f9a0c...(32 hex) place 50.11,8.68 label Frankfurt
//! ```
//!
//! The id is the one of the key with which the server says on a link who it is, the port is the one of its redirect listener, and the note has the fingerprint of
//! the key for its records, which is the name of the server inside azproxy, and its place.
//!
//! **A server is in one network or in none.** The file `<state>/network/NAME.txt` says in which one. A list that names a server which is in another network is
//! refused ([`accept`]), and a list that does not name it takes it out: its file goes.

use std::{
    fs,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_mesh::{
    kept::{Kept, Left, Stored, Trouble},
    list::{judge, said_network, List, News, Refused, Server, Wrong},
    NetworkKind,
};

/// The id of a server on the links between the servers of a network.
pub use azlin_mesh::Id as LinkId;
/// The most addresses of one server.
pub use azlin_mesh::list::MOST_ADDRESSES;

use crate::{control, position::Position, store::Store};

/// How the text of a list begins, whatever its version is.
pub static LIST_START: &str = "azlin-servers ";
/// What a server says of a list that takes it out.
pub(crate) static NOT_NAMED: &str = "does not name this server";
/// The port on which the others reach a server, when the list says nothing else to a person: the one of the redirect listener.
const PORT: u16 = 80;

/// The id of a founding ([`azlin_mesh::list::List::origin`]).
pub type Origin = [u8; 16];

/// One server of a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    /// The name of the server on the owner's computer.
    pub name: String,
    /// The fingerprint of the key of the server (`records::fingerprint`, 32 hexadecimal digits).
    pub id: String,
    /// The id of the key with which it says on a link who it is ([`crate::store::Store::link_key`]).
    pub link: LinkId,
    /// The addresses the server is reached at.
    pub addresses: Vec<IpAddr>,
    /// Where it was declared to be.
    pub place: Option<Position>,
    /// The port the others reach it on (its redirect listener), when it is not 80. `None` for a server without an address.
    pub port: Option<u16>,
}

impl Member {
    /// The server as the list has it.
    #[must_use]
    pub fn server(&self) -> Server {
        let mut note = format!("key {}", self.id);
        if let Some(place) = &self.place {
            note.push_str(&format!(" place {}", place.coordinates()));
            if let Some(label) = &place.label {
                note.push_str(&format!(" label {label}"));
            }
        }
        let port = self.port.unwrap_or(PORT);
        Server { name: self.name.clone(), id: self.link, addresses: self.addresses.iter().map(|address| SocketAddr::new(*address, port)).collect(), note }
    }

    /// Reads a server of a list. There is one way to write it: a note with two spaces, or port 80 for one address and 8080 for the other, is refused.
    ///
    /// # Errors
    ///
    /// A sentence that names the server.
    pub fn of(server: &Server) -> Result<Member, String> {
        let bad = |why: &str| format!("the entry of {} is not one of a web server: {why}", server.name);
        let rest = server.note.strip_prefix("key ").ok_or_else(|| bad("its key is missing"))?;
        let (fields, label) = rest.split_once(" label ").map_or((rest, None), |(fields, label)| (fields, Some(label)));
        let (id, place) = fields.split_once(" place ").map_or((fields, None), |(id, place)| (id, Some(place)));
        if id.len() != crate::records::FINGERPRINT_DIGITS || !id.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(bad(&format!("the fingerprint of a key has {} lower case hexadecimal digits", crate::records::FINGERPRINT_DIGITS)));
        }
        let place = match (place, label) {
            (Some(place), label) => Some(Position::parse(place, label).map_err(|failure| bad(&failure.message))?),
            (None, Some(_)) => return Err(bad("it has a label and no place")),
            (None, None) => None,
        };
        let addresses: Vec<IpAddr> = server.addresses.iter().map(SocketAddr::ip).collect();
        if addresses.iter().enumerate().any(|(at, address)| addresses[..at].contains(address)) {
            return Err(bad("an address is named twice"));
        }
        let port = server.addresses.first().map(SocketAddr::port).filter(|port| *port != PORT);
        let member = Member { name: server.name.clone(), id: id.to_string(), link: server.id, addresses, place, port };
        if port == Some(0) || member.server() != *server {
            return Err(bad("it is not written the one way an entry is written"));
        }
        Ok(member)
    }
}

/// The servers of a network. Its signature was checked, and a server that an older list takes out is not in it ([`azlin_mesh::list::Known::list`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerList {
    pub network: String,
    /// The random id that the network got when it was founded. Example: the owner deletes `main` and makes a new `main`. That is another network with another id,
    /// and what was signed for the first one counts for nothing in the second.
    pub origin: Origin,
    /// Rises with every list the owner signs for the network.
    pub serial: u64,
    /// Seconds since 1970 when it was signed.
    pub issued: u64,
    /// The servers, in the order of their names.
    pub members: Vec<Member>,
}

impl ServerList {
    /// Reads what azproxy needs of a list.
    ///
    /// # Errors
    ///
    /// A sentence for a server that is no web server, or two of them with the same key.
    pub fn of(list: &List) -> Result<ServerList, String> {
        let members = list.servers.iter().map(Member::of).collect::<Result<Vec<Member>, String>>()?;
        for (at, member) in members.iter().enumerate() {
            if let Some(twin) = members[..at].iter().find(|other| other.id == member.id) {
                return Err(format!("{} and {} have the same key", twin.name, member.name));
            }
        }
        Ok(ServerList { network: list.network.clone(), origin: list.origin, serial: list.serial, issued: list.issued, members })
    }

    /// Whether a text of the owner that says `network` and `origin` is one about this network. The name alone does not say it: a network that was deleted and
    /// founded again has the same one.
    #[must_use]
    pub fn is_of(&self, network: &str, origin: &Origin) -> bool {
        self.network == network && self.origin == *origin
    }

    /// The id of the network as a word, for the name of a file or a folder that belongs to this network and to no other one of the same name.
    #[must_use]
    pub fn id(&self) -> String {
        azlin_sdt::text::hex(&self.origin)
    }

    /// The member whose key has the fingerprint `id`.
    #[must_use]
    pub fn member(&self, id: &str) -> Option<&Member> {
        self.members.iter().find(|member| member.id == id)
    }
}

/// The failure of a list that was offered and is not taken.
pub(crate) fn refusal(refused: &Refused) -> Failure {
    let code = match refused {
        Refused::Malformed(Wrong::TooLong) => "list-too-large",
        Refused::Malformed(_) => "list-malformed",
        Refused::NotSigned | Refused::OtherSuite | Refused::NotMade(_) => "list-signature",
        Refused::OtherOrigin => "list-founded-again",
        Refused::OtherKind(_) => "list-kind",
        Refused::OtherNetwork(_) => "list-network",
        Refused::NoNetwork => "list-left",
        Refused::Older { .. } => "list-older",
    };
    Failure::new(exit::REFUSED, code, refused.to_string())
}

/// The failure of the file of a list. One that was read and is no list of the owner is damaged (78), everything else is the disk (74).
pub(crate) fn unread(path: &Path, trouble: &Trouble) -> Failure {
    match trouble {
        Trouble::Refused(refused) => Failure::config("list-damaged", format!("{}: {refused}", path.display())),
        Trouble::Io(..) | Trouble::NotSafe(..) | Trouble::Locked(_) | Trouble::OpenFolder(_) | Trouble::OldFile(_) | Trouble::OtherFile(_) => Failure::new(exit::IO, "io", trouble.to_string()),
    }
}

/// The folder of the list in the state folder of a server.
#[must_use]
pub fn dir(root: &Path) -> PathBuf {
    root.join("network")
}

pub(crate) fn file(root: &Path, network: &str) -> PathBuf {
    dir(root).join(format!("{network}.txt"))
}

/// The network that a server is in.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Joined {
    NoNetwork,
    /// The one with this name. Whether the list still names the server says the list.
    In(String),
}

/// Which network the server with the state folder `root` is in.
///
/// # Errors
///
/// A folder that cannot be read (74), which is not a server without a network, and one with the lists of two networks (78): nobody knows then which of them counts.
pub fn joined(root: &Path) -> Result<Joined, Failure> {
    let folder = dir(root);
    let wrong = |error: &std::io::Error| Failure::io(&folder.display().to_string(), error);
    let entries = match fs::read_dir(&folder) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Joined::NoNetwork),
        entries => entries.map_err(|error| wrong(&error))?,
    };
    let mut names: Vec<String> = Vec::new();
    for entry in entries {
        let Ok(name) = entry.map_err(|error| wrong(&error))?.file_name().into_string() else { continue };
        names.extend(name.strip_suffix(".txt").filter(|name| crate::home::valid_name(name)).map(str::to_string));
    }
    names.sort();
    match names.as_slice() {
        [] => Ok(Joined::NoNetwork),
        [name] => Ok(Joined::In(name.clone())),
        [..] => Err(Failure::config("two-networks", format!("{} has the server lists of {}, and a server is in one network. Take the wrong one away", folder.display(), names.join(", ")))),
    }
}

/// The kept list of `network` on this server. It lets nobody in whom the owner did not name, whose key this server trusts.
///
/// # Errors
///
/// A refusal (2) for a server that trusts no owner key yet, and a damaged key (78).
pub fn kept(store: &Store, network: &str) -> Result<Kept, Failure> {
    let owner = control::read_trusted(store)?.ok_or_else(|| Failure::new(exit::REFUSED, "no-owner-control-key", "this server trusts no owner key yet: run azproxy trust with the public control key of the owner"))?;
    Ok(Kept::new(&file(store.root(), network), NetworkKind::Proxy, network, owner))
}

/// The list of `network` that the server holds, read from its file with the signature. `None` when it is not in that network.
///
/// # Errors
///
/// A file that cannot be read (74), and one that holds no list of the owner (78): nobody may take it for no list.
pub fn held(root: &Path, network: &str) -> Result<Option<ServerList>, Failure> {
    let path = file(root, network);
    if !crate::home::valid_name(network) || matches!(fs::symlink_metadata(&path), Err(error) if error.kind() == std::io::ErrorKind::NotFound) {
        return Ok(None);
    }
    let known = kept(&Store::new(root), network)?.read().map_err(|trouble| unread(&path, &trouble))?;
    known.map(|known| ServerList::of(known.list())).transpose().map_err(|why| Failure::config("list-damaged", format!("{}: {why}", path.display())))
}

/// The list of the network that the server is in, `None` for a server without one.
///
/// # Errors
///
/// As [`joined`] and [`held`].
pub fn mine(root: &Path) -> Result<Option<ServerList>, Failure> {
    match joined(root)? {
        Joined::NoNetwork => Ok(None),
        Joined::In(network) => held(root, &network),
    }
}

/// The check before a signed text of `network`, founded as `origin`, is taken: the list that the server holds has to name it. Example: the word about a pause in
/// `shop` is refused with `code` by a server that was taken out of `shop`, and by one that is in a `shop` that was founded again since.
///
/// # Errors
///
/// A refusal (2) for a server that is not in it, and as [`held`]: a list that cannot be read is no reason to take the text.
pub(crate) fn has_to_be_in(store: &Store, network: &str, origin: &Origin, code: &'static str) -> Result<(), Failure> {
    let own = control::proxy_fingerprint(store)?;
    match held(store.root(), network)? {
        Some(list) if !list.is_of(network, origin) => Err(Failure::new(exit::REFUSED, code, format!("this is about another network with the name {network}, one from before or one that was founded again. This server is not in that one"))),
        Some(list) if list.member(&own).is_some() => Ok(()),
        Some(_) | None => Err(Failure::new(exit::REFUSED, code, format!("this server is not in the network {network} by the signed list it holds"))),
    }
}

/// What a server did with a list it was given.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Taken {
    /// The list is the one the server holds now; `was` is the serial it held before.
    New { network: String, serial: u64, was: Option<u64> },
    /// The list took the place of a damaged one, which lies beside it as `NETWORK.txt.damaged`.
    InPlaceOfDamaged { network: String, serial: u64 },
    /// The server holds this very list already.
    Same { network: String, serial: u64 },
    /// The list does not name the server, so it is in no network now.
    Out { network: String, serial: u64 },
}

impl Taken {
    /// The line of `azproxy apply` and of the log.
    #[must_use]
    pub fn line(&self) -> String {
        match self {
            Taken::New { network, serial, was: Some(was) } => format!("server list of {network}: serial {serial} taken (it held {was})"),
            Taken::New { network, serial, was: None } => format!("server list of {network}: serial {serial} taken (the first one)"),
            Taken::InPlaceOfDamaged { network, serial } => format!("server list of {network}: serial {serial} taken, in place of a damaged one"),
            Taken::Same { network, serial } => format!("server list of {network}: serial {serial} held already"),
            Taken::Out { network, serial } => format!("server list of {network}: serial {serial} {NOT_NAMED}, so it is out of the network"),
        }
    }
}

/// Takes a signed list that the owner gave to this server ([`Kept::offer`]). One that names the server puts it into the network, or stays without effect when a
/// newer one is here; one that does not name it takes it out.
///
/// Example: this server is in `shop`. The list of `blog` that names it is refused, since a server is in one network: the owner's command takes it out of `shop` first.
///
/// # Errors
///
/// A refusal (2) for a server that trusts no owner key yet or is in another network (`other-network`), a list that does not verify, an older list (`list-older`)
/// or another list of the same serial (`list-conflict`); (78) for two lists here; an IO failure (74).
pub fn accept(store: &Store, text: &str) -> Result<Taken, Failure> {
    let network = said_network(text).ok_or_else(|| refusal(&Refused::Malformed(Wrong::NoLine("network"))))?.to_string();
    let folder = dir(store.root());
    // Two commands at the same time do not put this server into two networks.
    let _lock = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&folder)).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))?;
    let kept = kept(store, &network)?;
    let owner = control::read_trusted(store)?.ok_or_else(|| Failure::new(exit::REFUSED, "no-owner-control-key", "this server trusts no owner key"))?;
    // By itself first: nothing is written of a list that the owner did not sign, or that this version cannot read.
    let given = judge(None, text, NetworkKind::Proxy, &network, &owner).map_err(|refused| refusal(&refused))?.held;
    let servers = ServerList::of(given.list()).map_err(|why| Failure::new(exit::REFUSED, "list-malformed", why))?;
    let own = LinkId::of(&store.link_key()?.verify_keys());
    let (names_it, serial) = (given.list().server(&own).is_some(), given.list().serial);
    if !names_it && servers.member(&control::proxy_fingerprint(store)?).is_some() {
        // The owner wants this server in the network and has the id of a key that it had before: it is not out, and it is not in either.
        return Err(Failure::new(exit::REFUSED, "list-other-key", format!("the list of {network} names another key for the links of this server than it has: azproxy network move SERVER {network}")));
    }
    match joined(store.root())? {
        Joined::In(other) if other != network && names_it => {
            return Err(Failure::new(exit::REFUSED, "other-network", format!("this server is in the network {other}, and a server is in one network: azproxy network move SERVER {network}")));
        }
        Joined::In(other) if other != network => return Ok(Taken::Out { network, serial }),
        Joined::NoNetwork if !names_it => return Ok(Taken::Out { network, serial }),
        Joined::In(_) | Joined::NoNetwork => {}
    }
    perm::make_private_dir(&folder)?;
    let was = match kept.read() {
        Ok(known) => known.map(|known| known.list().serial),
        // [`Kept::offer`] decides whether the file can be replaced, and says it.
        Err(_) => None,
    };
    let offered = kept.offer(text).map_err(|refused| refusal(&refused))?;
    if let News::Conflict { serial } = offered.taken.news {
        return Err(Failure::new(exit::REFUSED, "list-conflict", format!("the list of {network} has serial {serial}, the serial of the list this server holds, and other content: the one held stays. Sign the list again with a higher serial")));
    }
    // An older list may take the server out as well: a removal always counts.
    let serial = offered.taken.held.list().serial;
    if offered.taken.held.list().server(&own).is_none() {
        let (Left::Now | Left::Before) = kept.leave().map_err(|trouble| unread(&file(store.root(), &network), &trouble))?;
        return Ok(Taken::Out { network, serial });
    }
    Ok(match (offered.stored, offered.taken.news) {
        (Stored::Not(why), _) => return Err(unread(&file(store.root(), &network), &why)),
        (Stored::InPlaceOfDamaged(_), _) => Taken::InPlaceOfDamaged { network, serial },
        (Stored::Safe, News::Same) => Taken::Same { network, serial },
        (Stored::Safe, News::Newer | News::LostChange | News::NewerNotKnown | News::Removal | News::Conflict { .. }) => Taken::New { network, serial, was },
    })
}

/// Whether a server is still in its network.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stays {
    /// It took its list away.
    Out,
    /// The list names it, by the key of its links that it has now, or by the key for its records alone.
    WithKey(LinkId),
}

/// Takes this server out of `network` when the list in the file does not name it any more. A server hears of its removal from another one as well, and then no
/// command of the owner takes its list away. The list and the key are read anew, under the lock of [`accept`]: a command may have put it in again a moment ago.
///
/// # Errors
///
/// As [`held`], and the failure of the key.
pub(crate) fn leave_when_out(store: &Store, network: &str) -> Result<Stays, Failure> {
    let _lock = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&dir(store.root()))).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))?;
    let link = LinkId::of(&store.link_key()?.verify_keys());
    let Some(list) = held(store.root(), network)? else { return Ok(Stays::Out) };
    if list.member(&control::proxy_fingerprint(store)?).is_some() || list.members.iter().any(|member| member.link == link) {
        return Ok(Stays::WithKey(link));
    }
    let (Left::Now | Left::Before) = kept(store, network)?.leave().map_err(|trouble| unread(&file(store.root(), network), &trouble))?;
    Ok(Stays::Out)
}

#[cfg(feature = "install")]
pub mod owner;
#[cfg(feature = "install")]
pub use owner::{build, origin_of, catch_up, is_behind, is_leaving, is_settled, last_change, members, publish_change, tell_again, forget, who_waits, publish_now, publish_quietly, renew, saved, undelivered, will_leave, will_leave_no_more, About, CaughtUp, Change, Found, Hears, Leavers, Newest, Published, Renewed, Saved, TakenOver, Turn};

#[cfg(test)]
#[path = "serverlist_test.rs"]
mod tests;

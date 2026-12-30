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
//! **A server is in one network or in none.** The file `network/NAME.txt` in the folder that counts ([`crate::store::rooms`]) says in which one. A list that names a server which is in another network is
//! refused ([`accept`]), and a list that does not name it takes it out: it works in another folder from then on.

use std::{
    fs,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    time::Duration,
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

use azul_crypto::rng::OsRng;

use crate::{
    control,
    position::Position,
    records::ForServer,
    store::{rooms, Store},
};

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
pub fn dir(store: &Store) -> PathBuf {
    store.room_root().join("network")
}

pub(crate) fn file(store: &Store, network: &str) -> PathBuf {
    dir(store).join(format!("{network}.txt"))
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
/// Also the folder of a network whose list is missing (78): the server is in that network and does not know with whom, so it runs no app as if it were alone.
pub fn joined(store: &Store) -> Result<Joined, Failure> {
    match (listed(store)?, store.room_name().map(|name| name.whose())) {
        (Joined::NoNetwork, Some(rooms::Whose::Network(_))) => {
            Err(Failure::config("list-damaged", format!("{} has no server list, although this is the folder of a network: the owner sends it again with azproxy network move SERVER NETWORK", dir(store).display())))
        }
        (listed, Some(rooms::Whose::Network(_) | rooms::Whose::NoNetwork(_)) | None) => Ok(listed),
    }
}

/// The network whose list lies in the folder of `store`.
fn listed(store: &Store) -> Result<Joined, Failure> {
    let folder = dir(store);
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
    Ok(Kept::new(&file(store, network), NetworkKind::Proxy, network, owner))
}

/// The list of `network` that the server holds, read from its file with the signature. `None` when it is not in that network.
///
/// # Errors
///
/// A file that cannot be read (74), and one that holds no list of the owner (78): nobody may take it for no list.
pub fn held(store: &Store, network: &str) -> Result<Option<ServerList>, Failure> {
    let path = file(store, network);
    if !crate::home::valid_name(network) || matches!(fs::symlink_metadata(&path), Err(error) if error.kind() == std::io::ErrorKind::NotFound) {
        return Ok(None);
    }
    let known = kept(store, network)?.read().map_err(|trouble| unread(&path, &trouble))?;
    let list = known.map(|known| ServerList::of(known.list())).transpose().map_err(|why| Failure::config("list-damaged", format!("{}: {why}", path.display())))?;
    // The folder is named after the network: a list of another one was put there by a person.
    if let Some((name, list)) = store.room_name().zip(list.as_ref()) {
        if name.whose() != rooms::Whose::Network(list.origin) {
            return Err(Failure::config("list-damaged", format!("{} is the list of another network than the one of its folder", path.display())));
        }
    }
    Ok(list)
}

/// The list of the network that the server is in, `None` for a server without one.
///
/// # Errors
///
/// As [`joined`] and [`held`].
pub fn mine(store: &Store) -> Result<Option<ServerList>, Failure> {
    match joined(store)? {
        Joined::NoNetwork => Ok(None),
        Joined::In(network) => held(store, &network),
    }
}

/// The file with the list of the network that the server is in.
///
/// # Errors
///
/// As [`joined`].
pub fn file_of_mine(store: &Store) -> Result<Option<PathBuf>, Failure> {
    Ok(match joined(store)? {
        Joined::NoNetwork => None,
        Joined::In(network) => Some(file(store, &network)),
    })
}

/// [`mine`], and how many servers were ever taken out of the network. That number only rises: a list names each of them for ever.
///
/// # Errors
///
/// As [`mine`].
pub fn mine_with_removals(store: &Store) -> Result<Option<(ServerList, usize)>, Failure> {
    let Some(list) = mine(store)? else { return Ok(None) };
    let known = kept(store, &list.network)?.read().map_err(|trouble| unread(&file(store, &list.network), &trouble))?;
    Ok(known.map(|known| (list, known.list().removed.len())))
}

/// This server and the network that it is in: what a text that is signed for one server has to name.
///
/// # Errors
///
/// As [`mine`], and the failure of the key of this server.
pub fn here(store: &Store) -> Result<ForServer, Failure> {
    let network = match store.room_name().map(|name| name.whose()) {
        Some(rooms::Whose::Network(origin)) => Some(origin),
        Some(rooms::Whose::NoNetwork(_)) => None,
        // The one folder of a test has only its list.
        None => mine(store)?.map(|list| list.origin),
    };
    Ok(ForServer { id: control::proxy_fingerprint(store)?, network })
}

/// The check before a signed text of `network`, founded as `origin`, is taken: the list that the server holds has to name it. Example: the word about a pause in
/// `shop` is refused with `code` by a server that was taken out of `shop`, and by one that is in a `shop` that was founded again since.
///
/// # Errors
///
/// A refusal (2) for a server that is not in it, and as [`held`]: a list that cannot be read is no reason to take the text.
pub(crate) fn has_to_be_in(store: &Store, network: &str, origin: &Origin, code: &'static str) -> Result<(), Failure> {
    let own = control::proxy_fingerprint(store)?;
    match held(store, network)? {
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
/// Whoever comes into a network works in a new and empty folder from then on, and so does whoever goes out of one ([`rooms`]). The caller holds no store that
/// was opened with [`Store::open`]: the move waits for all commands that are under way.
///
/// Example: this server is in `shop`. The list of `blog` that names it is refused, since a server is in one network: the owner's command takes it out of `shop` first.
///
/// # Errors
///
/// A refusal (2) for a server that trusts no owner key yet or is in another network (`other-network`), a list that does not verify, an older list (`list-older`)
/// or another list of the same serial (`list-conflict`); (78) for two lists here; an IO failure (74).
pub fn accept(store: &Store, text: &str) -> Result<Taken, Failure> {
    let network = said_network(text).ok_or_else(|| refusal(&Refused::Malformed(Wrong::NoLine("network"))))?.to_string();
    // Two commands at the same time do not put this server into two networks.
    let _lock = one_at_a_time(store, rooms::PATIENCE)?;
    let store = &rooms::again(store)?;
    let owner = control::read_trusted(store)?.ok_or_else(|| Failure::new(exit::REFUSED, "no-owner-control-key", "this server trusts no owner key yet: run azproxy trust with the public control key of the owner"))?;
    // By itself first: nothing is written of a list that the owner did not sign, or that this version cannot read.
    let given = judge(None, text, NetworkKind::Proxy, &network, &owner).map_err(|refused| refusal(&refused))?.held;
    let servers = ServerList::of(given.list()).map_err(|why| Failure::new(exit::REFUSED, "list-malformed", why))?;
    let own = LinkId::of(&store.link_key()?.verify_keys());
    let (names_it, serial) = (given.list().server(&own).is_some(), given.list().serial);
    if !names_it && servers.member(&control::proxy_fingerprint(store)?).is_some() {
        // The owner wants this server in the network and has the id of a key that it had before: it is not out, and it is not in either.
        return Err(Failure::new(exit::REFUSED, "list-other-key", format!("the list of {network} names another key for the links of this server than it has: azproxy network move SERVER {network}")));
    }
    // A list of this very network takes the place of one that is missing or damaged, and one of another network with the same name does not.
    let id = store.room_name().map(|name| name.whose());
    let in_which = match (listed(store)?, id) {
        (Joined::NoNetwork, Some(rooms::Whose::Network(id))) if id == servers.origin => Joined::In(network.clone()),
        (Joined::NoNetwork, Some(rooms::Whose::Network(_))) => joined(store)?,
        (Joined::In(name), Some(rooms::Whose::Network(id))) if name == network && id != servers.origin => return Err(refusal(&Refused::OtherOrigin)),
        (listed, Some(rooms::Whose::Network(_) | rooms::Whose::NoNetwork(_)) | None) => listed,
    };
    match in_which {
        Joined::In(other) if other != network && names_it => {
            Err(Failure::new(exit::REFUSED, "other-network", format!("this server is in the network {other}, and a server is in one network: azproxy network move SERVER {network}")))
        }
        Joined::In(other) if other != network => Ok(Taken::Out { network, serial }),
        Joined::NoNetwork if !names_it => Ok(Taken::Out { network, serial }),
        Joined::NoNetwork => join(store, &network, servers.origin, text, &own),
        Joined::In(_) => {
            let taken = offer(store, &network, text, &own)?;
            if matches!(taken, Taken::Out { .. }) {
                go_out(store, &network, rooms::PATIENCE)?;
            }
            Ok(taken)
        }
    }
}

/// The file with the serial of the list with which the server came into the network, in the folder of the network.
static ENTERED: &str = "entered-with";

/// The serial of the list with which the server came into the network whose folder `store` is. What the owner signed under an earlier list was signed when the server
/// was not in the network yet. 0 for a folder without a network, and for the one folder of a test.
///
/// # Errors
///
/// An IO failure (74), and a config failure (78) for a file that says no number.
pub fn entered_with(store: &Store) -> Result<u64, Failure> {
    let path = store.room_root().join(ENTERED);
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(Failure::io(&path.display().to_string(), &error)),
        Ok(_) => {}
    }
    Store::read_text(&path)?.trim().parse().map_err(|_| Failure::config("entered-unread", format!("{} says no number of a list", path.display())))
}

/// The lock under which a server comes into a network or goes out of one.
fn one_at_a_time(store: &Store, patience: Duration) -> Result<fs::File, Failure> {
    let path = azlin_sdt::filelock::beside(&store.base_root().join("network"));
    let file = fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path).map_err(|error| Failure::io(&path.display().to_string(), &error))?;
    rooms::hold_alone(&file, &path, patience)?;
    Ok(file)
}

/// Puts a server that is in no network into the one of `text`. When it was in this very network before, the list that it had at the end comes into the new folder
/// first: an older list that somebody kept, and that names the server still, does not bring it back.
fn join(store: &Store, network: &str, origin: Origin, text: &str, own: &LinkId) -> Result<Taken, Failure> {
    let before = rooms::last_list_of(store, &origin, network)?;
    let taken = std::cell::RefCell::new(None);
    let entered = rooms::enter(store, rooms::Whose::Network(origin), rooms::PATIENCE, &|new| {
        perm::make_private_dir(&dir(new))?;
        if let Some(before) = &before {
            perm::write_file(&file(new, network), before, 0o600, true)?;
        }
        let result = offer(new, network, text, own)?;
        let is_out = matches!(result, Taken::Out { .. });
        if let Taken::New { serial, .. } | Taken::Same { serial, .. } | Taken::InPlaceOfDamaged { serial, .. } = &result {
            perm::write_file(&new.room_root().join(ENTERED), format!("{serial}\n").as_bytes(), 0o600, true)?;
        }
        *taken.borrow_mut() = Some(result);
        if is_out { Err(Failure::new(exit::REFUSED, "list-left", format!("the newest list of {network} {NOT_NAMED}"))) } else { Ok(()) }
    });
    match (entered, taken.into_inner()) {
        // It stays in the folder where it is.
        (Err(_), Some(out @ Taken::Out { .. })) | (Ok(()), Some(out)) => Ok(out),
        (Err(failure), _) => Err(failure),
        (Ok(()), None) => Err(Failure::new(exit::FAILED, "list-lost", format!("the list of {network} was not taken"))),
    }
}

/// Puts the list into the file of this folder, when it is newer than the one that is there.
fn offer(store: &Store, network: &str, text: &str, own: &LinkId) -> Result<Taken, Failure> {
    let kept = kept(store, network)?;
    perm::make_private_dir(&dir(store))?;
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
    let (network, serial) = (network.to_string(), offered.taken.held.list().serial);
    if offered.taken.held.list().server(own).is_none() {
        return Ok(Taken::Out { network, serial });
    }
    Ok(match (offered.stored, offered.taken.news) {
        (Stored::Not(why), _) => return Err(unread(&file(store, &network), &why)),
        (Stored::InPlaceOfDamaged(_), _) => Taken::InPlaceOfDamaged { network, serial },
        (Stored::Safe, News::Same) => Taken::Same { network, serial },
        (Stored::Safe, News::Newer | News::LostChange | News::NewerNotKnown | News::Removal | News::Conflict { .. }) => Taken::New { network, serial, was },
    })
}

/// Takes this server out of its network: it works in a new folder that belongs to no network from then on. The folder from before keeps the list, so that a list
/// from before it does not bring the server back ([`join`]).
fn go_out(store: &Store, network: &str, patience: Duration) -> Result<(), Failure> {
    // The one folder of a test stays where it is, and only its list goes.
    if store.room_name().is_none() {
        let (Left::Now | Left::Before) = kept(store, network)?.leave().map_err(|trouble| unread(&file(store, network), &trouble))?;
        return Ok(());
    }
    rooms::enter(store, rooms::no_network(&mut OsRng)?, patience, &|_| Ok(()))
}

/// Whether a server is still in its network.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stays {
    /// It is in another folder now.
    Out,
    /// The list names it, by the key of its links that it has now, or by the key for its records alone.
    WithKey(LinkId),
}

/// Takes this server out of `network` when the list in the file does not name it any more. A server hears of its removal from another one as well, and then no
/// command of the owner takes its list away. The list and the key are read anew, under the lock of [`accept`]: a command may have put it in again a moment ago.
///
/// # Errors
///
/// As [`held`], the failure of the key, and `busy` (75) while a command is under way: the caller is the look of the running server, which comes again.
pub(crate) fn leave_when_out(store: &Store, network: &str) -> Result<Stays, Failure> {
    let _lock = one_at_a_time(store, Duration::ZERO)?;
    if !rooms::counts(store)? {
        return Ok(Stays::Out);
    }
    let link = LinkId::of(&store.link_key()?.verify_keys());
    // No list in the folder of a network is a damaged one, and an error.
    let Some(list) = held(store, network)? else { return joined(store).map(|_| Stays::Out) };
    if list.member(&control::proxy_fingerprint(store)?).is_some() || list.members.iter().any(|member| member.link == link) {
        return Ok(Stays::WithKey(link));
    }
    go_out(store, network, Duration::ZERO)?;
    Ok(Stays::Out)
}

#[cfg(feature = "install")]
pub mod owner;
#[cfg(feature = "install")]
pub use owner::{build, bring_newest, is_out, came_with, note_came, for_servers, list_of, origin_of, notes, catch_up, is_behind, is_leaving, is_settled, last_change, members, publish_change, tell_again, forget, unheard, who_waits, publish_now, publish_quietly, renew, saved, undelivered, will_leave, will_leave_no_more, About, CaughtUp, Change, Found, Hears, Leavers, Newest, Published, Renewed, Saved, TakenOver, Turn};

#[cfg(test)]
#[path = "serverlist_test.rs"]
mod tests;

//! A server that starts from our own ISO, at a provider that has a drive for one and no rescue system, or for an owner who trusts that system less.
//!
//! [`make`] takes the ISO of the release and writes into it what one server needs: its network, a join code, and whose orders it takes
//! (`azlin_proto::iso_start`). The person gives this file to the provider. A server that starts from it takes the same signed orders as the set-up
//! program does in a rescue system, and [`IsoWay`] carries them there. So there is one set-up, with two ways to the server.
//!
//! **Not for a provider that fetches the ISO from an address on the internet:** the file holds the join code, and whoever has the address has the file.
//! There the rescue system is the way.

use std::{
    io,
    net::{IpAddr, SocketAddr, TcpStream},
    ops::Range,
    path::Path,
    time::{Duration, Instant},
};

use azlin_mesh::{
    fault::{Fault, Odd},
    link::{self, Link},
    me::{Members, NoMe},
    record::{Kind, PIECE},
    Id, Me, Member, NetworkKind,
};
use azlin_orders::{
    send::{Command, Door, Input, Reached, Way},
    Claim, Digest, PublicKey, Shown,
};
use azlin_proto::{
    iso_start::{self, Asks, NoFile, ANSWER_MOST, FILE, LENGTH, NETWORK, PORT},
    node_json::NodeJson,
    profile::Arch,
};
use azul_crypto::sig::SigningKeys;

use super::{image, out, Ctl};

/// How long the server may take to answer the call, and until both sides have proved who they are.
const FOR_THE_CALL: Duration = Duration::from_secs(15);
/// How long one piece of a file may take.
const FOR_A_PIECE: Duration = Duration::from_secs(60);
/// How long an order may take. The longest writes the image and reads all of it back.
const FOR_THE_ANSWER: Duration = Duration::from_secs(60 * 60);

/// Whose orders the server takes: the computer that makes the ISO.
#[derive(Clone, Debug)]
pub struct Owner {
    /// For people, for example `Anna, laptop`.
    pub name: Shown,
    pub key: PublicKey,
}

/// The ISO for one server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Made {
    /// The image and the version that the person checks against the release.
    pub image: String,
    pub version: String,
    pub bytes: u64,
}

/// Writes the ISO for one server into the new file `to`, which only this account can open: it holds the join code.
///
/// # Errors
///
/// There is no image for this processor, the release has another kind of ISO, or `to` cannot be written or is there already.
pub async fn make(
    ctl: &Ctl,
    arch: Arch,
    node: &NodeJson,
    owner: &Owner,
    to: &Path,
) -> anyhow::Result<Made> {
    let image = image::for_processor(ctl, arch)
        .await
        .map_err(|why| out::err(out::REFUSED, why.to_string()))?;
    let released = std::fs::read(image::media(ctl, &image, "iso").await?)?;
    let made = for_one_server(released, image.version(), node, owner)
        .map_err(|why| out::err(out::REFUSED, why.to_string()))?;
    let mut file = new_private_file(to)
        .map_err(|error| out::err(out::USAGE, format!("{}: {error}", to.display())))?;
    let written = io::Write::write_all(&mut file, &made).and_then(|()| file.sync_all());
    if let Err(error) = written {
        // half an ISO of ours: the call above made the file
        let _ = std::fs::remove_file(to);
        return Err(error.into());
    }
    Ok(Made {
        image: image.slug().to_string(),
        version: image.version().to_string(),
        bytes: made.len() as u64,
    })
}

/// A file that was not there before and that only this account can open.
fn new_private_file(path: &Path) -> io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Why no ISO was made of the released one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoIso {
    /// It is no ISO.
    Another,
    /// It is one from before it had a place for settings.
    NoPlace,
    /// Its place is not empty: this is the ISO of another server.
    HasSettings,
    File(NoFile),
    /// The key is longer than a claim may be, which no key of today is.
    Key,
}

impl std::fmt::Display for NoIso {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NoIso::Another => f.write_str("the ISO of the release cannot be read"),
            NoIso::NoPlace => {
                f.write_str("the ISO of this release has no place for the settings of a server: take a newer release")
            }
            NoIso::HasSettings => {
                f.write_str("this ISO holds the settings of a server already")
            }
            NoIso::File(why) => why.fmt(f),
            NoIso::Key => f.write_str("the key of this computer does not fit into the ISO"),
        }
    }
}

impl std::error::Error for NoIso {}

/// The released ISO with the settings of one server. Everything else in it stays as the release signed it, so it can be compared.
fn for_one_server(
    mut iso: Vec<u8>,
    version: &str,
    node: &NodeJson,
    owner: &Owner,
) -> Result<Vec<u8>, NoIso> {
    let claim = Claim {
        program: Digest::of(&iso_start::stands_for_the_program(version)),
        name: owner.name.clone(),
        key: owner.key.clone(),
    };
    let claim = claim.to_bytes().ok_or(NoIso::Key)?;
    let start = iso_start::to_file(node, &claim).map_err(NoIso::File)?;
    let place = place_of(&iso, FILE)?;
    let place = iso.get_mut(place).ok_or(NoIso::Another)?;
    if place.len() != LENGTH {
        return Err(NoIso::NoPlace);
    }
    if place.iter().any(|byte| *byte != 0) {
        return Err(NoIso::HasSettings);
    }
    place.copy_from_slice(&start);
    Ok(iso)
}

/// An ISO is read in pieces of this length. The first list of names begins at the sixteenth.
const SECTOR: usize = 2048;
/// What the first list begins with: "a first list", and the name of the form.
const FIRST: &[u8] = b"\x01CD001\x01";
/// Where the entry of the outermost folder stands in it.
const OUTERMOST: usize = 156;
/// The bit that tells a folder from a file.
const IS_FOLDER: u8 = 2;

/// One entry in a folder of an ISO (ECMA-119, 9.1).
struct Entry<'a> {
    name: &'a [u8],
    is_folder: bool,
    lies_at: Range<usize>,
}

impl<'a> Entry<'a> {
    /// The entry that `bytes` begins with. `None` when it is none.
    fn read(bytes: &'a [u8]) -> Option<Entry<'a>> {
        let entry = bytes.get(..usize::from(*bytes.first()?))?;
        let number = |at: usize| {
            let four = entry.get(at..at + 4)?.try_into().ok()?;
            usize::try_from(u32::from_le_bytes(four)).ok()
        };
        let begins = number(2)?.checked_mul(SECTOR)?;
        let long = usize::from(*entry.get(32)?);
        Some(Entry {
            name: entry.get(33..33 + long)?,
            is_folder: entry.get(25)? & IS_FOLDER != 0,
            lies_at: begins..begins.checked_add(number(10)?)?,
        })
    }

    /// Whether it has this name. The list has it in capital letters, and behind the name of a file it has the number of its version.
    fn is(&self, name: &str) -> bool {
        let own = self
            .name
            .split(|letter| *letter == b';')
            .next()
            .unwrap_or_default();
        own.eq_ignore_ascii_case(name.as_bytes())
    }
}

/// Where the content of the file `path` lies in the ISO.
fn place_of(iso: &[u8], path: &str) -> Result<Range<usize>, NoIso> {
    let first = iso
        .get(16 * SECTOR..17 * SECTOR)
        .filter(|list| list.starts_with(FIRST))
        .ok_or(NoIso::Another)?;
    let mut at = Entry::read(&first[OUTERMOST..])
        .filter(|entry| entry.is_folder)
        .ok_or(NoIso::Another)?;
    for name in path.split('/') {
        if !at.is_folder {
            return Err(NoIso::NoPlace);
        }
        let folder = iso.get(at.lies_at).ok_or(NoIso::Another)?;
        at = find(folder, name)?.ok_or(NoIso::NoPlace)?;
    }
    if at.is_folder {
        return Err(NoIso::NoPlace);
    }
    Ok(at.lies_at)
}

/// The entry `name` of a folder. An entry does not go over the end of a sector: the rest of the sector is zeros then.
fn find<'a>(folder: &'a [u8], name: &str) -> Result<Option<Entry<'a>>, NoIso> {
    for sector in folder.chunks(SECTOR) {
        let mut rest = sector;
        while let Some(length) = rest.first().map(|length| usize::from(*length)) {
            if length == 0 {
                break;
            }
            let entry = Entry::read(rest).ok_or(NoIso::Another)?;
            if entry.is(name) {
                return Ok(Some(entry));
            }
            rest = rest.get(length..).ok_or(NoIso::Another)?;
        }
    }
    Ok(None)
}

/// The way to a server that was started from an ISO of ours: a link of `libs/mesh`, on which both sides prove who they are.
///
/// The server lets in the computer whose claim is in the ISO and nobody else. It proves with a key from the join code that it is the server with this ISO.
/// Every order on the link is signed besides, as on every other way.
#[derive(Debug)]
pub struct IsoWay {
    me: Me,
    server: Id,
    at: SocketAddr,
    arch: Arch,
}

impl IsoWay {
    /// To the server at `address`. `node` is what the ISO was made with, and `keys` are those of the claim in it.
    ///
    /// # Errors
    ///
    /// [`NoMe`]: this computer cannot make a link.
    pub fn new(
        address: IpAddr,
        node: &NodeJson,
        keys: &SigningKeys,
        arch: Arch,
    ) -> Result<IsoWay, NoMe> {
        IsoWay::at(SocketAddr::new(address, PORT), node, keys, arch)
    }

    fn at(at: SocketAddr, node: &NodeJson, keys: &SigningKeys, arch: Arch) -> Result<IsoWay, NoMe> {
        let server = Id::of(
            &iso_start::link_seed(&node.join_code)
                .mesh_keys()
                .verify_keys(),
        );
        let members = Members::new(NetworkKind::Storage, move |network, id| {
            if network == NETWORK && *id == server {
                Member::Yes
            } else {
                Member::No
            }
        });
        let own = SigningKeys::from_bytes(keys.suite(), &keys.to_bytes())
            .map_err(|_| NoMe::OtherSuite)?;
        let provider = std::sync::Arc::new(azinit::s3d::cluster::tls::hybrid_provider());
        Ok(IsoWay {
            me: Me::new(own, provider, members)?,
            server,
            at,
            arch,
        })
    }

    fn link(&self) -> Result<Link, Fault> {
        let until = Instant::now() + FOR_THE_CALL;
        let stream = TcpStream::connect_timeout(&self.at, FOR_THE_CALL)?;
        link::call(&self.me, stream, NETWORK, &self.server, until)
    }
}

impl Way for IsoWay {
    type Error = Fault;

    fn start(&self, command: Command, input: Input<'_>) -> Reached<Fault> {
        let ran = |printed: &str| Reached::Ran {
            code: 0,
            printed: printed.as_bytes().to_vec(),
        };
        let asks = match command.door() {
            // the ISO was made for this processor, and another one does not start it
            Door::Machine => {
                return ran(match self.arch {
                    Arch::X86 => "Linux x86_64",
                    Arch::Arm64 => "Linux aarch64",
                })
            }
            // the program is a part of the ISO
            Door::IsThere => return ran("there"),
            Door::Place => return ran(""),
            Door::Claim => Asks::Claim,
            Door::Order => Asks::Order,
            // there is no shell on this server and no SSH: what a shell says to a command that it does not have
            Door::LetKeyIn(_) | Door::TakeKeyOut | Door::Fixed(_) => {
                return Reached::Ran {
                    code: 127,
                    printed: Vec::new(),
                }
            }
        };
        let mut link = match self.link() {
            Ok(link) => link,
            Err(fault) => return Reached::NotStarted(fault),
        };
        match ask(&mut link, asks, &input) {
            Ok(printed) => Reached::Ran { code: 0, printed },
            Err(fault) => Reached::Broke(fault),
        }
    }
}

/// Sends the word, then the order with its file in pieces, and reads the answer to its end.
fn ask(link: &mut Link, asks: Asks, input: &Input<'_>) -> Result<Vec<u8>, Fault> {
    let in_a_moment = || Instant::now() + FOR_A_PIECE;
    link.send(Kind::Ask, asks.word().as_bytes(), in_a_moment())?;
    let mut pieces = Pieces {
        link,
        piece: zeroize::Zeroizing::new(Vec::with_capacity(PIECE)),
    };
    input.write_to(&mut pieces)?;
    link.send(Kind::End, b"", in_a_moment())?;
    let until = Instant::now() + FOR_THE_ANSWER;
    let mut answer = Vec::new();
    match link.receive(until)? {
        (Kind::Reply, _) => {}
        (Kind::Ask | Kind::Data | Kind::End, _) => return Err(Fault::Odd(Odd::NoAnswer)),
    }
    loop {
        match link.receive(until)? {
            (Kind::Data, bytes) if answer.len() + bytes.len() <= ANSWER_MOST => {
                answer.extend_from_slice(&bytes);
            }
            (Kind::Data, _) => return Err(Fault::Odd(Odd::LongAnswer)),
            (Kind::End, _) => return Ok(answer),
            (Kind::Ask | Kind::Reply, _) => return Err(Fault::Odd(Odd::NoAnswer)),
        }
    }
}

/// Gathers what is written into pieces of the length that a link sends at once. An order can hold a secret, so the buffer is wiped.
struct Pieces<'a> {
    link: &'a mut Link,
    piece: zeroize::Zeroizing<Vec<u8>>,
}

impl io::Write for Pieces<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let taken = bytes.len().min(PIECE - self.piece.len());
        self.piece.extend_from_slice(&bytes[..taken]);
        if self.piece.len() == PIECE {
            io::Write::flush(self)?;
        }
        Ok(taken)
    }

    fn flush(&mut self) -> io::Result<()> {
        if !self.piece.is_empty() {
            self.link
                .send(Kind::Data, &self.piece, Instant::now() + FOR_A_PIECE)?;
            self.piece.clear();
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "iso_tests.rs"]
mod tests;

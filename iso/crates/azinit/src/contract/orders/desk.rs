//! A desk of this server: the folder with its numbers, and its salt.
//!
//! The desk of the storage and the desk of the machine are two programs with two folders, and both work as it stands here.

use std::io;
use std::path::{Path, PathBuf};

use azlin_known::Read;
use azlin_mesh::Id;
use azlin_orders::frame::Undo;
use azlin_orders::server::{self, Answer, Content, Home, Machine, Place, Work};
use azlin_orders::{Keys, OrderSet, OsRng, Refusal, ServerId, StatePart, Zeroizing};
use azlin_proto::placement::sign::MapTrust;
use azlin_wire::ids::DeskSalt;
use azlin_wire::verbs::OrderDesk;

use super::{desk_number, signers};

/// The file with the salt, beside the numbers of the desk.
const SALT: &str = "salt";

/// Why a desk takes no orders now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NoDesk {
    /// A file that cannot be read never counts as one that is not there. Otherwise the disk would bring old orders back when it loses the numbers.
    #[error("the folder of the desk cannot be read or written")]
    Folder,
    #[error("this server gets no random numbers")]
    NoRandom,
}

/// The place in which one desk remembers which orders it had.
pub struct Desk {
    home: Home,
    server: Id,
    which: OrderDesk,
}

impl Desk {
    /// The desk for the orders `S` of the server with the key `server`. `top` is a folder in which only `user` can write.
    ///
    /// # Errors
    /// The folder cannot be made.
    pub fn open<S: OrderSet>(
        top: &Path,
        user: u32,
        server: Id,
        which: OrderDesk,
    ) -> Result<Desk, NoDesk> {
        let place = Place::below(top, user);
        for folder in ["/var", "/var/lib"] {
            let made = place.make_folder(Path::new(folder), 0o700);
            made.map_err(|_| NoDesk::Folder)?;
        }
        let home = Home::new(place, S::NAME);
        home.make().map_err(|_| NoDesk::Folder)?;
        Ok(Desk {
            home,
            server,
            which,
        })
    }

    fn salt_file(&self) -> PathBuf {
        self.home.folder().join(SALT)
    }

    fn read_salt(&self) -> Read<DeskSalt> {
        let read = self.home.place().read(&self.salt_file(), 32);
        read.and_then(|salt| match <[u8; 32]>::try_from(salt.bytes.as_slice()) {
            Ok(salt) => Read::Known(DeskSalt::from_bytes(salt)),
            Err(_) => Read::NotKnown(azlin_known::Why::Unreadable),
        })
    }

    /// The salt of this desk. The first question draws it, and it stays as long as the folder does.
    ///
    /// # Errors
    /// [`NoDesk`].
    pub fn salt(&self) -> Result<DeskSalt, NoDesk> {
        match self.read_salt() {
            Read::Known(salt) => return Ok(salt),
            Read::NotThere => {}
            Read::NotKnown(_) => return Err(NoDesk::Folder),
        }
        // two questions at the same moment get the same salt
        let _held = self.home.lock().map_err(|_| NoDesk::Folder)?;
        match self.read_salt() {
            Read::Known(salt) => Ok(salt),
            Read::NotKnown(_) => Err(NoDesk::Folder),
            Read::NotThere => {
                let ServerId(salt) = ServerId::draw(&mut OsRng).map_err(|_| NoDesk::NoRandom)?;
                let content = Content {
                    bytes: Zeroizing::new(salt.to_vec()),
                    mode: 0o600,
                };
                let written = self.home.place().put(&self.salt_file(), &content);
                written.map_err(|_| NoDesk::Folder)?;
                Ok(DeskSalt::from_bytes(salt))
            }
        }
    }

    /// Whose orders count from now on.
    fn believe(&self, keys: Keys) -> Result<(), Refusal> {
        let no_folder = |_: NoDesk| Refusal::State(StatePart::Folder);
        let salt = self.salt().map_err(no_folder)?;
        let number = desk_number(&self.server, self.which, &salt);
        self.home.give(number, keys).map(drop)
    }

    /// Reads one order from `input` and carries it out, when a map key that counts at `now` has signed it.
    pub fn order<W: Work>(
        &self,
        work: &mut W,
        machine: &dyn Machine,
        trust: &MapTrust,
        now: i64,
        input: &mut dyn io::Read,
    ) -> Answer<W> {
        let ready = match signers(trust, now) {
            Ok(keys) => self.believe(keys),
            // without a map key nobody is the operator here
            Err(_) => Err(Refusal::NotClaimed),
        };
        match ready {
            Ok(()) => server::order(work, &self.home, machine, input),
            Err(refusal) => Answer::Refused(refusal),
        }
    }

    /// Puts settings back whose time for a yes is over.
    ///
    /// # Errors
    /// The record of the desk cannot be read, or another order is being carried out.
    pub fn put_back<W: Work>(&self, work: &mut W, machine: &dyn Machine) -> Result<Undo, Refusal> {
        server::put_back(work, &self.home, machine)
    }
}

/// What stands for the file of the program when the operator asks which one is here. The program is a part of the system, so its version says it.
#[must_use]
pub fn stands_for(version: &str) -> Zeroizing<Vec<u8>> {
    Zeroizing::new(format!("azlin-node {version}").into_bytes())
}

#[cfg(test)]
#[path = "desk_test.rs"]
mod desk_test;

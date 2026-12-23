//! The signed list as a file. Two programs of one machine use it (a service, and a command that a person types), so every change goes
//! read, decide, write under one lock: without it both read number 4, both sign number 5, and one of the two changes is lost.

use std::{
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use azul_crypto::{
    sig::{SigningKeys, VerifyKeys},
    Rng,
};

use crate::list::{judge, List, Refused, Signed, Taken, MOST_BYTES};

/// Why the file could not be used.
#[derive(Debug)]
pub enum Trouble {
    /// The disk, or the rights of the file.
    Io(PathBuf, io::Error),
    /// The list that was offered, or the one in the file, is not taken.
    Refused(Refused),
    /// The program did not want the change after all.
    Stopped(String),
}

impl fmt::Display for Trouble {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Trouble::Io(path, error) => write!(out, "{}: {error}", path.display()),
            Trouble::Refused(refused) => refused.fmt(out),
            Trouble::Stopped(why) => out.write_str(why),
        }
    }
}

impl std::error::Error for Trouble {}

impl From<Refused> for Trouble {
    fn from(refused: Refused) -> Trouble {
        Trouble::Refused(refused)
    }
}

/// The file of the list of one network.
#[derive(Clone, Debug)]
pub struct Kept {
    path: PathBuf,
    network: String,
    owner: VerifyKeys,
}

impl Kept {
    /// The list of `network` in the file `path`, whose folder is there and belongs to the program. `owner` is whom this machine trusts.
    #[must_use]
    pub fn new(path: &Path, network: &str, owner: VerifyKeys) -> Kept {
        Kept { path: path.to_path_buf(), network: network.to_string(), owner }
    }

    fn io(&self, error: io::Error) -> Trouble {
        Trouble::Io(self.path.clone(), error)
    }

    /// The list in the file, checked again. `None` when there is no file. A file that cannot be read is trouble and never "no list": a server that
    /// took it for none would leave its network.
    ///
    /// # Errors
    ///
    /// The disk, or a file that holds no list of this owner and network.
    pub fn read(&self, now: u64) -> Result<Option<Signed>, Trouble> {
        let file = match File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(self.io(error)),
        };
        let mut text = String::new();
        file.take(MOST_BYTES as u64 + 1).read_to_string(&mut text).map_err(|error| self.io(error))?;
        match judge(None, &text, &self.network, &self.owner, now)? {
            Taken::New(signed) => Ok(Some(signed)),
            Taken::Same => Ok(None),
        }
    }

    /// Waits until no other program or thread changes this list. The lock is a file beside it and ends with the returned file, also when the program is killed.
    fn lock(&self) -> Result<File, Trouble> {
        let mut path = self.path.clone().into_os_string();
        path.push(".lock");
        let path = PathBuf::from(path);
        let locked = OpenOptions::new().create(true).truncate(false).write(true).open(&path).and_then(|file| file.lock().map(|()| file));
        locked.map_err(|error| Trouble::Io(path, error))
    }

    /// Writes the list whole or not at all. Only under [`Kept::lock`], so the name of the part is used by one at a time.
    fn write(&self, signed: &Signed) -> Result<(), Trouble> {
        let mut part = self.path.clone().into_os_string();
        part.push(".part");
        let part = PathBuf::from(part);
        let written = (|| {
            let mut options = OpenOptions::new();
            options.create(true).truncate(true).write(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut file = options.open(&part)?;
            file.write_all(signed.text().as_bytes())?;
            file.sync_all()?;
            fs::rename(&part, &self.path)?;
            // The new name is on the disk as well: a removal must outlive a power cut.
            #[cfg(unix)]
            if let Some(folder) = self.path.parent().filter(|folder| !folder.as_os_str().is_empty()) {
                File::open(folder)?.sync_all()?;
            }
            Ok(())
        })();
        written.map_err(|error| self.io(error))
    }

    /// Takes the list `text` that another server or the owner offers, when it is newer than the one in the file.
    ///
    /// # Errors
    ///
    /// Why it is not taken ([`judge`]), or the disk.
    pub fn offer(&self, text: &str, now: u64) -> Result<Taken, Trouble> {
        let _lock = self.lock()?;
        let held = self.read(now)?;
        let taken = judge(held.as_ref(), text, &self.network, &self.owner, now)?;
        if let Taken::New(signed) = &taken {
            self.write(signed)?;
        }
        Ok(taken)
    }

    /// Changes the list and signs it with the next serial. `change` gets the list as it is in the file at that moment, under the lock, so no
    /// other change can fall between. Whatever it does to the network, the serial and the time does not count.
    ///
    /// # Errors
    ///
    /// The words of `change` when it stops, a list that cannot be signed, or the disk.
    pub fn change(&self, keys: &SigningKeys, now: u64, rng: &mut dyn Rng, change: impl FnOnce(&mut List) -> Result<(), String>) -> Result<Signed, Trouble> {
        if keys.verify_keys() != self.owner {
            return Err(Trouble::Stopped("these are not the keys of the owner of this network".to_string()));
        }
        let _lock = self.lock()?;
        let mut list = self.read(now)?.map_or_else(|| List::new(&self.network), |signed| signed.list().clone());
        let serial = list.serial;
        change(&mut list).map_err(Trouble::Stopped)?;
        list.network.clone_from(&self.network);
        list.serial = serial.checked_add(1).ok_or_else(|| Trouble::Stopped("the numbers of the lists are used up".to_string()))?;
        list.issued = now;
        let signed = Signed::sign(list, keys, rng)?;
        self.write(&signed)?;
        Ok(signed)
    }
}

#[cfg(test)]
#[path = "kept_test.rs"]
mod tests;

//! The device's own copy of a document: a few small files, each replaced whole or not at all.

use std::{
    collections::BTreeMap,
    io::{Error, ErrorKind, Write as _},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use azul_storage::sigv4::sha256_hex;

/// Where a device keeps its own copy of a document. It holds what the person wrote and nobody else has yet, so it
/// is saved before anything is sent.
pub trait Files: Send {
    /// # Errors
    ///
    /// It cannot be read (a file that is not there is `None`). [`ErrorKind::InvalidData`]: it is damaged.
    fn load(&mut self, name: &str) -> std::io::Result<Option<Vec<u8>>>;
    /// # Errors
    ///
    /// The old one is still there.
    fn save(&mut self, name: &str, bytes: &[u8]) -> std::io::Result<()>;
    /// What was saved is there also when the computer loses its power.
    ///
    /// # Errors
    ///
    /// It may not be.
    fn sync(&mut self) -> std::io::Result<()>;
    /// The copy is damaged: it goes beside as it is, and this one is empty.
    ///
    /// # Errors
    ///
    /// It stays where it is.
    fn put_aside(&mut self) -> std::io::Result<()>;
}

/// How often a file goes to the disk itself, and not only to the system.
const TO_THE_DISK: Duration = Duration::from_secs(5);

/// A folder of the device.
///
/// It is written several times a second. A program that is killed loses nothing by that; a computer that loses its power may tear what
/// it had not written yet. So a file has two places: `NAME` went to the disk itself, `NAME.live` is a few seconds newer. Both say how
/// new they are and what their hash is, and the newest whole one counts.
#[derive(Debug)]
pub struct Folder {
    at: PathBuf,
    written: BTreeMap<String, Written>,
}

/// What this program wrote of a file.
#[derive(Clone, Copy, Debug, Default)]
struct Written {
    number: u64,
    /// The newest one went to the disk itself.
    is_on_disk: bool,
    disk_at: Option<Instant>,
}

fn live(name: &str) -> String {
    format!("{name}.live")
}

fn head(number: u64, bytes: &[u8]) -> String {
    format!("{number:020} {}\n", sha256_hex(bytes))
}

type Numbered = Option<(u64, Vec<u8>)>;

fn newer_of(a: Numbered, b: Numbered) -> Numbered {
    match (a, b) {
        (Some(a), Some(b)) => Some(if b.0 > a.0 { b } else { a }),
        (a, b) => a.or(b),
    }
}

impl Folder {
    /// # Errors
    ///
    /// The folder cannot be made.
    pub fn new(at: &Path) -> std::io::Result<Folder> {
        azul_storage::durable::create_private_dirs(at)?;
        Ok(Folder { at: at.to_path_buf(), written: BTreeMap::new() })
    }

    fn read(&self, file: &str) -> std::io::Result<Numbered> {
        let all = match std::fs::read(self.at.join(file)) {
            Ok(all) => all,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let whole = all.iter().position(|b| *b == b'\n').and_then(|end| {
            let (first, bytes) = all.split_at_checked(end + 1)?;
            let number = std::str::from_utf8(first).ok()?.split(' ').next()?.parse().ok()?;
            (head(number, bytes).as_bytes() == first).then(|| (number, bytes.to_vec()))
        });
        whole.map(Some).ok_or_else(|| Error::new(ErrorKind::InvalidData, format!("{file} is damaged")))
    }

    fn newest(&self, name: &str) -> std::io::Result<Numbered> {
        match (self.read(name), self.read(&live(name))) {
            (Ok(disk), Ok(newer)) => Ok(newer_of(disk, newer)),
            // (The older one is whole: the power went while the newer one was written.)
            (Ok(Some(one)), Err(e)) | (Err(e), Ok(Some(one))) if e.kind() == ErrorKind::InvalidData => Ok(Some(one)),
            (Err(e), _) | (_, Err(e)) => Err(e),
        }
    }

    fn write(&self, file: &str, number: u64, bytes: &[u8], to_disk: bool) -> std::io::Result<()> {
        let new = self.at.join(format!("{file}.new"));
        let mut out = std::fs::File::create(&new)?;
        out.write_all(head(number, bytes).as_bytes())?;
        out.write_all(bytes)?;
        if to_disk {
            out.sync_all()?;
        }
        drop(out);
        std::fs::rename(&new, self.at.join(file))
    }

    /// The number of the newest one, for the next.
    fn number(&mut self, name: &str) -> std::io::Result<u64> {
        if let Some(written) = self.written.get(name) {
            return Ok(written.number);
        }
        match self.newest(name) {
            Ok(newest) => Ok(newest.map_or(0, |n| n.0)),
            Err(e) if e.kind() == ErrorKind::InvalidData => Ok(0),
            Err(e) => Err(e),
        }
    }
}

impl Files for Folder {
    fn load(&mut self, name: &str) -> std::io::Result<Option<Vec<u8>>> {
        Ok(self.newest(name)?.map(|(_, bytes)| bytes))
    }

    fn save(&mut self, name: &str, bytes: &[u8]) -> std::io::Result<()> {
        let number = self.number(name)? + 1;
        let before = self.written.get(name).copied().unwrap_or_default();
        let to_disk = before.disk_at.is_none_or(|at| at.elapsed() >= TO_THE_DISK);
        self.write(&if to_disk { name.to_string() } else { live(name) }, number, bytes, to_disk)?;
        let disk_at = if to_disk { Some(Instant::now()) } else { before.disk_at };
        self.written.insert(name.to_string(), Written { number, is_on_disk: to_disk, disk_at });
        Ok(())
    }

    fn sync(&mut self) -> std::io::Result<()> {
        let late: Vec<String> = self.written.iter().filter(|(_, w)| !w.is_on_disk).map(|(name, _)| name.clone()).collect();
        for name in late {
            let Some((number, bytes)) = self.newest(&name)? else { continue };
            self.write(&name, number, &bytes, true)?;
            self.written.insert(name, Written { number, is_on_disk: true, disk_at: Some(Instant::now()) });
        }
        Ok(())
    }

    fn put_aside(&mut self) -> std::io::Result<()> {
        let name = self.at.file_name().unwrap_or_default().to_string_lossy();
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        std::fs::rename(&self.at, self.at.with_file_name(format!("{name}-damaged-{now}")))?;
        self.written.clear();
        azul_storage::durable::create_private_dirs(&self.at)
    }
}

#[cfg(test)]
#[path = "files_test.rs"]
mod files_test;

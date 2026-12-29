//! Decoy key files, for example `~/.ssh/id_ed25519_old`. Our programs never open them, so an open means that somebody searches for keys. The kernel reports the
//! open at once ([`crate::notice::Notice::listen_to_opening`]), without saying which process it was. Backups and full-text searches trigger it too.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use azul_crypto::{rng::OsRng, Rng};
use serde::{Deserialize, Serialize};

use crate::{
    desk::{read_json, write_json},
    files::{stamp, Stamp},
};

/// The list of them, in the folder of the watch.
static LIST: &str = "canaries.json";
/// The most folders that get one.
const MOST: usize = 32;

/// A decoy file as it was created. It is deleted again only while it is unchanged.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Made {
    path: PathBuf,
    stamp: Stamp,
}

/// The files of one server.
#[derive(Clone, Debug, Default)]
pub struct Canaries {
    own: PathBuf,
    made: Vec<Made>,
    files: Vec<PathBuf>,
    missing: Vec<PathBuf>,
}

/// The name beside the names that are usual in this folder.
fn name_in(folder: &Path) -> &'static str {
    if folder.file_name().is_some_and(|name| name == ".ssh") {
        "id_ed25519_old"
    } else {
        "signing-key-old.pem"
    }
}

/// Random bytes in the format of a private key.
fn text() -> Option<String> {
    let mut bytes = [0u8; 192];
    OsRng.fill(&mut bytes).ok()?;
    let digits = crate::hex(&bytes);
    let lines: Vec<&str> = (0..digits.len()).step_by(64).map(|at| &digits[at..at + 64]).collect();
    Some(format!("-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n", lines.join("\n")))
}

/// Creates the file. An existing file is kept, and the call fails.
fn make(path: &Path) -> std::io::Result<Made> {
    let text = text().ok_or(std::io::ErrorKind::Other)?;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(text.as_bytes())?;
    let stamp = stamp(path).ok_or(std::io::ErrorKind::NotFound)?;
    Ok(Made { path: path.to_path_buf(), stamp })
}

impl Canaries {
    /// Puts one into each folder that is there. One that an earlier watch left is used again.
    #[must_use]
    pub fn set(own: &Path, folders: &[PathBuf]) -> Canaries {
        let earlier: Vec<Made> = read_json(&own.join(LIST)).unwrap_or_default();
        let mut out = Canaries { own: own.to_path_buf(), ..Canaries::default() };
        for folder in folders.iter().filter(|folder| folder.is_dir()).take(MOST) {
            let path = folder.join(name_in(folder));
            if out.files.contains(&path) {
                continue;
            }
            let held = earlier.iter().find(|made| made.path == path && stamp(&path) == Some(made.stamp)).cloned();
            match held.map_or_else(|| make(&path), Ok) {
                Ok(made) => {
                    out.files.push(path);
                    out.made.push(made);
                }
                // drop: the reason is a full disk, a folder of another account or a file of that name; the folder is named by `missing`
                Err(_) => out.missing.push(folder.clone()),
            }
        }
        // drop: without the list the next watch finds a file that is not its own, and says so
        let _ = write_json(&own.join(LIST), &out.made);
        out
    }

    #[must_use]
    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }

    /// The folders without one that works.
    #[must_use]
    pub fn missing(&self) -> &[PathBuf] {
        &self.missing
    }

    /// The kernel does not tell of this one.
    pub fn not_heard(&mut self, file: &Path) {
        self.missing.extend(file.parent().map(Path::to_path_buf));
    }

    /// Takes them away again, each only when it is still the file that was made.
    pub fn take_away(&mut self) {
        for made in self.made.drain(..) {
            if stamp(&made.path) == Some(made.stamp) {
                // drop: a decoy that could not be deleted is harmless, and the next watch reports it
                let _ = fs::remove_file(&made.path);
            }
        }
        self.files.clear();
        // drop: every file on the list was created here, so a stale list is harmless
        let _ = fs::remove_file(self.own.join(LIST));
    }
}

#[cfg(test)]
#[path = "canary_test.rs"]
mod tests;

//! The folder where the proxy keeps what it knows, `/var/lib/azproxy` on a server. Everything in it belongs
//! to the user `azproxy`; nothing in it is read from a request. The layout:
//!
//! ```text
//! bridge.key            the proxy's key (mode 0600), made by `azproxy keygen`
//! place.txt             which object of which drive to follow (`connect` writes it)
//! drive.json            how to sign in to the drive (mode 0600; `connect` writes it)
//! state/status.txt      what the last look found
//! state/seen.txt        the object as the last look saw it (size, tag, date), so a refused file is not fetched again
//! state/publisher.txt   the public key that signed the first version taken (every later one must match)
//! state/current         the folder of the live version
//! state/certificate.txt what the last look at the certificate found
//! tls/bundle.pem        the certificate chain and the private key in one PEM file (mode 0600; `azproxy cert` writes it)
//! incoming/             the file being downloaded
//! versions/<n>-<root>/  a decoded version: site.idx and f/<number> for every file
//! ```

use std::{
    fs,
    path::{Path, PathBuf},
};

use azdrive_cli::tools::{exit::Failure, perm};
use azlin_sdt::{keys::MAX_KEY_FILE_BYTES, text::hex, BridgeKey};

use crate::{place::Place, strict::Lines};

/// The first line of `state/current`.
pub const CURRENT_HEADER: &str = "azproxy-current 1";
/// The largest text file of the store that is read (the keys are capped by their own constant).
pub const MAX_TEXT_BYTES: u64 = 64 * 1024;

/// The state folder of one proxy.
#[derive(Clone, Debug)]
pub struct Store {
    root: PathBuf,
}

/// The name of the folder of a decoded version. It sorts by version, so the oldest sorts first.
#[must_use]
pub fn version_name(version: u64, root: &[u8; 32]) -> String {
    format!("{version:020}-{}", hex(root))
}

/// Whether `name` is a folder of a decoded version.
#[must_use]
pub fn is_version_name(name: &str) -> bool {
    let Some((number, root)) = name.split_once('-') else { return false };
    number.len() == 20 && number.bytes().all(|b| b.is_ascii_digit()) && root.len() == 64 && root.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

impl Store {
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Store {
        Store { root: root.into() }
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    #[must_use]
    pub fn bridge_key_file(&self) -> PathBuf {
        self.root.join("bridge.key")
    }

    #[must_use]
    pub fn place_file(&self) -> PathBuf {
        self.root.join("place.txt")
    }

    #[must_use]
    pub fn drive_file(&self) -> PathBuf {
        self.root.join("drive.json")
    }

    #[must_use]
    pub fn state_dir(&self) -> PathBuf {
        self.root.join("state")
    }

    #[must_use]
    pub fn status_file(&self) -> PathBuf {
        self.state_dir().join("status.txt")
    }

    /// What the last look at the certificate found.
    #[must_use]
    pub fn certificate_file(&self) -> PathBuf {
        self.state_dir().join("certificate.txt")
    }

    /// The folder of the certificate and its key.
    #[must_use]
    pub fn tls_dir(&self) -> PathBuf {
        self.root.join("tls")
    }

    /// The certificate chain and the private key in one PEM file (mode 0600).
    #[must_use]
    pub fn bundle_file(&self) -> PathBuf {
        self.tls_dir().join("bundle.pem")
    }

    #[must_use]
    pub fn seen_file(&self) -> PathBuf {
        self.state_dir().join("seen.txt")
    }

    #[must_use]
    pub fn publisher_file(&self) -> PathBuf {
        self.state_dir().join("publisher.txt")
    }

    #[must_use]
    pub fn current_file(&self) -> PathBuf {
        self.state_dir().join("current")
    }

    #[must_use]
    pub fn incoming_dir(&self) -> PathBuf {
        self.root.join("incoming")
    }

    #[must_use]
    pub fn versions_dir(&self) -> PathBuf {
        self.root.join("versions")
    }

    /// Makes the folders (mode 0700 where they are new).
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn ensure(&self) -> Result<(), Failure> {
        for dir in [self.root.clone(), self.state_dir(), self.incoming_dir(), self.versions_dir()] {
            perm::make_private_dir(&dir)?;
        }
        Ok(())
    }

    /// Reads a small text file of the store.
    ///
    /// # Errors
    ///
    /// A failure (2 for a file that is not there, 74 for a read error, 78 for a file that is not text).
    pub fn read_text(path: &Path) -> Result<String, Failure> {
        let bytes = perm::read_capped(path, MAX_TEXT_BYTES)?;
        String::from_utf8(bytes).map_err(|_| Failure::config("file-line", format!("{} is not text", path.display())))
    }

    /// The proxy's key.
    ///
    /// # Errors
    ///
    /// A failure when the file is not there (2), is readable by others (78), or is no key file (78).
    pub fn bridge_key(&self) -> Result<BridgeKey, Failure> {
        let path = self.bridge_key_file();
        let bytes = perm::read_capped(&path, MAX_KEY_FILE_BYTES as u64)?;
        perm::check_private(&path, "it holds the key of the proxy")?;
        let text = String::from_utf8(bytes).map_err(|_| Failure::config("file-line", format!("{} is not text", path.display())))?;
        BridgeKey::from_text(&text).map_err(|error| Failure::config("bridge-key", format!("{}: {}", path.display(), error.detail)))
    }

    /// The place this proxy follows.
    ///
    /// # Errors
    ///
    /// A failure when `place.txt` is not there (2: nothing is connected yet) or is not a place file (78).
    pub fn place(&self) -> Result<Place, Failure> {
        let path = self.place_file();
        if !path.is_file() {
            return Err(Failure::new(2, "not-connected", format!("{} is not there: nothing is connected to this proxy. Run: azproxy follow LINK (or, for a test, azproxy connect PLACE-FILE)", path.display())));
        }
        Place::parse(&Store::read_text(&path)?)
    }

    /// The folder of the live version, `None` while there is none.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a `current` file that is damaged.
    pub fn current(&self) -> Result<Option<PathBuf>, Failure> {
        let path = self.current_file();
        if !path.is_file() {
            return Ok(None);
        }
        let text = Store::read_text(&path)?;
        let mut lines = Lines::new("the current file", &text, CURRENT_HEADER)?;
        let name = lines.line("dir")?;
        lines.end()?;
        if !is_version_name(name) {
            return Err(Failure::config("file-line", format!("{} names {name:?}, which is no version folder", path.display())));
        }
        let dir = self.versions_dir().join(name);
        Ok(dir.is_dir().then_some(dir))
    }

    /// Makes the version in the folder `name` the live one. The file is written beside and renamed, so a
    /// reader sees the old name or the new one.
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn set_current(&self, name: &str) -> Result<(), Failure> {
        perm::write_file(&self.current_file(), format!("{CURRENT_HEADER}\ndir {name}\n").as_bytes(), 0o600, true)
    }

    /// The decoded versions, oldest first.
    #[must_use]
    pub fn versions(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.versions_dir()).into_iter().flatten().flatten().filter_map(|entry| entry.file_name().into_string().ok()).filter(|name| is_version_name(name)).collect();
        names.sort();
        names
    }

    /// Removes the versions past the newest `keep`, never the live one, and every half-decoded folder
    /// (what a run that stopped left). Only folders of this store's `versions` are touched.
    pub fn prune(&self, keep: usize, live: &str) {
        let names = self.versions();
        let surplus = names.len().saturating_sub(keep.max(1));
        for name in names.iter().take(surplus).filter(|name| name.as_str() != live) {
            let _ = fs::remove_dir_all(self.versions_dir().join(name));
        }
        for entry in fs::read_dir(self.versions_dir()).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().ends_with(".partial") {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
}

#[cfg(test)]
#[path = "store_test.rs"]
mod tests;

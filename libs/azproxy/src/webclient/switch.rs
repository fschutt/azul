//! The owner's word to the browsers that keep a site: go on, load the pages again, or take everything away. It comes as a signed record of the
//! kind `client` and lies in the state folder of the site as one word (`client.txt`).

use std::{fs, path::PathBuf};

use azdrive_cli::tools::{exit::Failure, perm};

use crate::store::Store;

/// What the browsers are told.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Switch {
    #[default]
    On,
    /// A tab that shows another version than the current one loads its page again, once.
    Reload,
    /// The worker removes itself and everything it kept, and the site is what the server answers.
    Off,
}

impl Switch {
    /// Every word, in the order of the help.
    pub const ALL: [Switch; 3] = [Switch::On, Switch::Reload, Switch::Off];

    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Switch::On => "on",
            Switch::Reload => "reload",
            Switch::Off => "off",
        }
    }

    #[must_use]
    pub fn of_word(word: &str) -> Option<Switch> {
        Switch::ALL.into_iter().find(|switch| switch.word() == word)
    }
}

/// The file in the state folder of the site.
#[must_use]
pub fn file_of(store: &Store) -> PathBuf {
    store.state_dir().join("client.txt")
}

/// The switch of a site. A file that is not there is `on`; one that cannot be read is `off`, because then nobody knows what the owner said and the
/// server alone is always right.
#[must_use]
pub fn load(store: &Store) -> Switch {
    let path = file_of(store);
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Switch::On,
        _ => perm::read_capped(&path, 64).ok().and_then(|bytes| String::from_utf8(bytes).ok()).and_then(|text| Switch::of_word(text.trim())).unwrap_or(Switch::Off),
    }
}

/// Writes the switch of a site.
///
/// # Errors
///
/// (74) for the disk.
pub fn save(store: &Store, switch: Switch) -> Result<(), Failure> {
    let folder = store.state_dir();
    fs::create_dir_all(&folder).map_err(|error| Failure::io(&folder.display().to_string(), &error))?;
    perm::write_file(&file_of(store), format!("{}\n", switch.word()).as_bytes(), 0o640, true).map(|_| ())
}

#[cfg(test)]
#[path = "switch_test.rs"]
mod tests;

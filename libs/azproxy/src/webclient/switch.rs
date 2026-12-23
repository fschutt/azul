//! The owner's word to the browsers that keep a site: go on, load the pages again, or take everything away; and that they all start clean. It comes as a
//! signed record of the kind `client` and lies in the state folder of the site as one line (`client.txt`): the word, and the number of the last clean
//! start when there was one.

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

/// What the owner can say in a record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Set(Switch),
    /// Every browser throws away what it kept and loads the site again. The switch stays as it is.
    Clean,
}

impl Order {
    /// Every word, in the order of the help.
    pub const ALL: [Order; 4] = [Order::Set(Switch::On), Order::Set(Switch::Reload), Order::Set(Switch::Off), Order::Clean];

    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Order::Set(switch) => switch.word(),
            Order::Clean => "clean",
        }
    }

    #[must_use]
    pub fn of_word(word: &str) -> Option<Order> {
        Order::ALL.into_iter().find(|order| order.word() == word)
    }
}

/// What the browsers of a site are told.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Told {
    pub switch: Switch,
    /// The number of the last clean start, 0 when there was none. A browser deletes what it kept under another number.
    pub clean: u64,
}

impl Told {
    /// What is told after `order`. The number of a clean start is the time when its record was `issued`, so all servers that get it have the same one, and
    /// a visitor who goes from one to the other does not start clean each time.
    #[must_use]
    pub fn after(self, order: Order, issued: u64) -> Told {
        match order {
            Order::Set(switch) => Told { switch, ..self },
            Order::Clean => Told { clean: issued.max(self.clean.saturating_add(1)), ..self },
        }
    }
}

/// The file in the state folder of the site.
#[must_use]
pub fn file_of(store: &Store) -> PathBuf {
    store.state_dir().join("client.txt")
}

/// What is written down for a site; `None` for a file that cannot be read.
fn read(store: &Store) -> Option<Told> {
    let path = file_of(store);
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(Told::default()),
        _ => {
            let text = perm::read_capped(&path, 64).ok().and_then(|bytes| String::from_utf8(bytes).ok())?;
            let (word, clean) = text.trim().split_once(' ').unwrap_or((text.trim(), "0"));
            Some(Told { switch: Switch::of_word(word)?, clean: clean.parse().ok()? })
        }
    }
}

/// What the browsers of a site are told. A file that is not there is `on`; one that cannot be read is `off`, because then nobody knows what the owner said
/// and the server alone is always right.
#[must_use]
pub fn load(store: &Store) -> Told {
    read(store).unwrap_or(Told { switch: Switch::Off, clean: 0 })
}

/// Writes down what the browsers of a site are told after `order`, and gives it. When nobody knows what they were told before, they start clean as well.
///
/// # Errors
///
/// (74) for the disk.
pub fn take(store: &Store, order: Order, issued: u64) -> Result<Told, Failure> {
    let have = read(store).unwrap_or_else(|| Told::default().after(Order::Clean, issued));
    let told = have.after(order, issued);
    let folder = store.state_dir();
    fs::create_dir_all(&folder).map_err(|error| Failure::io(&folder.display().to_string(), &error))?;
    let text = if told.clean == 0 { format!("{}\n", told.switch.word()) } else { format!("{} {}\n", told.switch.word(), told.clean) };
    perm::write_file(&file_of(store), text.as_bytes(), 0o640, true)?;
    Ok(told)
}

#[cfg(test)]
#[path = "switch_test.rs"]
mod tests;

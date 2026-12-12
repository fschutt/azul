//! What the proxy knows about itself, as small text files in `state/`: the result of the last look at the
//! place (`status.txt`), the object as it was seen (`seen.txt`) and the key that signed the first version
//! (`publisher.txt`). `azproxy status` prints the first; the other two make a refused or an unchanged file
//! cost one `HEAD` and not one download.

use azdrive_cli::tools::{exit::Failure, perm};
use azlin_sdt::text::{hex, unhex};

use crate::{store::Store, strict::Lines};

pub const STATUS_HEADER: &str = "azproxy-status 1";
pub const SEEN_HEADER: &str = "azproxy-seen 1";
pub const PUBLISHER_HEADER: &str = "azproxy-publisher 1";

/// What the proxy is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// A verified version is live.
    Serving,
    /// No version yet: the place has no file, or none that is verified.
    Waiting,
    /// The newest file was refused (the note says why); the live version, if there is one, still answers.
    Refused,
    /// The place could not be reached; the live version, if there is one, still answers.
    Down,
}

impl State {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            State::Serving => "serving",
            State::Waiting => "waiting",
            State::Refused => "refused",
            State::Down => "down",
        }
    }

    fn from_word(word: &str) -> Option<State> {
        [State::Serving, State::Waiting, State::Refused, State::Down].into_iter().find(|state| state.word() == word)
    }
}

/// The result of the last look.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    /// When, in seconds since 1970.
    pub checked: u64,
    pub state: State,
    /// The version that is live, 0 for none.
    pub version: u64,
    /// The root of the live version.
    pub root: Option<[u8; 32]>,
    /// One sentence: what the look found.
    pub note: String,
}

impl Status {
    #[must_use]
    pub fn to_text(&self) -> String {
        let root = self.root.map_or_else(|| "-".to_string(), |root| hex(&root));
        let note: String = self.note.chars().map(|c| if c.is_control() { ' ' } else { c }).take(500).collect();
        format!("{STATUS_HEADER}\nchecked {}\nstate {}\nversion {}\nroot {root}\nnote {}\n", self.checked, self.state.word(), self.version, if note.is_empty() { "-" } else { &note })
    }

    /// # Errors
    ///
    /// A config failure (78) for a file that is not a status file.
    pub fn parse(text: &str) -> Result<Status, Failure> {
        let mut lines = Lines::new("the status file", text, STATUS_HEADER)?;
        let bad = || Failure::config("file-line", "the status file has a value that is not what its line holds");
        let checked = lines.line("checked")?.parse().map_err(|_| bad())?;
        let state = State::from_word(lines.line("state")?).ok_or_else(bad)?;
        let version = lines.line("version")?.parse().map_err(|_| bad())?;
        let root = match lines.line("root")? {
            "-" => None,
            text => Some(unhex::<32>(text).ok_or_else(bad)?),
        };
        let note = lines.line("note")?.to_string();
        lines.end()?;
        Ok(Status { checked, state, version, root, note })
    }

    /// Writes the file (mode 0600, replacing the old one).
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn save(&self, store: &Store) -> Result<(), Failure> {
        perm::write_file(&store.status_file(), self.to_text().as_bytes(), 0o600, true)
    }

    /// Reads the file; `None` when no look has been made yet.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a damaged file.
    pub fn load(store: &Store) -> Result<Option<Status>, Failure> {
        let path = store.status_file();
        if !path.is_file() {
            return Ok(None);
        }
        Status::parse(&Store::read_text(&path)?).map(Some)
    }
}

/// An object as a look saw it. Two looks that see the same thing are one look.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub size: u64,
    pub etag: Option<String>,
    pub modified: Option<u64>,
}

impl Seen {
    #[must_use]
    pub fn to_text(&self) -> String {
        let etag: String = self.etag.as_deref().unwrap_or("-").chars().filter(|c| !c.is_control()).collect();
        format!("{SEEN_HEADER}\nsize {}\netag {}\nmodified {}\n", self.size, if etag.is_empty() { "-" } else { &etag }, self.modified.map_or_else(|| "-".to_string(), |m| m.to_string()))
    }

    /// # Errors
    ///
    /// A config failure (78) for a file that is not a seen file.
    pub fn parse(text: &str) -> Result<Seen, Failure> {
        let mut lines = Lines::new("the seen file", text, SEEN_HEADER)?;
        let bad = || Failure::config("file-line", "the seen file has a value that is not what its line holds");
        let size = lines.line("size")?.parse().map_err(|_| bad())?;
        let etag = match lines.line("etag")? {
            "-" => None,
            text => Some(text.to_string()),
        };
        let modified = match lines.line("modified")? {
            "-" => None,
            text => Some(text.parse().map_err(|_| bad())?),
        };
        lines.end()?;
        Ok(Seen { size, etag, modified })
    }

    /// The last object seen; `None` when there is none or the file is damaged (a look is made again).
    #[must_use]
    pub fn load(store: &Store) -> Option<Seen> {
        Seen::parse(&Store::read_text(&store.seen_file()).ok()?).ok()
    }

    /// # Errors
    ///
    /// An IO failure (74).
    pub fn save(&self, store: &Store) -> Result<(), Failure> {
        perm::write_file(&store.seen_file(), self.to_text().as_bytes(), 0o600, true)
    }
}

/// The key that signed the first version this proxy took, and so must sign every later one.
///
/// # Errors
///
/// A config failure (78) for a damaged file.
pub fn load_publisher(store: &Store) -> Result<Option<[u8; 32]>, Failure> {
    let path = store.publisher_file();
    if !path.is_file() {
        return Ok(None);
    }
    let text = Store::read_text(&path)?;
    let mut lines = Lines::new("the publisher file", &text, PUBLISHER_HEADER)?;
    let key = unhex::<32>(lines.line("key")?).ok_or_else(|| Failure::config("file-line", "the publisher file holds no key"))?;
    lines.end()?;
    Ok(Some(key))
}

/// Pins the key.
///
/// # Errors
///
/// An IO failure (74).
pub fn save_publisher(store: &Store, key: &[u8; 32]) -> Result<(), Failure> {
    perm::write_file(&store.publisher_file(), format!("{PUBLISHER_HEADER}\nkey {}\n", hex(key)).as_bytes(), 0o600, true)
}

#[cfg(test)]
#[path = "status_test.rs"]
mod tests;

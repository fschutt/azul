//! What the proxy knows about itself, as small text files in `state/`: the result of the last look at the
//! place (`status.txt`), the object as it was seen (`seen.txt`) and the key that signed the first version
//! (`publisher.txt`). `azproxy status` prints the first; the other two make a refused or an unchanged file
//! cost one `HEAD` and not one download.

use std::{
    fs,
    io::{self, Write as _},
    path::Path,
};

use azdrive_cli::tools::{exit::Failure, perm};
use azlin_sdt::text::{hex, unhex};

use crate::{store::Store, strict::Lines};

pub const STATUS_HEADER: &str = "azproxy-status 1";
pub const SEEN_HEADER: &str = "azproxy-seen 1";
pub const PUBLISHER_HEADER: &str = "azproxy-publisher 1";
pub const CONNECTIONS_HEADER: &str = "azproxy-connections 1";
pub const MEMORY_HEADER: &str = "azproxy-memory 1";
/// The most addresses that the file of the connections names.
pub const MOST_ADDRESSES: usize = 10;
/// The most sites that `memory.txt` lists.
pub const MOST_MEMORY_SITES: usize = 256;
/// The seconds that the count of the connections counts as now (the proxy writes it every five seconds).
pub const CONNECTIONS_FRESH_SECONDS: u64 = 30;
/// The seconds that `memory.txt` counts as now (the proxy writes it every five seconds).
pub const MEMORY_FRESH_SECONDS: u64 = 30;

/// Writes a file of a site (mode 0600, replacing the old one), and makes at most the folder it lies in: never the one of the site, which may
/// have been taken away a moment ago.
fn write_there(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let folder = file.parent().ok_or(io::ErrorKind::NotFound)?;
    if !folder.is_dir() {
        let mut maker = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut maker, 0o700);
        match maker.create(folder) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
            _ => {}
        }
    }
    let temp = file.with_extension(format!("tmp-{}", std::process::id()));
    // drop: one of a crash may lie there; when it cannot go, create_new below fails and that is returned
    let _ = fs::remove_file(&temp);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options.open(&temp).and_then(|mut out| out.write_all(bytes).and_then(|()| out.sync_all())).and_then(|()| fs::rename(&temp, file));
    if written.is_err() {
        // drop: the error of the writing is the one the caller gets
        let _ = fs::remove_file(&temp);
    }
    written
}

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
    /// The live version names an end in its signed text and that end has passed; the place has given no newer file. The live version
    /// still answers, and the note says how long ago it ended.
    Expired,
}

impl State {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            State::Serving => "serving",
            State::Waiting => "waiting",
            State::Refused => "refused",
            State::Down => "down",
            State::Expired => "expired",
        }
    }

    fn from_word(word: &str) -> Option<State> {
        [State::Serving, State::Waiting, State::Refused, State::Down, State::Expired].into_iter().find(|state| state.word() == word)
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
        let note = match lines.line("note")? {
            "-" => String::new(),
            note => note.to_string(),
        };
        lines.end()?;
        Ok(Status { checked, state, version, root, note })
    }

    /// Writes the file (mode 0600, replacing the old one).
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn save(&self, store: &Store) -> Result<(), Failure> {
        // A site that was removed while its loop ran does not come back as an empty folder: no folder is made for the status, also when the
        // site goes between this question and the write.
        let file = store.status_file();
        if store.site_name().is_some() {
            return match write_there(&file, self.to_text().as_bytes()) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                other => other.map_err(|error| Failure::io(&file.display().to_string(), &error)),
            };
        }
        perm::write_file(&file, self.to_text().as_bytes(), 0o600, true)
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

/// The connections that the listeners had open when the proxy last counted them: how many, and the addresses that hold the most
/// (an IPv6 address is one of its /64 block, written `ADDRESS/64`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connections {
    /// When, in seconds since 1970.
    pub checked: u64,
    pub open: usize,
    /// At most [`MOST_ADDRESSES`], the one with the most connections first.
    pub addresses: Vec<(String, usize)>,
}

impl Connections {
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = format!("{CONNECTIONS_HEADER}\nchecked {}\nopen {}\n", self.checked, self.open);
        for (address, held) in self.addresses.iter().take(MOST_ADDRESSES) {
            text.push_str(&format!("address {address} {held}\n"));
        }
        text
    }

    /// # Errors
    ///
    /// A config failure (78) for a file that is not a file of the connections.
    pub fn parse(text: &str) -> Result<Connections, Failure> {
        let mut lines = Lines::new("the file of the connections", text, CONNECTIONS_HEADER)?;
        let bad = || Failure::config("file-line", "the file of the connections has a value that is not what its line holds");
        let checked = lines.line("checked")?.parse().map_err(|_| bad())?;
        let open = lines.line("open")?.parse().map_err(|_| bad())?;
        let mut addresses = Vec::new();
        while let Some(value) = lines.optional("address")? {
            let (address, held) = value.rsplit_once(' ').ok_or_else(bad)?;
            if addresses.len() >= MOST_ADDRESSES {
                return Err(bad());
            }
            addresses.push((address.to_string(), held.parse().map_err(|_| bad())?));
        }
        lines.end()?;
        Ok(Connections { checked, open, addresses })
    }

    /// Writes the file (mode 0600, replacing the old one).
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn save(&self, store: &Store) -> Result<(), Failure> {
        perm::make_private_dir(store.proxy_root())?;
        perm::write_file(&store.connections_file(), self.to_text().as_bytes(), 0o600, true)
    }

    /// The count as the proxy last wrote it, when it is from the last [`CONNECTIONS_FRESH_SECONDS`] seconds before `now`; `None`
    /// for no file, a file that is older (the proxy is not running), or one that is damaged.
    #[must_use]
    pub fn load_fresh(store: &Store, now: u64) -> Option<Connections> {
        let count = Connections::parse(&Store::read_text(&store.connections_file()).ok()?).ok()?;
        (count.checked <= now.saturating_add(CONNECTIONS_FRESH_SECONDS) && now.saturating_sub(count.checked) <= CONNECTIONS_FRESH_SECONDS).then_some(count)
    }
}

/// Live memory accounting for one site in `memory.txt`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteMemory {
    pub host: String,
    pub pinned: bool,
    pub index_bytes: u64,
    pub body_bytes: u64,
    pub app_cache_bytes: u64,
}

/// Live proxy-wide memory accounting written to `<proxy_root>/memory.txt` every five seconds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemoryStatus {
    /// When, in seconds since 1970.
    pub checked: u64,
    pub total_bytes: u64,
    pub surge_headroom_bytes: u64,
    pub pin_budget_bytes: u64,
    pub pinned_used_bytes: u64,
    pub app_cache_used_bytes: u64,
    pub unpinned_used_bytes: u64,
    pub evictions: u64,
    pub sites: Vec<SiteMemory>,
}

impl MemoryStatus {
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = format!(
            "{MEMORY_HEADER}\nchecked {}\ntotal {}\nsurge_headroom {}\npin_budget {}\npinned_used {}\napp_cache_used {}\nunpinned_used {}\nevictions {}\n",
            self.checked,
            self.total_bytes,
            self.surge_headroom_bytes,
            self.pin_budget_bytes,
            self.pinned_used_bytes,
            self.app_cache_used_bytes,
            self.unpinned_used_bytes,
            self.evictions,
        );
        for site in self.sites.iter().take(MOST_MEMORY_SITES) {
            text.push_str(&format!(
                "site {} {} {} {} {}\n",
                site.host,
                u8::from(site.pinned),
                site.index_bytes,
                site.body_bytes,
                site.app_cache_bytes,
            ));
        }
        text
    }

    /// # Errors
    ///
    /// A config failure (78) for a file that is not an `azproxy-memory 1` file.
    pub fn parse(text: &str) -> Result<MemoryStatus, Failure> {
        let mut lines = Lines::new("the memory file", text, MEMORY_HEADER)?;
        let bad = || Failure::config("file-line", "the memory file has a value that is not what its line holds");
        let num = |lines: &mut Lines<'_>, name: &str| lines.line(name)?.parse::<u64>().map_err(|_| bad());
        let checked = num(&mut lines, "checked")?;
        let total_bytes = num(&mut lines, "total")?;
        let surge_headroom_bytes = num(&mut lines, "surge_headroom")?;
        let pin_budget_bytes = num(&mut lines, "pin_budget")?;
        let pinned_used_bytes = num(&mut lines, "pinned_used")?;
        let app_cache_used_bytes = num(&mut lines, "app_cache_used")?;
        let unpinned_used_bytes = num(&mut lines, "unpinned_used")?;
        let evictions = num(&mut lines, "evictions")?;
        let mut sites = Vec::new();
        while let Some(value) = lines.optional("site")? {
            if sites.len() >= MOST_MEMORY_SITES {
                return Err(bad());
            }
            let parts: Vec<&str> = value.split_whitespace().collect();
            let [host, pinned, index_bytes, body_bytes, app_cache_bytes] = parts.as_slice() else {
                return Err(bad());
            };
            if !crate::store::valid_site_name(host) {
                return Err(bad());
            }
            let pinned = match *pinned {
                "0" => false,
                "1" => true,
                _ => return Err(bad()),
            };
            sites.push(SiteMemory {
                host: (*host).to_string(),
                pinned,
                index_bytes: index_bytes.parse().map_err(|_| bad())?,
                body_bytes: body_bytes.parse().map_err(|_| bad())?,
                app_cache_bytes: app_cache_bytes.parse().map_err(|_| bad())?,
            });
        }
        lines.end()?;
        Ok(MemoryStatus { checked, total_bytes, surge_headroom_bytes, pin_budget_bytes, pinned_used_bytes, app_cache_used_bytes, unpinned_used_bytes, evictions, sites })
    }

    /// Writes the file (mode 0600, replacing the old one).
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn save(&self, store: &Store) -> Result<(), Failure> {
        perm::make_private_dir(store.proxy_root())?;
        perm::write_file(&store.memory_file(), self.to_text().as_bytes(), 0o600, true)
    }

    /// The memory status as the proxy last wrote it, when it is from the last [`MEMORY_FRESH_SECONDS`] seconds before `now`;
    /// `None` for no file, a stale file, or a damaged file.
    #[must_use]
    pub fn load_fresh(store: &Store, now: u64) -> Option<MemoryStatus> {
        let status = MemoryStatus::parse(&Store::read_text(&store.memory_file()).ok()?).ok()?;
        (status.checked <= now.saturating_add(MEMORY_FRESH_SECONDS) && now.saturating_sub(status.checked) <= MEMORY_FRESH_SECONDS).then_some(status)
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

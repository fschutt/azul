//! The folder of a site, remembered. `azproxy deploy FOLDER --site HOST --network NAME` writes one small file for the site, so
//! that the next `azproxy deploy` in that folder needs neither flag: the folder says the site, and the site says the network.
//!
//! ```text
//! <folder of azproxy>/folders/HOST.txt
//! azproxy-folder 1
//! network <name>
//! mode <new|staged|auto>
//! folder <absolute path>
//! ```
//!
//! `mode new` says that `deploy` has not yet switched the site to the mode staged (it does it after the first version went live).
//! `mode staged` says it has, and `mode auto` that the owner set the site back to `auto` on purpose (`azproxy site mode HOST auto`):
//! `deploy` leaves such a site as it is. Nothing secret is in the file.

use std::path::{Path, PathBuf};

use azdrive_cli::tools::{exit::Failure, perm};

use crate::{home::Home, store::Store};

/// The first line of the file.
pub const HEADER: &str = "azproxy-folder 1";
/// The most files of this kind that are read when a folder is looked up (a computer that deploys more sites than this lists
/// the rest by `--site`).
pub const MOST: usize = 500;

/// The mode the servers of a site are in, as far as this computer set it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Staging {
    /// Nothing was set: a new version goes live at once. `deploy` switches the site to staged after its next version.
    New,
    /// A new version is kept on the servers until a rollout names who sees it.
    Staged,
    /// The owner chose that a new version goes live at once.
    Auto,
}

impl Staging {
    const fn word(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Staged => "staged",
            Self::Auto => "auto",
        }
    }
}

/// What is remembered for one site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub host: String,
    pub network: String,
    pub folder: PathBuf,
    pub staging: Staging,
}

/// The same folder written two ways is one folder: the real path when there is one, else the absolute one.
#[must_use]
pub fn normal(folder: &Path) -> PathBuf {
    // The parent of a bare file name is the empty path, and that is the folder one is in.
    let folder = if folder.as_os_str().is_empty() { Path::new(".") } else { folder };
    std::fs::canonicalize(folder).or_else(|_| std::path::absolute(folder)).unwrap_or_else(|_| folder.to_path_buf())
}

fn parse(host: &str, path: &Path, text: &str) -> Result<Binding, Failure> {
    let bad = |why: &str| Failure::config("folders-file", format!("{}: {why}", path.display()));
    let mut lines = text.lines();
    if lines.next() != Some(HEADER) {
        return Err(bad(&format!("the first line is {HEADER:?}")));
    }
    let network = lines.next().and_then(|line| line.strip_prefix("network ")).filter(|name| !name.is_empty()).ok_or_else(|| bad("the second line is \"network NAME\""))?;
    let staging = match lines.next() {
        Some("mode new") => Staging::New,
        Some("mode staged") => Staging::Staged,
        Some("mode auto") => Staging::Auto,
        _ => return Err(bad("the third line is \"mode new\", \"mode staged\" or \"mode auto\"")),
    };
    let folder = lines.next().and_then(|line| line.strip_prefix("folder ")).filter(|folder| folder.starts_with('/') || folder.chars().nth(1) == Some(':')).ok_or_else(|| bad("the fourth line is \"folder ABSOLUTE-PATH\""))?;
    if lines.next().is_some() {
        return Err(bad("there is a line after the folder"));
    }
    Ok(Binding { host: host.to_string(), network: network.to_string(), folder: PathBuf::from(folder), staging })
}

/// What is remembered for the site `host`; `None` for a site that has nothing.
///
/// # Errors
///
/// A config failure (78) for a file that is not what this program writes.
pub fn read(home: &Home, host: &str) -> Result<Option<Binding>, Failure> {
    let path = home.folder_file(host);
    if !path.is_file() {
        return Ok(None);
    }
    parse(host, &path, &Store::read_text(&path)?).map(Some)
}

/// Remembers the folder, the network and the mode, for the site of the binding.
///
/// # Errors
///
/// A usage failure (64) for a folder whose name is not text; an IO failure (74).
pub fn write(home: &Home, binding: &Binding) -> Result<(), Failure> {
    let folder = binding.folder.to_str().filter(|text| !text.chars().any(char::is_control)).ok_or_else(|| Failure::usage("this folder has a name that cannot be remembered (it is not plain text)"))?;
    let path = home.folder_file(&binding.host);
    if let Some(parent) = path.parent() {
        perm::make_private_dir(parent)?;
    }
    let text = format!("{HEADER}\nnetwork {}\nmode {}\nfolder {folder}\n", binding.network, binding.staging.word());
    perm::write_file(&path, text.as_bytes(), 0o600, true)
}

/// Forgets what is remembered for the site `host` (nothing happens for a site that has nothing).
///
/// # Errors
///
/// An IO failure (74).
pub fn forget(home: &Home, host: &str) -> Result<(), Failure> {
    let path = home.folder_file(host);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(Failure::io(&path.display().to_string(), &error)),
    }
}

/// What this computer remembers of its sites, and what it could not read of it.
#[derive(Debug, Default)]
pub struct Remembered {
    /// Sorted by host, at most [`MOST`].
    pub sites: Vec<Binding>,
    /// A sentence for each site that is not among them because it cannot be read. Nobody knows its network, for that stands in the file.
    pub unread: Vec<String>,
    /// How many sites there are behind the first [`MOST`]. Their files are not read.
    pub more: usize,
}

/// Every remembered site. A command that only looks for a folder takes [`Remembered::sites`]: the person is not stopped from deploying by a file of
/// another site. One that lists what is left to do has to say the rest as well.
///
/// # Errors
///
/// An IO failure (74) when the folder of the files cannot be read.
pub fn remembered(home: &Home) -> Result<Remembered, Failure> {
    let mut found = Remembered::default();
    let dir = home.folder_file("x");
    let Some(dir) = dir.parent().filter(|dir| dir.is_dir()) else { return Ok(found) };
    let place = dir.display().to_string();
    let mut hosts: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|error| Failure::io(&place, &error))? {
        match entry {
            Ok(entry) => hosts.extend(entry.file_name().to_str().and_then(|name| name.strip_suffix(".txt")).filter(|host| crate::store::valid_site_name(host)).map(str::to_string)),
            Err(error) => found.unread.push(Failure::io(&place, &error).message),
        }
    }
    hosts.sort();
    found.more = hosts.len().saturating_sub(MOST);
    for host in hosts.iter().take(MOST) {
        match read(home, host) {
            Ok(site) => found.sites.extend(site),
            Err(failure) => found.unread.push(failure.message),
        }
    }
    Ok(found)
}

/// The sites whose remembered folder is `folder`, sorted by host. A file that cannot be read is left out.
///
/// # Errors
///
/// An IO failure (74) when the folder of the files cannot be read.
pub fn of_folder(home: &Home, folder: &Path) -> Result<Vec<Binding>, Failure> {
    let wanted = normal(folder);
    Ok(remembered(home)?.sites.into_iter().filter(|binding| normal(&binding.folder) == wanted).collect())
}

/// The sites that were deployed to the network `network`, sorted by host. A file that cannot be read is left out.
///
/// # Errors
///
/// An IO failure (74) when the folder of the files cannot be read.
pub fn of_network(home: &Home, network: &str) -> Result<Vec<Binding>, Failure> {
    Ok(remembered(home)?.sites.into_iter().filter(|binding| binding.network == network).collect())
}

#[cfg(test)]
#[path = "folders_test.rs"]
mod tests;

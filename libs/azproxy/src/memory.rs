//! What is kept in memory for the sites of a proxy: the pinned site list (`control/pinned.txt`), and what a version of a site takes.
//!
//! Pinned sites keep their file index and eligible static body buffers resident in memory inside
//! `pin_budget_bytes = total_memory_bytes - effective_headroom_bytes`, and their static bodies are never evicted. The running server counts
//! and evicts in [`pool`].

use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::{
    limits::Limits as SdtLimits,
    sitemeta::{Mode as SiteMode, Options as SiteOptions},
};

use crate::{
    limits::Limits,
    site::{index_memory, COMPLETE_FILE, ETAG_BYTES, META_FILE, PIN_FILE_BYTES, PIN_SMALL_BYTES, SITE_HEADER},
    store::{valid_site_name, Store},
};

#[cfg(feature = "server")]
pub mod pool;
#[cfg(feature = "server")]
pub use pool::MemoryPool;

/// The first line of `control/pinned.txt`.
pub const PINNED_HEADER: &str = "azproxy-pinned 1";
/// The most sites that may be pinned in memory at once.
pub const MAX_PINNED_SITES: usize = 256;
/// The most bytes of `control/pinned.txt` that are read.
const MAX_PINNED_BYTES: u64 = 128 * 1024;

fn control_dir(store: &Store) -> PathBuf {
    store.proxy_root().join("control")
}

/// The path of `control/pinned.txt` inside the proxy root.
#[must_use]
pub fn pinned_file(store: &Store) -> PathBuf {
    control_dir(store).join("pinned.txt")
}

/// The modification time of `control/pinned.txt`, if it exists.
#[must_use]
pub fn pinned_modified(store: &Store) -> Option<SystemTime> {
    fs::metadata(pinned_file(store)).and_then(|meta| meta.modified()).ok()
}

/// The sorted, unique list of host names pinned in memory (`control/pinned.txt`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PinnedList {
    hosts: Vec<String>,
}

impl PinnedList {
    #[must_use]
    pub fn new() -> PinnedList {
        PinnedList::default()
    }

    #[must_use]
    pub fn contains(&self, host: &str) -> bool {
        self.hosts.binary_search_by(|have| have.as_str().cmp(host)).is_ok()
    }

    #[must_use]
    pub fn hosts(&self) -> &[String] {
        &self.hosts
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.hosts.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.hosts.is_empty()
    }

    /// Sets whether `host` is pinned. Keeps the list sorted and unique. Returns whether the list changed.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for an invalid host name, or a refusal (2) when pinning would pass [`MAX_PINNED_SITES`].
    pub fn set(&mut self, host: &str, pinned: bool) -> Result<bool, Failure> {
        if !valid_site_name(host) {
            return Err(Failure::usage(format!("{host:?} is not a host name: use lower case letters, digits, - and .")));
        }
        match self.hosts.binary_search_by(|have| have.as_str().cmp(host)) {
            Ok(_) if pinned => Ok(false),
            Err(_) if !pinned => Ok(false),
            Ok(at) => {
                self.hosts.remove(at);
                Ok(true)
            }
            Err(at) => {
                if self.hosts.len() >= MAX_PINNED_SITES {
                    return Err(Failure::new(
                        exit::REFUSED,
                        "pinned-full",
                        format!("this proxy has {MAX_PINNED_SITES} pinned sites already, the most it takes"),
                    ));
                }
                self.hosts.insert(at, host.to_string());
                Ok(true)
            }
        }
    }

    /// Removes `host` if present. Returns whether it was present.
    pub fn remove(&mut self, host: &str) -> bool {
        match self.hosts.binary_search_by(|have| have.as_str().cmp(host)) {
            Ok(at) => {
                self.hosts.remove(at);
                true
            }
            Err(_) => false,
        }
    }

    #[must_use]
    pub fn to_text(&self) -> String {
        let mut out = format!("{PINNED_HEADER}\n");
        for host in &self.hosts {
            out.push_str(host);
            out.push('\n');
        }
        out
    }

    /// Reads the text of `control/pinned.txt`.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a damaged file, duplicate host, invalid host name, or too many hosts.
    pub fn parse(text: &str) -> Result<PinnedList, Failure> {
        let damaged = |why: String| Failure::config("pinned-damaged", format!("control/pinned.txt is damaged ({why})"));
        let mut lines = text.lines();
        if lines.next() != Some(PINNED_HEADER) {
            return Err(damaged(format!("the first line is not {PINNED_HEADER:?}")));
        }
        let mut hosts: Vec<String> = Vec::new();
        for line in lines {
            if !valid_site_name(line) {
                return Err(damaged(format!("{line:?} is not a host name")));
            }
            if hosts.len() >= MAX_PINNED_SITES {
                return Err(damaged(format!("more than {MAX_PINNED_SITES} pinned sites")));
            }
            if hosts.iter().any(|have| have == line) {
                return Err(damaged(format!("{line} is listed twice")));
            }
            hosts.push(line.to_string());
        }
        hosts.sort();
        Ok(PinnedList { hosts })
    }

    /// Reads `control/pinned.txt` of the proxy owning `store`. No file means an empty list.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a damaged file, or an IO failure (74).
    pub fn load(store: &Store) -> Result<PinnedList, Failure> {
        PinnedList::load_file(&pinned_file(store))
    }

    /// Reads a pinned list from `path`. No file means an empty list.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a damaged file, or an IO failure (74).
    pub fn load_file(path: &Path) -> Result<PinnedList, Failure> {
        if !path.is_file() {
            return Ok(PinnedList::default());
        }
        let bytes = perm::read_capped(path, MAX_PINNED_BYTES)?;
        let text = String::from_utf8(bytes).map_err(|_| Failure::config("pinned-damaged", format!("{} is not text", path.display())))?;
        PinnedList::parse(&text)
    }

    /// Writes `control/pinned.txt` atomically with mode 0600.
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn save(&self, store: &Store) -> Result<(), Failure> {
        perm::make_private_dir(&control_dir(store))?;
        self.save_file(&pinned_file(store))
    }

    /// Writes this list to `path` atomically with mode 0600.
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn save_file(&self, path: &Path) -> Result<(), Failure> {
        perm::write_file(path, self.to_text().as_bytes(), 0o600, true)
    }

    /// Locks `control/pinned.lock`, loads the list, runs `change`, and writes back atomically if `change` returns `Ok`.
    ///
    /// # Errors
    ///
    /// An IO failure (74), a config failure (78) for a damaged file, or whatever `change` returns.
    pub fn update<T>(store: &Store, change: impl FnOnce(&mut PinnedList) -> Result<T, Failure>) -> Result<(PinnedList, T), Failure> {
        perm::make_private_dir(&control_dir(store))?;
        let file = pinned_file(store);
        let _lock = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&file)).map_err(|error| Failure::new(exit::IO, "io", error.detail))?;
        let mut list = PinnedList::load_file(&file)?;
        let out = change(&mut list)?;
        list.save_file(&file)?;
        Ok((list, out))
    }
}

/// Formats a refusal sentence for exceeding the pinned memory budget (`pin-budget-exceeded`).
#[must_use]
pub fn pin_budget_error(limits: &Limits, required_bytes: u64, other_pinned_bytes: u64) -> Failure {
    let budget = limits.pin_budget_bytes();
    let remaining = budget.saturating_sub(other_pinned_bytes);
    Failure::new(
        exit::REFUSED,
        "pin-budget-exceeded",
        format!(
            "pinning requires {required_bytes} bytes, leaving {remaining} bytes in the pinned budget ({budget} bytes from memory-mb={} minus surge-headroom-mb={}): raise memory-mb, lower surge-headroom-mb, or unpin another site (pin-budget-exceeded)",
            limits.memory_mb, limits.surge_headroom_mb
        ),
    )
}

/// Formats a refusal sentence when the proxy's total memory pool cannot admit an unpinned site's index (`memory-full`).
#[must_use]
pub fn memory_full_error(limits: &Limits, required_bytes: u64, remaining_bytes: u64) -> Failure {
    Failure::new(
        exit::REFUSED,
        "memory-full",
        format!(
            "loading requires {required_bytes} bytes, leaving {remaining_bytes} bytes of memory-mb={} (surge-headroom-mb={}): raise memory-mb or remove a site (memory-full)",
            limits.memory_mb, limits.surge_headroom_mb
        ),
    )
}

/// Measures `(index_bytes, eligible_body_bytes)` of a decoded version folder without hashing or loading file bodies.
/// Returns `(0, 0)` when the folder cannot be inspected as a valid version.
#[must_use]
pub fn measure_version_memory(dir: &Path) -> (u64, u64) {
    if dir.join(COMPLETE_FILE).exists() {
        measure_zip_version(dir).unwrap_or((0, 0))
    } else {
        measure_first_version(dir).unwrap_or((0, 0))
    }
}

fn measure_zip_version(dir: &Path) -> Option<(u64, u64)> {
    let limits = SdtLimits::hard();
    let meta_bytes = perm::read_capped(&dir.join(META_FILE), limits.meta_bytes as u64).ok()?;
    let text = std::str::from_utf8(&meta_bytes).ok()?;
    let meta = azlin_sdt::sitemeta::parse(text, &SiteOptions { mode: SiteMode::Built, program_version: env!("CARGO_PKG_VERSION").to_string() }, &limits).ok()?;
    let generated = meta.generated?;
    let index_bytes = index_memory(generated.files.iter().filter_map(|(name, _)| name.strip_prefix("files")).map(|path| (path.len(), azlin_sdt::path::content_type(path).len(), ETAG_BYTES)));
    let with_copy: HashSet<&str> = generated.files.iter().filter_map(|(name, _)| name.strip_prefix("variants/")).filter_map(|rest| rest.split_once('/').map(|(_, path)| path)).collect();
    let mut bodies: u64 = 0;
    let mut number: usize = 0;
    let mut by_name: BTreeMap<&str, usize> = BTreeMap::new();
    for (name, _) in &generated.files {
        if let Some(path) = name.strip_prefix("files") {
            let size = fs::metadata(dir.join("f").join(number.to_string())).ok().map_or(0, |meta| meta.len());
            let rel = path.strip_prefix('/').unwrap_or(path);
            if size <= PIN_FILE_BYTES && (size <= PIN_SMALL_BYTES || !with_copy.contains(rel)) {
                bodies = bodies.saturating_add(size);
            }
            by_name.insert(path, number);
            number += 1;
        } else if let Some(rest) = name.strip_prefix("variants/") {
            let Some((kind, path)) = rest.split_once('/') else { continue };
            let key = format!("/{path}");
            let Some(&num) = by_name.get(key.as_str()) else { continue };
            if !matches!(kind, "br" | "gzip") {
                continue;
            }
            let size = fs::metadata(dir.join("v").join(kind).join(num.to_string())).ok().map_or(0, |meta| meta.len());
            bodies = bodies.saturating_add(size);
        }
    }
    Some((index_bytes, bodies))
}

fn measure_first_version(dir: &Path) -> Option<(u64, u64)> {
    let text = std::str::from_utf8(&perm::read_capped(&dir.join("site.idx"), 64 * 1024 * 1024).ok()?).ok()?.to_string();
    let mut lines = text.lines();
    if lines.next() != Some(SITE_HEADER) {
        return None;
    }
    let mut rows: Vec<(usize, usize, usize)> = Vec::new();
    for line in lines {
        let parts: Vec<&str> = line.split('\t').collect();
        if let ["file", _, _, etag, _, content_type, path] = parts.as_slice() {
            rows.push((path.len(), content_type.len(), etag.len()));
        }
    }
    // First-form versions never pin body buffers in memory.
    Some((index_memory(rows.into_iter()), 0))
}

/// Estimates eligible body buffer bytes directly from an open `.sdt` container index (before decoding).
#[must_use]
pub fn estimate_sdt_body_bytes(file: &azlin_sdt::sdtfile::SdtFile) -> u64 {
    let with_copy: HashSet<&str> = file
        .index
        .entries
        .iter()
        .filter_map(|entry| match entry.part {
            azlin_sdt::zip::Part::Variant(azlin_sdt::zip::Variant::Br | azlin_sdt::zip::Variant::Gzip) => Some(entry.path.as_str()),
            _ => None,
        })
        .collect();
    let mut bodies: u64 = 0;
    for entry in &file.index.entries[2..] {
        match entry.part {
            azlin_sdt::zip::Part::File => {
                if entry.unpacked <= PIN_FILE_BYTES && (entry.unpacked <= PIN_SMALL_BYTES || !with_copy.contains(entry.path.as_str())) {
                    bodies = bodies.saturating_add(entry.unpacked);
                }
            }
            azlin_sdt::zip::Part::Variant(azlin_sdt::zip::Variant::Br | azlin_sdt::zip::Variant::Gzip) => {
                bodies = bodies.saturating_add(entry.unpacked);
            }
            _ => {}
        }
    }
    bodies
}

/// Sums `(index_bytes + eligible_body_bytes)` of every pinned site on `proxy` other than `exclude_host`.
#[must_use]
pub fn other_pinned_bytes(proxy: &Store, pinned: &PinnedList, exclude_host: Option<&str>) -> u64 {
    let mut total: u64 = 0;
    for host in pinned.hosts() {
        if exclude_host == Some(host.as_str()) {
            continue;
        }
        let Ok(site_store) = proxy.site(host) else { continue };
        let Ok(Some(dir)) = site_store.current() else { continue };
        let (index_bytes, body_bytes) = measure_version_memory(&dir);
        total = total.saturating_add(index_bytes).saturating_add(body_bytes);
    }
    total
}

/// Sums `(index_bytes + eligible_body_bytes)` of all sites currently in `pinned`.
#[must_use]
pub fn total_pinned_bytes(proxy: &Store, pinned: &PinnedList) -> u64 {
    other_pinned_bytes(proxy, pinned, None)
}

#[cfg(test)]
#[path = "memory_test.rs"]
mod tests;

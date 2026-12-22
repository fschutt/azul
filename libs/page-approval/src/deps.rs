//! The packages a page is built with, from the lock files that lie in it (`package-lock.json`, `composer.lock`), and what changed between
//! two versions. It is what the lock files say, and no ask: a page without one says nothing here.

use std::collections::BTreeMap;

use azlin_sdt::{asks::shown, sdtfile::SdtFile, source::ReadAt, zip::Part};
use serde_json::Value;

/// The most bytes of one lock file that are read.
pub const MAX_LOCK_BYTES: u64 = 16 * 1024 * 1024;
/// The most lock files of one page.
pub const MAX_LOCKS: usize = 8;
/// The most packages of one page.
pub const MAX_PACKAGES: usize = 20_000;

/// The packages of a page: the versions of each name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Packages {
    versions: BTreeMap<String, Vec<String>>,
}

/// One package that changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub name: String,
    /// The versions before; empty for a new package.
    pub before: String,
    /// The versions now; empty for one that is gone.
    pub now: String,
}

impl Packages {
    /// The packages that the lock files of a verified page name. A file that is none is left out.
    pub fn of<R: ReadAt + ?Sized>(file: &SdtFile, source: &R) -> Packages {
        let mut packages = Packages::default();
        let locks = file.index.entries.iter().filter(|entry| entry.part == Part::File && entry.unpacked <= MAX_LOCK_BYTES);
        for entry in locks.filter(|entry| matches!(entry.path.rsplit('/').next(), Some("package-lock.json" | "composer.lock"))).take(MAX_LOCKS) {
            let Ok(bytes) = file.read_verified(source, entry) else { continue };
            packages.read(&bytes);
        }
        packages
    }

    fn add(&mut self, name: &str, version: &str) {
        if self.versions.len() >= MAX_PACKAGES || name.is_empty() {
            return;
        }
        let versions = self.versions.entry(shown(name)).or_default();
        let version = shown(version);
        if versions.len() < 16 && !versions.contains(&version) {
            versions.push(version);
            versions.sort();
        }
    }

    pub(crate) fn read(&mut self, bytes: &[u8]) {
        let Ok(root) = serde_json::from_slice::<Value>(bytes) else { return };
        let version_of = |value: &Value| value.get("version").and_then(Value::as_str).unwrap_or("?").to_string();
        match root.get("packages") {
            // npm: "node_modules/a/node_modules/@b/c": {"version": "1.2.3"}
            Some(Value::Object(rows)) => {
                for (path, row) in rows {
                    if let Some((_, name)) = path.rsplit_once("node_modules/") {
                        self.add(name, &version_of(row));
                    }
                }
            }
            // composer: [{"name": "a/b", "version": "v1.2.3"}]
            Some(Value::Array(rows)) => {
                for row in rows {
                    if let Some(name) = row.get("name").and_then(Value::as_str) {
                        self.add(name, &version_of(row));
                    }
                }
            }
            _ => {}
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.versions.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.versions.is_empty()
    }

    /// What changed since `before`, by name.
    #[must_use]
    pub fn changes(&self, before: &Packages) -> Vec<Change> {
        let text = |packages: &Packages, name: &str| packages.versions.get(name).map_or_else(String::new, |versions| versions.join(", "));
        let mut names: Vec<&String> = self.versions.keys().chain(before.versions.keys()).collect();
        names.sort();
        names.dedup();
        names.into_iter().map(|name| Change { name: name.clone(), before: text(before, name), now: text(self, name) }).filter(|change| change.before != change.now).collect()
    }
}

#[cfg(test)]
#[path = "deps_test.rs"]
mod tests;

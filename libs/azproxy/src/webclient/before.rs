//! The versions that were live before the ones that are held now. A tab may show one of them for days: its files lie in the browser, whole and with
//! their hashes, and the worker takes the list of a version only when the proxy names it ([`super::desk`]). So the names of the last few outlive the
//! versions in memory and a start of the proxy: a line for each in the state folder of the site (`client-before.txt`), after the number of the clean
//! start that they came after. A clean start ends them all.

use std::path::PathBuf;

use azdrive_cli::tools::{exit::Failure, perm};

use crate::store::Store;

/// How many versions are named besides the ones that are held.
const MOST: usize = 3;

/// The hashes of the lists of those versions, the one that was live last at the end.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Before {
    clean: u64,
    digests: Vec<String>,
}

impl Before {
    /// A version with this list was given to visitors.
    pub fn add(&mut self, digest: &str) {
        self.digests.retain(|have| have != digest);
        self.digests.push(digest.to_string());
        if self.digests.len() > MOST {
            self.digests.remove(0);
        }
    }

    /// The browsers start clean under the number `clean`: what they kept until then counts no more.
    pub fn start_clean(&mut self, clean: u64) {
        if self.clean != clean {
            *self = Before { clean, digests: Vec::new() };
        }
    }

    #[must_use]
    pub fn digests(&self) -> &[String] {
        &self.digests
    }

    fn to_text(&self) -> String {
        format!("{}\n{}", self.clean, self.digests.iter().map(|digest| format!("{digest}\n")).collect::<String>())
    }

    fn parse(text: &str) -> Option<Before> {
        let mut lines = text.lines();
        let clean = lines.next()?.parse().ok()?;
        let digests: Vec<String> = lines.map(str::to_string).collect();
        let is_digest = |line: &String| line.len() == 64 && line.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        (digests.len() <= MOST && digests.iter().all(is_digest)).then_some(Before { clean, digests })
    }
}

fn file_of(store: &Store) -> PathBuf {
    store.state_dir().join("client-before.txt")
}

/// What is written down for a site. A file that is not there or cannot be read names no version: a tab with an older one gets the files of the live one
/// then, as with a version that is too old.
#[must_use]
pub fn load(store: &Store) -> Before {
    // drop: a file that cannot be read names no version, and a tab with an older one gets the files of the live one
    perm::read_capped(&file_of(store), 1024).ok().and_then(|bytes| Before::parse(std::str::from_utf8(&bytes).ok()?)).unwrap_or_default()
}

/// Writes it down, when the file says something else.
///
/// # Errors
///
/// (74) for the disk.
pub fn keep(store: &Store, before: &Before) -> Result<(), Failure> {
    if load(store) == *before {
        return Ok(());
    }
    perm::write_file(&file_of(store), before.to_text().as_bytes(), 0o640, true)
}

#[cfg(test)]
#[path = "before_test.rs"]
mod tests;

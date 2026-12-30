//! What a program that runs was given of the secrets of its site. Its environment is fixed when it starts, so a secret that is set later, or that
//! another server made first, reaches it with another start only.
//!
//! A note beside the secrets (`ROOT/secrets/.given/HOST`, mode 0600) has a line for each version: its number and a digest of the secrets it was
//! started with. It is a file and no memory of the proxy, because the programs go on when the proxy starts again.

use std::{fs, path::PathBuf};

use azdrive_cli::tools::perm;
use azlin_sdt::{text::hex, Suite};

use crate::store::Store;

/// The most versions in the note of a site: the live one, both of a share, and previews.
const MOST: usize = 64;

/// How the secrets of a site stand to the ones that a version was started with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Given {
    Same,
    /// It runs with a value that is not the one of the site any more.
    Old,
    /// It was started by a proxy that wrote no note, or a secret is away or cannot be read: the program keeps what it has.
    NotKnown,
}

/// A digest of secrets, as it is in the note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark(String);

impl Mark {
    /// The mark of the secrets of `host` with these names as they are in the files now; `None` when one is away, empty or cannot be read.
    #[must_use]
    pub fn of(store: &Store, host: &str, names: &[&String]) -> Option<Mark> {
        let folder = store.secrets_dir().join(host);
        let mut secrets: Vec<(&str, String)> = Vec::with_capacity(names.len());
        for name in names {
            let bytes = perm::read_capped(&folder.join(name), crate::peers::secrets::MOST_VALUE as u64).ok()?;
            // Cut as the program gets it (`secrets_of`), so that the two ways to a mark give the same one.
            let value = String::from_utf8(bytes).ok()?.trim().to_string();
            if value.is_empty() {
                return None;
            }
            secrets.push((name.as_str(), value));
        }
        Some(Mark::of_values(secrets.iter().map(|(name, value)| (*name, value.as_str()))))
    }

    /// The mark of these names and values: what a program is started with, whatever is in the files by then.
    #[must_use]
    pub fn of_values<'a>(secrets: impl Iterator<Item = (&'a str, &'a str)>) -> Mark {
        let mut parts: Vec<Vec<u8>> = vec![b"azproxy-given-secrets\0".to_vec()];
        for (name, value) in secrets {
            // With both lengths, no two lists of secrets have the same bytes.
            parts.push(format!("{} {} {name} ", name.len(), value.len()).into_bytes());
            parts.push(value.as_bytes().to_vec());
        }
        let parts: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
        Mark(hex(&Suite::DEFAULT.digest(&parts)))
    }
}

fn file(store: &Store, host: &str) -> PathBuf {
    store.secrets_dir().join(".given").join(host)
}

/// The lines of the note: the number of a version and its mark.
fn read(store: &Store, host: &str) -> Vec<(u64, Mark)> {
    let text = perm::read_capped(&file(store, host), 64 * 1024).ok().and_then(|bytes| String::from_utf8(bytes).ok()).unwrap_or_default();
    text.lines().filter_map(|line| line.split_once(' ').and_then(|(number, mark)| Some((number.parse().ok()?, Mark(mark.to_string()))))).collect()
}

/// Notes what `version` is started with. Without a mark, or on a disk that takes nothing, the note of the site goes: a line of an earlier start
/// would have the program started again and again.
pub fn note(store: &Store, host: &str, version: u64, mark: Option<&Mark>) {
    let mut lines = read(store, host);
    lines.retain(|(number, _)| *number != version);
    lines.extend(mark.map(|mark| (version, mark.clone())));
    let text: String = lines.iter().skip(lines.len().saturating_sub(MOST)).map(|(number, Mark(mark))| format!("{number} {mark}\n")).collect();
    let written = perm::make_private_dir(&store.secrets_dir()).and_then(|()| perm::make_private_dir(&store.secrets_dir().join(".given"))).and_then(|()| perm::write_file(&file(store, host), text.as_bytes(), 0o600, true));
    if written.is_err() {
        // drop: a note that cannot be taken away either is on a disk where no secret can be set
        let _ = fs::remove_file(file(store, host));
    }
}

/// How the secrets of `host` stand to the ones that `version` was started with.
#[must_use]
pub fn look(store: &Store, host: &str, version: u64, now: Option<&Mark>) -> Given {
    match (now, read(store, host).into_iter().find(|(number, _)| *number == version)) {
        (Some(now), Some((_, had))) if had == *now => Given::Same,
        (Some(_), Some(_)) => Given::Old,
        (None, _) | (_, None) => Given::NotKnown,
    }
}

#[cfg(test)]
#[path = "given_test.rs"]
mod tests;

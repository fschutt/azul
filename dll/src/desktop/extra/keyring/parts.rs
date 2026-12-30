//! A secret that is longer than one entry of the Windows Credential Manager can hold, in several entries.
//!
//! One entry holds 2560 bytes, and a key for signatures that a quantum computer cannot forge is longer. The entry of the secret holds its first
//! 2560 bytes, and its comment says how many entries there are, how long the secret is, and the name of this version. The other entries have that
//! name in theirs: `app:key:azul-part:18c3f0a1:1`. So a program that ends in the middle of a change leaves the old secret whole: the new entries
//! lie beside the old ones until the first one is written.
//!
//! Entries can be left over all the same: the program ended before it removed the old ones, or the system refused to. No first entry names their
//! version any more. Each later store and each removal of the secret looks for them by the start of their name, `app:key:azul-part:`.
//!
//! Built and tested on every system; `windows.rs` gives the entries.

use std::{fmt, io};

use azul_core::keyring::KeyringProtection;

use super::{
    record::{protection_of_comment, COMMENT_PREFIX},
    CREDENTIAL_BLOB_MAX,
};

/// The most entries of one secret: 160 KiB.
const MOST_PARTS: usize = 64;

/// What stands between the name of the secret and the version in the names of its other entries.
pub(super) const PART: &str = ":azul-part:";

/// A version older than this that no first entry names is left over. A younger one may be of another program that writes its entries now and the
/// first of them last: ten minutes, and a store takes a moment.
const LEFT_OVER_AFTER: u128 = 10 * 60 * 1_000_000_000;

/// The name of one version of a secret (`18c3f0a1-4d2`): when it was written, in nanoseconds since 1970, and by which process. So no other
/// version of the secret has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Version {
    pub(crate) at: u128,
    pub(crate) by: u32,
}

impl Version {
    fn of_text(text: &str) -> Option<Self> {
        let (at, by) = text.split_once('-')?;
        let version = Self { at: u128::from_str_radix(at, 16).ok()?, by: u32::from_str_radix(by, 16).ok()? };
        // only as it is written here: `+1-1` is no version
        (version.to_string() == text).then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:x}-{:x}", self.at, self.by)
    }
}

/// One entry as the system keeps it. Only the tests can print one: it holds a secret.
#[cfg_attr(test, derive(Clone, Debug, PartialEq, Eq))]
pub(crate) struct Entry {
    pub(crate) blob: Vec<u8>,
    pub(crate) comment: Option<String>,
}

/// The entries of the system, by their names.
pub(crate) trait Entries {
    /// Writes the entry, over one of the same name.
    fn write(&self, target: &str, blob: &[u8], comment: Option<&str>) -> io::Result<()>;
    /// The entry; `None` when there is none.
    fn read(&self, target: &str) -> io::Result<Option<Entry>>;
    /// Removes the entry. One that is not there is fine.
    fn remove(&self, target: &str) -> io::Result<()>;
    /// The names of all entries that begin with `start`.
    fn names(&self, start: &str) -> io::Result<Vec<String>>;
}

/// What a store that kept the new secret, or a removal of the secret, says of the entries of the versions before.
#[must_use]
#[derive(Debug)]
pub(crate) enum Before {
    /// None is left.
    Gone,
    /// Some may be left, and why. A read does not find them; a later store and a later removal look for them again.
    Left(io::Error),
}

impl Before {
    fn of(cleared: io::Result<()>) -> Self {
        cleared.map_or_else(Self::Left, |()| Self::Gone)
    }
}

/// What the comment of the first entry says of the others.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Parts {
    /// How many entries there are, with the first.
    count: usize,
    /// How long the whole secret is.
    len: usize,
    version: Version,
}

impl Parts {
    fn comment(&self, protection: KeyringProtection) -> String {
        format!("{COMMENT_PREFIX}{};parts={};len={};version={}", protection.code(), self.count, self.len, self.version)
    }

    /// `Ok(None)` for a secret in one entry; an error for a comment that names parts and cannot be read.
    fn of_comment(comment: Option<&str>) -> io::Result<Option<Self>> {
        let Some((_, said)) = comment.and_then(|text| text.strip_prefix(COMMENT_PREFIX)).and_then(|text| text.split_once(';')) else {
            return Ok(None);
        };
        let field = |name: &str| said.split(';').find_map(|part| part.strip_prefix(name)?.strip_prefix('='));
        let parts = (|| {
            let count = field("parts")?.parse::<usize>().ok().filter(|count| (2..=MOST_PARTS).contains(count))?;
            let len = field("len")?.parse::<usize>().ok().filter(|len| *len <= count * CREDENTIAL_BLOB_MAX)?;
            let version = Version::of_text(field("version")?)?;
            Some(Self { count, len, version })
        })();
        parts.map(Some).ok_or_else(|| broken("the entry does not say where the rest of the secret is"))
    }

    /// The names of the entries after the first.
    fn targets<'a>(&'a self, target: &'a str) -> impl Iterator<Item = String> + 'a {
        (1..self.count).map(move |number| format!("{target}{PART}{}:{number}", self.version))
    }
}

fn broken(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

/// The protection of the secret at `target`, from its first entry alone; `None` when there is no secret.
pub(crate) fn protection(entries: &impl Entries, target: &str) -> io::Result<Option<KeyringProtection>> {
    Ok(entries.read(target)?.map(|entry| protection_of_comment(entry.comment.as_deref())))
}

/// Keeps `blob` at `target`, in as many entries as it needs, and removes the entries that the secret before had. `label` is the comment of a
/// secret without protection that fits into one entry. `version`: now, and this process.
///
/// An error means that the new secret is not kept and the one before still is.
pub(crate) fn store(entries: &impl Entries, target: &str, blob: &[u8], protection: KeyringProtection, label: Option<&str>, version: Version) -> io::Result<Before> {
    if let Some(why) = super::blob_refusal(blob.len(), MOST_PARTS * CREDENTIAL_BLOB_MAX) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, why));
    }
    // of one that cannot be read there is nothing to clear away
    let before = entries.read(target)?.and_then(|entry| Parts::of_comment(entry.comment.as_deref()).ok().flatten());
    // a clock that stands still, or was set back, can give the version of the secret before once more: its entries must not be written over
    let version = match &before {
        Some(old) if old.version == version => Version { at: version.at + 1, ..version },
        Some(_) | None => version,
    };
    if blob.len() <= CREDENTIAL_BLOB_MAX {
        let comment = super::record::comment_of(protection);
        entries.write(target, blob, comment.as_deref().or(label))?;
    } else {
        let (first, rest) = blob.split_at(CREDENTIAL_BLOB_MAX);
        let parts = Parts { count: blob.len().div_ceil(CREDENTIAL_BLOB_MAX), len: blob.len(), version };
        let written = parts
            .targets(target)
            .zip(rest.chunks(CREDENTIAL_BLOB_MAX))
            .try_for_each(|(name, part)| entries.write(&name, part, None))
            .and_then(|()| entries.write(target, first, Some(&parts.comment(protection))));
        if let Err(why) = written {
            // the secret before stands as it was; what was written of the new one goes
            let _ = clear(entries, target, &parts); // drop: the first error is the one to tell
            return Err(why);
        }
    }
    // the new secret is kept from here on: what fails now is no error of the store
    let cleared = before.map_or(Ok(()), |old| clear(entries, target, &old));
    let swept = sweep(entries, target, |of| of.at.saturating_add(LEFT_OVER_AFTER) <= version.at);
    Ok(Before::of(cleared.and(swept)))
}

/// The secret at `target`, whole; `None` when there is none.
pub(crate) fn read(entries: &impl Entries, target: &str) -> io::Result<Option<(Vec<u8>, KeyringProtection)>> {
    let mut seen = None;
    loop {
        let Some(entry) = entries.read(target)? else {
            return Ok(None);
        };
        let level = protection_of_comment(entry.comment.as_deref());
        let Some(parts) = Parts::of_comment(entry.comment.as_deref())? else {
            return Ok(Some((entry.blob, level)));
        };
        let mut blob = entry.blob;
        let mut is_whole = true;
        for name in parts.targets(target) {
            match entries.read(&name)? {
                Some(part) => blob.extend(part.blob),
                None => is_whole = false,
            }
        }
        if is_whole && blob.len() == parts.len {
            return Ok(Some((blob, level)));
        }
        // another program changed the secret between the two reads: then the first entry names another version now
        if seen.as_ref() == Some(&parts) {
            return Err(broken("a part of the secret is missing"));
        }
        seen = Some(parts);
    }
}

/// Removes the secret at `target`, and the other entries of all its versions.
///
/// An error means that the secret is still there.
pub(crate) fn remove(entries: &impl Entries, target: &str) -> io::Result<Before> {
    let last = entries.read(target)?.and_then(|entry| Parts::of_comment(entry.comment.as_deref()).ok().flatten());
    entries.remove(target)?;
    if let Some(parts) = last {
        let _ = clear(entries, target, &parts); // drop: the look below tries what is left once more, and its answer counts
    }
    // a young version goes too. `windows.rs` lets the stores of this program wait for the end of this; one of another program loses its new entries
    // here, and a read of what it stored is an error
    Ok(Before::of(sweep(entries, target, |_| true)))
}

/// Removes the other entries of the versions of the secret at `target` that `is_over` names, but none of the version that its first entry names
/// now. All are tried, and the first error is told.
fn sweep(entries: &impl Entries, target: &str, is_over: impl Fn(Version) -> bool) -> io::Result<()> {
    let start = format!("{target}{PART}");
    let names = entries.names(&start)?;
    if names.is_empty() {
        return Ok(());
    }
    let in_use = entries.read(target)?.and_then(|entry| Parts::of_comment(entry.comment.as_deref()).ok().flatten()).map(|parts| parts.version);
    let version_of = |name: &str| {
        let (version, number) = name.strip_prefix(&start)?.split_once(':')?;
        number.parse::<usize>().ok()?;
        Version::of_text(version)
    };
    names
        .iter()
        .filter(|name| version_of(name).is_some_and(|version| Some(version) != in_use && is_over(version)))
        .map(|name| entries.remove(name))
        .fold(Ok(()), Result::and)
}

/// Removes the entries after the first. All are tried, and the first error is told.
fn clear(entries: &impl Entries, target: &str, parts: &Parts) -> io::Result<()> {
    parts.targets(target).map(|name| entries.remove(&name)).fold(Ok(()), Result::and)
}

#[cfg(test)]
#[path = "parts_test.rs"]
mod parts_test;

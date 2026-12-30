//! What a synced folder holds, and the judgement about the folder of another computer.
//!
//! The bytes of every file are drawn from a text, so that no two files are alike and none can be compressed.
//! What a sync says it has done, it has moved.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::path::{Path, PathBuf};

use azlin_proto::units::ByteSize;

/// The bytes of one file: how many, and their BLAKE3.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Content {
    pub length: ByteSize,
    pub blake3: String,
}

/// The files of a folder by their path in it, with `/` between the folders.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tree(BTreeMap<String, Content>);

/// The most differences that one sentence names.
const NAMED: usize = 5;

/// Whether the sync itself keeps this file beside those of the person: its trash, or a file that it has
/// not finished.
fn of_the_sync(name: &str) -> bool {
    let unfinished = name.contains(".azul-storage-") || name.ends_with(".part");
    name.starts_with(".az") || (name.starts_with('.') && unfinished)
}

impl Tree {
    /// Reads a folder.
    ///
    /// # Errors
    /// The disk, a link, or a name that is no text. The test makes none, so nobody may have put one there.
    pub fn of(folder: &Path) -> Result<Tree, String> {
        let mut files = BTreeMap::new();
        let mut open = vec![(folder.to_path_buf(), String::new())];
        while let Some((folder, before)) = open.pop() {
            let fault = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
            for entry in std::fs::read_dir(&folder).map_err(|e| fault(&folder, e))? {
                let entry = entry.map_err(|e| fault(&folder, e))?;
                let path = entry.path();
                let name = entry.file_name();
                let name = name
                    .to_str()
                    .ok_or_else(|| format!("{}: its name is no text", path.display()))?;
                if of_the_sync(name) {
                    continue;
                }
                let kind = entry.file_type().map_err(|e| fault(&path, e))?;
                if kind.is_dir() {
                    open.push((path, format!("{before}{name}/")));
                } else if kind.is_file() {
                    let mut hash = blake3::Hasher::new();
                    let file = File::open(&path).map_err(|e| fault(&path, e))?;
                    hash.update_reader(file).map_err(|e| fault(&path, e))?;
                    let content = Content {
                        length: ByteSize::new(hash.count()),
                        blake3: hash.finalize().to_hex().to_string(),
                    };
                    files.insert(format!("{before}{name}"), content);
                } else {
                    return Err(format!("{} is no file and no folder", path.display()));
                }
            }
        }
        Ok(Tree(files))
    }

    pub fn files(&self) -> usize {
        self.0.len()
    }

    /// The bytes of all files together.
    pub fn bytes(&self) -> u64 {
        self.0.values().map(|content| content.length.get()).sum()
    }

    pub fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    /// Whether `other` holds the same files with the same bytes, and no others.
    ///
    /// # Errors
    /// It does not; the first differences.
    pub fn same_as(&self, other: &Tree) -> Result<(), String> {
        let names: BTreeSet<&String> = self.0.keys().chain(other.0.keys()).collect();
        let mut wrong = Vec::new();
        for name in names {
            match (self.0.get(name), other.0.get(name)) {
                (Some(ours), Some(theirs)) if ours == theirs => {}
                (Some(ours), Some(theirs)) => wrong.push(format!(
                    "{name} has other bytes ({} and not {} of them)",
                    theirs.length.get(),
                    ours.length.get()
                )),
                (Some(_), None) => wrong.push(format!("{name} is missing")),
                (None, _) => wrong.push(format!("{name} is too much")),
            }
        }
        if wrong.is_empty() {
            return Ok(());
        }
        let count = wrong.len();
        wrong.truncate(NAMED);
        Err(format!(
            "{count} of {} files differ: {}",
            self.files(),
            wrong.join(", ")
        ))
    }
}

/// Every content that each file ever had. A computer whose sync was broken off may have an old file or a new one,
/// and never a part of one.
#[derive(Debug, Default)]
pub struct Versions(BTreeMap<String, BTreeSet<Content>>);

impl Versions {
    /// Notes how the folder is now, after each change and before the next sync.
    pub fn note(&mut self, tree: &Tree) {
        for (name, content) in &tree.0 {
            self.0
                .entry(name.clone())
                .or_default()
                .insert(content.clone());
        }
    }

    /// Whether every file of `tree` is one that was there once, whole.
    ///
    /// # Errors
    /// One is not.
    pub fn knows_all_of(&self, tree: &Tree) -> Result<(), String> {
        for (name, content) in &tree.0 {
            let known = self.0.get(name);
            if !known.is_some_and(|versions| versions.contains(content)) {
                return Err(format!(
                    "HALF: {name} has {} bytes that it never had on the computer that wrote it",
                    content.length.get()
                ));
            }
        }
        Ok(())
    }
}

/// Writes a file whose bytes are drawn from `text`.
///
/// # Errors
/// The disk.
pub fn write(folder: &Path, name: &str, length: ByteSize, text: &str) -> Result<(), String> {
    let path: PathBuf = folder.join(name);
    let fault = |e: std::io::Error| format!("{}: {e}", path.display());
    if let Some(above) = path.parent() {
        std::fs::create_dir_all(above).map_err(fault)?;
    }
    let drawn = blake3::Hasher::new_derive_key("azctl test native, the files of a folder")
        .update(text.as_bytes())
        .update(name.as_bytes())
        .finalize_xof();
    let mut file = File::create(&path).map_err(fault)?;
    std::io::copy(&mut std::io::Read::take(drawn, length.get()), &mut file).map_err(fault)?;
    Ok(())
}

/// The first content of a folder: an empty file, many small ones, names with an umlaut and a space, folders in
/// folders, and a film that is longer than two packs.
///
/// # Errors
/// The disk.
pub fn first(folder: &Path, text: &str) -> Result<(), String> {
    write(folder, "empty.txt", ByteSize::new(0), text)?;
    write(folder, "read me.txt", ByteSize::new(12), text)?;
    write(
        folder,
        "Bücher & Pläne/Übersicht.txt",
        ByteSize::new(700),
        text,
    )?;
    write(
        folder,
        "deep/er/and/deeper/one.bin",
        ByteSize::kb(200),
        text,
    )?;
    write(folder, "film.bin", ByteSize::mb(9), text)?;
    for number in 0..40 {
        let name = format!("photos/2026/{number:02}.jpg");
        write(folder, &name, ByteSize::kb(1 + number * 3 / 2), text)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;

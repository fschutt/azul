//! Saving without losing what the app does not understand: the package is kept, only the parts that changed are written again.
//!
//! An Office file is a zip of parts. The apps understand some of them (the cells of a sheet, the body of a document, the slides of a
//! deck) and not others (charts, pictures, themes, comments, custom XML, the macro project). Writing the whole file from the app's model
//! loses the second kind. [`Patch`] writes the file from the original instead: every part the patch does not name is copied as it is, the
//! compressed bytes as well, so a part that was not touched is the same part byte for byte. The order of the parts stays.
//!
//! The patch only adds, replaces and removes whole parts. What goes inside a part is the job of [`crate::xlsx_patch`] and its siblings.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Write},
};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

/// What to change in a package: parts to write again, to add and to leave out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Patch {
    /// New content for a part that is in the package.
    pub replaced: BTreeMap<String, Vec<u8>>,
    /// Parts that are not in the package yet, in the order they are added after the last original part.
    pub added: Vec<(String, Vec<u8>)>,
    /// Parts to leave out.
    pub removed: BTreeSet<String>,
}

impl Patch {
    /// Writes `content` as the part `name`: a new content when the package has it, else a new part.
    pub fn set(&mut self, name: &str, content: Vec<u8>, package: &crate::package::Package) {
        self.removed.remove(name);
        if package.has(name) {
            self.replaced.insert(name.to_string(), content);
        } else if let Some(entry) = self.added.iter_mut().find(|(n, _)| n == name) {
            entry.1 = content;
        } else {
            self.added.push((name.to_string(), content));
        }
    }

    /// Leaves the part `name` out.
    pub fn remove(&mut self, name: &str) {
        self.replaced.remove(name);
        self.added.retain(|(n, _)| n != name);
        self.removed.insert(name.to_string());
    }

    /// Whether the patch changes nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.replaced.is_empty() && self.added.is_empty() && self.removed.is_empty()
    }
}

/// The parts of the package at `original` by name, without counting what they inflate to (the sizes are 0): enough for [`Patch::set`].
///
/// # Errors
/// The words of the failure: the original is no zip.
pub fn listing(original: &[u8]) -> Result<crate::package::Package, String> {
    let mut zip = ZipArchive::new(Cursor::new(original)).map_err(|e| e.to_string())?;
    let mut entries = Vec::with_capacity(zip.len());
    for i in 0..zip.len() {
        let file = zip.by_index_raw(i).map_err(|e| e.to_string())?;
        entries.push(crate::package::Entry { name: file.name().map_err(|e| e.to_string())?.to_string(), bytes: 0 });
    }
    Ok(crate::package::Package { entries, damaged: Vec::new() })
}

/// The package at `original` with `patch` applied. A part the patch does not name is copied as it is: its compressed bytes are the same.
///
/// # Errors
/// The words of the failure: the original is no zip, or a part could not be copied or written.
pub fn apply(original: &[u8], patch: &Patch) -> Result<Vec<u8>, String> {
    let mut zip = ZipArchive::new(Cursor::new(original)).map_err(|e| e.to_string())?;
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    let mut done: BTreeSet<String> = BTreeSet::new();
    for i in 0..zip.len() {
        let file = zip.by_index_raw(i).map_err(|e| e.to_string())?;
        let name = file.name().map_err(|e| e.to_string())?.to_string();
        if patch.removed.contains(&name) {
            continue;
        }
        if !done.insert(name.clone()) {
            // a second part of the same name: the first one stays, as readers take the first
            out.raw_copy_file(file).map_err(|e| e.to_string())?;
            continue;
        }
        match patch.replaced.get(&name) {
            Some(content) => {
                // a folder entry keeps being one; a part keeps its modification time
                let mut options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
                if let Some(time) = file.last_modified() {
                    options = options.last_modified_time(time);
                }
                drop(file);
                out.start_file(&name, options).map_err(|e| e.to_string())?;
                out.write_all(content).map_err(|e| e.to_string())?;
            }
            None => out.raw_copy_file(file).map_err(|e| e.to_string())?,
        }
    }
    for (name, content) in &patch.added {
        if done.contains(name) {
            continue;
        }
        out.start_file(name, SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)).map_err(|e| e.to_string())?;
        out.write_all(content).map_err(|e| e.to_string())?;
    }
    Ok(out.finish().map_err(|e| e.to_string())?.into_inner())
}

/// What a patched package kept: the parts that are the same as in the original, byte for byte, and the parts that are not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Comparison {
    /// Parts of the original that the result has with the same content.
    pub same: Vec<String>,
    /// Parts of the original that the result has with another content.
    pub changed: Vec<String>,
    /// Parts of the original that the result has not.
    pub missing: Vec<String>,
    /// Parts of the result that the original has not.
    pub new: Vec<String>,
}

/// Compares two packages part by part (the inflated content). The proof of a lossless save is that `changed`, `missing` and `new` hold
/// only what the patch named.
///
/// # Errors
/// The words of the failure: one of the two is no zip.
pub fn compare(original: &[u8], result: &[u8]) -> Result<Comparison, String> {
    use std::io::Read;
    fn parts(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
        let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
        let mut map = BTreeMap::new();
        for i in 0..zip.len() {
            let mut file = zip.by_index(i).map_err(|e| e.to_string())?;
            let name = file.name().map_err(|e| e.to_string())?.to_string();
            let mut data = Vec::new();
            // a damaged part is compared by the bytes that could be read: both packages hold the same damage
            let _ = file.read_to_end(&mut data);
            map.entry(name).or_insert(data);
        }
        Ok(map)
    }
    let (a, b) = (parts(original)?, parts(result)?);
    let mut cmp = Comparison::default();
    for (name, data) in &a {
        match b.get(name) {
            Some(other) if other == data => cmp.same.push(name.clone()),
            Some(_) => cmp.changed.push(name.clone()),
            None => cmp.missing.push(name.clone()),
        }
    }
    for name in b.keys() {
        if !a.contains_key(name) {
            cmp.new.push(name.clone());
        }
    }
    Ok(cmp)
}

#[cfg(test)]
#[path = "patch_test.rs"]
mod patch_test;

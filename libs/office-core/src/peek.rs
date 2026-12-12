//! What the two first-look readers share: a zip opened without inflating it, and a smaller zip written from parts of it.
//!
//! `docx_peek` and `pptx_peek` read the first page or the first slides of a file without the rest. Each decides
//! which parts the first look needs and writes a package of its own from them. The parts it keeps are copied as they are stored
//! (compressed), so the copy costs no inflating. The package then goes to the full reader, which checks it as it checks any file.

use std::{
    collections::{HashMap, HashSet},
    io::{Cursor, Seek, Write},
};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

use crate::package::{part_cap, zip_refusal, Entry, Limits, Package, Refusal, OLE_MAGIC};

/// The most bytes of one part (the body of a document, the list of slides) the first look inflates.
pub const EASY_PART_BYTES: u64 = 4 << 20;

/// The most bytes an XML part may have to be copied into the package of the first look (styles, masters, themes).
pub const COPY_XML_BYTES: u64 = 8 << 20;

/// The most bytes a part that is not XML may have to be copied (a picture of a slide may have more, see `pptx_peek`).
pub const COPY_SMALL_BYTES: u64 = 1 << 20;

/// The most stored bytes the optional parts of a package of the first look may add up to.
pub const COPY_BUDGET: u64 = 32 << 20;

/// One entry of the zip, as its header says (the sizes are not trusted until the part is inflated).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    /// The size the header says the part inflates to.
    pub size: u64,
    /// The bytes the part takes in the zip.
    pub packed: u64,
    /// A folder entry.
    pub dir: bool,
}

/// A zip that is opened, listed and not inflated.
pub struct Source<'a> {
    pub zip: ZipArchive<Cursor<&'a [u8]>>,
    pub items: Vec<Item>,
    by_name: HashMap<String, usize>,
}

/// Opens the zip at `bytes` and lists its entries, under the same checks [`crate::package::open`] makes before it inflates anything:
/// an empty file, a file over the limit, an OLE container, no zip, too many entries, a part that says it is over the limit.
///
/// # Errors
/// The [`Refusal`] of the check that failed.
pub fn open<'a>(bytes: &'a [u8], limits: &Limits) -> Result<Source<'a>, Refusal> {
    if bytes.is_empty() {
        return Err(Refusal::Empty);
    }
    if bytes.len() as u64 > limits.max_file_bytes {
        return Err(Refusal::FileTooLarge { bytes: bytes.len() as u64, max: limits.max_file_bytes });
    }
    if bytes.starts_with(&OLE_MAGIC) {
        return Err(Refusal::OleContainer);
    }
    if !bytes.starts_with(b"PK") {
        return Err(Refusal::NotAZip);
    }
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|e| zip_refusal(&e))?;
    if zip.len() > limits.max_entries {
        return Err(Refusal::TooManyEntries { entries: zip.len(), max: limits.max_entries });
    }
    let mut items = Vec::with_capacity(zip.len());
    let mut by_name = HashMap::with_capacity(zip.len());
    for i in 0..zip.len() {
        let part = zip.by_index_raw(i).map_err(|e| zip_refusal(&e))?;
        let name = part.name().map_or_else(|_| String::from("?"), |n| n.to_string());
        let cap = part_cap(&name, limits);
        if part.size() > cap {
            return Err(Refusal::PartTooLarge { name, max: cap });
        }
        if !part.is_dir() {
            by_name.entry(name.clone()).or_insert(i);
        }
        items.push(Item { name, size: part.size(), packed: part.compressed_size(), dir: part.is_dir() });
    }
    Ok(Source { zip, items, by_name })
}

impl Source<'_> {
    /// The position of the part `name` in the zip; the first one when a hostile zip names two the same.
    #[must_use]
    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.by_name.get(name).copied()
    }

    /// The package as far as names and declared sizes tell it: enough to ask for its kind and its main part.
    #[must_use]
    pub fn package(&self) -> Package {
        Package {
            entries: self.items.iter().filter(|i| !i.dir).map(|i| Entry { name: i.name.clone(), bytes: i.size }).collect(),
            damaged: Vec::new(),
        }
    }
}

/// A zip written in memory: parts put by hand, parts copied from a [`Source`] without inflating them.
pub struct Writer {
    zip: ZipWriter<Cursor<Vec<u8>>>,
    names: HashSet<String>,
}

impl Writer {
    /// A zip with no entries.
    #[must_use]
    pub fn empty() -> Self {
        Self { zip: ZipWriter::new(Cursor::new(Vec::new())), names: HashSet::new() }
    }

    /// Writes a part of this name with these bytes (stored, not compressed: the parts are small and the file lives in memory).
    ///
    /// # Errors
    /// [`Refusal::Unreadable`] with the zip writer's text.
    pub fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), Refusal> {
        if !self.names.insert(name.to_string()) {
            return Ok(());
        }
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        self.zip.start_file(name, options).map_err(|e| Refusal::Unreadable(e.to_string()))?;
        self.zip.write_all(bytes).map_err(|e| Refusal::Unreadable(e.to_string()))
    }

    /// Copies the entry `index` of `source` with its stored bytes. An entry whose name is already written is left out.
    ///
    /// # Errors
    /// The refusal of the zip reader or writer.
    pub fn copy<R: std::io::Read + Seek>(&mut self, source: &mut ZipArchive<R>, index: usize, name: &str) -> Result<(), Refusal> {
        if !self.names.insert(name.to_string()) {
            return Ok(());
        }
        let file = source.by_index_raw(index).map_err(|e| zip_refusal(&e))?;
        self.zip.raw_copy_file(file).map_err(|e| Refusal::Unreadable(e.to_string()))
    }

    /// The finished zip.
    ///
    /// # Errors
    /// [`Refusal::Unreadable`] with the zip writer's text.
    pub fn finish(self) -> Result<Vec<u8>, Refusal> {
        self.zip.finish().map(Cursor::into_inner).map_err(|e| Refusal::Unreadable(e.to_string()))
    }
}

/// The name of an XML element without its prefix (`w:p` gives `p`).
#[must_use]
pub fn local_name(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, local)| local)
}

#[cfg(test)]
#[path = "peek_test.rs"]
mod peek_test;

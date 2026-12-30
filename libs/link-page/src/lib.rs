//! What the page behind a link does in the browser.
//!
//! There are two kinds of links. `https://open.azlin.io/l/<id>#<key>` belongs to a storage: [`visitor`] says what the
//! page asks and what it shows. `https://open.azlin.io/#m=<address>&k=<key>` belongs to a bucket of one's own, and has the
//! address of a sealed list in it ([`azlin_linkkit::page`]): [`files::List`] opens the list.
//!
//! [`files::File`] opens one file of either, piece by piece: it says which sealed bytes it needs, the page fetches them, and
//! it answers the plain ones. So a file of any size goes through a small memory, and every piece is checked before the page
//! sees it: a changed byte, a missing end or another file is an error.
//!
//! The page (`page/`) calls it through the C functions of [`abi`]. Nothing here goes to a network, and nothing here
//! says why a list does not open: the wrong key, a wrong password and a damaged list look the same.

use std::cell::{Cell, RefCell};

use azlin_linkkit::names;
use azul_crypto::hash::Blake3Hasher;
use azul_storage::crypto::{
    azl1::{ObjectSource, OpenObject},
    share::{ShareEntry, ShareManifest},
    CryptoError, FileKey, ShareKey,
};
use serde_json::json;
use zeroize::Zeroizing;

pub mod abi;
pub mod files;
pub mod visitor;

// The module imports nothing, so it has no random source either. A crate below it asks for one when it makes a new key for
// a map, which no page does. It would get an error, and no bytes that only look random.
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
getrandom::register_custom_getrandom!(no_random_bytes);

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
fn no_random_bytes(_: &mut [u8]) -> Result<(), getrandom::Error> {
    Err(getrandom::Error::UNSUPPORTED)
}

/// How many plain bytes one step of a [`Reading`] answers at most.
pub const PIECE: u64 = 4 << 20;
/// Up to this size the sealed object is asked for at once.
const WHOLE: u64 = 4 << 20;
/// The most files of a list: more than any link of ours has (`azcloud_kit::page_links::FILES_MAX`).
pub const FILES_MAX: usize = 10_000;

/// Why something does not open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The list does not open with this link, or this password.
    Closed,
    /// The bytes of a file are not those the list names.
    Changed,
    /// The browser gives no memory for the password.
    Memory,
    /// A newer program made the list, or a file of it.
    Newer,
}

/// The opened list of a link to a bucket with an object for each file (AZS1).
pub struct Opened {
    key: ShareKey,
    manifest: ShareManifest,
    /// The names of the files as the page shows them, in the order of the list.
    names: Vec<String>,
}

impl Opened {
    /// Opens the sealed list `list` with its key.
    ///
    /// # Errors
    ///
    /// [`Why::Closed`].
    pub fn new(key: &Zeroizing<[u8; 32]>, list: &[u8]) -> Result<Opened, Why> {
        let key = ShareKey::from_bytes(**key);
        let manifest = ShareManifest::open(list, &key).map_err(|_| Why::Closed)?;
        if manifest.entries.len() > FILES_MAX {
            return Err(Why::Closed);
        }
        let names = names::plain(manifest.entries.iter().map(|entry| entry.name.as_str()));
        Ok(Opened { key, manifest, names })
    }

    /// The list for the page, see [`files::List::to_json`].
    #[must_use]
    pub fn to_json(&self) -> String {
        let files: Vec<_> = self
            .manifest
            .entries
            .iter()
            .zip(&self.names)
            .map(|(entry, name)| json!({ "name": name, "size": entry.size }))
            .collect();
        json!({ "ends": self.manifest.expires, "files": files }).to_string()
    }

    /// Begins to read the file with the number `index`. `None` when there is none.
    #[must_use]
    pub fn read(&self, index: usize) -> Option<Reading> {
        let entry = self.manifest.entries.get(index)?;
        let file_key = self.key.unwrap_file_key(&entry.wrapped_key, &entry.object).ok()?;
        Some(Reading {
            entry: entry.clone(),
            file_key,
            object: None,
            fed: Fed { len: entry.stored_size, parts: RefCell::default(), missing: Cell::new(None) },
            fetched: None,
            at: 0,
            hash: Blake3Hasher::new(),
            over: false,
        })
    }
}

/// The parts of a sealed object that the page has fetched.
struct Fed {
    /// The bytes of the whole object, as the list says.
    len: u64,
    parts: RefCell<Vec<(u64, Vec<u8>)>>,
    missing: Cell<Option<(u64, u64)>>,
}

/// Why the object could not be read on.
enum Stop {
    /// Its bytes are not here yet: [`Fed::missing`] says which.
    Missing,
    Broken,
}

impl From<CryptoError> for Stop {
    fn from(_: CryptoError) -> Stop {
        Stop::Broken
    }
}

impl ObjectSource for Fed {
    type Error = Stop;

    fn read_at(&self, offset: u64, len: u64) -> Result<Vec<u8>, Stop> {
        let end = offset.checked_add(len).filter(|end| *end <= self.len).ok_or(Stop::Broken)?;
        for (from, bytes) in self.parts.borrow().iter() {
            let part = offset.checked_sub(*from).and_then(|at| usize::try_from(at).ok()).zip(usize::try_from(len).ok());
            if let Some(found) = part.and_then(|(at, len)| bytes.get(at..at.checked_add(len)?)) {
                return Ok(found.to_vec());
            }
        }
        // A small object at once: its head, its end and its middle would be three requests.
        self.missing.set(Some(if self.len <= WHOLE { (0, self.len) } else { (offset, end - offset) }));
        Err(Stop::Missing)
    }
}

/// What a [`Reading`] says next.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// It needs `len` bytes of the sealed object from `from` on: fetch them and [`Reading::feed`] them. A server that
    /// knows no ranges answers the whole object, which has `object` bytes and never more.
    Needs { from: u64, len: u64, object: u64 },
    /// The next bytes of the file.
    Bytes(Vec<u8>),
    /// The file is whole, and it is the one that the list names.
    Whole,
}

/// A file that is being read.
pub struct Reading {
    entry: ShareEntry,
    file_key: FileKey,
    object: Option<OpenObject>,
    fed: Fed,
    /// What was asked for last and has been handed over since.
    fetched: Option<(u64, u64)>,
    /// How many plain bytes were answered.
    at: u64,
    hash: Blake3Hasher,
    over: bool,
}

impl Reading {
    /// Where the sealed object downloads. `None` in a list that a bucket's owner made without addresses.
    #[must_use]
    pub fn address(&self) -> Option<&str> {
        self.entry.url.as_deref()
    }

    /// Hands over bytes of the sealed object, from the byte `from` on. More than was asked for is no harm.
    pub fn feed(&mut self, from: u64, bytes: Vec<u8>) {
        self.fetched = self.fed.missing.take();
        self.fed.parts.borrow_mut().push((from, bytes));
    }

    /// The next step.
    ///
    /// # Errors
    ///
    /// [`Why::Changed`]: what was fetched is not the file of the list. It stays so.
    pub fn step(&mut self) -> Result<Step, Why> {
        match self.go_on() {
            Ok(step) => Ok(step),
            // Asked for again right after it was handed over: a server that answers fewer bytes will do so for ever.
            Err(Stop::Missing) if self.fed.missing.get() == self.fetched => Err(Why::Changed),
            Err(Stop::Missing) => match self.fed.missing.get() {
                Some((from, len)) => Ok(Step::Needs { from, len, object: self.fed.len }),
                None => Err(Why::Changed),
            },
            Err(Stop::Broken) => Err(Why::Changed),
        }
    }

    fn go_on(&mut self) -> Result<Step, Stop> {
        if self.over {
            return Ok(Step::Whole);
        }
        let object = match self.object.take() {
            Some(object) => object,
            None => {
                let opened = OpenObject::open_expecting(&self.fed, &self.entry.object, &self.file_key, self.entry.stored_size)?;
                if opened.plaintext_size() != self.entry.size {
                    return Err(Stop::Broken);
                }
                opened
            }
        };
        let object = self.object.insert(object);
        if self.at < self.entry.size {
            let end = if object.transform().is_some() { self.entry.size } else { (self.at + PIECE).min(self.entry.size) };
            let bytes = object.read_range(&self.fed, self.at, end - 1)?;
            if bytes.len() as u64 != end - self.at {
                return Err(Stop::Broken);
            }
            // These pieces are done with: the next ones take their memory. Not the whole object, which a server
            // without ranges would send again for each piece.
            let object = self.fed.len;
            self.fed.parts.borrow_mut().retain(|(from, bytes)| *from == 0 && bytes.len() as u64 == object);
            self.fetched = None;
            self.at = end;
            self.hash.update(&bytes);
            return Ok(Step::Bytes(bytes));
        }
        self.fed.parts.borrow_mut().clear();
        self.over = true;
        if self.hash.snapshot() == self.entry.blake3 {
            Ok(Step::Whole)
        } else {
            self.over = false;
            Err(Stop::Broken)
        }
    }
}

/// The CRC-32 of `bytes`, going on from the one of the bytes before (0 at the beginning): what a zip file keeps of
/// each file in it.
#[must_use]
pub fn crc32(before: u32, bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0u32; 256];
        let mut n = 0;
        while n < 256 {
            let mut c = n as u32;
            let mut bit = 0;
            while bit < 8 {
                c = if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
                bit += 1;
            }
            table[n] = c;
            n += 1;
        }
        table
    };
    !bytes.iter().fold(!before, |c, byte| TABLE[((c ^ u32::from(*byte)) & 0xff) as usize] ^ (c >> 8))
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;

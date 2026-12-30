//! The files of a link, whichever way they are stored: what the page fetches next, and what comes out of it.
//!
//! A bucket of one's own has a sealed object for each file (AZL1), or packs with the pieces of many files (AZP2). A
//! storage has packs. The page asks a [`File`] for its next [`Step`] until it is [`Step::Whole`].

use std::sync::Arc;

use azlin_content::{
    pack::{PackGeometry, PackHeader},
    PackLen,
};
use azlin_linkkit::{
    list::{self, Need, NotRead, SharedList, Unreadable},
    page::{PageLink, PassError},
    unpack::Unpacker,
};
use serde_json::json;

use crate::{Opened, Reading, Why};

/// The list of a link to a bucket.
pub enum List {
    /// With an object for each file.
    Objects(Opened),
    /// With packs.
    Packs(Arc<SharedList>),
}

impl List {
    /// Opens the sealed list `sealed` with the link, and with the password when it has one.
    ///
    /// # Errors
    ///
    /// [`Why::Closed`], [`Why::Newer`], and [`Why::Memory`] for a password.
    pub fn open(link: &PageLink, password: Option<&str>, sealed: &[u8]) -> Result<List, Why> {
        let key = link.list_key(password).map_err(|e| match e {
            PassError::Crypto(_) => Why::Memory,
            PassError::Length | PassError::Record => Why::Closed,
        })?;
        let is_pack = PackLen::from_len(sealed.len()).is_some_and(|length| PackHeader::parse(sealed, length).is_ok());
        if !is_pack {
            return Opened::new(&key, sealed).map(List::Objects);
        }
        match SharedList::open_of_bucket(sealed, &key) {
            Ok(list) => Ok(List::Packs(Arc::new(list))),
            Err(NotRead::Closed) => Err(Why::Closed),
            Err(NotRead::Newer) => Err(Why::Newer),
        }
    }

    /// The list for the page: `{"ends": <secs> | null, "files": [{"name", "size"}]}`. The addresses in the bucket stay here.
    #[must_use]
    pub fn to_json(&self) -> String {
        match self {
            List::Objects(opened) => opened.to_json(),
            List::Packs(list) => json!({ "ends": null, "files": rows(list) }).to_string(),
        }
    }

    /// Begins to read the file with the number `index`. `None` when there is none.
    #[must_use]
    pub fn read(&self, index: usize) -> Option<File> {
        match self {
            List::Objects(opened) => opened.read(index).map(Box::new).map(File::Object),
            List::Packs(list) => File::of_packs(list, index),
        }
    }
}

/// The files of a list with packs, for the page.
pub(crate) fn rows(list: &SharedList) -> Vec<serde_json::Value> {
    list.files.iter().map(|file| json!({ "name": file.name, "size": file.size.get() })).collect()
}

/// What the page does next for a file.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// Fetch `len` bytes of the sealed object at `address`, from the byte `from` on, and [`File::feed`] them. A server that
    /// knows no ranges answers the whole object, which never has more than `object` bytes.
    Fetch { address: String, from: u64, len: u64, object: u64 },
    /// Ask the storage for this part of a pack ([`crate::visitor::Visitor::part`]), and [`File::feed`] it.
    Ask(Need),
    /// The next bytes of the file.
    Bytes(Vec<u8>),
    /// The file is whole, and it is the one that the list names.
    Whole,
}

/// A file that is being read.
pub enum File {
    /// It is one sealed object.
    Object(Box<Reading>),
    /// Its pieces lie in packs.
    Pieces(Pieces),
}

/// The pieces of a file, one after the other.
pub struct Pieces {
    reading: list::Reading,
    /// What was fetched for the next piece: from which byte of the pack on, and the bytes.
    fetched: Option<(u64, Vec<u8>)>,
    /// Why it is over. It stays so.
    over: Option<Why>,
}

impl File {
    /// Begins with the file number `index` of a list with packs.
    pub(crate) fn of_packs(list: &Arc<SharedList>, index: usize) -> Option<File> {
        let reading = list::Reading::new(Arc::clone(list), index)?;
        Some(File::Pieces(Pieces { reading, fetched: None, over: None }))
    }

    /// Hands over what was fetched, from the byte `from` of the object on. More than was asked for is no harm.
    pub fn feed(&mut self, from: u64, bytes: Vec<u8>) {
        match self {
            File::Object(reading) => reading.feed(from, bytes),
            File::Pieces(pieces) => pieces.fetched = Some((from, bytes)),
        }
    }

    /// The next step.
    ///
    /// # Errors
    ///
    /// [`Why::Changed`]: what was fetched is not the file of the list. [`Why::Newer`]: this page does not know the form in which the file is
    /// stored. It stays so.
    pub fn step(&mut self) -> Result<Step, Why> {
        match self {
            File::Object(reading) => match reading.step()? {
                crate::Step::Needs { from, len, object } => {
                    let address = reading.address().ok_or(Why::Changed)?.to_string();
                    Ok(Step::Fetch { address, from, len, object })
                }
                crate::Step::Bytes(bytes) => Ok(Step::Bytes(bytes)),
                crate::Step::Whole => Ok(Step::Whole),
            },
            File::Pieces(pieces) => {
                if let Some(why) = pieces.over {
                    return Err(why);
                }
                pieces.step().map_err(|why| {
                    let why = match why {
                        Unreadable::Changed => Why::Changed,
                        Unreadable::NotInThisProgram => Why::Newer,
                    };
                    *pieces.over.insert(why)
                })
            }
        }
    }
}

impl Pieces {
    fn step(&mut self) -> Result<Step, Unreadable> {
        // A photo comes back only as a whole: the pieces before the last one give no bytes.
        while let Some(need) = self.reading.needs() {
            let Some((from, bytes)) = self.fetched.take() else {
                return Ok(match self.reading.address() {
                    None => Step::Ask(need),
                    Some(address) => Step::Fetch {
                        address: address.to_string(),
                        from: need.from.into(),
                        len: need.length.into(),
                        object: PackGeometry::DEFAULT.hard_max.get().into(),
                    },
                });
            };
            let at = u64::from(need.from).checked_sub(from).and_then(|at| usize::try_from(at).ok());
            let end = at.and_then(|at| at.checked_add(usize::try_from(need.length).ok()?));
            let piece = at.zip(end).and_then(|(at, end)| bytes.get(at..end)).ok_or(Unreadable::Changed)?;
            // Nothing is noted on a disk: a browser has none for us.
            let mut plain = self.reading.give(piece, &Unpacker::default())?;
            if !plain.is_empty() {
                return Ok(Step::Bytes(std::mem::take(&mut *plain)));
            }
        }
        self.reading.end().map(|()| Step::Whole)
    }
}

#[cfg(test)]
#[path = "files_test.rs"]
mod files_test;

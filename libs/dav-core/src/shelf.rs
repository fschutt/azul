//! The local copy of one address book or calendar: a file for each entry, with the text the server has, the
//! text with the changes made here that wait to be sent, and the state of the sync beside them.
//!
//! ```text
//! <folder of the account>/<collection id>/state.json
//! <folder of the account>/<collection id>/items/<entry id>.json
//! ```
//!
//! The queue of what waits is not a second list: an entry waits when it has a text of its own (`mine`), or is
//! marked as deleted. One file is one entry, put in place in one step, so a crash or a power cut leaves the
//! entry before the change or after it and never a queue that says something else than the entries.
//!
//! An entry's id is made of its address. The same address is the same file: an entry fetched twice, or
//! sent and fetched, cannot stand here twice.
//!
//! Every change of an entry reads the file, changes it and writes it under a lock all programs of the user
//! share ([`Shelf::update`]): the window edits while the sync runs, and nobody writes an old copy back.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use azul_storage::{
    durable::{self, Mode},
    ids,
    lock::{HeldLock, LockDir, LockError},
};
use serde::{Deserialize, Serialize};

use crate::{
    card,
    client::Kind,
    event,
    limits::{ITEMS_MAX, RESOURCE_MAX},
    merge::{merge, same, Merged},
    url::Url,
};

/// The version of the files here.
const VERSION: u32 = 1;
/// How long a change waits for another program's.
const WAIT: Duration = Duration::from_secs(20);
/// The most bytes of one entry's file: the texts and what is around them, escaped.
const FILE_MAX: u64 = 14 * RESOURCE_MAX as u64;
/// The most bytes of the texts of one entry together: escaped, a control character is six bytes.
const TEXTS_MAX: usize = 2 * RESOURCE_MAX + RESOURCE_MAX / 4;
/// How many texts that were sent without an answer an entry remembers.
const SENT_KEPT: usize = 4;
/// How long a request without an answer may still arrive after the server was seen without it. The client gives up after
/// a minute and a half; in longer than a few minutes a person at another device can write the same words.
const LATE_SECS: u64 = 300;
/// How long a deletion the person took back is remembered, when the entry was not looked at again in between: longer than
/// any pause between two syncs. That somebody else deletes the entry in this time brings it back, which loses nothing.
const LATE_DELETION_SECS: u64 = 7 * 86_400;

/// Why the server does not take a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Refusal {
    /// No right to write there.
    ReadOnly,
    /// Too large, or the storage is full.
    Full,
    /// The server does not say more than no.
    NotTaken,
}

/// One entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    #[serde(default)]
    pub(crate) version: u32,
    /// Its address on the server.
    pub href: String,
    /// The version of `base`; `None` when the server has not said it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    /// The text the server has, as it was seen last; `None` for an entry it does not have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// The text with the changes of this device, which waits to be sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mine: Option<String>,
    /// Deleted here; the server is told next.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deleted: bool,
    /// The texts that were sent and never answered, the newest last. The server may have one of them, now or
    /// a moment later: seen there, it is this device's own change and nobody else's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sent: Vec<String>,
    /// The deletion was sent and never answered.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sent_deletion: bool,
    /// When the last request was sent (Unix time).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<u64>,
    /// The last request about the entry has no answer: the server is looked at before anything else is sent.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open: bool,
    /// Counts the changes made here: what was sent is compared with what is there when the answer comes.
    #[serde(default)]
    pub edit: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<Refusal>,
    /// This is this device's version of an entry that was changed on the server too; both were kept. The
    /// id of the other one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy_of: Option<String>,
}

impl Item {
    /// The entry as the server has it.
    #[must_use]
    pub fn from_server(url: &Url, etag: &str, text: &str) -> Item {
        Item {
            version: VERSION,
            href: url.to_string(),
            etag: Some(etag.to_string()),
            base: Some(text.to_string()),
            mine: None,
            deleted: false,
            sent: Vec::new(),
            sent_deletion: false,
            sent_at: None,
            open: false,
            edit: 0,
            refused: None,
            copy_of: None,
        }
    }

    /// An entry made here.
    #[must_use]
    pub fn made_here(url: &Url, text: &str) -> Item {
        Item { etag: None, base: None, mine: Some(text.to_string()), edit: 1, ..Item::from_server(url, "", "") }
    }

    /// The text to show: with the changes made here; `None` for a deleted entry. One the server does not let
    /// go of is shown again.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        if self.deleted && self.refused.is_none() {
            return None;
        }
        self.mine.as_deref().or(self.base.as_deref())
    }

    /// Whether something waits to be sent, or for an answer.
    #[must_use]
    pub fn waits(&self) -> bool {
        self.deleted || self.mine.is_some() || self.open
    }

    /// `text` (a deletion: `None`) is sent now: from here on the server may have it.
    pub fn sending(&mut self, text: Option<&str>) {
        self.open = true;
        self.sent_at = Some(azul_storage::time::now_unix());
        self.sent_deletion |= text.is_none();
        if let Some(text) = text {
            self.sent.retain(|sent| sent != text);
            self.sent.push(text.to_string());
            let kept = |item: &Item| [&item.base, &item.mine].into_iter().flatten().chain(&item.sent).map(String::len).sum::<usize>();
            while self.sent.len() > SENT_KEPT || (!self.sent.is_empty() && kept(self) > TEXTS_MAX) {
                self.sent.remove(0);
            }
        }
    }

    /// Nothing that was sent is on its way any more.
    pub fn settled(&mut self) {
        self.open = false;
        self.sent_deletion = false;
        self.sent.clear();
        self.sent_at = None;
    }

    /// Whether the last request was sent less than `secs` ago.
    fn is_late(&self, secs: u64) -> bool {
        self.sent_at.is_some_and(|at| azul_storage::time::now_unix().saturating_sub(at) < secs)
    }

    /// Whether what was sent cannot arrive any more.
    #[must_use]
    pub fn sent_long_ago(&self) -> bool {
        !self.is_late(LATE_SECS)
    }

    /// Whether the entry was deleted here, and the deletion may still arrive though the person took it back.
    #[must_use]
    pub fn deletion_on_its_way(&self) -> bool {
        self.sent_deletion && (self.open || self.is_late(LATE_DELETION_SECS))
    }

    /// What was sent and may still be found on the server as this device's own: all of it while nobody has
    /// looked since, and for some minutes after that. Later the same words are somebody else's.
    #[must_use]
    pub fn on_its_way(&self) -> &[String] {
        if self.open || self.is_late(LATE_SECS) || self.base.is_none() {
            &self.sent
        } else {
            &[]
        }
    }

    /// Its address.
    #[must_use]
    pub fn url(&self) -> Option<Url> {
        Url::parse(&self.href).ok()
    }
}

/// How far the sync of a collection is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub(crate) version: u32,
    /// All up to here is in the entries' files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ctag: Option<String>,
    /// Entries the server named and did not hand out: asked for again with the next sync.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub owed: BTreeSet<String>,
    /// Entries nobody here can use (too large, no text) with the version that was looked at.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub unusable: BTreeMap<String, String>,
}

/// Why the local copy cannot be changed.
#[derive(Debug)]
pub enum ShelfError {
    Io(io::Error),
    /// Another program holds it.
    Busy,
    /// The entry is not there (any more).
    Missing,
    /// The change cannot be made: the words of who makes it.
    Edit(String),
}

impl std::fmt::Display for ShelfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ShelfError::Io(e) => e.fmt(f),
            ShelfError::Busy => f.write_str("another program is changing the same entries"),
            ShelfError::Missing => f.write_str("the entry is not there any more"),
            ShelfError::Edit(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for ShelfError {}

impl From<io::Error> for ShelfError {
    fn from(e: io::Error) -> ShelfError {
        ShelfError::Io(e)
    }
}

impl From<LockError> for ShelfError {
    fn from(e: LockError) -> ShelfError {
        if e.is_busy() {
            ShelfError::Busy
        } else {
            ShelfError::Io(io::Error::other(e.to_string()))
        }
    }
}

/// 128 bits of the SHA-256 of `parts`, as a version 4 UUID.
#[must_use]
pub fn uuid_of(parts: &[&str]) -> String {
    let mut bytes: Vec<&[u8]> = Vec::with_capacity(parts.len() * 2);
    for part in parts {
        bytes.push(part.as_bytes());
        bytes.push(b"\0");
    }
    let hash = azul_crypto::hash::sha256_parts(&bytes);
    let word = |at: usize| hash[at..at + 8].iter().fold(0_u64, |n, b| (n << 8) | u64::from(*b));
    ids::uuid_from_words(word(0), word(8))
}

/// The id of the entry at `url`.
#[must_use]
pub fn id_of(url: &Url) -> String {
    uuid_of(&[&url.origin(), &url.key()])
}

/// A file of the shelf; `None` when there is none.
fn read_file<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    let size = match std::fs::metadata(path) {
        Ok(meta) => meta.len(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if size > FILE_MAX {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "the file is too large"));
    }
    let bytes = std::fs::read(path)?;
    serde_json::from_slice(&bytes).map(Some).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

fn write_file<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    if bytes.len() as u64 > FILE_MAX {
        // never a file that cannot be read again
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "the entry is too large"));
    }
    durable::replace(path, &bytes, Mode::Private)
}

/// The local copy of one collection.
#[derive(Debug, Clone)]
pub struct Shelf {
    dir: PathBuf,
    locks: LockDir,
    pub kind: Kind,
}

/// What became of a change the person saved ([`Shelf::save`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Saved {
    /// It is in the entry.
    Done,
    /// The entry was changed on the server in the same place meanwhile: the person's version is an entry of
    /// its own, with this id.
    Beside(String),
    /// The entry was deleted on the server meanwhile: it is a new one, with this id.
    Again(String),
}

/// The right to change entries, for as long as the lock is held ([`Shelf::at_once`]).
pub struct Writer<'a> {
    shelf: &'a Shelf,
}

impl Writer<'_> {
    /// The entry `id` as it is now.
    ///
    /// # Errors
    ///
    /// As [`Shelf::read`].
    pub fn read(&self, id: &str) -> io::Result<Option<Item>> {
        self.shelf.read(id)
    }

    /// Puts `item` in place, or takes the entry away; one that is the same already is not written.
    ///
    /// # Errors
    ///
    /// The file cannot be read or written.
    pub fn write(&self, id: &str, item: Option<&Item>) -> io::Result<()> {
        let path = self.shelf.file(id)?;
        if self.shelf.read(id)?.as_ref() == item {
            return Ok(());
        }
        match item {
            Some(item) => write_file(&path, item),
            None => match std::fs::remove_file(&path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
        }
    }
}

/// Everything on a shelf.
#[derive(Debug, Clone, Default)]
pub struct Loaded {
    pub items: BTreeMap<String, Item>,
    /// Files that cannot be read (a disk fault, a newer program): left alone.
    pub broken: BTreeSet<String>,
}

impl Shelf {
    /// The shelf of the collection `collection` in the account's folder.
    #[must_use]
    pub fn new(account_dir: &Path, collection: &str, kind: Kind) -> Shelf {
        let dir = account_dir.join(collection);
        Shelf { locks: LockDir::new(dir.join("locks")), dir, kind }
    }

    /// Its folder.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn items_dir(&self) -> PathBuf {
        self.dir.join("items")
    }

    fn file(&self, id: &str) -> io::Result<PathBuf> {
        // an id names a file: nothing but a UUID gets here
        if ids::is_uuid(id) {
            Ok(self.items_dir().join(format!("{id}.json")))
        } else {
            Err(io::Error::new(io::ErrorKind::InvalidInput, "not an entry's id"))
        }
    }

    /// Holds the shelf for one change.
    fn lock(&self) -> Result<HeldLock, ShelfError> {
        Ok(self.locks.lock_best_effort("items", WAIT)?)
    }

    /// Holds the shelf for a whole sync: one program syncs a collection at a time.
    ///
    /// # Errors
    ///
    /// [`ShelfError::Busy`] when another one does.
    pub fn lock_sync(&self) -> Result<HeldLock, ShelfError> {
        Ok(self.locks.lock_best_effort("sync", Duration::ZERO)?)
    }

    /// The entries.
    ///
    /// # Errors
    ///
    /// The folder cannot be read.
    pub fn load(&self) -> io::Result<Loaded> {
        let mut out = Loaded::default();
        let entries = match std::fs::read_dir(self.items_dir()) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(e),
        };
        for entry in entries.take(ITEMS_MAX * 2) {
            let name = entry?.file_name().to_string_lossy().into_owned();
            let Some(id) = name.strip_suffix(".json").filter(|id| ids::is_uuid(id)) else { continue };
            match self.read(id) {
                Ok(Some(item)) => {
                    out.items.insert(id.to_string(), item);
                }
                Ok(None) => {}
                Err(_) => {
                    out.broken.insert(id.to_string());
                }
            }
        }
        Ok(out)
    }

    /// One entry; `None` when there is none.
    ///
    /// # Errors
    ///
    /// The file cannot be read, or a newer program wrote it.
    pub fn read(&self, id: &str) -> io::Result<Option<Item>> {
        let item: Option<Item> = read_file(&self.file(id)?)?;
        match item {
            Some(item) if item.version > VERSION => Err(io::Error::new(io::ErrorKind::Unsupported, "written by a newer version")),
            item => Ok(item),
        }
    }

    /// Changes entries: `work` reads and writes them while nobody else does.
    ///
    /// # Errors
    ///
    /// What `work` returns, or a lock that is held too long.
    pub fn at_once<T>(&self, work: impl FnOnce(&Writer<'_>) -> Result<T, ShelfError>) -> Result<T, ShelfError> {
        let _held = self.lock()?;
        work(&Writer { shelf: self })
    }

    /// Changes one entry: `change` gets it as it is on disk now and says what it is from now on (`None`: no
    /// entry). What is written is what is returned. An entry that stays the same is not written.
    ///
    /// # Errors
    ///
    /// What `change` returns, a lock that is held too long, a file that cannot be read or written.
    pub fn update(&self, id: &str, change: impl FnOnce(Option<Item>) -> Result<Option<Item>, ShelfError>) -> Result<Option<Item>, ShelfError> {
        self.at_once(|writer| {
            let new = change(self.read(id)?)?;
            writer.write(id, new.as_ref())?;
            Ok(new)
        })
    }

    /// The state of the sync; a missing or unreadable one is that of a first sync (which compares all).
    #[must_use]
    pub fn state(&self) -> State {
        match read_file::<State>(&self.dir.join("state.json")) {
            Ok(Some(state)) if state.version <= VERSION => state,
            _ => State::default(),
        }
    }

    /// Puts the file of an entry that cannot be read aside, into the folder `broken`, so that the entry is
    /// fetched anew. The file of a newer program stays where it is: `false`.
    ///
    /// # Errors
    ///
    /// The file cannot be moved.
    pub fn set_aside(&self, id: &str) -> Result<bool, ShelfError> {
        self.at_once(|shelf| match shelf.read(id) {
            Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                let to = self.dir.join("broken");
                durable::create_private_dirs(&to)?;
                std::fs::rename(self.file(id)?, to.join(format!("{id}-{}.json", azul_storage::time::now_unix())))?;
                Ok(true)
            }
            Err(e) if e.kind() == io::ErrorKind::Unsupported => Ok(false),
            Err(e) => Err(e.into()),
            Ok(_) => Ok(true),
        })
    }

    /// Keeps the state of the sync.
    ///
    /// # Errors
    ///
    /// The file cannot be written.
    pub fn save_state(&self, state: &State) -> io::Result<()> {
        write_file(&self.dir.join("state.json"), &State { version: VERSION, ..state.clone() })
    }

    /// Takes every entry and the state away: the collection is not wanted on this device any more.
    ///
    /// # Errors
    ///
    /// A file cannot be removed.
    pub fn clear(&self) -> io::Result<()> {
        let gone = |r: io::Result<()>| match r {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
        // the state first: a copy without its entries is compared anew
        gone(std::fs::remove_file(self.dir.join("state.json")))?;
        // those that were set aside hold the person's words too
        for folder in [self.items_dir(), self.dir.join("broken")] {
            let entries = match std::fs::read_dir(folder) {
                Ok(entries) => entries,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            for entry in entries {
                let path = entry?.path();
                if path.extension().is_some_and(|e| e == "json") {
                    gone(std::fs::remove_file(path))?;
                }
            }
        }
        Ok(())
    }

    // ---- the changes of the person ----

    /// A new entry with the text `text` in the collection at `collection`; its id. It waits to be sent.
    ///
    /// # Errors
    ///
    /// It cannot be written.
    pub fn add(&self, collection: &Url, text: &str) -> Result<String, ShelfError> {
        // The name is new, whatever the UID is: another entry's name is never taken.
        let url = collection.entry(&format!("{}{}", ids::new_uuid(), self.kind.suffix()));
        let id = id_of(&url);
        self.update(&id, |old| {
            if old.is_some() {
                return Err(ShelfError::Busy);
            }
            Ok(Some(Item::made_here(&url, text)))
        })?;
        Ok(id)
    }

    /// Changes the text of the entry `id` with `edit`, which gets it as it is now (a sync may have brought a
    /// new one). It waits to be sent.
    ///
    /// # Errors
    ///
    /// The entry is gone, `edit` cannot change it, or it cannot be written.
    pub fn change(&self, id: &str, edit: impl FnOnce(&str) -> Result<String, String>) -> Result<Item, ShelfError> {
        let changed = self.update(id, |old| {
            let mut item = old.ok_or(ShelfError::Missing)?;
            let text = edit(item.text().ok_or(ShelfError::Missing)?).map_err(ShelfError::Edit)?;
            if item.text() == Some(text.as_str()) && !item.deleted {
                return Ok(Some(item));
            }
            // back to what the server has: nothing waits
            item.mine = (item.base.as_deref() != Some(text.as_str())).then_some(text);
            item.deleted = false;
            item.edit += 1;
            item.refused = None;
            Ok(Some(item))
        })?;
        changed.ok_or(ShelfError::Missing)
    }

    /// The entry kept beside another one when both sides changed the same thing: its id, its address, its
    /// text. Its name is made of the other one's address and of what it says: made twice, it is one entry.
    #[must_use]
    pub fn beside(&self, collection: &Url, href: &str, mine: &str, copy_title: &dyn Fn(&str) -> String) -> (String, Url, String) {
        let name = uuid_of(&["beside", href, mine]);
        let text = match self.kind {
            Kind::Contacts => card::with_uid(mine, &name),
            Kind::Events => event::copy(mine, &name, copy_title),
        };
        // A text nobody can read cannot get another UID: it is kept as it is.
        let text = text.unwrap_or_else(|_| mine.to_string());
        let url = collection.entry(&format!("{name}{}", self.kind.suffix()));
        (id_of(&url), url, text)
    }

    /// Saves what the person made (`edited`) of the entry `id` as it was when it was opened (`seen`). A sync
    /// may have brought another version meanwhile: the two are put together, or both are kept.
    ///
    /// # Errors
    ///
    /// It cannot be written.
    pub fn save(&self, collection: &Url, id: &str, seen: &str, edited: &str, copy_title: &dyn Fn(&str) -> String) -> Result<Saved, ShelfError> {
        self.at_once(|shelf| {
            let new = |url: &Url, text: &str| -> Result<String, ShelfError> {
                let id = id_of(url);
                if shelf.read(&id)?.is_none() {
                    shelf.write(&id, Some(&Item::made_here(url, text)))?;
                }
                Ok(id)
            };
            let Some(mut item) = shelf.read(id)?.filter(|item| item.text().is_some()) else {
                // Gone meanwhile, and changed here: the change wins.
                let url = collection.entry(&format!("{}{}", ids::new_uuid(), self.kind.suffix()));
                return Ok(Saved::Again(new(&url, edited)?));
            };
            let now = item.text().unwrap_or_default().to_string();
            let (text, saved) = if now == seen {
                (edited.to_string(), Saved::Done)
            } else {
                match merge(Some(seen), edited, &now) {
                    Merged::Theirs => return Ok(Saved::Done),
                    Merged::Both(both) => (both, Saved::Done),
                    Merged::Conflict => {
                        let (_, url, words) = self.beside(collection, &item.href, edited, copy_title);
                        return Ok(Saved::Beside(new(&url, &words)?));
                    }
                }
            };
            if text == now && !item.deleted {
                return Ok(saved);
            }
            // back to what the server has: nothing waits
            item.mine = (item.base.as_deref() != Some(text.as_str())).then_some(text);
            item.deleted = false;
            item.edit += 1;
            item.refused = None;
            shelf.write(id, Some(&item))?;
            Ok(saved)
        })
    }

    /// Deletes the entry `id` when it still says what the person saw (`seen`); `false`, and it stays, when a
    /// sync brought another version meanwhile.
    ///
    /// # Errors
    ///
    /// It cannot be written.
    pub fn delete_seen(&self, id: &str, seen: &str) -> Result<bool, ShelfError> {
        let mut done = true;
        self.update(id, |old| {
            Ok(old.and_then(|item| {
                if item.text().is_some_and(|now| !same(now, seen)) {
                    done = false;
                    return Some(item);
                }
                Shelf::without(item)
            }))
        })?;
        Ok(done)
    }

    /// The entry after its deletion here: marked, or no entry when the server never got it.
    fn without(mut item: Item) -> Option<Item> {
        if item.base.is_none() && item.sent.is_empty() {
            return None;
        }
        item.deleted = true;
        item.edit += 1;
        item.refused = None;
        Some(item)
    }

    /// Deletes the entry `id`; the server is told with the next sync. One the server never got goes at once.
    ///
    /// # Errors
    ///
    /// It cannot be written.
    pub fn delete(&self, id: &str) -> Result<(), ShelfError> {
        self.update(id, |old| Ok(old.and_then(Shelf::without)))?;
        Ok(())
    }

    /// Takes a deletion back that is not sent yet (Undo); `false` when it is too late.
    ///
    /// # Errors
    ///
    /// It cannot be written.
    pub fn undelete(&self, id: &str) -> Result<bool, ShelfError> {
        let item = self.update(id, |old| {
            Ok(old.map(|mut item| {
                if item.deleted {
                    item.deleted = false;
                    item.edit += 1;
                }
                item
            }))
        })?;
        Ok(item.is_some())
    }

    /// Drops the waiting change of `id` and goes back to what the server has: after a refusal.
    ///
    /// # Errors
    ///
    /// It cannot be written.
    pub fn discard(&self, id: &str) -> Result<(), ShelfError> {
        self.update(id, |old| {
            Ok(old.and_then(|mut item| {
                item.base.as_ref()?;
                item.settled();
                item.mine = None;
                item.deleted = false;
                item.refused = None;
                item.edit += 1;
                Some(item)
            }))
        })?;
        Ok(())
    }

    /// How many entries wait to be sent, and how many of them the server refused.
    ///
    /// # Errors
    ///
    /// The folder cannot be read.
    pub fn waiting(&self) -> io::Result<(usize, usize)> {
        let loaded = self.load()?;
        let waiting = loaded.items.values().filter(|i| i.waits()).count();
        let refused = loaded.items.values().filter(|i| i.waits() && i.refused.is_some()).count();
        Ok((waiting, refused))
    }
}

#[cfg(test)]
#[path = "shelf_test.rs"]
mod shelf_test;

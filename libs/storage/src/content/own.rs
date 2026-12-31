//! The packs of a drive in a bucket or a folder of the user.
//!
//! A pack is one object, `s/<space>/p/<two digits>/<id>`, the same name that an Azlin storage gives it. The name comes from the bytes, so storing a pack a
//! second time changes nothing.
//!
//! The keys lie in the drive itself, in the note `.azlin/chunks/keys`, which is sealed like the names of the files. The first ones are made from the key of
//! the drive. So two computers that write the first file of a new drive in the same second have the same keys, and neither has to begin again.
//!
//! Example: Anna changes the key of her drive because a laptop was stolen. The first entry after that adds a line to the note, and new packs are sealed with
//! the new key. The key for the names of the chunks stays, so her files are not uploaded again.

use std::{fmt::Write as _, ops::Range, sync::Arc};

use azlin_content::{
    index::{EntryAt, PackChange, Safe},
    pack::{pack_id, storage_key, SealKey, SealedPack},
    prune::{Became, Listed, Takes},
    KChunk, PackId, PackLen, PackName, PackSummary,
};
use azlin_keys::{Epoch, Secret, SpaceId, UnixTime};
use zeroize::Zeroizing;

use super::{
    inner,
    places::{self, OnTop, State, Step},
    ContentKeys, Judges, PackShelf, KEYS,
};
use crate::{
    crypto::{from_hex, DriveKey, KeyId},
    encrypted::NameIndex,
    ByteRange, Drive, DriveError, ListRequest,
};

const SPACE: &str = "azlin 2026-12 space of a drive v1";
const CHUNK: &str = "azlin 2026-12 chunk key of a drive v1";
const SEAL: &str = "azlin 2026-12 seal key of a drive v1";

/// The first line of the note with the keys.
const FIRST_LINE: &str = "azlin-chunk-keys 1";
const FIRST_WORD: &str = "azlin-chunk-keys ";

/// The packs of a drive in a bucket or a folder of the user.
pub struct OwnShelf {
    bucket: Arc<dyn Drive>,
    key: DriveKey,
}

impl OwnShelf {
    #[must_use]
    pub fn new(bucket: Arc<dyn Drive>, key: DriveKey) -> OwnShelf {
        OwnShelf { bucket, key }
    }

    fn note_of(&self, there: Option<&[u8]>) -> Result<(Note, Seals), DriveError> {
        match there {
            None => Ok((Note::first(&self.key), Seals::New)),
            Some(there) => {
                let mut note = Note::read(there)?;
                let seals = note.sealed_from_now_on_with(&self.key)?;
                Ok((note, seals))
            }
        }
    }
}

/// Whether the note has to be written again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Seals {
    /// Its last line belongs to the key that the drive has now.
    AsBefore,
    New,
}

/// The keys of the chunks, as they lie in the drive.
struct Note {
    space: SpaceId,
    chunk: Secret<32>,
    /// The oldest one first.
    seals: Vec<Line>,
}

/// A key for the lists of the packs.
struct Line {
    epoch: Epoch,
    /// The key of the drive from which it was made.
    of: KeyId,
    key: Secret<32>,
}

impl Note {
    fn first(key: &DriveKey) -> Note {
        let mut space = [0; SpaceId::LEN];
        for (to, from) in space.iter_mut().zip(key.derive(SPACE).iter()) {
            *to = *from;
        }
        Note {
            space: SpaceId::from_bytes(space),
            chunk: Secret::from_bytes(*key.derive(CHUNK)),
            seals: vec![Line::of(key, Epoch::FIRST)],
        }
    }

    /// Adds a line when the drive has got another key since the last one.
    fn sealed_from_now_on_with(&mut self, key: &DriveKey) -> Result<Seals, DriveError> {
        let last = self.seals.last().ok_or_else(|| damaged("it has no key for packs"))?;
        if last.of == key.id() {
            return Ok(Seals::AsBefore);
        }
        let next = last.epoch.next().ok_or_else(|| damaged("its numbers are used up"))?;
        self.seals.push(Line::of(key, next));
        Ok(Seals::New)
    }

    fn read(bytes: &[u8]) -> Result<Note, DriveError> {
        let text = std::str::from_utf8(bytes).map_err(|_| damaged("it is no text"))?;
        let mut lines = text.lines();
        match lines.next() {
            Some(FIRST_LINE) => {}
            Some(other) if other.starts_with(FIRST_WORD) => {
                return Err(DriveError::Unsupported(String::from(
                    "a newer version of the app has written the keys of this drive's files: update this app",
                )));
            }
            Some(_) | None => return Err(damaged("its first line is another one")),
        }
        let space = lines.next().and_then(|line| line.strip_prefix("space "));
        let space = space.and_then(|id| id.parse().ok()).ok_or_else(|| damaged("the line of the space"))?;
        let chunk = lines.next().and_then(|line| line.strip_prefix("chunk "));
        let chunk = chunk.and_then(secret).ok_or_else(|| damaged("the line of the chunks"))?;
        let mut seals: Vec<Line> = Vec::new();
        for line in lines {
            let line = Line::read(line).ok_or_else(|| damaged("a line of a key for packs"))?;
            if seals.last().is_some_and(|before| before.epoch >= line.epoch) {
                return Err(damaged("its keys are not in order"));
            }
            seals.push(line);
        }
        if seals.is_empty() {
            return Err(damaged("it has no key for packs"));
        }
        Ok(Note { space, chunk, seals })
    }

    fn text(&self) -> Zeroizing<String> {
        // Room for everything at once: a text that grows leaves its first half in freed memory.
        let mut text = Zeroizing::new(String::with_capacity(256 + self.seals.len() * 128));
        text.push_str(FIRST_LINE);
        text.push_str("\nspace ");
        // drop: writing into a String cannot fail
        let _ = write!(text, "{}", self.space);
        text.push_str("\nchunk ");
        push_hex(&mut text, self.chunk.expose());
        for seal in &self.seals {
            // drop: writing into a String cannot fail
            let _ = write!(text, "\nseal {} {} ", seal.epoch, seal.of);
            push_hex(&mut text, seal.key.expose());
        }
        text.push('\n');
        text
    }

    fn keys(self) -> Result<ContentKeys, DriveError> {
        let newest_first = self.seals.into_iter().rev().map(|seal| SealKey {
            epoch: seal.epoch,
            key: seal.key,
        });
        ContentKeys::new(self.space, KChunk::from_secret(self.chunk), newest_first.collect())
    }

    /// Both notes together: every key that one of them has. `self` wins where both have another key for the same number.
    fn joined(mut self, other: Note) -> Result<Note, DriveError> {
        if self.space != other.space || !self.chunk.ct_eq(&other.chunk) {
            return Err(DriveError::Protocol(String::from(
                "the two states of this drive have other keys for the chunks of their files, so they cannot be joined",
            )));
        }
        for line in other.seals {
            if self.seals.iter().all(|seal| seal.epoch != line.epoch) {
                self.seals.push(line);
            }
        }
        self.seals.sort_by_key(|seal| seal.epoch);
        Ok(self)
    }
}

/// The keys note of two states of a drive that went on apart. `theirs` wins where both have another key for the same number.
///
/// # Errors
///
/// One of them cannot be read, or their chunks have other names.
pub(super) fn joined(theirs: &[u8], ours: &[u8]) -> Result<Vec<u8>, DriveError> {
    if theirs == ours {
        return Ok(theirs.to_vec());
    }
    let joined = Note::read(theirs)?.joined(Note::read(ours)?)?;
    Ok(joined.text().as_bytes().to_vec())
}

/// The space of the drive, from its note.
pub(super) fn space_of(note: &[u8]) -> Result<SpaceId, DriveError> {
    Note::read(note).map(|note| note.space)
}

/// Writes the note with the keys when the drive gets the key `new` in the place of `old`, also for a drive that has no file in chunks yet.
///
/// Example: Anna changes the key of her drive at home. Her laptop is on a train, still has the old key, and writes the first file in chunks. Both computers
/// must have made the same keys for the chunks, or their two states could never be joined. So the note is written here, and its first keys come from the old
/// key of the drive.
///
/// # Errors
///
/// The index's.
pub(crate) fn carry_over(index: &dyn NameIndex, old: &DriveKey, new: &DriveKey) -> Result<(), DriveError> {
    match index.chunks() {
        Some(places) => places.apply_with(Vec::new(), &mut CarryOver { old, new }).map(|_| ()),
        None => Ok(()),
    }
}

struct CarryOver<'a> {
    old: &'a DriveKey,
    new: &'a DriveKey,
}

impl OnTop for CarryOver<'_> {
    fn knows(&self) -> Option<&str> {
        None
    }

    fn on_top_of(&mut self, there: State, _at: EntryAt) -> Result<Step, DriveError> {
        let files = there.files.ok_or_else(|| inner("the index of the chunks", "it was not given"))?;
        let mut note = match files.get(KEYS) {
            Some(note) => Note::read(note)?,
            None => Note::first(self.old),
        };
        Ok(Step::Write(match note.sealed_from_now_on_with(self.new)? {
            Seals::AsBefore => Vec::new(),
            Seals::New => vec![places::Note {
                path: places::in_chunks(KEYS),
                bytes: Some(note.text().as_bytes().to_vec()),
            }],
        }))
    }
}

impl Line {
    fn of(key: &DriveKey, epoch: Epoch) -> Line {
        Line {
            epoch,
            of: key.id(),
            key: Secret::from_bytes(*key.derive(SEAL)),
        }
    }

    fn read(line: &str) -> Option<Line> {
        let mut words = line.strip_prefix("seal ")?.split(' ');
        let (epoch, of, key) = (words.next()?, words.next()?, words.next()?);
        if words.next().is_some() {
            return None;
        }
        Some(Line {
            epoch: epoch.parse().ok()?,
            of: KeyId::from_hex(of)?,
            key: secret(key)?,
        })
    }
}

fn secret(hex: &str) -> Option<Secret<32>> {
    let bytes = Zeroizing::new(from_hex(hex)?);
    Secret::from_slice(&bytes)
}

fn push_hex(text: &mut String, bytes: &[u8]) {
    for byte in bytes {
        // drop: writing into a String cannot fail
        let _ = write!(text, "{byte:02x}");
    }
}

fn damaged(what: &str) -> DriveError {
    DriveError::Corrupt {
        key: places::in_chunks(KEYS),
        reason: format!("the note with the keys: {what}"),
    }
}

/// The bucket has answered that it took the pack, or that it has it.
struct InTheBucket {
    space: SpaceId,
    pack: PackId,
}

impl Safe for InTheBucket {
    fn space(&self) -> SpaceId {
        self.space
    }

    fn pack(&self) -> PackId {
        self.pack
    }
}

/// The folder of the packs in a bucket.
pub(crate) const PACKS: &str = "s/";

fn folder(space: SpaceId) -> String {
    format!("{PACKS}{space}/p/")
}

/// Whether an object with this name is a pack, and no file that somebody has put into the bucket.
pub(crate) fn is_pack(key: &str) -> bool {
    let space = key.strip_prefix(PACKS).and_then(|rest| rest.split_once('/')).and_then(|(space, _)| space.parse().ok());
    space.is_some_and(|space| name_at(&folder(space), key).is_some())
}

/// Whether this is the folder of a space with packs: `s/`, 32 hex digits, and `/`.
pub(crate) fn is_folder_of_packs(name: &str) -> bool {
    let space = name.strip_prefix(PACKS).and_then(|rest| rest.strip_suffix('/'));
    space.is_some_and(|space| space.parse::<SpaceId>().is_ok())
}

/// The name of a pack from its place in the bucket. Only the first half of the name stands there, and the second half stays empty: an order to delete goes
/// by the first half.
fn name_at(folder: &str, key: &str) -> Option<PackName> {
    let (digits, id) = key.strip_prefix(folder)?.split_once('/')?;
    let id: PackId = id.parse().ok()?;
    let [first, ..] = *id.as_bytes();
    if digits != format!("{first:02x}") {
        return None;
    }
    let mut name = [0; PackName::LEN];
    for (to, from) in name.iter_mut().zip(id.as_bytes()) {
        *to = *from;
    }
    Some(PackName::from_bytes(name))
}

impl PackShelf for OwnShelf {
    fn keys(&self, note: Option<&[u8]>) -> Result<ContentKeys, DriveError> {
        self.note_of(note)?.0.keys()
    }

    fn note(&self, there: Option<&[u8]>) -> Result<Option<Vec<u8>>, DriveError> {
        let (note, seals) = self.note_of(there)?;
        Ok(match seals {
            Seals::AsBefore => None,
            Seals::New => Some(note.text().as_bytes().to_vec()),
        })
    }

    fn store(&self, space: SpaceId, pack: &SealedPack) -> Result<Box<dyn Safe + Send>, DriveError> {
        let id = pack.id();
        self.bucket.put(&storage_key(&space, &id), pack.bytes())?;
        Ok(Box::new(InTheBucket { space, pack: id }))
    }

    fn stored_before(&self, space: SpaceId, pack: &PackSummary) -> Result<Option<Box<dyn Safe + Send>>, DriveError> {
        match self.bucket.head(&storage_key(&space, &pack.id)) {
            Ok(there) if there.size == u64::from(pack.len.get()) => Ok(Some(Box::new(InTheBucket { space, pack: pack.id }))),
            // Another length: it is stored again.
            Ok(_) | Err(DriveError::NotFound { .. }) => Ok(None),
            Err(why) => Err(why),
        }
    }

    fn read(&self, space: SpaceId, pack: PackId, part: Range<u64>) -> Result<Vec<u8>, DriveError> {
        let key = storage_key(&space, &pack);
        let Some(last) = part.end.checked_sub(1).filter(|last| *last >= part.start) else {
            return Err(DriveError::InvalidRange { key });
        };
        let bytes = self.bucket.get_range(&key, ByteRange::new(part.start, Some(last)))?;
        if bytes.len() as u64 == part.end - part.start {
            Ok(bytes)
        } else {
            Err(DriveError::Corrupt {
                key,
                reason: String::from("the pack is shorter than the index says"),
            })
        }
    }

    /// A bucket counts nothing.
    fn goes_with_the_entry(&self, _change: &PackChange) -> Result<(), DriveError> {
        Ok(())
    }

    fn takes(&self) -> Result<Takes, DriveError> {
        Ok(Takes::Everything)
    }

    fn judge(&self) -> Judges {
        Judges::Nobody
    }

    fn listed(&self, space: SpaceId) -> Result<Vec<Listed>, DriveError> {
        let folder = folder(space);
        let mut request = ListRequest::recursive(&folder);
        let mut packs = Vec::new();
        loop {
            let page = self.bucket.list(&request)?;
            for object in &page.objects {
                // An object without a time, or that is no pack, is left alone.
                let (Some(name), Some(since), Some(len)) =
                    (name_at(&folder, &object.key), object.modified, u32::try_from(object.size).ok().map(PackLen::new))
                else {
                    continue;
                };
                packs.push(Listed {
                    name,
                    since: UnixTime::from_secs(since),
                    len,
                });
            }
            match page.next {
                Some(next) => request = request.with_continuation(next),
                None => return Ok(packs),
            }
        }
    }

    fn delete(&self, space: SpaceId, packs: &[PackName]) -> Option<Vec<Became>> {
        let became = packs.iter().map(|name| match self.bucket.delete(&storage_key(&space, &pack_id(name))) {
            Ok(()) => Became::Gone,
            Err(DriveError::NotFound { .. }) => Became::NotThere,
            Err(_) => Became::Stays,
        });
        Some(became.collect())
    }
}

#[cfg(test)]
#[path = "own_test.rs"]
mod tests;

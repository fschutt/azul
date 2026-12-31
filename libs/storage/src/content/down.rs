//! Reads files that lie in chunks.
//!
//! A pointer says in which pack a chunk was when the file was saved. A cleaning may have moved it since, so the index of the chunks is asked first. Chunks
//! that lie side by side in a pack come with one request.
//!
//! When the bytes at a place are not the chunk, the next place is tried: another copy, then the newest state of the index, then the place in the pointer. So
//! a pack that a broken disk or a member with bad intentions has spoiled does no harm as long as there is another one. What was opened is noted, and the
//! device relies on it when it stores a file with the same chunk.

use std::{
    collections::{BTreeMap, VecDeque},
    io::{self, Read},
    ops::Range,
    sync::{Arc, Mutex, PoisonError},
};

use azlin_compress::Limits;
use azlin_content::{
    index::ChunkLoc,
    pointer::{ChunkList, TransformRef},
    ChunkId, ChunkRef,
};
use azul_crypto::{ct::ct_eq, hash::Blake3Hasher};
use zeroize::Zeroizing;

use super::{inner, lists, places::Look, whole, ChunkedFile, ContentStore, Opened, Seen, Wanted};
use crate::{crypto::ObjectId, DriveError};

/// So many requests of one read are on their way at once.
const AT_ONCE: usize = 4;
/// Chunks of one pack come together when at most so many other bytes lie between them.
const GAP: u64 = 64 << 10;
/// The longest request.
const LONGEST: u64 = 16 << 20;
/// So much of a file is in memory at once, beside what the caller gets.
const WINDOW: u64 = 32 << 20;
/// A reader fetches so much ahead.
const AHEAD: u64 = 8 << 20;

/// The opened chunks of the last reads take at most so much memory.
const KEPT: usize = 16 << 20;
/// A file that was changed as a whole is kept up to this length, so that several reads of its parts do not undo the change each time.
const KEPT_WHOLE: usize = 32 << 20;
/// So many lists of long files are kept.
const KEPT_LISTS: usize = 4;

type Plain = Arc<Zeroizing<Vec<u8>>>;

/// What was read last.
#[derive(Default)]
pub(super) struct Cache {
    chunks: VecDeque<(ChunkId, Plain)>,
    bytes: usize,
    lists: VecDeque<([u8; 32], Arc<Vec<ChunkRef>>)>,
    whole: Option<(ObjectId, Plain)>,
}

impl Cache {
    fn chunk(&self, id: &ChunkId) -> Option<Plain> {
        self.chunks.iter().find(|(there, _)| there == id).map(|(_, plain)| Arc::clone(plain))
    }

    fn keep(&mut self, id: ChunkId, plain: &Plain) {
        if self.chunk(&id).is_some() {
            return;
        }
        self.bytes += plain.len();
        self.chunks.push_back((id, Arc::clone(plain)));
        while self.bytes > KEPT {
            let Some((_, oldest)) = self.chunks.pop_front() else { break };
            self.bytes = self.bytes.saturating_sub(oldest.len());
        }
    }
}

/// The chunks of a file in their order.
enum Pieces {
    Inline(Arc<ChunkedFile>),
    List(Arc<Vec<ChunkRef>>),
}

impl Pieces {
    fn all(&self) -> &[ChunkRef] {
        match self {
            Pieces::Inline(file) => match &file.pointer().chunks {
                ChunkList::Inline(chunks) => chunks,
                ChunkList::Object(_) => &[],
            },
            Pieces::List(list) => list,
        }
    }

    /// The chunks from the one with this byte on, up to the one that has the byte before `end`, and where the first one begins.
    fn of(&self, range: &Range<u64>) -> (&[ChunkRef], u64) {
        let all = self.all();
        let (mut at, mut first, mut begins, mut last) = (0, None, 0, 0);
        for (nth, piece) in all.iter().enumerate() {
            let next = at + u64::from(piece.raw_len.get());
            if next > range.start && at < range.end {
                if first.is_none() {
                    (first, begins) = (Some(nth), at);
                }
                last = nth + 1;
            }
            at = next;
        }
        let pieces = first.and_then(|first| all.get(first..last)).unwrap_or(&[]);
        (pieces, begins)
    }
}

/// Divides the chunks into parts of about `size` bytes.
fn windows(pieces: &[ChunkRef], size: u64) -> Vec<&[ChunkRef]> {
    let mut windows = Vec::new();
    let (mut from, mut bytes) = (0, 0);
    for (nth, piece) in pieces.iter().enumerate() {
        let len = u64::from(piece.raw_len.get());
        if nth > from && bytes + len > size {
            windows.extend(pieces.get(from..nth));
            (from, bytes) = (nth, 0);
        }
        bytes += len;
    }
    windows.extend(pieces.get(from..).filter(|rest| !rest.is_empty()));
    windows
}

/// Chunks that come with one request.
struct Request<'a> {
    place: Range<u64>,
    chunks: Vec<(&'a ChunkRef, ChunkLoc)>,
}

fn range_of(place: &ChunkLoc) -> Range<u64> {
    let start = u64::from(place.offset.get());
    start..start + u64::from(place.stored_len.get())
}

fn own_place(piece: &ChunkRef) -> ChunkLoc {
    ChunkLoc {
        pack: piece.pack,
        offset: piece.offset,
        stored_len: piece.stored_len,
    }
}

fn wanted(piece: &ChunkRef) -> Wanted<'_> {
    Wanted {
        full: &piece.full,
        raw_len: piece.raw_len,
    }
}

/// Puts chunks that lie near each other in a pack into one request.
fn requests<'a>(mut chunks: Vec<(&'a ChunkRef, ChunkLoc)>) -> Vec<Request<'a>> {
    chunks.sort_by_key(|(_, place)| (place.pack, place.offset));
    let mut requests: Vec<Request<'a>> = Vec::new();
    for (piece, place) in chunks {
        let range = range_of(&place);
        let near = requests.last_mut().filter(|request| {
            request.chunks.last().is_some_and(|(_, before)| before.pack == place.pack)
                && range.start <= request.place.end.saturating_add(GAP)
                && range.end.max(request.place.end) - request.place.start <= LONGEST
        });
        match near {
            Some(request) => {
                request.place.end = request.place.end.max(range.end);
                request.chunks.push((piece, place));
            }
            None => requests.push(Request {
                place: range,
                chunks: vec![(piece, place)],
            }),
        }
    }
    requests
}

/// What a request has brought: the chunks that opened, and those that did not.
struct Brought<'a> {
    plain: Vec<(ChunkId, Plain)>,
    not_there: Vec<(&'a ChunkRef, ChunkLoc)>,
}

impl ContentStore {
    /// The bytes `range` of a file. The caller has checked that the file has them.
    pub(crate) fn read_range(&self, path: &str, file: &Arc<ChunkedFile>, range: Range<u64>) -> Result<Vec<u8>, DriveError> {
        if let Some(how) = &file.pointer().transform {
            let whole = self.undone(path, file, how)?;
            let part = usize::try_from(range.start).ok().zip(usize::try_from(range.end).ok());
            let part = part.and_then(|(start, end)| whole.get(start..end));
            return part.map(<[u8]>::to_vec).ok_or_else(|| DriveError::InvalidRange { key: path.to_string() });
        }
        let pieces = self.pieces(path, file)?;
        let (pieces, mut at) = pieces.of(&range);
        let mut bytes = Vec::with_capacity(usize::try_from(range.end - range.start).unwrap_or(0));
        for window in windows(pieces, WINDOW) {
            for plain in self.chunks(path, window)? {
                let end = at + plain.len() as u64;
                let from = range.start.saturating_sub(at);
                let to = range.end.min(end) - at;
                let part = usize::try_from(from).ok().zip(usize::try_from(to).ok());
                bytes.extend_from_slice(part.and_then(|(from, to)| plain.get(from..to)).unwrap_or(&[]));
                at = end;
            }
        }
        if bytes.len() as u64 == range.end - range.start {
            Ok(bytes)
        } else {
            Err(another_length(path))
        }
    }

    /// All bytes of a file, compared with the BLAKE3 of its pointer.
    pub(crate) fn read_whole(&self, path: &str, file: &Arc<ChunkedFile>) -> Result<Vec<u8>, DriveError> {
        if let Some(how) = &file.pointer().transform {
            return self.undone(path, file, how).map(|whole| whole.to_vec());
        }
        let bytes = Zeroizing::new(self.read_range(path, file, 0..file.size())?);
        let mut hash = Blake3Hasher::new();
        hash.update(&bytes);
        is_the_file(path, file, &hash)?;
        let mut bytes = bytes;
        Ok(std::mem::take(&mut *bytes))
    }

    /// A reader for a file that does not fit into memory. Its last read fails when the bytes are not those of the pointer.
    pub(crate) fn reader(&self, path: &str, file: &Arc<ChunkedFile>) -> Reader<'_> {
        Reader {
            store: self,
            path: path.to_string(),
            file: Arc::clone(file),
            pieces: None,
            next: 0,
            ready: VecDeque::new(),
            at: 0,
            hash: Blake3Hasher::new(),
            is_checked: false,
        }
    }

    /// The file behind a stream that was changed as a whole.
    fn undone(&self, path: &str, file: &Arc<ChunkedFile>, how: &TransformRef) -> Result<Plain, DriveError> {
        if let Some((id, whole)) = &self.cache().whole {
            if *id == file.id() {
                return Ok(Arc::clone(whole));
            }
        }
        // Such a file was in memory as a whole when it was written, and its stream is about as long.
        if how.out_len.get().max(file.size()) > Limits::default().max_transform_input.saturating_mul(2) {
            return Err(DriveError::Unsupported(format!("\"{path}\": it is too long for the way in which it was made smaller")));
        }
        let pieces = self.pieces(path, file)?;
        let mut stream = Zeroizing::new(Vec::with_capacity(usize::try_from(how.out_len.get()).unwrap_or(0)));
        for window in windows(pieces.all(), WINDOW) {
            for plain in self.chunks(path, window)? {
                stream.extend_from_slice(&plain);
            }
        }
        let whole = whole::undo(how, &stream, file.size(), path)?;
        let mut hash = Blake3Hasher::new();
        hash.update(&whole);
        is_the_file(path, file, &hash)?;
        let whole = Arc::new(whole);
        if whole.len() <= KEPT_WHOLE {
            self.cache().whole = Some((file.id(), Arc::clone(&whole)));
        }
        Ok(whole)
    }

    fn pieces(&self, path: &str, file: &Arc<ChunkedFile>) -> Result<Pieces, DriveError> {
        let list = match &file.pointer().chunks {
            ChunkList::Inline(_) => return Ok(Pieces::Inline(Arc::clone(file))),
            ChunkList::Object(list) => list,
        };
        let known = self.cache().lists.iter().find(|(name, _)| *name == list.name).map(|(_, list)| Arc::clone(list));
        if let Some(known) = known {
            return Ok(Pieces::List(known));
        }
        let bytes = self.places()?.list(&list.name)?.ok_or_else(|| DriveError::Corrupt {
            key: path.to_string(),
            reason: String::from("the list of its chunks is not in the drive"),
        })?;
        let space = self.opened(Look::Here)?.keys.space();
        let pieces = Arc::new(lists::read(&bytes, list, space, path)?);
        let mut cache = self.cache();
        cache.lists.truncate(KEPT_LISTS - 1);
        cache.lists.push_front((list.name, Arc::clone(&pieces)));
        Ok(Pieces::List(pieces))
    }

    /// The chunks that a pointer names, in one list. It is what a link and the cleaning need of a file.
    pub fn chunks_of(&self, path: &str, file: &Arc<ChunkedFile>) -> Result<Vec<ChunkRef>, DriveError> {
        let pieces = self.pieces(path, file)?;
        Ok(pieces.all().iter().map(ChunkRef::duplicate).collect())
    }

    /// The opened chunks, in the order of `pieces`.
    fn chunks(&self, path: &str, pieces: &[ChunkRef]) -> Result<Vec<Plain>, DriveError> {
        let opened = self.opened(Look::Here)?;
        let mut found: BTreeMap<ChunkId, Plain> = BTreeMap::new();
        let mut missing: BTreeMap<ChunkId, (&ChunkRef, ChunkLoc)> = BTreeMap::new();
        {
            let cache = self.cache();
            for piece in pieces {
                let id = piece.id();
                match cache.chunk(&id) {
                    Some(plain) => {
                        found.insert(id, plain);
                    }
                    None => {
                        let place = opened.index.place_of(piece).unwrap_or_else(|| own_place(piece));
                        missing.insert(id, (piece, place));
                    }
                }
            }
        }
        if !missing.is_empty() {
            let brought = self.bring(&opened, requests(missing.into_values().collect()))?;
            let mut new = brought.plain;
            for (piece, place) in brought.not_there {
                new.push((piece.id(), self.elsewhere(path, &opened, piece, place)?));
            }
            let mut cache = self.cache();
            for (id, plain) in new {
                cache.keep(id, &plain);
                found.insert(id, plain);
            }
        }
        let plain = pieces.iter().map(|piece| found.get(&piece.id()).map(Arc::clone));
        plain.collect::<Option<Vec<Plain>>>().ok_or_else(|| inner("a chunk", "it was not read"))
    }

    /// Sends the requests, some at a time.
    fn bring<'a>(&self, opened: &Opened, requests: Vec<Request<'a>>) -> Result<Brought<'a>, DriveError> {
        let mut all = Brought {
            plain: Vec::new(),
            not_there: Vec::new(),
        };
        let threads = AT_ONCE.min(requests.len());
        if threads <= 1 {
            for request in requests {
                all.take(self.ask(opened, request)?);
            }
            return Ok(all);
        }
        let waiting = Mutex::new(requests);
        let answers = Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| loop {
                    let next = waiting.lock().unwrap_or_else(PoisonError::into_inner).pop();
                    let Some(request) = next else { break };
                    let answer = self.ask(opened, request);
                    let failed = answer.is_err();
                    answers.lock().unwrap_or_else(PoisonError::into_inner).push(answer);
                    if failed {
                        // The read fails as a whole, so the others need not be asked any more.
                        waiting.lock().unwrap_or_else(PoisonError::into_inner).clear();
                        break;
                    }
                });
            }
        });
        for answer in answers.into_inner().unwrap_or_else(PoisonError::into_inner) {
            all.take(answer?);
        }
        Ok(all)
    }

    fn ask<'a>(&self, opened: &Opened, request: Request<'a>) -> Result<Brought<'a>, DriveError> {
        let mut brought = Brought {
            plain: Vec::new(),
            not_there: Vec::new(),
        };
        let Some(pack) = request.chunks.first().map(|(_, place)| place.pack) else { return Ok(brought) };
        let space = opened.keys.space();
        let start = request.place.start;
        let bytes = match self.shelf.read(space, pack, request.place) {
            Ok(bytes) => bytes,
            // The pack is not there any more, or it is shorter: each chunk is looked for on its own.
            Err(DriveError::NotFound { .. } | DriveError::InvalidRange { .. } | DriveError::Corrupt { .. }) => {
                brought.not_there = request.chunks;
                return Ok(brought);
            }
            Err(why) => return Err(why),
        };
        let mut seen = Seen::new(space);
        for (piece, place) in request.chunks {
            let range = range_of(&place);
            let part = usize::try_from(range.start - start).ok().zip(usize::try_from(range.end - start).ok());
            let sealed = part.and_then(|(from, to)| bytes.get(from..to)).unwrap_or(&[]);
            match seen.open(&opened.keys, wanted(piece), &place, sealed) {
                Ok(plain) => brought.plain.push((piece.id(), Arc::new(plain))),
                Err(_) => brought.not_there.push((piece, place)),
            }
        }
        seen.note(self);
        Ok(brought)
    }

    /// Looks for a chunk that was not at `tried`.
    fn elsewhere(&self, path: &str, opened: &Opened, piece: &ChunkRef, tried: ChunkLoc) -> Result<Plain, DriveError> {
        let id = piece.id();
        let mut tried = vec![tried];
        let mut last = String::from("a part of it is not in the storage");
        for look in [None, Some(Look::Fresh)] {
            let newer = look.map(|look| self.opened(look)).transpose()?;
            let index = newer.as_deref().map_or(&opened.index, |opened| &opened.index);
            let mut places: Vec<ChunkLoc> = index.places(&id).collect();
            if look.is_some() {
                places.push(own_place(piece));
            }
            for place in places {
                if tried.contains(&place) {
                    continue;
                }
                tried.push(place);
                let sealed = match self.sealed(opened.keys.space(), &place) {
                    Ok(sealed) => sealed,
                    Err(DriveError::NotFound { .. } | DriveError::InvalidRange { .. }) => continue,
                    Err(DriveError::Corrupt { reason, .. }) => {
                        last = reason;
                        continue;
                    }
                    Err(why) => return Err(why),
                };
                let mut seen = Seen::new(opened.keys.space());
                match seen.open(&opened.keys, wanted(piece), &place, &sealed) {
                    Ok(plain) => {
                        seen.note(self);
                        return Ok(Arc::new(plain));
                    }
                    Err(why) => last = format!("a part of it does not open: {why}"),
                }
            }
        }
        Err(DriveError::Corrupt {
            key: path.to_string(),
            reason: last,
        })
    }
}

impl<'a> Brought<'a> {
    fn take(&mut self, more: Brought<'a>) {
        self.plain.extend(more.plain);
        self.not_there.extend(more.not_there);
    }
}

fn another_length(path: &str) -> DriveError {
    DriveError::Corrupt {
        key: path.to_string(),
        reason: String::from("its chunks have another length than its pointer says"),
    }
}

fn is_the_file(path: &str, file: &ChunkedFile, hash: &Blake3Hasher) -> Result<(), DriveError> {
    if ct_eq(&hash.snapshot(), &file.blake3()) {
        Ok(())
    } else {
        Err(DriveError::Corrupt {
            key: path.to_string(),
            reason: String::from("its bytes do not match the hash in its pointer"),
        })
    }
}

/// Reads a file from its start to its end.
pub struct Reader<'a> {
    store: &'a ContentStore,
    path: String,
    file: Arc<ChunkedFile>,
    /// `None` before the first read.
    pieces: Option<Pieces>,
    /// The next chunk to fetch.
    next: usize,
    ready: VecDeque<Plain>,
    /// How much of the first one in `ready` is read.
    at: usize,
    hash: Blake3Hasher,
    is_checked: bool,
}

impl Reader<'_> {
    /// Fetches the next chunks. `false`: there are no more.
    fn more(&mut self) -> Result<bool, DriveError> {
        if let Some(how) = &self.file.pointer().transform {
            if self.next > 0 || self.file.size() == 0 {
                return Ok(false);
            }
            let whole = self.store.undone(&self.path, &self.file, how)?;
            self.next = 1;
            self.ready.push_back(whole);
            return Ok(true);
        }
        if self.pieces.is_none() {
            self.pieces = Some(self.store.pieces(&self.path, &self.file)?);
        }
        let left = self.pieces.as_ref().and_then(|pieces| pieces.all().get(self.next..)).unwrap_or(&[]);
        let Some(window) = windows(left, AHEAD).first().copied() else { return Ok(false) };
        let plain = self.store.chunks(&self.path, window)?;
        self.next += plain.len();
        self.ready.extend(plain);
        Ok(true)
    }
}

impl Read for Reader<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        loop {
            if let Some(plain) = self.ready.front() {
                let rest = plain.get(self.at..).unwrap_or(&[]);
                if !rest.is_empty() {
                    let len = rest.len().min(out.len());
                    if let (Some(to), Some(from)) = (out.get_mut(..len), rest.get(..len)) {
                        to.copy_from_slice(from);
                        self.hash.update(from);
                    }
                    self.at += len;
                    return Ok(len);
                }
                self.ready.pop_front();
                self.at = 0;
                continue;
            }
            if !self.more().map_err(io::Error::other)? {
                if !self.is_checked {
                    is_the_file(&self.path, &self.file, &self.hash).map_err(io::Error::other)?;
                    self.is_checked = true;
                }
                return Ok(0);
            }
        }
    }
}

#[cfg(test)]
#[path = "down_test.rs"]
mod tests;

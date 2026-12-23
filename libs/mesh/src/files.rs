//! Large files between servers, in pieces of 1 MiB. A [`Sheet`] says the digest of each piece, and the id of a file is the digest of its sheet; so
//! every piece is judged alone, comes from any server that has it, and what is here already is not fetched again after a break. No file is held in memory whole.
//!
//! - The server that gives: a [`Shelf`] with the files it has, and with the ones it is still getting: twenty servers that want the same file get it from each other.
//! - The server that takes: [`Getting`] is the file that comes, and a [`Source`] for each server that is asked decides what to ask it next. It knows no
//!   socket: `net` and `open` put its questions.
//!
//! The id says that a file came as it was meant. Whether it is meant to be here says the program, by a signature of its own.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use crate::{digest, hex, record::Reply, unhex, Digest, Id};

/// The bytes of a piece.
pub const PIECE: usize = 1024 * 1024;
/// The most pieces of a file: 64 GiB.
pub const MOST_PIECES: usize = 64 * 1024;
/// The most bytes of a sheet.
pub const MOST_SHEET: usize = 8 + MOST_PIECES * 48;
/// How long to wait before a server that has nothing new is asked again.
const REST: Duration = Duration::from_millis(200);
/// How often in a row a server may fail before it is asked no more for this file.
const MOST_FAILURES: u32 = 3;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn piece_digest(bytes: &[u8]) -> Digest {
    digest("azlin-mesh-piece-1", bytes)
}

/// Reads until `into` is full or the file ends.
fn fill(from: &mut impl Read, into: &mut [u8]) -> io::Result<usize> {
    let mut count = 0;
    while count < into.len() {
        match from.read(&mut into[count..]) {
            Ok(0) => break,
            Ok(read) => count += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(count)
}

/// What a file consists of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sheet {
    size: u64,
    pieces: Vec<Digest>,
}

impl Sheet {
    /// Reads a file and makes its sheet.
    ///
    /// # Errors
    ///
    /// The error of the disk, or a file of more than [`MOST_PIECES`].
    pub fn of(file: &mut impl Read) -> io::Result<Sheet> {
        let (mut size, mut pieces, mut bytes) = (0, Vec::new(), vec![0u8; PIECE]);
        loop {
            let count = fill(file, &mut bytes)?;
            if count == 0 {
                return Ok(Sheet { size, pieces });
            }
            if pieces.len() == MOST_PIECES {
                return Err(io::Error::new(io::ErrorKind::FileTooLarge, "the file is too large to be handed to another server"));
            }
            size += count as u64;
            pieces.push(piece_digest(&bytes[..count]));
        }
    }

    #[must_use]
    pub const fn size(&self) -> u64 {
        self.size
    }

    /// Which file this is.
    #[must_use]
    pub fn id(&self) -> Digest {
        digest("azlin-mesh-file-1", &self.bytes())
    }

    #[must_use]
    pub fn bytes(&self) -> Vec<u8> {
        let mut bytes = self.size.to_be_bytes().to_vec();
        self.pieces.iter().for_each(|piece| bytes.extend_from_slice(piece));
        bytes
    }

    /// The sheet of the file `id`; `None` for bytes that are not.
    #[must_use]
    pub fn read(id: &Digest, bytes: &[u8]) -> Option<Sheet> {
        if digest("azlin-mesh-file-1", bytes) != *id || bytes.len() > MOST_SHEET {
            return None;
        }
        let (size, pieces) = bytes.split_first_chunk::<8>()?;
        let sheet = Sheet { size: u64::from_be_bytes(*size), pieces: pieces.chunks(48).map(|piece| piece.try_into().ok()).collect::<Option<_>>()? };
        (sheet.size.div_ceil(PIECE as u64) == sheet.pieces.len() as u64).then_some(sheet)
    }

    /// The bytes of the piece `number`.
    fn length(&self, number: usize) -> usize {
        let from = number as u64 * PIECE as u64;
        usize::try_from(self.size.saturating_sub(from)).unwrap_or(PIECE).min(PIECE)
    }

    fn is_piece(&self, number: usize, bytes: &[u8]) -> bool {
        self.pieces.get(number).is_some_and(|piece| bytes.len() == self.length(number) && piece_digest(bytes) == *piece)
    }
}

/// How a piece of a file that comes stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Piece {
    Missing,
    /// A server was asked for it.
    OnItsWay,
    Here,
}

#[derive(Debug)]
struct Coming {
    file: File,
    pieces: Vec<Piece>,
}

/// A file that is being fetched. What came is kept beside its place, checked, and used again when the program was stopped in between.
#[derive(Debug)]
pub struct Getting {
    sheet: Sheet,
    to: PathBuf,
    part: PathBuf,
    /// Where this server begins, so that the servers that fetch at the same time have different pieces for each other.
    first: usize,
    coming: Mutex<Coming>,
}

impl Getting {
    /// Begins or goes on with the file of `sheet`, which gets the name `to` when it is whole. The folder of `to` is there and belongs to the program. `own` is the
    /// id of this server.
    ///
    /// # Errors
    ///
    /// The error of the disk.
    pub fn new(sheet: Sheet, to: &Path, own: &Id) -> io::Result<Getting> {
        let id = sheet.id();
        let mut part = to.as_os_str().to_os_string();
        part.push(format!(".{}.part", hex(&id[..8])));
        let part = PathBuf::from(part);
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&part)?;
        // What is there from before counts when it is right.
        let mut pieces = Vec::with_capacity(sheet.pieces.len());
        let mut bytes = vec![0u8; PIECE];
        let there = file.metadata()?.len();
        for number in 0..sheet.pieces.len() {
            let is_here = (number as u64) * (PIECE as u64) < there && {
                file.seek(SeekFrom::Start(number as u64 * PIECE as u64))?;
                let count = fill(&mut file, &mut bytes[..sheet.length(number)])?;
                sheet.is_piece(number, &bytes[..count])
            };
            pieces.push(if is_here { Piece::Here } else { Piece::Missing });
        }
        file.set_len(sheet.size)?;
        let start = digest("azlin-mesh-first-1", &[own.bytes().as_slice(), &id].concat());
        let first = usize::from(u16::from_be_bytes([start[0], start[1]])) % sheet.pieces.len().max(1);
        Ok(Getting { sheet, to: to.to_path_buf(), part, first, coming: Mutex::new(Coming { file, pieces }) })
    }

    #[must_use]
    pub fn sheet(&self) -> &Sheet {
        &self.sheet
    }

    /// The bytes that are here, for a person who waits.
    #[must_use]
    pub fn bytes_here(&self) -> u64 {
        lock(&self.coming).pieces.iter().enumerate().filter(|(_, piece)| **piece == Piece::Here).map(|(number, _)| self.sheet.length(number) as u64).sum()
    }

    #[must_use]
    pub fn is_whole(&self) -> bool {
        lock(&self.coming).pieces.iter().all(|piece| *piece == Piece::Here)
    }

    /// A piece that is missing and that the asked server has; it is on its way then.
    fn choose(&self, has: &dyn Fn(usize) -> bool) -> Option<usize> {
        let pieces = &mut lock(&self.coming).pieces;
        let count = pieces.len();
        let number = (0..count).map(|step| (self.first + step) % count).find(|number| pieces[*number] == Piece::Missing && has(*number))?;
        pieces[number] = Piece::OnItsWay;
        Some(number)
    }

    /// The piece does not come from the server that was asked.
    fn give_back(&self, number: usize) {
        let pieces = &mut lock(&self.coming).pieces;
        if pieces[number] == Piece::OnItsWay {
            pieces[number] = Piece::Missing;
        }
    }

    /// Writes a piece when it is the right one; whether it was.
    fn take(&self, number: usize, bytes: &[u8]) -> io::Result<bool> {
        if !self.sheet.is_piece(number, bytes) {
            return Ok(false);
        }
        let mut coming = lock(&self.coming);
        coming.file.seek(SeekFrom::Start(number as u64 * PIECE as u64))?;
        coming.file.write_all(bytes)?;
        coming.pieces[number] = Piece::Here;
        Ok(true)
    }

    fn piece(&self, number: usize) -> io::Result<Option<Vec<u8>>> {
        let mut coming = lock(&self.coming);
        if coming.pieces.get(number) != Some(&Piece::Here) {
            return Ok(None);
        }
        read_piece(&mut coming.file, &self.sheet, number)
    }

    /// Gives the whole file its name.
    ///
    /// # Errors
    ///
    /// The error of the disk, or `NotFound` when pieces are missing; then it can be gone on with.
    pub fn finish(&self) -> io::Result<()> {
        if !self.is_whole() {
            return Err(io::Error::new(io::ErrorKind::NotFound, "pieces of the file are missing"));
        }
        lock(&self.coming).file.sync_all()?;
        fs::rename(&self.part, &self.to)?;
        #[cfg(unix)]
        if let Some(folder) = self.to.parent().filter(|folder| !folder.as_os_str().is_empty()) {
            File::open(folder)?.sync_all()?;
        }
        Ok(())
    }

    /// Throws away what came: nobody wants the file any more.
    ///
    /// # Errors
    ///
    /// The error of the disk.
    pub fn drop_part(&self) -> io::Result<()> {
        match fs::remove_file(&self.part) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

fn read_piece(file: &mut File, sheet: &Sheet, number: usize) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = vec![0u8; sheet.length(number)];
    file.seek(SeekFrom::Start(number as u64 * PIECE as u64))?;
    let count = fill(file, &mut bytes)?;
    Ok((count == bytes.len()).then_some(bytes))
}

/// The first word of the questions about files.
pub static WORD: &str = "mesh-file";

/// The question for the sheet of a file. The answer is `sheet` with the sheet, or `none`.
#[must_use]
pub fn ask_sheet(id: &Digest) -> Vec<u8> {
    format!("{WORD} sheet {}", hex(id)).into_bytes()
}

fn ask_has(id: &Digest) -> Vec<u8> {
    format!("{WORD} has {}", hex(id)).into_bytes()
}

fn ask_piece(id: &Digest, number: usize) -> Vec<u8> {
    format!("{WORD} piece {} {number}", hex(id)).into_bytes()
}

/// The sheet in the answer to [`ask_sheet`].
#[must_use]
pub fn sheet_in(id: &Digest, answer: &Reply) -> Option<Sheet> {
    (answer.first == b"sheet").then(|| Sheet::read(id, &answer.body)).flatten()
}

/// What to do next with one server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Put this question to it; the body of the answer has at most [`Step::MOST`] bytes. Then [`Source::next`] with the answer.
    Ask(Vec<u8>),
    /// Wait this long, then [`Source::next`] without an answer.
    Wait(Duration),
    /// All pieces are here.
    Whole,
    /// This server is of no use for the file any more.
    Leave(String),
}

impl Step {
    pub const MOST: usize = PIECE;
}

/// What was asked last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asked {
    Nothing,
    Has,
    Piece(usize),
}

/// One server from which a file comes. Several can be asked for the same [`Getting`] at the same time.
#[derive(Debug)]
pub struct Source {
    getting: Arc<Getting>,
    id: Digest,
    /// The pieces it has, one bit each; everything when it has the whole file.
    has: Option<Vec<u8>>,
    has_all: bool,
    asked: Asked,
    failures: u32,
}

impl Source {
    #[must_use]
    pub fn new(getting: Arc<Getting>) -> Source {
        let id = getting.sheet.id();
        Source { getting, id, has: None, has_all: false, asked: Asked::Nothing, failures: 0 }
    }

    /// The answer to the last question came, or a failure instead of it (`None` after a wait and at the start): what next?
    ///
    /// # Errors
    ///
    /// The error of this server's own disk.
    pub fn next(&mut self, answer: Option<Result<Reply, String>>) -> io::Result<Step> {
        let asked = std::mem::replace(&mut self.asked, Asked::Nothing);
        let failure = match (asked, answer) {
            (Asked::Has, Some(Ok(answer))) => {
                self.has_all = answer.first == b"all";
                match answer.first.as_slice() {
                    b"all" | b"some" => self.has = Some(answer.body),
                    _ => return Ok(Step::Leave("it has not got the file".to_string())),
                }
                None
            }
            (Asked::Piece(number), Some(Ok(answer))) if answer.first == b"piece" => match self.getting.take(number, &answer.body) {
                Ok(true) => {
                    self.failures = 0;
                    None
                }
                Ok(false) => {
                    self.getting.give_back(number);
                    // Bytes got lost on no way: the link would have seen it. It has a damaged file, or lies.
                    return Ok(Step::Leave("it gave a wrong piece".to_string()));
                }
                Err(error) => {
                    self.getting.give_back(number);
                    return Err(error);
                }
            },
            (asked, answer) => {
                if let Asked::Piece(number) = asked {
                    self.getting.give_back(number);
                }
                match (asked, answer) {
                    (Asked::Nothing, _) | (_, None) => None,
                    (_, Some(Err(why))) => Some(why),
                    (_, Some(Ok(_))) => Some("it has the piece no more".to_string()),
                }
            }
        };
        if let Some(why) = failure {
            self.failures += 1;
            (self.has, self.has_all) = (None, false);
            return Ok(if self.failures >= MOST_FAILURES { Step::Leave(why) } else { Step::Wait(REST) });
        }
        if self.getting.is_whole() {
            return Ok(Step::Whole);
        }
        let Some(has) = &self.has else { return Ok(self.ask(Asked::Has)) };
        let has_all = self.has_all;
        if let Some(number) = self.getting.choose(&|number| has_all || has.get(number / 8).is_some_and(|bits| bits >> (number % 8) & 1 == 1)) {
            return Ok(self.ask(Asked::Piece(number)));
        }
        // The rest is on its way from others, or this server has not got it yet.
        if !self.has_all {
            self.has = None;
        }
        Ok(Step::Wait(REST))
    }

    fn ask(&mut self, asked: Asked) -> Step {
        self.asked = asked;
        Step::Ask(if let Asked::Piece(number) = asked { ask_piece(&self.id, number) } else { ask_has(&self.id) })
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        if let Asked::Piece(number) = self.asked {
            self.getting.give_back(number);
        }
    }
}

#[derive(Clone, Debug)]
enum Holding {
    Whole { path: PathBuf, sheet: Arc<Sheet> },
    Coming(Arc<Getting>),
}

/// The files that this server gives to the others of a network. Any member of that network gets them.
#[derive(Debug, Default)]
pub struct Shelf(Mutex<BTreeMap<(String, Digest), Holding>>);

impl Shelf {
    /// Gives the file `path` to the members of `network` from now on, and returns its id. The program calls [`Shelf::take_off`] before it changes or removes the file.
    ///
    /// # Errors
    ///
    /// The error of the disk.
    pub fn put(&self, network: &str, path: &Path) -> io::Result<Digest> {
        let sheet = Sheet::of(&mut File::open(path)?)?;
        let id = sheet.id();
        lock(&self.0).insert((network.to_string(), id), Holding::Whole { path: path.to_path_buf(), sheet: Arc::new(sheet) });
        Ok(id)
    }

    /// Gives what is here of a file that still comes. [`Shelf::put_whole`] when it has its name.
    pub fn put_coming(&self, network: &str, getting: &Arc<Getting>) {
        lock(&self.0).insert((network.to_string(), getting.sheet.id()), Holding::Coming(Arc::clone(getting)));
    }

    /// As [`Shelf::put`], for a file that came and was checked piece by piece.
    pub fn put_whole(&self, network: &str, getting: &Getting) {
        lock(&self.0).insert((network.to_string(), getting.sheet.id()), Holding::Whole { path: getting.to.clone(), sheet: Arc::new(getting.sheet.clone()) });
    }

    pub fn take_off(&self, network: &str, id: &Digest) {
        lock(&self.0).remove(&(network.to_string(), *id));
    }

    /// The files that members of `network` get here.
    #[must_use]
    pub fn ids(&self, network: &str) -> BTreeSet<Digest> {
        lock(&self.0).keys().filter(|(of, _)| of == network).map(|(_, id)| *id).collect()
    }

    /// Answers a question about a file: the first record and the body. `None` for a question about something else.
    #[must_use]
    pub fn answer(&self, network: &str, question: &[u8]) -> Option<(&'static str, Vec<u8>)> {
        let words = std::str::from_utf8(question).ok()?.strip_prefix(WORD)?.strip_prefix(' ')?;
        Some(self.look(network, &words.split(' ').collect::<Vec<_>>()).unwrap_or(("none", Vec::new())))
    }

    fn look(&self, network: &str, words: &[&str]) -> Option<(&'static str, Vec<u8>)> {
        let id = Digest::try_from(unhex(words.get(1)?)?).ok()?;
        let holding = lock(&self.0).get(&(network.to_string(), id))?.clone();
        let sheet = match &holding {
            Holding::Whole { sheet, .. } => sheet,
            Holding::Coming(getting) => &getting.sheet,
        };
        match (words, &holding) {
            (["sheet", _], _) => Some(("sheet", sheet.bytes())),
            (["has", _], Holding::Whole { .. }) => Some(("all", Vec::new())),
            (["has", _], Holding::Coming(getting)) => {
                let coming = lock(&getting.coming);
                let mut bits = vec![0u8; coming.pieces.len().div_ceil(8)];
                for (number, _) in coming.pieces.iter().enumerate().filter(|(_, piece)| **piece == Piece::Here) {
                    bits[number / 8] |= 1 << (number % 8);
                }
                Some(("some", bits))
            }
            (["piece", _, number], holding) => {
                let number: usize = number.parse().ok().filter(|number| *number < sheet.pieces.len())?;
                let piece = match holding {
                    Holding::Whole { path, sheet } => read_piece(&mut File::open(path).ok()?, sheet, number),
                    Holding::Coming(getting) => getting.piece(number),
                };
                piece.ok().flatten().map(|bytes| ("piece", bytes))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "files_test.rs"]
mod tests;

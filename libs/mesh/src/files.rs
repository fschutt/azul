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
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use crate::{digest, fault::Fault, hex, peer::Failed, record::Reply, unhex, Digest, Id};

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

/// What came of a piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Put {
    Here,
    /// It is not the piece, and was not written.
    Wrong,
}

/// The pieces of a file in an order of this server's own: the servers that fetch it at the same time have different ones for each other then, and take most of
/// the file from each other and not from the one that has it. The numbers of splitmix64 are good enough for it, and the same after a new start.
fn order(own: &Id, id: &Digest, count: usize) -> Vec<usize> {
    let seed = digest("azlin-mesh-order-1", &[own.bytes().as_slice(), id].concat());
    let mut state = seed.iter().take(8).fold(0u64, |state, byte| state << 8 | u64::from(*byte));
    let mut next = || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = (state ^ (state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    };
    let mut order: Vec<usize> = (0..count).collect();
    for last in (1..count).rev() {
        order.swap(last, usize::try_from(next() % (last as u64 + 1)).unwrap_or(last));
    }
    order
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
    /// The order in which they are asked for.
    order: Vec<usize>,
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
        // A link that lies there would be followed.
        if fs::symlink_metadata(&part).is_ok_and(|about| !about.is_file()) {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "something that is no file lies in its place"));
        }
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
        let order = order(own, &id, sheet.pieces.len());
        Ok(Getting { sheet, to: to.to_path_buf(), part, order, coming: Mutex::new(Coming { file, pieces }) })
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
        let number = self.order.iter().copied().find(|number| pieces[*number] == Piece::Missing && has(*number))?;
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

    /// Writes a piece when it is the right one.
    fn take(&self, number: usize, bytes: &[u8]) -> io::Result<Put> {
        if !self.sheet.is_piece(number, bytes) {
            return Ok(Put::Wrong);
        }
        let mut coming = lock(&self.coming);
        coming.file.seek(SeekFrom::Start(number as u64 * PIECE as u64))?;
        coming.file.write_all(bytes)?;
        coming.pieces[number] = Piece::Here;
        Ok(Put::Here)
    }

    /// `None` for a piece that is not here yet.
    fn piece(&self, number: usize) -> Option<io::Result<Vec<u8>>> {
        let mut coming = lock(&self.coming);
        (coming.pieces.get(number) == Some(&Piece::Here)).then(|| read_piece(&mut coming.file, &self.sheet, number))
    }

    /// The reason that an error of [`Source::next`] is.
    #[must_use]
    pub fn disk(&self, error: io::Error) -> NotFetched {
        NotFetched::Disk(self.part.clone(), error)
    }

    /// Gives the whole file its name.
    ///
    /// # Errors
    ///
    /// [`Unfinished`]: it does not have its name.
    pub fn finish(&self) -> Result<Finished, Unfinished> {
        let coming = lock(&self.coming);
        let pieces = coming.pieces.iter().filter(|piece| **piece != Piece::Here).count();
        if pieces > 0 {
            return Err(Unfinished::Missing { pieces });
        }
        coming.file.sync_all().map_err(|error| Unfinished::Disk(self.part.clone(), error))?;
        fs::rename(&self.part, &self.to).map_err(|error| Unfinished::Disk(self.to.clone(), error))?;
        #[cfg(unix)]
        if let Some(folder) = self.to.parent().filter(|folder| !folder.as_os_str().is_empty()) {
            if let Err(error) = File::open(folder).and_then(|folder| folder.sync_all()) {
                return Ok(Finished::NotSafe(folder.to_path_buf(), error));
            }
        }
        Ok(Finished::Safe)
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

fn read_piece(file: &mut File, sheet: &Sheet, number: usize) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0u8; sheet.length(number)];
    file.seek(SeekFrom::Start(number as u64 * PIECE as u64))?;
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// The first word of the questions about files.
pub static WORD: &str = "mesh-file";

/// The question for the sheet of a file; [`sheet_in`] reads the answer.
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

/// Why a server is of no use for a file any more.
#[derive(Debug)]
pub enum NoSource {
    /// It has not got the file.
    HasNot,
    /// It gave a wrong piece, or a wrong sheet: what it has is damaged, or it lies.
    Wrong,
    /// It says something that this version does not know.
    Odd,
    /// It has the file and cannot read it.
    TheirDisk,
    /// It did not answer.
    Failed(Failed),
    /// It has some of the file, and the time was over before the rest was here.
    Late,
    /// This program ended early while it asked.
    Ended,
}

impl NoSource {
    /// What the first word of an answer means that brings nothing.
    fn said(word: &[u8]) -> NoSource {
        match word {
            b"none" => NoSource::HasNot,
            b"unread" => NoSource::TheirDisk,
            _ => NoSource::Odd,
        }
    }
}

impl fmt::Display for NoSource {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoSource::HasNot => out.write_str("it has not got the file"),
            NoSource::Wrong => out.write_str("what it gave is not the file"),
            NoSource::Odd => out.write_str("its answer says something that this version does not know"),
            NoSource::TheirDisk => out.write_str("it cannot read the file"),
            NoSource::Failed(failed) => failed.fmt(out),
            NoSource::Late => out.write_str("the file did not come in time"),
            NoSource::Ended => out.write_str("this program ended early while it asked"),
        }
    }
}

impl std::error::Error for NoSource {}

/// Why a file is not here. What came of it stays, and the next try goes on with it.
#[derive(Debug)]
pub enum NotFetched {
    /// Of the servers that were asked, by name, why each one gives no more. Empty when there was none to ask.
    From(Vec<(String, NoSource)>),
    /// It is larger than the caller takes. Not one byte of it was written.
    TooLarge { size: u64, most: u64 },
    /// This server's own disk.
    Disk(PathBuf, io::Error),
}

impl fmt::Display for NotFetched {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotFetched::From(reasons) if reasons.is_empty() => out.write_str("there is no server to get the file from"),
            NotFetched::From(reasons) => out.write_str(&reasons.iter().map(|(name, why)| format!("{name}: {why}")).collect::<Vec<_>>().join("; ")),
            NotFetched::TooLarge { size, most } => write!(out, "the file has {size} bytes, and this server takes {most} at most"),
            NotFetched::Disk(path, error) => write!(out, "{}: {error}", path.display()),
        }
    }
}

impl std::error::Error for NotFetched {}

/// What came of a file that has its name.
#[must_use]
#[derive(Debug)]
pub enum Finished {
    Safe,
    /// The folder could not be written through to the disk: the file is whole and in its place, and its name may be gone after a power cut.
    NotSafe(PathBuf, io::Error),
}

/// Why a file did not get its name.
#[derive(Debug)]
pub enum Unfinished {
    /// So many are not here yet: it can be gone on with.
    Missing { pieces: usize },
    Disk(PathBuf, io::Error),
}

impl fmt::Display for Unfinished {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unfinished::Missing { pieces } => write!(out, "{pieces} pieces of the file are missing"),
            Unfinished::Disk(path, error) => write!(out, "{}: {error}", path.display()),
        }
    }
}

impl std::error::Error for Unfinished {}

/// The sheet in the answer to [`ask_sheet`].
///
/// # Errors
///
/// Why there is none in it.
pub fn sheet_in(id: &Digest, answer: &Reply) -> Result<Sheet, NoSource> {
    match answer.first.as_slice() {
        b"sheet" => Sheet::read(id, &answer.body).ok_or(NoSource::Wrong),
        word => Err(NoSource::said(word)),
    }
}

/// What came of the last [`Step`].
#[derive(Debug, Default)]
pub enum Came {
    /// The start, or a wait that is over.
    #[default]
    Nothing,
    Reply(Reply),
    Failed(Failed),
}

/// What to do next with one server.
#[must_use]
#[derive(Debug)]
pub enum Step {
    /// Put this question to it; the body of the answer has at most [`Step::MOST`] bytes. Then [`Source::next`] with what came.
    Ask(Vec<u8>),
    /// Wait this long, then [`Source::next`] with [`Came::Nothing`].
    Wait(Duration),
    /// All pieces are here.
    Whole,
    /// This server is of no use for the file any more.
    Leave(NoSource),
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

/// The pieces that a server says it has.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Has {
    /// It has to be asked.
    NotKnown,
    All,
    /// One bit for each.
    Some(Vec<u8>),
}

impl Has {
    fn piece(&self, number: usize) -> bool {
        match self {
            Has::NotKnown => false,
            Has::All => true,
            Has::Some(bits) => bits.get(number / 8).is_some_and(|bits| bits >> (number % 8) & 1 == 1),
        }
    }
}

/// One server from which a file comes. Several can be asked for the same [`Getting`] at the same time.
#[derive(Debug)]
pub struct Source {
    getting: Arc<Getting>,
    id: Digest,
    has: Has,
    asked: Asked,
    failures: u32,
    /// Why the last question failed. When its link is broken by that, every other one on it fails too, and this is the reason to say.
    why: Option<NoSource>,
}

impl Source {
    #[must_use]
    pub fn new(getting: Arc<Getting>) -> Source {
        let id = getting.sheet.id();
        Source { getting, id, has: Has::NotKnown, asked: Asked::Nothing, failures: 0, why: None }
    }

    /// What next, after `came`?
    ///
    /// # Errors
    ///
    /// The error of this server's own disk ([`Getting::disk`] makes the reason of it).
    pub fn next(&mut self, came: Came) -> io::Result<Step> {
        let asked = std::mem::replace(&mut self.asked, Asked::Nothing);
        let failure = match (asked, came) {
            (Asked::Nothing, _) => None,
            (asked, Came::Nothing) => {
                self.give_back(asked);
                None
            }
            (asked, Came::Failed(failed)) => {
                self.give_back(asked);
                Some(NoSource::Failed(failed))
            }
            (Asked::Has, Came::Reply(reply)) => match reply.first.as_slice() {
                b"all" => {
                    self.has = Has::All;
                    None
                }
                b"some" => {
                    self.has = Has::Some(reply.body);
                    None
                }
                word => match NoSource::said(word) {
                    why @ NoSource::TheirDisk => Some(why),
                    why => return Ok(Step::Leave(why)),
                },
            },
            (Asked::Piece(number), Came::Reply(reply)) if reply.first == b"piece" => match self.getting.take(number, &reply.body) {
                Ok(Put::Here) => {
                    self.failures = 0;
                    None
                }
                Ok(Put::Wrong) => {
                    self.give_back(asked);
                    // Bytes got lost on no way: the link would have seen it.
                    return Ok(Step::Leave(NoSource::Wrong));
                }
                Err(error) => {
                    self.give_back(asked);
                    return Err(error);
                }
            },
            (Asked::Piece(_), Came::Reply(reply)) => {
                self.give_back(asked);
                match NoSource::said(&reply.first) {
                    why @ NoSource::Odd => return Ok(Step::Leave(why)),
                    // It had the piece when it was asked what it has.
                    why => Some(why),
                }
            }
        };
        if let Some(why) = failure {
            if matches!(why, NoSource::Failed(Failed::NoAnswer(Fault::Broken))) {
                return Ok(Step::Leave(self.why.take().unwrap_or(why)));
            }
            self.failures += 1;
            self.has = Has::NotKnown;
            if self.failures >= MOST_FAILURES {
                return Ok(Step::Leave(why));
            }
            self.why = Some(why);
            return Ok(Step::Wait(REST));
        }
        if self.getting.is_whole() {
            return Ok(Step::Whole);
        }
        if self.has == Has::NotKnown {
            return Ok(self.ask(Asked::Has));
        }
        if let Some(number) = self.getting.choose(&|number| self.has.piece(number)) {
            return Ok(self.ask(Asked::Piece(number)));
        }
        // The rest is on its way from others, or this server has not got it yet.
        if self.has != Has::All {
            self.has = Has::NotKnown;
        }
        Ok(Step::Wait(REST))
    }

    fn give_back(&self, asked: Asked) {
        match asked {
            Asked::Piece(number) => self.getting.give_back(number),
            Asked::Nothing | Asked::Has => {}
        }
    }

    fn ask(&mut self, asked: Asked) -> Step {
        self.asked = asked;
        match asked {
            Asked::Piece(number) => Step::Ask(ask_piece(&self.id, number)),
            Asked::Nothing | Asked::Has => Step::Ask(ask_has(&self.id)),
        }
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        self.give_back(self.asked);
    }
}

#[derive(Clone, Debug)]
enum Holding {
    Whole { path: PathBuf, sheet: Arc<Sheet> },
    Coming(Arc<Getting>),
}

/// Whether a server may have a file.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum May {
    Have,
    /// It hears the same as for a file that is not here.
    Not,
}

/// Says whether the server with this id, a member of this network, may have the file with this id. It is asked for every piece.
pub type Rule = Box<dyn Fn(&str, &Id, &Digest) -> May + Send + Sync>;

/// The files that this server gives to others of a network, each to those that the program lets have it.
pub struct Shelf {
    rule: Rule,
    files: Mutex<BTreeMap<(String, Digest), Holding>>,
}

impl fmt::Debug for Shelf {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("Shelf").field("files", &self.files).finish_non_exhaustive()
    }
}

impl Shelf {
    /// A shelf without files. There is none without a rule: whoever knows the id of a file is not yet somebody who may have it.
    #[must_use]
    pub fn new(rule: Rule) -> Shelf {
        Shelf { rule, files: Mutex::default() }
    }

    /// Gives the file `path` to the members of `network` from now on, and returns its id. The program calls [`Shelf::take_off`] before it changes or removes the file.
    ///
    /// # Errors
    ///
    /// The error of the disk.
    pub fn put(&self, network: &str, path: &Path) -> io::Result<Digest> {
        let sheet = Sheet::of(&mut File::open(path)?)?;
        let id = sheet.id();
        lock(&self.files).insert((network.to_string(), id), Holding::Whole { path: path.to_path_buf(), sheet: Arc::new(sheet) });
        Ok(id)
    }

    /// Gives what is here of a file that still comes. [`Shelf::put_whole`] when it has its name.
    pub fn put_coming(&self, network: &str, getting: &Arc<Getting>) {
        lock(&self.files).insert((network.to_string(), getting.sheet.id()), Holding::Coming(Arc::clone(getting)));
    }

    /// As [`Shelf::put`], for a file that came and was checked piece by piece.
    pub fn put_whole(&self, network: &str, getting: &Getting) {
        lock(&self.files).insert((network.to_string(), getting.sheet.id()), Holding::Whole { path: getting.to.clone(), sheet: Arc::new(getting.sheet.clone()) });
    }

    pub fn take_off(&self, network: &str, id: &Digest) {
        lock(&self.files).remove(&(network.to_string(), *id));
    }

    /// The files that members of `network` get here.
    #[must_use]
    pub fn ids(&self, network: &str) -> BTreeSet<Digest> {
        lock(&self.files).keys().filter(|(of, _)| of == network).map(|(_, id)| *id).collect()
    }

    /// Answers a question about a file, which the server `from` asks: the first record and the body. `None` for a question about something else.
    ///
    /// Without what was asked for, the first record is `none` when it is not here or `from` may not have it, `unread` when this server cannot read it, and `odd` for a question that this
    /// version does not know.
    #[must_use]
    pub fn answer(&self, network: &str, from: &Id, question: &[u8]) -> Option<(&'static str, Vec<u8>)> {
        let words = std::str::from_utf8(question).ok()?.strip_prefix(WORD)?.strip_prefix(' ')?;
        Some(self.look(network, from, &words.split(' ').collect::<Vec<_>>()))
    }

    fn look(&self, network: &str, from: &Id, words: &[&str]) -> (&'static str, Vec<u8>) {
        let but = |word| (word, Vec::new());
        let Some(id) = words.get(1).and_then(|id| Digest::try_from(unhex(id)?).ok()) else { return but("odd") };
        match (self.rule)(network, from, &id) {
            May::Have => {}
            May::Not => return but("none"),
        }
        let Some(holding) = lock(&self.files).get(&(network.to_string(), id)).cloned() else { return but("none") };
        let sheet = match &holding {
            Holding::Whole { sheet, .. } => sheet,
            Holding::Coming(getting) => &getting.sheet,
        };
        match (words, &holding) {
            (["sheet", _], _) => ("sheet", sheet.bytes()),
            (["has", _], Holding::Whole { .. }) => but("all"),
            (["has", _], Holding::Coming(getting)) => {
                let coming = lock(&getting.coming);
                let mut bits = vec![0u8; coming.pieces.len().div_ceil(8)];
                for (number, _) in coming.pieces.iter().enumerate().filter(|(_, piece)| **piece == Piece::Here) {
                    bits[number / 8] |= 1 << (number % 8);
                }
                ("some", bits)
            }
            (["piece", _, number], holding) => {
                let Some(number) = number.parse::<usize>().ok().filter(|number| *number < sheet.pieces.len()) else { return but("odd") };
                let piece = match holding {
                    Holding::Whole { path, sheet } => Some(File::open(path).and_then(|mut file| read_piece(&mut file, sheet, number))),
                    Holding::Coming(getting) => getting.piece(number),
                };
                match piece {
                    // What was changed or damaged since it was put here is not the file that was asked for.
                    Some(Ok(bytes)) if sheet.is_piece(number, &bytes) => ("piece", bytes),
                    Some(Ok(_) | Err(_)) => but("unread"),
                    None => but("none"),
                }
            }
            _ => but("odd"),
        }
    }
}

#[cfg(test)]
#[path = "files_test.rs"]
mod tests;

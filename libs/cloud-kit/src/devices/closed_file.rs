//! The closed file: what exists only on a computer that was taken out, sealed to the key of its person ([`taken_out`](super::taken_out)).
//!
//! Example: Anna's laptop is stolen with three drafts on it that it had not sent yet. She has it erased, and it puts the drafts into this file.
//! The thief cannot read them, and the laptop itself cannot either. When she gets it back and lets it in again, she opens the file with her key.
//!
//! ```text
//! "azlin-closed-file/1\n", then records:
//! length of the envelope (4 bytes, big endian) | kind (1) | the first 16 bytes of the BLAKE3 of the envelope | envelope (`azul_crypto::seal`)
//! ```
//!
//! | kind | what is sealed in it |
//! |---|---|
//! | 1 | a file begins that the sync would have sent: its name |
//! | 2 | another file begins, for example a temporary one: its name |
//! | 3 | a piece of the file |
//! | 4 | the file ends: the BLAKE3 of all of its bytes |
//! | 5 | what was paid for the account ([`months`](super::months)) |
//!
//! The hash in front of an envelope is for a power cut: a disk can have written the end of a file and not its middle. The next [`ClosedFile::open`]
//! cuts the file back to the last part that is whole. The computer deletes a file of the person only after its part is on the disk, so nothing is lost
//! by that.
//!
//! Every envelope is bound to the account, the computer, its kind and its number in the file, so no record can be left out in the middle or stand in
//! another place. But a sealed envelope does not say who made it: whoever has the disk and knows the public key can write another file. So a name out
//! of it is the name that a stranger chose ([`ThisDevice::brings_back`](super::ThisDevice::brings_back)).

use std::{
    fs::{File, OpenOptions},
    io::{self, BufReader, ErrorKind, Read, Seek, SeekFrom, Write},
    path::Path,
};

use azlin_client::first::AccountNumber;
use azlin_keys::strong::StrongKeys;
use azlin_seams::DeviceId;
use azul_crypto::{
    hash::{blake3_256, Blake3Hasher},
    kem::KemPublic,
    rng::OsRng,
    seal, Policy,
};
use azul_storage::{beneath::Root, durable::open_private};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

const MAGIC: &[u8] = b"azlin-closed-file/1\n";

/// So much of a file is sealed at once.
const PIECE: u64 = 1 << 20;

/// The longest envelope that is read: a piece, and what the seal adds to it.
const ENVELOPE_MOST: u32 = (1 << 20) + (64 << 10);

/// How much of the hash of an envelope stands before it.
const CHECK: usize = 16;

/// What stands before an envelope.
const HEAD: usize = 4 + 1 + CHECK;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Synced,
    Beside,
    Piece,
    Ends,
    Months,
}

impl Kind {
    /// Never 0: a disk without power in the middle of a write can leave zeros.
    const fn byte(self) -> u8 {
        match self {
            Kind::Synced => 1,
            Kind::Beside => 2,
            Kind::Piece => 3,
            Kind::Ends => 4,
            Kind::Months => 5,
        }
    }

    const fn of(byte: u8) -> Option<Kind> {
        match byte {
            1 => Some(Kind::Synced),
            2 => Some(Kind::Beside),
            3 => Some(Kind::Piece),
            4 => Some(Kind::Ends),
            5 => Some(Kind::Months),
            _ => None,
        }
    }
}

/// Whose closed file it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Of {
    pub(super) account: AccountNumber,
    pub(super) device: DeviceId,
}

impl Of {
    /// What an envelope is bound to.
    fn context(self, number: u64, kind: Kind) -> Vec<u8> {
        let (Of { account, device }, kind) = (self, kind.byte());
        format!("azlin-closed-file/1 {account} {device} {number} {kind}").into_bytes()
    }
}

/// The name of a file in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Named {
    /// In which folder of this computer it was, as a name that a person knows it by: `Anna's drive`.
    pub(super) place: String,
    /// Where it was in that folder: `letters/to Bob.txt`.
    pub(super) key: String,
}

/// Whether a person is told about a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Counts {
    /// The sync would have sent it: it is one of the "3 changes that exist only there".
    Yes,
    /// The sync never sends such a file, for example the lock of an open document or what the system writes beside pictures. It is kept all the same.
    No,
}

/// Why something is not in the closed file.
#[derive(Debug)]
pub(super) enum NotSealed {
    /// The file of the person could not be read.
    Source(io::Error),
    /// The closed file could not be written, for example because the disk is full.
    Here(String),
}

impl std::fmt::Display for NotSealed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotSealed::Source(why) => write!(f, "a file cannot be read: {why}"),
            NotSealed::Here(why) => write!(f, "the closed file cannot be written: {why}"),
        }
    }
}

fn here(why: impl std::fmt::Display) -> NotSealed {
    NotSealed::Here(why.to_string())
}

/// A place between two records, with how many came before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct At {
    offset: u64,
    records: u64,
    /// The files before it with [`Counts::Yes`].
    files: u64,
}

impl At {
    /// Behind the first line.
    fn beginning() -> At {
        At {
            offset: long(MAGIC.len()),
            records: 0,
            files: 0,
        }
    }

    fn passes(&mut self, envelope: &[u8]) {
        self.offset += long(HEAD) + long(envelope.len());
        self.records += 1;
    }
}

fn long(bytes: usize) -> u64 {
    u64::try_from(bytes).unwrap_or(u64::MAX)
}

/// The closed file while it is written.
pub(super) struct ClosedFile {
    file: File,
    to: KemPublic,
    of: Of,
    /// Where the last whole part ends. What stands behind it is overwritten.
    kept: At,
}

impl ClosedFile {
    /// Opens the file at `path`, or begins one. It goes on behind the last whole part.
    ///
    /// # Errors
    ///
    /// The disk, or something else stands there: that is never written over.
    pub(super) fn open(path: &Path, to: KemPublic, of: Of) -> io::Result<ClosedFile> {
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        let mut file = open_private(path, &options)?;
        let kept = if file.metadata()?.len() < long(MAGIC.len()) {
            // It is new, or the computer went off while it was made.
            file.set_len(0)?;
            file.write_all(MAGIC)?;
            file.sync_all()?;
            path.parent().map_or(Ok(()), keeps_names)?;
            At::beginning()
        } else {
            whole(&file)?
        };
        Ok(ClosedFile { file, to, of, kept })
    }

    /// So many files in it have [`Counts::Yes`].
    pub(super) fn files(&self) -> u64 {
        self.kept.files
    }

    /// Whether there is anything in it.
    pub(super) fn is_empty(&self) -> bool {
        self.kept.records == 0
    }

    /// Seals a file, and returns when it is on the disk. A file that could not be sealed leaves no part of it here.
    pub(super) fn takes(
        &mut self,
        name: &Named,
        counts: Counts,
        body: &mut dyn Read,
    ) -> Result<(), NotSealed> {
        let mut at = self.goes_on()?;
        let begins = match counts {
            Counts::Yes => Kind::Synced,
            Counts::No => Kind::Beside,
        };
        self.record(&mut at, begins, &serde_json::to_vec(name).map_err(here)?)?;
        let mut hash = Blake3Hasher::new();
        let mut piece = Zeroizing::new(Vec::new());
        loop {
            piece.clear();
            let read = Read::take(&mut *body, PIECE).read_to_end(&mut piece);
            if read.map_err(NotSealed::Source)? == 0 {
                break;
            }
            hash.update(&piece);
            self.record(&mut at, Kind::Piece, &piece)?;
        }
        self.record(&mut at, Kind::Ends, &hash.snapshot())?;
        at.files += match counts {
            Counts::Yes => 1,
            Counts::No => 0,
        };
        self.lands(at)
    }

    /// Seals what was paid for the account.
    pub(super) fn takes_months(&mut self, months: &[u8]) -> Result<(), NotSealed> {
        let mut at = self.goes_on()?;
        self.record(&mut at, Kind::Months, months)?;
        self.lands(at)
    }

    /// Takes away what an earlier try has left behind the last whole part.
    fn goes_on(&mut self) -> Result<At, NotSealed> {
        self.file.set_len(self.kept.offset).map_err(here)?;
        self.file
            .seek(SeekFrom::Start(self.kept.offset))
            .map_err(here)?;
        Ok(self.kept)
    }

    fn record(&mut self, at: &mut At, kind: Kind, data: &[u8]) -> Result<(), NotSealed> {
        let context = self.of.context(at.records, kind);
        let sealed = seal::seal_to(&Policy::strongest(), &self.to, &context, data, &mut OsRng);
        let sealed = sealed.map_err(here)?;
        let length = u32::try_from(sealed.len())
            .ok()
            .filter(|length| *length <= ENVELOPE_MOST)
            .ok_or_else(|| here("a part is too long"))?;
        let mut head = Vec::with_capacity(HEAD);
        head.extend_from_slice(&length.to_be_bytes());
        head.push(kind.byte());
        head.extend_from_slice(&check(&sealed));
        self.file.write_all(&head).map_err(here)?;
        self.file.write_all(&sealed).map_err(here)?;
        at.passes(&sealed);
        Ok(())
    }

    fn lands(&mut self, at: At) -> Result<(), NotSealed> {
        self.file.sync_all().map_err(here)?;
        self.kept = at;
        Ok(())
    }
}

/// Returns when the names in this folder are on the disk. Without that a new file can be gone after a power cut, although all of its bytes were written.
pub(super) fn keeps_names(folder: &Path) -> io::Result<()> {
    Root::open(folder)?.top()?.sync_checked()
}

fn check(envelope: &[u8]) -> [u8; CHECK] {
    let hash = blake3_256(envelope);
    let mut check = [0; CHECK];
    check.copy_from_slice(&hash[..CHECK]);
    check
}

/// The next record before `end`. `None`: there is no whole one.
fn next_record(from: &mut impl Read, at: At, end: u64) -> io::Result<Option<(Kind, Vec<u8>)>> {
    let left = end.saturating_sub(at.offset);
    if left < long(HEAD) {
        return Ok(None);
    }
    let mut head = [0; HEAD];
    from.read_exact(&mut head)?;
    let [a, b, c, d, kind, checked @ ..] = head;
    let length = u32::from_be_bytes([a, b, c, d]);
    let Some(kind) = Kind::of(kind) else {
        return Ok(None);
    };
    if length > ENVELOPE_MOST || long(HEAD) + u64::from(length) > left {
        return Ok(None);
    }
    let mut envelope = Vec::new();
    Read::take(from, u64::from(length)).read_to_end(&mut envelope)?;
    Ok((check(&envelope) == checked).then_some((kind, envelope)))
}

/// Where the last whole part of the file ends.
fn whole(file: &File) -> io::Result<At> {
    let end = file.metadata()?.len();
    let mut from = BufReader::new(file);
    from.seek(SeekFrom::Start(0))?;
    let mut magic = [0; MAGIC.len()];
    from.read_exact(&mut magic)?;
    if magic != MAGIC {
        return Err(damaged("this is no closed file of this program"));
    }
    let mut at = At::beginning();
    let mut kept = at;
    let mut counts = Counts::No;
    while let Some((kind, envelope)) = next_record(&mut from, at, end)? {
        at.passes(&envelope);
        match (kind, counts) {
            (Kind::Synced, _) => counts = Counts::Yes,
            (Kind::Beside, _) => counts = Counts::No,
            (Kind::Piece, _) => {}
            (Kind::Ends, Counts::Yes) => {
                at.files += 1;
                kept = at;
            }
            (Kind::Ends, Counts::No) | (Kind::Months, _) => kept = at,
        }
    }
    Ok(kept)
}

fn damaged(why: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, why)
}

/// What comes next in a closed file.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Next {
    /// A file. [`Sealed::body`] gives its bytes.
    File(Named),
    Months(Zeroizing<Vec<u8>>),
    /// None of these keys opens it, or it is damaged. What comes after it can still be read.
    NotOpened,
    End,
}

/// A closed file while its person reads it.
pub(super) struct Sealed {
    from: BufReader<File>,
    of: Of,
    /// The keys of the person, the newest first. The file is sealed to the one that she had when the computer was taken out.
    keys: Vec<StrongKeys>,
    at: At,
    end: u64,
    /// Where the pieces of the file begin that [`Sealed::next`] has named.
    body: At,
}

impl Sealed {
    pub(super) fn open(path: &Path, of: Of, keys: Vec<StrongKeys>) -> io::Result<Sealed> {
        let file = File::open(path)?;
        let end = whole(&file)?.offset;
        let at = At::beginning();
        let mut from = BufReader::new(file);
        from.seek(SeekFrom::Start(at.offset))?;
        Ok(Sealed {
            from,
            of,
            keys,
            at,
            end,
            body: at,
        })
    }

    /// The next part. When the pieces of a file were not read, they are passed over.
    ///
    /// # Errors
    ///
    /// The disk. Asking again does not help.
    pub(super) fn next(&mut self) -> io::Result<Next> {
        loop {
            let number = self.at.records;
            let Some((kind, envelope)) = self.record()? else {
                return Ok(Next::End);
            };
            let opened = match kind {
                Kind::Piece | Kind::Ends => continue,
                Kind::Synced | Kind::Beside | Kind::Months => self.opens(number, kind, &envelope),
            };
            self.body = self.at;
            let Some(opened) = opened else {
                return Ok(Next::NotOpened);
            };
            return Ok(match kind {
                Kind::Months => Next::Months(opened),
                Kind::Synced | Kind::Beside | Kind::Piece | Kind::Ends => {
                    serde_json::from_slice(&opened).map_or(Next::NotOpened, Next::File)
                }
            });
        }
    }

    /// The bytes of the file that [`Sealed::next`] has named, from its beginning. Reading them fails when they are not all there, so a file that was
    /// copied to its end is the whole one.
    pub(super) fn body(&mut self) -> io::Result<Body<'_>> {
        self.at = self.body;
        self.from.seek(SeekFrom::Start(self.at.offset))?;
        Ok(Body {
            from: self,
            hash: Blake3Hasher::new(),
            piece: Zeroizing::new(Vec::new()),
            given: 0,
            comes: Comes::More,
        })
    }

    /// The BLAKE3 of that file. All of it was read and is good.
    pub(super) fn hash(&mut self) -> io::Result<[u8; 32]> {
        let mut body = self.body()?;
        io::copy(&mut body, &mut io::sink())?;
        Ok(body.hash.snapshot())
    }

    fn record(&mut self) -> io::Result<Option<(Kind, Vec<u8>)>> {
        let record = next_record(&mut self.from, self.at, self.end)?;
        if let Some((_, envelope)) = &record {
            self.at.passes(envelope);
        }
        Ok(record)
    }

    fn opens(&self, number: u64, kind: Kind, envelope: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        let (policy, context) = (Policy::strongest(), self.of.context(number, kind));
        let mut keys = self.keys.iter();
        keys.find_map(|key| seal::open(&policy, key.kem_secret(), &context, envelope).ok())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Comes {
    More,
    Nothing,
}

/// The bytes of one file in a closed file.
pub(super) struct Body<'a> {
    from: &'a mut Sealed,
    hash: Blake3Hasher,
    piece: Zeroizing<Vec<u8>>,
    /// So much of the piece was given out.
    given: usize,
    comes: Comes,
}

impl Read for Body<'_> {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        loop {
            let left = self.piece.get(self.given..).unwrap_or_default();
            if !left.is_empty() || to.is_empty() {
                let some = left.len().min(to.len());
                to[..some].copy_from_slice(&left[..some]);
                self.given += some;
                return Ok(some);
            }
            match self.comes {
                Comes::More => {}
                Comes::Nothing => return Ok(0),
            }
            let number = self.from.at.records;
            let Some((kind, envelope)) = self.from.record()? else {
                return Err(damaged("the closed file ends in the middle of a file"));
            };
            let opened = self.from.opens(number, kind, &envelope);
            let opened = opened.ok_or_else(|| damaged("a part of the closed file is damaged"))?;
            match kind {
                Kind::Piece => {
                    self.hash.update(&opened);
                    (self.piece, self.given) = (opened, 0);
                }
                Kind::Ends if opened.as_slice() == self.hash.snapshot() => {
                    self.comes = Comes::Nothing;
                }
                Kind::Ends | Kind::Synced | Kind::Beside | Kind::Months => {
                    return Err(damaged("a file in the closed file is not whole"));
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "closed_file_test.rs"]
mod tests;

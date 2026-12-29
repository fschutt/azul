//! `put_stream` and `open_stream`: a reader (a pipe, a dump tool's output) sealed to a PUBLIC key
//! and uploaded in parts, and the way back. The format is `azlin_drop::stream` (`AZBK`).
//!
//! The machine that calls [`put_stream`] holds the public key only: it can seal and never open.
//! The data is read a chunk at a time and nothing is kept beyond one chunk and the parts the
//! drive holds in flight. A reader that fails (a dump tool that exits with an error, a pipe that
//! breaks) stops the upload before it is completed, so no object is made: a bucket drops the
//! parts, a folder removes its temporary file.
//!
//! The storage is not trusted: whoever runs it, or has its login, can put another object under a name
//! at any time. So the caller says what it expects, and each way of reading has a function of its own:
//!
//! * [`open_stream`] takes a key and gives sealed objects only. An object that is not sealed is
//!   `Integrity`, and none of its bytes come out.
//! * [`check_stream`] reads the object to its end and gives nothing out. Its answer is a [`Checked`].
//!   [`Checked::read`] is the second read: a database gets the bytes of the backup that was checked,
//!   or the read stops before the first piece that differs.
//! * [`copy_object`] is for a caller without a key. It says that nothing was opened ([`Copied`]).
//!
//! They read the object in pieces, open each chunk and check it. A cut, changed, repeated or
//! reordered stream is `Integrity`. A caller that writes a file writes it under a temporary name and
//! renames it when the read returns.

use std::io::{self, Read, Write};

use azlin_drop::{
    handover::to_hex,
    stream::{
        envelope_len, parse_word, peek, Frame, StreamMeta, StreamOpener, StreamSealer, Trailer,
        DEFAULT_CHUNK_LOG2, HEAD_LEN, MAGIC, WORD_LEN,
    },
    suite::Sha256Stream,
    DropError, DropPublic, DropSecret, Entropy, SUITE_HYBRID_1024,
};
use serde::Serialize;

use super::{check_key, Control, OpsError, OpsErrorKind, PIECE};
use crate::{
    ctl::{Ctl, Stopped},
    ByteRange, Drive, DriveError, Precondition,
};

/// The sealing suites that are opened here. A new suite gets its line here.
static SUITES: &[u16] = &[SUITE_HYBRID_1024];

/// How a stream is put.
#[derive(Clone, Debug)]
pub struct StreamOptions {
    /// Write only when nothing is at the key (S3 `If-None-Match: *`; a drive without conditional
    /// writes is asked first).
    pub create_only: bool,
    /// Compress every chunk with deflate before it is sealed. Ignored for a plain put.
    pub deflate: bool,
    /// The chunk size is `1 << chunk_log2` (held between 12 and 24).
    pub chunk_log2: u8,
    /// What the envelope records: the set, the time, the engine, the tool, the host.
    pub meta: StreamMeta,
    /// After the upload, ask the drive for the object's size and compare it with what was sent.
    pub check_size: bool,
}

impl StreamOptions {
    /// Deflate on, 1 MiB chunks, the size checked afterwards.
    #[must_use]
    pub fn new(meta: StreamMeta) -> StreamOptions {
        StreamOptions {
            create_only: false,
            deflate: true,
            chunk_log2: DEFAULT_CHUNK_LOG2,
            meta,
            check_size: true,
        }
    }
}

/// What a put of a stream did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StreamPutReport {
    /// The key written.
    pub path: String,
    /// The plain bytes that were read.
    pub bytes: u64,
    /// The bytes of the object on the drive.
    pub stored: u64,
    /// SHA-256 of the plain bytes, 64 hexadecimal digits.
    pub sha256: String,
    /// Whether the object is sealed to a public key.
    pub sealed: bool,
    /// The key it is sealed to, 32 hexadecimal digits.
    pub key_id: Option<String>,
    /// The version tag of the new object, when the drive said it.
    pub etag: Option<String>,
}

/// The error of the sealing layer as the verbs' error.
#[must_use]
pub fn drop_error(error: &DropError, what: &str) -> OpsError {
    let code = error.code();
    match error {
        DropError::WrongKey => OpsError::new(
            OpsErrorKind::Denied,
            format!("{what}: the secret key does not open this object; it is sealed to another key"),
        ),
        DropError::BadSecretKey | DropError::BadPublicKey | DropError::NonContributory => {
            OpsError::new(OpsErrorKind::Usage, format!("{what}: the key is not usable (code {code})"))
        }
        DropError::TooLarge { .. } => {
            OpsError::limit(format!("{what}: something is over its cap (code {code})"))
        }
        DropError::Entropy => OpsError::new(
            OpsErrorKind::Other,
            format!("{what}: the random source of this computer did not answer"),
        ),
        DropError::Truncated => OpsError::new(
            OpsErrorKind::Integrity,
            format!("{what}: the sealed stream ends too early; it is cut or not finished"),
        ),
        _ => OpsError::new(
            OpsErrorKind::Integrity,
            format!("{what}: the sealed data did not check out (code {code})"),
        ),
    }
}

/// What a failed read of the source left behind, so the error says the real cause and not the
/// drive's view of it.
#[derive(Default)]
struct Cause {
    input: Option<(io::ErrorKind, String)>,
    seal: Option<DropError>,
}

fn io_failure(cause: &mut Cause, error: &io::Error) {
    if !Stopped::is(error) {
        cause.input = Some((error.kind(), error.to_string()));
    }
}

fn explain(cause: &Cause, error: DriveError, what: &str) -> OpsError {
    if let Some(seal) = &cause.seal {
        return drop_error(seal, what);
    }
    if let Some((kind, message)) = &cause.input {
        let mut ops = OpsError::from(io::Error::new(*kind, message.clone()));
        ops.message = format!("{what}: reading the source failed: {message}");
        return ops;
    }
    OpsError::from(error)
}

/// Fills `buf` as far as the reader goes. The number of bytes; less than `buf.len()` only at the end.
fn read_full(input: &mut dyn Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        let Some(rest) = buf.get_mut(filled..) else {
            break;
        };
        match input.read(rest) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

/// The body of an upload that seals what its source gives.
struct SealReader<'a, 'c> {
    input: &'a mut dyn Read,
    sealer: Option<StreamSealer>,
    out: Vec<u8>,
    pos: usize,
    plain: Vec<u8>,
    read_plain: u64,
    sent: u64,
    trailer: Option<Trailer>,
    cause: Cause,
    control: &'a Control<'c>,
}

impl Read for SealReader<'_, '_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if self.pos < self.out.len() {
                let n = buf.len().min(self.out.len() - self.pos);
                if let (Some(dst), Some(src)) = (buf.get_mut(..n), self.out.get(self.pos..self.pos + n)) {
                    dst.copy_from_slice(src);
                }
                self.pos += n;
                self.sent += n as u64;
                if self.pos >= self.out.len() {
                    self.out.clear();
                    self.pos = 0;
                }
                return Ok(n);
            }
            let Some(sealer) = self.sealer.as_mut() else {
                return Ok(0);
            };
            if self.control.is_cancelled() {
                return Err(Stopped::io());
            }
            let size = sealer.chunk_size();
            self.plain.resize(size, 0);
            let filled = match read_full(self.input, &mut self.plain) {
                Ok(n) => n,
                Err(e) => {
                    io_failure(&mut self.cause, &e);
                    return Err(e);
                }
            };
            if filled > 0 {
                let piece = self.plain.get(..filled).unwrap_or(&[]);
                match sealer.seal_chunk(piece) {
                    Ok(frame) => self.out = frame,
                    Err(e) => {
                        let text = e.to_string();
                        self.cause.seal = Some(e);
                        return Err(io::Error::other(text));
                    }
                }
                self.read_plain += filled as u64;
                self.control.bytes(self.read_plain);
            }
            if filled < size {
                if let Some(sealer) = self.sealer.take() {
                    match sealer.finish() {
                        Ok((last, trailer)) => {
                            self.out.extend_from_slice(&last);
                            self.trailer = Some(trailer);
                        }
                        Err(e) => {
                            let text = e.to_string();
                            self.cause.seal = Some(e);
                            return Err(io::Error::other(text));
                        }
                    }
                }
            }
        }
    }
}

/// The body of an upload that stores the bytes as they are, counted and hashed.
struct PlainReader<'a, 'c> {
    input: &'a mut dyn Read,
    sha: Option<Sha256Stream>,
    bytes: u64,
    digest: Option<String>,
    cause: Cause,
    control: &'a Control<'c>,
}

impl Read for PlainReader<'_, '_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.control.is_cancelled() {
            return Err(Stopped::io());
        }
        match self.input.read(buf) {
            Ok(0) => {
                if let Some(sha) = self.sha.take() {
                    self.digest = Some(to_hex(&sha.finish()));
                }
                Ok(0)
            }
            Ok(n) => {
                if let (Some(sha), Some(seen)) = (self.sha.as_mut(), buf.get(..n)) {
                    sha.update(seen);
                }
                self.bytes += n as u64;
                self.control.bytes(self.bytes);
                Ok(n)
            }
            Err(e) => {
                io_failure(&mut self.cause, &e);
                Err(e)
            }
        }
    }
}

fn refuse_existing(drive: &dyn Drive, key: &str) -> Result<(), OpsError> {
    match drive.head(key) {
        Ok(_) => Err(OpsError::new(OpsErrorKind::Conflict, format!("\"{key}\" exists and is not replaced"))),
        Err(DriveError::NotFound { .. }) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn upload(
    drive: &dyn Drive,
    key: &str,
    body: &mut dyn Read,
    condition: Option<&Precondition>,
) -> Result<Option<String>, DriveError> {
    match condition {
        Some(condition) if drive.conditional_writes() => drive.put_from_if(key, body, condition),
        _ => drive.put_from(key, body).map(|_| None),
    }
}

/// Uploads what `input` gives, to the end, under `key`. With `to` the bytes are sealed to that
/// public key first (the caller names no key of its own and needs no secret). Without it they are
/// stored as they are. `control` hears the plain bytes read, and a stop makes no object.
///
/// # Errors
///
/// `Usage` for a name that is a folder or a drive refuses, `Conflict` when `create_only` finds the
/// object, `Integrity` when the object's size afterwards is not what was sent, `Cancelled`, the
/// cause when `input` fails (a dump tool's error), and whatever the drive answers.
pub fn put_stream(
    drive: &dyn Drive,
    input: &mut dyn Read,
    key: &str,
    to: Option<&DropPublic>,
    options: &StreamOptions,
    ent: &mut dyn Entropy,
    control: &Control<'_>,
) -> Result<StreamPutReport, OpsError> {
    if key.is_empty() || key.ends_with('/') {
        return Err(OpsError::usage(format!("\"{key}\" is a folder; an object needs a name")));
    }
    check_key(key)?;
    control.stopped()?;
    let condition = options.create_only.then_some(Precondition::Absent);
    if condition.is_some() && !drive.conditional_writes() {
        refuse_existing(drive, key)?;
    }
    let what = "put";
    let (bytes, stored, sha256, key_id, etag) = match to {
        Some(public) => {
            let (sealer, first) = StreamSealer::start(
                public,
                &options.meta,
                options.deflate,
                options.chunk_log2,
                ent,
            )
            .map_err(|e| drop_error(&e, what))?;
            let mut reader = SealReader {
                input,
                sealer: Some(sealer),
                out: first,
                pos: 0,
                plain: Vec::new(),
                read_plain: 0,
                sent: 0,
                trailer: None,
                cause: Cause::default(),
                control,
            };
            let etag = match upload(drive, key, &mut reader, condition.as_ref()) {
                Ok(etag) => etag,
                Err(error) => return Err(explain(&reader.cause, error, what)),
            };
            let trailer = reader.trailer.clone().ok_or_else(|| {
                OpsError::new(OpsErrorKind::Integrity, "put: the drive stopped reading before the end of the stream")
            })?;
            (trailer.bytes, reader.sent, trailer.sha256, Some(public.key_id_hex()), etag)
        }
        None => {
            let mut reader = PlainReader {
                input,
                sha: Some(Sha256Stream::new()),
                bytes: 0,
                digest: None,
                cause: Cause::default(),
                control,
            };
            let etag = match upload(drive, key, &mut reader, condition.as_ref()) {
                Ok(etag) => etag,
                Err(error) => return Err(explain(&reader.cause, error, what)),
            };
            let digest = reader.digest.clone().ok_or_else(|| {
                OpsError::new(OpsErrorKind::Integrity, "put: the drive stopped reading before the end of the data")
            })?;
            (reader.bytes, reader.bytes, digest, None, etag)
        }
    };
    if options.check_size {
        let info = drive.head(key)?;
        if info.size != stored {
            return Err(OpsError::new(
                OpsErrorKind::Integrity,
                format!(
                    "put: \"{key}\" is {} bytes on the drive and {stored} bytes were sent",
                    info.size
                ),
            ));
        }
    }
    Ok(StreamPutReport {
        path: key.to_string(),
        bytes,
        stored,
        sha256,
        sealed: to.is_some(),
        key_id,
        etag,
    })
}

/// What a sealed object held. Only a read that opened every chunk with the key makes one.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Opened {
    /// The key read.
    pub path: String,
    /// The plain bytes.
    pub bytes: u64,
    /// The bytes of the object on the drive.
    pub stored: u64,
    /// SHA-256 of the plain bytes, from the trailer, which was checked against them.
    pub sha256: String,
    /// The key the object is sealed to.
    pub key_id: String,
    /// What the envelope records.
    pub meta: StreamMeta,
}

/// What a read without a key wrote: the bytes as the storage gave them. Nobody checked who made them.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Copied {
    /// The key read.
    pub path: String,
    /// The bytes written, which are the bytes of the object.
    pub bytes: u64,
    /// SHA-256 of these bytes.
    pub sha256: String,
}

/// Which objects a read without a key takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unopened {
    /// Only one that is not sealed. For a sealed one the caller hears that it needs the key.
    NotSealed,
    /// Each one, and a sealed one stays sealed.
    AsStored,
}

/// The object as the drive holds it, read in pieces.
struct RangeReader<'a, 'c> {
    drive: &'a dyn Drive,
    key: &'a str,
    size: u64,
    at: u64,
    buf: Vec<u8>,
    pos: usize,
    error: Option<DriveError>,
    control: &'a Control<'c>,
}

impl Read for RangeReader<'_, '_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        if self.pos >= self.buf.len() {
            if self.at >= self.size {
                return Ok(0);
            }
            if self.control.is_cancelled() {
                return Err(Stopped::io());
            }
            let last = (self.at + PIECE).min(self.size) - 1;
            match self.drive.get_range(self.key, ByteRange::new(self.at, Some(last))) {
                Ok(bytes) => {
                    if bytes.len() as u64 != last - self.at + 1 {
                        self.error = Some(DriveError::Corrupt {
                            key: self.key.to_string(),
                            reason: "the drive sent fewer bytes than asked".to_string(),
                        });
                        return Err(io::Error::other("the drive sent fewer bytes than asked"));
                    }
                    self.at = last + 1;
                    self.buf = bytes;
                    self.pos = 0;
                    self.control.bytes(self.at);
                }
                Err(error) => {
                    let text = error.to_string();
                    self.error = Some(error);
                    return Err(io::Error::other(text));
                }
            }
        }
        let n = out.len().min(self.buf.len() - self.pos);
        if let (Some(dst), Some(src)) = (out.get_mut(..n), self.buf.get(self.pos..self.pos + n)) {
            dst.copy_from_slice(src);
        }
        self.pos += n;
        Ok(n)
    }
}

fn read_failed(reader: &mut RangeReader<'_, '_>, error: io::Error, what: &str) -> OpsError {
    match reader.error.take() {
        Some(drive_error) => OpsError::from(drive_error),
        None => {
            let mut ops = OpsError::from(error);
            ops.message = format!("{what}: {}", ops.message);
            ops
        }
    }
}

/// How many plain bytes a second read holds back until their hash is known to be the one of the first
/// read. A first read keeps 32 bytes for each piece: 4 MB for a backup of 1 TB.
const CHECK_PIECE: usize = 8 * 1024 * 1024;

fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut sha = Sha256Stream::new();
    sha.update(bytes);
    sha.finish()
}

/// A sealed object that was read to its end and is in order. It is the only way to read the object a
/// second time, for example to give a backup to its database after the check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    opened: Opened,
    /// SHA-256 of the head and the envelope. The key of the stream is drawn at random and lies in the
    /// envelope, so two backups never have the same one.
    envelope: [u8; 32],
    /// SHA-256 of each piece of the plain bytes, in order. Whoever made the envelope could seal two
    /// different streams under it.
    pieces: Vec<[u8; 32]>,
}

impl Checked {
    /// What the first read found.
    #[must_use]
    pub fn opened(&self) -> &Opened {
        &self.opened
    }

    /// Reads the object again and writes its plain bytes to `out`. The storage can answer with another
    /// object this time: then the read ends with `Integrity`, and `out` has only bytes that the first
    /// read had seen at the same place.
    ///
    /// # Errors
    ///
    /// As [`open_stream`].
    pub fn read(&self, drive: &dyn Drive, out: &mut dyn Write, secret: &DropSecret, control: &Control<'_>) -> Result<Opened, OpsError> {
        let mut again = Again { checked: self, out, held: Vec::new(), next: 0 };
        let (opened, _) = read_sealed(drive, &self.opened.path, secret, &mut again, control)?;
        Ok(opened)
    }
}

fn another_object(key: &str) -> OpsError {
    OpsError::new(
        OpsErrorKind::Integrity,
        format!(
            "the storage gave another object for \"{key}\" than the one that was checked a moment ago. The read stopped there. \
Somebody can have replaced it in the meantime. Run the command again, and if it happens again, do not trust this storage"
        ),
    )
}

/// Where the plain bytes of a sealed object go.
trait Taker {
    /// The hash of the head and the envelope, before the first chunk.
    fn begin(&mut self, _envelope: [u8; 32], _stored: u64) -> Result<(), OpsError> {
        Ok(())
    }
    fn chunk(&mut self, plain: &[u8]) -> Result<(), OpsError>;
    /// The trailer was right and the object ends there.
    fn end(&mut self) -> Result<(), OpsError>;
}

/// The only read: each chunk goes out when it is opened.
struct Once<'a>(&'a mut dyn Write);

impl Taker for Once<'_> {
    fn chunk(&mut self, plain: &[u8]) -> Result<(), OpsError> {
        self.0.write_all(plain).map_err(OpsError::from)
    }

    fn end(&mut self) -> Result<(), OpsError> {
        self.0.flush().map_err(OpsError::from)
    }
}

/// The first of two reads: the hashes stay, the bytes go nowhere.
struct Look {
    pieces: Vec<[u8; 32]>,
    sha: Sha256Stream,
    held: usize,
}

impl Taker for Look {
    fn chunk(&mut self, plain: &[u8]) -> Result<(), OpsError> {
        self.sha.update(plain);
        self.held += plain.len();
        if self.held >= CHECK_PIECE {
            self.pieces.push(std::mem::replace(&mut self.sha, Sha256Stream::new()).finish());
            self.held = 0;
        }
        Ok(())
    }

    fn end(&mut self) -> Result<(), OpsError> {
        if self.held > 0 {
            self.pieces.push(std::mem::replace(&mut self.sha, Sha256Stream::new()).finish());
            self.held = 0;
        }
        Ok(())
    }
}

/// The second read: a piece goes out when it has the hash of the first read.
struct Again<'a> {
    checked: &'a Checked,
    out: &'a mut dyn Write,
    held: Vec<u8>,
    next: usize,
}

impl Again<'_> {
    fn give(&mut self) -> Result<(), OpsError> {
        if self.checked.pieces.get(self.next) != Some(&sha256(&self.held)) {
            return Err(another_object(&self.checked.opened.path));
        }
        self.out.write_all(&self.held).map_err(OpsError::from)?;
        self.held.clear();
        self.next += 1;
        Ok(())
    }
}

impl Taker for Again<'_> {
    fn begin(&mut self, envelope: [u8; 32], stored: u64) -> Result<(), OpsError> {
        if envelope != self.checked.envelope || stored != self.checked.opened.stored {
            return Err(another_object(&self.checked.opened.path));
        }
        Ok(())
    }

    fn chunk(&mut self, plain: &[u8]) -> Result<(), OpsError> {
        self.held.extend_from_slice(plain);
        if self.held.len() >= CHECK_PIECE {
            return self.give();
        }
        Ok(())
    }

    fn end(&mut self) -> Result<(), OpsError> {
        if !self.held.is_empty() {
            self.give()?;
        }
        if self.next != self.checked.pieces.len() {
            return Err(another_object(&self.checked.opened.path));
        }
        self.out.flush().map_err(OpsError::from)
    }
}

fn reader_of<'a, 'c>(drive: &'a dyn Drive, key: &'a str, control: &'a Control<'c>) -> Result<RangeReader<'a, 'c>, OpsError> {
    check_key(key)?;
    if key.ends_with('/') {
        return Err(OpsError::usage(format!("\"{key}\" is a folder; get reads one object")));
    }
    let info = drive.head(key)?;
    control.set_total(info.size);
    control.stopped()?;
    Ok(RangeReader {
        drive,
        key,
        size: info.size,
        at: 0,
        buf: Vec::new(),
        pos: 0,
        error: None,
        control,
    })
}

/// Opens the sealed object under `key` with `secret` and writes its plain bytes to `out`. Each chunk is
/// checked before it is written, and the end by the trailer.
///
/// A caller that writes a file must write it under a temporary name and rename it when this returns
/// `Ok`: a stream that fails its check has already written the chunks that were good. A caller that
/// checks first and reads later uses [`check_stream`], because the storage can answer the second read
/// with another object.
///
/// # Errors
///
/// `NotFound`, `Denied` (the wrong secret), `Integrity` for an object that is not sealed and for
/// everything that does not check out, `Cancelled`, `Io` for a write error of `out`, and whatever the
/// drive answers.
pub fn open_stream(drive: &dyn Drive, key: &str, out: &mut dyn Write, secret: &DropSecret, control: &Control<'_>) -> Result<Opened, OpsError> {
    read_sealed(drive, key, secret, &mut Once(out), control).map(|(opened, _)| opened)
}

/// Reads the sealed object under `key` to its end and gives nothing out: the check before a second read.
///
/// # Errors
///
/// As [`open_stream`].
pub fn check_stream(drive: &dyn Drive, key: &str, secret: &DropSecret, control: &Control<'_>) -> Result<Checked, OpsError> {
    let mut look = Look { pieces: Vec::new(), sha: Sha256Stream::new(), held: 0 };
    let (opened, envelope) = read_sealed(drive, key, secret, &mut look, control)?;
    Ok(Checked { opened, envelope, pieces: look.pieces })
}

/// Writes the object under `key` to `out` as the storage has it, without a key.
///
/// # Errors
///
/// `NotFound`, `Denied` for a sealed object with [`Unopened::NotSealed`], `Cancelled`, `Io` for a write
/// error of `out`, and whatever the drive answers.
pub fn copy_object(drive: &dyn Drive, key: &str, out: &mut dyn Write, which: Unopened, control: &Control<'_>) -> Result<Copied, OpsError> {
    let what = "get";
    let mut reader = reader_of(drive, key, control)?;
    let mut sha = Sha256Stream::new();
    let mut written = 0u64;
    let mut piece = vec![0u8; 64 * 1024];
    loop {
        let n = read_full(&mut reader, &mut piece).map_err(|e| read_failed(&mut reader, e, what))?;
        let part = piece.get(..n).unwrap_or(&[]);
        if written == 0 && which == Unopened::NotSealed && peek(part).is_ok() {
            return Err(OpsError::new(
                OpsErrorKind::Denied,
                format!("{what}: \"{key}\" is sealed. Give the secret key that opens it (--secret-file)"),
            ));
        }
        sha.update(part);
        out.write_all(part).map_err(OpsError::from)?;
        written += n as u64;
        if n < piece.len() {
            break;
        }
    }
    out.flush().map_err(OpsError::from)?;
    Ok(Copied {
        path: key.to_string(),
        bytes: written,
        sha256: to_hex(&sha.finish()),
    })
}

/// The one reader of sealed objects: what it found, and the hash of the head and the envelope.
fn read_sealed(
    drive: &dyn Drive,
    key: &str,
    secret: &DropSecret,
    taker: &mut dyn Taker,
    control: &Control<'_>,
) -> Result<(Opened, [u8; 32]), OpsError> {
    let what = "get";
    let mut reader = reader_of(drive, key, control)?;
    let stored = reader.size;
    let mut start = vec![0u8; HEAD_LEN + 2];
    let n = read_full(&mut reader, &mut start).map_err(|e| read_failed(&mut reader, e, what))?;
    if !start.starts_with(&MAGIC) {
        return Err(OpsError::new(
            OpsErrorKind::Integrity,
            format!(
                "{what}: \"{key}\" is not a sealed object. Everybody who writes to this storage can have put it there, so nothing of it is used. \
azdrive get --raw shows what it is"
            ),
        ));
    }
    if n < start.len() {
        return Err(drop_error(&DropError::Truncated, what));
    }
    let length = envelope_len(start.get(HEAD_LEN..).unwrap_or(&[])).map_err(|e| drop_error(&e, what))?;
    let mut envelope = vec![0u8; length];
    let n = read_full(&mut reader, &mut envelope).map_err(|e| read_failed(&mut reader, e, what))?;
    if n < length {
        return Err(drop_error(&DropError::Truncated, what));
    }
    let envelope_hash = sha256(&[start.as_slice(), envelope.as_slice()].concat());
    taker.begin(envelope_hash, stored)?;
    let mut opener =
        StreamOpener::new(secret, SUITES, start.get(..HEAD_LEN).unwrap_or(&[]), &envelope).map_err(|e| drop_error(&e, what))?;
    let mut bytes = 0u64;
    let mut plain: Vec<u8> = Vec::new();
    let mut frame: Vec<u8> = Vec::new();
    let sha256 = loop {
        control.stopped()?;
        let mut word = [0u8; WORD_LEN];
        let n = read_full(&mut reader, &mut word).map_err(|e| read_failed(&mut reader, e, what))?;
        if n < WORD_LEN {
            return Err(drop_error(&DropError::Truncated, what));
        }
        let (len, last) = parse_word(word);
        if len > opener.max_frame_len() {
            return Err(OpsError::new(
                OpsErrorKind::Integrity,
                format!("{what}: a chunk of \"{key}\" is larger than the stream's head allows"),
            ));
        }
        frame.resize(len, 0);
        let got = read_full(&mut reader, &mut frame).map_err(|e| read_failed(&mut reader, e, what))?;
        if got < len {
            return Err(drop_error(&DropError::Truncated, what));
        }
        plain.clear();
        match opener.open_frame(&frame, last, &mut plain).map_err(|e| drop_error(&e, what))? {
            Frame::Data(_) => {
                taker.chunk(&plain)?;
                bytes += plain.len() as u64;
            }
            Frame::End(trailer) => {
                let mut one = [0u8; 1];
                let extra = read_full(&mut reader, &mut one).map_err(|e| read_failed(&mut reader, e, what))?;
                if extra != 0 {
                    return Err(drop_error(&DropError::BadRecord("data-after-end"), what));
                }
                break trailer.sha256;
            }
        }
    };
    taker.end()?;
    let opened = Opened {
        path: key.to_string(),
        bytes,
        stored,
        sha256,
        key_id: to_hex(&opener.key_id()),
        meta: opener.meta().clone(),
    };
    Ok((opened, envelope_hash))
}

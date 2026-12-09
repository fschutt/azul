//! The sealed stream (`AZBK` 1): a big file, or a pipe, sealed to a PUBLIC key a chunk at a time.
//!
//! A drop ([`crate::seal`]) holds at most 64 MiB and is sealed in one piece. A database dump is
//! bigger and its length is not known when it starts. So the key is sealed once and the data
//! goes through a stream cipher in chunks. The machine that writes holds the public key only: it
//! can seal and never open.
//!
//! ```text
//! head      "AZBK" | fmt 1 | flags | chunk_log2 | 0                                      8 bytes
//!           flags bit 0: the data of every chunk is raw deflate
//! envelope  u16 BE length | an AZX envelope (header with suite and key id, then the payload of
//!           `azlin_drop::seal`) of: file key (32) || nonce prefix (16) || metadata JSON
//! frames    u32 BE word | sealed chunk
//!           word bit 31: this is the last frame (the trailer), bits 0 to 30: the sealed length
//!           sealed chunk = XChaCha20-Poly1305 (tag included)
//!           key   = the file key
//!           nonce = nonce prefix (16) || chunk counter (u64 BE, from 0)
//!           aad   = head (8) || counter (u64 BE) || last flag (1 byte)
//! trailer   the plain text of the last frame: {"bytes": N, "sha256": "<hex>"} of the plain stream
//! ```
//!
//! What this gives: a changed, dropped, repeated or reordered chunk fails (the counter is in the
//! nonce and in the aad). A stream that ends before its trailer is [`DropError::Truncated`] (the
//! reader calls [`StreamOpener::end_of_input`]). Data after the trailer is refused. The metadata
//! (the set, the time, the tool) is inside the sealed envelope, so a bucket writer cannot change
//! it. A bucket writer can still replace a whole stream by an older valid one: the reader
//! compares the metadata with the object's name and the bucket keeps versions.
//!
//! The sealing is the role `drop.seal` of [`crate::seal`] (suite 5 today: the suite and the key id
//! are in the envelope's header, so a stronger suite later changes no byte here) and the role
//! `aead` of [`crate::suite`]. No primitive crate is named here.
//!
//! No files and no clock: the caller reads and writes. The caps: a frame is at most
//! [`StreamOpener::max_frame_len`] bytes, an envelope [`MAX_ENVELOPE`], the metadata
//! [`MAX_META_BYTES`]; a decompressed chunk at most the chunk size.

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    entropy::Entropy,
    error::DropError,
    handover::to_hex,
    header::{Header, HEADER_LEN},
    keys::{DropPublic, DropSecret},
    seal,
    suite::{self, Sha256Stream, NONCE_LEN, TAG_LEN, WRAP_KEY_LEN},
};

/// The first four bytes of a stream.
pub static MAGIC: [u8; 4] = *b"AZBK";
/// The format version of the head and the frames.
pub const FMT_VER: u8 = 1;
/// Flag bit 0: the data of every chunk is raw deflate.
pub const FLAG_DEFLATE: u8 = 1;
/// Bytes of the head.
pub const HEAD_LEN: usize = 8;
/// The default chunk size is `1 << 20`: 1 MiB.
pub const DEFAULT_CHUNK_LOG2: u8 = 20;
/// The smallest chunk size is `1 << 12`: 4 KiB.
pub const MIN_CHUNK_LOG2: u8 = 12;
/// The largest chunk size is `1 << 24`: 16 MiB.
pub const MAX_CHUNK_LOG2: u8 = 24;
/// The most bytes an envelope may have.
pub const MAX_ENVELOPE: usize = 16 * 1024;
/// The most bytes the metadata JSON may have.
pub const MAX_META_BYTES: usize = 4096;
/// The most characters of one text field of the metadata (a longer one is cut).
pub const MAX_FIELD_CHARS: usize = 200;
/// What a stream is bound to: the same for every stream of this format version.
pub static CONTEXT: &[u8] = b"azdrive/stream/1";
/// The bytes of a frame's length word.
pub const WORD_LEN: usize = 4;
/// The bytes a peek needs: the head, the envelope's length and the envelope's header.
pub const PEEK_LEN: usize = HEAD_LEN + 2 + HEADER_LEN;

const KEY_LEN: usize = WRAP_KEY_LEN;
const PREFIX_LEN: usize = NONCE_LEN - 8;
const LAST_BIT: u32 = 1 << 31;

/// What the envelope says about the stream, sealed with the key.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamMeta {
    /// The layout of this record: 1.
    #[serde(default)]
    pub v: u8,
    /// The backup set: one database, one command, one folder.
    #[serde(default)]
    pub set: String,
    /// When the stream was started, seconds since 1970.
    #[serde(default)]
    pub created: u64,
    /// `postgres`, `mysql`, `sqlite`, `command`, `file`, ...
    #[serde(default)]
    pub engine: String,
    /// What the bytes are: `pgdump`, `sql`, `sqlite`, `archive`, `rdb`, `raw`, ...
    #[serde(default)]
    pub kind: String,
    /// The tool that wrote the bytes and its version, as the tool said it.
    #[serde(default)]
    pub tool: String,
    /// The host the stream was made on.
    #[serde(default)]
    pub host: String,
}

fn capped(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(MAX_FIELD_CHARS)
        .collect()
}

impl StreamMeta {
    /// A record with every text cut to [`MAX_FIELD_CHARS`] and its control characters taken out.
    #[must_use]
    pub fn new(
        set: &str,
        created: u64,
        engine: &str,
        kind: &str,
        tool: &str,
        host: &str,
    ) -> StreamMeta {
        StreamMeta {
            v: 1,
            set: capped(set),
            created,
            engine: capped(engine),
            kind: capped(kind),
            tool: capped(tool),
            host: capped(host),
        }
    }
}

/// What the last frame says: how many plain bytes there were and their SHA-256.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trailer {
    pub bytes: u64,
    /// 64 lowercase hexadecimal digits.
    pub sha256: String,
}

/// What a peek at the first bytes of an object finds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Peek {
    pub flags: u8,
    pub chunk_log2: u8,
    /// The envelope's suite.
    pub suite: u16,
    /// The key the envelope is sealed to.
    pub key_id: [u8; 16],
}

/// The head of a stream: its flags and its chunk size, checked.
fn parse_head(head: &[u8]) -> Result<(u8, u8), DropError> {
    let Some(bytes) = head.get(..HEAD_LEN) else {
        return Err(DropError::Truncated);
    };
    if bytes.get(..4) != Some(&MAGIC[..]) {
        return Err(DropError::BadMagic);
    }
    let fmt = bytes.get(4).copied().unwrap_or(0);
    if fmt != FMT_VER {
        return Err(DropError::UnknownFormat(fmt));
    }
    let flags = bytes.get(5).copied().unwrap_or(0);
    if flags & !FLAG_DEFLATE != 0 {
        return Err(DropError::UnknownFlags(flags));
    }
    let chunk_log2 = bytes.get(6).copied().unwrap_or(0);
    if !(MIN_CHUNK_LOG2..=MAX_CHUNK_LOG2).contains(&chunk_log2) {
        return Err(DropError::BadRecord("chunk-size"));
    }
    if bytes.get(7).copied().unwrap_or(1) != 0 {
        return Err(DropError::UnknownFlags(bytes.get(7).copied().unwrap_or(1)));
    }
    Ok((flags, chunk_log2))
}

/// Looks at the first [`PEEK_LEN`] bytes of an object: is it a stream, and which key opens it.
/// It opens nothing and needs no secret: what retention asks before it deletes.
///
/// # Errors
///
/// [`DropError::Truncated`] for fewer than [`PEEK_LEN`] bytes, [`DropError::BadMagic`] for an object
/// that is not a stream, the errors of the header and of the head.
pub fn peek(first: &[u8]) -> Result<Peek, DropError> {
    let (flags, chunk_log2) = parse_head(first)?;
    let Some(envelope_head) = first.get(HEAD_LEN + 2..PEEK_LEN) else {
        return Err(DropError::Truncated);
    };
    let header = Header::decode(envelope_head)?;
    Ok(Peek {
        flags,
        chunk_log2,
        suite: header.suite,
        key_id: header.key_id,
    })
}

/// The frame word of a sealed length and a last flag.
fn word_of(len: usize, last: bool) -> Result<[u8; WORD_LEN], DropError> {
    let len = u32::try_from(len).map_err(|_| DropError::TooLarge {
        max: LAST_BIT as usize - 1,
    })?;
    if len >= LAST_BIT {
        return Err(DropError::TooLarge {
            max: LAST_BIT as usize - 1,
        });
    }
    Ok((len | if last { LAST_BIT } else { 0 }).to_be_bytes())
}

/// The sealed length and the last flag of a frame word.
#[must_use]
pub fn parse_word(word: [u8; WORD_LEN]) -> (usize, bool) {
    let value = u32::from_be_bytes(word);
    ((value & !LAST_BIT) as usize, value & LAST_BIT != 0)
}

fn nonce_of(prefix: &[u8; PREFIX_LEN], counter: u64) -> [u8; NONCE_LEN] {
    let mut nonce = [0u8; NONCE_LEN];
    if let Some(front) = nonce.get_mut(..PREFIX_LEN) {
        front.copy_from_slice(prefix);
    }
    if let Some(back) = nonce.get_mut(PREFIX_LEN..) {
        back.copy_from_slice(&counter.to_be_bytes());
    }
    nonce
}

fn aad_of(head: &[u8; HEAD_LEN], counter: u64, last: bool) -> [u8; HEAD_LEN + 9] {
    let mut aad = [0u8; HEAD_LEN + 9];
    if let Some(front) = aad.get_mut(..HEAD_LEN) {
        front.copy_from_slice(head);
    }
    if let Some(middle) = aad.get_mut(HEAD_LEN..HEAD_LEN + 8) {
        middle.copy_from_slice(&counter.to_be_bytes());
    }
    if let Some(end) = aad.get_mut(HEAD_LEN + 8) {
        *end = u8::from(last);
    }
    aad
}

/// Seals a stream chunk by chunk. The caller writes what each call returns, in order.
pub struct StreamSealer {
    key: Zeroizing<[u8; KEY_LEN]>,
    prefix: [u8; PREFIX_LEN],
    head: [u8; HEAD_LEN],
    flags: u8,
    chunk_size: usize,
    counter: u64,
    sha: Sha256Stream,
    bytes: u64,
}

impl StreamSealer {
    /// Starts a stream to `to`. Returns the sealer and the first bytes of the stream (the head
    /// and the envelope), which the caller writes first. `chunk_log2` is held between
    /// [`MIN_CHUNK_LOG2`] and [`MAX_CHUNK_LOG2`].
    ///
    /// # Errors
    ///
    /// [`DropError::Entropy`] and the errors of [`seal::seal`]; [`DropError::BadPlain`] for
    /// metadata that does not fit [`MAX_META_BYTES`].
    pub fn start(
        to: &DropPublic,
        meta: &StreamMeta,
        deflate: bool,
        chunk_log2: u8,
        ent: &mut dyn Entropy,
    ) -> Result<(StreamSealer, Vec<u8>), DropError> {
        let chunk_log2 = chunk_log2.clamp(MIN_CHUNK_LOG2, MAX_CHUNK_LOG2);
        let flags = if deflate { FLAG_DEFLATE } else { 0 };
        let head = [b'A', b'Z', b'B', b'K', FMT_VER, flags, chunk_log2, 0];
        let mut drawn = Zeroizing::new([0u8; KEY_LEN + PREFIX_LEN]);
        let slot: &mut [u8] = &mut *drawn;
        ent.fill(slot).map_err(|_| DropError::Entropy)?;
        let mut key = Zeroizing::new([0u8; KEY_LEN]);
        let mut prefix = [0u8; PREFIX_LEN];
        key.copy_from_slice(drawn.get(..KEY_LEN).ok_or(DropError::Truncated)?);
        prefix.copy_from_slice(drawn.get(KEY_LEN..).ok_or(DropError::Truncated)?);
        let mut record = meta.clone();
        record.v = 1;
        let json = serde_json::to_vec(&record).map_err(|_| DropError::BadPlain("meta"))?;
        if json.len() > MAX_META_BYTES {
            return Err(DropError::BadPlain("meta-size"));
        }
        let mut plain = Zeroizing::new(Vec::with_capacity(KEY_LEN + PREFIX_LEN + json.len()));
        plain.extend_from_slice(key.as_slice());
        plain.extend_from_slice(&prefix);
        plain.extend_from_slice(&json);
        let envelope = seal::seal(to, CONTEXT, &plain, ent)?;
        if envelope.len() > MAX_ENVELOPE {
            return Err(DropError::TooLarge { max: MAX_ENVELOPE });
        }
        let length = u16::try_from(envelope.len()).map_err(|_| DropError::TooLarge {
            max: MAX_ENVELOPE,
        })?;
        let mut first = Vec::with_capacity(HEAD_LEN + 2 + envelope.len());
        first.extend_from_slice(&head);
        first.extend_from_slice(&length.to_be_bytes());
        first.extend_from_slice(&envelope);
        Ok((
            StreamSealer {
                key,
                prefix,
                head,
                flags,
                chunk_size: 1usize << chunk_log2,
                counter: 0,
                sha: Sha256Stream::new(),
                bytes: 0,
            },
            first,
        ))
    }

    /// How many plain bytes one call of [`StreamSealer::seal_chunk`] takes at most.
    #[must_use]
    pub fn chunk_size(&self) -> usize {
        self.chunk_size
    }

    /// How many plain bytes went in so far.
    #[must_use]
    pub fn plain_bytes(&self) -> u64 {
        self.bytes
    }

    fn frame(&mut self, last: bool, payload: &[u8]) -> Result<Vec<u8>, DropError> {
        let nonce = nonce_of(&self.prefix, self.counter);
        let aad = aad_of(&self.head, self.counter, last);
        let sealed = suite::chunk_seal(&self.key, &nonce, &aad, payload)?;
        let word = word_of(sealed.len(), last)?;
        self.counter += 1;
        let mut out = Vec::with_capacity(WORD_LEN + sealed.len());
        out.extend_from_slice(&word);
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    /// The frame of `data`, at most [`StreamSealer::chunk_size`] plain bytes. An empty `data`
    /// gives no frame (an empty vector).
    ///
    /// # Errors
    ///
    /// [`DropError::TooLarge`] for more than a chunk, [`DropError::Auth`] if the cipher refused.
    pub fn seal_chunk(&mut self, data: &[u8]) -> Result<Vec<u8>, DropError> {
        if data.len() > self.chunk_size {
            return Err(DropError::TooLarge {
                max: self.chunk_size,
            });
        }
        if data.is_empty() {
            return Ok(Vec::new());
        }
        self.sha.update(data);
        self.bytes += data.len() as u64;
        if self.flags & FLAG_DEFLATE != 0 {
            let packed = miniz_oxide::deflate::compress_to_vec(data, 6);
            self.frame(false, &packed)
        } else {
            self.frame(false, data)
        }
    }

    /// The last frame, with the trailer. The stream is complete when the caller has written it.
    ///
    /// # Errors
    ///
    /// [`DropError::Auth`] if the cipher refused.
    pub fn finish(mut self) -> Result<(Vec<u8>, Trailer), DropError> {
        let sha = std::mem::take(&mut self.sha);
        let trailer = Trailer {
            bytes: self.bytes,
            sha256: to_hex(&sha.finish()),
        };
        let json = serde_json::to_vec(&trailer).map_err(|_| DropError::BadPlain("trailer"))?;
        let frame = self.frame(true, &json)?;
        Ok((frame, trailer))
    }
}

/// What [`StreamOpener::open_frame`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Frame {
    /// A chunk: this many plain bytes were appended to the output.
    Data(usize),
    /// The last frame; its trailer matched the plain bytes that came before.
    End(Trailer),
}

/// Opens a stream chunk by chunk.
pub struct StreamOpener {
    key: Zeroizing<[u8; KEY_LEN]>,
    prefix: [u8; PREFIX_LEN],
    head: [u8; HEAD_LEN],
    flags: u8,
    chunk_size: usize,
    counter: u64,
    sha: Sha256Stream,
    bytes: u64,
    meta: StreamMeta,
    key_id: [u8; 16],
    end: Option<Trailer>,
}

/// How many bytes follow the head: the length of the envelope.
///
/// # Errors
///
/// [`DropError::Truncated`] for fewer than two bytes, [`DropError::TooLarge`] for an envelope over
/// [`MAX_ENVELOPE`] and [`DropError::Truncated`] for one that is empty or shorter than its header.
pub fn envelope_len(two: &[u8]) -> Result<usize, DropError> {
    let (Some(a), Some(b)) = (two.first(), two.get(1)) else {
        return Err(DropError::Truncated);
    };
    let len = usize::from(u16::from_be_bytes([*a, *b]));
    if len > MAX_ENVELOPE {
        return Err(DropError::TooLarge { max: MAX_ENVELOPE });
    }
    if len < HEADER_LEN {
        return Err(DropError::Truncated);
    }
    Ok(len)
}

impl StreamOpener {
    /// Opens the head and the envelope. `head` is the first [`HEAD_LEN`] bytes of the stream, `envelope`
    /// the bytes after the two length bytes ([`envelope_len`] says how many).
    ///
    /// # Errors
    ///
    /// The errors of the head, [`DropError::WrongKey`] for an envelope sealed to another key,
    /// [`DropError::Auth`] for a changed byte, [`DropError::UnknownSuite`] and
    /// [`DropError::Refused`] as [`seal::open`], [`DropError::BadPlain`] for metadata that does
    /// not parse.
    pub fn new(
        secret: &DropSecret,
        accepted: &[u16],
        head: &[u8],
        envelope: &[u8],
    ) -> Result<StreamOpener, DropError> {
        let (flags, chunk_log2) = parse_head(head)?;
        let mut head_bytes = [0u8; HEAD_LEN];
        head_bytes.copy_from_slice(head.get(..HEAD_LEN).ok_or(DropError::Truncated)?);
        let header = Header::decode(envelope)?;
        let plain = seal::open(secret, accepted, CONTEXT, envelope)?;
        if plain.len() < KEY_LEN + PREFIX_LEN {
            return Err(DropError::Truncated);
        }
        let mut key = Zeroizing::new([0u8; KEY_LEN]);
        let mut prefix = [0u8; PREFIX_LEN];
        key.copy_from_slice(plain.get(..KEY_LEN).ok_or(DropError::Truncated)?);
        prefix.copy_from_slice(
            plain
                .get(KEY_LEN..KEY_LEN + PREFIX_LEN)
                .ok_or(DropError::Truncated)?,
        );
        let json = plain
            .get(KEY_LEN + PREFIX_LEN..)
            .ok_or(DropError::Truncated)?;
        if json.len() > MAX_META_BYTES {
            return Err(DropError::BadPlain("meta-size"));
        }
        let meta: StreamMeta =
            serde_json::from_slice(json).map_err(|_| DropError::BadPlain("meta"))?;
        if meta.v != 1 {
            return Err(DropError::BadPlain("layout"));
        }
        Ok(StreamOpener {
            key,
            prefix,
            head: head_bytes,
            flags,
            chunk_size: 1usize << chunk_log2,
            counter: 0,
            sha: Sha256Stream::new(),
            bytes: 0,
            meta,
            key_id: header.key_id,
            end: None,
        })
    }

    /// What the envelope says (authenticated).
    #[must_use]
    pub fn meta(&self) -> &StreamMeta {
        &self.meta
    }

    /// The key the envelope was sealed to.
    #[must_use]
    pub fn key_id(&self) -> [u8; 16] {
        self.key_id
    }

    /// Whether the data of every chunk is deflated.
    #[must_use]
    pub fn deflated(&self) -> bool {
        self.flags & FLAG_DEFLATE != 0
    }

    /// The most a frame's sealed length may be: read no more than this for a frame.
    #[must_use]
    pub fn max_frame_len(&self) -> usize {
        self.chunk_size + self.chunk_size / 16 + 1024 + TAG_LEN
    }

    /// The trailer, once the last frame was opened.
    #[must_use]
    pub fn trailer(&self) -> Option<&Trailer> {
        self.end.as_ref()
    }

    /// Opens one frame. `sealed` is the bytes after the frame's word, `last` its flag
    /// ([`parse_word`]). A chunk's plain bytes are appended to `out`.
    ///
    /// # Errors
    ///
    /// [`DropError::TooLarge`] for a frame over [`StreamOpener::max_frame_len`],
    /// [`DropError::Auth`] for a changed, moved, repeated or dropped chunk, [`DropError::BadPlain`]
    /// for data that does not inflate, [`DropError::BadRecord`] for a frame after the last, a
    /// trailer that does not parse and a trailer that does not match the plain bytes.
    pub fn open_frame(
        &mut self,
        sealed: &[u8],
        last: bool,
        out: &mut Vec<u8>,
    ) -> Result<Frame, DropError> {
        if self.end.is_some() {
            return Err(DropError::BadRecord("data-after-end"));
        }
        if sealed.len() > self.max_frame_len() {
            return Err(DropError::TooLarge {
                max: self.max_frame_len(),
            });
        }
        let nonce = nonce_of(&self.prefix, self.counter);
        let aad = aad_of(&self.head, self.counter, last);
        let plain = suite::chunk_open(&self.key, &nonce, &aad, sealed)?;
        self.counter += 1;
        if last {
            let trailer: Trailer =
                serde_json::from_slice(&plain).map_err(|_| DropError::BadRecord("trailer"))?;
            let sha = std::mem::take(&mut self.sha);
            let seen = to_hex(&sha.finish());
            if trailer.bytes != self.bytes || trailer.sha256 != seen {
                return Err(DropError::BadRecord("trailer-mismatch"));
            }
            self.end = Some(trailer.clone());
            return Ok(Frame::End(trailer));
        }
        let before = out.len();
        if self.flags & FLAG_DEFLATE != 0 {
            let inflated =
                miniz_oxide::inflate::decompress_to_vec_with_limit(&plain, self.chunk_size)
                    .map_err(|_| DropError::BadPlain("deflate"))?;
            out.extend_from_slice(&inflated);
        } else {
            if plain.len() > self.chunk_size {
                return Err(DropError::TooLarge {
                    max: self.chunk_size,
                });
            }
            out.extend_from_slice(&plain);
        }
        let added = out.len() - before;
        if let Some(fresh) = out.get(before..) {
            self.sha.update(fresh);
        }
        self.bytes += added as u64;
        Ok(Frame::Data(added))
    }

    /// Call it when the input ends: a stream that ended before its last frame is cut.
    ///
    /// # Errors
    ///
    /// [`DropError::Truncated`].
    pub fn end_of_input(&self) -> Result<(), DropError> {
        if self.end.is_some() {
            Ok(())
        } else {
            Err(DropError::Truncated)
        }
    }
}

/// A whole stream of `data` in memory: for small objects and for tests. A big stream goes through
/// [`StreamSealer`] a chunk at a time.
///
/// # Errors
///
/// The errors of [`StreamSealer::start`] and [`StreamSealer::seal_chunk`].
pub fn seal_all(
    to: &DropPublic,
    meta: &StreamMeta,
    deflate: bool,
    chunk_log2: u8,
    data: &[u8],
    ent: &mut dyn Entropy,
) -> Result<Vec<u8>, DropError> {
    let (mut sealer, mut out) = StreamSealer::start(to, meta, deflate, chunk_log2, ent)?;
    for piece in data.chunks(sealer.chunk_size()) {
        out.extend_from_slice(&sealer.seal_chunk(piece)?);
    }
    let (last, _) = sealer.finish()?;
    out.extend_from_slice(&last);
    Ok(out)
}

/// What [`open_all`] found: the plain bytes, the metadata and the trailer.
#[derive(Debug)]
pub struct Opened {
    pub plain: Vec<u8>,
    pub meta: StreamMeta,
    pub trailer: Trailer,
}

/// A whole stream held in memory, opened.
///
/// # Errors
///
/// Every error of [`StreamOpener`]; [`DropError::Truncated`] for a stream that ends early,
/// [`DropError::BadRecord`] for bytes after the last frame.
pub fn open_all(
    secret: &DropSecret,
    accepted: &[u16],
    stream: &[u8],
) -> Result<Opened, DropError> {
    let head = stream.get(..HEAD_LEN).ok_or(DropError::Truncated)?;
    let length = envelope_len(stream.get(HEAD_LEN..HEAD_LEN + 2).ok_or(DropError::Truncated)?)?;
    let start = HEAD_LEN + 2;
    let envelope = stream
        .get(start..start + length)
        .ok_or(DropError::Truncated)?;
    let mut opener = StreamOpener::new(secret, accepted, head, envelope)?;
    let mut at = start + length;
    let mut plain = Vec::new();
    loop {
        let Some(word) = stream.get(at..at + WORD_LEN) else {
            opener.end_of_input()?;
            break;
        };
        let mut word_bytes = [0u8; WORD_LEN];
        word_bytes.copy_from_slice(word);
        let (len, last) = parse_word(word_bytes);
        let begin = at + WORD_LEN;
        let sealed = stream.get(begin..begin + len).ok_or(DropError::Truncated)?;
        at = begin + len;
        if let Frame::End(_) = opener.open_frame(sealed, last, &mut plain)? {
            if at != stream.len() {
                return Err(DropError::BadRecord("data-after-end"));
            }
            break;
        }
    }
    let trailer = opener
        .trailer()
        .cloned()
        .ok_or(DropError::Truncated)?;
    Ok(Opened {
        plain,
        meta: opener.meta().clone(),
        trailer,
    })
}

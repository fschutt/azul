//! The JPEG transform: every JPEG image in the file is recompressed with Lepton, bit-exact,
//! about a fifth smaller; everything around them is kept as it is.
//!
//! The transformed stream is a list of records:
//!
//! ```text
//! 0x00 literal   u32 length, the bytes
//! 0x01 lepton    u32 length of the JPEG, u16 width, u16 height, u32 length of the Lepton data,
//!                the Lepton data
//! 0xFF end       nothing may follow
//! ```
//!
//! All integers little endian. The width and height bound what the decoder lets Lepton
//! allocate (it refuses an image larger than the record says), so a damaged record cannot make
//! a decode run out of memory.
//!
//! Lepton cannot be stopped midway, so the time budget is checked before each image, from the
//! pace of the images done so far (or a conservative default for the first). An image that
//! does not fit the budget or the memory cap stays a literal; the file is still transformed.
//! Decoding and verifying share one record parser: what the verify accepted is what a decode
//! does later.

use std::{
    io::{Cursor, Read, Write},
    panic::{catch_unwind, AssertUnwindSafe},
    time::Instant,
};

use lepton_jpeg::{EnabledFeatures, LeptonThreadPool};
use zeroize::Zeroizing;

use super::scan::{find_jpegs, JpegSpan};
use crate::{
    detect::Kind,
    error::{damaged, Error},
    options::{Limits, Options},
    segment::worth_it,
};

const TAG_LITERAL: u8 = 0x00;
const TAG_LEPTON: u8 = 0x01;
const TAG_END: u8 = 0xFF;

/// The smallest JPEG file the transform tries, and the smallest picture it looks for inside
/// another file (thumbnails and icons save a few hundred bytes, not worth a Lepton run).
pub(crate) const MIN_JPEG_FILE: usize = 2 * 1024;
pub(crate) const MIN_EMBEDDED_JPEG: usize = 16 * 1024;
/// Lepton's encode pace before any image was timed, per thread (an M2 core does about
/// 4.8 MB/s; a phone core about half). Its verifying decode takes about as long again.
const DEFAULT_ENCODE_BYTES_PER_SEC: f64 = 2.0e6;
/// What Lepton needs beyond the coefficients: its tables, per-thread state, buffers.
const LEPTON_OVERHEAD: u64 = 24 << 20;
/// Literal records are copied in pieces of this size.
const COPY_CHUNK: usize = 64 * 1024;

/// What the forward transform did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JpegStats {
    /// Images the scan found.
    pub found: u32,
    /// Images stored as Lepton data, and their bytes before and after.
    pub recompressed: u32,
    pub bytes_in: u64,
    pub bytes_out: u64,
    /// Images left as they were: over the time budget, over the memory cap, or refused by
    /// Lepton (it failed, saved under 5 %, or its output did not decode to the image).
    pub over_budget: u32,
    pub over_memory: u32,
    pub refused: u32,
}

/// A thread pool that starts one short-lived thread per task: no global state, nothing left
/// running once the image is done.
struct SpawnPool {
    threads: usize,
}

impl LeptonThreadPool for SpawnPool {
    fn max_parallelism(&self) -> usize {
        self.threads.max(1)
    }

    fn run(&self, f: Box<dyn FnOnce() + Send + 'static>) {
        std::thread::spawn(f);
    }
}

fn file_size(len: usize) -> Result<u32, Error> {
    u32::try_from(len).map_err(|_| Error::Limit(String::from("a JPEG over 4 GiB")))
}

/// Lepton output of the JPEG `jpeg` (the bytes of `span`).
fn lepton_encode(jpeg: &[u8], span: &JpegSpan, threads: usize) -> Result<Vec<u8>, Error> {
    let mut features = EnabledFeatures::compat_lepton_vector_write();
    features.max_jpeg_width = u32::from(span.width);
    features.max_jpeg_height = u32::from(span.height);
    features.max_jpeg_file_size = file_size(jpeg.len())?;
    features.max_processor_threads = u32::try_from(threads.max(1)).unwrap_or(1);
    let pool = SpawnPool { threads };
    let mut out = Vec::with_capacity(jpeg.len());
    // Lepton returns errors for bad input; a panic would be its bug, and still only means
    // that this image stays as it is.
    let result = catch_unwind(AssertUnwindSafe(|| {
        lepton_jpeg::encode_lepton(
            &mut Cursor::new(jpeg),
            &mut Cursor::new(&mut out),
            &features,
            &pool,
        )
    }));
    match result {
        Ok(Ok(_)) => Ok(out),
        Ok(Err(e)) => Err(Error::Codec(format!("lepton encode: {e}"))),
        Err(_) => Err(Error::Codec(String::from("lepton encode panicked"))),
    }
}

/// The JPEG of `lepton`, which must be exactly `jpeg_len` bytes of a `width` x `height` image.
fn lepton_decode(
    lepton: &[u8],
    jpeg_len: usize,
    width: u16,
    height: u16,
    threads: usize,
) -> Result<Zeroizing<Vec<u8>>, Error> {
    let mut features = EnabledFeatures::compat_lepton_vector_read();
    features.max_jpeg_width = u32::from(width);
    features.max_jpeg_height = u32::from(height);
    features.max_jpeg_file_size = file_size(jpeg_len)?;
    features.max_processor_threads = u32::try_from(threads.max(1)).unwrap_or(1);
    let pool = SpawnPool { threads };
    let mut out = Zeroizing::new(Vec::with_capacity(jpeg_len));
    let result = catch_unwind(AssertUnwindSafe(|| {
        lepton_jpeg::decode_lepton(&mut Cursor::new(lepton), &mut *out, &features, &pool)
    }));
    match result {
        Ok(Ok(_)) => {}
        Ok(Err(e)) => return Err(damaged(format!("a Lepton record does not decode: {e}"))),
        Err(_) => return Err(damaged("a Lepton record does not decode (Lepton panicked)")),
    }
    if out.len() != jpeg_len {
        return Err(damaged(
            "a Lepton record decodes to another length than it says",
        ));
    }
    Ok(out)
}

/// One record of the transformed stream, while it is built.
enum Piece<'a> {
    Literal(&'a [u8]),
    Lepton { span: JpegSpan, data: Vec<u8> },
}

/// The JPEG transform of `input` (a file of `kind`), with what it did; or why there is none.
/// The result was decoded and compared with `input` before it is returned.
pub(crate) fn forward(
    input: &[u8],
    kind: Kind,
    options: &Options,
) -> Result<(Zeroizing<Vec<u8>>, JpegStats), String> {
    let limits = &options.limits;
    let min_len = if kind == Kind::Jpeg {
        MIN_JPEG_FILE
    } else {
        MIN_EMBEDDED_JPEG
    };
    let spans = find_jpegs(input, min_len);
    let mut stats = JpegStats {
        found: u32::try_from(spans.len()).unwrap_or(u32::MAX),
        ..JpegStats::default()
    };
    if spans.is_empty() {
        return Err(String::from("no JPEG image found"));
    }
    let started = Instant::now();
    let budget = limits.transform_time.for_len(input.len() as u64).as_secs_f64();
    let threads = options.threads.max(1);
    // More threads help less than linearly: Lepton splits an image into horizontal bands.
    let default_pace = DEFAULT_ENCODE_BYTES_PER_SEC * (1.0 + 0.75 * (threads.min(8) as f64 - 1.0));
    let (mut encoded_bytes, mut encode_secs) = (0u64, 0f64);
    let mut held = 0u64;
    let mut pieces = Vec::with_capacity(spans.len() * 2 + 1);
    let mut at = 0;
    for span in spans {
        if span.start > at {
            pieces.push(Piece::Literal(&input[at..span.start]));
        }
        at = span.end;
        let jpeg = &input[span.start..span.end];
        // Time: what was spent, the verify still owed for the images done (about their
        // encode time), and this image's encode and verify at the pace so far.
        let pace = if encoded_bytes > 0 && encode_secs > 0.0 {
            encoded_bytes as f64 / encode_secs
        } else {
            default_pace
        };
        let projected = 2.0 * span.len() as f64 / pace;
        if started.elapsed().as_secs_f64() + encode_secs + projected > budget {
            stats.over_budget += 1;
            pieces.push(Piece::Literal(jpeg));
            continue;
        }
        // Memory: the input, the Lepton data kept so far, this image's coefficients, its
        // Lepton output and its verifying decode.
        let need = (input.len() as u64)
            .saturating_add(held)
            .saturating_add(span.coefficient_bytes)
            .saturating_add(2 * span.len() as u64)
            .saturating_add(LEPTON_OVERHEAD);
        if span.pixels() > limits.max_jpeg_pixels || need > limits.max_memory {
            stats.over_memory += 1;
            pieces.push(Piece::Literal(jpeg));
            continue;
        }
        let image_started = Instant::now();
        let encoded = lepton_encode(jpeg, &span, threads);
        encode_secs += image_started.elapsed().as_secs_f64();
        encoded_bytes += span.len() as u64;
        match encoded {
            Ok(data) if worth_it(data.len(), jpeg.len()) => {
                held += data.len() as u64;
                pieces.push(Piece::Lepton { span, data });
            }
            _ => {
                stats.refused += 1;
                pieces.push(Piece::Literal(jpeg));
            }
        }
    }
    if at < input.len() {
        pieces.push(Piece::Literal(&input[at..]));
    }
    // Verify by decoding: a Lepton record that does not give back its image becomes a
    // literal, and the stream is verified again.
    for _round in 0..2 {
        if !pieces.iter().any(|p| matches!(p, Piece::Lepton { .. })) {
            return Err(format!(
                "no JPEG image recompressed ({} found: {} over the time budget, {} over the \
                 memory cap, {} refused by Lepton)",
                stats.found, stats.over_budget, stats.over_memory, stats.refused
            ));
        }
        let stream = write_records(&pieces).map_err(|e| e.to_string())?;
        let mut check = CompareSink {
            expected: input,
            at: 0,
            same: true,
            bad: Vec::new(),
        };
        let decoded = decode_records(&mut Cursor::new(&stream[..]), &mut check, limits, threads);
        if decoded.is_ok() && check.same && check.bad.is_empty() && check.at == input.len() {
            for piece in &pieces {
                if let Piece::Lepton { span, data } = piece {
                    stats.recompressed += 1;
                    stats.bytes_in += span.len() as u64;
                    stats.bytes_out += data.len() as u64;
                }
            }
            return Ok((stream, stats));
        }
        if check.bad.is_empty() {
            return Err(String::from("the transform does not decode to the file"));
        }
        let mut index = 0usize;
        for piece in &mut pieces {
            if let Piece::Lepton { span, .. } = piece {
                let span = *span;
                if check.bad.contains(&index) {
                    *piece = Piece::Literal(&input[span.start..span.end]);
                    stats.refused += 1;
                }
                index += 1;
            }
        }
    }
    Err(String::from("the transform does not decode to the file"))
}

fn record_len(len: usize) -> Result<[u8; 4], Error> {
    u32::try_from(len)
        .map(u32::to_le_bytes)
        .map_err(|_| Error::Limit(String::from("a record over 4 GiB")))
}

fn write_records(pieces: &[Piece<'_>]) -> Result<Zeroizing<Vec<u8>>, Error> {
    let len = 1 + pieces
        .iter()
        .map(|p| match p {
            Piece::Literal(bytes) => 5 + bytes.len(),
            Piece::Lepton { data, .. } => 13 + data.len(),
        })
        .sum::<usize>();
    let mut out = Zeroizing::new(Vec::with_capacity(len));
    for piece in pieces {
        match piece {
            Piece::Literal(bytes) => {
                out.push(TAG_LITERAL);
                out.extend_from_slice(&record_len(bytes.len())?);
                out.extend_from_slice(bytes);
            }
            Piece::Lepton { span, data } => {
                out.push(TAG_LEPTON);
                out.extend_from_slice(&record_len(span.len())?);
                out.extend_from_slice(&span.width.to_le_bytes());
                out.extend_from_slice(&span.height.to_le_bytes());
                out.extend_from_slice(&record_len(data.len())?);
                out.extend_from_slice(data);
            }
        }
    }
    out.push(TAG_END);
    Ok(out)
}

/// Where decoded records go: a writer (a real decode) or a comparison with the input (the
/// verify of an encode).
trait RecordSink {
    /// The next bytes of a literal record.
    fn literal(&mut self, bytes: &[u8]) -> Result<(), Error>;
    /// The Lepton record number `index` (counting Lepton records only), `jpeg_len` bytes
    /// long, as its decode came out.
    fn jpeg(
        &mut self,
        index: usize,
        jpeg_len: usize,
        decoded: Result<Zeroizing<Vec<u8>>, Error>,
    ) -> Result<(), Error>;
}

/// A real decode: every byte to the writer, the first error stops it.
struct WriterSink<'a, W: Write> {
    writer: &'a mut W,
}

impl<W: Write> RecordSink for WriterSink<'_, W> {
    fn literal(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.writer.write_all(bytes).map_err(Error::from)
    }

    fn jpeg(
        &mut self,
        _index: usize,
        _jpeg_len: usize,
        decoded: Result<Zeroizing<Vec<u8>>, Error>,
    ) -> Result<(), Error> {
        self.writer.write_all(&decoded?).map_err(Error::from)
    }
}

/// The verify: compares with the input and notes which Lepton records went wrong (a record
/// that failed still moves the position on by its length, so the records after it are judged
/// on their own).
struct CompareSink<'a> {
    expected: &'a [u8],
    at: usize,
    /// Whether every literal matched.
    same: bool,
    /// The Lepton records that failed or gave other bytes.
    bad: Vec<usize>,
}

impl CompareSink<'_> {
    fn matches(&self, bytes: &[u8]) -> bool {
        self.expected
            .get(self.at..self.at.saturating_add(bytes.len()))
            .is_some_and(|expected| expected == bytes)
    }
}

impl RecordSink for CompareSink<'_> {
    fn literal(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if !self.matches(bytes) {
            self.same = false;
        }
        self.at = self.at.saturating_add(bytes.len());
        Ok(())
    }

    fn jpeg(
        &mut self,
        index: usize,
        jpeg_len: usize,
        decoded: Result<Zeroizing<Vec<u8>>, Error>,
    ) -> Result<(), Error> {
        if !decoded.is_ok_and(|jpeg| self.matches(&jpeg)) {
            self.bad.push(index);
        }
        self.at = self.at.saturating_add(jpeg_len);
        Ok(())
    }
}

fn read_array<const N: usize>(reader: &mut impl Read) -> Result<[u8; N], Error> {
    let mut bytes = [0u8; N];
    reader
        .read_exact(&mut bytes)
        .map_err(|_| damaged("a JPEG transform record is cut off"))?;
    Ok(bytes)
}

/// Exactly `len` bytes of `reader`, read in steps so that a damaged length cannot allocate
/// more than the stream holds.
fn read_exactly(reader: &mut impl Read, len: usize) -> Result<Zeroizing<Vec<u8>>, Error> {
    let mut out = Zeroizing::new(Vec::with_capacity(len.min(1 << 20)));
    let read = reader
        .take(len as u64)
        .read_to_end(&mut out)
        .map_err(Error::from)?;
    if read != len {
        return Err(damaged("a JPEG transform record is cut off"));
    }
    Ok(out)
}

fn check_len(written: u64, more: u64, limits: &Limits) -> Result<u64, Error> {
    let total = written.saturating_add(more);
    if total > limits.max_decoded_len {
        return Err(Error::Limit(String::from(
            "the decoded file would be larger than the cap",
        )));
    }
    Ok(total)
}

/// Decodes the records of `reader` into `sink`; returns the bytes decoded.
fn decode_records<R: Read>(
    reader: &mut R,
    sink: &mut dyn RecordSink,
    limits: &Limits,
    threads: usize,
) -> Result<u64, Error> {
    let mut written = 0u64;
    let mut lepton_index = 0usize;
    let mut buffer = Zeroizing::new(vec![0u8; COPY_CHUNK]);
    loop {
        let [tag] = read_array::<1>(reader)
            .map_err(|_| damaged("the JPEG transform has no end record"))?;
        match tag {
            TAG_END => {
                let mut more = [0u8; 1];
                if reader.read(&mut more).map_err(Error::from)? != 0 {
                    return Err(damaged("bytes after the JPEG transform's end record"));
                }
                return Ok(written);
            }
            TAG_LITERAL => {
                let len = u64::from(u32::from_le_bytes(read_array(reader)?));
                written = check_len(written, len, limits)?;
                let mut left = len;
                while left > 0 {
                    let step = left.min(COPY_CHUNK as u64) as usize;
                    reader
                        .read_exact(&mut buffer[..step])
                        .map_err(|_| damaged("a JPEG transform record is cut off"))?;
                    sink.literal(&buffer[..step])?;
                    left -= step as u64;
                }
            }
            TAG_LEPTON => {
                let jpeg_len = u32::from_le_bytes(read_array(reader)?) as usize;
                let width = u16::from_le_bytes(read_array(reader)?);
                let height = u16::from_le_bytes(read_array(reader)?);
                let lepton_len = u32::from_le_bytes(read_array(reader)?) as usize;
                written = check_len(written, jpeg_len as u64, limits)?;
                if u64::from(width) * u64::from(height) > limits.max_jpeg_pixels {
                    return Err(Error::Limit(format!(
                        "a {width} x {height} JPEG (over the pixel cap)"
                    )));
                }
                let lepton = read_exactly(reader, lepton_len)?;
                let decoded = lepton_decode(&lepton, jpeg_len, width, height, threads);
                sink.jpeg(lepton_index, jpeg_len, decoded)?;
                lepton_index += 1;
            }
            other => {
                return Err(Error::Unsupported(format!(
                    "JPEG transform record type {other}"
                )));
            }
        }
    }
}

/// Decodes a JPEG transform's stream from `reader` into `writer`; returns the bytes written.
pub(crate) fn inverse<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    limits: &Limits,
    threads: usize,
) -> Result<u64, Error> {
    decode_records(reader, &mut WriterSink { writer }, limits, threads)
}

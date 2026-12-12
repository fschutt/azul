//! How the bytes of a tool are kept in a store, and the way back to the plain bytes.
//!
//! The digest of a tool is the sha384 of its PLAIN bytes, whatever is stored. The column
//! `encoding` of its row says how the stored stream turns into them:
//!
//! - `identity`: the same bytes (a row without the column is this);
//! - `azc1`: the AZC1 container of libs/compress, one segment at a time;
//! - `zstd`: zstd frames, with a window of at most 2^27 (what the decoder takes without a flag).
//!
//! Whoever reads a stored stream checks the digest of what it decoded. So a damaged, cut off
//! or swapped stream is an error with a message and never other bytes. A stream that decodes
//! to more than [`LARGEST_PLAIN`] bytes stops there.

use std::io::{self, Read, Write};

use azlin_compress::{Limits, Options};

/// A tool larger than this, plain, is refused.
pub const LARGEST_PLAIN: u64 = 4 << 30;
/// The longest window `pack` gives a zstd frame: the limit of the decoder.
pub const MOST_WINDOW_LOG: u32 = 27;
/// The bytes of a container before its first segment: the fixed header.
const AZC1_HEAD: usize = 14;
/// Where the id of the transform stands in the header of a container.
const AZC1_TRANSFORM: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Identity,
    Azc1,
    Zstd,
}

impl Encoding {
    /// The word of a row. No word, or an empty one, is `identity`. Any other word is refused
    /// by name, so a store written by a newer AzCI is not read as something it is not.
    pub fn parse(text: &str) -> Result<Encoding, String> {
        match text {
            "" | "identity" => Ok(Encoding::Identity),
            "azc1" => Ok(Encoding::Azc1),
            "zstd" => Ok(Encoding::Zstd),
            other => {
                let shown: String = other.chars().filter(|c| !c.is_control()).take(40).collect();
                Err(format!(
                    "the encoding {shown:?} is not one this AzCI reads (identity, azc1, zstd)"
                ))
            }
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Encoding::Identity => "identity",
            Encoding::Azc1 => "azc1",
            Encoding::Zstd => "zstd",
        }
    }

    /// The key of the chunk rows of a blob in a database: the digest of the plain bytes for
    /// `identity`, else `<encoding>:<digest>`. One digest never has two meanings that way.
    pub fn chunk_key(self, digest: &str) -> String {
        match self {
            Encoding::Identity => digest.to_string(),
            other => format!("{}:{digest}", other.name()),
        }
    }
}

/// Writes through, and stops at `left` more bytes: a stream that unpacks to more is a bomb.
struct Limited<W: Write> {
    inner: W,
    left: u64,
    wrote: u64,
}

impl<W: Write> Write for Limited<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.left == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the file is larger than the most a tool may be",
            ));
        }
        let take = usize::try_from(self.left).map_or(buf.len(), |left| left.min(buf.len()));
        let wrote = self.inner.write(&buf[..take])?;
        self.left -= wrote as u64;
        self.wrote += wrote as u64;
        Ok(wrote)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Writes everything to both.
pub struct Tee<A: Write, B: Write>(pub A, pub B);

impl<A: Write, B: Write> Write for Tee<A, B> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write_all(buf)?;
        self.1.write_all(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()?;
        self.1.flush()
    }
}

/// What a decoder of a container is given: one thread, and the cap of a tool.
fn container_options(cap: u64) -> Options {
    Options {
        threads: 1,
        limits: Limits { max_decoded_len: cap, ..Limits::default() },
        ..Options::default()
    }
}

/// The plain bytes of a stored stream, written to `writer`. The number of bytes is the
/// result. At most [`LARGEST_PLAIN`] bytes.
pub fn decode_into(encoding: Encoding, reader: impl Read, writer: impl Write) -> Result<u64, String> {
    decode_capped(encoding, reader, writer, LARGEST_PLAIN)
}

fn decode_capped(
    encoding: Encoding,
    mut reader: impl Read,
    writer: impl Write,
    cap: u64,
) -> Result<u64, String> {
    let mut out = Limited { inner: writer, left: cap, wrote: 0 };
    match encoding {
        Encoding::Identity => {
            io::copy(&mut reader, &mut out).map_err(|e| e.to_string())?;
        }
        Encoding::Azc1 => {
            let mut head = [0u8; AZC1_HEAD];
            reader
                .read_exact(&mut head)
                .map_err(|_| "azc1: the stream is shorter than the header of a container".to_string())?;
            if head[..4] != *b"AZC1" {
                return Err("azc1: the stream is not an AZC1 container".to_string());
            }
            // a tool is a program: no JPEG or deflate transform, whose decoders are not ours
            if head[AZC1_TRANSFORM] != 0 {
                return Err("azc1: a container with a transform is not taken for a tool".to_string());
            }
            let whole = io::Cursor::new(head).chain(reader);
            azlin_compress::decode_to(whole, &mut out, &container_options(cap))
                .map_err(|e| format!("azc1: {e}"))?;
        }
        Encoding::Zstd => {
            let failed = |e: io::Error| format!("zstd: {e}");
            let mut frames = zstd::stream::read::Decoder::new(reader).map_err(failed)?;
            // a window above this would ask a node for more memory than a tool is worth
            frames.window_log_max(MOST_WINDOW_LOG).map_err(failed)?;
            io::copy(&mut frames, &mut out).map_err(failed)?;
        }
    }
    out.flush().map_err(|e| e.to_string())?;
    Ok(out.wrote)
}

#[cfg(test)]
#[path = "encoding_test.rs"]
mod tests;

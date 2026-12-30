//! The wall around the decoders of others (Lepton, the preflate port, brotli): they run on a
//! contained thread ([`azlin_contain`]), so a panic in them is an error of this one file. Shipped
//! programs are built with `panic = "abort"`, where a `catch_unwind` alone does nothing.
//!
//! The thread owns nothing of its caller. It asks for the stored bytes piece by piece and hands the
//! file over piece by piece, so the whole of neither is held a second time.

use std::{
    io::{self, Read, Write},
    sync::mpsc::{self, Receiver},
};

use azlin_contain::{Fault, Parts};
use zeroize::Zeroizing;

use super::{forward_here, inverse, Forward, TransformId};
use crate::{
    detect::Kind,
    error::Error,
    options::{Limits, Options},
};

/// The bytes that go over the wall at once, at most. The first piece is [`FIRST_PIECE`] and every
/// next one four times as large: each is wiped when it is dropped, and for a picture of 3 KB that
/// took longer than decoding it.
const PIECE: usize = 256 * 1024;
const FIRST_PIECE: usize = 4 * 1024;

fn next_size(size: usize) -> usize {
    (size * 4).min(PIECE)
}

/// What the contained decoder asks its caller for.
enum Step {
    /// The next stored bytes, please.
    Read,
    /// The next bytes of the file.
    Write(Zeroizing<Vec<u8>>),
}

type Piece = io::Result<Zeroizing<Vec<u8>>>;

/// The caller's reader, seen from the contained thread.
struct Asks<'p> {
    parts: &'p Parts<'p, Step>,
    answers: Receiver<Piece>,
    piece: Zeroizing<Vec<u8>>,
    at: usize,
    over: bool,
}

fn gone() -> io::Error {
    io::Error::other("the caller of the decoder is gone")
}

impl Read for Asks<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.at == self.piece.len() && !self.over && !buf.is_empty() {
            if !self.parts.hand(Step::Read) {
                return Err(gone());
            }
            self.piece = self.answers.recv().map_err(|_| gone())??;
            self.at = 0;
            self.over = self.piece.is_empty();
        }
        let left = &self.piece[self.at..];
        let n = left.len().min(buf.len());
        buf[..n].copy_from_slice(&left[..n]);
        self.at += n;
        Ok(n)
    }
}

/// The caller's writer, seen from the contained thread.
struct Hands<'p> {
    parts: &'p Parts<'p, Step>,
    piece: Zeroizing<Vec<u8>>,
    /// The size of this piece.
    size: usize,
}

impl Write for Hands<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.piece.len() == self.size {
            self.flush()?;
            self.size = next_size(self.size);
        }
        if self.piece.capacity() == 0 {
            // Reserved whole: a buffer that grew would leave parts of the file in freed memory.
            self.piece = Zeroizing::new(Vec::with_capacity(self.size));
        }
        let n = buf.len().min(self.size - self.piece.len());
        self.piece.extend_from_slice(&buf[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.piece.is_empty() {
            return Ok(());
        }
        let piece = std::mem::replace(&mut self.piece, Zeroizing::new(Vec::new()));
        if self.parts.hand(Step::Write(piece)) {
            Ok(())
        } else {
            Err(gone())
        }
    }
}

/// The next piece of `reader`, at most `size` bytes; empty at its end.
fn next_piece(reader: &mut impl Read, size: usize) -> Piece {
    let mut piece = Zeroizing::new(vec![0u8; size]);
    loop {
        match reader.read(&mut piece) {
            Ok(n) => {
                piece.truncate(n);
                return Ok(piece);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// [`inverse`] behind the wall. The outer error: the decoder panicked, or cannot be started now.
pub(crate) fn inverse_contained<R: Read, W: Write>(
    id: TransformId,
    reader: &mut R,
    writer: &mut W,
    limits: &Limits,
    threads: usize,
) -> Result<Result<u64, Error>, Fault> {
    let limits = *limits;
    let (answer, answers) = mpsc::channel::<Piece>();
    let mut failed: Option<io::Error> = None;
    let mut size = FIRST_PIECE;
    let decoded = azlin_contain::run(
        move |parts: &Parts<Step>| {
            let mut reader = Asks {
                parts,
                answers,
                piece: Zeroizing::new(Vec::new()),
                at: 0,
                over: false,
            };
            let mut writer = Hands {
                parts,
                piece: Zeroizing::new(Vec::new()),
                size: FIRST_PIECE,
            };
            let written = inverse(id, &mut reader, &mut writer, &limits, threads)?;
            writer.flush()?;
            Ok(written)
        },
        |step| match step {
            Step::Read => {
                let piece = next_piece(reader, size);
                size = next_size(size);
                answer.send(piece).is_ok()
            }
            Step::Write(piece) => match writer.write_all(&piece) {
                Ok(()) => true,
                Err(e) => {
                    failed = Some(e);
                    false
                }
            },
        },
    );
    match failed {
        Some(e) => Ok(Err(e.into())),
        None => decoded,
    }
}

/// [`super::forward`]'s analysis behind the wall. The contained thread reads the file at any place
/// and more than once, so it gets a copy.
pub(crate) fn forward_contained(
    input: &[u8],
    kind: Kind,
    options: &Options,
) -> Result<Forward, Fault> {
    let input = Zeroizing::new(input.to_vec());
    let options = options.clone();
    azlin_contain::run(
        move |_: &Parts<()>| forward_here(&input, kind, &options),
        |()| true,
    )
}

/// `decode` of `data` behind the wall.
pub(crate) fn decode_contained<T: Send + 'static>(
    data: &[u8],
    decode: impl FnOnce(&[u8]) -> T + Send + 'static,
) -> Result<T, Fault> {
    let data = Zeroizing::new(data.to_vec());
    azlin_contain::run(move |_: &Parts<()>| decode(&data), |()| true)
}

/// A decoder is about to reserve `bytes`: they are lost when it panics. No, when works that stopped before
/// keep so much of this program's memory already that these are not to be had.
#[cfg(feature = "pictures")]
pub(crate) fn hold(bytes: u64) -> Result<(), Error> {
    if azlin_contain::will_hold(bytes) {
        Ok(())
    } else {
        Err(error_of(Fault::Full))
    }
}

/// The error of a decode that a [`Fault`] ended. Only a panic says something about the content.
pub(crate) fn error_of(fault: Fault) -> Error {
    match fault {
        Fault::Panicked(_) => Error::Damaged(fault.to_string()),
        Fault::Full | Fault::Declined | Fault::NoThread => Error::Io(fault.to_string()),
    }
}

#[cfg(all(test, feature = "pictures"))]
#[path = "wall_test.rs"]
mod tests;

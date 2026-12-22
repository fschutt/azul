//! What the runner and the program in a sandbox say to each other, over the standard input and output of the program. Any language can
//! speak it: PHP does so in `azl-fn.php`, and a program of the site may do so itself.
//!
//! A frame is one letter, the length of the body as four bytes (the largest first), and the body.
//!
//! | Letter | From | Body |
//! |---|---|---|
//! | `I` | runner | JSON: what the program needs before it knows its call (the environment, the secrets, the functions). Sent at the start |
//! | `R` | program | empty: it has loaded and waits. [`MAGIC`] stands before it, and what was printed before [`MAGIC`] goes to the log |
//! | `C` | runner | JSON: the call: the name, the input, who asks. A sandbox gets one call in its life |
//! | `B` | both | raw bytes: the body of a webhook, after `C`, and the body of its answer, after `A` |
//! | `A` | program | JSON: the answer |
//! | `N` | program | JSON: the function says no, with a sentence for the visitor |
//! | `E` | program | JSON: what went wrong, for the log and never for the visitor |

use std::io::{self, Read, Write};

/// What the program writes before its first frame. Nothing that a program prints by itself looks like it.
pub static MAGIC: &[u8] = b"\0azl-fn 1\n";
/// The most bytes a program may print before [`MAGIC`].
pub const MOST_NOISE: usize = 256 * 1024;

/// The kinds of frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Init,
    Ready,
    Call,
    Body,
    Answer,
    No,
    Error,
}

impl Kind {
    #[must_use]
    pub fn letter(self) -> u8 {
        match self {
            Kind::Init => b'I',
            Kind::Ready => b'R',
            Kind::Call => b'C',
            Kind::Body => b'B',
            Kind::Answer => b'A',
            Kind::No => b'N',
            Kind::Error => b'E',
        }
    }

    fn of(letter: u8) -> Option<Kind> {
        [Kind::Init, Kind::Ready, Kind::Call, Kind::Body, Kind::Answer, Kind::No, Kind::Error].into_iter().find(|kind| kind.letter() == letter)
    }
}

/// A frame that was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub kind: Kind,
    pub body: Vec<u8>,
}

/// Why no frame could be read.
#[derive(Debug)]
pub enum Broken {
    /// The other side has ended.
    Closed,
    /// The time is over.
    Time,
    /// A body over the cap, with its length.
    TooLarge(usize),
    /// What came is no frame.
    Garbage,
    Io(io::Error),
}

impl std::fmt::Display for Broken {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Broken::Closed => write!(out, "the program ended without an answer"),
            Broken::Time => write!(out, "the time was over"),
            Broken::TooLarge(length) => write!(out, "the program sent {length} bytes, which is over its limit"),
            Broken::Garbage => write!(out, "the program wrote something to its output that is no answer"),
            Broken::Io(error) => write!(out, "the program cannot be read: {error}"),
        }
    }
}

impl From<io::Error> for Broken {
    fn from(error: io::Error) -> Broken {
        match error.kind() {
            io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset | io::ErrorKind::BrokenPipe => Broken::Closed,
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => Broken::Time,
            _ => Broken::Io(error),
        }
    }
}

/// Writes one frame.
///
/// # Errors
///
/// The error of the stream, and `InvalidInput` for a body whose length has no room in four bytes.
pub fn write(out: &mut dyn Write, kind: Kind, body: &[u8]) -> io::Result<()> {
    let length = u32::try_from(body.len()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "the body is over 4 GiB"))?;
    // One write, so that a small frame is one packet and the program wakes up once.
    let mut bytes = Vec::with_capacity(5 + body.len());
    bytes.push(kind.letter());
    bytes.extend_from_slice(&length.to_be_bytes());
    bytes.extend_from_slice(body);
    out.write_all(&bytes)?;
    out.flush()
}

fn fill(from: &mut dyn Read, buffer: &mut [u8]) -> Result<(), Broken> {
    let mut at = 0;
    while at < buffer.len() {
        match from.read(&mut buffer[at..]) {
            Ok(0) => return Err(Broken::Closed),
            Ok(count) => at += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// Reads one frame whose body has at most `most` bytes. The body is read in pieces, so a length alone makes no memory.
///
/// # Errors
///
/// [`Broken`].
pub fn read(from: &mut dyn Read, most: usize) -> Result<Frame, Broken> {
    let mut head = [0u8; 5];
    fill(from, &mut head)?;
    let kind = Kind::of(head[0]).ok_or(Broken::Garbage)?;
    let length = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
    if length > most {
        return Err(Broken::TooLarge(length));
    }
    let mut body = Vec::new();
    while body.len() < length {
        let start = body.len();
        body.resize((start + 64 * 1024).min(length), 0);
        fill(from, &mut body[start..])?;
    }
    Ok(Frame { kind, body })
}

/// Reads up to and with [`MAGIC`] and the frame `R` after it. Returns what the program printed before.
///
/// # Errors
///
/// [`Broken`], and what was printed so far, which says why a program did not come to its start.
pub fn read_ready(from: &mut dyn Read) -> Result<Vec<u8>, (Broken, Vec<u8>)> {
    let mut noise = Vec::new();
    let mut byte = [0u8; 1];
    // Byte by byte: what follows the frame `R` belongs to whoever reads next. This is once for each sandbox, and not on the way of a call.
    while !noise.ends_with(MAGIC) {
        if noise.len() >= MOST_NOISE + MAGIC.len() {
            return Err((Broken::TooLarge(noise.len()), noise));
        }
        match fill(from, &mut byte) {
            Ok(()) => noise.push(byte[0]),
            Err(broken) => return Err((broken, noise)),
        }
    }
    noise.truncate(noise.len() - MAGIC.len());
    match read(from, 1024) {
        Ok(Frame { kind: Kind::Ready, .. }) => Ok(noise),
        Ok(_) => Err((Broken::Garbage, noise)),
        Err(broken) => Err((broken, noise)),
    }
}

#[cfg(test)]
#[path = "frame_test.rs"]
mod tests;

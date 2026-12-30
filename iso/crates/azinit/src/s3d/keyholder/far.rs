//! One question to the program that has the keys, over a connection of its own.
//!
//! The connection is a wire on the line that init has made between the two programs. When the other program ends in the middle of an
//! answer, for example because init starts it anew, the wire ends too, and the question is asked again on another one. Each of the
//! questions may be asked twice: a second signature under the same head is as good as the first one, and the numbers of the keys only rise.

use std::io::{self, Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};

use azlin_orders::Zeroizing;
use serde::de::DeserializeOwned;

use super::way::NoAnswer;
use super::words::{Asked, First, Question, ANSWER_MAX};

/// So long a question waits after a connection that broke, before it is asked again.
const PAUSE: Duration = Duration::from_millis(50);

/// The two directions of one connection.
pub trait Talks: Read + Write + Send {}

impl<T: Read + Write + Send> Talks for T {}

/// Makes the connection of one question.
pub trait Connects: Send + Sync + 'static {
    /// Each read and each write on the connection gives up after `within`.
    ///
    /// # Errors
    /// Too many wait for the other program already, or init is gone.
    fn connect(&self, within: Duration) -> io::Result<Box<dyn Talks>>;
}

impl<C: Connects + ?Sized> Connects for Arc<C> {
    fn connect(&self, within: Duration) -> io::Result<Box<dyn Talks>> {
        (**self).connect(within)
    }
}

#[cfg(target_os = "linux")]
impl Connects for crate::util::line::Line {
    fn connect(&self, within: Duration) -> io::Result<Box<dyn Talks>> {
        Ok(Box::new(self.open_waiting(within)?))
    }
}

/// Asks until there is an answer, or until `until`.
///
/// # Errors
/// There is none by then.
pub(super) fn ask<Q: Asked>(
    connects: &dyn Connects,
    asked: Q,
    until: Instant,
) -> Result<Result<Q::Answer, First>, NoAnswer> {
    let question: Question = asked.into();
    let written = serde_json::to_vec(&question).map_err(|why| {
        // the words of the parser can repeat a value
        NoAnswer::because(azlin_proto::scrub::serde_message(&why.to_string()))
    })?;
    loop {
        let why = match once(connects, &written, until) {
            Ok(answer) => return read(&answer),
            Err(why) => why,
        };
        if Instant::now() + PAUSE >= until {
            let name = question.name();
            return Err(NoAnswer::because(format!("{name}: {why}")));
        }
        std::thread::sleep(PAUSE);
    }
}

fn once(connects: &dyn Connects, written: &[u8], until: Instant) -> io::Result<Zeroizing<Vec<u8>>> {
    let within = until.saturating_duration_since(Instant::now());
    if within.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let mut wire = connects.connect(within)?;
    let too_long = || io::Error::new(io::ErrorKind::InvalidData, "a message is too long");
    let length = u32::try_from(written.len()).map_err(|_| too_long())?;
    wire.write_all(&length.to_be_bytes())?;
    wire.write_all(written)?;
    wire.flush()?;
    let mut length = [0u8; 4];
    wire.read_exact(&mut length)?;
    let length = usize::try_from(u32::from_be_bytes(length)).unwrap_or(usize::MAX);
    if length > ANSWER_MAX {
        return Err(too_long());
    }
    let mut answer = Zeroizing::new(vec![0u8; length]);
    wire.read_exact(&mut answer)?;
    Ok(answer)
}

fn read<T: DeserializeOwned>(answer: &[u8]) -> Result<Result<T, First>, NoAnswer> {
    serde_json::from_slice(answer).map_err(|why| {
        let why = azlin_proto::scrub::serde_message(&why.to_string());
        NoAnswer::because(format!("its answer does not read: {why}"))
    })
}

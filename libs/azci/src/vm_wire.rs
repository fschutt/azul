//! What this machine and the first program inside of a virtual machine say to each other: one question for each connection, as a line of JSON, with the
//! files behind it where there are some ([`crate::vm_files`]). While a step runs its output comes in parts, each with its kind and its length.

use std::io::{self, BufRead, Read, Write};

use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::{own_end::Answer, own_jail, own_limits::Limits, vm_files::Place};

/// The port inside where questions come in.
pub const ASK: u32 = 1;
/// The port on this side that leads to the door.
pub const DOOR: u32 = 2;
/// A line of JSON holds the steps of a job with their variables.
const MOST_LINE: u64 = 8 << 20;
const MOST_PART: usize = 64 << 10;

/// What this machine asks.
#[derive(Debug, Serialize, Deserialize)]
pub enum Ask {
    /// The first one: what the box inside is made of. The files follow. The answer is a [`Said`].
    Begin(Box<Begin>),
    /// Runs a step. The answer comes in parts.
    Step(own_jail::Step),
    /// Ends all programs of the job.
    EndAll,
    /// Stops the box. The answer is a [`Said`], and what the job changed follows.
    Rest,
    /// The files that changed on this side follow, and then the box goes on. The answer is a [`Said`].
    Go,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Begin {
    pub places: Vec<Place>,
    /// For each place the disk that it begins with, when it has one.
    pub images: Vec<Option<String>>,
    /// The disks of the layers of the box, the top one first.
    pub layers: Vec<String>,
    /// The empty disk where all is written.
    pub disk: String,
    /// The box, with the paths that it has inside.
    pub plan: own_jail::Plan,
    /// Where the way to the door begins, when the job has one.
    pub door: Option<std::path::PathBuf>,
    pub limits: Limits,
}

/// What the first program inside answers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "said", rename_all = "kebab-case")]
pub enum Said {
    Done,
    /// The box rests. `killed`: how many of its programs the kernel ended because the memory was full.
    Rests { killed: u64 },
    Failed { why: String },
    #[serde(other)]
    NotKnown,
}

/// One part of what a step says.
#[derive(Debug, PartialEq, Eq)]
pub enum Part {
    Out(Vec<u8>),
    Errors(Vec<u8>),
    /// The last one.
    End(Answer),
}

pub fn put_line<T: Serialize>(to: &mut dyn Write, what: &T) -> io::Result<()> {
    let mut line = serde_json::to_vec(what)?;
    line.push(b'\n');
    to.write_all(&line)?;
    to.flush()
}

pub fn line<T: DeserializeOwned>(from: &mut dyn BufRead) -> io::Result<T> {
    let mut line = Vec::new();
    from.take(MOST_LINE).read_until(b'\n', &mut line)?;
    if line.pop() != Some(b'\n') {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(serde_json::from_slice(&line)?)
}

pub fn put_part(to: &mut dyn Write, part: &Part) -> io::Result<()> {
    let answer;
    let (kind, bytes) = match part {
        Part::Out(bytes) => (1u8, bytes),
        Part::Errors(bytes) => (2, bytes),
        Part::End(end) => {
            answer = serde_json::to_vec(end)?;
            (3, &answer)
        }
    };
    let length = u32::try_from(bytes.len()).map_err(|_| io::ErrorKind::InvalidInput)?;
    to.write_all(&[kind])?;
    to.write_all(&length.to_le_bytes())?;
    to.write_all(bytes)
}

/// The next part. One that is longer than a part can be is an error, and nothing is kept free for it.
pub fn part(from: &mut dyn Read) -> io::Result<Part> {
    let mut head = [0u8; 5];
    from.read_exact(&mut head)?;
    let length = u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize;
    if length > MOST_PART {
        return Err(io::Error::other("a part is too long"));
    }
    let mut bytes = vec![0; length];
    from.read_exact(&mut bytes)?;
    match head[0] {
        1 => Ok(Part::Out(bytes)),
        2 => Ok(Part::Errors(bytes)),
        3 => Ok(Part::End(Answer::read(&bytes))),
        _ => Err(io::Error::other("a part of no known kind")),
    }
}

#[cfg(test)]
#[path = "vm_wire_test.rs"]
mod tests;

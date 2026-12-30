//! `azinit disk QUESTION`: asks one disk one question and gives the answer to init.
//!
//! The disk is its standard input; init opened it, to read. The program first gives up what it does not need: root, all files, all ports, and every system
//! call that is not in the list of `disks` in `libs/syscalls/src/node.txt`. Only then it reads the first byte. The answer goes over handle 3, and the end of the
//! program is the end of the answer. Nobody else than init reads it, so its form can change with every release.

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write as _},
    os::{fd::AsFd as _, unix::net::UnixStream},
};

use azlin_syscalls::{
    node::Node,
    reach::{Connects, Reach, Sends, Tcp, Udp, WITH_UDP},
};
use serde::Serialize;

use super::{Holds, KeptBy, Question, Start, Told, Volume, USER};
use crate::{
    contract::{exit::Fault, roles},
    init::{locks, parse},
    s3d::smart,
    util::sys_raw,
};

/// The least that a disk reads.
const SECTOR: usize = 512;

/// The role `disk`. `words` is what stands behind it on the command line.
pub fn main(words: &[String]) -> i32 {
    crate::contract::exit::finish(run(words, WITH_UDP).map(|()| 0))
}

/// [`main`] with the smallest version of Landlock that will do: a test runs on a computer whose kernel is older than ours.
///
/// # Errors
/// As [`begin`], or init does not listen any more.
pub fn run(words: &[String], wanted: u32) -> anyhow::Result<()> {
    let Begun {
        question,
        mut disk,
        mut line,
    } = begin(words, wanted)?;
    line.write_all(&answer(question, &mut disk)?)?;
    Ok(())
}

/// What the program has when its locks are closed.
pub struct Begun {
    pub question: Question,
    pub disk: File,
    /// To init, for the answer.
    pub line: UnixStream,
}

/// The start of the program, up to where it may read what is on the disk.
///
/// # Errors
/// [`Fault::Locks`]: a lock does not close, and nothing of the disk was read. Another error: init started it with other words.
pub fn begin(words: &[String], wanted: u32) -> anyhow::Result<Begun> {
    let question = match words {
        [word] => Question::parse(word),
        _ => None,
    }
    .ok_or_else(|| anyhow::anyhow!("azinit {}: no question that it knows", roles::DISK))?;
    let line = sys_raw::line_to_init()
        .map_err(|e| Fault::locks(format!("handle 3, the line to init: {e}")))?;
    let disk = File::from(io::stdin().as_fd().try_clone_to_owned()?);
    // before the change of the user: after it, this file still belongs to root
    super::goes_first()
        .map_err(|e| Fault::locks(format!("its place when memory runs out: {e}")))?;
    super::leave_root(USER, question.needs(), KeptBy::ThisProgram)
        .map_err(|e| Fault::locks(format!("the rights of root: {e}")))?;
    super::work_little().map_err(|e| Fault::locks(format!("the time to work: {e}")))?;
    locks::close(Node::Disks, &nothing(), wanted)?;
    Ok(Begun {
        question,
        disk,
        line,
    })
}

/// No file and no port.
fn nothing() -> Reach {
    Reach {
        places: vec![],
        tcp: Tcp {
            listens: vec![],
            connects: Connects::To(vec![]),
        },
        udp: Udp {
            listens: vec![],
            sends: Sends::To(vec![]),
        },
    }
}

fn answer(question: Question, disk: &mut File) -> serde_json::Result<Vec<u8>> {
    match question {
        Question::Start => message(&start_of(disk)),
        Question::Health(speaks) => message(&smart::health_of(disk, speaks)),
        Question::SelfTest(speaks, kind) => {
            message(&match smart::self_test_of(disk, speaks, kind) {
                Ok(()) => Told::Done,
                Err(why) => Told::Refused(why),
            })
        }
    }
}

fn message(answer: &impl Serialize) -> serde_json::Result<Vec<u8>> {
    serde_json::to_vec(answer)
}

/// Reads the start of a device: the first sector, and from it the labels, for the superblock of XFS and the boot sector of FAT both begin there. When this
/// sector is zero it reads both ends, one megabyte each. A device that has something at its start is not read further.
pub fn start_of(disk: &mut (impl Read + Seek)) -> Start {
    let mut sector = [0u8; SECTOR];
    if disk.read_exact(&mut sector).is_err() {
        return Start::Unreadable;
    }
    let holds = if sector.iter().any(|byte| *byte != 0) {
        Holds::Something
    } else {
        what_the_ends_say(disk).unwrap_or(Holds::Unknown)
    };
    Start::Read {
        xfs: volume(&sector),
        fat: parse::fat_label(&sector),
        holds,
    }
}

/// The file system of XFS that this sector begins.
fn volume(sector: &[u8; SECTOR]) -> Option<Volume> {
    /// `sb_uuid` in the superblock of XFS.
    const ID: std::ops::Range<usize> = 32..48;
    let label = parse::xfs_label(sector)?;
    let id = sector.get(ID)?.try_into().ok()?;
    Some(Volume { label, id })
}

/// Whether both ends of a disk are zero ([`parse::disk_is_blank`]). The one at the end is read only when the first is.
///
/// # Errors
/// One of them does not read, or the disk is too small to have two.
fn what_the_ends_say(disk: &mut (impl Read + Seek)) -> io::Result<Holds> {
    let one = u64::try_from(parse::BLANK_HEAD).map_err(io::Error::other)?;
    let size = disk.seek(SeekFrom::End(0))?;
    let last = size
        .checked_sub(one)
        .filter(|last| *last >= one)
        .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
    let mut read = |at: u64| -> io::Result<Vec<u8>> {
        disk.seek(SeekFrom::Start(at))?;
        let mut end = vec![0u8; parse::BLANK_HEAD];
        disk.read_exact(&mut end)?;
        Ok(end)
    };
    let head = read(0)?;
    if !parse::is_blank(&head) {
        return Ok(Holds::Something);
    }
    Ok(if parse::disk_is_blank(&head, &read(last)?) {
        Holds::Nothing
    } else {
        Holds::Something
    })
}

#[cfg(test)]
#[path = "read_test.rs"]
mod tests;

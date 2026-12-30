//! Looks at the files of a job or a checkout without a copy: which files are there, what a digest says of each, and whether one holds a secret.
//!
//! The keys of the caches and the lists of files for other machines are made from it. It runs in the process of [`crate::file_worker`], so a link that leads
//! to `~/.ssh/config` cannot be followed there, also when the code that asks the disk has a fault. azci gets names, digests and a yes or a no.

use std::{
    io::{self, Read},
    path::Path,
};

use azul_crypto::hash::HashRole;
use serde::{Deserialize, Serialize};

use crate::{
    cache,
    file_worker::Tell,
    step_read::{self, Stands},
};

/// Which digest a file gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Digest {
    /// The one of a file that a kept result was made from: its bytes, and whether its owner may run it ([`step_read::Open::id`]).
    OfSource,
    /// The bytes alone, for a file that a cache keeps.
    OfContent,
    /// The name of a file on the way to another machine.
    Sha384,
}

/// What stands at a name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum What {
    File { bytes: u64, mode: u32, digest: String },
    /// A link is not followed. The digest is of the path that it names; `target` is that path to show.
    Link { target: String, digest: String },
    Folder,
    /// A pipe, a socket or a device.
    Other,
    Nothing,
}

impl What {
    /// Whether the digest can be one. The process that tells it has read files of strangers, and the digest becomes a part of keys and names.
    pub fn is_plain(&self) -> bool {
        match self {
            What::File { digest, .. } | What::Link { digest, .. } => {
                !digest.is_empty() && digest.len() <= MOST_DIGEST && digest.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b':'))
            }
            What::Folder | What::Other | What::Nothing => true,
        }
    }
}

/// The longest text of a digest.
const MOST_DIGEST: usize = 140;

/// One entry, as the process tells it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Found {
    /// The path below the folder that was looked at.
    pub path: String,
    pub what: What,
}

/// How many bytes the files of one order may still have. It is asked before a file is read: a job can leave a file of 1 TB that takes no room on the disk, and
/// its digest would keep the machine busy for an hour.
pub(crate) struct Room {
    most: u64,
    left: u64,
}

impl Room {
    pub fn of(most: u64) -> Room {
        Room { most, left: most }
    }

    pub fn take(&mut self, bytes: u64) -> Result<(), String> {
        self.left = self.left.checked_sub(bytes).ok_or_else(|| format!("with it the files hold more than {}", crate::textfmt::size(self.most)))?;
        Ok(())
    }
}

fn what(stands: Stands, digest: Digest, room: &mut Room) -> Result<What, String> {
    Ok(match stands {
        Stands::File(open) => {
            let (bytes, mode) = (open.size, open.mode);
            room.take(bytes)?;
            let digest = match digest {
                Digest::OfSource => open.id()?,
                Digest::OfContent => cache::id_of_reader(HashRole::Content, open.bytes()).map_err(|e| e.to_string())?,
                Digest::Sha384 => crate::replicate::sha384_of_reader(open.bytes())?,
            };
            What::File { bytes, mode, digest }
        }
        Stands::Link(target) => What::Link {
            digest: cache::id_of(HashRole::Content, &[b"link:".as_slice(), target.as_os_str().as_encoded_bytes()]),
            target: target.to_string_lossy().into_owned(),
        },
        Stands::Folder(_) => What::Folder,
        Stands::Other(_) => What::Other,
        Stands::Nothing => What::Nothing,
    })
}

/// Tells what stands at each of `names`, in their order. A link on the way to one ends it with an error, and so do files of more than `most` bytes together.
pub(crate) fn look(root: &Path, names: &[String], digest: Digest, most: u64, tell: &mut dyn FnMut(Tell)) -> Result<(), String> {
    let mut room = Room::of(most);
    for path in names {
        tell(Tell::Entry);
        let what = step_read::below(root, path).and_then(|stands| what(stands, digest, &mut room)).map_err(|why| format!("{path}: {why}"))?;
        tell(Tell::Found(Found { path: path.clone(), what }));
    }
    Ok(())
}

/// Tells of everything at and below `starts` that is no folder, and of a start that is not there. At most `most` entries, and at most `bytes` in
/// all files together.
pub(crate) fn walk(root: &Path, starts: &[String], digest: Digest, most: usize, bytes: u64, tell: &mut dyn FnMut(Tell)) -> Result<(), String> {
    let mut room = Room::of(bytes);
    let mut stack = starts.to_vec();
    let mut told = 0;
    while let Some(path) = stack.pop() {
        tell(Tell::Entry);
        let failed = |why: String| format!("{path}: {why}");
        match step_read::below(root, &path).map_err(failed)? {
            Stands::Folder(folder) => {
                for name in folder.names().map_err(failed)? {
                    let name = crate::git::file_name(name.as_encoded_bytes()).map_err(failed)?;
                    stack.push(crate::step_place::joined(&path, name));
                }
            }
            stands => {
                let what = what(stands, digest, &mut room).map_err(failed)?;
                tell(Tell::Found(Found { path, what }));
                told += 1;
            }
        }
        if told + stack.len() > most {
            return Err(format!("the outputs hold more than {most} files"));
        }
    }
    Ok(())
}

/// The number of the first of `files` that holds one of `values`. An empty value is in no file.
pub(crate) fn holds(root: &Path, files: &[String], values: &[String], tell: &mut dyn FnMut(Tell)) -> Result<Option<usize>, String> {
    let needles: Vec<&[u8]> = values.iter().map(String::as_bytes).filter(|value| !value.is_empty()).collect();
    if needles.is_empty() {
        return Ok(None);
    }
    for (number, path) in files.iter().enumerate() {
        tell(Tell::Entry);
        if has_one(step_read::file(root, path)?.bytes(), &needles).map_err(|e| format!("{path}: {e}"))? {
            return Ok(Some(number));
        }
    }
    Ok(None)
}

/// The size of one read. A value can lie across the edge of two.
const PIECE: usize = 1 << 20;

fn has_one(mut from: impl Read, needles: &[&[u8]]) -> io::Result<bool> {
    let Some(longest) = needles.iter().map(|needle| needle.len()).max() else { return Ok(false) };
    let (mut carry, mut piece) = (Vec::new(), vec![0; PIECE]);
    loop {
        let read = from.read(&mut piece)?;
        if read == 0 {
            return Ok(false);
        }
        carry.extend_from_slice(&piece[..read]);
        if needles.iter().any(|needle| carry.windows(needle.len()).any(|window| window == *needle)) {
            return Ok(true);
        }
        carry.drain(..carry.len().saturating_sub(longest - 1));
    }
}

#[cfg(test)]
#[path = "step_look_test.rs"]
mod tests;

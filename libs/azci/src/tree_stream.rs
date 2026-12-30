//! The files of a tree as one stream: their list first, then the bytes of each file, one behind the other.
//!
//! azci keeps the files that other machines sent in one store, each under its digest. A job gets some of them. The process that writes them into the folder
//! of the job ([`crate::file_worker`]) must not read the store, because it also holds the files of other jobs. So azci opens each file and sends its bytes:
//!
//! ```text
//! 8 bytes        the length of the list
//! [{"path":"src/main.rs","what":{"File":{"bytes":13}}}, ...]
//! fn main() {}
//! ...
//! ```

use std::{
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    disk_names::Fill,
    file_worker::Tell,
    step_place::{Time, Whose},
    step_read::{Open, Stands},
};

/// The longest list that is read. A tree of the mesh has at most 200,000 files.
const MOST_LIST_BYTES: u64 = 256 << 20;

/// One entry of the tree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Row {
    pub(crate) path: String,
    pub(crate) what: What,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum What {
    File { bytes: u64 },
    /// A file that may be started.
    Program { bytes: u64 },
    Link { target: String },
}

/// Why a tree was not sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NotSent {
    /// Nobody reads any more. The reader says why.
    Ended,
    /// A file of the tree cannot be read.
    Source(String),
}

/// Writes the tree into `to`. `open` opens the file of the row with this number.
pub(crate) fn send(rows: &[Row], open: &mut dyn FnMut(usize) -> Result<Open, String>, to: impl Write) -> Result<(), NotSent> {
    let ended = |_: io::Error| NotSent::Ended;
    let mut to = io::BufWriter::with_capacity(1 << 16, to);
    let list = serde_json::to_vec(rows).map_err(|e| NotSent::Source(e.to_string()))?;
    to.write_all(&(list.len() as u64).to_be_bytes()).and_then(|()| to.write_all(&list)).map_err(ended)?;
    for (number, row) in rows.iter().enumerate() {
        let wanted = match row.what {
            What::File { bytes } | What::Program { bytes } => bytes,
            What::Link { .. } => continue,
        };
        let failed = |why: String| NotSent::Source(format!("{}: {why}", row.path));
        let file = open(number).map_err(failed)?;
        if file.size != wanted {
            return Err(failed(format!("the file has {} bytes, and the list says {wanted}", file.size)));
        }
        let mut from = file.bytes();
        // a read and a write that fail are two different things here
        let mut piece = [0; 1 << 16];
        let mut left = wanted;
        while left > 0 {
            let got = from.read(&mut piece).map_err(|e| failed(e.to_string()))?;
            if got == 0 {
                return Err(failed("the file got shorter while it was read".to_string()));
            }
            to.write_all(&piece[..got]).map_err(ended)?;
            left -= got as u64;
        }
    }
    to.flush().map_err(ended)
}

/// Reads such a stream and puts its files into the folder `to`, each through open folders. Two names that are one on this disk are refused.
pub(crate) fn receive(mut from: impl Read, to: &Path, tell: &mut dyn FnMut(Tell)) -> Result<(), String> {
    let broken = |e: io::Error| format!("the list of the files breaks off: {e}");
    let mut length = [0; 8];
    from.read_exact(&mut length).map_err(broken)?;
    let length = u64::from_be_bytes(length);
    if length > MOST_LIST_BYTES {
        return Err(format!("the list of the files has {length} bytes, more than azci reads"));
    }
    let mut list = Vec::new();
    from.by_ref().take(length).read_to_end(&mut list).map_err(broken)?;
    let rows: Vec<Row> = serde_json::from_slice(&list).map_err(|e| format!("the list of the files: {e}"))?;
    let mut fill = Fill::new(to, Whose::Azci);
    for Row { path, what } in rows {
        tell(Tell::Entry);
        let failed = |why: String| format!("{path}: {why}");
        let (bytes, mode) = match what {
            What::File { bytes } => (bytes, 0o644),
            What::Program { bytes } => (bytes, 0o755),
            What::Link { target } => {
                if cfg!(unix) {
                    fill.put(&path, Stands::Link(PathBuf::from(target)), Time::Now).map_err(failed)?;
                } else {
                    tell(Tell::Note(format!("{path} is a link and was left out: on this system the files of a job have no links")));
                }
                continue;
            }
        };
        let mut content = from.by_ref().take(bytes);
        fill.stream(&path, &mut content, mode).map_err(failed)?;
        if content.limit() > 0 {
            return Err(failed("the bytes of the file break off".to_string()));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "tree_stream_test.rs"]
mod tests;

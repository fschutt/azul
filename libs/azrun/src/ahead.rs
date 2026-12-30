//! What an app has written of its answer and the visitor has not read yet.
//!
//! An app that serves one request at a time is free for the next visitor when its answer is written. A visitor on a slow line reads that answer for
//! minutes, and the app used to wait for him: twenty such visitors on a page of 5 MB took all places of the site, and the app was started again
//! because its requests ran over their time. Now the runner takes the answer as fast as the app writes it, and the visitor reads it from here.
//!
//! The first bytes are kept in memory, the rest in a file of the runner, which is counted with the bodies of the site ([`Space`]). When there is no
//! room on the disk, the app waits for the visitor after all, until the time of the request is over.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::{FileExt as _, OpenOptionsExt as _},
    path::PathBuf,
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
    time::Instant,
};

use crate::{bodies::Space, mounts};

/// The most bytes of one answer that wait in memory; its other bytes wait in the file. A thousand visitors with a slow line are nothing special, and the
/// runner shares its memory with the apps.
pub(crate) const IN_MEMORY: usize = 64 * 1024;

/// The most bytes that are read from the file at once.
const PIECE: u64 = 64 * 1024;

/// How the answer of the app ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Whole,
    /// The app broke off, or nobody waited for the rest.
    Broken,
}

/// What comes next for the visitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Next {
    /// The buffer has bytes.
    Bytes,
    End(End),
}

/// Whether somebody still reads the answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Visitor {
    Reads,
    Gone,
}

/// Whether the app had to wait for the visitor until its time was over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// The runner took what the app wrote.
    OfTheApp,
    /// There was no room for more, and the visitor did not read.
    OfTheVisitor,
}

struct Held {
    /// These bytes come before the ones in the file.
    memory: Vec<u8>,
    /// It has no name any more, so it goes when it is closed. The visitor has read the bytes before `read`.
    file: Option<File>,
    read: u64,
    written: u64,
    space: Space,
    end: Option<End>,
    visitor: Visitor,
    pace: Pace,
}

/// The answer between an app and its visitor. One thread writes to it ([`Ahead::from_the_app`]) and another one reads from it ([`Ahead::next`]).
pub struct Ahead {
    held: Mutex<Held>,
    changed: Condvar,
    memory_cap: usize,
    dir: PathBuf,
    name: String,
}

impl Ahead {
    /// `name` is the one of the file in `dir`, for the moment in which it is made.
    #[must_use]
    pub fn new(dir: PathBuf, name: String, memory_cap: usize, space: Space) -> Ahead {
        let held = Held { memory: Vec::new(), file: None, read: 0, written: 0, space, end: None, visitor: Visitor::Reads, pace: Pace::OfTheApp };
        Ahead { held: Mutex::new(held), changed: Condvar::new(), memory_cap, dir, name }
    }

    fn lock(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The side of the app. The answer ends when this is dropped: broken, when nobody has said that it is whole ([`FromTheApp::is_whole`]).
    #[must_use]
    pub fn from_the_app(&self, deadline: Instant) -> FromTheApp<'_> {
        FromTheApp { ahead: self, deadline, end: End::Broken }
    }

    /// Whether the app waited for the visitor when its time was over.
    #[must_use]
    pub fn pace(&self) -> Pace {
        self.lock().pace
    }

    /// Nobody reads any more: what is here goes, and the app is told with its next bytes.
    pub fn visitor_is_gone(&self) {
        let mut held = self.lock();
        held.visitor = Visitor::Gone;
        held.memory = Vec::new();
        held.file = None;
        (held.read, held.written) = (0, 0);
        drop(held);
        self.changed.notify_all();
    }

    /// Waits for the next bytes and puts them into `buffer` for those that were there.
    ///
    /// # Errors
    ///
    /// The error of the file.
    pub fn next(&self, buffer: &mut Vec<u8>) -> io::Result<Next> {
        buffer.clear();
        let mut held = self.lock();
        loop {
            if !held.memory.is_empty() {
                std::mem::swap(&mut held.memory, buffer);
                break;
            }
            if held.written > held.read {
                let piece = PIECE.min(held.written - held.read);
                buffer.resize(usize::try_from(piece).unwrap_or(0), 0);
                match &held.file {
                    Some(file) => file.read_exact_at(buffer, held.read)?,
                    None => return Err(io::Error::from(io::ErrorKind::NotFound)),
                }
                held.read += piece;
                if held.read == held.written {
                    // The visitor has caught up: the file begins anew, so a long download that is read as it comes takes no more of the disk than its lead.
                    if let Some(file) = &held.file {
                        file.set_len(0)?;
                    }
                    (held.read, held.written) = (0, 0);
                }
                break;
            }
            if let Some(end) = held.end {
                return Ok(Next::End(end));
            }
            held = self.changed.wait(held).unwrap_or_else(PoisonError::into_inner);
        }
        drop(held);
        self.changed.notify_all();
        Ok(Next::Bytes)
    }

    /// Takes bytes of the app, or waits for the visitor when there is no room for them.
    fn take(&self, bytes: &[u8], deadline: Instant) -> io::Result<()> {
        let mut held = self.lock();
        loop {
            if held.visitor == Visitor::Gone {
                return Err(io::Error::from(io::ErrorKind::BrokenPipe));
            }
            if held.written == held.read && (held.memory.is_empty() || held.memory.len() + bytes.len() <= self.memory_cap) {
                held.memory.extend_from_slice(bytes);
                break;
            }
            // Without room, or with a disk that takes nothing, the app waits until the visitor has read what is here.
            if self.to_the_file(&mut held, bytes).is_ok() {
                break;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                held.pace = Pace::OfTheVisitor;
                return Err(io::Error::from(io::ErrorKind::TimedOut));
            }
            held = self.changed.wait_timeout(held, left).unwrap_or_else(PoisonError::into_inner).0;
        }
        drop(held);
        self.changed.notify_all();
        Ok(())
    }

    fn to_the_file(&self, held: &mut Held, bytes: &[u8]) -> io::Result<()> {
        // The folder is there before the disk is asked what is free.
        mounts::make_private_dir(&self.dir)?;
        let end = held.written + bytes.len() as u64;
        held.space.up_to(end, &self.dir).map_err(|_| io::Error::from(io::ErrorKind::StorageFull))?;
        if held.file.is_none() {
            let path = self.dir.join(&self.name);
            let file = OpenOptions::new().create_new(true).read(true).write(true).mode(0o600).open(&path)?;
            fs::remove_file(&path)?;
            held.file = Some(file);
        }
        if let Some(file) = &held.file {
            file.write_all_at(bytes, held.written)?;
        }
        held.written = end;
        Ok(())
    }
}

/// The side of the app of an [`Ahead`].
pub struct FromTheApp<'a> {
    ahead: &'a Ahead,
    deadline: Instant,
    end: End,
}

impl FromTheApp<'_> {
    /// The app has written all of its answer.
    pub fn is_whole(mut self) {
        self.end = End::Whole;
    }
}

impl Write for FromTheApp<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if !buffer.is_empty() {
            self.ahead.take(buffer, self.deadline)?;
        }
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for FromTheApp<'_> {
    fn drop(&mut self) {
        self.ahead.lock().end = Some(self.end);
        self.ahead.changed.notify_all();
    }
}

#[cfg(test)]
#[path = "ahead_test.rs"]
mod tests;

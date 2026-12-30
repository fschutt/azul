//! The files of an open link as a drive that only gives.
//!
//! Every app can copy files from one drive to another, with a progress bar, a Cancel and the mark "downloaded" of the system. So an app saves
//! the files of a link with the copy that it has already, and it shows a file of a link as it shows any other one.
//!
//! ```text
//! visit.go(Does::Open)?;                                                    // the files are shown
//! let drive = LinkDrive::new(visit, Arc::new(Unpacker::default()))?;
//! transfer::copy_object(&drive, "photos/a.jpg", None, &downloads, "a.jpg", &mut progress)?;
//! ```
//!
//! Each piece is checked before anybody gets a byte of it. The files are those of the moment in which the drive was made: when somebody puts
//! a file into a shared folder, the app makes a new drive.

use std::{
    collections::{BTreeMap, VecDeque},
    fmt::{self, Write as _},
    ops::{Bound, Range},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use azlin_linkkit::{
    list::{SharedFile, SharedList, Unpack, Unreadable},
    visit::Stop,
};
use azul_storage::{ByteRange, Drive, DriveError, Limit, ListPage, ListRequest, ObjectInfo};
use zeroize::Zeroizing;

use super::link_visit::{LinkVisit, NoFile};

/// So many pieces stay in the memory. A copy asks for parts of 8 MiB, some of them at the same time, and a piece can lie in two parts. The
/// storage counts what a link gives, and whoever made the link may have set a limit, so no piece is fetched twice.
const KEPT: usize = 4;

/// The files of a link.
pub struct LinkDrive {
    visit: Arc<Mutex<LinkVisit>>,
    list: Arc<SharedList>,
    /// The place of each file in the list.
    names: BTreeMap<String, usize>,
    unpack: Arc<dyn Unpack + Send + Sync>,
    kept: Mutex<VecDeque<(Part, Opened)>>,
}

type Opened = Arc<Zeroizing<Vec<u8>>>;

/// What is fetched at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Piece {
        file: usize,
        piece: usize,
    },
    /// A photo that is stored in a smaller form comes back only as a whole.
    Whole {
        file: usize,
    },
}

impl fmt::Debug for LinkDrive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LinkDrive({} files)", self.names.len())
    }
}

/// After a panic of another thread what is behind the lock is still whole: a visit asks its storage again, and a piece is kept or not.
fn held<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

impl LinkDrive {
    /// The drive of a visit that shows files. `None` when it shows something else, for example the field for the password.
    ///
    /// It waits while another thread asks the storage, so the thread of a window does not call it.
    #[must_use]
    pub fn new(
        visit: Arc<Mutex<LinkVisit>>,
        unpack: Arc<dyn Unpack + Send + Sync>,
    ) -> Option<LinkDrive> {
        let list = held(&visit).files().map(|files| Arc::clone(&files.list))?;
        let names = list.files.iter().enumerate();
        Some(LinkDrive {
            names: names.map(|(at, file)| (file.name.clone(), at)).collect(),
            visit,
            list,
            unpack,
            kept: Mutex::default(),
        })
    }

    /// The files, in the order of whoever made the link.
    #[must_use]
    pub fn shared(&self) -> &SharedList {
        &self.list
    }

    fn file(&self, key: &str) -> Result<(usize, &SharedFile), DriveError> {
        let at = self.names.get(key).copied();
        at.and_then(|at| Some((at, self.list.files.get(at)?)))
            .ok_or_else(|| DriveError::NotFound {
                key: key.to_string(),
            })
    }

    fn part(&self, part: Part) -> Result<Opened, NoFile> {
        // Whoever has waited here finds the piece that the one before him has fetched.
        let mut visit = held(&self.visit);
        let mut kept = held(&self.kept);
        if let Some((_, bytes)) = kept.iter().find(|(of, _)| *of == part) {
            return Ok(Arc::clone(bytes));
        }
        let unpack = self.unpack.as_ref();
        let bytes = match part {
            Part::Piece { file, piece } => {
                kept.truncate(KEPT - 1);
                visit.piece_of(&self.list, file, piece, unpack)?
            }
            Part::Whole { file } => {
                // It can be large, so it is the only one.
                kept.clear();
                let mut whole = Zeroizing::new(Vec::new());
                visit.read_of(&self.list, file, &mut *whole, unpack)?;
                whole
            }
        };
        let bytes = Arc::new(bytes);
        kept.push_front((part, Arc::clone(&bytes)));
        Ok(bytes)
    }

    fn bytes(&self, key: &str, wanted: &Range<u64>) -> Result<Vec<u8>, DriveError> {
        let (at, file) = self.file(key)?;
        let give = |part| self.part(part).map_err(|why| not_read(key, &why));
        if file.transform.is_some() {
            let whole = give(Part::Whole { file: at })?;
            return Ok(within(&whole, 0, wanted).to_vec());
        }
        let mut out = Vec::new();
        let mut from = 0;
        for (piece, chunk) in file.chunks.iter().enumerate() {
            let to = from + u64::from(chunk.raw_len.get());
            if from < wanted.end && wanted.start < to {
                let opened = give(Part::Piece { file: at, piece })?;
                out.extend_from_slice(within(&opened, from, wanted));
            }
            from = to;
        }
        Ok(out)
    }
}

/// What of `bytes`, which begin at the byte `from` of the file, lies in `wanted`.
fn within<'a>(bytes: &'a [u8], from: u64, wanted: &Range<u64>) -> &'a [u8] {
    let place = |at: u64| {
        usize::try_from(at.saturating_sub(from)).map_or(bytes.len(), |at| at.min(bytes.len()))
    };
    bytes
        .get(place(wanted.start)..place(wanted.end))
        .unwrap_or_default()
}

/// A copy tries a [`DriveError::Transport`] again by itself.
fn not_read(key: &str, why: &NoFile) -> DriveError {
    let key = key.to_string();
    match why {
        NoFile::NotThere => DriveError::NotFound { key },
        NoFile::Unreadable(Unreadable::Changed) => DriveError::Corrupt {
            key,
            reason: why.to_string(),
        },
        NoFile::Unreadable(Unreadable::NotInThisProgram) => {
            DriveError::Unsupported(why.to_string())
        }
        NoFile::Stopped(Stop::NoConnection | Stop::Busy { .. }) => {
            DriveError::Transport(why.to_string())
        }
        NoFile::Stopped(
            Stop::NotThere
            | Stop::Ended
            | Stop::Used
            | Stop::Blocked
            | Stop::Paused
            | Stop::NotYet { .. }
            | Stop::Expired { .. }
            | Stop::UsedUp
            | Stop::TooManyDevices
            | Stop::EnoughForToday { .. }
            | Stop::SignIn
            | Stop::NotForYou
            | Stop::AskFirst
            | Stop::AppOnly
            | Stop::TooManyTries { .. }
            | Stop::TooManyTriesOfAll { .. }
            | Stop::Closed
            | Stop::Newer
            | Stop::NoMemory
            | Stop::Odd,
        ) => DriveError::Denied {
            message: why.to_string(),
        },
        NoFile::Cancelled => DriveError::Cancelled,
        NoFile::Disk(_) | NoFile::Computer(_) => DriveError::Io(why.to_string()),
    }
}

fn only_gives<T>() -> Result<T, DriveError> {
    Err(DriveError::Denied {
        message: String::from("a link only gives files"),
    })
}

impl Drive for LinkDrive {
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        let prefix = request.prefix.as_str();
        let after = request.continuation.as_deref();
        let most = usize::try_from(request.page_size()).unwrap_or(usize::MAX);
        let mut page = ListPage::default();
        let mut last: Option<String> = None;
        let begins = (Bound::Included(prefix), Bound::Unbounded);
        for name in self.names.range::<str, _>(begins).map(|(name, _)| name) {
            let Some(rest) = name.strip_prefix(prefix) else {
                break;
            };
            let sign = request.delimiter.as_deref();
            let folder = sign
                .and_then(|sign| Some((rest.split_once(sign)?.0, sign)))
                .map(|(folder, sign)| format!("{prefix}{folder}{sign}"));
            let entry = folder.as_deref().unwrap_or(name);
            // The files of a folder stand one after the other, and the folder counts once.
            if last.as_deref() == Some(entry) || after.is_some_and(|after| entry <= after) {
                continue;
            }
            if page.folders.len() + page.objects.len() == most {
                page.next = last;
                break;
            }
            last = Some(entry.to_string());
            match folder {
                Some(folder) => page.folders.push(folder),
                None => page.objects.push(self.head(name)?),
            }
        }
        Ok(page)
    }

    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        let size = self.file(key)?.1.size.get();
        self.bytes(key, &(0..size))
    }

    fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        let size = self.file(key)?.1.size.get();
        let end = range
            .end
            .map_or(size, |last| last.saturating_add(1).min(size));
        if range.start >= end {
            return Err(DriveError::InvalidRange {
                key: key.to_string(),
            });
        }
        self.bytes(key, &(range.start..end))
    }

    fn get_limited(&self, key: &str, limit: Limit) -> Result<Vec<u8>, DriveError> {
        limit.check_object(key, self.head(key)?.size)?;
        self.get(key)
    }

    fn put(&self, _key: &str, _bytes: &[u8]) -> Result<(), DriveError> {
        only_gives()
    }

    fn delete(&self, _key: &str) -> Result<(), DriveError> {
        only_gives()
    }

    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        let (_, file) = self.file(key)?;
        // The hash. A copy that was interrupted goes on only with the same file.
        let mut version = String::with_capacity(64);
        for byte in file.blake3 {
            // drop: a String takes every text
            let _ = write!(version, "{byte:02x}");
        }
        Ok(ObjectInfo {
            key: key.to_string(),
            size: file.size.get(),
            modified: None,
            etag: Some(version),
        })
    }
}

#[cfg(test)]
#[path = "link_drive_test.rs"]
mod link_drive_test;

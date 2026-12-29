//! The kernel says that a file changed, at the moment it does (inotify).

use std::{path::Path, time::Duration};

/// What came of a wait.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Heard {
    /// The wait ended without an event.
    Nothing,
    /// The places with these numbers changed.
    Changed(Vec<usize>),
    /// Too much at once: anything may have changed.
    Everything,
}

/// Whether the kernel tells of a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Told {
    Yes,
    /// It is not there, or this account may not see it.
    No,
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{collections::BTreeMap, mem::MaybeUninit, os::fd::OwnedFd};

    use rustix::{
        event::{poll, PollFd, PollFlags, Timespec},
        fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags},
        io::Errno,
    };

    use super::{Duration, Heard, Path, Told};

    /// The ear.
    #[derive(Debug)]
    pub struct Notice {
        kernel: OwnedFd,
        /// The places of each number of the kernel, with the name in the folder that they are about; `None`: the whole folder.
        places: BTreeMap<i32, Vec<(usize, Option<Vec<u8>>)>>,
    }

    impl Notice {
        /// # Errors
        ///
        /// What the kernel says: this account has no more of them.
        pub fn new() -> std::io::Result<Notice> {
            Ok(Notice { kernel: inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?, places: BTreeMap::new() })
        }

        /// Listens to `folder` for `place`. With a `name` only that file of the folder counts: a file is replaced by renaming another one over it, which
        /// only its folder hears.
        pub fn listen(&mut self, folder: &Path, name: Option<&std::ffi::OsStr>, place: usize) -> Told {
            use std::os::unix::ffi::OsStrExt;
            let flags = WatchFlags::CLOSE_WRITE | WatchFlags::ATTRIB | WatchFlags::MOVED_TO | WatchFlags::MOVED_FROM | WatchFlags::CREATE | WatchFlags::DELETE | WatchFlags::DELETE_SELF | WatchFlags::MOVE_SELF | WatchFlags::ONLYDIR;
            let Ok(number) = inotify::add_watch(&self.kernel, folder, flags) else { return Told::No };
            let entry = (place, name.map(|name| name.as_bytes().to_vec()));
            let places = self.places.entry(number).or_default();
            if !places.contains(&entry) {
                places.push(entry);
            }
            Told::Yes
        }

        /// Listens to one file for `place`: that somebody opens, reads, moves or removes it.
        pub fn listen_to_opening(&mut self, file: &Path, place: usize) -> Told {
            let flags = WatchFlags::OPEN | WatchFlags::ACCESS | WatchFlags::MODIFY | WatchFlags::DELETE_SELF | WatchFlags::MOVE_SELF | WatchFlags::DONT_FOLLOW;
            let Ok(number) = inotify::add_watch(&self.kernel, file, flags) else { return Told::No };
            self.places.insert(number, vec![(place, None)]);
            Told::Yes
        }

        /// Waits for at most `wait`.
        pub fn wait(&mut self, wait: Duration) -> Heard {
            let time = Timespec { tv_sec: i64::try_from(wait.as_secs()).unwrap_or(i64::MAX), tv_nsec: i64::from(wait.subsec_nanos()).try_into().unwrap_or(0) };
            // drop: a wait that was broken off is a shorter wait, and what is there is read below in any case
            let _ = poll(&mut [PollFd::new(&self.kernel, PollFlags::IN)], Some(&time));
            let mut buffer = [MaybeUninit::uninit(); 16 << 10];
            let mut reader = inotify::Reader::new(&self.kernel, &mut buffer);
            let mut changed: Vec<usize> = Vec::new();
            loop {
                let event = match reader.next() {
                    Ok(event) => event,
                    Err(Errno::INTR) => continue,
                    Err(_) => break,
                };
                if event.events().contains(ReadFlags::QUEUE_OVERFLOW) {
                    return Heard::Everything;
                }
                let name = event.file_name().map(std::ffi::CStr::to_bytes);
                for (place, wanted) in self.places.get(&event.wd()).into_iter().flatten() {
                    // an event without a name is about the folder itself
                    if (name.is_none() || wanted.is_none() || wanted.as_deref() == name) && !changed.contains(place) {
                        changed.push(*place);
                    }
                }
                if event.events().contains(ReadFlags::IGNORED) {
                    self.places.remove(&event.wd());
                }
            }
            if changed.is_empty() {
                Heard::Nothing
            } else {
                Heard::Changed(changed)
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod other {
    use super::{Duration, Heard, Path, Told};

    /// Only Linux has it.
    #[derive(Debug)]
    pub struct Notice;

    impl Notice {
        /// # Errors
        ///
        /// Always.
        pub fn new() -> std::io::Result<Notice> {
            Err(std::io::ErrorKind::Unsupported.into())
        }

        pub fn listen(&mut self, _: &Path, _: Option<&std::ffi::OsStr>, _: usize) -> Told {
            Told::No
        }

        pub fn listen_to_opening(&mut self, _: &Path, _: usize) -> Told {
            Told::No
        }

        pub fn wait(&mut self, wait: Duration) -> Heard {
            std::thread::sleep(wait);
            Heard::Nothing
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux::Notice;
#[cfg(not(target_os = "linux"))]
pub use other::Notice;

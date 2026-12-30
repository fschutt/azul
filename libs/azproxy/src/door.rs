//! A door of the proxy for the programs of a site: a unix socket in a folder of the proxy that the group of the app runner may enter. The
//! runner passes a port of its loopback on to it. The relay of the database, the way out of the functions, the mail and the named hosts of
//! an app each have one; what is spoken there is theirs.

use std::{
    collections::VecDeque,
    fs,
    io::{self, BufRead},
    os::unix::{
        fs::{chown, MetadataExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex, MutexGuard, PoisonError,
    },
    thread,
    time::{Duration, Instant},
};

use azlin_contain::Wall;

/// The device and the number of a socket.
pub type Mark = (u64, u64);

/// Opens the socket in a folder that only `group` (the one of the app runner) may enter; without a group only this user can. A socket that
/// an ended program left there is taken away.
///
/// # Errors
///
/// A sentence when the folder or the socket cannot be made, or another program answers there.
pub fn listen(socket: &Path, group: Option<u32>) -> Result<(UnixListener, Mark), String> {
    let say = |path: &Path, error: &io::Error| format!("{}: {error}", path.display());
    let folder = socket.parent().ok_or("the socket has no folder")?;
    fs::create_dir_all(folder).map_err(|error| say(folder, &error))?;
    let share = |path: &Path, mode: u32| -> Result<(), String> {
        if let Some(group) = group {
            chown(path, None, Some(group)).map_err(|error| format!("{}: the group of the app runner cannot be set: {error}", path.display()))?;
        }
        fs::set_permissions(path, fs::Permissions::from_mode(if group.is_some() { mode } else { mode & 0o700 })).map_err(|error| say(path, &error))
    };
    share(folder, 0o710)?;
    if fs::symlink_metadata(socket).is_ok() {
        if UnixStream::connect(socket).is_ok() {
            return Err(format!("{} is in use by another program", socket.display()));
        }
        fs::remove_file(socket).map_err(|error| say(socket, &error))?;
    }
    let listener = UnixListener::bind(socket).map_err(|error| say(socket, &error))?;
    share(socket, 0o660)?;
    let meta = fs::symlink_metadata(socket).map_err(|error| say(socket, &error))?;
    Ok((listener, (meta.dev(), meta.ino())))
}

/// Whether the socket is still the one with this mark: a person, or a clean-up of the folder, may have taken it.
#[must_use]
pub fn is_there(socket: &Path, made: Mark) -> bool {
    fs::symlink_metadata(socket).is_ok_and(|meta| (meta.dev(), meta.ino()) == made)
}

/// What is done with a connection. It runs in a thread of its own.
pub type Serve = Arc<dyn Fn(UnixStream, &Guest) + Send + Sync>;

/// How many connections a door takes at once, and what one more is told before it is closed. As many others may be there that have not said
/// who they are; when there are more, the oldest of them goes. So a program that is let in finds a place, whoever else calls at the door.
#[derive(Clone, Copy, Debug)]
pub struct Most {
    pub connections: usize,
    pub full: &'static [u8],
}

#[derive(Default)]
struct Places {
    /// The connections of nobody known, the oldest first.
    waiting: Mutex<VecDeque<(u64, UnixStream)>>,
    /// The ones that are let in.
    taken: AtomicUsize,
}

impl Places {
    fn waiting(&self) -> MutexGuard<'_, VecDeque<(u64, UnixStream)>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A connection at the door, until it ends.
pub struct Guest {
    number: u64,
    most: Most,
    places: Arc<Places>,
    is_in: AtomicBool,
}

/// Whether a connection got one of the places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Entered {
    In,
    /// All are taken. The program was told so.
    Full,
}

impl Guest {
    /// One that is alone at a door with one place.
    #[cfg(test)]
    pub(crate) fn alone() -> Guest {
        Guest { number: 0, most: Most { connections: 1, full: b"" }, places: Arc::default(), is_in: AtomicBool::new(false) }
    }

    /// The program has said who it is: from now on it has one of the places.
    pub fn enter(&self, stream: &UnixStream) -> Entered {
        if self.is_in.load(Ordering::SeqCst) {
            return Entered::In;
        }
        self.places.waiting().retain(|(number, _)| *number != self.number);
        if self.places.taken.fetch_add(1, Ordering::SeqCst) < self.most.connections {
            self.is_in.store(true, Ordering::SeqCst);
            return Entered::In;
        }
        self.places.taken.fetch_sub(1, Ordering::SeqCst);
        let mut stream = stream;
        // drop: a program that has left already needs no answer, and the connection closes either way
        let _ = io::Write::write_all(&mut stream, self.most.full);
        Entered::Full
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        if self.is_in.load(Ordering::SeqCst) {
            self.places.taken.fetch_sub(1, Ordering::SeqCst);
        } else {
            self.places.waiting().retain(|(number, _)| *number != self.number);
        }
    }
}

/// An open door; it closes when this is dropped. Connections that run go on to their end.
pub struct Door {
    socket: PathBuf,
    stop: Arc<AtomicBool>,
    made: Mark,
}

impl std::fmt::Debug for Door {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "Door({})", self.socket.display())
    }
}

impl Door {
    /// # Errors
    ///
    /// As [`listen`], and a sentence when no thread can be started.
    pub fn open(socket: &Path, group: Option<u32>, name: &'static str, most: Most, serve: Serve) -> Result<Door, String> {
        let (listener, made) = listen(socket, group)?;
        // Made before the thread: when none can be started, the end of this takes the socket away.
        let door = Door { socket: socket.to_path_buf(), stop: Arc::default(), made };
        let flag = Arc::clone(&door.stop);
        thread::Builder::new().name(format!("{name}-door")).spawn(move || crate::fault::again(format_args!("the door of {name}"), &|| flag.load(Ordering::SeqCst), &mut || accept(&listener, &flag, name, most, &serve))).map_err(|error| format!("no thread for {}: {error}", socket.display()))?;
        Ok(door)
    }

    #[must_use]
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    #[must_use]
    pub fn in_place(&self) -> bool {
        is_there(&self.socket, self.made)
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Another one in its place is not ours to close.
        if !self.in_place() {
            return;
        }
        // The thread waits for a connection: this one wakes it, and it ends. When a door is closed right after it was opened, its thread may have ended before it
        // ever waited: then the connection is refused, and only the file is left.
        match UnixStream::connect(&self.socket) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {}
            Err(error) => eprintln!("azproxy: the thread of {} cannot be told to end: {error}", self.socket.display()),
        }
        if let Err(error) = fs::remove_file(&self.socket) {
            eprintln!("azproxy: {} cannot be removed: {error}", self.socket.display());
        }
    }
}

/// What a program said through a door.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Heard {
    /// Everything up to its end, with the end.
    Said(Vec<u8>),
    /// It has more bytes than the door takes, and no end so far.
    TooLong,
    /// The program left before the end, or took too long for it.
    Gone,
}

/// Reads until `is_end` holds for what was read, at most `most` bytes, and until `until`. The time is looked at with each piece, so that a
/// program that sends a byte now and then does not hold a place of the door. What follows the end stays in the reader.
///
/// # Errors
///
/// The ones of the connection, also when nothing came in the time that it waits for a read.
pub fn hear<R: BufRead>(reader: &mut R, most: usize, until: Instant, is_end: fn(&[u8]) -> bool) -> io::Result<Heard> {
    let mut said = Vec::new();
    loop {
        let piece = reader.fill_buf()?;
        if piece.is_empty() || Instant::now() > until {
            return Ok(Heard::Gone);
        }
        let (mut taken, mut ended) = (0, false);
        for byte in piece {
            said.push(*byte);
            taken += 1;
            ended = is_end(&said);
            if ended || said.len() >= most {
                break;
            }
        }
        reader.consume(taken);
        if ended {
            return Ok(Heard::Said(said));
        }
        if said.len() >= most {
            return Ok(Heard::TooLong);
        }
    }
}

fn accept(listener: &UnixListener, stop: &AtomicBool, name: &'static str, most: Most, serve: &Serve) {
    let places = Arc::new(Places::default());
    for (number, stream) in (0u64..).zip(listener.incoming()) {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let Ok((stream, other)) = stream.and_then(|stream| stream.try_clone().map(|other| (stream, other))) else {
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        let guest = Guest { number, most, places: Arc::clone(&places), is_in: AtomicBool::new(false) };
        {
            let mut waiting = places.waiting();
            waiting.push_back((number, other));
            if waiting.len() > most.connections {
                if let Some((_, oldest)) = waiting.pop_front() {
                    // drop: one that is closed already cannot be closed again
                    let _ = oldest.shutdown(std::net::Shutdown::Both);
                }
            }
        }
        let serve = Arc::clone(serve);
        let started = thread::Builder::new().name(name.to_string()).spawn(move || crate::fault::hold(&Wall::new(), format_args!("one connection of {name}"), || serve(stream, &guest)));
        if let Err(error) = started {
            eprintln!("azproxy: {name}: no thread for a connection: {error}");
        }
    }
}

#[cfg(test)]
#[path = "door_test.rs"]
mod tests;

//! The unix socket of the runner.
//!
//! One thread for each connection. At most `connections` visitors are served at a time; the next one is refused, with the mark that lets the
//! proxy ask another server. The calls of the proxy (how the apps stand, files) have [`CALLS`] places on top: with the runner full of
//! visitors the proxy still learns that the apps are well. One thread stands by for a system that gives no more threads: it refuses visitors, and
//! answers the short calls, so that the runner is not taken for one that hangs and started again with every app. A connection carries one
//! request and one answer and ends with `Connection: close`. A request with `X-Azrun-Site` is a visitor's request and goes to
//! [`crate::forward`]; every other request is a call and goes to [`crate::api`]. Both name the network they mean ([`crate::network`]).
//!
//! The socket has mode 0660: the proxy is in the group of the runner and nobody else is. A process of an app has the user of the runner, and gets no
//! answer ([`crate::caller`]). A socket file that nobody listens on (the
//! runner was killed) is removed at the start; a socket that somebody listens on is left alone and the start fails with that
//! sentence.

use std::{
    fs,
    io::{self, BufReader, Read},
    net::Shutdown,
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc, Mutex, PoisonError,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use azlin_contain::Wall;

use crate::{
    api,
    caller::Caller,
    forward,
    http::{self, ReadError},
    networks::Networks,
    stands::Stands,
    unit::Began,
};

/// The bytes of a request body that the runner reads and drops after it has refused the request.
const DRAIN_BYTES: usize = 1024 * 1024;

/// The connections that are taken above the cap for visitors, for the calls of the proxy.
const CALLS: usize = 32;

/// The connections that wait for the thread that stands by.
const STANDS_BY_FOR: usize = 16;

/// How many callers that get no answer are said in the log.
const MOST_TOLD: u32 = 20;

/// The listening socket, bound.
///
/// # Errors
///
/// A sentence when another runner listens on the path, or the socket cannot be made.
pub fn bind(path: &Path) -> Result<UnixListener, String> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    if path.exists() {
        if UnixStream::connect(path).is_ok() {
            return Err(format!("{} is in use: another azrun listens on it", path.display()));
        }
        fs::remove_file(path).map_err(|error| format!("{}: a socket that nobody listens on cannot be removed: {error}", path.display()))?;
    }
    let listener = UnixListener::bind(path).map_err(|error| format!("{}: {error}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o660)).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(listener)
}

/// A server that runs in a thread.
pub struct Server {
    path: PathBuf,
    stopping: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

struct Counted(Arc<AtomicUsize>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// What a connection may ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Seat {
    /// There is a place for a visitor.
    Visitor,
    /// The places of the visitors are taken: a call only.
    Call,
    /// The thread that stands by, because the system gave none: a call that is answered at once. The next one waits until this one is over.
    StandsBy,
}

/// Starts a thread with this name.
type Threads = fn(&str, Box<dyn FnOnce() + Send>) -> io::Result<()>;

fn system_threads(name: &str, work: Box<dyn FnOnce() + Send>) -> io::Result<()> {
    thread::Builder::new().name(name.to_string()).spawn(work).map(drop)
}

impl Server {
    /// Starts the accept loop in a thread.
    #[must_use]
    pub fn spawn(networks: Arc<Networks>, listener: UnixListener, path: PathBuf, began: Began) -> Server {
        let stopping = Arc::new(AtomicBool::new(false));
        let loop_stopping = Arc::clone(&stopping);
        let thread = thread::Builder::new().name("azrun-accept".to_string()).spawn(move || crate::fault::again("azrun", "the door for the proxy", &|| loop_stopping.load(Ordering::SeqCst), &mut || accept_loop(&networks, &listener, &loop_stopping, began, system_threads))).ok();
        Server { path, stopping, thread: Mutex::new(thread) }
    }

    /// Ends the accept loop and removes the socket file. A call that is being answered finishes.
    pub fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        // The loop sits in accept: one connection wakes it.
        let _ = UnixStream::connect(&self.path);
        let _ = fs::remove_file(&self.path);
    }

    /// Waits until the accept loop has ended.
    pub fn wait(&self) {
        let thread = self.thread.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(thread) = thread {
            let _ = thread.join();
        }
    }
}

fn accept_loop(networks: &Arc<Networks>, listener: &UnixListener, stopping: &Arc<AtomicBool>, began: Began, threads: Threads) {
    let mut turned_away = 0u32;
    let active = Arc::new(AtomicUsize::new(0));
    let calls = Arc::new(AtomicUsize::new(0));
    // Started before the first app, so it is there when the apps have taken every thread that the service may have. It ends with this loop.
    let (stand_by, waiting) = mpsc::sync_channel::<(UnixStream, Counted)>(STANDS_BY_FOR);
    let (its_networks, its_calls) = (Arc::clone(networks), Arc::clone(&calls));
    let stands_by = threads("azrun-stands-by", Box::new(move || {
        for (stream, counted) in waiting {
            crate::fault::hold("azrun", &Wall::new(), "one connection", || connection(&its_networks, stream, Seat::StandsBy, counted, &its_calls));
        }
    }));
    if let Err(error) = stands_by {
        eprintln!("azrun: the system gives no thread that stands by: when it gives none for a connection either, the runner looks like one that hangs: {error}");
    }
    for stream in listener.incoming() {
        if stopping.load(Ordering::SeqCst) {
            return;
        }
        // No file is left for it, say: without a rest the loop would take a whole core until one is.
        let Ok(stream) = stream else {
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        let caller = Caller::of(&stream, began);
        if !caller.may_ask() {
            // Not a word to it. A process that asks in a loop fills no log.
            turned_away = turned_away.saturating_add(1);
            if turned_away <= MOST_TOLD {
                eprintln!("azrun: a process of an app opened the socket of the runner and got no answer ({caller:?}): somebody may have broken out of the app");
            }
            continue;
        }
        let limit = networks.limits().connections;
        let before = active.fetch_add(1, Ordering::SeqCst);
        if before >= limit.saturating_add(CALLS) {
            active.fetch_sub(1, Ordering::SeqCst);
            let mut stream = stream;
            forward::refuse(&mut stream, 503, FULL, Some(5), Stands::NotKnown);
            continue;
        }
        let seat = if before >= limit { Seat::Call } else { Seat::Visitor };
        // A thread that does not start drops what it was given, so the connection lies where this loop finds it again.
        let taken = Arc::new(Mutex::new(Some((stream, Counted(Arc::clone(&active))))));
        let (connection_networks, calls, given) = (Arc::clone(networks), Arc::clone(&calls), Arc::clone(&taken));
        let started = threads("azrun-connection", Box::new(move || {
            let Some((stream, counted)) = take(&given) else { return };
            crate::fault::hold("azrun", &Wall::new(), "one connection", || connection(&connection_networks, stream, seat, counted, &calls));
        }));
        if started.is_err() {
            let Some(left) = take(&taken) else { continue };
            if let Err(mpsc::TrySendError::Full((mut stream, _counted)) | mpsc::TrySendError::Disconnected((mut stream, _counted))) = stand_by.try_send(left) {
                forward::refuse(&mut stream, 503, NO_THREAD, Some(5), Stands::NotKnown);
            }
        }
    }
}

fn take(place: &Mutex<Option<(UnixStream, Counted)>>) -> Option<(UnixStream, Counted)> {
    place.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// The words for one visitor more than the runner takes.
const FULL: &str = "the runner has as many connections as it takes: try again in a moment";

/// The words for a visitor, or a call that takes its time, while the system gives no thread.
const NO_THREAD: &str = "the system gives the runner no thread for this request: try again in a moment";

/// Serves one connection. `calls` counts the calls of server functions.
fn connection(networks: &Arc<Networks>, stream: UnixStream, seat: Seat, counted: Counted, calls: &Arc<AtomicUsize>) {
    let limits = networks.limits();
    let _ = stream.set_read_timeout(Some(Duration::from_secs(limits.read_seconds)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(60)));
    let Ok(read_half) = stream.try_clone() else { return };
    let mut reader = BufReader::new(read_half);
    let mut writer = &stream;
    let request = match http::read_request(&mut reader, limits.head_bytes) {
        Ok(request) => request,
        Err(ReadError::Closed) => return,
        Err(ReadError::TooLarge) => {
            let _ = http::write_text(&mut writer, 431, "the head of the request is too large", None);
            return;
        }
        Err(ReadError::Bad(why)) => {
            let _ = http::write_text(&mut writer, 400, why, None);
            return;
        }
        Err(error) if error.is_timeout() => {
            let _ = http::write_text(&mut writer, 408, "the head of the request did not arrive in time", None);
            return;
        }
        Err(_) => return,
    };
    // A call of a server function may wait for its turn for seconds: it gives its place back and is counted with its own kind.
    let _counted = if request.path() == "/v1/call" && seat != Seat::StandsBy {
        drop(counted);
        let before = calls.fetch_add(1, Ordering::SeqCst);
        let counted = Counted(Arc::clone(calls));
        if before >= limits.function_connections {
            let _ = http::write_text(&mut writer, 503, "the runner has as many calls of server functions as it takes: try again in a moment", Some(2));
            return;
        }
        counted
    } else {
        counted
    };
    let refused = |why: &str| {
        forward::refuse(&mut &stream, 503, why, Some(5), Stands::NotKnown);
        false
    };
    let consumed = match (seat, request.header("X-Azrun-Site").is_some()) {
        (Seat::Visitor, true) => {
            wait_for_body(&stream, &request);
            match api::network_of(&request).and_then(|network| networks.of(&network)) {
                Ok(runner) => forward::serve(&runner, &request, &mut reader, &mut writer),
                Err(error) => {
                    forward::refuse(&mut writer, error.status, &error.text, None, Stands::NotKnown);
                    false
                }
            }
        }
        (Seat::Call, true) => refused(FULL),
        (Seat::StandsBy, true) => refused(NO_THREAD),
        // Everything else starts something, or reads a long body: the question whether the runner works would wait behind it.
        (Seat::StandsBy, false) if request.method != "GET" => refused(NO_THREAD),
        // A runner that begins now would get no thread for its housekeeping, and would stay without it.
        (Seat::StandsBy, false) if api::network_of(&request).is_ok_and(|network| !networks.knows(&network)) => refused(NO_THREAD),
        (Seat::Visitor | Seat::Call | Seat::StandsBy, false) => api::handle(networks, &request, &mut reader, &mut writer),
    };
    let _ = stream.shutdown(Shutdown::Write);
    if !consumed {
        // A refusal is read by the proxy only when the connection is not closed with its body unread (that would reset it).
        let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
        let mut left = DRAIN_BYTES;
        let mut buffer = [0u8; 8192];
        while left > 0 {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(count) => left = left.saturating_sub(count),
            }
        }
    }
}

/// Until here a read of `stream` ended after `read-seconds` of the runner, the time for a head. From here on it ends after the time that the proxy
/// gives the body of this request, when it says one.
fn wait_for_body(stream: &UnixStream, request: &http::Request) {
    if let Some(pause) = crate::bridge::pause_of(request) {
        // Zero seconds would switch the limit off.
        let _ = stream.set_read_timeout(Some(pause.max(Duration::from_secs(1)))); // drop: a socket that takes no limit is closed, and the next read of it says so
    }
}

#[cfg(test)]
#[path = "server_test.rs"]
mod tests;

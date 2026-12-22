//! The way out of a function: a socket for the sandboxes of a site, behind which the proxy connects to a host of the function's `reach` list
//! and to no other. The runner and its sandboxes have no network of their own.
//!
//! A sandbox says in one line which function runs and where it wants to go: `{"site":...,"version":N,"function":...,"host":...,"port":N}`. The
//! proxy looks into the signed file of that version itself, resolves the name once, refuses an address that is not public, connects to the
//! address it has looked at, and answers `ok`. From there it passes bytes: the function speaks TLS with the host itself, so the proxy sees
//! neither its key nor its answers. A redirect to another host is another connection, which has to be on the list like the first.

use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::{Shutdown, TcpStream},
    os::unix::{
        fs::{chown, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex, PoisonError,
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;

/// The connections of the functions of one site at once.
const MOST: usize = 64;
/// How long a sandbox has to say where it wants to go, and the bytes of that line.
const ASK_WAIT: Duration = Duration::from_secs(5);
const ASK_BYTES: u64 = 2048;
/// How long a host may take to answer.
const CONNECT_WAIT: Duration = Duration::from_secs(10);
/// How long a host may go on after the function has ended its side, and how often that is looked at.
const LAST_WORDS: Duration = Duration::from_secs(10);
const LOOK_EVERY: Duration = Duration::from_millis(500);
/// How long a host may take no bytes before the connection ends.
const WRITE_WAIT: Duration = Duration::from_secs(30);

/// Where a function wants to go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    pub version: u64,
    pub function: String,
    pub host: String,
    pub port: u16,
}

impl Asked {
    fn read(line: &str) -> Option<Asked> {
        let value: Value = serde_json::from_str(line).ok()?;
        Some(Asked {
            version: value.get("version")?.as_u64()?,
            function: value.get("function")?.as_str()?.to_string(),
            host: value.get("host")?.as_str()?.to_string(),
            port: u16::try_from(value.get("port")?.as_u64()?).ok()?,
        })
    }
}

/// Whether the function of the signed file may go there: `Ok`, or the sentence for the log.
pub type May = Arc<dyn Fn(&Asked) -> Result<(), String> + Send + Sync>;
/// Makes the connection to a host that is on the list.
pub type Connect = Arc<dyn Fn(&str, u16, Duration) -> Result<TcpStream, String> + Send + Sync>;

/// Whether both ends of a connection are on this computer.
fn leads_here(stream: &TcpStream) -> bool {
    matches!((stream.local_addr(), stream.peer_addr()), (Ok(own), Ok(other)) if own.ip() == other.ip())
}

/// Resolves the name once, refuses it when one of its addresses is not public, and connects to an address that was looked at.
///
/// # Errors
///
/// A sentence for the log.
pub fn connect_public(host: &str, port: u16, wait: Duration) -> Result<TcpStream, String> {
    use std::net::ToSocketAddrs;
    let found: Vec<_> = (host, port).to_socket_addrs().map_err(|_| format!("{host} has no address"))?.take(16).collect();
    if let Some((address, what)) = found.iter().find_map(|address| Some((address, azlin_sdt::sitemeta_web::not_public(address.ip())?))) {
        return Err(format!("{host} leads to {}, which is {what}", address.ip()));
    }
    let until = Instant::now() + wait;
    for address in &found {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        if let Ok(stream) = TcpStream::connect_timeout(address, left) {
            // A firewall in front of this server does not see such a connection.
            if leads_here(&stream) {
                return Err(format!("{host} leads to this server itself"));
            }
            return Ok(stream);
        }
    }
    Err(format!("{host}:{port} does not answer"))
}

/// The socket, open until this is dropped.
pub struct Door {
    socket: PathBuf,
    stop: Arc<AtomicBool>,
}

impl std::fmt::Debug for Door {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "Door({})", self.socket.display())
    }
}

impl Door {
    /// Opens the socket. `group` is the group of the app runner; without one only this user can connect. `say` takes a line for the log.
    ///
    /// # Errors
    ///
    /// A sentence when the socket cannot be made.
    pub fn open(socket: &Path, group: Option<u32>, may: May, connect: Connect, say: Arc<dyn Fn(&str) + Send + Sync>) -> Result<Door, String> {
        let named = |error: io::Error| format!("{}: {error}", socket.display());
        let folder = socket.parent().ok_or("the socket has no folder")?;
        fs::create_dir_all(folder).map_err(named)?;
        let share = |path: &Path, mode: u32| -> io::Result<()> {
            if let Some(group) = group {
                chown(path, None, Some(group))?;
            }
            fs::set_permissions(path, fs::Permissions::from_mode(if group.is_some() { mode } else { mode & 0o700 }))
        };
        share(folder, 0o710).map_err(named)?;
        if fs::symlink_metadata(socket).is_ok() {
            if UnixStream::connect(socket).is_ok() {
                return Err(format!("{} is in use by another program", socket.display()));
            }
            fs::remove_file(socket).map_err(named)?;
        }
        let listener = UnixListener::bind(socket).map_err(named)?;
        share(socket, 0o660).map_err(named)?;
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        thread::Builder::new().name("azl-reach-door".to_string()).spawn(move || accept(&listener, &flag, &may, &connect, &say)).map_err(|error| format!("no thread for the functions: {error}"))?;
        Ok(Door { socket: socket.to_path_buf(), stop })
    }

    #[must_use]
    pub fn socket(&self) -> &Path {
        &self.socket
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wakes the thread, which then closes the socket.
        let _ = UnixStream::connect(&self.socket);
        let _ = fs::remove_file(&self.socket);
    }
}

struct Open(Arc<AtomicUsize>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn accept(listener: &UnixListener, stop: &AtomicBool, may: &May, connect: &Connect, say: &Arc<dyn Fn(&str) + Send + Sync>) {
    let count = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let Ok(mut stream) = stream else {
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        let before = count.fetch_add(1, Ordering::SeqCst);
        let open = Open(Arc::clone(&count));
        if before >= MOST {
            let _ = stream.write_all(b"no: too many connections\n");
            continue;
        }
        let (may, connect, say) = (Arc::clone(may), Arc::clone(connect), Arc::clone(say));
        let _ = thread::Builder::new().name("azl-reach".to_string()).spawn(move || {
            let _open = open;
            serve(stream, &may, &connect, &say);
        });
    }
}

/// One connection: the question, the answer, then the bytes both ways until one side ends.
fn serve(mut sandbox: UnixStream, may: &May, connect: &Connect, say: &Arc<dyn Fn(&str) + Send + Sync>) {
    let mut line = String::new();
    let read = sandbox.set_read_timeout(Some(ASK_WAIT)).and_then(|()| sandbox.try_clone()).and_then(|half| BufReader::new(half.take(ASK_BYTES)).read_line(&mut line));
    let Some(asked) = read.ok().and_then(|_| Asked::read(&line)) else {
        let _ = sandbox.write_all(b"no: not understood\n");
        return;
    };
    let made = may(&asked).and_then(|()| connect(&asked.host, asked.port, CONNECT_WAIT));
    let host = match made {
        Ok(host) => host,
        Err(why) => {
            say(&format!("function {}: {why}", asked.function));
            let _ = sandbox.write_all(format!("no: {}\n", why.replace(['\r', '\n'], " ")).as_bytes());
            return;
        }
    };
    if sandbox.write_all(b"ok\n").is_err() || sandbox.set_read_timeout(None).is_err() {
        return;
    }
    let _ = (host.set_nonblocking(false), host.set_nodelay(true), host.set_read_timeout(Some(LOOK_EVERY)), host.set_write_timeout(Some(WRITE_WAIT)));
    let quiet_since = Mutex::new(None::<Instant>);
    thread::scope(|scope| {
        let _ = thread::Builder::new().spawn_scoped(scope, || {
            copy(&sandbox, &host, &|| false);
            // The function has said all it wants to say, or its sandbox is gone. The host may still answer, for a while.
            let _ = host.shutdown(Shutdown::Write);
            *quiet_since.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
        });
        copy(&host, &sandbox, &|| quiet_since.lock().unwrap_or_else(PoisonError::into_inner).is_some_and(|since| since.elapsed() > LAST_WORDS));
        // The host has ended, or the sandbox is gone: both sides close, so that the other copy ends too.
        let _ = sandbox.shutdown(Shutdown::Both);
        let _ = host.shutdown(Shutdown::Both);
    });
}

/// Passes bytes until one side ends. `over` is asked when nothing came for a moment (only a reader with a time has such moments).
fn copy(mut from: impl Read, mut to: impl Write, over: &dyn Fn() -> bool) {
    let mut buffer = vec![0u8; 32 * 1024];
    loop {
        match from.read(&mut buffer) {
            Ok(0) => return,
            Ok(count) if to.write_all(&buffer[..count]).is_ok() => {}
            Err(error) if matches!(error.kind(), io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) && !over() => {}
            _ => return,
        }
    }
}

#[cfg(test)]
#[path = "reach_test.rs"]
mod tests;

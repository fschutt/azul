//! The way out of a function: a socket for the sandboxes of a site, behind which the proxy connects to a host of the function's `reach` list
//! and to no other. The runner and its sandboxes have no network of their own.
//!
//! A sandbox says in one line which function runs and where it wants to go: `{"site":...,"version":N,"function":...,"host":...,"port":N}`. The
//! proxy looks into the signed file of that version itself, resolves the name once, refuses an address that is not public, connects to the
//! address it has looked at, and answers `ok`. From there it passes bytes: the function speaks TLS with the host itself, so the proxy sees
//! neither its key nor its answers. A redirect to another host is another connection, which has to be on the list like the first.
//!
//! Many hosts can stand behind one server, which answers for the name in the first message of TLS. For an `https://` host that name has to be the
//! one of the list, too ([`pass_tls`]). The name inside of the TLS (`Host:`) is the one thing that nobody sees here.

use std::{
    fmt,
    io::{self, BufRead, BufReader, Read, Write},
    net::{IpAddr, Shutdown, TcpStream},
    path::Path,
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use azrun::os::net::UnixStream;
use rustls::server::Acceptor;
use serde_json::Value;

use crate::door::{Door, Entered, Most};

/// The connections of the functions of one site at once.
const MOST: usize = 64;
/// How long a sandbox has to say where it wants to go, and the bytes of that line.
const ASK_WAIT: Duration = Duration::from_secs(5);
const ASK_BYTES: u64 = 2048;
/// How long a host may take to answer.
pub const CONNECT_WAIT: Duration = Duration::from_secs(10);
/// How long a host may go on after the function has ended its side, and how often that is looked at.
const LAST_WORDS: Duration = Duration::from_secs(10);
const LOOK_EVERY: Duration = Duration::from_millis(500);
/// How long a host may take no bytes before the connection ends.
const WRITE_WAIT: Duration = Duration::from_secs(30);
/// The most bytes until the first message of TLS is whole, and the time that a program has for it.
const HELLO_BYTES: usize = 64 * 1024;
const HELLO_WAIT: Duration = Duration::from_secs(15);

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

/// What a program may say to a host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Speaks {
    /// TLS for the name of the host, and nothing else.
    Tls,
    /// What it likes: a `tcp://` host of the list.
    Anything,
}

/// Whether the function of the signed file may go there, or the sentence for the log.
pub type May = Arc<dyn Fn(&Asked) -> Result<Speaks, String> + Send + Sync>;
/// Makes the connection to a host that is on the list.
pub type Connect = Arc<dyn Fn(&str, u16, Duration) -> Result<TcpStream, NoWay> + Send + Sync>;

/// Whether both ends of a connection are on this computer.
fn leads_here(stream: &TcpStream) -> bool {
    matches!((stream.local_addr(), stream.peer_addr()), (Ok(own), Ok(other)) if own.ip() == other.ip())
}

/// Why there is no connection to a host.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum NoWay {
    /// The name has no address.
    NoAddress { host: String },
    /// One of its addresses is not public; what it is instead.
    NotPublic { host: String, address: IpAddr, what: &'static str },
    /// It leads to this server itself.
    Here { host: String },
    /// None of its addresses answers.
    Silent { host: String, port: u16 },
}

impl fmt::Display for NoWay {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoWay::NoAddress { host } => write!(out, "{host} has no address"),
            NoWay::NotPublic { host, address, what } => write!(out, "{host} leads to {address}, which is {what}"),
            NoWay::Here { host } => write!(out, "{host} leads to this server itself"),
            NoWay::Silent { host, port } => write!(out, "{host}:{port} does not answer"),
        }
    }
}

/// Resolves the name once, refuses it when one of its addresses is not public, and connects to an address that was looked at.
///
/// # Errors
///
/// Why there is no connection.
pub fn connect_public(host: &str, port: u16, wait: Duration) -> Result<TcpStream, NoWay> {
    use std::net::ToSocketAddrs;
    let name = || host.to_string();
    let found: Vec<_> = (host, port).to_socket_addrs().map_err(|_| NoWay::NoAddress { host: name() })?.take(16).collect();
    if found.is_empty() {
        return Err(NoWay::NoAddress { host: name() });
    }
    if let Some((address, what)) = found.iter().find_map(|address| Some((address, azlin_sdt::sitemeta_web::not_public(address.ip())?))) {
        return Err(NoWay::NotPublic { host: name(), address: address.ip(), what });
    }
    let until = Instant::now() + wait;
    for (address, others) in found.iter().zip((1..=found.len()).rev()) {
        // An address that is silent leaves the others their part of the time.
        let left = until.saturating_duration_since(Instant::now()) / u32::try_from(others).unwrap_or(u32::MAX);
        if left.is_zero() {
            break;
        }
        if let Ok(stream) = TcpStream::connect_timeout(address, left) {
            // A firewall in front of this server does not see such a connection.
            if leads_here(&stream) {
                return Err(NoWay::Here { host: name() });
            }
            return Ok(stream);
        }
    }
    Err(NoWay::Silent { host: name(), port })
}

/// Opens the way out at `socket`. `group` is the group of the app runner; without one only this user can connect. `say` takes a line for the log.
///
/// # Errors
///
/// A sentence when the socket cannot be made.
pub fn open(socket: &Path, group: Option<u32>, may: May, connect: Connect, say: Arc<dyn Fn(&str) + Send + Sync>) -> Result<Door, String> {
    Door::open(socket, group, "azl-reach", Most { connections: MOST, full: b"no: too many connections\n" }, Arc::new(move |stream, guest| {
        // Whoever reaches this socket is a sandbox of the site.
        match guest.enter(&stream) {
            Entered::In => serve(stream, &may, &connect, &say),
            Entered::Full => {}
        }
    }))
}

/// One connection: the question, the answer, then the bytes both ways until one side ends.
fn serve(mut sandbox: UnixStream, may: &May, connect: &Connect, say: &Arc<dyn Fn(&str) + Send + Sync>) {
    let mut line = String::new();
    let read = sandbox.set_read_timeout(Some(ASK_WAIT)).and_then(|()| sandbox.try_clone()).and_then(|half| BufReader::new(half.take(ASK_BYTES)).read_line(&mut line));
    let Some(asked) = read.ok().and_then(|_| Asked::read(&line)) else {
        let _ = sandbox.write_all(b"no: not understood\n");
        return;
    };
    let made = may(&asked).and_then(|speaks| connect(&asked.host, asked.port, CONNECT_WAIT).map(|host| (speaks, host)).map_err(|no| no.to_string()));
    let (speaks, host) = match made {
        Ok(made) => made,
        Err(why) => {
            say(&format!("function {}: {why}", asked.function));
            let _ = sandbox.write_all(format!("no: {}\n", why.replace(['\r', '\n'], " ")).as_bytes());
            return;
        }
    };
    if sandbox.write_all(b"ok\n").is_err() {
        return;
    }
    let passed = match speaks {
        Speaks::Tls => pass_tls(&sandbox, &[], &host, &asked.host),
        Speaks::Anything => {
            pass(&sandbox, &host);
            Ok(())
        }
    };
    match passed {
        Ok(()) | Err(NoHello::Gone) => {}
        Err(no @ (NoHello::NotTls | NoHello::OtherName { .. })) => say(&format!("function {}: {}: {no}", asked.function, asked.host)),
    }
}

/// Why nothing of a program goes to the host that it is connected to.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum NoHello {
    /// It left, or did not say its first message in time.
    Gone,
    NotTls,
    /// The name in its first message is another one than the one it asked for; `None` when there is no name.
    OtherName { name: Option<String> },
}

impl fmt::Display for NoHello {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoHello::Gone => out.write_str("nothing was said"),
            NoHello::NotTls => out.write_str("what was said is not TLS"),
            NoHello::OtherName { name: Some(name) } => write!(out, "the TLS is for {name}"),
            NoHello::OtherName { name: None } => out.write_str("the TLS names no host"),
        }
    }
}

/// Reads the first message of TLS of a program (`inside`) and gives all bytes that were read, for the host, when the message is for the name `host`.
/// `ahead` is what the program said before it was asked to. The message for a host that is an address names none.
///
/// # Errors
///
/// Why nothing goes to the host.
fn hello_for(mut inside: &UnixStream, ahead: &[u8], host: &str) -> Result<Vec<u8>, NoHello> {
    let until = Instant::now() + HELLO_WAIT;
    let (mut said, mut read) = (ahead.to_vec(), 0);
    let mut acceptor = Acceptor::default();
    let mut buffer = vec![0u8; 16 * 1024];
    let wanted = host.parse::<IpAddr>().is_err().then_some(host);
    loop {
        while read < said.len() {
            let mut rest = &said[read..];
            let taken = acceptor.read_tls(&mut rest).map_err(|_| NoHello::NotTls)?;
            read += taken;
            match acceptor.accept() {
                Ok(None) if taken > 0 => {}
                Ok(None) | Err(_) => return Err(NoHello::NotTls),
                Ok(Some(accepted)) => {
                    let name = accepted.client_hello().server_name().map(str::to_ascii_lowercase);
                    return if name.as_deref() == wanted { Ok(said) } else { Err(NoHello::OtherName { name }) };
                }
            }
        }
        if said.len() >= HELLO_BYTES {
            return Err(NoHello::NotTls);
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || inside.set_read_timeout(Some(left)).is_err() {
            return Err(NoHello::Gone);
        }
        match inside.read(&mut buffer) {
            Ok(0) => return Err(NoHello::Gone),
            Ok(count) => said.extend_from_slice(&buffer[..count]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return Err(NoHello::Gone),
        }
    }
}

/// [`pass`] for a program that may speak TLS with the host `name` and nothing else. `ahead` is what it said before it was asked to.
///
/// # Errors
///
/// Why nothing went to the host.
pub fn pass_tls(inside: &UnixStream, ahead: &[u8], mut host: &TcpStream, name: &str) -> Result<(), NoHello> {
    let first = hello_for(inside, ahead, name)?;
    // A host that takes nothing holds the place of the program no longer than this.
    if host.set_write_timeout(Some(WRITE_WAIT)).and_then(|()| host.write_all(&first)).is_ok() {
        pass(inside, host);
    }
    Ok(())
}

/// Passes the bytes of a program on this machine (`inside`) and a host both ways, until one side ends.
pub fn pass(inside: &UnixStream, host: &TcpStream) {
    if inside.set_read_timeout(None).is_err() {
        return;
    }
    let _ = (host.set_nonblocking(false), host.set_nodelay(true), host.set_read_timeout(Some(LOOK_EVERY)), host.set_write_timeout(Some(WRITE_WAIT)));
    let quiet_since = Mutex::new(None::<Instant>);
    thread::scope(|scope| {
        let _ = thread::Builder::new().spawn_scoped(scope, || {
            crate::fault::hold(&azlin_contain::Wall::new(), "one connection to a host", || copy(inside, host, &|| false));
            // The program has said all it wants to say, or it is gone. The host may still answer, for a while.
            let _ = host.shutdown(Shutdown::Write);
            *quiet_since.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
        });
        copy(host, inside, &|| quiet_since.lock().unwrap_or_else(PoisonError::into_inner).is_some_and(|since| since.elapsed() > LAST_WORDS));
        // The host has ended, or the program is gone: both sides close, so that the other copy ends too.
        // drop: a side that is closed already cannot be closed again
        let _ = inside.shutdown(Shutdown::Both);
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
pub(crate) mod tests;

//! The connection of a [`Session`] to the network: one TCP connection, one thread, a time limit on every wait.
//!
//! The session runs behind the wall of `azlin-contain`: the messages come from a server that nobody has checked yet, and a panic in a decoder ends this one
//! connection ([`crate::Why::Damaged`]) and not the program.

use std::{
    io::{ErrorKind, Read, Write},
    net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use crate::{
    limits::Limits,
    outcome::{At, End, Event, Look, Stop, Why},
    script::Job,
    session::{Account, Session},
};

/// The port of remote desktop.
pub const PORT: u16 = 3389;
/// The most addresses of one name that are tried.
const MOST_ADDRESSES: usize = 4;
/// How long the connection to one address may take.
const CONNECT: Duration = Duration::from_secs(10);
/// A wait ends after this time at the latest, so that a stop by the person is seen.
const LOOK_UP: Duration = Duration::from_millis(200);
/// How long the server may take to accept the bytes that wait for it.
const SEND: Duration = Duration::from_secs(20);

/// A server, as a person writes it: `198.51.100.7`, `server.example`, `server.example:3390`, `[2001:db8::7]:3389`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    pub host: String,
    pub port: u16,
}

impl Server {
    /// `None` for a text that is neither a name nor an address.
    #[must_use]
    pub fn read(text: &str) -> Option<Server> {
        let text = text.trim();
        if let Ok(address) = text.parse::<IpAddr>() {
            return Some(Server { host: address.to_string(), port: PORT });
        }
        if let Ok(address) = text.parse::<SocketAddr>() {
            return (address.port() != 0).then(|| Server { host: address.ip().to_string(), port: address.port() });
        }
        let (host, port) = match text.rsplit_once(':') {
            Some((host, port)) => (host, port.parse().ok().filter(|port| *port != 0)?),
            None => (text, PORT),
        };
        let is_label = |label: &str| !label.is_empty() && label.len() <= 63 && !label.starts_with('-') && !label.ends_with('-') && label.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
        let host = host.strip_suffix('.').unwrap_or(host);
        // `1.2.3` is a name to the rules of names, and always a mistyped address
        let is_number = host.rsplit('.').next().is_some_and(|last| last.bytes().all(|byte| byte.is_ascii_digit()));
        (host.len() <= 253 && host.split('.').all(is_label) && !is_number).then(|| Server { host: host.to_ascii_lowercase(), port })
    }
}

impl std::fmt::Display for Server {
    /// `server.example` for the usual port, `server.example:3390` for another one.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (self.host.contains(':'), self.port) {
            (_, PORT) => f.write_str(&self.host),
            (true, port) => write!(f, "[{}]:{port}", self.host),
            (false, port) => write!(f, "{}:{port}", self.host),
        }
    }
}

/// The button "Stop" of a window: every copy stops the same connection.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn stop(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    fn is_stopped(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

fn stopped(at: At, why: Why) -> End {
    End::Stopped(Stop { at, why, picture: None })
}

/// Fetches the certificate of the server, without a sign-in.
///
/// # Errors
///
/// Why there is none.
pub fn look(server: &Server, limits: &Limits, cancel: &Cancel) -> Result<Look, Stop> {
    let session = { let (host, limits) = (server.host.clone(), limits.clone()); move || Session::look(&host, limits) };
    match contained(server, session, cancel, |_| {}) {
        End::Looked(look) => Ok(look),
        End::Stopped(stop) => Err(stop),
        End::Ran(_) => Err(Stop { at: At::Certificate, why: Why::Damaged("session"), picture: None }),
    }
}

/// Signs in, runs the job and passes on what happens. `certificate` is the SHA-256 of the one that the person said yes to. The answer is the exit code of
/// the line; 101: no program of it ran.
///
/// # Errors
///
/// Why the line did not run to its end.
pub fn run(server: &Server, certificate: [u8; 32], account: Account, job: Job, limits: &Limits, cancel: &Cancel, tell: impl FnMut(Event)) -> Result<i32, Stop> {
    let session = { let (host, limits) = (server.host.clone(), limits.clone()); move || Session::run(&host, certificate, &account, job, limits) };
    match contained(server, session, cancel, tell) {
        End::Ran(code) => Ok(code),
        End::Stopped(stop) => Err(stop),
        End::Looked(_) => Err(Stop { at: At::Certificate, why: Why::Damaged("session"), picture: None }),
    }
}

fn contained(server: &Server, session: impl FnOnce() -> Session + Send + 'static, cancel: &Cancel, mut tell: impl FnMut(Event)) -> End {
    let (server, cancel) = (server.clone(), cancel.clone());
    let work = move |parts: &azlin_contain::Parts<'_, Event>| {
        let stream = match connect(&server, &cancel) {
            Ok(stream) => stream,
            Err(why) => return stopped(At::Greeting, why),
        };
        drive(stream, session(), &cancel, &mut |event| {
            // nobody listens any more: the connection ends too
            if !parts.hand(event) {
                cancel.stop();
            }
        })
    };
    let result = azlin_contain::run(work, |event| {
        tell(event);
        true
    });
    // where the decoder stopped is a place in the source, of use to nobody who reads the outcome
    result.unwrap_or_else(|_| stopped(At::SigningIn, Why::Damaged("decoder")))
}

fn connect(server: &Server, cancel: &Cancel) -> Result<TcpStream, Why> {
    let addresses = (server.host.as_str(), server.port).to_socket_addrs().map_err(|error| Why::Connect(error.kind()))?;
    let mut last = ErrorKind::NotFound;
    for address in addresses.take(MOST_ADDRESSES) {
        if cancel.is_stopped() {
            return Err(Why::Cancelled);
        }
        match TcpStream::connect_timeout(&address, CONNECT) {
            Ok(stream) => return Ok(stream),
            Err(error) => last = error.kind(),
        }
    }
    Err(Why::Connect(last))
}

/// Carries bytes between the network and the session until the session is over.
pub(crate) fn drive(mut stream: TcpStream, mut session: Session, cancel: &Cancel, tell: &mut dyn FnMut(Event)) -> End {
    let start = Instant::now();
    // drop: keys that wait for more bytes only arrive a little later
    let _ = stream.set_nodelay(true);
    if let Err(error) = stream.set_write_timeout(Some(SEND)) {
        return stopped(At::Greeting, Why::Connect(error.kind()));
    }
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let out = session.take();
        let sent = stream.write_all(&out);
        while let Some(event) = session.event() {
            tell(event);
        }
        if let Some(end) = session.end() {
            return end.clone();
        }
        if sent.is_err() {
            session.closed();
            continue;
        }
        if cancel.is_stopped() {
            session.cancel();
            continue;
        }
        let wait = session.wake().saturating_sub(start.elapsed()).clamp(Duration::from_millis(1), LOOK_UP);
        if let Err(error) = stream.set_read_timeout(Some(wait)) {
            return stopped(At::Greeting, Why::Connect(error.kind()));
        }
        match stream.read(&mut buffer) {
            Ok(0) => session.closed(),
            Ok(count) => session.feed(buffer.get(..count).unwrap_or_default(), start.elapsed()),
            // a read with a time limit ends with one of these two, depending on the system
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => session.tick(start.elapsed()),
            Err(_) => session.closed(),
        }
    }
}

#[cfg(test)]
#[path = "net_test.rs"]
mod net_test;

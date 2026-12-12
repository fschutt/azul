//! The listener: one thread for each connection, at most [`Limits::connections`] at the same moment, one
//! request on each, then the connection is closed. A client that is slow to send its head, or that sends a
//! head that is too long, is dropped; one more connection than the cap is answered with a 503 and dropped.
//! The live version is [`Shared`]: a request takes the version that is live when it starts and keeps it to
//! its end, so a switch to a newer version never cuts an answer in two.

use std::{
    io::Read,
    net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, RwLock,
    },
    thread,
    time::{Duration, Instant},
};

use azdrive_cli::tools::exit::Failure;

use crate::{http, limits::Limits, site::Site};

/// The seconds since 1970, as a function the caller hands in.
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// The version that is live, shared between the listener and the thread that looks at the place.
#[derive(Debug, Default)]
pub struct Shared {
    site: RwLock<Option<Arc<Site>>>,
}

impl Shared {
    #[must_use]
    pub fn new(site: Option<Site>) -> Shared {
        Shared { site: RwLock::new(site.map(Arc::new)) }
    }

    #[must_use]
    pub fn get(&self) -> Option<Arc<Site>> {
        self.site.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub fn set(&self, site: Site) {
        *self.site.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new(site));
    }
}

/// What ends a `run`.
#[derive(Clone, Debug)]
pub struct Stop {
    flag: Arc<AtomicBool>,
    addr: SocketAddr,
}

impl Stop {
    /// Asks the listener to stop; it does after the connection it is waiting for (this one wakes it).
    pub fn stop(&self) {
        self.flag.store(true, Ordering::SeqCst);
        let wake = if self.addr.ip().is_unspecified() { SocketAddr::new(if self.addr.is_ipv4() { IpAddr::from([127, 0, 0, 1]) } else { IpAddr::from([0, 0, 0, 0, 0, 0, 0, 1]) }, self.addr.port()) } else { self.addr };
        let _ = TcpStream::connect_timeout(&wake, Duration::from_secs(2));
    }
}

/// A listener that is bound and has not started.
pub struct Server {
    listener: TcpListener,
    shared: Arc<Shared>,
    limits: Limits,
    clock: Clock,
    active: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
}

/// Counts one connection while it lives.
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

enum HeadError {
    TooLarge,
    Gone,
}

fn read_head(stream: &mut TcpStream, limits: &Limits) -> Result<Vec<u8>, HeadError> {
    let deadline = Instant::now() + Duration::from_secs(limits.read_seconds);
    let mut buffer: Vec<u8> = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    loop {
        if let Some((end, _)) = http::head_end(&buffer) {
            if end > limits.header_bytes {
                return Err(HeadError::TooLarge);
            }
            buffer.truncate(end);
            return Ok(buffer);
        }
        if buffer.len() > limits.header_bytes {
            return Err(HeadError::TooLarge);
        }
        let left = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()).ok_or(HeadError::Gone)?;
        stream.set_read_timeout(Some(left)).map_err(|_| HeadError::Gone)?;
        match stream.read(&mut chunk) {
            Ok(0) => return Err(HeadError::Gone),
            Ok(count) => buffer.extend_from_slice(&chunk[..count]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return Err(HeadError::Gone),
        }
    }
}

fn answer(mut stream: TcpStream, shared: &Shared, limits: &Limits, clock: &Clock) {
    let _ = stream.set_nodelay(true);
    let now = clock();
    let _ = stream.set_write_timeout(Some(Duration::from_secs(limits.write_seconds)));
    let (response, site) = match read_head(&mut stream, limits) {
        Err(HeadError::Gone) => return,
        Err(HeadError::TooLarge) => (http::plain(431, "the request head is too long", now), None),
        Ok(head) => match http::parse(&head) {
            Ok(request) => {
                let site = shared.get();
                (http::respond(site.as_deref(), &request, now), site)
            }
            Err(refusal) => (http::refuse(&refusal, now), None),
        },
    };
    let mut writer = &stream;
    let _ = http::write_response(&mut writer, &response, site.as_deref());
    let _ = stream.shutdown(Shutdown::Write);
    // Whatever else the client sent is read and dropped for a moment, so that closing does not reset the
    // connection under an answer that is still on its way.
    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
    let _ = std::io::copy(&mut (&stream).take(64 * 1024), &mut std::io::sink());
}

impl Server {
    /// Binds `bind:port`.
    ///
    /// # Errors
    ///
    /// A config failure (78) for an address that is none, a refusal (2) for an address that is not this
    /// computer's own (plain HTTP only there: [`crate::config::check_bind`]), an IO failure (74) for a port
    /// that cannot be taken, with what to do about it.
    pub fn bind(bind: &str, port: u16, shared: Arc<Shared>, limits: Limits, clock: Clock) -> Result<Server, Failure> {
        let ip: IpAddr = bind.parse().map_err(|_| Failure::config("bind", format!("{bind:?} is not an IP address (127.0.0.1 is this computer)")))?;
        crate::config::check_bind(bind, false)?;
        let listener = TcpListener::bind(SocketAddr::new(ip, port)).map_err(|error| {
            let hint = match error.kind() {
                std::io::ErrorKind::AddrInUse => " (another program listens there: choose another port)",
                std::io::ErrorKind::PermissionDenied => " (a port below 1024 needs the right to bind it: the service unit has it, a plain run does not)",
                _ => "",
            };
            Failure::new(74, "listen", format!("cannot listen on {ip}:{port}: {error}{hint}"))
        })?;
        Ok(Server { listener, shared, limits, clock, active: Arc::new(AtomicUsize::new(0)), stop: Arc::new(AtomicBool::new(false)) })
    }

    /// The address that is bound (the port that was chosen when `port` was 0).
    ///
    /// # Panics
    ///
    /// Never in practice: a bound listener has an address.
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.listener.local_addr().expect("a bound listener has an address")
    }

    #[must_use]
    pub fn stop_handle(&self) -> Stop {
        Stop { flag: Arc::clone(&self.stop), addr: self.addr() }
    }

    /// Answers connections until [`Stop::stop`].
    pub fn run(self) {
        for stream in self.listener.incoming() {
            if self.stop.load(Ordering::SeqCst) {
                break;
            }
            let Ok(stream) = stream else {
                thread::sleep(Duration::from_millis(50));
                continue;
            };
            let count = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            let slot = Slot(Arc::clone(&self.active));
            if count > self.limits.connections {
                let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
                let response = http::plain(503, "too many connections: try again", (self.clock)());
                let mut writer = &stream;
                let _ = http::write_response(&mut writer, &response, None);
                drop(slot);
                continue;
            }
            let (shared, limits, clock) = (Arc::clone(&self.shared), self.limits.clone(), Arc::clone(&self.clock));
            let _ = thread::Builder::new().name("azproxy-connection".to_string()).spawn(move || {
                let _slot = slot;
                answer(stream, &shared, &limits, &clock);
            });
        }
    }
}

#[cfg(test)]
#[path = "server_test.rs"]
mod tests;

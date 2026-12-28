//! The word to systemd that this program still works (`WatchdogSec` of the unit). A program that hangs says nothing and is started again.
//!
//! The word is sent only after the program has answered a question asked from outside its own loops, so a listener that hangs while the
//! rest runs counts as a program that hangs.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use std::io::{self, Read, Write};

use crate::unit::WATCHDOG_SECONDS;

/// Where systemd wants the word, and how often: from the environment that it gives a service with a watchdog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Watched {
    socket: String,
    every: Duration,
}

impl Watched {
    /// `None` when no watchdog waits for this process. `read` gives a variable of the environment.
    #[must_use]
    pub fn of(read: &dyn Fn(&str) -> Option<String>, pid: u32) -> Option<Watched> {
        let socket = read("NOTIFY_SOCKET").filter(|name| name.starts_with(['/', '@']) && name.len() > 1)?;
        let micros: u64 = read("WATCHDOG_USEC")?.parse().ok().filter(|micros| *micros > 0)?;
        if read("WATCHDOG_PID").is_some_and(|other| other.parse() != Ok(pid)) {
            return None;
        }
        Some(Watched { socket, every: Duration::from_micros(micros / 6) })
    }

    /// Sends the word.
    ///
    /// # Errors
    ///
    /// When nobody reads the socket.
    #[cfg(unix)]
    pub fn tell(&self) -> io::Result<()> {
        let from = std::os::unix::net::UnixDatagram::unbound()?;
        from.set_write_timeout(Some(Duration::from_secs(5)))?;
        #[cfg(target_os = "linux")]
        if let Some(name) = self.socket.strip_prefix('@') {
            use std::os::linux::net::SocketAddrExt;
            let to = std::os::unix::net::SocketAddr::from_abstract_name(name)?;
            return from.send_to_addr(b"WATCHDOG=1", &to).map(|_| ());
        }
        from.send_to(b"WATCHDOG=1", &self.socket).map(|_| ())
    }

    /// There is no systemd.
    ///
    /// # Errors
    ///
    /// Always.
    #[cfg(not(unix))]
    pub fn tell(&self) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    /// [`Watched::tell`], with a line in the log when nobody took the word. For a start of several steps, each of which may take its time.
    pub fn say(&self) {
        if let Err(error) = self.tell() {
            note(&format!("the watchdog of systemd did not take the word that this program works, and will start it again: {error}"));
        }
    }

    /// Tells systemd as long as `alive` says so, until `stop` is set.
    pub fn run(&self, stop: &AtomicBool, alive: &mut dyn FnMut() -> bool) {
        while !stop.load(Ordering::SeqCst) {
            let next = Instant::now() + self.every;
            if alive() {
                self.say();
            } else {
                note(&format!("a question of this program to itself had no answer: when that goes on for {WATCHDOG_SECONDS} s, systemd starts it again"));
            }
            while Instant::now() < next && !stop.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(100).min(self.every));
            }
        }
    }
}

/// A line for the log of the service.
fn note(line: &str) {
    // drop: not `eprintln!`, which panics when nobody reads the standard error any more
    let _ = writeln!(io::stderr(), "{line}");
}

/// Whether the listener at `address` still does something with a connection within `wait`: it gets a line that is no request, and an answer
/// or the end of the connection both count.
#[must_use]
pub fn answers(address: SocketAddr, wait: Duration) -> bool {
    let ip = match address.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&SocketAddr::new(ip, address.port()), wait) else { return false };
    if stream.set_read_timeout(Some(wait)).and_then(|()| stream.set_write_timeout(Some(wait))).is_err() {
        return false;
    }
    match stream.write_all(b"-\r\n\r\n-\r\n\r\n").and_then(|()| stream.read(&mut [0])) {
        Ok(_) => true,
        // A connection that was ended is an answer too; none in the time is not.
        Err(error) => !matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut),
    }
}

#[cfg(test)]
#[path = "watchdog_test.rs"]
mod tests;

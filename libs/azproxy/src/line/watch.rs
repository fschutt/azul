//! What the system watches for a thread of the line, by the number (token) that its events carry.
//!
//! On Linux and on a Mac a change is told once, and the next one again. Windows tells one change and then waits to be asked again ([`Watch::ask`]), and `mio`
//! watches only sockets of its own there: it gets a second handle of the same socket, which goes when the watching ends.

use std::{collections::HashMap, io};

#[cfg(windows)]
use std::os::windows::io::AsSocket as Socket;
#[cfg(unix)]
use std::os::fd::{AsRawFd as Socket, RawFd};

use mio::{Interest, Registry, Token};

#[cfg(unix)]
type Kept = RawFd;
#[cfg(windows)]
type Kept = mio::net::TcpStream;

/// What a socket can be, so that the system can watch it.
pub trait Watchable: Socket {}
impl<S: Socket> Watchable for S {}

#[derive(Default)]
pub struct Watch {
    kept: HashMap<usize, Kept>,
}

#[cfg(unix)]
fn kept(socket: &impl Watchable) -> io::Result<Kept> {
    Ok(socket.as_raw_fd())
}

/// The kind of the socket does not matter for the watching, so one of UDP is kept in the same type.
#[cfg(windows)]
fn kept(socket: &impl Watchable) -> io::Result<Kept> {
    Ok(mio::net::TcpStream::from_std(std::net::TcpStream::from(socket.as_socket().try_clone_to_owned()?)))
}

fn with(kept: &mut Kept, does: impl FnOnce(&mut dyn mio::event::Source) -> io::Result<()>) -> io::Result<()> {
    #[cfg(unix)]
    return does(&mut mio::unix::SourceFd(kept));
    #[cfg(windows)]
    does(kept)
}

impl Watch {
    /// Watches `socket` both ways.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn begin(&mut self, registry: &Registry, socket: &impl Watchable, token: usize) -> io::Result<()> {
        let mut kept = kept(socket)?;
        with(&mut kept, |mut source| registry.register(&mut source, Token(token), Interest::READABLE | Interest::WRITABLE))?;
        self.kept.insert(token, kept);
        Ok(())
    }

    /// Call this while the socket is still open.
    pub fn end(&mut self, registry: &Registry, token: usize) {
        if let Some(mut kept) = self.kept.remove(&token) {
            // drop: a socket that the system does not watch any more is what is wanted
            let _ = with(&mut kept, |mut source| registry.deregister(&mut source));
        }
    }

    /// Asks for the next change of what is used up now: there is nothing more to read, or no room to write. A side that is ready is not asked for: Windows
    /// would say so without an end.
    #[cfg(windows)]
    pub fn ask(&mut self, registry: &Registry, token: usize, readable: bool, writable: bool) -> io::Result<()> {
        let wanted = match (readable, writable) {
            (true, true) => return Ok(()),
            (false, true) => Interest::READABLE,
            (true, false) => Interest::WRITABLE,
            (false, false) => Interest::READABLE | Interest::WRITABLE,
        };
        match self.kept.get_mut(&token) {
            Some(kept) => with(kept, |mut source| registry.reregister(&mut source, Token(token), wanted)),
            None => Ok(()),
        }
    }
}

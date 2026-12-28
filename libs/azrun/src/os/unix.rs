//! What the standard library has no name for on Linux and on a Mac: a connection from a chosen port, and an open connection that is given to another process.

use std::{
    io::{self, IoSlice, IoSliceMut},
    mem::MaybeUninit,
    net::{Ipv4Addr, SocketAddrV4, TcpStream},
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::UnixStream,
    },
    process::Stdio,
    time::Duration,
};

use rustix::{
    io::{fcntl_setfd, Errno, FdFlags},
    net::{self, sockopt, AddressFamily, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer, SendAncillaryMessage, SendFlags, SocketType},
};

/// A socket at a port of the loopback, which several sockets have side by side as long as none of them listens.
fn socket_at(port: u16) -> io::Result<OwnedFd> {
    let socket = net::socket(AddressFamily::INET, SocketType::STREAM, None)?;
    fcntl_setfd(&socket, FdFlags::CLOEXEC)?;
    sockopt::set_socket_reuseaddr(&socket, true)?;
    net::bind(&socket, &SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))?;
    Ok(socket)
}

/// Whether nobody listens on this port of the loopback.
#[must_use]
pub fn is_free(port: u16) -> bool {
    socket_at(port).is_ok()
}

/// Connects to `port` of the loopback from the port `from`.
///
/// # Errors
///
/// The one of the system; [`io::ErrorKind::TimedOut`] after `wait`.
pub fn call_from(from: u16, port: u16, wait: Duration) -> io::Result<TcpStream> {
    let socket = socket_at(from)?;
    // The time to send is also the time to connect; zero would be no limit.
    sockopt::set_socket_timeout(&socket, sockopt::Timeout::Send, Some(wait.max(Duration::from_millis(1))))?;
    net::connect(&socket, &SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)).map_err(|error| match error {
        Errno::INPROGRESS => io::Error::from(io::ErrorKind::TimedOut),
        error => error.into(),
    })?;
    let stream = TcpStream::from(socket);
    stream.set_write_timeout(None)?;
    Ok(stream)
}

/// One byte for the process at the other end, and with it an open connection.
///
/// # Errors
///
/// The one of the system.
pub fn send_open(way: &UnixStream, byte: u8, connection: Option<&UnixStream>) -> io::Result<()> {
    let mut room = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut more = SendAncillaryBuffer::new(&mut room);
    let fds = connection.map(|connection| [connection.as_fd()]);
    if let Some(fds) = &fds {
        if !more.push(SendAncillaryMessage::ScmRights(fds)) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
    }
    net::sendmsg(way, &[IoSlice::new(&[byte])], &mut more, SendFlags::empty())?;
    Ok(())
}

/// What [`send_open`] sent.
///
/// # Errors
///
/// The one of the system; [`io::ErrorKind::UnexpectedEof`] when the other end is closed.
pub fn take_open(way: &UnixStream) -> io::Result<(u8, Option<UnixStream>)> {
    let mut byte = [0u8; 1];
    let mut room = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut more = RecvAncillaryBuffer::new(&mut room);
    let came = rustix::io::retry_on_intr(|| net::recvmsg(way, &mut [IoSliceMut::new(&mut byte)], &mut more, RecvFlags::empty()))?;
    if came.bytes == 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    let connection: Option<OwnedFd> = more.drain().find_map(|message| match message {
        RecvAncillaryMessage::ScmRights(mut fds) => fds.next(),
        _ => None,
    });
    Ok((byte[0], connection.map(UnixStream::from)))
}

/// A connection whose other end is the standard input and output of a program.
///
/// # Errors
///
/// The one of the system.
pub fn stdio_pair() -> io::Result<(UnixStream, Stdio, Stdio)> {
    let (ours, theirs) = UnixStream::pair()?;
    let input = OwnedFd::from(theirs.try_clone()?);
    Ok((ours, Stdio::from(input), Stdio::from(OwnedFd::from(theirs))))
}

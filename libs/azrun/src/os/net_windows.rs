//! Local sockets with a path. Windows has them since 2018, and the standard library has no name for them. A stream is a socket like one of TCP for every
//! call but the ones that name an address, so it is kept as a [`TcpStream`], whose reads, writes and limits of time are used.

#![allow(unsafe_code)]

use std::{
    io::{self, IoSlice, IoSliceMut, Read, Write},
    net::{Shutdown, TcpStream},
    os::windows::io::{AsRawSocket, AsSocket, BorrowedSocket, FromRawSocket, OwnedSocket, RawSocket},
    path::Path,
    ptr,
    time::Duration,
};

use windows_sys::Win32::Networking::WinSock::{
    accept, bind, connect, listen, WSAGetLastError, WSAIoctl, WSASocketW, WSAStartup, AF_UNIX, INVALID_SOCKET, SIO_AF_UNIX_GETPEERPID, SOCKADDR, SOCKADDR_UN, SOCKET, SOCK_STREAM, WSADATA, WSA_FLAG_NO_HANDLE_INHERIT,
    WSA_FLAG_OVERLAPPED,
};

/// The connections that wait for [`UnixListener::accept`].
const WAITING: i32 = 128;
/// Winsock 2.2.
const VERSION: u16 = 0x0202;

fn last() -> io::Error {
    // SAFETY: the call takes nothing and returns a number.
    io::Error::from_raw_os_error(unsafe { WSAGetLastError() })
}

fn owned(socket: SOCKET) -> io::Result<OwnedSocket> {
    if socket == INVALID_SOCKET {
        return Err(last());
    }
    let raw = RawSocket::try_from(socket).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
    // SAFETY: the system gave the socket out just now, and nobody else has it.
    Ok(unsafe { OwnedSocket::from_raw_socket(raw) })
}

fn raw(socket: &impl AsRawSocket) -> SOCKET {
    socket.as_raw_socket() as SOCKET
}

fn fresh() -> io::Result<OwnedSocket> {
    let mut about = WSADATA::default();
    // SAFETY: the pointer is to a local value. Windows counts the calls, and the end of the process takes them all back.
    let code = unsafe { WSAStartup(VERSION, &raw mut about) };
    if code != 0 {
        return Err(io::Error::from_raw_os_error(code));
    }
    // SAFETY: no pointer is given but null, which stands for the usual.
    owned(unsafe { WSASocketW(i32::from(AF_UNIX), SOCK_STREAM, 0, ptr::null(), 0, WSA_FLAG_OVERLAPPED | WSA_FLAG_NO_HANDLE_INHERIT) })
}

/// The address of a path: UTF-8, with a zero at its end.
fn address(path: &Path) -> io::Result<SOCKADDR_UN> {
    let text = path.to_str().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the path of a socket is not text"))?;
    let mut address = SOCKADDR_UN { sun_family: AF_UNIX, ..Default::default() };
    if text.len() >= address.sun_path.len() || text.contains('\0') {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("the path of a socket has at most {} bytes: {text}", address.sun_path.len() - 1)));
    }
    for (to, from) in address.sun_path.iter_mut().zip(text.bytes()) {
        *to = from.cast_signed();
    }
    Ok(address)
}

const LENGTH: i32 = size_of::<SOCKADDR_UN>() as i32;

/// One end of a connection.
#[derive(Debug)]
pub struct UnixStream(TcpStream);

impl UnixStream {
    /// # Errors
    ///
    /// The one of the system; [`io::ErrorKind::ConnectionRefused`] when nobody listens there.
    pub fn connect(path: impl AsRef<Path>) -> io::Result<UnixStream> {
        let (socket, address) = (fresh()?, address(path.as_ref())?);
        // SAFETY: the socket is open, and the address lives until the call returns.
        if unsafe { connect(raw(&socket), (&raw const address).cast::<SOCKADDR>(), LENGTH) } != 0 {
            return Err(last());
        }
        Ok(UnixStream(TcpStream::from(socket)))
    }

    /// # Errors
    ///
    /// The one of the system.
    pub fn try_clone(&self) -> io::Result<UnixStream> {
        self.0.try_clone().map(UnixStream)
    }

    /// # Errors
    ///
    /// The one of the system.
    pub fn set_read_timeout(&self, time: Option<Duration>) -> io::Result<()> {
        self.0.set_read_timeout(time)
    }

    /// # Errors
    ///
    /// The one of the system.
    pub fn set_write_timeout(&self, time: Option<Duration>) -> io::Result<()> {
        self.0.set_write_timeout(time)
    }

    /// # Errors
    ///
    /// The one of the system.
    pub fn set_nonblocking(&self, on: bool) -> io::Result<()> {
        self.0.set_nonblocking(on)
    }

    /// # Errors
    ///
    /// The one of the system.
    pub fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        self.0.shutdown(how)
    }

    /// The process that opened the connection at the other end.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn peer_process(&self) -> io::Result<u32> {
        let (mut process, mut wrote) = (0u32, 0u32);
        // SAFETY: the socket is open; the call writes at most four bytes into `process` and the count into `wrote`.
        let code = unsafe { WSAIoctl(raw(&self.0), SIO_AF_UNIX_GETPEERPID, ptr::null(), 0, (&raw mut process).cast(), size_of::<u32>() as u32, &raw mut wrote, ptr::null_mut(), None) };
        if code != 0 { Err(last()) } else { Ok(process) }
    }
}

impl AsSocket for UnixStream {
    fn as_socket(&self) -> BorrowedSocket<'_> {
        self.0.as_socket()
    }
}

impl Read for &UnixStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        (&self.0).read(buffer)
    }

    fn read_vectored(&mut self, buffers: &mut [IoSliceMut<'_>]) -> io::Result<usize> {
        (&self.0).read_vectored(buffers)
    }
}

impl Write for &UnixStream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        (&self.0).write(bytes)
    }

    fn write_vectored(&mut self, buffers: &[IoSlice<'_>]) -> io::Result<usize> {
        (&self.0).write_vectored(buffers)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Read for UnixStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        (&*self).read(buffer)
    }
}

impl Write for UnixStream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        (&*self).write(bytes)
    }

    fn write_vectored(&mut self, buffers: &[IoSlice<'_>]) -> io::Result<usize> {
        (&*self).write_vectored(buffers)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Who called: a program without a name. [`UnixStream::peer_process`] says which one.
#[derive(Clone, Copy, Debug)]
pub struct SocketAddr;

/// The door that others connect to.
#[derive(Debug)]
pub struct UnixListener(OwnedSocket);

impl UnixListener {
    /// Makes the file `path`, which must not be there, and listens on it.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn bind(path: impl AsRef<Path>) -> io::Result<UnixListener> {
        let (socket, address) = (fresh()?, address(path.as_ref())?);
        // SAFETY: the socket is open, and the address lives until the call returns.
        if unsafe { bind(raw(&socket), (&raw const address).cast::<SOCKADDR>(), LENGTH) } != 0 || unsafe { listen(raw(&socket), WAITING) } != 0 {
            return Err(last());
        }
        Ok(UnixListener(socket))
    }

    /// Waits for the next connection.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn accept(&self) -> io::Result<(UnixStream, SocketAddr)> {
        // SAFETY: the socket is open; null says that the address of the other end is not wanted.
        let socket = owned(unsafe { accept(raw(&self.0), ptr::null_mut(), ptr::null_mut()) })?;
        Ok((UnixStream(TcpStream::from(socket)), SocketAddr))
    }

    /// Every connection, one after another, without an end.
    pub fn incoming(&self) -> impl Iterator<Item = io::Result<UnixStream>> + '_ {
        std::iter::repeat_with(|| self.accept().map(|(stream, _)| stream))
    }

    /// # Errors
    ///
    /// The one of the system.
    pub fn try_clone(&self) -> io::Result<UnixListener> {
        self.0.try_clone().map(UnixListener)
    }
}

#[cfg(test)]
#[path = "net_windows_test.rs"]
mod tests;

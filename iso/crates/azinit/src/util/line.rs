//! A line between two programs of a node, and the wires that are handed over on it.
//!
//! No program of a node can look for another one: there is no name and no port. init makes a line for two of them and gives an end to each.
//! For each thing that one wants from the other it makes a pair of sockets (a [`Wire`]), keeps one, and sends the other over the line:
//!
//! ```text
//!  door ══ line ══════════════════════════════► store      made by init, lives as long as the node
//!  door ── wire of one question ──────────────► store      made by the door, ends with the question
//! ```
//!
//! So the answers of two questions never mix, and when a program ends, all its wires end with it: the other side hears that at once.
//!
//! The other side may be a program that a stranger has taken over. Every call here says for itself that it does not wait
//! (`MSG_DONTWAIT`). The mark on the socket would not do: both programs hold the same socket for a moment, and the other one could take the
//! mark away and stop a thread of this one.

use std::io::{self, IoSlice, IoSliceMut};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{ready, Context, Poll};
use std::time::Duration;

use rustix::io::Errno;
use rustix::net::{
    sockopt, AddressFamily, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags,
    SendAncillaryBuffer, SendAncillaryMessage, SendFlags, Shutdown, SocketFlags, SocketType,
};
use tokio::io::unix::AsyncFd;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// One end of a line. Each message on it has a fixed length and exactly one handle.
#[derive(Debug)]
pub struct Line(AsyncFd<OwnedFd>);

/// One end of a pair of sockets for the bytes of one thing: a question and its answer.
#[derive(Debug)]
pub struct Wire(AsyncFd<OwnedFd>);

/// How often [`Shared::left`] looks when something waits to be read.
const LOOK: Duration = Duration::from_secs(1);

/// What a message says that is nothing but its handle.
const A_WIRE: [u8; 1] = *b"w";

fn made(kind: SocketType) -> io::Result<(OwnedFd, OwnedFd)> {
    let flags = SocketFlags::CLOEXEC | SocketFlags::NONBLOCK;
    Ok(rustix::net::socketpair(
        AddressFamily::UNIX,
        kind,
        flags,
        None,
    )?)
}

/// `handle`, when it is a local socket of this kind. Somebody else sent it, and it can be anything.
fn watched(handle: OwnedFd, kind: SocketType) -> io::Result<AsyncFd<OwnedFd>> {
    let is = sockopt::socket_domain(&handle)? == AddressFamily::UNIX
        && sockopt::socket_type(&handle)? == kind;
    if !is {
        return Err(wrong("the handle is no local socket of the kind"));
    }
    AsyncFd::new(handle)
}

fn wrong(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

impl Line {
    /// Both ends of a new line.
    ///
    /// # Errors
    /// The system gives no more sockets.
    pub fn pair() -> io::Result<(OwnedFd, OwnedFd)> {
        made(SocketType::SEQPACKET)
    }

    /// The line whose end this is. Call it in a runtime.
    ///
    /// # Errors
    /// It is the end of something else.
    pub fn of(end: OwnedFd) -> io::Result<Line> {
        watched(end, SocketType::SEQPACKET).map(Line)
    }

    /// Lets so many bytes wait on the way to the other program, as far as the kernel gives that much. init hands the same end to each
    /// program that comes after this one, and whoever had it before can have made the room small.
    ///
    /// # Errors
    /// The kernel refuses it.
    pub fn holds(&self, bytes: usize) -> io::Result<()> {
        Ok(sockopt::set_socket_send_buffer_size(
            self.0.get_ref(),
            bytes,
        )?)
    }

    /// Sends `message` with `handle`, or says `WouldBlock` when too many wait on the line. The handle stays the caller's.
    ///
    /// # Errors
    /// Nobody has the other end, or the line is full.
    pub fn give(&self, message: &[u8], handle: impl AsFd) -> io::Result<()> {
        let handles = [handle.as_fd()];
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut control = SendAncillaryBuffer::new(&mut space);
        if !control.push(SendAncillaryMessage::ScmRights(&handles)) {
            return Err(io::Error::other("no room for one handle"));
        }
        let flags = SendFlags::NOSIGNAL | SendFlags::DONTWAIT;
        let sent = rustix::net::sendmsg(
            self.0.get_ref(),
            &[IoSlice::new(message)],
            &mut control,
            flags,
        )?;
        // the kernel takes a message of this kind whole or not at all
        if sent == message.len() {
            Ok(())
        } else {
            Err(io::Error::other("half a message went out"))
        }
    }

    /// [`Line::give`], and waits for as long as the line is full.
    ///
    /// # Errors
    /// Nobody has the other end.
    pub async fn send(&self, message: &[u8], handle: impl AsFd) -> io::Result<()> {
        loop {
            let mut room = self.0.writable().await?;
            match room.try_io(|_| self.give(message, &handle)) {
                Ok(done) => return done,
                Err(_full) => {}
            }
        }
    }

    /// The next message of `N` bytes, with its handle.
    ///
    /// # Errors
    /// `UnexpectedEof`: nobody has the other end any more. `InvalidData`: a message of another length, or not with exactly one handle; the
    /// ones after it can be read.
    pub async fn receive<const N: usize>(&self) -> io::Result<([u8; N], OwnedFd)> {
        loop {
            let mut there = self.0.readable().await?;
            match there.try_io(|line| take(line.get_ref())) {
                Ok(message) => return message,
                Err(_empty) => {}
            }
        }
    }

    /// Makes a wire and hands its other end over.
    ///
    /// # Errors
    /// As [`Line::give`].
    pub fn open(&self) -> io::Result<Wire> {
        let (ours, theirs) = Wire::pair()?;
        self.give(&A_WIRE, &theirs)?;
        Ok(ours)
    }

    /// As [`Line::open`], for a thread that waits for the answer itself: each read and each write gives up after `within`. The other side
    /// cannot take that away, because the limits belong to our end and it never has that one.
    ///
    /// # Errors
    /// As [`Line::give`].
    pub fn open_waiting(&self, within: Duration) -> io::Result<UnixStream> {
        let (ours, theirs) = UnixStream::pair()?;
        ours.set_read_timeout(Some(within))?;
        ours.set_write_timeout(Some(within))?;
        self.give(&A_WIRE, &theirs)?;
        Ok(ours)
    }

    /// The next wire that the other side has opened with [`Line::open`] or [`Line::open_waiting`].
    ///
    /// # Errors
    /// As [`Line::receive`].
    pub async fn opened(&self) -> io::Result<Wire> {
        let (message, end) = self.receive::<{ A_WIRE.len() }>().await?;
        if message != A_WIRE {
            return Err(wrong("another word than the one for a wire"));
        }
        Wire::of(end)
    }
}

/// Reads one message, if one is there.
fn take<const N: usize>(line: &OwnedFd) -> io::Result<([u8; N], OwnedFd)> {
    let mut message = [0u8; N];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    let flags = RecvFlags::CMSG_CLOEXEC | RecvFlags::DONTWAIT;
    let got = rustix::net::recvmsg(
        line,
        &mut [IoSliceMut::new(&mut message)],
        &mut control,
        flags,
    )?;
    let mut handles = Vec::new();
    for part in control.drain() {
        if let RecvAncillaryMessage::ScmRights(sent) = part {
            handles.extend(sent);
        }
    }
    if got.bytes == 0 && handles.is_empty() {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    let is_cut = got
        .flags
        .intersects(ReturnFlags::TRUNC | ReturnFlags::CTRUNC);
    let handle = handles.pop();
    match handle {
        Some(handle) if got.bytes == N && !is_cut && handles.is_empty() => Ok((message, handle)),
        _ => Err(wrong("not one handle with a message of the right length")),
    }
}

impl Wire {
    /// Our end, and the one for the other program.
    ///
    /// # Errors
    /// The system gives no more sockets.
    pub fn pair() -> io::Result<(Wire, OwnedFd)> {
        let (ours, theirs) = made(SocketType::STREAM)?;
        Ok((Wire(AsyncFd::new(ours)?), theirs))
    }

    /// The wire whose end this is. Call it in a runtime.
    ///
    /// # Errors
    /// It is the end of something else.
    pub fn of(end: OwnedFd) -> io::Result<Wire> {
        watched(end, SocketType::STREAM).map(Wire)
    }
}

/// The error of the kernel for "the other side has let go" is the end of the bytes, whichever word it has for it.
fn ended(why: Errno) -> io::Error {
    match why {
        Errno::PIPE | Errno::CONNRESET => io::ErrorKind::BrokenPipe.into(),
        other => other.into(),
    }
}

impl AsyncRead for &Wire {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        into: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        loop {
            let mut there = ready!(self.0.poll_read_ready(cx))?;
            let room = into.initialize_unfilled();
            if room.is_empty() {
                return Poll::Ready(Ok(()));
            }
            let read = there.try_io(|wire| {
                let read = rustix::net::recv(wire.get_ref(), &mut *room, RecvFlags::DONTWAIT);
                let (_, bytes) = read.map_err(ended)?;
                Ok(bytes)
            });
            match read {
                Ok(bytes) => {
                    into.advance(bytes?);
                    return Poll::Ready(Ok(()));
                }
                Err(_empty) => {}
            }
        }
    }
}

impl AsyncWrite for &Wire {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        loop {
            let mut room = ready!(self.0.poll_write_ready(cx))?;
            let sent = room.try_io(|wire| {
                let flags = SendFlags::NOSIGNAL | SendFlags::DONTWAIT;
                rustix::net::send(wire.get_ref(), bytes, flags).map_err(ended)
            });
            match sent {
                Ok(done) => return Poll::Ready(done),
                Err(_full) => {}
            }
        }
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        // the kernel has every byte that was written
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(rustix::net::shutdown(self.0.get_ref(), Shutdown::Write).map_err(ended))
    }
}

impl AsyncRead for Wire {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        into: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut &*self).poll_read(cx, into)
    }
}

impl AsyncWrite for Wire {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut &*self).poll_write(cx, bytes)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut &*self).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut &*self).poll_shutdown(cx)
    }
}

/// One end of a wire with two owners in this program: one reads the question, the other one writes the answer. It ends when both let go.
#[derive(Debug, Clone)]
pub struct Shared(Arc<Wire>);

impl Shared {
    #[must_use]
    pub fn new(wire: Wire) -> Shared {
        Shared(Arc::new(wire))
    }

    /// Returns when the other program has let go of its end. As long as something of it waits here unread, the kernel does not wake us for that, and
    /// this looks once in a while.
    pub async fn left(&self) {
        loop {
            let Ok(mut there) = self.0 .0.readable().await else {
                return;
            };
            if there.ready().is_read_closed() {
                return;
            }
            let mut one = [0u8; 1];
            let looked = there.try_io(|wire| {
                let flags = RecvFlags::PEEK | RecvFlags::DONTWAIT;
                Ok(rustix::net::recv(wire.get_ref(), &mut one, flags)?.1)
            });
            match looked {
                Ok(Ok(0) | Err(_)) => return,
                Ok(Ok(_)) => tokio::time::sleep(LOOK).await,
                Err(_empty) => {}
            }
        }
    }
}

impl AsyncRead for Shared {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        into: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut &*self.0).poll_read(cx, into)
    }
}

impl AsyncWrite for Shared {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut &*self.0).poll_write(cx, bytes)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut &*self.0).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut &*self.0).poll_shutdown(cx)
    }
}

#[cfg(test)]
#[path = "line_test.rs"]
mod tests;

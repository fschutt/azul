//! One question of the store, and its answer from a program beside it: the one that asks the control
//! database ([`super::program`]), or the one that copies to another provider
//! ([`crate::s3d::offsite::program`]).
//!
//! Each question has a connection of its own ([`Opens`]), so an answer never belongs to another one.
//! When the other program ends, for example because init starts it anew, the connection ends too. The
//! store then says that it does not know what became of the question, as it does for a server on the
//! internet that stops in the middle of an answer.
//!
//! A message is its length in four bytes and JSON of this length. Bytes of any length (the answer of the
//! database, a file) follow a message in pieces, each with its length before it. A piece of the length 0
//! says that this was all. A connection that ends before it was cut off.

use std::future::Future;
use std::io;
use std::sync::Arc;

use azlin_proto::Secret;
use bytes::Bytes;
use serde::de::DeserializeOwned;
use serde::Serialize;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::Semaphore;

/// The connection of one question.
pub trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}

impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

/// Makes the connection of one question.
pub trait Opens: Send + Sync + 'static {
    /// # Errors
    /// The other program cannot be reached.
    fn open(&self) -> io::Result<Box<dyn Stream>>;
}

/// The most bytes of one piece.
pub const PIECE_MAX: usize = 1 << 20;

fn too_long(what: &str, bytes: usize, most: usize) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("{what} of {bytes} bytes, and at most {most} are taken"),
    )
}

/// Sends `message`.
///
/// # Errors
/// It is longer than a length can say, or the other program is gone.
pub async fn put<T: Serialize>(to: &mut (impl AsyncWrite + Unpin), message: &T) -> io::Result<()> {
    // a message can hold a token
    let text = Secret::new(serde_json::to_vec(message)?);
    put_text(to, text.expose()).await
}

/// Sends a message that is written already: `text` is its JSON.
///
/// # Errors
/// As [`put`].
pub async fn put_text(to: &mut (impl AsyncWrite + Unpin), text: &[u8]) -> io::Result<()> {
    let length =
        u32::try_from(text.len()).map_err(|_| too_long("a message", text.len(), PIECE_MAX))?;
    to.write_all(&length.to_be_bytes()).await?;
    to.write_all(text).await?;
    to.flush().await
}

/// Reads one message of at most `most` bytes.
///
/// # Errors
/// It is longer, does not read, or the connection ended.
pub async fn take<T: DeserializeOwned>(
    from: &mut (impl AsyncRead + Unpin),
    most: usize,
) -> io::Result<T> {
    let mut length = [0u8; 4];
    from.read_exact(&mut length).await?;
    let length = usize::try_from(u32::from_be_bytes(length)).unwrap_or(usize::MAX);
    if length > most {
        return Err(too_long("a message", length, most));
    }
    let mut text = Secret::new(vec![0u8; length]);
    from.read_exact(text.expose_mut()).await?;
    serde_json::from_slice(text.expose()).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            // the words of the parser can repeat a value
            azlin_proto::scrub::serde_message(&e.to_string()),
        )
    })
}

/// Sends `bytes` in pieces, without the end ([`put_end`]).
///
/// # Errors
/// The other program is gone.
pub async fn put_bytes(to: &mut (impl AsyncWrite + Unpin), bytes: &[u8]) -> io::Result<()> {
    for piece in bytes.chunks(PIECE_MAX) {
        let length =
            u32::try_from(piece.len()).map_err(|_| too_long("a piece", piece.len(), PIECE_MAX))?;
        to.write_all(&length.to_be_bytes()).await?;
        to.write_all(piece).await?;
    }
    Ok(())
}

/// Says that these were all the bytes.
///
/// # Errors
/// The other program is gone.
pub async fn put_end(to: &mut (impl AsyncWrite + Unpin)) -> io::Result<()> {
    to.write_all(&0u32.to_be_bytes()).await?;
    to.flush().await
}

/// The next piece. None: these were all.
///
/// # Errors
/// The connection ended before that, or the piece is longer than [`PIECE_MAX`].
pub async fn take_piece(from: &mut (impl AsyncRead + Unpin)) -> io::Result<Option<Bytes>> {
    let mut length = [0u8; 4];
    from.read_exact(&mut length).await?;
    let length = usize::try_from(u32::from_be_bytes(length)).unwrap_or(usize::MAX);
    if length == 0 {
        return Ok(None);
    }
    if length > PIECE_MAX {
        return Err(too_long("a piece", length, PIECE_MAX));
    }
    let mut piece = vec![0u8; length];
    from.read_exact(&mut piece).await?;
    Ok(Some(Bytes::from(piece)))
}

/// All the pieces, `most` bytes at most.
///
/// # Errors
/// As [`take_piece`], or there are more bytes.
pub async fn take_bytes(from: &mut (impl AsyncRead + Unpin), most: usize) -> io::Result<Vec<u8>> {
    let mut all = Vec::new();
    while let Some(piece) = take_piece(from).await? {
        let length = all.len().saturating_add(piece.len());
        if length > most {
            return Err(too_long("an answer", length, most));
        }
        all.extend_from_slice(&piece);
    }
    Ok(all)
}

/// Does `work` with every connection that `next` brings, until there is none any more: `at_once` at the
/// same time. The next one waits until one before it is done.
///
/// # Errors
/// What `next` says.
pub async fn each<N, W>(
    at_once: usize,
    mut next: impl FnMut() -> N,
    work: impl Fn(Box<dyn Stream>) -> W,
) -> io::Result<()>
where
    N: Future<Output = io::Result<Option<Box<dyn Stream>>>>,
    W: Future<Output = ()> + Send + 'static,
{
    let places = Arc::new(Semaphore::new(at_once));
    loop {
        let place = Arc::clone(&places)
            .acquire_owned()
            .await
            .map_err(io::Error::other)?;
        let Some(connection) = next().await? else {
            return Ok(());
        };
        let work = work(connection);
        tokio::spawn(async move {
            work.await;
            drop(place);
        });
    }
}

#[cfg(test)]
#[path = "talk_test.rs"]
mod tests;

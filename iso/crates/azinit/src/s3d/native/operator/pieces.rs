//! The file of an order, for a program that reads and does not wait.
//!
//! `azlin_orders` reads as from a pipe, on a thread of its own. It reads the file only when the order in front of it was found good, and each piece is
//! asked of the client in that moment. So a server never holds the file of an order that it refuses.

use std::io;

use bytes::{Buf as _, Bytes};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::super::answer::Refused;
use super::super::between::Body;
use super::super::reply::PIECE;

/// The half that is read from.
pub(super) struct Pieces {
    here: Bytes,
    asks: mpsc::Sender<usize>,
    comes: mpsc::Receiver<Bytes>,
}

/// The half that has the client.
pub(super) struct Client {
    asks: mpsc::Receiver<usize>,
    gives: mpsc::Sender<Bytes>,
}

pub(super) fn pieces() -> (Pieces, Client) {
    let (wants, asks) = mpsc::channel(1);
    let (gives, comes) = mpsc::channel(1);
    let pieces = Pieces {
        here: Bytes::new(),
        asks: wants,
        comes,
    };
    (pieces, Client { asks, gives })
}

impl io::Read for Pieces {
    /// 0 when no more comes: the file ended, or the client left. Whether the file is whole says its hash.
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if self.here.is_empty() && !into.is_empty() {
            if self.asks.blocking_send(into.len().min(PIECE)).is_err() {
                return Ok(0);
            }
            self.here = self.comes.blocking_recv().unwrap_or_default();
        }
        let length = into.len().min(self.here.len());
        if let Some(into) = into.get_mut(..length) {
            self.here.copy_to_slice(into);
        }
        Ok(length)
    }
}

impl Client {
    /// Waits for `work`, and takes up to `length` bytes from the client when it asks for them.
    ///
    /// # Errors
    /// The thread of the work ended without an answer.
    pub(super) async fn serve<T>(
        mut self,
        body: &mut impl Body,
        length: u64,
        mut work: JoinHandle<T>,
    ) -> Result<T, Refused> {
        let mut left = usize::try_from(length).unwrap_or(0);
        loop {
            tokio::select! {
                done = &mut work => return done.map_err(|why| {
                    log::error!(target: "azlin::operator", "an order ended without an answer: {why}");
                    Refused::NotReadable
                }),
                Some(most) = self.asks.recv() => {
                    let piece = if left == 0 {
                        Bytes::new()
                    } else {
                        // a client that left gives nothing more, and the order hears that its file is cut
                        body.next(most.min(left)).await.ok().flatten().unwrap_or_default()
                    };
                    left = left.saturating_sub(piece.len());
                    if self.gives.send(piece).await.is_err() {
                        left = 0;
                    }
                }
            }
        }
    }
}

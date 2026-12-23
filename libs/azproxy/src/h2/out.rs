//! What a connection of HTTP/2 has to send: the heads of its frames and what is made for it lie here, and between them pieces of pages that lie
//! in memory anyway. A page is not copied for each of its visitors.

use std::{collections::VecDeque, io::IoSlice, sync::Arc};

/// A piece of a page that is smaller than this is copied: to hold on to its page and to name it costs as much. It also caps the pieces that
/// wait, with a client that has room for a byte at a time.
const LEAST_SHARED: usize = 1024;
/// The parts that are given at once: a page of 1 KB is two, its heads and itself, and a record of TLS holds sixteen of them.
pub const MOST_PARTS: usize = 40;
/// The bytes that are out are let go when they are so many.
const MOST_BEHIND: usize = 16 * 1024;
/// The buffer that a connection keeps while it waits for its next request: room for the heads of a few answers.
const KEPT_BYTES: usize = 1024;

/// A piece of a page.
struct Shared {
    /// It goes out before the byte of [`Out::own`] with this number.
    before: usize,
    page: Arc<[u8]>,
    from: usize,
    to: usize,
}

/// Bytes that wait to be sent, in their order.
#[derive(Default)]
pub struct Out {
    /// What was written for this connection.
    pub(super) own: Vec<u8>,
    /// The bytes of `own` that are out.
    at: usize,
    shared: VecDeque<Shared>,
    /// The bytes of all pieces in `shared`.
    shared_bytes: usize,
}

impl Out {
    /// The bytes that wait.
    #[must_use]
    pub fn len(&self) -> usize {
        self.own.len() - self.at + self.shared_bytes
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Puts the bytes `from..to` of a page behind everything that waits.
    pub(super) fn share(&mut self, page: &Arc<[u8]>, from: usize, to: usize) {
        if to - from < LEAST_SHARED {
            return self.own.extend_from_slice(&page[from..to]);
        }
        self.shared.push_back(Shared { before: self.own.len(), page: Arc::clone(page), from, to });
        self.shared_bytes += to - from;
    }

    /// Names the first parts that wait in `parts`, and says how many they are. There may be more behind them.
    pub fn parts<'a>(&'a self, parts: &mut [IoSlice<'a>; MOST_PARTS]) -> usize {
        let (mut count, mut at) = (0, self.at);
        let mut name = |bytes: &'a [u8]| {
            if bytes.is_empty() {
                return true;
            }
            let Some(slot) = parts.get_mut(count) else { return false };
            *slot = IoSlice::new(bytes);
            count += 1;
            true
        };
        for piece in &self.shared {
            if !name(&self.own[at..piece.before]) || !name(&piece.page[piece.from..piece.to]) {
                return count;
            }
            at = piece.before;
        }
        name(&self.own[at..]);
        count
    }

    /// Lets the first `count` bytes go: they are sent, or the TLS layer has them.
    pub fn sent(&mut self, count: usize) {
        debug_assert!(count <= self.len(), "{count} bytes of {} are out", self.len());
        let mut left = count;
        while left > 0 {
            let until = self.shared.front().map_or(self.own.len(), |piece| piece.before);
            let own = left.min(until - self.at);
            self.at += own;
            left -= own;
            let Some(piece) = self.shared.front_mut() else { break };
            let shared = left.min(piece.to - piece.from);
            piece.from += shared;
            self.shared_bytes -= shared;
            left -= shared;
            if piece.from == piece.to {
                self.shared.pop_front();
            }
        }
        if self.is_empty() {
            self.own.clear();
            self.at = 0;
        } else if self.at >= MOST_BEHIND {
            // A long answer never leaves this empty: what is out may not pile up behind it.
            self.own.drain(..self.at);
            for piece in &mut self.shared {
                piece.before -= self.at;
            }
            self.at = 0;
        }
    }

    /// Gives the buffer back when nothing waits: a connection without a request holds next to nothing.
    pub fn rest(&mut self) {
        if self.is_empty() && self.own.capacity() > KEPT_BYTES {
            *self = Out::default();
        }
    }
}

#[cfg(test)]
#[path = "out_test.rs"]
mod tests;

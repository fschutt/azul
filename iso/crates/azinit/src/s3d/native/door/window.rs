//! How many bytes may be under way on a connection: little while small questions go to and fro, much while
//! something large moves, and never more on all connections together than the node has put aside.
//!
//! A client that sends the last byte of an object first and never the first one makes the node keep
//! everything between them. With a fixed window of 64 MiB, a hundred such clients would take 6 GiB. Here
//! they take what [`Window::all`] says, and the ones after them go on with the small window: slower, and
//! still served. (QUIC takes no permission back: a client that got the large window and did not use it may
//! still send as much later. Only one who has said who he is gets it, and a device has 8 connections.)

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use azlin_proto::units::ByteSize;
use noq::{Connection, PathId, VarInt};

use crate::s3d::native::settings::Window;

/// What the node has put aside for large transfers.
#[derive(Debug)]
pub(super) struct Budget {
    window: Window,
    free: Mutex<ByteSize>,
}

/// Which way the bytes go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Way {
    ToTheNode,
    ToTheClient,
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Budget {
    pub(super) fn new(window: Window) -> Arc<Budget> {
        Arc::new(Budget {
            window,
            free: Mutex::new(window.all),
        })
    }

    /// What a transfer over a way of `round_trip` gets on top of the small window: as much as fits on the
    /// way at full speed, or what is left.
    fn take(&self, round_trip: Duration) -> ByteSize {
        let micros = u64::try_from(round_trip.as_micros()).unwrap_or(u64::MAX);
        let fits = self.window.speed.get().saturating_mul(micros) / 1_000_000;
        let wanted = ByteSize::new(fits)
            .max(self.window.large_from)
            .min(self.window.large_to);
        let mut free = held(&self.free);
        let gets = wanted.min(*free);
        *free = free.saturating_sub(gets);
        gets
    }

    fn give(&self, back: ByteSize) {
        let mut free = held(&self.free);
        *free = free.saturating_add(back).min(self.window.all);
    }

    #[cfg(test)]
    pub(super) fn free(&self) -> ByteSize {
        *held(&self.free)
    }
}

/// The windows of one connection.
#[derive(Debug)]
pub(super) struct Windows {
    connection: Connection,
    budget: Arc<Budget>,
    to_the_node: Mutex<Moving>,
    to_the_client: Mutex<Moving>,
}

/// The large transfers of a connection in one direction. They share one window.
#[derive(Debug, Default)]
struct Moving {
    transfers: usize,
    on_top: ByteSize,
}

/// One large transfer, until it is dropped.
#[derive(Debug)]
pub(super) struct Transfer {
    windows: Arc<Windows>,
    way: Way,
}

impl Windows {
    pub(super) fn new(connection: Connection, budget: Arc<Budget>) -> Arc<Windows> {
        Arc::new(Windows {
            connection,
            budget,
            to_the_node: Mutex::default(),
            to_the_client: Mutex::default(),
        })
    }

    fn moving(&self, way: Way) -> MutexGuard<'_, Moving> {
        held(match way {
            Way::ToTheNode => &self.to_the_node,
            Way::ToTheClient => &self.to_the_client,
        })
    }

    fn set(&self, way: Way, on_top: ByteSize) {
        let bytes = self.budget.window.small.saturating_add(on_top).get();
        match way {
            Way::ToTheNode => self
                .connection
                .set_receive_window(VarInt::from_u64(bytes).unwrap_or(VarInt::from_u32(u32::MAX))),
            Way::ToTheClient => self.connection.set_send_window(bytes),
        }
    }

    /// Comes back when the connection has ended.
    pub(super) async fn ended(&self) {
        // whoever ended it, and why, makes no difference to a question that nobody waits for
        let _ = self.connection.closed().await;
    }

    /// How many bytes one transfer moves before it counts as a large one.
    pub(super) fn large(&self) -> ByteSize {
        self.budget.window.small
    }

    /// Something large begins to move.
    pub(super) fn begin(self: &Arc<Self>, way: Way) -> Transfer {
        let mut moving = self.moving(way);
        moving.transfers += 1;
        if moving.transfers == 1 {
            let round_trip = self.connection.rtt(PathId::ZERO).unwrap_or_default();
            moving.on_top = self.budget.take(round_trip);
            self.set(way, moving.on_top);
        }
        Transfer {
            windows: Arc::clone(self),
            way,
        }
    }
}

impl Drop for Transfer {
    fn drop(&mut self) {
        let mut moving = self.windows.moving(self.way);
        moving.transfers = moving.transfers.saturating_sub(1);
        if moving.transfers == 0 {
            let on_top = std::mem::take(&mut moving.on_top);
            self.windows.set(self.way, ByteSize::ZERO);
            self.windows.budget.give(on_top);
        }
    }
}

#[cfg(test)]
#[path = "window_test.rs"]
mod tests;

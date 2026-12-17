//! The loopback ports of the instances: handed out in order from a range, each held by a [`Lease`] until the instance is gone.
//!
//! A port is offered only if a listener could bind it a moment ago, so a port that another program on the machine holds is skipped.
//! Between that test and the start of the app another program can still take it; the app then fails to start, the supervisor
//! sees the exit, and the next start takes the next port.

use std::{
    collections::HashSet,
    net::{Ipv4Addr, TcpListener},
    sync::{Arc, Mutex},
};

/// The ports of one runner.
#[derive(Debug)]
pub struct PortPool {
    first: u16,
    last: u16,
    state: Mutex<State>,
}

#[derive(Debug)]
struct State {
    next: u16,
    taken: HashSet<u16>,
}

/// A port that is in use by one instance; it is free again when this is dropped.
#[derive(Debug)]
pub struct Lease {
    pool: Arc<PortPool>,
    port: u16,
}

impl Lease {
    #[must_use]
    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.pool.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).taken.remove(&self.port);
    }
}

impl PortPool {
    /// A pool over `first..=last` (the two are swapped when they are the wrong way round).
    #[must_use]
    pub fn new(first: u16, last: u16) -> Arc<PortPool> {
        let (first, last) = if first <= last { (first.max(1), last.max(1)) } else { (last.max(1), first.max(1)) };
        Arc::new(PortPool { first, last, state: Mutex::new(State { next: first, taken: HashSet::new() }) })
    }

    /// The number of ports the pool has.
    #[must_use]
    pub fn size(&self) -> usize {
        usize::from(self.last - self.first) + 1
    }

    /// The ports that are leased now.
    #[must_use]
    pub fn leased(&self) -> usize {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).taken.len()
    }

    /// The next free port, or `None` when every port of the range is leased or held by another program.
    #[must_use]
    pub fn lease(self: &Arc<PortPool>) -> Option<Lease> {
        let mut state = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for _ in 0..self.size() {
            let port = state.next;
            state.next = if port >= self.last { self.first } else { port + 1 };
            if state.taken.contains(&port) {
                continue;
            }
            if TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok() {
                state.taken.insert(port);
                return Some(Lease { pool: Arc::clone(self), port });
            }
        }
        None
    }
}

#[cfg(test)]
#[path = "ports_test.rs"]
mod tests;

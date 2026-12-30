//! The tasks of a client, all in one place, so that a stop can end every one of them.
//!
//! The QUIC library starts tasks of its own, for the socket and for each connection. It gets them
//! from [`Owned`], which puts them into the same set as ours. When [`Tasks::end`] returns, none of
//! them runs any more, and no new one can start.

use std::{
    future::Future,
    io,
    net::UdpSocket,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Instant,
};

use noq::{AsyncTimer, AsyncUdpSocket, Runtime, TokioRuntime};
use tokio::{runtime::Handle, sync::oneshot, task::JoinSet};

/// The client was stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stopped;

#[derive(Debug)]
pub(crate) struct Tasks {
    runtime: Handle,
    /// `None` after the end.
    running: Mutex<Option<JoinSet<()>>>,
}

impl Tasks {
    pub(crate) fn new(runtime: Handle) -> Tasks {
        Tasks {
            runtime,
            running: Mutex::new(Some(JoinSet::new())),
        }
    }

    fn set(&self) -> MutexGuard<'_, Option<JoinSet<()>>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts a task. After the end the task is dropped without having run.
    pub(crate) fn spawn(&self, task: impl Future<Output = ()> + Send + 'static) {
        if let Some(set) = self.set().as_mut() {
            // Those that have ended leave the set here, so it does not grow with the uploads.
            while set.try_join_next().is_some() {}
            set.spawn_on(task, &self.runtime);
        }
    }

    /// Does work on a thread that is there for it: what waits for the disk, and what checks or makes a
    /// signature or a key. In a debug build a signature of ML-DSA-87 needs 130 KiB of stack for its
    /// check and 350 KiB to be made, and the thread that waits for the client may not have that. One
    /// check does not come here: `azlin-space-log` checks the signature of a log entry on the thread
    /// that waits. The stop waits for such work: a file is written whole or not begun.
    pub(crate) async fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, Stopped> {
        let (give, take) = oneshot::channel();
        match self.set().as_mut() {
            Some(set) => {
                while set.try_join_next().is_some() {}
                set.spawn_blocking_on(
                    move || {
                        // drop: the caller may have gone meanwhile, and the work is done all the same
                        let _ = give.send(work());
                    },
                    &self.runtime,
                );
            }
            None => return Err(Stopped),
        }
        take.await.map_err(|_| Stopped)
    }

    /// Tells every task to end and waits for none. The tasks of the QUIC library hold this set, and
    /// the set holds them: a client that is dropped without a stop has to open that ring itself.
    pub(crate) fn abandon(&self) {
        // Taken first and dropped afterwards: a task that ends may look into the set.
        let set = self.set().take();
        drop(set);
    }

    /// How many tasks run now.
    pub(crate) fn count(&self) -> usize {
        self.set().as_mut().map_or(0, |set| {
            while set.try_join_next().is_some() {}
            set.len()
        })
    }

    /// Ends every task and waits until the last one is gone.
    pub(crate) async fn end(&self) {
        let set = self.set().take();
        if let Some(mut set) = set {
            set.shutdown().await;
        }
    }
}

/// The runtime for the QUIC library: that of tokio, with its tasks in our set.
#[derive(Debug)]
pub(crate) struct Owned(pub(crate) Arc<Tasks>);

impl Runtime for Owned {
    fn new_timer(&self, at: Instant) -> Pin<Box<dyn AsyncTimer>> {
        TokioRuntime.new_timer(at)
    }

    fn spawn(&self, task: Pin<Box<dyn Future<Output = ()> + Send>>) {
        self.0.spawn(task);
    }

    fn wrap_udp_socket(&self, socket: UdpSocket) -> io::Result<Box<dyn AsyncUdpSocket>> {
        TokioRuntime.wrap_udp_socket(socket)
    }

    fn now(&self) -> Instant {
        TokioRuntime.now()
    }
}

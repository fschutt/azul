//! What a thread waits with for many connections at once: `epoll` of Linux, and a bell that other threads ring. The calls are the ones of
//! `rustix`, which owns the unsafe part.

use std::{
    io,
    mem::MaybeUninit,
    os::fd::{AsFd, OwnedFd},
    time::Duration,
};

use rustix::event::{
    epoll::{self, CreateFlags, Event, EventData, EventFlags},
    eventfd, EventfdFlags, Timespec,
};

/// The most events of one look: more connections are looked at in the next one, so no connection waits behind a thousand others.
const MOST_EVENTS: usize = 256;
/// The key of the bell.
pub const BELL: u64 = u64::MAX;

/// What a connection waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum For {
    /// Something to read, or the end of the other side.
    Reading,
    /// Room to write.
    Writing,
    Both,
}

impl For {
    fn flags(self) -> EventFlags {
        match self {
            For::Reading => EventFlags::IN | EventFlags::RDHUP,
            For::Writing => EventFlags::OUT,
            For::Both => EventFlags::IN | EventFlags::RDHUP | EventFlags::OUT,
        }
    }
}

/// The set of connections that one thread waits for.
pub struct Poll {
    epoll: OwnedFd,
    bell: OwnedFd,
}

impl Poll {
    /// # Errors
    ///
    /// The error of the system: it has no more files for this program.
    pub fn new() -> io::Result<Poll> {
        let poll = Poll { epoll: epoll::create(CreateFlags::CLOEXEC)?, bell: eventfd(0, EventfdFlags::NONBLOCK | EventfdFlags::CLOEXEC)? };
        epoll::add(&poll.epoll, &poll.bell, EventData::new_u64(BELL), EventFlags::IN)?;
        Ok(poll)
    }

    /// A bell for other threads: [`ring`] ends the wait of this one.
    ///
    /// # Errors
    ///
    /// The error of the system.
    pub fn bell(&self) -> io::Result<OwnedFd> {
        self.bell.try_clone()
    }

    /// Waits for `source` from now on, under the number `key`.
    ///
    /// # Errors
    ///
    /// The error of the system.
    pub fn add(&self, source: impl AsFd, key: u64, what: For) -> io::Result<()> {
        Ok(epoll::add(&self.epoll, source, EventData::new_u64(key), what.flags())?)
    }

    /// Waits for something else of a source that is in the set.
    ///
    /// # Errors
    ///
    /// The error of the system.
    pub fn change(&self, source: impl AsFd, key: u64, what: For) -> io::Result<()> {
        Ok(epoll::modify(&self.epoll, source, EventData::new_u64(key), what.flags())?)
    }

    /// Takes a source out. One that is closed goes by itself.
    pub fn remove(&self, source: impl AsFd) {
        let _ = epoll::delete(&self.epoll, source);
    }

    /// Waits at most `wait` and puts the keys of the sources that are ready into `ready`. Returns whether the bell rang.
    ///
    /// # Errors
    ///
    /// The error of the system; an interrupted wait is none.
    pub fn wait(&self, wait: Duration, ready: &mut Vec<u64>) -> io::Result<bool> {
        ready.clear();
        let wait = Timespec { tv_sec: i64::try_from(wait.as_secs()).unwrap_or(i64::MAX), tv_nsec: wait.subsec_nanos().into() };
        let mut room = [const { MaybeUninit::<Event>::uninit() }; MOST_EVENTS];
        let events = match epoll::wait(&self.epoll, &mut room[..], Some(&wait)) {
            Ok((events, _)) => events,
            Err(error) if error == rustix::io::Errno::INTR => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        let mut rang = false;
        for event in events.iter() {
            let data = event.data;
            match data.u64() {
                BELL => rang = true,
                key => ready.push(key),
            }
        }
        if rang {
            let _ = rustix::io::read(&self.bell, &mut [0u8; 8]);
        }
        Ok(rang)
    }
}

/// Rings a bell. One that rings already goes on ringing.
pub fn ring(bell: &OwnedFd) {
    let _ = rustix::io::write(bell, &1u64.to_ne_bytes());
}

#[cfg(test)]
#[path = "poll_test.rs"]
mod tests;

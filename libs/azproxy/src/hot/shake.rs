//! The threads that do the handshakes of TLS. Each holds many that wait for their client and computes one at a time.

use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use azlin_contain::Wall;

use super::{
    poll::{For, Poll},
    Desk, Fresh, Hot,
};
use crate::{
    server::Lane,
    tls::{Shake, Step},
};

/// The time between two looks for handshakes that take too long.
const SWEEP: Duration = Duration::from_millis(500);
/// How far below the other threads of the system these are: a handshake may wait for a moment, an open connection should not.
const NICE: i32 = 5;
/// The handshakes that are begun in one round, so that the ones that are on have their turn between them.
const NEW_IN_A_ROUND: usize = 16;

pub(super) struct Shaker {
    poll: Poll,
    desk: Arc<Desk<Fresh>>,
    lane: Arc<Lane>,
    hot: Arc<Hot>,
    held: HashMap<u64, (Fresh, For)>,
    /// The ones that nobody has begun.
    line: VecDeque<Fresh>,
    next: u64,
    wall: Wall,
}

impl Shaker {
    pub fn new(poll: Poll, desk: Arc<Desk<Fresh>>, lane: Arc<Lane>, hot: Arc<Hot>) -> Shaker {
        Shaker { poll, desk, lane, hot, held: HashMap::new(), line: VecDeque::new(), next: 0, wall: Wall::new() }
    }

    pub fn run(&mut self, stop: &AtomicBool) {
        let _ = rustix::process::setpriority_process(Some(rustix::thread::gettid()), NICE);
        let (mut ready, mut swept) = (Vec::new(), Instant::now());
        while !stop.load(Ordering::SeqCst) {
            let rang = self.poll.wait(if self.line.is_empty() { SWEEP } else { Duration::ZERO }, &mut ready).unwrap_or_else(|_| {
                std::thread::sleep(Duration::from_millis(10));
                false
            });
            for key in &ready {
                if let Some((fresh, waits)) = self.held.remove(key) {
                    self.step(*key, fresh, Some(waits));
                }
            }
            if rang {
                self.line.extend(self.desk.take());
            }
            let now = Instant::now();
            for _ in 0..NEW_IN_A_ROUND {
                let Some(fresh) = self.line.pop_front() else { break };
                if fresh.until <= now {
                    // Its client has waited too long already: to compute for it would cost the next one his time, too.
                    self.desk.gone();
                    continue;
                }
                self.next += 1;
                self.step(self.next, fresh, None);
            }
            if swept.elapsed() >= SWEEP {
                swept = Instant::now();
                let before = self.held.len();
                self.held.retain(|_, (fresh, _)| fresh.until > swept);
                (self.held.len()..before).for_each(|_| self.desk.gone());
            }
        }
    }

    /// [`Shaker::go_on`]. A panic over the bytes of one client closes his connection, and the others of this thread stay.
    fn step(&mut self, key: u64, fresh: Fresh, waits: Option<For>) {
        let wall = self.wall.clone();
        if let Err(fault) = wall.hold(|| self.go_on(key, fresh, waits)) {
            crate::fault::say(&"one handshake", &fault);
            self.desk.gone();
        }
    }

    /// Goes on with a handshake; `waits` is what the set waits for on its behalf, `None` for one that is not in it.
    fn go_on(&mut self, key: u64, fresh: Fresh, waits: Option<For>) {
        let Fresh { shake, until, rest } = fresh;
        let Some((config, certificates)) = self.lane.tls() else { return self.desk.gone() };
        let (shake, wanted): (Shake, For) = match shake.step(config, certificates) {
            Ok(Step::Reading(shake)) => (shake, For::Reading),
            Ok(Step::Writing(shake)) => (shake, For::Writing),
            Ok(Step::Done(stream)) => {
                if waits.is_some() {
                    self.poll.remove(stream.socket());
                }
                self.hot.park(rest.line(crate::server::Wire::Tls(stream)));
                // After it: a panic before is counted by [`Shaker::step`].
                self.desk.gone();
                return;
            }
            // The connection is closed; the alert that says why was sent.
            Err(_) => return self.desk.gone(),
        };
        let set = match waits {
            Some(waits) if waits == wanted => Ok(()),
            Some(_) => self.poll.change(shake.socket(), key, wanted),
            None => self.poll.add(shake.socket(), key, wanted),
        };
        if set.is_ok() {
            self.held.insert(key, (Fresh { shake, until, rest }, wanted));
        } else {
            self.desk.gone();
        }
    }
}

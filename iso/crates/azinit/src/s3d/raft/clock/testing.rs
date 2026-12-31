//! Clocks and time servers for the tests. No test here reads the clock of the machine to compare it with a date: the time moves when the
//! test says so, and each server can be ahead of it or behind.

use std::sync::atomic::{AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use azlin_proto::raft::RaftRequest;
use azlin_proto::units::Millis;
use azlin_regbase::VoterId;
use azlin_timeguard::rules::TimeRules;
use azlin_timeguard::sources::{SourceId, SourceKind};
use azlin_timeguard::{OperatorId, SourceReading, SteadyTime, VoterSays, WallTime};
use futures::future::BoxFuture;

use super::servers::OwnMachine;
use super::{Asked, Clocks, Moment, NoServers, Reply, Round, Rounds, TimeKeeper, TimeSays};
use crate::s3d::raft::RaftNode;

/// 2026-12-30, about noon.
pub(crate) const NOON: i64 = 1_798_632_000;
/// A day in seconds.
pub(crate) const DAY: i64 = 86_400;
/// As far as the clock of one test run stands ahead.
pub(crate) const FAR_AHEAD: i64 = 400 * DAY;

/// The real time of a test, in milliseconds, and how many servers of it say what.
pub(crate) struct World {
    now: AtomicU64,
    servers: Mutex<Vec<Speaks>>,
    rounds: AtomicUsize,
}

/// What a time server of the test does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Speaks {
    /// It says the real time.
    Truth,
    /// It says a time so many seconds ahead of it.
    Ahead(i64),
    /// It does not answer.
    Silent,
}

impl World {
    /// Three time servers that say the truth. It is noon.
    pub(crate) fn at_noon() -> Arc<World> {
        Arc::new(World {
            now: AtomicU64::new(u64::try_from(NOON).unwrap() * 1000),
            servers: Mutex::new(vec![Speaks::Truth; 3]),
            rounds: AtomicUsize::new(0),
        })
    }

    /// So much time goes by, for every clock.
    pub(crate) fn pass(&self, span: Duration) {
        let span = u64::try_from(span.as_millis()).unwrap();
        self.now.fetch_add(span, Ordering::SeqCst);
    }

    /// The real time in seconds.
    pub(crate) fn secs(&self) -> i64 {
        i64::try_from(self.now.load(Ordering::SeqCst) / 1000).unwrap()
    }

    /// From now on the time servers do this.
    pub(crate) fn servers(&self, speak: &[Speaks]) {
        *self.servers.lock().unwrap() = speak.to_vec();
    }

    /// How many rounds of questions there were.
    pub(crate) fn rounds(&self) -> usize {
        self.rounds.load(Ordering::SeqCst)
    }

    /// A clock that shows the time of this world and `ahead` seconds.
    pub(crate) fn clock(self: &Arc<Self>, ahead: i64) -> Arc<Clock> {
        Arc::new(Clock {
            world: self.clone(),
            ahead: AtomicI64::new(ahead),
        })
    }
}

/// What server `me` with this clock knows about the time. It asks nobody yet.
pub(crate) fn keeper(me: u64, clock: &Arc<Clock>) -> Arc<TimeKeeper> {
    TimeKeeper::new(me, clock.clone(), TimeRules::PLAN)
}

/// The last word of server `from` about its clock that `time` has.
pub(crate) fn word_of(time: &TimeKeeper, from: u64) -> Option<VoterSays> {
    let known = time.known();
    known.peers.get(&VoterId::new(from)).map(|heard| heard.says)
}

/// The two clocks of one server.
pub(crate) struct Clock {
    world: Arc<World>,
    ahead: AtomicI64,
}

impl Clock {
    /// Somebody sets the clock: it is `ahead` seconds ahead from now on.
    pub(crate) fn set_ahead(&self, ahead: i64) {
        self.ahead.store(ahead, Ordering::SeqCst);
    }

    /// What it shows, in seconds.
    pub(crate) fn secs(&self) -> i64 {
        self.world.secs() + self.ahead.load(Ordering::SeqCst)
    }
}

impl Clocks for Clock {
    fn moment(&self) -> Moment {
        let real = self.world.now.load(Ordering::SeqCst);
        let ahead = self.ahead.load(Ordering::SeqCst) * 1000;
        Moment {
            wall: WallTime::from_millis(Millis::new(real.checked_add_signed(ahead).unwrap())),
            // the machine was switched on an hour before noon
            steady: SteadyTime::after_start(Millis::new(
                real - u64::try_from(NOON - 3600).unwrap() * 1000,
            )),
        }
    }
}

impl Rounds for World {
    fn round<'a>(&'a self, clocks: &'a dyn Clocks) -> BoxFuture<'a, Round> {
        self.rounds.fetch_add(1, Ordering::SeqCst);
        let speak = self.servers.lock().unwrap().clone();
        if speak.is_empty() {
            return Box::pin(std::future::ready(Round::Nobody(NoServers::List(
                "a key is none".into(),
            ))));
        }
        let read_at = clocks.moment().steady;
        let (mut answers, mut servers) = (Vec::new(), Vec::new());
        for (number, speaks) in (0u16..).zip(speak) {
            let ahead = match speaks {
                Speaks::Truth => Some(0),
                Speaks::Ahead(secs) => Some(secs * 1000),
                Speaks::Silent => None,
            };
            let real = self.now.load(Ordering::SeqCst);
            answers.extend(ahead.map(|ahead| SourceReading {
                source: SourceId::new(number),
                kind: SourceKind::Roughtime,
                operator: OperatorId::new(number),
                time: WallTime::from_millis(Millis::new(real.checked_add_signed(ahead).unwrap())),
                radius: Millis::new(1_000),
                read_at,
            }));
            servers.push(Asked {
                source: SourceId::new(number),
                address: format!("time{number}.example.com:5319"),
                operator: format!("operator {number}"),
                reply: match speaks {
                    Speaks::Truth | Speaks::Ahead(_) => Reply::Came,
                    Speaks::Silent => Reply::None("no answer came".into()),
                },
            });
        }
        Box::pin(std::future::ready(Round::Asked { answers, servers }))
    }
}

/// The tick that ends the kept versions of bucket "b", as a leader sends it whose clock shows `now`: what was deleted 30 days ago goes.
pub(crate) fn tick(now: i64) -> RaftRequest {
    RaftRequest::Retention {
        at: now,
        uploads_before: now - 7 * DAY,
        cold_before: now - 30 * DAY,
        purge: vec![("b".into(), now - 30 * DAY)],
    }
}

/// Waits for the first round of a server whose clock is right.
pub(crate) async fn wait_until_certain(time: &TimeKeeper) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while !matches!(time.now(), TimeSays::Certain(_)) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "no round brought a time: {:?}",
            time.status()
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// For a test that is about something else: `node` asks the clock of the machine, and so its time is certain.
pub(crate) async fn certain(node: &RaftNode) {
    node.time().begin(Arc::new(OwnMachine));
    wait_until_certain(node.time()).await;
}

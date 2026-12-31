//! Whether this server knows what time it is. It is asked before something is deleted because time went by.
//!
//! A purge deletes what is older than a date. When the clock of the leader stands 400 days ahead, everything is older. The rules against
//! that are in azlin-timeguard, which reads no clock and sends no packet. This module does both for it:
//!
//! 1. **The signed time servers.** Every server asks them when it starts, then every half hour, and once more before each mass deletion
//!    ([`ask`]). Between two rounds the steady clock carries their time on, so a clock that somebody sets wrong is noticed at once.
//! 2. **The clocks of the voters.** A follower says with each answer to the leader what its clock shows, or that it is wrong
//!    ([`ClockWord`]). The leader keeps the last word of each.
//! 3. **The time of each entry.** The leader makes it from its own clock, the steady clock and those of the voters ([`stamps`]). A wait
//!    ends by this time and by no other clock.
//! 4. **The gate.** The leader logs an entry that deletes many things only when all of them fit ([`TimeKeeper::permit`]). It is asked where
//!    every entry goes through, so no code that wants to delete can forget it ([`gate`]).
//!
//! While the time is not certain, these deletions wait and everything else goes on: uploads, downloads, and also a file that its owner
//! deletes, because that one can be restored for thirty days.
//!
//! What a server deletes by itself, such as pieces on its own disks that no file names any more, asks its own clock only
//! ([`TimeKeeper::now`]).
//!
//! Example: the time service of a data center is wrong, and the clocks of all three servers jump a day ahead together. They agree with
//! each other, but the signed time servers do not agree with them. The purge waits, the status of each server says why, and no file is
//! gone a day early.

pub mod ask;
pub mod gate;
pub mod servers;
pub mod stamps;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, Weak};
use std::time::Duration;

use azlin_proto::time_doc::{
    ClockDoubt, ClockSaid, ClockState, Deletions, OtherClock, ServerAnswer, TimeCheck, TimeServer,
};
use azlin_proto::units::{Millis, Secs};
use azlin_regbase::{LeaderTime, VoterId};
use azlin_timeguard::clock::Elapsed;
use azlin_timeguard::mass::{MassAsk, PermitSays};
use azlin_timeguard::rules::TimeRules;
use azlin_timeguard::sources::{NoTime, SignedNow, SourceId, SourcesSay, UntrustedWhy};
use azlin_timeguard::voters::{Noted, VotersFault};
use azlin_timeguard::{
    assess_sources, mass_deletion_gate, ClockHealth, LastCheck, MassKind, MassPermit, MassWait,
    Offset, SourceCheck, SourceReading, SteadyTime, VoterClocks, VoterSays, WallTime,
};
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};

use self::stamps::Office;

/// The time between two rounds of questions while the time is certain.
const EVERY: Duration = Duration::from_secs(1_800);

/// The first pause after a round that brought no time. Each further one is twice as long, up to [`AGAIN_MAX`].
const AGAIN_FIRST: Duration = Duration::from_secs(30);

/// The longest pause while the time is not certain.
const AGAIN_MAX: Duration = Duration::from_secs(600);

/// A round that ended so short a time ago is good for the next deletion as well: two purges in a row ask once.
const JUST_NOW: Millis = Millis::new(30_000);

/// So far the time in an entry may be ahead of the clock of a server that takes it into its log. A device goes by the same ten minutes.
const AHEAD_MOST: Millis = Millis::new(600_000);

/// Whether a time lies in the future.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ahead {
    /// It has come, or it comes within ten minutes.
    No,
    /// It lies so far in the future.
    By(Millis),
}

/// The two clocks of a server, read in the same moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moment {
    /// The time of day.
    pub wall: WallTime,
    /// How long the machine has been running. It never jumps.
    pub steady: SteadyTime,
}

/// Where the two clocks are read.
pub trait Clocks: Send + Sync {
    /// What they show now.
    fn moment(&self) -> Moment;
}

/// The clocks of this server, as every other part of the program reads them.
#[derive(Clone, Copy, Debug)]
pub struct ServerClocks;

impl Clocks for ServerClocks {
    fn moment(&self) -> Moment {
        let passed = u64::try_from(crate::util::clock_offset()).unwrap_or(0);
        Moment {
            wall: WallTime::from_millis(program_millis()),
            // for a test that moves the clock of this program ahead, so much time has passed
            steady: steady().later(Millis::new(passed.saturating_mul(1000))),
        }
    }
}

/// Milliseconds since 1970 by the clock of this program: the one of the machine, and what a test has added to it
/// ([`crate::util::clock_offset`]).
fn program_millis() -> Millis {
    let machine = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(Millis::ZERO, Millis::from_duration);
    let added = crate::util::clock_offset().saturating_mul(1000);
    Millis::new(machine.get().saturating_add_signed(added))
}

/// The clock that goes on while the machine sleeps, and that nobody can set.
fn steady() -> SteadyTime {
    #[cfg(target_os = "linux")]
    let id = rustix::time::ClockId::Boottime;
    #[cfg(not(target_os = "linux"))]
    let id = rustix::time::ClockId::Monotonic;
    let at = rustix::time::clock_gettime(id);
    let secs = u64::try_from(at.tv_sec).unwrap_or(0);
    let nanos = u64::try_from(at.tv_nsec).unwrap_or(0);
    SteadyTime::after_start(Millis::new(
        secs.saturating_mul(1000).saturating_add(nanos / 1_000_000),
    ))
}

/// What a server says about its clock in its answer to the leader, twice a second.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClockWord {
    /// Milliseconds since 1970. They fit the signed time.
    Shows(Millis),
    /// Milliseconds since 1970, and the server has no signed time to compare them with. Files are still saved by such a clock, and no wait
    /// ends by it.
    NotCompared(Millis),
    /// The clock is wrong. It then counts for no time at all.
    Wrong,
}

impl From<ClockWord> for VoterSays {
    fn from(word: ClockWord) -> VoterSays {
        match word {
            ClockWord::Shows(millis) => VoterSays::Clock(WallTime::from_millis(millis)),
            ClockWord::NotCompared(millis) => VoterSays::NotCompared(WallTime::from_millis(millis)),
            ClockWord::Wrong => VoterSays::NoTrustedClock,
        }
    }
}

impl From<VoterSays> for ClockWord {
    fn from(says: VoterSays) -> ClockWord {
        match says {
            VoterSays::Clock(wall) => ClockWord::Shows(millis_of(wall)),
            VoterSays::NotCompared(wall) => ClockWord::NotCompared(millis_of(wall)),
            VoterSays::NoTrustedClock => ClockWord::Wrong,
        }
    }
}

/// Milliseconds since 1970.
fn millis_of(wall: WallTime) -> Millis {
    wall.seen_from(WallTime::from_millis(Millis::ZERO)).size()
}

/// Why nobody was asked for the time.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoServers {
    /// The list in the map of the cluster has this fault. The operator signs a better one.
    #[error("the time servers in the map of the cluster cannot be asked (`azctl map time-servers`): {0}")]
    List(String),
    /// This server had a map, and its copy does not count any more, for this reason. Another list does not help: the server needs the map
    /// again.
    #[error("this server asks no time server until it has the map of the cluster again, because its copy does not count: {0}")]
    MapLost(String),
}

/// What one round of questions brought.
#[derive(Clone, Debug)]
pub enum Round {
    /// These servers were asked.
    Asked {
        /// The signed answers. There can be too few of them, or none.
        answers: Vec<SourceReading>,
        /// Who was asked, for the status.
        servers: Vec<Asked>,
    },
    /// There was nobody to ask.
    Nobody(NoServers),
}

/// A time server that was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    /// Its number in the list.
    pub source: SourceId,
    /// Its address.
    pub address: String,
    /// Who runs it.
    pub operator: String,
    /// Whether an answer came.
    pub reply: Reply,
}

/// Whether a time server answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// Its answer is among those of the round.
    Came,
    /// None came in time. The text says what came instead, or why it could not be asked.
    None(String),
}

/// Makes rounds of questions.
pub trait Rounds: Send + Sync {
    /// Asks everybody once and waits for the answers.
    fn round<'a>(&'a self, clocks: &'a dyn Clocks) -> BoxFuture<'a, Round>;
}

/// Whether the clock of this server can be used now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TimeSays {
    /// It fits the signed time, and is so far from it.
    Certain(Offset),
    /// It does not, or that is not known. What goes by time waits.
    NotCertain(Doubt),
}

/// Why the time is not certain.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Doubt {
    /// There is nobody to ask.
    #[error("{0}")]
    NoServers(NoServers),
    /// There is no signed time to compare the clock with. It can be right.
    #[error("{0}")]
    NotCompared(UntrustedWhy),
    /// It is wrong, or the time servers contradict each other.
    #[error("{0}")]
    Wrong(UntrustedWhy),
}

impl Doubt {
    /// The word in the status.
    const fn word(&self) -> ClockDoubt {
        match self {
            Doubt::NoServers(NoServers::List(_) | NoServers::MapLost(_)) => ClockDoubt::NoServers,
            Doubt::NotCompared(why) | Doubt::Wrong(why) => match why {
                UntrustedWhy::NoTime(NoTime::NotAsked) | UntrustedWhy::NotTheSameClock => {
                    ClockDoubt::NotAsked
                }
                UntrustedWhy::NoTime(NoTime::TooFewOperators { .. }) => ClockDoubt::TooFewAnswers,
                UntrustedWhy::NoTime(NoTime::SourcesDisagree | NoTime::TooManyReadings) => {
                    ClockDoubt::AnswersDisagree
                }
                UntrustedWhy::CheckIsOld => ClockDoubt::AnswersTooOld,
                UntrustedWhy::TooFarOff(_) => ClockDoubt::TooFarOff,
            },
        }
    }
}

/// Why a mass deletion waits. It is tried again at the next tick of whoever wanted it.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Waits {
    /// There is nobody to ask for the time.
    #[error("{0}")]
    NoServers(NoServers),
    /// One of the clocks does not fit.
    #[error("{0}")]
    Clocks(MassWait),
    /// The group has no voters that could be asked.
    #[error("{0}")]
    Voters(VotersFault),
}

impl Waits {
    /// The word in the status. It stays the same between releases.
    const fn word(&self) -> &'static str {
        match self {
            Waits::NoServers(_) => "no-servers",
            Waits::Clocks(wait) => wait.word(),
            Waits::Voters(_) => "no-voters",
        }
    }
}

/// Whether there is somebody to ask, by the last look at the map.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Whom {
    /// Nobody has looked yet.
    NotLooked,
    /// There is a list.
    Listed,
    /// There is none.
    Nobody(NoServers),
}

/// What the last mass deletion was told.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Told {
    /// None was due yet.
    NoneDue,
    /// It was allowed.
    Allowed,
    /// It waits.
    Waits(Waits),
}

/// The last word of a voter, and when it came.
#[derive(Clone, Copy, Debug)]
struct Heard {
    says: VoterSays,
    at: SteadyTime,
}

/// What is known about the time.
struct Known {
    whom: Whom,
    /// The last round, whatever it brought. A mass deletion goes by this one.
    last_round: SourceCheck,
    /// The round that counts: a later one that heard too few servers does not take its place.
    check: SourceCheck,
    /// The first signed time after the start. If the time of day later moves further than the steady clock did, something is wrong.
    first: LastCheck,
    said: Vec<TimeServer>,
    peers: BTreeMap<VoterId, Heard>,
    /// Whether this server makes the times of the entries.
    office: Office,
    /// The latest time on which the group agreed while this server led it.
    agreed: LeaderTime,
    clock_of: ClockOf,
    /// The permits that were given. Each is good for some minutes.
    permits: Vec<Arc<MassPermit>>,
    /// Whether the clock was certain at the last look, and since when that is so.
    clock: (Certainty, SteadyTime),
    told: (Told, SteadyTime),
}

/// [`TimeSays`] without its numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Certainty {
    Certain,
    NotCompared,
    Wrong,
}

impl Certainty {
    const fn of(says: &TimeSays) -> Certainty {
        match says {
            TimeSays::Certain(_) => Certainty::Certain,
            TimeSays::NotCertain(Doubt::NoServers(_) | Doubt::NotCompared(_)) => {
                Certainty::NotCompared
            }
            TimeSays::NotCertain(Doubt::Wrong(_)) => Certainty::Wrong,
        }
    }
}

/// Who moves the time of day in this program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClockOf {
    /// The machine.
    Machine,
    /// A test has moved it ([`TimeKeeper::moved_by_a_test`]). Only a build for developers lets it.
    Test,
}

/// Keeps what this server knows about the time.
pub struct TimeKeeper {
    me: VoterId,
    clocks: Arc<dyn Clocks>,
    rules: TimeRules,
    known: Mutex<Known>,
    /// Who makes the rounds. Until somebody is named here the time is not certain.
    rounds: RwLock<Option<Arc<dyn Rounds>>>,
    /// Whoever asks the time servers holds it: there is one round at a time.
    asking: tokio::sync::Mutex<()>,
}

impl TimeKeeper {
    /// For the server `me`. It trusts no clock until [`TimeKeeper::begin`] was called and a round has brought a time.
    #[must_use]
    pub fn new(me: u64, clocks: Arc<dyn Clocks>, rules: TimeRules) -> Arc<TimeKeeper> {
        let now = clocks.moment().steady;
        Arc::new(TimeKeeper {
            me: VoterId::new(me),
            clocks,
            rules,
            known: Mutex::new(Known {
                whom: Whom::NotLooked,
                last_round: SourceCheck::not_asked(),
                check: SourceCheck::not_asked(),
                first: LastCheck::Never,
                said: Vec::new(),
                peers: BTreeMap::new(),
                office: Office::NotTaken,
                agreed: LeaderTime::from_secs(0),
                clock_of: ClockOf::Machine,
                permits: Vec::new(),
                clock: (Certainty::NotCompared, now),
                told: (Told::NoneDue, now),
            }),
            rounds: RwLock::new(None),
            asking: tokio::sync::Mutex::new(()),
        })
    }

    /// For the server `me` with its own clocks and the limits of the plan.
    #[must_use]
    pub fn of_this_server(me: u64) -> Arc<TimeKeeper> {
        TimeKeeper::new(me, Arc::new(ServerClocks), TimeRules::PLAN)
    }

    /// From now on `rounds` is asked: at once, every half hour, and before each mass deletion. It is called once, when the server starts.
    pub fn begin(self: &Arc<Self>, rounds: Arc<dyn Rounds>) {
        *self.rounds.write().unwrap_or_else(PoisonError::into_inner) = Some(rounds);
        tokio::spawn(keep_asking(Arc::downgrade(self)));
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the clock of this server can be used now. What a server deletes by itself, by its own clock, asks this before.
    #[must_use]
    pub fn now(&self) -> TimeSays {
        self.look(self.clocks.moment())
    }

    /// The clock that never jumps, by which a permit ends.
    #[must_use]
    pub fn steady(&self) -> SteadyTime {
        self.clocks.moment().steady
    }

    fn health(&self, known: &Known, moment: Moment) -> ClockHealth {
        let rules = self.rules.sources();
        known.check.health(moment.wall, moment.steady, rules)
    }

    fn says(&self, known: &Known, moment: Moment) -> TimeSays {
        match (self.health(known, moment), &known.whom) {
            (ClockHealth::Trusted(offset), _) => TimeSays::Certain(offset),
            // the list in the map is the reason that nobody answered
            (ClockHealth::NotCompared(_), Whom::Nobody(why)) => {
                TimeSays::NotCertain(Doubt::NoServers(why.clone()))
            }
            (ClockHealth::NotCompared(why), Whom::Listed | Whom::NotLooked) => {
                TimeSays::NotCertain(Doubt::NotCompared(why))
            }
            (ClockHealth::Untrusted(why), _) => TimeSays::NotCertain(Doubt::Wrong(why)),
        }
    }

    /// What this server tells the leader about its clock.
    #[must_use]
    pub fn word(&self) -> ClockWord {
        let moment = self.clocks.moment();
        self.look(moment);
        let health = self.health(&self.known(), moment);
        ClockWord::from(VoterSays::of(moment.wall, health))
    }

    /// Whether `time`, which stands in an entry of the leader, has not come yet by the clock of this server. A server that does not know
    /// what time it is says no.
    #[must_use]
    pub fn is_ahead(&self, time: LeaderTime) -> Ahead {
        let moment = self.clocks.moment();
        match self.look(moment) {
            TimeSays::Certain(_) => {}
            TimeSays::NotCertain(_) => return Ahead::No,
        }
        match WallTime::from_leader(time).seen_from(moment.wall) {
            Offset::Ahead(by) if by > AHEAD_MOST => Ahead::By(by),
            Offset::Ahead(_) | Offset::Behind(_) => Ahead::No,
        }
    }

    /// The word of server `from` has just arrived.
    pub fn heard(&self, from: u64, word: ClockWord) {
        let at = self.clocks.moment().steady;
        let says = VoterSays::from(word);
        self.known()
            .peers
            .insert(VoterId::new(from), Heard { says, at });
    }

    /// Asks before many things of one kind are deleted. `voters` are the servers that vote; while they change these are two sets, and both
    /// have to agree. `up_to` is the latest date that the deletion goes by.
    ///
    /// A permit is good for ten minutes, as long as the clock of this server stays right. So a purge in many pages asks the time servers
    /// once and not for each page.
    ///
    /// # Errors
    ///
    /// [`Waits`]: the deletion has to wait.
    pub async fn permit(
        &self,
        kind: MassKind,
        voters: &[BTreeSet<u64>],
        up_to: LeaderTime,
    ) -> Result<Arc<MassPermit>, Waits> {
        if let Some(permit) = self.still_good(kind, up_to) {
            return Ok(permit);
        }
        let _one_at_a_time = self.asking.lock().await;
        // somebody else may have asked while this one waited
        if let Some(permit) = self.still_good(kind, up_to) {
            return Ok(permit);
        }
        if !self.asked_just_now() {
            self.ask().await;
        }
        let moment = self.clocks.moment();
        let mut known = self.known();
        let answer = self.judge(&mut known, kind, voters, up_to, moment);
        let told = match &answer {
            Ok(permit) => {
                known.permits.retain(|other| other.kind() != kind);
                known.permits.push(permit.clone());
                Told::Allowed
            }
            Err(why) => Told::Waits(why.clone()),
        };
        known.told_now(told, moment.steady);
        answer
    }

    /// The permit for `kind`, when there is one, it is not too old, and the clock is still right.
    fn still_good(&self, kind: MassKind, up_to: LeaderTime) -> Option<Arc<MassPermit>> {
        let moment = self.clocks.moment();
        let known = self.known();
        let permit = known
            .permits
            .iter()
            .find(|permit| permit.kind() == kind && permit.at(moment.steady) == PermitSays::Good)?;
        match self.says(&known, moment) {
            TimeSays::Certain(_) => {}
            TimeSays::NotCertain(_) => return None,
        }
        // a date later than now is judged again
        match WallTime::from_leader(up_to).seen_from(moment.wall) {
            Offset::Behind(_) => Some(permit.clone()),
            Offset::Ahead(by) if by <= self.rules.sources().offset() => Some(permit.clone()),
            Offset::Ahead(_) => None,
        }
    }

    /// Whether a round has just ended with a time, and an earlier one is there to compare it with.
    fn asked_just_now(&self) -> bool {
        let now = self.clocks.moment().steady;
        let known = self.known();
        let ended = known.last_round.at();
        match known.first {
            LastCheck::At { at, .. } if at < ended => {}
            LastCheck::At { .. } | LastCheck::Never => return false,
        }
        match (known.last_round.says(), now.since(ended)) {
            (SourcesSay::Time(_), Elapsed::Passed(age)) => age <= JUST_NOW,
            (SourcesSay::Time(_), Elapsed::NotTheSameClock) | (SourcesSay::Unknown(_), _) => false,
        }
    }

    /// Holds every clock against the signed time of the last round.
    fn judge(
        &self,
        known: &mut Known,
        kind: MassKind,
        voters: &[BTreeSet<u64>],
        up_to: LeaderTime,
        moment: Moment,
    ) -> Result<Arc<MassPermit>, Waits> {
        if let Whom::Nobody(why) = &known.whom {
            return Err(Waits::NoServers(why.clone()));
        }
        let mut permit = Err(Waits::Voters(VotersFault::Nobody));
        for clocks in self
            .clocks_of(known, voters, moment)
            .map_err(Waits::Voters)?
        {
            let answer = mass_deletion_gate(
                &MassAsk {
                    kind,
                    group_time: up_to,
                    wall: moment.wall,
                    now: moment.steady,
                    check: &known.last_round,
                    voters: &clocks,
                    last: known.first,
                },
                &self.rules,
            );
            known.first = answer.keep;
            permit = Ok(Arc::new(answer.says.map_err(Waits::Clocks)?));
        }
        permit
    }

    /// What each set of voters shows, with the clock of this server among them.
    fn clocks_of(
        &self,
        known: &Known,
        voters: &[BTreeSet<u64>],
        moment: Moment,
    ) -> Result<Vec<VoterClocks>, VotersFault> {
        let mine = VoterSays::of(moment.wall, self.health(known, moment));
        let one_set = |set: &BTreeSet<u64>| {
            let ids: Vec<VoterId> = set.iter().copied().map(VoterId::new).collect();
            let mut clocks = VoterClocks::new(&ids)?;
            for (voter, heard) in &known.peers {
                let _: Noted = clocks.note(*voter, heard.says, heard.at);
            }
            // a leader that is no voter any more leads until its last entry counts: then only the others are asked
            let _: Noted = clocks.note(self.me, mine, moment.steady);
            Ok(clocks)
        };
        voters.iter().map(one_set).collect()
    }

    /// Makes a round of questions and keeps what it brought. Whoever calls it holds [`TimeKeeper::asking`].
    async fn ask(&self) {
        let rounds = {
            let rounds = self.rounds.read().unwrap_or_else(PoisonError::into_inner);
            rounds.clone()
        };
        let Some(rounds) = rounds else {
            return;
        };
        let round = rounds.round(&*self.clocks).await;
        let moment = self.clocks.moment();
        let mut known = self.known();
        match round {
            Round::Nobody(why) => {
                known.whom = Whom::Nobody(why);
                known.last_round = SourceCheck::not_asked();
                known.said = Vec::new();
            }
            Round::Asked { answers, servers } => {
                known.whom = Whom::Listed;
                let check = assess_sources(&answers, moment.steady, self.rules.sources());
                known.said = servers
                    .into_iter()
                    .map(|server| said(server, &answers, check.outliers(), moment))
                    .collect();
                known.last_round = check.clone();
                let before = std::mem::replace(&mut known.check, SourceCheck::not_asked());
                known.check = before.followed_by(check);
            }
        }
        drop(known);
        self.look(moment);
    }

    /// Keeps the first signed time after the start. A mass deletion makes a round of its own and compares it with this one.
    fn keep_first(&self) {
        let mut known = self.known();
        let at = known.last_round.at();
        let time = known.last_round.time_at(at, self.rules.sources());
        if let (LastCheck::Never, SignedNow::Time(time)) = (known.first, time) {
            known.first = LastCheck::At { time, at };
        }
    }

    /// Whether the clock can be used at `moment`. A change is noticed here and written down.
    fn look(&self, moment: Moment) -> TimeSays {
        let mut known = self.known();
        let says = self.says(&known, moment);
        let certainty = Certainty::of(&says);
        let changed = known.clock.0 != certainty;
        if changed {
            known.clock = (certainty, moment.steady);
        }
        drop(known);
        if changed {
            match &says {
                TimeSays::Certain(_) => {
                    log::info!(target: "azlin::time", "the clock of this server fits the signed time");
                }
                TimeSays::NotCertain(why @ Doubt::Wrong(_)) => {
                    log::error!(target: "azlin::time", "the clock of server {} is wrong, and it is used for no decision: {why}", self.me);
                }
                TimeSays::NotCertain(why @ (Doubt::NoServers(_) | Doubt::NotCompared(_))) => {
                    log::warn!(target: "azlin::time", "server {} cannot compare its clock with the signed time, so what goes by time waits: {why}", self.me);
                }
            }
        }
        says
    }

    /// A test has moved the clock of this program (`clock_offset` of the fault door), so that days go by in a moment. What this server knew
    /// about the time before does not count, and it asks anew.
    ///
    /// Only a build for developers has that door. There the machine itself is the time server ([`servers::OwnMachine`]), and its clock moves
    /// along.
    pub async fn moved_by_a_test(&self) {
        let _one_at_a_time = self.asking.lock().await;
        {
            let mut known = self.known();
            known.clock_of = ClockOf::Test;
            known.last_round = SourceCheck::not_asked();
            known.check = SourceCheck::not_asked();
            known.first = LastCheck::Never;
            known.permits.clear();
            known.peers.clear();
            known.office = Office::NotTaken;
            known.agreed = LeaderTime::from_secs(0);
        }
        self.ask().await;
        self.keep_first();
    }

    /// The part of the status document about the time.
    #[must_use]
    pub fn status(&self) -> TimeCheck {
        let moment = self.clocks.moment();
        let says = self.look(moment);
        let known = self.known();
        let passed = |since: SteadyTime| match moment.steady.since(since) {
            Elapsed::Passed(span) => span.whole_secs(),
            Elapsed::NotTheSameClock => Secs::ZERO,
        };
        TimeCheck {
            clock: match says {
                TimeSays::Certain(offset) => ClockState::Certain {
                    ahead_ms: signed(offset),
                },
                TimeSays::NotCertain(why) => ClockState::NotCertain {
                    why: why.word(),
                    text: why.to_string(),
                },
            },
            clock_for: passed(known.clock.1),
            deletions: match &known.told.0 {
                Told::NoneDue => Deletions::NoneDue,
                Told::Allowed => Deletions::Allowed,
                Told::Waits(why) => Deletions::Waiting {
                    why: why.word().to_owned(),
                    text: why.to_string(),
                },
            },
            deletions_for: passed(known.told.1),
            asked: known.said.clone(),
            entries: known.office.status(),
            others: known.others(self.me, moment),
        }
    }
}

impl Known {
    /// What the other voters last said about their clocks, held against the one of this server.
    fn others(&self, me: VoterId, moment: Moment) -> Vec<OtherClock> {
        let one = |(voter, heard): (&VoterId, &Heard)| {
            let since = match moment.steady.since(heard.at) {
                Elapsed::Passed(span) => span,
                Elapsed::NotTheSameClock => Millis::ZERO,
            };
            let ahead = |wall: WallTime| signed(wall.later(since).seen_from(moment.wall));
            OtherClock {
                server: voter.get(),
                said: match heard.says {
                    VoterSays::Clock(wall) => ClockSaid::Fits {
                        ahead_of_mine_ms: ahead(wall),
                    },
                    VoterSays::NotCompared(wall) => ClockSaid::NotCompared {
                        ahead_of_mine_ms: ahead(wall),
                    },
                    VoterSays::NoTrustedClock => ClockSaid::Wrong,
                },
                ago: since.whole_secs(),
            }
        };
        let others = self.peers.iter().filter(|(voter, _)| **voter != me);
        others.map(one).collect()
    }

    /// Keeps what a deletion was told, and since when it is told the same.
    fn told_now(&mut self, told: Told, at: SteadyTime) {
        let same = matches!(
            (&self.told.0, &told),
            (Told::Allowed, Told::Allowed) | (Told::Waits(_), Told::Waits(_))
        );
        let since = if same { self.told.1 } else { at };
        if let (Told::Waits(why), false) = (&told, same) {
            log::warn!(target: "azlin::time", "what goes by time is not deleted now: {why}");
        }
        self.told = (told, since);
    }
}

/// What a server that was asked said, held against the clock of this server and the other answers.
fn said(
    server: Asked,
    answers: &[SourceReading],
    outliers: &[SourceId],
    moment: Moment,
) -> TimeServer {
    let answer = answers
        .iter()
        .rfind(|answer| answer.source == server.source)
        .map(|answer| {
            let since = match moment.steady.since(answer.read_at) {
                Elapsed::Passed(span) => span,
                Elapsed::NotTheSameClock => Millis::ZERO,
            };
            signed(moment.wall.seen_from(answer.time.later(since)))
        });
    let said = match (server.reply, answer) {
        (Reply::Came, Some(clock_ahead_ms)) if outliers.contains(&server.source) => {
            ServerAnswer::OtherTime { clock_ahead_ms }
        }
        (Reply::Came, Some(clock_ahead_ms)) => ServerAnswer::Time { clock_ahead_ms },
        (Reply::Came, None) => ServerAnswer::Silent {
            text: "its answer was lost".to_owned(),
        },
        (Reply::None(text), _) => ServerAnswer::Silent { text },
    };
    TimeServer {
        address: server.address,
        operator: server.operator,
        said,
    }
}

/// An offset as a number: a minus is behind.
fn signed(offset: Offset) -> i64 {
    let size = i64::try_from(offset.size().get()).unwrap_or(i64::MAX);
    match offset {
        Offset::Ahead(_) => size,
        Offset::Behind(_) => -size,
    }
}

/// Makes a round when the server starts and then every half hour. While the time is not certain the pauses are short. Ends with the server.
async fn keep_asking(keeper: Weak<TimeKeeper>) {
    let mut again = AGAIN_FIRST;
    loop {
        let Some(keeper) = keeper.upgrade() else {
            return;
        };
        {
            let _one_at_a_time = keeper.asking.lock().await;
            keeper.ask().await;
            keeper.keep_first();
        }
        let pause = match keeper.now() {
            TimeSays::Certain(_) => {
                again = AGAIN_FIRST;
                EVERY
            }
            TimeSays::NotCertain(_) => {
                let pause = again;
                again = again.saturating_mul(2).min(AGAIN_MAX);
                pause
            }
        };
        drop(keeper);
        tokio::time::sleep(pause).await;
    }
}

#[cfg(test)]
#[path = "node_test.rs"]
mod node_test;
#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
#[path = "clock_test.rs"]
mod tests;

//! The connections that watch, and what each of them has not told yet.
//!
//! ```text
//!  ears   7 ──► Anna's laptop   told 100   soon: { S1 from 104 }   later: { S9 from 102 }
//!         8 ──► Bob's phone     told 104   soon: { }               later: { }
//! ```
//!
//! A mark is a scope, the first change in it that was not told, and which kinds of changes there are. A second change
//! in the same space changes the mark and adds none. So a connection has as many marks at most as it has
//! spaces, whether its device takes the news at once or has taken none for an hour, and nobody waits for it.
//!
//! The place that a connection tells is the one before its oldest mark. Anna's laptop has heard of entry 104 in
//! `S1` perhaps, and still its place is 101: when the line breaks now, it asks for everything after 101, and
//! hears of `S9`. It may hear a thing twice, and never misses one.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use azlin_proto::contract4::native::{SPACES_PER_WATCH, WATCH_STREAMS_PER_NODE};
use azlin_regbase::{AccountId, LogIndex, MetaGroupEpoch, MetaGroupId, SpaceId};
use azlin_wire::ids::{HeadNumber, ObjectName};
use azlin_wire::limits::WRITTEN_MOST;
use azlin_wire::verbs::{Level, Position, WantedSpace};
use tokio::sync::{watch, Notify};
use tokio::time::{interval, sleep, timeout, Instant, MissedTickBehavior};

use super::rows::{place, More, Page, Round, Since, Wanted};
use super::source::Source;
use super::{Part, Parts, Scope};
use crate::s3d::native::allowed::Who;
use crate::s3d::raft::OwnCopy;
use crate::s3d::NodeError;

/// How often the feed looks what is new.
const ROUND: Duration = Duration::from_millis(100);

/// How long this server may be cut off from the others before it lets go of the devices. They go to another one then.
const CUT_OFF: Duration = Duration::from_secs(30);

/// How long a device waits when it knows a later place than this server has reached.
const CATCHES_UP: Duration = Duration::from_secs(5);

/// How often this server says of one space or one account that somebody waits for a key there.
const AWAITED_EVERY: Duration = Duration::from_secs(60 * 60);

/// How many scopes a connection takes in hand at a time.
const IN_HAND_MOST: usize = 64;

/// How much room the feed has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Room {
    pub watches: usize,
    /// Watches of one device.
    pub watches_of_one: usize,
    /// Spaces in one watch.
    pub spaces_in_one: usize,
    /// Spaces in all watches of an account.
    pub spaces_of_account: usize,
    /// Spaces in all watches. One takes about 200 bytes.
    pub spaces: usize,
}

impl Room {
    pub const STANDARD: Room = Room {
        watches: WATCH_STREAMS_PER_NODE as usize,
        watches_of_one: 8,
        spaces_in_one: SPACES_PER_WATCH as usize,
        spaces_of_account: 250_000,
        spaces: 1_000_000,
    };
}

/// Why somebody does not watch here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoEar {
    /// This server has no room for it, is about to stop, or does not know what the others have written. Another one can.
    NotHere,
    /// The device asks for more than one may have.
    TooMany,
}

/// The feed has let go of the connection: this server is cut off from the others, or the group has begun a new life.
/// Whatever was not told is told by the server to which the device goes next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LetGo;

/// Where a watch begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Begins {
    /// The device was not here before.
    Now,
    /// It is told everything after its place.
    AtItsPlace,
    /// This server does not know what happened since the place of the device.
    Anew,
}

/// What a connection wakes up for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Woken {
    News,
    /// The server is about to stop.
    Closing,
}

/// What a connection has to tell of one scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Due {
    /// The first change that was not told.
    pub first: LogIndex,
    pub parts: Parts,
}

/// What a connection has taken in hand.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Taken {
    pub scopes: Vec<(Scope, Due)>,
    /// Packs that other devices have sent, for spaces that are on the screen.
    pub written: Vec<(SpaceId, ObjectName)>,
}

impl Taken {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.scopes.is_empty() && self.written.is_empty()
    }
}

/// Whether something is told at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum When {
    Soon,
    /// With the next [`Ear::ripen`].
    Later,
}

/// Which changes a device wants to hear of at a level.
const fn parts_of(level: Level) -> Parts {
    match level {
        Level::Off => Parts::NONE,
        Level::Notify => Parts::of(Part::Drops),
        Level::Sync | Level::Live => Parts::ALL,
    }
}

const fn when_of(level: Level) -> When {
    match level {
        Level::Live => When::Soon,
        Level::Off | Level::Notify | Level::Sync => When::Later,
    }
}

type EarId = u64;

/// One connection.
struct Hears {
    who: Who,
    bell: Arc<Notify>,
    spaces: HashMap<SpaceId, Level>,
    soon: BTreeMap<Scope, Due>,
    later: BTreeMap<Scope, Due>,
    written: Vec<(SpaceId, ObjectName)>,
    /// The first change that the connection has taken and not told yet.
    in_hand: Option<LogIndex>,
    /// The device was told everything up to here.
    told: LogIndex,
    /// How many spaces the device has not named yet. Its place stays where it was until it has named all of them:
    /// it was told of none of the others.
    to_name: u64,
}

impl Hears {
    fn mark(&mut self, scope: Scope, due: Due, when: When) {
        let parts = match scope {
            Scope::Account(_) => due.parts,
            Scope::Space(space) => match self.spaces.get(&space) {
                Some(level) => due.parts.and(parts_of(*level)),
                None => return,
            },
        };
        if parts.is_empty() {
            return;
        }
        let soon = self.soon.remove(&scope);
        let when = match soon {
            Some(_) => When::Soon,
            None => when,
        };
        // it is in one of the two at most
        let due = match soon.or_else(|| self.later.remove(&scope)) {
            Some(old) => Due {
                first: old.first.min(due.first),
                parts: old.parts.with(parts),
            },
            None => Due {
                first: due.first,
                parts,
            },
        };
        match when {
            When::Soon => {
                self.soon.insert(scope, due);
                self.bell.notify_one();
            }
            When::Later => {
                self.later.insert(scope, due);
            }
        }
    }

    /// The place up to which everything was told, when the server has read up to `up_to`.
    fn place(&self, up_to: LogIndex) -> LogIndex {
        if self.to_name > 0 {
            return self.told;
        }
        let marks = self.soon.values().chain(self.later.values());
        let first = marks.map(|due| due.first).chain(self.in_hand).min();
        let whole = match first {
            Some(first) => LogIndex::new(first.get().saturating_sub(1)).min(up_to),
            None => up_to,
        };
        whole.max(self.told)
    }
}

/// Whether the connections hear of a change with this round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tells {
    Now,
    Later,
}

/// That somebody waits for a key is said once in [`AWAITED_EVERY`] at most for each scope: the first time at once, and all that comes in between
/// together, when the hour is over.
///
/// Example: a program on Bob's phone calls each of his thirty keys of a space damaged, three times a day. Each device of that space would ask ninety
/// times who misses a key. So it asks for the first one, and one hour later once for all the others.
///
/// The place of a connection does not wait for it. A device that is away when the hour ends finds out who waits when it asks by itself, which it does
/// from time to time.
#[derive(Default)]
struct Seldom {
    /// The scopes of which it was said in the last hour, each with the first change since then.
    since: HashMap<Scope, Option<LogIndex>>,
    /// When the hour of each of them ends. All hours are equally long, so the first one here ends first.
    ends: VecDeque<(Instant, Scope)>,
}

impl Seldom {
    fn says(&mut self, scope: Scope, index: LogIndex, now: Instant) -> Tells {
        match self.since.get_mut(&scope) {
            Some(first) => {
                first.get_or_insert(index);
                Tells::Later
            }
            None => {
                self.begins(scope, now);
                Tells::Now
            }
        }
    }

    fn begins(&mut self, scope: Scope, now: Instant) {
        self.since.insert(scope, None);
        self.ends.push_back((now + AWAITED_EVERY, scope));
    }

    /// What is said now, because its hour is over. The next hour begins with it.
    fn over(&mut self, now: Instant) -> Vec<(Scope, Part, LogIndex)> {
        let mut marks = Vec::new();
        while let Some((_, scope)) = self.ends.pop_front_if(|(ends, _)| *ends <= now) {
            if let Some(Some(first)) = self.since.remove(&scope) {
                marks.push((scope, Part::Awaited, first));
                self.begins(scope, now);
            }
        }
        marks
    }
}

/// How far this server has read.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Has {
    /// It has just started.
    ReadNothing,
    Read {
        epoch: MetaGroupEpoch,
        up_to: LogIndex,
        since: Since,
    },
}

struct Now {
    has: Has,
    ears: HashMap<EarId, Hears>,
    by_scope: HashMap<Scope, Vec<EarId>>,
    watches_of: HashMap<Who, usize>,
    spaces_of: HashMap<AccountId, usize>,
    spaces: usize,
    next: EarId,
    seldom: Seldom,
}

impl Now {
    fn new() -> Now {
        Now {
            has: Has::ReadNothing,
            ears: HashMap::new(),
            by_scope: HashMap::new(),
            watches_of: HashMap::new(),
            spaces_of: HashMap::new(),
            spaces: 0,
            next: 0,
            seldom: Seldom::default(),
        }
    }

    /// Forgets all connections. Each of them notices it at its next step.
    fn let_go(&mut self) {
        for (_, hears) in self.ears.drain() {
            hears.bell.notify_one();
        }
        self.by_scope.clear();
        self.watches_of.clear();
        self.spaces_of.clear();
        self.spaces = 0;
        self.seldom = Seldom::default();
    }

    fn take_in(&mut self, round: Round) {
        if let Has::Read { epoch, up_to, .. } = &self.has {
            // the group was founded anew, for example from a copy. No place of its earlier life counts
            if *epoch != round.epoch || round.up_to < *up_to {
                log::warn!(target: "azlin::feed", "the metadata group has begun a new life; the devices that watch are let go");
                self.let_go();
            }
        }
        let now = Instant::now();
        let mut marks = self.seldom.over(now);
        for (scope, part, index) in round.marks {
            let tells = match part {
                Part::Head | Part::Rows | Part::Drops => Tells::Now,
                // it is said to somebody, or it was not said
                Part::Awaited if !self.by_scope.contains_key(&scope) => Tells::Later,
                Part::Awaited => self.seldom.says(scope, index, now),
            };
            match tells {
                Tells::Now => marks.push((scope, part, index)),
                Tells::Later => {}
            }
        }
        for (scope, part, index) in marks {
            let due = Due {
                first: index,
                parts: Parts::of(part),
            };
            for id in self.by_scope.get(&scope).into_iter().flatten() {
                let Some(hears) = self.ears.get_mut(id) else {
                    continue;
                };
                let when = match scope {
                    Scope::Account(_) => When::Soon,
                    Scope::Space(space) => hears
                        .spaces
                        .get(&space)
                        .map_or(When::Later, |l| when_of(*l)),
                };
                hears.mark(scope, due, when);
            }
        }
        for (space, name) in round.written {
            let listen = self.by_scope.get(&Scope::Space(space));
            for id in listen.into_iter().flatten() {
                let Some(hears) = self.ears.get_mut(id) else {
                    continue;
                };
                let live = hears.spaces.get(&space) == Some(&Level::Live);
                // it is only a hint, so a device that is slow gets no more of them
                if live && hears.written.len() < WRITTEN_MOST as usize {
                    hears.written.push((space, name.clone()));
                    hears.bell.notify_one();
                }
            }
        }
        self.has = Has::Read {
            epoch: round.epoch,
            up_to: round.up_to,
            since: Since::Round {
                up_to: round.up_to,
                reached: round.reached,
            },
        };
    }

    fn forget_listener(&mut self, scope: &Scope, id: EarId) {
        if let Some(listen) = self.by_scope.get_mut(scope) {
            if let Some(at) = listen.iter().position(|other| *other == id) {
                listen.swap_remove(at);
            }
            if listen.is_empty() {
                self.by_scope.remove(scope);
            }
        }
    }

    fn one_space_less(&mut self, account: &AccountId) {
        self.spaces = self.spaces.saturating_sub(1);
        less(&mut self.spaces_of, account);
    }

    fn leaves(&mut self, id: EarId) {
        let Some(hears) = self.ears.remove(&id) else {
            return;
        };
        let account = hears.who.account;
        self.forget_listener(&Scope::Account(account), id);
        for space in hears.spaces.keys() {
            self.forget_listener(&Scope::Space(*space), id);
            self.one_space_less(&account);
        }
        less(&mut self.watches_of, &hears.who);
    }
}

fn less<K: Eq + std::hash::Hash>(counts: &mut HashMap<K, usize>, key: &K) {
    if let Some(count) = counts.get_mut(key) {
        *count = count.saturating_sub(1);
        if *count == 0 {
            counts.remove(key);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Life {
    Open,
    Closed,
}

async fn closed(mut life: watch::Receiver<Life>) {
    // the feed is gone: that is an end as well
    let _ = life.wait_for(|life| *life == Life::Closed).await;
}

/// See the module.
pub struct Feed {
    source: Arc<dyn Source>,
    room: Room,
    now: Mutex<Now>,
    /// One round at a time, so that none sets the place back.
    one_round: tokio::sync::Mutex<()>,
    life: watch::Sender<Life>,
}

impl Feed {
    #[must_use]
    pub fn new(source: Arc<dyn Source>, room: Room) -> Arc<Feed> {
        Arc::new(Feed {
            source,
            room,
            now: Mutex::new(Now::new()),
            one_round: tokio::sync::Mutex::new(()),
            life: watch::Sender::new(Life::Open),
        })
    }

    /// The state is whole after every step, so it still holds when somebody panicked beside it.
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Looks what is new until the feed is closed.
    pub async fn run(self: Arc<Self>) {
        let mut tick = interval(ROUND);
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut knew = Instant::now();
        let mut fails = false;
        loop {
            tokio::select! {
                () = closed(self.life.subscribe()) => return,
                _ = tick.tick() => {}
            }
            match self.round().await {
                Ok(()) => {
                    fails = false;
                    match self.source.copy() {
                        // one that is behind and hears the others comes after them
                        OwnCopy::UpToDate | OwnCopy::Behind => knew = Instant::now(),
                        OwnCopy::NotKnown => {}
                    }
                }
                Err(why) => {
                    if !fails {
                        log::warn!(target: "azlin::feed", "what is new cannot be read: {why}");
                    }
                    fails = true;
                }
            }
            if knew.elapsed() > CUT_OFF {
                self.now().let_go();
            }
        }
    }

    /// Reads what is new, and marks it for whoever wants to hear of it.
    ///
    /// # Errors
    /// The database did not answer. The next round begins at the same place.
    pub async fn round(&self) -> Result<(), NodeError> {
        let _turn = self.one_round.lock().await;
        loop {
            let since = match &self.now().has {
                Has::ReadNothing => Since::Start,
                Has::Read { since, .. } => since.clone(),
            };
            let round = self.source.round(since).await?;
            let more = round.more;
            self.now().take_in(round);
            match more {
                More::Yes => {}
                More::No => return Ok(()),
            }
        }
    }

    /// Ends every watch, because the server stops.
    pub fn close(&self) {
        self.life.send_replace(Life::Closed);
    }

    /// Begins to listen for a device. `places` are the ones up to which it was told, and `first` is the number of
    /// spaces that it names first.
    ///
    /// # Errors
    /// It cannot watch here.
    pub async fn listen(
        self: &Arc<Self>,
        who: Who,
        places: &[Position],
        first: u64,
    ) -> Result<(Ear, Begins), NoEar> {
        match self.source.copy() {
            OwnCopy::UpToDate => {}
            // what it does not know yet it cannot tell, and the device would take silence for "no changes"
            OwnCopy::Behind | OwnCopy::NotKnown => return Err(NoEar::NotHere),
        }
        let (ear, epoch) = self.sit_down(who, first)?;
        let its = match places {
            [] => return Ok((ear, Begins::Now)),
            [its] if its.group == MetaGroupId::FIRST && its.epoch == epoch => its.index,
            // an earlier life of the group, or a group that this cluster does not have
            [_] | [_, _, ..] => return Ok((ear, Begins::Anew)),
        };
        let reaches = timeout(CATCHES_UP, async {
            while ear.reached().is_ok_and(|up_to| up_to < its) {
                sleep(ROUND).await;
            }
        });
        // the server that told this place has read further than this one, and that takes a moment. When it stays so,
        // this server knows less than the device, so it cannot say what the device missed
        if reaches.await.is_err() {
            return Ok((ear, Begins::Anew));
        }
        let begins = ear.goes_on_at(its).map_err(|LetGo| NoEar::NotHere)?;
        Ok((ear, begins))
    }

    fn sit_down(self: &Arc<Self>, who: Who, first: u64) -> Result<(Ear, MetaGroupEpoch), NoEar> {
        if *self.life.borrow() == Life::Closed {
            return Err(NoEar::NotHere);
        }
        let mut now = self.now();
        let Has::Read { epoch, up_to, .. } = now.has else {
            return Err(NoEar::NotHere);
        };
        if now.ears.len() >= self.room.watches {
            return Err(NoEar::NotHere);
        }
        let of_one = now.watches_of.entry(who).or_insert(0);
        if *of_one >= self.room.watches_of_one {
            return Err(NoEar::TooMany);
        }
        *of_one = of_one.saturating_add(1);
        let id = now.next;
        now.next = id.wrapping_add(1);
        let bell = Arc::new(Notify::new());
        now.ears.insert(
            id,
            Hears {
                who,
                bell: Arc::clone(&bell),
                spaces: HashMap::new(),
                soon: BTreeMap::new(),
                later: BTreeMap::new(),
                written: Vec::new(),
                in_hand: None,
                told: up_to,
                to_name: first,
            },
        );
        let account = Scope::Account(who.account);
        now.by_scope.entry(account).or_default().push(id);
        let ear = Ear {
            feed: Arc::clone(self),
            id,
            bell,
        };
        Ok((ear, epoch))
    }

    /// See [`Source::pages`].
    ///
    /// # Errors
    /// The database did not answer.
    pub async fn pages(&self, wanted: Vec<Wanted>) -> Result<Vec<Page>, NodeError> {
        self.source.pages(wanted).await
    }

    /// See [`Source::heads`].
    ///
    /// # Errors
    /// The database did not answer.
    pub async fn heads(
        &self,
        spaces: Vec<(AccountId, SpaceId)>,
    ) -> Result<Vec<(SpaceId, Option<HeadNumber>)>, NodeError> {
        self.source.heads(spaces).await
    }

    /// How many marks wait for all connections together, and how many spaces they listen to.
    #[cfg(test)]
    pub(crate) fn holds(&self) -> (usize, usize) {
        let now = self.now();
        let marks = now.ears.values();
        let marks = marks.map(|hears| hears.soon.len() + hears.later.len() + hears.written.len());
        (marks.sum(), now.spaces)
    }
}

/// The place that the device is told now.
fn tell(hears: &mut Hears, read: &Position) -> Position {
    hears.told = hears.place(read.index);
    place(hears.told, read.epoch)
}

/// The seat of one connection in the feed. Dropping it frees the seat.
pub struct Ear {
    feed: Arc<Feed>,
    id: EarId,
    bell: Arc<Notify>,
}

impl Drop for Ear {
    fn drop(&mut self) {
        self.feed.now().leaves(self.id);
    }
}

impl Ear {
    /// One step with the connection. The second value is how far this server has read.
    fn with<T>(&self, step: impl FnOnce(&mut Hears, &Position) -> T) -> Result<T, LetGo> {
        let mut now = self.feed.now();
        let Has::Read { epoch, up_to, .. } = now.has else {
            return Err(LetGo);
        };
        let hears = now.ears.get_mut(&self.id).ok_or(LetGo)?;
        Ok(step(hears, &place(up_to, epoch)))
    }

    fn reached(&self) -> Result<LogIndex, LetGo> {
        self.with(|_, read| read.index)
    }

    fn goes_on_at(&self, its: LogIndex) -> Result<Begins, LetGo> {
        self.with(|hears, _| {
            hears.told = its;
            let all = Due {
                first: LogIndex::new(its.get().saturating_add(1)),
                parts: Parts::ALL,
            };
            hears.mark(Scope::Account(hears.who.account), all, When::Soon);
            Begins::AtItsPlace
        })
    }

    /// Waits until there is something to tell. It can be dropped and called again.
    pub async fn woken(&self) -> Woken {
        tokio::select! {
            biased;
            () = self.closing() => Woken::Closing,
            () = self.bell.notified() => Woken::News,
        }
    }

    /// Waits until the server is about to stop.
    pub async fn closing(&self) {
        closed(self.feed.life.subscribe()).await;
    }

    /// The device says how much it wants to hear of these spaces from now on. Of a space that it names for the first
    /// time it hears everything after its place.
    ///
    /// # Errors
    /// There is no room for so many. The connection has to end, because it would miss changes.
    pub fn want(&self, wanted: &[WantedSpace]) -> Result<(), NoEar> {
        let room = self.feed.room;
        let mut guard = self.feed.now();
        let now = &mut *guard;
        let Has::Read { up_to, .. } = now.has else {
            return Err(NoEar::NotHere);
        };
        let hears = now.ears.get(&self.id).ok_or(NoEar::NotHere)?;
        let account = hears.who.account;
        let first = LogIndex::new(hears.place(up_to).get().saturating_add(1));
        for WantedSpace { space, level } in wanted {
            let scope = Scope::Space(*space);
            let hears = now.ears.get_mut(&self.id).ok_or(NoEar::NotHere)?;
            if *level == Level::Off {
                hears.soon.remove(&scope);
                hears.later.remove(&scope);
                hears.written.retain(|(of, _)| of != space);
                if hears.spaces.remove(space).is_some() {
                    now.forget_listener(&scope, self.id);
                    now.one_space_less(&account);
                }
                continue;
            }
            let before = hears.spaces.insert(*space, *level);
            let heard = before.map_or(Parts::NONE, parts_of);
            if heard.lacks_of(parts_of(*level)) {
                let all = Due {
                    first,
                    parts: Parts::ALL,
                };
                hears.mark(scope, all, When::Soon);
            }
            if before.is_some() {
                continue;
            }
            let in_one = hears.spaces.len();
            now.by_scope.entry(scope).or_default().push(self.id);
            now.spaces = now.spaces.saturating_add(1);
            let of_account = now.spaces_of.entry(account).or_insert(0);
            *of_account = of_account.saturating_add(1);
            if in_one > room.spaces_in_one {
                return Err(NoEar::TooMany);
            }
            if *of_account > room.spaces_of_account || now.spaces > room.spaces {
                return Err(NoEar::NotHere);
            }
        }
        let hears = now.ears.get_mut(&self.id).ok_or(NoEar::NotHere)?;
        let named = u64::try_from(wanted.len()).unwrap_or(u64::MAX);
        hears.to_name = hears.to_name.saturating_sub(named);
        Ok(())
    }

    /// What has waited is told at once now. Somebody calls it every few seconds, so a space that is not on the screen
    /// makes one piece of news then, however often it was changed.
    ///
    /// # Errors
    /// See [`LetGo`].
    pub fn ripen(&self) -> Result<(), LetGo> {
        self.with(|hears, _| {
            for (scope, due) in std::mem::take(&mut hears.later) {
                hears.mark(scope, due, When::Soon);
            }
        })
    }

    /// Takes the next scopes in hand. Until [`Ear::told`], the place stays before the first change in them.
    ///
    /// # Errors
    /// See [`LetGo`].
    pub fn take(&self) -> Result<Taken, LetGo> {
        self.with(|hears, _| {
            let mut taken = Taken {
                scopes: Vec::new(),
                written: std::mem::take(&mut hears.written),
            };
            while taken.scopes.len() < IN_HAND_MOST {
                let Some(next) = hears.soon.pop_first() else {
                    break;
                };
                taken.scopes.push(next);
            }
            let firsts = taken.scopes.iter().map(|(_, due)| due.first);
            hears.in_hand = firsts.chain(hears.in_hand).min();
            taken
        })
    }

    /// The rows of a scope go on: it was more than one page.
    ///
    /// # Errors
    /// See [`LetGo`].
    pub fn goes_on(&self, scope: Scope, due: Due) -> Result<(), LetGo> {
        self.with(|hears, _| hears.mark(scope, due, When::Soon))
    }

    /// The place that goes with a piece of news that is not the last of what is in hand.
    ///
    /// # Errors
    /// See [`LetGo`].
    pub fn place(&self) -> Result<Position, LetGo> {
        self.with(tell)
    }

    /// All that was in hand is told with the next piece of news. This is the place for it.
    ///
    /// # Errors
    /// See [`LetGo`].
    pub fn told(&self) -> Result<Position, LetGo> {
        self.with(|hears, read| {
            hears.in_hand = None;
            tell(hears, read)
        })
    }

    /// The spaces that the device has named.
    ///
    /// # Errors
    /// See [`LetGo`].
    pub fn spaces(&self) -> Result<Vec<SpaceId>, LetGo> {
        self.with(|hears, _| hears.spaces.keys().copied().collect())
    }
}

#[cfg(test)]
#[path = "hub_test.rs"]
mod tests;

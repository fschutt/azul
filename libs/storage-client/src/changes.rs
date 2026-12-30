//! What changes in the spaces of this device: one server tells it as long as a line to it is open.
//!
//! A program begins with [`Client::changes`], calls [`Changes::next`] again and again, and [`Changes::done`] after each piece of news that it has
//! worked off. When the line breaks, the next call opens another one and names the place up to which everything was worked off. So a device that
//! slept, or that lost its network in the middle, misses nothing. It may hear something twice.
//!
//! All of it is only the word of a server, and it says that something changed and never what. The program reads the head, the log or the list
//! itself, and checks it there.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
    time::Duration,
};

use azlin_contract::native::Verb;
use azlin_regbase::MetaGroupId;
use azlin_seams::SpaceId;
use azlin_wire::{
    body::Body,
    claimed::Claimed,
    frame::frame,
    head::Header,
    ids::HeadNumber,
    limits::{RANGES_MOST, WATCHED_MOST},
    values::{Amount, List},
    verbs::{
        Level, News, Position, SpaceRange, WantedSpace, Watch, WatchAnswer, WatchNews, WatchWish,
        Wish,
    },
};
use azul_crypto::{rng::OsRng, Rng};
use tokio::time::Instant;

use crate::{
    client::{unwritable, Client},
    fault::{Lost, NoLink, NotDone},
    link::{Broke, Line, LineEnd},
    node::NodeId,
    nodes::Whom,
    repeat::{At, Attempts, Next},
};

/// A line that ended after less than this was no good, so the next one waits a little.
const SOON: Duration = Duration::from_secs(10);
/// How long it waits then. After each further line that was no good the wait is twice as long, up to [`LONGEST`].
const PAUSE: Duration = Duration::from_secs(5);
const LONGEST: Duration = Duration::from_secs(300);
/// How often a node says something, whatever it promises. With less each line would end at once, and with more a dead one would stay.
const ALIVE_LEAST: Duration = Duration::from_secs(5);
const ALIVE_MOST: Duration = Duration::from_secs(300);

/// How far the news were worked off, one place for each metadata group. A program writes it down, and gives it to [`Client::changes`] when it
/// starts again.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Places(BTreeMap<MetaGroupId, Position>);

impl Places {
    fn cursor(&self) -> Option<Watch> {
        Some(Watch {
            cursor: List::new(self.0.values().cloned().collect())?,
            first: Amount::new(0)?,
        })
    }

    /// The bytes for a file.
    ///
    /// # Errors
    ///
    /// Never for places that came from [`Changes::places`].
    pub fn to_bytes(&self) -> Result<Vec<u8>, NotDone> {
        let cursor = self.cursor().ok_or_else(unwritable)?;
        cursor.encode().map_err(|_| unwritable())
    }

    /// The places out of a file. `None`: it says none. The program begins without any then, and hears [`Told::FromNow`] first.
    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Option<Places> {
        let places = Watch::decode(bytes).ok()?.cursor.into_vec();
        Some(Places(
            places.into_iter().map(|at| (at.group, at)).collect(),
        ))
    }
}

/// What a program hears.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Told {
    /// Nobody can say what happened before this moment. The program compares its spaces ([`Changes::differing`]), or reads the head of each one.
    /// Only then it says [`Changes::done`].
    FromNow,
    /// Something has changed. After [`News::Revoked`] the program asks the storage any question: the answer brings the signed proof, and before it
    /// has read that it does nothing.
    News(News),
}

/// What follows a new wish.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Reads {
    /// Nothing.
    Nothing,
    /// The program reads the head of the space once. What happened there before the wish is told to nobody.
    ItsHead,
}

/// The spaces that are not the same on this device and in the storage.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Differing {
    /// Their heads have another number there, or none.
    pub spaces: Vec<SpaceId>,
    /// The storage has spaces of the own account for this device that the device has not named. A space of another account does not show here:
    /// the device hears of it as [`News::SpaceLog`] when it is let in.
    pub others: bool,
}

/// Where the next line begins.
#[derive(Clone, Copy, Debug)]
enum Begins {
    Anywhere,
    /// The server had ended the line in the ordinary way, for example because the credential ran out.
    At(NodeId),
    /// The line to this one broke.
    NotAt(NodeId),
}

struct Open {
    line: Line,
    node: NodeId,
    /// How long the node may say nothing.
    silent: Duration,
    since: Instant,
}

/// The news for one program. See [`Client::changes`].
pub struct Changes {
    client: Arc<Client>,
    wanted: BTreeMap<SpaceId, Level>,
    /// Up to here everything was worked off.
    done: Places,
    /// Up to here everything was given to the program.
    given: Places,
    /// What came while the program compared its spaces.
    waiting: VecDeque<WatchNews>,
    open: Option<Open>,
    begins: Begins,
    /// How many lines in a row ended after less than [`SOON`].
    short: u32,
    not_before: Instant,
}

impl Client {
    /// Tells a program what changes in these spaces. `places` is what [`Changes::places`] gave the last time, and [`Places::default`] the first
    /// time. Nothing is asked before the first [`Changes::next`].
    ///
    /// One of them is enough for a device, and a server takes at most eight.
    #[must_use]
    pub fn changes(
        self: &Arc<Client>,
        places: Places,
        wanted: impl IntoIterator<Item = (SpaceId, Level)>,
    ) -> Changes {
        let wanted = wanted.into_iter().filter(|(_, level)| is_told(*level));
        Changes {
            client: Arc::clone(self),
            wanted: wanted.collect(),
            given: places.clone(),
            done: places,
            waiting: VecDeque::new(),
            open: None,
            begins: Begins::Anywhere,
            short: 0,
            not_before: Instant::now(),
        }
    }

    /// Opens a line to one of these servers.
    async fn line(
        &self,
        whom: Whom,
        question: &Watch,
        first: &[u8],
    ) -> Result<(NodeId, Claimed<WatchAnswer>, Line), NotDone> {
        self.bring_map().await?;
        let mut attempts = Attempts::new(&self.limits);
        let mut tour = self.nodes.tour(whom, &mut OsRng).map_err(NotDone::NoNode)?;
        loop {
            let next = match Box::pin(self.linked(&mut tour)).await {
                Err(why) => attempts.no_link(why, &mut OsRng),
                Ok(link) => {
                    let node = tour.node().map_err(NotDone::NoNode)?;
                    let opened = link.line(question, first.to_vec(), self.limits.answer);
                    match Box::pin(opened).await {
                        Ok(Ok((said, line))) => {
                            self.nodes.has_answered(node);
                            return Ok((node.id, said, line));
                        }
                        Ok(Err((why, body))) => {
                            self.nodes.has_answered(node);
                            self.learn(why.to_ask_next());
                            self.pool.ends().hears(why.to_ask_next(), &body);
                            attempts.refused(Verb::Watch, why, &mut OsRng)
                        }
                        Err(Broke::NotSent) => attempts.no_link(NoLink::Ended, &mut OsRng),
                        // A line that nobody heard of has done nothing, so it is like no connection.
                        Err(Broke::Lost(Lost::Late)) => {
                            attempts.no_link(NoLink::Silent, &mut OsRng)
                        }
                        Err(Broke::Lost(_)) => attempts.no_link(NoLink::Ended, &mut OsRng),
                    }
                }
            };
            match next {
                Next::Again { at, wait } => {
                    tokio::time::sleep(wait).await;
                    if at == At::AfterNewMap {
                        Box::pin(self.fetch_map()).await?;
                    }
                    let went_on = self.nodes.go_on(&mut tour, at, &mut OsRng);
                    went_on.map_err(NotDone::NoNode)?;
                }
                Next::Look(lost) | Next::Over(NotDone::Unknown(lost)) => {
                    return Err(NotDone::NoAnswer(lost));
                }
                Next::Over(why) => return Err(why),
            }
        }
    }
}

impl Changes {
    /// Waits for the next piece of news, for as long as it takes. A program may stop waiting at any time and call it again.
    ///
    /// # Errors
    ///
    /// No server takes the line now. The program waits a little and calls it again, unless [`NotDone::is_final`] says that this does not help.
    pub async fn next(&mut self) -> Result<Told, NotDone> {
        let client = Arc::clone(&self.client);
        client.until_stopped(Box::pin(self.heard())).await
    }

    /// Everything that [`Changes::next`] has given so far is worked off, or written down.
    pub fn done(&mut self) {
        self.done = self.given.clone();
    }

    /// How far everything was worked off.
    #[must_use]
    pub const fn places(&self) -> &Places {
        &self.done
    }

    /// From now on the program hears so much of this space.
    pub fn wants(&mut self, space: SpaceId, level: Level) -> Reads {
        let before = if is_told(level) {
            self.wanted.insert(space, level)
        } else {
            self.wanted.remove(&space)
        };
        if let Some(open) = &mut self.open {
            match wishes([(space, level)]) {
                Some(wish) => open.line.say(&wish),
                // Then a new line names all of them.
                None => self.open = None,
            }
        }
        if hears_all(level) && !before.is_some_and(hears_all) {
            Reads::ItsHead
        } else {
            Reads::Nothing
        }
    }

    /// Says which spaces are not the same here and in the storage. `heads` has every space that this device knows, with the number of the head
    /// that it has read last. A space of another account is compared only when the program wants to hear of it ([`Changes::wants`]), and
    /// belongs into `heads` only then.
    ///
    /// Only a few hundred bytes go over the line when nothing has changed, also for thousands of spaces.
    ///
    /// # Errors
    ///
    /// The line broke. The program reads the head of each space, or goes on with [`Changes::next`]: a new line begins at the same place.
    pub async fn differing(
        &mut self,
        heads: &BTreeMap<SpaceId, Option<HeadNumber>>,
    ) -> Result<Differing, NotDone> {
        let client = Arc::clone(&self.client);
        client.until_stopped(Box::pin(self.compared(heads))).await
    }

    async fn compared(
        &mut self,
        heads: &BTreeMap<SpaceId, Option<HeadNumber>>,
    ) -> Result<Differing, NotDone> {
        let own: Vec<SpaceId> = heads.keys().copied().collect();
        let mut found = Differing::default();
        let mut parts = vec![Span::ALL];
        while !parts.is_empty() {
            let mut smaller = Vec::new();
            for some in parts.chunks(RANGES_MOST as usize) {
                for part in self.not_the_same(some, heads).await? {
                    let within = part.within(&own);
                    match within {
                        [] => found.others = true,
                        [space] if part.is_one() => found.spaces.push(*space),
                        _ => smaller.extend(part.split(within)),
                    }
                }
            }
            parts = smaller;
        }
        found.spaces.sort_unstable();
        Ok(found)
    }

    /// Those of the parts that the server has otherwise.
    async fn not_the_same(
        &mut self,
        parts: &[Span],
        heads: &BTreeMap<SpaceId, Option<HeadNumber>>,
    ) -> Result<Vec<Span>, NotDone> {
        let gone = || NotDone::NoAnswer(Lost::Ended);
        let open = self.open.as_mut().ok_or_else(gone)?;
        let range = |part: &Span| {
            let spaces = heads.range(part.from()..=part.to());
            let spaces = spaces.map(|(space, head)| (*space, *head));
            SpaceRange {
                from: part.from(),
                to: part.to(),
                fingerprint: SpaceRange::fingerprint_of(open.line.exporter(), spaces),
            }
        };
        let ranges = List::new(parts.iter().map(range).collect()).ok_or_else(unwritable)?;
        let wish = said(Wish::Compare { ranges }).ok_or_else(unwritable)?;
        open.line.say(&wish);
        loop {
            let news = match open.line.hear::<WatchNews>(open.silent).await {
                Ok(news) => news,
                Err(end) => {
                    self.ended(end);
                    return Err(gone());
                }
            };
            let News::Differ { spans } = &news.news else {
                self.waiting.push_back(news);
                continue;
            };
            let spans = spans.as_slice().iter();
            let spans: Vec<Span> = spans.map(|span| Span::of(span.from, span.to)).collect();
            // A part that nobody has asked for would go on for ever.
            if spans.iter().all(|span| parts.contains(span)) {
                return Ok(spans);
            }
            self.ended(LineEnd::Broken);
            return Err(NotDone::NoAnswer(Lost::Odd));
        }
    }

    async fn heard(&mut self) -> Result<Told, NotDone> {
        loop {
            if let Some(news) = self.waiting.pop_front() {
                match self.give(news) {
                    Some(told) => return Ok(told),
                    None => continue,
                }
            }
            let Some(open) = &mut self.open else {
                self.begin().await?;
                if self.done.0.is_empty() {
                    return Ok(Told::FromNow);
                }
                continue;
            };
            match open.line.hear::<WatchNews>(open.silent).await {
                Ok(news) => self.waiting.push_back(news),
                Err(end) => self.ended(end),
            }
        }
    }

    /// What of this a program hears.
    fn give(&mut self, news: WatchNews) -> Option<Told> {
        let WatchNews { at, news } = news;
        self.given.0.insert(at.group, at);
        match news {
            // `Differ` belongs to a comparison that was given up.
            News::Alive | News::Differ { .. } => None,
            News::Resync => Some(Told::FromNow),
            news @ (News::HeadChanged { .. }
            | News::TeamLog { .. }
            | News::SpaceLog { .. }
            | News::Revoked { .. }
            | News::KeyEpoch { .. }
            | News::PolicyChanged { .. }
            | News::InboxItem { .. }
            | News::ObjectsWritten { .. }
            | News::PeerOnline { .. }
            | News::LinkUsed { .. }
            | News::KeyArrived { .. }
            | News::KeyAwaited { .. }) => Some(Told::News(news)),
        }
    }

    /// The line is over. The next one begins where everything was worked off, so whatever came behind that comes again.
    fn ended(&mut self, end: LineEnd) {
        let Some(open) = self.open.take() else {
            return;
        };
        self.begins = match end {
            LineEnd::Ordinary => Begins::At(open.node),
            LineEnd::Broken => Begins::NotAt(open.node),
        };
        // When a server starts again, all its devices come at once. So each one waits a moment by chance.
        let mut byte = [u8::MAX];
        // drop: without randomness the wait is the whole one
        let _ = OsRng.fill(&mut byte);
        let by_chance = Duration::from_secs(1).mul_f64(f64::from(byte[0]) / 255.0);
        let pause = if open.since.elapsed() < SOON {
            let pause = PAUSE.saturating_mul(1 << self.short.min(16));
            self.short = self.short.saturating_add(1);
            pause.min(LONGEST)
        } else {
            self.short = 0;
            Duration::ZERO
        };
        self.not_before = Instant::now() + pause + by_chance;
        self.waiting.clear();
        self.given = self.done.clone();
    }

    async fn begin(&mut self) -> Result<(), NotDone> {
        tokio::time::sleep_until(self.not_before).await;
        let mut question = self.done.cursor().ok_or_else(unwritable)?;
        question.first = Amount::new(self.wanted.len() as u64).ok_or_else(unwritable)?;
        let first = wishes(self.wanted.iter().map(|(space, level)| (*space, *level)));
        let first = first.ok_or_else(unwritable)?;
        let whom = match self.begins {
            Begins::Anywhere => Whom::Anybody,
            Begins::At(node) => Whom::Only(node),
            Begins::NotAt(node) => Whom::Others(vec![node]),
        };
        // It counts once. A storage of one server has no other one.
        let was_chosen = !matches!(self.begins, Begins::Anywhere);
        self.begins = Begins::Anywhere;
        let opened = match self.client.line(whom, &question, &first).await {
            Err(NotDone::NoNode(_) | NotDone::NoAnswer(_) | NotDone::Later { .. })
                if was_chosen =>
            {
                self.client.line(Whom::Anybody, &question, &first).await
            }
            opened => opened,
        };
        let (node, said, line) = opened?;
        let alive = Duration::from_secs(said.to_ask_next().alive.get());
        self.open = Some(Open {
            line,
            node,
            silent: 2 * alive.clamp(ALIVE_LEAST, ALIVE_MOST),
            since: Instant::now(),
        });
        Ok(())
    }
}

fn is_told(level: Level) -> bool {
    match level {
        Level::Off => false,
        Level::Notify | Level::Sync | Level::Live => true,
    }
}

/// Whether the device is told of every new head.
fn hears_all(level: Level) -> bool {
    match level {
        Level::Off | Level::Notify => false,
        Level::Sync | Level::Live => true,
    }
}

/// These spaces as messages, a thousand in each. They are in the order of their ids.
fn wishes(spaces: impl IntoIterator<Item = (SpaceId, Level)>) -> Option<Vec<u8>> {
    let spaces = spaces.into_iter();
    let wanted: Vec<_> = spaces
        .map(|(space, level)| WantedSpace { space, level })
        .collect();
    let some = wanted.chunks(WATCHED_MOST as usize).map(|some| {
        said(Wish::Spaces {
            wanted: List::new(some.to_vec())?,
        })
    });
    Some(some.collect::<Option<Vec<_>>>()?.concat())
}

fn said(wish: Wish) -> Option<Vec<u8>> {
    let wish = WatchWish { wish };
    wish.check().ok()?;
    frame(&wish).ok()
}

/// A part of the list of all spaces that there could be, both ends with it. The ids are numbers here, so that the one before and the one behind
/// have a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
    from: u128,
    to: u128,
}

impl Span {
    const ALL: Span = Span {
        from: u128::MIN,
        to: u128::MAX,
    };

    fn of(from: SpaceId, to: SpaceId) -> Span {
        Span {
            from: number(from),
            to: number(to),
        }
    }

    const fn from(self) -> SpaceId {
        SpaceId::from_bytes(self.from.to_be_bytes())
    }

    const fn to(self) -> SpaceId {
        SpaceId::from_bytes(self.to.to_be_bytes())
    }

    const fn is_one(self) -> bool {
        self.from == self.to
    }

    /// Those of the spaces that lie in it. They are in order.
    fn within(self, spaces: &[SpaceId]) -> &[SpaceId] {
        let begin = spaces.partition_point(|space| number(*space) < self.from);
        let end = spaces.partition_point(|space| number(*space) <= self.to);
        spaces.get(begin..end).unwrap_or_default()
    }

    /// Smaller parts, which are this one together. `spaces` are those that lie in it. When there are few, each space is a part of its own, and so
    /// is what lies between two of them: there the storage may have one that this device does not know.
    fn split(self, spaces: &[SpaceId]) -> Vec<Span> {
        let most = RANGES_MOST as usize;
        let mut parts = Vec::new();
        let mut from = Some(self.from);
        let mut until = |to: Option<u128>, next: Option<u128>, from: &mut Option<u128>| {
            if let (Some(begin), Some(to)) = (*from, to) {
                if begin <= to {
                    parts.push(Span { from: begin, to });
                }
            }
            *from = next;
        };
        if spaces.len() * 2 < most {
            for space in spaces {
                let space = number(*space);
                until(space.checked_sub(1), Some(space), &mut from);
                until(Some(space), space.checked_add(1), &mut from);
            }
        } else {
            for some in spaces.chunks(spaces.len().div_ceil(most)).skip(1) {
                let first = some.first().map(|space| number(*space));
                until(
                    first.and_then(|first| first.checked_sub(1)),
                    first,
                    &mut from,
                );
            }
        }
        until(Some(self.to), None, &mut from);
        parts
    }
}

const fn number(space: SpaceId) -> u128 {
    u128::from_be_bytes(*space.as_bytes())
}

#[cfg(test)]
#[path = "changes_test.rs"]
mod tests;

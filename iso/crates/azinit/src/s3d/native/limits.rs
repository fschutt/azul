//! How much of the node one customer gets.
//!
//! A server belongs to many customers, and one of them may have a thousand computers that all send at once. So whatever
//! there is only so much of is shared out by customer and never by connection, computer or key: [`places`] for what
//! somebody holds for a while, [`pace`] for what he uses up in a second.
//!
//! | what | shared out by | who comes too late hears |
//! |---|---|---|
//! | questions at the same time | [`Fair::enter`] | "wait a second", or "ask another server" when this one is full |
//! | questions and bytes in a second | [`Fair::enter`], [`Fair::charge`] | how long he has to wait |
//! | bodies that move at the same time, each way | [`Fair::turn`], waits up to [`TURN`] | as for the questions |
//! | open connections, streams of news | [`Fair::connect`], [`Fair::watch`] | "ask another server" |
//!
//! Every refusal is a [`Refused`], so a client always hears of a limit and what to do then.
//!
//! Three things the metadata group shares out among the people of one customer, in `azlin_registry::dispatch::sync::shares`.
//! There it counts for all servers together, and the visitors of one link count as one person:
//!
//! | what | how much | who comes too late hears |
//! |---|---|---|
//! | bytes in the logs of an account | 2 GiB for all. A person adds a record while he holds no more than is free after it, so one alone gets 1 GiB and the next one still finds room | `quota_exceeded`: his own share is used up, or that of all |
//! | new heads, in all spaces of an account | 10,000 at once for each person, then one every 30 seconds | how long he has to wait |
//! | spaces, archived ones too | 10,000 that a person makes, 100,000 for all | `quota_exceeded`: his own number is reached, or that of all |
//!
//! What a single connection or a single computer may do is counted elsewhere: strangers and the bytes under way in the
//! door ([`super::door`]), connections and open uploads of a computer in [`super::counts`]. Wrong passwords at a link
//! are in `azlin_links`.

pub mod pace;
pub mod places;

use std::num::NonZeroUsize;
use std::time::Duration;

use azlin_proto::contract4::native::WATCH_STREAMS_PER_NODE;
use azlin_proto::units::{ByteSize, Millis};
use azlin_wire::verbs::Load;
use tokio::time::Instant;

use self::pace::{Heard, Needs, NoRate, Pace, Rates, TooFast};
use self::places::{NoPlace, Place, Places, Size};
use super::answer::Refused;
use super::between::ComesFrom;
use super::names::Bucket;
use super::settings;
use super::store::{Moves, Way};

/// How long a question waits for a place among the bodies that move at the same time.
pub const TURN: Duration = Duration::from_secs(5);

/// One body each way for so much memory. At their largest the two need some 52 MiB, see [`crate::s3d::memory::budget`].
const FOR_A_BODY: ByteSize = ByteSize::mib(64);
/// One question at the same time for so much memory. Most of them hold a few KiB.
const FOR_A_QUESTION: ByteSize = ByteSize::mib(4);
/// What the memory budget keeps for each question. One that holds more, like a change of a team with 256 KiB, takes a
/// [`Fair::turn`] for it, as an object does.
pub const HELD_BY_A_QUESTION: ByteSize = ByteSize::kib(64);

/// Whoever keeps his places for hours gets a fifth of them at most, see [`Size::part`].
const FOR_HOURS: usize = 4;

/// Whose share something comes out of.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Share {
    /// A customer: his computers, his apps and the people of his team.
    Of(Bucket),
    /// Whoever came with a link of this customer and nothing else. They have a share of their own, so a link that a
    /// million people open does not lock out the one who made it.
    VisitorsOf(Bucket),
    /// Whoever asks without a credential that says for whom, by the network that he comes from. An example is the first entry of a new account.
    /// Anybody may send it and name any account in it, so it takes nothing from that account.
    Network(ComesFrom),
}

/// How much a node does at the same time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sizes {
    pub questions: NonZeroUsize,
    /// So many bodies come in, and so many go out.
    pub bodies: NonZeroUsize,
    pub connections: NonZeroUsize,
    pub watches: NonZeroUsize,
}

/// One question, until it is answered.
pub type Seat = Place<Share>;
/// One body that moves.
pub type Turn = Place<Share>;
/// One open connection of somebody who has said who he is.
pub type Connected = Place<Bucket>;
/// One open stream of news.
pub type Watching = Place<Share>;

/// What the customers of a node share.
#[derive(Debug)]
pub struct Fair {
    questions: Places<Share>,
    bodies_in: Places<Share>,
    bodies_out: Places<Share>,
    connections: Places<Bucket>,
    watches: Places<Share>,
    pace: Pace<Share>,
    /// The time of [`pace`] begins here. Nobody can set this clock.
    began: Instant,
}

impl Sizes {
    /// What a server with this much memory does at the same time, with a door of these limits.
    #[must_use]
    pub fn of(memory: ByteSize, door: &settings::Limits) -> Sizes {
        let connections = at_least_one(door.connections);
        let watches = usize::try_from(WATCH_STREAMS_PER_NODE).unwrap_or(usize::MAX);
        Sizes {
            questions: one_for_each(FOR_A_QUESTION, memory, 256, 16_384),
            bodies: one_for_each(FOR_A_BODY, memory, 8, 256),
            connections,
            watches: at_least_one(watches).min(connections),
        }
    }
}

fn one_for_each(piece: ByteSize, memory: ByteSize, least: usize, most: usize) -> NonZeroUsize {
    let fits = usize::try_from(memory.get() / piece.get().max(1)).unwrap_or(usize::MAX);
    at_least_one(fits.clamp(least, most))
}

fn at_least_one(number: usize) -> NonZeroUsize {
    NonZeroUsize::new(number).unwrap_or(NonZeroUsize::MIN)
}

/// A place that is free again after a moment.
const fn short(all: NonZeroUsize) -> Size {
    Size {
        all,
        part: NonZeroUsize::MIN,
    }
}

/// A place that somebody keeps for hours.
fn long(all: NonZeroUsize) -> Size {
    Size {
        all,
        part: at_least_one(FOR_HOURS),
    }
}

impl Fair {
    /// A node that has just begun.
    #[must_use]
    pub fn new(sizes: Sizes, rates: Rates) -> Fair {
        Fair {
            questions: Places::new(short(sizes.questions)),
            bodies_in: Places::new(short(sizes.bodies)),
            bodies_out: Places::new(short(sizes.bodies)),
            connections: Places::new(long(sizes.connections)),
            watches: Places::new(long(sizes.watches)),
            pace: Pace::new(rates),
            began: Instant::now(),
        }
    }

    fn now(&self) -> Millis {
        Millis::from_duration(self.began.elapsed())
    }

    /// Takes the rates that the settings of the cluster say now, see [`Rates::read`].
    pub fn rates(&self, read: Result<Rates, NoRate>) -> Heard {
        self.pace.set(read)
    }

    /// Counts one more question. It counts until the seat is dropped.
    ///
    /// # Errors
    /// What the client hears.
    pub fn enter(&self, who: &Share, moves: Moves) -> Result<Seat, Refused> {
        let seat = self.questions.take(who).map_err(soon)?;
        let needs = match moves {
            Moves::Little => Needs::Question,
            Moves::Bytes => Needs::QuestionAndBytes,
        };
        let asked = self.pace.ask(who, needs, self.now());
        asked.map_err(|TooFast { wait }| Refused::TooFast {
            seconds: wait.get().div_ceil(1_000),
        })?;
        Ok(seat)
    }

    /// Counts bytes that came in or went out for somebody. They are never refused: the next question waits for them.
    pub fn charge(&self, who: &Share, bytes: ByteSize) {
        self.pace.moved(who, bytes, self.now());
    }

    /// Waits for a place among the bodies that move at the same time.
    ///
    /// # Errors
    /// What the client hears, after [`TURN`] or at once when too many of his wait already.
    pub async fn turn(&self, who: &Share, way: Way) -> Result<Turn, Refused> {
        let places = match way {
            Way::In => &self.bodies_in,
            Way::Out => &self.bodies_out,
        };
        places.wait(who, TURN).await.map_err(soon)
    }

    /// Counts one more connection of somebody who has shown who he is.
    ///
    /// # Errors
    /// What the client hears.
    pub fn connect(&self, who: &Bucket) -> Result<Connected, Refused> {
        self.connections.take(who).map_err(elsewhere)
    }

    /// Counts one more stream of news.
    ///
    /// # Errors
    /// What the client hears.
    pub fn watch(&self, who: &Share) -> Result<Watching, Refused> {
        self.watches.take(who).map_err(elsewhere)
    }

    /// How busy the node is, for clients that can choose between several. `Full` means that a new upload finds no place.
    #[must_use]
    pub fn load(&self) -> Load {
        match self.bodies_in.free() {
            0 => Load::Full,
            free if free.saturating_mul(2) < self.bodies_in.all() => Load::Busy,
            _ => Load::Free,
        }
    }
}

/// A place that is free again after a moment: whoever has his share asks here once more, and whoever finds a full node
/// asks another one.
fn soon(why: NoPlace) -> Refused {
    match why {
        NoPlace::Share => Refused::TooFast { seconds: 1 },
        NoPlace::Full => Refused::Busy,
    }
}

/// A place that somebody keeps for hours: waiting for it here helps nobody, and another node may have one.
fn elsewhere(why: NoPlace) -> Refused {
    match why {
        NoPlace::Share | NoPlace::Full => Refused::Busy,
    }
}

#[cfg(test)]
#[path = "limits_test.rs"]
mod tests;

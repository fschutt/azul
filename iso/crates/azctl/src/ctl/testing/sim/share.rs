//! A customer with ninety connections writes as fast as he can, and another one has a single laptop.
//!
//! ```text
//!  30 computers with 3 connections each ──►  places  ──►  the line in front of the disk  ──►  disk
//!  a laptop, once a second              ──►  (Fair)             (Drr)
//! ```
//!
//! Three servers, and the disk of each does twenty pieces of work in a second. The ninety connections want far more than that.
//! The laptop writes a new head each second. It has to be done within a second, although the servers are full, and it may never
//! be refused.
//!
//! What is real: the handlers of the node ([`azinit::s3d::native::verbs::Verbs`]), the places that customers share ([`Fair`]) and
//! the line in front of the disk ([`Drr`]). The disk is a time that passes. Every number comes from the seed and the clock of the
//! computer is never asked, see [`super::group`].
//!
//! In the tests the same course also runs with servers that take all questions for those of one customer. There the laptop has to
//! wait or is refused, and the checks have to see it.

use std::fmt;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use azinit::s3d::native::answer::Refused;
use azinit::s3d::native::limits::pace::Rates;
use azinit::s3d::native::limits::{Fair, Seat, Share, Sizes, Turn};
use azinit::s3d::native::names::Bucket;
use azinit::s3d::native::store::{Moves, TooFast, Way};
use azinit::s3d::NodeError;
use azlin_drr::{Config, Drr, Weight};
use azlin_proto::units::ByteSize;
use azlin_regbase::{AccountId, MemberId, SpaceId};
use azlin_wire::refuse::{Refusal, RetryAfter, WhyWait};
use azlin_wire::verbs::{HeadSetAnswer, Load};
use tokio::sync::{oneshot, Notify};
use tokio::time::Instant;

use super::group::Counts;
use super::heads::{new_head, runs, value, Heard, Known, Person, Report, Site, Wrote};

/// The laptop is the first device of the site, and the computers of the other customer come after it.
const LAPTOP: usize = 0;
const COMPUTERS: u8 = 30;
const CONNECTIONS: u8 = 3;
const SERVERS: u64 = 3;
/// How long both customers write at the same time.
const TOGETHER: Duration = Duration::from_secs(20);
/// A head of the laptop is done after this at the latest. Alone it needs about a quarter of it.
const SOON: Duration = Duration::from_secs(1);

/// By whom a server shares out what it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Sharing {
    ByCustomer,
    /// Everybody is the same customer to it. No server is like that: the tests show with it that the checks find what is wrong.
    #[cfg(test)]
    AllAsOne,
}

/// What each server of a site is like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Setup {
    sharing: Sharing,
    /// How many bodies come in at the same time.
    bodies: usize,
    /// How long the disk needs for one piece of work.
    a_piece: Duration,
}

impl Setup {
    /// More than the devices of a simulation can use, for those that are about something else.
    pub(super) const PLENTY: Setup = Setup {
        sharing: Sharing::ByCustomer,
        bodies: 1_000,
        a_piece: Duration::ZERO,
    };

    const fn narrow(sharing: Sharing) -> Setup {
        Setup {
            sharing,
            bodies: 8,
            a_piece: Duration::from_millis(50),
        }
    }
}

// ---- one server ----

/// What one server shares out.
pub(super) struct Machine {
    sharing: Sharing,
    fair: Fair,
    disk: Arc<Disk>,
}

/// A disk that does one piece of work after the other.
struct Disk {
    a_piece: Duration,
    line: Mutex<Drr<String, oneshot::Sender<()>>>,
    work: Notify,
}

impl Machine {
    /// Has to be called inside of the runtime of the simulation: the disk works there.
    pub(super) fn start(setup: Setup) -> Arc<Machine> {
        let number = |number| NonZeroUsize::new(number).expect("more than none");
        let sizes = Sizes {
            questions: number(setup.bodies * 32),
            bodies: number(setup.bodies),
            connections: number(1_000),
            watches: number(1_000),
        };
        let line = Config {
            quantum: ByteSize::mib(1),
            least_cost: ByteSize::kib(64),
            per_key_cap: 256,
            total_cap: 1_024,
            max_keys: 1_024,
        };
        let disk = Arc::new(Disk {
            a_piece: setup.a_piece,
            line: Mutex::new(Drr::new(line, None).expect("a line")),
            work: Notify::new(),
        });
        tokio::spawn(Arc::clone(&disk).works());
        Arc::new(Machine {
            sharing: setup.sharing,
            fair: Fair::new(sizes, Rates::STANDARD),
            disk,
        })
    }

    /// The customer that a question counts for.
    fn customer(&self, bucket: &Bucket) -> Bucket {
        match self.sharing {
            Sharing::ByCustomer => bucket.clone(),
            #[cfg(test)]
            Sharing::AllAsOne => Bucket::of(&AccountId::from_bytes([0; 16])),
        }
    }

    fn share(&self, bucket: &Bucket) -> Share {
        Share::Of(self.customer(bucket))
    }

    pub(super) fn load(&self) -> Load {
        self.fair.load()
    }

    pub(super) fn enter(&self, bucket: &Bucket, moves: Moves) -> Result<Seat, TooFast> {
        self.fair
            .enter(&self.share(bucket), moves)
            .map_err(|refused| match refused {
                Refused::TooFast { seconds } => TooFast { seconds },
                // the node says it with another word, and here it is only counted
                _ => TooFast { seconds: 1 },
            })
    }

    pub(super) fn charge(&self, bucket: &Bucket, bytes: ByteSize) {
        self.fair.charge(&self.share(bucket), bytes);
    }

    pub(super) async fn turn(&self, bucket: &Bucket, way: Way) -> Option<Turn> {
        self.fair.turn(&self.share(bucket), way).await.ok()
    }

    /// Waits until the disk has done one piece of work for a customer.
    pub(super) async fn disk(&self, bucket: &Bucket) -> Result<(), NodeError> {
        if self.disk.a_piece.is_zero() {
            return Ok(());
        }
        let customer = self.customer(bucket).as_str().to_string();
        let (tell, done) = oneshot::channel();
        let full = |why| NodeError::Unavailable(format!("the line of the disk: {why}"));
        {
            let mut line = self.disk.line.lock().expect("the line of the disk");
            let pushed = line.push(customer, Weight::EQUAL, ByteSize::mib(1), tell);
            pushed.map_err(|refused| full(format!("{:?}", refused.limit)))?;
        }
        self.disk.work.notify_one();
        done.await.map_err(|_| full("it is gone".to_string()))
    }
}

impl Disk {
    /// It never ends.
    async fn works(self: Arc<Disk>) {
        loop {
            let next = self.line.lock().expect("the line of the disk").pop();
            match next {
                Some(piece) => {
                    tokio::time::sleep(self.a_piece).await;
                    // whoever left does not need the answer
                    piece.item.send(()).ok();
                }
                None => self.work.notified().await,
            }
        }
    }
}

// ---- the course ----

/// What the two customers got.
#[derive(Debug, Clone, Copy, Default)]
struct Seen {
    /// The longest time for a head of the laptop when nobody else was there, and beside the other customer.
    alone: Duration,
    beside: Duration,
    /// How many heads the other customer wrote, and how often he was refused.
    many: u64,
    told: u64,
}

impl fmt::Display for Seen {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            out,
            "the laptop waited {} ms at most alone and {} ms beside a customer who wrote {} heads and was refused {} times",
            self.alone.as_millis(),
            self.beside.as_millis(),
            self.many,
            self.told
        )
    }
}

/// The laptop, and the computers of the other customer. Each connection writes in a space of its own.
fn people() -> Vec<Person> {
    let laptop = Person {
        account: AccountId::from_bytes([0xa1; 16]),
        space: SpaceId::from_bytes([1; 16]),
        member: MemberId::from_bytes([1; 16]),
    };
    let mut people = vec![laptop];
    for computer in 0..COMPUTERS {
        for connection in 0..CONNECTIONS {
            let mut space = [2; 16];
            (space[0], space[1]) = (computer, connection);
            let mut member = [3; 16];
            member[0] = computer;
            people.push(Person {
                account: AccountId::from_bytes([0xb2; 16]),
                space: SpaceId::from_bytes(space),
                member: MemberId::from_bytes(member),
            });
        }
    }
    people
}

/// The laptop writes a new head each second, on any server, and says how long the slowest one took.
async fn laptop(
    site: &Site,
    known: &mut Option<Known>,
    first: u64,
    turns: u64,
) -> Result<Duration, String> {
    let mut longest = Duration::ZERO;
    for turn in first..first + turns {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let start = Instant::now();
        let server = site.any_server();
        let wrote = site
            .write(LAPTOP, server, known.as_ref(), &value(LAPTOP, turn))
            .await?;
        match wrote {
            Wrote::Counts(head) => *known = Some(head),
            Wrote::Other(_) => return Err("another head is in the space of the laptop".into()),
            Wrote::NotDone => return Err(format!("server {server} did not do it")),
            Wrote::Unsure => {
                return Err(format!("server {server} does not know what became of it"))
            }
        }
        let took = start.elapsed();
        if took > SOON {
            return Err(format!(
                "the laptop waited {} ms for its head",
                took.as_millis()
            ));
        }
        longest = longest.max(took);
    }
    Ok(longest)
}

/// One of the many connections: it writes one head after the other until `end`, and when it is refused it waits as long as it is
/// told.
async fn busy(site: &Site, device: usize, end: Instant) -> Result<(u64, u64), String> {
    let server = 1 + device as u64 % SERVERS;
    let (mut done, mut told) = (0, 0);
    let mut known: Option<Known> = None;
    while Instant::now() < end {
        let text = value(device, done + 1);
        let (ask, body) = new_head(&site.people[device], known.as_ref(), &text)?;
        match site.ask::<HeadSetAnswer>(device, server, ask, body).await? {
            Heard::Done(answer, _) => {
                known = Some(Known::of(&answer, text));
                done += 1;
            }
            Heard::Refused(
                Refusal::RetryAfter(RetryAfter {
                    wait,
                    why: WhyWait::Questions,
                }),
                _,
            ) => {
                told += 1;
                tokio::time::sleep(Duration::from_millis(wait.get())).await;
            }
            Heard::Refused(Refusal::Overloaded(_), _) => {
                told += 1;
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            Heard::Refused(other, _) => {
                return Err(format!("connection {device} was refused: {other:?}"));
            }
            Heard::Lost => return Err("an answer got lost on a line without faults".to_string()),
        }
    }
    Ok((done, told))
}

async fn writes(site: &Site, setup: Setup) -> Result<Seen, String> {
    let (alone_turns, mut known) = (8, None);
    let alone = laptop(site, &mut known, 1, alone_turns).await?;
    let end = Instant::now() + TOGETHER;
    let crowd = (LAPTOP + 1..site.people.len()).map(|device| busy(site, device, end));
    let (crowd, beside) = tokio::join!(
        futures::future::join_all(crowd),
        laptop(site, &mut known, alone_turns + 1, TOGETHER.as_secs() - 2)
    );
    let beside = beside?;
    let (mut many, mut told) = (0, 0);
    for one in crowd {
        let (done, refused) = one?;
        many += done;
        told += refused;
    }
    // A share is no stop: while the laptop asks for little, the other customer uses the rest.
    let most = SERVERS * (TOGETHER.as_millis() / setup.a_piece.as_millis().max(1)) as u64;
    if many < most / 2 {
        return Err(format!(
            "the disks can do {most} pieces of work, and they did {many}"
        ));
    }
    Ok(Seen {
        alone,
        beside,
        many,
        told,
    })
}

/// The course of one seed.
fn course(seed: u64, sharing: Sharing) -> Report {
    runs(async {
        let setup = Setup::narrow(sharing);
        let site = Site::open(SERVERS, people(), seed, Counts::WithMostOfAll, setup).await;
        let site = match site {
            Ok(site) => site,
            Err(why) => {
                return Report {
                    seed,
                    servers: SERVERS,
                    problems: vec![why],
                    ..Report::default()
                }
            }
        };
        match writes(&site, setup).await {
            Ok(seen) => {
                site.group.note(&seen.to_string());
                site.report(seed, Vec::new())
            }
            Err(why) => site.report(seed, vec![why]),
        }
    })
}

/// The course of a seed, for the suite.
pub(super) fn run(seed: u64) -> Vec<(&'static str, Report)> {
    vec![(
        "a laptop beside ninety connections",
        course(seed, Sharing::ByCustomer),
    )]
}

#[cfg(test)]
#[path = "share_test.rs"]
mod tests;

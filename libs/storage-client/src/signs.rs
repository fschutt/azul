//! Whether the servers of the storage are there.
//!
//! A program that runs all day calls [`Client::watch`] once. From then on each server is asked every 45 seconds, and the
//! program hears when one falls silent and when it is back. When that is, is written in [`azlin_contract::silent`].
//!
//! An answer counts only on a connection on which the server has proved its key. Somebody who has taken over its address
//! is no sign of life.

use std::{
    collections::BTreeMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex, Weak},
    task::Poll,
    time::Duration,
};

use azlin_chain::TimeQuestion;
use azlin_contract::silent::{Heard, Network, News, Pace, Round, Verdict, Watch};
use azlin_wire::{
    question::Answered,
    verbs::{Health, NodeSays, Ping, PingAnswer},
};
use azul_crypto::{rng::OsRng, Rng};
use bytes::Bytes;
use tokio::time::Instant;

use crate::{
    account::HelloNeeds,
    claimed::Claimed,
    client::{unwritable, Client},
    fault::{Lost, NoLink, NotDone},
    link::{Broke, Link, Sending},
    node::{NodeAt, NodeId},
    turns::held,
};

/// The most servers that one program asks in a round. Each has an open connection then.
const MOST: usize = 16;

/// How many servers are asked by a stranger as long as this device would need a person to say who it is. Such a connection
/// costs both sides a key exchange and a signature in every round. With three of them it still shows that one is silent and
/// another is not.
const FEW: usize = 3;

/// Which servers a program asks when the storage has more than 16.
///
/// It is drawn once and kept. So a program asks the same servers in each round, and sees that one of them is silent for
/// minutes. Another program has drawn something else, and all of them together ask every server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Share(u8);

impl Share {
    #[must_use]
    pub fn draw() -> Share {
        let mut byte = [0u8];
        // drop: without a random byte this is the first share, which is as good as another
        let _ = OsRng.fill(&mut byte);
        Share(byte[0])
    }

    /// Out of the servers in the order of their ids.
    fn of<T>(self, mut all: Vec<T>) -> Vec<T> {
        if all.len() > MOST {
            let first = usize::from(self.0) % all.len();
            all.rotate_left(first);
            all.truncate(MOST);
        }
        all
    }
}

/// What came of the question to one server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sign {
    /// The server, with the first of its addresses.
    pub at: NodeAt,
    pub heard: Heard,
    /// How it is, as it says itself. It tells that only the operator, so to everybody else this is `None`, also with an answer.
    pub health: Option<Claimed<Health>>,
}

/// A round of [`Client::watch`].
#[derive(Clone, Debug)]
pub struct Looked {
    pub servers: BTreeMap<NodeId, Sign>,
    /// What the person should be told now. Each is said once.
    pub news: Vec<News<NodeId>>,
    pub verdict: Verdict<NodeId>,
}

/// The program that wants to know. Both functions are called on a thread of the runtime, so they must not wait.
pub trait Listener: Send + Sync {
    /// What the system says about the network of this computer now.
    fn network(&self) -> Network;

    /// After each round.
    fn looked(&self, round: Looked);
}

/// A [`Listener`] that keeps what the rounds have found until the program looks. An app with a window looks from its timer.
#[derive(Debug)]
pub struct Board {
    network: Mutex<Network>,
    kept: Mutex<Kept>,
}

#[derive(Debug, Default)]
struct Kept {
    news: Vec<News<NodeAt>>,
    last: Option<Standing>,
}

/// How it stands since the last round.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Standing {
    pub verdict: Verdict<NodeId>,
    pub servers: BTreeMap<NodeId, Sign>,
}

impl Default for Board {
    fn default() -> Board {
        Board {
            network: Mutex::new(Network::NotKnown),
            kept: Mutex::default(),
        }
    }
}

impl Board {
    /// The program has asked the system about the network of this computer.
    pub fn set_network(&self, network: Network) {
        *held(&self.network) = network;
    }

    /// The news since the last call. A server that fell silent and came back in between is not in it.
    #[must_use]
    pub fn take_news(&self) -> Vec<News<NodeAt>> {
        std::mem::take(&mut held(&self.kept).news)
    }

    /// `None` before the first round.
    #[must_use]
    pub fn standing(&self) -> Option<Standing> {
        held(&self.kept).last.clone()
    }
}

impl Listener for Board {
    fn network(&self) -> Network {
        *held(&self.network)
    }

    fn looked(&self, round: Looked) {
        let Looked {
            servers,
            news,
            verdict,
        } = round;
        let mut kept = held(&self.kept);
        for one in news {
            let at = |id| servers.get(&id).map(|sign| sign.at);
            let one = match one {
                News::Silent(id, miss) => at(id).map(|at| News::Silent(at, miss)),
                News::Back(id) => at(id).map(News::Back),
                News::NobodyAnswers(miss) => Some(News::NobodyAnswers(miss)),
                News::SomebodyAnswers => Some(News::SomebodyAnswers),
            };
            // Each server in the news was asked in this round.
            let Some(one) = one else { continue };
            match kept.news.iter().position(|old| takes_back(&one, old)) {
                Some(place) => {
                    kept.news.remove(place);
                }
                None => kept.news.push(one),
            }
        }
        kept.last = Some(Standing { verdict, servers });
    }
}

impl NodeAt {
    /// The first digits of the id. They are enough for a person to tell the servers of a storage apart.
    #[must_use]
    pub fn short_id(&self) -> String {
        let mut id = self.id.to_string();
        id.truncate(12);
        id
    }
}

/// The boards of all the storages that a program uses, by the name of the storage. Two drives of one storage share one.
#[derive(Debug)]
pub struct Boards {
    network: Network,
    by_storage: BTreeMap<String, Arc<Board>>,
}

impl Default for Boards {
    fn default() -> Boards {
        Boards {
            network: Network::NotKnown,
            by_storage: BTreeMap::new(),
        }
    }
}

impl Boards {
    /// A new board for [`Client::watch`], when the client of this storage starts.
    pub fn open(&mut self, storage: &str) -> Arc<Board> {
        let board = Arc::new(Board::default());
        board.set_network(self.network);
        self.by_storage
            .insert(storage.to_string(), Arc::clone(&board));
        board
    }

    /// The client of this storage has ended, for example because its last drive was removed.
    pub fn close(&mut self, storage: &str) {
        self.by_storage.remove(storage);
    }

    /// The program has asked the system about the network of this computer.
    pub fn set_network(&mut self, network: Network) {
        self.network = network;
        for board in self.by_storage.values() {
            board.set_network(network);
        }
    }

    /// The news of every storage since the last call, each with the name of its storage.
    #[must_use]
    pub fn take_news(&self) -> Vec<(String, News<NodeAt>)> {
        let of_one = |(storage, board): (&String, &Arc<Board>)| {
            let news = board.take_news().into_iter();
            news.map(|news| (storage.clone(), news)).collect::<Vec<_>>()
        };
        self.by_storage.iter().flat_map(of_one).collect()
    }

    /// `None`: no client of this storage runs, or its first round is not over.
    #[must_use]
    pub fn standing(&self, storage: &str) -> Option<Standing> {
        self.by_storage.get(storage)?.standing()
    }

    /// Every storage whose first round is over.
    #[must_use]
    pub fn standings(&self) -> Vec<(&str, Standing)> {
        self.by_storage
            .iter()
            .filter_map(|(storage, board)| Some((storage.as_str(), board.standing()?)))
            .collect()
    }
}

/// Whether `new` says that `old` is over. A person who has heard neither needs neither.
fn takes_back(new: &News<NodeAt>, old: &News<NodeAt>) -> bool {
    match (new, old) {
        (News::Silent(new, _), News::Back(old)) | (News::Back(new), News::Silent(old, _)) => {
            new.id == old.id
        }
        (News::NobodyAnswers(_), News::SomebodyAnswers)
        | (News::SomebodyAnswers, News::NobodyAnswers(_)) => true,
        (
            News::Silent(..) | News::Back(_) | News::NobodyAnswers(_) | News::SomebodyAnswers,
            News::Silent(..) | News::Back(_) | News::NobodyAnswers(_) | News::SomebodyAnswers,
        ) => false,
    }
}

/// A task that ends by itself.
type Boxed<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Runs them all at the same time, until the last one has ended.
async fn all_of<T>(mut running: Vec<Boxed<'_, T>>) -> Vec<T> {
    let mut done = Vec::with_capacity(running.len());
    std::future::poll_fn(|context| {
        let mut place = 0;
        while let Some(one) = running.get_mut(place) {
            match one.as_mut().poll(context) {
                Poll::Ready(end) => {
                    done.push(end);
                    drop(running.swap_remove(place));
                }
                Poll::Pending => place += 1,
            }
        }
        if running.is_empty() {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
    done
}

/// The question whether somebody is there. The answer has the signed time too, and is over the bytes that are drawn here, so
/// it is not the one of yesterday.
pub(crate) fn ping() -> Result<Ping, NotDone> {
    let mut nonce = [0u8; TimeQuestion::LEN];
    OsRng.fill(&mut nonce).map_err(|_| unwritable())?;
    let nonce = TimeQuestion::from_bytes(nonce);
    Ok(Ping { nonce })
}

fn health_in(answer: &PingAnswer) -> Option<Claimed<Health>> {
    match &answer.says {
        NodeSays::Alive => None,
        NodeSays::Operator { health, .. } => Some(Claimed::new(*health)),
    }
}

/// What a missing connection says about the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    Heard(Heard),
    /// The other side ended the connection, before its proof or after it. That does not say who it was.
    Unclear,
}

fn shown(why: &NoLink) -> Shown {
    match why {
        // It had proved its key by then: only after that a server hears who we are.
        NoLink::Refused(_) | NoLink::NoCredential => Shown::Heard(Heard::Answer),
        NoLink::OtherNode | NoLink::NoProof(_) | NoLink::OtherVersion => {
            Shown::Heard(Heard::NoProof)
        }
        NoLink::TurnedAway(_) | NoLink::Ended => Shown::Unclear,
        // Whoever says "full" has proved nothing.
        NoLink::Silent | NoLink::Full => Shown::Heard(Heard::Nothing),
        NoLink::NoneKnown | NoLink::Network(_) | NoLink::BadAddress => {
            Shown::Heard(Heard::NotAsked)
        }
    }
}

impl Client {
    /// Tells `listener` about the servers, from now until the client stops. An app gives [`Pace::APP`].
    ///
    /// It never makes a person open a keychain or touch a key. As long as [`crate::Account::hello_needs`] says that one is needed, it
    /// asks over the connections that are there, and a few of the other servers as a stranger.
    pub fn watch(self: &Arc<Client>, pace: Pace, listener: Arc<dyn Listener>) {
        // The client holds its tasks. A task that held the client would keep it alive for ever.
        let client = Arc::downgrade(self);
        self.tasks.spawn(watching(client, pace, listener));
    }

    /// Asks each server of the storage once whether it is there, all at the same time. It ends when the last of them has
    /// answered, and at the latest after `longest` ([`Pace::round`]). Who has not answered by then is [`Heard::Nothing`].
    ///
    /// # Errors
    ///
    /// The client was stopped. That servers do not answer is no error here.
    pub async fn signs(
        &self,
        share: Share,
        longest: Duration,
    ) -> Result<BTreeMap<NodeId, Sign>, NotDone> {
        // The first server, the others, and a newer map: one step after the other.
        let step = longest / 3;
        self.until_stopped(Box::pin(async move {
            let mut left = share.of(self.nodes.servers().into_values().collect());
            let mut signs = BTreeMap::new();
            // The first one alone. The keychain may close at this very moment, and then the person is asked once and not once
            // for each server.
            if self.asking() == Asking::WithTheAccount && !left.is_empty() {
                let first = Box::pin(self.sign_within(step, left.remove(0), By::TheAccount));
                let sign = first.await?;
                signs.insert(sign.at.id, sign);
            }
            let others = self
                .by_whom(left)
                .into_iter()
                .map(|(server, by)| Box::pin(self.sign_within(step, server, by)) as Boxed<'_, _>);
            for asked in all_of(others.collect()).await {
                let sign: Sign = asked?;
                signs.insert(sign.at.id, sign);
            }
            self.forget_those_that_left(step, &mut signs).await;
            Ok(signs)
        }))
        .await
    }

    /// As whom this device asks now.
    fn asking(&self) -> Asking {
        match self.pool.account().map(|account| account.hello_needs()) {
            None => Asking::AsAStranger,
            Some(HelloNeeds::Nothing) => Asking::WithTheAccount,
            Some(HelloNeeds::APerson) => Asking::WithoutThePerson,
        }
    }

    /// Who asks each of these servers.
    fn by_whom(&self, servers: Vec<Vec<NodeAt>>) -> Vec<(Vec<NodeAt>, By)> {
        let asking = self.asking();
        let mut strangers = 0;
        let with_whom = |server: Vec<NodeAt>| {
            let by = match asking {
                Asking::WithTheAccount => By::TheAccount,
                Asking::AsAStranger => By::AStranger,
                Asking::WithoutThePerson => {
                    match server.iter().find_map(|at| self.pool.standing(at)) {
                        Some(link) => By::Link(link),
                        None if strangers < FEW => {
                            strangers += 1;
                            By::AStranger
                        }
                        None => By::Nobody,
                    }
                }
            };
            (server, by)
        };
        servers.into_iter().map(with_whom).collect()
    }

    /// A server that was taken out of the storage and switched off is not silent. This device may still have the map in
    /// which it stands, so it asks for a newer one as long as somebody does not answer.
    async fn forget_those_that_left(&self, step: Duration, signs: &mut BTreeMap<NodeId, Sign>) {
        let count = |heard| signs.values().filter(|sign| sign.heard == heard).count();
        let missing = count(Heard::Nothing) + count(Heard::NoProof);
        // Only a device that says who it is gets the map.
        let can_help = missing > 0 && count(Heard::Answer) > 0;
        if !can_help || self.asking() != Asking::WithTheAccount {
            return;
        }
        // Without a newer map the next round asks for it again.
        let fetched = tokio::time::timeout(step, Box::pin(self.fetch_map())).await;
        if matches!(fetched, Ok(Ok(_))) {
            let servers = self.nodes.servers();
            signs.retain(|id, _| servers.contains_key(id));
        }
    }

    /// Asks one server and waits no longer than this. A server that takes the connection and then hangs would hold up the
    /// whole round otherwise.
    async fn sign_within(
        &self,
        time: Duration,
        server: Vec<NodeAt>,
        by: By,
    ) -> Result<Sign, NotDone> {
        let at = *server.first().ok_or(NotDone::NoNode(NoLink::NoneKnown))?;
        let asked = tokio::time::timeout(time, Box::pin(self.told_by(server, by))).await;
        let Told { heard, health } = asked.unwrap_or(Ok(Told::only(Heard::Nothing)))?;
        Ok(Sign { at, heard, health })
    }

    /// Asks one server, at all of its addresses.
    async fn told_by(&self, server: Vec<NodeAt>, by: By) -> Result<Told, NotDone> {
        let ping = Sending::new(ping()?, Bytes::new()).ok_or_else(unwritable)?;
        match by {
            By::TheAccount => {}
            By::AStranger => return Ok(Told::only(self.proves_itself(server).await)),
            By::Link(link) => {
                return Ok(match self.told_over(&link, &ping).await {
                    Some(told) => told,
                    None => Told::only(self.proves_itself(server).await),
                });
            }
            By::Nobody => return Ok(Told::only(Heard::NotAsked)),
        }
        // Twice, because a connection that stood there may have ended without a word. The second one is new.
        for _ in 0..2 {
            let map = self.chart.has();
            let link = self
                .pool
                .link(server.clone(), self.limits.next, &self.nodes, map);
            let link = match Box::pin(link).await {
                Ok((_, link)) => link,
                Err((_, why)) => {
                    return Ok(Told::only(match shown(&why) {
                        Shown::Heard(heard) => heard,
                        Shown::Unclear => self.proves_itself(server).await,
                    }));
                }
            };
            self.chart.hear_of(link.node().to_ask_next().map);
            if let Some(told) = self.told_over(&link, &ping).await {
                return Ok(told);
            }
        }
        Ok(Told::only(Heard::Nothing))
    }

    /// Asks over a connection on which the server has proved its key. `None`: the connection has ended without a word, and that
    /// says nothing about the server.
    async fn told_over(&self, link: &Link, ping: &Sending<Ping>) -> Option<Told> {
        match link.ask(ping, self.limits.connect).await {
            Ok((Answered::Done(answer), _)) => Some(Told {
                heard: Heard::Answer,
                health: health_in(&answer),
            }),
            Ok((Answered::Refused(_), _)) => Some(Told::only(Heard::Answer)),
            Err(Broke::NotSent | Broke::Lost(Lost::Ended)) => None,
            Err(Broke::Lost(Lost::Late)) => Some(Told::only(Heard::Nothing)),
            // It said something.
            Err(Broke::Lost(
                Lost::Cut | Lost::Odd | Lost::TooLong | Lost::NotSaid | Lost::Earlier,
            )) => Some(Told::only(Heard::Answer)),
        }
    }

    /// Whether the server is there, for a device that does not say who it is.
    async fn proves_itself(&self, server: Vec<NodeAt>) -> Heard {
        match Box::pin(self.pool.stranger(server, &self.nodes)).await {
            Ok(_) => Heard::Answer,
            Err((_, why)) => match shown(&why) {
                Shown::Heard(heard) => heard,
                Shown::Unclear => Heard::Nothing,
            },
        }
    }
}

/// As whom this device asks in a round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asking {
    /// It says who it is. The connections stay, and the next rounds go over them.
    WithTheAccount,
    /// To say who it is, it would need a person now: to open the keychain, or to touch a key.
    WithoutThePerson,
    /// Nobody has signed in.
    AsAStranger,
}

/// Who asks one server.
enum By {
    TheAccount,
    /// The connection that is there.
    Link(Arc<Link>),
    /// On a new connection that ends right away. The server has to sign its proof for it.
    AStranger,
    Nobody,
}

/// What came of the question.
struct Told {
    heard: Heard,
    health: Option<Claimed<Health>>,
}

impl Told {
    const fn only(heard: Heard) -> Told {
        Told {
            heard,
            health: None,
        }
    }
}

async fn watching(client: Weak<Client>, pace: Pace, listener: Arc<dyn Listener>) {
    let share = Share::draw();
    let began = Instant::now();
    let mut watch = Watch::new(pace);
    loop {
        let now = Instant::now();
        let Some(client) = client.upgrade() else {
            return;
        };
        let asked = client.signs(share, pace.round).await;
        drop(client);
        let Ok(servers) = asked else {
            // The client was stopped.
            return;
        };
        let round = Round {
            at: now - began,
            network: listener.network(),
            servers: servers.iter().map(|(id, sign)| (*id, sign.heard)).collect(),
        };
        let news = watch.take(round);
        let verdict = watch.verdict();
        listener.looked(Looked {
            servers,
            news,
            verdict,
        });
        tokio::time::sleep_until(now + pace.every).await;
    }
}

#[cfg(test)]
#[path = "signs_test.rs"]
mod tests;

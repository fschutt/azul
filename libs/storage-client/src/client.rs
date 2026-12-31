//! The client itself: its start, its stop, and the way of one question.

use std::{
    collections::BTreeMap,
    fmt,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};

use azlin_cluster_map::open::Refused as NoMap;
use azlin_content::PackId;
use azlin_regbase::Exporter;
use azlin_seams::SpaceId;
use azlin_space_log::Waits;
use azlin_wire::{
    claimed::Claimed,
    ids::MapMark,
    question::Ask,
    refuse::{BadRequest, Leader, Refusal, WhyBad},
    verbs::{MapBody, MapGet},
};
use azul_crypto::rng::OsRng;
use bytes::Bytes;
use tokio::{
    runtime::Handle,
    sync::{watch, Semaphore},
};

use crate::{
    account::{Account, NoCredential, Says},
    chart::{nodes_of, Chart, NotKept},
    clock::Clock,
    disk::{Folder, Name, Trouble},
    fault::{Lost, NoLink, NotDone},
    link::{Broke, Link, Reply, Sending},
    node::{id_of, NodeAt, NodeId},
    nodes::{Nodes, Tour, Whom},
    pool::Pool,
    repeat::{At, Attempts, Next},
    settings::{BadLimit, ClientSettings, Limits},
    tasks::Tasks,
    tls::NoTls,
    turns::{held, Turns},
    uploads::Uploads,
};

/// A client of one storage. A program has one for each storage that it uses, and shares it between
/// its tasks in an `Arc`.
///
/// A call needs less than 256 KiB of the stack of the thread that waits for it, also in a debug build.
/// That is half of what a second thread has on macOS and iOS. About 130 KiB of it is the check of one
/// signature: that of a log entry is checked on the thread that waits, in a release build too. The
/// threads of the runtime need their ordinary size: they check the other signatures and make them.
pub struct Client {
    pub(crate) limits: Limits,
    pub(crate) tasks: Arc<Tasks>,
    pub(crate) pool: Pool,
    pub(crate) nodes: Nodes,
    pub(crate) chart: Chart,
    pub(crate) clock: Clock,
    /// For each space the entries that name a place which this device has not read yet, and since when it has them. In memory only: a
    /// program that is started again waits once more, ten minutes at most.
    pub(crate) waits: Mutex<BTreeMap<SpaceId, Waits>>,
    /// None after the stop, so that another client can open the folder.
    folder: Mutex<Option<Arc<Folder>>>,
    pub(crate) watcher: Option<Arc<dyn Uploads>>,
    /// How many packs may be on their way.
    pub(crate) slots: Semaphore,
    /// One upload at a time for each pack.
    pub(crate) packs: Turns<(SpaceId, PackId)>,
    /// One look at a time for each space, so that two answers are measured in the order in which
    /// they were given. Otherwise the older of the two would look like a server that went back.
    pub(crate) heads: Turns<SpaceId>,
    is_stopped: watch::Sender<bool>,
}

/// Why a client did not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoStart {
    Limit(BadLimit),
    /// The folder cannot be used: another program has it, or what lies in it cannot be read. A
    /// client that began anew there would believe an older state of the storage.
    Folder(Trouble),
    /// The map in the folder is not one of this storage, or it is newer than this program.
    Map(NoMap),
    Tls(NoTls),
    /// [`Client::start`] was called outside of a tokio runtime.
    NoRuntime,
}

impl fmt::Display for NoStart {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoStart::Limit(why) => why.fmt(out),
            NoStart::Folder(why) => why.fmt(out),
            NoStart::Map(why) => write!(out, "the kept list of the storage servers: {why}"),
            NoStart::Tls(why) => why.fmt(out),
            NoStart::NoRuntime => out.write_str("the storage client needs a tokio runtime"),
        }
    }
}

impl std::error::Error for NoStart {}

/// An answer, and the node that gave it.
pub(crate) struct Answer<A> {
    pub(crate) from: NodeId,
    pub(crate) said: Claimed<A>,
    pub(crate) body: Vec<u8>,
}

/// Why a question has no answer that its caller can use as it is.
pub(crate) enum Unanswered {
    /// It may have been done, and a repeat could do it twice: read first.
    Look(Lost),
    /// The node refused. The body is the head that won, or the refused refresh.
    Refused {
        why: Claimed<Refusal>,
        body: Vec<u8>,
        from: NodeId,
    },
    Over(NotDone),
}

impl From<NotDone> for Unanswered {
    fn from(why: NotDone) -> Unanswered {
        Unanswered::Over(why)
    }
}

impl Unanswered {
    /// For the callers that have no use for the difference.
    pub(crate) fn into_not_done(self) -> NotDone {
        match self {
            Unanswered::Look(lost) => NotDone::Unknown(lost),
            Unanswered::Refused { why, .. } => NotDone::Refused(why),
            Unanswered::Over(why) => why,
        }
    }
}

/// A question that is written for one connection alone. The value that it gets is known to the two ends of that connection only.
type Write<Q> = Arc<dyn Fn(&Exporter) -> Result<Sending<Q>, NoCredential> + Send + Sync>;

/// As whom a question is asked.
enum Asks<Q> {
    /// On the connection that the client shares between its questions, for the account of [`Client::sign_in`].
    AsOurselves(Sending<Q>),
    /// On a connection of its own that ends with the answer, and on which this device is a stranger. A new device has no credential yet,
    /// and one whose credential has run out is let in nowhere with it.
    AsStranger(Write<Q>),
    /// On a connection of its own too, with a credential that has just come and that nobody here has checked yet.
    WithANewOne(Write<Q>, Says),
}

/// Who asks for the map.
#[derive(Clone)]
enum MapFor {
    /// The account of [`Client::sign_in`], on the connection that is there anyway.
    Ourselves,
    /// See [`Client::bring_map_with`].
    WithANewOne(Says),
}

/// Where one round of attempts ends.
enum Stop {
    /// The nodes go by a newer map. The question goes on after it was fetched.
    NewMap {
        wait: Duration,
    },
    Unanswered(Unanswered),
}

impl From<NotDone> for Stop {
    fn from(why: NotDone) -> Stop {
        Stop::Unanswered(Unanswered::Over(why))
    }
}

impl From<NoLink> for Stop {
    fn from(why: NoLink) -> Stop {
        NotDone::NoNode(why).into()
    }
}

impl Client {
    /// Starts a client. It connects to nobody yet: the first question does.
    ///
    /// # Errors
    ///
    /// The settings cannot be used, or the folder cannot.
    pub async fn start(settings: ClientSettings) -> Result<Client, NoStart> {
        settings.limits.check().map_err(NoStart::Limit)?;
        let runtime = Handle::try_current().map_err(|_| NoStart::NoRuntime)?;
        let tasks = Arc::new(Tasks::new(runtime));
        let path = settings.folder.clone();
        let opened = tasks
            .blocking(move || {
                let folder = Folder::open(&path)?;
                let map = folder.read(Name::Map);
                Ok::<_, Trouble>((folder, map))
            })
            .await;
        // The set of tasks is new, so nobody has stopped it.
        let (folder, map) = opened
            .map_err(|_| NoStart::NoRuntime)?
            .map_err(NoStart::Folder)?;
        let pool = Pool::new(&settings, Arc::clone(&tasks)).map_err(NoStart::Tls)?;
        let kept = tasks
            .blocking(move || Chart::from_kept(settings.anchors, map))
            .await;
        let kept = kept.map_err(|_| NoStart::NoRuntime)?;
        let (chart, mapped) = kept.map_err(|why| match why {
            NotKept::Disk(why) => NoStart::Folder(why),
            NotKept::Map(why) => NoStart::Map(why),
        })?;
        let nodes = Nodes::new(settings.nodes);
        if let Some(mapped) = mapped {
            nodes.set_mapped(mapped);
        }
        Ok(Client {
            limits: settings.limits,
            tasks,
            pool,
            nodes,
            chart,
            clock: Clock::new(),
            waits: Mutex::default(),
            folder: Mutex::new(Some(Arc::new(folder))),
            watcher: settings.uploads,
            slots: Semaphore::new(settings.limits.uploads as usize),
            packs: Turns::new(),
            heads: Turns::new(),
            is_stopped: watch::Sender::new(false),
        })
    }

    /// Stops the client: every question ends with [`NotDone::Stopped`], the nodes hear a goodbye,
    /// and when this returns no task of the client runs any more and the folder is free. What was on
    /// its way goes on at the next start, from the journal.
    pub async fn stop(&self) {
        self.is_stopped.send_replace(true);
        self.pool.end().await;
        self.tasks.end().await;
        held(&self.folder).take();
    }

    /// From now on the client speaks for this account.
    pub fn sign_in(&self, account: Arc<dyn Account>) {
        self.clock.ask_again();
        self.pool.speak_for(Some(account));
    }

    /// From now on the client is a stranger again.
    pub fn sign_out(&self) {
        self.clock.ask_again();
        self.pool.speak_for(None);
    }

    /// The device has another network: a phone went from Wi-Fi to the mobile network. The questions
    /// that are on their way go out again on new connections, and do not wait for the old ones to
    /// time out.
    pub fn network_changed(&self) {
        self.pool.close_links();
    }

    /// Runs `work` until it is done or the client is stopped.
    ///
    /// The work comes in a box, and so does each step below it that has steps of its own. An `async`
    /// function holds every value that it needs until its end, and all that the functions hold for which
    /// it waits. Each call copies that onto the stack, in a debug build several times. Without the boxes
    /// one move of a head took 1 MiB of it. The thread may have 512 KiB, on macOS and iOS for example,
    /// and there the program ends without a word. `tests/stack.rs` holds the limit.
    pub(crate) async fn until_stopped<T>(
        &self,
        work: Pin<Box<impl Future<Output = Result<T, NotDone>> + Send>>,
    ) -> Result<T, NotDone> {
        let mut is_stopped = self.is_stopped.subscribe();
        tokio::select! {
            biased;
            _ = is_stopped.wait_for(|is| *is) => Err(NotDone::Stopped),
            done = work => done,
        }
    }

    /// Does something with the folder, on a thread that may wait for the disk.
    pub(crate) async fn on_disk<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Folder) -> T + Send + 'static,
    ) -> Result<T, NotDone> {
        let folder = held(&self.folder).clone().ok_or(NotDone::Stopped)?;
        self.tasks
            .blocking(move || work(&folder))
            .await
            .map_err(|_| NotDone::Stopped)
    }

    /// Asks a question of the storage, with every repeat that is allowed. `make` writes it for the
    /// map that counts at that moment: it is called again after a newer one has come. `length` is
    /// how many bytes the answer may have, for the time that it may take.
    pub(crate) async fn ask<Q>(
        &self,
        make: impl Fn(Option<MapMark>) -> Result<Q, NotDone> + Send + Sync,
        body: Bytes,
        length: u64,
        whom: Whom,
    ) -> Result<Answer<Q::Answer>, Unanswered>
    where
        Q: Ask + Send + Sync + 'static,
        Q::Answer: Send,
    {
        let mut attempts = Attempts::new(&self.limits);
        self.ask_with(&mut attempts, make, body, length, whom).await
    }

    /// Like [`Client::ask`], for a caller that asks the same thing several times and counts all of
    /// the attempts together.
    pub(crate) async fn ask_with<Q>(
        &self,
        attempts: &mut Attempts,
        make: impl Fn(Option<MapMark>) -> Result<Q, NotDone> + Send + Sync,
        body: Bytes,
        length: u64,
        whom: Whom,
    ) -> Result<Answer<Q::Answer>, Unanswered>
    where
        Q: Ask + Send + Sync + 'static,
        Q::Answer: Send,
    {
        let asked = Box::pin(self.ask_in_rounds(attempts, make, body, length, whom)).await;
        asked.map_err(|why| match why {
            // Between two attempts something else can fail, for example the way to a newer map. That
            // says nothing about an attempt that got lost before.
            Unanswered::Over(why) => Unanswered::Over(attempts.over(why)),
            why => why,
        })
    }

    async fn ask_in_rounds<Q>(
        &self,
        attempts: &mut Attempts,
        make: impl Fn(Option<MapMark>) -> Result<Q, NotDone> + Send + Sync,
        body: Bytes,
        length: u64,
        whom: Whom,
    ) -> Result<Answer<Q::Answer>, Unanswered>
    where
        Q: Ask + Send + Sync + 'static,
        Q::Answer: Send,
    {
        self.bring_map().await?;
        let time = self
            .limits
            .time_for(length.saturating_add(body.len() as u64));
        let mut tour = self.nodes.tour(whom, &mut OsRng).map_err(NotDone::NoNode)?;
        loop {
            let question = make(self.chart.mark())?;
            let sending = Sending::new(question, body.clone()).ok_or_else(unwritable)?;
            let asks = Asks::AsOurselves(sending.with_rows(length));
            match Box::pin(self.round(attempts, &asks, time, &mut tour)).await {
                Ok(answer) => return Ok(answer),
                Err(Stop::Unanswered(why)) => return Err(why),
                Err(Stop::NewMap { wait }) => {
                    tokio::time::sleep(wait).await;
                    Box::pin(self.fetch_map()).await?;
                    let went_on = self.nodes.go_on(&mut tour, At::AfterNewMap, &mut OsRng);
                    went_on.map_err(NotDone::NoNode)?;
                }
            }
        }
    }

    /// Asks a question as a stranger, with every repeat that is allowed. `write` makes it anew for each connection, on a thread that may
    /// wait for a keychain. `bytes` is how long it is, for the time that it may take.
    pub(crate) async fn ask_as_stranger<Q>(
        &self,
        write: impl Fn(&Exporter) -> Result<Sending<Q>, NoCredential> + Send + Sync + 'static,
        bytes: u64,
        whom: Whom,
    ) -> Result<Answer<Q::Answer>, Unanswered>
    where
        Q: Ask + Send + Sync + 'static,
        Q::Answer: Send,
    {
        let mut attempts = Attempts::new(&self.limits);
        let mut tour = self.nodes.tour(whom, &mut OsRng).map_err(NotDone::NoNode)?;
        let (asks, time) = (
            Asks::AsStranger(Arc::new(write)),
            self.limits.time_for(bytes),
        );
        match Box::pin(self.round(&mut attempts, &asks, time, &mut tour)).await {
            Ok(answer) => Ok(answer),
            Err(Stop::Unanswered(why)) => Err(why),
            // Such a question names no map, so no node may ask for a newer one.
            Err(Stop::NewMap { .. }) => Err(attempts.over(NotDone::NoAnswer(Lost::Odd)).into()),
        }
    }

    /// Asks one node after the other until one has answered, or until something else has to happen
    /// first.
    async fn round<Q: Ask + Send + Sync + 'static>(
        &self,
        attempts: &mut Attempts,
        asks: &Asks<Q>,
        time: Duration,
        tour: &mut Tour,
    ) -> Result<Answer<Q::Answer>, Stop>
    where
        Q::Answer: Send,
    {
        loop {
            let asked = match asks {
                Asks::AsOurselves(sending) => self.once(sending, tour, time).await,
                Asks::AsStranger(write) => {
                    Box::pin(self.once_alone(Arc::clone(write), None, tour, time)).await
                }
                Asks::WithANewOne(write, says) => {
                    let (write, says) = (Arc::clone(write), Some(Arc::clone(says)));
                    Box::pin(self.once_alone(write, says, tour, time)).await
                }
            };
            // The one that has answered, which need not be the first that was tried.
            let node = tour.node()?;
            let next = match asked {
                Ok((Ok(said), body)) => {
                    self.nodes.has_answered(node);
                    return Ok(Answer {
                        from: node.id,
                        said,
                        body,
                    });
                }
                Ok((Err(why), body)) => {
                    self.nodes.has_answered(node);
                    self.learn(why.to_ask_next());
                    self.pool.ends().hears(why.to_ask_next(), &body);
                    match attempts.refused(Q::VERB, why, &mut OsRng) {
                        Next::Over(NotDone::Refused(why)) => {
                            let from = node.id;
                            let refused = Unanswered::Refused { why, body, from };
                            return Err(Stop::Unanswered(refused));
                        }
                        next => next,
                    }
                }
                Err(NotAsked::NoLink(why)) => attempts.no_link(why, &mut OsRng),
                Err(NotAsked::Lost(lost)) => attempts.no_answer(Q::VERB, lost, &mut OsRng),
            };
            match next {
                Next::Again {
                    at: At::AfterNewMap,
                    wait,
                } => return Err(Stop::NewMap { wait }),
                Next::Again { at, wait } => {
                    tokio::time::sleep(wait).await;
                    self.nodes.go_on(tour, at, &mut OsRng)?;
                }
                Next::Look(lost) => return Err(Stop::Unanswered(Unanswered::Look(lost))),
                Next::Over(why) => return Err(why.into()),
            }
        }
    }

    async fn once<Q: Ask>(
        &self,
        sending: &Sending<Q>,
        tour: &mut Tour,
        time: Duration,
    ) -> Result<Reply<Q::Answer>, NotAsked> {
        let link = Box::pin(self.linked(tour)).await;
        Ok(link.map_err(NotAsked::NoLink)?.ask(sending, time).await?)
    }

    /// A connection to the next node of the tour, or to one that stands in for it, on which it knows who we are.
    pub(crate) async fn linked(&self, tour: &mut Tour) -> Result<Arc<Link>, NoLink> {
        let to = tour.from_here(&self.limits)?;
        let (wait, map) = (tour.wait(&self.limits), self.chart.has());
        let linked = Box::pin(self.pool.link(to, wait, &self.nodes, map)).await;
        let link = match linked {
            Ok((node, link)) => {
                tour.goes_to(&node);
                link
            }
            Err((node, why)) => {
                match (node, &why) {
                    // It has answered, so it had the question as far as the tour goes. It does not stand in
                    // for another one that takes longer: it would say the same again.
                    (Some(node), NoLink::Refused(_)) => tour.goes_to(&node),
                    (Some(node), _) => tour.is_at(&node),
                    (None, _) => {}
                }
                return Err(why);
            }
        };
        self.chart.hear_of(link.node().to_ask_next().map);
        Ok(link)
    }

    /// Asks one node on a connection of its own. `says` is who this device is on it, and `None` a stranger.
    async fn once_alone<Q: Ask + 'static>(
        &self,
        write: Write<Q>,
        says: Option<Says>,
        tour: &mut Tour,
        time: Duration,
    ) -> Result<Reply<Q::Answer>, NotAsked> {
        let to = tour.from_here(&self.limits).map_err(NotAsked::NoLink)?;
        let reached = Box::pin(self.pool.stranger(to, &self.nodes)).await;
        let (at, node) = reached.map_err(|(node, why)| {
            if let Some(node) = node {
                tour.is_at(&node);
            }
            NotAsked::NoLink(why)
        })?;
        tour.goes_to(&at);
        let map = self.chart.has();
        let link = match says {
            None => Box::pin(self.pool.greet(node, map, None)).await,
            Some(says) => Box::pin(self.pool.greet_with(node, map, says)).await,
        };
        let link = link.map_err(NotAsked::NoLink)?;
        self.chart.hear_of(link.node().to_ask_next().map);
        let exporter = Exporter::from_bytes(*link.exporter());
        let written = self.tasks.blocking(move || write(&exporter)).await;
        let no_link = NotAsked::NoLink;
        let sending = written
            .map_err(|_| no_link(NoLink::Ended))?
            .map_err(|NoCredential| no_link(NoLink::NoCredential))?;
        let answered = link.ask(&sending, time).await;
        // Before the next server is asked. Two such questions of one device at the same time would look like two devices with one key.
        link.close();
        Ok(answered?)
    }

    /// Takes over what a refusal says about the storage.
    pub(crate) fn learn(&self, why: &Refusal) {
        match why {
            Refusal::MapStale(why) => self.chart.hear_of(why.map),
            Refusal::Lagging(why) => self.nodes.leads(match why.leader {
                Leader::Node { node } => id_of(&node),
                Leader::Electing => None,
            }),
            // The other nodes that it names are nodes of the map, which the question goes to anyway.
            Refusal::Overloaded(_)
            | Refusal::Conflict(_)
            | Refusal::RetryAfter(_)
            | Refusal::NotReady(_)
            | Refusal::NotFound(_)
            | Refusal::Forbidden(_)
            | Refusal::UnsupportedVerb(_)
            | Refusal::BadRequest(_)
            | Refusal::NotSealed(_)
            | Refusal::Revoked(_)
            | Refusal::QuotaExceeded(_)
            | Refusal::Locked(_)
            | Refusal::ClientTooOld(_) => {}
        }
    }

    /// Fetches the map when there is none yet, or when a node has named a newer one. While there is
    /// one, a failure is no reason to ask nothing: a node that needs the newer one says so.
    pub(crate) async fn bring_map(&self) -> Result<(), NotDone> {
        // A stranger gets no map. He goes by the nodes of the settings.
        if self.pool.is_stranger() {
            return Ok(());
        }
        if !self.chart.wants_one() {
            return Ok(());
        }
        match Box::pin(self.fetch_map()).await {
            Err(_) if self.chart.mark().is_some() => {
                self.chart.is_newest();
                Ok(())
            }
            done => done,
        }
    }

    /// Fetches the map when there is none yet or a node has named a newer one, with a credential that the node `from` has just sent. The newest
    /// map says which keys may sign a credential, so it has to be here before this one counts. A stranger gets no map, and the old credential
    /// of this device has run out, or it never had one.
    ///
    /// Another node is asked before `from`. When it does not take the credential, there is no map, and the credential does not count.
    pub(crate) async fn bring_map_with(&self, says: Says, from: NodeId) -> Result<(), NotDone> {
        if !self.chart.wants_one() {
            return Ok(());
        }
        let (who, whom) = (MapFor::WithANewOne(says), Whom::LastThese(vec![from]));
        Box::pin(self.fetch_map_for(who, whom)).await
    }

    /// Fetches the newest map that a node has.
    pub(crate) async fn fetch_map(&self) -> Result<(), NotDone> {
        self.fetch_map_for(MapFor::Ourselves, Whom::Anybody).await
    }

    async fn fetch_map_for(&self, who: MapFor, whom: Whom) -> Result<(), NotDone> {
        let before = self.chart.mark();
        let _one = self.chart.fetching.lock().await;
        if self.chart.mark() != before {
            return Ok(());
        }
        let mut attempts = Attempts::new(&self.limits);
        let mut tour = self.nodes.tour(whom, &mut OsRng).map_err(NotDone::NoNode)?;
        // A node that sends a map that is no good is passed over, and its reason is kept.
        let mut last = None;
        for _ in 0..self.limits.attempts {
            let question = MapGet {
                has: self.chart.has(),
            };
            let sending = Sending::new(question, Bytes::new()).ok_or_else(unwritable)?;
            // The map of a large storage has a few MiB. It counts as one.
            let time = self.limits.time_for(1 << 20);
            let asks = match &who {
                MapFor::Ourselves => Asks::AsOurselves(sending),
                MapFor::WithANewOne(says) => {
                    let write: Write<MapGet> = Arc::new(move |_: &Exporter| Ok(sending.clone()));
                    Asks::WithANewOne(write, Arc::clone(says))
                }
            };
            let asked = Box::pin(self.round(&mut attempts, &asks, time, &mut tour)).await;
            let answer = match asked {
                Ok(answer) => answer,
                Err(Stop::Unanswered(why)) => return Err(last.unwrap_or(why.into_not_done())),
                // Nothing that a node may answer to this question.
                Err(Stop::NewMap { .. }) => return Err(NotDone::NoAnswer(Lost::Odd)),
            };
            match answer.said.to_ask_next().body {
                MapBody::Same | MapBody::Seeds if before.is_some() => {
                    self.chart.is_newest();
                    return Ok(());
                }
                // This device has no map at all, so that is no answer. The next node is asked.
                MapBody::Same | MapBody::Seeds => {}
                MapBody::Map => match self.take_map(answer.body).await? {
                    Ok(()) => return Ok(()),
                    Err(why @ NoMap::NewerThanThisProgram { .. }) => return Err(NotDone::Map(why)),
                    Err(why) => last = Some(NotDone::Map(why)),
                },
            }
            self.nodes
                .go_on(&mut tour, At::Other, &mut OsRng)
                .map_err(NotDone::NoNode)?;
        }
        Err(last.unwrap_or(NotDone::NoMapYet))
    }

    /// Checks a map, writes it down, and goes by it from then on.
    async fn take_map(&self, bytes: Vec<u8>) -> Result<Result<(), NoMap>, NotDone> {
        let check = self.chart.opener();
        let work = move |folder: &Folder| {
            let opened = check(&bytes)?;
            Ok::<_, NoMap>(folder.write(Name::Map, &bytes).map(|()| opened))
        };
        let opened = match self.on_disk(work).await? {
            Ok(written) => written?,
            Err(why) => return Ok(Err(why)),
        };
        self.chart.take(&opened);
        self.nodes.set_mapped(nodes_of(&opened));
        Ok(Ok(()))
    }
}

/// Why one attempt has no answer.
enum NotAsked {
    /// It never left this device.
    NoLink(NoLink),
    Lost(Lost),
}

impl From<Broke> for NotAsked {
    fn from(why: Broke) -> NotAsked {
        match why {
            Broke::NotSent => NotAsked::NoLink(NoLink::Ended),
            Broke::Lost(lost) => NotAsked::Lost(lost),
        }
    }
}

/// A question whose fields contradict each other never leaves. A node would refuse it with the same
/// word.
pub(crate) fn unwritable() -> NotDone {
    let why = WhyBad::NotAllowed;
    NotDone::Refused(Claimed::of(BadRequest { why }.into()))
}

/// A client that was not stopped ends its tasks all the same, without a goodbye to the nodes.
impl Drop for Client {
    fn drop(&mut self) {
        self.tasks.abandon();
    }
}

const _: fn() = || {
    // An app shares its client between tasks.
    fn is_shared<T: Send + Sync>() {}
    is_shared::<Client>();
};

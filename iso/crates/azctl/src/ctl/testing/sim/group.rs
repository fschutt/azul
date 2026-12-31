//! A metadata group whose leader changes, for the simulations of what devices see ([`super::site`]).
//!
//! The servers here agree as Raft lets them: a server leads for a term, everybody has at most one vote in a term, and an entry
//! counts when a majority has it in its log. An entry that only a minority has is taken out again when another server leads.
//! That is the case that the simulation is for, because the server that took the entry cannot tell what became of it.
//!
//! What is real: [`propose`], the way of an entry to whoever leads, with its tries and with what the caller hears; the leader's
//! check of an entry ([`seal_entry`]); and `meta.db`, of which each server has its own. What is not: the messages between the
//! servers, openraft and its files on the disk, and the way of a read to the leader. [`Seat::read`] has the tries of the node and
//! asks the others before it reads, but it is written for the simulation: a fault in the node's own way is not found here.
//!
//! The time is the one of a tokio runtime whose clock stands still until everybody waits, and every number comes from the seed.
//! So one seed is one course of events, on every computer.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use azinit::s3d::cluster::ClusterError;
use azinit::s3d::meta::db::MetaDb;
use azinit::s3d::meta::registry::SqlRegistry;
use azinit::s3d::propose::{self, propose};
use azinit::s3d::raft::ProposeError;
use azinit::s3d::{seal_entry, LeaderView, NodeError, SealRefusal};
use azlin_proto::control::ControlSnapshot;
use azlin_proto::raft::{RaftRequest, RaftResponse, Sure};
use azlin_proto::rpc::ProposeReply;
use azlin_registry::rows::AccountRow;
use azlin_registry::{Change, RegistryStore as _};
use tokio::time::Instant;

use super::Rng;

/// The time at which every simulation begins, in seconds since 1970.
pub(super) const NOW: u64 = 1_800_000_000;

/// How long a leader waits until its entry counts. After that nobody knows what becomes of it.
const PATIENCE: Duration = Duration::from_secs(10);
/// How often a leader says that it is there.
const HEARTBEAT_MS: u64 = 50;
/// How long a server hears from no leader before it stands for election, at least and at most.
const SILENCE_MS: (u64, u64) = (300, 700);
/// How long a message is on its way at most.
const WAY_MS: u64 = 15;
/// How long a leader needs at most between the check of an entry and its log.
const CHECK_TO_LOG_MS: u64 = 5;
/// How often somebody who waits looks again.
const LOOK: Duration = Duration::from_millis(5);
/// How many tries a read has, as in the node.
const READ_TRIES: u32 = 4;

/// How many servers have to have an entry before it counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Counts {
    /// More than half of all, as it has to be.
    WithMostOfAll,
    /// One is enough. No group is like that: the tests show with it that the checks of the simulation find what is wrong.
    #[cfg(test)]
    WithOne,
}

/// Whether a message came to the other side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(super) enum Way {
    Arrived,
    Lost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Leads,
    /// The leader that it last heard of. `None`: it has heard of none in this term.
    Follows(Option<u64>),
}

#[derive(Debug, Clone)]
struct Logged {
    term: u64,
    leader: u64,
    request: RaftRequest,
}

struct Server {
    term: u64,
    role: Role,
    /// Shared with the messages that carry it: a leader sends the whole log each time.
    log: Vec<Arc<Logged>>,
    /// So many entries from the beginning of the log count.
    counted: usize,
    /// What `meta.db` said to each entry that it has applied.
    answers: Vec<RaftResponse>,
    db: MetaDb,
    heard: Instant,
    /// How long it waits for a leader this time.
    silence: Duration,
    /// How many entries of the log each server has, as far as this one knows while it leads.
    matched: Vec<usize>,
}

/// What a leader sends.
struct Sent {
    term: u64,
    leader: u64,
    log: Vec<Arc<Logged>>,
    counted: usize,
}

/// What a server says to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Took {
    /// It has so many entries of the leader now.
    Entries(usize),
    /// It knows a newer term, so the sender does not lead any more.
    Newer(u64),
}

struct World {
    servers: Vec<Server>,
    /// The part of the network that each server is in. Two servers reach each other when it is the same one.
    parts: Vec<u64>,
    /// Until then many answers get lost on their way back.
    noise: Instant,
    rng: Rng,
    /// What happened, in its order.
    story: Vec<String>,
    problems: Vec<String>,
    leaders: u64,
    /// How many entries were taken out of a log again.
    taken_back: u64,
}

pub(super) struct Group {
    world: Mutex<World>,
    /// The rows of the control database. It has none: an account of this protocol stands in the registry of each server.
    rows: ControlSnapshot,
    counts: Counts,
    began: Instant,
}

/// The group as one of its servers sees it.
pub(super) struct Seat {
    pub(super) group: Arc<Group>,
    /// The number of the server. The first one is 1.
    pub(super) me: u64,
}

fn at(server: u64) -> usize {
    usize::try_from(server).expect("a number of a server") - 1
}

impl Server {
    fn last(&self) -> (u64, usize) {
        (
            self.log.last().map_or(0, |entry| entry.term),
            self.log.len(),
        )
    }

    /// The term that it leads in.
    fn leads(&self) -> Result<u64, ProposeError> {
        match self.role {
            Role::Leads => Ok(self.term),
            Role::Follows(leader) => Err(ProposeError::NotLeader(leader)),
        }
    }

    fn follows(&mut self, term: u64, leader: Option<u64>) {
        self.term = term;
        self.role = Role::Follows(leader);
    }

    fn apply(&mut self, problems: &mut Vec<String>, me: u64) {
        while self.answers.len() < self.counted {
            let index = self.answers.len() as u64 + 1;
            let entry = &self.log[self.answers.len()];
            let tx = self.db.conn.transaction().expect("a transaction");
            let checker = &self.db.checker;
            let said =
                MetaDb::apply_logged(&tx, index, Some(entry.leader), &entry.request, checker);
            let said = said.unwrap_or_else(|why| RaftResponse::Error(why.to_string()));
            tx.commit().expect("a commit");
            if let RaftResponse::Error(why) = &said {
                problems.push(format!("server {me}, entry {index}: {why}"));
            }
            self.answers.push(said);
        }
    }

    /// Takes the log of a leader. An entry that the leader does not have goes when the leader has another one in its place.
    fn take(&mut self, me: u64, sent: &Sent, now: Instant, world: &mut Told<'_>) -> Took {
        if sent.term < self.term {
            return Took::Newer(self.term);
        }
        self.follows(sent.term, Some(sent.leader));
        self.heard = now;
        let same = self.log.iter().zip(&sent.log);
        let same = same.take_while(|(mine, his)| mine.term == his.term).count();
        if same < sent.log.len() {
            if same < self.counted {
                let why = format!(
                    "server {me} has another entry {} than the leader, and it counted",
                    same + 1
                );
                if !world.problems.contains(&why) {
                    world.problems.push(why);
                }
                return Took::Entries(same);
            }
            *world.taken_back += (self.log.len() - same) as u64;
            self.log.truncate(same);
            self.log.extend_from_slice(&sent.log[same..]);
        }
        self.counted = self.counted.max(sent.counted);
        self.apply(world.problems, me);
        Took::Entries(sent.log.len())
    }
}

/// What a step of one server writes down for all.
struct Told<'a> {
    problems: &'a mut Vec<String>,
    taken_back: &'a mut u64,
}

impl Group {
    /// Servers that have heard of no leader yet, and that have all read of these accounts. [`Group::live`] has to run beside them.
    pub(super) fn new(
        servers: u64,
        seed: u64,
        counts: Counts,
        accounts: Vec<AccountRow>,
    ) -> Arc<Group> {
        let accounts: Vec<Change> = accounts.into_iter().map(Change::PutAccount).collect();
        let knows_them = || {
            let db = MetaDb::open_memory().expect("a database in memory");
            let written = SqlRegistry::new(&db.conn).commit(&accounts);
            written.expect("the rows of the accounts");
            db
        };
        let began = Instant::now();
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let (least, most) = SILENCE_MS;
        let server = |_| Server {
            term: 0,
            role: Role::Follows(None),
            log: Vec::new(),
            counted: 0,
            answers: Vec::new(),
            db: knows_them(),
            heard: began,
            silence: Duration::from_millis(least + rng.below(most - least)),
            matched: vec![0; at(servers) + 1],
        };
        let servers: Vec<Server> = (1..=servers).map(server).collect();
        Arc::new(Group {
            world: Mutex::new(World {
                parts: vec![0; servers.len()],
                servers,
                noise: began,
                rng,
                story: Vec::new(),
                problems: Vec::new(),
                leaders: 0,
                taken_back: 0,
            }),
            rows: ControlSnapshot::default(),
            counts,
            began,
        })
    }

    fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().expect("nobody panicked with the world")
    }

    /// Milliseconds since the beginning.
    pub(super) fn time(&self) -> u64 {
        u64::try_from(self.began.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// The clock of the servers, in seconds since 1970.
    pub(super) fn now(&self) -> u64 {
        NOW + self.time() / 1_000
    }

    pub(super) fn note(&self, what: &str) {
        let line = format!("{:>6} {what}", self.time());
        self.world().story.push(line);
    }

    pub(super) fn below(&self, most: u64) -> u64 {
        self.world().rng.below(most)
    }

    /// A number that no other has, for an upload or for an entry.
    pub(super) fn id(&self) -> [u8; 16] {
        let (one, two) = (self.below(u64::MAX), self.below(u64::MAX));
        (u128::from(one) << 64 | u128::from(two)).to_be_bytes()
    }

    pub(super) fn size(&self) -> u64 {
        self.world().servers.len() as u64
    }

    /// From now on two servers reach each other when their numbers in `parts` are the same.
    pub(super) fn cut(&self, parts: Vec<u64>) {
        self.note(&format!("the network: {parts:?}"));
        self.world().parts = parts;
    }

    pub(super) fn whole(&self) {
        let all = vec![0; self.world().servers.len()];
        self.cut(all);
    }

    /// For so long many answers get lost.
    pub(super) fn noise(&self, long: Duration) {
        self.note(&format!("answers get lost for {long:?}"));
        self.world().noise = Instant::now() + long;
    }

    /// Whether an answer that is on its way back gets lost, although nobody is cut off.
    pub(super) fn swallows(&self) -> bool {
        let mut world = self.world();
        Instant::now() < world.noise && world.rng.below(2) == 0
    }

    /// The server that leads in the newest term.
    pub(super) fn leads_now(&self) -> Option<u64> {
        let world = self.world();
        let servers = (1..).zip(&world.servers);
        let leaders = servers.filter(|(_, server)| server.role == Role::Leads);
        leaders
            .max_by_key(|(_, server)| server.term)
            .map(|(number, _)| number)
    }

    pub(super) fn leaders(&self) -> u64 {
        self.world().leaders
    }

    pub(super) fn taken_back(&self) -> u64 {
        self.world().taken_back
    }

    pub(super) fn story(&self) -> Vec<String> {
        self.world().story.clone()
    }

    pub(super) fn problems(&self) -> Vec<String> {
        self.world().problems.clone()
    }

    /// What one server has in its own `meta.db`.
    pub(super) fn has<T>(&self, server: u64, read: impl FnOnce(&MetaDb) -> T) -> T {
        read(&self.world().servers[at(server)].db)
    }

    /// Whether so many servers are enough for an entry to count.
    fn enough(&self, servers: usize, of: usize) -> bool {
        match self.counts {
            Counts::WithMostOfAll => servers * 2 > of,
            #[cfg(test)]
            Counts::WithOne => servers > 0,
        }
    }

    /// The heartbeats and the elections. It never ends.
    pub(super) async fn live(self: Arc<Group>) {
        let hearts = (1..=self.size()).map(|me| self.heart(me));
        futures::future::join_all(hearts).await;
    }

    async fn heart(&self, me: u64) {
        loop {
            let wait = HEARTBEAT_MS + self.below(HEARTBEAT_MS / 2);
            tokio::time::sleep(Duration::from_millis(wait)).await;
            self.beat(me).await;
        }
    }

    async fn beat(&self, me: u64) {
        let (role, term) = {
            let world = self.world();
            let server = &world.servers[at(me)];
            match server.role {
                Role::Follows(_) if server.heard.elapsed() < server.silence => return,
                role => (role, server.term),
            }
        };
        match role {
            Role::Leads => {
                self.spread(me, term).await;
            }
            Role::Follows(_) => self.stands(me),
        }
    }

    /// A server that has heard of no leader for too long asks the others that it reaches for their votes. It gets the one of each
    /// server that has not voted in this term and has no newer entry than itself.
    fn stands(&self, me: u64) {
        let mut world = self.world();
        let World {
            servers,
            parts,
            rng,
            leaders,
            ..
        } = &mut *world;
        let term = servers[at(me)].term + 1;
        let mine = servers[at(me)].last();
        let mut votes = 0;
        for (number, server) in (1..).zip(servers.iter_mut()) {
            if parts[at(number)] != parts[at(me)] || server.term >= term {
                continue;
            }
            // whoever hears of a newer term has no leader until it hears of one
            server.follows(term, None);
            if server.last() <= mine {
                votes += 1;
                // it gives the one that it voted for time to begin
                server.heard = Instant::now();
            }
        }
        let (least, most) = SILENCE_MS;
        let size = servers.len();
        let candidate = &mut servers[at(me)];
        candidate.heard = Instant::now();
        candidate.silence = Duration::from_millis(least + rng.below(most - least));
        if votes * 2 <= size {
            return;
        }
        candidate.role = Role::Leads;
        // an entry of an earlier term counts only together with one of its own
        let request = RaftRequest::Noop;
        candidate.log.push(Arc::new(Logged {
            term,
            leader: me,
            request,
        }));
        candidate.matched = vec![0; size];
        *leaders += 1;
        drop(world);
        self.note(&format!("server {me} leads in term {term}"));
        self.counts_now(me);
    }

    /// A message from one server to another.
    pub(super) async fn way(&self, from: u64, to: u64) -> Way {
        let long = 1 + self.below(WAY_MS);
        tokio::time::sleep(Duration::from_millis(long)).await;
        let world = self.world();
        if world.parts[at(from)] == world.parts[at(to)] {
            Way::Arrived
        } else {
            Way::Lost
        }
    }

    /// Sends the log of the leader of a term to all others, and says how many servers follow it now, itself among them.
    async fn spread(&self, leader: u64, term: u64) -> usize {
        let others = (1..=self.size()).filter(|&other| other != leader);
        let all = others.map(|other| self.send(leader, term, other));
        let follow = futures::future::join_all(all).await;
        1 + follow.into_iter().filter(|follows| *follows).count()
    }

    /// Whether the other server has taken the log and follows.
    ///
    /// A server that led in `term` and lost its place meanwhile sends no log. It knows the newer term by now, and with that number
    /// on its old log there would be two leaders in one term.
    async fn send(&self, leader: u64, term: u64, other: u64) -> bool {
        let sent = {
            let world = self.world();
            let server = &world.servers[at(leader)];
            if server.role != Role::Leads || server.term != term {
                return false;
            }
            Sent {
                term,
                leader,
                log: server.log.clone(),
                counted: server.counted,
            }
        };
        if self.way(leader, other).await == Way::Lost {
            return false;
        }
        let took = {
            let mut world = self.world();
            let World {
                servers,
                problems,
                taken_back,
                ..
            } = &mut *world;
            let mut told = Told {
                problems,
                taken_back,
            };
            servers[at(other)].take(other, &sent, Instant::now(), &mut told)
        };
        if self.way(other, leader).await == Way::Lost {
            return false;
        }
        let mut world = self.world();
        let server = &mut world.servers[at(leader)];
        match took {
            Took::Newer(newer) => {
                if newer > server.term {
                    server.follows(newer, None);
                }
                false
            }
            Took::Entries(has) => {
                let still = server.role == Role::Leads && server.term == term;
                if still {
                    let matched = &mut server.matched[at(other)];
                    *matched = has.max(*matched);
                }
                drop(world);
                if still {
                    self.counts_now(leader);
                }
                still
            }
        }
    }

    /// The entries that enough servers have count from now on.
    fn counts_now(&self, leader: u64) {
        let mut world = self.world();
        let World {
            servers, problems, ..
        } = &mut *world;
        let size = servers.len();
        let server = &mut servers[at(leader)];
        let whole = server.log.len();
        server.matched[at(leader)] = whole;
        let have = |entries: usize| server.matched.iter().filter(|has| **has >= entries).count();
        let far = (server.counted + 1..=whole)
            .rev()
            .find(|&n| self.enough(have(n), size));
        let Some(far) = far else {
            return;
        };
        if server.log[far - 1].term == server.term {
            server.counted = far;
            server.apply(problems, leader);
        }
    }

    /// Reads at a leader. It asks the others first whether it still leads, so nobody gets an old state from a server that was cut
    /// off.
    async fn read_here<T: Send>(
        &self,
        me: u64,
        read: &(impl Fn(&MetaDb) -> T + Sync),
    ) -> Result<T, NotRead> {
        let term = {
            let world = self.world();
            let server = &world.servers[at(me)];
            match server.role {
                Role::Leads => server.term,
                Role::Follows(_) => return Err(NotRead::NotLeader),
            }
        };
        let end = Instant::now() + Duration::from_secs(1);
        loop {
            let follow = self.spread(me, term).await;
            {
                let world = self.world();
                let server = &world.servers[at(me)];
                if server.role != Role::Leads || server.term != term {
                    return Err(NotRead::NotLeader);
                }
                let last = server.counted.checked_sub(1);
                let own = last.map(|last| server.log[last].term);
                if self.enough(follow, world.servers.len()) && own == Some(term) {
                    return Ok(read(&server.db));
                }
            }
            if Instant::now() >= end {
                return Err(NotRead::Alone);
            }
            tokio::time::sleep(LOOK).await;
        }
    }
}

/// Why a server that was asked as the leader did not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NotRead {
    NotLeader,
    /// Too few of the others say that it leads.
    Alone,
}

impl Seat {
    fn no_leader(why: &str) -> NodeError {
        NodeError::Unavailable(format!("no majority: {why} (simulation)"))
    }

    /// Asks the leader, wherever it is, as the node does it for a row.
    pub(super) async fn read<T: Send>(
        &self,
        read: impl Fn(&MetaDb) -> T + Send + Sync,
    ) -> Result<T, NodeError> {
        let group = &self.group;
        let mut wait = Duration::from_secs(3);
        for attempt in 0..READ_TRIES {
            tokio::time::sleep(Duration::from_millis(200 * u64::from(attempt))).await;
            let Some(leader) = propose::Group::leader(self, &mut wait).await else {
                continue;
            };
            if leader != self.me && group.way(self.me, leader).await == Way::Lost {
                continue;
            }
            let read = match group.read_here(leader, &read).await {
                Ok(read) => read,
                Err(NotRead::NotLeader) => continue,
                Err(NotRead::Alone) => return Err(Seat::no_leader("it is alone")),
            };
            if leader == self.me || group.way(leader, self.me).await == Way::Arrived {
                return Ok(read);
            }
        }
        Err(Seat::no_leader("nobody answers"))
    }

    /// What this server has read so far. It can be behind the leader, as in the node.
    pub(super) fn own_copy<T>(&self, read: impl FnOnce(&MetaDb) -> T) -> T {
        let world = self.group.world();
        read(&world.servers[at(self.me)].db)
    }

    /// Brings an entry into the log, in the way of the node.
    pub(super) async fn propose(&self, request: RaftRequest) -> Result<RaftResponse, NodeError> {
        propose(self, &request, self.group.id()).await
    }

    /// The entry as it stands in the log of the leader. `from` is the server that got it.
    fn sealed(
        &self,
        server: &Server,
        entry: &RaftRequest,
        from: u64,
        id: [u8; 16],
    ) -> Result<RaftRequest, ProposeError> {
        let mut entry = entry.clone();
        if let Some((_, _, proof)) = entry.proof_mut() {
            // the pieces of an object are not part of this simulation: all of them are on their disks
            proof.receipts = Vec::new();
            proof.checked = true;
        }
        let view = LeaderView {
            db: &server.db,
            snap: &self.group.rows,
            frozen_bytes: &HashMap::new(),
            now: i64::try_from(self.group.now()).unwrap_or(i64::MAX),
            // all servers here read one clock
            sure: Sure::Agreed,
            me: self.me,
            group_speaks_6: true,
        };
        seal_entry(&view, entry, from, Some(id)).map_err(|why| match why {
            SealRefusal::UnknownBucket(why) | SealRefusal::Refused(why) => {
                ProposeError::NotProposed(why)
            }
            SealRefusal::Failed(why) => ProposeError::Fatal(why),
        })
    }

    /// Puts an entry into the log of this server, if it leads, and waits until it counts.
    ///
    /// Between the check of the entry and the log some milliseconds go by, as in the node. Meanwhile other entries can count, and
    /// another server can lead: then the entry was checked against what is not so any more.
    async fn log(
        &self,
        entry: &RaftRequest,
        from: u64,
        id: [u8; 16],
    ) -> Result<RaftResponse, ProposeError> {
        let request = {
            let world = self.group.world();
            let server = &world.servers[at(self.me)];
            server.leads()?;
            self.sealed(server, entry, from, id)?
        };
        let long = self.group.below(CHECK_TO_LOG_MS + 1);
        tokio::time::sleep(Duration::from_millis(long)).await;
        let (term, index) = {
            let mut world = self.group.world();
            let server = &mut world.servers[at(self.me)];
            let term = server.leads()?;
            server.log.push(Arc::new(Logged {
                term,
                leader: self.me,
                request,
            }));
            (term, server.log.len())
        };
        self.group.counts_now(self.me);
        self.group.spread(self.me, term).await;
        let end = Instant::now() + PATIENCE;
        loop {
            {
                let world = self.group.world();
                let server = &world.servers[at(self.me)];
                match server.role {
                    Role::Leads if server.term == term => {}
                    // It has forgotten who waits for which entry. The entry can be in the logs of others.
                    Role::Leads => return Err(ProposeError::NotLeader(None)),
                    Role::Follows(leader) => return Err(ProposeError::NotLeader(leader)),
                }
                if let Some(said) = server.answers.get(index - 1) {
                    return Ok(said.clone());
                }
            }
            if Instant::now() >= end {
                return Err(ProposeError::MaybeApplied(
                    "no answer (simulation)".to_string(),
                ));
            }
            tokio::time::sleep(LOOK).await;
        }
    }
}

impl propose::Group for Seat {
    fn me(&self) -> u64 {
        self.me
    }

    async fn leader(&self, wait: &mut Duration) -> Option<u64> {
        loop {
            match self.group.world().servers[at(self.me)].role {
                Role::Leads => return Some(self.me),
                Role::Follows(Some(leader)) => return Some(leader),
                Role::Follows(None) => {}
            }
            let look = LOOK.min(*wait);
            if look.is_zero() {
                return None;
            }
            tokio::time::sleep(look).await;
            *wait -= look;
        }
    }

    async fn here(&self, entry: &RaftRequest, id: [u8; 16]) -> Result<RaftResponse, ProposeError> {
        self.log(entry, self.me, id).await
    }

    async fn there(
        &self,
        leader: u64,
        entry: &RaftRequest,
        id: [u8; 16],
    ) -> Result<ProposeReply, ClusterError> {
        let group = &self.group;
        if group.way(self.me, leader).await == Way::Lost {
            return Err(if group.below(2) == 0 {
                ClusterError::Unsent("cut off (simulation)".to_string())
            } else {
                // the bytes went out, and whether they came nobody says
                ClusterError::Unreachable("cut off (simulation)".to_string())
            });
        }
        let there = Seat {
            group: Arc::clone(group),
            me: leader,
        };
        let said = there.log(entry, self.me, id).await;
        if group.way(leader, self.me).await == Way::Lost || group.swallows() {
            return Err(ClusterError::Timeout("no answer (simulation)".to_string()));
        }
        Ok(match said {
            Ok(said) => ProposeReply::Applied(said),
            Err(ProposeError::NotLeader(leader)) => ProposeReply::NotLeader { leader },
            Err(ProposeError::NotProposed(why)) => ProposeReply::Unavailable(why),
            Err(ProposeError::MaybeApplied(why)) => ProposeReply::MaybeApplied(why),
            Err(ProposeError::Fatal(why)) => ProposeReply::Error(why),
        })
    }
}

#[cfg(test)]
#[path = "group_test.rs"]
mod tests;

//! The backend that chooses among backends. One thread looks at the servers once a second and reads the topology file again;
//! a statement asks [`pick`] and runs on the server it names.

use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex, MutexGuard, PoisonError, RwLock, Weak,
    },
    thread,
    time::{Duration, Instant},
};

use azdrive_cli::tools::perm;
use serde_json::{json, Value as Json};

use super::{
    config::{bucket_of, Kind, Node, Role, Topology},
    position::Position,
    pick::{pick, Ask, Floor, Nowhere, Seen},
    probe::{self, Flavor, History},
};
use crate::{
    relay::backend::{BackendKind, BindValue, ExecCtx, Part, QueryResult, RelayError, SqlBackend},
    sqlgate::{allowlist, normalize::Value as SqlValue},
};

/// The file in the relay folder that holds the last looks at the servers, for `azproxy relay nodes`.
pub const NODES_FILE: &str = "nodes.json";
/// The seconds that [`NODES_FILE`] counts as now.
pub const NODES_FRESH_SECONDS: u64 = 15;
/// The most visitors whose last write is kept. Past it one mark for each shard counts for everybody.
const MOST_FLOORS: usize = 50_000;
/// How often a read is tried on another server after one went away.
const READ_TRIES: usize = 3;
/// How often a write that lost a conflict in a cluster is tried again.
const CONFLICT_TRIES: usize = 3;

/// What a connection is for: the statements of the visitors, or the looks at the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    Statements,
    Probe,
    /// A switch of the primary: closing a server waits for the writes that run on it.
    Switch,
}

/// Opens a server of the topology.
pub type Connect = Box<dyn Fn(&Node, Use) -> Result<Arc<dyn SqlBackend>, RelayError> + Send + Sync>;

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The number of an error of MySQL or MariaDB (`MySQL error 1213: ...`).
#[must_use]
pub fn mysql_code(error: &RelayError) -> Option<u16> {
    let RelayError::Backend(text) = error else { return None };
    let digits: String = text.strip_prefix("MySQL error ")?.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// Whether the wire to the server broke: the server is not used until a look finds it again. A statement that took too long says nothing about the server.
fn wire_broke(error: &RelayError) -> bool {
    matches!(error, RelayError::Io(_) | RelayError::Tls(_))
}

/// Whether the cluster took nothing of the statement: it lost against another one (1213, and 3101 and 1180 in a MySQL group), or the server was not ready (1047).
fn was_rolled_back(error: &RelayError) -> bool {
    matches!(mysql_code(error), Some(1213 | 3101 | 1180 | 1047))
}

/// Whether the statement is one change that runs whole or not at all. A procedure can have committed its first step before the second one fails.
fn is_one_change(template: &str) -> bool {
    let first = template.split(|c: char| !c.is_ascii_alphabetic()).find(|word| !word.is_empty()).unwrap_or("");
    ["INSERT", "UPDATE", "DELETE", "REPLACE"].iter().any(|word| first.eq_ignore_ascii_case(word))
}

/// A shard key in the one form that is hashed. The database compares values and not bytes: for a column of numbers `05` is 5, and for most
/// columns of text `Acme` is `acme`. So letters become small, and a key that has another spelling of the same value is refused.
fn plain_key(text: &[u8]) -> Option<Vec<u8>> {
    let is_plain = !text.is_empty() && text.len() <= 128 && text.iter().all(|b| b.is_ascii_alphanumeric() || b"-_.:@".contains(b));
    let digits = text.strip_prefix(b"-").unwrap_or(text);
    let is_number = !digits.is_empty() && digits.iter().all(u8::is_ascii_digit);
    // `5.0` and `5e0` are 5 for a column of numbers.
    let looks_like_a_number = text.iter().any(u8::is_ascii_digit) && std::str::from_utf8(text).is_ok_and(|text| text.parse::<f64>().is_ok());
    if !is_plain || (looks_like_a_number && !is_number) || (is_number && digits.len() > 1 && digits[0] == b'0') || text == b"-0" {
        return None;
    }
    Some(text.to_ascii_lowercase())
}

/// Whether a replica may answer this template. A statement that locks, that reads a value of its connection, or that could write goes to the primary, whatever kind it was approved as.
#[must_use]
pub fn replica_may_answer(template: &str) -> bool {
    const FIRST: [&str; 6] = ["SELECT", "SHOW", "WITH", "EXPLAIN", "DESCRIBE", "DESC"];
    const NEVER: [&str; 20] = [
        "INSERT", "UPDATE", "DELETE", "REPLACE", "INTO", "MERGE", "CALL", "LOCK", "SHARE", "GET_LOCK", "RELEASE_LOCK", "RELEASE_ALL_LOCKS", "LAST_INSERT_ID", "FOUND_ROWS", "ROW_COUNT", "SQL_CALC_FOUND_ROWS",
        "NEXTVAL", "SETVAL", "NEXT", "CONNECTION_ID",
    ];
    let mut words = template.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|word| !word.is_empty());
    let Some(first) = words.next() else { return false };
    FIRST.iter().any(|word| first.eq_ignore_ascii_case(word)) && !template.contains('@') && !words.any(|word| NEVER.iter().any(|never| word.eq_ignore_ascii_case(never)))
}

struct Server {
    node: Node,
    statements: Arc<dyn SqlBackend>,
    probe: Arc<dyn SqlBackend>,
    seen: Mutex<Seen>,
    flavor: Mutex<Option<Flavor>>,
    fault: Mutex<Option<String>>,
    latency_ms: AtomicU64,
    busy: AtomicUsize,
    served: AtomicU64,
    failed: AtomicU64,
    looking: AtomicBool,
    /// When the last answer of a look was here.
    answered: Mutex<Option<Instant>>,
    /// How many writes of the primary a replica has, and since when that number stands still although some are missing.
    stands: Mutex<Option<(u64, Instant)>>,
    /// How many writes of the primary a replica had at the last look, and whether that number has gone up: it follows this primary.
    follows: Mutex<(Option<u64>, bool)>,
}

impl Server {
    fn seen(&self) -> Seen {
        let mut seen = held(&self.seen).clone();
        seen.busy = self.busy.load(Ordering::Relaxed);
        seen
    }

    fn lost(&self, error: &RelayError) {
        held(&self.seen).up = false;
        *held(&self.fault) = Some(error.code().to_string());
    }
}

struct Busy<'a>(&'a Server);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.busy.fetch_sub(1, Ordering::Relaxed);
    }
}

struct Looking(Arc<Server>);

impl Drop for Looking {
    fn drop(&mut self) {
        self.0.looking.store(false, Ordering::SeqCst);
    }
}

/// The servers of one epoch of the topology.
struct Fleet {
    topology: Topology,
    servers: Vec<Arc<Server>>,
    /// The positions of the primary of each shard.
    histories: Mutex<BTreeMap<String, History>>,
    /// The replica that has taken over without this proxy being told.
    overtaken: Mutex<BTreeMap<String, String>>,
}

impl Fleet {
    fn open(topology: Topology, connect: &Connect) -> Result<Fleet, RelayError> {
        let mut servers = Vec::with_capacity(topology.nodes.len());
        for node in &topology.nodes {
            servers.push(Arc::new(Server {
                node: node.clone(),
                statements: connect(node, Use::Statements)?,
                probe: connect(node, Use::Probe)?,
                seen: Mutex::new(Seen::default()),
                flavor: Mutex::new(None),
                fault: Mutex::new(None),
                latency_ms: AtomicU64::new(0),
                busy: AtomicUsize::new(0),
                served: AtomicU64::new(0),
                failed: AtomicU64::new(0),
                looking: AtomicBool::new(false),
                answered: Mutex::new(None),
                stands: Mutex::new(None),
                follows: Mutex::new((None, false)),
            }));
        }
        Ok(Fleet { topology, servers, histories: Mutex::new(BTreeMap::new()), overtaken: Mutex::new(BTreeMap::new()) })
    }

    /// Looks at every server at once and waits for all of them. The primaries come first, so that a replica is compared with a position that is not older than its own.
    fn look_at_all(&self, now_ms: u64) {
        for primaries in [true, false] {
            thread::scope(|scope| {
                for server in self.servers.iter().filter(|server| (server.node.role == Role::Primary) == primaries) {
                    // A system that gives no thread is no reason to end the proxy: the look is made here then.
                    if thread::Builder::new().spawn_scoped(scope, move || self.look(server, now_ms)).is_err() {
                        self.look(server, now_ms);
                    }
                }
            });
        }
    }

    /// Whether another server is the primary by now, and this proxy was not told: a replica is open, has writes that the primary of this
    /// topology does not have, and has got nothing from that primary for a while although there is something to get. Then this proxy must
    /// not write any more. A replica that is open by mistake and makes writes of its own still gets those of the primary, and is no reason
    /// to stop a site; one whose replication has stopped as well cannot be told from a new primary, and closing it is the way out.
    fn find_overtaking(&self, primary: &Server, position: Option<&Position>, asked: Instant) {
        let shard = &primary.node.shard;
        let patience = Duration::from_secs(self.topology.max_lag_s.max(5) + 2);
        let mut by = None;
        for one in self.servers.iter().filter(|one| one.node.role == Role::Replica && one.node.shard == *shard && (*held(&one.answered)).is_some_and(|at| at <= asked)) {
            let (up, open, theirs) = {
                let seen = held(&one.seen);
                (seen.up, seen.writable, seen.position.clone())
            };
            let (Some(mine), Some(theirs)) = (position, theirs) else { continue };
            let shared = theirs.shared_with(mine);
            let follows = {
                let mut follows = held(&one.follows);
                follows.1 |= follows.0.is_some_and(|before| shared > before);
                follows.0 = Some(shared);
                follows.1
            };
            let mut stands = held(&one.stands);
            // The primary of before, and this proxy knows it. It may be started again, open and with writes of its own: that is no reason to
            // stop the site. Once it follows, it is a replica like any other.
            if one.node.former > 0 && !follows {
                *stands = None;
                continue;
            }
            // The last write of each domain, and not the whole list: the primary may still list a source of before, which no replica ever gets.
            if theirs.covers(mine) {
                *stands = None;
                continue;
            }
            let since = match *stands {
                Some((before, since)) if before == shared => since,
                _ => asked,
            };
            *stands = Some((shared, since));
            if up && open && theirs.has_more_than(mine) && since.elapsed() >= patience {
                by = Some(one);
            }
        }
        let mut overtaken = held(&self.overtaken);
        match by {
            Some(by) => {
                overtaken.insert(shard.clone(), format!("{} takes writes and gets none of {}: a switch was made and this proxy was not told, or the replication has stopped. It writes nothing until it has the new topology, or {} is closed for writes", by.node.name, primary.node.name, by.node.name));
            }
            None => {
                overtaken.remove(shard);
            }
        }
    }

    /// The time that the marks of the visitors are measured with: it stands still while the primary of the shard is away, so nobody is shown a state without the own last write.
    fn mark_time(&self, shard: &str, now_ms: u64) -> u64 {
        let down = self.servers.iter().any(|server| server.node.role == Role::Primary && server.node.shard == shard && !held(&server.seen).up);
        if down {
            held(&self.histories).get(shard).map_or(now_ms, |history| history.alive_ms().min(now_ms))
        } else {
            now_ms
        }
    }

    /// Whether a replica has the last write of the shard that this proxy knows.
    fn has_last_write(&self, server: &Server, shard: &str) -> bool {
        let last = held(&self.histories).get(shard).and_then(History::last);
        let seen = held(&server.seen);
        last.is_none_or(|last| seen.position.as_ref().is_some_and(|have| have.covers(&last)))
    }

    fn has_replicas(&self, shard: &str) -> bool {
        self.topology.nodes.iter().any(|node| node.role == Role::Replica && node.shard == shard)
    }

    /// One look at one server.
    fn look(&self, server: &Server, now_ms: u64) {
        let asked = Instant::now();
        match probe::look(&*server.probe, self.topology.kind) {
            Ok(look) => {
                if server.node.role == Role::Primary {
                    self.find_overtaking(server, look.position.as_ref(), asked);
                }
                *held(&server.answered) = Some(Instant::now());
                let lag_ms = look.position.as_ref().and_then(|position| {
                    let mut histories = held(&self.histories);
                    let history = histories.entry(server.node.shard.clone()).or_default();
                    match server.node.role {
                        Role::Primary => {
                            history.add(now_ms, position);
                            None
                        }
                        Role::Replica => history.lag_ms(now_ms, position),
                        Role::Member | Role::Router => None,
                    }
                });
                *held(&server.flavor) = Some(look.flavor);
                *held(&server.fault) = None;
                server.latency_ms.store(look.latency_ms, Ordering::Relaxed);
                let mut seen = held(&server.seen);
                (seen.up, seen.writable, seen.member, seen.position, seen.lag_ms) = (true, look.writable, look.member, look.position, lag_ms);
            }
            Err(error) => {
                server.lost(&error);
                if server.node.role == Role::Primary {
                    // A primary that is away is not written to anyway, and a switch without it must not wait for this.
                    held(&self.overtaken).remove(&server.node.shard);
                }
            }
        }
    }

    /// The shard key of a statement: the claim that the proxy checked, or the approved argument. Both together must be the same.
    fn shard(&self, ctx: &ExecCtx<'_>, args: &[BindValue]) -> Result<Option<&str>, RelayError> {
        if self.topology.kind != Kind::Sharded {
            return Ok(None);
        }
        let refused = |message: &str| RelayError::Denied { code: "AZ_DENIED_SHARD", message: message.to_string() };
        let plain = |key: Vec<u8>| plain_key(&key).ok_or_else(|| refused("the shard key is no plain number and no plain word"));
        let claimed = self.topology.shard_claim.as_ref().and_then(|name| ctx.claims.get(name)).map(|value| match value {
            SqlValue::Int(number) => number.to_string().into_bytes(),
            SqlValue::Number(text) => text.clone().into_bytes(),
            SqlValue::Bytes(bytes) => bytes.clone(),
        }).map(plain).transpose()?;
        let slot = ctx.handle.and_then(|handle| self.topology.shard_args.get(handle));
        let given = match slot {
            None => None,
            Some(slot) => Some(match args.get(slot.saturating_sub(1)) {
                Some(BindValue::Int(number)) => number.to_string().into_bytes(),
                Some(BindValue::Text(text)) => text.clone().into_bytes(),
                _ => return Err(refused("the shard key of this statement is missing or is no number and no text")),
            }),
        }.map(plain).transpose()?;
        // A site that takes the key from the sign-in takes it from nowhere else: without a token, the value of a visitor would pick the shard.
        if self.topology.shard_claim.is_some() && claimed.is_none() && given.is_some() {
            return Err(refused("this statement needs a visitor who is signed in"));
        }
        if let (Some(claimed), Some(given)) = (&claimed, &given) {
            if claimed != given {
                return Err(refused("the shard key of this statement is not the one of the visitor"));
            }
        }
        Ok(claimed.or(given).and_then(|key| self.topology.shard_of(bucket_of(&key))))
    }
}

/// The last writes of the visitors, by shard and by the scope of the visitor.
#[derive(Default)]
struct Floors {
    each: HashMap<(String, Vec<u8>), Floor>,
    /// The last write of each shard.
    last: HashMap<String, Floor>,
    /// Counts for every visitor of the shard who has no mark of its own.
    all: HashMap<String, Floor>,
}

impl Floors {
    fn get(&self, shard: &str, scope: &[u8], now_ms: u64) -> Option<Floor> {
        self.each.get(&(shard.to_string(), scope.to_vec())).or_else(|| self.all.get(shard)).filter(|floor| now_ms < floor.until_ms).cloned()
    }

    /// `covers` says whether the last write of a shard covers the ones before it. In a cluster it does not: each write is on the server that took it.
    fn set(&mut self, shard: &str, scope: &[u8], floor: Floor, now_ms: u64, covers: bool) {
        let key = (shard.to_string(), scope.to_vec());
        self.last.insert(shard.to_string(), floor.clone());
        if self.each.len() >= MOST_FLOORS && !self.each.contains_key(&key) {
            self.each.retain(|_, one| now_ms < one.until_ms);
            if self.each.len() >= MOST_FLOORS {
                // The last position of a shard covers every write of that shard before it, so one mark can stand for all of them.
                self.each.clear();
                if covers {
                    self.all = self.last.clone();
                }
            }
        }
        self.each.insert(key, floor);
    }
}

/// The backend of a site with more than one server.
pub struct Router {
    fleet: RwLock<Arc<Fleet>>,
    floors: Mutex<Floors>,
    connect: Connect,
    /// The relay folder, whose topology file is read again; `None` in a survey.
    dir: Option<PathBuf>,
    start: Instant,
    random: AtomicU64,
    /// Why the topology file is not the one in use.
    trouble: Mutex<Option<String>>,
}

impl Router {
    /// Opens the servers, looks at each once and starts the thread that goes on looking. The thread ends when the router is dropped.
    ///
    /// # Errors
    ///
    /// [`RelayError::BadConfig`] when a secret cannot be read. A server that does not answer is no error: it is found when it comes back.
    pub fn start(topology: Topology, dir: Option<PathBuf>, connect: Connect) -> Result<Arc<Router>, RelayError> {
        let router = Arc::new(Router::still(topology, dir, connect)?);
        router.look_at_all();
        let weak = Arc::downgrade(&router);
        thread::Builder::new().name("azl-topology".to_string()).spawn(move || watch(&weak)).map_err(|error| RelayError::Io(format!("the thread of the topology: {}", error.kind())))?;
        Ok(router)
    }

    /// The same without a thread: the tests and [`Router::look_at_all`] move it on.
    ///
    /// # Errors
    ///
    /// As [`Router::start`].
    pub fn still(topology: Topology, dir: Option<PathBuf>, connect: Connect) -> Result<Router, RelayError> {
        topology.check().map_err(RelayError::BadConfig)?;
        let seed = std::process::id();
        Ok(Router { fleet: RwLock::new(Arc::new(Fleet::open(topology, &connect)?)), floors: Mutex::new(Floors::default()), connect, dir, start: Instant::now(), random: AtomicU64::new(u64::from(seed)), trouble: Mutex::new(None) })
    }

    fn fleet(&self) -> Arc<Fleet> {
        Arc::clone(&self.fleet.read().unwrap_or_else(PoisonError::into_inner))
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// The next number that spreads the readers (splitmix64). It protects nothing.
    fn next_random(&self) -> u64 {
        let mut z = self.random.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed).wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// The topology in use.
    #[must_use]
    pub fn topology(&self) -> Topology {
        self.fleet().topology.clone()
    }

    /// Looks at every server once and waits for the answers.
    pub fn look_at_all(&self) {
        self.fleet().look_at_all(self.now_ms());
    }

    /// Reads the topology file again and takes it when its epoch is higher. Gives a sentence when it cannot be taken: the servers in use stay.
    pub fn reload(&self) -> Option<String> {
        let dir = self.dir.as_ref()?;
        let next = match Topology::load(dir) {
            Ok(Some(next)) => next,
            Ok(None) => return Some("the topology file is gone; the servers in use stay".to_string()),
            Err(why) => return Some(why),
        };
        if next.epoch <= self.fleet().topology.epoch {
            return None;
        }
        match Fleet::open(next, &self.connect) {
            Ok(fleet) => {
                // The servers of before answer until the new ones are known.
                fleet.look_at_all(self.now_ms());
                // The writes of the epoch before are on the primary of that epoch. What they left is asked from the new primary until the marks run out.
                let mut floors = held(&self.floors);
                let until_ms = self.now_ms().saturating_add(self.keep_ms(&fleet.topology));
                let everybody = Floor { position: None, until_ms, node: usize::MAX };
                let shards = std::iter::once(String::new()).chain(fleet.topology.shards());
                *floors = Floors { all: shards.map(|shard| (shard, everybody.clone())).collect(), ..Floors::default() };
                drop(floors);
                *self.fleet.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(fleet);
                None
            }
            Err(error) => Some(error.to_string()),
        }
    }

    /// How long the last write of a visitor is remembered. A replica that may be read has everything the primary had `max_lag_s` ago
    /// ([`History`] is at most a second late), so after that time the mark says nothing new.
    fn keep_ms(&self, topology: &Topology) -> u64 {
        topology.own_writes_s.max(topology.max_lag_s.saturating_add(3)).saturating_mul(1_000)
    }

    fn choose(&self, fleet: &Fleet, ctx: &ExecCtx<'_>, write: bool, shard: Option<&str>) -> Result<usize, RelayError> {
        if write && held(&fleet.overtaken).contains_key(shard.unwrap_or("")) {
            return Err(RelayError::Busy { retry_after_s: 2 });
        }
        let seen: Vec<Seen> = fleet.servers.iter().map(|server| server.seen()).collect();
        let now_ms = fleet.mark_time(shard.unwrap_or(""), self.now_ms());
        let floor = held(&self.floors).get(shard.unwrap_or(""), ctx.scope, now_ms);
        pick(&fleet.topology, &seen, &Ask { write, shard, floor: floor.as_ref(), now_ms, random: self.next_random() }).map_err(|nowhere| match nowhere {
            Nowhere::NoKey => RelayError::Denied { code: "AZ_DENIED_SHARD", message: "this statement names no shard key, and the site has no router".to_string() },
            Nowhere::PrimaryDown | Nowhere::PrimaryClosed | Nowhere::NoMember | Nowhere::Behind => RelayError::Busy { retry_after_s: 2 },
        })
    }

    /// The server for this statement, to stay on it: what a transaction asks once at its start, with the kind `Write`.
    ///
    /// # Errors
    ///
    /// [`RelayError::Busy`] when no server may take it now, `AZ_DENIED_SHARD` when it has no usable shard key.
    pub fn route(&self, ctx: &ExecCtx<'_>, args: &[BindValue]) -> Result<Arc<dyn SqlBackend>, RelayError> {
        let fleet = self.fleet();
        let shard = fleet.shard(ctx, args)?;
        let at = self.choose(&fleet, ctx, ctx.kind != allowlist::Kind::Read, shard)?;
        fleet.servers.get(at).map(|server| Arc::clone(&server.statements)).ok_or(RelayError::Busy { retry_after_s: 2 })
    }

    /// Remembers what the visitor wrote, before the answer goes out.
    ///
    /// # Errors
    ///
    /// When the server is closed now: a switch is on, and nobody can say whether the new primary gets this write. It is not confirmed.
    fn wrote(&self, fleet: &Fleet, at: usize, ctx: &ExecCtx<'_>, shard: Option<&str>) -> Result<(), RelayError> {
        let Some(server) = fleet.servers.get(at) else { return Ok(()) };
        let group = shard.unwrap_or("");
        if !fleet.has_replicas(group) && fleet.topology.kind != Kind::MultiPrimary {
            return Ok(());
        }
        // The lock ends with this line: the question below goes over the wire.
        let flavor = *held(&server.flavor);
        let state = if fleet.has_replicas(group) { flavor.and_then(|flavor| probe::state(&*server.statements, flavor).ok()) } else { None };
        if state.as_ref().is_some_and(|(_, open)| !open) {
            held(&server.seen).writable = false;
            return Err(RelayError::Io("the primary was closed while this write ran".to_string()));
        }
        let position = state.and_then(|(position, _)| position);
        let now_ms = self.now_ms();
        if let Some(position) = &position {
            held(&fleet.histories).entry(group.to_string()).or_default().add(now_ms, position);
        }
        let floor = Floor { position, until_ms: now_ms.saturating_add(self.keep_ms(&fleet.topology)), node: at };
        held(&self.floors).set(group, ctx.scope, floor, now_ms, fleet.topology.kind != Kind::MultiPrimary);
        Ok(())
    }

    /// The servers as they are now, for `azproxy relay nodes` and the health screen. No address and no secret is in it.
    #[must_use]
    pub fn report(&self, now: u64) -> Json {
        let fleet = self.fleet();
        let rows: Vec<Json> = fleet
            .servers
            .iter()
            .map(|server| {
                let seen = server.seen();
                json!({
                    "name": server.node.name, "role": server.node.role.word(), "shard": server.node.shard,
                    "up": seen.up, "writable": seen.writable, "member": seen.member, "lag_ms": seen.lag_ms,
                    "latency_ms": server.latency_ms.load(Ordering::Relaxed), "pace_us": seen.pace_us, "busy": seen.busy,
                    "served": server.served.load(Ordering::Relaxed), "failed": server.failed.load(Ordering::Relaxed),
                    "fault": held(&server.fault).clone(),
                })
            })
            .collect();
        let trouble = held(&self.trouble).clone().or_else(|| held(&fleet.overtaken).values().next().cloned());
        json!({ "trouble": trouble, "checked": now, "kind": fleet.topology.kind.word(), "epoch": fleet.topology.epoch, "max_lag_s": fleet.topology.max_lag_s, "nodes": rows })
    }
}

/// The loop of the thread: a look at each server that is not being looked at, the file, and every five seconds the report.
fn watch(weak: &Weak<Router>) {
    let mut round = 0u64;
    loop {
        thread::sleep(probe::EVERY);
        let Some(router) = weak.upgrade() else { return };
        let trouble = router.reload();
        *held(&router.trouble) = trouble;
        let fleet = router.fleet();
        for server in &fleet.servers {
            // A server that does not answer holds its own look for some seconds, not the looks at the others.
            if server.looking.swap(true, Ordering::SeqCst) {
                continue;
            }
            let looking = Looking(Arc::clone(server));
            let (fleet, router) = (Arc::clone(&fleet), Arc::clone(&router));
            let _ = thread::Builder::new().name("azl-topology-look".to_string()).spawn(move || fleet.look(&looking.0, router.now_ms()));
        }
        round = round.wrapping_add(1);
        if round % 5 == 1 {
            if let Some(dir) = &router.dir {
                let _ = perm::write_file(&dir.join(NODES_FILE), router.report(crate::clock::now()).to_string().as_bytes(), 0o600, true);
            }
        }
    }
}

impl SqlBackend for Router {
    fn kind(&self) -> BackendKind {
        self.fleet().servers.first().map_or(BackendKind::Mock, |server| server.statements.kind())
    }

    /// Fine when every shard has a server that takes writes.
    fn check(&self) -> Result<(), RelayError> {
        self.look_at_all();
        let fleet = self.fleet();
        for server in fleet.servers.iter().filter(|server| matches!(server.node.role, Role::Primary | Role::Router)) {
            let seen = server.seen();
            if !seen.up {
                return Err(RelayError::Io(format!("server {} does not answer", server.node.name)));
            }
            if !seen.writable {
                return Err(RelayError::Backend(format!("server {} is the primary and is closed for writes", server.node.name)));
            }
        }
        if fleet.topology.kind == Kind::MultiPrimary && !fleet.servers.iter().any(|server| { let seen = server.seen(); seen.up && seen.member && seen.writable }) {
            return Err(RelayError::Io("no server of the cluster has a majority".to_string()));
        }
        Ok(())
    }

    fn prepare(&self, sql: &str) -> Result<(), RelayError> {
        let fleet = self.fleet();
        let server = fleet.servers.iter().find(|server| server.node.role != Role::Replica).ok_or_else(|| RelayError::Io("the topology has no server that takes writes".to_string()))?;
        server.statements.prepare(sql)
    }

    fn execute(&self, sql: &str, args: &[BindValue], row_cap: usize) -> Result<QueryResult, RelayError> {
        let claims = BTreeMap::new();
        let behind = AtomicBool::new(false);
        self.execute_in(&ExecCtx { kind: allowlist::Kind::guess(sql), handle: None, scope: &[], claims: &claims, behind: &behind }, sql, args, row_cap)
    }

    fn part_of(&self, ctx: &ExecCtx<'_>, args: &[BindValue]) -> Result<Part, RelayError> {
        let fleet = self.fleet();
        let shard = fleet.shard(ctx, args)?.unwrap_or("");
        let marked = held(&self.floors).get(shard, ctx.scope, fleet.mark_time(shard, self.now_ms())).is_some();
        Ok(Part { name: shard.as_bytes().to_vec(), look: !marked })
    }

    fn execute_in(&self, ctx: &ExecCtx<'_>, sql: &str, args: &[BindValue], row_cap: usize) -> Result<QueryResult, RelayError> {
        let mut write = ctx.kind != allowlist::Kind::Read || !replica_may_answer(sql);
        let (mut tries, mut conflicts) = (0usize, 0usize);
        loop {
            let fleet = self.fleet();
            let shard = fleet.shard(ctx, args)?;
            let at = self.choose(&fleet, ctx, write, shard)?;
            let Some(server) = fleet.servers.get(at) else { return Err(RelayError::Busy { retry_after_s: 2 }) };
            server.busy.fetch_add(1, Ordering::Relaxed);
            let _busy = Busy(server);
            let started = Instant::now();
            // Asked before the statement runs: what it sees is at least this.
            let is_replica = server.node.role == Role::Replica;
            if is_replica && !fleet.has_last_write(server, shard.unwrap_or("")) || fleet.topology.kind == Kind::MultiPrimary {
                ctx.behind.store(true, Ordering::Relaxed);
            }
            let error = match server.statements.execute_in(ctx, sql, args, row_cap) {
                Ok(result) => {
                    server.served.fetch_add(1, Ordering::Relaxed);
                    let took = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
                    let mut seen = held(&server.seen);
                    seen.pace_us = if seen.pace_us == 0 { took } else { (seen.pace_us.saturating_mul(7).saturating_add(took)) / 8 };
                    drop(seen);
                    if write {
                        self.wrote(&fleet, at, ctx, shard)?;
                    }
                    return Ok(result);
                }
                Err(error) => error,
            };
            server.failed.fetch_add(1, Ordering::Relaxed);
            tries += 1;
            if wire_broke(&error) {
                server.lost(&error);
                // A write is not sent again: it may have run before the wire broke.
                if write || tries >= READ_TRIES {
                    return Err(error);
                }
                continue;
            }
            match mysql_code(&error) {
                // The server is closed for writes (1290, 1836): a switch to another primary is on.
                Some(1290 | 1836) if write => {
                    held(&server.seen).writable = false;
                    return Err(RelayError::Busy { retry_after_s: 2 });
                }
                // The replica does not let this read run (it calls something that writes): it belongs to the primary.
                Some(1290 | 1792 | 1836) if is_replica => write = true,
                Some(code) if fleet.topology.kind == Kind::MultiPrimary && was_rolled_back(&error) && is_one_change(sql) && conflicts < CONFLICT_TRIES => {
                    if code == 1047 {
                        held(&server.seen).member = false;
                    }
                    conflicts += 1;
                    thread::sleep(Duration::from_millis(10u64 << (2 * conflicts).min(6)));
                }
                _ => return Err(error),
            }
        }
    }
}

#[cfg(test)]
#[path = "router_test.rs"]
mod tests;

//! The storage servers of the test: real `s3d` processes of a local cluster, which `azctl dev up` starts.
//!
//! The test speaks with a node over its admin port and reads its log, nothing more. In particular it reads
//! there, after every start, whether the node has closed its locks as it does on a server:
//!
//! ```text
//! [n1] ... azlin::locks: locks: closed (Landlock 6, the filter of system calls)
//! [n1] ... azlin::native: azlin/1: open on 127.0.0.1:12611
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Seek, SeekFrom};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use azinit::s3d::store::shard::{volume, DISK_ID_FILE};
use azlin_proto::admin_doc::{Peer, PeerLink, RaftRole, Route};
use azlin_proto::node_toml::AnchorsToml;
use azlin_proto::placement::map::ClusterMap;
use azlin_proto::placement::DiskId;
use azlin_proto::units::{ByteSize, Days, Secs};
use serde::Serialize;
use serde_json::json;
use tokio::task::JoinHandle;

use super::pieces::{self, Checked, ChunkId, Held, Homes, Named};
use super::relay::Front;
use crate::ctl::dev::{self, Datacenters, DevNode, NativeDoor, NativeOpts, UpOpts};
use crate::ctl::devsim::{self, Joins, Sizing, StoreKind};
use crate::ctl::first_address::{self, Asked};
use crate::ctl::look;
use crate::ctl::map;
use crate::ctl::testing::dev_helpers::{self, DevView};
use crate::ctl::testing::store_view;
use crate::localcfg;

/// How long a node may take from its start until it serves. After a crash it reads its volumes again.
const READY_WITHIN: Duration = Duration::from_secs(90);
/// The most that is read of a log after one start.
const LOG_MAX: u64 = 16 * 1024 * 1024;

/// How long the status of a node may take until it says whether the repair is paused. A pass of the repair writes
/// it, and not the order.
const STATUS_WITHIN: Duration = Duration::from_secs(40);
/// How long the test watches whether the others notice that a node is gone.
const NOTICED_WITHIN: Duration = Duration::from_secs(60);
/// How long the change of the voters may take after a new map. The leader reads the map and brings the new voter up to
/// date first.
const VOTERS_WITHIN: Duration = Duration::from_secs(90);
/// How long a pause of the repair lasts when nobody ends it. A node keeps it over a restart, so an end of the
/// test in the middle leaves none for ever.
const PAUSE: Secs = Secs::new(1_800);

/// How many servers there are, and in how many datacenters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Cluster {
    OneServer,
    /// In one datacenter.
    ThreeServers,
    /// Two, and the test takes in a third and a fourth.
    Growing,
    /// One server in each.
    ThreeDatacenters,
}

impl Cluster {
    const fn servers(self) -> u32 {
        match self {
            Cluster::OneServer => 1,
            Cluster::Growing => 2,
            Cluster::ThreeServers | Cluster::ThreeDatacenters => 3,
        }
    }

    const fn datacenters(self) -> Datacenters {
        match self {
            Cluster::OneServer | Cluster::ThreeServers | Cluster::Growing => Datacenters::One,
            Cluster::ThreeDatacenters => Datacenters::OneServerEach,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Cluster::OneServer => "one server",
            Cluster::ThreeServers => "three servers",
            Cluster::Growing => "two servers and more",
            Cluster::ThreeDatacenters => "three datacenters",
        }
    }
}

/// What the operator orders about the repair, which also takes pieces home.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Repair {
    /// `azctl repair pause`
    Paused,
    /// `azctl repair resume`
    Runs,
}

/// Whether a node stands behind its locks, by its own word.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Locks {
    /// Landlock of this version, and the filter of system calls.
    Closed { landlock: u32 },
    /// Not, and why.
    Open(String),
}

/// What a node has said in its log since its last start.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Says {
    pub locks: Option<Locks>,
    /// The UDP address at which it answers `azlin/1`.
    pub door: Option<SocketAddr>,
}

impl Says {
    /// Reads the lines of one start.
    pub fn read(log: &str) -> Says {
        let mut says = Says::default();
        for line in log.lines() {
            if let Some((_, rest)) = line.split_once("locks: closed (Landlock ") {
                let digits = rest.split(',').next().map(str::parse);
                if let Some(Ok(landlock)) = digits {
                    says.locks = Some(Locks::Closed { landlock });
                }
            } else if let Some((_, why)) = line.split_once("locks: OPEN: ") {
                says.locks = Some(Locks::Open(why.trim().to_string()));
            } else if let Some((_, at)) = line.split_once("azlin/1: open on ") {
                says.door = at.trim().parse().ok();
            }
        }
        says
    }
}

/// The nodes of one run, from their start to [`Nodes::end`].
pub struct Nodes {
    pub view: DevView,
    /// Where in the log of each node its last start begins. A log goes on over a restart.
    started_at: BTreeMap<String, u64>,
    /// Where the signed map says that each node is. Only what the test puts behind them passes there.
    fronts: BTreeMap<String, Front>,
    homes: Homes,
}

impl Nodes {
    /// Starts the servers of `cluster` on the cluster map whose nodes take the credentials of `anchors`, and
    /// waits until each serves and its door for `azlin/1` is open.
    ///
    /// # Errors
    /// An environment runs already (the test never touches one that it did not start), or a node does not
    /// come up.
    pub async fn start(cluster: Cluster, anchors: &AnchorsToml) -> anyhow::Result<Nodes> {
        let servers = cluster.servers();
        anyhow::ensure!(
            dev::started_here(false)?,
            "a local environment is there already: `azctl dev down --wipe` first, or another folder in AZLIN_DEV_STATE"
        );
        let (k, m) = localcfg::v1_layout();
        let opts = UpOpts {
            processes: true,
            nodes: servers,
            layout: format!("{k}+{m}"),
            no_token: true,
            // the times of a server, not shortened ones
            fast_raft: false,
            disks_per_node: localcfg::disks_for(servers),
            extra_node_args: vec![],
            fault_proxy: false,
            canary_release: None,
            target: None,
            store: Some(StoreKind::V1),
        };
        let local = crate::ctl::localrun::settings();
        let fronts = (0..servers).map(|_| Front::open());
        let fronts = fronts.collect::<std::io::Result<Vec<Front>>>()?;
        let native = NativeOpts {
            anchors: anchors.clone(),
            in_the_map: Some(fronts.iter().map(Front::address).collect()),
            datacenters: cluster.datacenters(),
        };
        dev::up_trusting(opts, &Sizing::default(), &local, &native).await?;
        let view = DevView::load()?;
        let started_at = view.nodes.iter().map(|n| (n.name.clone(), 0)).collect();
        let names = view.nodes.iter().map(|n| n.name.clone());
        let fronts = names.zip(fronts).collect();
        let map = the_map_leads_to_the_fronts(&view, &fronts).await?;
        let nodes = Nodes {
            homes: Homes::of(map),
            fronts,
            view,
            started_at,
        };
        for node in &nodes.view.nodes {
            nodes
                .wait_open(&node.name)
                .await
                .map_err(anyhow::Error::msg)?;
        }
        Ok(nodes)
    }

    /// Takes one more server into the running cluster: it starts, its disks are tested, and the next map has it. The
    /// same map says how many pieces of a chunk one server may hold, as for a cluster that began with so many
    /// servers. Returns its name; it does not serve yet, and its repair is paused from its start.
    ///
    /// # Errors
    /// It does not start, or the map is refused.
    pub async fn grow(&mut self) -> anyhow::Result<String> {
        let front = Front::open()?;
        let (k, m) = localcfg::v1_layout();
        let shape = localcfg::Shape {
            servers: u32::try_from(self.view.nodes.len() + 1)?,
            disks_per_server: self.view.dev.disks_per_node,
            k,
            m,
        };
        shape.check(StoreKind::V1).map_err(anyhow::Error::msg)?;
        let joins = Joins {
            in_the_map: Some(front.address()),
            rule: Some(shape.rule()),
            repair_paused_for: Some(PAUSE),
        };
        let name = devsim::node_add_as(None, &joins).await?.name;
        self.view = DevView::load()?;
        self.fronts.insert(name.clone(), front);
        self.started_at.insert(name.clone(), 0);
        self.homes = Homes::of(the_map_leads_to_the_fronts(&self.view, &self.fronts).await?);
        Ok(name)
    }

    /// Waits until each server says that it votes on the metadata, or that it does not, as the map has it.
    ///
    /// # Errors
    /// Not within [`VOTERS_WITHIN`].
    pub async fn vote_as_the_map_says(&self) -> Result<Duration, String> {
        let voting = self.homes.voting();
        let started = Instant::now();
        loop {
            let mut wrong = None;
            for node in &self.view.nodes {
                let role = dev_helpers::node_status(node).await.map(|said| said.role);
                if role.clone().map(votes) != Ok(Some(voting.contains(&node.name))) {
                    wrong = Some(format!("{} says {role:?}", node.name));
                }
            }
            let Some(wrong) = wrong else {
                return Ok(started.elapsed());
            };
            if started.elapsed() > VOTERS_WITHIN {
                return Err(format!(
                    "by the map {voting:?} vote on the metadata, and after {} s {wrong}",
                    VOTERS_WITHIN.as_secs()
                ));
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// Whether a node says that it serves; with it the reason that it gives.
    ///
    /// # Errors
    /// It gave no answer.
    pub async fn says_ready(&self, name: &str) -> Result<(bool, String), String> {
        let status = dev_helpers::node_status(self.node(name)?).await?;
        Ok((status.ready, status.reason))
    }

    /// Waits until a node says that it has rebuilt or brought home at least so many pieces since its last start; the
    /// answer is how many. A pass of the repair writes the number at its end, which is later than the last piece.
    ///
    /// # Errors
    /// It says less for [`STATUS_WITHIN`], or gave no answer.
    pub async fn has_repaired(&self, name: &str, least: u64) -> Result<u64, String> {
        let started = Instant::now();
        loop {
            let health = store_view::pg_health(self.node(name)?).await?;
            let repaired = health.map(|health| health.repaired);
            if let Some(repaired) = repaired.filter(|repaired| *repaired >= least) {
                return Ok(repaired);
            }
            if started.elapsed() > STATUS_WITHIN {
                return Err(format!(
                    "{name} has to have repaired {least} pieces or more, and its status says {repaired:?} for {} s",
                    STATUS_WITHIN.as_secs()
                ));
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// Deletes all pieces on one disk of a node that is down; the answer is how many files that were.
    ///
    /// # Errors
    /// The node runs, or [`empty_disk`].
    pub fn take_pieces(&self, name: &str, disk: DiskId) -> Result<usize, String> {
        if self.process(name).is_ok() {
            return Err(format!("{name} runs, so its files are not touched"));
        }
        empty_disk(Path::new(&self.node(name)?.dir), disk)
    }

    /// Stops every process of the cluster and deletes its folder.
    ///
    /// # Errors
    /// [`dev::down`].
    pub async fn end(self) -> anyhow::Result<()> {
        dev::down(true).await
    }

    /// Gives an account its place on the cluster, as `azctl` does for a customer: its row in the control
    /// database, whose name is the id of the account. A node lets nobody in for an account that has none.
    /// Returns once every node has read the database after that.
    ///
    /// # Errors
    /// The row cannot be written, or a node does not read it within [`READY_WITHIN`].
    pub async fn open_account(&self, account: &str) -> Result<(), String> {
        let fault = |e: anyhow::Error| format!("the row of the account: {e:#}");
        let ctl = self.view.ctl();
        let block = ctl.block_by_name(&self.view.block).await.map_err(fault)?;
        let quota = ByteSize::gib(8);
        ctl.bucket_create(account, &block, quota, false, Days::new(14))
            .await
            .map_err(fault)?;
        let written = azinit::util::now();
        let started = Instant::now();
        for node in &self.view.nodes {
            loop {
                let status = dev_helpers::node_status(node).await?;
                if status.control_fetched_at.get() > written {
                    break;
                }
                if started.elapsed() > READY_WITHIN {
                    return Err(format!(
                        "{} has not read the control database for {} s",
                        node.name,
                        READY_WITHIN.as_secs()
                    ));
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
        Ok(())
    }

    /// The name of the root key of the cluster, from dev.json.
    ///
    /// # Errors
    /// The cluster has no signed map.
    pub fn root(&self) -> Result<String, String> {
        let root = self.view.dev.map_root;
        let root = root.ok_or("dev.json names no root key of the map")?;
        Ok(root.to_string())
    }

    /// The line of the storage for a person: the first one that `azctl map address` prints. A device that has it
    /// needs nothing else.
    ///
    /// # Errors
    /// The cluster has no signed map, or the map names no server for a new device.
    pub async fn line(&self) -> Result<String, String> {
        let asked = Asked {
            cluster: dev::DEV_CLUSTER.to_string(),
            dns: None,
            qr: false,
        };
        let printed = first_address::show(&self.view.ctl(), dev::DEV_ENV, &asked).await;
        let printed = printed.map_err(|e| format!("azctl map address: {e:#}"))?;
        let first = printed.lines.into_iter().next();
        Ok(first.ok_or("azctl map address prints no line")?.text)
    }

    /// Whether each node leaves its old port shut, at which it once answered S3.
    ///
    /// # Errors
    /// One takes a connection there, or this computer cannot tell.
    pub async fn no_old_door(&self) -> Result<(), String> {
        for node in &self.view.nodes {
            let port = ("127.0.0.1", node.s3);
            match tokio::net::TcpStream::connect(port).await {
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => {}
                Err(e) => return Err(format!("the old port of {}: {e}", node.name)),
                Ok(_) => {
                    return Err(format!(
                        "{} still answers at its old port {}: S3 is built in",
                        node.name, node.s3
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn names(&self) -> Vec<String> {
        self.view.nodes.iter().map(|n| n.name.clone()).collect()
    }

    fn node(&self, name: &str) -> Result<&DevNode, String> {
        self.view
            .node(name)
            .ok_or_else(|| format!("there is no node {name}"))
    }

    /// The UDP address and the key of a node, from dev.json.
    ///
    /// # Errors
    /// No such node, or it has no door on this computer (a VM).
    pub fn door(&self, name: &str) -> Result<&NativeDoor, String> {
        self.node(name)?
            .native
            .as_ref()
            .ok_or_else(|| format!("{name} has no port for azlin/1 on this computer"))
    }

    /// The port at which the signed map says that the node is.
    ///
    /// # Errors
    /// No such node.
    pub fn front(&self, name: &str) -> Result<&Front, String> {
        let front = self.fronts.get(name);
        front.ok_or_else(|| format!("there is no node {name}"))
    }

    fn log(&self, name: &str) -> Result<PathBuf, String> {
        Ok(PathBuf::from(&self.node(name)?.dir).join("s3d.log"))
    }

    /// What the node has said since its last start.
    ///
    /// # Errors
    /// Its log cannot be read.
    pub fn says(&self, name: &str) -> Result<Says, String> {
        let path = self.log(name)?;
        let from = *self
            .started_at
            .get(name)
            .ok_or_else(|| format!("{name} was never started"))?;
        let read = || {
            let mut file = std::fs::File::open(&path)?;
            file.seek(SeekFrom::Start(from))?;
            let mut bytes = Vec::new();
            file.take(LOG_MAX).read_to_end(&mut bytes)?;
            Ok::<_, std::io::Error>(bytes)
        };
        let bytes = read().map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Says::read(&String::from_utf8_lossy(&bytes)))
    }

    /// SIGKILL, and the proof that the process is gone. It stays down until [`Nodes::start_again`].
    ///
    /// # Errors
    /// It did not run, or it still runs.
    pub fn kill(&self, name: &str) -> Result<String, String> {
        dev_helpers::kill_node(self.node(name)?, true)
    }

    /// Starts a killed node again, with the same settings and the same port.
    ///
    /// # Errors
    /// It cannot be started.
    pub fn start_again(&mut self, name: &str) -> Result<(), String> {
        let path = self.log(name)?;
        let end = std::fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        self.started_at.insert(name.to_string(), end.len());
        let node = self.node(name)?;
        dev_helpers::restart_node(&self.view, node).map_err(|e| format!("{name}: {e:#}"))
    }

    /// Watches from now on, beside the test, until each of the others says that `victim` is silent. The answer
    /// is how long that took; none when a minute was not enough. The test only reads the status of the others
    /// and sends nothing to the victim, so it does not make them notice sooner.
    pub fn who_notices(&self, victim: &str) -> JoinHandle<Option<Duration>> {
        let others = self.view.nodes.iter().filter(|node| node.name != victim);
        let (others, victim): (Vec<DevNode>, String) =
            (others.cloned().collect(), victim.to_string());
        tokio::spawn(async move {
            let started = Instant::now();
            while started.elapsed() < NOTICED_WITHIN {
                let mut all = true;
                for node in &others {
                    let silent = |peer: &Peer| peer.name == victim && peer.link == PeerLink::Silent;
                    let status = dev_helpers::node_status(node).await;
                    all &= status.is_ok_and(|status| status.peers.iter().any(silent));
                }
                if all {
                    return Some(started.elapsed());
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            None
        })
    }

    /// The process of a node. Another number later means that it was started again.
    ///
    /// # Errors
    /// It does not run.
    pub fn process(&self, name: &str) -> Result<u32, String> {
        let pid = dev_helpers::node_pid(self.node(name)?);
        let pid = pid.filter(|pid| dev::pid_alive(*pid));
        pid.ok_or_else(|| format!("{name} does not run"))
    }

    /// The homes of the pieces, by the signed map.
    pub fn homes(&self) -> &Homes {
        &self.homes
    }

    /// What lies on the disks of these nodes now.
    ///
    /// # Errors
    /// One of them gave no whole answer.
    pub async fn held_by(&self, names: &[String]) -> Result<Held, String> {
        let mut held = Held::default();
        for name in names {
            self.homes.look(self.node(name)?, &mut held).await?;
        }
        Ok(held)
    }

    /// The disks of these nodes.
    ///
    /// # Errors
    /// The map does not have one of them.
    pub fn disks_of(&self, names: &[String]) -> Result<BTreeSet<DiskId>, String> {
        let mut disks = BTreeSet::new();
        for name in names {
            disks.extend(self.homes.disks(name)?);
        }
        Ok(disks)
    }

    /// The newest that the metadata on any of these nodes has for an object: a node may be a moment behind.
    /// None: all of them have answered, and none knows it.
    ///
    /// # Errors
    /// One of them gave no answer.
    pub async fn named(
        &self,
        names: &[String],
        bucket: &str,
        key: &str,
    ) -> Result<Option<Named>, String> {
        let mut newest: Option<Named> = None;
        for name in names {
            let found = pieces::named(self.node(name)?, bucket, key).await?;
            newest = newest.into_iter().chain(found).max_by_key(|n| n.version);
        }
        Ok(newest)
    }

    /// Reads the chunks of the group of `chunk` whole, on the node that answers for it while all run.
    ///
    /// # Errors
    /// The node gave no answer.
    pub async fn check_beside(&self, chunk: &str) -> Result<BTreeMap<ChunkId, Checked>, String> {
        let node = self.homes.answers_for(chunk)?;
        pieces::check(self.node(node)?, self.homes.group(chunk)?).await
    }

    /// Orders these nodes to pause the repair or to go on, as an operator does, and waits until the status of
    /// each says so. The answer is how long that took.
    ///
    /// # Errors
    /// A node did not take the order, or its status does not say so within [`STATUS_WITHIN`].
    pub async fn repair(&self, names: &[String], order: Repair) -> Result<Duration, String> {
        let body = match order {
            Repair::Paused => json!({"action": "pause", "for_secs": PAUSE}),
            Repair::Runs => json!({"action": "resume"}),
        };
        for name in names {
            dev_helpers::admin_post(self.node(name)?, Route::PgRepair.path(), body.clone()).await?;
        }
        self.repair_is(names, order).await
    }

    /// Waits until the status of each of these nodes says that the repair is paused, or that it runs.
    ///
    /// # Errors
    /// Not within [`STATUS_WITHIN`].
    pub async fn repair_is(&self, names: &[String], order: Repair) -> Result<Duration, String> {
        let started = Instant::now();
        for name in names {
            let node = self.node(name)?;
            // the next pass writes the status, and this asks for one
            let now = json!({"action": "now"});
            dev_helpers::admin_post(node, Route::PgRepair.path(), now).await?;
            loop {
                let said = match store_view::pg_health(node).await? {
                    Some(health) if health.paused => Some(Repair::Paused),
                    Some(_) => Some(Repair::Runs),
                    None => None,
                };
                if said == Some(order) {
                    break;
                }
                if started.elapsed() > STATUS_WITHIN {
                    return Err(format!(
                        "the repair of {name} has to be {order:?}, and its status says {said:?} for {} s",
                        STATUS_WITHIN.as_secs()
                    ));
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
        Ok(started.elapsed())
    }

    /// Waits until the node serves and its door is open; the answer is how long that took.
    ///
    /// # Errors
    /// Not within [`READY_WITHIN`], or its door has another address than dev.json says.
    pub async fn wait_open(&self, name: &str) -> Result<Duration, String> {
        let node = self.node(name)?;
        let door = self.door(name)?.address;
        let started = Instant::now();
        loop {
            let ready = match dev_helpers::node_status(node).await {
                Ok(status) if status.ready => Ok(()),
                Ok(status) => Err(status.reason),
                Err(why) => Err(why),
            };
            let says = self.says(name)?;
            let missing = match (ready, says.door) {
                (Ok(()), Some(open)) if open == door => return Ok(started.elapsed()),
                (Ok(()), Some(open)) => {
                    return Err(format!("{name} answers at {open}, not at {door}"));
                }
                (Ok(()), None) => "its log does not say that its door is open".to_string(),
                (Err(why), _) => why,
            };
            if started.elapsed() > READY_WITHIN {
                return Err(format!(
                    "{name} does not serve after {} s: {missing}",
                    READY_WITHIN.as_secs()
                ));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Whether all nodes stand behind their locks since their last start. On Linux each has to say so; no
    /// other system has these locks, and a run there shows nothing about them.
    ///
    /// # Errors
    /// On Linux: a node that stands open, or that said nothing.
    pub fn behind_their_locks(&self) -> Result<Vec<(String, Locks)>, String> {
        let mut seen = Vec::new();
        for name in self.names() {
            match self.says(&name)?.locks {
                Some(Locks::Open(why)) if cfg!(target_os = "linux") => {
                    return Err(format!("{name} runs without its locks: {why}"));
                }
                Some(locks) => seen.push((name, locks)),
                None => return Err(format!("{name} did not say whether its locks are closed")),
            }
        }
        Ok(seen)
    }
}

/// Whether a server with this role votes on the metadata; none: it takes no part now.
fn votes(role: RaftRole) -> Option<bool> {
    match role {
        RaftRole::Leader | RaftRole::Follower | RaftRole::Candidate => Some(true),
        RaftRole::Learner => Some(false),
        RaftRole::Shutdown => None,
    }
}

/// Deletes the volumes, the files with the pieces, of the disk with this number in the map. The disk stays the
/// same disk: the file with its number stays, and so does its index. The node compares the two when it starts.
///
/// # Errors
/// The folder of the node has no such disk, or the disk has no volume.
fn empty_disk(node: &Path, disk: DiskId) -> Result<usize, String> {
    let fault = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    for entry in std::fs::read_dir(node).map_err(|e| fault(node, e))? {
        let shards = entry.map_err(|e| fault(node, e))?.path();
        // the log and the settings of the node lie here too
        if !look::dir(&shards).map_err(|e| format!("{e:#}"))? {
            continue;
        }
        let shards = volume::shard_dir(&shards);
        let says = shards.join(DISK_ID_FILE);
        if !look::present(&says).map_err(|e| format!("{e:#}"))? {
            continue;
        }
        let number = std::fs::read_to_string(&says).map_err(|e| fault(&says, e))?;
        if number.trim() != disk.to_string() {
            continue;
        }
        let volumes = volume::volume_numbers(&shards).map_err(|e| fault(&shards, e))?;
        for number in &volumes {
            let volume = volume::volume_path(&shards, *number);
            std::fs::remove_file(&volume).map_err(|e| fault(&volume, e))?;
        }
        if volumes.is_empty() {
            return Err(format!("{} has no volume", shards.display()));
        }
        return Ok(volumes.len());
    }
    Err(format!("{} has no disk {disk}", node.display()))
}

/// Looks into the published map. With another address there a client would find a way around the relays, and
/// the tests would be green without the cuts that they speak of.
async fn the_map_leads_to_the_fronts(
    view: &DevView,
    fronts: &BTreeMap<String, Front>,
) -> anyhow::Result<ClusterMap> {
    let published = map::published(&view.ctl(), dev::DEV_ENV, dev::DEV_CLUSTER).await?;
    let (_, map) = published.ok_or_else(|| anyhow::anyhow!("the cluster has no signed map"))?;
    let said: BTreeMap<String, Vec<SocketAddr>> = map
        .servers
        .iter()
        .map(|server| (server.name.clone(), server.udp.clone()))
        .collect();
    let held: BTreeMap<String, Vec<SocketAddr>> = fronts
        .iter()
        .map(|(name, front)| (name.clone(), vec![front.address()]))
        .collect();
    anyhow::ensure!(
        said == held,
        "the map leads to {said:?}, and the test holds {held:?}"
    );
    Ok(map)
}

#[cfg(test)]
#[path = "nodes_tests.rs"]
mod tests;

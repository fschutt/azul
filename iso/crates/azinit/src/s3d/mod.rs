//! `s3d`, the storage service of a node. It runs in one tokio runtime: the control poller, the
//! volume store, Raft, the cluster RPC, the S3 server and the admin server.

pub mod admin;
pub mod burnin;
pub mod canary;
pub mod cluster;
pub mod coldexport;
pub mod compaction;
pub mod control;
pub mod datapath;
pub mod disklife;
pub mod disks;
pub mod ec;
pub mod feed;
pub mod gc;
pub mod group_signs;
pub mod health;
pub mod ingest;
pub mod inventory;
pub mod keyholder;
pub mod leader_jobs;
pub mod map;
pub mod memory;
pub mod meta;
pub mod native;
pub mod netops;
pub mod node_rows;
pub mod node_token;
pub mod offsite;
pub mod owner;
pub mod papers;
pub mod pg;
pub mod placed;
pub mod platform;
pub mod propose;
pub mod raft;
pub mod release_floor;
pub mod remote;
pub mod repair;
pub mod restore;
pub mod s3;
#[cfg(target_os = "linux")]
pub mod smart;
pub mod startup;
pub mod state;
pub mod status;
pub mod store;
pub mod stored;
pub mod tls;
pub mod tls_node;
#[cfg(test)]
mod turns_test;
pub mod turso_export;
pub mod upgrade;

use std::collections::{BTreeMap, HashSet};
use std::future::Future;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use azlin_proto::node_toml::{Dev, NodeToml};
use azlin_proto::outcome::{MayHaveApplied, Read, ReadFailed};
use azlin_proto::placement::endpoints::DatabaseList;
use azlin_proto::raft::{
    ChunkRef, ListPage, Locator, ObjectMeta, QuotaCheck, RaftRequest, RaftResponse, Sure,
};
use azlin_proto::rpc::{self, ProposeReply};
use bytes::Bytes;
use http::StatusCode;
use openraft::BasicNode;

use self::cluster::{Client as ClusterClient, RpcHandler};
use self::control::Control;
use self::ec::Layout;
use self::meta::registry::issue::{self, AskedRefresh, Refreshed};
use self::meta::registry::member::{self, AskedPaper, Paper};
use self::meta::registry::row::{self, AskedRow, RowSays};
use self::meta::registry::visitors::{self, AskedVisit, Visited, Visits};
use self::meta::registry::{look, upkeep};
use self::raft::{ProposeError, RaftNode};
use self::store::{Store, StoreError};
use crate::contract::exit::Fault;
use crate::contract::started::{Handed, LineName, Started, StoreSettings};
#[cfg(feature = "local")]
use crate::contract::started::{Settings, ToInit};
use crate::util::now;
use crate::util::serve;

/// The control URL compiled into the image. Dev builds may override it from `node.toml`.
pub const CONTROL_URL: Option<&str> = option_env!("AZLIN_CONTROL_URL");

/// What this binary was built as, from its cfg alone (ARCH27 RF7): never guessed from what it
/// lacks, as a missing control URL once made any image a dev build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildKind {
    /// Without the `dev` feature: a release image (its control URL compiled in). It trusts no
    /// token-master generation on first use, takes no control URL from node.toml and no dev knob.
    Release,
    /// The `dev` feature: local work, the tests, and the VM suites' images (`azctl build
    /// --image-binaries` builds every image without a control URL with it).
    Dev,
}

impl BuildKind {
    /// Whether this is [`BuildKind::Dev`]. Only a dev node trusts a token-master generation on first
    /// use, takes node.toml's `[dev]`, and has the test hooks.
    #[must_use]
    pub const fn is_dev(self) -> bool {
        match self {
            BuildKind::Release => false,
            BuildKind::Dev => true,
        }
    }
}

/// This binary's [`BuildKind`]. init, and every other part that is never a node, goes by it. A node goes
/// by [`Node::kind`]: the shipped program also starts the nodes of a test cluster on the operator's own
/// computer, and those run as [`BuildKind::Dev`].
pub const BUILD: BuildKind = if cfg!(feature = "dev") {
    BuildKind::Dev
} else {
    BuildKind::Release
};

/// The node's own loop intervals, in seconds, per [`BuildKind`]: a dev build shortens them so the
/// suites finish, a release image keeps the production ones. One table, so the release values are
/// tested in every build (an inline `cfg!(feature = "dev")` choice was only ever run in its dev
/// half; TESTREVIEW27 upgrade.rs:556).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Intervals {
    /// How long a node drains before it hands over to a new release (node.toml `[dev]` may set it).
    pub drain: u64,
    /// Between two looks at the release the control plane wants (node.toml `[dev]` may set it).
    pub upgrade_poll: u64,
    /// Before a release whose hand-over failed is tried again.
    pub handover_backoff: u64,
    /// Between two heartbeats to the control plane.
    pub heartbeat: u64,
    /// Between two slot audit passes, when node_config sets none.
    pub audit: u64,
    /// Before a leader's first canary round.
    pub canary_first: u64,
    /// Between two looks whether a leader job is due.
    pub leader_jobs: u64,
    /// Between two passes of the leader's membership loop.
    pub membership: u64,
    /// Between two looks for a renewed certificate, on a node that serves its own.
    pub tls_fetch: u64,
    /// Between two looks at liveness (`placed::liveness_loop`): a server's report of its disks and
    /// of its own maintenance flag, and the overlay it rebuilds from the group's table. The other
    /// servers count a server in maintenance from their first look after its flag was committed, so
    /// a build that drains a server for seconds looks more often than that.
    pub liveness: u64,
}

impl Intervals {
    /// The intervals of a build of `kind`.
    pub const fn of(kind: BuildKind) -> Self {
        match kind {
            BuildKind::Release => Self {
                drain: 60,
                upgrade_poll: 60,
                handover_backoff: 600,
                heartbeat: azlin_proto::cadence::HEARTBEAT.get(),
                audit: repair::AUDIT_INTERVAL_SECS.get(),
                canary_first: canary::ROUND_EVERY.get(),
                leader_jobs: 300,
                membership: 60,
                tls_fetch: tls_node::FETCH_SECS.get(),
                liveness: 10,
            },
            BuildKind::Dev => Self {
                drain: 2,
                upgrade_poll: 3,
                handover_backoff: 20,
                heartbeat: azlin_proto::cadence::HEARTBEAT_DEV_BUILD.get(),
                audit: 600,
                canary_first: 60,
                leader_jobs: 15,
                membership: 5,
                tls_fetch: 10,
                liveness: 2,
            },
        }
    }
}

/// The control URL a node of `kind` uses, for s3d and for init's log shipping alike: the compiled-in
/// one, or in a dev build node.toml's `control_url` first.
pub fn control_url(kind: BuildKind, configured: Option<&str>) -> Option<String> {
    let built_in = CONTROL_URL.map(String::from);
    match kind {
        BuildKind::Dev => configured.map(String::from).or(built_in),
        BuildKind::Release => built_in,
    }
}

#[derive(Debug, thiserror::Error)]
pub enum NodeError {
    /// Not possible right now (no leader, too few peers, throttled): the client should retry,
    /// maybe at another node (503 `SlowDown`).
    #[error("unavailable: {0}")]
    Unavailable(String),
    /// Stored data did not verify.
    #[error("integrity")]
    Integrity,
    /// The object, or its Raft entry, is over a size limit.
    #[error("object too large")]
    TooLarge,
    /// The request body broke off or did not match.
    #[error("body: {0}")]
    Body(String),
    /// The local store failed.
    #[error("store: {0}")]
    Store(StoreError),
    /// Anything else.
    #[error("internal: {0}")]
    Internal(String),
    /// A piece is not where its locator says.
    #[error("piece missing")]
    PieceMissing,
    /// A piece did not match its BLAKE3.
    #[error("piece corrupt")]
    PieceCorrupt,
    /// A request body sent nothing for [`s3::BODY_IDLE_SECS`].
    #[error("the request body stopped")]
    BodyTimeout,
    /// A request body kept sending but moved less than [`s3::limits::S3_BODY`]'s floor over a
    /// window: its slot costs the node more than it is worth. Told apart from
    /// [`NodeError::BodyTimeout`] so that the client is not told it sent nothing (X-DELTA-NODE-DATA-22).
    #[error("the request body was too slow")]
    BodyTooSlow,
    /// The bucket's quota has no room for the upload (its session could not hold the bytes).
    #[error("quota exceeded")]
    QuotaExceeded,
    /// A proposal got no answer and may still apply (ARCH27 K6): the client hears 503 as for
    /// [`NodeError::Unavailable`], but the node never undoes the steps before it as for a refusal
    /// and never proposes it again as if it had not been.
    #[error("may still apply: {0}")]
    MaybeApplied(String),
}

impl azlin_proto::outcome::MayHaveApplied for NodeError {
    fn may_have_applied(&self) -> bool {
        azlin_proto::outcome::Classified::failure(self).may_have_applied()
    }
}

/// What an error of the node's own operations says about the call that ended in it (RF13): the
/// proposal that was logged but whose answer did not come is the one `NoAnswer`, and a caller that
/// undoes or ends something on an error asks `failure()`, not the variant. Nothing here is
/// `Rejected` for an internal fault: a node error is never a licence to drop a payload.
impl azlin_proto::outcome::Classified for NodeError {
    fn failure(&self) -> azlin_proto::outcome::Failure {
        use azlin_proto::outcome::Failure;
        match self {
            // no leader, too few peers, throttled, a refused proposal: nothing was logged
            NodeError::Unavailable(_) => Failure::Busy,
            // the request itself or its limits judged the payload
            NodeError::TooLarge
            | NodeError::Body(_)
            | NodeError::BodyTimeout
            | NodeError::BodyTooSlow
            | NodeError::QuotaExceeded => Failure::Rejected,
            // the node's own fault: a person looks
            NodeError::Integrity
            | NodeError::Store(_)
            | NodeError::Internal(_)
            | NodeError::PieceMissing
            | NodeError::PieceCorrupt => Failure::Denied,
            // logged, and the answer did not come: it may still apply
            NodeError::MaybeApplied(_) => Failure::NoAnswer,
        }
    }
}

/// What a proposal forwarded to the leader came to: an answer for the client, or another
/// attempt (with why the last one failed, when it says).
#[derive(Debug)]
pub(crate) enum Forwarded {
    Done(Result<RaftResponse, NodeError>),
    Again(Option<String>),
}

/// One forwarded proposal's answer (ARCH27 K6). Only an answer that says nothing was logged
/// (not the leader; not sent) is tried again: a request the leader may have logged (a timeout, a
/// connection that broke off, an answer that does not decode) is never proposed a second time,
/// where it could apply twice (a second version, a 412 for its own write, a restore twice).
pub(crate) fn forwarded(answer: Result<ProposeReply, cluster::ClusterError>) -> Forwarded {
    match answer {
        Ok(ProposeReply::Applied(r)) => Forwarded::Done(Ok(r)),
        Ok(ProposeReply::NotLeader { .. }) => Forwarded::Again(None),
        Ok(ProposeReply::Unavailable(e)) => Forwarded::Done(Err(NodeError::Unavailable(e))),
        Ok(ProposeReply::MaybeApplied(e)) => Forwarded::Done(Err(NodeError::MaybeApplied(e))),
        Ok(ProposeReply::Error(e)) => Forwarded::Done(Err(NodeError::Internal(e))),
        // the leader refused to let this node speak for another: no retry changes that
        Err(cluster::ClusterError::Remote(403, why)) => Forwarded::Done(Err(NodeError::Internal(
            format!("the leader refused it: {why}"),
        ))),
        Err(e) if e.may_have_applied() => Forwarded::Done(Err(NodeError::MaybeApplied(format!(
            "the leader did not answer ({e}); it may still apply"
        )))),
        Err(e) => Forwarded::Again(Some(e.to_string())),
    }
}

/// The layout a "missing" mark is checked and stamped with (REVIEW28 B5-9): the verified block's.
/// A node that holds no verified block row (a replayed row, a rekey in the wrong order: the snapshot
/// drops a row it cannot verify) does not know `k`, and a mark made with the default (2, 1) on a
/// 4+2 block would leave a chunk with fewer than the four pieces it needs, so the mark waits.
pub(crate) fn mark_layout(layout: Option<Layout>) -> Result<Layout, ProposeError> {
    layout.ok_or_else(|| {
        ProposeError::NotProposed(
            "a missing mark waits: this node has no verified block row, so the layout's k is not known"
                .into(),
        )
    })
}

/// The overrides of production a node runs with (ARCH28 RF29, REVIEW28 X-AR4-10): the ids of the
/// rows of [`azlin_proto::shape::OVERRIDES`] its node.toml (as this build keeps it) and its flags
/// (`flags`, from [`Args::shape_flags`]) set, and `intervals-dev` when the loop
/// intervals of its `kind` are a dev build's: a node that is not in production shape says so, instead
/// of every result of a suite resting on a shape nobody recorded.
pub fn node_shape(kind: BuildKind, cfg: &NodeToml, flags: &[String]) -> Vec<String> {
    let probe = azlin_proto::shape::Probe {
        node: cfg,
        args: flags,
    };
    let mut ids: Vec<String> = azlin_proto::shape::active(&probe)
        .into_iter()
        .map(|o| o.id.to_string())
        .collect();
    if Intervals::of(kind) != Intervals::of(BuildKind::Release) {
        ids.push("intervals-dev".to_string());
    }
    ids
}

/// Everything one s3d holds, shared by its tasks and requests.
pub struct Node {
    /// node.toml as s3d read it at start (its `[dev]` part only in a dev build).
    pub cfg: NodeToml,
    /// What signs the rows of this server and names its disks. The seed itself is with the keyholder.
    pub store_keys: azlin_proto::keys::StoreKeys,
    /// How this server asks whoever has its secret keys: on a server the program beside it.
    pub keyholder: keyholder::Way,
    /// Where [`Node::cfg`] comes from, for `/admin/status` `node_toml`: the security suite checks that it
    /// is a file the guest cannot change (ARCH27 K9-3).
    pub node_toml: PathBuf,
    /// The admin token, rotated through `/admin/admin-token`.
    pub admin: admin::AdminToken,
    /// This node's id: the key of its `nodes` row, and its Raft id.
    pub node_id: u64,
    /// The node's name. Every request id starts with it.
    pub name: String,
    /// The running release's version. The upgrade loop compares `desired_release` with it.
    pub release: String,
    /// The control plane: the cached and unsealed snapshot from Turso.
    pub control: Arc<Control>,
    /// The volume store on this node's data disks.
    pub store: Arc<Store>,
    /// This node's Raft instance.
    pub raft: Arc<RaftNode>,
    /// The state machine over meta.db, also for local reads.
    pub sm: meta::StateMachine,
    /// The RPC client to the block's other nodes.
    pub cluster: Arc<ClusterClient>,
    /// The operator's signed papers: the lists of the databases, and what this server hands on to the others. None on a node without a
    /// map, as in the local test cluster.
    pub papers: Option<papers::Papers>,
    /// Who this node is on the links to the other servers, and who they are: the list is written again from
    /// the `nodes` rows on every poll.
    pub net: cluster::Net,
    /// The node is draining (an upgrade, a shutdown, `/admin/drain`). It then reports not ready, so
    /// the load balancer and its peers' upgrade gates see it, and its background work stops.
    pub draining: AtomicBool,
    /// Between the upgrade gate and the handover: peers see this node not ready, so no two nodes of
    /// a block prepare and drain at once.
    pub preparing: AtomicBool,
    /// Unix seconds when s3d started, for the uptime and `node_status`.
    pub started_at: i64,
    /// The sequence number of the next request id.
    pub req_seq: AtomicU64,
    /// Request counters and latencies, for `/admin/status` and the block stats.
    pub stats: status::Stats,
    /// The repair's and the slot audit's state.
    pub repair: repair::RepairState,
    /// Disk evacuations and rebalances.
    pub disks: disks::DiskOps,
    /// A weak link to the node's own `Arc`, set once by `start` ([`Node::self_arc`]).
    me: OnceLock<Weak<Node>>,
    /// (chunk, slot) pairs already queued for repair, so a piece found bad again is not marked
    /// again. Cleared past 100 000 entries.
    repair_queued: Mutex<HashSet<([u8; 16], u32)>>,
    /// Chunks with a "missing" mark in flight at this node as leader. One mark per chunk at a
    /// time, so two marks together cannot take a chunk below k locators.
    marking: Mutex<HashSet<[u8; 16]>>,
    /// The current 10 s window and the deletes per bucket in it ([`Node::delete_throttle`]).
    delete_window: Mutex<(i64, std::collections::HashMap<String, u32>)>,
    /// The address the S3 listener bound: for this node's requests to itself, and its URL when the
    /// `nodes` row names none.
    pub s3_addr: SocketAddr,
    /// Outgoing HTTP (the ops-bucket archive through our own S3 port, webhooks), resolving
    /// through [`Node::dns`].
    pub http: reqwest::Client,
    /// The node's resolver: every name s3d dials, iroh's too.
    pub dns: crate::util::dns::NodeResolver,
    /// The block's certificate the S3 port serves with node.toml `[tls] enabled`.
    pub tls: Arc<tls::BlockCert>,
    /// The highest release this node ran, and a downgrade the operator allowed.
    pub floor: Mutex<release_floor::Floor>,
    /// Where [`Node::floor`] is kept (in the state home).
    pub floor_path: PathBuf,
    /// The node's state home: every file of its own state is there, by the registry
    /// ([`state::StateFile`]).
    pub home: state::StateHome,
    /// How far the start got: what serves or acts on the cluster waits for it
    /// ([`startup::Startup`]).
    pub startup: startup::Startup,
    /// When this server last ran each of the leader's daily jobs ([`leader_jobs::LeaderJobs`]).
    pub jobs: leader_jobs::LeaderJobs,
    /// Signs the credentials that this server gives out while it leads the metadata group.
    pub signs: Arc<dyn meta::registry::issue::Signs>,
    /// The keys of the metadata group on this server. `signs` is the half of it that writes papers.
    pub keys: keyholder::Keys,
    /// What this server remembers of the visitors of links while it leads the metadata group. In memory only.
    pub visits: Visits,
    /// The row version each `bucket_frozen` record is of ([`status::refrozen`]).
    pub frozen_gens: crate::util::durable::Durable<std::collections::BTreeMap<String, i64>>,
    /// The cluster RPCs refused because they spoke for another node than their caller: turns
    /// them into rate-limited `cluster_identity` events.
    pub refusals: cluster::caller::Refusals,
    /// The shard disks and the map view the shard RPCs answer with. Set once the cluster map names
    /// this server's disks; until then the shard RPCs answer 503.
    pub shards: OnceLock<Arc<cluster::shards::ShardService>>,
    /// The placement-group engine: repair, backfill, scrub, the check and compaction on the
    /// shard disks. It idles until `shards` is set.
    pub pg: Arc<pg::PgEngine>,
    /// The data disks' burn-ins (`POST /admin/disks/burnin`), at most one per disk.
    pub burnins: Arc<burnin::BurnIns>,
    /// What the node watches on each data disk: the samples, the verdicts, the rows for Turso.
    pub disklife: disklife::DiskLife,
    /// Wakes the hardware report (`inventory::report_loop`) when disks appear, so a new disk
    /// reaches `server confirm` in seconds rather than at the next 10-minute look.
    pub inventory_due: tokio::sync::Notify,
    /// The garbage collection's last pass and its wake (`gc::gc_loop`, `/admin/gc-now`).
    pub gc: gc::GcState,
    /// The newest verified cluster map, prepared for placing and for checking receipts (the
    /// leader checks placed commits with it even without disks of its own).
    pub maps: Arc<placed::MapCache>,
    /// Placed storage, set with `shards`: writes and reads of placed chunks go through it; until
    /// it is set, writes take the block path.
    pub placed: OnceLock<Arc<placed::PlacedCtx>>,
    /// The Raft log's copies, for `/admin/status` (openraft holds the same store).
    pub meta_log: meta::LogStore,
    /// Where the metadata group's files are.
    pub meta_paths: placed::MetaPaths,
    /// The off-site copier's and restore's state, for `/admin/status` and `/admin/offsite`.
    pub offsite: offsite::Offsite,
    /// The memory budget computed at start: the index caches' size when the shard store opens,
    /// the object cache's limit, the pressure guard's floor; shown in `/admin/status`.
    pub memory: memory::budget::Budget,
    /// Object bytes as GETs read them (`memory::cache`): every chunk a GET streams goes through
    /// it. The state machine holds the same cache to give an overwritten name's blocks back.
    pub cache: Arc<memory::cache::ObjectCache>,
    /// Shrinks the object cache when the machine runs short of memory, and lets no large transfer begin while nobody can
    /// say how short it is (`memory::pressure::start`).
    pub pressure: memory::pressure::Guard,
    /// The ids of the overrides of production this node runs with ([`node_shape`]), for
    /// `/admin/status` `shape`.
    pub shape: Vec<String>,
}

impl Node {
    /// The node's own `Arc`. This cannot fail: `start` builds the node in an `Arc` and sets `me`
    /// before any task or request can reach it, and a request holds an `Arc` while it runs, so the
    /// weak link always upgrades.
    #[allow(clippy::expect_used)]
    pub fn self_arc(&self) -> Arc<Node> {
        self.me
            .get()
            .and_then(|w| w.upgrade())
            .expect("node is set up through Arc")
    }

    /// What this node runs as: [`BUILD`], and [`BuildKind::Dev`] in the local test cluster ([`begin_local`]).
    #[must_use]
    pub fn kind(&self) -> BuildKind {
        self.control.kind()
    }

    /// How often this node does its regular work.
    #[must_use]
    pub fn intervals(&self) -> Intervals {
        Intervals::of(self.kind())
    }

    pub fn layout(&self) -> Layout {
        let (k, m) = self.control.get().layout();
        Layout::new(k, m)
    }

    /// The block's layout from its verified row; none when this node holds no verified block row.
    /// [`Node::layout`] answers (2, 1) then, a guess that a read can live with and a decision that
    /// rests on `k` cannot (REVIEW28 B5-9: a mark stamped with k = 2 on a 4+2 block was as weak as
    /// the default).
    pub fn layout_verified(&self) -> Option<Layout> {
        self.control.get().block().map(|b| Layout::new(b.k, b.m))
    }

    pub fn my_slot(&self) -> u32 {
        self.control.get().my_slot.unwrap_or(0)
    }

    pub fn node_for_slot(&self, slot: u32) -> Option<u64> {
        self.control
            .get()
            .snap
            .node_by_slot(slot)
            .map(|n| n.id as u64)
    }

    pub fn next_request_id(&self) -> String {
        azlin_proto::errors::request_id(&self.name, self.req_seq.fetch_add(1, Ordering::Relaxed))
    }

    /// `/admin/status` `tls`: node.toml's `[tls]` and the certificate served.
    pub fn tls_status(&self) -> azlin_proto::admin_doc::TlsStatus {
        azlin_proto::admin_doc::TlsStatus {
            enabled: self.cfg.tls.enabled,
            plain_port: self.cfg.tls.plain_port,
            ..self.tls.status(now())
        }
    }

    pub fn public_url(&self) -> String {
        self.control
            .get()
            .my_node
            .as_ref()
            .map(|n| n.public_url.clone())
            .unwrap_or_else(|| format!("http://{}", self.s3_addr))
    }

    /// The URL and the client for a request to this node's own S3 port ([`self_url`]): the
    /// loopback, the public host as the TLS name.
    pub fn self_target(&self) -> (String, reqwest::Client) {
        let ip = if self.s3_addr.ip().is_unspecified() {
            std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
        } else {
            self.s3_addr.ip()
        };
        let local = SocketAddr::new(ip, self.s3_addr.port());
        let (url, pin) = self_url(&self.public_url(), self.cfg.tls.enabled, local);
        let pins: Vec<(String, SocketAddr)> = pin.into_iter().collect();
        let http =
            crate::util::http::build_client_pinned(Duration::from_secs(60), Some(&self.dns), &pins);
        (url, http)
    }

    /// Other nodes of the block, for `x-azlin-alt-endpoints`: where a client may retry.
    pub fn alt_endpoints(&self) -> Vec<String> {
        self.control
            .get()
            .peers()
            .iter()
            .map(|n| n.public_url.clone())
            .collect()
    }

    /// What an overwrite of `key` in `bucket` by `account` (a share, or none for the owner)
    /// frees: the stored size of the current version when it is charged there, else 0.
    pub async fn charged_size(
        &self,
        bucket: &str,
        key: &str,
        account: Option<&str>,
    ) -> Result<u64, ReadFailed> {
        let (bucket, key, account) = (
            bucket.to_string(),
            key.to_string(),
            account.map(String::from),
        );
        self.sm
            .read(move |db| {
                db.charged_size(&bucket, &key, account.as_deref())
                    .required("the size an overwrite frees")
            })
            .await
    }

    /// What `bucket` counts against its quota (ARCH27 K1-3, RF6): what it holds ([`held_in`]:
    /// its own bytes and those of shares that are no longer live) and what it retains past 1x of
    /// the quota (OD28), read through a reader connection (RF9). The front's write gate counts
    /// this; HeadBucket signs its two parts ([`s3::owner_usage_proof`]) and the token server adds
    /// them by the same rule ([`azlin_proto::usage::UsageProof::counted_against`]); the leader's
    /// stamp takes the parts outside `held` off the quota ([`seal_entry`]).
    pub async fn quota_count(&self, bucket: &str) -> Result<u64, ReadFailed> {
        Ok(self.quota_used(bucket).await?.all())
    }

    /// [`Self::quota_count`] in its two parts: what the leader compares with a line, and what it takes off
    /// the quota to make that line.
    pub async fn quota_used(&self, bucket: &str) -> Result<native::room::Used, ReadFailed> {
        let (b, st) = (bucket.to_string(), self.control.get());
        self.sm.read(move |db| used_in(db, &st.snap, &b)).await
    }

    /// What `share` holds in `bucket` against its cap (S14): its stored bytes and its parts.
    pub async fn share_held(&self, bucket: &str, share: &str) -> Result<u64, ReadFailed> {
        let (bucket, share) = (bucket.to_string(), share.to_string());
        self.sm
            .read(move |db| {
                db.share_held(&bucket, &share)
                    .required("the share's stored bytes")
            })
            .await
    }

    /// The unfinished uploads under `prefix` after the markers, at most `max`
    /// ([`meta::db::MetaDb::uploads`]).
    pub async fn uploads_list(
        &self,
        bucket: &str,
        prefix: &str,
        markers: (Option<&str>, Option<&str>),
        max: usize,
    ) -> Result<Vec<(String, String, i64)>, ReadFailed> {
        let (bucket, prefix) = (bucket.to_string(), prefix.to_string());
        let (key_marker, id_marker) =
            (markers.0.map(str::to_string), markers.1.map(str::to_string));
        self.sm
            .read(move |db| {
                db.uploads(
                    &bucket,
                    &prefix,
                    key_marker.as_deref(),
                    id_marker.as_deref(),
                    max,
                )
                .map_err(|e| ReadFailed(format!("the drive's unfinished uploads: {e}")))
            })
            .await
    }

    /// Deletes above 2,000 per bucket per 10 s (node_config `delete_rate_per_10s`) answer
    /// `SlowDown`. The count lives in the leader's memory; a bucket's first delete in a window
    /// here starts it from the deletes meta.db applied in that window already, so a new leader
    /// goes on counting where the last one was (ARCH27 PATTERN: the throttle started over at
    /// every leader change). Unread: refused, never counted from 0.
    pub async fn delete_throttle(&self, bucket: &str) -> Result<(), NodeError> {
        let limit: u32 = self
            .control
            .get()
            .config("delete_rate_per_10s")
            .and_then(|v| v.parse().ok())
            .unwrap_or(2000);
        let t = now() / 10;
        let known = {
            let w = self.delete_window.lock().unwrap_or_else(|p| p.into_inner());
            w.0 == t && w.1.contains_key(bucket)
        };
        let seed = if known {
            None
        } else {
            let b = bucket.to_string();
            let n = self
                .sm
                .read(move |db| db.deletes_since(&b, t.saturating_mul(10)))
                .await
                .map_err(|e| {
                    NodeError::Unavailable(format!("the bucket's recent deletes do not read: {e}"))
                })?;
            Some(u32::try_from(n).unwrap_or(u32::MAX))
        };
        let mut w = self.delete_window.lock().unwrap_or_else(|p| p.into_inner());
        if count_delete(&mut w, t, bucket, seed, limit) {
            Ok(())
        } else {
            Err(NodeError::Unavailable("delete rate limit".into()))
        }
    }

    // ---- metadata through the leader -----------------------------------------------------------------

    /// The leader, waiting for one (an election) out of what is left of the request's `budget`.
    async fn leader_or_wait(&self, budget: &mut Duration) -> Option<u64> {
        wait_for_leader(|| self.raft.leader(), budget).await
    }

    /// Stamps the time and the quota, then proposes locally (this node must be the leader).
    /// `from` is the server that proposes it (this one, or the peer a forward came from; 0 where
    /// the connection proved nobody), `id` the request id its proposer drew: once every node of
    /// the group reads protocol 6 the entry is logged as a [`RaftRequest::Proposed`] under it, so
    /// it applies once however often it is proposed (RF4).
    pub async fn propose_local(
        &self,
        mut req: RaftRequest,
        from: u64,
        id: Option<[u8; 16]>,
    ) -> Result<RaftResponse, ProposeError> {
        if matches!(req, RaftRequest::Proposed { .. }) {
            // the leader puts an entry under its request id itself, with its own from and time
            return Err(ProposeError::Fatal(
                "an entry proposed under a request id names it beside the entry".into(),
            ));
        }
        if !raft::entry_fits(&req) {
            // A forwarded entry whose sender did not check its size.
            return Err(ProposeError::NotProposed(format!(
                "an entry of {} chunk refs, over {}",
                raft::entry_chunks(&req),
                raft::MAX_CHUNKS_PER_ENTRY
            )));
        }
        // the delete throttle counts at the leader, so the limit holds per bucket across the block;
        // a lockdown's delete pause holds here too, whatever the forwarding node's snapshot said
        // (a move's sweep deletes as a client's delete does, a share's inside its Charged). The
        // pause is read from a control state fresh enough for writes, as the front reads it: a
        // leader whose poll lagged (a new one, Turso unreachable from it) let deletes through
        // a lockdown the block's other servers knew of
        if let RaftRequest::Delete { bucket, .. } | RaftRequest::DeleteMoved { bucket, .. } =
            req.uncharged()
        {
            if !self.control.is_fresh() {
                self.control.refresh_now().await;
            }
            let st = self.control.get();
            let until = st.bucket(bucket).and_then(|b| b.lockdown_until);
            // the pause is a wait: it ends at a time that the servers agree on
            let agreed = self.raft.agreed_now().await?;
            if let Some(why) = delete_pause_refusal(
                self.control.is_fresh(),
                until,
                azlin_proto::units::UnixSecs::new(raft::clock::stamps::in_an_entry(agreed)),
            ) {
                return Err(ProposeError::NotProposed(why));
            }
            self.delete_throttle(bucket)
                .await
                .map_err(|e| ProposeError::NotProposed(e.to_string()))?;
        }
        // A "missing" mark never leaves a chunk below k locators; one mark per chunk at a time.
        let _mark = match &req {
            RaftRequest::PieceRelocated {
                chunk_id,
                slot,
                locator: None,
            }
            | RaftRequest::PieceMissing { chunk_id, slot, .. } => {
                Some(self.guard_mark(*chunk_id, *slot).await?)
            }
            _ => None,
        };
        // and apply checks it again with the layout's k once the group reads protocol 7: two
        // marks across a leader change both passed the check above (keep-k)
        // (the leader's k, whatever a proposer put there)
        let speaks_7 = matches!(req, RaftRequest::PieceRelocated { locator: None, .. })
            && self.raft.speaks(azlin_proto::raft::KEEP_K_PROTOCOL).await;
        let mark = match &req {
            RaftRequest::PieceMissing { chunk_id, slot, .. } => Some((*chunk_id, *slot)),
            RaftRequest::PieceRelocated {
                chunk_id,
                slot,
                locator: None,
            } if speaks_7 => Some((*chunk_id, *slot)),
            _ => None,
        };
        if let Some((chunk_id, slot)) = mark {
            let k = u32::try_from(mark_layout(self.layout_verified())?.k).unwrap_or(u32::MAX);
            req = RaftRequest::PieceMissing { chunk_id, slot, k };
        }
        // a placed commit counts only with receipts that save every chunk under the newest map
        placed::check_proof(&self.maps, &mut req)?;
        // another server's liveness report speaks only of its own disks
        if let RaftRequest::Liveness {
            reporter, entries, ..
        } = &req
        {
            if u64::from(*reporter) != self.node_id {
                let pairs: Vec<_> = entries.iter().map(|f| f.pair()).collect();
                let ok = self
                    .control
                    .map()
                    .and_then(|m| m.current())
                    .is_some_and(|c| placed::own_report_ok(&c.map, *reporter, &pairs));
                if !ok {
                    return Err(ProposeError::NotProposed(
                        "a liveness report about another server's disks".into(),
                    ));
                }
            }
        }
        // a server's drain advice names only its own disks (R07)
        if let RaftRequest::DrainAdvice {
            reporter, disks, ..
        } = &req
        {
            let pairs: Vec<_> = disks
                .iter()
                .map(|d| {
                    use azlin_proto::placement::liveness::{Liveness, Subject};
                    (Subject::Disk(*d), Liveness::Up)
                })
                .collect();
            let ok = self
                .control
                .map()
                .and_then(|m| m.current())
                .is_some_and(|c| placed::own_report_ok(&c.map, *reporter, &pairs));
            if !ok {
                return Err(ProposeError::NotProposed(
                    "drain advice about another server's disks".into(),
                ));
            }
        }
        // the rest is the leader's own seal over its state machine and control rows (seal_entry)
        let speaks = self.raft.speaks(azlin_proto::raft::PROPOSED_PROTOCOL).await;
        // the time comes from the clocks of the group and not from this server's own: a leader whose clock jumps
        // ahead would end every wait at once
        let stamp = self.raft.stamp().await?;
        let sealed = self.seal(req.clone(), from, id, speaks, &stamp).await;
        let sealed = match sealed {
            Err(SealRefusal::UnknownBucket(_)) => {
                // a bucket made a moment ago may be newer than this leader's last poll
                self.control.refresh_now().await;
                self.seal(req, from, id, speaks, &stamp).await
            }
            other => other,
        };
        let req = sealed.map_err(|e| match e {
            SealRefusal::UnknownBucket(why) | SealRefusal::Refused(why) => {
                ProposeError::NotProposed(why)
            }
            SealRefusal::Failed(why) => ProposeError::Fatal(why),
        })?;
        self.raft.propose_to_log(req).await
    }

    /// [`seal_entry`] over this node's state machine and control rows, with the time of the group.
    async fn seal(
        &self,
        req: RaftRequest,
        from: u64,
        id: Option<[u8; 16]>,
        group_speaks_6: bool,
        stamp: &azlin_timeguard::Stamp,
    ) -> Result<RaftRequest, SealRefusal> {
        let st = self.control.get();
        let me = self.node_id;
        let (now, sure) = (raft::clock::stamps::in_an_entry(stamp.time), stamp.sure);
        self.sm
            .read(move |db| {
                let view = LeaderView {
                    db,
                    snap: &st.snap,
                    frozen_bytes: &st.frozen_bytes,
                    now,
                    sure,
                    me,
                    group_speaks_6,
                };
                seal_entry(&view, req, from, id)
            })
            .await
    }

    /// At the leader, before a `PieceRelocated { locator: None }`: no other mark of the chunk
    /// in flight, and the chunk keeps at least k other locators. The guard ends the in-flight entry.
    async fn guard_mark(
        &self,
        chunk_id: [u8; 16],
        slot: u32,
    ) -> Result<MarkGuard<'_>, ProposeError> {
        // the k a mark is checked with is the verified block's, never the default (B5-9)
        let layout = mark_layout(self.layout_verified())?;
        {
            let mut set = self.marking.lock().unwrap_or_else(|p| p.into_inner());
            if !set.insert(chunk_id) {
                return Err(ProposeError::NotProposed(
                    "another missing mark of this chunk is in flight".into(),
                ));
            }
        }
        let guard = MarkGuard {
            set: &self.marking,
            id: chunk_id,
        };
        // unread: no mark on a doubt, it could leave the chunk below k
        let chunk = match self.sm.read(move |db| db.chunk(&chunk_id)).await {
            Read::Found(c) => Some(c),
            Read::Absent => None,
            Read::Failed(e) => return Err(ProposeError::Fatal(e)),
        };
        if let Some(c) = chunk {
            let k = layout.k;
            if !repair::mark_keeps_k(&c.pieces, slot, k) {
                let left = c.pieces.iter().filter(|p| p.is_some()).count();
                crate::event!(
                    log::Level::Error,
                    "piece_lost",
                    "chunk {}: the piece in slot {slot} reads absent and the chunk has {left} locator(s) for k = {k}; the locator stays (a disk may come back)",
                    azlin_proto::hex(&chunk_id)
                );
                return Err(ProposeError::NotProposed(format!(
                    "chunk {} would keep fewer than {k} pieces",
                    azlin_proto::hex(&chunk_id)
                )));
            }
        }
        Ok(guard)
    }

    /// Proposes here when leader, else forwards to the leader; retries once over an election.
    /// The entry goes under a request id drawn here, the same on every attempt: an attempt whose
    /// answer was lost (a timeout, a leader that changed) and that applied anyway is not applied
    /// again, the next one gets its answer (K2-3).
    pub async fn propose(&self, req: RaftRequest) -> Result<RaftResponse, NodeError> {
        self.propose_with_id(req, azlin_proto::raft::new_request_id())
            .await
    }

    /// [`Node::propose`] under request id `id`: the same entry proposed again under the same id
    /// (after an answer that never came, or by a new leader for the same operator's order) gets
    /// the first answer, and nothing applies twice (RF4).
    pub async fn propose_with_id(
        &self,
        req: RaftRequest,
        id: [u8; 16],
    ) -> Result<RaftResponse, NodeError> {
        // An entry too big for Raft to replicate in time is refused before it is sent.
        if !raft::entry_fits(&req) {
            return Err(NodeError::TooLarge);
        }
        propose::propose(self, &req, id).await
    }

    async fn at_leader<T, F, Fut>(
        &self,
        path: &str,
        body: &impl serde::Serialize,
        local: F,
    ) -> Result<T, NodeError>
    where
        T: serde::de::DeserializeOwned,
        F: Fn() -> Fut,
        Fut: Future<Output = Result<T, NodeError>>,
    {
        let mut last = String::new();
        let mut wait = LEADER_WAIT;
        for attempt in 0..PROPOSE_ATTEMPTS {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(200 * u64::from(attempt))).await;
            }
            let Some(leader) = self.leader_or_wait(&mut wait).await else {
                last = "no leader".into();
                continue;
            };
            if leader == self.node_id {
                match self.raft.ensure_linearizable().await {
                    Ok(()) => return local().await,
                    Err(ProposeError::NotLeader(_)) => continue,
                    // a read check logs nothing: none of these may apply anything
                    Err(ProposeError::NotProposed(e) | ProposeError::MaybeApplied(e)) => {
                        return Err(NodeError::Unavailable(e))
                    }
                    Err(ProposeError::Fatal(e)) => return Err(NodeError::Internal(e)),
                }
            }
            match self
                .cluster
                .post::<_, Option<T>>(leader, path, body, Duration::from_secs(15))
                .await
            {
                Ok(Some(v)) => return Ok(v),
                Ok(None) => continue, // the peer stopped being leader
                Err(e) => last = e.to_string(),
            }
        }
        Err(NodeError::Unavailable(format!("no majority: {last}")))
    }

    /// Has the leader of the metadata group answer a question for a new credential.
    pub async fn refresh(&self, asked: &AskedRefresh) -> Result<Refreshed, NodeError> {
        self.at_leader("/rpc/registry/refresh", asked, || async {
            issue::refresh(self, asked).await
        })
        .await
    }

    /// Has the leader of the metadata group sign a paper that says who somebody is in his account.
    pub async fn assert_member(&self, asked: &AskedPaper) -> Result<Paper, NodeError> {
        self.at_leader("/rpc/registry/member", asked, || async {
            member::assert_member(self, asked).await
        })
        .await
    }

    /// Has the leader of the metadata group answer somebody who has the address of a link.
    pub async fn visit(&self, asked: &AskedVisit) -> Result<Visited, NodeError> {
        self.at_leader("/rpc/registry/visit", asked, || async {
            visitors::visit(self, &self.visits, asked).await
        })
        .await
    }

    /// Has the leader of the metadata group look for an object for somebody. Whether he may see it is looked up beside it.
    pub async fn row_for(&self, asked: &AskedRow) -> Result<RowSays, NodeError> {
        self.at_leader("/rpc/registry/row", asked, || async {
            row::row(&self.sm, asked, self.clock()).await
        })
        .await
    }

    /// What time it is on this server.
    fn clock(&self) -> azlin_regbase::LeaderTime {
        azlin_regbase::LeaderTime::from_secs(u64::try_from(crate::util::now()).unwrap_or(0))
    }

    /// The time of the metadata group: what the server that leads it would write into an entry now. So a device that hears it finds no
    /// entry of the future in a list. While the servers do not agree on the time nobody gets one: a device that waits for the end of its
    /// 48 hours would take a false one for the end.
    pub async fn group_time(&self) -> Result<azlin_regbase::LeaderTime, NodeError> {
        let seconds: u64 = self
            .at_leader("/rpc/registry/time", &(), || self.time_here())
            .await?;
        Ok(azlin_regbase::LeaderTime::from_secs(seconds))
    }

    /// What this server says while it leads the group.
    async fn time_here(&self) -> Result<u64, NodeError> {
        let stamp = self.raft.stamp().await;
        let stamp = stamp.map_err(|why| NodeError::Unavailable(why.to_string()))?;
        match stamp.sure {
            Sure::Agreed => Ok(stamp.time.as_secs()),
            Sure::NotAgreed => Err(NodeError::Unavailable(
                "the servers do not agree on the time now".into(),
            )),
        }
    }

    /// Linearizable read of an object's metadata.
    pub async fn meta_get(
        &self,
        bucket: &str,
        key: &str,
        include_deleted: bool,
    ) -> Result<Option<ObjectMeta>, NodeError> {
        let req = rpc::MetaGet {
            bucket: bucket.into(),
            key: key.into(),
            include_deleted,
        };
        let reply: rpc::MetaReply = self
            .at_leader("/rpc/meta/get", &req, || async {
                self.local_meta_get(&req).await
            })
            .await?;
        Ok(reply.meta)
    }

    async fn local_meta_get(&self, req: &rpc::MetaGet) -> Result<rpc::MetaReply, NodeError> {
        let (bucket, key, deleted) = (req.bucket.clone(), req.key.clone(), req.include_deleted);
        let meta = self
            .sm
            .read(move |db| db.object(&bucket, &key, deleted))
            .await
            .map_err(|e| NodeError::Internal(e.to_string()))?;
        let deleted_at = meta.as_ref().and_then(|m| m.deleted_at);
        Ok(rpc::MetaReply { meta, deleted_at })
    }

    pub async fn meta_list(
        &self,
        bucket: &str,
        prefix: &str,
        delimiter: Option<&str>,
        start_after: Option<&str>,
        max_keys: u32,
    ) -> Result<ListPage, NodeError> {
        let req = rpc::MetaList {
            bucket: bucket.into(),
            prefix: prefix.into(),
            delimiter: delimiter.map(String::from),
            start_after: start_after.map(String::from),
            max_keys,
        };
        let reply: rpc::ListReply = self
            // A page has the version of each object. A server of a release without it answers under another
            // path, so its pages are never read as these: it says that it does not know this one.
            .at_leader("/rpc/meta/objects", &req, || async {
                self.local_meta_list(&req).await
            })
            .await?;
        Ok(reply.page)
    }

    async fn local_meta_list(&self, req: &rpc::MetaList) -> Result<rpc::ListReply, NodeError> {
        let req = req.clone();
        let page = self
            .sm
            .read(move |db| {
                db.list(
                    &req.bucket,
                    &req.prefix,
                    req.delimiter.as_deref(),
                    req.start_after.as_deref(),
                    req.max_keys,
                )
            })
            .await
            .map_err(|e| NodeError::Internal(e.to_string()))?;
        Ok(rpc::ListReply { page })
    }

    pub async fn upload_get(
        &self,
        bucket: &str,
        upload_id: &str,
    ) -> Result<Option<rpc::UploadMeta>, NodeError> {
        let req = rpc::UploadGet {
            bucket: bucket.into(),
            upload_id: upload_id.into(),
        };
        let reply: Option<rpc::UploadMeta> = self
            .at_leader("/rpc/meta/upload", &req, || async {
                self.local_upload_get(&req).await
            })
            .await?;
        Ok(reply)
    }

    async fn local_upload_get(
        &self,
        req: &rpc::UploadGet,
    ) -> Result<Option<rpc::UploadMeta>, NodeError> {
        let (bucket, id) = (req.bucket.clone(), req.upload_id.clone());
        self.sm
            .read(move |db| db.upload(&bucket, &id))
            .await
            .map_err(|e| NodeError::Internal(e.to_string()))
    }

    // ---- pieces ------------------------------------------------------------------------------------

    /// Records a piece as garbage on its owner (a write that was never committed).
    pub async fn garbage(&self, slot: u32, loc: &Locator) {
        if loc.disk == remote::REMOTE_DISK {
            // the remote object is removed by the leader's reconciliation once no chunk references it
            return;
        }
        if slot == self.my_slot() {
            self.store.add_garbage(loc);
            return;
        }
        if let Some(n) = self.node_for_slot(slot) {
            // garbage is only bytes counted for a later compaction: a lost note costs space, not
            // data; logged at debug
            if let Err(e) = self
                .cluster
                .post::<_, ()>(n, "/rpc/piece/garbage", loc, Duration::from_secs(5))
                .await
            {
                log::debug!("garbage note to node {n}: {e}");
            }
        }
    }

    /// A piece was found missing or corrupt while reading: record it for repair, once.
    pub async fn queue_repair(&self, chunk: &ChunkRef, slot: u32) {
        {
            let mut q = self.repair_queued.lock().unwrap_or_else(|p| p.into_inner());
            if q.len() > 100_000 {
                q.clear();
            }
            if !q.insert((chunk.id, slot)) {
                return;
            }
        }
        // a missing piece that repair rebuilds is not a lost one: `piece_lost` (an error) is
        // the chunk that cannot be rebuilt, and the watcher pages on it as data lost
        log::warn!(target: "azlin::piece_missing", "piece of chunk {} in slot {slot} missing or corrupt; queued for repair", azlin_proto::hex(&chunk.id));
        if let Err(e) = self.mark_missing(chunk, slot).await {
            log::warn!(target: "azlin::piece_missing", "chunk {}: the missing mark for slot {slot} was not recorded: {e}", azlin_proto::hex(&chunk.id));
        }
    }

    /// Marks the piece of `slot` missing through Raft (the repair loop rebuilds it). The leader
    /// refuses a mark that would leave the chunk fewer than k locators.
    pub async fn mark_missing(&self, chunk: &ChunkRef, slot: u32) -> Result<(), NodeError> {
        self.propose(RaftRequest::PieceRelocated {
            chunk_id: chunk.id,
            slot,
            locator: None,
        })
        .await
        .map(|_| ())
    }

    /// Whether this node serves clients (`/health`, `ping.ready`): ready to work, and a newcomer
    /// only once its first slot audit marked what its slot misses.
    pub fn is_ready(&self) -> (bool, String) {
        self.readiness().serves()
    }

    /// What the background work needs (repair, the slot audit): the control plane, a leader, the
    /// log caught up, not draining, the control cache fresh.
    pub fn is_ready_to_work(&self) -> (bool, String) {
        self.readiness().works()
    }

    fn readiness(&self) -> Readiness {
        readiness_of(
            &self.raft.metrics(),
            self.raft.own_copy(),
            ControlState {
                removed: self.control.removed(),
                loaded: self.control.is_loaded(),
                fresh: self.control.is_fresh(),
            },
            self.draining.load(Ordering::Relaxed),
            &self.repair.audit,
            &self.startup,
        )
    }
}

/// What the control plane says for the readiness.
#[derive(Debug, Clone, Copy, Default)]
pub struct ControlState {
    pub removed: bool,
    pub loaded: bool,
    pub fresh: bool,
}

/// The node's readiness from its parts ([`Node::readiness`], `/health`, `ping.ready`): the Raft
/// metrics, the control plane, draining, the newcomer's audit and the start (a seam the tests
/// drive with a start at each stage).
pub fn readiness_of(
    m: &raft::Metrics,
    copy: raft::OwnCopy,
    control: ControlState,
    draining: bool,
    audit: &repair::AuditState,
    startup: &startup::Startup,
) -> Readiness {
    Readiness {
        removed: control.removed,
        loaded: control.loaded,
        draining,
        // a core a storage failure stopped keeps its last leader in the metrics: not ready
        // until it runs again (R04)
        leader: raft_leader_ok(m),
        copy,
        fresh: control.fresh,
        auditing: audit.gating(),
        starting: startup.not_serving(),
    }
}

/// Whether Raft has a leader this node serves under: a core a storage failure stopped keeps its
/// last leader in the metrics, so the leader counts only while the core runs (R04).
fn raft_leader_ok(m: &raft::Metrics) -> bool {
    m.current_leader.is_some() && m.running_state.is_ok()
}

/// What a node's readiness is judged from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Readiness {
    /// This node's `nodes` row is gone.
    pub removed: bool,
    /// The control plane's cache was loaded once.
    pub loaded: bool,
    pub draining: bool,
    /// Raft has a leader.
    pub leader: bool,
    /// How far this server's copy of the metadata is.
    pub copy: raft::OwnCopy,
    /// The control cache is fresh enough for writes ([`control::Control::is_fresh`]).
    pub fresh: bool,
    /// The first slot audit of a newcomer runs.
    pub auditing: bool,
    /// The start has not decided the placed storage or seen the cluster's liveness yet
    /// ([`startup::Startup::not_serving`]): why.
    pub starting: Option<&'static str>,
}

impl Readiness {
    /// What every answer needs: in the block, the control plane loaded, not draining, a
    /// leader, the log caught up.
    fn base(&self) -> (bool, String) {
        if self.removed {
            return (
                false,
                "not in the block any more: this node's nodes row is gone".into(),
            );
        }
        if !self.loaded {
            return (false, "control plane not loaded".into());
        }
        if self.draining {
            return (false, "draining".into());
        }
        if !self.leader {
            return (false, "no raft leader".into());
        }
        match self.copy {
            raft::OwnCopy::UpToDate => (true, "ok".into()),
            raft::OwnCopy::Behind => (false, "raft log not caught up".into()),
            raft::OwnCopy::NotKnown => (
                false,
                "no word from the other servers of the metadata group: how far this server's copy is, is not known"
                    .into(),
            ),
        }
    }

    /// Whether the node takes requests (`/health`, which the load balancer follows). A stale
    /// control cache does not stop it: each write is refused with 503 `unavailable`, the reads
    /// go on from the cache, as the design's failure table has it for an unreachable Turso.
    pub fn serves(&self) -> (bool, String) {
        let (ok, why) = self.base();
        if !ok {
            return (false, why);
        }
        if self.auditing {
            return (
                false,
                "refilling the slot: the first slot audit is running".into(),
            );
        }
        if let Some(why) = self.starting {
            return (false, why.into());
        }
        if !self.fresh {
            return (
                true,
                "serving reads; writes refused: the control cache is stale".into(),
            );
        }
        (true, why)
    }

    /// Whether the background work runs (repair, the slot audit).
    pub fn works(&self) -> (bool, String) {
        let (ok, why) = self.base();
        if !ok {
            return (false, why);
        }
        if !self.fresh {
            return (false, "control cache stale".into());
        }
        (true, why)
    }
}

impl RpcHandler for Node {
    fn handle(
        &self,
        peer: cluster::Peer,
        method: String,
        path: String,
        headers: http::HeaderMap,
        body: Bytes,
    ) -> Pin<Box<dyn Future<Output = (StatusCode, Bytes)> + Send + '_>> {
        Box::pin(async move {
            match self.dispatch(peer, &method, &path, &headers, body).await {
                Ok(b) => (StatusCode::OK, b),
                Err((st, msg)) => (st, Bytes::from(msg)),
            }
        })
    }
}

type RpcResult = Result<Bytes, (StatusCode, String)>;

/// Ends a chunk's in-flight missing mark at the leader, however the proposal ends.
struct MarkGuard<'a> {
    /// The node's in-flight marks ([`Node::marking`]).
    set: &'a Mutex<HashSet<[u8; 16]>>,
    /// The chunk to take out of `set` on drop.
    id: [u8; 16],
}

impl Drop for MarkGuard<'_> {
    fn drop(&mut self) {
        self.set
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.id);
    }
}

/// The `/rpc/propose` arm, in its order (RF4): the proposal is decoded; one that carries a
/// request id inside the entry is refused; the authority table is asked (`authorize`); only an
/// authorized one is proposed (`propose_local`), and only at the leader - elsewhere the answer
/// names it. A refused one never reaches `propose_local` (TESTREVIEW27 mod.rs:3803: the order
/// was checked as text only).
async fn propose_arm<L, LF, P, PF>(
    body: &[u8],
    unread: Option<raft::Unread>,
    authorize: impl FnOnce(&RaftRequest) -> Result<(), (StatusCode, String)>,
    leader: L,
    node_id: u64,
    propose_local: P,
) -> Result<Bytes, (StatusCode, String)>
where
    L: Fn() -> LF,
    LF: std::future::Future<Output = Option<u64>>,
    P: FnOnce(RaftRequest, Option<[u8; 16]>) -> PF,
    PF: std::future::Future<Output = Result<RaftResponse, ProposeError>>,
{
    let (request, id) = rpc::Propose::decode_with_id(body).map_err(bad)?;
    if matches!(request, RaftRequest::Proposed { .. }) {
        // the leader alone puts an entry under its request id, with who sent it
        return Err(bad(
            "a proposal names its request id beside the entry, never inside it",
        ));
    }
    // A node that holds no membership - no core runs here, or its core has not reported yet - tells a
    // member of the group from a stranger no better than it leads: it is not the leader, whoever
    // forwards. `authorize` would refuse the member as a stranger with a 403 and a `cluster_identity`
    // event ("compromised?"), and the forwarder would call that an internal error
    // (X-DELTA-NODE-INIT-27). Not the leader is the truthful answer; the forwarder asks again.
    if let Some(why) = unread {
        log::info!(target: "azlin::raft", "a forwarded proposal reached a node that holds no membership ({}): not the leader", why.why());
        return Ok(Bytes::from(rpc::encode(&ProposeReply::NotLeader {
            leader: leader().await,
        })));
    }
    authorize(&request)?;
    let reply = if leader().await != Some(node_id) {
        ProposeReply::NotLeader {
            leader: leader().await,
        }
    } else {
        match propose_local(request, id).await {
            Ok(r) => ProposeReply::Applied(r),
            Err(ProposeError::NotLeader(l)) => ProposeReply::NotLeader { leader: l },
            Err(ProposeError::NotProposed(e)) => ProposeReply::Unavailable(e),
            Err(ProposeError::MaybeApplied(e)) => ProposeReply::MaybeApplied(e),
            Err(ProposeError::Fatal(e)) => ProposeReply::Error(e),
        }
    };
    Ok(Bytes::from(rpc::encode(&reply)))
}

/// The answer of `POST /rpc/piece/get` for what the store said about the piece: its bytes, the
/// peers' agreed "corrupt" ([`cluster::PIECE_CORRUPT`]) when the copy failed its check, an
/// internal error for anything else.
pub(crate) fn piece_get_answer(read: Result<Bytes, StoreError>) -> RpcResult {
    match read {
        Ok(b) => Ok(b),
        Err(StoreError::Corrupt { .. }) => Err((
            cluster::PIECE_CORRUPT.0,
            cluster::PIECE_CORRUPT.1.to_string(),
        )),
        Err(e) => Err(internal(e)),
    }
}

fn bad(e: impl std::fmt::Display) -> (StatusCode, String) {
    (StatusCode::BAD_REQUEST, e.to_string())
}

fn internal(e: impl std::fmt::Display) -> (StatusCode, String) {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

impl Node {
    /// Refuses a request whose `claimed` node is not the node `peer` proved to be (403), with a
    /// `cluster_identity` event.
    fn speaks_for_itself(
        &self,
        peer: cluster::Peer,
        rpc: &'static str,
        claimed: Option<u64>,
    ) -> Result<(), (StatusCode, String)> {
        cluster::caller::admit(&self.refusals, rpc, self.caller_node(peer), claimed)
    }

    /// The node of the block a connection proved to be, by its id.
    fn caller_node(&self, peer: cluster::Peer) -> Option<u64> {
        match peer {
            cluster::Peer::Server(id) => self.net.nodes().node_of(&id),
            cluster::Peer::Plain => None,
        }
    }

    /// Whether node `id` answers this one, for the status.
    pub(crate) fn link_of(&self, id: i64) -> azlin_proto::admin_doc::PeerLink {
        use azlin_proto::admin_doc::PeerLink;
        match u64::try_from(id) {
            Ok(id) if id == self.node_id => PeerLink::ThisNode,
            Ok(id) => self.cluster.standing(id),
            // no server has a number below zero
            Err(_) => PeerLink::NotListed,
        }
    }

    async fn dispatch(
        &self,
        peer: cluster::Peer,
        method: &str,
        path: &str,
        headers: &http::HeaderMap,
        body: Bytes,
    ) -> RpcResult {
        match (method, path) {
            ("POST", "/raft/append") => {
                let req: openraft::raft::AppendEntriesRequest<raft::TypeConfig> =
                    rpc::decode(&body).map_err(bad)?;
                self.speaks_for_itself(peer, "raft append", req.vote.leader_id.voted_for())?;
                if !self.raft.has_core() {
                    return Err((
                        StatusCode::SERVICE_UNAVAILABLE,
                        "raft core not running".into(),
                    ));
                }
                let r = self.raft.append(req).await.map_err(internal)?;
                Ok(Bytes::from(rpc::encode(&r)))
            }
            ("POST", "/raft/vote") => {
                let req: openraft::raft::VoteRequest<u64> = rpc::decode(&body).map_err(bad)?;
                let candidate = req.vote.leader_id.voted_for();
                self.speaks_for_itself(peer, "raft vote", candidate)?;
                let map = self.control.map().and_then(|map| map.current());
                let map = map.as_ref().map(|current| &current.map);
                let known = self.raft.knows_voters();
                if candidate.is_some_and(|c| !placed::may_vote_for(map, known, c)) {
                    return Err((
                        StatusCode::FORBIDDEN,
                        "this node knows no voters and gives a removed server no vote".into(),
                    ));
                }
                // through the node: a node that lost its vote waits before it grants one (R37)
                let r = self.raft.vote(req).await.map_err(internal)?;
                Ok(Bytes::from(rpc::encode(&r)))
            }
            ("POST", "/raft/snapshot") => {
                let req: openraft::raft::InstallSnapshotRequest<raft::TypeConfig> =
                    rpc::decode(&body).map_err(bad)?;
                self.speaks_for_itself(peer, "raft snapshot", req.vote.leader_id.voted_for())?;
                let Some(raft) = self.raft.handle() else {
                    return Err((
                        StatusCode::SERVICE_UNAVAILABLE,
                        "raft core not running".into(),
                    ));
                };
                #[allow(deprecated)]
                let r = raft.install_snapshot(req).await.map_err(internal)?;
                Ok(Bytes::from(rpc::encode(&r)))
            }
            ("PUT", "/rpc/piece") => {
                let id = headers
                    .get("x-chunk")
                    .and_then(|v| v.to_str().ok())
                    .and_then(azlin_proto::hex_decode)
                    .and_then(|v| <[u8; 16]>::try_from(v).ok())
                    .ok_or_else(|| bad("x-chunk"))?;
                let cold = headers.get("x-cold").map(|v| v == "1").unwrap_or(false);
                let loc = self
                    .store
                    .put_piece(id, body, cold)
                    .await
                    .map_err(internal)?;
                Ok(Bytes::from(rpc::encode(&loc)))
            }
            ("POST", "/rpc/piece/get") => {
                let loc: Locator = rpc::decode(&body).map_err(bad)?;
                piece_get_answer(self.store.get_piece(&loc).await)
            }
            ("POST", "/rpc/piece/garbage") => {
                // garbage notes steer the block store's compaction: only a node of the block
                // sends them (K12-1)
                if matches!(peer, cluster::Peer::Server(_)) && self.caller_node(peer).is_none() {
                    return Err((
                        StatusCode::FORBIDDEN,
                        "a garbage note from an id that no single node of the block has".into(),
                    ));
                }
                let loc: Locator = rpc::decode(&body).map_err(bad)?;
                self.store.add_garbage(&loc);
                Ok(Bytes::from(rpc::encode(&())))
            }
            ("POST", "/rpc/propose") => {
                // RF4 (K12-1, R29): the authority table says who may have the leader log each
                // entry. The leader's own ticks and the operator's orders never come from a peer
                // (a forwarded Retention { purge: [(b, i64::MAX)] } would purge every deleted
                // version now, a GcDone { before: i64::MAX } empty every delete queue, a
                // Restore tombstone a drive's newer writes), a server's report only from that
                // server, anything else only from a server of this group
                let (members, unread) = match self.raft.membership() {
                    raft::Membership::Read(m) => (m.into_keys().collect::<Vec<u64>>(), None),
                    raft::Membership::Unread(why) => (Vec::new(), Some(why)),
                };
                let caller = self.caller_node(peer);
                propose_arm(
                    &body,
                    unread,
                    |request| {
                        cluster::caller::authorize(
                            &self.refusals,
                            caller,
                            matches!(peer, cluster::Peer::Server(_)),
                            request,
                            |n| members.contains(&n),
                            |slot| self.node_for_slot(slot),
                        )
                    },
                    || self.raft.leader(),
                    self.node_id,
                    // the proposer is the node the connection proved (RF4)
                    |request, id| self.propose_local(request, caller.unwrap_or(0), id),
                )
                .await
            }
            ("POST", "/rpc/meta/get") => {
                let req: rpc::MetaGet = rpc::decode(&body).map_err(bad)?;
                let r = match self.raft.ensure_linearizable().await {
                    Ok(()) => Some(self.local_meta_get(&req).await.map_err(internal)?),
                    Err(_) => None,
                };
                Ok(Bytes::from(rpc::encode(&r)))
            }
            ("POST", "/rpc/registry/applied") => {
                let r = match self.raft.ensure_linearizable().await {
                    Ok(()) => Some(look::applied(self).map_err(internal)?),
                    Err(_) => None,
                };
                Ok(Bytes::from(rpc::encode(&r)))
            }
            ("POST", "/rpc/registry/time") => {
                let r = match self.raft.ensure_linearizable().await {
                    Ok(()) => Some(self.time_here().await.map_err(internal)?),
                    Err(_) => None,
                };
                Ok(Bytes::from(rpc::encode(&r)))
            }
            ("POST", "/rpc/registry/refresh") => {
                let asked = rpc::decode(&body).map_err(bad)?;
                let r = match self.raft.ensure_linearizable().await {
                    Ok(()) => Some(issue::refresh(self, &asked).await.map_err(internal)?),
                    Err(_) => None,
                };
                Ok(Bytes::from(rpc::encode(&r)))
            }
            ("POST", "/rpc/registry/member") => {
                let asked = rpc::decode(&body).map_err(bad)?;
                let r = match self.raft.ensure_linearizable().await {
                    Ok(()) => {
                        let signed = member::assert_member(self, &asked).await;
                        Some(signed.map_err(internal)?)
                    }
                    Err(_) => None,
                };
                Ok(Bytes::from(rpc::encode(&r)))
            }
            ("POST", "/rpc/registry/visit") => {
                let asked = rpc::decode(&body).map_err(bad)?;
                let r = match self.raft.ensure_linearizable().await {
                    Ok(()) => {
                        let said = visitors::visit(self, &self.visits, &asked).await;
                        Some(said.map_err(internal)?)
                    }
                    Err(_) => None,
                };
                Ok(Bytes::from(rpc::encode(&r)))
            }
            ("POST", "/rpc/registry/row") => {
                let asked = rpc::decode(&body).map_err(bad)?;
                let r = match self.raft.ensure_linearizable().await {
                    Ok(()) => {
                        let said = row::row(&self.sm, &asked, self.clock()).await;
                        Some(said.map_err(internal)?)
                    }
                    Err(_) => None,
                };
                Ok(Bytes::from(rpc::encode(&r)))
            }
            ("POST", "/rpc/registry/identity") => {
                let order: Vec<u8> = rpc::decode(&body).map_err(bad)?;
                let r = match self.raft.ensure_linearizable().await {
                    Ok(()) => {
                        let taken = upkeep::identity_of_a_server(self, &order).await;
                        Some(taken.map_err(internal)?)
                    }
                    Err(_) => None,
                };
                Ok(Bytes::from(rpc::encode(&r)))
            }
            ("POST", "/rpc/meta/objects") => {
                let req: rpc::MetaList = rpc::decode(&body).map_err(bad)?;
                let r = match self.raft.ensure_linearizable().await {
                    Ok(()) => Some(self.local_meta_list(&req).await.map_err(internal)?),
                    Err(_) => None,
                };
                Ok(Bytes::from(rpc::encode(&r)))
            }
            ("POST", "/rpc/meta/upload") => {
                let req: rpc::UploadGet = rpc::decode(&body).map_err(bad)?;
                let r: Option<Option<rpc::UploadMeta>> = match self.raft.ensure_linearizable().await
                {
                    Ok(()) => Some(self.local_upload_get(&req).await.map_err(internal)?),
                    Err(_) => None,
                };
                Ok(Bytes::from(rpc::encode(&r)))
            }
            ("GET", "/rpc/ping") => {
                let (ready, _) = self.is_ready();
                let preparing = self.preparing.load(Ordering::Relaxed);
                // the node's Raft, and whether a core runs at all (a peer must not read the empty
                // state of a missing core as a node that never had a log)
                let p = self.raft.ping(
                    self.node_id,
                    self.release.clone(),
                    upgrade::ping_ready(ready, preparing),
                    self.draining.load(Ordering::Relaxed),
                );
                Ok(Bytes::from(rpc::encode(&p)))
            }
            ("GET", "/rpc/gc") => Ok(Bytes::from(rpc::encode(&self.gc.swept_from()))),
            ("GET", "/rpc/box-key") => Ok(Bytes::from(rpc::encode(&self.keys.box_key()))),
            ("POST", "/rpc/papers") => {
                // the lists have the addresses of all databases and the sealed tokens for them
                if matches!(peer, cluster::Peer::Server(_)) && self.caller_node(peer).is_none() {
                    return Err((
                        StatusCode::FORBIDDEN,
                        "a question for papers from an id that no single node of the block has"
                            .into(),
                    ));
                }
                let (Some(papers), Some(map)) = (&self.papers, self.control.map()) else {
                    return Err((
                        StatusCode::SERVICE_UNAVAILABLE,
                        "this server holds no papers".into(),
                    ));
                };
                papers::answer(papers, map, &body)
                    .map(Bytes::from)
                    .map_err(bad)
            }
            ("GET", "/rpc/at-home") => match upgrade::at_home::AtHome::of_node(self) {
                Ok(said) => Ok(Bytes::from(rpc::encode(&said))),
                Err(why) => Err((StatusCode::SERVICE_UNAVAILABLE, why)),
            },
            ("POST", "/rpc/object/holds") => {
                let ask: stored::HoldsAsk = rpc::decode(&body).map_err(bad)?;
                match stored::holds_here(self, &ask).await {
                    Ok(holds) => Ok(Bytes::from(rpc::encode(&holds))),
                    Err(why) => Err((StatusCode::SERVICE_UNAVAILABLE, why.to_string())),
                }
            }
            (_, p) if p.starts_with(azlin_proto::shard::PREFIX) => {
                let Some(svc) = self.shards.get() else {
                    return Err((
                        StatusCode::SERVICE_UNAVAILABLE,
                        "this server serves no shard disks yet".into(),
                    ));
                };
                let caller = self.caller_node(peer);
                cluster::shards::handle(svc, caller, &self.refusals, method, p, body).await
            }
            _ => Err((StatusCode::NOT_FOUND, "no such rpc".into())),
        }
    }
}

// ---- startup --------------------------------------------------------------------------------------------

/// How a node is started, beside its node.toml. Under init: with the data disks that are mounted, and
/// the rest as in production. In the local test cluster and in tests: from the command line.
#[derive(Debug, Clone)]
pub struct Args {
    /// `--node-toml`: where the settings come from. Under init that is init's copy, which this program
    /// cannot read; in the local test cluster it reads and rewrites the file.
    pub node_toml: PathBuf,
    /// `--data-dir`, once per data disk. The first holds meta.db and the caches.
    pub data_dirs: Vec<PathBuf>,
    /// `--fast-raft`: the tests' short election timeouts.
    pub fast_raft: bool,
    /// `--max-volume-bytes`: where volumes rotate (tests use small ones).
    pub max_volume_bytes: u64,
    /// `--release`: the version this node reports instead of the program's own. The keeper of the local
    /// environment starts a node with it after an update ([`upgrade::NEXT_RELEASE`]).
    pub release: Option<String>,
    /// What the node runs as: [`BUILD`] under init, and [`BuildKind::Dev`] in a node of the local test
    /// cluster ([`begin_local`]). No other crate can write this field, so none makes a dev node of its own.
    pub(crate) kind: BuildKind,
}

impl Args {
    /// The flags that make a node differ from production, as [`azlin_proto::shape`] reads them:
    /// `--fast-raft`, `--max-volume-bytes` when it is not the default, and `--release`.
    pub fn shape_flags(&self) -> Vec<String> {
        let mut flags = Vec::new();
        if self.fast_raft {
            flags.push("--fast-raft".to_string());
        }
        if self.max_volume_bytes != store::DEFAULT_MAX_VOLUME {
            flags.push("--max-volume-bytes".to_string());
        }
        if self.release.is_some() {
            flags.push("--release".to_string());
        }
        flags
    }
}

/// The flags only a dev build takes (REVIEW28 X-AR4-11): a release binary took them as well, so a
/// node of production could be started with the tests' Raft timing or tiny volumes.
#[cfg(any(test, feature = "local"))]
const TEST_FLAGS: [&str; 3] = ["--fast-raft", "--max-volume-bytes", "--release"];

/// The command line as this build takes it ([`BUILD`]).
#[cfg(test)]
pub(crate) fn parse_args(args: &[String]) -> anyhow::Result<Args> {
    parse_args_for(args, BUILD)
}

/// The command line as a build of `kind` takes it: a release build refuses [`TEST_FLAGS`] by name
/// (both halves are tested in one run). The image's s3d has none: init gives it its settings
/// ([`StoreSettings`]).
#[cfg(any(test, feature = "local"))]
fn parse_args_for(args: &[String], kind: BuildKind) -> anyhow::Result<Args> {
    let mut out = Args {
        node_toml: PathBuf::from("/boot/azlin/node.toml"),
        data_dirs: vec![],
        fast_raft: false,
        max_volume_bytes: store::DEFAULT_MAX_VOLUME,
        release: None,
        kind,
    };
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        match arg.as_str() {
            "--node-toml" => {
                out.node_toml = PathBuf::from(
                    args.get(i + 1)
                        .ok_or_else(|| anyhow::anyhow!("--node-toml needs a path"))?,
                );
                i += 1;
            }
            "--data-dir" => {
                out.data_dirs.push(PathBuf::from(
                    args.get(i + 1)
                        .ok_or_else(|| anyhow::anyhow!("--data-dir needs a path"))?,
                ));
                i += 1;
            }
            flag if kind == BuildKind::Release && TEST_FLAGS.contains(&flag) => {
                anyhow::bail!("{flag} is a test flag: a release build takes none")
            }
            "--fast-raft" => out.fast_raft = true,
            "--max-volume-bytes" => {
                out.max_volume_bytes = args
                    .get(i + 1)
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| anyhow::anyhow!("--max-volume-bytes needs a number"))?;
                i += 1;
            }
            "--release" => {
                let version = args
                    .get(i + 1)
                    .ok_or_else(|| anyhow::anyhow!("--release needs a version"))?;
                out.release = Some(
                    upgrade::next_release_of(version)
                        .map_err(|_| anyhow::anyhow!("--release: {version:?} is no version"))?,
                );
                i += 1;
            }
            other => anyhow::bail!("unknown argument {other}"),
        }
        i += 1;
    }
    Ok(out)
}

/// The node.toml at `path`, as s3d starts with it. One that does not read or parse is a
/// [`Fault::config`]: a fault of the configuration, never one init counts toward a rollback of the
/// release (REVIEW28 B5-4, X-AR4-1).
pub fn load_node_toml(path: &std::path::Path) -> anyhow::Result<NodeToml> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| Fault::config(format!("{}: {e}", path.display())))?;
    NodeToml::parse(&text).map_err(|e| Fault::config(format!("{}: {e}", path.display())))
}

/// Why `cfg` is not a node of the local test cluster: such a node speaks to this computer only.
/// The address it listens on, the control plane it asks and the off-site copy it writes are all on
/// the loopback.
///
/// # Errors
/// What is not.
#[cfg(feature = "local")]
pub fn local_node_ok(cfg: &NodeToml) -> Result<(), String> {
    let loopback_url = |url: &str| {
        let rest = ["libsql://", "http://", "https://"]
            .iter()
            .find_map(|scheme| url.strip_prefix(scheme))?;
        let host = rest.split(['/', '?', '#']).next()?;
        // `user@host` names another host than it seems to
        if host.contains('@') {
            return None;
        }
        host.parse::<std::net::SocketAddr>()
            .map(|a| a.ip())
            .or_else(|_| host.parse::<std::net::IpAddr>())
            .ok()
            .filter(std::net::IpAddr::is_loopback)
    };
    match cfg.bind.as_deref().map(str::parse::<std::net::IpAddr>) {
        Some(Ok(ip)) if ip.is_loopback() => {}
        _ => return Err("its `bind` is not an address of this computer alone (127.0.0.1)".into()),
    }
    match cfg.control_url.as_deref() {
        Some(url) if loopback_url(url).is_some() => {}
        _ => return Err("its `control_url` is not on this computer (127.0.0.1)".into()),
    }
    if cfg
        .offsite
        .url
        .as_deref()
        .is_some_and(|url| loopback_url(url).is_none())
    {
        return Err("its `offsite.url` is not on this computer (127.0.0.1)".into());
    }
    Ok(())
}

/// Which nodes a program starts from a command line.
#[cfg(feature = "local")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalNodes {
    /// Those of the test cluster on this computer: what the program that ships starts.
    OfThisComputer,
    /// Any: a dev build, for the suites.
    Any,
}

#[cfg(feature = "local")]
impl LocalNodes {
    /// What this build starts ([`BUILD`]).
    #[must_use]
    pub const fn as_built() -> LocalNodes {
        match BUILD {
            BuildKind::Dev => LocalNodes::Any,
            BuildKind::Release => LocalNodes::OfThisComputer,
        }
    }
}

/// A node of the local test cluster that has read its settings, opened the sockets of its door and
/// closed its locks ([`begin_local`]).
#[cfg(feature = "local")]
#[derive(Debug)]
pub struct LocalNode {
    args: Args,
    started: Started<StoreSettings>,
}

/// The command line and the node.toml of a node of the local test cluster, checked. Nothing is opened
/// or closed yet.
///
/// # Errors
/// Process 1 (the image's init never runs this), a wrong command line, a node.toml that does not
/// read, or one that is not of this computer alone ([`local_node_ok`]) while `which` asks for it.
#[cfg(feature = "local")]
fn read_local(args: &[String], which: LocalNodes) -> anyhow::Result<(Args, NodeToml)> {
    anyhow::ensure!(
        std::process::id() != 1,
        "a node of the local test cluster never runs as a server's first process"
    );
    let a = parse_args_for(args, BuildKind::Dev)?;
    let cfg = load_node_toml(&a.node_toml)?;
    match which {
        LocalNodes::Any => {}
        LocalNodes::OfThisComputer => local_node_ok(&cfg).map_err(|e| {
            Fault::config(format!(
                "{}: {e}: this program runs nodes of the local test cluster only",
                a.node_toml.display()
            ))
        })?,
    }
    Ok((a, cfg))
}

/// The start of a node of the local test cluster, in a process of its own: what `azctl dev up`
/// starts. It does what init and `init::locks::begin` do for a node of the image: the settings, the
/// sockets, and on Linux the locks. Call it in the first lines of `main`, with one thread, before the
/// runtime. The node then runs as [`BuildKind::Dev`].
///
/// # Errors
/// What [`read_local`] refuses, a port that is not free, and a lock that does not close
/// ([`Fault::Locks`]).
#[cfg(feature = "local")]
pub fn begin_local(args: &[String], which: LocalNodes) -> anyhow::Result<LocalNode> {
    let (a, cfg) = read_local(args, which)?;
    // what an earlier run left for the keeper no longer counts: this start is the answer to it
    upgrade::forget_next_release(&a.node_toml)?;
    let native = match &cfg.native {
        None => Vec::new(),
        Some(native) => crate::util::native_sockets::open(native).map_err(|e| {
            Fault::environment(format!("UDP port {} of [native]: {e}", native.port))
        })?,
    };
    let handed = Handed {
        native,
        ..Handed::default()
    };
    let settings = StoreSettings {
        data_dirs: a.data_dirs.clone(),
        ..StoreSettings::of(&cfg, &[])
    };
    settings
        .check(&handed)
        .map_err(|why| anyhow::anyhow!("the sockets of this node: {why}"))?;
    #[cfg(target_os = "linux")]
    let locks = crate::init::locks::close_local(&cfg, &local_folders(&a, &cfg)?)?;
    #[cfg(not(target_os = "linux"))]
    let locks = crate::contract::started::Locks::NotOnThisSystem;
    Ok(LocalNode {
        args: a,
        started: Started {
            settings,
            locks,
            handed,
            init: ToInit::Nobody,
        },
    })
}

/// The folders a node of the local test cluster writes in: that of its node.toml, which it rewrites, and
/// those around its disks, since a disk that is added later is a folder beside the others. Each is made
/// when it is missing.
#[cfg(all(feature = "local", target_os = "linux"))]
fn local_folders(a: &Args, cfg: &NodeToml) -> anyhow::Result<Vec<PathBuf>> {
    let disks = a.data_dirs.iter().cloned();
    let disks = disks.chain(cfg.data_dirs.iter().map(PathBuf::from));
    let disks = disks.chain(cfg.meta.dir.iter().map(PathBuf::from));
    let mut folders = Vec::new();
    for path in std::iter::once(a.node_toml.clone()).chain(disks) {
        let path = std::path::absolute(&path)?;
        let Some(around) = path.parent().map(PathBuf::from) else {
            anyhow::bail!("{} lies in no folder", path.display());
        };
        std::fs::create_dir_all(&around)
            .map_err(|e| Fault::environment(format!("{}: {e}", around.display())))?;
        folders.push(around);
    }
    folders.sort();
    folders.dedup();
    Ok(folders)
}

/// A node of the local test cluster, from [`begin_local`] on.
///
/// # Errors
/// What [`main`] returns.
#[cfg(feature = "local")]
pub async fn main_local(node: LocalNode) -> anyhow::Result<i32> {
    main_with(node.args, node.started).await
}

/// `azinit s3d` under init, from `init::locks::begin` on: its settings read, its locks closed, its
/// sockets there.
///
/// # Errors
/// The start failed ([`start`]). `contract::exit` has the codes.
pub async fn main(started: Started<StoreSettings>) -> anyhow::Result<i32> {
    let a = Args {
        node_toml: PathBuf::from(crate::contract::files::NODE_TOML),
        data_dirs: started.settings.data_dirs.clone(),
        fast_raft: false,
        max_volume_bytes: store::DEFAULT_MAX_VOLUME,
        release: None,
        kind: BUILD,
    };
    main_with(a, started).await
}

/// [`main`] and [`main_local`]: what was checked is what runs.
async fn main_with(a: Args, started: Started<StoreSettings>) -> anyhow::Result<i32> {
    let Started {
        settings:
            StoreSettings {
                node: mut cfg,
                keys,
                ..
            },
        locks,
        mut handed,
        // the line to init stays open while the node runs
        init,
    } = started;
    // A release build takes none of `[dev]`: no extra release keys, no short
    // retention, overlap or intervals, no clock offset
    let (knobs, dropped) = dev_knobs(std::mem::take(&mut cfg.dev), a.kind);
    cfg.dev = knobs;
    // where this node runs, decided once from the knobs this build kept, before anything asks
    platform::Platform::decide(platform::Platform::of(&init, cfg.dev.virtual_disks));
    let name = format!("n{}", cfg.node_id);
    crate::util::logging::init(
        &format!("[{name}] "),
        crate::util::logging::level_for(cfg.log_level),
        true,
    );
    log::info!(target: "azlin::locks", "{locks}");
    // R05: the shard store's volume and index files and every S3 connection need more than the
    // inherited 1024 (under init, PID 1 raised the hard limit already)
    match crate::util::raise_nofile(crate::util::NOFILE) {
        Ok(n) => log::info!(target: "azlin::limits", "open files: up to {n}"),
        Err(e) => {
            log::warn!(target: "azlin::limits", "{e}: under many connections the server may run short of files (its disks are not failed for it)")
        }
    }
    if dropped {
        log::warn!("node.toml [dev] ignored: this is a release build");
    }
    // the kernel log joins the ring under init only
    crate::util::logging::tail_kmsg();
    crate::util::set_clock_offset(cfg.dev.clock_offset_secs);
    let beside = node_rows::Beside::take(&mut handed.lines)
        .map_err(|e| anyhow::anyhow!("a line from init: {e}"))?;
    let has_door = cfg.native.is_some();
    let node = start_beside(cfg, keys, a, beside).await?;
    let native = if has_door {
        native_door(handed, &node)?
    } else {
        None
    };
    disks::resume(&node);
    #[cfg(feature = "dev")]
    if let Some(what) = node
        .control
        .get()
        .config(&format!("dev_release_behaviour:{}", node.release))
        .map(String::from)
    {
        // The chaos scenarios' broken releases: a panic right after start, or a node that never
        // answers /health again.
        match what.as_str() {
            "panic" => {
                log::error!(target: "azlin::upgrade", "release {} panics on start (dev_release_behaviour)", node.release);
                std::process::exit(3);
            }
            "hang" => {
                log::error!(target: "azlin::upgrade", "release {} hangs on start (dev_release_behaviour)", node.release);
                node.draining.store(true, Ordering::Relaxed);
                loop {
                    tokio::time::sleep(Duration::from_secs(3600)).await;
                }
            }
            _ => {}
        }
    }
    log::info!(target: "azlin::started", "started: release {} on s3 {}", node.release, node.s3_addr);
    wait_for_shutdown().await;
    log::info!("shutting down: draining");
    node.draining.store(true, Ordering::Relaxed);
    tokio::time::sleep(Duration::from_millis(500)).await;
    // the requests already taken get their answers before Raft stops: a proposal after it would
    // answer 500 "raft stopped" (new writes are refused while draining)
    let native = async {
        if let Some(native) = native {
            native.close(SHUTDOWN_SETTLE).await;
        }
    };
    let (settled, ()) = tokio::join!(node.stats.settle(SHUTDOWN_SETTLE), native);
    if !settled {
        log::warn!(
            "shutting down with {} S3 requests still being answered after {} s",
            node.stats.in_flight(),
            SHUTDOWN_SETTLE.as_secs()
        );
    }
    node.raft.shutdown().await;
    // what the heartbeat has not sent waits on the first disk for the next start (ST-18)
    status::save_unsent(&status::unsent_path(&node));
    Ok(0)
}

/// The door for `azlin/1` and what stands behind it.
struct NativeDoor {
    front: Front,
    verbs: native::verbs::Verbs<native::store::NodeStore>,
    feed: Arc<feed::Feed>,
}

/// Who reads what the clients send.
enum Front {
    /// This program.
    Here(native::door::Door),
    /// The program `door`. Its questions come over a line of init. The proof that it shows to a client comes from the program with the keys.
    #[cfg(target_os = "linux")]
    Beside(native::served::Served),
}

impl Front {
    async fn close(self, within: Duration) {
        match self {
            Front::Here(door) => door.close(within).await,
            #[cfg(target_os = "linux")]
            Front::Beside(served) => served.close(within).await,
        }
    }
}

impl NativeDoor {
    /// Ends the connections, then gives up the uploads that nobody has committed. Raft has to run for that. What
    /// takes longer than `within` stays, and the metadata group ends it a week later.
    async fn close(self, within: Duration) {
        // a device that watches would otherwise hold its connection open for days
        self.feed.close();
        let all = async {
            // the questions that were taken get most of the time
            self.front.close(within.mul_f32(0.8)).await;
            self.verbs.close().await;
        };
        if tokio::time::timeout(within, all).await.is_err() {
            log::warn!(target: "azlin::native", "azlin/1: shutting down with uploads that were not given up");
        }
    }
}

/// Takes the questions of the program `door` when init gave the lines to it, and opens the door here when init gave its sockets. None: it gave neither.
fn native_door(handed: Handed, node: &Arc<Node>) -> anyhow::Result<Option<NativeDoor>> {
    let Handed {
        native: sockets,
        mut lines,
    } = handed;
    let connections = lines.take(LineName::Connections);
    if sockets.is_empty() && connections.is_none() {
        return Ok(None);
    }
    // a memory that cannot be read is an error: with a wrong size the door would promise more than there is
    let memory = memory::budget::mem_total()?;
    let limits = native::settings::Limits::for_memory(memory);
    // the same ones that S3 takes from: an account has one share of the node and not one for each door
    let shares = native::store::Shares {
        writes: s3::limits::writes(),
        reads: s3::limits::reads(),
        questions: &s3::limits::BUCKET_REQUESTS,
        rates: s3::limits::rates(),
    };
    let copy = feed::source::NodeSource::new(node.sm.clone(), Arc::clone(&node.raft));
    let feed = feed::Feed::new(Arc::new(copy), feed::Room::STANDARD);
    tokio::spawn(Arc::clone(&feed).run());
    // the streams of news, of which one customer gets a fifth at most
    let sizes = native::limits::Sizes::of(memory, &limits);
    let fair = native::limits::Fair::new(sizes, native::limits::pace::Rates::STANDARD);
    let store = native::store::NodeStore::new(Arc::clone(node), shares, fair, Arc::clone(&feed));
    let judge = native::credential::Judge::new();
    let verbs = native::verbs::Verbs::new(store, judge, native::verbs::Rules::STANDARD);
    let front = match connections {
        #[cfg(target_os = "linux")]
        Some(connections) => {
            let most = native::served::Most::of(&limits);
            Front::Beside(native::served::serve(connections, verbs.clone(), most)?)
        }
        #[cfg(not(target_os = "linux"))]
        Some(_) => anyhow::bail!("a line from init, and it runs on Linux only"),
        None => {
            let settings = native::settings::Settings { sockets, limits };
            let tls = native::door::Tls {
                provider: Arc::new(cluster::tls::hybrid_provider()),
                exporter: azlin_mesh::proof::CLIENT_EXPORTER,
            };
            let keys = native::keys::OwnKeys::new(node.keyholder.links());
            let door = native::door::open(settings, tls, keys, verbs.clone())
                .map_err(|e| anyhow::anyhow!("the door for azlin/1: {e}"))?;
            Front::Here(door)
        }
    };
    tokio::spawn(verbs.clone().clear_away());
    Ok(Some(NativeDoor { front, verbs, feed }))
}

/// How long a node that shuts down waits for the requests it is answering.
const SHUTDOWN_SETTLE: Duration = Duration::from_secs(10);

async fn wait_for_shutdown() {
    #[cfg(unix)]
    {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            Err(e) => {
                // without SIGTERM handling init's stop still ends the process (SIGKILL after it)
                log::error!(target: "azlin::shutdown", "SIGTERM handler: {e}; waiting for ctrl-c only");
                if let Err(e) = tokio::signal::ctrl_c().await {
                    log::error!(target: "azlin::shutdown", "ctrl-c handler: {e}");
                    std::future::pending::<()>().await;
                }
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// The data directories the node can start with, each made when missing. One that cannot be
/// made or listed (its disk pulled, or its file system shut down after an I/O error, while init
/// still has it mounted) is left out with a `data_dir` event, as the shard store leaves out a
/// disk that does not open: the node starts on the others, and its groups heal around the
/// missing disk. Not one usable is an error.
fn usable_data_dirs(dirs: Vec<PathBuf>) -> anyhow::Result<Vec<PathBuf>> {
    let mut usable = Vec::new();
    let mut errors = Vec::new();
    for d in dirs {
        match std::fs::create_dir_all(&d).and_then(|()| std::fs::read_dir(&d).map(drop)) {
            Ok(()) => usable.push(d),
            Err(e) => {
                crate::event!(
                    log::Level::Error,
                    "data_dir",
                    "{}: {e}; the node starts without it",
                    d.display()
                );
                errors.push(format!("{}: {e}", d.display()));
            }
        }
    }
    anyhow::ensure!(
        !usable.is_empty(),
        "no usable data directory: {}",
        errors.join("; ")
    );
    Ok(usable)
}

/// The data directories a node starts with: `--data-dir`'s, else node.toml's. In process mode
/// a disk added at runtime is a directory next to them (`disk rescan`), and a restart or the start
/// after an upgrade, which begin with that list, keep it (CHAOSSTORE28
/// upgrade-during-backfill: the re-exec left the new azlin-data12 behind, and its groups were
/// rebuilt elsewhere).
fn data_dirs_at_start(cfg: &NodeToml, a: &Args, process_mode: bool) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = if a.data_dirs.is_empty() {
        cfg.data_dirs.iter().map(PathBuf::from).collect()
    } else {
        a.data_dirs.clone()
    };
    if process_mode {
        let more = store::sibling_data_dirs(&dirs);
        dirs.extend(more);
    }
    dirs
}

/// `dirs`, or the environment's fault when there is none. init starts s3d without a `--data-dir`
/// when no disk was mounted at its first pass (a disk that comes later is picked up by a restart),
/// so this is the node's disks not being there yet - exit 75, restarted with the backoff and never
/// counted toward a rollback - and no sign that node.toml is wrong, which exit 78 told the operator
/// (X-DELTA-NODE-INIT-14).
fn require_data_dirs(dirs: Vec<PathBuf>) -> anyhow::Result<Vec<PathBuf>> {
    if dirs.is_empty() {
        return Err(Fault::environment(
            "no data directories (node.toml data_dirs or --data-dir)",
        ));
    }
    Ok(dirs)
}

/// The raft log's purge point as the start takes it: a purge point that does not read is the
/// disk's, an environment fault - not "never purged", which would keep a meta.db behind it, and not
/// the release's, which a rollback would not fix.
fn purge_point(read: Read<u64>) -> anyhow::Result<Option<u64>> {
    match read {
        Read::Found(i) => Ok(Some(i)),
        Read::Absent => Ok(None),
        Read::Failed(e) => Err(Fault::environment(format!(
            "raft.db: the log's purge point does not read: {e}"
        ))),
    }
}

/// Builds and starts every part of the node. Used by `main` and by the in-process test clusters.
pub async fn start(cfg: NodeToml, a: Args) -> anyhow::Result<Arc<Node>> {
    let keys = azlin_proto::keys::HasStoreKeys::store_keys(&cfg.seed);
    start_beside(cfg, keys, a, node_rows::Beside::default()).await
}

/// [`start`] beside the programs that init started: they have the token of the control database, the password of the other provider and the
/// secret keys of the server. `store_keys` are the two that the store has itself. The seed in `cfg` counts only when no program has the keys.
async fn start_beside(
    cfg: NodeToml,
    store_keys: azlin_proto::keys::StoreKeys,
    a: Args,
    beside: node_rows::Beside,
) -> anyhow::Result<Arc<Node>> {
    // where this node runs, decided once for the whole run (ARCH27 RF7) by `main_with`; the nodes of a
    // test cluster inside one process are plain processes
    let platform = platform::Platform::current();
    log::info!(target: "azlin::platform", "platform: {platform:?}");
    let dirs = require_data_dirs(data_dirs_at_start(&cfg, &a, platform.is_process()))?;
    let node_id = cfg.node_id;
    let name = format!("n{node_id}");
    // a data directory that is missing or not this node's is the environment's fault (EX_TEMPFAIL):
    // init restarts s3d with its backoff and does not count it toward a rollback
    let dirs = usable_data_dirs(dirs).map_err(Fault::environment_err)?;
    // ARCH27 C36: only this node's disks; a node.toml of another server never starts on them
    let dirs = owner::owned_dirs(dirs, cfg.node_id).map_err(Fault::environment_err)?;
    // process mode's disk size (store::disk_total)
    store::disk_totals(&dirs, platform, cfg.dev.disk_total_bytes);
    // REVIEW27 R01: the metadata where the disks hold it (the SSD by its label when it mounted),
    // and the node's own state beside it (the control cache, the trust pins, the release floor,
    // the node's TLS key, ...), never on whichever data disk happened to mount first
    let meta_cfg = mounted_meta(&cfg.meta);
    if let Some(ssd) = meta_cfg.dir.as_deref().filter(|d| !d.trim().is_empty()) {
        owner::check_meta(std::path::Path::new(ssd), cfg.node_id)
            .map_err(Fault::environment_err)?;
    }
    // a disk whose metadata files cannot be looked at is the environment's: the group is not put on the next disk
    let meta_paths = placed::meta_paths(&meta_cfg, &dirs)
        .map_err(|e| Fault::environment(format!("the metadata group's files: {e}")))?;
    let home = state::StateHome::at(state_home(&meta_paths, &dirs)?);
    let newcomer = settle_disks(&home, &meta_paths, &dirs)?;
    // The admin port answers from here on (REVIEW28 B7-2): 503 with the step the start is at, on
    // the socket the node serves with later. It used to be bound after the control plane's first
    // poll and unbound again for the heavy work (meta.db's quick check, the snapshots' hashes: a
    // minute and more on a big database), and init's liveness probe killed a start that had no
    // listener, in a loop. Only the first small reads of the disks (the owner marks, the state
    // home's marker) come before it, so that an inconsistent start is refused before any port is
    // opened; everything that takes time comes after.
    let identity = store_keys.identity();
    let (cert, key) = cluster::tls::node_identity(&identity, &name)
        .map_err(|e| anyhow::anyhow!("tls identity: {e}"))?;
    let admin_tls =
        cluster::tls::admin_server_config(cert, key, cluster::tls::AdminClients::Anyone)
            .map_err(|e| anyhow::anyhow!("admin tls: {e}"))?;
    let admin_tls = tokio_rustls::TlsAcceptor::from(admin_tls);
    let bind_ip = cfg.bind.clone().unwrap_or_else(|| "0.0.0.0".into());
    let admin_listener =
        tokio::net::TcpListener::bind(format!("{bind_ip}:{}", cfg.ports.admin)).await?;
    let waiting = status::serve_waiting(admin_listener, admin_tls.clone(), dirs.len());
    // a step of the start that lasts past its budget ends the process, as the probe used to; the
    // first step has its budget too (the control plane's first polls)
    status::start_step(status::FIRST_START_STEP);
    let watch = StartWatch::begin(start_step_budget(&cfg.dev));
    // dev builds: node.toml's override, or the release the keeper started this node as after a test upgrade
    let release = cfg
        .dev
        .release_override
        .clone()
        .or_else(|| a.release.clone().filter(|_| a.kind.is_dev()))
        .unwrap_or_else(|| azlin_proto::version().to_string());

    if let Some(n) = cfg.dev.read_slots {
        s3::limits::set_read_slots(n);
    }
    // the node's resolver: node.toml `dns`, then Quad9 and Cloudflare over
    // DoT/DoH and UDP; the last good answers on the first disk, served for 7 days in an outage
    let dns = crate::util::dns::NodeResolver::for_node(
        &cfg.dns,
        &cfg.dns_fallback,
        Some(home.file(state::StateFile::DnsCache)),
        cfg.dev
            .dns_min_ttl_secs
            .map(azlin_proto::units::Secs::to_i64),
    );
    // control plane: the compiled-in URL (a release build always has one); node.toml's `control_url`
    // counts in dev builds and in test builds without a compiled-in URL (the VM suites)
    let rows = node_rows::Rows::of(beside.rows, &cfg);
    let client = rows.client(&dns, a.kind);
    if client.is_none() {
        log::warn!(target: "azlin::control", "no control URL: serving from the cache only");
    }
    let poll = poll_interval(cfg.dev.poll_interval_secs);
    let max_age = cfg
        .dev
        .cache_max_age_secs
        .unwrap_or(azlin_proto::cadence::CONTROL_CACHE_MAX_AGE)
        .to_i64();
    // the token-master trust: node.toml's anchors, else the pinned file on the first disk
    let anchors = trust_anchors(&cfg.master_keys);
    let pins = Some(home.file(state::StateFile::MasterPins));
    let overlap = generation_overlap(
        a.kind,
        cfg.dev
            .generation_overlap_secs
            .map(azlin_proto::units::Secs::to_i64),
    );
    let maps = Arc::new(map::MapState::load(
        &cfg.map.cluster,
        cfg.map.root,
        a.kind,
        Some(home.dir().to_path_buf()),
    ));
    let me = azlin_proto::placement::ServerId::try_from(cfg.node_id).map_err(|_| {
        Fault::environment(format!(
            "the cluster map has no room for the number {} of this server",
            cfg.node_id
        ))
    })?;
    let mirror = meta_paths.mirror.as_deref();
    let keyholder = the_keyholder(&cfg, me, beside.keys, &maps, home.dir(), mirror)?;
    let control = Control::new(
        node_id as i64,
        client,
        Some(home.file(state::StateFile::ControlCache)),
        keyholder.clone(),
        poll,
        max_age,
    )
    .with_trust(anchors, pins, overlap)
    .of_kind(a.kind)
    .with_map(maps.clone());
    // K5-6: a state file that exists but does not read is never taken as empty (forgotten
    // revocations, rotations undone, an older map epoch accepted). The node does not start; the
    // operator restores or removes the file (rescue boot), knowing what is forgotten.
    let unreadable = state_unreadable(&control);
    if !unreadable.is_empty() {
        crate::event!(
            log::Level::Error,
            "meta_corrupt",
            "state the node must not forget does not read: {}; s3d does not start",
            unreadable.join("; ")
        );
        return Err(Fault::environment(format!(
            "state the node must not forget does not read: {}",
            unreadable.join("; ")
        )));
    }
    // before the first poll of a map: with a map this server would look like one that had its numbers and lost them
    keyholder
        .begin(keyholder::Before::of(!newcomer, &maps))
        .map_err(Fault::environment)?;
    let control = Arc::new(control);
    // the databases that this server used last, before the first question goes to one of them: node.toml can name an address that a
    // database has left, and there its tables are gone
    let my_papers = control
        .map()
        .map(|map| papers::Papers::load(me, Some(home.dir().to_path_buf()), map));
    if let (Some(papers), Some(map), Some(client)) = (&my_papers, control.map(), control.client()) {
        let open = |list: &DatabaseList, rows, first| keyholder.change_to(list, rows, first);
        papers::enter_again(papers, map, open, client).await.tell();
    }
    control.start().await;
    for i in 0..600 {
        if control.is_loaded() && control.get().my_node.is_some() {
            break;
        }
        if i % 10 == 0 {
            log::warn!(target: "azlin::control", "waiting for the control plane (block and node rows)...");
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    if !(control.is_loaded() && control.get().my_node.is_some()) {
        // the environment (the network, the control database) is not ready: EX_TEMPFAIL
        return Err(Fault::environment(format!(
            "control plane never answered: is node {node_id} registered?"
        )));
    }

    // the release floor: what runs now raises it
    let floor_path = home.file(state::StateFile::ReleaseFloor);
    let mut floor = release_floor::Floor::load(&floor_path);
    // a floor another disk kept higher (written there while it mounted first) still counts
    raise_floor_from(&mut floor, &floor_path, &dirs);
    if let Some(why) = &floor.unreadable {
        crate::event!(
            log::Level::Error,
            "upgrade",
            "the release floor does not read ({why}): every upgrade is refused until an operator allows one"
        );
    }
    if floor.ran(&release) {
        if let Err(e) = floor.save(&floor_path) {
            log::warn!(target: "azlin::upgrade", "{}: {e}", floor_path.display());
        }
    }

    // store
    status::start_step("opening the object store");
    // the one check of a directory that appears after this start - the owner mark, and under init the
    // mount - for the late-mount look, the operator's rescan and a returning disk alike is the store's
    // own from its making: it cannot be made without one (X-DELTA-NODE3-4, X-DELTA-INTEGRITY3-13)
    let store = Arc::new(Store::open(
        &dirs,
        a.max_volume_bytes,
        store::Admission::for_node(cfg.node_id, platform.is_process()),
    )?);
    // the memory budget: from MemTotal and the data disks, with node.toml's [memory] overrides
    let budget = memory::budget::Budget::for_this_machine(dirs.len(), &cfg.memory)?;
    log::info!(target: "azlin::memory", "{}", budget.log_line());
    let cache = Arc::new(memory::cache::ObjectCache::new(budget.object_cache));

    // cluster transport
    let net = cluster::Net::with(keyholder.links())?;
    let mut roster = cluster::roster::Roster::default();
    // the core does not run yet: a removed server that it still needs comes back in with the first look of roster_loop
    roster.refresh(&control, &raft::Voters::NoCore, &net);
    // who is in was asked above, or the control plane was not reached: from here on the others are answered
    net.begin(control.reached());
    let cluster_client = Arc::new(ClusterClient::new(control.clone(), Some(net.clone())));
    let cluster_listener =
        cluster::bind(format!("{bind_ip}:{}", cfg.ports.cluster).parse()?).await?;
    let s3_listener = tokio::net::TcpListener::bind(format!("{bind_ip}:{}", cfg.ports.s3)).await?;
    let s3_addr = s3_listener.local_addr()?;
    // the first boot's fallback: plain HTTP next to TLS until the first certificate
    let plain_listener = match (cfg.tls.enabled, cfg.tls.plain_port) {
        (true, Some(port)) => {
            Some(tokio::net::TcpListener::bind(format!("{bind_ip}:{port}")).await?)
        }
        _ => None,
    };

    // raft; a node without a Raft log yet is a newcomer in its slot (it audits before serving).
    // The log and meta.db live on the SSD when node.toml names one, the log mirrored on a data
    // disk; a broken meta.db comes back from the newest verified snapshot.
    // (whether this node is a newcomer was read with the disks, before the log exists)
    let meta_dir = meta_paths.dir.clone();
    let mirror_log = meta_paths.mirror.as_ref().map(|m| m.join("raft.db"));
    status::start_step("opening the Raft log");
    let log = meta::LogStore::open_mirrored(&meta_dir.join("raft.db"), mirror_log.as_deref())?;
    // a storage that comes back from its off-site copy: the database that was prepared takes the place
    // of the empty one, before anybody opens it or asks how far the log is
    restore::begin::begin(&meta_dir, meta_paths.mirror.as_deref(), cfg.node_id, &log).await?;
    // an unread purge point is not "never purged": a meta.db behind it would be kept, and an
    // empty start called a restore from the log with the purged entries gone
    let purged = purge_point(log.purged_index())?;
    // the snapshots go to the mirror device too, so a lost SSD comes back from there
    let snap_mirror = meta_paths.mirror.as_ref().map(|m| m.join("snapshots"));
    status::start_step("checking meta.db");
    let (sm, opened) = meta::StateMachine::open_checked(
        &meta_dir.join("meta.db"),
        &meta_dir.join("snapshots"),
        snap_mirror.as_deref(),
        purged,
        // a registry that follows another root key than this server was set up with answers no question
        &maps,
    )
    .map_err(|e| meta::sm::open_error(&meta_dir, e))?;
    // every applied entry reaches the object cache, so a changed name gives its blocks back
    let sm = sm.with_cache(cache.clone());
    let sm = sm.with_pins(Arc::new(keyholder.clone()));
    // an entry that stopped this node three times is left alone, and one that the operator had passed over is not applied. A node that
    // cannot read its notes about them does not start
    let sm = raft::stops_door::guarded(sm, &meta_dir, &cfg.map.cluster, Some(&maps), &release)
        .map_err(|e| {
            crate::event!(
                log::Level::Error,
                "meta_corrupt",
                "the notes about entries that stop this node: {e}; s3d does not start"
            );
            Fault::environment(format!("the notes about entries that stop this node: {e}"))
        })?;
    let keys = keyholder::Keys::new(keyholder.clone(), me, maps, sm.clone());
    if opened != meta::sm::MetaOpened::Kept {
        log::warn!(target: "azlin::meta", "meta.db: {opened:?}");
    }
    if let Some(note) = meta::sm::replay_restores(&opened, purged) {
        crate::event!(log::Level::Warn, "meta_restored", "{note}");
    }
    // a snapshot damaged or lost on one device comes back from the other's copy
    status::start_step("checking the snapshots");
    sm.heal_snapshots();
    // the slowstart drill (a dev node's `[dev] start_delay_secs`): a start that lasts longer than
    // init's old liveness grace, with its admin port answering all the while
    if let Some(delay) = cfg.dev.start_delay_secs {
        log::warn!(target: "azlin::started", "[dev] start_delay_secs: the start pauses here for {} s", delay.get());
        tokio::time::sleep(Duration::from_secs(delay.get())).await;
    }
    status::start_step("starting Raft");
    // the placement-group engine exists before Raft starts: the snapshots this node sends as leader pay
    // its link budget (X-EDGE-B-1)
    let pg_engine = Arc::new(pg::PgEngine::new(Some(home.dir())));
    // the snapshot cadence is a node_config knob, read now (the control state is loaded above); a
    // value that does not read is said and the default stands (X-OFFSITE2-5)
    let (snapshot_every, refused) = {
        let st = control.get();
        raft::snapshot_cadence(st.config(raft::SNAPSHOT_ENTRIES_KEY))
    };
    if let Some(why) = refused {
        crate::event!(log::Level::Warn, "raft_snapshot", "{why}");
    }
    let raft = RaftNode::start(
        node_id,
        RaftNode::config_with(a.fast_raft, snapshot_every),
        raft::network::Factory {
            client: cluster_client.clone(),
            sends: raft::network::SnapshotSends::new(pg_engine.budgets.clone()),
        },
        log.clone(),
        sm.clone(),
    )
    .await
    .map_err(|e| anyhow::anyhow!("raft: {e}"))?;
    // Under init the node does not know yet whether its release is pending its promotion: until the
    // first look at init's status (the network loop's first pass, a moment after the start) it tells
    // its group it speaks only the base protocol, so no entry of a newer format is logged in that
    // window either (X-DELTA-NODE2-4). Without init (process mode) nothing is ever pending.
    raft.set_upgrade_pending(!platform.is_process());
    // the time servers stand in the map of the cluster. They are looked up for every round, so a new map needs no restart
    raft.time().begin(raft::clock::ask::SignedServers::new(
        {
            let (control, kind) = (control.clone(), a.kind);
            move || {
                control.map().map_or_else(
                    || raft::clock::servers::listed(None, kind),
                    |map| raft::clock::servers::by_the_map(&map.held(), kind),
                )
            }
        },
        dns.clone(),
    ));

    status::start_step("building the node");
    let admin_hash = cfg.admin_token_sha256.clone();
    if admin_hash.is_none() {
        log::warn!("node.toml has no admin_token_sha256: the admin port refuses every request");
    }
    let admin = admin::AdminToken::with_lifetime(
        admin_hash,
        cfg.admin_token_set_at,
        admin_token_lifetime(
            a.kind,
            cfg.dev
                .admin_token_lifetime_secs
                .map(azlin_proto::units::Secs::to_i64),
        ),
        now(),
        persist_target(&a.node_toml),
    );
    let health_files = health::HealthFiles::detect();
    let burnin_cfg = burnin::config_for(health_files.process_mode());
    let burnins = burnin::BurnIns::new(
        node_id,
        store_keys.clone(),
        health_files,
        store.faults.clone(),
        burnin_cfg,
    );
    let offsite_tried = home.file(state::StateFile::OffsiteTried);
    let offsite_restore = home.file(state::StateFile::OffsiteRestore);
    let leader_jobs_file = home.file(state::StateFile::LeaderJobs);
    let (frozen_gens, frozen_problem) = crate::util::durable::Durable::load(
        Some(crate::util::durable::DurableFile::new(
            home.file(state::StateFile::FrozenGenerations),
        )),
        16 << 20,
    );
    if let Some(why) = frozen_problem {
        crate::event!(
            log::Level::Warn,
            "heartbeat",
            "{why}: the freeze records are taken as they are"
        );
    }
    let node = Arc::new(Node {
        admin,
        store_keys,
        keyholder,
        node_id,
        name: name.clone(),
        release,
        control: control.clone(),
        store,
        raft: raft.clone(),
        sm,
        cluster: cluster_client,
        papers: my_papers,
        net,
        draining: AtomicBool::new(false),
        preparing: AtomicBool::new(false),
        started_at: now(),
        req_seq: AtomicU64::new(1),
        stats: status::Stats::default(),
        repair: repair::RepairState::default(),
        disks: disks::DiskOps::default(),
        me: OnceLock::new(),
        repair_queued: Mutex::new(HashSet::new()),
        marking: Mutex::new(HashSet::new()),
        delete_window: Mutex::new((0, Default::default())),
        s3_addr,
        http: crate::util::http::try_build_client_with(
            std::time::Duration::from_secs(60),
            Some(&dns),
        )
        .map_err(|e| anyhow::anyhow!("HTTP client: {e}"))?,
        dns,
        tls: tls::BlockCert::new(),
        floor: Mutex::new(floor),
        floor_path,
        home,
        startup: startup::Startup::default(),
        jobs: leader_jobs::LeaderJobs::load(Some(leader_jobs_file)),
        signs: Arc::new(keys.clone()),
        keys,
        visits: Visits::new()
            .map_err(|why| anyhow::anyhow!("the limits for visitors of links: {why}"))?,
        frozen_gens,
        refusals: Default::default(),
        shards: OnceLock::new(),
        pg: pg_engine,
        burnins,
        disklife: disklife::DiskLife::default(),
        inventory_due: tokio::sync::Notify::new(),
        gc: gc::GcState::default(),
        maps: Arc::new(placed::MapCache::new(
            control.map().cloned().unwrap_or_else(|| {
                Arc::new(map::MapState::load(
                    &cfg.map.cluster,
                    None,
                    BuildKind::Release,
                    None,
                ))
            }),
            Some(control.clone()),
        )),
        placed: OnceLock::new(),
        meta_log: log,
        meta_paths,
        offsite: offsite::Offsite::kept_in(Some(offsite_tried))
            .with_restore_file(offsite_restore)
            .beside(beside.copies),
        memory: budget,
        cache,
        pressure: memory::pressure::Guard::new(budget.available_floor),
        shape: node_shape(a.kind, &cfg, &a.shape_flags()),
        cfg,
        node_toml: a.node_toml,
    });
    let _ = node.me.set(Arc::downgrade(&node));
    node.repair
        .audit
        .newcomer
        .store(newcomer, Ordering::Relaxed);

    // the object cache gives memory back before the machine runs short. The first look comes before the doors: until
    // then the node sends large transfers away
    memory::pressure::start(&node);

    // serve
    let handler: Arc<dyn RpcHandler> = node.clone();
    tokio::spawn(cluster::serve(
        cluster_listener,
        Some(node.net.clone()),
        handler,
    ));
    if node.cfg.tls.enabled {
        let acceptor = tokio_rustls::TlsAcceptor::from(tls::server_config(node.tls.clone()));
        tokio::spawn(tls_loop(node.clone()));
        tokio::spawn(s3_serve(node.clone(), s3_listener, S3Port::Tls(acceptor)));
        if let Some(plain) = plain_listener {
            tokio::spawn(s3_serve(node.clone(), plain, S3Port::Fallback));
        }
    } else {
        tokio::spawn(s3_serve(node.clone(), s3_listener, S3Port::Plain));
    }
    #[cfg(feature = "iroh")]
    tokio::spawn(s3_serve_iroh(node.clone()));
    // the admin port: the waiting server's own socket, no connection refused between the two
    let admin_listener = waiting.finish().await?;
    watch.done();
    tokio::spawn(status::serve(node.clone(), admin_listener, admin_tls));
    // a node.toml from before token lifetimes: this start becomes the token's, written once
    // (tried again every 5 minutes while the write fails)
    tokio::spawn({
        let node = node.clone();
        async move {
            if node
                .admin
                .stamp_until_written(Duration::from_secs(300))
                .await
            {
                log::info!(target: "azlin::admin_token", "node.toml had no admin_token_set_at: the token's life counts from this start");
            }
        }
    });
    // the node's own certificate: its key, its request, the chain the token server orders
    tokio::spawn(tls_node::run(node.clone()));

    // read before the bootstrap marks the disks
    let earlier = raft::earlier_group(&dirs, node.node_id);
    // membership: every server of the map is in the group, and the map says who votes; a voter with an empty log forms a
    // new group only when every other voter answers without a log, else the running group's leader adds it
    tokio::spawn(bootstrap_loop(node.clone(), dirs.clone()));

    // background work
    tokio::spawn(membership_loop(node.clone()));
    tokio::spawn(papers::papers_loop(node.clone()));
    // the keys of the metadata group, the signed map, and what is due in the group's registry
    tokio::spawn(upkeep::run(node.clone()));
    tokio::spawn(roster_loop(node.clone(), roster, dirs.clone(), earlier));
    // own DNS zones, forget requests, the firewall's peers, init's network status
    tokio::spawn(netops::netops_loop(node.clone()));
    tokio::spawn(repair::run(node.clone()));
    tokio::spawn(repair::audit_loop(node.clone()));
    tokio::spawn(pg::run(node.clone()));
    tokio::spawn(pg::probe_loop(node.clone()));
    tokio::spawn(pg::scrub_loop(node.clone()));
    tokio::spawn(pg::compact::schedule_loop(node.clone()));
    // the delete queues: the shards of chunks nobody references leave the disks (M31)
    tokio::spawn(gc::gc_loop(node.clone()));
    // what the previous run could not send (an upgrade, a stop): queued again first
    let carried = status::load_unsent(&status::unsent_path(&node));
    if carried > 0 {
        log::info!(target: "azlin::heartbeat", "{carried} event(s) the previous run did not send are queued again");
    }
    tokio::spawn(status::heartbeat_loop(node.clone()));
    tokio::spawn(inventory::report_loop(node.clone()));
    // the data disks' life: cut-off burn-ins resume, every disk is watched, records reach Turso
    tokio::spawn(disklife::run(node.clone()));
    tokio::spawn(repair::retention_loop(node.clone()));
    tokio::spawn(compaction::compaction_loop(node.clone()));
    tokio::spawn(coldexport::export_loop(node.clone()));
    // M41: the storage canary, from each block's leader
    tokio::spawn(canary::canary_loop(node.clone()));
    tokio::spawn(remote::reconcile_loop(node.clone()));
    tokio::spawn(upgrade::run(node.clone()));
    // placed storage: the shard store once the map names this server's disks; the metadata
    // group's hourly snapshot and checks
    tokio::spawn(placed::placed_loop(node.clone()));
    tokio::spawn(placed::care_loop(node.clone()));
    // the data disks init mounted after this process started (X-DELTA-NODE-INIT-24)
    tokio::spawn(disks::adopt_loop(node.clone()));
    // the metadata group's liveness overlay: own disks, and the leader's view of the others
    tokio::spawn(placed::liveness_loop(node.clone()));
    // the off-site copy of the one-server stage, when node.toml names a target
    tokio::spawn(offsite::copier_loop(node.clone()));
    if node.control.client().is_some() {
        tokio::spawn(node_token::token_loop(node.clone()));
    }
    Ok(node)
}

/// Where this node sends requests to its own S3 port (the ops-bucket archive, the cold export's
/// stand-in): `(url to sign for, (TLS name, address to dial))`. With TLS the URL keeps the public
/// host (the certificate's name, the SNI) on the local port and the name is pinned to `local`; without
/// it the URL is `local` itself. No DNS lookup, and no trip out to the internet and back in.
pub fn self_url(
    public_url: &str,
    tls: bool,
    local: SocketAddr,
) -> (String, Option<(String, SocketAddr)>) {
    if !tls {
        return (format!("http://{local}"), None);
    }
    match crate::util::http::host_of(public_url) {
        Some(host) if host.parse::<std::net::IpAddr>().is_err() => (
            format!("https://{host}:{}", local.port()),
            Some((host, local)),
        ),
        _ => (public_url.to_string(), None),
    }
}

/// How often a node polls Turso: `[dev] poll_interval_secs`, else 30 s.
pub fn poll_interval(knob: Option<azlin_proto::units::Secs>) -> Duration {
    knob.unwrap_or(azlin_proto::cadence::POLL).to_duration()
}

/// node.toml's `master_keys`; an entry that does not parse is logged and skipped.
fn trust_anchors(keys: &[String]) -> Vec<azlin_proto::master::Pin> {
    let mut anchors = Vec::new();
    for k in keys {
        match azlin_proto::master::Pin::parse_anchor(k) {
            Ok(p) => anchors.push(p),
            Err(e) => log::error!(target: "azlin::master_trust", "node.toml master_keys {k}: {e}"),
        }
    }
    anchors
}

/// node.toml's `[dev]` as a node of `kind` takes it: a dev build all of it, a release build none of
/// it. `true` when something was dropped (to log).
pub fn dev_knobs(dev: Dev, kind: BuildKind) -> (Dev, bool) {
    if kind.is_dev() || dev == Dev::default() {
        return (dev, false);
    }
    (Dev::default(), true)
}

/// The overlap of token-master generations: node.toml's `[dev]` setting (the tests shorten it),
/// never below the default in a release build.
fn generation_overlap(kind: BuildKind, configured: Option<i64>) -> i64 {
    let default = azlin_proto::master::DEFAULT_OVERLAP_SECS.to_i64();
    match configured {
        Some(secs) if kind.is_dev() => secs.max(0),
        Some(secs) => secs.max(default),
        None => default,
    }
}

/// The control tables' cache, in the node's state home ([`state_home`]).
pub const CONTROL_CACHE_FILE: &str = "control-cache.json";

/// node.toml's `[meta]` as this start can use it: `dir` (the metadata SSD) only when something is
/// mounted there. Under init an SSD that did not mount leaves an empty directory on the root file
/// system (RAM): then the metadata goes on from its mirror on the data disks, with an event.
fn mounted_meta(meta: &azlin_proto::node_toml::MetaToml) -> azlin_proto::node_toml::MetaToml {
    let under_init = platform::Platform::current().under_init();
    let (usable, unmounted) = meta_as_mounted(meta, under_init, is_mount_point);
    if let Some(dir) = unmounted {
        crate::event!(
            log::Level::Error,
            "meta_corrupt",
            "the metadata SSD ({dir}, label azlin-meta) is not mounted: the metadata goes on from its mirror on the data disks until it is back"
        );
    }
    usable
}

/// [`mounted_meta`] with its probes given: whether this runs under init, and whether a path is
/// a mount point. The `[meta]` to use, and the SSD's directory when it is not mounted (then `dir`
/// is none: meta.db and the Raft log never go to the RAM root, R01).
fn meta_as_mounted(
    meta: &azlin_proto::node_toml::MetaToml,
    under_init: bool,
    mounted: impl Fn(&std::path::Path) -> bool,
) -> (azlin_proto::node_toml::MetaToml, Option<String>) {
    let Some(dir) = meta.dir.as_deref().filter(|d| !d.trim().is_empty()) else {
        return (meta.clone(), None);
    };
    if !under_init || mounted(std::path::Path::new(dir)) {
        return (meta.clone(), None);
    }
    (
        azlin_proto::node_toml::MetaToml {
            dir: None,
            mirror: meta.mirror.clone(),
        },
        Some(dir.to_string()),
    )
}

/// Whether `p` is a mount point: it is on another device than its parent.
fn is_mount_point(p: &std::path::Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(p), p.parent().map(std::fs::metadata)) {
        (Ok(m), Some(Ok(parent))) => m.dev() != parent.dev(),
        _ => false,
    }
}

/// The control and map state files that exist but did not read or decode (K5-6).
pub(crate) fn state_unreadable(control: &Control) -> Vec<String> {
    let mut out = control.unreadable_state();
    if let Some(m) = control.map() {
        out.extend(m.unreadable_state());
    }
    out
}

/// The way to whoever has the secret keys of this server: the program at the other end of `line`, or this one when there is none. Then the
/// numbers of the group's keys lie in the home of the node's state and, where there is one, in the `mirror` of the metadata disk.
fn the_keyholder(
    cfg: &NodeToml,
    me: azlin_proto::placement::ServerId,
    line: Option<Arc<dyn keyholder::far::Connects>>,
    maps: &Arc<map::MapState>,
    home: &std::path::Path,
    mirror: Option<&std::path::Path>,
) -> anyhow::Result<keyholder::Way> {
    if let Some(line) = line {
        return keyholder::Way::there(line, maps.clone()).map_err(Fault::environment);
    }
    let places = std::iter::once(home).chain(mirror).map(PathBuf::from);
    let clock = keyholder::clock::OwnClock::of_this_server();
    let (seed, places) = (cfg.seed.clone(), places.collect());
    let keeper = keyholder::keeper::Keeper::new(seed, me, home, places, maps.clone(), clock);
    Ok(keyholder::Way::here(keeper, maps.clone()))
}

/// The node's state home: the disk that holds its metadata (`meta/`'s parent: the SSD, or the data
/// disk whose `meta/` is the group's), placed by what the disks hold (`placed::meta_paths`).
fn state_home(meta: &placed::MetaPaths, dirs: &[PathBuf]) -> anyhow::Result<PathBuf> {
    meta.dir
        .parent()
        .map(std::path::Path::to_path_buf)
        .or_else(|| dirs.first().cloned())
        .ok_or_else(|| anyhow::anyhow!("no usable data directory"))
}

/// What a start does with the disks before anything reads them: settles the state home (or
/// refuses the start), removes the staging files a crash left outside it, and reads whether this
/// node is a newcomer in its slot (a node without a Raft log yet: it audits before serving), or
/// refuses the start when that mark does not read. Whether it is one.
fn settle_disks(
    home: &state::StateHome,
    meta: &placed::MetaPaths,
    dirs: &[PathBuf],
) -> anyhow::Result<bool> {
    settle_state_home(home, dirs)?;
    let gone = remove_staging_left(&staging_dirs(meta, dirs));
    if !gone.is_empty() {
        log::warn!(target: "azlin::meta", "{} staging file(s) a crash left removed: {gone:?}", gone.len());
    }
    let mirror_log = meta.mirror.as_ref().map(|m| m.join("raft.db"));
    // whether the Raft log is there decides a newcomer's audit mark: a log whose stat fails is not "no log
    // yet" - the start is refused (the disk's, not the release's) rather than the mark written on a guess
    // (X-DELTA-INTEGRITY3-12)
    let log_there = |p: &std::path::Path| {
        crate::util::present::present(p).map_err(|e| {
            Fault::environment(format!(
                "{}: whether the Raft log is there is not known: {e}",
                p.display()
            ))
        })
    };
    let fresh_log = !log_there(&meta.dir.join("raft.db"))?
        && !match &mirror_log {
            Some(m) => log_there(m)?,
            None => false,
        };
    // K4-1: kept in the state home before the log exists, so a restart in the middle of the
    // newcomer's first slot audit is still a newcomer's
    let audit_path = home.file(state::StateFile::Audit);
    repair::newcomer_at_start(&audit_path, fresh_log).map_err(|e| {
        crate::event!(
            log::Level::Error,
            "meta_corrupt",
            "the node does not start: its slot audit's mark does not read ({e}); whether a newcomer's first audit is owed is not known. Write {{\"newcomer\":true}} to it to audit the slot before serving"
        );
        // the disk's or the operator's to fix, not the release's (X-DELTA-NODE-INIT-14)
        Fault::environment(format!(
            "{}: the newcomer's audit mark: {e}",
            audit_path.display()
        ))
    })
}

/// The directories outside the state home whose files the node replaces through a staging file
/// of its own ([`crate::util::durable::DurableFile`]): the metadata and its snapshots, their
/// mirror, each data disk and its burn-in runs.
fn staging_dirs(meta: &placed::MetaPaths, dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = vec![meta.dir.clone(), meta.dir.join("snapshots")];
    if let Some(m) = &meta.mirror {
        out.push(m.clone());
        out.push(m.join("snapshots"));
    }
    for d in dirs {
        out.push(d.clone());
        out.push(d.join(burnin::BURNIN_DIR));
    }
    out.sort();
    out.dedup();
    out
}

/// DURABLE27 round 2: each replace stages in a file of its own, so one a crash cut off between
/// its write and its rename is never overwritten; they piled up in the disks' and the
/// metadata's directories. The start removes an earlier run's (this run writes none yet).
fn remove_staging_left(dirs: &[PathBuf]) -> Vec<PathBuf> {
    dirs.iter()
        .flat_map(|d| crate::util::durable::remove_crash_leftovers(d, None))
        .collect()
}

/// Settles the node's own state into its home at start ([`state::settle`]): the newest home's set
/// moved in whole, the copies left on the data disks removed (K1-2, K4-12). Said in the log; a
/// problem is an event, and the next start tries again.
fn settle_state_home(home: &state::StateHome, dirs: &[PathBuf]) -> anyhow::Result<()> {
    let s = state::settle(home, dirs, azlin_proto::units::UnixSecs::new(now()));
    if !s.damaged.is_empty() {
        // never a guess: which set is the node's newest decides what is removed (test review 3)
        crate::event!(
            log::Level::Error,
            "meta_corrupt",
            "the node does not start: a state-home marker does not read ({}); which disk holds the node's newest state is not known. Check them, then repair or remove the damaged marker",
            s.damaged.join("; ")
        );
        // the disks' damage, which an operator repairs: the release that meets it again after a
        // rollback fails the same way, so it is not a crash of the release (X-DELTA-NODE-INIT-14)
        return Err(Fault::environment(format!(
            "a state-home marker does not read: {}",
            s.damaged.join("; ")
        )));
    }
    if let Some(from) = &s.took_from {
        log::warn!(target: "azlin::meta", "the node's state moved from {} to {} (a newer home than this one's)", from.display(), home.dir().display());
    }
    if !s.carried.is_empty() {
        log::warn!(target: "azlin::meta", "{} file(s) of the node's state carried over to {}: {:?}", s.carried.len(), home.dir().display(), s.carried);
    }
    if !s.removed.is_empty() {
        log::info!(target: "azlin::meta", "{} old cop(ies) of the node's state removed from the data disks", s.removed.len());
    }
    if !s.problems.is_empty() {
        crate::event!(
            log::Level::Error,
            "meta_corrupt",
            "the node's state was not settled into {} ({}); the next start tries again",
            home.dir().display(),
            s.problems.join("; ")
        );
    }
    Ok(())
}

/// Raises `floor` (kept at `path`) to a higher one another data disk kept: a disk that mounted
/// first held the node's floor once, and a floor never goes down (R01).
fn raise_floor_from(floor: &mut release_floor::Floor, path: &std::path::Path, dirs: &[PathBuf]) {
    if floor.unreadable.is_some() {
        return;
    }
    let mut raised = false;
    for d in dirs {
        let other_path = d.join(release_floor::FILE);
        if other_path == path {
            continue;
        }
        let other = release_floor::Floor::load(&other_path);
        let Some(h) = other
            .highest
            .as_deref()
            .filter(|_| other.unreadable.is_none())
        else {
            continue;
        };
        let higher = match floor.highest.as_deref() {
            Some(cur) => azlin_proto::release::is_downgrade(cur, h),
            None => azlin_proto::release::version_key(h).is_some(),
        };
        if higher {
            floor.highest = Some(h.to_string());
            raised = true;
        }
    }
    if raised {
        if let Err(e) = floor.save(path) {
            log::warn!(target: "azlin::upgrade", "{}: {e}", path.display());
        }
    }
}

/// How long an admin token lives: [`azlin_proto::admin_token::LIFETIME_SECS`]; a dev build's
/// node.toml `[dev] admin_token_lifetime_secs` shortens it (not below the minimum).
fn admin_token_lifetime(kind: BuildKind, dev: Option<i64>) -> i64 {
    match dev.filter(|_| kind.is_dev()) {
        Some(secs) => secs.max(azlin_proto::admin_token::MIN_LIFETIME_SECS.to_i64()),
        None => azlin_proto::admin_token::LIFETIME_SECS.to_i64(),
    }
}

/// Where a change of node.toml goes: under the image's init a request to init, as a plain
/// process the `--node-toml` file itself.
fn persist_target(node_toml: &std::path::Path) -> admin::Persist {
    if platform::Platform::current().under_init() {
        admin::Persist::Init(PathBuf::from(admin::CONFIG_DIR))
    } else {
        admin::Persist::File(node_toml.to_path_buf())
    }
}

/// The block's voters: one node per slot 0..n-1 of the layout, or `None` while a slot has no node
/// (a `node replace` between its two steps). A row in a slot the layout does not have is no
/// voter.
fn voters_of(nodes: &[azlin_proto::control::Node], n: u32) -> Option<BTreeMap<u64, BasicNode>> {
    let voters: BTreeMap<u64, BasicNode> = nodes
        .iter()
        .filter(|row| row.slot < n)
        .map(|row| {
            (
                row.id as u64,
                BasicNode {
                    addr: row.cluster_addr.clone(),
                },
            )
        })
        .collect();
    let slots: HashSet<u32> = nodes
        .iter()
        .filter(|r| r.slot < n)
        .map(|r| r.slot)
        .collect();
    (n > 0 && slots.len() == n as usize && voters.len() == n as usize).then_some(voters)
}

/// The metadata group: the cluster map's ([`placed::map_group`]: every server it lists, and which of them vote) once there is
/// one, else the block's node rows, which all vote (none while the layout is not full).
fn members_of(control: &Control) -> Option<raft::Group> {
    if let Some(v) = control
        .map()
        .and_then(|m| m.current())
        .and_then(|c| placed::map_group(&c.map))
    {
        return Some(v);
    }
    let st = control.get();
    let (k, m) = st.layout();
    voters_of(&st.snap.nodes, k.saturating_add(m)).and_then(raft::Group::all_vote)
}

/// A node whose Raft log is empty (a new block, a replacement, a wiped meta disk) asks its peers
/// before it initializes: only when every member answered and none has a log does it form the
/// block; when one runs it already, the leader adds this node and its log fills.
///
/// A node whose data disks say it was in a group before ([`raft::earlier_group`]) never forms a
/// new one: its log is missing, not new (R01). Once the node is in a group, its disks say so.
async fn bootstrap_loop(node: Arc<Node>, data_dirs: Vec<PathBuf>) {
    let mut said: Option<raft::Bootstrap> = None;
    let mut earlier = raft::earlier_group(&data_dirs, node.node_id);
    loop {
        // a disk that could not be looked at is looked at again: the answer waits for the disk, never for a guess
        if matches!(earlier, raft::Earlier::Unknown(_)) {
            earlier = raft::earlier_group(&data_dirs, node.node_id);
        }
        match node.raft.is_initialized().await {
            // a vote alone makes no member: a new node is one once a leader has sent it the voters. Marked before that, it would count
            // as one that lost its log when it starts again, and refuse the leader that still has to send them
            Ok(true) if !node.raft.knows_voters() => {
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
            Ok(true) => {
                raft::mark_group(&data_dirs, node.node_id);
                return;
            }
            Ok(false) => {}
            Err(e) => {
                crate::event!(log::Level::Error, "bootstrap", "raft state unreadable: {e}");
                return;
            }
        }
        // a fresh node that never reached the control plane knows neither the block nor the map:
        // it would take itself for the whole group
        if !node.control.is_loaded() {
            tokio::time::sleep(Duration::from_secs(2)).await;
            continue;
        }
        // Only the ones that vote form a new group, and only they are asked: with two servers the first one alone, whether
        // the second is there or not. That one waits for the leader, like any other without a vote.
        let members = members_of(&node.control).map_or_else(BTreeMap::new, |group| group.voting());
        let me_in = members.contains_key(&node.node_id);
        let peers: Vec<u64> = members
            .keys()
            .copied()
            .filter(|id| *id != node.node_id)
            .collect();
        let pings = futures::future::join_all(peers.iter().map(|p| node.cluster.ping(*p))).await;
        // a peer without a core answers, but says nothing of its Raft: it did not answer as far as
        // the decision goes (it may hold the block's history, and no second group forms beside it)
        let answers: Vec<Option<raft::PeerRaft>> = pings
            .into_iter()
            .map(|r| r.ok().and_then(|p| raft::PeerRaft::of(&p)))
            .collect();
        // rows that do not fill the layout yet (a block being registered): nothing to decide
        let decision = if members.is_empty() {
            raft::Bootstrap::Wait
        } else {
            raft::bootstrap_decision(members.len(), me_in, &answers, earlier.refuses())
        };
        match decision {
            raft::Bootstrap::Initialize => match node.raft.initialize(members.clone()).await {
                Ok(()) => {
                    raft::mark_group(&data_dirs, node.node_id);
                    // the new group's founding entry: its id keeps its off-site copy apart
                    // from every other group's
                    tokio::spawn(offsite::found_group(node.clone()));
                    let ids: Vec<u64> = members.keys().copied().collect();
                    crate::event!(
                        log::Level::Warn,
                        "bootstrap",
                        "formed the block's Raft group with {ids:?} ({} of {} answered, all without a log)",
                        1 + answers.iter().flatten().count(),
                        members.len()
                    );
                    return;
                }
                Err(e) => crate::event!(log::Level::Error, "bootstrap", "raft initialize: {e}"),
            },
            raft::Bootstrap::Join if said != Some(decision) => crate::event!(
                log::Level::Warn,
                "bootstrap",
                "node {} has no Raft log and the block runs: waiting for its leader to add this node",
                node.node_id
            ),
            raft::Bootstrap::Refuse if said != Some(decision) => match &earlier {
                raft::Earlier::Unknown(why) => crate::event!(
                    log::Level::Error,
                    "meta_corrupt",
                    "node {} has no Raft log at {}, and a data disk cannot be looked at ({why}): whether this node was in a metadata group is not known, so it forms no new group and takes no writes until the disk answers (it asks again every 2 s)",
                    node.node_id,
                    node.meta_paths.dir.display()
                ),
                other => crate::event!(
                    log::Level::Error,
                    "meta_corrupt",
                    "node {} has no Raft log at {}, but it was in a metadata group ({}): its log is missing, not new, so it forms no new group and takes no writes. Mount the disk that holds meta/ or meta-mirror/ again, or restore meta from the off-site copy",
                    node.node_id,
                    node.meta_paths.dir.display(),
                    other.why()
                ),
            },
            raft::Bootstrap::Wait if said != Some(decision) => crate::event!(
                log::Level::Warn,
                "bootstrap",
                "node {} has no Raft log: waiting for a majority of the block's {} nodes to answer",
                node.node_id,
                members.len()
            ),
            _ => {}
        }
        said = Some(decision);
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// How long one step of the start may go without making progress before the process ends itself
/// (REVIEW28 B7-2). The admin port answers 503 for as long as the start runs, so init's liveness
/// probe no longer kills a start for having no listener; a start that really hangs is ended here
/// instead, step by step. The budget counts from the step's beginning or from the last time it
/// reported progress ([`status::start_progress`]: the hash of a snapshot, SQLite's check of a
/// database, the copy of a file report as they go), so a recovery of a big meta.db that is working
/// is allowed and a stuck one is not; [`status::START_STEP_CEILING`] bounds a step that reports
/// and never ends (X-DELTA-NODE-INIT-2: it was judged by age, and a recovery past 20 minutes was
/// ended at every start, for ever).
const START_STEP_BUDGET: Duration = crate::contract::exit::START_STEP_BUDGET_SECS.to_duration();

/// sysexits' EX_SOFTWARE: a start that hangs is a fault of the release (init counts it toward the
/// rollback, as any exit before), never "the environment" (EX_TEMPFAIL, 75).
const EXIT_START_HUNG: i32 = crate::contract::exit::EX_SOFTWARE;

/// How often the watch looks at the step the start is at.
const START_WATCH_EVERY: Duration = Duration::from_secs(5);

/// The budget one step of the start runs under: node.toml's `[dev] start_step_budget_secs` (a
/// release build drops `[dev]` before it gets here, [`dev_knobs`]), else [`START_STEP_BUDGET`].
fn start_step_budget(dev: &Dev) -> Duration {
    dev.start_step_budget_secs
        .map_or(START_STEP_BUDGET, |secs| Duration::from_secs(secs.get()))
}

/// Ends the process when a step of the start makes no progress for its budget ([`START_STEP_BUDGET`],
/// or the dev knob's) or lasts past [`status::START_STEP_CEILING`]: a thread that looks every
/// [`START_WATCH_EVERY`] until the start is over ([`StartWatch::done`]) or fails (dropped).
struct StartWatch(Arc<AtomicBool>);

impl StartWatch {
    fn begin(budget: Duration) -> StartWatch {
        StartWatch::begin_with(budget, START_WATCH_EVERY)
    }

    /// [`StartWatch::begin`], looking every `every` (a test's own).
    fn begin_with(budget: Duration, every: Duration) -> StartWatch {
        let over = Arc::new(AtomicBool::new(false));
        let looking = over.clone();
        let spawned = std::thread::Builder::new()
            .name("start-budget".into())
            .spawn(move || loop {
                std::thread::sleep(every);
                if looking.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(over) = status::start_overdue(budget) {
                    let said = format!(
                        "the start has been at \"{}\" for {} s and made no progress for {} s (its budget is {} s without progress, {} s in all): ending the process",
                        over.step,
                        over.age.as_secs(),
                        over.quiet.as_secs(),
                        budget.as_secs(),
                        status::START_STEP_CEILING.max(budget).as_secs()
                    );
                    log::error!(target: "azlin::started", "{said}");
                    eprintln!("{said}");
                    std::process::exit(EXIT_START_HUNG);
                }
            });
        if let Err(e) = spawned {
            log::error!(target: "azlin::started", "the start's watch did not start ({e}): a start that hangs is not ended");
        }
        StartWatch(over)
    }

    /// The start is over: the watch ends.
    fn done(self) {}
}

impl Drop for StartWatch {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// What a step of the leader that cannot be taken back needs of the control state (ARCH28 RF18,
/// REVIEW28 LANE-N1-1 and X-AR1-2): the state is read again just now, the age of what it holds is
/// judged AFTER that read (a forced poll that finds another running returns without polling), and
/// only then is the state read. A purge acts on what the rows say (a ban lifted, a longer
/// retention, a bucket's move) and a change of the Raft voters on the `nodes` rows (a `node
/// replace`): a leader whose polls failed for days acted on a state from before, and reverted the
/// replace. `Control::view(Need::Destroy)` is this, in `control.rs`, once B30-N-NODE lands it.
pub(crate) trait DestroyInput {
    /// The control state a step reads.
    type State;
    /// Reads the control rows again, now.
    async fn refresh(&self);
    /// How old the control state is after that.
    fn age(&self) -> azlin_proto::units::Secs;
    /// The state itself.
    fn state(&self) -> Self::State;
}

impl DestroyInput for Node {
    type State = Arc<control::Unsealed>;

    async fn refresh(&self) {
        self.control.refresh_now().await;
    }

    fn age(&self) -> azlin_proto::units::Secs {
        repair::control_age(self)
    }

    fn state(&self) -> Arc<control::Unsealed> {
        self.control.get()
    }
}

/// The control state for a step that cannot be taken back, or why it waits: refreshed first, never
/// older than [`repair::PURGE_CONTROL_MAX_AGE`] ([`DestroyInput`]).
pub(crate) async fn destroy_input<S: DestroyInput>(input: &S) -> Result<S::State, String> {
    input.refresh().await;
    if let Some(why) = repair::purge_control_refusal(input.age()) {
        return Err(why);
    }
    Ok(input.state())
}

/// What [`membership_loop`] has of its node, so that a test can run the loop itself.
pub(crate) trait VoterHost: DestroyInput + Send + Sync + 'static {
    /// The wait before the next turn.
    async fn wait(&self);
    async fn is_leader(&self) -> bool;
    /// Two maps with one number that this server has seen, while the root key has not said which one counts.
    fn dispute(&self) -> Option<azlin_proto::placement::sign::Dispute>;
    /// The group as the map or the node rows have it; none while a slot has no node.
    fn wanted(&self) -> Option<raft::Group>;
    /// Why there is none `wanted`.
    fn not_full(&self) -> String;
    fn is_made_of(&self, want: &raft::Group) -> bool;
    /// Makes `want` the group. An error says what is not done yet.
    async fn change(&self, want: &raft::Group) -> Result<(), String>;
}

impl VoterHost for Node {
    async fn wait(&self) {
        tokio::time::sleep(Duration::from_secs(self.intervals().membership)).await;
    }

    async fn is_leader(&self) -> bool {
        self.raft.is_leader().await
    }

    fn dispute(&self) -> Option<azlin_proto::placement::sign::Dispute> {
        self.maps.dispute()
    }

    fn wanted(&self) -> Option<raft::Group> {
        members_of(&self.control)
    }

    fn not_full(&self) -> String {
        let st = self.control.get();
        let (k, m) = st.layout();
        let rows: Vec<String> = st
            .snap
            .nodes
            .iter()
            .map(|n| format!("{} in slot {}", n.name, n.slot))
            .collect();
        let vote: std::collections::BTreeSet<u64> =
            self.raft.metrics().membership_config.voter_ids().collect();
        format!(
            "the node rows ({}) do not fill the {k}+{m} layout: the Raft voters stay {vote:?}",
            rows.join(", "),
        )
    }

    fn is_made_of(&self, want: &raft::Group) -> bool {
        self.raft.is_made_of(want)
    }

    async fn change(&self, want: &raft::Group) -> Result<(), String> {
        self.raft
            .change_membership(want)
            .await
            .map_err(|e| e.to_string())
    }
}

/// Whether the leader may change the voters. An error says why not.
fn voters_may_change(
    dispute: Option<&azlin_proto::placement::sign::Dispute>,
) -> Result<(), String> {
    match dispute {
        None => Ok(()),
        Some(dispute) => Err(dispute.to_string()),
    }
}

/// The leader keeps the Raft membership equal to the map, or to the block's `nodes` rows without one. `node replace` puts the
/// new node into the slot; the nodes re-read `nodes` on their next poll and reconfigure. It changes
/// the voters only on rows it read again just now ([`destroy_input`]): a stale leader would revert
/// a replace. While two maps are in dispute the voters stay as they are: the maps name them too.
async fn membership_loop<H: VoterHost>(node: Arc<H>) {
    let mut waiting: Option<String> = None;
    loop {
        node.wait().await;
        if !node.is_leader().await {
            waiting = None;
            continue;
        }
        let input = destroy_input(&*node).await;
        if let Err(why) = input.and_then(|_| voters_may_change(node.dispute().as_ref())) {
            let why = format!("the Raft voters stay as they are: {why}");
            if waiting.as_deref() != Some(why.as_str()) {
                status::status_event(azlin_proto::events::EventKind::Membership, why.clone());
                waiting = Some(why);
            }
            continue;
        }
        let Some(want) = node.wanted() else {
            // A slot without a node: the voters stay as they are until the layout is full.
            let why = node.not_full();
            if waiting.as_deref() != Some(why.as_str()) {
                status::status_event(azlin_proto::events::EventKind::Membership, why.clone());
                waiting = Some(why);
            }
            continue;
        };
        // a new server is a member before it votes, so the members alone do not say that it is done
        if node.is_made_of(&want) {
            waiting = None;
            continue;
        }
        match node.change(&want).await {
            Ok(()) => {
                waiting = None;
                status::status_event(
                    azlin_proto::events::EventKind::Membership,
                    format!("the metadata group is {want}"),
                );
            }
            Err(e) => {
                // Said once for each reason and not in every round: a server that is being installed can take an hour.
                let why = format!("the metadata group does not become {want} yet: {e}");
                if waiting.as_deref() != Some(why.as_str()) {
                    status::status_event(azlin_proto::events::EventKind::Membership, why.clone());
                    waiting = Some(why);
                }
            }
        }
    }
}

/// Which servers this node lets in and calls: looked up as soon as another copy of the rows or of the
/// map was taken in, and once in a poll's time whatever happens, as when the Raft voters were changed.
async fn roster_loop(
    node: Arc<Node>,
    mut roster: cluster::roster::Roster,
    data_dirs: Vec<PathBuf>,
    mut earlier: raft::Earlier,
) {
    loop {
        // a disk that could not be looked at is looked at again, as in bootstrap_loop. That one marks the disks only when the voters are
        // known, so a mark that is found here is from an earlier run
        if matches!(earlier, raft::Earlier::Unknown(_)) && !node.raft.knows_voters() {
            earlier = raft::earlier_group(&data_dirs, node.node_id);
        }
        let voters = node.raft.voters(&earlier);
        roster.refresh(&node.control, &voters, &node.net);
        // as long as the core has not said who votes, a removed server may be let in, or be missed: that is looked at again soon
        let pause = match voters {
            raft::Voters::Are(_) => node.control.poll_interval,
            raft::Voters::Newcomer | raft::Voters::NotSaid | raft::Voters::NoCore => {
                node.control.poll_interval.min(Duration::from_secs(1))
            }
        };
        // drop: both ends mean the same, look now
        let _ = tokio::time::timeout(pause, node.control.taken_in.notified()).await;
    }
}

/// `/health` on the S3 port too, for the load balancer's check.
struct HealthRoute {
    /// The node whose readiness `/health` reports.
    node: Arc<Node>,
}

#[async_trait::async_trait]
impl s3s::route::S3Route for HealthRoute {
    fn is_match(
        &self,
        method: &http::Method,
        uri: &http::Uri,
        _: &http::HeaderMap,
        _: &mut http::Extensions,
    ) -> bool {
        method == http::Method::GET && uri.path() == "/health"
    }
    async fn check_access(&self, _req: &mut s3s::S3Request<s3s::Body>) -> s3s::S3Result<()> {
        Ok(())
    }
    async fn call(
        &self,
        _req: s3s::S3Request<s3s::Body>,
    ) -> s3s::S3Result<s3s::S3Response<s3s::Body>> {
        let (ready, reason) = self.node.is_ready();
        let mut resp = s3s::S3Response::new(s3s::Body::from(format!("{reason}\n")));
        resp.status = Some(if ready {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        });
        Ok(resp)
    }
}

/// The s3s configuration a node serves with: [`s3::s3_config`], and in a dev build the presigned-URL
/// skew s3s checks on the system clock widened. A dev clock offset (chaos clock-skew, gc-grace)
/// moves the node's clock off the system's: the front refuses past MAX_SKEW_SECS on the node's
/// clock, so s3s's second check on the system clock must not refuse what the node's clock takes
/// (CHAOSBLOCK28). A function of its own, so that the config the listeners serve with - the dev
/// rewrite included - is what the tests of the body limits read (REVIEW28 B6-TS9).
pub(crate) fn service_config(kind: BuildKind) -> s3s::config::S3Config {
    let mut cfg = s3::s3_config();
    if kind.is_dev() {
        cfg.presigned_url_max_skew_time_secs = 400 * 86_400;
    }
    cfg
}

fn s3_service(node: &Arc<Node>) -> s3::Front {
    let mut b = s3s::service::S3ServiceBuilder::new(s3::AzlinS3 { node: node.clone() });
    let config = s3s::config::StaticConfigProvider::new(Arc::new(service_config(node.kind())));
    b.set_config(Arc::new(config));
    b.set_auth(s3::auth::Auth { node: node.clone() });
    b.set_access(s3::auth::Auth { node: node.clone() });
    b.set_route(HealthRoute { node: node.clone() });
    let maps: Arc<dyn cluster::shards::MapView> = node.maps.clone();
    s3::Front(b.build(), Some(maps), s3::limits::S3_BODY)
}

/// "S3 over iroh": the node's Ed25519 identity is its iroh endpoint id;
/// every bi-directional stream carries one HTTP/1.1 request, served by the same S3 service. Streams
/// are independent QUIC streams, so parallel requests never wait for each other.
/// The UDP sockets the iroh endpoint bound (for `/admin/status.iroh_addrs`: a client on the same
/// network dials them directly without relay discovery).
pub static IROH_ADDRS: OnceLock<Vec<String>> = OnceLock::new();

/// The node's iroh endpoint as node.toml's `[iroh]` says: n0's presets (their relays, their DNS) unless
/// it names relays of its own or turns the lookup off.
#[cfg(feature = "iroh")]
fn iroh_builder(cfg: &azlin_proto::node_toml::Iroh) -> Result<iroh::endpoint::Builder, String> {
    let mut b = if cfg.n0_lookup() {
        iroh::Endpoint::builder(iroh::endpoint::presets::N0)
    } else {
        // no address lookup and no relays until named: what a local block wants
        iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
    };
    // the fixed UDP port (node.toml `[iroh] port`, 7001): the firewall opens it and the refresh
    // names `<ipv4>:<port>`, so a client dials the node directly
    let port = cfg.udp_port();
    b = b
        .bind_addr(std::net::SocketAddrV4::new(
            std::net::Ipv4Addr::UNSPECIFIED,
            port,
        ))
        .map_err(|e| format!("iroh UDP port {port}: {e}"))?;
    if !cfg.relays.is_empty() {
        let urls = cfg
            .relays
            .iter()
            .map(|u| {
                u.parse::<iroh::RelayUrl>()
                    .map_err(|e| format!("relay {u}: {e}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        b = b.relay_mode(iroh::RelayMode::Custom(iroh::RelayMap::from_iter(urls)));
    }
    // the relays, pkarr and DNS-over-HTTPS servers iroh reaches over TLS: pinned roots, as the
    // control plane's, never the whole public set
    let roots = crate::util::trust::TrustPolicy::relays(&cfg.relay_roots)
        .map_err(|e| format!("[iroh] relay_roots: {e}"))?;
    b = b.ca_tls_config(relay_ca_config(&roots));
    // the same caps as the TCP path: a bounded number of S3 streams per connection, and an
    // idle connection closed instead of held open
    let idle = Duration::from_secs(IROH_IDLE_SECS)
        .try_into()
        .map_err(|e| format!("iroh idle timeout: {e:?}"))?;
    let transport = iroh::endpoint::QuicTransportConfig::builder()
        .max_concurrent_bidi_streams(iroh::endpoint::VarInt::from_u32(H2_MAX_STREAMS))
        .max_concurrent_uni_streams(iroh::endpoint::VarInt::from_u32(0))
        .max_idle_timeout(Some(idle))
        .build();
    Ok(b.transport_config(transport))
}

/// A connection of the S3-over-iroh endpoint closes after this long without traffic.
#[cfg(feature = "iroh")]
const IROH_IDLE_SECS: u64 = 30;

/// iroh's TLS trust for its relays and DNS servers: exactly the roots `policy` names.
#[cfg(feature = "iroh")]
pub(crate) fn relay_ca_config(policy: &crate::util::trust::TrustPolicy) -> iroh::tls::CaTlsConfig {
    iroh::tls::CaTlsConfig::custom_roots(policy.certs().iter().cloned())
}

#[cfg(feature = "iroh")]
async fn s3_serve_iroh(node: Arc<Node>) {
    pub const IROH_ALPN: &[u8] = azlin_proto::s3req::IROH_ALPN;
    let sk = iroh::SecretKey::from_bytes(&node.store_keys.identity().to_bytes());
    let builder = match iroh_builder(&node.cfg.iroh) {
        Ok(b) => b,
        Err(e) => {
            log::error!(target: "azlin::iroh", "iroh endpoint: {e}");
            return;
        }
    };
    let ep = match builder
        .dns_resolver(node.dns.for_iroh())
        .secret_key(sk)
        .alpns(vec![IROH_ALPN.to_vec()])
        .bind()
        .await
    {
        Ok(ep) => ep,
        Err(e) => {
            log::error!(target: "azlin::iroh", "iroh endpoint: {e}");
            return;
        }
    };
    let bound: Vec<String> = ep.bound_sockets().iter().map(|a| a.to_string()).collect();
    log::warn!(target: "azlin::iroh", "S3 over iroh: endpoint id {} on {}", ep.id(), bound.join(", "));
    let _ = IROH_ADDRS.set(bound);
    let service = s3_service(&node);
    while let Some(incoming) = ep.accept().await {
        let service = service.clone();
        let node = node.clone();
        tokio::spawn(async move {
            let Ok(conn) = incoming.await else { return };
            // the same public endpoint as TCP: the per-client and node caps, counted per peer id
            let Some(_slot) = s3::limits::CONNECTIONS.try_open_peer(*conn.remote_id().as_bytes())
            else {
                s3::limits::refused_connection();
                conn.close(iroh::endpoint::VarInt::from_u32(0), b"too many connections");
                return;
            };
            let _open = OpenConnection::new(&node);
            loop {
                let Ok((send, recv)) = conn.accept_bi().await else {
                    break;
                };
                let service = service.clone();
                tokio::spawn(crate::util::panics::guard(async move {
                    // the protections of the TCP path, from the one value both read (`S3_STREAM`)
                    let io = tokio::io::join(recv, send);
                    if let Err(e) = serve::serve_conn(io, service, s3_panicked, S3_STREAM).await {
                        log::debug!("iroh stream: {e}");
                    }
                }));
            }
        });
    }
}

/// One open S3 connection in [`status::Stats`]: counted when accepted, uncounted when its task ends,
/// however it ends.
struct OpenConnection(Arc<Node>);

impl OpenConnection {
    fn new(node: &Arc<Node>) -> OpenConnection {
        node.stats.opened();
        OpenConnection(node.clone())
    }
}

impl Drop for OpenConnection {
    fn drop(&mut self) {
        self.0.stats.closed();
    }
}

/// What an S3 listener speaks.
enum S3Port {
    /// Plain HTTP: node.toml without `[tls] enabled` (process mode, local VMs).
    Plain,
    /// TLS with the block's certificate (`ports.s3` with `[tls] enabled`).
    Tls(tokio_rustls::TlsAcceptor),
    /// `[tls] plain_port`: plain HTTP while [`tls::plain_allowed`] says so, else every connection
    /// is closed at once (clients fail over to HTTPS).
    Fallback,
}

/// How long a TLS handshake may take before the connection is dropped.
const TLS_HANDSHAKE_SECS: u64 = 10;

/// How long a client may take to send a request's head (slowloris).
pub const HEADER_READ_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(30);

/// HTTP/2 pings an idle connection this often and drops it when a ping goes unanswered this long.
const H2_PING_SECS: u64 = 30;
const H2_PING_TIMEOUT_SECS: u64 = 20;
/// Concurrent requests on one HTTP/2 connection (hyper's default is 200).
const H2_MAX_STREAMS: u32 = 64;

/// HTTP/2 on the listeners that speak it: S3 over TCP and the cluster port.
pub(crate) const H2: serve::H2Limits = serve::H2Limits {
    ping: Duration::from_secs(H2_PING_SECS),
    ping_timeout: Duration::from_secs(H2_PING_TIMEOUT_SECS),
    streams: H2_MAX_STREAMS,
};

/// What an S3 connection is held to whatever it is carried on (REVIEW28 X-AR4-16): a request's
/// head within [`HEADER_READ_SECS`], and a client that stops reading loses its connection, and the
/// response body behind it, after [`datapath::GET_SEND_DEADLINE`] (R24). S3 over iroh is this
/// alone (each QUIC stream carries one HTTP/1.1 request); over TCP it is [`S3_TCP`], this and
/// HTTP/2 - one value, so the two paths cannot drift apart.
pub(crate) const S3_STREAM: serve::ConnLimits =
    serve::ConnLimits::http1(HEADER_READ_SECS.to_duration(), datapath::GET_SEND_DEADLINE);

/// S3 over TCP: [`S3_STREAM`], and HTTP/2 within [`H2`].
pub(crate) const S3_TCP: serve::ConnLimits = S3_STREAM.with_h2(H2);

async fn s3_serve(node: Arc<Node>, listener: tokio::net::TcpListener, port: S3Port) {
    let service = s3_service(&node);
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(x) => x,
            Err(e) => {
                log::warn!("s3 accept: {e}");
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        let Some(slot) = s3::limits::CONNECTIONS.try_open(peer.ip()) else {
            s3::limits::refused_connection();
            drop(stream);
            continue;
        };
        if matches!(port, S3Port::Fallback)
            && !tls::plain_allowed(&node.cfg.tls, node.tls.loaded().is_some())
        {
            drop(stream);
            continue;
        }
        let acceptor = match &port {
            S3Port::Tls(a) => Some(a.clone()),
            S3Port::Plain | S3Port::Fallback => None,
        };
        let service = service.clone();
        let open = OpenConnection::new(&node);
        tokio::spawn(crate::util::panics::guard(async move {
            let _open = open;
            let _slot = slot;
            // a request that panics answers 500 and the connection, the node, go on (M05); a client
            // that stops reading loses its connection after the deadline, and with it the response
            // body that holds chunks and its key's slot (REVIEW27 R24): both in `serve_conn`
            let served = match acceptor {
                None => serve::serve_conn(stream, service, s3_panicked, S3_TCP).await,
                Some(acceptor) => {
                    let limit = Duration::from_secs(TLS_HANDSHAKE_SECS);
                    match serve::tls_accept(&acceptor, stream, limit).await {
                        Ok(tls) => serve::serve_conn(tls, service, s3_panicked, S3_TCP).await,
                        Err(e) => {
                            log::debug!("s3 tls handshake: {e}");
                            return;
                        }
                    }
                }
            };
            if let Err(e) = served {
                log::debug!("s3 conn: {e}");
            }
        }));
    }
}

/// The S3 answer to a request that panicked inside the node (M05): a 500 the client retries.
fn s3_panicked() -> s3s::HttpResponse {
    let body = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Error><Code>InternalError</Code><Message>the request failed inside the node; send it again</Message></Error>";
    let mut resp = http::Response::new(s3s::Body::from(body.to_string()));
    *resp.status_mut() = http::StatusCode::INTERNAL_SERVER_ERROR;
    resp.headers_mut().insert(
        http::header::CONTENT_TYPE,
        http::HeaderValue::from_static("application/xml"),
    );
    resp
}

/// On every control poll: the block's `tls_certs` row into the listener's resolver, served from
/// the next handshake on. A refused row stays an `azlin::tls` event, and a certificate near its end
/// is one event a day.
async fn tls_loop(node: Arc<Node>) {
    let roots = tls::roots(&node.cfg.tls.extra_roots);
    let mut warned_day = -1;
    let mut warned_hour = -1;
    let mut said_missing = false;
    loop {
        let st = node.control.get();
        let t = now();
        match (&st.snap.tls_cert, &st.block_key) {
            (Some(row), Some(block_key)) => {
                let public_url = st.my_node.as_ref().map(|n| n.public_url.as_str());
                let endpoint = st.block().map(|b| b.endpoint.as_str());
                let names = tls::names_of(public_url, endpoint);
                match node.tls.install(row, block_key, &names, &roots, t) {
                    Ok(true) => {
                        let until = azlin_proto::time::rfc3339(
                            node.tls.loaded().map_or(0, |l| l.not_after),
                        );
                        log::warn!(target: "azlin::tls", "serving the block certificate for {} until {until}", names.join(", "));
                    }
                    Ok(false) => {}
                    Err(e) => {
                        log::error!(target: "azlin::tls", "the certificate in tls_certs is refused, the served one stays: {e}")
                    }
                }
            }
            (None, _)
                if !said_missing && node.tls.loaded().is_none() && node.tls.own().is_none() =>
            {
                said_missing = true;
                log::warn!(target: "azlin::tls", "no certificate for this block in tls_certs: `azctl cert issue`; TLS handshakes fail until then");
            }
            _ => {}
        }
        // the extra domains' certificates (the failover domain's), for n<ID>.<domain>
        if let Some(block_key) = &st.block_key {
            // the name `lb sync` and the refresh use there: the nodes row's (`n<ID>`)
            let label = st
                .my_node
                .as_ref()
                .map(|n| n.name.clone())
                .unwrap_or_else(|| node.name.clone());
            let rows: Vec<_> = st
                .snap
                .tls_domain_certs
                .iter()
                .take(tls::MAX_DOMAINS)
                .collect();
            for row in &rows {
                let names = vec![format!("{label}.{}", row.domain.to_ascii_lowercase())];
                match node.tls.install_domain(row, block_key, &names, &roots, t) {
                    Ok(true) => {
                        let until = azlin_proto::time::rfc3339(row.not_after);
                        log::warn!(target: "azlin::tls", "serving the {} certificate for {} until {until}", row.domain, names.join(", "));
                    }
                    Ok(false) => {}
                    Err(e) => {
                        log::error!(target: "azlin::tls", "the {} certificate in tls_domain_certs is refused: {e}", row.domain)
                    }
                }
            }
            let keep: Vec<String> = rows.iter().map(|r| r.domain.clone()).collect();
            node.tls.keep_domains(&keep);
        }
        // a month ahead a warning a day; expired and still served an error an hour, the
        // `tls_expired` event the watcher pages on
        let mut served: Vec<(String, i64)> = Vec::new();
        if let Some(l) = node.tls.own() {
            served.push(("this node's own certificate".into(), l.not_after));
        }
        if let Some(l) = node.tls.loaded() {
            served.push(("the block certificate".into(), l.not_after));
        }
        for (domain, l) in node.tls.loaded_domains() {
            served.push((format!("the {domain} certificate"), l.not_after));
        }
        let (day, hour) = (t.div_euclid(86_400), t.div_euclid(3600));
        let (mut said_expired, mut said_soon) = (false, false);
        for (what, not_after) in &served {
            match tls::expiry_notice(*not_after, t) {
                tls::ExpiryNotice::Expired { days } if hour != warned_hour => {
                    said_expired = true;
                    log::error!(target: "azlin::tls_expired", "serving {what}, which expired {days} day(s) ago: clients refuse every handshake; `azctl cert renew`");
                }
                tls::ExpiryNotice::Soon { days } if day != warned_day => {
                    said_soon = true;
                    log::warn!(target: "azlin::tls", "{what} expires in {days} days: `azctl cert renew`");
                }
                _ => {}
            }
        }
        if said_expired {
            warned_hour = hour;
        }
        if said_soon {
            warned_day = day;
        }
        tokio::time::sleep(node.control.poll_interval).await;
    }
}

/// The leader's quota stamp on a write that adds bytes: the bucket's quota from the control
/// state less `orphaned` (what shares that are no longer live left in the bucket, the owner's
/// now), replacing whatever the proposing node put there. An operator's exemption (the
/// off-site restore's) stays when this leader proposes the write itself; a peer's is the
/// bucket's quota like any write (K12-1: no peer can show the leader the operator's order, and
/// any pinned server could write past every quota with it). A bucket the control state does not
/// know is refused, never written unchecked.
///
/// On a drive that is read-only to its clients the front lets through only its owner's index
/// commits, each carrying the drive's line (the bytes at the freeze and an allowance) as its
/// quota: that line stays when it is below the plan's, so concurrent index commits are held to
/// it in log order (K1-6: the plan's quota replaced it, and each could pass the front's check
/// alone, overshooting by up to concurrency x the allowance).
pub fn stamp_quota(
    req: &mut RaftRequest,
    snap: &azlin_proto::control::ControlSnapshot,
    orphaned: u64,
    from_peer: bool,
) -> Result<(), String> {
    let Some((bucket, quota)) = req.quota_mut() else {
        return Ok(());
    };
    if matches!(quota, QuotaCheck::Exempt(_)) && !from_peer {
        return Ok(());
    }
    let row = snap
        .bucket(bucket)
        .ok_or_else(|| format!("bucket {bucket} is not in this leader's control state"))?;
    let orphaned = azlin_proto::units::ByteSize::new(orphaned);
    let plan = QuotaCheck::of_quota(Some(row.quota_bytes.saturating_sub(orphaned)));
    *quota = match (*quota, plan) {
        (
            QuotaCheck::Enforce(azlin_proto::raft::StoredBytes(line)),
            QuotaCheck::Enforce(azlin_proto::raft::StoredBytes(q)),
        ) if row.read_only => QuotaCheck::Enforce(azlin_proto::raft::StoredBytes(line.min(q))),
        _ => plan,
    };
    Ok(())
}

/// Whether a write charged to share `g` stays in what the share grants (K12-1): its bucket is the
/// grant's, and the key it names is under the grant's prefix: the key it writes, the key a session
/// replaces, or for a part the key of its upload (`upload_key`, from meta.db; a part of an upload
/// the bucket does not have is refused). The S3 front checks the credential's prefix; the leader
/// checks the entry, whoever forwarded it.
pub fn share_write_fits(
    g: &azlin_proto::control::ShareGrant,
    inner: &RaftRequest,
    upload_key: &dyn Fn(&str, &str) -> Option<String>,
) -> Result<(), String> {
    if inner.bucket() != Some(g.bucket.as_str()) {
        return Err(format!(
            "share {}: a write to {:?}, the share is in {}",
            g.id,
            inner.bucket(),
            g.bucket
        ));
    }
    let key = match inner {
        RaftRequest::PartPut {
            bucket, upload_id, ..
        }
        | RaftRequest::PartCommit {
            bucket, upload_id, ..
        } => Some(upload_key(bucket, upload_id).ok_or_else(|| {
            format!(
                "share {}: a part of upload {upload_id}, which {bucket} does not have",
                g.id
            )
        })?),
        other => other.key().map(String::from),
    };
    match key {
        Some(key) if !key.starts_with(&g.prefix) => Err(format!(
            "share {}: a write to {key}, outside its prefix {}",
            g.id, g.prefix
        )),
        _ => Ok(()),
    }
}

/// What the leader reads while it makes a proposed entry ready for its log ([`seal_entry`]): its
/// state machine, its control rows, the time of the group, who it is, and whether every node of
/// the group reads protocol 6. The node builds it in `propose_local`; a test builds it over a MetaDb.
pub struct LeaderView<'a> {
    pub db: &'a meta::db::MetaDb,
    pub snap: &'a azlin_proto::control::ControlSnapshot,
    /// The read-only buckets' bytes at their freeze, as unsealed ([`control::Unsealed`]).
    pub frozen_bytes: &'a std::collections::HashMap<String, u64>,
    /// The time that every entry gets ([`raft::RaftNode::stamp`]).
    pub now: i64,
    /// Whether the servers agree on it. No wait begins or ends with an entry whose time they do not agree on.
    pub sure: Sure,
    pub me: u64,
    pub group_speaks_6: bool,
}

/// Why the leader does not log an entry ([`seal_entry`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SealRefusal {
    /// The write's bucket is not in the leader's control rows (perhaps newer than its last poll).
    UnknownBucket(String),
    /// Refused for what it asks.
    Refused(String),
    /// The leader's state machine did not read.
    Failed(String),
}

/// Why the leader refuses a delete under a lockdown's pause (`until`), at `now`: a pause that
/// holds, or a control state too old (`fresh` false) to say whether one does.
pub fn delete_pause_refusal(
    fresh: bool,
    until: Option<i64>,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::NodeClock>,
) -> Option<String> {
    if !fresh {
        return Some(
            "this leader's control state is too old to check the delete pause; tried again".into(),
        );
    }
    s3::auth::delete_paused(until, now.get()).then(|| "deletes are paused after a lockdown".into())
}

/// One delete of `bucket` in the leader's window (`w`: the 10 s window `t` and the count per
/// bucket): whether it is within `limit`. `seed` is what meta.db applied in this window already,
/// for a bucket this window has no count of yet.
pub fn count_delete(
    w: &mut (i64, std::collections::HashMap<String, u32>),
    t: i64,
    bucket: &str,
    seed: Option<u32>,
    limit: u32,
) -> bool {
    if w.0 != t {
        *w = (t, Default::default());
    }
    let n = w.1.entry(bucket.to_string()).or_insert(seed.unwrap_or(0));
    *n = n.saturating_add(1);
    *n <= limit
}

impl<T> meta::sm::Unread for Result<T, SealRefusal> {
    fn unread(why: String) -> Self {
        Err(SealRefusal::Failed(why))
    }
}

/// What `bucket` holds against its owner's quota: the owner's stored bytes, the parts of its
/// unfinished uploads, and what shares that are no longer live (revoked, left, unknown) store
/// there (S14: a revoked or left share's bytes stay in the owner's folder and are the owner's).
///
/// An error when meta.db does not read, never 0 (K5-1: a 0 signed a usage proof of 0 bytes and
/// let the drive move to a tier its data does not fit). Its callers answer 503.
pub fn held_in(
    db: &meta::db::MetaDb,
    snap: &azlin_proto::control::ControlSnapshot,
    bucket: &str,
) -> Result<u64, ReadFailed> {
    let own = db.held(bucket).required("the drive's stored bytes")?;
    Ok(own.saturating_add(orphaned_share_bytes_in(db, snap, bucket)?))
}

/// What shares that are no longer live (revoked, left, unknown) store in `bucket`.
pub fn orphaned_share_bytes_in(
    db: &meta::db::MetaDb,
    snap: &azlin_proto::control::ControlSnapshot,
    bucket: &str,
) -> Result<u64, ReadFailed> {
    Ok(db
        .shares_of(bucket)
        .required("the shares' stored bytes")?
        .iter()
        .filter(|(id, _)| !snap.share_grant(id).is_some_and(|g| g.live()))
        .map(|(_, bytes)| *bytes)
        .fold(0u64, u64::saturating_add))
}

/// What `bucket` retains past its quota (OD28): its deleted and overwritten versions count
/// toward the quota only beyond 1x of it.
pub fn retained_over_in(
    db: &meta::db::MetaDb,
    snap: &azlin_proto::control::ControlSnapshot,
    bucket: &str,
) -> Result<u64, ReadFailed> {
    let quota = snap.bucket(bucket).map_or(0, |b| b.quota_bytes.to_i64());
    let retained = db
        .retained(bucket)
        .required("the drive's retained versions")?;
    Ok(meta::db::retained_over(quota, retained))
}

/// What counts against the quota of `bucket` beside the bytes of its owner: what shares that are no
/// longer live left there, and what the bucket retains past its quota ([`retained_over_in`]).
pub fn beside_in(
    db: &meta::db::MetaDb,
    snap: &azlin_proto::control::ControlSnapshot,
    bucket: &str,
) -> Result<u64, ReadFailed> {
    let orphaned = orphaned_share_bytes_in(db, snap, bucket)?;
    Ok(orphaned.saturating_add(retained_over_in(db, snap, bucket)?))
}

/// What `bucket` holds against its quota, in the two parts: the bytes of its owner, and [`beside_in`].
pub fn used_in(
    db: &meta::db::MetaDb,
    snap: &azlin_proto::control::ControlSnapshot,
    bucket: &str,
) -> Result<native::room::Used, ReadFailed> {
    Ok(native::room::Used {
        own: db.held(bucket).required("the drive's stored bytes")?,
        beside: beside_in(db, snap, bucket)?,
    })
}

/// The leader's seal on an entry before its log (RF4), what `propose_local` runs over its own
/// state machine and control rows once the throttles, the receipts and the reports' own disks
/// are checked:
/// - an upload session uses at most one entry's chunk ids, under a nonce no other write holds
///   (K2-2);
/// - every time in it is the group's, with the word whether the servers agree on it
///   ([`raft::RaftNode::stamp`]);
/// - a share's write stays in its grant's bucket and prefix, a part by its upload's key, and
///   gets the grant's cap (K12-1);
/// - a write that adds bytes gets its bucket's quota; only the leader's own keeps an
///   exemption, and one of another server that has one is refused (K12-1);
/// - once every node reads protocol 6, it goes under its proposer's request id, scoped to that
///   proposer ([`azlin_proto::raft::scoped_request_id`]), with the proposer and the time.
pub fn seal_entry(
    v: &LeaderView<'_>,
    mut req: RaftRequest,
    from: u64,
    id: Option<[u8; 16]>,
) -> Result<RaftRequest, SealRefusal> {
    if matches!(req, RaftRequest::Proposed { .. }) {
        return Err(SealRefusal::Refused(
            "an entry proposed under a request id names it beside the entry".into(),
        ));
    }
    // a session's nonce names its chunk ids, and the GC drops what an ended session's nonce
    // names: a session under a nonce another write holds is refused (K2-2)
    if let RaftRequest::SessionOpen {
        session,
        nonce,
        chunk_limit,
        ..
    } = req.uncharged()
    {
        // no more chunk ids than one entry carries: the GC derives no more from its nonce
        if *chunk_limit as usize > raft::MAX_CHUNKS_PER_ENTRY {
            return Err(SealRefusal::Refused(format!(
                "an upload session of {chunk_limit} chunk ids, over {}",
                raft::MAX_CHUNKS_PER_ENTRY
            )));
        }
        let in_use =
            v.db.nonce_in_use(nonce, session)
                .map_err(|e| SealRefusal::Failed(e.to_string()))?;
        if in_use {
            return Err(SealRefusal::Refused(
                "an upload session under a nonce another write holds".into(),
            ));
        }
    }
    let at = v.now;
    req.stamp(at, v.sure);
    // a write through a share fits the cap its signed grant names; a share revoked or
    // read-only meanwhile writes nothing (S14)
    if let RaftRequest::Charged {
        share,
        cap_bytes,
        inner,
    } = &mut req
    {
        let Some(g) = v.snap.share_grant(share).filter(|g| g.writable()) else {
            return Err(SealRefusal::Refused(format!(
                "share {share}: revoked or read-only"
            )));
        };
        let upload_key =
            |bucket: &str, upload: &str| v.db.upload(bucket, upload).ok().flatten().map(|u| u.key);
        share_write_fits(g, inner, &upload_key).map_err(SealRefusal::Refused)?;
        *cap_bytes = g.cap_bytes.get();
    }
    // A write of a restore may bring back a deleted file, and goes past the quota. No other server can show that the operator ordered one.
    if from != v.me && matches!(req.quota_mut(), Some((_, QuotaCheck::Exempt(_)))) {
        return Err(SealRefusal::Refused(
            "only the leader itself writes the files of a restore back".into(),
        ));
    }
    match req
        .quota_mut()
        .map(|(bucket, _)| native::names::Bucket::parse(bucket))
    {
        Some(Some(bucket)) => stamp_account(v, &mut req, bucket.account())?,
        Some(None) => stamp_bucket(v, &mut req, from != v.me)?,
        None => {}
    }
    // RF4: under its request id, with its proposer and the leader's time, once every node
    // of the group reads protocol 6; as it is before that (the release before applies it so)
    Ok(match id {
        Some(id) if v.group_speaks_6 => RaftRequest::Proposed {
            id: azlin_proto::raft::scoped_request_id(id, from, &req),
            from,
            at,
            inner: Box::new(req),
        },
        _ => req,
    })
}

/// How much an account of azlin/1 may have after this write, by its row in the registry. Nobody writes a row for it into the
/// control database.
///
/// An exemption is one that the leader has given himself, because [`seal_entry`] takes none from another server. It stays: a restore
/// writes back what the account had.
fn stamp_account(
    v: &LeaderView<'_>,
    req: &mut RaftRequest,
    id: &azlin_regbase::AccountId,
) -> Result<(), SealRefusal> {
    if let Some((_, QuotaCheck::Exempt(_))) = req.quota_mut() {
        return Ok(());
    }
    let now = u64::try_from(v.now)
        .map_err(|_| SealRefusal::Failed("the group has a time before 1970".into()))?;
    let now = azlin_regbase::LeaderTime::from_secs(now);
    let account = meta::registry::account::in_the_state(v.db, id, now)
        .map_err(|why| SealRefusal::Failed(why.to_string()))?
        .ok_or_else(|| SealRefusal::Refused(format!("the group has no account {id}")))?;
    let line = native::room::of_entry(req, &account)
        .map_err(|why| SealRefusal::Refused(format!("account {id} does not take it: {why:?}")))?;
    if let Some((_, quota)) = req.quota_mut() {
        *quota = QuotaCheck::Enforce(line);
    }
    Ok(())
}

/// The line of a write into a bucket of the old door, by the leader's control rows.
fn stamp_bucket(
    v: &LeaderView<'_>,
    req: &mut RaftRequest,
    from_peer: bool,
) -> Result<(), SealRefusal> {
    // the state machine leaves every share's bytes out of the owner's; those of a share that
    // is no longer live are the owner's again, so they come off the owner's quota here, and
    // so does what the bucket retains past its quota (trash and versions, OD28); unread
    // (K5-1), the stamp would count 0 where the drive holds bytes, so the entry is not logged
    let orphaned = match req.quota_mut() {
        Some((bucket, _)) => {
            beside_in(v.db, v.snap, bucket).map_err(|e| SealRefusal::Failed(e.to_string()))?
        }
        None => 0,
    };
    // an owner's index commit on a read-only drive stops at the drive's line here too (K1-6)
    let frozen_at = req.quota_mut().and_then(|(bucket, _)| {
        s3::auth::index_frozen_at(v.snap, v.frozen_bytes.get(bucket).copied(), bucket)
    });
    stamp_quota(req, v.snap, orphaned, from_peer).map_err(SealRefusal::UnknownBucket)?;
    if let (Some(frozen_at), Some((_, quota))) = (frozen_at, req.quota_mut()) {
        *quota = s3::auth::index_quota(*quota, frozen_at);
    }
    Ok(())
}

/// Attempts of a request at the leader (a forward, or a read-index check): one more after an
/// election or a refused forward.
const PROPOSE_ATTEMPTS: u32 = 4;

/// How long one request waits for a leader, all its attempts together: an election's time. A
/// node that found no leader in that time has no majority to elect one, and answers 503 then
/// instead of waiting again on every retry.
const LEADER_WAIT: Duration = Duration::from_secs(3);

impl propose::Group for Node {
    fn me(&self) -> u64 {
        self.node_id
    }

    async fn leader(&self, wait: &mut Duration) -> Option<u64> {
        self.leader_or_wait(wait).await
    }

    async fn here(&self, entry: &RaftRequest, id: [u8; 16]) -> Result<RaftResponse, ProposeError> {
        self.propose_local(entry.clone(), self.node_id, Some(id))
            .await
    }

    async fn there(
        &self,
        leader: u64,
        entry: &RaftRequest,
        id: [u8; 16],
    ) -> Result<ProposeReply, cluster::ClusterError> {
        // the request, then its id (rpc::Propose::encode_with_id): a leader of the release before reads the
        // request alone
        let body = (entry, id);
        let limit = Duration::from_secs(30);
        self.cluster
            .post::<_, ProposeReply>(leader, "/rpc/propose", &body, limit)
            .await
    }
}

/// `leader()` once one is known, waiting for it out of `budget` and taking the time waited off it.
async fn wait_for_leader<F, Fut>(mut leader: F, budget: &mut Duration) -> Option<u64>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Option<u64>>,
{
    let start = tokio::time::Instant::now();
    let found = loop {
        if let Some(l) = leader().await {
            break Some(l);
        }
        if start.elapsed() >= *budget {
            break None;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    *budget = budget.saturating_sub(start.elapsed());
    found
}

#[cfg(test)]
mod quota_tests;

#[cfg(test)]
#[path = "review27/node.rs"]
mod review27;

#[cfg(test)]
#[path = "seal_tests.rs"]
mod seal_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// RED when the leader puts a server into the voters, or takes one out, by one of two maps that are in dispute.
    #[test]
    fn no_voter_changes_during_a_dispute() {
        let dispute = store::shard::a_dispute();
        let why = voters_may_change(Some(&dispute)).unwrap_err();
        assert!(why.contains("the number 2"), "{why}");
        assert_eq!(voters_may_change(None), Ok(()));
    }

    /// A leader whose rows name server 3, which does not vote yet.
    struct LeaderOfTwo {
        turns: turns_test::Turns,
        dispute: std::sync::Mutex<Option<azlin_proto::placement::sign::Dispute>>,
        /// The voters after each change.
        changes: std::sync::Mutex<Vec<Vec<u64>>>,
    }

    impl DestroyInput for LeaderOfTwo {
        type State = ();

        async fn refresh(&self) {}

        fn age(&self) -> azlin_proto::units::Secs {
            azlin_proto::units::Secs::ZERO
        }

        fn state(&self) {}
    }

    impl VoterHost for LeaderOfTwo {
        async fn wait(&self) {
            self.turns.wait().await;
        }

        async fn is_leader(&self) -> bool {
            true
        }

        fn dispute(&self) -> Option<azlin_proto::placement::sign::Dispute> {
            self.dispute.lock().unwrap().clone()
        }

        fn wanted(&self) -> Option<raft::Group> {
            raft::Group::all_vote((1..=3).map(|id| (id, BasicNode::default())).collect())
        }

        fn not_full(&self) -> String {
            unreachable!("the rows are full")
        }

        fn is_made_of(&self, want: &raft::Group) -> bool {
            let ids: Vec<u64> = want.voters().iter().copied().collect();
            self.changes.lock().unwrap().last() == Some(&ids)
        }

        async fn change(&self, want: &raft::Group) -> Result<(), String> {
            let ids = want.voters().iter().copied().collect();
            self.changes.lock().unwrap().push(ids);
            Ok(())
        }
    }

    /// The loop itself: server 3 becomes a voter after the dispute and not during it. RED when the loop does not ask;
    /// iso/mutants/S1112-voter-loop.patch takes the question out.
    #[tokio::test]
    async fn the_loop_changes_no_voter_during_a_dispute() {
        let leader = Arc::new(LeaderOfTwo {
            turns: Default::default(),
            dispute: std::sync::Mutex::new(Some(store::shard::a_dispute())),
            changes: Default::default(),
        });
        let running = tokio::spawn(membership_loop(leader.clone()));
        for _ in 0..2 {
            leader.turns.one().await;
            assert!(leader.changes.lock().unwrap().is_empty());
        }
        *leader.dispute.lock().unwrap() = None;
        for _ in 0..2 {
            leader.turns.one().await;
            assert_eq!(*leader.changes.lock().unwrap(), [vec![1, 2, 3]]);
        }
        running.abort();
    }

    /// ARCH27 RF7 (BuildKind): the node is a dev build exactly when it has the `dev` feature,
    /// whatever its control URL: an image built without one is no longer a dev build by default
    /// (a run of these tests without `dev` and without AZLIN_CONTROL_URL failed before).
    #[test]
    fn k10_the_build_kind_is_the_dev_feature_alone() {
        assert_eq!(BUILD == BuildKind::Dev, cfg!(feature = "dev"));
        assert_eq!(BUILD.is_dev(), cfg!(feature = "dev"));
        let theirs = Some("https://node.toml.test");
        assert_eq!(
            control_url(BuildKind::Release, theirs),
            CONTROL_URL.map(String::from)
        );
        assert_eq!(
            control_url(BuildKind::Dev, theirs).as_deref(),
            theirs,
            "only a dev node takes the address in node.toml"
        );
    }

    /// A control state that records what is asked of it and answers at a given age.
    struct FakeInput {
        age: azlin_proto::units::Secs,
        log: std::sync::Mutex<Vec<&'static str>>,
    }

    impl DestroyInput for FakeInput {
        type State = &'static str;

        async fn refresh(&self) {
            self.log.lock().unwrap().push("refresh");
        }

        fn age(&self) -> azlin_proto::units::Secs {
            self.log.lock().unwrap().push("age");
            self.age
        }

        fn state(&self) -> &'static str {
            self.log.lock().unwrap().push("state");
            "rows"
        }
    }

    /// REVIEW28 LANE-N1-1 and X-AR1-2: the two purge handlers read the control state (the bucket's
    /// move, its archive knob) before `purge_bucket` refreshed it, and the membership loop changed the
    /// Raft voters from the state of whatever age the last poll left: a leader that Turso did not
    /// answer for days acted on rows from before (a stale leader reverted a `node replace`). The step
    /// they take first, `destroy_input`, refreshes, judges the age of what it holds after that, and
    /// reads the state only when it is fresh.
    #[tokio::test]
    async fn lane_n1_1_a_step_that_cannot_be_taken_back_reads_the_state_after_refreshing_it() {
        use azlin_proto::units::Secs;
        let input = |age: Secs| FakeInput {
            age,
            log: std::sync::Mutex::new(Vec::new()),
        };
        let fresh = input(Secs::new(3));
        assert_eq!(destroy_input(&fresh).await, Ok("rows"));
        assert_eq!(*fresh.log.lock().unwrap(), ["refresh", "age", "state"]);
        // at the bound it still acts; past it, it waits and never reads the rows
        let at_bound = input(repair::PURGE_CONTROL_MAX_AGE);
        assert_eq!(destroy_input(&at_bound).await, Ok("rows"));
        let stale = input(repair::PURGE_CONTROL_MAX_AGE.saturating_add(Secs::new(1)));
        let why = destroy_input(&stale).await.unwrap_err();
        assert!(
            why.contains("old") && why.contains("acts on what it says"),
            "{why}"
        );
        assert_eq!(
            *stale.log.lock().unwrap(),
            ["refresh", "age"],
            "the stale state was never read"
        );
        let never = input(Secs::new(u64::MAX));
        assert!(destroy_input(&never)
            .await
            .unwrap_err()
            .contains("never read"));
        assert_eq!(*never.log.lock().unwrap(), ["refresh", "age"]);
    }

    /// REVIEW28 X-AR4-11: a release binary parsed `--fast-raft` and `--max-volume-bytes` as well, so a
    /// node of production could be started with the tests' Raft timing or tiny volumes. Both halves
    /// of the build, in one run: a release refuses them by name and keeps the flags it needs; a dev
    /// build takes them.
    #[test]
    fn x_ar4_11_a_release_binary_takes_no_test_flag() {
        let words = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for flags in [
            vec!["--fast-raft"],
            vec!["--max-volume-bytes", "4096"],
            vec!["--release", "9.9"],
        ] {
            let refused = parse_args_for(&words(&flags), BuildKind::Release)
                .err()
                .map(|e| e.to_string())
                .unwrap_or_default();
            assert!(
                refused.contains("test flag") && refused.contains(flags[0]),
                "{flags:?}: {refused:?}"
            );
        }
        let release = parse_args_for(
            &words(&["--node-toml", "/boot/azlin/node.toml", "--data-dir", "/d1"]),
            BuildKind::Release,
        )
        .unwrap();
        assert_eq!(release.data_dirs, [PathBuf::from("/d1")]);
        assert!(!release.fast_raft && release.max_volume_bytes == store::DEFAULT_MAX_VOLUME);
        assert!(release.shape_flags().is_empty(), "production has none");
        assert_eq!(release.kind, BuildKind::Release);
        let dev = parse_args_for(
            &words(&["--fast-raft", "--max-volume-bytes", "4096"]),
            BuildKind::Dev,
        )
        .unwrap();
        assert_eq!(
            dev.kind,
            BuildKind::Dev,
            "the node runs as what it was started as"
        );
        assert!(dev.fast_raft && dev.max_volume_bytes == 4096);
        assert_eq!(dev.shape_flags(), ["--fast-raft", "--max-volume-bytes"]);
        let keeper = parse_args_for(&words(&["--release", "v-chaos-7"]), BuildKind::Dev).unwrap();
        assert_eq!(keeper.release.as_deref(), Some("v-chaos-7"));
        assert_eq!(keeper.shape_flags(), ["--release"]);
        for wrong in ["", "two words", "../9"] {
            let args = words(&["--release", wrong]);
            assert!(parse_args_for(&args, BuildKind::Dev).is_err(), "{wrong:?}");
        }
        // a flag nobody knows is refused in both
        for kind in [BuildKind::Release, BuildKind::Dev] {
            assert!(parse_args_for(&words(&["--turbo"]), kind).is_err());
        }
    }

    /// REVIEW28 X-AR4-10 (ARCH28 RF29): the node says which overrides of production it runs with.
    /// A node as production has it reports none (and `intervals-dev` only in a dev build, whose loop
    /// intervals are the dev numbers); a flag it was started with, a dev knob in
    /// node.toml, is named by its row.
    #[test]
    fn x_ar4_10_the_node_reports_the_overrides_it_runs_with() {
        const SEED: &str = "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
        let node = |extra: &str| {
            NodeToml::parse(&format!(
                "node_id = 1\nseed = \"{SEED}\"\ncontrol_token = \"t\"\n{extra}"
            ))
            .unwrap()
        };
        let production = node("[tls]\nenabled = true\n");
        assert!(
            node_shape(BuildKind::Release, &production, &[]).is_empty(),
            "a node as production has it"
        );
        assert_eq!(
            node_shape(BuildKind::Dev, &production, &[]),
            ["intervals-dev"]
        );
        // flags and dev knobs: each named by its row, the table's order kept
        let flags = ["--fast-raft", "--max-volume-bytes", "--release"].map(String::from);
        let flagged = node_shape(
            BuildKind::Release,
            &node("[dev]\npoll_interval_secs = 2\ndisk_total_bytes = 1\n[tls]\nenabled = true\n"),
            &flags,
        );
        let want = [
            "dev-poll-interval",
            "dev-disk-total",
            "arg-fast-raft",
            "arg-max-volume-bytes",
            "arg-release",
        ];
        assert_eq!(flagged, want);
    }

    /// REVIEW28 B5-9: the `k` stamped into a `PieceMissing` (and checked by `guard_mark`) came from
    /// `layout()`, which answers (2, 1) when the node holds no verified block row: a replayed row or a
    /// rekey in the wrong order drops the row from the snapshot, and a mark that left two of six
    /// locators of a 4+2 chunk passed with k = 2 and made the chunk unrecoverable. The mark takes the
    /// verified layout or waits.
    #[test]
    fn b5_9_a_mark_takes_the_verified_layout_or_waits() {
        match mark_layout(None) {
            Err(ProposeError::NotProposed(why)) => {
                assert!(why.contains("no verified block row"), "{why}")
            }
            other => panic!("a mark without a verified layout was taken: {other:?}"),
        }
        let l = mark_layout(Some(Layout::new(4, 2))).expect("a verified layout");
        assert_eq!((l.k, l.m), (4, 2));
    }

    /// K6 (K2-3): a proposal forwarded to the leader that got no answer (a timeout, a connection
    /// that broke off, an answer that does not decode, a 5xx) may have been logged: it is answered
    /// "may still apply" and never proposed again, where it could apply twice. Only an answer that
    /// says nothing was logged (not sent, not the leader) is tried again.
    #[test]
    fn k6_a_forwarded_proposal_without_an_answer_is_never_proposed_again() {
        use cluster::ClusterError;
        for lost in [
            ClusterError::Timeout("rpc".into()),
            ClusterError::Unreachable("connection reset by peer".into()),
            ClusterError::Decode("unexpected end of input".into()),
            ClusterError::Remote(502, "bad gateway".into()),
        ] {
            let f = forwarded(Err(lost));
            assert!(
                matches!(f, Forwarded::Done(Err(NodeError::MaybeApplied(_)))),
                "K6: proposed again after {f:?}"
            );
        }
        for unsent in [
            ClusterError::Unsent("connection refused".into()),
            ClusterError::UnknownNode(3),
        ] {
            let f = forwarded(Err(unsent));
            assert!(matches!(f, Forwarded::Again(Some(_))), "{f:?}");
        }
        assert!(matches!(
            forwarded(Ok(ProposeReply::NotLeader { leader: None })),
            Forwarded::Again(None)
        ));
        assert!(matches!(
            forwarded(Ok(ProposeReply::MaybeApplied("no answer".into()))),
            Forwarded::Done(Err(NodeError::MaybeApplied(_)))
        ));
        assert!(matches!(
            forwarded(Ok(ProposeReply::Unavailable("throttled".into()))),
            Forwarded::Done(Err(NodeError::Unavailable(_)))
        ));
        assert!(matches!(
            forwarded(Err(ClusterError::Remote(403, "not yours".into()))),
            Forwarded::Done(Err(NodeError::Internal(_)))
        ));
    }

    /// K6: the new answer comes last on the wire, so a node from before decodes every answer it
    /// knew with the same index (postcard numbers the variants in order).
    #[test]
    fn k6_maybe_applied_is_the_last_propose_answer_on_the_wire() {
        let index = |r: &ProposeReply| rpc::encode(r).first().copied();
        assert_eq!(index(&ProposeReply::Applied(RaftResponse::Ok)), Some(0));
        assert_eq!(index(&ProposeReply::NotLeader { leader: None }), Some(1));
        assert_eq!(index(&ProposeReply::Unavailable(String::new())), Some(2));
        assert_eq!(index(&ProposeReply::Error(String::new())), Some(3));
        assert_eq!(index(&ProposeReply::MaybeApplied(String::new())), Some(4));
    }

    /// A node that lost its majority answers 503 within one election's wait, not after waiting
    /// for a leader on every retry. Chaos two-down (2+1, two nodes killed): the third node knew
    /// no leader and waited 3 s for one on each of its four attempts, so every request took 13 s
    /// to fail; the load's retries then rode that for the whole outage and one operation counted
    /// as hung (60.4 s; I6).
    #[tokio::test(start_paused = true)]
    async fn a_request_waits_for_a_leader_once_not_on_every_attempt() {
        // no majority: no leader ever; the four attempts wait 3 s together, not 3 s each
        let start = tokio::time::Instant::now();
        let mut budget = LEADER_WAIT;
        for _ in 0..PROPOSE_ATTEMPTS {
            assert_eq!(wait_for_leader(|| async { None }, &mut budget).await, None);
        }
        let waited = start.elapsed();
        assert!(waited <= Duration::from_millis(3100), "{waited:?}");
        // an election after the first attempt met a dead leader: the next attempt waits for it
        let mut budget = LEADER_WAIT;
        let elected = start + waited + Duration::from_millis(1500);
        let leader = || async move { (tokio::time::Instant::now() >= elected).then_some(2) };
        assert_eq!(wait_for_leader(leader, &mut budget).await, Some(2));
        assert!(budget >= Duration::from_millis(1400), "{budget:?} left");
    }

    /// CHAOSSTORE28 upgrade-during-backfill: a disk `disk rescan` took in at runtime
    /// (azlin-data2 next to node.toml's two) is a disk of the next start in process mode, so an
    /// upgrade does not leave it behind; a directory a disk was moved aside to is not
    /// one, and the image's list stays init's.
    #[test]
    fn chaosstore28_a_start_keeps_the_disk_added_at_runtime() {
        let root = tempfile::tempdir().unwrap();
        let at = |l: &str| root.path().join(l);
        for l in [
            "azlin-data0",
            "azlin-data1",
            "azlin-data2",
            "azlin-data3.unmounted",
        ] {
            std::fs::create_dir_all(at(l)).unwrap();
        }
        let mut cfg = start_cfg();
        cfg.data_dirs = vec![
            at("azlin-data0").display().to_string(),
            at("azlin-data1").display().to_string(),
        ];
        let a = parse_args(&[]).unwrap();
        assert_eq!(
            data_dirs_at_start(&cfg, &a, true),
            vec![at("azlin-data0"), at("azlin-data1"), at("azlin-data2")]
        );
        assert_eq!(
            data_dirs_at_start(&cfg, &a, false),
            vec![at("azlin-data0"), at("azlin-data1")]
        );
        let a =
            parse_args(&["--data-dir".into(), at("azlin-data1").display().to_string()]).unwrap();
        assert_eq!(
            data_dirs_at_start(&cfg, &a, true),
            vec![at("azlin-data1"), at("azlin-data0"), at("azlin-data2")]
        );
    }

    /// A node.toml for a start in a test: no control plane, no metadata SSD.
    fn start_cfg() -> NodeToml {
        NodeToml {
            node_id: 3,
            seed: azlin_proto::keys::Seed::generate(),
            control_token: "eyJ".into(),
            control_url: None,
            admin_token_sha256: None,
            admin_token_set_at: None,
            master_keys: vec![],
            net: vec![],
            dns: vec![],
            dns_fallback: vec![],
            ntp: vec![],
            ports: Default::default(),
            data_dirs: vec![],
            bind: Some("127.0.0.1".into()),
            dev: Default::default(),
            iroh: Default::default(),
            tls: Default::default(),
            firewall: Default::default(),
            vswitch: None,
            map: Default::default(),
            meta: Default::default(),
            offsite: Default::default(),
            memory: Default::default(),
            log_level: Default::default(),
            native: None,
            logs: None,
        }
    }

    /// DURABLE27 round 2 (test review: the start's refusals were tested through `settle` and
    /// `newcomer_at_start` alone, never through the start): a start on a state-home marker that
    /// does not read, or on a newcomer's audit mark that does not read, stops before the control
    /// plane, the listeners and the log, and says why as a `meta_corrupt` event.
    #[tokio::test]
    async fn round2_a_start_on_a_damaged_marker_or_audit_mark_refuses_with_an_event() {
        let dir = tempfile::tempdir().unwrap();
        let args = |d: &PathBuf| Args {
            node_toml: PathBuf::new(),
            data_dirs: vec![d.clone()],
            fast_raft: true,
            max_volume_bytes: 1 << 20,
            release: None,
            kind: BUILD,
        };
        let refused = |r: anyhow::Result<Arc<Node>>| match r {
            Ok(_) => panic!("the start went on"),
            Err(e) => e.to_string(),
        };
        // the state home's marker torn
        let d1 = dir.path().join("azlin-data0");
        std::fs::create_dir_all(&d1).unwrap();
        std::fs::write(d1.join(state::MARKER), b"{torn").unwrap();
        crate::util::logging::tap();
        let e = refused(start(start_cfg(), args(&d1)).await);
        let ev = crate::util::logging::tapped();
        assert!(e.contains("a state-home marker does not read"), "{e}");
        assert!(
            ev.iter().any(|x| x.kind == "meta_corrupt"
                && x.message.contains("does not start")
                && x.message.contains(state::MARKER)),
            "{ev:?}"
        );
        // a node with a Raft log whose newcomer mark is torn, in a folder of its own: a process-mode
        // start takes the azlin-data<N> beside its data dirs too (CHAOSSTORE28), so the first
        // case's torn marker next to it would refuse the start first
        let dir2 = tempfile::tempdir().unwrap();
        let d2 = dir2.path().join("azlin-data1");
        std::fs::create_dir_all(d2.join("meta")).unwrap();
        std::fs::write(d2.join("meta").join("raft.db"), b"a log").unwrap();
        let audit = state::StateHome::at(&d2).file(state::StateFile::Audit);
        std::fs::write(&audit, b"{torn").unwrap();
        crate::util::logging::tap();
        let e = refused(start(start_cfg(), args(&d2)).await);
        let ev = crate::util::logging::tapped();
        assert!(e.contains("the newcomer's audit mark"), "{e}");
        assert!(
            ev.iter().any(|x| x.kind == "meta_corrupt"
                && x.message.contains("its slot audit's mark does not read")),
            "{ev:?}"
        );
        assert_eq!(
            std::fs::read(&audit).unwrap(),
            b"{torn",
            "the mark was rewritten"
        );
    }

    /// X-DELTA-INTEGRITY3-13 (the start's half): a start on data directories that are all marked for another
    /// node opens nothing - the owner check is the first thing the start does with its disks and the
    /// store is made after it, with the admission every directory that appears later is judged by
    /// (`Store::open` takes it: the call cannot be left out). The directory keeps its mark and holds
    /// nothing else; the refusal is the environment's (init asks again), naming whose disk it is.
    #[tokio::test]
    async fn x_delta_integrity3_13_a_start_on_a_disk_marked_for_another_node_opens_nothing() {
        use crate::contract::exit::{code_of, EX_TEMPFAIL};
        let dir = tempfile::tempdir().unwrap();
        let foreign = dir.path().join("azlin-data0");
        std::fs::create_dir_all(&foreign).unwrap();
        owner::mark(&foreign, 9).unwrap();
        let args = Args {
            node_toml: PathBuf::new(),
            data_dirs: vec![foreign.clone()],
            fast_raft: true,
            max_volume_bytes: 1 << 20,
            release: None,
            kind: BUILD,
        };
        // start_cfg is node 3's
        let err = match start(start_cfg(), args).await {
            Ok(_) => panic!("a node started on another node's disk"),
            Err(e) => e,
        };
        assert_eq!(code_of(&err), EX_TEMPFAIL, "{err:#}");
        assert!(format!("{err:#}").contains("belongs to node 9"), "{err:#}");
        assert_eq!(
            std::fs::read_dir(&foreign).unwrap().count(),
            1,
            "another node's disk was opened: it holds more than its mark"
        );
    }

    /// DURABLE27 round 2: a crash between a staging file's write and its rename leaves it for good
    /// (a name of its own per replace), beside the metadata, its snapshots and mirror, on the data
    /// disks and in their burn-in runs. What the start does with the disks removes each, and
    /// nothing that is no staging file.
    #[test]
    fn round2_the_start_removes_the_staging_files_a_crash_left_beside_the_state_home() {
        let dir = tempfile::tempdir().unwrap();
        let (d1, d2, ssd) = (
            dir.path().join("d1"),
            dir.path().join("d2"),
            dir.path().join("ssd"),
        );
        let meta = placed::MetaPaths {
            dir: ssd.join("meta"),
            mirror: Some(d1.join("meta-mirror")),
            indexes: None,
        };
        let homes = [
            meta.dir.clone(),
            meta.dir.join("snapshots"),
            d1.join("meta-mirror").join("snapshots"),
            d1.clone(),
            d2.join(burnin::BURNIN_DIR),
        ];
        let mut left = Vec::new();
        for (i, d) in homes.iter().enumerate() {
            std::fs::create_dir_all(d).unwrap();
            let p = d.join(format!("file-{i}.json.0123456789abcdef.{i}.new"));
            std::fs::write(&p, b"half").unwrap();
            left.push(p);
        }
        let kept = d2.join(burnin::BURNIN_DIR).join("state.json");
        std::fs::write(&kept, b"{}").unwrap();
        settle_disks(
            &state::StateHome::at(&ssd),
            &meta,
            &[d1.clone(), d2.clone()],
        )
        .unwrap();
        for p in &left {
            assert!(!p.exists(), "{} stayed", p.display());
        }
        assert!(kept.exists(), "a file that is no staging file went");
    }

    /// K1-2: a node's new state home (R01's metadata SSD, `node replace --meta-disk`) gets every
    /// file it kept beside its control cache on a data disk. The sticky file of signed
    /// revocations and newest row versions was left behind: it started empty there, and the
    /// node took replays of older rows and undone revocations.
    #[test]
    fn k1_2_the_state_home_takes_every_file_kept_beside_the_control_cache() {
        let dir = tempfile::tempdir().unwrap();
        let (d1, d2, ssd) = (
            dir.path().join("d1"),
            dir.path().join("d2"),
            dir.path().join("ssd"),
        );
        for d in [&d1, &d2, &ssd] {
            std::fs::create_dir_all(d).unwrap();
        }
        // every file of the registry, which the start carries (TESTREVIEW27 mod.rs:3384: only
        // control.rs's `pub const .._FILE` lines were read, so a file declared elsewhere was
        // never asked for; state_tests' k1_2_every_state_file_name_is_in_the_registry_or_lives_
        // elsewhere holds every file name s3d declares to the registry)
        let beside: Vec<&str> = state::StateFile::ALL.iter().map(|f| f.name()).collect();
        for must in [
            CONTROL_CACHE_FILE,
            control::STICKY_FILE,
            status::UNSENT_FILE,
        ] {
            assert!(beside.contains(&must), "{must}: {beside:?}");
        }
        // the sticky file is decoded and merged at start (4a39174f): a real one, empty
        let content = |name: &str| {
            if name == control::STICKY_FILE {
                serde_json::to_string(&azlin_proto::rowsig::Sticky::default()).unwrap()
            } else {
                format!("{name} of d1")
            }
        };
        for name in &beside {
            // a registry file may live in a folder of the home (the TLS key is `tls/node-key.pem`)
            let path = d1.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content(name)).unwrap();
        }
        settle_state_home(&state::StateHome::at(&ssd), &[d1.clone(), d2.clone()]).unwrap();
        for name in &beside {
            assert_eq!(
                std::fs::read_to_string(ssd.join(name)).ok(),
                Some(content(name)),
                "{name} is not carried to the state home (the state::StateFile registry)"
            );
        }
    }

    /// R01's last guard: under init an SSD that did not mount leaves an empty directory on the RAM
    /// root (mount_meta makes it before the mount). meta.db and the Raft log must not go there:
    /// `[meta] dir` is dropped (the mirror on the data disks goes on) and the start says so. Out of
    /// init (process mode) the directory is taken as it is. No test covered the fallback.
    #[test]
    fn an_unmounted_meta_dir_under_init_falls_back_to_the_mirror() {
        let meta = azlin_proto::node_toml::MetaToml {
            dir: Some("/meta".into()),
            mirror: Some("/data/azlin-data1".into()),
        };
        let (usable, unmounted) = meta_as_mounted(&meta, true, |_| false);
        assert_eq!(usable.dir, None, "the metadata on the RAM root");
        assert_eq!(usable.mirror, meta.mirror);
        assert_eq!(
            unmounted.as_deref(),
            Some("/meta"),
            "said: the start's event"
        );
        let seen = std::cell::RefCell::new(Vec::new());
        let (usable, unmounted) = meta_as_mounted(&meta, true, |p| {
            seen.borrow_mut().push(p.to_path_buf());
            true
        });
        assert_eq!(usable, meta, "a mounted SSD is used");
        assert_eq!(unmounted, None);
        assert_eq!(
            seen.into_inner(),
            vec![std::path::PathBuf::from("/meta")],
            "the SSD's own directory is probed"
        );
        // process mode: no probe, the directory as it is
        let (usable, unmounted) = meta_as_mounted(&meta, false, |_| panic!("probed"));
        assert_eq!((usable, unmounted), (meta.clone(), None));
        // no SSD named: nothing to fall back from
        let none = azlin_proto::node_toml::MetaToml::default();
        assert_eq!(
            meta_as_mounted(&none, true, |_| false),
            (none.clone(), None)
        );
        // the probe itself: a plain directory is on its parent's device
        let d = tempfile::tempdir().unwrap();
        let plain = d.path().join("meta");
        std::fs::create_dir(&plain).unwrap();
        assert!(!is_mount_point(&plain));
    }

    /// Test review 4: `/health` is driven through the readiness the node builds (readiness_of, what
    /// Node::readiness returns): with everything else up, a start before its stage does not serve,
    /// with the stage's reason, and its background work goes on; once observed it serves.
    #[test]
    fn a_node_before_its_start_stage_is_not_ready() {
        let mut m = raft::Metrics::new_initial(1);
        m.current_leader = Some(1);
        let control = ControlState {
            removed: false,
            loaded: true,
            fresh: true,
        };
        let audit = repair::AuditState::default();
        let start = startup::Startup::default();
        let at_loaded = readiness_of(&m, raft::OwnCopy::UpToDate, control, false, &audit, &start);
        assert_eq!(
            at_loaded.serves(),
            (
                false,
                "starting: the shard disks are not open yet".to_string()
            )
        );
        assert!(
            at_loaded.works().0,
            "the background work waits for nothing of the start"
        );
        start.placed_decided();
        let placed = readiness_of(&m, raft::OwnCopy::UpToDate, control, false, &audit, &start);
        assert_eq!(
            placed.serves(),
            (
                false,
                "starting: the cluster's liveness is not in yet".to_string()
            )
        );
        start.overlay_seen();
        assert!(
            readiness_of(&m, raft::OwnCopy::UpToDate, control, false, &audit, &start)
                .serves()
                .0
        );
    }

    /// R04: a core a storage failure stopped keeps its last leader in the metrics; `/health`
    /// counts no leader until the core runs again.
    #[test]
    fn a_stopped_raft_core_with_a_stale_leader_is_not_ready() {
        let mut m = raft::Metrics::new_initial(1);
        m.current_leader = Some(1);
        assert!(raft_leader_ok(&m), "a running core with a leader");
        m.running_state = Err(openraft::error::Fatal::Panicked);
        assert!(!raft_leader_ok(&m), "the stopped core's leader is stale");
        let stopped = Readiness {
            loaded: true,
            leader: raft_leader_ok(&m),
            copy: raft::OwnCopy::UpToDate,
            fresh: true,
            ..Default::default()
        };
        assert_eq!(stopped.serves(), (false, "no raft leader".to_string()));
        m.running_state = Ok(());
        m.current_leader = None;
        assert!(!raft_leader_ok(&m), "no leader at all");
    }

    /// A node whose control cache went stale (Turso unreachable for a day) refuses writes, each
    /// with 503 `unavailable`, and goes on serving reads from the cache: it stays in the load
    /// balancer. With `/health` failing on it, the balancer dropped every node at once and the
    /// reads failed too, the whole service down for a write outage. Repair waits for a fresh
    /// cache as before, and a newcomer's first slot audit still keeps it out.
    #[test]
    fn a_stale_control_cache_keeps_the_node_serving_reads() {
        let up = Readiness {
            loaded: true,
            leader: true,
            copy: raft::OwnCopy::UpToDate,
            fresh: true,
            ..Default::default()
        };
        assert!(up.serves().0 && up.works().0);
        let stale = Readiness { fresh: false, ..up };
        assert!(stale.serves().0, "{:?}", stale.serves());
        assert_eq!(stale.works(), (false, "control cache stale".to_string()));
        let auditing = Readiness {
            auditing: true,
            ..up
        };
        assert!(!auditing.serves().0 && auditing.works().0);
        // K4-7: a node whose placed storage is not decided yet takes no clients; its background
        // work goes on
        let starting = Readiness {
            starting: Some("starting: the shard disks are not open yet"),
            ..up
        };
        assert_eq!(
            starting.serves(),
            (
                false,
                "starting: the shard disks are not open yet".to_string()
            )
        );
        assert!(starting.works().0);
        for down in [
            Readiness {
                draining: true,
                ..up
            },
            Readiness {
                leader: false,
                ..up
            },
            Readiness {
                copy: raft::OwnCopy::Behind,
                ..up
            },
            Readiness {
                copy: raft::OwnCopy::NotKnown,
                ..up
            },
            Readiness {
                loaded: false,
                ..up
            },
            Readiness {
                removed: true,
                ..up
            },
        ] {
            assert!(!down.serves().0 && !down.works().0, "{down:?}");
        }
    }

    fn row(id: i64, slot: u32) -> azlin_proto::control::Node {
        azlin_proto::control::Node {
            id,
            block_id: 1,
            slot,
            name: format!("n{id}"),
            sign_pubkey: String::new(),
            mesh_id: String::new(),
            box_pubkey: String::new(),
            cluster_addr: format!("10.0.0.{id}:7000"),
            public_url: String::new(),
            desired_release: None,
            created_at: 0,
            ipv4: None,
            ipv6: None,
            site: None,
            profile: None,
            datacenter: None,
        }
    }

    /// A data disk whose file system is gone (pulled, shut down after an I/O error) cannot even
    /// be looked at; init still lists its mount point. The node starts on the others, as the
    /// shard store leaves a disk out that does not open, rather than fail to start at all and be
    /// restarted by init forever.
    #[test]
    fn a_data_dir_that_cannot_be_used_is_left_out_at_start() {
        let root = tempfile::tempdir().unwrap();
        let good = root.path().join("azlin-data0");
        // a mount point under which nothing can be made: a file where its directory should be
        std::fs::write(root.path().join("gone"), b"").unwrap();
        let broken = root.path().join("gone").join("azlin-data1");
        let later = root.path().join("azlin-data2");
        let dirs = usable_data_dirs(vec![good.clone(), broken, later.clone()]).unwrap();
        assert_eq!(dirs, vec![good, later]);
        let none = usable_data_dirs(vec![root.path().join("gone").join("x")]);
        assert!(none.is_err(), "no usable data directory at all is an error");
    }

    #[test]
    fn the_raft_group_is_one_node_per_slot_of_the_layout_and_nothing_else() {
        let full = vec![row(1, 0), row(2, 1), row(3, 2)];
        let ids =
            |m: Option<BTreeMap<u64, BasicNode>>| m.map(|m| m.keys().copied().collect::<Vec<_>>());
        assert_eq!(ids(voters_of(&full, 3)), Some(vec![1, 2, 3]));
        // `node replace` deleted the old row and has not added the new one: the block keeps its
        // three voters instead of running on two
        assert_eq!(ids(voters_of(&full[..2], 3)), None);
        // a 4th row in a slot the layout does not have is no voter
        let four = vec![row(1, 0), row(2, 1), row(3, 2), row(4, 3)];
        assert_eq!(ids(voters_of(&four, 3)), Some(vec![1, 2, 3]));
        // the replacement in the old slot: a full layout again
        let replaced = vec![row(1, 0), row(2, 1), row(5, 2)];
        assert_eq!(ids(voters_of(&replaced, 3)), Some(vec![1, 2, 5]));
        assert_eq!(ids(voters_of(&[], 3)), None);
    }

    #[test]
    fn a_banned_drive_takes_no_write_and_no_presigned_link_at_once_and_reads_until_its_grace_ends()
    {
        let t = 1_791_255_600;
        let until = Some(t + 48 * 3600);
        let refused = |op: &str, presigned: bool, at: i64| {
            s3::auth::ban_refusal(until, op, presigned, false, at).is_some()
        };
        for op in [
            "PutObject",
            "DeleteObject",
            "CopyObject",
            "CompleteMultipartUpload",
        ] {
            assert!(refused(op, false, t), "{op}: writes stop at once");
        }
        assert!(
            refused("GetObject", true, t),
            "a presigned link stops at once"
        );
        assert!(
            !refused("GetObject", false, t),
            "a read with the credentials goes on"
        );
        assert!(!refused("ListObjectsV2", false, t + 47 * 3600));
        assert!(!refused("HeadBucket", false, t));
        assert!(
            refused("GetObject", false, t + 48 * 3600),
            "the grace is over: nothing"
        );
        assert!(refused("ListObjectsV2", false, t + 49 * 3600));
        // no ban: nothing changes
        assert!(s3::auth::ban_refusal(None, "PutObject", true, false, t).is_none());
    }

    #[test]
    fn the_operator_deletes_a_banned_drive_s_reported_objects() {
        let t = 1_791_255_600;
        let until = Some(t + 3600);
        let op = |name: &str, at: i64| s3::auth::ban_refusal(until, name, false, true, at);
        assert_eq!(op("DeleteObjects", t), None);
        assert_eq!(op("GetObject", t + 7200), None, "after the grace too");
        assert!(s3::auth::OPERATOR_PREFIX.starts_with("ctl"));
    }

    #[test]
    fn a_presigned_request_is_told_by_its_query() {
        let presigned = "X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=a&X-Amz-Signature=ab12";
        assert!(s3::auth::is_presigned(Some(presigned)));
        assert!(
            s3::auth::is_presigned(Some("x-amz-signature=ab")),
            "any case"
        );
        assert!(!s3::auth::is_presigned(Some("list-type=2&prefix=a")));
        assert!(!s3::auth::is_presigned(None));
    }

    /// RF4's needles: what reaches the Raft log, each with the lines it must find and the lines it
    /// must not (the shared gate of `azlin_proto::pins::gate`).
    fn rf4_needles() -> Vec<azlin_proto::pins::gate::Needle> {
        use azlin_proto::pins::gate::Needle;
        vec![
            // RaftNode's own method, named so no other is: a call through any receiver - a binding
            // (`let r = &node.raft; r.propose_to_log(..)`), a chain split over lines, a path call -
            // is found (TESTREVIEW27 mod.rs:3690: `raft.propose(` missed every one of them)
            Needle::text(
                "propose_to_log(",
                &[
                    "    node.raft.propose_to_log(req).await?;",
                    "    r.propose_to_log(req).await?;",
                    "        .propose_to_log(req)",
                    "    RaftNode::propose_to_log(&r, req).await?;",
                ],
                &[
                    "    node.propose(req).await?;",
                    "    r.propose(req).await?;",
                ],
            ),
            Needle::text(
                ".propose_local(",
                &["    node.propose_local(req, 1, None).await?;"],
                &["    node.propose(req).await?;"],
            ),
            Needle::text(
                "client_write(",
                &["    r.handle().client_write(e).await?;"],
                &["    r.handle().client_read().await?;"],
            ),
        ]
    }

    /// Where RF4's needles stand: the log only from propose_local (mod.rs) and RaftNode::propose
    /// (raft/mod.rs); propose_local only from propose and the /rpc/propose arm.
    const RF4_ALLOWS: &[azlin_proto::pins::gate::Allow] = &[
        azlin_proto::pins::gate::Allow::exactly(
            "iso/crates/azinit/src/s3d/mod.rs",
            "propose_to_log(",
            1,
            "propose_local, where the leader seals what it logs",
        ),
        azlin_proto::pins::gate::Allow::exactly(
            "iso/crates/azinit/src/s3d/raft/mod.rs",
            "propose_to_log(",
            1,
            "RaftNode::propose_to_log's own definition",
        ),
        azlin_proto::pins::gate::Allow::exactly(
            "iso/crates/azinit/src/s3d/mod.rs",
            ".propose_local(",
            2,
            "propose and the /rpc/propose arm (after the authority check)",
        ),
        azlin_proto::pins::gate::Allow::exactly(
            "iso/crates/azinit/src/s3d/raft/mod.rs",
            "client_write(",
            1,
            "RaftNode::propose",
        ),
    ];

    /// Whether mod.rs's code (`azlin_proto::pins::gate::code`) checks the authority table in the
    /// /rpc/propose arm before it calls propose_local.
    fn rf4_arm_checked(code: &str) -> bool {
        let arm = code
            .find("(\"POST\", \"/rpc/propose\")")
            .map(|at| &code[at..])
            .map(|a| &a[..a.find("(\"POST\", \"/rpc/meta/get\")").unwrap_or(a.len())]);
        arm.is_some_and(|a| {
            match (
                a.find("cluster::caller::authorize("),
                a.find(".propose_local("),
            ) {
                (Some(auth), Some(local)) => auth < local,
                _ => false,
            }
        })
    }

    /// RF4's gate (bypass count 0, TESTREVIEW27 report 2 P1): over every file azinit compiles
    /// (the shared gate: test items and comments left out by the lexer, every file read or the
    /// gate fails), a peer's proposal reaches the leader's log only through the /rpc/propose arm,
    /// which checks the authority table before propose_local; propose_local is called from that
    /// arm and from propose alone; the log (`propose_to_log(`, openraft's `client_write(`) only from
    /// propose_local and RaftNode::propose, where the leader seals what it logs.
    #[test]
    fn rf4_every_proposal_passes_the_authority_table_and_the_leader_s_checks() {
        use azlin_proto::pins::gate::{self, Gate, Root};
        const ROOTS: &[Root] = &[Root {
            dir: "iso/crates/azinit/src",
            min_files: 100,
        }];
        Gate {
            name: "RF4: entries reach the log past the leader's checks",
            roots: ROOTS,
            needles: rf4_needles(),
            allows: RF4_ALLOWS,
        }
        .run();
        let files = gate::files(ROOTS);
        let m = files
            .iter()
            .find(|f| f.rel == "iso/crates/azinit/src/s3d/mod.rs")
            .expect("the gate reads s3d/mod.rs");
        assert!(
            rf4_arm_checked(&m.text),
            "mod.rs: /rpc/propose proposes without the authority check first"
        );
    }

    /// TESTREVIEW27 mod.rs:3803 (the RPC refusal test called `authorize`, never the arm): the
    /// /rpc/propose arm itself, with the real authority table. A member's leader-only entry is
    /// refused with 403 and never reaches propose_local; a member's client write is proposed with
    /// its request id at the leader, and named to the leader elsewhere without being proposed.
    #[tokio::test]
    async fn rf4_the_propose_arm_refuses_before_it_proposes() {
        use std::cell::RefCell;
        let authorize = |req: &RaftRequest| {
            cluster::caller::authorize(
                &cluster::caller::Refusals::default(),
                Some(2),
                true,
                req,
                |n| (1..=3).contains(&n),
                |slot| Some(u64::from(slot) + 10),
            )
        };
        let proposed = RefCell::new(Vec::new());
        let arm = |req: RaftRequest, leader: Option<u64>| {
            let body = rpc::Propose::encode_with_id(&req, [9; 16]);
            let proposed = &proposed;
            async move {
                propose_arm(
                    &body,
                    None,
                    authorize,
                    || std::future::ready(leader),
                    1,
                    |r, id| {
                        proposed.borrow_mut().push((r.kind(), id));
                        std::future::ready(Ok(RaftResponse::Ok))
                    },
                )
                .await
            }
        };
        let leader_only = RaftRequest::GcDone { before: i64::MAX };
        let e = arm(leader_only, Some(1))
            .await
            .expect_err("a peer's GcDone");
        assert_eq!(e.0, StatusCode::FORBIDDEN, "{e:?}");
        assert!(proposed.borrow().is_empty(), "refused, yet proposed");
        // a client's write a member forwards
        let write = RaftRequest::Delete {
            bucket: "b".into(),
            key: "k".into(),
            at: 0,
            if_match: None,
        };
        let ok = arm(write.clone(), Some(1)).await.expect("proposed");
        let reply: ProposeReply = rpc::decode(&ok).unwrap();
        assert!(matches!(reply, ProposeReply::Applied(_)), "{reply:?}");
        assert_eq!(proposed.borrow().len(), 1);
        assert_eq!(proposed.borrow()[0].1, Some([9; 16]), "its request id");
        let elsewhere = arm(write, Some(3)).await.expect("named");
        let reply: ProposeReply = rpc::decode(&elsewhere).unwrap();
        assert!(
            matches!(reply, ProposeReply::NotLeader { leader: Some(3) }),
            "{reply:?}"
        );
        assert_eq!(proposed.borrow().len(), 1, "not proposed off the leader");
    }

    /// X-DELTA-NODE-INIT-27: `RaftNode::members()` was the third reader of "unread" and returned an
    /// empty set for a node with no core (or a core that has not reported yet), so `authorize`
    /// refused a member's forwarded proposal as a stranger's - 403 and an Error-level
    /// `cluster_identity` event ("compromised?") - and the forwarder took the 403 for an internal
    /// error. A node that holds no membership answers NotLeader (the leader it knows, none) before the
    /// authority table is asked, and proposes nothing; with a membership read, the table speaks as
    /// before. RED by reasoning: `propose_arm` takes no `unread` on the old code, which asked
    /// `authorize` first (the second half of this test, with `None`, is that behaviour).
    #[tokio::test]
    async fn x_delta_node_init_27_a_node_that_holds_no_membership_is_not_the_leader_not_a_refuser()
    {
        use std::cell::{Cell, RefCell};
        let asked = Cell::new(0);
        let proposed = RefCell::new(Vec::new());
        let refuse_as_stranger = |_: &RaftRequest| {
            asked.set(asked.get() + 1);
            Err((
                StatusCode::FORBIDDEN,
                "no server of this metadata group".to_string(),
            ))
        };
        let write = RaftRequest::Delete {
            bucket: "b".into(),
            key: "k".into(),
            at: 0,
            if_match: None,
        };
        let body = rpc::Propose::encode_with_id(&write, [7; 16]);
        for why in [raft::Unread::NoCore, raft::Unread::Empty] {
            let reply = propose_arm(
                &body,
                Some(why),
                refuse_as_stranger,
                || std::future::ready(None),
                1,
                |r, id| {
                    proposed.borrow_mut().push((r.kind(), id));
                    std::future::ready(Ok(RaftResponse::Ok))
                },
            )
            .await
            .unwrap_or_else(|e| panic!("{why:?}: answered {e:?}, not NotLeader"));
            let reply: ProposeReply = rpc::decode(&reply).unwrap();
            assert!(
                matches!(reply, ProposeReply::NotLeader { leader: None }),
                "{why:?}: {reply:?}"
            );
        }
        assert_eq!(
            asked.get(),
            0,
            "the authority table was not asked of a node without a membership"
        );
        assert!(proposed.borrow().is_empty());
        // a node that read its membership asks the table, as before: the refusal is the table's
        let e = propose_arm(
            &body,
            None,
            refuse_as_stranger,
            || std::future::ready(Some(1)),
            1,
            |_, _| std::future::ready(Ok(RaftResponse::Ok)),
        )
        .await
        .expect_err("the table refuses");
        assert_eq!(e.0, StatusCode::FORBIDDEN);
        assert_eq!(asked.get(), 1);
        // a body that does not decode is a 400 on either kind of node
        let bad_body = propose_arm(
            b"not a proposal",
            Some(raft::Unread::NoCore),
            refuse_as_stranger,
            || std::future::ready(None),
            1,
            |_, _| std::future::ready(Ok(RaftResponse::Ok)),
        )
        .await
        .expect_err("garbage");
        assert_eq!(bad_body.0, StatusCode::BAD_REQUEST);
    }

    /// The gate's self-test: every needle finds its planted line, and not in a test module, a
    /// comment or its clean line; an arm that proposes before (or without) the authority check is
    /// found, also when a test module mentions the check.
    #[test]
    fn rf4_the_bypass_gate_finds_every_planted_bypass() {
        use azlin_proto::pins::gate;
        gate::self_test(&rf4_needles());
        let arm_ok = "(\"POST\", \"/rpc/propose\") => { cluster::caller::authorize(x)?; self.propose_local(r, f, i) } (\"POST\", \"/rpc/meta/get\")";
        assert!(rf4_arm_checked(&gate::code(arm_ok)), "the allowed shape");
        let unchecked = arm_ok.replace("cluster::caller::authorize(x)?;", "");
        assert!(
            !rf4_arm_checked(&gate::code(&unchecked)),
            "no authority check"
        );
        let late = arm_ok.replace(
            "cluster::caller::authorize(x)?; self.propose_local(r, f, i)",
            "self.propose_local(r, f, i); cluster::caller::authorize(x)?;",
        );
        assert!(
            !rf4_arm_checked(&gate::code(&late)),
            "the check after the proposal"
        );
        let commented = arm_ok.replace(
            "cluster::caller::authorize(x)?;",
            "// cluster::caller::authorize(x)?;\n",
        );
        assert!(
            !rf4_arm_checked(&gate::code(&commented)),
            "a check in a comment is none"
        );
        // code after a test item is scanned (TESTREVIEW27 report 5: a file was cut at its first
        // #[cfg(test)], and s3/mod.rs declares one at its top)
        for planted in [
            "#[cfg(test)]\nmod t;\nfn later() { node.raft.propose_to_log(x) }",
            "#[cfg(test)]\nmod t {\n fn x() { if a { b() } }\n}\nfn later() { let r = &node.raft; r.propose_to_log(x) }",
            "#[cfg(test)]\n#[path = \"t.rs\"]\nmod t;\nfn later() { node.raft.propose_to_log(x) }",
        ] {
            let code = gate::code(planted);
            let found: Vec<usize> = rf4_needles().iter().flat_map(|n| n.find(&code)).collect();
            assert_eq!(found.len(), 1, "after a test item: {planted:?} {found:?}");
        }
    }

    /// K12-1: a write charged to a share was checked against the share's cap only, never
    /// matched to the grant's bucket or prefix, so a server could charge a write anywhere to any
    /// writable share (the owner's quota never saw it). The leader keeps a share's writes in the
    /// grant's bucket and under its prefix.
    #[test]
    fn k12_1_a_share_s_write_stays_in_its_bucket_and_prefix() {
        let g = azlin_proto::control::ShareGrant {
            id: "s1".into(),
            bucket: "owner".into(),
            prefix: "shared/".into(),
            owner_drive: "d1".into(),
            grantee_drive: "d2".into(),
            perms: "rw".into(),
            cap_bytes: azlin_proto::units::ByteSize::gib(1),
            created_at: 1,
            accepted_at: Some(2),
            revoked_at: None,
        };
        let put = |bucket: &str, key: &str| RaftRequest::Put {
            bucket: bucket.into(),
            key: key.into(),
            meta: azlin_proto::raft::ObjectMeta::default(),
            if_match: None,
            if_none_match_any: false,
            quota: QuotaCheck::Enforce(azlin_proto::raft::StoredBytes(0)),
        };
        let none = |_: &str, _: &str| None;
        assert!(share_write_fits(&g, &put("owner", "shared/a"), &none).is_ok());
        let other_bucket = share_write_fits(&g, &put("victim", "shared/a"), &none);
        assert!(
            other_bucket.is_err(),
            "K12-1: a share's write into another bucket"
        );
        let outside = share_write_fits(&g, &put("owner", "private/a"), &none);
        assert!(
            outside.is_err(),
            "K12-1: a share's write outside its prefix"
        );
        // a session names the key it replaces, if any; a part names only its upload
        let open = |replaces: Option<&str>| RaftRequest::SessionOpen {
            bucket: "owner".into(),
            session: [1; 16],
            nonce: [2; 32],
            reserved: 1,
            chunk_limit: 1,
            ttl_secs: 1,
            at: 0,
            quota: QuotaCheck::Enforce(azlin_proto::raft::StoredBytes(0)),
            replaces: replaces.map(String::from),
        };
        assert!(share_write_fits(&g, &open(None), &none).is_ok());
        assert!(share_write_fits(&g, &open(Some("private/x")), &none).is_err());
    }

    #[test]
    fn head_bucket_tells_the_stored_bytes_the_quota_counts() {
        let h = s3::usage_headers(1_600, 100_000_000_000, None);
        let get = |n: &str| h.iter().find(|(k, _)| *k == n).map(|(_, v)| v.clone());
        assert_eq!(get("x-azlin-used-bytes").as_deref(), Some("1600"));
        assert_eq!(get("x-azlin-quota-bytes").as_deref(), Some("100000000000"));
        assert_eq!(get(azlin_proto::usage::USAGE_PROOF_HEADER), None);
        let none = s3::usage_headers(0, -1, None);
        let quota = none.iter().find(|(k, _)| *k == "x-azlin-quota-bytes");
        assert_eq!(quota.map(|(_, v)| v.as_str()), Some("0"), "no quota set");
    }

    /// HeadBucket's figure is what the quota holds (the node's `held`: the objects and the parts
    /// of unfinished uploads), and the node signs it, so the token server can take it when the
    /// drive moves to a smaller tier.
    /// TESTREVIEW27 (mod.rs:3096): HeadBucket's statement on a meta.db with trash - the retained
    /// bytes it signs are the deleted and overwritten versions' (what the write gate counts),
    /// not the live ones; and a meta.db whose retained bytes do not read signs nothing.
    #[test]
    fn head_bucket_signs_the_retained_bytes_the_write_gate_counts() {
        let seed = azlin_proto::keys::Seed::generate();
        let (pubkey, _) = seed.public_keys();
        let t = 1_791_255_600;
        let db = meta::db::MetaDb::open_memory().unwrap();
        for (key, version, size, deleted) in [
            ("a", 1, 100, Some(t - 10)),
            ("a", 2, 50, None),
            ("b", 3, 200, Some(t - 5)),
            ("c", 4, 7, None),
        ] {
            db.conn
                .execute(
                    "insert into objects(bucket, key, version, size, etag, created_at, chunks, deleted_at) values('drive-a', ?1, ?2, ?3, 'e', 1, x'', ?4)",
                    rusqlite::params![key, version, size, deleted],
                )
                .unwrap();
        }
        let gate = db.retained("drive-a").required("retained").unwrap();
        assert_eq!(gate, 300, "the trash, not the live 57 bytes");
        let header = s3::owner_usage_proof(&db, 7, "drive-a", 57, &seed, t).expect("signed");
        let key_of = |id: i64| (id == 7).then(|| pubkey.clone());
        let told = azlin_proto::usage::UsageProof::verify(&header, "drive-a", t, key_of).unwrap();
        assert_eq!((told.held, told.retained), (57, Some(gate)));
        // the retained bytes do not read: no statement at all (the front answers 503)
        db.conn.execute_batch("drop table objects").unwrap();
        assert!(s3::owner_usage_proof(&db, 7, "drive-a", 57, &seed, t).is_err());
    }

    #[test]
    fn head_bucket_signs_what_it_tells_the_bucket_holds() {
        let seed = azlin_proto::keys::Seed::generate();
        let (pubkey, _) = seed.public_keys();
        let t = 1_791_255_600;
        let proof = s3::usage_proof(7, "drive-a", 1_600, 300, &seed, t);
        let h = s3::usage_headers(1_600, 2_000, Some(proof));
        let get = |n: &str| h.iter().find(|(k, _)| *k == n).map(|(_, v)| v.clone());
        assert_eq!(get("x-azlin-used-bytes").as_deref(), Some("1600"));
        let header = get(azlin_proto::usage::USAGE_PROOF_HEADER).expect("the signed statement");
        let key_of = |id: i64| (id == 7).then(|| pubkey.clone());
        let told = azlin_proto::usage::UsageProof::verify(&header, "drive-a", t, key_of).unwrap();
        assert_eq!((told.held, told.retained, told.at), (1_600, Some(300), t));
    }

    #[test]
    fn a_bucket_in_a_lockdown_s_delete_pause_deletes_nothing_until_it_ends() {
        let t = 1_791_255_600;
        let paused = |until: Option<i64>| s3::auth::delete_paused(until, t);
        assert!(paused(Some(t + 86_400)), "the 24 h after a lockdown");
        assert!(!paused(Some(t)), "over");
        assert!(!paused(None), "no lockdown");
    }

    #[test]
    fn a_node_polls_turso_every_30_seconds_unless_the_dev_knob_says_otherwise() {
        assert_eq!(poll_interval(None), Duration::from_secs(30));
        assert_eq!(
            poll_interval(Some(azlin_proto::units::Secs::new(2))),
            Duration::from_secs(2)
        );
    }

    #[test]
    fn a_node_calls_its_own_s3_port_at_the_loopback_with_its_public_name_as_the_tls_name() {
        let local: SocketAddr = "127.0.0.1:9000".parse().unwrap();
        assert_eq!(
            self_url("https://n1.s3.example", true, local),
            (
                "https://n1.s3.example:9000".to_string(),
                Some(("n1.s3.example".to_string(), local))
            ),
            "TLS: the certificate's name on the local port, pinned to the loopback"
        );
        assert_eq!(
            self_url("https://n1.s3.example:443/", true, local).0,
            "https://n1.s3.example:9000"
        );
        assert_eq!(
            self_url("http://127.0.0.1:9001", false, local),
            ("http://127.0.0.1:9000".to_string(), None),
            "plain HTTP: the local listener itself (a VM's public port is the host's)"
        );
        assert_eq!(
            self_url("https://203.0.113.10", true, local),
            ("https://203.0.113.10".to_string(), None),
            "an address has no name to pin: the public URL as it is"
        );
    }

    /// REVIEW28 B7-2 (the slowstart drill's knobs): a step of the start has 20 minutes unless a dev
    /// node's `[dev] start_step_budget_secs` says otherwise; a release build drops the knob with the
    /// rest of `[dev]` (`dev_knobs`), so no node.toml of production shortens the budget or pauses the
    /// start with `start_delay_secs`.
    #[test]
    fn b7_2_the_start_budget_is_twenty_minutes_unless_a_dev_node_says_otherwise() {
        assert_eq!(start_step_budget(&Dev::default()), START_STEP_BUDGET);
        assert_eq!(START_STEP_BUDGET, Duration::from_secs(20 * 60));
        let knobs = Dev {
            start_step_budget_secs: Some(azlin_proto::units::Secs::new(20)),
            start_delay_secs: Some(azlin_proto::units::Secs::new(150)),
            ..Default::default()
        };
        assert_eq!(start_step_budget(&knobs), Duration::from_secs(20));
        // a release build keeps neither
        let (kept, dropped) = dev_knobs(knobs.clone(), BuildKind::Release);
        assert!(dropped);
        assert_eq!(start_step_budget(&kept), START_STEP_BUDGET);
        assert_eq!(kept.start_delay_secs, None);
        // a dev build keeps both
        assert_eq!(dev_knobs(knobs.clone(), BuildKind::Dev), (knobs, false));
    }

    /// X-DELTA-NODE-INIT-14: a start that fails because a marker, a mark or a purge point on the
    /// disks does not read was exit 1, a fault of the release: one dying disk that returned EIO for
    /// its 4 KiB marker made s3d exit 1 at every start, five in about a minute, and a pending slot
    /// rebooted into the old slot - the old release meets the same disk. These are the disks' damage,
    /// which an operator repairs ("an operator must repair" is in the event itself): the
    /// environment's fault (75), restarted with the backoff and never counted. The three sites run
    /// through the functions the start calls.
    #[test]
    fn x_delta_node_init_14_a_marker_a_mark_or_a_purge_point_that_does_not_read_is_exit_75() {
        use crate::contract::exit::{code_of, EX_TEMPFAIL};
        // (a) a state-home marker that does not read: settle_state_home
        let home_dir = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        std::fs::write(data.path().join(state::MARKER), b"{torn").unwrap();
        let home = state::StateHome::at(home_dir.path());
        let err = settle_state_home(&home, &[data.path().to_path_buf()])
            .expect_err("a damaged marker refuses the start");
        assert_eq!(code_of(&err), EX_TEMPFAIL, "{err:#}");
        assert!(format!("{err:#}").contains(state::MARKER), "{err:#}");
        // (a') one that cannot be read at all (a directory where the file should be) is the same
        let data = tempfile::tempdir().unwrap();
        std::fs::create_dir(data.path().join(state::MARKER)).unwrap();
        let err = settle_state_home(&home, &[data.path().to_path_buf()])
            .expect_err("an unreadable marker refuses the start");
        assert_eq!(code_of(&err), EX_TEMPFAIL, "{err:#}");
        // (b) the newcomer's audit mark: settle_disks, through the metadata and data directories
        let meta = tempfile::tempdir().unwrap();
        let disk = tempfile::tempdir().unwrap();
        let paths = placed::MetaPaths {
            dir: meta.path().join("meta"),
            mirror: None,
            indexes: None,
        };
        std::fs::create_dir_all(&paths.dir).unwrap();
        std::fs::write(paths.dir.join("raft.db"), b"").unwrap();
        let home = state::StateHome::at(meta.path());
        std::fs::write(meta.path().join(repair::AUDIT_FILE), b"{torn").unwrap();
        let err = settle_disks(&home, &paths, &[disk.path().to_path_buf()])
            .expect_err("a damaged audit mark refuses the start");
        assert_eq!(code_of(&err), EX_TEMPFAIL, "{err:#}");
        assert!(format!("{err:#}").contains("audit mark"), "{err:#}");
        // (c) the raft log's purge point: purge_point
        let err = purge_point(Read::Failed("EIO".into())).expect_err("an unread purge point");
        assert_eq!(code_of(&err), EX_TEMPFAIL, "{err:#}");
        assert_eq!(purge_point(Read::Found(7)).unwrap(), Some(7));
        assert_eq!(purge_point(Read::Absent).unwrap(), None);
    }

    /// X-DELTA-INTEGRITY3-12: a Raft log whose stat fails is not "no log yet". `fresh_log` read the failure
    /// as absent and the start wrote the newcomer's audit mark (the node audits its slot before serving, for a
    /// log it may well have). Now the start is refused as the environment's fault, naming the file, and no
    /// mark is written. RED by `exists()`: the planted failure is never made and the mark is written.
    #[test]
    fn x_delta_integrity3_12_a_raft_log_that_cannot_be_looked_at_is_not_a_fresh_log() {
        use crate::contract::exit::{code_of, EX_TEMPFAIL};
        let meta = tempfile::tempdir().unwrap();
        let disk = tempfile::tempdir().unwrap();
        let paths = placed::MetaPaths {
            dir: meta.path().join("meta"),
            mirror: None,
            indexes: None,
        };
        std::fs::create_dir_all(&paths.dir).unwrap();
        let home = state::StateHome::at(meta.path());
        let planted = crate::util::present::fault::plant(&paths.dir.join("raft.db"));
        let err = settle_disks(&home, &paths, &[disk.path().to_path_buf()])
            .expect_err("a log that cannot be looked at was taken for none");
        assert_eq!(code_of(&err), EX_TEMPFAIL, "{err:#}");
        assert!(format!("{err:#}").contains("raft.db"), "{err:#}");
        assert_eq!(planted.fired(), 1);
        assert!(
            !meta.path().join(repair::AUDIT_FILE).exists(),
            "the newcomer's mark was written on a guess"
        );
        // the control: no log and the stat works - a newcomer, as ever
        drop(planted);
        assert!(settle_disks(&home, &paths, &[disk.path().to_path_buf()]).unwrap());
    }

    /// X-DELTA-NODE-INIT-14: no data directory is the disks not being there - init starts s3d with no
    /// `--data-dir` when no disk was mounted at its first pass - so it is exit 75, which the
    /// supervisor says as "the environment is not ready", and not 78, "its node.toml is wrong".
    #[test]
    fn x_delta_node_init_14_no_data_directory_is_the_environments_fault() {
        let err = require_data_dirs(Vec::new()).expect_err("no directory, no start");
        assert_eq!(
            crate::contract::exit::code_of(&err),
            crate::contract::exit::EX_TEMPFAIL
        );
        let dirs = vec![PathBuf::from("/data/azlin-data0")];
        assert_eq!(require_data_dirs(dirs.clone()).unwrap(), dirs);
    }

    /// The variable that makes [`b7_2_start_watch_child`] act.
    const WATCH_CHILD: &str = "AZLIN_START_WATCH_TEST_CHILD";

    /// The child half of [`b7_2_a_step_past_its_budget_ends_the_process_with_the_release_s_exit_code`]:
    /// nothing unless [`WATCH_CHILD`] is set. Then the start is at a step, the watch looks every 20 ms
    /// with a budget of 50 ms, and the process must end with 70 long before the sleep is over.
    #[test]
    fn b7_2_start_watch_child() {
        if std::env::var_os(WATCH_CHILD).is_none() {
            return;
        }
        status::start_step("a step that hangs");
        let _watch = StartWatch::begin_with(Duration::from_millis(50), Duration::from_millis(20));
        std::thread::sleep(Duration::from_secs(30));
        println!("the watch did not end the process");
    }

    /// REVIEW28 B7-2 / X-AR4-1: a step of the start that lasts past its budget ends the process with
    /// exit 70 (EX_SOFTWARE), which init counts toward its rollback as the release's fault, never as
    /// the environment's (75). Run in a process of its own: the watch exits the process. Mutation
    /// check, written down, not run (the RUN step applies it): exit 75 in the watch and the class assertion fails.
    #[test]
    fn b7_2_a_step_past_its_budget_ends_the_process_with_the_release_s_exit_code() {
        let exe = std::env::current_exe().expect("this test binary");
        let out = std::process::Command::new(exe)
            .args([
                "--exact",
                "s3d::tests::b7_2_start_watch_child",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(WATCH_CHILD, "1")
            .output()
            .expect("the child runs");
        let said = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.code(), Some(70), "{:?}: {said}", out.status);
        assert!(!said.contains("did not end the process"), "{said}");
        assert_eq!(
            crate::contract::exit::ExitClass::of(out.status.code()),
            crate::contract::exit::ExitClass::ReleaseFault
        );
    }

    /// The variable that makes [`x_delta_node_init_2_start_watch_child`] act.
    const WATCH_PROGRESS_CHILD: &str = "AZLIN_START_WATCH_PROGRESS_TEST_CHILD";

    /// The child half of [`x_delta_node_init_2_a_step_that_reports_progress_lives_and_one_that_stops_is_ended`]:
    /// nothing unless [`WATCH_PROGRESS_CHILD`] is set. Then the start is at a step with a budget of
    /// 1 s and the watch looks every 50 ms; for 2.5 s - two and a half budgets - the step reports
    /// progress every 50 ms, which must not end it, and then it goes quiet and the watch must end the
    /// process with 70.
    #[test]
    fn x_delta_node_init_2_start_watch_child() {
        if std::env::var_os(WATCH_PROGRESS_CHILD).is_none() {
            return;
        }
        status::start_step("a step that works");
        let _watch = StartWatch::begin_with(Duration::from_secs(1), Duration::from_millis(50));
        let began = std::time::Instant::now();
        while began.elapsed() < Duration::from_millis(2500) {
            status::start_progress();
            std::thread::sleep(Duration::from_millis(50));
        }
        println!(
            "worked on for {} ms and was not ended",
            began.elapsed().as_millis()
        );
        std::thread::sleep(Duration::from_secs(30));
        println!("the watch did not end the process");
    }

    /// X-DELTA-NODE-INIT-2, through the watch the start runs under: a step that works for longer
    /// than its budget and says so is not ended (it was: the budget was judged by age, and a
    /// recovery of a big meta.db past 20 minutes was ended with exit 70 at every start, for ever);
    /// the same step, once it stops saying so, is ended with the release's exit code a budget
    /// later. Run in a process of its own, the watch exits the process. Mutation check, written
    /// down, not run (the RUN step applies it): take the progress mark out of `StartSteps::overdue` and the child is
    /// ended in its first second of work.
    #[test]
    fn x_delta_node_init_2_a_step_that_reports_progress_lives_and_one_that_stops_is_ended() {
        let exe = std::env::current_exe().expect("this test binary");
        let began = std::time::Instant::now();
        let out = std::process::Command::new(exe)
            .args([
                "--exact",
                "s3d::tests::x_delta_node_init_2_start_watch_child",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(WATCH_PROGRESS_CHILD, "1")
            .output()
            .expect("the child runs");
        let said = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.code(), Some(70), "{:?}: {said}", out.status);
        assert!(
            said.contains("worked on for"),
            "it was ended while it was still reporting progress: {said}"
        );
        assert!(!said.contains("did not end the process"), "{said}");
        assert!(
            began.elapsed() >= Duration::from_millis(3000),
            "it lived through its 2.5 s of work and a budget of silence: {:?}",
            began.elapsed()
        );
    }

    #[test]
    fn a_release_build_takes_none_of_node_toml_dev_knobs_and_no_test_hooks() {
        let knobs = Dev {
            release_pubkeys: vec!["their release key".into()],
            delete_flag_secs: Some(azlin_proto::units::Secs::new(1)),
            generation_overlap_secs: Some(azlin_proto::units::Secs::new(1)),
            clock_offset_secs: 5,
            ..Default::default()
        };
        assert_eq!(
            dev_knobs(knobs.clone(), BuildKind::Release),
            (Dev::default(), true)
        );
        assert_eq!(dev_knobs(knobs.clone(), BuildKind::Dev), (knobs, false));
        assert_eq!(
            dev_knobs(Dev::default(), BuildKind::Release),
            (Dev::default(), false)
        );
    }

    /// K10 (BuildKind, TESTREVIEW27): a dev node takes the short generation overlap and admin-token
    /// lifetime it is given; a release node keeps both at their defaults, even if it were given them.
    #[test]
    fn k10_a_release_node_takes_no_short_overlap_or_short_admin_token() {
        let overlap = azlin_proto::master::DEFAULT_OVERLAP_SECS.to_i64();
        assert_eq!(generation_overlap(BuildKind::Dev, Some(1)), 1);
        assert_eq!(generation_overlap(BuildKind::Release, Some(1)), overlap);
        let short = 60i64.max(azlin_proto::admin_token::MIN_LIFETIME_SECS.to_i64());
        let full = azlin_proto::admin_token::LIFETIME_SECS.to_i64();
        assert_eq!(admin_token_lifetime(BuildKind::Dev, Some(60)), short);
        assert_eq!(admin_token_lifetime(BuildKind::Release, Some(60)), full);
        assert_ne!(short, full, "the knob shortens it");
    }

    /// TESTREVIEW27 upgrade.rs:556: the node's loop intervals were inline `cfg!(feature = "dev")`
    /// choices, so the no-dev job never ran a release value: an image that polled for releases
    /// every 2 s or retried a failed hand-over every 20 s passed. The release values are pinned
    /// here in every build, a build takes its own kind's, and no site under s3d picks a number by
    /// the feature itself any more.
    #[test]
    fn k10_a_release_node_keeps_its_production_intervals() {
        let release = Intervals::of(BuildKind::Release);
        assert_eq!(
            release,
            Intervals {
                drain: 60,
                upgrade_poll: 60,
                handover_backoff: 600,
                heartbeat: 30,
                audit: 7 * 86_400,
                canary_first: 15 * 60,
                leader_jobs: 300,
                membership: 60,
                tls_fetch: 300,
                liveness: 10,
            }
        );
        use azlin_proto::pins::gate::{Gate, Root};
        Gate {
            name: "K10: an interval chosen by cfg!(feature = \"dev\") inline; put it in s3d::Intervals",
            roots: &[Root {
                dir: "iso/crates/azinit/src",
                min_files: 100,
            }],
            needles: vec![inline_dev_number()],
            allows: &[],
        }
        .run();
    }

    /// `cfg!(feature = "dev")` whose `{` opens on a number: an inline dev-only value.
    fn inline_dev_number() -> azlin_proto::pins::gate::Needle {
        let planted = [
            "    let s = if cfg!(feature = \"dev\") { 2 } else { 60 };".to_string(),
            "    let s = Duration::from_secs(if cfg!(feature = \"dev\") {\n        60\n    } else {\n        ROUND\n    });".to_string(),
        ];
        let clean = [
            "    let d = cfg!(feature = \"dev\");".to_string(),
            "    let s = node.intervals().drain;".to_string(),
            "    if cfg!(feature = \"dev\") { run(); }".to_string(),
        ];
        azlin_proto::pins::gate::Needle::spanning(
            "inline dev number",
            |code| {
                const PAT: &str = "cfg!(feature = \"dev\")";
                code.match_indices(PAT)
                    .filter(|(at, _)| {
                        let rest = code[at + PAT.len()..].trim_start();
                        rest.strip_prefix('{').is_some_and(|r| {
                            r.trim_start().starts_with(|c: char| c.is_ascii_digit())
                        })
                    })
                    .map(|(at, _)| code[..at].matches('\n').count() + 1)
                    .collect()
            },
            &planted,
            &clean,
        )
    }

    /// Only [`begin_local`] starts a node of the local test cluster, and it refuses a node.toml that
    /// reaches further than this computer.
    #[cfg(feature = "local")]
    #[test]
    fn a_local_node_is_of_this_computer_alone() {
        let cfg = |bind: Option<&str>, control: Option<&str>| NodeToml {
            bind: bind.map(String::from),
            control_url: control.map(String::from),
            ..start_cfg()
        };
        let here = Some("libsql://127.0.0.1:8080?tls=0");
        for (bind, control) in [
            (Some("127.0.0.1"), here),
            (Some("::1"), Some("http://[::1]:8080")),
            (Some("127.0.0.1"), Some("http://127.0.0.1")),
        ] {
            assert_eq!(
                local_node_ok(&cfg(bind, control)),
                Ok(()),
                "{bind:?} {control:?}"
            );
        }
        for (bind, control) in [
            (None, here),
            (Some("0.0.0.0"), here),
            (Some("192.0.2.1"), here),
            (Some("localhost"), here),
            (Some("127.0.0.1"), None),
            (Some("127.0.0.1"), Some("libsql://db.example.com")),
            (Some("127.0.0.1"), Some("libsql://127.0.0.1.example.com")),
            (Some("127.0.0.1"), Some("https://127.0.0.1@example.com/")),
            (Some("127.0.0.1"), Some("ftp://127.0.0.1")),
        ] {
            assert!(
                local_node_ok(&cfg(bind, control)).is_err(),
                "{bind:?} {control:?}"
            );
        }
        let mut far = cfg(Some("127.0.0.1"), here);
        far.offsite.url = Some("https://dav.example.net/x".into());
        assert!(local_node_ok(&far).is_err());
        far.offsite.url = Some("http://127.0.0.1:8797/x".into());
        assert_eq!(local_node_ok(&far), Ok(()));
    }

    /// The role the shipped program runs asks that question: a node.toml that reaches further starts
    /// nothing, and one of this computer alone starts a dev node.
    #[cfg(feature = "local")]
    #[test]
    fn the_shipped_node_role_refuses_a_node_toml_that_reaches_further() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("node.toml");
        let mut cfg = start_cfg();
        cfg.bind = Some("0.0.0.0".into());
        cfg.control_url = Some("libsql://127.0.0.1:9?tls=0".into());
        std::fs::write(&path, cfg.to_toml()).unwrap();
        let args = ["--node-toml".to_string(), path.display().to_string()];
        let why = read_local(&args, LocalNodes::OfThisComputer)
            .unwrap_err()
            .to_string();
        assert!(
            why.contains("nodes of the local test cluster only"),
            "{why}"
        );
        cfg.bind = Some("127.0.0.1".into());
        std::fs::write(&path, cfg.to_toml()).unwrap();
        let (a, _) = read_local(&args, LocalNodes::OfThisComputer).unwrap();
        assert_eq!(a.kind, BuildKind::Dev);
    }

    /// The needle finds its planted inline numbers and none of its clean lines.
    #[test]
    fn k10_the_interval_gate_finds_an_inline_dev_number() {
        azlin_proto::pins::gate::self_test(&[inline_dev_number()]);
    }
}

//! s3d's admin port: `/health` and `/admin/*`, and the reports to Turso: the heartbeat, warnings
//! and errors, disk health and block stats.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use azlin_proto::admin_doc::{
    AdminTokenLife, AdminTokenRequest, BlockDisk, ColdExportRequest, DiskFault, EvacuateRequest,
    FaultRequest, HeartbeatStatus, KeyRequest, Layout, NodeAdminStatus, NodeEventDoc, Peer,
    PurgeArchivedRequest, PurgeMovedRequest, RaftRole, ReleaseFloor, RenewRequest, Route,
    SignalFailing, StoreIo,
};
use azlin_proto::args;
use azlin_proto::control::MISSING_UNKNOWN;
use azlin_proto::hrana::Stmt;
use azlin_proto::master::Pin;
use azlin_proto::outcome::{Failure, Read};
use azlin_proto::retry::{Backoff, Pacer};
use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::{Request, Response, StatusCode};
use serde_json::json;

use super::admin::{self, AdminError, ConfigRequest};
use super::raft::stops_door;
use super::Node;
use crate::util::now;
use azlin_proto::units::{ByteSize, Millis, NodeClock, Secs, UnixSecs};

// what this server says about itself, signed
mod word;

/// Status events: what a long operation does (membership changes, the slot audit, repair,
/// rebalances, upgrade gates), for `node_events` at level `info`. The heartbeat ships them next
/// to the warnings and errors. Bounded: past [`STATUS_EVENTS_MAX`] the oldest go, and the next
/// batch says how many.
static STATUS_EVENTS: Mutex<VecDeque<crate::util::logging::Event>> = Mutex::new(VecDeque::new());
/// Status events dropped since the last batch.
static STATUS_DROPPED: AtomicU64 = AtomicU64::new(0);
pub const STATUS_EVENTS_MAX: usize = 1000;

/// Records a status event of `kind` (`node_events.kind`) and logs it as an `info` line.
pub fn status_event(kind: azlin_proto::events::EventKind, message: String) {
    log::info!(target: "azlin::status", "{kind}: {message}");
    let mut q = STATUS_EVENTS.lock().unwrap_or_else(|p| p.into_inner());
    if q.len() >= STATUS_EVENTS_MAX {
        q.pop_front();
        STATUS_DROPPED.fetch_add(1, Ordering::Relaxed);
    }
    q.push_back(crate::util::logging::Event {
        at: now(),
        level: log::Level::Info,
        kind: kind.to_string(),
        message,
    });
}

/// The queued status events as they stand, none taken (`GET /admin/events` looks; the heartbeat
/// takes).
pub fn peek_status_events() -> Vec<crate::util::logging::Event> {
    STATUS_EVENTS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .cloned()
        .collect()
}

/// Takes the queued status events (the heartbeat; the log shipping may take them instead).
pub fn take_status_events() -> Vec<crate::util::logging::Event> {
    let mut v: Vec<crate::util::logging::Event> = STATUS_EVENTS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .drain(..)
        .collect();
    let dropped = STATUS_DROPPED.swap(0, Ordering::Relaxed);
    if dropped > 0 {
        v.push(crate::util::logging::Event {
            at: now(),
            level: log::Level::Warn,
            kind: "events_dropped".into(),
            message: format!(
                "{dropped} status event(s) dropped: the queue holds {STATUS_EVENTS_MAX}"
            ),
        });
    }
    v
}

/// How many request latencies the window keeps for p50 and p99: the newest.
const LATENCIES_MAX: usize = 8192;

/// Request counters and a latency sample ring for `block_stats` (p50 / p99), and the S3 connections
/// open right now (`/admin/status` `s3_connections`: `azctl connections`).
#[derive(Default)]
pub struct Stats {
    /// S3 requests since start, for `/admin/status`.
    pub requests: AtomicU64,
    /// Failed S3 requests since start, for `/admin/status`.
    pub errors: AtomicU64,
    /// The latest request latencies in ms, at most 8192. [`Stats::take_window`] takes them for
    /// p50 and p99.
    latencies: Mutex<Vec<u64>>,
    /// Requests since the last [`Stats::take_window`] (the block stats report).
    window_requests: AtomicU64,
    /// Failed requests since the last [`Stats::take_window`].
    window_errors: AtomicU64,
    /// S3 connections open now.
    connections: AtomicU64,
    /// S3 requests being answered now ([`InFlight`]).
    in_flight: AtomicU64,
}

/// One S3 request being answered: counted in [`Stats`] until it is dropped, so a node that shuts
/// down stops its Raft only once the requests it took have their answers.
pub struct InFlight(Arc<Node>);

impl InFlight {
    pub fn new(node: Arc<Node>) -> InFlight {
        node.stats.in_flight.fetch_add(1, Ordering::Relaxed);
        InFlight(node)
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.stats.in_flight.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Stats {
    /// An S3 connection was accepted.
    pub fn opened(&self) {
        self.connections.fetch_add(1, Ordering::Relaxed);
    }

    /// An S3 connection ended.
    pub fn closed(&self) {
        self.connections.fetch_sub(1, Ordering::Relaxed);
    }

    /// The S3 connections open now.
    pub fn open_connections(&self) -> u64 {
        self.connections.load(Ordering::Relaxed)
    }

    /// The S3 requests being answered now.
    pub fn in_flight(&self) -> u64 {
        self.in_flight.load(Ordering::Relaxed)
    }

    /// Waits until no S3 request is being answered, at most `limit`; false when some still were.
    pub async fn settle(&self, limit: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + limit;
        while self.in_flight() > 0 {
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        true
    }

    pub fn record(&self, _op: &str, ms: u64, error: bool) {
        self.requests.fetch_add(1, Ordering::Relaxed);
        self.window_requests.fetch_add(1, Ordering::Relaxed);
        if error {
            self.errors.fetch_add(1, Ordering::Relaxed);
            self.window_errors.fetch_add(1, Ordering::Relaxed);
        }
        let mut l = self.latencies.lock().unwrap_or_else(|p| p.into_inner());
        if l.len() >= LATENCIES_MAX {
            l.remove(0);
        }
        l.push(ms);
    }

    /// `(requests, errors, p50, p99)` for the window since the last call, which resets it: the
    /// window is gone for good (a follower's, which no row carries).
    pub fn take_window(&self) -> (u64, u64, u64, u64) {
        let window = self.reserve_window();
        let figures = window.figures();
        window.commit();
        figures
    }

    /// Takes the window since the last reservation out of the counters for a row that is to be
    /// sent. The row's figures are [`Reservation::figures`]; the window is the row's once the row
    /// went out ([`Reservation::commit`]), and goes back into the counters when the reservation is
    /// dropped without it - a meta.db that did not read, a send that failed, a cancelled future
    /// (REVIEW28 B2-8: the window was taken first, so a failed row was a lost window).
    #[must_use = "a reservation that is dropped puts the window back"]
    pub fn reserve_window(&self) -> Reservation<'_> {
        let requests = self.window_requests.swap(0, Ordering::Relaxed);
        let errors = self.window_errors.swap(0, Ordering::Relaxed);
        let latencies =
            std::mem::take(&mut *self.latencies.lock().unwrap_or_else(|p| p.into_inner()));
        Reservation {
            stats: self,
            taken: Some(Window {
                requests,
                errors,
                latencies,
            }),
        }
    }

    /// A reserved window that did not go out is added back: its counts to the ones since, its
    /// latencies (older) in front of the newer, the newest [`LATENCIES_MAX`] kept.
    fn put_back(&self, window: Window) {
        self.window_requests
            .fetch_add(window.requests, Ordering::Relaxed);
        self.window_errors
            .fetch_add(window.errors, Ordering::Relaxed);
        let mut l = self.latencies.lock().unwrap_or_else(|p| p.into_inner());
        let mut all = window.latencies;
        all.append(&mut l);
        let excess = all.len().saturating_sub(LATENCIES_MAX);
        all.drain(..excess);
        *l = all;
    }
}

/// What a [`Reservation`] holds: the counts and latencies of a window.
struct Window {
    requests: u64,
    errors: u64,
    latencies: Vec<u64>,
}

/// An S3 window reserved for a `block_stats` row (ARCH28 AR2-1 step 4): taken out of [`Stats`] and
/// put back when it is dropped, unless [`Reservation::commit`] says the row went out.
pub struct Reservation<'a> {
    stats: &'a Stats,
    taken: Option<Window>,
}

impl Reservation<'_> {
    /// `(requests, errors, p50, p99)` of the reserved window.
    pub fn figures(&self) -> (u64, u64, u64, u64) {
        let Some(w) = &self.taken else {
            return (0, 0, 0, 0);
        };
        let mut l = w.latencies.clone();
        l.sort_unstable();
        let pct = |p: f64| {
            let i = (l.len().saturating_sub(1) as f64 * p) as usize;
            l.get(i).copied().unwrap_or(0)
        };
        (w.requests, w.errors, pct(0.5), pct(0.99))
    }

    /// The row went out: the window is spent.
    pub fn commit(mut self) {
        self.taken = None;
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        if let Some(window) = self.taken.take() {
            self.stats.put_back(window);
        }
    }
}

/// `GET /admin/status`.
pub async fn admin_status(node: &Node) -> NodeAdminStatus {
    let m = node.raft.metrics();
    let (ready, reason) = node.is_ready();
    // a node whose Raft core did not start says why here (this route is authenticated; /health
    // stays the plain reason)
    let reason = node.raft.explained(reason);
    let st = node.control.get();
    let (used, total) = node.store.usage();
    // shown as read: an unread count is MISSING_UNKNOWN (-1), an unread total null, never a 0;
    // one read through a reader connection, never under the apply's mutex (K7-8)
    let slot = node.my_slot();
    let counts = node
        .sm
        .read(move |db| {
            Read::Found((
                db.missing_count(Some(slot)),
                db.missing_count(None),
                db.totals(),
                db.garbage_for_slot(slot),
                db.tombstone_count(),
            ))
        })
        .await;
    let (mine, all, totals, garbage, tombstones) = match counts {
        Read::Found(c) => c,
        Read::Absent | Read::Failed(_) => {
            let f = || Read::Failed("meta.db did not read".to_string());
            (f(), f(), Read::Failed(String::new()), f(), f())
        }
    };
    let (missing, _) = reported_missing(mine);
    let (missing_all, _) = reported_missing(all);
    let (bytes, objects) = match totals {
        Read::Found((b, o)) => (Some(b), Some(o)),
        Read::Absent | Read::Failed(_) => (None, None),
    };
    let garbage = match garbage {
        Read::Found(g) => Some((g.max(0) as u64).saturating_add(node.store.garbage_bytes())),
        Read::Absent | Read::Failed(_) => None,
    };
    let tombstones = match tombstones {
        Read::Found(n) => Some(n),
        Read::Absent | Read::Failed(_) => None,
    };
    let (k, m_) = st.layout();
    // the piece bytes this node's disks took and gave since s3d started
    let (written, read) = node.store.io_bytes();
    // the admin token's life (B01): azctl renews it after a third
    let (token_set_at, token_expires_at) = node.admin.lifetime_of_current();
    let floor = node.floor.lock().unwrap_or_else(|p| p.into_inner()).clone();
    // read out before the struct is built: a guard held in its literal would live across the
    // awaits of the fields after it, and the handler's future must be Send
    let control_error = node
        .control
        .last_error
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    let signals_failing = signal_health().failing();
    let meta_log = node.raft.meta_log().await;
    NodeAdminStatus {
        node_id: node.node_id,
        name: node.name.clone(),
        release: node.release.clone(),
        dev_build: node.kind().is_dev(),
        node_toml: Some(node.node_toml.display().to_string()),
        strong_box_pubkey: node.control.strong_public(),
        ready,
        reason,
        draining: node.draining.load(Ordering::Relaxed),
        uptime_secs: Secs::from_i64(now() - node.started_at).unwrap_or_default(),
        role: role_of(&m),
        term: m.current_term,
        leader: m.current_leader,
        applied_index: m.last_applied.as_ref().map(|l| l.index),
        last_log_index: m.last_log_index,
        slot: node.my_slot(),
        layout: Layout { k, m: m_ },
        peers: st
            .snap
            .nodes
            .iter()
            .map(|n| Peer {
                id: n.id,
                slot: n.slot,
                name: n.name.clone(),
                cluster_addr: n.cluster_addr.clone(),
                public_url: n.public_url.clone(),
                link: node.link_of(n.id),
            })
            .collect(),
        disks: node
            .store
            .disks()
            .iter()
            .map(|d| BlockDisk {
                label: d.label.clone(),
                dir: d.dir.display().to_string(),
                failed: d.failed.load(Ordering::Relaxed),
                evacuating: d.evacuating.load(Ordering::Relaxed),
            })
            .collect(),
        iroh_id: iroh_id(node),
        iroh_addrs: super::IROH_ADDRS.get().cloned().unwrap_or_default(),
        disk_used: used,
        disk_total: total,
        stored_bytes: bytes.map(ByteSize::new),
        objects,
        tombstones,
        garbage_bytes: garbage.map(ByteSize::new),
        missing_pieces: missing,
        missing_pieces_block: missing_all,
        repair_bytes_left: node.repair.bytes_left.load(Ordering::Relaxed),
        repair_rate: node.repair.rate.load(Ordering::Relaxed),
        audit: node.repair.audit.status(),
        control_fetched_at: UnixSecs::new(st.snap.fetched_at),
        control_fresh: node.control.is_fresh(),
        control_error,
        requests: node.stats.requests.load(Ordering::Relaxed),
        errors: node.stats.errors.load(Ordering::Relaxed),
        s3_connections: node.stats.open_connections(),
        faults: node.store.faults.snapshot().into_iter().collect(),
        fault_state: {
            let mut f = node.store.faults.status();
            f.blackholed_calls = node.cluster.blackholed.load(Ordering::Relaxed);
            f
        },
        // the offset the clock runs with, not node.toml's: a scenario that set one through
        // /admin/fault read 0 back (TESTROUND28 clock-jump)
        clock_offset: crate::util::clock_offset(),
        master_trust: node.control.trust_status(),
        cluster_map: node.control.map().map(|m| m.status()),
        tls: node.tls_status(),
        // where this block's pieces live and whether it survives the loss of one datacenter
        placement: st
            .block()
            .map(|b| azlin_proto::control::placement(b, &st.snap.nodes)),
        dns: node.dns.status(),
        // placed storage: the map epoch, the shard disks, the metadata group's copies and snapshots
        store_v1: super::placed::status(node).await,
        store_io: StoreIo { written, read },
        // init's node firewall and vSwitch VLAN
        net: super::netops::status(),
        admin_token: AdminTokenLife {
            set_at: UnixSecs::new(token_set_at),
            expires_at: UnixSecs::new(token_expires_at),
        },
        // how s3d split the RAM, the object cache's size and hits, what the pressure guard last
        // saw: shown as they are (no code reads them)
        memory: node.memory.json(),
        object_cache: node.cache.json(),
        memory_pressure: node.pressure.json(),
        release_floor: ReleaseFloor {
            highest: floor.highest,
            allow: floor.allow,
        },
        heartbeat: HeartbeatStatus { signals_failing },
        shape: node.shape.clone(),
        meta_log,
        time_check: Some(node.raft.time().status()),
    }
}

/// Lets days go by for this program, or takes them back: the clock of the fault door. A drill waits for the end of a retention with it.
async fn move_clock(node: &Node, to: i64) {
    if crate::util::clock_offset() == to {
        return;
    }
    crate::util::set_clock_offset(to);
    node.raft.time().moved_by_a_test().await;
}

/// Whether `label` names one of this node's data disks: the block store's or the shard store's,
/// or a directory beside them the stores let go of (a pulled or failed disk). A test fault on
/// any other label is refused (404): it would act on nothing and prove nothing.
#[expect(
    clippy::disallowed_methods,
    reason = "X-DELTA-INTEGRITY3-12 B refuses: 'no such disk' to an admin request, nothing is done"
)]
fn known_disk(node: &Node, label: &str) -> bool {
    if node.store.disk(label).is_some() {
        return true;
    }
    if let Some(svc) = node.shards.get() {
        if svc.store.stats().iter().any(|d| d.label == label) {
            return true;
        }
    }
    !label.is_empty()
        && !label.contains('/')
        && node
            .store
            .disks()
            .iter()
            .filter_map(|d| d.dir.parent().map(std::path::Path::to_path_buf))
            .any(|p| p.join(label).is_dir())
}

fn role_of(m: &super::raft::Metrics) -> RaftRole {
    match m.state {
        openraft::ServerState::Leader => RaftRole::Leader,
        openraft::ServerState::Follower => RaftRole::Follower,
        openraft::ServerState::Candidate => RaftRole::Candidate,
        openraft::ServerState::Learner => RaftRole::Learner,
        openraft::ServerState::Shutdown => RaftRole::Shutdown,
    }
}

/// The request's `Authorization: Bearer` token.
fn bearer_of(req: &Request<Incoming>) -> Option<&str> {
    req.headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
}

/// The admin requests refused for their token, for `node_events` (kind `admin_login`): the first
/// one at once, the next ones counted and logged at most once a minute, so a guessed or stolen
/// token shows and a scan does not flood the events.
pub struct LoginRefusals {
    /// (refusals not logged yet, when the last line was logged, the latest refusal's peer and why)
    state: Mutex<(u64, i64, String)>,
}

impl LoginRefusals {
    pub const fn new() -> LoginRefusals {
        LoginRefusals {
            state: Mutex::new((0, i64::MIN, String::new())),
        }
    }

    /// A request from `peer` was refused (`why`: no token, a wrong one); the line to log, when one
    /// is due.
    pub fn refused(&self, now: i64, peer: &str, why: &str) -> Option<String> {
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        st.0 = st.0.saturating_add(1);
        st.2 = format!("from {peer} with {why}");
        Self::line(&mut st, now)
    }

    /// The count not logged yet, once a minute has passed since the last line (the heartbeat
    /// asks).
    pub fn due(&self, now: i64) -> Option<String> {
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if st.0 == 0 {
            return None;
        }
        Self::line(&mut st, now)
    }

    fn line(st: &mut (u64, i64, String), now: i64) -> Option<String> {
        if now.saturating_sub(st.1) < 60 {
            return None;
        }
        let line = format!(
            "{} admin request(s) refused for their token since the last report, the latest {}",
            st.0, st.2
        );
        st.0 = 0;
        st.1 = now;
        Some(line)
    }
}

/// The admin port's refused logins.
pub static LOGIN_REFUSALS: LoginRefusals = LoginRefusals::new();

impl Default for LoginRefusals {
    fn default() -> LoginRefusals {
        LoginRefusals::new()
    }
}

/// An admin change that did not happen: 400 for a bad request, 409 when node.toml stayed as it was.
/// Its text goes through the scrubber's secret rules (ARCH27 RF10, K11-1): the why of a node.toml
/// that was not changed comes from init and toml, and the answer reaches azctl, the AzCtl GUI and
/// their logs. The operator's addresses in it stay (a firewall range is what the error is about).
fn admin_error(e: &AdminError) -> Response<Full<Bytes>> {
    let status = match e {
        AdminError::BadRequest(_) => StatusCode::BAD_REQUEST,
        AdminError::CannotPersist(_) => StatusCode::CONFLICT,
    };
    let body = azlin_proto::admin_doc::AdminRefusal {
        error: azlin_proto::scrub::scrub_secrets(&e.to_string()),
    };
    reply(status, json!(body).to_string(), "application/json")
}

/// A POST body as its typed request (ARCH28 RF27, REVIEW28 X-AR2-A6): the types are in
/// `azlin_proto::admin_doc`, shared with azctl. A body that does not parse - not JSON, not a JSON
/// object (serde reads a struct from an array too: `[null]` was `{"vswitch": null}`,
/// X-DELTA-NODE-DATA-17), the wrong shape, a key of the wrong type, a required one missing - is a 400
/// with serde's words scrubbed, never "the defaults": `{"bucket": 5}` was the bucket "" and an empty
/// `early` before. A key this release does not know is tolerated (a newer azctl may send one;
/// `deny_unknown_fields` is for the tests and `strict-docs` builds only).
fn request<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, AdminError> {
    azlin_proto::admin_doc::parse_object(body)
        .map_err(|e| AdminError::BadRequest(azlin_proto::scrub::serde_message(&e.to_string())))
}

/// `POST /admin/cold-export`'s body: no body at all is `{}` (every field of the request has its
/// default; a plain `curl -X POST` exports what is due), anything else is the typed request.
fn cold_export_request(
    body: &[u8],
) -> Result<azlin_proto::admin_doc::ColdExportRequest, AdminError> {
    if body.is_empty() {
        return Ok(azlin_proto::admin_doc::ColdExportRequest::default());
    }
    request(body)
}

/// What `GET /admin/events` shows: the events the node has not reported to Turso yet - the ones
/// the heartbeat already moved into its queue (`queued`, oldest first) and the ones still in the
/// log's and the status events' buffers (`buffered`) - scrubbed like the copies that go to
/// `node_events`: the admin port is reachable from wherever admin_from allows, so it serves nothing
/// of a customer either. The caller passes copies; this takes nothing from anywhere.
fn events_view_of(
    queued: Vec<QueuedEvent>,
    buffered: Vec<crate::util::logging::Event>,
) -> Vec<NodeEventDoc> {
    let scrub = |m: &str| crate::util::logging::EVENT_SCRUB.scrub(m);
    let waiting = queued.into_iter().map(|q| NodeEventDoc {
        at: UnixSecs::new(q.at),
        level: q.level,
        kind: q.kind,
        message: scrub(&q.message),
    });
    let fresh = buffered.into_iter().map(|e| NodeEventDoc {
        at: UnixSecs::new(e.at),
        level: e.level.to_string(),
        kind: e.kind,
        message: scrub(&e.message),
    });
    waiting.chain(fresh).collect()
}

/// The object an `/admin/offsite/repair` or `/locate` request names: `bucket` and `key`, both
/// required and neither empty (`{"error": "bucket and key"}` was the answer to an empty one and
/// stays; a missing one, one of another type and a body that is not JSON were "empty" before).
fn key_request(body: &[u8]) -> Result<KeyRequest, AdminError> {
    let r: KeyRequest = request(body)?;
    if r.bucket.is_empty() || r.key.is_empty() {
        return Err(AdminError::BadRequest("bucket and key".into()));
    }
    Ok(r)
}

/// The body of `POST /admin/admin-token` for a caller whose token is expired or lost: a renewal
/// the token master signed (`{"sha256", "renewal": {"at", "sig"}}`). None for any other body - a
/// rotation (`{"sha256"}` alone), text, a renewal of another shape: such a caller has shown no
/// credentials, and the answer is the 401 that tells azctl to renew, never a 400 that explains the
/// shape of a renewal to a stranger.
fn renewal_request(body: &[u8]) -> Option<RenewRequest> {
    request(body).ok()
}

/// The largest image push: the kernel at its cap and its evidence.
const IMAGE_PUSH_MAX: usize = super::upgrade::KERNEL_MAX + 8 * 1024 * 1024;
/// How long a pushed image may take to arrive.
const IMAGE_PUSH_SECS: u64 = 600;

/// The parts of `POST /admin/image`'s body: its JSON line as the typed head
/// ([`azlin_proto::admin_doc::ImagePushHead`]), the approver lists as the chain walk takes them, and
/// the kernel's bytes after the line. A body with no line, or a line that is not the head, is a 400
/// (a key of the wrong type was an empty string, a missing `version` an image of no version).
fn image_push_parts(
    body: &[u8],
) -> Result<
    (
        azlin_proto::admin_doc::ImagePushHead,
        Vec<azlin_proto::approval::ListRow>,
        Vec<u8>,
    ),
    AdminError,
> {
    let at = body
        .iter()
        .position(|b| *b == b'\n')
        .ok_or_else(|| AdminError::BadRequest("a JSON line, then the kernel".into()))?;
    let (head, kernel) = body.split_at(at);
    let kernel = kernel.get(1..).unwrap_or_default().to_vec();
    let head: azlin_proto::admin_doc::ImagePushHead = request(head)?;
    let lists = head
        .approvers
        .iter()
        .map(|l| azlin_proto::approval::ListRow {
            seq: l.seq,
            doc: l.doc.clone(),
            sigs: l.sigs.clone(),
        })
        .collect();
    Ok((head, lists, kernel))
}

/// `POST /admin/image` (`azctl image push`, a fix during a control-plane outage): a JSON line
/// `{"image_slug","version","manifest","sigs":[..],"approvals":[..],"approvers":[{"seq","doc","sigs"}]}`,
/// then the kernel's bytes. The node runs the checks it runs on an image from the control database
/// (1-7, the kernel against the manifest), behind the same gate, then drains and hands over.
async fn image_push(node: Arc<Node>, body: &[u8]) -> Result<String, AdminError> {
    let bad = |why: String| AdminError::BadRequest(why);
    let (head, lists, kernel) = image_push_parts(body)?;
    let version = head.version.clone();
    // One preparation per node, taken BEFORE the first gate and held to the end (REVIEW28 B2-12):
    // two pushes to one node no longer stage into /run/azlin/next together, and a node that is
    // preparing already (a push, or the upgrade loop's own) is not told to prepare again. The
    // peers see this node not ready from here on, so two nodes that push at once back off.
    let preparing = Preparing::begin(&node).map_err(|why| bad(why.into()))?;
    super::upgrade::gate(&node)
        .await
        .map_err(|e| bad(format!("the upgrade gate is closed: {e}")))?;
    let plan = super::upgrade::stage(
        &node,
        &version,
        &head.image_slug,
        head.manifest.as_bytes(),
        &head.sigs,
        &head.approvals,
        &lists,
        Some(kernel),
    )
    .await
    .map_err(bad)?;
    // The gate again, after the jitter, as the upgrade loop does: a peer that prepared at the same
    // time is not ready either, so both back off. The gate was checked once before any node had
    // taken the flag, and two pushes that started together both passed it.
    let mut r = [0u8; 8];
    azlin_proto::random_bytes(&mut r);
    tokio::time::sleep(super::upgrade::jitter(r)).await;
    super::upgrade::gate(&node).await.map_err(|e| {
        bad(format!(
            "the upgrade gate closed while the image was staged ({e}); push again"
        ))
    })?;
    // as an upgrade from the control database: in maintenance for the reboot where the map needs it
    let flagged = super::upgrade::enter_maintenance(&node)
        .await
        .map_err(bad)?;
    super::status::status_event(
        azlin_proto::events::EventKind::Upgrade,
        format!("{version} pushed to the admin port: verified, draining and handing over"),
    );
    tokio::spawn(async move {
        // the preparation ends with the hand-over, wherever it ends
        let _preparing = preparing;
        super::upgrade::drain(&node).await;
        let r = super::upgrade::apply(&node, plan).await;
        if let Err(e) = r {
            if flagged {
                super::upgrade::leave_maintenance(&node).await;
            }
            node.draining.store(false, Ordering::Relaxed);
            crate::event!(
                log::Level::Error,
                "upgrade",
                "the pushed image did not hand over: {e}"
            );
        }
    });
    Ok(version)
}

/// Whether this node may begin preparing an upgrade: the flag is taken by one compare-and-set,
/// so of two pushes (or a push and the upgrade loop) one wins and the other is told so
/// (REVIEW28 B2-12: the flag was stored after the gate, and both passed it).
fn begin_preparing(flag: &std::sync::atomic::AtomicBool) -> Result<(), &'static str> {
    flag.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .map(|_| ())
        .map_err(|_| {
            "this node is preparing an upgrade already: wait for it, or `azctl status` shows it"
        })
}

/// A node preparing an upgrade (`Node::preparing`: its peers see it not ready): begun by
/// [`begin_preparing`], ended when this is dropped - on a refused gate, a failed staging, an early
/// `?`, a panic, or when the hand-over's task is done.
struct Preparing(Arc<Node>);

impl Preparing {
    fn begin(node: &Arc<Node>) -> Result<Preparing, &'static str> {
        begin_preparing(&node.preparing)?;
        Ok(Preparing(node.clone()))
    }
}

impl Drop for Preparing {
    fn drop(&mut self) {
        self.0.preparing.store(false, Ordering::SeqCst);
    }
}

/// What `POST /admin/allow-downgrade` asks for: the version and the permission, trimmed, read as
/// [`azlin_proto::admin_doc::AllowDowngradeRequest`]. The version must be an ordered release
/// version. init stages a kernel below its floor only with the permission, so it is checked
/// further by the caller and the operator hears at once when it is not one the image trusts;
/// a permission for another version is told apart here from one no trusted key signed (the
/// rollback drill checks each refusal by its reason).
fn downgrade_asked(body: &[u8]) -> Result<(String, String), AdminError> {
    let req: azlin_proto::admin_doc::AllowDowngradeRequest = request(body)?;
    let version = req.version.trim().to_string();
    if azlin_proto::release::version_key(&version).is_none() {
        let why = "version: an ordered release version (v1, v1.2, v1.2.3)";
        return Err(AdminError::BadRequest(why.into()));
    }
    let permission = req.permission.trim().to_string();
    let named = permission.split_whitespace().nth(2).unwrap_or_default();
    if permission.starts_with("azlin-downgrade-v1 ") && !named.is_empty() && named != version {
        let why = format!("permission: it is for {named}, not for {version}");
        return Err(AdminError::BadRequest(why));
    }
    Ok((version, permission))
}

/// `POST /admin/allow-downgrade {"version": "v1", "permission": "azlin-downgrade-v1 ..."}`
/// (`azctl rollback --permission`): the node may go to this one
/// version below its release floor. The permission is kept in its state home until the node
/// runs that version.
pub(super) fn allow_downgrade(node: &Node, body: &[u8]) -> Result<String, AdminError> {
    let (version, permission) = downgrade_asked(body)?;
    let keys = super::upgrade::trusted_release_keys(&node.cfg.dev.release_pubkeys);
    if let Err(e) = azlin_proto::release::verify_downgrade(&keys, &version, &permission) {
        let why = format!(
            "permission: a downgrade permission a trusted release key signed for {version} \
             (`azctl release allow-downgrade {version}`): {e}"
        );
        return Err(AdminError::BadRequest(why));
    }
    let mut floor = node.floor.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(why) = floor.unreadable.take() {
        // The operator's signed permission replaces a floor file that did not read: from here on
        // it holds what runs and this permission.
        log::warn!(target: "azlin::upgrade", "the operator replaces the unreadable release floor ({why})");
        *floor = super::release_floor::Floor::default();
        floor.ran(&node.release);
    }
    floor.allow(&version, &permission);
    floor
        .save(&node.floor_path)
        .map_err(|e| AdminError::CannotPersist(e.to_string()))?;
    log::warn!(target: "azlin::upgrade", "the operator allows a downgrade to {version}");
    Ok(version)
}

/// The anchors `POST /admin/master-keys` asks the node to trust, read as
/// [`azlin_proto::admin_doc::MasterKeysRequest`]: at least one, every one a `g<N>:<base64 public
/// key>` (a number or a null among them was dropped before, and the rest taken).
fn master_keys_asked(body: &[u8]) -> Result<Vec<Pin>, AdminError> {
    let req: azlin_proto::admin_doc::MasterKeysRequest = request(body)?;
    if req.keys.is_empty() {
        let why = "keys: at least one g<N>:<base64 public key>";
        return Err(AdminError::BadRequest(why.into()));
    }
    req.keys
        .iter()
        .map(|k| Pin::parse_anchor(k))
        .collect::<Result<Vec<_>, _>>()
        .map_err(AdminError::BadRequest)
}

/// `POST /admin/master-keys {"keys": ["g<N>:<public key>"]}`: the token-master anchors are stored
/// in node.toml first, and only then replace what the node trusts.
async fn master_keys(node: &Node, body: &[u8]) -> Result<Vec<u32>, AdminError> {
    let pins = master_keys_asked(body)?;
    let req = ConfigRequest {
        id: admin::request_id(),
        master_keys: Some(pins.iter().map(Pin::anchor).collect()),
        ..Default::default()
    };
    admin::persist(&node.admin.persist, &req).await?;
    let gens: Vec<u32> = pins.iter().map(|p| p.gen).collect();
    node.control.set_anchors(pins);
    log::warn!(target: "azlin::master_trust", "anchored to token-master generations {gens:?}");
    Ok(gens)
}

/// The largest admin request body. The biggest legitimate one is `POST /admin/master-keys` with a
/// few keys of about 50 bytes each; the cap keeps a client from making the node hold megabytes.
pub const ADMIN_BODY_MAX: usize = 64 * 1024;
/// How long an admin request's body may take to arrive; after it the answer is 408.
const ADMIN_BODY_SECS: u64 = 10;
/// How long a client may take to send a request's head; after it the connection is closed.
const ADMIN_HEADER_SECS: u64 = 10;
/// Admin connections at once. The operator's azctl holds a few; past it a new one is closed.
const MAX_ADMIN_CONNECTIONS: usize = 64;

/// Reads an admin request's body: at most [`ADMIN_BODY_MAX`] bytes (413 past it), all of it
/// within `limit` (408 after), so a slow trickle cannot hold the connection.
pub async fn admin_body<B>(body: B, limit: Duration) -> Result<Bytes, (StatusCode, String)>
where
    B: http_body::Body<Data = Bytes> + Unpin,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    match tokio::time::timeout(limit, super::cluster::collect_capped(body, ADMIN_BODY_MAX)).await {
        Ok(Ok(b)) => Ok(b),
        Ok(Err(e)) => Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("{e}: an admin request's body is at most {ADMIN_BODY_MAX} bytes"),
        )),
        Err(_) => Err((
            StatusCode::REQUEST_TIMEOUT,
            format!("the body did not arrive within {} s", limit.as_secs_f32()),
        )),
    }
}

/// A request's body, read within the admin port's limits: at most [`ADMIN_BODY_MAX`] bytes (413 past
/// it), all of it within [`ADMIN_BODY_SECS`] (408 after); else the status and the words
/// ([`refused_body`] makes the response). What `route` and `renewal` read their body with, on the
/// body hyper hands them (`Incoming`).
async fn read_body(req: Request<Incoming>) -> Result<Bytes, (StatusCode, String)> {
    let limit = Duration::from_secs(ADMIN_BODY_SECS);
    admin_body(req.into_body(), limit).await
}

/// The response for a body [`read_body`] refused.
fn refused_body((status, why): (StatusCode, String)) -> Response<Full<Bytes>> {
    reply(status, format!("{why}\n"), "text/plain")
}

/// One admin connection after its TLS handshake: HTTP/1 over the stream, a request's head within
/// `head`, else the connection is closed, a peer that takes nothing for
/// [`super::datapath::GET_SEND_DEADLINE`] is cut off, a request that panics answers [`panicked`]
/// (all of it in [`serve_conn`], the one place the node's listeners build their server).
/// [`serve`] and the waiting server both end here, so what the head timeout does is one thing,
/// and one test shows it (REVIEW28 B2-TS3: the test built a server of its own, and nothing showed
/// that either server used the timeout).
async fn admin_connection<S>(
    tls: tokio_rustls::server::TlsStream<tokio::net::TcpStream>,
    svc: S,
    head: Duration,
) -> Result<(), crate::util::serve::BoxError>
where
    S: hyper::service::Service<Request<Incoming>, Response = Response<Full<Bytes>>>
        + Send
        + 'static,
    S::Future: Send + 'static,
    S::Error: Into<crate::util::serve::BoxError> + Send + 'static,
{
    let limits = crate::util::serve::ConnLimits::http1(head, super::datapath::GET_SEND_DEADLINE);
    crate::util::serve::serve_conn(tls, svc, panicked, limits).await
}

fn reply(status: StatusCode, body: String, content_type: &str) -> Response<Full<Bytes>> {
    let mut r = Response::new(Full::new(Bytes::from(body)));
    *r.status_mut() = status;
    if let Ok(v) = http::HeaderValue::from_str(content_type) {
        r.headers_mut().insert(http::header::CONTENT_TYPE, v);
    }
    r
}

/// A disk request's answer: its JSON, or its status and reason.
fn disk_answer<T: serde::Serialize>(r: Result<T, (u16, String)>) -> Response<Full<Bytes>> {
    match r {
        Ok(v) => reply(StatusCode::OK, json!(v).to_string(), "application/json"),
        Err((code, why)) => reply(
            StatusCode::from_u16(code).unwrap_or(StatusCode::BAD_REQUEST),
            format!("{why}\n"),
            "text/plain",
        ),
    }
}

/// One admin request: `/health` to anyone, `/admin/*` with the admin token in its lifetime
/// (ENTERPRISE27 B01). Every accepted answer says when the token started and ends, so azctl renews
/// it in time; an expired or lost one is renewed only with the token master's signature.
async fn handle(
    node: Arc<Node>,
    peer: std::net::SocketAddr,
    req: Request<Incoming>,
) -> Response<Full<Bytes>> {
    let path = req.uri().path().to_string();
    let method = req.method().clone();
    let which = Route::parse(method.as_str(), &path);
    if path == "/health" {
        let (ready, reason) = node.is_ready();
        return reply(
            if ready {
                StatusCode::OK
            } else {
                StatusCode::SERVICE_UNAVAILABLE
            },
            format!("{reason}\n"),
            "text/plain",
        );
    }
    if !path.starts_with(azlin_proto::admin_doc::Route::PREFIX) {
        return reply(StatusCode::NOT_FOUND, "not found\n".into(), "text/plain");
    }
    let bearer = bearer_of(&req).is_some();
    let (set_at, expires_at) = match node.admin.check(bearer_of(&req), now()) {
        admin::Check::Allowed { set_at, expires_at } => (set_at, expires_at),
        refused if which == Some(Route::AdminToken) => {
            // an expired or lost token: a renewal the token master signed, or nothing
            return renewal(&node, peer, refused, bearer, req).await;
        }
        refused => return refuse(peer, refused, bearer),
    };
    let mut resp = route(node, peer, which, &method, &path, req).await;
    use azlin_proto::admin_token::{HEADER_EXPIRES_AT, HEADER_SET_AT};
    let headers = resp.headers_mut();
    headers.insert(HEADER_SET_AT, hyper::header::HeaderValue::from(set_at));
    headers.insert(
        HEADER_EXPIRES_AT,
        hyper::header::HeaderValue::from(expires_at),
    );
    resp
}

/// The 401 for a request whose token is missing, wrong or expired, logged as an `admin_login`
/// event (n26: the first at once, then a count once a minute).
fn refuse(peer: std::net::SocketAddr, check: admin::Check, bearer: bool) -> Response<Full<Bytes>> {
    use azlin_proto::admin_token::Refusal;
    // the header's word is the refusal's own ([`Refusal::state`]), the one `admin_token::refusal`
    // reads back at azctl (X-DELTA-NODE-DATA-21)
    let (why, refusal, body) = match check {
        admin::Check::Expired => (
            "an expired token",
            Refusal::Expired,
            "admin token expired: azctl renews it through the token master\n",
        ),
        admin::Check::NotConfigured => (
            "a token, while the node has none configured",
            Refusal::Wrong,
            "admin token required\n",
        ),
        _ if bearer => ("a wrong token", Refusal::Wrong, "admin token required\n"),
        _ => ("no token", Refusal::Wrong, "admin token required\n"),
    };
    if let Some(line) = LOGIN_REFUSALS.refused(now(), &peer.to_string(), why) {
        log::warn!(target: "azlin::admin_login", "{line}");
    }
    let mut resp = reply(StatusCode::UNAUTHORIZED, body.into(), "text/plain");
    resp.headers_mut().insert(
        azlin_proto::admin_token::HEADER_STATE,
        hyper::header::HeaderValue::from_static(refusal.state()),
    );
    resp
}

/// `POST /admin/admin-token` without a valid token: a renewal signed by the token master
/// (`{"sha256": .., "renewal": {"at": .., "sig": ..}}`, [`admin::AdminToken::renew`]), or the
/// refusal.
async fn renewal(
    node: &Node,
    peer: std::net::SocketAddr,
    check: admin::Check,
    bearer: bool,
    req: Request<Incoming>,
) -> Response<Full<Bytes>> {
    let body = match read_body(req).await {
        Ok(b) => b,
        Err(refused) => return refused_body(refused),
    };
    // a body that is no renewal (a rotation with a token that expired, text, a renewal of another
    // shape) is a request with no credentials: the 401 that tells azctl to renew
    let Some(RenewRequest { renewal, sha256 }) = renewal_request(&body) else {
        return refuse(peer, check, bearer);
    };
    let st = node.control.get();
    match node
        .admin
        .renew(
            &sha256,
            &renewal,
            node.node_id,
            &st.trust,
            st.overlap,
            now(),
        )
        .await
    {
        Ok(()) => {
            log::warn!(target: "azlin::admin_token", "the admin token was renewed with the token master's signature (from {peer})");
            let body = json!({ "rotated": true, "renewed": true }).to_string();
            reply(StatusCode::OK, body, "application/json")
        }
        Err(AdminError::BadRequest(why)) => {
            if let Some(line) =
                LOGIN_REFUSALS.refused(now(), &peer.to_string(), "a renewal the node refused")
            {
                log::warn!(target: "azlin::admin_login", "{line}");
            }
            let body = json!({ "error": why }).to_string();
            reply(StatusCode::FORBIDDEN, body, "application/json")
        }
        Err(e) => admin_error(&e),
    }
}

/// The admin endpoints, for a request whose token was accepted: the body is read (a pushed image
/// with limits of its own), then the route the table of [`Route`] names is answered by
/// [`dispatch`].
async fn route(
    node: Arc<Node>,
    peer: std::net::SocketAddr,
    which: Option<Route>,
    method: &hyper::Method,
    path: &str,
    req: Request<Incoming>,
) -> Response<Full<Bytes>> {
    let body = match which {
        Some(Route::Image) => image_body(req).await,
        _ => read_body(req).await,
    };
    match body {
        Ok(body) => dispatch(node, peer, which, method.as_str(), path, body).await,
        Err(refused) => refused_body(refused),
    }
}

/// The body of `POST /admin/image` (`azctl image push`, a fix during a control-plane outage): its
/// own, larger limits - [`IMAGE_PUSH_MAX`] bytes (413 past it), all of it within [`IMAGE_PUSH_SECS`]
/// (408 after); else the status and the words ([`refused_body`] makes the response).
async fn image_body(req: Request<Incoming>) -> Result<Bytes, (StatusCode, String)> {
    let limit = Duration::from_secs(IMAGE_PUSH_SECS);
    match tokio::time::timeout(
        limit,
        super::cluster::collect_capped(req.into_body(), IMAGE_PUSH_MAX),
    )
    .await
    {
        Ok(Ok(b)) => Ok(b),
        Ok(Err(e)) => {
            let why = format!("{e}: a pushed image is at most {IMAGE_PUSH_MAX} bytes");
            Err((StatusCode::PAYLOAD_TOO_LARGE, why))
        }
        Err(_) => {
            let why = format!("the image did not arrive within {} s", limit.as_secs());
            Err((StatusCode::REQUEST_TIMEOUT, why))
        }
    }
}

/// The placement groups' routes (`/admin/pg/..`): their handler answers, and refuses what it does
/// not know.
async fn pg_answer(
    node: &Arc<Node>,
    method: &str,
    path: &str,
    body: &[u8],
) -> Response<Full<Bytes>> {
    let (status, body) = super::pg::admin::handle(node, method, path, body).await;
    reply(status, body, "application/json")
}

/// The answer of one admin route, for the body that was read. The match is over every route of the
/// table with no wildcard for a known one: a route added to [`Route`] needs its arm here or this
/// does not compile (ARCH28 RF27 step 8). `None` is a path the table does not know.
async fn dispatch(
    node: Arc<Node>,
    peer: std::net::SocketAddr,
    which: Option<Route>,
    method: &str,
    path: &str,
    body: Bytes,
) -> Response<Full<Bytes>> {
    match which {
        Some(Route::Status) => {
            // each disk's live shards, counted from its index for `store_v1.disks[].shards`
            if let Some(p) = node.placed.get() {
                p.shards.store.count_shards().await;
            }
            reply(
                StatusCode::OK,
                json!(admin_status(&node).await).to_string(),
                "application/json",
            )
        }
        Some(Route::Logs) => reply(StatusCode::OK, crate::util::logging::ring(), "text/plain"),
        Some(Route::AdminToken) => {
            let AdminTokenRequest { sha256 } = match request(&body) {
                Ok(r) => r,
                Err(e) => return admin_error(&e),
            };
            match node.admin.rotate(&sha256).await {
                Ok(()) => {
                    log::warn!(target: "azlin::admin_token", "the admin token was rotated");
                    let body = json!({ "rotated": true }).to_string();
                    reply(StatusCode::OK, body, "application/json")
                }
                Err(e) => admin_error(&e),
            }
        }
        // the caller's address: a list that would close the admin port to it is refused unless the
        // body says lock_out (REVIEW28 C2-7)
        Some(Route::Firewall) => {
            match super::netops::set_firewall_from(&node, Some(peer.ip()), &body).await {
                Ok(v) => reply(StatusCode::OK, v.to_string(), "application/json"),
                Err(e) => admin_error(&e),
            }
        }
        Some(Route::Vswitch) => match super::netops::set_vswitch(&node, &body).await {
            Ok(v) => reply(StatusCode::OK, v.to_string(), "application/json"),
            Err(e) => admin_error(&e),
        },
        Some(Route::MasterKeys) => match master_keys(&node, &body).await {
            Ok(gens) => {
                let body = json!({ "anchored": gens }).to_string();
                reply(StatusCode::OK, body, "application/json")
            }
            Err(e) => admin_error(&e),
        },
        // M10: a Turso token the operator signed, for a node whose own is refused
        Some(Route::ControlToken) => match super::node_token::give(&node, &body).await {
            Ok(until) => reply(
                StatusCode::OK,
                json!(azlin_proto::admin_doc::ControlTokenAnswer {
                    in_use: true,
                    until,
                })
                .to_string(),
                "application/json",
            ),
            Err(e) => admin_error(&e),
        },
        Some(Route::AllowDowngrade) => match allow_downgrade(&node, &body) {
            Ok(v) => {
                let body = json!({ "allowed": v }).to_string();
                reply(StatusCode::OK, body, "application/json")
            }
            Err(e) => admin_error(&e),
        },
        Some(Route::Drain) => {
            node.draining.store(true, Ordering::Relaxed);
            reply(StatusCode::OK, "draining\n".into(), "text/plain")
        }
        Some(Route::Disks) => reply(
            StatusCode::OK,
            json!(node.disks.snapshot(&node)).to_string(),
            "application/json",
        ),
        Some(Route::DisksEvacuate) => {
            let EvacuateRequest { label } = match request(&body) {
                Ok(r) => r,
                Err(e) => return admin_error(&e),
            };
            match super::disks::evacuate(node.clone(), label.clone()) {
                Ok(()) => reply(
                    StatusCode::OK,
                    format!("evacuating {label}\n"),
                    "text/plain",
                ),
                Err(e) => reply(StatusCode::BAD_REQUEST, format!("{e}\n"), "text/plain"),
            }
        }
        Some(Route::DisksRebalance) => match super::disks::rebalance(node.clone()) {
            Ok(()) => reply(StatusCode::OK, "rebalancing\n".into(), "text/plain"),
            Err(e) => reply(StatusCode::BAD_REQUEST, format!("{e}\n"), "text/plain"),
        },
        Some(Route::DisksLife) => reply(
            StatusCode::OK,
            json!(super::disklife::status(&node)).to_string(),
            "application/json",
        ),
        Some(Route::DisksBurnin) => disk_answer(super::disklife::start_burnin(&node, &body).await),
        Some(Route::DisksBurninAbort) => {
            disk_answer(super::disklife::abort_burnin(&node, &body).await)
        }
        Some(Route::DisksRescan) => match super::disks::rescan(&node).await {
            Ok(found) => reply(
                StatusCode::OK,
                serde_json::json!(found).to_string(),
                "application/json",
            ),
            // another rescan is running and did not end in time
            Err(e) => reply(StatusCode::CONFLICT, format!("{e}\n"), "text/plain"),
        },
        Some(Route::Undrain) => {
            node.draining.store(false, Ordering::Relaxed);
            reply(StatusCode::OK, "serving\n".into(), "text/plain")
        }
        Some(Route::GcNow) => {
            // where this node leads, the retention tick first (sessions past their time end and
            // their chunk ids queue, uploads past theirs are aborted); then a GC pass here at once
            let retention = if node.raft.is_leader().await {
                match super::repair::retention_tick(&node).await {
                    Ok(r) => format!("{r:?}"),
                    Err(e) => format!("the retention tick: {e}"),
                }
            } else {
                "not the leader: its own tick ends the sessions".to_string()
            };
            node.gc.wake.notify_one();
            reply(
                StatusCode::OK,
                serde_json::json!({ "retention": retention, "gc": "a pass now" }).to_string(),
                "application/json",
            )
        }
        Some(Route::Retention) => match super::repair::retention_tick(&node).await {
            Ok(r) => reply(StatusCode::OK, format!("{r:?}\n"), "text/plain"),
            Err(e) => reply(
                StatusCode::SERVICE_UNAVAILABLE,
                format!("{e}\n"),
                "text/plain",
            ),
        },
        Some(Route::PurgeMoved) => {
            // The old copy of a moved bucket, purged through Raft by this block's leader.
            let PurgeMovedRequest { bucket, early } = match request(&body) {
                Ok(r) => r,
                Err(e) => return admin_error(&e),
            };
            if !node.raft.is_leader().await {
                return reply(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "not the leader\n".into(),
                    "text/plain",
                );
            }
            // the rows the purge is judged on are read again first and no older than a purge
            // allows (LANE-N1-1: the handler read the state of the last poll, whatever its age,
            // and only `purge_bucket` refreshed it, after the decision)
            let st = match super::destroy_input(&*node).await {
                Ok(st) => st,
                Err(why) => {
                    return reply(
                        StatusCode::SERVICE_UNAVAILABLE,
                        format!("purging {bucket}: {why}; tried again\n"),
                        "text/plain",
                    )
                }
            };
            let switched = st
                .config(&format!("bucket_move:{bucket}"))
                .and_then(azlin_proto::control::parse_bucket_move)
                .map(|(_, at, _)| at);
            // a knob that does not parse is a sweep still pending: no purge on a doubt
            let sweep_pending = !matches!(st.snap.move_freeze(&bucket), Read::Absent);
            if let Err(why) = purge_moved_allowed(
                st.snap.moved_away(&bucket),
                switched,
                now(),
                early,
                sweep_pending,
            ) {
                return reply(StatusCode::CONFLICT, format!("{why}\n"), "text/plain");
            }
            // in pages once every node reads them (K7-2)
            match super::repair::purge_bucket(&node, &bucket, now()).await {
                Ok((objects, bytes)) => {
                    status_event(
                        azlin_proto::events::EventKind::BucketMove,
                        format!("purged the moved-away copy of {bucket}: {objects} versions, {bytes} bytes"),
                    );
                    let body =
                        json!({"bucket": bucket, "objects": objects, "bytes": bytes}).to_string();
                    reply(StatusCode::OK, body, "application/json")
                }
                Err(e @ super::NodeError::Internal(_)) => reply(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("{e}\n"),
                    "text/plain",
                ),
                Err(e) => reply(
                    StatusCode::SERVICE_UNAVAILABLE,
                    format!("{e}\n"),
                    "text/plain",
                ),
            }
        }
        Some(Route::PurgeArchived) => {
            // The live copy of a locked bucket whose files an operator exported to offline
            // storage and read back there, purged through Raft by this block's leader. The
            // archive holds every object: a move, not a deletion.
            let PurgeArchivedRequest { bucket } = match request(&body) {
                Ok(r) => r,
                Err(e) => return admin_error(&e),
            };
            if !node.raft.is_leader().await {
                return reply(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "not the leader\n".into(),
                    "text/plain",
                );
            }
            let st = match super::destroy_input(&*node).await {
                Ok(st) => st,
                Err(why) => {
                    return reply(
                        StatusCode::SERVICE_UNAVAILABLE,
                        format!("purging {bucket}: {why}; tried again\n"),
                        "text/plain",
                    )
                }
            };
            let knob = st.config(&azlin_proto::control::bucket_archive_key(&bucket));
            if let Err(why) = purge_archived_allowed(st.bucket(&bucket), knob, UnixSecs::new(now()))
            {
                return reply(StatusCode::CONFLICT, format!("{why}\n"), "text/plain");
            }
            // in pages once every node reads them (K7-2)
            match super::repair::purge_bucket(&node, &bucket, now()).await {
                Ok((objects, bytes)) => {
                    status_event(
                        azlin_proto::events::EventKind::BucketArchive,
                        format!("dropped the live copy of {bucket}, its files on offline storage: {objects} versions, {bytes} bytes"),
                    );
                    let body =
                        json!({"bucket": bucket, "objects": objects, "bytes": bytes}).to_string();
                    reply(StatusCode::OK, body, "application/json")
                }
                Err(e @ super::NodeError::Internal(_)) => reply(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("{e}\n"),
                    "text/plain",
                ),
                Err(e) => reply(
                    StatusCode::SERVICE_UNAVAILABLE,
                    format!("{e}\n"),
                    "text/plain",
                ),
            }
        }
        Some(Route::Image) => match image_push(node.clone(), &body).await {
            Ok(version) => reply(
                StatusCode::OK,
                json!({ "staged": version }).to_string(),
                "application/json",
            ),
            Err(e) => admin_error(&e),
        },
        Some(
            Route::PgStatus
            | Route::PgCheck
            | Route::PgLocate
            | Route::PgDisk
            | Route::PgObject
            | Route::PgRepair
            | Route::PgScrub
            | Route::PgCompact
            | Route::PgIndex,
        ) => pg_answer(&node, method, path, &body).await,
        // a path under the placement groups' prefix the table does not know: their handler refuses
        // it in its own words
        None if path.starts_with(Route::PG_PREFIX) => pg_answer(&node, method, path, &body).await,
        Some(Route::RepairNow) => {
            node.repair.kick.notify_one();
            reply(StatusCode::OK, "ok\n".into(), "text/plain")
        }
        Some(Route::Audit) => {
            // A slot audit pass now. `/admin/status` `audit.passes` counts it when it ends.
            node.repair.audit.requested.store(true, Ordering::Relaxed);
            node.repair.audit.kick.notify_one();
            reply(StatusCode::OK, "audit requested\n".into(), "text/plain")
        }
        Some(Route::Compact) => {
            let raw_secs = if node.control.test_hooks() {
                azlin_proto::admin_doc::parse_object::<azlin_proto::admin_doc::CompactRequest>(
                    &body,
                )
                .ok()
                .and_then(|r| r.raw_secs)
            } else {
                None
            };
            if !node.raft.is_leader().await {
                return reply(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "not the leader\n".into(),
                    "text/plain",
                );
            }
            // one pass at a time: the daily loop may be running it (REVIEW28 B3-9)
            let run = match node.jobs.begin(super::compaction::ROWS, "an admin call") {
                Ok(run) => run,
                Err(held) => {
                    return reply(
                        StatusCode::CONFLICT,
                        format!("the rows' compaction is running already ({})\n", held.who),
                        "text/plain",
                    );
                }
            };
            match super::compaction::compact(&node, raw_secs, &run).await {
                Ok(o) => reply(
                    StatusCode::OK,
                    serde_json::to_string(&o).unwrap_or_default(),
                    "application/json",
                ),
                Err(e) => reply(
                    StatusCode::SERVICE_UNAVAILABLE,
                    format!("{e}\n"),
                    "text/plain",
                ),
            }
        }
        Some(Route::RemoteReconcile) => {
            if !node.raft.is_leader().await {
                return reply(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "not the leader\n".into(),
                    "text/plain",
                );
            }
            match super::remote::reconcile(&node).await {
                Ok((seen, deleted)) => reply(
                    StatusCode::OK,
                    json!(azlin_proto::admin_doc::RemoteReconcile { seen, deleted }).to_string(),
                    "application/json",
                ),
                Err(e) => reply(
                    StatusCode::SERVICE_UNAVAILABLE,
                    format!("{e}\n"),
                    "text/plain",
                ),
            }
        }
        Some(Route::ColdExport) => {
            if !node.raft.is_leader().await {
                return reply(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "not the leader\n".into(),
                    "text/plain",
                );
            }
            let ColdExportRequest { all } = match cold_export_request(&body) {
                Ok(r) => r,
                Err(e) => return admin_error(&e),
            };
            match super::coldexport::export(&node, all).await {
                Ok(o) => reply(
                    StatusCode::OK,
                    serde_json::to_string(&o).unwrap_or_default(),
                    "application/json",
                ),
                Err(e) => reply(
                    StatusCode::SERVICE_UNAVAILABLE,
                    format!("{e}\n"),
                    "text/plain",
                ),
            }
        }
        Some(Route::Offsite) => reply(
            StatusCode::OK,
            json!(super::offsite::status(&node).await).to_string(),
            "application/json",
        ),
        Some(Route::OffsiteRepair) => {
            let KeyRequest { bucket, key } = match key_request(&body) {
                Ok(r) => r,
                Err(e) => return admin_error(&e),
            };
            match super::offsite::repair_object(&node, &bucket, &key).await {
                Ok(v) => reply(StatusCode::OK, v.to_string(), "application/json"),
                Err(e) => reply(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    json!({ "error": e }).to_string(),
                    "application/json",
                ),
            }
        }
        Some(Route::OffsiteLocate) => {
            let KeyRequest { bucket, key } = match key_request(&body) {
                Ok(r) => r,
                Err(e) => return admin_error(&e),
            };
            match super::offsite::locate_object(&node, &bucket, &key).await {
                Ok(v) => reply(StatusCode::OK, json!(v).to_string(), "application/json"),
                Err(e) => reply(
                    StatusCode::NOT_FOUND,
                    json!({ "error": e }).to_string(),
                    "application/json",
                ),
            }
        }
        Some(Route::OffsiteRestore) => {
            if !super::offsite::start_restore(&node) {
                return reply(
                    StatusCode::CONFLICT,
                    json!({ "error": "a restore is running" }).to_string(),
                    "application/json",
                );
            }
            reply(
                StatusCode::ACCEPTED,
                json!({ "started": true }).to_string(),
                "application/json",
            )
        }
        Some(Route::OffsiteBegin) => disk_answer(super::restore::order(&node, &body).await),
        Some(Route::Snapshot) => match node.raft.trigger_snapshot().await {
            Ok(()) => reply(StatusCode::OK, "ok\n".into(), "text/plain"),
            Err(e) => reply(
                StatusCode::SERVICE_UNAVAILABLE,
                format!("{e}\n"),
                "text/plain",
            ),
        },
        // the operator's two orders about an entry of the metadata group that stops this node
        Some(Route::MetaSkip) => {
            let map = node.control.map().map(AsRef::as_ref);
            disk_answer(stops_door::skip(&node.raft, map, now(), &body).await)
        }
        Some(Route::MetaRetry) => disk_answer(stops_door::retry(&node.raft, &body).await),
        Some(Route::Fault) if node.control.test_hooks() => {
            // a field the request does not know is refused: a misspelled fault is an error, not
            // a no-op that lets a scenario pass with nothing injected (ARCH27 K13)
            let v: FaultRequest = match azlin_proto::admin_doc::parse_object(&body) {
                Ok(v) => v,
                Err(e) => return reply(StatusCode::BAD_REQUEST, format!("{e}\n"), "text/plain"),
            };
            // one disk (`disk` + `fault`) or several (`disks`: label -> fault); a disk this node
            // does not have is refused before anything is set
            let mut wanted: Vec<(String, DiskFault)> = v.disks.clone().into_iter().collect();
            match (&v.disk, &v.fault) {
                (Some(disk), fault) => {
                    wanted.push((disk.clone(), fault.clone().unwrap_or_default()))
                }
                (None, Some(_)) => {
                    return reply(
                        StatusCode::BAD_REQUEST,
                        "a fault names its disk (`disk`)\n".into(),
                        "text/plain",
                    )
                }
                (None, None) => {}
            }
            let unknown: Vec<&str> = wanted
                .iter()
                .map(|(d, _)| d.as_str())
                .chain(v.mark_disk_failed.as_deref())
                .filter(|d| !known_disk(&node, d))
                .collect();
            if !unknown.is_empty() {
                return reply(
                    StatusCode::NOT_FOUND,
                    format!("no data disk {}\n", unknown.join(", ")),
                    "text/plain",
                );
            }
            if let Some(arm) = &v.crash_at {
                if !super::store::faults::CRASH_POINTS.contains(&arm.point.as_str()) {
                    return reply(
                        StatusCode::BAD_REQUEST,
                        format!("no crash point {}\n", arm.point),
                        "text/plain",
                    );
                }
            }
            if v.clear {
                node.store.faults.clear();
                node.cluster.blackhole.store(false, Ordering::Relaxed);
                move_clock(&node, node.cfg.dev.clock_offset_secs).await;
                node.control.extra_age.store(0, Ordering::Relaxed);
            }
            if let Some(a) = v.control_age_secs {
                node.control.extra_age.store(a.to_i64(), Ordering::Relaxed);
            }
            if let Some(b) = v.blackhole_peers {
                node.cluster.blackhole.store(b, Ordering::Relaxed);
            }
            for (disk, f) in wanted {
                if f.torn_write.as_ref().map(|t| t.crash).unwrap_or(false) {
                    node.store
                        .faults
                        .abort_on_crash
                        .store(true, Ordering::SeqCst);
                }
                node.store.faults.set(&disk, f)
            }
            if let Some(arm) = v.crash_at.clone() {
                if let Err(e) = node.store.faults.arm_crash(arm) {
                    return reply(StatusCode::BAD_REQUEST, format!("{e}\n"), "text/plain");
                }
                node.store
                    .faults
                    .abort_on_crash
                    .store(true, Ordering::SeqCst);
            }
            if let Some(t) = v.track_unsynced {
                node.store.faults.set_track_unsynced(t);
            }
            // a test that rewrote a disk's fake health file wants it read now: by the hourly
            // SMART report and by the disk monitor
            if v.smart_report_now {
                node.store
                    .faults
                    .smart_report_due
                    .store(true, Ordering::Relaxed);
                node.store
                    .faults
                    .disk_sample_due
                    .store(true, Ordering::Relaxed);
            }
            if let Some(n) = v.corrupt_parity {
                node.store.faults.corrupt_parity.store(n, Ordering::Relaxed);
            }
            if let Some(off) = v.clock_offset {
                move_clock(&node, off).await;
            }
            if let Some(r) = v.refuse_writes {
                node.store.faults.refuse_writes.store(r, Ordering::Relaxed);
            }
            if let Some(d) = v.mark_disk_failed.as_deref() {
                if let Some(disk) = node.store.disk(d) {
                    disk.failed.store(true, Ordering::Relaxed);
                }
                // the same directory as a shard disk of placed storage
                if let Some(svc) = node.shards.get() {
                    if svc.store.mark_failed(d) {
                        node.pg.interrupt();
                    }
                }
            }
            // the power goes right after the next write, before its sync
            if let Some(how) = v.power_cut_at_write.clone() {
                node.store
                    .faults
                    .abort_on_crash
                    .store(true, Ordering::SeqCst);
                node.store.faults.arm_power_cut(how);
            }
            if let Some(how) = &v.power_cut {
                // the power goes: no reply, no shutdown, no goodbye to the peers. What was cut
                // goes to stderr, the node's log file in process mode, for the chaos harness.
                let cuts = node.store.faults.power_cut(how);
                eprintln!(
                    "simulated power cut: {}",
                    serde_json::to_string(&cuts).unwrap_or_default()
                );
                std::process::abort();
            }
            reply(StatusCode::OK, "ok\n".into(), "text/plain")
        }
        Some(Route::Events) => {
            // a GET reads: what the heartbeat has not reported yet, taken by nobody here
            // (REVIEW28 B2-5)
            let docs = events_view_of(
                pending().peek(),
                crate::util::logging::peek_events()
                    .into_iter()
                    .chain(peek_status_events())
                    .collect(),
            );
            reply(
                StatusCode::OK,
                serde_json::to_string(&docs).unwrap_or_default(),
                "application/json",
            )
        }
        // the fault hooks of a node that has none, and a path the table does not know
        Some(Route::Fault) | None => reply(
            StatusCode::NOT_FOUND,
            "no such admin endpoint\n".into(),
            "text/plain",
        ),
    }
}

/// The admin port's TLS handshake, within [`ADMIN_HEADER_SECS`]: the port speaks TLS only (B01),
/// so a plain HTTP request (and the token in it) is never answered.
async fn admin_tls(
    acceptor: &tokio_rustls::TlsAcceptor,
    stream: tokio::net::TcpStream,
) -> Option<tokio_rustls::server::TlsStream<tokio::net::TcpStream>> {
    let limit = Duration::from_secs(ADMIN_HEADER_SECS);
    match crate::util::serve::tls_accept(acceptor, stream, limit).await {
        Ok(tls) => Some(tls),
        Err(e) => {
            log::debug!("admin tls handshake: {e}");
            None
        }
    }
}

/// Where the start of the node is: the step it is at, since when, and when it last said it was
/// getting somewhere, on a monotonic clock. The admin port says the step while the node starts (the
/// 503 body, `/admin/status` `reason`), and the start's budget judges it: a step that goes
/// [`start_step_overdue`] without progress ends the process (REVIEW28 B7-2, X-DELTA-NODE-INIT-2).
pub struct StartSteps {
    current: Mutex<Option<Running>>,
}

/// The step a start is at ([`StartSteps`]).
#[derive(Clone, Copy)]
struct Running {
    step: &'static str,
    /// When the step began.
    since: std::time::Instant,
    /// When the step last made progress ([`StartSteps::progressed`]); `since` before any.
    progress: std::time::Instant,
}

/// A step of the start that went past its budget ([`StartSteps::overdue`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Overdue {
    /// The step.
    pub step: &'static str,
    /// How long it has made no progress.
    pub quiet: Duration,
    /// How long it has lasted.
    pub age: Duration,
}

/// The step before any is named: what the first requests of a booting node are told.
pub const FIRST_START_STEP: &str = "waiting for the control plane";

/// The most one step of the start may last, whatever progress it reports: a start that keeps
/// touching its progress mark and never ends is no start (X-DELTA-NODE-INIT-2). Six hours is a
/// `quick_check` and a copy of a database of a few terabytes on spinning disks; no step of a node
/// that is meant to be a metadata store takes more.
pub const START_STEP_CEILING: Duration = Duration::from_secs(6 * 3600);

impl StartSteps {
    pub const fn new() -> StartSteps {
        StartSteps {
            current: Mutex::new(None),
        }
    }

    fn running(&self) -> Option<Running> {
        *self.current.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The start is at `step` since `now`.
    pub fn begin(&self, step: &'static str, now: std::time::Instant) {
        *self.current.lock().unwrap_or_else(|p| p.into_inner()) = Some(Running {
            step,
            since: now,
            progress: now,
        });
    }

    /// The step the start is at is getting somewhere at `now` (a piece hashed, a page checked, a
    /// piece copied). Nothing before a step is named.
    pub fn progressed(&self, now: std::time::Instant) {
        if let Some(r) = self
            .current
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_mut()
        {
            r.progress = r.progress.max(now);
        }
    }

    /// The step the start is at.
    pub fn current(&self) -> &'static str {
        self.running().map_or(FIRST_START_STEP, |r| r.step)
    }

    /// The step that is past its budget at `now` ([`start_step_overdue`]): per step, and judged by
    /// progress, so a `quick_check` of a big database that is checking is allowed and a start that
    /// hangs is not. None before any step is named.
    pub fn overdue(&self, now: std::time::Instant, budget: Duration) -> Option<Overdue> {
        let r = self.running()?;
        start_step_overdue(r.since, r.progress, now, budget).then(|| Overdue {
            step: r.step,
            quiet: now.saturating_duration_since(r.progress.max(r.since)),
            age: now.saturating_duration_since(r.since),
        })
    }
}

impl Default for StartSteps {
    fn default() -> StartSteps {
        StartSteps::new()
    }
}

/// Whether a step begun at `since`, whose last progress was at `progress`, is past its budget at
/// `now`: it made no progress for more than `budget` (the first progress is the step's beginning),
/// or it has lasted more than [`START_STEP_CEILING`] (and never less than the budget itself).
pub fn start_step_overdue(
    since: std::time::Instant,
    progress: std::time::Instant,
    now: std::time::Instant,
    budget: Duration,
) -> bool {
    let quiet = now.saturating_duration_since(progress.max(since));
    let age = now.saturating_duration_since(since);
    quiet > budget || age > START_STEP_CEILING.max(budget)
}

/// The start of this process.
static START: StartSteps = StartSteps::new();

/// The start is at `step`: logged, told to the admin port's 503, judged by the start's budget.
pub fn start_step(step: &'static str) {
    log::info!(target: "azlin::started", "start: {step}");
    START.begin(step, std::time::Instant::now());
}

/// The step of the start that is running is getting somewhere: a long piece of work (the hash of a
/// snapshot, SQLite's check of a database, the copy of one) says so as it goes, and the step's budget
/// counts from the last time it did. Harmless after the start is over: nothing reads it then.
pub fn start_progress() {
    #[cfg(test)]
    MARKS.with(|m| m.set(m.get().saturating_add(1)));
    START.progressed(std::time::Instant::now());
}

// The marks `start_progress` made on this thread (a test's reading of a function that reports
// progress while it works; the process-wide step is shared by every test).
#[cfg(test)]
thread_local! {
    pub(crate) static MARKS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The step that is past `budget`, if one is.
pub fn start_overdue(budget: Duration) -> Option<Overdue> {
    START.overdue(std::time::Instant::now(), budget)
}

/// The step the waiting admin port says: the one the node's start is at, the process-wide
/// [`START`]. A test that asserts the words of the answer gives its own thread a [`StartSteps`] of
/// its own ([`own_steps`]), since every test of the process names steps in the process-wide one and
/// its words could not be asserted on the live port (X-DELTA-TESTFIX-7). The server of a
/// `#[tokio::test]` runs on the test's thread, so the thread's steps are the server's.
fn waiting_step() -> &'static str {
    #[cfg(test)]
    if let Some(own) = OWN_STEPS.with(std::cell::Cell::get) {
        return own.current();
    }
    START.current()
}

#[cfg(test)]
thread_local! {
    /// The steps this test thread's waiting port says instead of the process-wide ones.
    static OWN_STEPS: std::cell::Cell<Option<&'static StartSteps>> = const { std::cell::Cell::new(None) };
}

/// Until it is dropped, the waiting ports served on this thread say the step of `steps`.
#[cfg(test)]
pub(crate) struct OwnSteps;

#[cfg(test)]
impl Drop for OwnSteps {
    fn drop(&mut self) {
        OWN_STEPS.with(|own| own.set(None));
    }
}

/// See [`waiting_step`].
#[cfg(test)]
pub(crate) fn own_steps(steps: &'static StartSteps) -> OwnSteps {
    OWN_STEPS.with(|own| own.set(Some(steps)));
    OwnSteps
}

/// What the waiting admin port answers: `/admin/status` lists the data directories and the step as
/// its `reason`, anything else is the step. 503 either way.
fn waiting_body(path: &str, step: &str, disks: usize) -> String {
    if path == Route::Status.path() {
        json!({"ready": false, "reason": step, "disks": (0..disks).map(|i| json!({"label": format!("azlin-data{i}"), "failed": false})).collect::<Vec<_>>()}).to_string()
    } else {
        format!("{step}\n")
    }
}

/// The admin port while the node starts: every request gets 503 with the step the start is at
/// ([`start_step`]), and `/admin/status` lists the data directories, so a booted node is visible. It
/// answers from the first moments of the start until [`Waiting::finish`], which hands the very same
/// listening socket back for [`serve`], so no connection is refused or reset when the node takes
/// over (REVIEW28 B7-2: the port was unserved while `quick_check` and the snapshot hashes of a big
/// meta.db ran, and init's liveness probe killed the start for it, in a loop).
pub struct Waiting {
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<tokio::net::TcpListener>>,
    /// The hand-over happened (or the start failed): a connection the waiting server still serves
    /// answers its next request with `Connection: close`, so its client comes back to the node.
    over: Arc<std::sync::atomic::AtomicBool>,
}

impl Waiting {
    /// Stops answering and returns the listener, bound and not yet accepting for anyone else. The
    /// connections the waiting server has open are not left to answer "building the node" for as
    /// long as their client keeps asking: each is told `Connection: close` with its next answer
    /// (X-DELTA-NODE-DATA-11: a poller on one keep-alive connection, faster than the header
    /// timeout, read `ready: false` for as long as it did not pause, while the node was ready).
    pub async fn finish(mut self) -> std::io::Result<tokio::net::TcpListener> {
        self.over.store(true, Ordering::SeqCst);
        if let Some(stop) = self.stop.take() {
            // the task may have ended already: then its join says so below
            let _ = stop.send(());
        }
        match self.task.take() {
            Some(task) => task.await.map_err(std::io::Error::other),
            None => Err(std::io::Error::other(
                "the waiting server was finished already",
            )),
        }
    }
}

impl Drop for Waiting {
    /// An early `?` out of the start frees the port.
    fn drop(&mut self) {
        self.over.store(true, Ordering::SeqCst);
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

/// Starts the waiting admin port on `listener` ([`Waiting`]).
pub fn serve_waiting(
    listener: tokio::net::TcpListener,
    acceptor: tokio_rustls::TlsAcceptor,
    disks: usize,
) -> Waiting {
    serve_waiting_with(
        listener,
        acceptor,
        disks,
        Duration::from_secs(ADMIN_HEADER_SECS),
    )
}

/// [`serve_waiting`] with the time a request's head may take (a test shortens it).
fn serve_waiting_with(
    listener: tokio::net::TcpListener,
    acceptor: tokio_rustls::TlsAcceptor,
    disks: usize,
    head: Duration,
) -> Waiting {
    let (stop, mut stopped) = tokio::sync::oneshot::channel::<()>();
    let over = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let handed = over.clone();
    let task = tokio::spawn(async move {
        let permits = crate::util::serve::Permits::new(MAX_ADMIN_CONNECTIONS);
        loop {
            let accepted = tokio::select! {
                biased;
                _ = &mut stopped => return listener,
                accepted = listener.accept() => accepted,
            };
            let Ok((stream, _)) = accepted else {
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            };
            let Ok(permit) = permits.admit() else {
                drop(stream);
                continue;
            };
            let acceptor = acceptor.clone();
            let over = handed.clone();
            tokio::spawn(crate::util::panics::guard(async move {
                let _permit = permit;
                let Some(tls) = admin_tls(&acceptor, stream).await else {
                    return;
                };
                let svc = hyper::service::service_fn(move |req: Request<Incoming>| {
                    let over = over.clone();
                    async move {
                        let body = waiting_body(req.uri().path(), waiting_step(), disks);
                        let mut resp = reply(StatusCode::SERVICE_UNAVAILABLE, body, "text/plain");
                        if over.load(Ordering::SeqCst) {
                            // the node has taken over: this connection is the last of the old
                            // server's, and its client opens the next one to the node
                            resp.headers_mut().insert(
                                http::header::CONNECTION,
                                http::HeaderValue::from_static("close"),
                            );
                        }
                        Ok::<_, std::convert::Infallible>(resp)
                    }
                });
                // a connection's error is the client's (a reset, a head that never came)
                if let Err(e) = admin_connection(tls, svc, head).await {
                    log::debug!("admin conn while waiting: {e}");
                }
            }));
        }
    });
    Waiting {
        stop: Some(stop),
        task: Some(task),
        over,
    }
}

/// The answer to an admin request that panicked (M05): the node goes on.
fn panicked() -> Response<Full<Bytes>> {
    reply(
        StatusCode::INTERNAL_SERVER_ERROR,
        "the request failed inside the node (a panic, logged)\n".into(),
        "text/plain",
    )
}

/// Serves the admin port over TLS (`acceptor`: the node's own certificate,
/// [`super::cluster::tls::admin_server_config`]): at most [`MAX_ADMIN_CONNECTIONS`] at once, each
/// request's head within [`ADMIN_HEADER_SECS`] and its body within [`ADMIN_BODY_SECS`].
pub async fn serve(
    node: Arc<Node>,
    listener: tokio::net::TcpListener,
    acceptor: tokio_rustls::TlsAcceptor,
) {
    let permits = crate::util::serve::Permits::new(MAX_ADMIN_CONNECTIONS);
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(x) => x,
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        let permit = match permits.admit() {
            Ok(permit) => permit,
            Err(refused) => {
                if refused.tell {
                    log::warn!(target: "azlin::admin", "admin port: {MAX_ADMIN_CONNECTIONS} connections open, refusing {peer} (and others for a minute)");
                }
                drop(stream);
                continue;
            }
        };
        let node = node.clone();
        let acceptor = acceptor.clone();
        tokio::spawn(crate::util::panics::guard(async move {
            let _permit = permit;
            let Some(tls) = admin_tls(&acceptor, stream).await else {
                return;
            };
            let svc = hyper::service::service_fn(move |req| {
                let node = node.clone();
                async move { Ok::<_, std::convert::Infallible>(handle(node, peer, req).await) }
            });
            let head = Duration::from_secs(ADMIN_HEADER_SECS);
            if let Err(e) = admin_connection(tls, svc, head).await {
                log::debug!("admin conn {peer}: {e}");
            }
        }));
    }
}

/// The most buckets the hourly quota report reads from `bucket_usage`.
const QUOTA_REPORT_MAX_BUCKETS: usize = 100_000;

/// The leader's hourly `quota_usage` rows: each block's live buckets grouped by quota, with how
/// many there are and what they store. The token server watches the fill of the big tiers with
/// them; no row names a bucket. The cluster's one leader reports its other blocks too, each under
/// its own id (REVIEW27 R03); the old copy of a moved bucket counts in this block.
/// The block a bucket's bytes count for in the leader's reports: its own row's block when that
/// is a block of this cluster, else the leader's (`own`), as [`quota_usage_stmts`] counts them.
fn report_block(snap: &azlin_proto::control::ControlSnapshot, own: i64, bucket: &str) -> i64 {
    snap.bucket(bucket)
        .filter(|b| b.deleted_at.is_none() && snap.in_cluster(b.block_id))
        .map_or(own, |b| b.block_id)
}

/// The stored bytes and objects of each block whose buckets this group's meta.db holds (ARCH27
/// K1-9), from each bucket's `usage` (bucket, bytes, objects): a bucket of another block of the
/// cluster counts there ([`report_block`]); `own` gets the rest of the group's `totals`, so the
/// rows add up to them whatever `usage` left out.
pub(crate) fn block_totals(
    snap: &azlin_proto::control::ControlSnapshot,
    own: i64,
    usage: &[(String, u64, u64)],
    totals: (u64, u64),
) -> std::collections::BTreeMap<i64, (u64, u64)> {
    let mut out = std::collections::BTreeMap::new();
    let (mut bytes, mut objects) = totals;
    for (bucket, b, o) in usage {
        let block = report_block(snap, own, bucket);
        if block == own {
            continue;
        }
        let e: &mut (u64, u64) = out.entry(block).or_default();
        e.0 = e.0.saturating_add(*b);
        e.1 = e.1.saturating_add(*o);
        bytes = bytes.saturating_sub(*b);
        objects = objects.saturating_sub(*o);
    }
    out.insert(own, (bytes, objects));
    out
}

async fn quota_usage_stmts(node: &Node, t: i64) -> Vec<Stmt> {
    let control = node.control.get();
    let Some(block_id) = control.block().map(|b| b.id) else {
        return Vec::new();
    };
    let usage = match node
        .sm
        .read(|db| db.usage_all(QUOTA_REPORT_MAX_BUCKETS))
        .await
    {
        Ok(u) => u,
        Err(e) => {
            log::warn!(target: "azlin::heartbeat", "quota usage not read: {e}");
            return Vec::new();
        }
    };
    let stored: std::collections::HashMap<String, u64> = usage.into_iter().collect();
    let mut by_block: std::collections::BTreeMap<i64, Vec<(i64, u64)>> = Default::default();
    for b in control
        .snap
        .buckets
        .iter()
        .filter(|b| b.deleted_at.is_none())
    {
        let block = report_block(&control.snap, block_id, &b.name);
        let bytes = stored.get(&b.name).copied().unwrap_or(0);
        by_block
            .entry(block)
            .or_default()
            .push((b.quota_bytes.to_i64(), bytes));
    }
    let hour = t - t.rem_euclid(3600);
    by_block
        .into_iter()
        .flat_map(|(block, buckets)| {
            azlin_proto::prices::quota_classes(buckets)
                .into_iter()
                .map(move |c| quota_usage_stmt(block, hour, &c))
        })
        .collect()
}

/// One `quota_usage` row of the leader's hourly report: `block`'s buckets of one quota at the hour
/// starting `hour` (the node's clock: it names the hour), stamped by the control database's own
/// clock when it takes the row (`received_at`, REVIEW28 B2-7).
fn quota_usage_stmt(block: i64, hour: i64, c: &azlin_proto::prices::QuotaClass) -> Stmt {
    Stmt::new(
        format!(
            "insert or replace into quota_usage(block_id, at, quota_bytes, buckets, stored_bytes, received_at) values(?1,?2,?3,?4,?5,{})",
            azlin_proto::control::DB_NOW_SQL
        ),
        args![
            block,
            hour,
            c.quota_bytes,
            i64::try_from(c.buckets).unwrap_or(i64::MAX),
            i64::try_from(c.stored_bytes).unwrap_or(i64::MAX)
        ],
    )
}

/// What the heartbeat and `/admin/status` report as the missing pieces: meta.db's count, or
/// [`MISSING_UNKNOWN`] and the reason when the count did not read (K5-2). Never 0 for a count
/// nobody read: a 0 silenced the pieces-missing and repair-stuck pages and opened the rollout
/// gate. The placement groups short of shards are their own fact (`pg_health`, ARCH27 K1-10).
pub(crate) fn reported_missing(read: Read<i64>) -> (i64, Option<String>) {
    match read {
        Read::Found(n) => (n, None),
        Read::Absent => (MISSING_UNKNOWN, Some("no count".into())),
        Read::Failed(e) => (MISSING_UNKNOWN, Some(e)),
    }
}

/// How many missing rows the heartbeat and the upgrade gate decode to tell a lost chunk's
/// pieces from the ones repair can rebuild ([`super::meta::db::MetaDb::missing_rebuildable`]).
pub(crate) const MISSING_SCAN: usize = 10_000;

/// What the leader writes to `bucket_frozen` ([`frozen_stmts`]): `(bucket, its stored bytes now)`
/// for each read-only bucket of `ours` it has not `recorded` yet, and the recorded ones that take
/// writes again. A deleted bucket, one of another cluster and one whose bytes do not read are left
/// alone (the record is written once: a 0 for an unread drive would hold its owner's index
/// commits to 64 MiB). An owner's index commits on a read-only drive may go a fixed allowance past
/// these bytes (s3 auth `index_commit`).
pub(crate) fn frozen_changes(
    buckets: &[azlin_proto::control::Bucket],
    recorded: &std::collections::BTreeSet<String>,
    ours: impl Fn(&azlin_proto::control::Bucket) -> bool,
    held: impl Fn(&str) -> Read<u64>,
) -> (Vec<(String, u64)>, Vec<String>) {
    let mut record = Vec::new();
    let mut thawed = Vec::new();
    for b in buckets.iter().filter(|b| b.deleted_at.is_none() && ours(b)) {
        let known = recorded.contains(&b.name);
        if b.read_only && !known {
            match held(&b.name) {
                Read::Found(bytes) => record.push((b.name.clone(), bytes)),
                // unread: left alone, the next heartbeat records it
                Read::Absent | Read::Failed(_) => {}
            }
        } else if !b.read_only && known {
            thawed.push(b.name.clone());
        }
    }
    (record, thawed)
}

/// The freeze records to make again (DURABLE27 round 2, a K4 pattern): the read-only buckets with
/// a record whose row changed since that record was made (its version, `generation`, moved past the
/// one kept for it in `kept`). A thaw and a refreeze between two polls looked like one long freeze,
/// and the old bytes stayed the new freeze's baseline. A bucket with no kept version (a new
/// leader, a record from before) is taken as it is.
pub(crate) fn refrozen(
    buckets: &[azlin_proto::control::Bucket],
    recorded: &std::collections::BTreeSet<String>,
    ours: impl Fn(&azlin_proto::control::Bucket) -> bool,
    generation: impl Fn(&str) -> Option<i64>,
    kept: &std::collections::BTreeMap<String, i64>,
) -> Vec<String> {
    buckets
        .iter()
        .filter(|b| b.deleted_at.is_none() && b.read_only && ours(b))
        .filter(|b| recorded.contains(&b.name))
        .filter(|b| match (generation(&b.name), kept.get(&b.name)) {
            (Some(now), Some(at_record)) => now > *at_record,
            _ => false,
        })
        .map(|b| b.name.clone())
        .collect()
}

/// The refused `bucket_frozen` rows the leader deletes ([`frozen_stmts`]): those of a bucket of its cluster that is not deleted
/// (`refused`: the buckets whose row the install did not take because no node of the cluster signed it, [`super::control::Unsealed`]
/// `frozen_refused`). The row of a read-only bucket is written again in the same batch, by the leader's own signature; one of a bucket
/// that takes writes is dropped as a thawed record is. The record is written with `insert or ignore`, so a row a node token wrote would
/// otherwise stand and the freeze would never be recorded (X-AR2-A9). A row of another cluster's bucket is left alone.
pub(crate) fn refused_records(
    buckets: &[azlin_proto::control::Bucket],
    refused: &[String],
    ours: impl Fn(&azlin_proto::control::Bucket) -> bool,
) -> Vec<String> {
    refused
        .iter()
        .filter(|name| {
            buckets
                .iter()
                .any(|b| &b.name == *name && b.deleted_at.is_none() && ours(b))
        })
        .cloned()
        .collect()
}

/// The freeze records' row versions ([`refrozen`]), kept in the state home: a restart or a new
/// term keeps knowing which freeze each record is of.
pub const FROZEN_FILE: &str = "frozen-generations.json";

/// The box key of block `block`: this server's own, or a cluster block's.
fn block_box_key(
    control: &super::control::Unsealed,
    own: &azlin_proto::control::Block,
    block: i64,
) -> Option<String> {
    if block == own.id {
        return Some(own.box_pubkey.clone());
    }
    control
        .snap
        .cluster_blocks
        .iter()
        .find(|c| c.block.id == block)
        .map(|c| c.block.box_pubkey.clone())
}

/// The version of `name`'s signed bucket row.
fn bucket_generation(control: &super::control::Unsealed, name: &str) -> Option<i64> {
    control
        .snap
        .sigs
        .get(&azlin_proto::rowsig::bucket_key(name))
        .map(|s| s.version)
}

/// The leader's `bucket_frozen` statements ([`frozen_changes`]): each read-only bucket of its
/// cluster that has no record gets its stored bytes now (as the state machine counts them for the
/// quota), sealed to the bucket's block key so the control database holds no bucket's usage in
/// the clear; written once ("insert or ignore") and dropped once the bucket takes writes again.
/// A bucket has a record when its row VERIFIED (the install keeps only the rows a node of the
/// cluster signed in `snap.frozen`); a row it refused is deleted first ([`refused_records`]).
async fn frozen_stmts(node: &Node, t: i64) -> (Vec<Stmt>, std::collections::BTreeMap<String, i64>) {
    let control = node.control.get();
    let mut kept = node.frozen_gens.get();
    let Some(own) = control.block().cloned() else {
        return (Vec::new(), kept);
    };
    let key_of = |block: i64| block_box_key(&control, &own, block);
    // the rows that verified: `snap.frozen` holds no other (a forged row is no record, X-DELTA-SCHEMA-MONEY2-28)
    let recorded: std::collections::BTreeSet<String> = control
        .snap
        .frozen
        .iter()
        .map(|f| f.bucket.clone())
        .collect();
    let generation = |name: &str| bucket_generation(&control, name);
    // one read of meta.db, never under the apply's mutex (RF9)
    let read = {
        let (control, own, recorded, kept) =
            (control.clone(), own.clone(), recorded.clone(), kept.clone());
        node.sm
            .read(move |db| {
                let ours = |b: &azlin_proto::control::Bucket| {
                    block_box_key(&control, &own, b.block_id).is_some()
                };
                let (record, thawed) =
                    frozen_changes(&control.snap.buckets, &recorded, ours, |name| db.held(name));
                let again: Vec<(String, u64)> = refrozen(
                    &control.snap.buckets,
                    &recorded,
                    ours,
                    |name| bucket_generation(&control, name),
                    &kept,
                )
                .into_iter()
                // unread: left alone, the next heartbeat makes the record again
                .filter_map(|name| match db.held(&name) {
                    Read::Found(bytes) => Some((name, bytes)),
                    Read::Absent | Read::Failed(_) => None,
                })
                .collect();
                Read::Found((record, thawed, again))
            })
            .await
    };
    let (record, thawed, again) = match read {
        Read::Found(r) => r,
        // unread: nothing recorded or dropped, the next heartbeat tries again
        Read::Absent | Read::Failed(_) => return (Vec::new(), kept),
    };
    // a record of another freeze goes first; the insert below writes this one's bytes. So does a row nobody of the cluster signed
    let mut stmts = Vec::new();
    let ours = |b: &azlin_proto::control::Bucket| key_of(b.block_id).is_some();
    let forged = refused_records(&control.snap.buckets, &control.frozen_refused, ours);
    for bucket in again.iter().map(|(bucket, _)| bucket).chain(&forged) {
        stmts.push(Stmt::new(
            "delete from bucket_frozen where bucket = ?1",
            args![bucket.clone()],
        ));
    }
    // a record this server holds no version for (a new term, a record from before) is taken as it is
    for b in control.snap.buckets.iter().filter(|b| b.read_only) {
        if recorded.contains(&b.name) && !kept.contains_key(&b.name) {
            if let Some(g) = generation(&b.name) {
                kept.insert(b.name.clone(), g);
            }
        }
    }
    for (bucket, bytes) in record.into_iter().chain(again) {
        if let Some(g) = generation(&bucket) {
            kept.insert(bucket.clone(), g);
        }
        let key = control.bucket(&bucket).and_then(|b| key_of(b.block_id));
        let Some(Ok(sealed)) =
            key.map(|k| azlin_proto::keys::seal_to_b64(&k, bytes.to_string().as_bytes()))
        else {
            continue;
        };
        // the record is signed with this node's identity (B2-6): the node id and the signature
        // ride with the bytes, so a reader can tell the leader's row from one any node token wrote
        stmts.push(azlin_proto::nodesig::frozen_insert(
            &node.store_keys,
            node.node_id,
            &bucket,
            &sealed,
            azlin_proto::units::UnixSecs::new(t),
        ));
    }
    for bucket in thawed {
        kept.remove(&bucket);
        stmts.push(Stmt::new(
            "delete from bucket_frozen where bucket = ?1",
            args![bucket],
        ));
    }
    (stmts, kept)
}

/// The leader's look at what its buckets hold ([`azlin_proto::fill`]): the rows, and what was seen once they are in.
/// `None`: something did not read or did not seal, and half a look would say of a bucket that it was empty.
async fn fill_stmts(
    node: &Node,
    seen: &azlin_proto::fill::Seen,
    t: i64,
) -> Option<(Vec<Stmt>, azlin_proto::fill::Seen)> {
    use azlin_proto::fill;
    let control = node.control.get();
    let own = control.block().cloned()?;
    let held = match node
        .sm
        .read(|db| db.on_disk_all(QUOTA_REPORT_MAX_BUCKETS))
        .await
    {
        Ok(held) if held.len() < QUOTA_REPORT_MAX_BUCKETS => held,
        Ok(_) => return None,
        Err(e) => {
            log::warn!(target: "azlin::heartbeat", "what the buckets hold was not read: {e}");
            return None;
        }
    };
    let look = fill::look(&held, seen, UnixSecs::new(t));
    let mut stmts = Vec::new();
    for (bucket, bytes) in &look.rows {
        let block = report_block(&control.snap, own.id, bucket);
        let key = block_box_key(&control, &own, block)?;
        let sealed = azlin_proto::keys::seal_to_b64(&key, bytes.to_string().as_bytes()).ok()?;
        stmts.push(fill::insert(block, bucket, look.at, &sealed));
    }
    if look.complete {
        let others = control.snap.cluster_blocks.iter().map(|c| c.block.id);
        // last: a look that was cut does not call itself complete
        for block in std::iter::once(own.id).chain(others.filter(|id| *id != own.id)) {
            stmts.push(fill::insert(block, fill::COMPLETE, look.at, ""));
        }
    }
    Some((stmts, look.seen))
}

// ---- the heartbeat's secondary statements (ARCH28 AR3-7, REVIEW28 X-AR3-D18) ------------------------

/// The names of the secondary statements of a heartbeat, as `/admin/status` and the
/// `heartbeat_signal` event give them: the column or table each writes.
const SIGNAL_RECEIVED_AT: &str = "received_at";
const SIGNAL_WORD: &str = "facts";
const SIGNAL_TOKEN_UNTIL: &str = "token_until";
const SIGNAL_CONDITIONS: &str = "conditions";
const SIGNAL_RAFT_PROTOCOL: &str = "raft_protocol";
const SIGNAL_MAP_EPOCH: &str = "map_epoch";
const SIGNAL_BUCKET_FROZEN: &str = "bucket_frozen";
const SIGNAL_BUCKET_FILL: &str = "bucket_fill";
const SIGNAL_PG_HEALTH: &str = "pg_health";
// (the riders of a beat - `disk_health`, `block_stats`, `quota_usage` - are signals of the table's own
// name: [`ReportRow::TABLE`], [`QUOTA_USAGE_TABLE`])

/// Beats in a row a secondary statement fails before the node says so: one failed beat is a blip,
/// the third in a row is a fact (an event, once per spell).
const SIGNAL_TOLD_AFTER: u32 = 3;

/// The beats in a row after which the failing signal `name` is told, failing as `failure`
/// ([`SIGNAL_TOLD_AFTER`] for every signal but one case). A rider - the disk health, the block stats,
/// the quota rows - is sent once an hour at most (a cadence of its own): the beats between are beats
/// that did not send it, which end its spell ([`SignalHealth::retain_sent`]), so its spell never
/// reached a third beat and a refusal the database JUDGED (a column the schema lacks, a table the
/// token may not write: the same rows would be refused again) was never told, and `block_stats` and
/// `quota_usage` rows silently never landed (X-DELTA-NODE2-8). A rider the database judged is told
/// at its first refusal; one that did not get there (busy, no answer) is a blip as before.
fn told_after(name: &str, failure: Failure) -> u32 {
    let rider = [
        DiskHealthRow::TABLE,
        BlockStatsRow::TABLE,
        QUOTA_USAGE_TABLE,
        SIGNAL_BUCKET_FILL,
    ]
    .contains(&name);
    if rider && Went::of_failure(failure) == Went::Judged {
        1
    } else {
        SIGNAL_TOLD_AFTER
    }
}

/// A secondary statement that is failing.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Spell {
    /// Beats in a row it has failed.
    beats: u32,
    /// What the database made of the latest.
    failure: Failure,
    /// The table or column it names is not there: the schema is behind this release.
    schema_gap: bool,
    /// The error of the spell's first beat, scrubbed: what the event says the cause was (the
    /// failure class alone, "rejected", was all the node kept of it: X-DELTA-NODE-DATA-15).
    cause: String,
    /// Whether the event was raised for this spell.
    told: bool,
}

/// How a secondary statement of a beat failed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SignalFailure {
    /// What the database made of it.
    failure: Failure,
    /// The table or column it names is not there.
    schema_gap: bool,
    /// The error, scrubbed of secrets and the operator's addresses the way events are.
    cause: String,
}

impl SignalFailure {
    /// The failure of a send that ended in `e`: the statement's own error ([`HranaError::through_partial`]
    /// - the others of a batch ran), its class, whether the schema is behind, and its words.
    fn of(e: &azlin_proto::hrana::HranaError) -> SignalFailure {
        use azlin_proto::outcome::Classified;
        SignalFailure {
            failure: e.through_partial().failure(),
            schema_gap: e.is_schema_gap(),
            cause: azlin_proto::scrub::scrub_secrets(&e.through_partial().to_string()),
        }
    }
}

/// How a secondary statement or rider of a beat went (for the loop's bookkeeping).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Went {
    /// The database took it.
    Out,
    /// The database judged it and refused (a statement it rejects, a token that may not): the same
    /// rows would be refused again, so the cadence moves on and the spell tells the operator.
    Judged,
    /// It did not get there, or the database was not ready (a timeout, a lock, a full disk): the
    /// next beat tries again.
    Waits,
}

impl Went {
    /// How a send that failed with `f` went.
    fn of_failure(f: Failure) -> Went {
        match f {
            Failure::Rejected | Failure::Denied => Went::Judged,
            Failure::Busy | Failure::NotSent | Failure::NoAnswer => Went::Waits,
        }
    }
}

/// Which secondary statements of the heartbeat are failing, and for how many beats in a row. Each
/// had a loop-local `*_warned` flag: a failing signal that a page depends on (`conditions` feeds
/// the firewall, time-sync and DNS rules) was one log line per process lifetime, and then the
/// watcher saw no condition and nobody a cause. A spell is told once, at the third beat; a good beat
/// ends it, and the next spell is told again.
#[derive(Debug, Default)]
pub struct SignalHealth {
    spells: std::collections::BTreeMap<&'static str, Spell>,
}

impl SignalHealth {
    const fn new() -> SignalHealth {
        SignalHealth {
            spells: std::collections::BTreeMap::new(),
        }
    }

    /// A signal's send ended: `Ok` when it went out, else why not (what the database made of it,
    /// and whether it lacks a table or column). The line for the event of the spell's
    /// [`SIGNAL_TOLD_AFTER`]-th beat in a row, once; a send that went out ends the spell.
    fn record(&mut self, name: &'static str, ended: Result<(), SignalFailure>) -> Option<String> {
        let why = match ended {
            Ok(()) => {
                self.spells.remove(name);
                return None;
            }
            Err(why) => why,
        };
        let spell = self.spells.entry(name).or_insert(Spell {
            beats: 0,
            failure: why.failure,
            schema_gap: why.schema_gap,
            cause: why.cause,
            told: false,
        });
        spell.beats = spell.beats.saturating_add(1);
        spell.failure = why.failure;
        spell.schema_gap = why.schema_gap;
        if spell.beats < told_after(name, spell.failure) || spell.told {
            return None;
        }
        spell.told = true;
        let hint = if spell.schema_gap {
            ": the control database lacks a table or column it names - run `azctl schema apply`"
        } else {
            ""
        };
        let cause = if spell.cause.is_empty() {
            String::new()
        } else {
            format!("; the first error: {}", spell.cause)
        };
        let beats = if spell.beats == 1 {
            "1 beat".to_string()
        } else {
            format!("{} beats", spell.beats)
        };
        Some(format!(
            "the heartbeat's `{name}` statement failed {beats} in a row (the database's answer: {}{cause}){hint}",
            spell.failure.name()
        ))
    }

    /// Ends the spells of the signals this beat did not send (a follower's frozen records, a node
    /// without a map): what is not attempted is not failing.
    fn retain_sent(&mut self, sent: &[&'static str]) {
        self.spells.retain(|name, _| sent.contains(name));
    }

    /// The failing signals, for `/admin/status` `heartbeat`.
    fn failing(&self) -> Vec<SignalFailing> {
        self.spells
            .iter()
            .map(|(name, s)| SignalFailing {
                name: (*name).to_string(),
                beats: s.beats,
                answer: s.failure.name().to_string(),
                schema_gap: s.schema_gap,
            })
            .collect()
    }
}

/// The heartbeat's signals, shared by the loop that sends them and `/admin/status`.
static SIGNALS: Mutex<SignalHealth> = Mutex::new(SignalHealth::new());

/// The registry the signals go to: the process-wide [`SIGNALS`]. A test that asserts on what the
/// signals say gives its own thread a registry of its own ([`own_signals`]): every test of the
/// process that sends a signal writes the process-wide one, and two tests of `send_riders` met in
/// the spell of `disk_health` (beats 2 for 1, or the other test's `block_stats` among the failing
/// ones) in some runs (X-OFFSITE2-3). The server of a `#[tokio::test]` runs on the test's thread,
/// so the thread's registry is the test's; the node's behaviour is unchanged.
fn signal_health() -> std::sync::MutexGuard<'static, SignalHealth> {
    #[cfg(test)]
    if let Some(own) = OWN_SIGNALS.with(std::cell::Cell::get) {
        return own.lock().unwrap_or_else(|p| p.into_inner());
    }
    SIGNALS.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(test)]
thread_local! {
    /// The registry this test thread's signals go to instead of the process-wide one.
    static OWN_SIGNALS: std::cell::Cell<Option<&'static Mutex<SignalHealth>>> = const { std::cell::Cell::new(None) };
}

/// Until it is dropped, the signals sent on this thread go to a registry of their own (leaked: it
/// lives as long as the process, a few bytes a test).
#[cfg(test)]
struct OwnSignals;

#[cfg(test)]
impl Drop for OwnSignals {
    fn drop(&mut self) {
        OWN_SIGNALS.with(|own| own.set(None));
    }
}

/// See [`signal_health`].
#[cfg(test)]
fn own_signals() -> OwnSignals {
    let own: &'static Mutex<SignalHealth> = Box::leak(Box::new(Mutex::new(SignalHealth::new())));
    OWN_SIGNALS.with(|slot| slot.set(Some(own)));
    OwnSignals
}

/// The event of a spell that reached its third beat.
fn tell_signal(line: Option<String>) {
    if let Some(line) = line {
        crate::event!(log::Level::Warn, "heartbeat_signal", "{line}");
    }
}

/// Sends one secondary statement of the heartbeat as a request of its own (a database without its
/// column or table refuses it alone and keeps the heartbeat whole) and records how it went in
/// [`SignalHealth`]; whether it went out. `sent` collects the names this beat sent.
async fn send_signal<H: azlin_proto::hrana::HttpPost>(
    client: &azlin_proto::hrana::Client<H>,
    name: &'static str,
    stmts: &[Stmt],
    sent: &mut Vec<&'static str>,
) -> bool {
    send_signal_as(client, name, stmts, sent).await == Went::Out
}

/// [`send_signal`] that says how it went ([`Went`]): out, refused by the database (the same rows
/// would be refused again), or not there yet.
async fn send_signal_as<H: azlin_proto::hrana::HttpPost>(
    client: &azlin_proto::hrana::Client<H>,
    name: &'static str,
    stmts: &[Stmt],
    sent: &mut Vec<&'static str>,
) -> Went {
    sent.push(name);
    let (ended, went) = match client.execute_many(stmts).await {
        Ok(_) => (Ok(()), Went::Out),
        Err(e) => {
            let why = SignalFailure::of(&e);
            let went = Went::of_failure(why.failure);
            (Err(why), went)
        }
    };
    tell_signal(signal_health().record(name, ended));
    went
}

/// A signal that could not even be built (a report that does not serialise): a failed beat of that
/// signal, not an empty string written in its place.
fn fail_signal(
    name: &'static str,
    failure: Failure,
    schema_gap: bool,
    why: &dyn std::fmt::Display,
    sent: &mut Vec<&'static str>,
) {
    sent.push(name);
    log::debug!(target: "azlin::heartbeat", "{name}: {why}");
    let cause = azlin_proto::scrub::scrub_secrets(&why.to_string());
    let failed = SignalFailure {
        failure,
        schema_gap,
        cause,
    };
    tell_signal(signal_health().record(name, Err(failed)));
}

/// The heartbeat (every 30 s; 10 s in dev), node events (rate-limited, folded), disk health
/// hourly, block stats every 5 minutes and the quota report hourly from the leader.
/// What a heartbeat tells that `azctl status` and `map progress` show at once: whether the node
/// is ready, its Raft role, the map epoch it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Reported {
    ready: bool,
    role: &'static str,
    map_epoch: Option<u64>,
}

fn reported(node: &Node) -> Reported {
    Reported {
        ready: node.is_ready().0,
        role: role_of(&node.raft.metrics()).as_str(),
        map_epoch: node.control.map().and_then(|m| m.memory()).map(|m| m.epoch),
    }
}

/// How often the S3 counters become a `block_stats` row (the leader's) or are dropped (a follower's): the sample
/// the watcher's cover of a datacenter outage counts in ([`azlin_proto::alerts::BLOCK_STATS_PERIOD`]).
const STATS_EVERY_SECS: i64 = azlin_proto::alerts::BLOCK_STATS_PERIOD.to_i64();

/// What a heartbeat does with the node's S3 counters (REVIEW28 P2-8). The block's S3 window is the
/// leader's: it writes a row every five minutes. A follower's counters are no sample of the block, so
/// it drops them at the same pace, and the first row of a node that takes the lead covers at most the
/// last five minutes, not the whole time it followed (the counters reset only when taken, so a follower
/// of days put days of requests, errors and latencies into one sample).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatsTurn {
    /// Less than five minutes since this node last wrote or dropped them.
    Wait,
    /// The leader writes a `block_stats` row.
    Report,
    /// A follower drops its window.
    Drop,
}

/// The turn of a heartbeat at `t` for a node that is (not) the leader and last wrote or dropped its
/// counters at `last_stats`.
fn stats_turn(leader: bool, t: i64, last_stats: i64) -> StatsTurn {
    if t - last_stats < STATS_EVERY_SECS {
        StatsTurn::Wait
    } else if leader {
        StatsTurn::Report
    } else {
        StatsTurn::Drop
    }
}

/// One block's `block_stats` sample: its stored totals, and for the leader's own block its S3 window.
#[derive(Debug, Clone, PartialEq, Eq)]
struct BlockStatsRow {
    block_id: i64,
    bytes: i64,
    objects: i64,
    garbage: Option<i64>,
    requests: Option<i64>,
    errors: Option<i64>,
    p50_ms: Option<i64>,
    p99_ms: Option<i64>,
}

/// What the leader reads from meta.db for its `block_stats` rows (REVIEW28 B2-TS2): the group's
/// stored totals split by block ([`block_totals`]) and the garbage of every slot. A read that does
/// not read is an error, never a 0: a row of 0s would break the growth series and the capacity ETA.
fn read_block_stats(
    db: &super::meta::db::MetaDb,
    snap: &azlin_proto::control::ControlSnapshot,
    own: i64,
    slots: u32,
) -> Result<(std::collections::BTreeMap<i64, (u64, u64)>, i64), azlin_proto::outcome::ReadFailed> {
    let totals = db.totals().required("the stored totals")?;
    let usage = db
        .usage_counts_all(QUOTA_REPORT_MAX_BUCKETS)
        .required("the buckets' stored bytes")?;
    let mut garbage = 0i64;
    for slot in 0..slots {
        garbage = garbage.saturating_add(db.garbage_for_slot(slot).required("the garbage")?);
    }
    Ok((block_totals(snap, own, &usage, totals), garbage))
}

/// The rows of one report: one per block whose buckets the group holds (K1-9: the whole group's
/// totals went under the leader's block, the others showed nothing, and the series jumped when
/// leadership moved); the garbage and the S3 window (`figures`: requests, errors, p50, p99) are
/// this leader's own, on its own block's row (`own`) and on no other.
fn block_stats_rows(
    blocks: std::collections::BTreeMap<i64, (u64, u64)>,
    garbage: i64,
    own: i64,
    figures: (u64, u64, u64, u64),
) -> Vec<BlockStatsRow> {
    let (requests, errors, p50, p99) = figures;
    blocks
        .into_iter()
        .map(|(block_id, (bytes, objects))| {
            let mine = |v: i64| (block_id == own).then_some(v);
            BlockStatsRow {
                block_id,
                bytes: i64::try_from(bytes).unwrap_or(i64::MAX),
                objects: i64::try_from(objects).unwrap_or(i64::MAX),
                garbage: mine(garbage),
                requests: mine(requests as i64),
                errors: mine(errors as i64),
                p50_ms: mine(p50 as i64),
                p99_ms: mine(p99 as i64),
            }
        })
        .collect()
}

/// The `block_stats` insert of one sample, stamped by the control database's clock like the heartbeat
/// (`received_stmt`, ARCH27 K8): the watcher judges the sample's age against its own window, and a
/// leader whose clock ran 330 s ahead stamped a row from the future whose errors held `s3-errors` open
/// past the fault (REVIEW28 P2-7). The cadence stays on the node's clock; nothing else reads the stamp
/// against the node's.
fn block_stats_stmt(row: &BlockStatsRow) -> Stmt {
    Stmt::new(
        format!(
            "insert or replace into block_stats(block_id, at, stored_bytes, objects, garbage_bytes, requests, errors, p50_ms, p99_ms) values(?1, {}, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            azlin_proto::control::DB_NOW_SQL
        ),
        args![
            row.block_id,
            row.bytes,
            row.objects,
            row.garbage,
            row.requests,
            row.errors,
            row.p50_ms,
            row.p99_ms
        ],
    )
}

/// A row a node writes about itself or its block (ARCH28 AR2-1 step 4): the table it goes in and
/// its statement. The table has a row in `azlin_proto::authority::TABLES`, and a node's token
/// changes only its own reports; `every_report_row_is_a_table_a_node_may_write` walks the rows
/// against it. A report table that has a node's stamp (`at`) has the database's own beside it
/// (`received_at`, the schema batch of round 30, REVIEW28 B2-7): the row's statement writes it with
/// [`azlin_proto::control::DB_NOW_SQL`], and `every_report_row_is_stamped_by_the_database` walks them.
trait ReportRow {
    /// The control table the row goes in.
    const TABLE: &'static str;
    /// The statement; the report binds the node's id where the table has one.
    fn stmt(&self, node_id: i64) -> Stmt;
}

/// The table of the leader's hourly quota rows.
const QUOTA_USAGE_TABLE: &str = "quota_usage";

impl ReportRow for BlockStatsRow {
    const TABLE: &'static str = "block_stats";

    fn stmt(&self, _node_id: i64) -> Stmt {
        block_stats_stmt(self)
    }
}

/// One data disk's hourly SMART snapshot.
struct DiskHealthRow<'a> {
    disk: &'a str,
    /// The sample's time on the node's clock: part of the row's key.
    at: UnixSecs<NodeClock>,
    healthy: bool,
    smart: &'a super::repair::Smart,
}

impl ReportRow for DiskHealthRow<'_> {
    const TABLE: &'static str = "disk_health";

    fn stmt(&self, node_id: i64) -> Stmt {
        Stmt::new(
            format!(
                "insert or replace into disk_health(node_id, disk, at, healthy, reallocated, pending, temp_c, power_on_hours, io_errors, received_at) values(?1,?2,?3,?4,?5,?6,?7,?8,?9,{})",
                azlin_proto::control::DB_NOW_SQL
            ),
            args![
                node_id,
                self.disk.to_string(),
                self.at.get(),
                self.healthy,
                self.smart.reallocated,
                self.smart.pending,
                self.smart.temp_c,
                self.smart.power_on_hours,
                self.smart.io_errors
            ],
        )
    }
}

/// What one heartbeat sends to the control database: the node's status row, which makes it a beat
/// and is the first request on its own, and the riders - the rows of this beat and the S3 window the
/// beat carries - one request a table, sent after it. They used to share the status row's request:
/// a rider the database refused (a column it lacks, a table the token may not write) failed the
/// whole beat at every beat, though the status row was written, and `received_at` was never
/// refreshed, so a node that served read as not heard (X-DELTA-NODE-DATA-13). The window is
/// reserved, not taken ([`Reservation`]): a report dropped without [`Report::spend_window`] - the
/// block_stats request did not go out, an early return, a cancelled future - puts its counts back.
struct Report<'a> {
    node_id: i64,
    /// The node's own row.
    status: Stmt,
    /// The riders: a request per table, in the order the rows were added.
    riders: Vec<(&'static str, Vec<Stmt>)>,
    window: Option<Reservation<'a>>,
}

impl<'a> Report<'a> {
    /// A report of node `node_id` that starts with its status row.
    fn new(node_id: i64, status: Stmt) -> Report<'a> {
        Report {
            node_id,
            status,
            riders: Vec::new(),
            window: None,
        }
    }

    /// `stmts` for `table`, after what it has: a table is one request.
    fn add(&mut self, table: &'static str, stmts: impl IntoIterator<Item = Stmt>) {
        match self.riders.iter_mut().find(|(t, _)| *t == table) {
            Some((_, existing)) => existing.extend(stmts),
            None => self.riders.push((table, stmts.into_iter().collect())),
        }
    }

    /// A row of the beat.
    fn row<R: ReportRow>(&mut self, row: &R) {
        let stmt = row.stmt(self.node_id);
        self.add(R::TABLE, [stmt]);
    }

    /// Statements built apart for `table` (the leader's hourly quota rows).
    fn extend(&mut self, table: &'static str, stmts: Vec<Stmt>) {
        if !stmts.is_empty() {
            self.add(table, stmts);
        }
    }

    /// The S3 window this report carries a row for.
    fn window(&mut self, window: Reservation<'a>) {
        self.window = Some(window);
    }

    /// The node's own row, as the one request of the beat.
    fn status_stmts(&self) -> &[Stmt] {
        std::slice::from_ref(&self.status)
    }

    /// How many statements the report holds, the status row included.
    #[cfg(test)]
    fn len(&self) -> usize {
        1 + self.riders.iter().map(|(_, s)| s.len()).sum::<usize>()
    }

    /// The tables the report writes, for the line that says it failed.
    fn tables(&self) -> String {
        std::iter::once("node_status")
            .chain(self.riders.iter().map(|(t, _)| *t))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The block_stats row went out: its window is spent.
    fn spend_window(&mut self) {
        if let Some(window) = self.window.take() {
            window.commit();
        }
    }
}

/// What a rider's fate does to the loop's cadences ([`cadence_move`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Move {
    /// Nothing: the rider waits out its cadence, or is none that has one.
    Stay,
    /// The hourly disk-health report is done for this hour - it went out, or the database refused
    /// it for good - and the SMART report a test asked for is answered.
    DiskDone,
    /// The hourly quota report is done for this hour.
    QuotaDone,
    /// The block_stats row did not get there: the next beat builds it again.
    StatsAgain,
}

/// What the fate of the rider of `table` does to the cadences. A rider that went out, or that the
/// database judged and refused (the same rows would be refused again: the spell of its signal tells
/// the operator), moves its cadence on; one that did not get there stays due. The block_stats row
/// is due at every beat after the five minutes, so a refused one is built again only when it did
/// not get there (its cadence is the leader's `last_stats`, set when the row was built).
fn cadence_move(table: &str, went: Went) -> Move {
    let done = matches!(went, Went::Out | Went::Judged);
    if table == DiskHealthRow::TABLE && done {
        Move::DiskDone
    } else if table == QUOTA_USAGE_TABLE && done {
        Move::QuotaDone
    } else if table == BlockStatsRow::TABLE && !done {
        Move::StatsAgain
    } else {
        Move::Stay
    }
}

/// The riders of a report, each table as a request of its own after the status row: how each went
/// ([`Went`]), by table. A refused rider fails its own signal ([`SignalHealth`]: told at its third
/// beat, with the database's words), never the beat; the block_stats window is spent only when its
/// row went out.
async fn send_riders<H: azlin_proto::hrana::HttpPost>(
    client: &azlin_proto::hrana::Client<H>,
    report: &mut Report<'_>,
    sent: &mut Vec<&'static str>,
) -> Vec<(&'static str, Went)> {
    let mut fates = Vec::new();
    for (table, stmts) in report.riders.clone() {
        let went = send_signal_as(client, table, &stmts, sent).await;
        if table == BlockStatsRow::TABLE && went == Went::Out {
            report.spend_window();
        }
        fates.push((table, went));
    }
    fates
}

/// The pace of the heartbeat (REVIEW28 B2-1, ARCH28 RF30 4d): the least time between two beats,
/// a change of the node included (a tenth of the interval, at least a second: a node whose
/// readiness flaps sends one beat of six to eight requests per gap, not one a second), and after
/// failed beats the wait doubles from a second up to the interval, so a control database that
/// fails at once is not asked again at once for as long as it fails. The shared
/// [`azlin_proto::retry::Pacer`]: the next loop that needs a pace takes the same type.
fn beat_pace(interval: Duration) -> Pacer {
    let gap = Secs::from_duration(interval / 10).max(Secs::new(1));
    Pacer::new(
        Backoff::doubling(Duration::from_secs(1), interval, u32::MAX),
        gap,
    )
}

/// When the heartbeat is due, from what the beats before it did. The first beat after a start is
/// due at once (until a node's first heartbeat `azctl status` shows it down, "heartbeat never");
/// after a good one the next is due an interval later, or from the gap on when what `azctl
/// status` and `map progress` show of the node changed since that report reached Turso; after a
/// failed one it is due when its backoff is over, whatever the node does (the pace is the
/// [`Pacer`]'s, and a change cannot skip it). Pure: the caller passes `now` (its monotonic clock)
/// and sleeps, so the whole schedule is tested without a database.
struct Beats {
    pace: Pacer,
    /// When the next beat is due whatever the node shows: an interval after a good beat, the end
    /// of the backoff after a failed one.
    wake_at: Millis,
    interval: Millis,
    /// What the last report that reached Turso showed of the node.
    sent: Option<Reported>,
}

impl Beats {
    fn new(interval: Duration) -> Beats {
        Beats {
            pace: beat_pace(interval),
            wake_at: Millis::ZERO,
            interval: Millis::from_duration(interval),
            sent: None,
        }
    }

    /// Whether the beat goes out at `now`, the node showing `shows`.
    fn due(&self, now: Millis, shows: Reported) -> bool {
        self.pace.ready(now) && (now >= self.wake_at || self.sent.is_some_and(|s| s != shows))
    }

    /// How long to sleep before looking at the node again: a second at most (a change of the node
    /// brings the beat forward), less when the beat is due sooner - to the end of the pace's wait
    /// while that runs, else to the scheduled moment - and never a spin.
    fn nap(&self, now: Millis) -> Duration {
        let wait = if self.pace.ready(now) {
            self.wake_at.saturating_sub(now)
        } else {
            self.pace.wait(now)
        };
        Duration::from_secs(1).min(wait.max(Millis::new(10)).to_duration())
    }

    /// The beat reached Turso at `now` and showed `shows`.
    fn succeeded(&mut self, now: Millis, shows: Reported) {
        self.pace.succeeded(now);
        self.wake_at = now.saturating_add(self.interval);
        self.sent = Some(shows);
    }

    /// The beat did not reach Turso at `now`: the next waits out the backoff.
    fn failed(&mut self, now: Millis) {
        self.pace.failed(now);
        self.wake_at = self.pace.not_before();
    }

    /// There is no control database to report to yet: look again in a second.
    fn no_control(&mut self, now: Millis) {
        let again = Millis::new(1000).min(self.interval);
        self.wake_at = now.saturating_add(again);
    }
}

pub async fn heartbeat_loop(node: Arc<Node>) {
    let interval = Duration::from_secs(node.intervals().heartbeat);
    let mut last_disk = 0i64;
    let mut last_stats = 0i64;
    let mut last_quota = 0i64;
    // the leader's look at what its buckets hold, once an hour; a new term begins with a complete one
    let mut last_fill = 0i64;
    let mut fill_seen = azlin_proto::fill::Seen::default();
    let mut events_this_minute = (0i64, 0u32);
    let mut failing_since: Option<i64> = None;
    // whether the unread missing count was told already (once per spell, as an event)
    let mut meta_unread_told = false;
    // whether the events that wait for Turso were told already (once per spell)
    let mut events_wait = false;
    // a test asked for the SMART report at once, and no heartbeat carried it yet
    let mut smart_asked = false;
    let mut last_role = "";
    // the schedule of the beats ([`Beats`]): the first goes out as soon as the control plane
    // answers, not an interval after the start; a failed one waits out its backoff
    let origin = tokio::time::Instant::now();
    let clock = || Millis::from_duration(origin.elapsed());
    let mut beats = Beats::new(interval);
    loop {
        while !beats.due(clock(), reported(&node)) {
            tokio::time::sleep(beats.nap(clock())).await;
        }
        let shows = reported(&node);
        let m = node.raft.metrics();
        let role = role_of(&m).as_str();
        if role != last_role {
            if role == "leader" {
                status_event(
                    azlin_proto::events::EventKind::Leader,
                    format!("became leader in term {}", m.current_term),
                );
            }
            last_role = role;
        }
        let Some(client) = node.control.client() else {
            beats.no_control(clock());
            continue;
        };
        let t = now();
        let (ready, _) = node.is_ready();
        let (used, total) = node.store.usage();
        let slot = node.my_slot();
        // The pieces and the bytes repair can still rebuild. A lost chunk is reported by its
        // event, not as work left: counted here, it held every rollout for good and kept the
        // repair-stuck page up (ARCH27 K1-5, K1-10)
        let k = node.layout().k;
        let missing_read = node
            .sm
            .read(move |db| db.missing_rebuildable(Some(slot), k, MISSING_SCAN))
            .await;
        let mut bytes_left = node.repair.bytes_left.load(Ordering::Relaxed) as i64;
        let mut rate = node.repair.rate.load(Ordering::Relaxed) as i64;
        // with shard disks, the placement-group engine's backlog counts too; its groups short
        // of shards go out in its own report (`pg_health`), which the readers count beside the
        // pieces ([`azlin_proto::control::NodeStatus::pg_short_groups`])
        let pg = node.shards.get().map(|_| node.pg.health());
        if let Some(h) = &pg {
            bytes_left = bytes_left.saturating_add(i64::try_from(h.bytes_left).unwrap_or(i64::MAX));
            rate = rate.saturating_add(i64::try_from(h.rate).unwrap_or(i64::MAX));
        }
        let (missing, unread) = reported_missing(missing_read);
        match unread {
            Some(e) if !meta_unread_told => {
                crate::event!(
                    log::Level::Error,
                    "meta_corrupt",
                    "meta.db does not read the missing pieces ({e}): the heartbeat reports them as unknown (-1), which keeps the rollout gate closed"
                );
                meta_unread_told = true;
            }
            Some(_) => {}
            None => meta_unread_told = false,
        }
        let eta = if rate > 0 { bytes_left / rate } else { 0 };
        let shard_disks = node
            .shards
            .get()
            .map(|svc| svc.store.stats())
            .unwrap_or_default();
        let failed = failed_labels(
            node.store.failed_disks(),
            shard_disks.into_iter().map(|d| (d.label, d.failed)),
        );
        let mut report = Report::new(
            node.node_id as i64,
            Stmt::new(
            "insert into node_status(node_id, release, role, term, applied_index, missing_pieces, repair_bytes_left, repair_rate, repair_eta, last_scrub_at, disk_used, disk_total, started_at, ready, reported_at, failed_disks) \
             values(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16) on conflict(node_id) do update set release=excluded.release, role=excluded.role, term=excluded.term, applied_index=excluded.applied_index, \
             missing_pieces=excluded.missing_pieces, repair_bytes_left=excluded.repair_bytes_left, repair_rate=excluded.repair_rate, repair_eta=excluded.repair_eta, last_scrub_at=excluded.last_scrub_at, \
             disk_used=excluded.disk_used, disk_total=excluded.disk_total, started_at=excluded.started_at, ready=excluded.ready, reported_at=excluded.reported_at, failed_disks=excluded.failed_disks",
            args![
                node.node_id as i64,
                node.release.clone(),
                role_of(&m).as_str(),
                m.current_term as i64,
                m.last_applied.as_ref().map(|l| l.index as i64),
                missing,
                bytes_left,
                rate,
                eta,
                node.repair.last_scrub_at.load(Ordering::Relaxed) as i64,
                used as i64,
                total as i64,
                node.started_at,
                ready,
                t,
                failed.join(",")
            ],
        ),
        );
        // Events: at most 60 per minute per node, repeats folded. What does not go out now waits
        // in the queue. The scrubber keeps the block's node addresses readable; logship's list of
        // them is read again every minute.
        if events_this_minute.0 != t / 60 {
            crate::util::logging::EVENT_SCRUB.keep_allow_file(std::path::Path::new(
                crate::util::logging::LOGSHIP_ALLOW_FILE,
            ));
        }
        // a burst of refused admin logins: its count, once a minute (n26)
        if let Some(line) = LOGIN_REFUSALS.due(t) {
            log::warn!(target: "azlin::admin_login", "{line}");
        }
        {
            let mut queue = pending();
            for e in crate::util::logging::take_events()
                .into_iter()
                .chain(take_status_events())
            {
                queue.push(e);
            }
        }
        if events_this_minute.0 != t / 60 {
            events_this_minute = (t / 60, 0);
        }
        // a test can ask for the report now, to see fake SMART counters climb in seconds; it stays
        // asked until a heartbeat that carries it went out
        if node.store.faults.take_smart_report() {
            smart_asked = true;
        }
        let disk_due = smart_asked || t - last_disk >= 3600;
        if disk_due {
            for d in node.store.disks() {
                let smart = super::repair::smart_snapshot(&d.dir);
                report.row(&DiskHealthRow {
                    disk: &d.label,
                    at: UnixSecs::new(t),
                    healthy: !d.failed.load(Ordering::Relaxed) && smart.healthy,
                    smart: &smart,
                });
            }
        }
        let turn = stats_turn(m.state == openraft::ServerState::Leader, t, last_stats);
        if turn == StatsTurn::Drop {
            last_stats = t;
            let _ = node.stats.take_window();
        }
        // the window of a row that is built stays reserved until the heartbeat that carries it
        // went out: it goes back into the counters when meta.db does not read now or the send
        // fails (REVIEW28 B2-8), and `last_stats` is 0 then, so the next beat builds it again
        let mut stats_row_built = false;
        if turn == StatsTurn::Report {
            last_stats = t;
            let window = node.stats.reserve_window();
            let figures = window.figures();
            let control = node.control.get();
            let own = control.block().map(|b| b.id).unwrap_or(0);
            let slots = node.layout().n() as u32;
            let stats = node
                .sm
                .read(move |db| read_block_stats(db, &control.snap, own, slots))
                .await;
            match stats {
                Ok((blocks, garbage)) => {
                    for row in block_stats_rows(blocks, garbage, own, figures) {
                        report.row(&row);
                    }
                    report.window(window);
                    stats_row_built = true;
                }
                // unread: no row this round (a row of 0s would break the growth series and the
                // capacity ETA); the next heartbeat tries again
                Err(e) => {
                    log::warn!(target: "azlin::heartbeat", "block stats: meta.db does not read ({e}); none this round");
                    last_stats = 0;
                    // `window` is dropped here: its counts are back in the counters
                }
            }
        }
        let quota_due = m.state == openraft::ServerState::Leader && t - last_quota >= 3600;
        if quota_due {
            report.extend(QUOTA_USAGE_TABLE, quota_usage_stmts(&node, t).await);
        }
        // the node's own row is the beat: a rider the database refuses (the next lines) fails its
        // own signal and never this (X-DELTA-NODE-DATA-13)
        let delivered = client.execute_many(report.status_stmts()).await;
        if let Err(e) = &delivered {
            if failing_since.is_none() {
                log::warn!(target: "azlin::heartbeat", "heartbeat to Turso failed: {e} (a report of {})", report.tables());
                failing_since = Some(t);
            }
            // the report is dropped below: its window goes back, and the hourly rows and the
            // five-minute row are built again by the next beat
            if stats_row_built {
                last_stats = 0;
            }
        } else {
            failing_since = None;
            // The secondary statements, each a request of its own so that a database without the
            // column or table refuses it alone and keeps the heartbeat whole; a failing one is
            // counted per spell, shown in `/admin/status` and told after three beats
            // (ARCH28 AR3-7, X-AR3-D18).
            let mut sent: Vec<&'static str> = Vec::new();
            // the heartbeat on the control database's clock (ARCH27 K8-5, K8-9): first, so its
            // two stamps are a round trip apart
            let received = [received_stmt(node.node_id as i64, now())];
            send_signal(client, SIGNAL_RECEIVED_AT, &received, &mut sent).await;
            // the same facts under the signature of this server: azctl decides with these alone
            let counted = word::Counted {
                ready,
                role: role_of(&m),
                missing,
                bytes_left,
                rate,
                used,
                total,
                failed: &failed,
                placed: pg.as_ref(),
                group_key: word::group_key(&node).await,
            };
            let facts = word::facts(&node, &m, counted, now());
            match azlin_proto::server_word::SignedFacts::sign(&facts, &node.store_keys) {
                Ok(word) => {
                    send_signal(client, SIGNAL_WORD, &[word.stmt()], &mut sent).await;
                }
                Err(e) => fail_signal(SIGNAL_WORD, Failure::Rejected, false, &e, &mut sent),
            }
            if let Some(until) = super::node_token::ends(client).await {
                let set = Stmt::new(
                    "update node_status set token_until = ?1 where node_id = ?2",
                    args![until, node.node_id as i64],
                );
                send_signal(client, SIGNAL_TOKEN_UNTIL, &[set], &mut sent).await;
            }
            // what the node knows about itself, for the watcher's alerts
            let set = conditions_stmt(node.node_id as i64, &node_conditions(&node));
            send_signal(client, SIGNAL_CONDITIONS, &[set], &mut sent).await;
            // the Raft protocol this node speaks: what a bucket move waits for (OD21)
            let protocol = [raft_protocol_stmt(node.node_id as i64)];
            send_signal(client, SIGNAL_RAFT_PROTOCOL, &protocol, &mut sent).await;
            // which map this node holds: how `azctl map progress` sees a new one spread. The number and the hash go in one
            // statement, so a reader never sees the number of one map beside the hash of another
            let held = node.control.map().and_then(|m| m.memory());
            if let Some(Ok(mark)) = held.map(|held| held.mark()) {
                let set = Stmt::new(
                    "update node_status set map_epoch = ?1, map_hash = ?2 where node_id = ?3",
                    args![
                        mark.number().get(),
                        mark.hash().to_string(),
                        node.node_id as i64
                    ],
                );
                send_signal(client, SIGNAL_MAP_EPOCH, &[set], &mut sent).await;
            }
            // the leader's record of each read-only bucket's bytes at its freeze (CONTRACT27):
            // a database before the table refuses these alone
            if m.state == openraft::ServerState::Leader {
                let (frozen, gens) = frozen_stmts(&node, t).await;
                let written = frozen.is_empty()
                    || send_signal(client, SIGNAL_BUCKET_FROZEN, &frozen, &mut sent).await;
                // the versions the records are of, once the records are in
                if written {
                    let ((), saved) = node.frozen_gens.update(|k| *k = gens);
                    if let Err(e) = saved {
                        log::warn!(target: "azlin::heartbeat", "{FROZEN_FILE}: {e}");
                    }
                }
                if t - last_fill >= 3600 {
                    if let Some((rows, seen)) = fill_stmts(&node, &fill_seen, t).await {
                        let written = rows.is_empty()
                            || send_signal(client, SIGNAL_BUCKET_FILL, &rows, &mut sent).await;
                        if written {
                            fill_seen = seen;
                            last_fill = t;
                        }
                    }
                }
            } else {
                last_fill = 0;
                fill_seen = azlin_proto::fill::Seen::default();
            }
            // the placement groups' health (histogram, backlog, scrubs, compaction), for
            // `azctl status` and the daily report while the node is out of reach. A report that
            // does not serialise is a failing signal, never an empty string in the column.
            if let Some(h) = &pg {
                match serde_json::to_string(h) {
                    Ok(body) => {
                        let set = Stmt::new(
                            "update node_status set pg_health = ?1 where node_id = ?2",
                            args![body, node.node_id as i64],
                        );
                        send_signal(client, SIGNAL_PG_HEALTH, &[set], &mut sent).await;
                    }
                    Err(e) => {
                        fail_signal(SIGNAL_PG_HEALTH, Failure::Rejected, false, &e, &mut sent)
                    }
                }
            }
            // The riders - the disk health, the block stats, the quota rows - a request a table
            // after the secondary statements: the cadences count from now for a rider that went out
            // or that the database refused for good (the spell tells it), and a rider that did not
            // get there is built and sent again by the next beat
            let fates = send_riders(client, &mut report, &mut sent).await;
            // a cadence that came due with nothing to send (no disks, no buckets) is done all the
            // same, as it was when the whole report went out
            let carried = |table: &str| fates.iter().any(|(t, _)| *t == table);
            if disk_due && !carried(DiskHealthRow::TABLE) {
                last_disk = t;
                smart_asked = false;
            }
            if quota_due && !carried(QUOTA_USAGE_TABLE) {
                last_quota = t;
            }
            for (table, went) in fates.iter().copied() {
                match cadence_move(table, went) {
                    Move::DiskDone => {
                        last_disk = t;
                        smart_asked = false;
                    }
                    Move::QuotaDone => last_quota = t,
                    Move::StatsAgain => last_stats = 0,
                    Move::Stay => {}
                }
            }
            // a signal this beat did not send (a follower's records, a node without a map) is
            // not failing
            signal_health().retain_sent(&sent);
        }
        let budget = 60usize.saturating_sub(events_this_minute.1 as usize);
        match send_events(client, &PENDING, node.node_id as i64, budget).await {
            Delivery::Sent(went_out) => {
                events_this_minute.1 = events_this_minute.1.saturating_add(went_out as u32);
                events_wait = false;
            }
            // told once per spell, and only when they really wait (the heartbeat's own failure
            // says nothing of the events)
            Delivery::Waiting(why) => {
                if !events_wait {
                    let queued = pending().len();
                    log::warn!(target: "azlin::heartbeat", "{queued} event(s) wait in the queue for the next beat: the control database's answer was {}", why.name());
                    events_wait = true;
                }
            }
            // told by send_events, with the count
            Delivery::Dropped(..) => {}
        }
        // the interval counts from the end of the beat; a failed beat waits out its backoff
        match delivered {
            Ok(_) => beats.succeeded(clock(), shows),
            Err(_) => beats.failed(clock()),
        }
    }
}

/// One beat's send of the queued events to the control database: the next `budget` of them
/// ([`EventQueue::batch`]), and what became of them ([`Delivery`], `Sent` with how many rows went
/// out). A send that fails leaves the batch in `queue` for the next beat, unless the database
/// judged its rows ([`EventQueue::delivered`]): an event the outage itself raises (`tls_pin`, a
/// certificate the node refuses) still goes out when the database is trusted and back.
pub async fn send_events<H: azlin_proto::hrana::HttpPost>(
    client: &azlin_proto::hrana::Client<H>,
    queue: &Mutex<EventQueue>,
    node_id: i64,
    budget: usize,
) -> Delivery {
    let locked = || queue.lock().unwrap_or_else(|p| p.into_inner());
    let batch = locked().batch(budget);
    if batch.is_empty() {
        return Delivery::Sent(0);
    }
    let rows: Vec<Stmt> = batch
        .iter()
        .map(|q| {
            // sent again after a lost answer or a failed statement: each row once (K2-7)
            azlin_proto::stmts::node_event_once(
                node_id,
                azlin_proto::units::UnixSecs::new(q.at),
                &q.level,
                &q.kind,
                &q.message,
                q.count,
            )
        })
        .collect();
    let sent = client.execute_many(&rows).await;
    let delivery = locked().delivered(&sent);
    if let (Delivery::Dropped(n, _), Err(e)) = (&delivery, &sent) {
        log::warn!(target: "azlin::heartbeat", "a batch of {n} events was refused {EVENT_SEND_TRIES} times and dropped (counted): {e}");
    }
    match delivery {
        // the rows that went out, the summary of what was dropped before included
        Delivery::Sent(_) => Delivery::Sent(batch.len()),
        other => other,
    }
}

/// What the node knows about itself for the watcher's alerts (`node_status.conditions`): its own
/// statement, so a database without the column keeps the heartbeat whole.
/// The heartbeat's Raft protocol of this build (`azlin_proto::raft::PROTOCOL`): `azctl bucket
/// move` waits until every node of both blocks reads DeleteMoved and PutIfMoved (OD21).
pub fn raft_protocol_stmt(node_id: i64) -> Stmt {
    Stmt::new(
        "update node_status set raft_protocol = ?1 where node_id = ?2",
        args![i64::from(azlin_proto::raft::PROTOCOL), node_id],
    )
}

/// The heartbeat stamped by the control database's own clock (`received_at`, ARCH27 K8-5, K8-9),
/// with `reported_at` stamped again by this node at `node_now`: the two differ by this node's
/// clock offset and one round trip, and a reader judges the heartbeat's age on the database's
/// clock alone ([`azlin_proto::control::Heard`]).
pub fn received_stmt(node_id: i64, node_now: i64) -> Stmt {
    Stmt::new(
        format!(
            "update node_status set reported_at = ?1, received_at = {} where node_id = ?2",
            azlin_proto::control::DB_NOW_SQL
        ),
        args![node_now, node_id],
    )
}

pub fn conditions_stmt(node_id: i64, c: &azlin_proto::alerts::NodeConditions) -> Stmt {
    Stmt::new(
        "update node_status set conditions = ?1 where node_id = ?2",
        args![c.to_json(), node_id],
    )
}

/// What `node` knows about itself now: its resolver, init's firewall and clock, the age of its
/// copy of the control tables (the test fault that ages the copy counts too).
fn node_conditions(node: &Node) -> azlin_proto::alerts::NodeConditions {
    let (firewall_failed_since, time_sync_failed_since) = super::netops::init_conditions();
    let fetched = node.control.get().snap.fetched_at;
    let extra = node.control.extra_age.load(Ordering::Relaxed);
    azlin_proto::alerts::NodeConditions {
        dns_stale_since: node.dns.oldest_stale_since(),
        dns_fallback_since: node.dns.fallback_since(),
        firewall_failed_since,
        time_sync_failed_since,
        control_at: (fetched > 0).then(|| fetched.saturating_sub(extra)),
        dc_away_since: node.maps.dc_away_since(),
        dc_down_ago: node.maps.dc_down_ago(),
        memory_unread_since: node.pressure.unread_since().map(UnixSecs::get),
    }
}

/// When the node's Turso token ends (its `exp`), for `node_status.token_until`.
pub fn token_until(token: Option<&str>) -> Option<i64> {
    azlin_proto::hrana::jwt_exp(token?)
}

/// Whether `/admin/purge-moved` may purge a bucket's copy here. Only a copy this block holds as
/// moved away (a signed `bucket_move` knob, the row on another block) qualifies, seven days after
/// the switch, or earlier when the operator asked (`bucket move --finish --yes`), and never while
/// the move's sweep is pending (`sweep_pending`: its freeze knob is still there; the sweep reads
/// this copy, OD21). The data lives on the new block, so this is not an early purge of live data.
pub fn purge_moved_allowed(
    moved_away: bool,
    switched_at: Option<i64>,
    now: i64,
    early: bool,
    sweep_pending: bool,
) -> Result<(), String> {
    if !moved_away {
        return Err("not a moved-away copy on this block".into());
    }
    if sweep_pending {
        return Err("the move's sweep is pending (its freeze knob is still there): it reads this copy; `azctl bucket move` runs it".into());
    }
    let Some(at) = switched_at else {
        return Err("the move's knob names no switch time".into());
    };
    if early || now.saturating_sub(at) >= 7 * 86_400 {
        Ok(())
    } else {
        Err(format!(
            "the old copy is kept 7 days after the switch ({} s so far); `early` to purge now",
            now.saturating_sub(at)
        ))
    }
}

/// Whether `/admin/purge-archived` may drop a bucket's live copy here at `now`: only a locked
/// bucket (unpaid past its read-only time), and only with the signed knob that says an operator
/// exported its files to offline storage and read every one of them back
/// ([`azlin_proto::control::bucket_archive_key`]) - and not longer ago than the knob says it is
/// good for (B4-16: a read-back of a disk that was moved since says nothing of the disk now; the
/// off-site copy follows the purge within hours, so the offline disk is then the only copy). The
/// files live on the archive disk, so this is not a deletion of data.
pub fn purge_archived_allowed(
    bucket: Option<&azlin_proto::control::Bucket>,
    knob: Option<&str>,
    now: UnixSecs<NodeClock>,
) -> Result<(), String> {
    let Some(b) = bucket else {
        return Err("no such bucket on this block".into());
    };
    if b.deleted_at.is_some() {
        return Err("the bucket is deleted".into());
    }
    if !b.is_archived() {
        return Err(
            "the bucket is not locked: only a locked drive's live copy moves to offline storage"
                .into(),
        );
    }
    let Some(v) = knob else {
        return Err(
            "no verified export: `azctl archive verify`, then `azctl archive release-live`".into(),
        );
    };
    let Some(k) = azlin_proto::control::parse_archive_knob(v) else {
        return Err(format!("the archive knob does not read: {v:?}"));
    };
    azlin_proto::control::archive_knob_current(&k, now)
}

/// How many events wait for Turso at most; past it the oldest go, counted.
pub const EVENT_QUEUE_MAX: usize = 2000;
/// Refused sends of one batch, in a row, before it is dropped (a row Turso refuses must not stop
/// every later event). Only an answer that judged the rows is a refusal ([`EventQueue::delivered`]).
const EVENT_SEND_TRIES: u32 = 3;

/// What became of one beat's batch of events (ARCH28 AR3-7, RF13): the one answer to "did it go,
/// does it wait, is it gone", decided in [`EventQueue::delivered`] and nowhere else.
#[derive(Debug)]
pub enum Delivery {
    /// The batch is in `node_events`: this many queued events left the queue.
    Sent(usize),
    /// Nothing went out and the batch stays for the next beat: the database was not reached, was
    /// failing, refused this node (a token, a quota, a rate), or answered what does not read - but
    /// judged no row. The queue is bounded and counts what it evicts, so waiting costs the memory
    /// of that many events and no more.
    Waiting(azlin_proto::outcome::Failure),
    /// The database judged the rows and refused them [`EVENT_SEND_TRIES`] beats running: this many
    /// events are gone, counted in the next batch's summary. The witness is the one licence to drop.
    Dropped(usize, azlin_proto::outcome::Judged),
}

/// One folded event on its way to `node_events`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct QueuedEvent {
    /// `warn`, `error` or `info`.
    pub level: String,
    /// The `node_events.kind` column.
    pub kind: String,
    /// The text, cut to 500 characters.
    pub message: String,
    /// How many times this kind and message came while queued (repeats fold into one row).
    pub count: i64,
    /// Unix seconds of the first one.
    pub at: i64,
}

/// The events that did not reach Turso yet: repeats folded, bounded, the dropped ones counted and
/// reported with the next batch.
#[derive(Default)]
pub struct EventQueue {
    /// The events waiting, oldest first, at most [`EVENT_QUEUE_MAX`].
    items: VecDeque<QueuedEvent>,
    /// Events dropped since the last batch that went out.
    dropped: u64,
    /// Refused sends of the current batch. After [`EVENT_SEND_TRIES`] the batch is dropped.
    failures: u32,
    /// Where the last batch's events stand in the queue, so `sent` and `failed` know what to
    /// remove.
    last_picks: Vec<usize>,
}

/// The file in the state home where a node that updates or stops leaves the events it
/// has not sent; the next start queues them again (LEDGER ST-18).
pub const UNSENT_FILE: &str = "events-unsent.json";

/// [`UNSENT_FILE`]'s content.
#[derive(serde::Serialize, serde::Deserialize)]
struct Unsent {
    dropped: u64,
    events: Vec<QueuedEvent>,
}

/// The events the heartbeat has not sent yet: a static, so an update or a stop can leave them on
/// the first disk ([`save_unsent`]).
static PENDING: Mutex<EventQueue> = Mutex::new(EventQueue::new());

fn pending() -> std::sync::MutexGuard<'static, EventQueue> {
    PENDING.lock().unwrap_or_else(|p| p.into_inner())
}

/// Where `node` leaves its unsent events: beside the release floor in its state home.
pub fn unsent_path(node: &Node) -> std::path::PathBuf {
    node.home.file(super::state::StateFile::EventsUnsent)
}

/// Moves every event not sent yet (queued for the heartbeat, and still in the log's and the status
/// events' buffers) into `path`: the node ends for its new release or stops. How many.
pub fn save_unsent(path: &std::path::Path) -> usize {
    let mut q = pending();
    for e in crate::util::logging::take_events()
        .into_iter()
        .chain(take_status_events())
    {
        q.push(e);
    }
    match q.save(path) {
        Ok(n) => n,
        Err(e) => {
            log::warn!(target: "azlin::heartbeat", "{}: {e}; the unsent events are lost", path.display());
            0
        }
    }
}

/// Queues again what the previous run left in `path` (the start).
pub fn load_unsent(path: &std::path::Path) -> usize {
    pending().restore(path)
}

/// The largest unsent-events file a start reads back: a full queue of 500-character events.
const UNSENT_MAX_BYTES: u64 = 4 * 1024 * 1024;

impl EventQueue {
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// An empty queue (the heartbeat's is a static).
    pub const fn new() -> EventQueue {
        EventQueue {
            items: VecDeque::new(),
            dropped: 0,
            failures: 0,
            last_picks: Vec::new(),
        }
    }

    /// Writes every queued event and the dropped count to `path`, emptying the queue; how many
    /// events it wrote. An empty queue writes nothing.
    pub fn save(&mut self, path: &std::path::Path) -> std::io::Result<usize> {
        let n = self.items.len();
        if n == 0 && self.dropped == 0 {
            return Ok(0);
        }
        let unsent = Unsent {
            dropped: self.dropped,
            events: self.items.iter().cloned().collect(),
        };
        let body = serde_json::to_vec(&unsent).map_err(std::io::Error::other)?;
        crate::util::durable::DurableFile::secret(path).replace(&body)?;
        self.items.clear();
        self.dropped = 0;
        self.failures = 0;
        self.last_picks.clear();
        Ok(n)
    }

    /// Queues again the events a previous run saved at `path` (behind those queued now), and
    /// removes the file; how many came back. A file that does not read is dropped.
    pub fn restore(&mut self, path: &std::path::Path) -> usize {
        let Ok(bytes) = crate::util::safe_fs::read_regular(path, UNSENT_MAX_BYTES) else {
            return 0;
        };
        // removed with its directory synced: after a power cut the events are not sent again
        if let Err(e) = crate::util::durable::DurableFile::new(path).remove() {
            log::warn!(target: "azlin::heartbeat", "{}: {e}", path.display());
        }
        let unsent: Unsent = match serde_json::from_slice(&bytes) {
            Ok(u) => u,
            Err(e) => {
                log::warn!(target: "azlin::heartbeat", "{}: {e}; the previous run's unsent events are lost", path.display());
                return 0;
            }
        };
        self.dropped = self.dropped.saturating_add(unsent.dropped);
        let n = unsent.events.len();
        for e in unsent.events {
            if self.items.len() >= EVENT_QUEUE_MAX {
                self.dropped = self.dropped.saturating_add(1);
            } else {
                self.items.push_back(e);
            }
        }
        n
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Queues `e` for `node_events`. Its message is scrubbed first, then cut to 500 characters:
    /// a cut first could leave the front half of a client address that the scrubber no longer
    /// recognises.
    pub fn push(&mut self, e: crate::util::logging::Event) {
        let message: String = crate::util::logging::EVENT_SCRUB
            .scrub(&e.message)
            .chars()
            .take(500)
            .collect();
        if let Some(q) = self
            .items
            .iter_mut()
            .find(|q| q.kind == e.kind && q.message == message)
        {
            q.count = q.count.saturating_add(1);
            return;
        }
        if self.items.len() >= EVENT_QUEUE_MAX {
            // the flood drops itself: the oldest event of the kind with the most queued (of equal
            // ones a warning's kind), so a lone error the watcher pages on and a lone warning stay
            // (three-disks-die, TESTROUND28: 8 800 distinct `log` errors evicted every
            // `offsite_repair` warning the moment the next error came)
            let mut sizes: Vec<(&str, bool, usize)> = Vec::new();
            for q in &self.items {
                let error = q.level == "error";
                match sizes
                    .iter_mut()
                    .find(|(k, e, _)| *k == q.kind && *e == error)
                {
                    Some((_, _, n)) => *n += 1,
                    None => sizes.push((q.kind.as_str(), error, 1)),
                }
            }
            let at = sizes
                .iter()
                .max_by_key(|(_, error, n)| (*n, !*error))
                .and_then(|(k, error, _)| {
                    self.items
                        .iter()
                        .position(|q| q.kind == *k && (q.level == "error") == *error)
                })
                .unwrap_or(0);
            if self.items.remove(at).is_some() {
                self.dropped = self.dropped.saturating_add(1);
            }
        }
        self.items.push_back(QueuedEvent {
            level: e.level.to_string().to_lowercase(),
            kind: e.kind,
            message,
            count: 1,
            at: e.at,
        });
    }

    /// The queued events as they stand, none picked (the heartbeat's batch is not touched): what
    /// `GET /admin/events` shows of the events already moved off the log's buffer.
    pub fn peek(&self) -> Vec<QueuedEvent> {
        self.items.iter().cloned().collect()
    }

    /// The next `budget` events, and one that says how many were dropped since the last send.
    /// The kinds take turns, each round the next event of every kind, the errors' kinds first
    /// (then the kind with the oldest event first), each kind oldest first: an error goes out in
    /// the first round, and a flood of one kind, errors included, does not hold back the first
    /// event of another.
    pub fn batch(&mut self, budget: usize) -> Vec<QueuedEvent> {
        // (an error, the kind) and its events' places, the errors' kinds first
        let mut kinds: Vec<(bool, &str, Vec<usize>)> = Vec::new();
        for (i, q) in self.items.iter().enumerate() {
            let error = q.level == "error";
            match kinds
                .iter_mut()
                .find(|(e, k, _)| *e == error && *k == q.kind)
            {
                Some((_, _, of)) => of.push(i),
                None => kinds.push((error, q.kind.as_str(), vec![i])),
            }
        }
        kinds.sort_by_key(|(error, _, _)| !*error);
        let rounds = kinds.iter().map(|(_, _, of)| of.len()).max().unwrap_or(0);
        let picks: Vec<usize> = (0..rounds)
            .flat_map(|r| {
                kinds
                    .iter()
                    .filter_map(|(_, _, of)| of.get(r).copied())
                    .collect::<Vec<_>>()
            })
            .take(budget)
            .collect();
        self.last_picks = picks;
        let mut v: Vec<QueuedEvent> = self
            .last_picks
            .iter()
            .filter_map(|&i| self.items.get(i).cloned())
            .collect();
        if self.dropped > 0 && budget > 0 {
            v.push(QueuedEvent {
                level: "warn".into(),
                kind: "events_dropped".into(),
                message: format!(
                    "{} event(s) dropped: the queue holds {EVENT_QUEUE_MAX} while Turso does not take them",
                    self.dropped
                ),
                count: 1,
                at: now(),
            });
        }
        v
    }

    /// How many queued events the last batch held (the dropped summary not counted).
    pub fn last_batch(&self) -> usize {
        self.last_picks.len()
    }

    /// The first `n` events of the last batch went out.
    pub fn sent(&mut self, n: usize) {
        self.remove_picked(n);
        self.dropped = 0;
        self.failures = 0;
    }

    /// Takes the first `n` events of the last batch out of the queue.
    fn remove_picked(&mut self, n: usize) {
        let mut gone: Vec<usize> = self.last_picks.iter().take(n).copied().collect();
        // from the back, so each index still names its event
        gone.sort_unstable_by(|a, b| b.cmp(a));
        for i in gone {
            if self.items.remove(i).is_none() {
                break;
            }
        }
        self.last_picks.clear();
    }

    /// The last batch was refused, and the database judged its rows (`judged`): a row it refuses
    /// must not stop every later event, so the [`EVENT_SEND_TRIES`]-th refusal in a row drops the
    /// batch. The witness is how the type says that no other failure may drop one: a
    /// [`azlin_proto::outcome::Judged`] comes from a classified error and from nowhere else.
    pub fn failed(&mut self, judged: azlin_proto::outcome::Judged) -> Delivery {
        self.failures = self.failures.saturating_add(1);
        if self.failures < EVENT_SEND_TRIES {
            return Delivery::Waiting(azlin_proto::outcome::Failure::Rejected);
        }
        let n = self.last_picks.len();
        self.remove_picked(n);
        self.dropped = self.dropped.saturating_add(n as u64);
        self.failures = 0;
        Delivery::Dropped(n, judged)
    }

    /// What became of the last batch (`batch`) now that its send came back as `sent` - the only
    /// place a batch's fate is decided (REVIEW28 B2-3, ARCH28 AR3-7):
    /// - it went out: it leaves the queue;
    /// - the database judged its rows (a statement refused, a request it found wrong): a refusal,
    ///   [`EventQueue::failed`] counts it, and the third in a row drops the batch;
    /// - anything else waits for the next beat and ends the streak of refusals (two refusals, any
    ///   number of unanswered beats and one more refusal are not three in a row): a database that
    ///   was not reached (no connection, a certificate the node pins refused, a timeout), that is
    ///   failing (5xx), that refused the node itself (401, 403, 429) or whose answer does not read
    ///   has judged nothing. An event raised because the database is out of reach (`tls_pin`) was
    ///   dropped after three beats, before it could ever arrive (TESTROUND29 tls-pin-mismatch),
    ///   and a refused token dropped the events that would have explained it. The queue is
    ///   bounded and what overflows is counted ([`EVENT_QUEUE_MAX`]);
    /// - a database whose schema is behind this release (a table or a column the insert names is
    ///   not there: a stale azctl rolled out a newer image, an older backup was restored) judged
    ///   no ROW either: the statement is refused whatever the rows say, and every batch after it
    ///   would be dropped the same way while the heartbeat itself is whole. The batch waits for
    ///   `azctl schema apply` (the spell of its signal says so), as for a database not reached.
    ///
    /// A batch is a pipeline of independent statements: a failure of one of several comes back as
    /// a `Partial`, and what the database judged is the statement that failed.
    pub fn delivered<T>(&mut self, sent: &Result<T, azlin_proto::hrana::HranaError>) -> Delivery {
        use azlin_proto::outcome::{Classified, Judged};
        match sent {
            Ok(_) => {
                let n = self.last_batch();
                self.sent(n);
                Delivery::Sent(n)
            }
            Err(e) => {
                let cause = e.through_partial();
                match Judged::of(cause) {
                    // the schema being behind is no verdict on the rows (SCHEMA-MONEY2 23)
                    Some(_) if cause.is_schema_gap() => {
                        self.failures = 0;
                        Delivery::Waiting(cause.failure())
                    }
                    Some(judged) => self.failed(judged),
                    None => {
                        self.failures = 0;
                        Delivery::Waiting(cause.failure())
                    }
                }
            }
        }
    }
}

/// The node's "S3 over iroh" endpoint id: its Ed25519 identity, hex.
fn iroh_id(node: &Node) -> Option<String> {
    #[cfg(feature = "iroh")]
    {
        Some(azlin_proto::hex(
            node.store_keys.identity().verifying_key().as_bytes(),
        ))
    }
    #[cfg(not(feature = "iroh"))]
    {
        let _ = node;
        None
    }
}

/// The heartbeat's `failed_disks`: the labels of the data disks the block store or the shard
/// store (`(label, failed)` pairs) marked failed, each once, in label order.
fn failed_labels(
    block: Vec<String>,
    shard: impl IntoIterator<Item = (String, bool)>,
) -> Vec<String> {
    let mut all: std::collections::BTreeSet<String> = block.into_iter().collect();
    all.extend(
        shard
            .into_iter()
            .filter(|(_, failed)| *failed)
            .map(|(l, _)| l),
    );
    all.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ARCH27 K1-9 (RF6): the leader wrote the whole group's meta.db totals as its own block's
    /// `block_stats` row; in a cluster of several blocks the others showed no uptime and no growth,
    /// and the series jumped when leadership moved. Each block of the cluster gets its buckets'
    /// bytes; the leader's own block the rest, so the rows add up to the totals.
    #[test]
    fn k1_9_block_stats_split_the_groups_totals_by_block() {
        use azlin_proto::control::{Block, Bucket, ClusterBlock, ControlSnapshot};
        let bucket = |name: &str, block_id: i64| Bucket {
            name: name.into(),
            block_id,
            quota_bytes: azlin_proto::units::ByteSize::new(1 << 30),
            read_only: false,
            canary: false,
            created_at: 0,
            deleted_at: None,
            retention_days: azlin_proto::units::Days::new(14),
            lockdown_until: None,
            ban_until: None,
            read_only_reason: azlin_proto::control::ReadOnlyWhy::Unpaid,
        };
        let other = |id: i64| ClusterBlock {
            block: Block {
                id,
                name: format!("b{id}"),
                endpoint: String::new(),
                box_pubkey: String::new(),
                k: 2,
                m: 1,
                created_at: 0,
                backend: "local".into(),
            },
            key_sealed: None,
        };
        let snap = ControlSnapshot {
            buckets: vec![bucket("a", 1), bucket("b", 2), bucket("c", 9)],
            cluster_blocks: vec![other(2)],
            ..Default::default()
        };
        let usage = vec![
            ("a".to_string(), 100, 1),
            ("b".to_string(), 50, 2),
            ("c".to_string(), 7, 3),
            ("gone".to_string(), 3, 4),
        ];
        let rows = block_totals(&snap, 1, &usage, (160, 10));
        assert_eq!(
            rows.get(&2),
            Some(&(50, 2)),
            "K1-9: the cluster's other block got nothing: {rows:?}"
        );
        // its own buckets, one of a block outside the cluster and one no row names
        assert_eq!(rows.get(&1), Some(&(110, 8)));
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows.values().fold((0, 0), |a, v| (a.0 + v.0, a.1 + v.1)),
            (160, 10),
            "the rows add up to the group's totals"
        );
    }

    /// ARCH27 K11-1 (s3d's half) and RF10: the why of an admin change that did not happen came
    /// from init, toml or serde and went to azctl as it was. The answer goes through the
    /// scrubber's secret rules: no token, no seed; what failed and the operator's range stay.
    #[tokio::test]
    async fn k11_1_an_admin_error_answer_carries_no_secret() {
        use http_body_util::BodyExt;
        let jwt = "eyJhbGciOiJFZERTQSJ9.eyJhIjoicnciLCJleHAiOjE3NjB9.c2lnbmF0dXJl";
        for (e, status) in [
            (
                AdminError::CannotPersist(format!(
                    "line 3: control_token = \"{jwt}\"; seed = \"base64:QUJDREVGR0hJSktMTU5PUA==\""
                )),
                StatusCode::CONFLICT,
            ),
            (
                AdminError::BadRequest(format!("token: {jwt} for 84.23.4.5/32")),
                StatusCode::BAD_REQUEST,
            ),
        ] {
            let r = admin_error(&e);
            assert_eq!(r.status(), status);
            let body = r.into_body().collect().await.unwrap().to_bytes();
            let text = String::from_utf8_lossy(&body).to_string();
            assert!(!text.contains("c2lnbmF0dXJl"), "{text}");
            assert!(!text.contains("QUJDREVGR0hJSktMTU5PUA"), "{text}");
            assert!(text.contains("<redacted>"), "{text}");
        }
        let r = admin_error(&AdminError::BadRequest(format!(
            "token: {jwt} for 84.23.4.5/32"
        )));
        let body = r.into_body().collect().await.unwrap().to_bytes();
        assert!(String::from_utf8_lossy(&body).contains("84.23.4.5/32"));
    }

    /// ARCH27 C13 (NODEFRONT27 B01): azctl's admin client is reqwest with a preconfigured rustls
    /// config (the node's key pinned, ALPN http/1.1) while reqwest is built with http2, against an
    /// admin port that speaks HTTP/1.1 over TLS. Only chaos's `/health` ever went through it. Here
    /// the real admin TLS and HTTP/1.1 server answer the pinned client: a JSON document, twice on
    /// one connection, a POST with a body of 200 kB; a client pinned to another key gets nothing.
    #[tokio::test]
    async fn c13_the_pinned_admin_client_speaks_http1_over_the_admin_tls_beyond_health() {
        use super::super::cluster::tls::{
            admin_client_config, admin_server_config, node_identity, AdminClients,
        };
        crate::util::install_crypto_provider();
        let node = azlin_proto::keys::Seed::generate().identity();
        let (cert, key) = node_identity(&node, "n1").unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(
            admin_server_config(cert, key, AdminClients::Anyone).unwrap(),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        // the waiting port reads a step of its own: the process-wide one is named by every test of
        // the process, so its words could not be asserted here (X-DELTA-TESTFIX-7)
        static STEPS: StartSteps = StartSteps::new();
        let _own = own_steps(&STEPS);
        let _waiting = serve_waiting(listener, acceptor, 3);
        let pinned = |key: [u8; 32]| {
            reqwest::Client::builder()
                .use_preconfigured_tls(admin_client_config(key).unwrap())
                .timeout(Duration::from_secs(10))
                .build()
                .unwrap()
        };
        let client = pinned(node.verifying_key().to_bytes());
        for round in 0..2 {
            let r = client
                .get(format!("https://{addr}/admin/status"))
                .send()
                .await
                .unwrap_or_else(|e| panic!("round {round}: {e:?}"));
            assert_eq!(r.version(), reqwest::Version::HTTP_11, "ALPN http/1.1");
            assert_eq!(r.status().as_u16(), 503, "waiting for the control plane");
            let v: serde_json::Value = serde_json::from_str(
                &crate::util::http::text_capped(r, crate::util::http::ANSWER_MAX)
                    .await
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(v["disks"].as_array().map(Vec::len), Some(3), "{v}");
            assert_eq!(v["ready"], false);
            assert_eq!(
                v["reason"], FIRST_START_STEP,
                "round {round}: before any step is named the document says so"
            );
        }
        STEPS.begin("recovering meta.db: c13", std::time::Instant::now());
        let big = "x".repeat(200_000);
        let r = client
            .post(format!("https://{addr}/admin/fault"))
            .header("content-type", "application/json")
            .body(format!("{{\"pad\": \"{big}\"}}"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 503);
        let said = crate::util::http::text_capped(r, crate::util::http::ANSWER_MAX)
            .await
            .unwrap();
        // the answer to a POST of a waiting node is the step the start is at, in words, one line
        // (not a document): the port's own step, so no other test's words can stand here
        assert_eq!(
            said, "recovering meta.db: c13\n",
            "the waiting port says the step the start is at"
        );
        assert!(
            said.ends_with('\n') && said.trim_end().lines().count() == 1,
            "a line naming the step: {said:?}"
        );
        assert!(
            serde_json::from_str::<serde_json::Value>(&said).is_err(),
            "a POST is answered with text, not a document: {said:?}"
        );
        let stranger = azlin_proto::keys::Seed::generate().identity();
        let refused = pinned(stranger.verifying_key().to_bytes())
            .get(format!("https://{addr}/admin/status"))
            .send()
            .await;
        assert!(refused.is_err(), "another key's pin: {refused:?}");
    }

    /// A heartbeat goes out every interval, and at once when the node became ready, changed its
    /// Raft role or took a new map: right after `dev up` the first heartbeat (sent before the
    /// node was ready) said "not ready, learner, no map" for a whole interval, and `azctl
    /// status` showed the cluster degraded and `map progress` the map nowhere.
    #[test]
    fn a_heartbeat_goes_out_at_once_when_readiness_role_or_map_changed() {
        let i = Duration::from_secs(30);
        let starting = Reported {
            ready: false,
            role: "learner",
            map_epoch: None,
        };
        let serving = Reported {
            ready: true,
            role: "leader",
            map_epoch: Some(1),
        };
        let mut beats = Beats::new(i);
        assert!(
            beats.due(Millis::ZERO, starting),
            "the first beat after a start is at once"
        );
        // the report reached Turso showing `starting`: nothing changed, so the next is an interval on
        beats.succeeded(Millis::ZERO, starting);
        assert!(!beats.due(Millis::new(10_000), starting));
        assert!(!beats.due(Millis::new(29_999), starting));
        // the node became ready and took the lead: it goes out from the gap on, no later
        assert!(
            beats.due(Millis::new(3_000), serving),
            "a change is told at once"
        );
        assert!(
            beats.due(Millis::new(30_000), starting),
            "and every interval"
        );
    }

    /// REVIEW28 B2-1: a failed beat is not tried again before its backoff is over, whatever the node
    /// does. The loop took `sent` from the last beat that REACHED Turso, so a node whose state
    /// differed from it (a role change, a flapping readiness during an uplink loss) was "due" the
    /// moment the failure returned, and a database that failed at once was asked at round-trip
    /// speed for as long as it failed. Through the schedule the loop asks ([`Beats`], the pace of
    /// the shared `Pacer`): with a released node (30 s) the gap is 3 s and the backoff
    /// 1, 2, 4 s .. up to the interval, the longer of the two.
    #[test]
    fn a_failed_beat_waits_out_its_backoff_whatever_the_node_does() {
        let i = Duration::from_secs(30);
        let serving = Reported {
            ready: true,
            role: "leader",
            map_epoch: Some(1),
        };
        // the uplink is gone: not ready, a candidate, the same map
        let isolated = Reported {
            ready: false,
            role: "candidate",
            map_epoch: Some(1),
        };
        let mut beats = Beats::new(i);
        beats.succeeded(Millis::ZERO, serving);
        // a good beat: the node's change goes out from the gap (3 s) on, not before
        assert!(!beats.due(Millis::new(1_000), isolated));
        assert!(!beats.due(Millis::new(2_999), isolated));
        assert!(beats.due(Millis::new(3_000), isolated));
        // that beat fails at t = 3 s: whatever the node shows, the wait is over at 6 s (the gap)
        beats.failed(Millis::new(3_000));
        for node in [serving, isolated] {
            assert!(!beats.due(Millis::new(3_000), node), "not at once");
            assert!(
                !beats.due(Millis::new(3_900), node),
                "not within the second"
            );
            assert!(!beats.due(Millis::new(5_999), node), "not within the gap");
            assert!(beats.due(Millis::new(6_000), node), "when the wait is over");
        }
        // and again and again: 3 s (the gap holds the first two), 4 s, 8 s, 16 s, then the interval
        let mut now = 6_000u64;
        let mut waits = Vec::new();
        for _ in 0..8 {
            beats.failed(Millis::new(now));
            let wait = beats.pace.wait(Millis::new(now)).get();
            assert!(
                !beats.due(Millis::new(now + wait - 1), isolated),
                "{waits:?}"
            );
            assert!(beats.due(Millis::new(now + wait), isolated), "{waits:?}");
            waits.push(wait);
            now += wait;
        }
        assert_eq!(
            waits,
            [3_000, 4_000, 8_000, 16_000, 30_000, 30_000, 30_000, 30_000],
            "doubling, never longer than the interval (HEARTBEAT_DOWN is four of them)"
        );
        // a hundred failures in a row do not overflow anything
        for _ in 0..100 {
            beats.failed(Millis::new(now));
        }
        assert_eq!(beats.pace.wait(Millis::new(now)).get(), 30_000);
        // the first beat that reaches Turso forgets the failures
        beats.succeeded(Millis::new(now + 30_000), isolated);
        assert_eq!(beats.pace.failures(), 0);
        assert!(!beats.due(Millis::new(now + 31_000), isolated), "the gap");
        assert!(
            beats.due(Millis::new(now + 33_000), serving),
            "a change after the gap"
        );
    }

    /// A node with no control database to report to looks again in a second, and a beat that
    /// is due is never due before the pacer is ready.
    #[test]
    fn a_node_without_a_control_database_looks_again_in_a_second() {
        let serving = Reported {
            ready: true,
            role: "leader",
            map_epoch: Some(1),
        };
        let mut beats = Beats::new(Duration::from_secs(30));
        assert!(beats.due(Millis::ZERO, serving));
        beats.no_control(Millis::ZERO);
        assert!(!beats.due(Millis::new(999), serving));
        assert!(beats.due(Millis::new(1_000), serving));
        // a short interval (a dev build): never later than the interval
        let mut beats = Beats::new(Duration::from_millis(500));
        beats.no_control(Millis::ZERO);
        assert!(beats.due(Millis::new(500), serving));
        // the nap is a second at most, and never a spin
        let beats = Beats::new(Duration::from_secs(30));
        assert_eq!(beats.nap(Millis::ZERO), Duration::from_millis(10));
        let mut beats = Beats::new(Duration::from_secs(30));
        beats.succeeded(Millis::ZERO, serving);
        assert_eq!(beats.nap(Millis::new(100)), Duration::from_secs(1));
        // an interval shorter than the gap (a test's): the nap is the pace's wait, not a spin
        let mut quick = Beats::new(Duration::from_millis(500));
        quick.succeeded(Millis::ZERO, serving);
        assert_eq!(quick.nap(Millis::new(600)), Duration::from_millis(400));
    }

    /// With placed storage a disk fails in the shard store, which the block store never sees:
    /// the heartbeat names it all the same, or the disk-failed page waits for the block store
    /// to touch the disk.
    #[test]
    fn a_disk_either_store_marked_failed_is_a_failed_disk_in_the_heartbeat() {
        let shard = [
            ("azlin-data11".to_string(), true),
            ("azlin-data2".to_string(), false),
            ("azlin-data3".to_string(), true),
        ];
        assert_eq!(
            failed_labels(vec!["azlin-data3".to_string()], shard),
            ["azlin-data11", "azlin-data3"]
        );
        assert!(failed_labels(Vec::new(), []).is_empty());
    }

    #[test]
    fn the_conditions_go_into_a_column_the_control_schema_has() {
        let c = azlin_proto::alerts::NodeConditions {
            dns_stale_since: Some(5),
            ..Default::default()
        };
        let s = conditions_stmt(7, &c);
        assert_eq!(
            s.sql,
            "update node_status set conditions = ?1 where node_id = ?2"
        );
        assert_eq!(
            s.args,
            args![r#"{"dns_stale_since":5}"#, 7i64],
            "the JSON, then the node"
        );
        let cols = azlin_proto::hrana::schema_columns(azlin_proto::schema::CTL_SET);
        assert!(cols
            .iter()
            .any(|(t, c, _)| t == "node_status" && c == "conditions"));
    }

    /// The events a node has not sent when it ends for a new release (process mode) or
    /// stops come back with its next start, folded counts and the dropped count kept (LEDGER
    /// ST-18: the event that names the new release was lost itself).
    #[test]
    fn unsent_events_survive_an_update_through_the_first_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(UNSENT_FILE);
        let mut q = EventQueue::default();
        q.push(err("piece_lost", "3 chunks have fewer than 4 shards"));
        q.push(ev("disk", "disk 2 is slow"));
        q.push(ev("disk", "disk 2 is slow"));
        let mut upgrade = ev(
            "upgrade",
            "ending, to be started as release 2026.10.29 (process mode)",
        );
        upgrade.level = log::Level::Info;
        q.push(upgrade);
        q.dropped = 4;
        let before = q.batch(60);
        assert_eq!(q.save(&path).unwrap(), 3);
        assert!(q.is_empty(), "saved, not kept twice");
        let mut next = EventQueue::default();
        next.push(ev("started", "started: release 2026.10.29"));
        assert_eq!(next.restore(&path), 3);
        assert!(!path.exists(), "read once");
        let after = next.batch(60);
        for e in before.iter().filter(|e| e.kind != "events_dropped") {
            assert!(after.contains(e), "{e:?} came back: {after:?}");
        }
        let dropped = after.iter().find(|e| e.kind == "events_dropped").unwrap();
        assert!(dropped.message.starts_with("4 "), "{}", dropped.message);
        assert_eq!(next.restore(&path), 0, "no file: nothing");
        std::fs::write(&path, b"not json").unwrap();
        assert_eq!(next.restore(&path), 0, "a damaged file is dropped");
        assert!(!path.exists());
    }

    /// A refused admin request is an event (ENTERPRISE27 n26): the first at once, then one line a
    /// minute with the count, the heartbeat logging what a burst left.
    #[test]
    fn refused_admin_logins_are_logged_at_once_then_counted_once_a_minute() {
        let r = LoginRefusals::new();
        let first = r.refused(1000, "198.51.100.7:50000", "a wrong token");
        let first = first.expect("the first refusal is logged at once");
        assert!(
            first.contains("198.51.100.7") && first.contains("a wrong token"),
            "{first}"
        );
        assert_eq!(r.refused(1010, "198.51.100.7:50001", "no token"), None);
        assert_eq!(r.refused(1020, "198.51.100.7:50002", "no token"), None);
        assert_eq!(r.due(1030), None, "within the minute");
        let later = r.due(1061).expect("the burst's count after a minute");
        assert!(later.starts_with("2 admin request(s) refused"), "{later}");
        assert!(later.contains("no token"), "{later}");
        assert_eq!(r.due(1200), None, "nothing left");
        let again = r
            .refused(1300, "203.0.113.9:4000", "no token")
            .expect("a minute later: at once");
        assert!(again.starts_with("1 admin request(s) refused"), "{again}");
    }

    fn ev(kind: &str, msg: &str) -> crate::util::logging::Event {
        crate::util::logging::Event {
            at: 100,
            level: log::Level::Warn,
            kind: kind.into(),
            message: msg.into(),
        }
    }

    fn err(kind: &str, msg: &str) -> crate::util::logging::Event {
        crate::util::logging::Event {
            level: log::Level::Error,
            ..ev(kind, msg)
        }
    }

    /// A flood of warnings must not hold back the errors the watcher pages on. Three disks
    /// pulled under load warned on every read that met them, the queue sent 60 events a minute
    /// oldest first, and the error that said chunks were lost reached Turso minutes after it
    /// was raised (chaos three-disks-die: no chunks-lost page within 3 minutes). The errors go
    /// out first, oldest first among them, and a full queue drops a warning before an error.
    #[test]
    fn errors_go_out_before_a_flood_of_warnings_and_are_dropped_last() {
        let mut q = EventQueue::default();
        for i in 0..500 {
            q.push(ev("disk", &format!("read v1@{i}: disk removed")));
        }
        q.push(err("piece_lost", "8 chunks have fewer than 4 shards"));
        let b = q.batch(60);
        assert_eq!((b.len(), b[0].kind.as_str()), (60, "piece_lost"));
        q.sent(q.last_batch());
        assert_eq!(q.len(), 441);
        assert!(
            q.batch(1000).iter().all(|e| e.kind == "disk"),
            "the error went out once"
        );
        let mut q = EventQueue::default();
        q.push(err("piece_lost", "first"));
        for i in 0..EVENT_QUEUE_MAX {
            q.push(ev("disk", &format!("w{i}")));
        }
        assert_eq!(q.len(), EVENT_QUEUE_MAX);
        assert_eq!(q.batch(1)[0].kind, "piece_lost", "the error stayed");
    }

    /// A full queue drops from the flood, not the lone warning: three disks died under load, 8 800
    /// distinct `log` errors filled the queue and each evicted the `offsite_repair` warning queued
    /// just before it (chaos three-disks-die, TESTROUND28: "silent failure: no node_events of kind
    /// offsite_repair").
    #[test]
    fn a_full_queue_of_errors_keeps_a_lone_warning() {
        let mut q = EventQueue::default();
        q.push(err("piece_lost", "42 chunks have fewer than 4 shards"));
        for i in 0..EVENT_QUEUE_MAX {
            q.push(err("log", &format!("r{i}: 503")));
        }
        q.push(ev(
            "offsite_repair",
            "chunk a came back from the off-site copy",
        ));
        for i in 0..100 {
            q.push(err("log", &format!("s{i}: 503")));
        }
        assert_eq!(q.len(), EVENT_QUEUE_MAX);
        let kinds: Vec<String> = q.batch(3).into_iter().map(|e| e.kind).collect();
        assert_eq!(
            kinds,
            ["piece_lost", "log", "offsite_repair", "events_dropped"]
        );
    }

    /// A flood of one kind of warning must not hold back the first of another. Three disks
    /// pulled under load: every failed read was a `request_error` of its own (each names its
    /// request), 300 of them queued at 60 a minute, and the `offsite_repair` events that said
    /// the copy gave the lost chunks back reached Turso five minutes late (chaos three-disks-die:
    /// "silent failure: no node_events of kind offsite_repair"). Each kind gets its turn.
    #[test]
    fn a_flood_of_one_kind_of_warning_does_not_hold_back_another_kind() {
        let mut q = EventQueue::default();
        for i in 0..300 {
            q.push(ev(
                "request_error",
                &format!("r{i} GetObject d-1: SlowDown"),
            ));
        }
        q.push(ev(
            "offsite_repair",
            "chunk a came back from the off-site copy",
        ));
        q.push(ev(
            "offsite_repair",
            "chunk b came back from the off-site copy",
        ));
        q.push(err("piece_lost", "2 chunks have fewer than 4 shards"));
        let b = q.batch(4);
        let kinds: Vec<&str> = b.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(
            kinds,
            [
                "piece_lost",
                "request_error",
                "offsite_repair",
                "request_error"
            ],
            "the error first, then the kinds in turn, each oldest first"
        );
        assert_eq!(b[1].message, "r0 GetObject d-1: SlowDown");
        assert_eq!(b[2].message, "chunk a came back from the off-site copy");
        q.sent(q.last_batch());
        let next: Vec<String> = q.batch(2).into_iter().map(|e| e.message).collect();
        assert_eq!(
            next,
            [
                "r2 GetObject d-1: SlowDown",
                "chunk b came back from the off-site copy"
            ]
        );
    }

    /// A flood of one kind of error must not hold back every warning either. Three disks failed
    /// under load: each refused request was logged at error level (its own request id, so none
    /// folded), 245 of them, and the `offsite_repair` warnings that said the copy gave the lost
    /// chunks back waited behind all of them at 60 events a minute (chaos three-disks-die, 10-28:
    /// "silent failure: no node_events of kind offsite_repair" after 121 s). Each round sends
    /// the next event of every kind, the errors' kinds first.
    #[test]
    fn a_flood_of_one_kind_of_error_does_not_hold_back_the_warnings() {
        let mut q = EventQueue::default();
        for i in 0..245 {
            q.push(err(
                "log",
                &format!("r{i}: resp=Response {{ status: 503 }}"),
            ));
        }
        q.push(err("piece_lost", "42 chunks have fewer than 4 shards"));
        q.push(ev(
            "offsite_repair",
            "chunk a came back from the off-site copy",
        ));
        let b = q.batch(60);
        let kinds: Vec<&str> = b.iter().take(3).map(|e| e.kind.as_str()).collect();
        assert_eq!(
            kinds,
            ["log", "piece_lost", "offsite_repair"],
            "every kind's first event in the first round, errors first"
        );
        assert_eq!(b.len(), 60);
        assert_eq!(b[0].message, "r0: resp=Response { status: 503 }");
    }

    #[test]
    fn only_a_moved_away_copy_is_purged_and_not_before_its_seven_days_unless_asked() {
        // The old copy must be purged through Raft. Deleting it through S3 would leave
        // tombstones under the bucket's retention on a block that stops loading the row once the
        // knob is gone, so they would stay for ever.
        let day = 86_400;
        assert!(
            purge_moved_allowed(false, Some(0), 30 * day, true, false).is_err(),
            "a bucket of this block"
        );
        assert!(
            purge_moved_allowed(true, Some(0), day, false, false).is_err(),
            "one day after the switch"
        );
        assert!(
            purge_moved_allowed(true, Some(0), day, true, false).is_ok(),
            "--finish --yes"
        );
        assert!(purge_moved_allowed(true, Some(0), 8 * day, false, false).is_ok());
        assert!(
            purge_moved_allowed(true, None, 8 * day, false, false).is_err(),
            "no switch time"
        );
        // the move's sweep is pending (its freeze knob is still there): the old copy is what the
        // sweep reads, and an empty one would make it delete every copy on the new block
        let pending = purge_moved_allowed(true, Some(0), 30 * day, true, true).unwrap_err();
        assert!(pending.contains("sweep"), "{pending}");
    }

    /// The heartbeat says which Raft protocol the node speaks, so `azctl bucket move` waits
    /// until every node of both blocks reads DeleteMoved and PutIfMoved (OD21) before its freeze.
    #[test]
    fn k8_9_the_heartbeat_is_stamped_by_the_control_database_s_clock() {
        // a node whose clock runs 700 s behind: its reported_at says so, received_at does not
        let behind = crate::util::now() - 700;
        let s = received_stmt(7, behind);
        assert_eq!(s.args, azlin_proto::args![behind, 7i64]);
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(
            "create table node_status(node_id integer primary key, reported_at integer, received_at integer); \
             insert into node_status(node_id, reported_at) values(7, 1);",
        )
        .unwrap();
        let changed = db.execute(&s.sql, rusqlite::params![behind, 7i64]).unwrap();
        assert_eq!(changed, 1, "{}", s.sql);
        let (reported, received): (i64, Option<i64>) = db
            .query_row(
                "select reported_at, received_at from node_status where node_id = 7",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(reported, behind);
        let received = received.expect("the database stamped received_at");
        assert!(
            (received - crate::util::now()).abs() <= 5,
            "{received}: the database's clock, not the node's"
        );
        let heard = azlin_proto::control::Heard::new(received + 20, Some(received), Some(reported));
        assert_eq!(heard.age(), Some(azlin_proto::units::Secs::new(20)));
        assert_eq!(heard.clock_offset(), Some(behind - received));
    }

    /// REVIEW28 P2-7: `block_stats.at` was the leader's own clock. The harness moved the survivors'
    /// clocks 330 s on, and the leader wrote a row stamped 330 s in the future that held `s3-errors` open
    /// long after the heal. The row is stamped by the control database's clock, like the heartbeat, and
    /// the statement takes no time of the node's at all.
    #[test]
    fn p2_7_a_block_stats_row_is_stamped_on_the_database_clock() {
        let s = block_stats_stmt(&BlockStatsRow {
            block_id: 1,
            bytes: 4096,
            objects: 3,
            garbage: Some(7),
            requests: Some(1_000),
            errors: Some(100),
            p50_ms: Some(5),
            p99_ms: Some(20),
        });
        assert!(
            s.sql.contains(azlin_proto::control::DB_NOW_SQL),
            "{}",
            s.sql
        );
        assert_eq!(
            s.args.len(),
            8,
            "no node time among the arguments: {:?}",
            s.args
        );
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(
            "create table block_stats (block_id integer not null, at integer not null, stored_bytes integer, \
             objects integer, garbage_bytes integer, requests integer, errors integer, p50_ms integer, \
             p99_ms integer, primary key (block_id, at));",
        )
        .unwrap();
        let params: Vec<rusqlite::types::Value> = s
            .args
            .iter()
            .map(|v| match v {
                azlin_proto::hrana::Value::Integer(i) => rusqlite::types::Value::Integer(*i),
                other => panic!("{other:?}"),
            })
            .collect();
        db.execute(&s.sql, rusqlite::params_from_iter(params))
            .unwrap();
        let (at, requests, p99): (i64, i64, i64) = db
            .query_row(
                "select at, requests, p99_ms from block_stats where block_id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert!(
            (at - crate::util::now()).abs() <= 5,
            "{at}: the database's clock"
        );
        assert_eq!((requests, p99), (1_000, 20));
        // a block whose S3 window is another leader's has no window of its own
        let other = block_stats_stmt(&BlockStatsRow {
            block_id: 2,
            bytes: 1,
            objects: 1,
            garbage: None,
            requests: None,
            errors: None,
            p50_ms: None,
            p99_ms: None,
        });
        assert_eq!(other.args.len(), 8);
    }

    /// REVIEW28 P2-8: only the leader called `take_window`, so a follower's counters grew for its whole
    /// uptime and the first row after it took the lead held days of requests and errors in one sample
    /// (a moderate error rate of the new leader diluted by the follower's history, or a bad hour as a
    /// follower paging for an old fault). A follower drops its window every five minutes; a new leader
    /// waits for the next five-minute mark, so its first row covers at most five minutes.
    #[test]
    fn p2_8_a_follower_drops_its_window_and_a_new_leader_starts_a_fresh_one() {
        assert_eq!(stats_turn(false, 300, 0), StatsTurn::Drop);
        assert_eq!(stats_turn(true, 300, 0), StatsTurn::Report);
        assert_eq!(stats_turn(true, 299, 0), StatsTurn::Wait);
        assert_eq!(stats_turn(false, 299, 0), StatsTurn::Wait);
        // dropped at t = 1000, leading at t = 1100: its first row comes at t = 1300, over 300 s at most
        assert_eq!(stats_turn(true, 1100, 1000), StatsTurn::Wait);
        assert_eq!(stats_turn(true, 1299, 1000), StatsTurn::Wait);
        assert_eq!(stats_turn(true, 1300, 1000), StatsTurn::Report);
        // a leader that stepped down keeps its pace as a follower
        assert_eq!(stats_turn(false, 1300, 1000), StatsTurn::Drop);
        // the drop is a `take_window`: what a follower recorded before it is in no later row
        let stats = Stats::default();
        for _ in 0..10 {
            stats.record("put", 5, false);
        }
        let dropped = stats.take_window();
        assert_eq!(dropped.0, 10);
        stats.record("put", 8, true);
        stats.record("get", 9, false);
        stats.record("get", 9, false);
        let (requests, errors, _, _) = stats.take_window();
        assert_eq!((requests, errors), (3, 1), "only what came after the drop");
        // the totals of /admin/status are not touched
        assert_eq!(stats.requests.load(Ordering::Relaxed), 13);
    }

    /// REVIEW28 B2-TS2: the block_stats write path was tested at its helpers only. The read the
    /// report is built from, the rows it makes and the unread case are functions the loop calls now:
    /// a healthy meta.db gives the own block's row with its totals and the garbage; a table that does
    /// not read is an error that names what did not read, and no row.
    #[test]
    fn b2_ts2_the_report_reads_totals_and_garbage_and_an_unread_table_makes_no_row() {
        use crate::s3d::meta::db::MetaDb;
        let snap = azlin_proto::control::ControlSnapshot::default();
        let db = MetaDb::open_memory().unwrap();
        let (blocks, garbage) =
            read_block_stats(&db, &snap, 1, 6).expect("a healthy meta.db reads");
        assert_eq!(
            blocks.get(&1),
            Some(&(0, 0)),
            "the own block has its row: {blocks:?}"
        );
        assert_eq!(garbage, 0);
        db.break_table_for_test("garbage");
        let why = read_block_stats(&db, &snap, 1, 6).unwrap_err().to_string();
        assert!(why.contains("the garbage"), "{why}");
        let db = MetaDb::open_memory().unwrap();
        db.break_table_for_test("bucket_usage");
        let why = read_block_stats(&db, &snap, 1, 6).unwrap_err().to_string();
        assert!(why.contains("the stored totals"), "{why}");
    }

    /// K1-9 and B2-TS2 (`mine()`): one row per block the group holds, the window and the garbage on
    /// the leader's own block's row and on no other.
    #[test]
    fn b2_ts2_the_window_and_the_garbage_are_on_the_leaders_own_block_row_only() {
        let blocks = std::collections::BTreeMap::from([(1i64, (100u64, 2u64)), (2, (50, 1))]);
        let rows = block_stats_rows(blocks, 7, 1, (10, 1, 5, 9));
        assert_eq!(
            rows,
            vec![
                BlockStatsRow {
                    block_id: 1,
                    bytes: 100,
                    objects: 2,
                    garbage: Some(7),
                    requests: Some(10),
                    errors: Some(1),
                    p50_ms: Some(5),
                    p99_ms: Some(9),
                },
                BlockStatsRow {
                    block_id: 2,
                    bytes: 50,
                    objects: 1,
                    garbage: None,
                    requests: None,
                    errors: None,
                    p50_ms: None,
                    p99_ms: None,
                },
            ]
        );
    }

    /// REVIEW28 B2-8: the leader took its S3 window (`take_window`) before it knew the row could
    /// be written: a meta.db that did not read this beat, or a send that failed, and the window
    /// was gone - `last_stats` held for five minutes and the next row was missing its sample.
    /// The window is reserved now, and goes back into the counters unless the row went out.
    #[test]
    fn a_window_is_put_back_when_the_row_does_not_go_out() {
        let stats = Stats::default();
        for _ in 0..10 {
            stats.record("put", 5, false);
        }
        stats.record("get", 9, true);
        {
            let window = stats.reserve_window();
            assert_eq!(window.figures(), (11, 1, 5, 5));
            // a request that comes while the row is on its way is the next window's
            stats.record("get", 7, false);
            // the row did not go out: the reservation is dropped
        }
        let again = stats.reserve_window();
        let (requests, errors, p50, p99) = again.figures();
        assert_eq!((requests, errors), (12, 1), "the reserved counts are back");
        assert_eq!(
            (p50, p99),
            (5, 7),
            "and their latencies, the newer one after them"
        );
        // the row went out this time: the window is spent
        again.commit();
        assert_eq!(stats.reserve_window().figures(), (0, 0, 0, 0));
        // the totals of /admin/status were never touched
        assert_eq!(stats.requests.load(Ordering::Relaxed), 12);
        // a window put back keeps the newest latencies when more came meanwhile
        let stats = Stats::default();
        for i in 0..LATENCIES_MAX as u64 {
            stats.record("get", i, false);
        }
        let held = stats.reserve_window();
        stats.record("get", 1_000_000, false);
        drop(held);
        let all = stats.reserve_window();
        assert_eq!(all.figures().0, LATENCIES_MAX as u64 + 1);
        let kept = &all.taken.as_ref().expect("reserved").latencies;
        assert_eq!(kept.len(), LATENCIES_MAX, "bounded");
        assert_eq!(kept.first(), Some(&1), "the oldest sample went");
        assert_eq!(kept.last(), Some(&1_000_000), "the newest stays");
    }

    /// The report is what holds the reservation: dropped unsent (the send failed, the beat was
    /// cancelled) it puts the window back; sent, it spends it.
    #[test]
    fn a_report_that_is_not_sent_puts_its_window_back() {
        let stats = Stats::default();
        stats.record("put", 4, false);
        stats.record("put", 4, true);
        let status = Stmt::new("insert into node_status(node_id) values(?1)", args![7i64]);
        let mut report = Report::new(7, status.clone());
        report.window(stats.reserve_window());
        report.row(&BlockStatsRow {
            block_id: 1,
            bytes: 1,
            objects: 1,
            garbage: None,
            requests: Some(2),
            errors: Some(1),
            p50_ms: Some(4),
            p99_ms: Some(4),
        });
        assert_eq!(report.len(), 2);
        assert_eq!(report.tables(), "node_status, block_stats");
        assert_eq!(
            stats.reserve_window().figures().0,
            0,
            "reserved: out of the counters"
        );
        // (that last reservation was dropped at once: its zero counts went back)
        drop(report);
        assert_eq!(
            stats.reserve_window().figures().0,
            2,
            "the unsent report gave it back"
        );
        // sent: spent
        let mut report = Report::new(7, status);
        report.window(stats.reserve_window());
        report.spend_window();
        assert_eq!(stats.reserve_window().figures(), (0, 0, 0, 0));
    }

    /// A report row is a table the control database's authority matrix lets a node write (a node's
    /// token changes only its own reports), and the disk-health row is the statement the heartbeat
    /// wrote by hand before.
    #[test]
    fn every_report_row_is_a_table_a_node_may_write() {
        use azlin_proto::authority::{table, Role, Verb};
        for name in [BlockStatsRow::TABLE, DiskHealthRow::TABLE] {
            let row = table(name).unwrap_or_else(|| panic!("{name} has no row in TABLES"));
            assert!(
                row.verbs(Role::Node).has(Verb::ADD),
                "{name}: a node adds to it"
            );
        }
        let smart = super::super::repair::Smart {
            healthy: true,
            reallocated: Some(3),
            pending: None,
            temp_c: Some(38),
            power_on_hours: Some(1200),
            io_errors: Some(0),
        };
        let row = DiskHealthRow {
            disk: "azlin-data3",
            at: UnixSecs::new(1_700_000_000),
            healthy: false,
            smart: &smart,
        };
        let by_hand = Stmt::new(
            format!(
                "insert or replace into disk_health(node_id, disk, at, healthy, reallocated, pending, temp_c, power_on_hours, io_errors, received_at) values(?1,?2,?3,?4,?5,?6,?7,?8,?9,{})",
                azlin_proto::control::DB_NOW_SQL
            ),
            args![
                7i64,
                "azlin-data3".to_string(),
                1_700_000_000i64,
                false,
                smart.reallocated,
                smart.pending,
                smart.temp_c,
                smart.power_on_hours,
                smart.io_errors
            ],
        );
        let built = row.stmt(7);
        assert_eq!(built.sql, by_hand.sql);
        assert_eq!(built.args, by_hand.args);
    }

    /// Runs `stmt` on `db` (a Hrana value is a SQLite one).
    fn run_stmt(db: &rusqlite::Connection, stmt: &Stmt) -> rusqlite::Result<usize> {
        use azlin_proto::hrana::Value;
        use rusqlite::types::Value as V;
        let params: Vec<V> = stmt
            .args
            .iter()
            .map(|v| match v {
                Value::Null => V::Null,
                Value::Integer(i) => V::Integer(*i),
                Value::Float(f) => V::Real(*f),
                Value::Text(s) => V::Text(s.clone()),
                Value::Blob(b) => V::Blob(b.clone()),
            })
            .collect();
        db.execute(&stmt.sql, rusqlite::params_from_iter(params))
    }

    /// REVIEW28 B2-7: a report row carries the control database's own stamp (`received_at`) beside
    /// the node's (`at`), and the statement writes it with the database's clock: a node whose clock
    /// runs six hours ahead still has its rows taken "now". The watcher ages the row by the receipt.
    #[test]
    fn b2_7_every_report_row_is_stamped_by_the_database() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(azlin_proto::schema::CTL_SET).unwrap();
        let ahead = crate::util::now() + 6 * 3600;
        let smart = super::super::repair::Smart {
            healthy: true,
            reallocated: Some(0),
            pending: Some(0),
            temp_c: Some(38),
            power_on_hours: Some(1200),
            io_errors: Some(0),
        };
        let health = DiskHealthRow {
            disk: "azlin-data3",
            at: UnixSecs::new(ahead),
            healthy: true,
            smart: &smart,
        }
        .stmt(7);
        let quota = quota_usage_stmt(
            1,
            ahead - ahead % 3600,
            &azlin_proto::prices::QuotaClass {
                quota_bytes: 1 << 30,
                buckets: 2,
                stored_bytes: 5,
            },
        );
        for s in [&health, &quota] {
            run_stmt(&db, s).unwrap();
        }
        for table in ["disk_health", "quota_usage"] {
            let receipt: i64 = db
                .query_row(&format!("select received_at from {table}"), [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert!(
                (receipt - crate::util::now()).abs() <= 5,
                "{table}: received_at is {receipt}, the database's clock - not the node's {ahead}"
            );
        }
        let at: i64 = db
            .query_row("select at from disk_health", [], |r| r.get(0))
            .unwrap();
        assert_eq!(at, ahead, "the node's own stamp stays beside the receipt");
    }

    /// X-DELTA-NODE-DATA-21: the node wrote the two words of its 401's header as literals, and
    /// `admin_token::refusal` matched the constants: a change of either turned every "expired" into
    /// "wrong token" at azctl, which stopped renewing through the token master. The real producer
    /// (`refuse`) and the real consumer (`refusal`) on every case of the check, through the one
    /// `Refusal::state`.
    #[test]
    fn x_delta_node_data_21_the_401_the_node_writes_is_the_refusal_azctl_reads() {
        use azlin_proto::admin_token::{refusal, Refusal, HEADER_STATE};
        let peer: std::net::SocketAddr = "203.0.113.9:40000".parse().unwrap();
        for (check, bearer, want) in [
            (admin::Check::Expired, true, Refusal::Expired),
            (admin::Check::Expired, false, Refusal::Expired),
            (admin::Check::Refused, true, Refusal::Wrong),
            (admin::Check::Refused, false, Refusal::Wrong),
            (admin::Check::NotConfigured, true, Refusal::Wrong),
        ] {
            let resp = refuse(peer, check, bearer);
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "{check:?}");
            let word = resp
                .headers()
                .get(HEADER_STATE)
                .and_then(|v| v.to_str().ok());
            assert_eq!(word, Some(want.state()), "{check:?}: the header's word");
            assert_eq!(
                refusal(resp.status().as_u16(), word),
                Some(want),
                "{check:?}: read back"
            );
        }
    }

    /// REVIEW28 X-AR2-A6 (ARCH28 RF27), `POST /admin/purge-moved`: the body is the shared request
    /// type. `{"bucket": 5}` was the bucket "" with the defaults, a body that was not JSON the same;
    /// both are a 400 now, and a key this release does not know (a newer azctl's) is tolerated.
    #[test]
    fn x_ar2_a6_a_purge_moved_body_is_its_typed_request_and_nothing_else() {
        let ok: PurgeMovedRequest = request(br#"{"bucket":"d-x","early":true}"#).unwrap();
        assert_eq!(
            ok,
            PurgeMovedRequest {
                bucket: "d-x".into(),
                early: true
            }
        );
        let asked: PurgeMovedRequest = request(br#"{"bucket":"d-x"}"#).unwrap();
        assert!(!asked.early, "early is the default only when it is absent");
        for bad in [
            br#"{"bucket": 5}"#.as_slice(),
            br#"{"early": true}"#,
            br#"{"bucket":"d-x","early":"yes"}"#,
            b"[]",
            b"null",
            b"",
            b"not json",
        ] {
            match request::<PurgeMovedRequest>(bad) {
                Err(AdminError::BadRequest(why)) => assert!(!why.is_empty()),
                other => panic!("{:?} was taken: {other:?}", String::from_utf8_lossy(bad)),
            }
        }
        assert_unknown_keys_pass_over_in_a_shipped_build();
    }

    /// A key this release does not know - a newer azctl's - is passed over by `request` itself. The
    /// node's request types refuse it under `strict-docs`, which azinit's dev-dependency on
    /// azlin-proto turns on for every test build (X-DELTA-NODE-DATA-16: the two tests that read the
    /// tolerance off the real types asserted what only a shipped build does), so the tolerance is
    /// read on types of the test's own, shaped like the real ones.
    fn assert_unknown_keys_pass_over_in_a_shipped_build() {
        #[derive(Debug, serde::Deserialize)]
        struct Moved {
            bucket: String,
            #[serde(default)]
            early: bool,
        }
        #[derive(Debug, serde::Deserialize)]
        struct Archived {
            bucket: String,
        }
        let moved: Moved =
            request(br#"{"bucket":"d-x","early":false,"reason":"a newer azctl"}"#).unwrap();
        assert_eq!((moved.bucket.as_str(), moved.early), ("d-x", false));
        let archived: Archived = request(br#"{"bucket":"d-x","verify":true}"#).unwrap();
        assert_eq!(archived.bucket, "d-x");
    }

    /// REVIEW28 X-AR2-A6, `POST /admin/purge-archived`: the live copy of a locked drive is dropped
    /// only for a bucket the body names. `{"bucket": ["d-x"]}` or a body that was not JSON read as
    /// the bucket "" before and was refused for the wrong reason; it is a 400 now.
    #[test]
    fn x_ar2_a6_a_purge_archived_body_is_its_typed_request_and_nothing_else() {
        let ok: PurgeArchivedRequest = request(br#"{"bucket":"d-x"}"#).unwrap();
        assert_eq!(ok.bucket, "d-x");
        for bad in [
            br#"{"bucket": ["d-x"]}"#.as_slice(),
            br#"{}"#,
            br#"{"bucket": null}"#,
            b"\"d-x\"",
            b"",
        ] {
            match request::<PurgeArchivedRequest>(bad) {
                Err(AdminError::BadRequest(why)) => assert!(!why.is_empty()),
                other => panic!("{:?} was taken: {other:?}", String::from_utf8_lossy(bad)),
            }
        }
        assert_unknown_keys_pass_over_in_a_shipped_build();
    }

    /// X-DELTA-NODE-DATA-17: serde reads a derived struct from an ARRAY too, field by field in
    /// order, so every object-shaped request type took its positional form: `["d-x", true]` was a
    /// bucket and `early`, `[true]` was `cold-export`'s `all`, and `[null]` was a vswitch removal
    /// (the explicit-null rule held for the object form only). Each of these is a valid positional
    /// form of its type, and `request` - the reader every route uses - refuses all of them as "not
    /// a JSON object"; whitespace before the brace is JSON's and is taken.
    #[test]
    fn x_delta_node_data_17_a_typed_body_that_is_an_array_is_refused() {
        fn refused<T: serde::de::DeserializeOwned + std::fmt::Debug>(body: &[u8]) {
            match request::<T>(body) {
                Err(AdminError::BadRequest(why)) => {
                    assert!(why.contains("JSON object"), "{why}")
                }
                other => panic!("{:?} was taken: {other:?}", String::from_utf8_lossy(body)),
            }
        }
        refused::<PurgeMovedRequest>(br#"["d-x", true]"#);
        refused::<PurgeMovedRequest>(br#"["d-x"]"#);
        refused::<PurgeArchivedRequest>(br#"["d-x"]"#);
        refused::<ColdExportRequest>(b"[true]");
        refused::<EvacuateRequest>(br#"["azlin-data3"]"#);
        refused::<AdminTokenRequest>(br#"["ab"]"#);
        refused::<KeyRequest>(br#"["d-x", "a/b"]"#);
        refused::<azlin_proto::admin_doc::AllowDowngradeRequest>(br#"["v1", "permission"]"#);
        refused::<azlin_proto::admin_doc::MasterKeysRequest>(br#"[["g1:abc"]]"#);
        refused::<azlin_proto::admin_doc::VswitchRequest>(b"[null]");
        refused::<azlin_proto::admin_doc::FirewallRequest>(b"[true]");
        // a bare value is no object either, and so is nothing at all
        refused::<PurgeMovedRequest>(b"null");
        refused::<PurgeMovedRequest>(b"\"d-x\"");
        refused::<PurgeMovedRequest>(b"5");
        refused::<PurgeMovedRequest>(b"");
        refused::<PurgeMovedRequest>(b"  \n");
        // the object form, with JSON's whitespace in front of it, is taken as before
        let all: ColdExportRequest = request(b" \n\t\r{\"all\":true}").unwrap();
        assert!(all.all);
        // the `/admin/cold-export` route's empty body is its own case, before the type is asked
        assert!(!cold_export_request(b"").unwrap().all);
        assert!(cold_export_request(b"[true]").is_err());
    }

    /// REVIEW28 X-AR2-A6, `POST /admin/cold-export`: `{"all": true}` includes what is not due, no
    /// body at all (a plain POST) and `{}` export what is due. A body with `all` of another type, or
    /// that is not JSON, read as `all: false` before - an operator who asked for everything got
    /// what was due, and was told it worked; it is a 400 now.
    #[test]
    fn x_ar2_a6_a_cold_export_body_is_its_typed_request_and_nothing_else() {
        let all: ColdExportRequest = request(br#"{"all":true}"#).unwrap();
        assert!(all.all);
        let due: ColdExportRequest = request(b"{}").unwrap();
        assert!(!due.all);
        for bad in [
            br#"{"all":"true"}"#.as_slice(),
            br#"{"all":1}"#,
            b"[true]",
            b"all",
        ] {
            match request::<ColdExportRequest>(bad) {
                Err(AdminError::BadRequest(why)) => assert!(!why.is_empty()),
                other => panic!("{:?} was taken: {other:?}", String::from_utf8_lossy(bad)),
            }
        }
        // no body at all is the route's own case: a plain POST exports what is due
        assert!(!cold_export_request(b"").unwrap().all);
        assert!(cold_export_request(br#"{"all":true}"#).unwrap().all);
        assert!(cold_export_request(b"nope").is_err());
    }

    /// REVIEW28 X-AR2-A6, `POST /admin/offsite/repair` and `/locate`: the object is `{bucket, key}`.
    /// A missing key, a key of another type and a body that is not JSON were "empty" before and
    /// answered `{"error":"bucket and key"}` by accident of the defaults; the answer for an empty
    /// part stays, the rest says what serde saw.
    #[test]
    fn x_ar2_a6_an_offsite_object_is_a_typed_key_request_with_both_parts() {
        let ok = key_request(br#"{"bucket":"d-x","key":"a/b.txt"}"#).unwrap();
        assert_eq!((ok.bucket.as_str(), ok.key.as_str()), ("d-x", "a/b.txt"));
        for empty in [
            br#"{"bucket":"","key":"a"}"#.as_slice(),
            br#"{"bucket":"d-x","key":""}"#,
        ] {
            assert_eq!(
                key_request(empty),
                Err(AdminError::BadRequest("bucket and key".into()))
            );
        }
        for bad in [
            br#"{"bucket":"d-x"}"#.as_slice(),
            br#"{"key":"a"}"#,
            br#"{"bucket":"d-x","key":7}"#,
            b"[]",
            b"",
        ] {
            match key_request(bad) {
                Err(AdminError::BadRequest(why)) => {
                    assert_ne!(why, "bucket and key", "{:?}", String::from_utf8_lossy(bad))
                }
                other => panic!("{:?} was taken: {other:?}", String::from_utf8_lossy(bad)),
            }
        }
    }

    /// REVIEW28 X-AR2-A6, `POST /admin/disks/evacuate`: the disk is the body's `label`. A body without
    /// one, with a label of another type or that was not JSON named the disk "" and was answered
    /// `no disk ` with nothing after it; it is a 400 that says what was wrong.
    #[test]
    fn x_ar2_a6_an_evacuate_body_is_its_typed_request_and_nothing_else() {
        let ok: EvacuateRequest = request(br#"{"label":"azlin-data3"}"#).unwrap();
        assert_eq!(ok.label, "azlin-data3");
        for bad in [
            br#"{}"#.as_slice(),
            br#"{"label": 3}"#,
            br#"{"disk":"azlin-data3"}"#,
            b"azlin-data3",
            b"",
        ] {
            match request::<EvacuateRequest>(bad) {
                Err(AdminError::BadRequest(why)) => assert!(!why.is_empty()),
                other => panic!("{:?} was taken: {other:?}", String::from_utf8_lossy(bad)),
            }
        }
    }

    /// REVIEW28 X-AR2-A6, `POST /admin/admin-token`: a rotation (with the current token) is
    /// `{sha256}`, a renewal (without one) is `{sha256, renewal: {at, sig}}`. A rotation body with
    /// no hash named the hash "" and was refused by the hash check; it is a 400 that says what was
    /// wrong. A body that is no renewal, sent without a valid token, is none for the renewal route:
    /// the 401 that tells azctl to renew.
    #[test]
    fn x_ar2_a6_the_admin_token_bodies_are_typed_requests() {
        let hash = "ab".repeat(32);
        let rotate: AdminTokenRequest =
            request(format!(r#"{{"sha256":"{hash}"}}"#).as_bytes()).unwrap();
        assert_eq!(rotate.sha256, hash);
        for bad in [
            br#"{}"#.as_slice(),
            br#"{"sha256": 7}"#,
            br#"{"hash":"x"}"#,
            b"",
            b"not json",
        ] {
            match request::<AdminTokenRequest>(bad) {
                Err(AdminError::BadRequest(why)) => assert!(!why.is_empty()),
                other => panic!("{:?} was taken: {other:?}", String::from_utf8_lossy(bad)),
            }
        }
        let renewal =
            format!(r#"{{"sha256":"{hash}","renewal":{{"at":1700000000,"sig":"c2ln"}}}}"#);
        let renew = renewal_request(renewal.as_bytes()).expect("a renewal");
        assert_eq!(
            (renew.sha256.as_str(), renew.renewal.at),
            (hash.as_str(), 1_700_000_000)
        );
        for not_a_renewal in [
            format!(r#"{{"sha256":"{hash}"}}"#),
            r#"{"renewal":{"at":1,"sig":"x"}}"#.to_string(),
            format!(r#"{{"sha256":"{hash}","renewal":"c2ln"}}"#),
            format!(r#"{{"sha256":"{hash}","renewal":{{"at":"now","sig":"x"}}}}"#),
            String::new(),
            "renew me".to_string(),
        ] {
            assert!(
                renewal_request(not_a_renewal.as_bytes()).is_none(),
                "{not_a_renewal}"
            );
        }
    }

    /// ARCH28 RF27, the last three hand-read bodies of the admin port: the line of an image push
    /// reads as `ImagePushHead` (what `azctl image push` writes), the kernel is everything after
    /// the first newline, and a line that is not the head is a 400 - a missing `version` was an
    /// image of no version, a number for the slug the slug "", a text for the signatures none.
    #[test]
    fn rf27_an_image_push_line_reads_as_its_head_and_the_kernel_follows() {
        let head = json!({
            "image_slug": "azlin-node",
            "version": "v1.2.3",
            "manifest": "{\"v\":1}",
            "sigs": ["c2ln"],
            "approvals": [],
            "approvers": [{"seq": 4, "doc": "doc", "sigs": "sigs"}],
        });
        let kernel = b"KERNEL\nwith\0newlines\n".to_vec();
        let body = |head: &serde_json::Value| {
            let mut b = serde_json::to_vec(head).unwrap();
            b.push(b'\n');
            b.extend_from_slice(&kernel);
            b
        };
        let (got, lists, bytes) = image_push_parts(&body(&head)).unwrap();
        assert_eq!(
            (got.image_slug.as_str(), got.version.as_str()),
            ("azlin-node", "v1.2.3")
        );
        assert_eq!(got.manifest, "{\"v\":1}");
        assert_eq!(got.sigs, ["c2ln"]);
        assert!(got.approvals.is_empty());
        let row = azlin_proto::approval::ListRow {
            seq: 4,
            doc: "doc".into(),
            sigs: "sigs".into(),
        };
        assert_eq!(lists, [row]);
        assert_eq!(
            bytes, kernel,
            "the kernel is everything after the first line"
        );
        // a dev image has no approvals or lists: the keys may be left out
        let dev = json!({"image_slug": "s", "version": "v1", "manifest": "m"});
        let (got, lists, _) = image_push_parts(&body(&dev)).unwrap();
        assert!(got.sigs.is_empty() && got.approvals.is_empty() && lists.is_empty());
        let mut cases: Vec<(&str, Vec<u8>)> = Vec::new();
        for (what, key, value) in [
            ("a head with no version", "version", None),
            ("a head with no manifest", "manifest", None),
            ("a head with no slug", "image_slug", None),
            ("a number for the slug", "image_slug", Some(json!(7))),
            ("text for the signatures", "sigs", Some(json!("c2ln"))),
            (
                "a number among the approvals",
                "approvals",
                Some(json!([1])),
            ),
            (
                "an approver with no doc",
                "approvers",
                Some(json!([{"seq": 1, "sigs": "s"}])),
            ),
            (
                "an approver sequence of text",
                "approvers",
                Some(json!([{"seq": "1", "doc": "d", "sigs": "s"}])),
            ),
        ] {
            let mut bad = head.clone();
            match value {
                Some(v) => bad[key] = v,
                None => {
                    bad.as_object_mut().unwrap().remove(key);
                }
            }
            cases.push((what, body(&bad)));
        }
        cases.push((
            "no line at all",
            br#"{"image_slug":"s","version":"v1","manifest":"m"}"#.to_vec(),
        ));
        cases.push(("a line that is no JSON", b"kernel only\nbytes".to_vec()));
        cases.push(("an empty line", b"\nbytes".to_vec()));
        for (what, body) in cases {
            assert!(
                matches!(image_push_parts(&body), Err(AdminError::BadRequest(_))),
                "{what} was taken"
            );
        }
    }

    /// ARCH28 RF27, `POST /admin/allow-downgrade`: the version and the permission are both needed
    /// (a missing `permission` was "" and failed far from its cause), a number for either is a 400,
    /// the version must be an ordered release version, and a permission signed for another version
    /// is told apart from one no trusted key signed - the rollback drill checks each by its reason.
    #[test]
    fn rf27_a_downgrade_request_reads_as_its_type_and_tells_a_permission_for_another_version() {
        let ask = |v: serde_json::Value| downgrade_asked(v.to_string().as_bytes());
        let why = |r: Result<(String, String), AdminError>| match r {
            Err(AdminError::BadRequest(why)) => why,
            other => panic!("the request was taken: {other:?}"),
        };
        let (version, permission) = ask(json!({
            "version": " v1.2 ",
            "permission": " azlin-downgrade-v1 a1b2c3d4 v1.2 c2ln\n",
        }))
        .unwrap();
        assert_eq!(version, "v1.2", "trimmed");
        assert_eq!(permission, "azlin-downgrade-v1 a1b2c3d4 v1.2 c2ln");
        assert!(why(ask(json!({}))).contains("version"));
        assert!(why(ask(json!({"version": "v1"}))).contains("permission"));
        assert!(why(ask(json!({"permission": "p"}))).contains("version"));
        assert!(why(ask(json!({"version": 1, "permission": "p"}))).contains("string"));
        assert!(why(ask(json!({"version": "v1", "permission": null}))).contains("string"));
        let named = why(ask(json!({"version": "latest", "permission": "p"})));
        assert!(named.contains("ordered release version"), "{named}");
        let other = why(ask(json!({
            "version": "v2",
            "permission": "azlin-downgrade-v1 a1b2c3d4 v3 c2ln",
        })));
        assert!(other.contains("it is for v3, not for v2"), "{other}");
        for not_json in [&b""[..], b"null", b"[]", b"allow it"] {
            assert!(
                matches!(downgrade_asked(not_json), Err(AdminError::BadRequest(_))),
                "{not_json:?}"
            );
        }
    }

    /// ARCH28 RF27, `POST /admin/master-keys`: `{"keys": [anchors]}`. A number or a null among the
    /// keys was dropped and the rest taken, a text for the list was no keys; now each is a 400, as
    /// is an empty list and an anchor that is none.
    #[test]
    fn rf27_a_master_keys_request_reads_as_its_type_and_takes_nothing_it_drops() {
        let key = azlin_proto::b64(
            &azlin_proto::keys::Seed::generate()
                .identity()
                .verifying_key()
                .to_bytes(),
        );
        let anchor = format!("g3:{key}");
        let ask = |v: serde_json::Value| master_keys_asked(v.to_string().as_bytes());
        let pins = ask(json!({"keys": [anchor, format!(" g4:{key} ")]})).unwrap();
        assert_eq!(pins.iter().map(|p| p.gen).collect::<Vec<_>>(), [3, 4]);
        assert_eq!(pins[0].anchor(), anchor);
        for (what, body) in [
            ("no keys key", json!({})),
            ("an empty list", json!({"keys": []})),
            ("text for the list", json!({"keys": anchor})),
            ("a number among the keys", json!({"keys": [anchor, 5]})),
            ("a null among the keys", json!({"keys": [anchor, null]})),
            ("an anchor of no generation", json!({"keys": [key]})),
            ("an anchor of no key", json!({"keys": ["g1:abc"]})),
        ] {
            assert!(
                matches!(ask(body), Err(AdminError::BadRequest(_))),
                "{what} was taken"
            );
        }
        for not_json in [&b""[..], b"null", b"[]", b"anchor it"] {
            assert!(
                matches!(master_keys_asked(not_json), Err(AdminError::BadRequest(_))),
                "{not_json:?}"
            );
        }
    }

    /// REVIEW28 B2-5: `GET /admin/events` took the log's buffer (`take_events`), so a look within
    /// the 10 to 30 s before a beat emptied what the heartbeat reports from, and the events it
    /// took never reached Turso. The view is built from copies: the queue's events, then the
    /// buffers', scrubbed; every look shows the same, and the queue still hands out the same batch.
    #[test]
    fn reading_the_pending_events_takes_none_of_the_queue() {
        let mut q = EventQueue::default();
        q.push(err("probe", "queued once from 93.184.216.34"));
        let first = q.batch(10);
        assert_eq!(first.len(), 1);
        let buffered = vec![ev("repair", "still in the buffer")];
        for look in 0..3 {
            let docs = events_view_of(q.peek(), buffered.clone());
            let kinds: Vec<&str> = docs.iter().map(|d| d.kind.as_str()).collect();
            assert_eq!(kinds, ["probe", "repair"], "look {look}");
            assert!(
                !docs[0].message.contains("93.184.216.34"),
                "scrubbed: {}",
                docs[0].message
            );
        }
        // the queue is as it was: the same batch, nothing dropped, nothing picked by the look
        assert_eq!(q.len(), 1);
        assert_eq!(q.batch(10), first);
        assert!(q.peek().iter().all(|e| e.count == 1));
    }

    /// REVIEW28 B2-12: `image_push` stored `preparing` after its gate, so two pushes that started
    /// together (to one node, or to two nodes of a block) both passed the gate; with the flag taken by
    /// one compare-and-set before the gate, the second is refused until the first is done.
    #[test]
    fn a_second_push_while_one_prepares_is_refused() {
        let flag = std::sync::atomic::AtomicBool::new(false);
        assert_eq!(begin_preparing(&flag), Ok(()));
        let why = begin_preparing(&flag).unwrap_err();
        assert!(why.contains("preparing an upgrade already"), "{why}");
        assert_eq!(
            begin_preparing(&flag),
            Err(why),
            "and every try while the first runs"
        );
        flag.store(false, Ordering::SeqCst);
        assert_eq!(begin_preparing(&flag), Ok(()), "once the first is done");
    }

    /// REVIEW28 B7-2: the admin port was bound after the control plane's first poll and unbound for
    /// the heavy work of the start (meta.db's quick check, the snapshots' hashes), the waiting server
    /// aborted and the port rebound with nothing accepting on it; init's liveness probe killed a start
    /// that had no listener for 60 to 100 seconds, in a loop. The waiting server answers until the node
    /// takes over, and hands over the very socket it listens on.
    #[tokio::test]
    async fn b7_2_the_waiting_server_answers_until_it_hands_its_socket_over() {
        use super::super::cluster::tls::{
            admin_client_config, admin_server_config, node_identity, AdminClients,
        };
        crate::util::install_crypto_provider();
        let node = azlin_proto::keys::Seed::generate().identity();
        let (cert, key) = node_identity(&node, "n1").unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(
            admin_server_config(cert, key, AdminClients::Anyone).unwrap(),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let waiting = serve_waiting(listener, acceptor, 2);
        let client = reqwest::Client::builder()
            .use_preconfigured_tls(admin_client_config(node.verifying_key().to_bytes()).unwrap())
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        for look in 0..2 {
            let r = client
                .get(format!("https://{addr}/admin/status"))
                .send()
                .await
                .unwrap_or_else(|e| panic!("look {look}: the waiting port did not answer: {e:?}"));
            assert_eq!(r.status().as_u16(), 503, "look {look}");
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        // the node takes over: the same socket, bound and not closed, accepts for whoever serves next
        let handed = waiting.finish().await.unwrap();
        assert_eq!(handed.local_addr().unwrap(), addr);
        let connecting = tokio::net::TcpStream::connect(addr);
        let (connected, accepted) = tokio::join!(
            connecting,
            tokio::time::timeout(Duration::from_secs(5), handed.accept())
        );
        assert!(
            connected.is_ok(),
            "a connection made after the hand-over is not refused"
        );
        assert!(
            matches!(accepted, Ok(Ok(_))),
            "and the handed socket accepts it"
        );
    }

    /// X-DELTA-NODE-DATA-11: the waiting server stopped accepting at the hand-over, but a connection
    /// it already held went on answering "building the node" (503, `ready: false`) for as long as its
    /// client kept asking: a poller on one keep-alive connection that asked faster than the header
    /// timeout (a `wait ready` loop, a monitor, a long-lived client) read a node that was ready as not
    /// ready, and the old test used new connections for every request. After the hand-over the old
    /// server's next answer on such a connection says `Connection: close` (hyper then closes it), so the
    /// client's next connection is the node's: the handed socket accepts it. A mutation check: take
    /// the header out of the waiting service and the second answer has none.
    #[tokio::test]
    async fn x_delta_node_data_11_a_connection_the_waiting_server_holds_is_told_to_close_at_the_hand_over(
    ) {
        use super::super::cluster::tls::{
            admin_client_config, admin_server_config, node_identity, AdminClients,
        };
        crate::util::install_crypto_provider();
        let node = azlin_proto::keys::Seed::generate().identity();
        let (cert, key) = node_identity(&node, "n1").unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(
            admin_server_config(cert, key, AdminClients::Anyone).unwrap(),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let waiting = serve_waiting(listener, acceptor, 1);
        // one client: its connection is kept alive between the requests
        let client = reqwest::Client::builder()
            .use_preconfigured_tls(admin_client_config(node.verifying_key().to_bytes()).unwrap())
            .pool_max_idle_per_host(1)
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap();
        let url = format!("https://{addr}/admin/status");
        let first = client.get(&url).send().await.unwrap();
        assert_eq!(first.status().as_u16(), 503);
        assert!(
            first
                .headers()
                .get("connection")
                .is_none_or(|v| v.as_bytes() != b"close"),
            "while the start runs the connection is kept alive"
        );
        crate::util::http::bytes_capped(first, 4096).await.unwrap();
        let handed = waiting.finish().await.unwrap();
        // the node has taken over; the held connection answers once more and says it is the last
        let second = client.get(&url).send().await.unwrap();
        assert_eq!(second.status().as_u16(), 503, "the old server's answer");
        assert_eq!(
            second
                .headers()
                .get("connection")
                .and_then(|v| v.to_str().ok()),
            Some("close"),
            "the old server's connection is told to close after the hand-over"
        );
        crate::util::http::bytes_capped(second, 4096).await.unwrap();
        // the client's next request opens a connection of its own: the handed socket gets it
        let accepted = tokio::spawn(async move {
            tokio::time::timeout(Duration::from_secs(3), handed.accept())
                .await
                .map(|accepted| accepted.is_ok())
        });
        let _ = client.get(&url).send().await;
        assert_eq!(
            accepted.await.unwrap().ok(),
            Some(true),
            "the next request reached the handed socket, not the old connection"
        );
    }

    /// The waiting port names the step the start is at: `/admin/status` as its `reason`, anything else
    /// as its text; the keys of the document are the ones azctl reads.
    #[test]
    fn b7_2_the_waiting_answer_names_the_step() {
        let body = waiting_body("/admin/status", "checking meta.db", 3);
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["ready"], false);
        assert_eq!(v["reason"], "checking meta.db");
        assert_eq!(v["disks"].as_array().map(Vec::len), Some(3));
        assert_eq!(v["disks"][0]["label"], "azlin-data0");
        assert_eq!(
            waiting_body("/health", "starting Raft", 3),
            "starting Raft\n"
        );
        assert_eq!(
            waiting_body("/admin/drain", FIRST_START_STEP, 1),
            "waiting for the control plane\n"
        );
    }

    /// REVIEW28 B7-2: with the port answering for the whole start, a start that really hangs is no
    /// longer killed by the probe's silence; a step that lasts past its budget ends it instead - per
    /// step, so a long quick_check is allowed and a stuck one is not, and a new step starts the
    /// clock again.
    #[test]
    fn b7_2_a_step_that_lasts_past_its_budget_is_overdue() {
        let budget = Duration::from_secs(20 * 60);
        let t0 = std::time::Instant::now();
        let steps = StartSteps::new();
        assert_eq!(
            steps.current(),
            FIRST_START_STEP,
            "before any step is named"
        );
        assert_eq!(steps.overdue(t0 + budget * 3, budget), None, "none named");
        steps.begin("checking meta.db", t0);
        assert_eq!(steps.current(), "checking meta.db");
        assert_eq!(steps.overdue(t0, budget), None);
        assert_eq!(
            steps.overdue(t0 + budget, budget),
            None,
            "at the budget it still runs"
        );
        let past = t0 + budget + Duration::from_secs(1);
        assert_eq!(
            steps.overdue(past, budget),
            Some(Overdue {
                step: "checking meta.db",
                quiet: budget + Duration::from_secs(1),
                age: budget + Duration::from_secs(1),
            })
        );
        // the next step starts the clock again
        let t1 = past;
        steps.begin("starting Raft", t1);
        assert_eq!(steps.overdue(t1 + Duration::from_secs(60), budget), None);
        assert!(start_step_overdue(
            t0,
            t0,
            t0 + budget + Duration::from_millis(1),
            budget
        ));
        assert!(!start_step_overdue(t0, t0, t0, budget));
        // a clock read before the step began (not a clock that steps back, an Instant cannot) is zero
        assert!(!start_step_overdue(t1, t1, t0, budget));
    }

    /// X-DELTA-NODE-INIT-2: the step was judged by its AGE, so a recovery of a big meta.db (a check
    /// of the live file, a hash and a check of up to four snapshots, a copy: well past 20 minutes
    /// from a few tens of GB on) was ended with exit 70 at every start, for ever, though it was
    /// working all the while. Judged by progress, a step that reports it stays; one that stops
    /// reporting is overdue a budget after its last report; and nothing lasts past the ceiling
    /// whatever it reports.
    #[test]
    fn x_delta_node_init_2_a_step_that_keeps_making_progress_is_not_overdue_until_its_ceiling() {
        let min = |m: u64| Duration::from_secs(m * 60);
        let budget = min(20);
        let t0 = std::time::Instant::now();
        let steps = StartSteps::new();
        steps.begin("checking meta.db", t0);
        // a check that reports every 19 minutes (just inside the budget) for five hours
        for k in 1..=15u64 {
            steps.progressed(t0 + min(19 * k));
            assert_eq!(
                steps.overdue(t0 + min(19 * k) + min(1), budget),
                None,
                "{} minutes in, 1 minute after its report",
                19 * k + 1
            );
        }
        // the same step that stops reporting is overdue a budget after its last report: 285
        // minutes in, long before the ceiling
        let last = t0 + min(19 * 15);
        assert_eq!(steps.overdue(last + budget, budget), None, "at the budget");
        let over = steps
            .overdue(last + budget + Duration::from_secs(1), budget)
            .expect("overdue once it went quiet");
        assert_eq!(over.step, "checking meta.db");
        assert_eq!(over.quiet, budget + Duration::from_secs(1));
        assert_eq!(over.age, min(19 * 15) + budget + Duration::from_secs(1));
        // a step that never reported is overdue at the budget, as before
        let silent = StartSteps::new();
        silent.begin("opening the Raft log", t0);
        assert!(silent
            .overdue(t0 + budget + Duration::from_secs(1), budget)
            .is_some());
        // the ceiling: reporting a second ago does not save a step that has lasted six hours
        let busy = StartSteps::new();
        busy.begin("checking meta.db", t0);
        let at_ceiling = t0 + START_STEP_CEILING;
        busy.progressed(at_ceiling);
        assert_eq!(busy.overdue(at_ceiling, budget), None, "at the ceiling");
        let past = at_ceiling + Duration::from_secs(1);
        busy.progressed(past);
        let over = busy
            .overdue(past + Duration::from_millis(1), budget)
            .expect("past the ceiling");
        assert!(
            over.quiet < Duration::from_secs(1),
            "{over:?}: it was reporting"
        );
        assert!(over.age > START_STEP_CEILING, "{over:?}");
        // a report is never earlier than the last one, and none before a step is named is kept
        let order = StartSteps::new();
        order.progressed(t0 + min(5));
        order.begin("a", t0);
        order.progressed(t0 + min(30));
        order.progressed(t0 + min(10));
        assert_eq!(order.overdue(t0 + min(30) + min(19), budget), None);
        assert!(order.overdue(t0 + min(30) + min(21), budget).is_some());
        // the next step starts without the last one's reports
        order.begin("b", t0 + min(60));
        assert_eq!(order.current(), "b");
        assert!(order.overdue(t0 + min(60) + min(21), budget).is_some());
    }

    /// X-DELTA-NODE-INIT-2: `start_progress`, the call a long piece of work makes, moves the mark of
    /// the step the process-wide start is at (the thread's own count is what a test of a function
    /// that reports can read; the step is shared by every test).
    #[test]
    fn x_delta_node_init_2_start_progress_is_counted_and_moves_the_mark() {
        let before = MARKS.with(std::cell::Cell::get);
        start_progress();
        start_progress();
        assert_eq!(MARKS.with(std::cell::Cell::get), before + 2);
    }

    /// The marks a source file writes into `node_boot.upgrade` (REVIEW28 P2-9): one entry for each
    /// `set_upgrade(Some(..))` of its code - test items and comments blanked wherever they stand
    /// (`pins::gate::code`) - the `UpgradeMark::<Variant>` it builds or the text it names.
    fn marks_written(src: &str) -> Vec<String> {
        azlin_proto::pins::gate::code(src)
            .split("set_upgrade(Some(")
            .skip(1)
            .map(|call| {
                let call = call.split(';').next().unwrap_or(call);
                match call.split("UpgradeMark::").nth(1) {
                    Some(variant) => {
                        let name: String =
                            variant.chars().take_while(|c| c.is_alphabetic()).collect();
                        format!("UpgradeMark::{name}")
                    }
                    None => call.split('"').nth(1).unwrap_or_default().to_string(),
                }
            })
            .collect()
    }

    /// The marks the log shipping's code asks for: each `starts_with("<mark>:")` literal of its code
    /// (test items and comments blanked wherever they stand), the text up to its closing quote when
    /// that ends with a colon.
    fn marks_asked(src: &str) -> Vec<String> {
        azlin_proto::pins::gate::code(src)
            .split("starts_with(\"")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            .filter(|lit| lit.ends_with(':'))
            .map(str::to_string)
            .collect()
    }

    /// REVIEW28 P2-9: init writes the marks of `node_boot.upgrade` (`rollback:<release>` and the like) in
    /// files of its own, the watcher reads them as `UpgradeMark`, the log shipping tests their
    /// prefixes: three copies of four strings, each side tested with its own literal. Until the writers
    /// build their text with the type, this holds the sides together: every `set_upgrade(Some(..))` of
    /// init names one of the type's prefixes (or builds an `UpgradeMark`), each of the four is written
    /// somewhere, and the log shipping asks for no other prefix. The three files are read through the
    /// shared source gate (X-DELTA-OPS-CMD-10): the log shipping's was cut at its first `#[cfg(test)]`
    /// as text, the other two were read with their tests and comments.
    #[test]
    fn p2_9_init_writes_and_ships_only_the_marks_the_watcher_reads() {
        use azlin_proto::upgrade_mark::{HANDOVER, PENDING, PROMOTED, ROLLBACK};
        let known = [PENDING, HANDOVER, ROLLBACK, PROMOTED];
        let mut written = std::collections::BTreeSet::new();
        for (file, src) in [
            ("init/upgrade.rs", include_str!("../init/upgrade.rs")),
            ("init/mod.rs", include_str!("../init/mod.rs")),
        ] {
            for call in marks_written(src) {
                if let Some(name) = call.strip_prefix("UpgradeMark::") {
                    let prefix = match name {
                        "Pending" => PENDING,
                        "Handover" => HANDOVER,
                        "Rollback" => ROLLBACK,
                        "Promoted" => PROMOTED,
                        other => panic!("{file}: UpgradeMark::{other} is no mark"),
                    };
                    written.insert(prefix);
                    continue;
                }
                let prefix = known
                    .iter()
                    .find(|p| call.starts_with(**p))
                    .unwrap_or_else(|| {
                        panic!("{file} writes `{call}`, a mark the watcher does not read")
                    });
                written.insert(*prefix);
            }
        }
        assert_eq!(
            written.into_iter().collect::<Vec<_>>(),
            {
                let mut all = known.to_vec();
                all.sort_unstable();
                all
            },
            "init writes each of the four marks somewhere"
        );
        let asked = marks_asked(include_str!("../init/logship.rs"));
        assert!(!asked.is_empty(), "the log shipping asks for marks");
        for lit in asked {
            assert!(
                known.contains(&lit.as_str()),
                "logship asks for `{lit}`, no mark of the watcher's"
            );
        }
    }

    /// X-DELTA-OPS-CMD-10: both readers read the code below a test module and what stands between two,
    /// take a crate attribute that names `test` for no test module, and leave out a test module's own
    /// writes and questions and a comment. The cut the log shipping's reader had (the file's text up to its
    /// first `#[cfg(test)]`) read nothing below a test item, so a question for an unknown mark below
    /// one (the planted violations) passed.
    #[test]
    fn x_delta_ops_cmd_10_the_mark_readers_read_past_a_test_module_and_not_into_one() {
        let below = "#[cfg(test)]\nmod t;\nfn later(u: &str, v: &str) {\n    set_upgrade(Some(format!(\"bogus:{v}\")));\n    u.starts_with(\"bogus:\");\n}\n";
        assert_eq!(
            marks_written(below),
            ["bogus:{v}"],
            "a write below a declared test module"
        );
        assert_eq!(marks_asked(below), ["bogus:"], "a question below it");
        let inline = "#[cfg(test)]\nmod t {\n    fn f() {}\n}\nfn later(u: &str) { set_upgrade(Some(UpgradeMark::Pending)); u.starts_with(\"pending:\"); }\n";
        assert_eq!(marks_written(inline), ["UpgradeMark::Pending"]);
        assert_eq!(marks_asked(inline), ["pending:"]);
        let inside = "fn a() {}\n#[cfg(test)]\nmod t {\n    fn f(u: &str) { set_upgrade(Some(UpgradeMark::Rollback)); u.starts_with(\"rollback:\"); }\n}\n// set_upgrade(Some(UpgradeMark::Promoted)); u.starts_with(\"promoted:\")\n";
        assert!(
            marks_written(inside).is_empty(),
            "{:?}",
            marks_written(inside)
        );
        assert!(marks_asked(inside).is_empty(), "{:?}", marks_asked(inside));
        let between = "#![cfg_attr(test, allow(dead_code))]\n#[cfg(test)]\nmod a {}\nfn f(u: &str) { set_upgrade(Some(UpgradeMark::Handover)); u.starts_with(\"handover:\"); }\n#[cfg(test)]\nmod b { fn g(u: &str) { set_upgrade(Some(UpgradeMark::Promoted)); u.starts_with(\"promoted:\"); } }\n";
        assert_eq!(marks_written(between), ["UpgradeMark::Handover"]);
        assert_eq!(marks_asked(between), ["handover:"]);
        // a literal that is no mark's prefix (it does not end with a colon) is not asked for
        assert!(marks_asked("fn f(u: &str) { u.starts_with(\"Turso: \"); }\n").is_empty());
    }

    #[test]
    fn the_heartbeat_names_the_raft_protocol_the_node_speaks() {
        let s = raft_protocol_stmt(7);
        assert_eq!(
            s.sql,
            "update node_status set raft_protocol = ?1 where node_id = ?2"
        );
        assert_eq!(
            s.args,
            azlin_proto::args![i64::from(azlin_proto::raft::PROTOCOL), 7i64]
        );
    }

    #[test]
    fn only_a_locked_bucket_with_a_verified_export_drops_its_live_copy() {
        use azlin_proto::control::{bucket_archive_value, Bucket, ReadOnlyWhy};
        let open = Bucket {
            name: "d-x".into(),
            block_id: 1,
            quota_bytes: azlin_proto::units::ByteSize::new(1),
            read_only: false,
            canary: false,
            created_at: 0,
            deleted_at: None,
            retention_days: azlin_proto::units::Days::new(14),
            lockdown_until: None,
            ban_until: None,
            read_only_reason: ReadOnlyWhy::Unpaid,
        };
        let mut locked = open.clone();
        locked.lock_archived();
        let knob = bucket_archive_value(1_800_000_000, &"cd".repeat(32));
        let now = UnixSecs::<NodeClock>::new(1_800_000_060);
        assert!(purge_archived_allowed(Some(&locked), Some(&knob), now).is_ok());
        assert!(
            purge_archived_allowed(Some(&locked), None, now).is_err(),
            "no verified export, no purge"
        );
        assert!(
            purge_archived_allowed(Some(&open), Some(&knob), now).is_err(),
            "an open drive's files are live data"
        );
        let mut unpaid = open.clone();
        unpaid.set_read_only(Some(ReadOnlyWhy::Unpaid));
        assert!(
            purge_archived_allowed(Some(&unpaid), Some(&knob), now).is_err(),
            "read-only is not locked"
        );
        assert!(purge_archived_allowed(None, Some(&knob), now).is_err());
        assert!(purge_archived_allowed(Some(&locked), Some("v1:1:short"), now).is_err());
    }

    /// B4-16: a verification is good for the window its knob names (48 hours from the read-back);
    /// the node refuses a purge on an older one, and on one stamped ahead of its clock, and says to
    /// verify again. A `v1` knob from before the end was written gets the default window.
    #[test]
    fn b4_16_a_purge_on_a_verification_that_is_too_old_or_from_the_future_is_refused() {
        use azlin_proto::control::{bucket_archive_value, Bucket, ReadOnlyWhy};
        let mut locked = Bucket {
            name: "d-x".into(),
            block_id: 1,
            quota_bytes: azlin_proto::units::ByteSize::new(1),
            read_only: false,
            canary: false,
            created_at: 0,
            deleted_at: None,
            retention_days: azlin_proto::units::Days::new(14),
            lockdown_until: None,
            ban_until: None,
            read_only_reason: ReadOnlyWhy::Unpaid,
        };
        locked.lock_archived();
        let hash = "cd".repeat(32);
        let knob = bucket_archive_value(1_800_000_000, &hash);
        let at = |secs: i64| UnixSecs::<NodeClock>::new(1_800_000_000 + secs);
        let day = 86_400;
        assert!(purge_archived_allowed(Some(&locked), Some(&knob), at(2 * day)).is_ok());
        let late = purge_archived_allowed(Some(&locked), Some(&knob), at(3 * day))
            .expect_err("a verification of three days ago");
        assert!(late.contains("archive verify"), "{late}");
        let future = purge_archived_allowed(Some(&locked), Some(&knob), at(-2 * 3_600))
            .expect_err("a verification from the future");
        assert!(future.contains("ahead of this node's clock"), "{future}");
        // a v1 knob (written before the end was) is held to the same window
        let v1 = format!("v1:1800000000:{hash}");
        assert!(purge_archived_allowed(Some(&locked), Some(&v1), at(day)).is_ok());
        assert!(purge_archived_allowed(Some(&locked), Some(&v1), at(3 * day)).is_err());
    }

    #[test]
    fn the_heartbeat_tells_when_the_node_s_turso_token_ends() {
        // The watcher pages 5 days before `node_status.token_until`.
        let claims = azlin_proto::b64url(br#"{"iat":1,"exp":1900000000}"#);
        let jwt = format!("h.{claims}.s");
        assert_eq!(token_until(Some(&jwt)), Some(1_900_000_000));
        assert_eq!(token_until(Some("not a jwt")), None);
        assert_eq!(token_until(None), None);
    }

    /// `node_events` is in Turso and its rollups are kept a year: an event reaches it scrubbed the
    /// same way init scrubs a log line. A client's public address becomes a tag, the object key
    /// after a drive bucket a placeholder, and nothing is cut in the middle of an address.
    #[test]
    fn an_event_reaches_node_events_with_client_addresses_and_object_keys_scrubbed() {
        let mut q = EventQueue::default();
        q.push(ev(
            "conn_limit",
            "S3 connection from 93.184.216.34 refused: 4097 open on the node",
        ));
        q.push(ev(
            "cold_export",
            "cold export: d-7f3a9c/holiday/passport-scan.jpg v3: chunk 0a1b has 3 of the 4 pieces",
        ));
        q.push(ev(
            "upgrade",
            &format!("{} 2a01:4f8:c17:1234::1", "x".repeat(480)),
        ));
        let b = q.batch(10);
        assert_eq!(b.len(), 3);
        assert!(!b[0].message.contains("93.184.216.34"), "{}", b[0].message);
        assert!(b[0].message.contains("ip:"), "{}", b[0].message);
        assert!(!b[1].message.contains("passport-scan"), "{}", b[1].message);
        assert!(b[1].message.contains("<key>"), "{}", b[1].message);
        assert!(!b[2].message.contains("2a01:4f8"), "{}", b[2].message);
        // loopback and documentation addresses stay readable
        q.sent(3);
        q.push(ev("x", "peer 127.0.0.1:9000 and 203.0.113.9 timed out"));
        assert!(q.batch(10)[0]
            .message
            .contains("127.0.0.1:9000 and 203.0.113.9"));
    }

    #[test]
    fn events_wait_for_turso_folded_and_bounded_and_say_what_they_dropped() {
        // Events wait in the queue until Turso takes them; nothing is lost when it does not
        // answer.
        let mut q = EventQueue::default();
        for _ in 0..3 {
            q.push(ev("repair", "same"));
        }
        assert_eq!(q.len(), 1, "repeats fold");
        assert_eq!(q.batch(10)[0].count, 3);
        for i in 0..EVENT_QUEUE_MAX + 5 {
            q.push(ev("x", &format!("m{i}")));
        }
        assert_eq!(q.len(), EVENT_QUEUE_MAX, "bounded");
        let b = q.batch(10);
        assert_eq!(b.len(), 11, "ten, and one that says how many were dropped");
        assert_eq!(b[10].kind, "events_dropped");
        assert!(b[10].message.contains("6"), "{}", b[10].message);
        // Turso did not answer: everything stays for the next heartbeat
        let silent = azlin_proto::hrana::HranaError::Transport("timed out".into());
        assert!(waits(&mut q, &silent));
        assert_eq!(q.len(), EVENT_QUEUE_MAX);
        q.sent(10);
        assert_eq!(q.len(), EVENT_QUEUE_MAX - 10);
        assert_eq!(
            q.batch(1).len(),
            1,
            "the dropped count went out with the batch"
        );
        // a batch Turso refuses three times is dropped (counted), not retried for ever
        let refused = refusal();
        assert!(waits(&mut q, &refused) && waits(&mut q, &refused));
        assert!(
            !waits(&mut q, &refused),
            "the third refusal drops the head batch"
        );
        assert!(q.batch(100).iter().any(|e| e.kind == "events_dropped"));
    }

    /// A statement the database refused: it judged the rows.
    fn refusal() -> azlin_proto::hrana::HranaError {
        azlin_proto::hrana::HranaError::Stmt(
            "constraint failed".into(),
            "insert into node_events".into(),
        )
    }

    /// The queue's verdict on a send that failed with `e`: true when the batch waits, false when it
    /// was dropped. A failed send is never "sent".
    fn waits(q: &mut EventQueue, e: &azlin_proto::hrana::HranaError) -> bool {
        match q.delivered::<()>(&Err(again(e))) {
            Delivery::Waiting(_) => true,
            Delivery::Dropped(..) => false,
            Delivery::Sent(n) => panic!("a failed send is not sent ({n})"),
        }
    }

    /// The same error once more (the database's error type is not `Clone`).
    fn again(e: &azlin_proto::hrana::HranaError) -> azlin_proto::hrana::HranaError {
        use azlin_proto::hrana::HranaError;
        match e {
            HranaError::Transport(m) => HranaError::Transport(m.clone()),
            HranaError::Http(s, m) => HranaError::Http(*s, m.clone()),
            HranaError::Stmt(m, sql) => HranaError::Stmt(m.clone(), sql.clone()),
            HranaError::Protocol(m) => HranaError::Protocol(m.clone()),
            HranaError::WrongDatabase {
                table,
                home,
                handle,
            } => HranaError::WrongDatabase {
                table: table.clone(),
                home,
                handle,
            },
            HranaError::Partial { at, of, cause } => HranaError::Partial {
                at: *at,
                of: *of,
                cause: Box::new(again(cause)),
            },
        }
    }

    /// TESTROUND29 tls-pin-mismatch: a node that refuses Turso's certificate raises one `tls_pin`
    /// event, and it can only reach Turso once the certificate is trusted again. It was dropped
    /// with its batch after three failed beats (30 s on a dev build, 90 s on a release) and the
    /// watcher paged `logs-dropped` instead of `tls-pin`. A database that does not answer has
    /// refused nothing: the batch waits; only an answer that refuses the rows counts.
    #[test]
    fn an_unreachable_turso_refuses_nothing_so_the_batch_waits() {
        use azlin_proto::hrana::HranaError;
        let mut q = EventQueue::default();
        q.push(err(
            "tls_pin",
            "the control plane's certificate chains to none of the roots pinned for it",
        ));
        let unreachable = HranaError::Transport(
            "error sending request: invalid peer certificate: UnknownIssuer".into(),
        );
        for beat in 0..20 {
            let batch = q.batch(60);
            assert!(
                batch.iter().any(|e| e.kind == "tls_pin"),
                "beat {beat}: still queued"
            );
            assert!(
                waits(&mut q, &unreachable),
                "beat {beat}: no answer is no refusal"
            );
        }
        for status in [500, 502, 503, 504, 599] {
            q.batch(60);
            assert!(
                waits(&mut q, &HranaError::Http(status, "unavailable".into())),
                "{status}: a failing front refused no row either"
            );
        }
        // REVIEW28 B2-3: a refused token, a rate limit and an answer that does not read judged no
        // row either - these dropped the batch on the third beat
        for refusal in [
            HranaError::Http(401, "unauthorized".into()),
            HranaError::Http(403, "forbidden".into()),
            HranaError::Http(404, "no such database".into()),
            HranaError::Http(408, "request timeout".into()),
            HranaError::Http(429, "slow down".into()),
            HranaError::Protocol("missing result".into()),
        ] {
            for beat in 0..5 {
                q.batch(60);
                assert!(
                    waits(&mut q, &refusal),
                    "{refusal}, beat {beat}: the node was refused, not its rows"
                );
            }
        }
        assert_eq!(q.len(), 1, "the event waited through 55 failed beats");
        // an answer that refuses the rows is what the drop is for
        let refused = refusal();
        q.batch(60);
        assert!(waits(&mut q, &refused) && waits(&mut q, &refused));
        assert!(
            !waits(&mut q, &refused),
            "the third refusal drops the batch"
        );
        assert!(q.is_empty());
        assert!(
            q.batch(60).iter().any(|e| e.kind == "events_dropped"),
            "and says so"
        );
        // a request Turso found wrong (400, 413, 422) judged the rows as well
        for refusal in [
            HranaError::Http(400, "bad request".into()),
            HranaError::Http(413, "too large".into()),
            HranaError::Http(422, "unprocessable".into()),
        ] {
            q.push(err("x", "y"));
            q.batch(60);
            assert!(
                waits(&mut q, &refusal) && waits(&mut q, &refusal),
                "{refusal}"
            );
            assert!(!waits(&mut q, &refusal), "{refusal}: the third drops it");
        }
    }

    /// X-DELTA-SCHEMA-MONEY2-23: a v3 node image on a v2 control database (a stale azctl rolled out
    /// a newer image, or an older backup was restored) inserts events that name a column the
    /// database does not have. "No such column" is a statement's error, so the database "judged the
    /// rows", and the third beat dropped the batch - and every batch after it, with one warning
    /// line each, while the heartbeat itself was whole and nothing said why. A schema that is behind
    /// is no verdict on a row: the batch waits, however many beats, for the schema to be applied;
    /// a refused row still drops after three, and a schema gap ends a streak of refusals.
    #[test]
    fn x_delta_schema_money2_23_a_database_behind_in_its_schema_drops_no_events() {
        use azlin_proto::hrana::HranaError;
        let stmt = |m: &str| HranaError::Stmt(m.into(), "insert into node_events".into());
        let gaps = [
            stmt("SQLite error: table node_events has no column named received_at"),
            stmt("SQLite error: no such table: quota_usage"),
            stmt("no such column: received_at"),
            // one failed statement of a pipeline of several (execute_many)
            HranaError::Partial {
                at: 1,
                of: 3,
                cause: Box::new(stmt("table node_events has no column named received_at")),
            },
        ];
        let mut q = EventQueue::default();
        q.push(err("tls_pin", "an event that explains an outage"));
        q.batch(60);
        for gap in &gaps {
            for beat in 0..10 {
                assert!(
                    waits(&mut q, gap),
                    "{gap}, beat {beat}: the rows were not judged"
                );
            }
        }
        assert_eq!(
            q.len(),
            1,
            "the event waited through 40 beats of a database behind"
        );
        // two refusals of a row, a database behind, one more refusal: not three in a row
        assert!(waits(&mut q, &refusal()) && waits(&mut q, &refusal()));
        assert!(waits(&mut q, &gaps[0]), "a schema gap ends the streak");
        assert!(waits(&mut q, &refusal()), "the first of a new streak");
        assert!(waits(&mut q, &refusal()));
        assert!(
            !waits(&mut q, &refusal()),
            "a row the database refuses is still dropped"
        );
        assert!(q.is_empty());
        // and the schema applied: the next batch goes out
        q.push(err("x", "y"));
        q.batch(60);
        // (the count of what was dropped goes out with it)
        assert!(matches!(
            q.delivered::<()>(&Ok(())),
            Delivery::Sent(n) if n >= 1
        ));
        assert!(q.is_empty());
    }

    /// REVIEW28 B2-3 (b): the drop needs three refusals IN A ROW. `failures` was reset only by a
    /// send that went out (and by a drop), so two refusals, any number of beats the database did not
    /// answer, and one more refusal dropped whatever batch was then picked.
    #[test]
    fn an_unanswered_beat_ends_a_streak_of_refusals() {
        use azlin_proto::hrana::HranaError;
        let silent = HranaError::Transport("connection reset".into());
        let mut q = EventQueue::default();
        q.push(err("log", "a row"));
        q.batch(60);
        assert!(waits(&mut q, &refusal()));
        assert!(waits(&mut q, &refusal()));
        assert!(waits(&mut q, &silent), "the database did not answer");
        assert!(
            waits(&mut q, &refusal()),
            "the first refusal of a new streak, not the third of the old one"
        );
        assert_eq!(q.len(), 1, "still queued");
        assert!(waits(&mut q, &refusal()));
        assert!(!waits(&mut q, &refusal()), "three in a row drop it");
        assert!(q.is_empty());
    }

    /// A batch is a pipeline of independent statements: a failure of one of several comes back as
    /// a `Partial`, and what the database judged is the statement that failed. A refused row counts
    /// toward the drop (the others ran; the event rows are written once, so the batch may be sent
    /// again); a locked database is "not now", whatever number of statements the batch had.
    #[test]
    fn a_partial_batch_is_judged_by_the_statement_that_failed() {
        use azlin_proto::hrana::HranaError;
        let partial = |cause: HranaError| HranaError::Partial {
            at: 1,
            of: 3,
            cause: Box::new(cause),
        };
        let mut q = EventQueue::default();
        q.push(err("log", "a poisoned row"));
        q.batch(60);
        let poisoned = partial(refusal());
        assert!(waits(&mut q, &poisoned) && waits(&mut q, &poisoned));
        assert!(!waits(&mut q, &poisoned), "the third drops the batch");
        q.push(err("log", "a row behind a busy database"));
        q.batch(60);
        let busy = partial(HranaError::Stmt(
            "SQLite error: database is locked".into(),
            "insert into node_events".into(),
        ));
        for beat in 0..10 {
            assert!(waits(&mut q, &busy), "beat {beat}");
        }
        assert_eq!(q.len(), 1);
    }

    /// REVIEW28 X-AR3-D18 (ARCH28 AR3-7): each secondary statement of the heartbeat had a
    /// loop-local `*_warned` flag, so one that kept failing (`conditions` feeds the firewall,
    /// time-sync and DNS rules) was one log line per process lifetime, and `sent` advanced all the
    /// same. A spell is told at its third beat in a row, once; a good beat ends it and the next
    /// spell is told again; the ones failing are what `/admin/status` lists.
    #[test]
    fn ar3_7_a_signal_that_keeps_failing_is_told_once_per_spell() {
        let mut h = SignalHealth::new();
        let gap = || {
            Err(failed(
                Failure::Rejected,
                true,
                "no such table: node_status",
            ))
        };
        assert_eq!(h.record(SIGNAL_CONDITIONS, gap()), None);
        assert_eq!(h.record(SIGNAL_CONDITIONS, gap()), None);
        let told = h
            .record(SIGNAL_CONDITIONS, gap())
            .expect("the third beat in a row is told");
        for words in [
            "`conditions`",
            "3 beats",
            "rejected",
            "azctl schema apply",
            "the first error: no such table: node_status",
        ] {
            assert!(told.contains(words), "{words}: {told}");
        }
        assert_eq!(h.record(SIGNAL_CONDITIONS, gap()), None, "once per spell");
        assert_eq!(h.record(SIGNAL_CONDITIONS, gap()), None, "and no more");
        // what /admin/status shows
        assert_eq!(
            h.failing(),
            vec![SignalFailing {
                name: "conditions".into(),
                beats: 5,
                answer: "rejected".into(),
                schema_gap: true,
            }]
        );
        // a beat that went out ends the spell; the next spell is told again
        assert_eq!(h.record(SIGNAL_CONDITIONS, Ok(())), None);
        assert!(h.failing().is_empty());
        let busy = || Err(failed(Failure::Busy, false, ""));
        assert_eq!(h.record(SIGNAL_CONDITIONS, busy()), None);
        assert_eq!(h.record(SIGNAL_CONDITIONS, busy()), None);
        let again = h.record(SIGNAL_CONDITIONS, busy()).expect("a new spell");
        assert!(
            again.contains("busy") && !again.contains("azctl schema apply"),
            "{again}"
        );
        // two failed beats and a good one are a blip, not a spell
        assert_eq!(h.record(SIGNAL_PG_HEALTH, busy()), None);
        assert_eq!(h.record(SIGNAL_PG_HEALTH, busy()), None);
        assert_eq!(h.record(SIGNAL_PG_HEALTH, Ok(())), None);
        assert_eq!(h.record(SIGNAL_PG_HEALTH, busy()), None);
        assert_eq!(
            h.record(SIGNAL_PG_HEALTH, busy()),
            None,
            "the streak was broken"
        );
        // a signal the beat did not send (a follower's frozen records) is not failing
        h.retain_sent(&[SIGNAL_CONDITIONS]);
        let names: Vec<String> = h.failing().into_iter().map(|f| f.name).collect();
        assert_eq!(names, ["conditions"]);
    }

    /// X-DELTA-NODE2-8: a rider the control database refuses was never told. A rider goes out once an
    /// hour; the spell counted beats in a row, the beats between were beats that did not send it
    /// (`retain_sent` ends the spell of a signal a beat did not send), so the spell never reached
    /// three, no `heartbeat_signal` event fired, and the disk-health, block-stats and quota rows
    /// silently never landed. A refusal the database JUDGED is told at the rider's first (the same rows
    /// would be refused again, and the spell ends at the next beat anyway); a rider that did not get
    /// there is a blip and keeps its three beats; the secondary statements of every beat keep theirs.
    /// RED by the fix reverted: the first refusal of a rider is not told.
    #[test]
    fn x_delta_node2_8_a_rider_the_database_judged_is_told_at_its_first_refusal() {
        let mut h = SignalHealth::new();
        let gap = || {
            Err(failed(
                Failure::Rejected,
                true,
                "no such column: received_at",
            ))
        };
        for rider in [
            DiskHealthRow::TABLE,
            BlockStatsRow::TABLE,
            QUOTA_USAGE_TABLE,
        ] {
            let told = h
                .record(rider, gap())
                .unwrap_or_else(|| panic!("{rider}: a refused rider was not told"));
            let want = [
                format!("`{rider}`"),
                "1 beat in a row".to_string(),
                "rejected".to_string(),
                "azctl schema apply".to_string(),
            ];
            for words in &want {
                assert!(told.contains(words.as_str()), "{words}: {told}");
            }
            assert_eq!(h.record(rider, gap()), None, "once per spell");
        }
        // the beats between two hours end the spell; the next hour's refusal is a spell of its own
        h.retain_sent(&[]);
        assert!(h.failing().is_empty());
        assert!(
            h.record(DiskHealthRow::TABLE, gap()).is_some(),
            "the next hour's refusal is told again"
        );
        // a rider that did not get there is a blip, and a secondary statement keeps its three beats
        h.retain_sent(&[]);
        let busy = || Err(failed(Failure::Busy, false, ""));
        assert_eq!(h.record(DiskHealthRow::TABLE, busy()), None);
        assert_eq!(h.record(DiskHealthRow::TABLE, busy()), None);
        assert!(
            h.record(DiskHealthRow::TABLE, busy()).is_some(),
            "the third"
        );
        assert_eq!(h.record(SIGNAL_CONDITIONS, gap()), None);
        assert_eq!(h.record(SIGNAL_CONDITIONS, gap()), None);
        assert!(h.record(SIGNAL_CONDITIONS, gap()).is_some());
    }

    /// A secondary statement that failed.
    fn failed(failure: Failure, schema_gap: bool, cause: &str) -> SignalFailure {
        SignalFailure {
            failure,
            schema_gap,
            cause: cause.into(),
        }
    }

    /// X-DELTA-NODE-DATA-15 (X-AR3-D18): a node whose `conditions` never lands leaves the firewall,
    /// time-sync and DNS rules blind, and the event said "the database's answer: rejected" - the
    /// failure class and nothing of the cause, which `send_signal` dropped. The spell keeps the
    /// first error of its first beat, scrubbed like every line that leaves the node (a token in
    /// an error text is gone), and the event of the third beat says it; the failure is read from
    /// the statement's own error, so a batch's `Partial` is its failed statement's words.
    #[test]
    fn x_delta_node_data_15_the_event_of_a_failing_signal_carries_its_cause() {
        use azlin_proto::hrana::HranaError;
        let refused = HranaError::Http(
            403,
            "forbidden: token eyJhbGciOiJFZERTQSJ9.eyJhIjoicnciLCJ4IjoxfQ.c2lnbmF0dXJl may not write node_status".into(),
        );
        let why = SignalFailure::of(&refused);
        assert_eq!(why.failure, Failure::Denied);
        assert!(!why.cause.contains("eyJhbGci"), "scrubbed: {}", why.cause);
        assert!(
            why.cause.contains("may not write node_status"),
            "{}",
            why.cause
        );
        let mut h = SignalHealth::new();
        assert_eq!(h.record(SIGNAL_CONDITIONS, Err(why.clone())), None);
        // the cause changes under the spell: the event keeps what began it
        let later = SignalFailure::of(&HranaError::Transport("connection reset".into()));
        assert_eq!(h.record(SIGNAL_CONDITIONS, Err(later.clone())), None);
        let told = h
            .record(SIGNAL_CONDITIONS, Err(later))
            .expect("told at the third beat");
        assert!(
            told.contains("the first error:") && told.contains("may not write node_status"),
            "{told}"
        );
        assert!(!told.contains("eyJhbGci"), "{told}");
        // a batch's failure is the failed statement's words, not the batch's
        let partial = HranaError::Partial {
            at: 2,
            of: 4,
            cause: Box::new(HranaError::Stmt(
                "SQLite error: no such table: node_events [SQLITE_ERROR]".into(),
                "insert into node_events".into(),
            )),
        };
        let why = SignalFailure::of(&partial);
        assert_eq!(why.failure, Failure::Rejected);
        assert!(why.schema_gap, "the table is not there");
        assert!(
            why.cause.contains("no such table: node_events"),
            "{}",
            why.cause
        );
        assert!(!why.cause.contains("statement 2 of 4"), "{}", why.cause);
        // no cause, no clause (a signal that could not be built says it itself)
        let mut h = SignalHealth::new();
        h.record(SIGNAL_PG_HEALTH, Err(failed(Failure::Busy, false, "")));
        h.record(SIGNAL_PG_HEALTH, Err(failed(Failure::Busy, false, "")));
        let told = h
            .record(SIGNAL_PG_HEALTH, Err(failed(Failure::Busy, false, "")))
            .expect("told");
        assert!(!told.contains("the first error"), "{told}");
    }

    /// A control database that answers from a script, one answer to a request, and with every
    /// statement ok once the script is spent; it keeps the bodies of the requests it got.
    struct Scripted {
        answers: Mutex<VecDeque<Result<(u16, Vec<u8>), String>>>,
        requests: Arc<Mutex<Vec<String>>>,
    }

    impl Scripted {
        fn new(
            script: impl IntoIterator<Item = Result<(u16, Vec<u8>), String>>,
        ) -> (Scripted, Arc<Mutex<Vec<String>>>) {
            let requests = Arc::new(Mutex::new(Vec::new()));
            let db = Scripted {
                answers: Mutex::new(script.into_iter().collect()),
                requests: requests.clone(),
            };
            (db, requests)
        }
    }

    impl azlin_proto::hrana::HttpPost for Scripted {
        fn post_json<'a>(
            &'a self,
            _url: &'a str,
            _bearer: Option<&'a str>,
            body: Vec<u8>,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>,
        > {
            let text = String::from_utf8_lossy(&body).into_owned();
            // every statement of the request is ok, and then its close
            let statements = serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|v| v["requests"].as_array().map(Vec::len))
                .unwrap_or(1)
                .saturating_sub(1);
            self.requests.lock().unwrap().push(text);
            let scripted = self.answers.lock().unwrap().pop_front();
            let answer = scripted.unwrap_or_else(|| {
                let ok = json!({"type": "ok", "response": {"type": "execute", "result": {"cols": [], "rows": []}}});
                let mut results = vec![ok; statements];
                results.push(json!({"type": "ok", "response": {"type": "close"}}));
                Ok((200, serde_json::to_vec(&json!({ "results": results })).unwrap()))
            });
            Box::pin(async move { answer })
        }
    }

    /// TESTROUND29 tls-pin-mismatch, through the heartbeat's own send: the node's certificate
    /// check refuses Turso's front (a transport error) for a dozen beats, the front then fails
    /// (503) for a few, and the one `tls_pin` event raised in all that is still queued, and goes
    /// out with the first beat that reaches Turso. The batch was dropped at the third beat.
    #[tokio::test]
    async fn the_tls_pin_event_waits_out_a_control_database_that_cannot_be_reached() {
        let refused_cert = "error sending request for url (https://localhost:54531/v2/pipeline): \
                            client error (Connect): invalid peer certificate: UnknownIssuer";
        let script = (0..12)
            .map(|_| Err(refused_cert.to_string()))
            .chain((0..4).map(|_| Ok((503, b"service unavailable".to_vec()))));
        let (db, requests) = Scripted::new(script);
        let client = azlin_proto::hrana::Client::new(db, "libsql://db.example", None);
        let queue = Mutex::new(EventQueue::default());
        queue.lock().unwrap().push(err(
            "tls_pin",
            "the control plane's certificate chains to none of the roots pinned for it",
        ));
        for beat in 0..16 {
            assert!(
                matches!(
                    send_events(&client, &queue, 7, 60).await,
                    Delivery::Waiting(_)
                ),
                "beat {beat}: nothing reached Turso"
            );
            assert_eq!(
                queue.lock().unwrap().len(),
                1,
                "beat {beat}: the event waits for the next one"
            );
        }
        assert!(
            matches!(send_events(&client, &queue, 7, 60).await, Delivery::Sent(1)),
            "Turso is trusted and back: the event goes out"
        );
        assert!(queue.lock().unwrap().is_empty());
        {
            let requests = requests.lock().unwrap();
            assert_eq!(requests.len(), 17, "one request a beat");
            let last = requests.last().unwrap();
            assert!(
                last.contains("tls_pin") && last.contains("node_events"),
                "{last}"
            );
            assert!(
                requests.iter().all(|r| !r.contains("events_dropped")),
                "nothing was dropped on the way"
            );
        }
        assert!(
            matches!(send_events(&client, &queue, 7, 60).await, Delivery::Sent(0)),
            "nothing is left to send, and no summary of dropped events"
        );
    }

    /// REVIEW28 B2-3 through the heartbeat's own send: a token Turso refuses (401), a rate limit
    /// (429) and an answer that does not read judge no row, and the third beat dropped the batch
    /// in each case - the events that would have explained the refusal were the first to go. A dozen
    /// beats of each, and the event is still queued and goes out with the first good one.
    #[tokio::test]
    async fn a_refused_token_waits_with_the_batch() {
        let answers: Vec<Result<(u16, Vec<u8>), String>> = (0..12)
            .map(|_| Ok((401, b"unauthorized".to_vec())))
            .chain((0..12).map(|_| Ok((429, b"slow down".to_vec()))))
            .chain((0..12).map(|_| Ok((200, b"this is not JSON".to_vec()))))
            .collect();
        let (db, requests) = Scripted::new(answers);
        let client = azlin_proto::hrana::Client::new(db, "libsql://db.example", None);
        let queue = Mutex::new(EventQueue::default());
        queue.lock().unwrap().push(err(
            "disk_full",
            "the metadata disk is full: the event the refused token would have explained",
        ));
        for beat in 0..36 {
            let delivery = send_events(&client, &queue, 7, 60).await;
            assert!(
                matches!(delivery, Delivery::Waiting(_)),
                "beat {beat}: {delivery:?}"
            );
            assert_eq!(
                queue.lock().unwrap().len(),
                1,
                "beat {beat}: the event is still queued"
            );
        }
        assert!(matches!(
            send_events(&client, &queue, 7, 60).await,
            Delivery::Sent(1)
        ));
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 37, "one request a beat");
        assert!(
            requests.iter().all(|r| !r.contains("events_dropped")),
            "nothing was dropped on the way"
        );
    }

    /// The answer of a pipeline whose one statement failed with `error`.
    fn statement_error(error: &str) -> Result<(u16, Vec<u8>), String> {
        let body = format!(
            r#"{{"results":[{{"type":"error","error":{error}}},{{"type":"ok","response":{{"type":"close"}}}}]}}"#
        );
        Ok((200, body.into_bytes()))
    }

    /// X-DELTA-NODE-DATA-14, through the heartbeat's own send: a control database whose disk fails,
    /// is full or read-only, or whose token may not write `node_events`, answers with a statement
    /// error that is not about the row. Each of these was `Other`, so `Rejected`, so "the database
    /// judged the rows", and the third beat dropped the batch - up to 60 events, the ones that explain
    /// the outage. A dozen beats of each (the words of the engine, the same with only its code
    /// and the code alone), and the event is still queued; a constraint it refuses still drops the batch on
    /// the third beat (`a_batch_turso_refuses_is_dropped_on_the_third_beat_and_counted`).
    #[tokio::test]
    async fn x_delta_node_data_14_a_database_whose_disk_fails_keeps_the_events() {
        let errors = [
            r#"{"message":"SQLite error: disk I/O error","code":"SQLITE_IOERR"}"#,
            r#"{"message":"SQLite error: database or disk is full","code":"SQLITE_FULL"}"#,
            r#"{"message":"SQLite error: attempt to write a readonly database","code":"SQLITE_READONLY"}"#,
            r#"{"message":"SQLite error: not authorized","code":"SQLITE_AUTH"}"#,
            r#"{"message":"a wording no release of the server has said","code":"SQLITE_FULL"}"#,
            r#"{"message":"SQLite error: database disk image is malformed"}"#,
        ];
        let script: Vec<Result<(u16, Vec<u8>), String>> = errors
            .iter()
            .flat_map(|e| (0..6).map(|_| statement_error(e)))
            .collect();
        let (db, requests) = Scripted::new(script);
        let client = azlin_proto::hrana::Client::new(db, "libsql://db.example", None);
        let queue = Mutex::new(EventQueue::default());
        queue.lock().unwrap().push(err(
            "disk_full",
            "the metadata disk is full: the event the control database's refusal would have explained",
        ));
        for (beat, error) in errors
            .iter()
            .flat_map(|e| (0..6).map(move |_| e))
            .enumerate()
        {
            let delivery = send_events(&client, &queue, 7, 60).await;
            assert!(
                matches!(delivery, Delivery::Waiting(_)),
                "beat {beat} ({error}): {delivery:?}"
            );
            assert_eq!(
                queue.lock().unwrap().len(),
                1,
                "beat {beat} ({error}): the event is still queued"
            );
        }
        // the first good beat sends it, with nothing dropped on the way
        assert!(matches!(
            send_events(&client, &queue, 7, 60).await,
            Delivery::Sent(1)
        ));
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 37);
        assert!(
            requests.iter().all(|r| !r.contains("events_dropped")),
            "nothing was dropped"
        );
    }

    /// The other side of the same rule: Turso answers and refuses the rows (a statement of the
    /// batch fails), the batch is dropped on the third beat so that it does not stop every later
    /// event, and the next beat says how many went.
    #[tokio::test]
    async fn a_batch_turso_refuses_is_dropped_on_the_third_beat_and_counted() {
        let refusal = serde_json::to_vec(&json!({"results": [
            {"type": "error", "error": {"message": "constraint failed"}},
            {"type": "ok", "response": {"type": "close"}},
        ]}))
        .unwrap();
        let (db, requests) = Scripted::new((0..3).map(|_| Ok((200, refusal.clone()))));
        let client = azlin_proto::hrana::Client::new(db, "libsql://db.example", None);
        let queue = Mutex::new(EventQueue::default());
        queue
            .lock()
            .unwrap()
            .push(err("log", "a row Turso will not take"));
        for beat in 0..2 {
            assert!(matches!(
                send_events(&client, &queue, 7, 60).await,
                Delivery::Waiting(_)
            ));
            assert_eq!(queue.lock().unwrap().len(), 1, "beat {beat}: tried again");
        }
        assert!(matches!(
            send_events(&client, &queue, 7, 60).await,
            Delivery::Dropped(1, _)
        ));
        assert!(
            queue.lock().unwrap().is_empty(),
            "the third refusal drops the batch"
        );
        assert!(
            matches!(send_events(&client, &queue, 7, 60).await, Delivery::Sent(1)),
            "the summary of what was dropped"
        );
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 4);
        assert!(requests[3].contains("events_dropped"), "{}", requests[3]);
    }

    /// A node's report for the tests: its status row and a disk-health row, a block_stats row (with
    /// the S3 window reserved from `stats`) and a quota row.
    fn report_with_riders<'a>(stats: &'a Stats) -> Report<'a> {
        let smart = super::super::repair::Smart {
            healthy: true,
            reallocated: Some(0),
            pending: Some(0),
            temp_c: Some(38),
            power_on_hours: Some(1200),
            io_errors: Some(0),
        };
        let status = Stmt::new("insert into node_status(node_id) values(?1)", args![7i64]);
        let mut report = Report::new(7, status);
        report.row(&DiskHealthRow {
            disk: "azlin-data0",
            at: UnixSecs::new(1_700_000_000),
            healthy: true,
            smart: &smart,
        });
        report.window(stats.reserve_window());
        report.row(&BlockStatsRow {
            block_id: 1,
            bytes: 1,
            objects: 1,
            garbage: None,
            requests: Some(2),
            errors: Some(0),
            p50_ms: Some(4),
            p99_ms: Some(4),
        });
        report.extend(
            QUOTA_USAGE_TABLE,
            vec![Stmt::new(
                "insert or replace into quota_usage(bucket) values(?1)",
                args![1i64],
            )],
        );
        report
    }

    /// X-DELTA-NODE-DATA-13, through `send_riders` and `cadence_move`, what the heartbeat loop runs
    /// after the status row: the riders shared the status row's request, so a rider the control
    /// database refuses (a column the schema lacks, a table the token may not write) failed the whole
    /// beat at every beat - the status row was written, `received_at` never refreshed, the node read as
    /// not heard after 120 s while it served, and each retry wrote the disk-health row again with a new
    /// `at` and put the S3 window back. Now each table is a request of its own: the refused one fails
    /// its own signal and moves its cadence on (the spell tells it), the others go out, and the window
    /// is spent when its row went out.
    #[tokio::test]
    async fn x_delta_node_data_13_a_rider_the_database_refuses_fails_its_own_signal_not_the_beat() {
        // the spells of this test's signals are this thread's own (X-OFFSITE2-3)
        let _own = own_signals();
        let stats = Stats::default();
        stats.record("put", 4, false);
        stats.record("put", 4, true);
        let mut report = report_with_riders(&stats);
        assert_eq!(report.len(), 4, "the status row and three riders");
        assert_eq!(
            report.tables(),
            "node_status, disk_health, block_stats, quota_usage"
        );
        // the disk-health table lacks a column of this release: refused for good; the rest goes out
        let (db, requests) = Scripted::new([statement_error(
            r#"{"message":"SQLite error: table disk_health has no column named received_at","code":"SQLITE_ERROR"}"#,
        )]);
        let client = azlin_proto::hrana::Client::new(db, "libsql://db.example", None);
        let mut sent = Vec::new();
        let fates = send_riders(&client, &mut report, &mut sent).await;
        assert_eq!(
            fates,
            [
                ("disk_health", Went::Judged),
                ("block_stats", Went::Out),
                ("quota_usage", Went::Out)
            ]
        );
        assert_eq!(sent, ["disk_health", "block_stats", "quota_usage"]);
        {
            let requests = requests.lock().unwrap();
            assert_eq!(requests.len(), 3, "a request a table");
            assert!(
                requests.iter().all(|r| !r.contains("node_status")),
                "the status row is not among them"
            );
            assert!(requests[0].contains("disk_health"), "{}", requests[0]);
            assert!(requests[1].contains("block_stats"), "{}", requests[1]);
            assert!(requests[2].contains("quota_usage"), "{}", requests[2]);
        }
        // the cadences: a refused rider is done for this hour (its spell tells it), the others went
        assert_eq!(cadence_move("disk_health", Went::Judged), Move::DiskDone);
        assert_eq!(cadence_move("quota_usage", Went::Out), Move::QuotaDone);
        assert_eq!(cadence_move("block_stats", Went::Out), Move::Stay);
        // the block_stats row went out: its window is spent, not back in the counters
        drop(report);
        assert_eq!(stats.reserve_window().figures(), (0, 0, 0, 0), "spent");
        // the refusal is the signal's: a spell with the database's words
        let failing = signal_health().failing();
        let spell = failing
            .iter()
            .find(|f| f.name == "disk_health")
            .expect("the refused rider is a failing signal");
        assert_eq!((spell.beats, spell.answer.as_str()), (1, "rejected"));
        assert!(
            failing.iter().all(|f| f.name == "disk_health"),
            "{failing:?}"
        );
    }

    /// X-DELTA-NODE-DATA-13: a rider that did not get there (a 503 of the front, a database that was
    /// locked) stays due, and the block_stats row that did not go out gives its window back; one
    /// that was refused for good moves its cadence on. The mapping of a failure to the fate is the
    /// classifier's (`Went::of_failure`), the cadence's is `cadence_move`.
    #[tokio::test]
    async fn x_delta_node_data_13_a_rider_that_did_not_get_there_is_sent_again_by_the_next_beat() {
        // its spells are this thread's own too, and are not the other test's (X-OFFSITE2-3)
        let _own = own_signals();
        let stats = Stats::default();
        stats.record("put", 4, false);
        stats.record("put", 4, true);
        let mut report = report_with_riders(&stats);
        let (db, _requests) = Scripted::new([
            Ok((503, b"unavailable".to_vec())),
            statement_error(
                r#"{"message":"SQLite error: database is locked","code":"SQLITE_BUSY"}"#,
            ),
        ]);
        let client = azlin_proto::hrana::Client::new(db, "libsql://db.example", None);
        let mut sent = Vec::new();
        let fates = send_riders(&client, &mut report, &mut sent).await;
        assert_eq!(
            fates,
            [
                ("disk_health", Went::Waits),
                ("block_stats", Went::Waits),
                ("quota_usage", Went::Out)
            ]
        );
        assert_eq!(cadence_move("disk_health", Went::Waits), Move::Stay);
        assert_eq!(cadence_move("block_stats", Went::Waits), Move::StatsAgain);
        assert_eq!(cadence_move("quota_usage", Went::Waits), Move::Stay);
        // the block_stats row did not go out: the window is back when the report is dropped
        drop(report);
        assert_eq!(
            stats.reserve_window().figures().0,
            2,
            "the unsent row gave its window back"
        );
        // what the database judged moves on, whatever the table
        assert_eq!(cadence_move("block_stats", Went::Judged), Move::Stay);
        for failure in Failure::ALL {
            let want = matches!(failure, Failure::Rejected | Failure::Denied);
            assert_eq!(
                Went::of_failure(failure) == Went::Judged,
                want,
                "{failure:?}"
            );
        }
    }

    /// X-OFFSITE2-3: the two tests above sent a rider through `send_riders` and read the spell of
    /// `disk_health` back from ONE registry, the process-wide one, so whenever the scheduler ran
    /// them at the same time one saw the other's spell (beats 2 for 1, or `block_stats` among the
    /// failing ones) and failed. Two threads and a barrier between "recorded" and "read" make that
    /// meeting certain instead of left to the scheduler: on the process-wide registry both would
    /// read two beats; each thread's own registry holds its own spell and only that.
    #[test]
    fn x_offsite2_3_two_threads_with_their_own_signals_do_not_see_each_others_spells() {
        let both_recorded = std::sync::Arc::new(std::sync::Barrier::new(2));
        let threads: Vec<_> = (0..2)
            .map(|_| {
                let both_recorded = both_recorded.clone();
                std::thread::spawn(move || {
                    let _own = own_signals();
                    signal_health().record(
                        DiskHealthRow::TABLE,
                        Err(failed(Failure::Rejected, false, "no such column")),
                    );
                    both_recorded.wait();
                    signal_health().failing()
                })
            })
            .collect();
        for thread in threads {
            let failing = thread.join().expect("a thread of the test");
            assert_eq!(failing.len(), 1, "{failing:?}");
            assert_eq!(
                (failing[0].name.as_str(), failing[0].beats),
                ("disk_health", 1),
                "{failing:?}"
            );
        }
    }

    #[test]
    fn the_open_s3_connections_count_up_and_down_with_the_connections() {
        let s = Stats::default();
        assert_eq!(s.open_connections(), 0);
        s.opened();
        s.opened();
        assert_eq!(s.open_connections(), 2);
        s.closed();
        assert_eq!(s.open_connections(), 1);
        let v = serde_json::json!({ "s3_connections": s.open_connections() });
        assert_eq!(
            v["s3_connections"], 1,
            "/admin/status reports it as a number"
        );
    }

    /// A body that never sends anything.
    struct Stall;

    impl http_body::Body for Stall {
        type Data = Bytes;
        type Error = std::convert::Infallible;
        fn poll_frame(
            self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Option<Result<http_body::Frame<Bytes>, Self::Error>>> {
            std::task::Poll::Pending
        }
    }

    #[tokio::test]
    async fn an_admin_body_is_read_up_to_64_kib_in_time_and_refused_with_413_or_408_past_it() {
        let secs = Duration::from_secs(5);
        let full = Full::new(Bytes::from(vec![b'x'; ADMIN_BODY_MAX]));
        assert_eq!(admin_body(full, secs).await.unwrap().len(), ADMIN_BODY_MAX);
        let over = Full::new(Bytes::from(vec![b'x'; ADMIN_BODY_MAX + 1]));
        let (status, _) = admin_body(over, secs).await.unwrap_err();
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
        let stalled = admin_body(Stall, Duration::from_millis(100));
        let answer = tokio::time::timeout(Duration::from_secs(3), stalled).await;
        let Ok(Err((status, why))) = answer else {
            panic!("a stalled body ends in time with an error: {answer:?}");
        };
        assert_eq!(status, StatusCode::REQUEST_TIMEOUT, "{why}");
        const { assert!(ADMIN_BODY_MAX >= 16 * 1024, "dozens of master keys fit") };
    }

    /// REVIEW28 B2-TS3: the head timeout was tested on a server the test built itself
    /// (`admin_http1(200 ms)`), and nothing showed that `serve` or the waiting server used it. Both end
    /// in `admin_connection` now, and this drives the real waiting server (its own TLS, its own
    /// connection code) with a client that opens a connection, finishes the handshake, sends half a
    /// head and stops: the server closes the connection within the head timeout.
    #[tokio::test]
    async fn b2_ts3_the_waiting_server_cuts_off_a_client_that_never_finishes_its_head() {
        use super::super::cluster::tls::{
            admin_client_config, admin_server_config, node_identity, AdminClients,
        };
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        crate::util::install_crypto_provider();
        let node = azlin_proto::keys::Seed::generate().identity();
        let (cert, key) = node_identity(&node, "n1").unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(
            admin_server_config(cert, key, AdminClients::Anyone).unwrap(),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let _waiting = serve_waiting_with(listener, acceptor, 1, Duration::from_millis(200));
        let connector = tokio_rustls::TlsConnector::from(Arc::new(
            admin_client_config(node.verifying_key().to_bytes()).unwrap(),
        ));
        let tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
        let name = rustls::pki_types::ServerName::try_from("n1").unwrap();
        let mut tls = connector.connect(name, tcp).await.unwrap();
        tls.write_all(b"POST /admin/drain HTTP/1.1\r\nHost: n1\r\n")
            .await
            .unwrap();
        let mut buf = [0u8; 256];
        let read = tokio::time::timeout(Duration::from_secs(5), tls.read(&mut buf)).await;
        assert!(
            matches!(read, Ok(Ok(0)) | Ok(Err(_))),
            "the server closed the connection that never finished its head: {read:?}"
        );
    }

    /// REVIEW28 B2-TS4: the pinned-client test (c13) goes through the waiting server, whose service
    /// never reads a body, and `admin_body` was only tried on a `Full` body. A real connection, the
    /// real `admin_connection` and the body reader `route` and `renewal` use (`read_body`, on hyper's
    /// `Incoming`): a body within the cap arrives whole, an empty one is empty. (Past the cap the
    /// answer is 413, tried on a body in `an_admin_body_is_read_up_to_64_kib..`: over a socket the
    /// server answers before the client has sent it all and may reset the connection.)
    #[tokio::test]
    async fn b2_ts4_a_body_reaches_the_admin_port_whole_through_a_real_connection() {
        use super::super::cluster::tls::{
            admin_client_config, admin_server_config, node_identity, AdminClients,
        };
        crate::util::install_crypto_provider();
        let node = azlin_proto::keys::Seed::generate().identity();
        let (cert, key) = node_identity(&node, "n1").unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(
            admin_server_config(cert, key, AdminClients::Anyone).unwrap(),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    continue;
                };
                let acceptor = acceptor.clone();
                tokio::spawn(async move {
                    let Some(tls) = admin_tls(&acceptor, stream).await else {
                        return;
                    };
                    let svc = hyper::service::service_fn(|req: Request<Incoming>| async move {
                        Ok::<_, std::convert::Infallible>(match read_body(req).await {
                            Ok(body) => reply(StatusCode::OK, body.len().to_string(), "text/plain"),
                            Err(refused) => refused_body(refused),
                        })
                    });
                    let _ = admin_connection(tls, svc, Duration::from_secs(5)).await;
                });
            }
        });
        let client = reqwest::Client::builder()
            .use_preconfigured_tls(admin_client_config(node.verifying_key().to_bytes()).unwrap())
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        for len in [0usize, 1, 40_000, ADMIN_BODY_MAX] {
            let r = client
                .post(format!("https://{addr}/admin/anything"))
                .body(vec![b'x'; len])
                .send()
                .await
                .unwrap_or_else(|e| panic!("{len} bytes: {e:?}"));
            assert_eq!(r.status().as_u16(), 200, "{len} bytes");
            let said = crate::util::http::text_capped(r, crate::util::http::ANSWER_MAX)
                .await
                .unwrap();
            assert_eq!(said, len.to_string(), "the server read the whole body");
        }
        server.abort();
    }

    /// A node that shuts down waits for the S3 requests it is answering, and no longer than its
    /// limit.
    #[tokio::test]
    async fn settle_waits_for_the_requests_being_answered() {
        let s = Stats::default();
        s.in_flight.fetch_add(1, Ordering::Relaxed);
        assert!(
            !s.settle(Duration::from_millis(60)).await,
            "one is still answered"
        );
        s.in_flight.fetch_sub(1, Ordering::Relaxed);
        assert!(s.settle(Duration::from_millis(60)).await);
    }

    /// K5-2: the heartbeat's missing pieces come from meta.db. When the count does not read, the
    /// report is MISSING_UNKNOWN (-1) with the reason, never 0: before the fix
    /// `missing_count(..).unwrap_or(0)` reported 0, the pieces-missing and repair-stuck pages
    /// stayed silent, and the rollout gate opened.
    #[test]
    fn k5_2_an_unread_missing_count_is_reported_unknown_never_0() {
        use crate::s3d::meta::db::MetaDb;
        let db = MetaDb::open_memory().unwrap();
        assert_eq!(
            reported_missing(db.missing_count(Some(0))),
            (0, None),
            "setup: a count that reads"
        );
        db.break_table_for_test("missing");
        let read = db.missing_count(Some(0));
        assert!(
            read.is_failed(),
            "setup: the broken table fails (the fault fired)"
        );
        let (missing, why) = reported_missing(read);
        assert_eq!(
            missing, MISSING_UNKNOWN,
            "K5-2: an unread count is reported as {missing}"
        );
        assert!(
            why.is_some_and(|w| w.contains("missing")),
            "the reason is kept for the event"
        );
    }

    /// The leader records what each read-only bucket stored when it turned read-only, once, and
    /// drops the record when the bucket takes writes again: an owner's index commits on the drive
    /// may go INDEX_ALLOWANCE past that (s3 auth `index_commit`). A bucket of another cluster, a
    /// deleted one or one whose usage it cannot read is left alone.
    #[test]
    fn the_leader_records_a_read_only_bucket_s_bytes_once_and_drops_them_when_it_writes_again() {
        use azlin_proto::control::{Bucket, ReadOnlyWhy};
        let bucket = |name: &str, block_id: i64, read_only: bool| Bucket {
            name: name.into(),
            block_id,
            quota_bytes: azlin_proto::units::ByteSize::tib(1),
            read_only,
            canary: false,
            created_at: 0,
            deleted_at: None,
            retention_days: azlin_proto::units::Days::new(14),
            lockdown_until: None,
            ban_until: None,
            read_only_reason: ReadOnlyWhy::Unpaid,
        };
        let mut gone = bucket("d-gone", 1, true);
        gone.deleted_at = Some(5);
        let buckets = vec![
            bucket("d-new", 1, true),
            bucket("d-kept", 1, true),
            bucket("d-paid", 1, false),
            bucket("d-open", 1, false),
            bucket("d-elsewhere", 9, true),
            bucket("d-unread", 1, true),
            gone,
        ];
        let recorded: std::collections::BTreeSet<String> =
            ["d-kept".to_string(), "d-paid".to_string()].into();
        let held = |name: &str| match name {
            "d-unread" => Read::Failed("database disk image is malformed".into()),
            "d-new" => Read::Found(900 << 20),
            _ => Read::Found(1),
        };
        let (record, drop) = frozen_changes(&buckets, &recorded, |b| b.block_id == 1, held);
        assert_eq!(record, vec![("d-new".to_string(), 900 << 20)]);
        assert_eq!(drop, vec!["d-paid".to_string()]);
    }

    /// X-AR2-A9 with X-DELTA-SCHEMA-MONEY2-28 (`planning/architecture.md` 4.1: a node-written row is judged by its signature): the rows the
    /// install refused (a node token wrote them) are deleted by the leader - those of buckets of its cluster that exist, whether the
    /// bucket is read-only (the record is written again in the same batch, the insert being `insert or ignore`) or takes writes - and
    /// never one of another cluster's bucket or of a deleted one. A refused row is no record: `recorded` holds the verified rows only, so
    /// the read-only bucket with a forged row is recorded.
    #[test]
    fn x_ar2_a9_the_leader_deletes_the_rows_nobody_of_the_cluster_signed_and_records_the_freeze_again(
    ) {
        use azlin_proto::control::{Bucket, ReadOnlyWhy};
        let bucket = |name: &str, block_id: i64, read_only: bool| Bucket {
            name: name.into(),
            block_id,
            quota_bytes: azlin_proto::units::ByteSize::tib(1),
            read_only,
            canary: false,
            created_at: 0,
            deleted_at: None,
            retention_days: azlin_proto::units::Days::new(14),
            lockdown_until: None,
            ban_until: None,
            read_only_reason: ReadOnlyWhy::Unpaid,
        };
        let mut gone = bucket("d-gone", 1, true);
        gone.deleted_at = Some(5);
        let buckets = vec![
            bucket("d-frozen", 1, true),
            bucket("d-open", 1, false),
            bucket("d-elsewhere", 9, true),
            gone,
        ];
        let refused: Vec<String> = ["d-frozen", "d-open", "d-elsewhere", "d-gone", "d-unknown"]
            .map(String::from)
            .into();
        let ours = |b: &Bucket| b.block_id == 1;
        assert_eq!(
            refused_records(&buckets, &refused, ours),
            vec!["d-frozen".to_string(), "d-open".to_string()],
            "the rows of its cluster's buckets that exist: a read-only one and one that takes writes"
        );
        // the forged row of the read-only bucket is no record: the bucket is recorded, by the leader's own signature
        let recorded = std::collections::BTreeSet::new();
        let (record, thawed) = frozen_changes(&buckets, &recorded, ours, |_| Read::Found(7));
        assert_eq!(record, vec![("d-frozen".to_string(), 7)]);
        assert!(thawed.is_empty());
    }

    /// DURABLE27 round 2 (a K4 pattern): a freeze record had no generation. A thaw and a refreeze
    /// between two polls looked like one long freeze, and the old bytes stayed the new freeze's
    /// baseline. A record whose bucket row moved past the version it was made at is made again; a
    /// record without a kept version (a new term) is taken as it is.
    #[test]
    fn round2_a_bucket_frozen_again_between_two_polls_gets_a_new_record() {
        let bucket = |name: &str| azlin_proto::control::Bucket {
            name: name.into(),
            block_id: 1,
            quota_bytes: azlin_proto::units::ByteSize::ZERO,
            read_only: true,
            canary: false,
            created_at: 0,
            deleted_at: None,
            retention_days: azlin_proto::units::Days::new(14),
            lockdown_until: None,
            ban_until: None,
            read_only_reason: azlin_proto::control::ReadOnlyWhy::Unpaid,
        };
        let buckets = vec![bucket("d-refrozen"), bucket("d-same"), bucket("d-unknown")];
        let recorded: std::collections::BTreeSet<String> = ["d-refrozen", "d-same", "d-unknown"]
            .map(String::from)
            .into();
        let generation = |name: &str| match name {
            "d-refrozen" => Some(9),
            "d-same" => Some(4),
            "d-unknown" => Some(2),
            _ => None,
        };
        let kept: std::collections::BTreeMap<String, i64> =
            [("d-refrozen".to_string(), 7), ("d-same".to_string(), 4)].into();
        let again = refrozen(&buckets, &recorded, |_| true, generation, &kept);
        assert_eq!(
            again,
            vec!["d-refrozen".to_string()],
            "the record of the earlier freeze stays"
        );
    }
}

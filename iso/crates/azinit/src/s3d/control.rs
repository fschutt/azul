//! The control plane as a node sees it: poll Turso, cache the snapshot in the state home,
//! unseal the block key and the block secrets in memory, and keep serving from the cache when
//! Turso is down. Writes are refused once the cache is older than 24 h (configurable), because
//! revocations and read-only flags must not be ignored for long.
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

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use azlin_proto::args;
use azlin_proto::control::*;
use azlin_proto::creds::{self, EpochSecret};
use azlin_proto::hrana::HranaError;
use azlin_proto::keys::{ed, BoxKey, KeyError};
use azlin_proto::master::{self, AccessKeyFields, GenerationRow, Pin, Trust};
use azlin_proto::nodesig::{self, FrozenJudged, NodeSignKey};
use azlin_proto::outcome::Read;
use azlin_proto::rowsig::{self, Sticky};
use azlin_proto::Secret;
use serde::{Deserialize, Serialize};

use super::{BuildKind, BUILD};
use crate::util::http::ControlClient;
use crate::util::now;
use azlin_proto::units::{Secs, UnixSecs};

/// The snapshot plus everything unsealed from it. Replaced whole on every successful poll.
pub struct Unsealed {
    /// The rows of the last good poll (or of the cache), after the signature checks.
    pub snap: ControlSnapshot,
    /// The block's box key, unsealed with this node's key. None until the node's block row is
    /// signed and the key matches the block's public key.
    pub block_key: Option<BoxKey>,
    /// The block secrets per epoch that check temporary credentials, unsealed.
    pub epoch_secrets: Vec<EpochSecret>,
    /// The block secrets of the cluster's other blocks whose key unsealed here, by block
    /// (REVIEW27 R03): a temporary credential minted for one of their buckets checks here too.
    pub cluster_secrets: BTreeMap<i64, Vec<EpochSecret>>,
    /// Long-lived access keys: id -> (secret, row, the generation that signed the row; none while
    /// no generation is known).
    pub access_keys: HashMap<String, (String, AccessKey, Option<u32>)>,
    /// The read-only buckets' stored bytes at their freeze (`bucket_frozen`), unsealed with their
    /// block's key: bucket -> bytes. Only the rows a node of the cluster signed count
    /// ([`Control::judged_frozen`]).
    pub frozen_bytes: HashMap<String, u64>,
    /// The buckets whose `bucket_frozen` row the poll refused (no node of the cluster signed it: a
    /// node token's write): their bytes count for nothing here, and the leader deletes the row and
    /// records the freeze again ([`super::status::refused_records`], X-AR2-A9).
    pub frozen_refused: Vec<String>,
    /// Which slot this node holds, from its `nodes` row.
    pub my_slot: Option<u32>,
    /// This node's own `nodes` row. None before the first poll that found it; s3d waits for it at
    /// start.
    pub my_node: Option<Node>,
    /// The token-master generations this node trusts.
    pub trust: Trust,
    /// How long a superseded generation keeps working after the next one's activation.
    pub overlap: i64,
}

impl Unsealed {
    pub fn block(&self) -> Option<&Block> {
        self.snap.block.as_ref()
    }
    pub fn bucket(&self, name: &str) -> Option<&Bucket> {
        self.snap.bucket(name)
    }
    /// Share grant `id` (S14), as verified.
    pub fn share_grant(&self, id: &str) -> Option<&azlin_proto::control::ShareGrant> {
        self.snap.share_grant(id)
    }
    /// What read-only bucket `name` stored when it turned read-only, as its block's leader
    /// recorded it; none until it did.
    pub fn frozen_bytes(&self, name: &str) -> Option<u64> {
        self.frozen_bytes.get(name).copied()
    }
    /// Whether credentials of generation `gen` count at `at`: trusted and not retired (every
    /// generation while none is known).
    fn generation_live(&self, gen: u32, at: i64) -> bool {
        self.trust.is_legacy() || self.trust.accepts(gen, at, self.overlap)
    }
    /// The secret of a key ID's epoch word, valid at `at` and of a live generation.
    pub fn epoch_secret(&self, epoch: u32, at: i64) -> Option<&EpochSecret> {
        let es = creds::find_epoch(&self.epoch_secrets, epoch, at)?;
        self.generation_live(es.gen(), at).then_some(es)
    }
    /// [`Self::epoch_secret`] of the block a temporary key ID names: another block of this
    /// node's cluster checks with its own secrets (REVIEW27 R03), none while its key is not
    /// sealed to this node; any other block with this block's, as before.
    pub fn epoch_secret_of(&self, block: u32, epoch: u32, at: i64) -> Option<&EpochSecret> {
        let block = i64::from(block);
        if !self.snap.in_cluster(block) {
            return self.epoch_secret(epoch, at);
        }
        let es = creds::find_epoch(self.cluster_secrets.get(&block)?, epoch, at)?;
        self.generation_live(es.gen(), at).then_some(es)
    }
    /// The secret the node's own credentials use (archives, cold export): the current epoch in the
    /// newest live generation (not the next epoch during its 7-day lead).
    pub fn current_epoch_secret(&self, at: i64) -> Option<&EpochSecret> {
        let epoch = creds::epoch_of(at);
        self.epoch_secrets
            .iter()
            .filter(|e| e.epoch_number() == epoch && e.not_before <= at && at < e.not_after)
            .filter(|e| self.generation_live(e.gen(), at))
            .max_by_key(|e| e.gen())
    }
    pub fn peers(&self) -> Vec<Node> {
        let me = self.my_node.as_ref().map(|n| n.id);
        self.snap
            .nodes
            .iter()
            .filter(|n| Some(n.id) != me)
            .cloned()
            .collect()
    }
    pub fn layout(&self) -> (u32, u32) {
        self.block().map(|b| (b.k, b.m)).unwrap_or((2, 1))
    }
    /// How long ago the rows of this copy were read, at `at`; none when they never were, and none when the stamp lies ahead
    /// of `at` by more than a step of the clock (D11, X-AR2-C1: a clock that stepped back, or a cache a clock that was ahead
    /// wrote), which says nothing of when they were read: such a copy is stale ([`crate::util::stamp`]).
    pub fn age(&self, at: i64) -> Option<Secs> {
        if self.snap.fetched_at <= 0 {
            return None;
        }
        crate::util::stamp::age(
            UnixSecs::<azlin_proto::units::NodeClock>::new(self.snap.fetched_at),
            UnixSecs::new(at),
        )
    }
    pub fn config(&self, key: &str) -> Option<&str> {
        self.snap.node_config.get(key).map(String::as_str)
    }

    /// A long-lived key's secret and row: unrevoked, unexpired, and signed by a generation that is
    /// still accepted at `at` (any key while no generation is known).
    pub fn access_key(&self, id: &str, at: i64) -> Option<(&str, &AccessKey)> {
        let (secret, row, signer) = self.access_keys.get(id)?;
        if row.revoked_at.is_some() || row.expires_at <= at {
            return None;
        }
        let live = match signer {
            Some(gen) => self.trust.accepts(*gen, at, self.overlap),
            None => self.trust.is_legacy(),
        };
        live.then_some((secret.as_str(), row))
    }

    /// A key ID names a generation newer than every trusted one: a rotation this node has not
    /// polled yet, so it polls again at once.
    pub fn unknown_generation(&self, word: u32) -> bool {
        creds::word_gen(word) > self.trust.newest().unwrap_or(0)
    }
}

/// Where a node's trust in the token-master generations starts.
#[derive(Debug, Clone)]
pub struct TrustConfig {
    /// node.toml's `master_keys`.
    pub anchors: Vec<Pin>,
    /// The pinned file in the state home (trust on first use); none in tests.
    pub pins_path: Option<PathBuf>,
    /// The overlap, seconds.
    pub overlap: i64,
    /// Whether a node with neither anchors nor pins may trust the first generation it sees: dev
    /// builds only ([`Control::of_kind`]); a release build trusts nothing until it is anchored.
    pub allow_tofu: bool,
}

impl Default for TrustConfig {
    fn default() -> Self {
        TrustConfig {
            anchors: Vec::new(),
            pins_path: None,
            overlap: master::DEFAULT_OVERLAP_SECS.to_i64(),
            allow_tofu: true,
        }
    }
}

/// The pinned file's name, next to `control-cache.json` in the state home.
pub const PINS_FILE: &str = "master-trust.json";

/// What the node remembers of the signed rows between polls, next to `control-cache.json`: the
/// revocations, revoked keys and link blocks (so a Turso writer cannot undo them by deleting the
/// rows), and the newest version of each row (so an older one is a replay).
pub const STICKY_FILE: &str = "control-sticky.json";

/// The generation rows this node trusted, next to [`PINS_FILE`]. Deleting a newer row in Turso
/// cannot undo a rotation.
pub const REMEMBERED_FILE: &str = "master-generations.json";

/// A JSON state file the node must not forget (K5-6): absent when it is not there (a first start,
/// a new state home), failed when it does not read or decode. Never read as empty on a doubt: an
/// empty sticky file forgets every revocation and the newest row versions, an empty generation
/// list undoes rotations, an empty map memory takes an older epoch.
pub(crate) fn read_json_state<T: for<'de> Deserialize<'de>>(p: &Path) -> Read<T> {
    match std::fs::read(p) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(v) => Read::Found(v),
            Err(e) => Read::Failed(format!("{}: {e}", p.display())),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Read::Absent,
        Err(e) => Read::Failed(format!("{}: {e}", p.display())),
    }
}

fn load_remembered(p: &Path) -> Read<Vec<GenerationRow>> {
    read_json_state(p)
}

fn save_remembered(p: &Path, rows: &[GenerationRow]) {
    let res = serde_json::to_vec_pretty(rows)
        .map_err(std::io::Error::other)
        .and_then(|b| crate::util::durable::DurableFile::new(p).replace(&b));
    if let Err(e) = res {
        log::error!(target: "azlin::master_trust", "{}: {e}", p.display());
    }
}

/// The bucket prefix of the test hooks' own CreateBucket rows (s3-tests): no generation signs
/// them.
pub const TEST_BUCKET_PREFIX: &str = "s3t-";

fn load_sticky(p: &Path) -> Read<Sticky> {
    read_json_state(p)
}

fn save_sticky(p: &Path, sticky: &Sticky) {
    let res = serde_json::to_vec(sticky)
        .map_err(std::io::Error::other)
        .and_then(|bytes| crate::util::durable::DurableFile::new(p).replace(&bytes));
    if let Err(e) = res {
        log::warn!(target: "azlin::control_cache", "{}: {e}", p.display());
    }
}

/// The pinned file: the generations trusted on first use and after (only without anchors).
#[derive(Debug, Default, Serialize, Deserialize)]
struct PinsFile {
    /// The file's format version.
    v: u32,
    /// The pinned generations and their keys.
    pins: Vec<Pin>,
}

fn load_pins(p: &Path) -> Read<Vec<Pin>> {
    read_json_state::<PinsFile>(p).map(|f| f.pins)
}

fn save_pins(p: &Path, pins: &[Pin]) {
    let file = PinsFile {
        v: 1,
        pins: pins.to_vec(),
    };
    let res = serde_json::to_vec_pretty(&file)
        .map_err(std::io::Error::other)
        .and_then(|bytes| crate::util::durable::DurableFile::new(p).replace(&bytes));
    if let Err(e) = res {
        log::warn!(target: "azlin::master_trust", "{}: {e}", p.display());
    }
}

/// The trusted generation whose key signed a long-lived key's row.
fn signer_of(trust: &Trust, row: &AccessKeyFields<'_>, sig: Option<&str>) -> Option<u32> {
    let sig = sig?;
    let msg = master::access_key_message(row);
    let signed = |p: &&Pin| ed::verify_b64(&p.pubkey, &msg, sig).is_ok();
    trust.trusted.iter().find(signed).map(|p| p.gen)
}

/// One active image for this node's profile and arch (`images` joined with `image_profiles`).
/// Nothing in it is trusted: the node checks the manifest's signature and its own facts.
#[derive(Debug, Clone)]
pub struct ImageRow {
    /// `images.id`: names its signatures and approvals.
    pub id: i64,
    /// The image line (`generic-x86-v1`): the prefix of its chunks' target in `release_blobs`.
    pub image_slug: String,
    pub version: String,
    /// The manifest, byte-exact as signed.
    pub manifest: String,
}
/// Whether the control database could be asked ([`Control::refresh_now`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Looked {
    /// What this node has is what stands there now.
    Answered,
    /// It gave no answer, so this node has what it had before.
    NoAnswer,
}

/// The last poll out of the cycle.
#[derive(Debug)]
struct Forced {
    at: std::time::Instant,
    looked: Looked,
}

/// The node's connection to the control plane and what it knows from it.
pub struct Control {
    /// This node's id, the key of its own `nodes` row.
    pub node_id: i64,
    /// What the node runs as ([`Control::of_kind`]). It stands here because the S3 front's checks see
    /// of the node only this.
    kind: BuildKind,
    /// The Turso client. None without a control plane (some tests).
    client: Option<ControlClient>,
    /// Where the snapshot is cached (`control-cache.json` in the state home). None: no cache.
    cache_path: Option<PathBuf>,
    /// This node's box key, which unseals the block key.
    box_secret: BoxKey,
    /// What the node knows now, replaced whole on every poll ([`Control::get`]).
    state: RwLock<Arc<Unsealed>>,
    /// How often the control plane is polled.
    pub poll_interval: Duration,
    /// How old the snapshot may be before writes are refused, in seconds ([`Control::is_fresh`]).
    pub max_age: i64,
    /// Seconds added to the cache's age (the `control_age_secs` test fault: "Turso unreachable for a day").
    pub extra_age: std::sync::atomic::AtomicI64,
    /// Last poll error, for `/admin/status`.
    pub last_error: RwLock<Option<String>>,
    /// When the last forced poll ran. Held while one runs, so forced polls go one at a time.
    last_forced: tokio::sync::Mutex<Option<Forced>>,
    /// Where the trust in the generations starts (anchors, pins, overlap).
    trust_cfg: RwLock<TrustConfig>,
    /// Refusals logged already (each once, not on every poll).
    logged: std::sync::Mutex<std::collections::HashSet<String>>,
    /// The secrets the last poll opened.
    opened: std::sync::Mutex<Opened>,
    /// The generation rows this node trusted, evaluated with Turso's on every poll, so deleting a
    /// newer row never undoes a rotation. Kept in [`REMEMBERED_FILE`] next to the pins.
    remembered: RwLock<Vec<GenerationRow>>,
    /// What the node remembers of signed rows between polls ([`STICKY_FILE`]).
    sticky: RwLock<Sticky>,
    /// Where [`STICKY_FILE`] is, next to the cache. None: nothing is kept across restarts.
    sticky_path: Option<PathBuf>,
    /// The last poll found no `nodes` row for this node: it was replaced or drained out of the
    /// block.
    removed: std::sync::atomic::AtomicBool,
    /// The cluster map, read after every control poll ([`super::map`]); None in tests.
    map: Option<Arc<super::map::MapState>>,
    /// Rung when another copy of the rows or of the map was taken in: who may have a link is looked up
    /// again at once.
    pub(crate) taken_in: tokio::sync::Notify,
    /// State files that did not read at the start ([`Control::unreadable_state`]).
    unreadable: std::sync::Mutex<Vec<String>>,
}

/// The secrets of the last poll, by the key that opens them and their sealed text. Every poll reads
/// every row again, and opening a strong box is work for the processor ([`azlin_proto::keys`]): a
/// row that did not change is not opened a second time. Only the rows of one poll are kept.
#[derive(Default)]
struct Opened {
    before: HashMap<[u8; 32], Secret<Vec<u8>>>,
    now: HashMap<[u8; 32], Secret<Vec<u8>>>,
}

impl Opened {
    /// What a poll starts with: the secrets of the one before it.
    fn after(last: Opened) -> Opened {
        Opened {
            before: last.now,
            now: HashMap::new(),
        }
    }

    /// `sealed`, opened with `key`: from the poll before when it was opened then.
    fn open(&mut self, key: &BoxKey, sealed: &str) -> Result<Vec<u8>, KeyError> {
        let public = key.public_b64();
        let id = *blake3::Hasher::new()
            .update(&(public.len() as u64).to_le_bytes())
            .update(public.as_bytes())
            .update(sealed.as_bytes())
            .finalize()
            .as_bytes();
        let plain = match self.before.get(&id).or_else(|| self.now.get(&id)) {
            Some(plain) => plain.expose_owned(),
            None => key.unseal_b64(sealed)?,
        };
        self.now.insert(id, Secret::new(plain.clone()));
        Ok(plain)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ControlError {
    /// Turso failed or refused the query.
    #[error("hrana: {0}")]
    Hrana(#[from] HranaError),
    /// No `nodes` row for this node.
    #[error("this node ({0}) is not registered in `nodes`")]
    NotRegistered(i64),
    /// The cache file could not be read or written.
    #[error("cache: {0}")]
    Cache(String),
    /// A row the node will not act on, e.g. its own `nodes` row unsigned.
    #[error("refused: {0}")]
    Refused(String),
}

impl Control {
    pub fn new(
        node_id: i64,
        client: Option<ControlClient>,
        cache_path: Option<PathBuf>,
        box_secret: BoxKey,
        poll_interval: Duration,
        max_age: i64,
    ) -> Self {
        let empty = Unsealed {
            snap: ControlSnapshot::default(),
            block_key: None,
            epoch_secrets: Vec::new(),
            cluster_secrets: BTreeMap::new(),
            access_keys: HashMap::new(),
            frozen_bytes: HashMap::new(),
            frozen_refused: Vec::new(),
            my_slot: None,
            my_node: None,
            trust: master::evaluate(&[], &[], &[]),
            overlap: master::DEFAULT_OVERLAP_SECS.to_i64(),
        };
        let sticky_path = cache_path.as_ref().map(|p| p.with_file_name(STICKY_FILE));
        let mut unreadable = Vec::new();
        // absent: a first start; unreadable: recorded, and s3d does not start (K5-6)
        let sticky = match sticky_path.as_deref().map(load_sticky) {
            Some(Read::Found(s)) => s,
            None | Some(Read::Absent) => Sticky::default(),
            Some(Read::Failed(e)) => {
                unreadable.push(e);
                Sticky::default()
            }
        };
        Control {
            node_id,
            kind: BUILD,
            client,
            cache_path,
            box_secret,
            state: RwLock::new(Arc::new(empty)),
            poll_interval,
            max_age,
            extra_age: std::sync::atomic::AtomicI64::new(0),
            last_error: RwLock::new(None),
            last_forced: tokio::sync::Mutex::new(None),
            trust_cfg: RwLock::new(TrustConfig::default()),
            opened: std::sync::Mutex::default(),
            logged: std::sync::Mutex::new(Default::default()),
            remembered: RwLock::new(Vec::new()),
            sticky: RwLock::new(sticky),
            sticky_path,
            removed: std::sync::atomic::AtomicBool::new(false),
            map: None,
            taken_in: tokio::sync::Notify::new(),
            unreadable: std::sync::Mutex::new(unreadable),
        }
    }

    /// The state files that exist but did not read or decode (K5-6): the sticky rows, the
    /// remembered generations, the pins. s3d does not start while any is listed. Read as empty,
    /// they forgot every signed revocation and the newest row versions (a Turso writer could
    /// replay older rows or undo revocations), undid rotations, or trusted on first use again.
    pub fn unreadable_state(&self) -> Vec<String> {
        let mut out = self
            .unreadable
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let cfg = self
            .trust_cfg
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let (Some(p), true) = (&cfg.pins_path, cfg.anchors.is_empty()) {
            if let Read::Failed(e) = load_pins(p) {
                out.push(e);
            }
        }
        out
    }

    /// Reads the cluster map with every control poll.
    pub fn with_map(mut self, map: Arc<super::map::MapState>) -> Self {
        self.map = Some(map);
        self
    }

    /// The cluster map state, when this node reads one.
    pub fn map(&self) -> Option<&Arc<super::map::MapState>> {
        self.map.as_ref()
    }

    /// One map poll; a node without a control plane keeps the cached map.
    async fn poll_map(&self) {
        if let (Some(m), Some(c)) = (&self.map, &self.client) {
            m.poll(c, now()).await;
            self.taken_in.notify_one();
        }
    }

    /// Whether this node's `nodes` row is gone: it serves nothing, and its peers no longer pin it.
    pub fn removed(&self) -> bool {
        self.removed.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// What a poll found of this node's own row; a change is an `azlin::membership` event.
    pub fn note_registration(&self, found: bool) {
        let now_removed = !found;
        let was_removed = self
            .removed
            .swap(now_removed, std::sync::atomic::Ordering::Relaxed);
        if was_removed == now_removed {
            return;
        }
        if found {
            crate::event!(
                log::Level::Warn,
                "membership",
                "node {}: its nodes row is back: serving again",
                self.node_id
            );
        } else {
            crate::event!(
                log::Level::Error,
                "membership",
                "node {}: its nodes row is gone (replaced or drained out of the block): it serves nothing now and can be shut down",
                self.node_id
            );
        }
    }

    /// The node's trust in the token-master generations: node.toml's anchors, the pinned file, the
    /// overlap.
    pub fn with_trust(self, anchors: Vec<Pin>, pins_path: Option<PathBuf>, overlap: i64) -> Self {
        if let Some(p) = &pins_path {
            let rows = match load_remembered(&p.with_file_name(REMEMBERED_FILE)) {
                Read::Found(rows) => rows,
                Read::Absent => Vec::new(),
                // recorded: s3d does not start (K5-6)
                Read::Failed(e) => {
                    self.unreadable
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .push(e);
                    Vec::new()
                }
            };
            *self.remembered.write().unwrap_or_else(|e| e.into_inner()) = rows;
        }
        let allow_tofu = self
            .trust_cfg
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .allow_tofu;
        *self.trust_cfg.write().unwrap_or_else(|p| p.into_inner()) = TrustConfig {
            anchors,
            pins_path,
            overlap,
            allow_tofu,
        };
        self
    }

    /// What the node runs as; `start` says it for every node. A dev node may trust on first use and has
    /// the test hooks ([`Control::test_hooks`]), a release node never (ARCH27 RF7).
    #[must_use]
    pub fn of_kind(mut self, kind: BuildKind) -> Self {
        self.kind = kind;
        self.allow_tofu(kind.is_dev())
    }

    /// What the node runs as.
    #[must_use]
    pub const fn kind(&self) -> BuildKind {
        self.kind
    }

    /// Whether the node has what only the tests use (s3-tests, chaos): the wildcard key, CreateBucket,
    /// `/admin/fault` and raw compaction. Decided by its kind alone: a release image has none, whatever
    /// its environment says.
    #[must_use]
    pub const fn test_hooks(&self) -> bool {
        self.kind.is_dev()
    }

    /// Whether this node may trust on first use (dev builds only).
    pub fn allow_tofu(self, allow: bool) -> Self {
        self.trust_cfg
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .allow_tofu = allow;
        self
    }

    /// `POST /admin/master-keys`: these anchors from now on; the pinned file goes (anchors start
    /// the chain), and the current snapshot is judged again.
    pub fn set_anchors(&self, anchors: Vec<Pin>) {
        let pins = {
            let mut cfg = self.trust_cfg.write().unwrap_or_else(|p| p.into_inner());
            cfg.anchors = anchors;
            cfg.pins_path.clone()
        };
        if let Some(p) = pins {
            // with its directory synced: after a power cut the old pins do not come back
            if let Err(e) = crate::util::durable::DurableFile::new(&p).remove() {
                log::warn!(target: "azlin::master_trust", "{}: {e}", p.display());
            }
        }
        let snap = self.get().snap.clone();
        self.install(snap);
    }

    /// What `/admin/status` says about the token-master trust (`master_trust`).
    pub fn trust_status(&self) -> azlin_proto::admin_doc::MasterTrustStatus {
        let st = self.get();
        let t = &st.trust;
        let keys = t
            .trusted
            .iter()
            .map(|p| azlin_proto::admin_doc::TrustedKey {
                gen: p.gen,
                key_id: master::key_id(&p.pubkey),
                activated_at: UnixSecs::new(p.activated_at),
                retires_at: t.retires_at(p.gen, st.overlap).map(UnixSecs::new),
            })
            .collect();
        azlin_proto::admin_doc::MasterTrustStatus {
            mode: t.mode,
            trusted: t.trusted.iter().map(|p| p.gen).collect(),
            newest: t.newest(),
            keys,
            refused: t.refused.clone(),
            overlap_secs: Secs::from_i64(st.overlap).unwrap_or_default(),
        }
    }

    /// A message for the log (and the node's events) once, not on every poll.
    fn log_once(&self, msg: String) {
        let mut seen = self.logged.lock().unwrap_or_else(|p| p.into_inner());
        if seen.len() > 1000 {
            seen.clear();
        }
        if seen.insert(msg.clone()) {
            log::warn!(target: "azlin::master_trust", "{msg}");
        }
    }

    /// An out-of-cycle poll (a request for a bucket this node does not know yet: a fresh signup), at most
    /// once every 2 s so unknown bucket names cannot hammer the control plane. The answer says whether the
    /// control database could be asked: without that, "there is no such bucket" is only the word of an old copy.
    pub async fn refresh_now(&self) -> Looked {
        let spacing = Duration::from_secs(2);
        // One forced poll at a time. A caller that finds one running waits (3 s at most) for its
        // result. A caller within 2 s of the last one waits out the rest of the 2 s and then
        // polls: what it looks for (a bucket made a moment ago) may be newer than that poll, and
        // Turso still sees at most one forced poll per 2 s. Callers never queue up polls.
        let mut last = match self.last_forced.try_lock() {
            Ok(g) => g,
            Err(_) => {
                let ended = tokio::time::timeout(Duration::from_secs(3), self.last_forced.lock());
                let ended = ended.await.ok();
                return ended
                    .and_then(|last| last.as_ref().map(|last| last.looked))
                    .unwrap_or(Looked::NoAnswer);
            }
        };
        if let Some(before) = last.as_ref() {
            let rest = spacing.saturating_sub(before.at.elapsed());
            if !rest.is_zero() {
                tokio::time::sleep(rest).await;
            }
        }
        // written down before the poll: a caller that leaves in the middle of it (its client hung up) does not let the
        // next one poll at once
        let at = std::time::Instant::now();
        *last = Some(Forced {
            at,
            looked: Looked::NoAnswer,
        });
        let looked = match (&self.client, self.poll_once().await) {
            (Some(_), Ok(())) => Looked::Answered,
            // a node without a control database asked nobody
            (None, _) => Looked::NoAnswer,
            (Some(_), Err(e)) => {
                log::debug!("control: forced poll failed: {e}");
                Looked::NoAnswer
            }
        };
        *last = Some(Forced { at, looked });
        looked
    }

    /// The public half of this node's strong box key, for `/admin/status`.
    pub fn strong_public(&self) -> String {
        self.box_secret.public_b64()
    }

    pub fn get(&self) -> Arc<Unsealed> {
        self.state
            .read()
            .map(|s| s.clone())
            .unwrap_or_else(|p| p.into_inner().clone())
    }

    pub fn client(&self) -> Option<&ControlClient> {
        self.client.as_ref()
    }

    /// Fresh enough for writes: revocations and read-only flags must not be ignored for long. A copy with no age (never read,
    /// or stamped ahead of the clock by more than a step: [`Control::age`]) is not fresh.
    pub fn is_fresh(&self) -> bool {
        self.age().is_some_and(|age| age.to_i64() <= self.max_age)
    }

    /// How old the node's copy of the control tables is now, with the `extra_age` test fault's (Turso unreachable for a day);
    /// none when it has no age ([`Unsealed::age`]). The one age [`Control::is_fresh`] and the purge's gate judge.
    pub fn age(&self) -> Option<Secs> {
        let age = self.get().age(now())?;
        let extra = self.extra_age.load(std::sync::atomic::Ordering::Relaxed);
        Secs::from_i64(age.to_i64().saturating_add(extra))
    }

    pub fn is_loaded(&self) -> bool {
        self.get().snap.block.is_some()
    }

    /// Whether the control plane answered the last look at it. A node without one asked nobody.
    pub fn reached(&self) -> super::cluster::ControlPlane {
        let failed = self.last_error.read().unwrap_or_else(|p| p.into_inner());
        match (&self.client, failed.as_ref()) {
            (Some(_), None) => super::cluster::ControlPlane::Answered,
            (None, _) | (Some(_), Some(_)) => super::cluster::ControlPlane::NotReached,
        }
    }

    /// Loads the cache (if any), then polls once. Errors from Turso are logged, not fatal.
    pub async fn start(self: &Arc<Self>) {
        match self.load_cache() {
            Ok(true) => log::info!("control: loaded cache"),
            Ok(false) => {}
            Err(e) => log::warn!(target: "azlin::control_cache", "control: cache unreadable: {e}"),
        }
        // the map first: the poll loads the rows of the blocks its servers stand in
        self.poll_map().await;
        if let Err(e) = self.poll_once().await {
            log::warn!(target: "azlin::control_poll", "control: initial poll failed: {e}; serving from cache");
            *self.last_error.write().unwrap_or_else(|p| p.into_inner()) = Some(e.to_string());
        }
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(me.poll_interval).await;
                // the map is read whether or not the rest of the poll went through: it has its
                // own rows and its own cache
                me.poll_map().await;
                match me.poll_once().await {
                    Ok(()) => *me.last_error.write().unwrap_or_else(|p| p.into_inner()) = None,
                    Err(e) => {
                        let msg = e.to_string();
                        let was = me
                            .last_error
                            .read()
                            .unwrap_or_else(|p| p.into_inner())
                            .clone();
                        if was.as_deref() != Some(&msg) {
                            log::warn!(target: "azlin::control_poll", "control: poll failed: {msg}");
                        }
                        *me.last_error.write().unwrap_or_else(|p| p.into_inner()) = Some(msg);
                    }
                }
            }
        });
    }

    fn load_cache(&self) -> Result<bool, ControlError> {
        let Some(p) = &self.cache_path else {
            return Ok(false);
        };
        #[expect(
            clippy::disallowed_methods,
            reason = "X-DELTA-INTEGRITY3-12 C the control cache is fetched again from the control database: a cache that cannot be looked at starts cold, as one that does not read does"
        )]
        if !p.exists() {
            return Ok(false);
        }
        let bytes = std::fs::read(p).map_err(|e| ControlError::Cache(e.to_string()))?;
        let snap: ControlSnapshot =
            serde_json::from_slice(&bytes).map_err(|e| ControlError::Cache(e.to_string()))?;
        self.install(snap);
        Ok(true)
    }

    fn save_cache(&self, snap: &ControlSnapshot) {
        let Some(p) = &self.cache_path else { return };
        let res = serde_json::to_vec(snap)
            .map_err(std::io::Error::other)
            .and_then(|bytes| crate::util::durable::DurableFile::new(p).replace(&bytes));
        if let Err(e) = res {
            log::warn!(target: "azlin::control_cache", "control: cache write failed: {e}");
        }
    }

    /// The trust a snapshot's `master_generations` gives: the anchors, else the pinned
    /// file, else trust on first use; with the configuration and the pins it started from.
    fn trust_of(&self, gens: &[GenerationRow]) -> (Trust, TrustConfig, Vec<Pin>) {
        let cfg = self
            .trust_cfg
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let pins = match (&cfg.pins_path, cfg.anchors.is_empty()) {
            (Some(p), true) => load_pins(p),
            _ => Read::Absent,
        };
        // K5-6: pins that do not read are not "none pinned": no trust on first use again (a Turso
        // writer would pick the root), nothing is trusted until they read
        let (pins, allow_tofu) = match pins {
            Read::Found(p) => (p, cfg.allow_tofu),
            Read::Absent => (Vec::new(), cfg.allow_tofu),
            Read::Failed(e) => {
                self.log_once(format!(
                    "{e}: the pins do not read; no generation is trusted"
                ));
                (Vec::new(), false)
            }
        };
        // Turso's rows plus every row this node trusted before.
        let remembered = self
            .remembered
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let merged = master::merge_remembered(&remembered, gens);
        let trust = master::evaluate_with(&cfg.anchors, &pins, &merged, allow_tofu);
        // what to remember from now on: the rows this evaluation trusted, anchored or not
        let keep = trust.rows_to_remember(&merged);
        if !keep.is_empty() && keep != remembered {
            if let Some(p) = &cfg.pins_path {
                save_remembered(&p.with_file_name(REMEMBERED_FILE), &keep);
            }
            *self.remembered.write().unwrap_or_else(|e| e.into_inner()) = keep;
        }
        (trust, cfg, pins)
    }

    /// [`Self::install`] for the tests of other modules: the S3 hooks over a fixture snapshot.
    #[cfg(test)]
    pub(crate) fn install_snapshot(&self, snap: ControlSnapshot) {
        self.install(snap);
    }

    /// Unseals what this node can and swaps the state in.
    fn install(&self, snap: ControlSnapshot) {
        // The token-master generations: anchors, else the pinned file, then the vouch chain.
        let (trust, cfg, pins) = self.trust_of(&snap.master_generations);
        if let (Some(p), true) = (&cfg.pins_path, cfg.anchors.is_empty()) {
            if !trust.is_legacy() && trust.trusted != pins {
                save_pins(p, &trust.trusted);
                let gens: Vec<u32> = trust.trusted.iter().map(|p| p.gen).collect();
                log::warn!(target: "azlin::master_trust", "token-master generations {gens:?} pinned ({:?})", trust.mode);
            }
        }
        for r in &trust.refused {
            self.log_once(format!("generation {} refused: {}", r.gen, r.why));
        }
        if trust.mode == master::TrustMode::Unanchored {
            self.log_once("no token-master anchor: this release build trusts no generation until it is anchored (the rollout does it; azctl secrets anchor)".to_string());
        }
        let t = now();
        // Only signed rows grant anything. Take-aways (revocations, blocks) count anyway, and the
        // signed ones are remembered. An older signed version of a row is a replay.
        let before = self
            .sticky
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let hooks = self.test_hooks();
        let unsigned_bucket = |name: &str| hooks && name.starts_with(TEST_BUCKET_PREFIX);
        let policy = rowsig::Policy {
            now: t,
            overlap: cfg.overlap,
            unsigned_bucket: &unsigned_bucket,
        };
        let verified = rowsig::verify_snapshot(snap, &trust, &before, &policy);
        for why in verified.refused() {
            self.log_once(format!("row refused: {why}"));
        }
        // The freeze records count only when a node of the cluster signed them, and the leader reads the same verified rows as the ones
        // it has recorded ([`Self::judged_frozen`]).
        let frozen = self.judged_frozen(&verified);
        let (mut snap, sticky, _) = verified.into_parts();
        for (bucket, why) in &frozen.refused {
            self.log_once(format!(
                "bucket_frozen of {bucket} refused: {why}: its owner's index commits wait until the leader records the freeze again"
            ));
        }
        let frozen_refused: Vec<String> = frozen
            .refused
            .into_iter()
            .map(|(bucket, _)| bucket)
            .collect();
        snap.frozen = frozen.verified;
        if sticky != before {
            if let Some(p) = &self.sticky_path {
                save_sticky(p, &sticky);
            }
            *self.sticky.write().unwrap_or_else(|p| p.into_inner()) = sticky;
        }
        // A bucket moving here takes the mover's copy whatever the source's flags say: the final
        // pass's write freeze sets `read_only` on the row both blocks read, and before the switch
        // only the mover holds credentials for this block's copy.
        let incoming = snap.moving_in.clone();
        for b in snap
            .buckets
            .iter_mut()
            .filter(|b| incoming.contains(&b.name))
        {
            b.read_only = false;
            b.lockdown_until = None;
            b.ban_until = None;
        }
        let my_node = snap.node(self.node_id).cloned();
        let unsealed_key = snap.block_key_sealed.as_deref().and_then(|s| {
            match self.box_secret.unseal_b64(s) {
                Ok(b) => match BoxKey::from_secret(&b) {
                    Ok(k) => Some(k),
                    Err(e) => {
                        log::error!(target: "azlin::unseal", "control: block key: {e}");
                        None
                    }
                },
                Err(e) => {
                    log::error!(target: "azlin::unseal", "control: block key does not unseal: {e}");
                    None
                }
            }
        });
        // The key must be the signed block's (`blocks.box_pubkey`). A key a Turso writer sealed
        // to this node's public box key is refused.
        let block_key = match (unsealed_key, snap.block.as_ref()) {
            (Some(k), Some(b)) if k.public_b64() != b.box_pubkey => {
                self.log_once(format!(
                    "block key refused: its public half is not the signed blocks.box_pubkey of block {}",
                    b.id
                ));
                None
            }
            (k, _) => k,
        };
        // the keys of the cluster's other blocks (REVIEW27 R03): each opens its block's secrets
        // and its buckets' long-lived keys; every other row opens with this block's key
        let cluster_keys: BTreeMap<i64, BoxKey> = snap
            .cluster_blocks
            .iter()
            .filter_map(|c| Some((c.block.id, self.cluster_key(c)?)))
            .collect();
        let key_of = |block: i64| {
            if snap.in_cluster(block) {
                cluster_keys.get(&block)
            } else {
                block_key.as_ref()
            }
        };
        let mut epoch_secrets = Vec::new();
        let mut cluster_secrets: BTreeMap<i64, Vec<EpochSecret>> = BTreeMap::new();
        let mut access_keys = HashMap::new();
        let mut opened = Opened::after(std::mem::take(
            &mut *self.opened.lock().unwrap_or_else(|p| p.into_inner()),
        ));
        for s in &snap.block_secrets {
            let Some(bk) = key_of(s.block_id) else {
                continue;
            };
            let word = s.epoch as u32;
            let secret: [u8; 32] = match opened
                .open(bk, &s.sealed)
                .ok()
                .and_then(|b| <[u8; 32]>::try_from(b.as_slice()).ok())
            {
                Some(k) => k,
                None => {
                    self.log_once(format!("block secret word {word} does not unseal"));
                    continue;
                }
            };
            let sig = s.sig.as_deref();
            let (nb, na) = (s.not_before, s.not_after);
            let block = s.block_id as u32;
            match trust.check_block_secret(block, word, nb, na, &secret, sig, t, cfg.overlap) {
                Ok(()) => {
                    let es = EpochSecret {
                        epoch: word,
                        secret: secret.into(),
                        not_before: nb,
                        not_after: na,
                    };
                    if snap.in_cluster(s.block_id) {
                        cluster_secrets.entry(s.block_id).or_default().push(es);
                    } else {
                        epoch_secrets.push(es);
                    }
                }
                Err(why) => self.log_once(format!(
                    "block secret of epoch {} generation {} refused: {why}",
                    creds::word_epoch(word),
                    creds::word_gen(word)
                )),
            }
        }
        for k in &snap.access_keys {
            // sealed to the key of its bucket's block
            let block = snap.bucket(&k.bucket).map(|b| b.block_id);
            let Some(bk) = block.map_or(block_key.as_ref(), key_of) else {
                continue;
            };
            let Ok(b) = opened.open(bk, &k.secret_sealed) else {
                continue;
            };
            let fields = AccessKeyFields {
                id: &k.id,
                bucket: &k.bucket,
                perms: &k.perms,
                created_at: k.created_at,
                expires_at: k.expires_at,
                secret_sealed: &k.secret_sealed,
            };
            let signer = signer_of(&trust, &fields, k.sig.as_deref());
            if !trust.is_legacy() && signer.is_none() {
                self.log_once(format!(
                    "long-lived key {} refused: no trusted generation signed it",
                    k.id
                ));
                continue;
            }
            let secret = String::from_utf8_lossy(&b).to_string();
            access_keys.insert(k.id.clone(), (secret, k.clone(), signer));
        }
        // the bytes at each read-only bucket's freeze, sealed to its block's key
        let mut frozen_bytes = HashMap::new();
        for f in &snap.frozen {
            let block = snap.bucket(&f.bucket).map(|b| b.block_id);
            let Some(bk) = block.map_or(block_key.as_ref(), key_of) else {
                continue;
            };
            let bytes = opened
                .open(bk, &f.sealed)
                .ok()
                .and_then(|b| String::from_utf8(b).ok())
                .and_then(|t| t.trim().parse::<u64>().ok());
            match bytes {
                Some(bytes) => {
                    frozen_bytes.insert(f.bucket.clone(), bytes);
                }
                None => self.log_once(format!(
                    "bucket_frozen of {} does not unseal with its block's key: its owner's index commits wait",
                    f.bucket
                )),
            }
        }
        *self.opened.lock().unwrap_or_else(|p| p.into_inner()) = opened;
        let unsealed = Unsealed {
            my_slot: my_node.as_ref().map(|n| n.slot),
            my_node,
            snap,
            block_key,
            epoch_secrets,
            cluster_secrets,
            access_keys,
            frozen_bytes,
            frozen_refused,
            trust,
            overlap: cfg.overlap,
        };
        *self.state.write().unwrap_or_else(|p| p.into_inner()) = Arc::new(unsealed);
        self.taken_in.notify_one();
    }

    /// The `bucket_frozen` rows of `verified` that a node of the cluster signed ([`nodesig::judge_frozen`]), and the buckets of those
    /// it refuses (X-DELTA-SCHEMA-MONEY2-28): any node token writes any row of the table, so a row counts only with the signature of a
    /// node whose key the node knows from a master-verified row. The signer is a node of this block ([`NodeSignKey::of`]) or, for a
    /// leader standing in another block of the cluster, a server of the signed cluster map ([`super::placed::map_keys`]: the map is
    /// signed with the operator's map key, so it vouches for a server's key as the `nodes` rows do). Under legacy trust (no generation
    /// known: no row of the poll was checked) the rows are taken as they are, as every other row is.
    fn judged_frozen(&self, verified: &rowsig::Verified) -> FrozenJudged {
        let rows = &verified.snap().frozen;
        if verified.legacy() {
            return FrozenJudged {
                verified: rows.clone(),
                refused: Vec::new(),
            };
        }
        let map_keys = self
            .map
            .as_ref()
            .and_then(|m| m.current())
            .map(|c| super::placed::map_keys(&c.map))
            .unwrap_or_default()
            .into_iter()
            // until the next epoch the map still lists a server that a replace removed
            .filter(|(id, _)| !verified.was_removed(*id))
            .collect::<Vec<_>>();
        nodesig::judge_frozen(rows, |node| {
            NodeSignKey::of(verified, node)
                .map(|k| k.key().to_string())
                .or_else(|| {
                    map_keys
                        .iter()
                        .find(|(id, _)| *id == node)
                        .map(|(_, key)| azlin_proto::b64(key))
                })
        })
    }

    /// The box key of another block of the cluster, unsealed with this node's key; none (logged
    /// once) while it is not sealed to this node, or when it is not the block's signed public half.
    fn cluster_key(&self, c: &ClusterBlock) -> Option<BoxKey> {
        let b = &c.block;
        let Some(sealed) = c.key_sealed.as_deref() else {
            self.log_once(format!(
                "block {} of this cluster: its key is not sealed to this node yet (`azctl map apply` seals it); credentials of its buckets are refused here meanwhile",
                b.name
            ));
            return None;
        };
        let key = self
            .box_secret
            .unseal_b64(sealed)
            .ok()
            .and_then(|k| BoxKey::from_secret(&k).ok());
        match key {
            Some(k) if k.public_b64() == b.box_pubkey => Some(k),
            Some(_) => {
                self.log_once(format!(
                    "block {} of this cluster: key refused: its public half is not the signed blocks.box_pubkey",
                    b.name
                ));
                None
            }
            None => {
                self.log_once(format!(
                    "block {} of this cluster: its key does not unseal",
                    b.name
                ));
                None
            }
        }
    }

    /// The active images covering `profile` for `arch`; empty without a control plane.
    pub async fn active_images(
        &self,
        profile: &str,
        arch: &str,
    ) -> Result<Vec<ImageRow>, ControlError> {
        let Some(c) = &self.client else {
            return Ok(Vec::new());
        };
        let rows = c
            .query(
                "select i.id, i.image_slug, i.version, i.manifest from images i join image_profiles p \
                 on p.image_id = i.id where p.slug = ? and i.arch = ? and i.state = 'active'",
                args![profile, arch],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| ImageRow {
                id: r.i64("id"),
                image_slug: r.str("image_slug"),
                version: r.str("version"),
                manifest: r.str("manifest"),
            })
            .collect())
    }

    /// An image's signatures (`image_sigs.sig`) and its phones' approvals (`image_approvals`).
    pub async fn image_evidence(
        &self,
        image_id: i64,
    ) -> Result<(Vec<String>, Vec<String>), ControlError> {
        let Some(c) = &self.client else {
            return Ok((Vec::new(), Vec::new()));
        };
        let sigs = c
            .query(
                "select sig from image_sigs where image_id = ?",
                args![image_id],
            )
            .await?
            .iter()
            .map(|r| r.str("sig"))
            .collect();
        let approvals = c
            .query(
                "select approval_text from image_approvals where image_id = ?",
                args![image_id],
            )
            .await?
            .iter()
            .map(|r| r.str("approval_text"))
            .collect();
        Ok((sigs, approvals))
    }

    /// Every approver list (`approver_sets`), oldest first: the node walks them from the one it holds.
    pub async fn approver_lists(
        &self,
    ) -> Result<Vec<azlin_proto::approval::ListRow>, ControlError> {
        let Some(c) = &self.client else {
            return Ok(Vec::new());
        };
        Ok(c.query(
            "select seq, doc, sigs from approver_sets order by seq",
            vec![],
        )
        .await?
        .iter()
        .map(|r| azlin_proto::approval::ListRow {
            seq: u64::try_from(r.i64("seq")).unwrap_or(0),
            doc: r.str("doc"),
            sigs: r.str("sigs"),
        })
        .collect())
    }

    /// An image's `artifact` from the control database, every chunk checked against the manifest
    /// as it arrives (`azlin_proto::image::read_artifact`).
    pub async fn image_artifact(
        &self,
        image_slug: &str,
        version: &str,
        artifact: &azlin_proto::image::Artifact,
    ) -> Result<Vec<u8>, String> {
        let Some(c) = &self.client else {
            return Err("no control plane".into());
        };
        azlin_proto::image::read_artifact(c, image_slug, version, artifact).await
    }

    pub async fn poll_once(&self) -> Result<(), ControlError> {
        let Some(c) = &self.client else { return Ok(()) };
        for attempt in 1..=POLL_TRIES {
            let (snap, whole) = self.poll_snapshot(c).await?;
            if whole || attempt == POLL_TRIES {
                if !whole {
                    self.log_once(format!(
                        "a block's key changed under each of {POLL_TRIES} polls in a row: taking the last one as it read"
                    ));
                }
                self.save_cache(&snap);
                self.install(snap);
                return Ok(());
            }
            log::info!(
                "control: a block's key changed while the poll read (a rekey): reading again"
            );
        }
        Ok(())
    }

    /// One read of everything a poll takes ([`Control::poll_once`]), and whether it is whole: no
    /// block's key changed between its first statement and its last (ARCH27 C18). `block rekey`
    /// commits a block's new key with everything sealed again to it in one transaction, but a
    /// poll reads in several statements: one that landed between them left the poll with the old
    /// key and secrets sealed to the new one (or the reverse), and the node without them until
    /// its next poll.
    async fn poll_snapshot(
        &self,
        c: &ControlClient,
    ) -> Result<(ControlSnapshot, bool), ControlError> {
        // the token-master generations first: they decide whether this node's own row counts. A
        // database without the table (before `schema apply`) or a failed read keeps what the last
        // poll saw instead of failing the whole poll
        let gens = c
            .query("select * from master_generations order by gen", vec![])
            .await;
        let mut gens: Vec<GenerationRow> = match gens {
            Ok(rows) => rows.iter().filter_map(rows::row_generation).collect(),
            Err(e) => {
                log::debug!("control: master_generations: {e}");
                self.get().snap.master_generations.clone()
            }
        };
        let me = c
            .query("select * from nodes where id = ?", args![self.node_id])
            .await?;
        let Some(me) = me.first() else {
            self.note_registration(false);
            return Err(ControlError::NotRegistered(self.node_id));
        };
        self.note_registration(true);
        // A row no trusted generation signed never moves this node to another block. Otherwise it
        // would load that block's rows and hand its own Raft group their membership.
        let block_id = self.own_block(&gens, row_node(me), rows::row_sig(me))?;
        // The cluster's other blocks (REVIEW27 R03): their buckets, with their keys, shares,
        // revocations and block secrets, load beside this block's. `held` lists them all.
        let (others, cluster_nodes) = self.cluster_rows(c, &gens, block_id).await?;
        let mut all = vec![block_id];
        all.extend_from_slice(&others);
        let held = id_list(&all);
        let t = now();
        let mut stmts = vec![
            azlin_proto::hrana::Stmt::new("select * from blocks where id = ?", args![block_id]),
            azlin_proto::hrana::Stmt::new("select * from nodes where block_id = ? order by slot", args![block_id]),
            azlin_proto::hrana::Stmt::new("select sealed_key from block_keys where block_id = ? and node_id = ?", args![block_id, self.node_id]),
            azlin_proto::hrana::Stmt::new(format!("select * from block_secrets where block_id in ({held}) and not_after > ?"), args![t - 86_400]),
            azlin_proto::hrana::Stmt::new(format!("select * from buckets where block_id in ({held})"), args![]),
            // The revocations of the held drives only, the moved-away copies included.
            // `scope_revocations` below keeps it so, whatever this query returns.
            azlin_proto::hrana::Stmt::new(
                format!("select revocations.* from revocations join buckets on buckets.name = 'd-' || substr(revocations.drive, 3) where revocations.created_at > ? and (buckets.block_id in ({held}) or exists (select 1 from node_config where node_config.key = 'bucket_move:' || buckets.name and node_config.value like ?))"),
                args![t - 3 * 86_400, format!("{block_id}:%")],
            ),
            azlin_proto::hrana::Stmt::new(
                format!("select access_keys.* from access_keys join buckets on buckets.name = access_keys.bucket where buckets.block_id in ({held}) and access_keys.expires_at > ?"),
                args![t],
            ),
            // the lifted ones of the last 30 days too: a signed lift ends a remembered block
            azlin_proto::hrana::Stmt::new(
                format!("select link_blocks.* from link_blocks join buckets on buckets.name = link_blocks.bucket where buckets.block_id in ({held}) and (link_blocks.lifted_at is null or link_blocks.lifted_at > ?)"),
                args![t - 30 * 86_400],
            ),
            azlin_proto::hrana::Stmt::new("select * from tls_certs where block_id = ?", args![block_id]),
            azlin_proto::hrana::Stmt::new("select * from node_config", args![]),
            // Buckets that moved away but whose old copy is still here (bucket move). One that
            // moved within the cluster is held anyway.
            azlin_proto::hrana::Stmt::new(
                format!("select buckets.* from buckets join node_config on node_config.key = 'bucket_move:' || buckets.name where node_config.value like ? and buckets.block_id not in ({held})"),
                args![format!("{block_id}:%")],
            ),
            // Buckets moving here: the mover copies into them before the switch. The knob's
            // destination is checked again in `rowsig::verify_snapshot`.
            azlin_proto::hrana::Stmt::new(
                format!("select buckets.* from buckets join node_config on node_config.key = 'bucket_move:' || buckets.name where node_config.value like ? and buckets.block_id not in ({held})"),
                args![format!("%:%:{block_id}")],
            ),
        ];
        if !others.is_empty() {
            let others = id_list(&others);
            stmts.extend([
                // 12, 13: the other blocks' rows and their keys sealed to this node
                azlin_proto::hrana::Stmt::new(format!("select * from blocks where id in ({others})"), args![]),
                azlin_proto::hrana::Stmt::new(
                    format!("select block_id, sealed_key from block_keys where node_id = ? and block_id in ({others})"),
                    args![self.node_id],
                ),
            ]);
        }
        let results = c.execute_many(&stmts).await?;
        // The extra domains' certificates (the failover domain's), asked for on their own, so a
        // database without the table keeps the poll whole and what the last poll saw. Each row's
        // signature and version go with it; verify_snapshot judges them.
        let mut sigs_tls: Vec<(String, rowsig::RowSig)> = Vec::new();
        let domain_certs = match c
            .query(
                "select * from tls_domain_certs where block_id = ?",
                args![block_id],
            )
            .await
        {
            Ok(rows) => rows
                .iter()
                .map(|r| {
                    let d = TlsDomainCert {
                        block_id: r.i64("block_id"),
                        domain: r.str("domain"),
                        cert_pem: r.str("cert_pem"),
                        key_sealed: r.str("key_sealed"),
                        not_after: r.i64("not_after"),
                    };
                    let key = rowsig::tls_domain_cert_key(d.block_id, &d.domain);
                    sigs_tls.push((key, rows::row_sig(r)));
                    d
                })
                .collect(),
            Err(e) => {
                log::debug!("control: tls_domain_certs: {e}");
                let last = self.get();
                for d in &last.snap.tls_domain_certs {
                    let key = rowsig::tls_domain_cert_key(d.block_id, &d.domain);
                    if let Some(sig) = last.snap.sigs.get(&key) {
                        sigs_tls.push((key, sig.clone()));
                    }
                }
                last.snap.tls_domain_certs.clone()
            }
        };
        // The shares of the held buckets (S14), asked for on their own as the certificates
        // above: a database before the table keeps the poll whole and what the last poll saw.
        let mut sigs_shares: Vec<(String, rowsig::RowSig)> = Vec::new();
        let share_grants = match c
            .query(
                &format!("select share_grants.* from share_grants join buckets on buckets.name = share_grants.bucket where buckets.block_id in ({held})"),
                vec![],
            )
            .await
        {
            Ok(rows) => rows
                .iter()
                .map(|r| {
                    let g = rows::row_share_grant(r);
                    sigs_shares.push((rowsig::share_grant_key(&g.id), rows::row_sig(r)));
                    g
                })
                .collect(),
            Err(e) => {
                log::debug!("control: share_grants: {e}");
                let last = self.get();
                for g in &last.snap.share_grants {
                    let key = rowsig::share_grant_key(&g.id);
                    if let Some(sig) = last.snap.sigs.get(&key) {
                        sigs_shares.push((key, sig.clone()));
                    }
                }
                last.snap.share_grants.clone()
            }
        };
        // The bytes of the held read-only buckets at their freeze (sealed; the nodes' own rows),
        // asked for on their own: a database before the table keeps the poll whole and what the
        // last poll saw.
        let frozen = match c
            .query(
                &format!("select bucket_frozen.bucket as bucket, bucket_frozen.sealed as sealed, bucket_frozen.at as at, bucket_frozen.node_id as node_id, bucket_frozen.sig as sig from bucket_frozen join buckets on buckets.name = bucket_frozen.bucket where buckets.block_id in ({held})"),
                vec![],
            )
            .await
        {
            Ok(rows) => rows
                .iter()
                .map(|r| azlin_proto::control::FrozenBytes {
                    bucket: r.str("bucket"),
                    sealed: r.str("sealed"),
                    // the leader's signature (B2-6): read here, judged where the rows are used
                    // (azlin_proto::nodesig::judge_frozen); none on a row from before the columns
                    at: r.opt_i64("at").map(azlin_proto::units::UnixSecs::new),
                    node_id: r.opt_i64("node_id"),
                    sig: r.opt_str("sig"),
                })
                .collect(),
            Err(e) => {
                log::debug!("control: bucket_frozen: {e}");
                self.get().snap.frozen.clone()
            }
        };
        // the generations once more, read after the rows: a row re-signed by a new generation right
        // after its activation is never judged by a list from before that activation
        let again = c
            .query("select * from master_generations order by gen", vec![])
            .await;
        if let Ok(rows) = again {
            gens = rows.iter().filter_map(rows::row_generation).collect();
        }
        // the blocks' keys once more, after every other read (C18)
        let keys_now = c
            .query(
                &format!("select id, box_pubkey from blocks where id in ({held})"),
                vec![],
            )
            .await;
        let mut snap = ControlSnapshot {
            fetched_at: t,
            ..Default::default()
        };
        // the batch's answers by position; a missing one reads as no rows
        let none = azlin_proto::hrana::Rows::default();
        let res = |i: usize| results.get(i).unwrap_or(&none);
        let keys_read: Vec<(i64, String)> = res(0)
            .iter()
            .take(1)
            .chain(res(12).iter())
            .map(|r| (r.i64("id"), r.str("box_pubkey")))
            .collect();
        let whole = match &keys_now {
            Ok(rows) => {
                let now: Vec<(i64, String)> = rows
                    .iter()
                    .map(|r| (r.i64("id"), r.str("box_pubkey")))
                    .collect();
                !keys_moved(&keys_read, &now)
            }
            // what cannot be read again is taken as read, as before
            Err(e) => {
                log::debug!("control: the blocks' keys again: {e}");
                true
            }
        };
        let sigs = &mut snap.sigs;
        for r in res(0).iter().take(1).chain(res(12).iter()) {
            sigs.insert(rowsig::block_key(r.i64("id")), rows::row_sig(r));
        }
        for r in res(1).iter() {
            sigs.insert(rowsig::node_key(r.i64("id")), rows::row_sig(r));
        }
        let moved = res(10).iter();
        let incoming = res(11).iter();
        for r in res(4).iter().chain(moved).chain(incoming) {
            sigs.insert(rowsig::bucket_key(&r.str("name")), rows::row_sig(r));
        }
        for r in res(5).iter() {
            let key = rowsig::revocation_key(&rows::row_revocation(r));
            sigs.insert(key, rows::row_sig(r));
        }
        for r in res(6).iter() {
            let row_sig = rowsig::RowSig {
                sig: r.opt_str("revoked_sig"),
                version: 0,
            };
            sigs.insert(rowsig::key_revocation_key(&r.str("id")), row_sig);
        }
        for r in res(7).iter() {
            sigs.insert(rowsig::link_block_key(r.i64("id")), rows::row_sig(r));
        }
        for r in res(9).iter() {
            sigs.insert(rowsig::config_key(&r.str("key")), rows::row_sig(r));
        }
        snap.block = res(0).first().map(row_block);
        snap.cluster_blocks = res(12)
            .iter()
            .map(|r| {
                let block = row_block(r);
                let key_sealed = res(13)
                    .iter()
                    .find(|k| k.i64("block_id") == block.id)
                    .map(|k| k.str("sealed_key"));
                ClusterBlock { block, key_sealed }
            })
            .collect();
        snap.nodes = res(1).iter().map(row_node).collect();
        for (n, sig) in cluster_nodes {
            snap.sigs.insert(rowsig::node_key(n.id), sig);
            snap.cluster_nodes.push(n);
        }
        snap.block_key_sealed = res(2).first().map(|r| r.str("sealed_key"));
        snap.block_secrets = res(3)
            .iter()
            .map(|r| BlockSecret {
                block_id: r.i64("block_id"),
                epoch: r.i64("epoch"),
                sealed: r.str("sealed"),
                not_before: r.i64("not_before"),
                not_after: r.i64("not_after"),
                sig: r.opt_str("sig"),
            })
            .collect();
        snap.buckets = res(4).iter().map(row_bucket).collect();
        if let Some(moved) = results.get(10) {
            for b in moved.iter().map(row_bucket) {
                snap.moved_away.push(b.name.clone());
                snap.buckets.push(b);
            }
        }
        if let Some(incoming) = results.get(11) {
            for b in incoming.iter().map(row_bucket) {
                if snap.bucket(&b.name).is_none() {
                    snap.moving_in.push(b.name.clone());
                    snap.buckets.push(b);
                }
            }
        }
        snap.revocations = res(5).iter().map(rows::row_revocation).collect();
        snap.scope_revocations();
        snap.access_keys = res(6)
            .iter()
            .map(|r| AccessKey {
                id: r.str("id"),
                bucket: r.str("bucket"),
                secret_sealed: r.str("secret_sealed"),
                perms: r.str("perms"),
                created_at: r.i64("created_at"),
                expires_at: r.i64("expires_at"),
                revoked_at: r.opt_i64("revoked_at"),
                sig: r.opt_str("sig"),
            })
            .collect();
        snap.link_blocks = res(7).iter().map(rows::row_link_block).collect();
        if let Some(r) = res(8).first() {
            sigs_tls.push((rowsig::tls_cert_key(r.i64("block_id")), rows::row_sig(r)));
        }
        snap.tls_cert = res(8).first().map(|r| TlsCert {
            block_id: r.i64("block_id"),
            cert_pem: r.str("cert_pem"),
            key_sealed: r.str("key_sealed"),
            not_after: r.i64("not_after"),
        });
        snap.tls_domain_certs = domain_certs;
        snap.sigs.extend(sigs_tls);
        snap.share_grants = share_grants;
        snap.sigs.extend(sigs_shares);
        snap.frozen = frozen;
        snap.node_config = res(9)
            .iter()
            .map(|r| (r.str("key"), r.str("value")))
            .collect();
        snap.master_generations = gens;
        Ok((snap, whole))
    }

    /// The other blocks of this node's cluster (REVIEW27 R03): those of the servers its cluster
    /// map lists, each known from a `nodes` row a trusted generation signed (any row while no
    /// generation is known). None without a map: a node of the block store serves its block. With
    /// them those rows: this node has links to their servers too.
    async fn cluster_rows(
        &self,
        c: &ControlClient,
        gens: &[GenerationRow],
        own: i64,
    ) -> Result<(Vec<i64>, Vec<(Node, rowsig::RowSig)>), ControlError> {
        let Some(map) = self.map.as_ref().and_then(|m| m.current()) else {
            return Ok((Vec::new(), Vec::new()));
        };
        let servers: Vec<i64> = map.map.servers.iter().map(|s| i64::from(s.id)).collect();
        if servers.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let sql = format!(
            "select * from nodes where block_id != ? and id in ({})",
            id_list(&servers)
        );
        let found = c.query(&sql, args![own]).await?;
        let (trust, cfg, _) = self.trust_of(gens);
        let t = now();
        let (mut blocks, mut nodes) = (Vec::new(), Vec::new());
        for r in found.iter() {
            let n = row_node(r);
            let sig = rows::row_sig(r);
            let msg = rowsig::node_msg(&n, sig.version);
            match trust.check_row(&msg, sig.sig.as_deref(), t, cfg.overlap) {
                Ok(()) => {
                    blocks.push(n.block_id);
                    nodes.push((n, sig));
                }
                Err(why) => self.log_once(format!(
                    "node {} of the cluster map refused ({why}): its block's buckets are not served here",
                    n.id
                )),
            }
        }
        blocks.sort_unstable();
        blocks.dedup();
        Ok((blocks, nodes))
    }

    /// The block this node's own `nodes` row names, if a trusted generation signed it (any row
    /// while no generation is known); else the block it was in, or a refusal before it ever was in
    /// one.
    fn own_block(
        &self,
        gens: &[GenerationRow],
        mine: Node,
        sig: rowsig::RowSig,
    ) -> Result<i64, ControlError> {
        let (trust, cfg, _) = self.trust_of(gens);
        let msg = rowsig::node_msg(&mine, sig.version);
        let checked = trust.check_row(&msg, sig.sig.as_deref(), now(), cfg.overlap);
        let Err(why) = checked else {
            return Ok(mine.block_id);
        };
        match self.get().my_node.as_ref() {
            Some(n) => {
                let block = n.block_id;
                self.log_once(format!(
                    "own nodes row refused ({why}): staying in block {block}"
                ));
                Ok(block)
            }
            None => Err(ControlError::Refused(format!("own nodes row: {why}"))),
        }
    }
}

pub use azlin_proto::control::rows::{row_block, row_bucket, row_node};

/// How many times [`Control::poll_once`] reads again when a block's key changed under it (C18).
const POLL_TRIES: usize = 3;

/// Whether a block's key in `read` (`(block, box_pubkey)`, as a poll's first statements read
/// them) is another one in `now` (read after its last): a rekey landed between them (C18).
fn keys_moved(read: &[(i64, String)], now: &[(i64, String)]) -> bool {
    read.iter()
        .any(|(id, key)| now.iter().any(|(n, k)| n == id && k != key))
}

/// Ids as an SQL list (`1,5,7`): integers only, so no text a row holds reaches the SQL.
fn id_list(ids: &[i64]) -> String {
    ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
}

#[cfg(test)]
mod tests {
    //! The node's side of token-master generations: what a poll's snapshot makes it accept.

    use azlin_proto::creds::epoch_of;
    use azlin_proto::keys::{seal_to_b64, BoxKey, Seed};
    use azlin_proto::master::{AccessKeyFields, GenerationRow, MasterKey};

    use super::*;

    /// A test node and its block.
    struct Fx {
        /// The node's seed (its box key).
        seed: Seed,
        /// The block's box key, sealed to the node in the rows.
        block_key: BoxKey,
        /// The tests' clock.
        now: i64,
        /// The epoch at `now`.
        epoch: u32,
    }

    fn fx() -> Fx {
        let now = now();
        Fx {
            seed: Seed::generate(),
            block_key: BoxKey::generate(),
            now,
            epoch: epoch_of(now),
        }
    }

    fn master(gen: u32, fill: u8) -> MasterKey {
        MasterKey::new(gen, [fill; 32])
    }

    fn anchor(m: &MasterKey) -> Pin {
        Pin::parse_anchor(&m.anchor()).unwrap()
    }

    fn control(f: &Fx, anchors: Vec<Pin>, pins: Option<PathBuf>, overlap: i64) -> Control {
        let box_secret = f.seed.box_key();
        let poll = Duration::from_secs(10);
        Control::new(1, None, None, box_secret, poll, 86_400).with_trust(anchors, pins, overlap)
    }

    /// K1-2: a node moved to a new state home (R01's metadata SSD, `node replace --meta-disk`)
    /// still holds what it remembered of signed rows. The revoked keys and the highest row
    /// versions it kept beside its control cache on the data disk are what `Control` loads at
    /// the new home; the sticky file was left behind, so it started empty there and took
    /// replays of older rows and undone revocations.
    #[test]
    fn k1_2_a_node_moved_to_a_new_state_home_keeps_what_it_remembered_of_signed_rows() {
        let dir = tempfile::tempdir().unwrap();
        let (disk, ssd) = (dir.path().join("d1"), dir.path().join("ssd"));
        std::fs::create_dir_all(&disk).unwrap();
        std::fs::create_dir_all(&ssd).unwrap();
        let mut kept = Sticky::default();
        kept.revoked_keys
            .insert("AZK_REVOKED".into(), (1_700_000_000, i64::MAX));
        kept.versions.insert("nodes:1".into(), 7);
        save_sticky(&disk.join(STICKY_FILE), &kept);
        super::super::settle_state_home(
            &super::super::state::StateHome::at(&ssd),
            std::slice::from_ref(&disk),
        )
        .unwrap();
        let f = fx();
        let c = Control::new(
            1,
            None,
            Some(ssd.join(super::super::CONTROL_CACHE_FILE)),
            f.seed.box_key(),
            Duration::from_secs(10),
            86_400,
        );
        let loaded = c.sticky.read().unwrap().clone();
        assert!(
            loaded.revoked_keys.contains_key("AZK_REVOKED"),
            "the new home forgot a revoked key: {loaded:?}"
        );
        assert_eq!(loaded, kept);
    }

    /// Test review 3 (P1): the control plane derives the sticky file from the cache's path and the
    /// remembered generations from the pins' path. With both in the state home, its writers (as
    /// `poll`'s install, `trust_of` and the sticky save call them) leave only registry files there.
    #[test]
    fn k1_2_the_control_plane_writes_only_registry_files_in_the_state_home() {
        use crate::s3d::state::{StateFile, StateHome};
        let d = tempfile::tempdir().unwrap();
        let home = StateHome::at(d.path());
        let f = fx();
        let c = Control::new(
            1,
            None,
            Some(home.file(StateFile::ControlCache)),
            f.seed.box_key(),
            Duration::from_secs(10),
            86_400,
        )
        .with_trust(Vec::new(), Some(home.file(StateFile::MasterPins)), 3600);
        c.save_cache(&ControlSnapshot::default());
        let sticky = c
            .sticky_path
            .clone()
            .expect("a sticky file beside the cache");
        save_sticky(&sticky, &Sticky::default());
        let pins = home.file(StateFile::MasterPins);
        save_pins(&pins, &[]);
        save_remembered(&pins.with_file_name(REMEMBERED_FILE), &[]);
        let left = crate::s3d::state::unregistered_files(d.path());
        assert!(
            left.is_empty(),
            "files the registry does not carry: {left:?}"
        );
        for f in [
            StateFile::ControlCache,
            StateFile::ControlSticky,
            StateFile::MasterPins,
            StateFile::MasterGenerations,
        ] {
            assert!(home.file(f).exists(), "{f:?} was not written");
        }
    }

    /// `m`'s sealed secret for the current epoch, signed by `signer`.
    fn row(f: &Fx, m: &MasterKey, signer: Option<&MasterKey>) -> BlockSecret {
        let word = m.word(f.epoch);
        let secret = m.block_secret(1, f.epoch);
        let (nb, na) = (f.now - 3600, f.now + 30 * 86_400);
        let sealed = seal_to_b64(&f.block_key.public_b64(), &secret).unwrap();
        BlockSecret {
            block_id: 1,
            epoch: word as i64,
            sealed,
            not_before: nb,
            not_after: na,
            sig: signer.map(|s| s.sign_block_secret(1, word, nb, na, &secret)),
        }
    }

    fn key_row(f: &Fx, id: &str, signer: Option<&MasterKey>) -> AccessKey {
        let sealed = seal_to_b64(&f.block_key.public_b64(), b"s3cret").unwrap();
        let fields = AccessKeyFields {
            id,
            bucket: "d-x",
            perms: "rw",
            created_at: f.now - 60,
            expires_at: f.now + 86_400,
            secret_sealed: &sealed,
        };
        AccessKey {
            id: id.into(),
            bucket: "d-x".into(),
            perms: "rw".into(),
            created_at: f.now - 60,
            expires_at: f.now + 86_400,
            revoked_at: None,
            sig: signer.map(|s| s.sign_access_key(&fields)),
            secret_sealed: sealed,
        }
    }

    fn snapshot(f: &Fx, rows: Vec<BlockSecret>, gens: Vec<GenerationRow>) -> ControlSnapshot {
        let (_, node_box) = f.seed.public_keys();
        let block_key = f.block_key.secret();
        ControlSnapshot {
            fetched_at: f.now,
            block: Some(Block {
                id: 1,
                name: "b1".into(),
                endpoint: "http://127.0.0.1:9000".into(),
                box_pubkey: f.block_key.public_b64(),
                k: 2,
                m: 1,
                created_at: 0,
                backend: "local".into(),
            }),
            block_key_sealed: Some(seal_to_b64(&node_box, &block_key).unwrap()),
            block_secrets: rows,
            master_generations: gens,
            ..Default::default()
        }
    }

    #[test]
    fn a_rotation_takes_effect_at_the_poll_and_both_generations_verify_during_the_overlap() {
        let f = fx();
        let (m0, m1) = (master(0, 1), master(1, 2));
        let c = control(
            &f,
            vec![anchor(&m0)],
            None,
            master::DEFAULT_OVERLAP_SECS.to_i64(),
        );
        let gens = vec![
            GenerationRow::root(&m0, f.now - 7200),
            GenerationRow::vouched(&m0, &m1, f.now - 60),
        ];
        let rows = vec![row(&f, &m0, Some(&m0)), row(&f, &m1, Some(&m1))];
        c.install(snapshot(&f, rows, gens));
        let st = c.get();
        assert!(st.epoch_secret(m0.word(f.epoch), f.now).is_some());
        let new = st.epoch_secret(m1.word(f.epoch), f.now).unwrap();
        assert_eq!(*new.secret.expose(), m1.block_secret(1, f.epoch));
        let own = st.current_epoch_secret(f.now).unwrap();
        assert_eq!(own.gen(), 1, "the node's own credentials use the newest");
        assert_eq!(own.epoch_number(), f.epoch, "and the current epoch");
    }

    /// D11 (X-AR2-C1; ARCH29 9.10.10, `planning/architecture.md` S40 and 4.1 "if full or lost"): the age of the node's
    /// copy of the control tables. A copy read before the clock stepped back - or written to the cache by a clock that
    /// was ahead - is stamped in the future; `is_fresh` took `age + extra <= max_age` of a negative age as true, so for
    /// as long as the clock needed to catch up the node accepted writes against a copy that may hold none of the
    /// revocations and read-only flags since ("must not be ignored for long"). A stamp ahead by more than a step has
    /// no age and the copy is STALE; within a step it is a copy just read; the test fault that ages the copy counts.
    #[test]
    fn d11_a_copy_stamped_in_the_future_is_stale_and_never_fresh() {
        let f = fx();
        let c = control(&f, Vec::new(), None, 0);
        let fresh_at = |fetched_at: i64| {
            c.install(ControlSnapshot {
                fetched_at,
                ..snapshot(&f, Vec::new(), Vec::new())
            });
            c.is_fresh()
        };
        assert!(fresh_at(f.now - 10), "read a moment ago");
        assert!(
            fresh_at(f.now + 300),
            "a step of the clock ahead is a copy just read"
        );
        assert!(!fresh_at(f.now + 700), "ahead by more than a step: no age");
        assert!(
            !fresh_at(f.now + 86_400),
            "a day ahead: how old the rows are is unknown"
        );
        assert!(!fresh_at(f.now + 400 * 86_400), "a year ahead");
        assert!(
            !fresh_at(f.now - 86_400 - 60),
            "older than max_age, as before"
        );
        assert!(c.age().is_some(), "an old copy still has an age");
        assert!(!fresh_at(0), "never read");
        assert_eq!(c.age(), None, "never read has no age");
        // the fault that ages the copy (Turso unreachable for a day) counts as before
        c.extra_age
            .store(5_000, std::sync::atomic::Ordering::Relaxed);
        assert!(
            !fresh_at(f.now - 82_000),
            "82 000 s and the fault's 5 000: past the day"
        );
        c.extra_age.store(0, std::sync::atomic::Ordering::Relaxed);
        assert!(fresh_at(f.now - 82_000), "82 000 s alone: inside it");
    }

    #[test]
    fn the_old_generation_stops_when_the_overlap_ends() {
        let f = fx();
        let (m0, m1) = (master(0, 1), master(1, 2));
        let c = control(&f, vec![anchor(&m0)], None, 20);
        // vouched 10 s ago: the snapshot is installed in the overlap (a row that is already
        // retired when it arrives is dropped then), which ends 10 s from now
        let gens = vec![
            GenerationRow::root(&m0, f.now - 7200),
            GenerationRow::vouched(&m0, &m1, f.now - 10),
        ];
        let rows = vec![row(&f, &m0, Some(&m0)), row(&f, &m1, Some(&m1))];
        c.install(snapshot(&f, rows, gens));
        let st = c.get();
        let w0 = m0.word(f.epoch);
        assert!(st.epoch_secret(w0, f.now).is_some(), "in the overlap");
        assert!(st.epoch_secret(w0, f.now + 15).is_none(), "after it");
        assert!(st.epoch_secret(m1.word(f.epoch), f.now + 15).is_some());
    }

    /// RED when a poll that asked nobody, or got no answer, reads as a look at the control database: "there is no such
    /// account" would then be said on the word of an old copy.
    #[tokio::test]
    async fn a_forced_poll_without_an_answer_says_so_to_everyone_who_waited_for_it() {
        let f = fx();
        let c = control(&f, vec![], None, master::DEFAULT_OVERLAP_SECS.to_i64());
        let both = futures::future::join(c.refresh_now(), c.refresh_now()).await;
        assert_eq!(both, (Looked::NoAnswer, Looked::NoAnswer));
    }

    #[tokio::test]
    async fn a_caller_right_after_a_forced_poll_gets_the_next_one_instead_of_none() {
        // A bucket made a moment after the last forced poll (a signup, then its first request):
        // its node must poll once more, a little later, rather than answer that the bucket is
        // not on this block.
        let f = fx();
        let c = control(&f, vec![], None, master::DEFAULT_OVERLAP_SECS.to_i64());
        c.refresh_now().await;
        let first = c.last_forced.lock().await.as_ref().unwrap().at;
        let asked = std::time::Instant::now();
        c.refresh_now().await;
        let second = c.last_forced.lock().await.as_ref().unwrap().at;
        assert!(
            second > first && second >= asked,
            "the second caller got a poll of its own"
        );
        assert!(
            asked.elapsed() < Duration::from_secs(3),
            "within the spacing"
        );
    }

    #[tokio::test]
    async fn forced_polls_are_one_at_a_time_and_never_a_queue_of_callers() {
        // Callers must not each wait for the lock, then 2 s, then poll themselves: 50 requests for
        // an unknown bucket would wait 100 s in line.
        let f = fx();
        let c = std::sync::Arc::new(control(
            &f,
            vec![],
            None,
            master::DEFAULT_OVERLAP_SECS.to_i64(),
        ));
        let calls = (0..50).map(|_| {
            let c = c.clone();
            async move { c.refresh_now().await }
        });
        let all = futures::future::join_all(calls);
        let done = tokio::time::timeout(Duration::from_secs(5), all).await;
        assert!(done.is_ok(), "50 forced polls took more than 5 s");
    }

    #[test]
    fn a_deleted_newer_generation_row_does_not_undo_a_rotation() {
        // Trust is evaluated over Turso's rows plus the rows this node trusted before, anchored
        // or not.
        let f = fx();
        let (m0, m1) = (master(0, 1), master(1, 2));
        let overlap = 60;
        let c = control(&f, vec![anchor(&m0)], None, overlap);
        let rotated = vec![
            GenerationRow::root(&m0, f.now - 7200),
            GenerationRow::vouched(&m0, &m1, f.now - 3600),
        ];
        c.install(snapshot(&f, vec![], rotated));
        assert!(c.get().trust.accepts(1, f.now, overlap));
        assert!(
            !c.get().trust.accepts(0, f.now, overlap),
            "generation 0 retired"
        );
        // a Turso writer holding generation 0's leaked master deletes generation 1's row
        let deleted = vec![GenerationRow::root(&m0, f.now - 7200)];
        c.install(snapshot(&f, vec![], deleted));
        let st = c.get();
        assert!(st.trust.accepts(1, f.now, overlap), "remembered");
        assert!(
            !st.trust.accepts(0, f.now, overlap),
            "generation 0 stays retired"
        );
    }

    #[test]
    fn a_block_key_that_is_not_the_signed_block_s_is_refused() {
        // A Turso writer seals a key of its own to this node's public box key.
        let f = fx();
        let m0 = master(0, 1);
        let c = control(
            &f,
            vec![anchor(&m0)],
            None,
            master::DEFAULT_OVERLAP_SECS.to_i64(),
        );
        let gens = vec![GenerationRow::root(&m0, f.now - 7200)];
        let signed_block = |snap: &mut ControlSnapshot| {
            if let Some(b) = &snap.block {
                let sig = rowsig::RowSig {
                    sig: Some(m0.sign_row(&rowsig::block_msg(b))),
                    version: 0,
                };
                snap.sigs.insert(rowsig::block_key(1), sig);
            }
        };
        let mut good = snapshot(&f, vec![], gens.clone());
        signed_block(&mut good);
        c.install(good);
        assert!(c.get().block_key.is_some(), "the block's own key");
        let mut planted = snapshot(&f, vec![], gens);
        signed_block(&mut planted);
        let (_, node_box) = f.seed.public_keys();
        let other = BoxKey::generate().secret();
        planted.block_key_sealed = Some(seal_to_b64(&node_box, &other).unwrap());
        c.install(planted);
        assert!(
            c.get().block_key.is_none(),
            "not the signed blocks.box_pubkey"
        );
    }

    /// `server add --replace`: the replacement's row takes the lost node's block and slot, and the
    /// node joins that block (and so serves its buckets) only when a trusted generation signed
    /// the row. An unsigned or forged row never moves a fresh node into a block.
    #[test]
    fn a_replacement_takes_the_lost_node_s_block_only_when_the_operator_signed_its_row() {
        let f = fx();
        let (m0, evil) = (master(0, 1), master(0, 66));
        let c = control(
            &f,
            vec![anchor(&m0)],
            None,
            master::DEFAULT_OVERLAP_SECS.to_i64(),
        );
        let gens = vec![GenerationRow::root(&m0, f.now - 7200)];
        let (sign, boxk) = f.seed.public_keys();
        let replacement = azlin_proto::control::Node {
            id: 1,
            block_id: 7,
            slot: 0,
            name: "s1".into(),
            sign_pubkey: sign,
            mesh_id: String::new(),
            box_pubkey: boxk,
            cluster_addr: "10.0.0.2:7000".into(),
            public_url: "http://10.0.0.2:9000".into(),
            desired_release: None,
            created_at: f.now,
            ipv4: None,
            ipv6: None,
            site: None,
            profile: None,
            datacenter: None,
        };
        let signed = |by: &MasterKey| rowsig::RowSig {
            sig: Some(by.sign_row(&rowsig::node_msg(&replacement, 1))),
            version: 1,
        };
        assert_eq!(
            c.own_block(&gens, replacement.clone(), signed(&m0)).ok(),
            Some(7)
        );
        let unsigned = rowsig::RowSig {
            sig: None,
            version: 1,
        };
        assert!(c.own_block(&gens, replacement.clone(), unsigned).is_err());
        let forged = signed(&evil);
        assert!(c.own_block(&gens, replacement, forged).is_err(), "forged");
    }

    #[test]
    fn a_node_whose_row_is_gone_says_it_left_the_block_and_serves_nothing() {
        let f = fx();
        let c = control(&f, vec![], None, master::DEFAULT_OVERLAP_SECS.to_i64());
        assert!(!c.removed());
        // `node replace` deleted this node's row: every poll finds no row for it
        c.note_registration(false);
        assert!(c.removed(), "drained and replaced: out of the block");
        c.note_registration(true);
        assert!(!c.removed(), "registered again");
    }

    #[test]
    fn a_bucket_moving_here_takes_the_mover_s_writes_while_the_source_is_frozen() {
        let f = fx();
        let m0 = master(0, 1);
        let c = control(
            &f,
            vec![anchor(&m0)],
            None,
            master::DEFAULT_OVERLAP_SECS.to_i64(),
        );
        let gens = vec![GenerationRow::root(&m0, f.now - 7200)];
        let mut snap = snapshot(&f, vec![], gens);
        let signed = |msg: Vec<u8>, version: i64| rowsig::RowSig {
            sig: Some(m0.sign_row(&msg)),
            version,
        };
        if let Some(b) = &snap.block {
            let s = signed(rowsig::block_msg(b), 0);
            snap.sigs.insert(rowsig::block_key(1), s);
        }
        // the source's row (block 3) during the final pass's write freeze; banned and locked down
        // as well: none of it may stop the mover from filling the copy here.
        let row = Bucket {
            name: "d-in".into(),
            block_id: 3,
            quota_bytes: azlin_proto::units::ByteSize::ZERO,
            read_only: true,
            canary: false,
            created_at: 0,
            deleted_at: None,
            retention_days: azlin_proto::units::Days::new(14),
            lockdown_until: Some(f.now + 3600),
            ban_until: Some(f.now + 3600),
            read_only_reason: azlin_proto::control::ReadOnlyWhy::Unpaid,
        };
        let s = signed(rowsig::bucket_msg(&row, 1), 1);
        snap.sigs.insert(rowsig::bucket_key("d-in"), s);
        snap.buckets.push(row);
        snap.moving_in.push("d-in".into());
        let key = "bucket_move:d-in".to_string();
        let value = azlin_proto::control::bucket_move_value(3, f.now, 1);
        let s = signed(rowsig::config_msg(&key, &value, 1), 1);
        snap.sigs.insert(rowsig::config_key(&key), s);
        snap.node_config.insert(key, value);
        c.install(snap);
        let st = c.get();
        let b = st.bucket("d-in").expect("the incoming bucket");
        let free = !b.read_only && b.lockdown_until.is_none() && b.ban_until.is_none();
        assert!(free, "{b:?}");
        assert!(st.snap.moving_in("d-in"));
    }

    #[test]
    fn a_forged_generation_and_unsigned_or_foreign_rows_are_refused() {
        let f = fx();
        let (m0, m1, evil) = (master(0, 1), master(1, 2), master(0, 66));
        let c = control(
            &f,
            vec![anchor(&m0)],
            None,
            master::DEFAULT_OVERLAP_SECS.to_i64(),
        );
        // generation 1 vouched for with a key that is not generation 0's
        let gens = vec![
            GenerationRow::root(&m0, f.now - 7200),
            GenerationRow::vouched(&evil, &m1, f.now - 60),
        ];
        let rows = vec![row(&f, &m0, None), row(&f, &m1, Some(&m1))];
        c.install(snapshot(&f, rows, gens.clone()));
        let st = c.get();
        assert!(st.epoch_secret(m1.word(f.epoch), f.now).is_none(), "forged");
        let w0 = m0.word(f.epoch);
        assert!(st.epoch_secret(w0, f.now).is_none(), "unsigned");
        let trust = c.trust_status();
        assert_eq!(trust.refused.len(), 1, "{trust:?}");
        // a secret a Turso writer sealed to the block's public key and signed itself
        let planted = row(&f, &m0, Some(&evil));
        c.install(snapshot(&f, vec![planted], gens));
        assert!(c.get().epoch_secret(m0.word(f.epoch), f.now).is_none());
    }

    #[test]
    fn a_database_from_before_generations_is_served_as_before() {
        let f = fx();
        let m0 = master(0, 1);
        let c = control(&f, vec![], None, master::DEFAULT_OVERLAP_SECS.to_i64());
        c.install(snapshot(&f, vec![row(&f, &m0, None)], vec![]));
        let st = c.get();
        assert!(st.trust.is_legacy());
        assert!(st.epoch_secret(f.epoch, f.now).is_some());
        assert_eq!(c.trust_status().mode, master::TrustMode::Legacy);
    }

    /// K10 (BuildKind, TESTREVIEW27): the Control `start` builds trusts a token-master root it
    /// meets first exactly in a dev node; a release node pins nothing, trusts no root it was not
    /// given, and has no test hooks.
    #[test]
    fn k10_a_release_node_never_trusts_a_token_master_on_first_use() {
        for (kind, dev) in [(BuildKind::Release, false), (BuildKind::Dev, true)] {
            let f = fx();
            let dir = tempfile::tempdir().unwrap();
            let pins = dir.path().join(PINS_FILE);
            let m0 = master(0, 1);
            let c = control(
                &f,
                vec![],
                Some(pins.clone()),
                master::DEFAULT_OVERLAP_SECS.to_i64(),
            )
            .of_kind(kind);
            let gens = vec![GenerationRow::root(&m0, f.now - 60)];
            c.install(snapshot(&f, vec![row(&f, &m0, Some(&m0))], gens));
            let trust = c.trust_status();
            assert_eq!(trust.mode == master::TrustMode::Tofu, dev, "{trust:?}");
            assert_eq!(pins.exists(), dev, "pinned exactly in a dev node");
            assert_eq!(c.get().epoch_secret(f.epoch, f.now).is_some(), dev);
            assert_eq!(c.test_hooks(), dev);
        }
    }

    #[test]
    fn trust_on_first_use_pins_the_root_and_a_later_root_cannot_replace_it() {
        let f = fx();
        let dir = tempfile::tempdir().unwrap();
        let pins = dir.path().join(PINS_FILE);
        let (m0, evil) = (master(0, 1), master(0, 66));
        let c = control(
            &f,
            vec![],
            Some(pins.clone()),
            master::DEFAULT_OVERLAP_SECS.to_i64(),
        );
        let gens = vec![GenerationRow::root(&m0, f.now - 60)];
        c.install(snapshot(&f, vec![row(&f, &m0, Some(&m0))], gens));
        assert!(c.get().epoch_secret(f.epoch, f.now).is_some());
        assert_eq!(c.trust_status().mode, master::TrustMode::Tofu);
        assert!(pins.exists(), "pinned");
        // a restarted node meets a Turso someone rewrote
        let again = control(
            &f,
            vec![],
            Some(pins.clone()),
            master::DEFAULT_OVERLAP_SECS.to_i64(),
        );
        let forged = vec![GenerationRow::root(&evil, f.now - 30)];
        again.install(snapshot(&f, vec![row(&f, &evil, Some(&evil))], forged));
        assert!(again.get().epoch_secret(f.epoch, f.now).is_none());
        assert_eq!(again.trust_status().mode, master::TrustMode::Pinned);
        // re-anchoring through the admin endpoint starts over from the operator's key
        again.set_anchors(vec![anchor(&evil)]);
        assert!(!pins.exists(), "the pinned file goes");
        assert!(again.get().epoch_secret(f.epoch, f.now).is_some());
        assert_eq!(again.trust_status().mode, master::TrustMode::Anchored);
    }

    #[test]
    fn long_lived_keys_count_only_with_a_signature_of_a_live_generation() {
        let f = fx();
        let (m0, m1) = (master(0, 1), master(1, 2));
        let c = control(&f, vec![anchor(&m0)], None, 20);
        let gens = vec![
            GenerationRow::root(&m0, f.now - 7200),
            GenerationRow::vouched(&m0, &m1, f.now - 30),
        ];
        let mut snap = snapshot(&f, vec![], gens);
        snap.access_keys = vec![
            key_row(&f, "AZKNEW", Some(&m1)),
            key_row(&f, "AZKOLD", Some(&m0)),
            key_row(&f, "AZKBARE", None),
            key_row(&f, "AZKEVIL", Some(&master(1, 99))),
        ];
        c.install(snap);
        let st = c.get();
        let (secret, row) = st.access_key("AZKNEW", f.now).unwrap();
        assert_eq!((secret, row.bucket.as_str()), ("s3cret", "d-x"));
        assert!(st.access_key("AZKOLD", f.now - 15).is_some(), "overlap");
        assert!(st.access_key("AZKOLD", f.now).is_none(), "retired");
        assert!(st.access_key("AZKBARE", f.now).is_none(), "unsigned");
        assert!(st.access_key("AZKEVIL", f.now).is_none(), "foreign");
        let legacy = control(&f, vec![], None, 20);
        let mut snap = snapshot(&f, vec![], vec![]);
        snap.access_keys = vec![key_row(&f, "AZKBARE", None)];
        legacy.install(snap);
        assert!(legacy.get().access_key("AZKBARE", f.now).is_some());
    }

    /// TESTREVIEW27 (control.rs:1780): a revoked long-lived key counts for nothing, and its expiry
    /// is the end: at `expires_at` it is refused, a second before it is taken.
    #[test]
    fn a_revoked_or_expired_long_lived_key_counts_for_nothing() {
        let f = fx();
        let m0 = master(0, 1);
        let c = control(&f, vec![anchor(&m0)], None, 20);
        let gens = vec![GenerationRow::root(&m0, f.now - 7200)];
        let mut snap = snapshot(&f, vec![], gens);
        let mut revoked = key_row(&f, "AZKREV", Some(&m0));
        revoked.revoked_at = Some(f.now - 1);
        snap.access_keys = vec![key_row(&f, "AZKLIVE", Some(&m0)), revoked];
        c.install(snap);
        let st = c.get();
        assert!(
            st.access_key("AZKLIVE", f.now).is_some(),
            "a live key counts"
        );
        assert!(st.access_key("AZKREV", f.now).is_none(), "revoked");
        let expires = f.now + 86_400;
        assert!(
            st.access_key("AZKLIVE", expires - 1).is_some(),
            "a second before its expiry"
        );
        assert!(st.access_key("AZKLIVE", expires).is_none(), "at its expiry");
        assert!(st.access_key("AZKLIVE", expires + 1).is_none(), "after it");
    }

    /// TESTREVIEW27 (control.rs:95, REVIEW27 R03): a temporary key of another block of this
    /// node's cluster verifies with that block's own secrets only: block 2 (its key sealed to
    /// this node) with its own, block 3 (no key sealed yet) with none, never this block's; a
    /// block outside the cluster with this block's, as before.
    #[test]
    fn a_key_of_another_cluster_block_verifies_only_with_that_block_s_secrets() {
        use azlin_proto::control::{Block, ClusterBlock};
        let f = fx();
        // a database from before generations: every row counts unsigned
        let c = control(&f, vec![], None, 20);
        let m = master(0, 1);
        let word = m.word(f.epoch);
        let (_, node_box) = f.seed.public_keys();
        let (key2, key3) = (BoxKey::generate(), BoxKey::generate());
        let secret2 = m.block_secret(2, f.epoch);
        let block = |id: i64, key: &BoxKey| Block {
            id,
            name: format!("b{id}"),
            endpoint: format!("http://127.0.0.{id}:9000"),
            box_pubkey: key.public_b64(),
            k: 2,
            m: 1,
            created_at: 0,
            backend: "local".into(),
        };
        let mut snap = snapshot(&f, vec![row(&f, &m, None)], vec![]);
        snap.block_secrets.push(BlockSecret {
            block_id: 2,
            epoch: i64::from(word),
            sealed: seal_to_b64(&key2.public_b64(), &secret2).unwrap(),
            not_before: f.now - 3600,
            not_after: f.now + 30 * 86_400,
            sig: None,
        });
        snap.cluster_blocks = vec![
            ClusterBlock {
                block: block(2, &key2),
                key_sealed: Some(seal_to_b64(&node_box, &key2.secret()).unwrap()),
            },
            ClusterBlock {
                block: block(3, &key3),
                key_sealed: None,
            },
        ];
        c.install(snap);
        let st = c.get();
        let own = st
            .epoch_secret_of(1, word, f.now)
            .expect("this block's")
            .secret
            .expose_owned();
        assert_eq!(own, m.block_secret(1, f.epoch));
        let other = st
            .epoch_secret_of(2, word, f.now)
            .expect("block 2 with its own")
            .secret
            .expose_owned();
        assert_eq!(other, secret2);
        assert_ne!(other, own);
        assert!(
            st.epoch_secret_of(3, word, f.now).is_none(),
            "a cluster block without its key: none, never this block's"
        );
        let outside = st
            .epoch_secret_of(9, word, f.now)
            .expect("outside the cluster: this block's")
            .secret
            .expose_owned();
        assert_eq!(outside, own);
    }

    /// K5-6: the sticky rows (signed revocations, revoked keys, link blocks, the newest row
    /// versions) and the remembered generations are files the node must not forget. One that
    /// exists but does not read was read as empty before the fix: a Turso writer could replay
    /// older rows or undo revocations. Now it is listed, and s3d does not start on it.
    #[test]
    fn k5_6_sticky_and_remembered_files_that_do_not_read_are_listed_not_emptied() {
        let f = fx();
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("control-cache.json");
        let pins = dir.path().join(PINS_FILE);
        let box_secret = || f.seed.box_key();
        let poll = Duration::from_secs(10);
        let fresh = Control::new(1, None, Some(cache.clone()), box_secret(), poll, 86_400)
            .with_trust(
                Vec::new(),
                Some(pins.clone()),
                master::DEFAULT_OVERLAP_SECS.to_i64(),
            );
        assert!(
            fresh.unreadable_state().is_empty(),
            "setup: a first start (no files) starts"
        );
        std::fs::write(dir.path().join(STICKY_FILE), b"{\"revoked\": [").unwrap();
        std::fs::write(dir.path().join(REMEMBERED_FILE), b"\xff\xfe").unwrap();
        let c = Control::new(1, None, Some(cache), box_secret(), poll, 86_400).with_trust(
            Vec::new(),
            Some(pins.clone()),
            master::DEFAULT_OVERLAP_SECS.to_i64(),
        );
        let bad = c.unreadable_state();
        assert!(
            bad.iter().any(|e| e.contains(STICKY_FILE)),
            "K5-6: an unreadable sticky file reads as empty: {bad:?}"
        );
        assert!(
            bad.iter().any(|e| e.contains(REMEMBERED_FILE)),
            "K5-6: unreadable remembered generations read as none: {bad:?}"
        );
        // pins that do not read are listed too (trust on first use again otherwise)
        std::fs::write(&pins, b"[").unwrap();
        assert!(c.unreadable_state().iter().any(|e| e.contains(PINS_FILE)));
    }

    #[test]
    fn a_key_id_of_a_newer_generation_than_any_trusted_one_asks_for_a_poll() {
        let f = fx();
        let (m0, m1) = (master(0, 1), master(1, 2));
        let c = control(
            &f,
            vec![anchor(&m0)],
            None,
            master::DEFAULT_OVERLAP_SECS.to_i64(),
        );
        let gens = vec![GenerationRow::root(&m0, f.now - 60)];
        c.install(snapshot(&f, vec![row(&f, &m0, Some(&m0))], gens));
        let st = c.get();
        assert!(st.unknown_generation(m1.word(f.epoch)));
        assert!(!st.unknown_generation(m0.word(f.epoch)));
    }
}

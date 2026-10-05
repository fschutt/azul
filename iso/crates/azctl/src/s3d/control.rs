//! The control plane as a node sees it (§4.6): poll Turso, cache the snapshot on the first data disk,
//! unseal the block key and the block secrets in memory, and keep serving from the cache when Turso is
//! down. Writes are refused once the cache is older than 24 h (configurable).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use azlin_proto::control::*;
use azlin_proto::creds::EpochSecret;
use azlin_proto::hrana::{HranaError, Row};
use azlin_proto::keys::BoxKey;
use azlin_proto::{args, b64_decode};

use crate::util::http::ControlClient;
use crate::util::now;

/// The snapshot plus everything unsealed from it. Replaced whole on every successful poll.
pub struct Unsealed {
    pub snap: ControlSnapshot,
    pub block_key: Option<BoxKey>,
    pub epoch_secrets: Vec<EpochSecret>,
    /// Long-lived access keys: id -> (secret, row).
    pub access_keys: HashMap<String, (String, AccessKey)>,
    pub tls_key_pem: Option<String>,
    /// Which slot this node holds, from its `nodes` row.
    pub my_slot: Option<u32>,
    pub my_node: Option<Node>,
}

impl Unsealed {
    pub fn block(&self) -> Option<&Block> {
        self.snap.block.as_ref()
    }
    pub fn bucket(&self, name: &str) -> Option<&Bucket> {
        self.snap.bucket(name)
    }
    pub fn epoch_secret(&self, epoch: u32, at: i64) -> Option<&EpochSecret> {
        azlin_proto::creds::find_epoch(&self.epoch_secrets, epoch, at)
    }
    /// The newest epoch valid now (the one new credentials are issued under).
    pub fn current_epoch_secret(&self, at: i64) -> Option<&EpochSecret> {
        self.epoch_secrets
            .iter()
            .filter(|e| e.not_before <= at && at < e.not_after)
            .max_by_key(|e| e.epoch)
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
    pub fn node_count(&self) -> usize {
        self.snap.nodes.len()
    }
    pub fn age(&self, at: i64) -> i64 {
        at - self.snap.fetched_at
    }
    pub fn config(&self, key: &str) -> Option<&str> {
        self.snap.node_config.get(key).map(String::as_str)
    }
}

pub struct Control {
    pub node_id: i64,
    client: Option<ControlClient>,
    cache_path: Option<PathBuf>,
    box_secret: BoxKey,
    state: RwLock<Arc<Unsealed>>,
    pub poll_interval: Duration,
    pub max_age: i64,
    /// Last poll error, for `/admin/status`.
    pub last_error: RwLock<Option<String>>,
    last_forced: tokio::sync::Mutex<Option<std::time::Instant>>,
}

#[derive(Debug, thiserror::Error)]
pub enum ControlError {
    #[error("hrana: {0}")]
    Hrana(#[from] HranaError),
    #[error("this node ({0}) is not registered in `nodes`")]
    NotRegistered(i64),
    #[error("cache: {0}")]
    Cache(String),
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
            access_keys: HashMap::new(),
            tls_key_pem: None,
            my_slot: None,
            my_node: None,
        };
        Control {
            node_id,
            client,
            cache_path,
            box_secret,
            state: RwLock::new(Arc::new(empty)),
            poll_interval,
            max_age,
            last_error: RwLock::new(None),
            last_forced: tokio::sync::Mutex::new(None),
        }
    }

    /// An out-of-cycle poll (a request for a bucket this node does not know yet: a fresh signup), at most
    /// once every 2 s so unknown bucket names cannot hammer the control plane.
    pub async fn refresh_now(&self) {
        let mut last = self.last_forced.lock().await;
        if let Some(t) = *last {
            let spacing = Duration::from_secs(2);
            if t.elapsed() < spacing {
                tokio::time::sleep(spacing - t.elapsed()).await;
            }
        }
        *last = Some(std::time::Instant::now());
        if let Err(e) = self.poll_once().await {
            log::debug!("control: forced poll failed: {e}");
        }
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

    /// Fresh enough for writes (§4.6: revocations and read-only flags can't be ignored for long).
    pub fn is_fresh(&self) -> bool {
        let s = self.get();
        s.snap.fetched_at > 0 && s.age(now()) <= self.max_age
    }

    pub fn is_loaded(&self) -> bool {
        self.get().snap.block.is_some()
    }

    /// Loads the cache (if any), then polls once. Errors from Turso are logged, not fatal.
    pub async fn start(self: &Arc<Self>) {
        match self.load_cache() {
            Ok(true) => log::info!("control: loaded cache"),
            Ok(false) => {}
            Err(e) => log::warn!(target: "azlin::control_cache", "control: cache unreadable: {e}"),
        }
        if let Err(e) = self.poll_once().await {
            log::warn!(target: "azlin::control_poll", "control: initial poll failed: {e}; serving from cache");
            *self.last_error.write().expect("lock") = Some(e.to_string());
        }
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(me.poll_interval).await;
                match me.poll_once().await {
                    Ok(()) => *me.last_error.write().expect("lock") = None,
                    Err(e) => {
                        let msg = e.to_string();
                        let was = me.last_error.read().expect("lock").clone();
                        if was.as_deref() != Some(&msg) {
                            log::warn!(target: "azlin::control_poll", "control: poll failed: {msg}");
                        }
                        *me.last_error.write().expect("lock") = Some(msg);
                    }
                }
            }
        });
    }

    fn load_cache(&self) -> Result<bool, ControlError> {
        let Some(p) = &self.cache_path else {
            return Ok(false);
        };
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
        let tmp = p.with_extension("json.tmp");
        let bytes = serde_json::to_vec(snap).expect("snapshot serializes");
        if let Err(e) = std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, p)) {
            log::warn!(target: "azlin::control_cache", "control: cache write failed: {e}");
        }
    }

    /// Unseals what this node can and swaps the state in.
    fn install(&self, snap: ControlSnapshot) {
        let my_node = snap.node(self.node_id).cloned();
        let block_key = snap.block_key_sealed.as_deref().and_then(|s| {
            match self.box_secret.unseal_b64(s) {
                Ok(b) if b.len() == 32 => Some(BoxKey::from_bytes(b.try_into().expect("32"))),
                Ok(_) => {
                    log::error!(target: "azlin::unseal", "control: block key has the wrong length");
                    None
                }
                Err(e) => {
                    log::error!(target: "azlin::unseal", "control: block key does not unseal: {e}");
                    None
                }
            }
        });
        let mut epoch_secrets = Vec::new();
        let mut access_keys = HashMap::new();
        let mut tls_key_pem = None;
        if let Some(bk) = &block_key {
            for s in &snap.block_secrets {
                match bk.unseal_b64(&s.sealed) {
                    Ok(b) if b.len() == 32 => epoch_secrets.push(EpochSecret {
                        epoch: s.epoch as u32,
                        secret: b.try_into().expect("32"),
                        not_before: s.not_before,
                        not_after: s.not_after,
                    }),
                    _ => {
                        log::error!(target: "azlin::unseal", "control: block secret epoch {} does not unseal", s.epoch)
                    }
                }
            }
            for k in &snap.access_keys {
                if let Ok(b) = bk.unseal_b64(&k.secret_sealed) {
                    access_keys.insert(
                        k.id.clone(),
                        (String::from_utf8_lossy(&b).to_string(), k.clone()),
                    );
                }
            }
            if let Some(c) = &snap.tls_cert {
                tls_key_pem = bk
                    .unseal_b64(&c.key_sealed)
                    .ok()
                    .map(|b| String::from_utf8_lossy(&b).to_string());
            }
        }
        let unsealed = Unsealed {
            my_slot: my_node.as_ref().map(|n| n.slot),
            my_node,
            snap,
            block_key,
            epoch_secrets,
            access_keys,
            tls_key_pem,
        };
        *self.state.write().expect("lock") = Arc::new(unsealed);
    }

    pub async fn poll_once(&self) -> Result<(), ControlError> {
        let Some(c) = &self.client else { return Ok(()) };
        let me = c
            .query("select * from nodes where id = ?", args![self.node_id])
            .await?;
        let me = me
            .first()
            .ok_or(ControlError::NotRegistered(self.node_id))?;
        let block_id = me.i64("block_id");
        let t = now();
        let results = c
            .execute_many(&[
                azlin_proto::hrana::Stmt::new("select * from blocks where id = ?", args![block_id]),
                azlin_proto::hrana::Stmt::new("select * from nodes where block_id = ? order by slot", args![block_id]),
                azlin_proto::hrana::Stmt::new("select sealed_key from block_keys where block_id = ? and node_id = ?", args![block_id, self.node_id]),
                azlin_proto::hrana::Stmt::new("select * from block_secrets where block_id = ? and not_after > ?", args![block_id, t - 86_400]),
                azlin_proto::hrana::Stmt::new("select * from buckets where block_id = ?", args![block_id]),
                azlin_proto::hrana::Stmt::new("select * from revocations where created_at > ?", args![t - 3 * 86_400]),
                azlin_proto::hrana::Stmt::new(
                    "select access_keys.* from access_keys join buckets on buckets.name = access_keys.bucket where buckets.block_id = ? and access_keys.expires_at > ?",
                    args![block_id, t],
                ),
                azlin_proto::hrana::Stmt::new(
                    "select link_blocks.* from link_blocks join buckets on buckets.name = link_blocks.bucket where buckets.block_id = ? and link_blocks.lifted_at is null",
                    args![block_id],
                ),
                azlin_proto::hrana::Stmt::new("select * from tls_certs where block_id = ?", args![block_id]),
                azlin_proto::hrana::Stmt::new("select key, value from node_config", args![]),
            ])
            .await?;
        let mut snap = ControlSnapshot {
            fetched_at: t,
            ..Default::default()
        };
        snap.block = results[0].first().map(row_block);
        snap.nodes = results[1].iter().map(row_node).collect();
        snap.block_key_sealed = results[2].first().map(|r| r.str("sealed_key"));
        snap.block_secrets = results[3]
            .iter()
            .map(|r| BlockSecret {
                block_id: r.i64("block_id"),
                epoch: r.i64("epoch"),
                sealed: r.str("sealed"),
                not_before: r.i64("not_before"),
                not_after: r.i64("not_after"),
            })
            .collect();
        snap.buckets = results[4].iter().map(row_bucket).collect();
        snap.revocations = results[5]
            .iter()
            .map(|r| Revocation {
                drive: r.str("drive"),
                member: r.opt_str("member"),
                not_before: r.i64("not_before"),
                created_at: r.i64("created_at"),
            })
            .collect();
        snap.access_keys = results[6]
            .iter()
            .map(|r| AccessKey {
                id: r.str("id"),
                bucket: r.str("bucket"),
                secret_sealed: r.str("secret_sealed"),
                perms: r.str("perms"),
                created_at: r.i64("created_at"),
                expires_at: r.i64("expires_at"),
                revoked_at: r.opt_i64("revoked_at"),
            })
            .collect();
        snap.link_blocks = results[7]
            .iter()
            .map(|r| LinkBlock {
                id: r.i64("id"),
                bucket: r.str("bucket"),
                link_id: r.opt_str("link_id"),
                object_key: r.opt_str("object_key"),
                reason: r.str("reason"),
                report_id: r.opt_i64("report_id"),
                created_at: r.i64("created_at"),
                lifted_at: r.opt_i64("lifted_at"),
            })
            .collect();
        snap.tls_cert = results[8].first().map(|r| TlsCert {
            block_id: r.i64("block_id"),
            cert_pem: r.str("cert_pem"),
            key_sealed: r.str("key_sealed"),
            not_after: r.i64("not_after"),
        });
        snap.node_config = results[9]
            .iter()
            .map(|r| (r.str("key"), r.str("value")))
            .collect();
        self.save_cache(&snap);
        self.install(snap);
        Ok(())
    }
}

pub fn row_block(r: Row<'_>) -> Block {
    Block {
        id: r.i64("id"),
        name: r.str("name"),
        endpoint: r.str("endpoint"),
        box_pubkey: r.str("box_pubkey"),
        k: r.i64("k") as u32,
        m: r.i64("m") as u32,
        created_at: r.i64("created_at"),
        backend: r.opt_str("backend").unwrap_or_else(|| "local".into()),
    }
}

pub fn row_node(r: Row<'_>) -> Node {
    Node {
        id: r.i64("id"),
        block_id: r.i64("block_id"),
        slot: r.i64("slot") as u32,
        name: r.str("name"),
        sign_pubkey: r.str("sign_pubkey"),
        box_pubkey: r.str("box_pubkey"),
        cluster_addr: r.str("cluster_addr"),
        public_url: r.str("public_url"),
        desired_release: r.opt_str("desired_release"),
        created_at: r.i64("created_at"),
        ipv4: r.opt_str("ipv4"),
        ipv6: r.opt_str("ipv6"),
    }
}

pub fn row_bucket(r: Row<'_>) -> Bucket {
    Bucket {
        name: r.str("name"),
        block_id: r.i64("block_id"),
        quota_bytes: r.i64("quota_bytes"),
        read_only: r.bool("read_only"),
        canary: r.bool("canary"),
        created_at: r.i64("created_at"),
        deleted_at: r.opt_i64("deleted_at"),
        retention_days: r.opt_i64("retention_days").unwrap_or(14),
        lockdown_until: r.opt_i64("lockdown_until"),
    }
}

pub fn row_status(r: Row<'_>) -> NodeStatus {
    NodeStatus {
        node_id: r.i64("node_id"),
        release: r.opt_str("release"),
        role: r.opt_str("role"),
        term: r.opt_i64("term"),
        applied_index: r.opt_i64("applied_index"),
        missing_pieces: r.opt_i64("missing_pieces"),
        repair_bytes_left: r.opt_i64("repair_bytes_left"),
        repair_rate: r.opt_i64("repair_rate"),
        repair_eta: r.opt_i64("repair_eta"),
        last_scrub_at: r.opt_i64("last_scrub_at"),
        disk_used: r.opt_i64("disk_used"),
        disk_total: r.opt_i64("disk_total"),
        started_at: r.opt_i64("started_at"),
        ready: r.bool("ready"),
        reported_at: r.opt_i64("reported_at"),
        failed_disks: r.opt_str("failed_disks"),
    }
}

/// Decodes a base64 secret of exactly 32 bytes.
pub fn secret32(b64: &str) -> Option<[u8; 32]> {
    b64_decode(b64).and_then(|v| v.try_into().ok())
}

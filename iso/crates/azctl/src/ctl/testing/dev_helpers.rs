//! What the chaos scenarios do to the local environment: kill, pause, restart nodes; stop sqld or the
//! token server; set node faults through `/admin/fault`; drive the fault proxy; read admin status.

use std::path::Path;
use std::time::Duration;

use serde_json::{json, Value};

use super::super::control::Ctl;
use super::super::dev::{self, DevJson, DevNode};

#[derive(Clone)]
pub struct DevView {
    pub dev: DevJson,
    pub nodes: Vec<DevNode>,
    pub block: String,
    pub block_id: i64,
    pub k: u32,
    pub m: u32,
}

impl DevView {
    pub fn load() -> anyhow::Result<DevView> {
        let dev = dev::load_dev()?;
        let (k, m) = super::super::control::parse_layout(&dev.layout)?;
        Ok(DevView {
            nodes: dev.nodes.clone(),
            block: dev.block.clone(),
            block_id: dev.block_id,
            k,
            m,
            dev,
        })
    }

    pub fn ctl(&self) -> Ctl {
        dev::dev_ctl(&self.dev)
    }

    pub fn node(&self, name: &str) -> Option<&DevNode> {
        self.nodes.iter().find(|n| n.name == name)
    }

    pub fn node_pids(&self) -> Vec<(String, u32)> {
        self.nodes
            .iter()
            .filter_map(|n| dev::read_pid(Path::new(&n.dir), "s3d").map(|p| (n.name.clone(), p)))
            .collect()
    }

    /// The current Raft leader's name, from the nodes' admin status.
    pub async fn leader(&self) -> Option<String> {
        for n in &self.nodes {
            let v = admin_json(n, "/admin/status").await;
            if let Some(l) = v.get("leader").and_then(|l| l.as_i64()) {
                if let Some(ln) = self.nodes.iter().find(|x| x.id == l) {
                    return Some(ln.name.clone());
                }
            }
        }
        None
    }

    pub fn followers(&self, leader: &str) -> Vec<String> {
        self.nodes
            .iter()
            .filter(|n| n.name != leader)
            .map(|n| n.name.clone())
            .collect()
    }
}

/// Whether the node serves S3 from placed storage (it holds a published map naming its disks).
pub async fn placed(n: &DevNode) -> bool {
    admin_json(n, "/admin/status").await["store_v1"]["placed"]
        .as_bool()
        .unwrap_or(false)
}

/// A GET of `n`'s admin port (TLS, pinned to the key of its node.toml): the body of a 2xx answer,
/// else an error naming the path and what came back.
pub async fn admin_get(n: &DevNode, path: &str) -> Result<String, String> {
    let r = crate::ctl::ops::dev_admin(n)?
        .get(path)
        .timeout(Duration::from_secs(5))
        .bearer_auth(n.admin_token.expose())
        .send()
        .await
        .map_err(|e| format!("{} {path}: {e}", n.name))?;
    let st = r.status();
    let text = r
        .text()
        .await
        .map_err(|e| format!("{} {path}: {e}", n.name))?;
    if st.is_success() {
        Ok(text)
    } else {
        Err(format!("{} {path}: {st}: {}", n.name, text.trim()))
    }
}

/// [`admin_get`] read as the node's document type `T` (azlin_proto::admin_doc): an error when the
/// node does not answer or its answer is not a `T`, never a default.
pub async fn admin_doc<T: serde::de::DeserializeOwned>(
    n: &DevNode,
    path: &str,
) -> Result<T, String> {
    let text = admin_get(n, path).await?;
    serde_json::from_str(&text).map_err(|e| format!("{} {path}: {e}", n.name))
}

/// `n`'s `GET /admin/status`.
pub async fn node_status(n: &DevNode) -> Result<azlin_proto::admin_doc::NodeAdminStatus, String> {
    admin_doc(n, "/admin/status").await
}

/// A GET of `n`'s admin port (TLS, pinned to the key of its node.toml); null when it does not
/// answer.
pub async fn admin_json(n: &DevNode, path: &str) -> Value {
    let Ok(ep) = crate::ctl::ops::dev_admin(n) else {
        return Value::Null;
    };
    match ep
        .get(path)
        .timeout(Duration::from_secs(5))
        .bearer_auth(n.admin_token.expose())
        .send()
        .await
    {
        Ok(r) => r.json().await.unwrap_or(Value::Null),
        Err(_) => Value::Null,
    }
}

pub async fn admin_post(n: &DevNode, path: &str, body: Value) -> Result<String, String> {
    admin_post_with(n, path, body, Duration::from_secs(30)).await
}

/// [`admin_post`] that waits up to `timeout` for the answer (a disk rescan waits for init).
pub async fn admin_post_with(
    n: &DevNode,
    path: &str,
    body: Value,
    timeout: Duration,
) -> Result<String, String> {
    let r = crate::ctl::ops::dev_admin(n)?
        .post(path)
        .timeout(timeout)
        .bearer_auth(n.admin_token.expose())
        .json(&body)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let st = r.status();
    let text = r.text().await.unwrap_or_default();
    if st.is_success() {
        Ok(text)
    } else {
        Err(format!("{st}: {text}"))
    }
}

pub async fn set_fault(n: &DevNode, fault: Value) -> Result<(), String> {
    admin_post(n, "/admin/fault", fault).await.map(|_| ())
}

pub async fn clear_faults(dev: &DevView) {
    for n in &dev.nodes {
        let _ = set_fault(n, json!({"clear": true})).await;
    }
}

pub async fn kick_repair(dev: &DevView) -> Result<(), String> {
    for n in &dev.nodes {
        let _ = admin_post(n, "/admin/repair-now", json!({})).await;
    }
    Ok(())
}

pub fn node_pid(n: &DevNode) -> Option<u32> {
    dev::read_pid(Path::new(&n.dir), "s3d")
}

pub fn kill_node(n: &DevNode, hard: bool) {
    if let Some(pid) = node_pid(n) {
        dev::kill_pid(pid, hard);
    }
}

pub fn signal_node(n: &DevNode, sig: &str) {
    if let (Some(pid), Some(sig)) = (node_pid(n), crate::ctl::procs::Sig::parse(sig)) {
        crate::ctl::procs::signal(pid, sig);
    }
}

/// Restarts a node's process with the same arguments `dev up` used.
pub fn restart_node(dev: &DevView, n: &DevNode) -> anyhow::Result<()> {
    dev::stop(Path::new(&n.dir), "s3d");
    dev::spawn_node(&dev.dev, n)
}

pub fn stop_sqld() {
    dev::stop(&dev::state_dir(), "sqld");
}

pub fn start_sqld() -> anyhow::Result<()> {
    dev::spawn_sqld(&dev::state_dir())
}

pub fn stop_token() {
    dev::stop(&dev::state_dir(), "token");
}

pub fn start_token(dev: &DevView) -> anyhow::Result<()> {
    dev::spawn_token(&dev::state_dir(), &dev.dev)
}

/// The fault proxy's admin API (process mode: every cluster connection passes it when `dev up` ran
/// with `--fault-proxy`).
pub struct Proxy {
    pub admin: String,
    http: reqwest::Client,
}

impl Proxy {
    pub fn from_dev(dev: &DevView) -> Option<Proxy> {
        dev.dev.proxy_admin.clone().map(|admin| Proxy {
            admin,
            // its calls are short (a rule, a status): five seconds each
            http: crate::ctl::http::client(Duration::from_secs(5))
                .unwrap_or_else(|_| crate::ctl::http::shared()),
        })
    }

    pub async fn rule(&self, listen_port: u16, rule: Value) -> Result<(), String> {
        let r = self
            .http
            .post(format!("http://{}/rule/{listen_port}", self.admin))
            .json(&rule)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if r.status().is_success() {
            Ok(())
        } else {
            Err(format!("proxy rule: {}", r.status()))
        }
    }

    pub async fn clear(&self) {
        let _ = self
            .http
            .post(format!("http://{}/clear", self.admin))
            .send()
            .await;
    }

    /// Block every connection *to* this node's cluster port.
    pub async fn isolate_inbound(&self, n: &DevNode) -> Result<(), String> {
        let port = n.proxy_port.ok_or("no proxy port")?;
        self.rule(port, json!({"block": true})).await
    }
}

/// Flips one bit in the first needle of the first hot volume of a node's first disk (§16.4 "flip a bit").
pub fn corrupt_first_needle(n: &DevNode) -> anyhow::Result<String> {
    use std::io::{Read, Seek, SeekFrom, Write};
    let disk = std::fs::read_dir(&n.dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .map(|f| f.to_string_lossy().starts_with("azlin-data"))
                .unwrap_or(false)
        })
        .min()
        .ok_or_else(|| anyhow::anyhow!("no data dir"))?;
    let vol = std::fs::read_dir(disk.join("volumes"))?
        .flatten()
        .map(|e| e.path())
        .min()
        .ok_or_else(|| anyhow::anyhow!("no volume"))?;
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&vol)?;
    let mut header = [0u8; 64];
    f.read_exact(&mut header)?;
    let len = u32::from_le_bytes(header[8..12].try_into()?) as u64;
    anyhow::ensure!(len > 0, "empty needle");
    let pos = 64 + len / 2;
    f.seek(SeekFrom::Start(pos))?;
    let mut b = [0u8; 1];
    f.read_exact(&mut b)?;
    b[0] ^= 0x40;
    f.seek(SeekFrom::Start(pos))?;
    f.write_all(&b)?;
    f.sync_all()?;
    Ok(format!("{} @ {pos}", vol.display()))
}

/// Deletes a node's `meta.db` (and the raft log when `with_log`) while it is stopped.
pub fn delete_meta_db(n: &DevNode, with_log: bool) -> anyhow::Result<()> {
    let meta = Path::new(&n.dir).join("azlin-data0").join("meta");
    for f in ["meta.db", "meta.db-wal", "meta.db-shm"] {
        let _ = std::fs::remove_file(meta.join(f));
    }
    if with_log {
        for f in ["raft.db", "raft.db-wal", "raft.db-shm"] {
            let _ = std::fs::remove_file(meta.join(f));
        }
    }
    let _ = std::fs::remove_dir_all(meta.join("snapshots"));
    Ok(())
}

pub async fn trigger_snapshot(dev: &DevView) -> Result<(), String> {
    for n in &dev.nodes {
        let _ = admin_post(n, "/admin/snapshot", json!({})).await;
    }
    Ok(())
}

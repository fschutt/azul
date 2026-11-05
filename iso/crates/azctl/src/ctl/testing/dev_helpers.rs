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
        // the suites made from here name the ways this environment differs from production
        super::announce_shape(&dev);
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

    /// The current Raft leader's name, from the nodes' admin status; None while no node that
    /// answers names one of the environment's nodes.
    pub async fn leader(&self) -> Option<String> {
        for n in &self.nodes {
            let Ok(v) = node_status(n).await else {
                continue;
            };
            let Some(l) = v.leader.and_then(|l| i64::try_from(l).ok()) else {
                continue;
            };
            if let Some(ln) = self.nodes.iter().find(|x| x.id == l) {
                return Some(ln.name.clone());
            }
        }
        None
    }

    /// The current Raft leader's name, or why there is none: a scenario that targets the leader
    /// must not fall back to a guess (it used `n1`, so "kill the leader" could kill a follower).
    pub async fn need_leader(&self) -> Result<String, String> {
        self.leader()
            .await
            .ok_or_else(|| "no node names a leader of the environment".to_string())
    }

    pub fn followers(&self, leader: &str) -> Vec<String> {
        self.nodes
            .iter()
            .filter(|n| n.name != leader)
            .map(|n| n.name.clone())
            .collect()
    }
}

/// Whether the node serves S3 from placed storage (it holds a published map naming its disks);
/// an error when it does not answer.
pub async fn placed(n: &DevNode) -> Result<bool, String> {
    Ok(node_status(n).await?.store_v1.placed)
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

/// Clears every node's test faults; an error naming the nodes that kept them (a fault left set
/// skews every later check).
pub async fn clear_faults(dev: &DevView) -> Result<String, String> {
    let mut kept = Vec::new();
    for n in &dev.nodes {
        if let Err(e) = set_fault(n, json!({"clear": true})).await {
            kept.push(format!("{}: {e}", n.name));
        }
    }
    if kept.is_empty() {
        Ok(format!("{} nodes clear", dev.nodes.len()))
    } else {
        Err(kept.join("; "))
    }
}

/// Asks every node for a repair pass now: the block store's and the PG engine's. A kick, not an
/// observation: a node that does not take it is judged by what the caller waits for next.
pub async fn kick_repair(dev: &DevView) -> Result<(), String> {
    for n in &dev.nodes {
        let _ = admin_post(n, "/admin/repair-now", json!({})).await;
        let _ = admin_post(n, "/admin/pg/repair", json!({"action": "now"})).await;
    }
    Ok(())
}

pub fn node_pid(n: &DevNode) -> Option<u32> {
    dev::read_pid(Path::new(&n.dir), "s3d")
}

/// Kills node `n`'s s3d (`hard`: SIGKILL, else SIGTERM) and proves it: its pid file names a
/// running process, and that process is gone within 10 s. Without a pid file, or with a process
/// that outlives the signal, the fault did not happen and the scenario must not judge it (ARCH27
/// K13: a kill without a pid file did nothing and the scenario passed).
#[must_use = "the kill's proof is a check of its own"]
pub fn kill_node(n: &DevNode, hard: bool) -> Result<String, String> {
    let pid = node_pid(n).ok_or_else(|| format!("{}: no pid file: nothing to kill", n.name))?;
    if !dev::pid_alive(pid) {
        return Err(format!(
            "{}: pid {pid} does not run: nothing to kill",
            n.name
        ));
    }
    dev::kill_pid(pid, hard);
    let started = std::time::Instant::now();
    while dev::pid_alive(pid) {
        if started.elapsed() > Duration::from_secs(10) {
            return Err(format!(
                "{}: pid {pid} still runs 10 s after the signal",
                n.name
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(format!(
        "{}: pid {pid} gone after {} ms",
        n.name,
        started.elapsed().as_millis()
    ))
}

/// Sends `sig` (`STOP`, `CONT`, ...) to node `n`'s s3d; an error when there is no process to
/// signal or the signal is unknown (it did nothing, silently, before).
#[must_use = "a signal that reached no process is a failed step"]
pub fn signal_node(n: &DevNode, sig: &str) -> Result<String, String> {
    let pid = node_pid(n).ok_or_else(|| format!("{}: no pid file: nothing to signal", n.name))?;
    if !dev::pid_alive(pid) {
        return Err(format!("{}: pid {pid} does not run", n.name));
    }
    let s = crate::ctl::procs::Sig::parse(sig).ok_or_else(|| format!("no signal {sig}"))?;
    crate::ctl::procs::signal(pid, s);
    Ok(format!("{}: SIG{sig} to pid {pid}", n.name))
}

/// Restarts a node's process with the same arguments `dev up` used.
pub fn restart_node(dev: &DevView, n: &DevNode) -> anyhow::Result<()> {
    dev::stop(Path::new(&n.dir), "s3d");
    dev::spawn_node(&dev.dev, n)
}

/// Stops the environment's sqld and proves it: it ran, and its process is gone (a stop that
/// found nothing to stop let "Turso is down" scenarios pass with Turso up).
#[must_use = "the stop's proof is a check of its own"]
pub fn stop_sqld() -> Result<String, String> {
    stop_proved("sqld")
}

/// Stops the environment's process `what` (in its state directory) and proves it was running
/// and is gone.
fn stop_proved(what: &str) -> Result<String, String> {
    let dir = dev::state_dir();
    let pid =
        dev::read_pid(&dir, what).ok_or_else(|| format!("no {what} pid file: nothing to stop"))?;
    if !dev::pid_alive(pid) {
        return Err(format!("{what} (pid {pid}) does not run: nothing to stop"));
    }
    dev::stop(&dir, what);
    if dev::pid_alive(pid) {
        return Err(format!("{what} (pid {pid}) still runs after its stop"));
    }
    Ok(format!("{what} (pid {pid}) stopped"))
}

pub fn start_sqld() -> anyhow::Result<()> {
    dev::spawn_sqld(&dev::state_dir())
}

/// Stops the environment's token server and proves it was running and is gone.
#[must_use = "the stop's proof is a check of its own"]
pub fn stop_token() -> Result<String, String> {
    stop_proved("token")
}

pub fn start_token(dev: &DevView) -> anyhow::Result<()> {
    dev::spawn_token(&dev::state_dir(), &dev.dev)
}

/// [`start_token`] with `methods` switched on per provider in place of the stack's own.
pub fn start_token_with(dev: &DevView, methods: &[(String, String)]) -> anyhow::Result<()> {
    dev::spawn_token_with(&dev::state_dir(), &dev.dev, methods)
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
        let st = r.status();
        if st.is_success() {
            Ok(())
        } else {
            let why = r.text().await.unwrap_or_else(|e| e.to_string());
            Err(format!("proxy rule on {listen_port}: {st} {}", why.trim()))
        }
    }

    /// The proxy's routes, rules and the hits of each rule.
    pub async fn status(&self) -> Result<crate::proxy_doc::ProxyStatus, String> {
        let r = self
            .http
            .get(format!("http://{}/status", self.admin))
            .send()
            .await
            .map_err(|e| format!("the fault proxy: {e}"))?;
        r.json()
            .await
            .map_err(|e| format!("the fault proxy's status: {e}"))
    }

    /// Clears every rule; an error when the proxy did not take it (a rule left set skews every
    /// later check).
    pub async fn clear(&self) -> Result<(), String> {
        let r = self
            .http
            .post(format!("http://{}/clear", self.admin))
            .send()
            .await
            .map_err(|e| format!("the fault proxy: {e}"))?;
        if r.status().is_success() {
            Ok(())
        } else {
            Err(format!("the fault proxy's clear: {}", r.status()))
        }
    }

    /// Block every connection *to* this node's cluster port.
    pub async fn isolate_inbound(&self, n: &DevNode) -> Result<(), String> {
        let port = n.proxy_port.ok_or("no proxy port")?;
        self.rule(port, json!({"block": true})).await
    }
}

/// Flips one bit in the first needle of node `n`'s volumes whose payload holds `marker` (an
/// object the scenario wrote with it, so the needle belongs to a live object whose read must find
/// the damage); an error when no volume of the node holds it. The block store's needles keep a
/// data piece's bytes as they are, so the marker shows in the piece of a data slot.
pub fn corrupt_needle_of(n: &DevNode, marker: &[u8]) -> Result<String, String> {
    use std::io::{Read, Seek, SeekFrom, Write};
    if marker.is_empty() {
        return Err("an empty marker".into());
    }
    let disks: Vec<std::path::PathBuf> = std::fs::read_dir(&n.dir)
        .map_err(|e| format!("{}: {e}", n.dir))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|f| f.to_string_lossy().starts_with("azlin-data"))
        })
        .collect();
    for disk in disks {
        let Ok(vols) = std::fs::read_dir(disk.join("volumes")) else {
            continue;
        };
        for vol in vols.flatten().map(|e| e.path()) {
            let Ok(bytes) = std::fs::read(&vol) else {
                continue;
            };
            let Some(at) = bytes.windows(marker.len()).position(|w| w == marker) else {
                continue;
            };
            let pos = at as u64 + marker.len() as u64 / 2;
            let mut f = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&vol)
                .map_err(|e| format!("{}: {e}", vol.display()))?;
            let mut b = [0u8; 1];
            f.seek(SeekFrom::Start(pos))
                .and_then(|_| f.read_exact(&mut b))
                .map_err(|e| format!("{}: {e}", vol.display()))?;
            b[0] ^= 0x40;
            f.seek(SeekFrom::Start(pos))
                .and_then(|_| f.write_all(&b))
                .and_then(|_| f.sync_all())
                .map_err(|e| format!("{}: {e}", vol.display()))?;
            return Ok(format!("{} @ {pos}", vol.display()));
        }
    }
    Err(format!(
        "{}: no volume holds the object's bytes (its piece there is parity, or not written yet)",
        n.name
    ))
}

/// Flips one bit in the first needle of the first hot volume of a node's first disk (§16.4 "flip a bit").
#[allow(dead_code)] // the bit-flip scenario to come (§16.4)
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

/// Deletes a stopped node's `meta.db` (and its Raft log, in each of its copies, when
/// `with_log`) where `meta` (its `store_v1.meta`, read before the stop) says they are, and proves
/// it: each deleted file existed. The path was fixed at `azlin-data0/meta` and the removals were
/// `let _`: after R01 moved the group, the log's mirror survived and the scenario deleted
/// nothing it said (ARCH27 K13).
pub fn delete_meta_db(
    meta: &azlin_proto::admin_doc::MetaFiles,
    with_log: bool,
) -> Result<String, String> {
    let primary = Path::new(&meta.primary);
    let mut gone = Vec::new();
    let remove = |p: std::path::PathBuf, must: bool, gone: &mut Vec<String>| {
        match std::fs::remove_file(&p) {
            Ok(()) => {
                gone.push(p.display().to_string());
                Ok(())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !must => Ok(()),
            Err(e) => Err(format!("{}: {e}", p.display())),
        }
    };
    remove(primary.join("meta.db"), true, &mut gone)?;
    for f in ["meta.db-wal", "meta.db-shm"] {
        remove(primary.join(f), false, &mut gone)?;
    }
    if with_log {
        // every copy of the log: the primary's and the mirror's (R01)
        for c in &meta.copies {
            let p = Path::new(&c.path);
            remove(p.to_path_buf(), true, &mut gone)?;
            for suffix in ["-wal", "-shm"] {
                remove(
                    std::path::PathBuf::from(format!("{}{suffix}", p.display())),
                    false,
                    &mut gone,
                )?;
            }
        }
        if meta.copies.is_empty() {
            return Err("the node lists no copy of its Raft log to delete".into());
        }
    }
    for dir in std::iter::once(primary.to_path_buf())
        .chain(meta.mirror.as_deref().map(std::path::PathBuf::from))
    {
        let snaps = dir.join("snapshots");
        if snaps.exists() {
            std::fs::remove_dir_all(&snaps).map_err(|e| format!("{}: {e}", snaps.display()))?;
            gone.push(snaps.display().to_string());
        }
    }
    Ok(format!("deleted {}", gone.join(", ")))
}

/// A Raft snapshot on every node; an error naming the nodes that did not take one.
pub async fn trigger_snapshot(dev: &DevView) -> Result<String, String> {
    let mut refused = Vec::new();
    for n in &dev.nodes {
        if let Err(e) = admin_post(n, "/admin/snapshot", json!({})).await {
            refused.push(format!("{}: {e}", n.name));
        }
    }
    if refused.is_empty() {
        Ok(format!("{} snapshots", dev.nodes.len()))
    } else {
        Err(refused.join("; "))
    }
}

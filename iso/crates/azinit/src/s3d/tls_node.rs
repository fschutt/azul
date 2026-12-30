//! The node's own TLS certificate. The first boot that has names makes a P-384 key on the first
//! data disk (`tls/node-key.pem`, 0600); the key never leaves that disk. From then on the node
//! keeps a CSR for its names in `tls_requests`, signed with its node key. The token server's cron
//! orders the certificate; the node reads it back from `tls_node_certs` and serves it
//! ([`super::tls::BlockCert::install_own`]) once it passes the same check as the shared
//! certificate. A row for another key, other names or an older certificate changes nothing.
//!
//! The names come from the signed rows ([`azlin_proto::acme::node::node_names`]): while the signed
//! `tls_domains` is unset nothing is published and the shared certificate serves alone. A new key
//! is made only when the file holds none (a new disk, or a node from before 2026-12-22, whose key
//! was P-256): the next request carries it. The P-256 key stays in the file and its certificate is
//! served until the new one is there.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use azlin_proto::acme::csr::Csr;
use azlin_proto::acme::node::{node_names, parse_domains, NodeCert, TlsRequest, TLS_DOMAINS_KEY};
use azlin_proto::args;
use azlin_proto::control::{ControlSnapshot, Node as NodeRow};

use super::Node;
use crate::util::{now, safe_fs};

/// Where the key lives, under the node's state home (beside its metadata, `s3d::state_home`).
pub const KEY_FILE: &str = "tls/node-key.pem";
/// The longest key file read (a P-384 PKCS#8 PEM is about 310 bytes).
pub const MAX_KEY_BYTES: azlin_proto::units::ByteSize =
    azlin_proto::units::ByteSize::new(16 * 1024);
/// How often the node looks for its certificate (the token server's cron ticks every 5 minutes).
pub const FETCH_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(300);
/// An unchanged request is written again after this long, so a row deleted in Turso comes back.
pub const REPUBLISH_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(86_400);
/// The longest chain taken from Turso.
pub const MAX_CHAIN_BYTES: azlin_proto::units::ByteSize =
    azlin_proto::units::ByteSize::new(64 * 1024);

/// The key file under the node's state home `data_dir`.
pub fn key_path(data_dir: &Path) -> PathBuf {
    data_dir.join(KEY_FILE)
}

/// The node's keys, as the key file holds them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeKeys {
    /// The P-384 key (PKCS#8 PEM) every request carries.
    pub key: String,
    /// The P-256 key a node made before 2026-12-22: its certificate is served until the one for
    /// `key` is there, then it is dropped from the file ([`forget_before`]).
    pub before: Option<String>,
}

/// The `PRIVATE KEY` blocks of `text`, each as a PEM of its own.
fn key_blocks(text: &str) -> Vec<String> {
    azlin_proto::der::pem_blocks(text, "PRIVATE KEY")
        .unwrap_or_default()
        .iter()
        .map(|der| azlin_proto::der::pem("PRIVATE KEY", der))
        .collect()
}

/// Writes the key file: `key` first, so that a reader of one key finds the newer one.
fn write_keys(path: &Path, keys: &NodeKeys) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let text = format!("{}{}", keys.key, keys.before.as_deref().unwrap_or(""));
    crate::util::durable::DurableFile::secret(path)
        .replace(text.as_bytes())
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// The node's keys from `path`. The P-384 key is made and written (0600) when the file is missing
/// or holds none; `true` when it was made now. A P-256 key in the file stays beside it. A file
/// that cannot be read for another reason is an error: the key is not replaced behind the
/// operator's back.
pub fn load_or_make_key(path: &Path) -> Result<(NodeKeys, bool), String> {
    let mut before = None;
    match safe_fs::read_regular_string(path, MAX_KEY_BYTES.get()) {
        Ok(text) => {
            let on = |pem: &String, alg: &'static rcgen::SignatureAlgorithm| {
                rcgen::KeyPair::from_pkcs8_pem_and_sign_algo(pem, alg).is_ok()
            };
            let blocks = key_blocks(&text);
            before = blocks
                .iter()
                .find(|b| on(b, &rcgen::PKCS_ECDSA_P256_SHA256))
                .cloned();
            let p384 = |b: &&String| on(b, &rcgen::PKCS_ECDSA_P384_SHA384);
            if let Some(key) = blocks.iter().find(p384).cloned() {
                return Ok((NodeKeys { key, before }, false));
            }
            log::warn!(target: "azlin::tls", "{}: holds no P-384 key; a new one is made", path.display());
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{}: {e}", path.display())),
    }
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P384_SHA384)
        .map_err(|e| format!("a P-384 key: {e}"))?
        .serialize_pem();
    let keys = NodeKeys { key, before };
    write_keys(path, &keys)?;
    Ok((keys, true))
}

/// Drops the earlier key from the file: the certificate for the P-384 key is served.
pub fn forget_before(path: &Path, keys: &NodeKeys) -> Result<NodeKeys, String> {
    let kept = NodeKeys {
        key: keys.key.clone(),
        before: None,
    };
    write_keys(path, &kept)?;
    Ok(kept)
}

/// A CSR (PEM) for `names`, signed with the key `key_pem`: the names as SANs, no subject (Let's
/// Encrypt wants only SANs).
pub fn csr_for(key_pem: &str, names: &[String]) -> Result<String, String> {
    let key = rcgen::KeyPair::from_pem(key_pem).map_err(|e| format!("the node's key: {e}"))?;
    let mut params = rcgen::CertificateParams::new(names.to_vec()).map_err(|e| e.to_string())?;
    params.distinguished_name = rcgen::DistinguishedName::new();
    params
        .serialize_request(&key)
        .and_then(|c| c.pem())
        .map_err(|e| format!("the CSR: {e}"))
}

/// The key of `keys` a certificate row belongs to: the one whose public key hashes to
/// `row_sha256`, the newer one first.
pub fn key_of_row<'a>(keys: &'a NodeKeys, names: &[String], row_sha256: &str) -> Option<&'a str> {
    let hash = |pem: &str| {
        let csr = csr_for(pem, names).and_then(|c| Csr::from_pem(&c)).ok()?;
        Some(csr.key_sha256())
    };
    [Some(keys.key.as_str()), keys.before.as_deref()]
        .into_iter()
        .flatten()
        .find(|pem| hash(pem).as_deref() == Some(row_sha256))
}

/// The names this node's certificate covers now: its own and its block's in every domain of the
/// signed `tls_domains`, from the verified snapshot. Empty before its own row, and while
/// `tls_domains` is unset.
pub fn names_from(snap: &ControlSnapshot, me: Option<&NodeRow>) -> Vec<String> {
    let Some(me) = me else {
        return Vec::new();
    };
    let domains = snap
        .node_config
        .get(TLS_DOMAINS_KEY)
        .map(|v| parse_domains(v.as_str()))
        .unwrap_or_default();
    let block = snap
        .block
        .as_ref()
        .filter(|b| b.id == me.block_id)
        .map(|b| b.name.as_str());
    node_names(&me.name, block, &domains)
}

/// The request the node wrote last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    pub key_sha256: String,
    pub names: Vec<String>,
    pub at: i64,
}

/// Whether the request must be written: the first time, for a new key or new names, or a day
/// after the last write.
pub fn needs_publish(
    last: Option<&Published>,
    key_sha256: &str,
    names: &[String],
    now: i64,
) -> bool {
    match last {
        None => true,
        Some(p) => {
            p.key_sha256 != key_sha256
                || p.names != names
                || now.saturating_sub(p.at) >= REPUBLISH_SECS.to_i64()
        }
    }
}

/// How often a node that serves its own certificate looks for a renewed one: [`FETCH_SECS`], and
/// 10 s in a dev build, whose chaos runs wait a minute for a renewal to be served (CHAOSBLOCK28
/// tls-renewal: the renewed certificate was in Turso, the node looked again 5 minutes later). The
/// value is the node's [`super::Intervals`] entry `tls_fetch`.
pub fn fetch_every(intervals: &super::Intervals) -> i64 {
    azlin_proto::units::Secs::new(intervals.tls_fetch).to_i64()
}

/// Whether to look for the certificate now: at the first poll, at every poll while the node has
/// no certificate of its own, else `every` so many seconds ([`fetch_every`]).
pub fn fetch_due(every: i64, fetched_at: Option<i64>, has_own: bool, now: i64) -> bool {
    match fetched_at {
        None => true,
        Some(_) if !has_own => true,
        Some(f) => now.saturating_sub(f) >= every,
    }
}

/// The node's request row, written.
async fn publish(node: &Node, csr_pem: &str, names: &[String], at: i64) -> Result<(), String> {
    let req = TlsRequest::sign(&node.store_keys, node.control.node_id, csr_pem, names, at)?;
    let c = node
        .control
        .client()
        .ok_or_else(|| "no control plane".to_string())?;
    let st = req.upsert();
    c.execute(&st.sql, st.args)
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// The node's `tls_node_certs` row, if any (a chain over [`MAX_CHAIN_BYTES`] is no row).
async fn fetch(node: &Node) -> Result<Option<NodeCert>, String> {
    let c = node
        .control
        .client()
        .ok_or_else(|| "no control plane".to_string())?;
    let rows = c
        .query(
            "select * from tls_node_certs where node_id = ?",
            args![node.control.node_id],
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(rows
        .first()
        .map(|r| NodeCert {
            node_id: r.i64("node_id"),
            cert_pem: r.str("cert_pem"),
            key_sha256: r.str("key_sha256"),
            names: r.str("names"),
            not_before: r.i64("not_before"),
            not_after: r.i64("not_after"),
            updated_at: r.i64("updated_at"),
        })
        .filter(|c| c.cert_pem.len() <= MAX_CHAIN_BYTES.to_usize()))
}

/// Logs `what` once until something else happens: a failure that repeats every poll is one line.
fn say_once(last: &mut String, what: String) {
    if *last != what {
        log::warn!(target: "azlin::tls", "{what}");
        *last = what;
    }
}

/// The node's own certificate (module docs), every control poll. It runs with and without `[tls]
/// enabled`: a node gets its certificate before the switch is turned on, and `/admin/status`
/// shows it either way.
pub async fn run(node: Arc<Node>) {
    let path = node.home.file(super::state::StateFile::TlsKey);
    let roots = super::tls::roots(&node.cfg.tls.extra_roots);
    let mut keys: Option<NodeKeys> = None;
    let mut csr: Option<(Vec<String>, String, String)> = None;
    let mut published: Option<Published> = None;
    let mut fetched_at: Option<i64> = None;
    let mut said = String::new();
    loop {
        tokio::time::sleep(node.control.poll_interval).await;
        let st = node.control.get();
        let names = names_from(&st.snap, st.my_node.as_ref());
        if names.is_empty() {
            continue;
        }
        let t = now();
        let held = match keys.clone() {
            Some(k) => k,
            None => {
                let p = path.clone();
                match tokio::task::spawn_blocking(move || load_or_make_key(&p)).await {
                    Ok(Ok((held, made))) => {
                        if made {
                            log::warn!(target: "azlin::tls", "made this node's TLS key in {}", path.display());
                        }
                        keys = Some(held.clone());
                        held
                    }
                    Ok(Err(e)) => {
                        say_once(&mut said, format!("the node's TLS key: {e}"));
                        continue;
                    }
                    Err(e) => {
                        log::error!(target: "azlin::tls", "the node's TLS key: the task failed: {e}");
                        continue;
                    }
                }
            }
        };
        // the CSR for the names of now, with its key's hash (what tls_node_certs names)
        let cached = csr
            .as_ref()
            .filter(|(n, _, _)| *n == names)
            .map(|(_, pem, sha)| (pem.clone(), sha.clone()));
        let (csr_pem, key_sha256) = match cached {
            Some(made) => made,
            None => match csr_for(&held.key, &names).and_then(|pem| {
                let sha = Csr::from_pem(&pem)?.key_sha256();
                Ok((pem, sha))
            }) {
                Ok((pem, sha)) => {
                    csr = Some((names.clone(), pem.clone(), sha.clone()));
                    (pem, sha)
                }
                Err(e) => {
                    say_once(&mut said, format!("the node's CSR: {e}"));
                    continue;
                }
            },
        };
        if needs_publish(published.as_ref(), &key_sha256, &names, t) {
            match publish(&node, &csr_pem, &names, t).await {
                Ok(()) => {
                    log::info!(target: "azlin::tls", "asked for a certificate for {}", names.join(", "));
                    published = Some(Published {
                        key_sha256: key_sha256.clone(),
                        names: names.clone(),
                        at: t,
                    });
                    said.clear();
                }
                Err(e) => say_once(&mut said, format!("tls_requests not written: {e}")),
            }
        }
        if !fetch_due(
            fetch_every(&node.intervals()),
            fetched_at,
            node.tls.own().is_some(),
            t,
        ) {
            continue;
        }
        fetched_at = Some(t);
        match fetch(&node).await {
            // a row for other names or a key this node does not hold: the request of now is being
            // ordered. The key from before still serves its certificate until then.
            Ok(Some(row)) if row.names == names.join(",") => {
                let Some(pem) = key_of_row(&held, &names, &row.key_sha256) else {
                    continue;
                };
                let newer = pem == held.key;
                match node
                    .tls
                    .install_own(&row.cert_pem, pem.as_bytes(), &names, &roots, t)
                {
                    Ok(true) => {
                        let until = azlin_proto::time::rfc3339(row.not_after);
                        log::warn!(target: "azlin::tls", "serving this node's own certificate for {} until {until}", names.join(", "));
                        if newer && held.before.is_some() {
                            let (p, h) = (path.clone(), held.clone());
                            match tokio::task::spawn_blocking(move || forget_before(&p, &h)).await {
                                Ok(Ok(kept)) => keys = Some(kept),
                                Ok(Err(e)) => {
                                    log::warn!(target: "azlin::tls", "the earlier TLS key stays in its file: {e}")
                                }
                                Err(e) => {
                                    log::error!(target: "azlin::tls", "the earlier TLS key: the task failed: {e}")
                                }
                            }
                        }
                    }
                    Ok(false) => {}
                    Err(e) => {
                        log::error!(target: "azlin::tls", "this node's certificate in tls_node_certs is refused: {e}")
                    }
                }
            }
            Ok(_) => {}
            Err(e) => say_once(&mut said, format!("tls_node_certs not read: {e}")),
        }
    }
}

#[cfg(test)]
#[path = "tls_node_tests.rs"]
mod tests;

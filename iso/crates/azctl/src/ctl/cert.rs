//! `azctl cert issue|renew|status|import|retire-shared` (D13, §7.1, §4.9 "Public TLS cert"): the
//! environment's shared wildcard certificate (`*.<domain>` and `<domain>`), from Let's Encrypt
//! over ACME DNS-01 at Cloudflare ([`super::acme`]), or brought along (`import`, e.g. from
//! certbot). It goes into `tls_certs` once per block, its key sealed to that block (§4.7); the
//! nodes serve it from their next poll on. Renewal is due after two thirds of the certificate's
//! life.
//!
//! Every node also gets its own certificate for its own key, renewed by the token server's cron
//! (`azctl cert setup` switches that on). `cert status` shows both; once every node has its own,
//! `cert retire-shared` deletes the shared rows, and with them the last TLS private key in Turso.

use std::path::Path;

use azlin_proto::args;
use azlin_proto::control::{Block, Node};
use azlin_proto::hrana::Stmt;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::CertificateDer;
use serde::Serialize;
use serde_json::json;

use super::acme;
use super::config::{secret_name, CtlConfig};
use super::control::Ctl;
use super::keychain;
use super::out::{self, Action, Progress};
use super::providers::Api;
use super::secrets;
use super::signed::Signed;
use azinit::util::now;

/// The names the environment's certificate covers: the wildcard for every block and node name
/// (`b1.<domain>`, `n1.<domain>`) and the domain itself.
pub fn cert_names(domain: &str) -> Vec<String> {
    vec![format!("*.{domain}"), domain.to_string()]
}

/// What signs certificate rows (RCONTROL17 RC25): the keychain's token-master generation, the
/// time, and the version every row has now (`(block id, domain)`, "" for `tls_certs`), so a row
/// is written at `max(now, stored + 1)` and a node refuses an older one put back.
#[derive(Debug, Clone)]
pub struct CertSigner {
    pub master: azlin_proto::master::MasterKey,
    pub now: i64,
    pub versions: std::collections::BTreeMap<(i64, String), i64>,
}

impl CertSigner {
    /// The version the next row of `block_id` (and `domain`, "" for the block's own) is signed at.
    pub fn next(&self, block_id: i64, domain: &str) -> i64 {
        let stored = self
            .versions
            .get(&(block_id, domain.to_string()))
            .copied()
            .unwrap_or(0);
        self.now.max(stored.saturating_add(1))
    }

    /// The keychain's master and the versions Turso holds now.
    pub async fn read(ctl: &Ctl) -> anyhow::Result<CertSigner> {
        let master = ctl.token_master()?;
        let mut versions = std::collections::BTreeMap::new();
        for r in ctl
            .client
            .query("select block_id, version from tls_certs", vec![])
            .await?
            .iter()
        {
            versions.insert((r.i64("block_id"), String::new()), r.i64("version"));
        }
        for r in ctl
            .client
            .query(
                "select block_id, domain, version from tls_domain_certs",
                vec![],
            )
            .await?
            .iter()
        {
            versions.insert((r.i64("block_id"), r.str("domain")), r.i64("version"));
        }
        Ok(CertSigner {
            master,
            now: now(),
            versions,
        })
    }
}

/// One `tls_certs` row per block: the chain as it is, the key (PEM) sealed to that block's
/// `box_pubkey`, signed at the block's next version (RC25).
pub fn seal_rows(
    signer: &CertSigner,
    blocks: &[Signed<Block>],
    chain_pem: &str,
    key_pem: &str,
    not_after: i64,
) -> anyhow::Result<Vec<Stmt>> {
    blocks
        .iter()
        .map(|b| {
            let sealed = azlin_proto::keys::seal_to_b64(&b.box_pubkey, key_pem.as_bytes())?;
            Ok(azlin_proto::rowsig::tls_cert_upsert(
                &signer.master,
                b.id,
                chain_pem,
                &sealed,
                not_after,
                signer.next(b.id, ""),
            ))
        })
        .collect()
}

/// One certificate's rows in one transaction (no block keeps the old one while another has the new
/// one), tried three times.
async fn store_rows(ctl: &Ctl, stmts: &[Stmt]) -> anyhow::Result<()> {
    let mut last = None;
    for attempt in 0..3u64 {
        if attempt > 0 {
            tokio::time::sleep(std::time::Duration::from_secs(attempt)).await;
        }
        match ctl.client.transaction(stmts).await {
            Ok(_) => return Ok(()),
            Err(e) => last = Some(e),
        }
    }
    Err(match last {
        Some(e) => anyhow::Error::from(e),
        None => anyhow::anyhow!("tls_certs: not written"),
    })
}

/// An issued certificate Turso did not take, kept under `dir` (`<config>/certs`) for `cert
/// import`: the chain and its key, both 0600; the paths.
pub fn keep_issued(
    dir: &Path,
    domain: &str,
    not_after: i64,
    chain_pem: &str,
    key_pem: &str,
) -> anyhow::Result<(std::path::PathBuf, std::path::PathBuf)> {
    let stem = format!("{domain}-{}", azlin_proto::time::ymd(not_after));
    let cert = dir.join(format!("{stem}.pem"));
    let key = dir.join(format!("{stem}.key.pem"));
    super::config::write_private(&cert, chain_pem.as_bytes())?;
    super::config::write_private(&key, key_pem.as_bytes())?;
    Ok((cert, key))
}

/// An issued certificate's rows: the certificate exists now (at most 5 a week for the same names),
/// so it reaches Turso whole ([`store_rows`]) or it is kept for `cert import` ([`keep_issued`])
/// and the error says where.
async fn store_issued(
    ctl: &Ctl,
    stmts: &[Stmt],
    names: &[String],
    domain: &str,
    issued: &acme::Issued,
) -> anyhow::Result<()> {
    match store_rows(ctl, stmts).await {
        Ok(()) => Ok(()),
        Err(e) => store_issued_failed(e, names, domain, issued),
    }
}

/// [`store_issued`]'s failure: the issued certificate kept for `cert import`, the error says
/// where (a signer that cannot be read ends here too).
fn store_issued_failed<T>(
    e: anyhow::Error,
    names: &[String],
    domain: &str,
    issued: &acme::Issued,
) -> anyhow::Result<T> {
    let until = azlin_proto::time::rfc3339(issued.not_after);
    let mut p = Progress::new();
    p.did(format!(
        "Let's Encrypt issued the certificate for {} (valid until {until})",
        names.join(", ")
    ));
    let dir = super::config::config_dir().join("certs");
    match keep_issued(
        &dir,
        domain,
        issued.not_after,
        &issued.chain_pem,
        issued.key_pem.expose(),
    ) {
        Ok((cert, key)) => {
            p.did(format!(
                "kept it in {} and {} (0600): Turso did not take it; delete both once imported",
                cert.display(),
                key.display()
            ));
            p.next(import_command(&cert, &key));
        }
        Err(k) => p.did(format!("could not keep it either ({k:#}): it is lost")),
    }
    Err(p.fail(e))
}

/// The command that puts a kept certificate where an issued one goes.
pub fn import_command(cert: &Path, key: &Path) -> String {
    format!(
        "azctl cert import --cert {} --key {} --yes",
        cert.display(),
        key.display()
    )
}

/// One `tls_domain_certs` row per block for an extra domain's certificate (D36: the failover
/// domain's, picked by SNI on the nodes), the key sealed to each block like [`seal_rows`] and
/// signed at its next version, the domain signed too (RC25).
pub fn seal_domain_rows(
    signer: &CertSigner,
    blocks: &[Signed<Block>],
    domain: &str,
    chain_pem: &str,
    key_pem: &str,
    not_after: i64,
) -> anyhow::Result<Vec<Stmt>> {
    blocks
        .iter()
        .map(|b| {
            let sealed = azlin_proto::keys::seal_to_b64(&b.box_pubkey, key_pem.as_bytes())?;
            Ok(azlin_proto::rowsig::tls_domain_cert_upsert(
                &signer.master,
                b.id,
                domain,
                chain_pem,
                &sealed,
                not_after,
                signer.next(b.id, domain),
            ))
        })
        .collect()
}

/// What `cert status` shows for one block.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CertState {
    pub block: String,
    /// None: the block has no certificate.
    pub not_before: Option<i64>,
    pub not_after: Option<i64>,
    pub days_left: Option<i64>,
    /// Two thirds of its life are over (or there is none): `cert renew` issues.
    pub due: bool,
    /// Every node of the block serves its own certificate for these names: the shared one is not
    /// needed, and a missing or old one is not due.
    pub own: bool,
}

/// The first certificate of a PEM chain, DER.
fn first_der(pem: &str) -> Option<Vec<u8>> {
    let first = CertificateDer::pem_slice_iter(pem.as_bytes()).next()?;
    first.ok().map(|c| c.to_vec())
}

/// The state of every block's certificate at `now` (`rows`: block id -> chain PEM; `own`: the
/// blocks [`served_by_own`] found).
pub fn states(
    blocks: &[Signed<Block>],
    rows: &[(i64, String)],
    own: &[i64],
    now: i64,
) -> Vec<CertState> {
    blocks
        .iter()
        .map(|b| {
            let own = own.contains(&b.id);
            let validity = rows
                .iter()
                .find(|(id, _)| *id == b.id)
                .and_then(|(_, pem)| first_der(pem))
                .and_then(|der| azinit::s3d::tls::validity(&der));
            match validity {
                Some((nb, na)) => CertState {
                    block: b.name.clone(),
                    not_before: Some(nb),
                    not_after: Some(na),
                    days_left: Some((na - now).div_euclid(86_400)),
                    due: !own && acme::renewal_due(nb, na, azlin_proto::units::UnixSecs::new(now)),
                    own,
                },
                None => CertState {
                    block: b.name.clone(),
                    not_before: None,
                    not_after: None,
                    days_left: None,
                    due: !own,
                    own,
                },
            }
        })
        .collect()
}

/// `cert renew` for a block without a certificate while another block's is still fresh: the source
/// (the fresh one ending last) and the blocks that get it, by index into `st` - no new order, so a
/// new block costs none of Let's Encrypt's five certificates a week.
pub fn spread_plan(st: &[CertState]) -> Option<(usize, Vec<usize>)> {
    let (source, _) = st
        .iter()
        .enumerate()
        .filter(|(_, s)| s.not_after.is_some() && !s.due && !s.own)
        .max_by_key(|(_, s)| s.not_after)?;
    let targets: Vec<usize> = st
        .iter()
        .enumerate()
        .filter(|(_, s)| s.not_after.is_none() && s.due)
        .map(|(i, _)| i)
        .collect();
    (!targets.is_empty()).then_some((source, targets))
}

/// The source block's row for `targets`: its key unsealed with the source block's box secret (the
/// keychain's), sealed to each target.
pub fn reseal_rows(
    signer: &CertSigner,
    chain_pem: &str,
    key_sealed: &str,
    source_key: &azlin_proto::keys::BoxKey,
    not_after: i64,
    targets: &[Signed<Block>],
) -> anyhow::Result<Vec<Stmt>> {
    let key = source_key
        .unseal_b64(key_sealed)
        .map_err(|e| anyhow::anyhow!("the source block's key does not open its row: {e}"))?;
    let key_pem = String::from_utf8(key)?;
    seal_rows(signer, targets, chain_pem, &key_pem, not_after)
}

/// Every block with its `tls_certs` chain (none: no row).
async fn current(ctl: &Ctl) -> anyhow::Result<(Vec<Signed<Block>>, Vec<(i64, String)>)> {
    let blocks = ctl.blocks().await?;
    let rows = ctl
        .rows("select block_id, cert_pem from tls_certs", vec![])
        .await?
        .into_iter()
        .filter_map(|r| {
            let id = r.get("block_id")?.parse().ok()?;
            Some((id, r.get("cert_pem")?.clone()))
        })
        .collect();
    Ok((blocks, rows))
}

/// Whether `e` says the database lacks a table or a column: its schema is behind the code. The
/// database layer classifies the statement ([`azlin_proto::hrana::StmtKind`]); the English is not
/// searched (REVIEW28 X-AR3-NA3).
fn is_schema_gap(e: &anyhow::Error) -> bool {
    e.downcast_ref::<azlin_proto::hrana::HranaError>()
        .is_some_and(azlin_proto::hrana::HranaError::is_schema_gap)
}

/// Every block's `tls_domain_certs` chain for `domain` (none: no row; a database before the
/// table: none at all).
async fn current_domain(ctl: &Ctl, domain: &str) -> anyhow::Result<Vec<(i64, String)>> {
    let rows = match ctl
        .rows(
            "select block_id, cert_pem from tls_domain_certs where domain = ?",
            args![domain],
        )
        .await
    {
        Ok(rows) => rows,
        Err(e) if is_schema_gap(&e) => {
            say!("tls_domain_certs does not exist yet: `azctl schema apply`");
            Vec::new()
        }
        Err(e) => return Err(e),
    };
    Ok(rows
        .into_iter()
        .filter_map(|r| {
            let id = r.get("block_id")?.parse().ok()?;
            Some((id, r.get("cert_pem")?.clone()))
        })
        .collect())
}

/// Every block's certificate for the extra domain `domain` (`tls_domain_certs`) at `now`.
pub async fn domain_states(ctl: &Ctl, domain: &str) -> anyhow::Result<Vec<CertState>> {
    let blocks = ctl.blocks().await?;
    let rows = current_domain(ctl, domain).await?;
    Ok(states(&blocks, &rows, &served(ctl, domain).await?, now()))
}

/// `cert status`.
#[derive(Debug, Clone, Serialize)]
pub struct StatusDoc {
    pub domain: String,
    pub names: Vec<String>,
    pub blocks: Vec<CertState>,
    /// The failover domain's certificate (D36), when its zone is configured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failover: Option<DomainStatus>,
    /// The daily renewal job of this computer (`cert schedule`); none without a HOME.
    pub schedule: Option<ScheduleState>,
    /// Every node's own certificate and its renewal by the token server.
    pub nodes: Vec<NodeCertState>,
}

/// One node's own certificate in `cert status`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct NodeCertState {
    pub node: String,
    /// The node's block.
    pub block_id: i64,
    /// None: the node has no certificate of its own yet (the shared one serves).
    pub not_after: Option<i64>,
    pub days_left: Option<i64>,
    /// Its renewal order's phase (`acme_orders`); none without one.
    pub phase: Option<String>,
    /// The order failed, or the CA or the DNS API has not answered for half an hour.
    pub failing: bool,
    /// Why the order failed, in the CA's words.
    pub error: Option<String>,
}

/// Each node's own certificate (`certs`: node id and `not_after`) and its renewal (`orders`:
/// node id, phase, transient attempts, error) at `now`.
pub fn node_states(
    nodes: &[Signed<Node>],
    certs: &[(i64, i64)],
    orders: &[(i64, String, i64, Option<String>)],
    now: i64,
) -> Vec<NodeCertState> {
    nodes
        .iter()
        .map(|n| {
            let not_after = certs.iter().find(|(id, _)| *id == n.id).map(|(_, na)| *na);
            let order = orders.iter().find(|(id, ..)| *id == n.id);
            NodeCertState {
                node: n.name.clone(),
                block_id: n.block_id,
                not_after,
                days_left: not_after.map(|na| na.saturating_sub(now).div_euclid(86_400)),
                phase: order.map(|o| o.1.clone()),
                failing: order.is_some_and(|o| {
                    o.1 == "failed" || o.2 >= azlin_proto::alerts::RENEWAL_FAILING_ATTEMPTS
                }),
                error: order.and_then(|o| o.3.clone()),
            }
        })
        .collect()
}

/// `cert status`'s lines for the nodes' own certificates.
pub fn node_lines(nodes: &[NodeCertState]) -> String {
    let mut out = String::new();
    for n in nodes {
        let cert = match (n.not_after, n.days_left) {
            (Some(na), Some(days)) => format!(
                "own certificate until {} ({days} days)",
                azlin_proto::time::rfc3339(na)
            ),
            _ => "no own certificate yet (the shared one serves)".to_string(),
        };
        let renewal = match (&n.phase, n.failing) {
            (_, true) => format!(
                ", renewal failing: {}",
                n.error
                    .as_deref()
                    .unwrap_or("the CA or the DNS API does not answer")
            ),
            (Some(p), false) if p != "done" => format!(", renewal at {p}"),
            _ => String::new(),
        };
        out.push_str(&format!("  {:<8} {cert}{renewal}\n", n.node));
    }
    out
}

/// Why the shared certificate cannot go yet: per node without its own for two more weeks, or
/// whose renewal fails. Empty: every node serves its own.
pub fn retire_blockers(nodes: &[NodeCertState], now: i64) -> Vec<String> {
    if nodes.is_empty() {
        return vec!["no node in Turso: nothing shows the own certificates work".to_string()];
    }
    nodes
        .iter()
        .filter_map(|n| {
            let why = node_blockers(n, now);
            (!why.is_empty()).then(|| format!("{}: {}", n.node, why.join(", ")))
        })
        .collect()
}

/// Why one node still needs the shared certificate at `now`; empty: it serves its own.
fn node_blockers(n: &NodeCertState, now: i64) -> Vec<String> {
    let mut why = Vec::new();
    match n.not_after {
        None => why.push("no own certificate".to_string()),
        Some(na) if na.saturating_sub(now) < azlin_proto::alerts::CERT_WARN_SECS.to_i64() => {
            why.push("its own certificate ends within 14 days".to_string())
        }
        Some(_) => {}
    }
    if n.failing {
        why.push("its renewal fails".to_string());
    }
    why
}

/// The blocks whose every node serves its own certificate for `domain` at `now` (valid for two
/// weeks more, its renewal not failing): `own_domains` is what the nodes get certificates in.
pub fn served_by_own(
    nodes: &[NodeCertState],
    own_domains: &[String],
    domain: &str,
    now: i64,
) -> Vec<i64> {
    if !own_domains.iter().any(|d| d == domain) {
        return Vec::new();
    }
    let mut blocks: Vec<i64> = nodes.iter().map(|n| n.block_id).collect();
    blocks.sort_unstable();
    blocks.dedup();
    blocks.retain(|b| {
        nodes
            .iter()
            .filter(|n| n.block_id == *b)
            .all(|n| node_blockers(n, now).is_empty())
    });
    blocks
}

/// The domains the nodes get their own certificates in (the signed `node_config` key
/// `tls_domains` that `cert setup` sets); none before it.
async fn own_domains(ctl: &Ctl) -> anyhow::Result<Vec<String>> {
    use azlin_proto::acme::node::{parse_domains, TLS_DOMAINS_KEY};
    match ctl
        .client
        .query(
            "select value from node_config where key = ?",
            args![TLS_DOMAINS_KEY],
        )
        .await
    {
        Ok(rows) => Ok(rows
            .first()
            .map(|r| parse_domains(&r.str("value")))
            .unwrap_or_default()),
        Err(e) if e.is_schema_gap() => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

/// The blocks whose nodes all serve their own certificate for `domain` now.
async fn served(ctl: &Ctl, domain: &str) -> anyhow::Result<Vec<i64>> {
    let nodes = current_nodes(ctl).await?;
    let own = own_domains(ctl).await?;
    Ok(served_by_own(&nodes, &own, domain, now()))
}

/// The nodes' own certificates and orders as Turso holds them now.
pub async fn current_nodes(ctl: &Ctl) -> anyhow::Result<Vec<NodeCertState>> {
    let nodes = ctl.nodes(None).await?;
    let missing = azlin_proto::hrana::HranaError::is_schema_gap;
    let certs: Vec<(i64, i64)> = match ctl
        .client
        .query("select node_id, not_after from tls_node_certs", vec![])
        .await
    {
        Ok(rows) => rows
            .iter()
            .map(|r| (r.i64("node_id"), r.i64("not_after")))
            .collect(),
        Err(e) if missing(&e) => Vec::new(),
        Err(e) => return Err(e.into()),
    };
    let orders: Vec<(i64, String, i64, Option<String>)> = match ctl
        .client
        .query(
            "select node_id, phase, attempts, error from acme_orders",
            vec![],
        )
        .await
    {
        Ok(rows) => rows
            .iter()
            .map(|r| {
                (
                    r.i64("node_id"),
                    r.str("phase"),
                    r.i64("attempts"),
                    r.opt_str("error"),
                )
            })
            .collect(),
        Err(e) if missing(&e) => Vec::new(),
        Err(e) => return Err(e.into()),
    };
    Ok(node_states(&nodes, &certs, &orders, now()))
}

/// `azctl cert retire-shared`: the last step of the move to per-node certificates. Once every
/// node has its own (two more weeks of it, its renewal not failing), the shared rows go
/// (`tls_certs`, `tls_domain_certs`) and with them the sealed private keys. Nodes serve their own
/// certificate for every name they have; the next shared one would come only from `cert issue`.
pub async fn retire_shared(ctl: &Ctl, dry_run: bool) -> anyhow::Result<Action> {
    let nodes = current_nodes(ctl).await?;
    let blockers = retire_blockers(&nodes, now());
    let mut a = Action::new(
        "cert retire-shared",
        dry_run,
        "Delete the shared certificate rows: every node serves its own",
    );
    a.steps.push(format!(
        "check every node's own certificate ({} node(s)): valid for 14 more days, its renewal not failing",
        nodes.len()
    ));
    a.steps.push(
        "delete every tls_certs and tls_domain_certs row in one transaction: no TLS private key is left in Turso"
            .into(),
    );
    a.details = json!({ "nodes": nodes, "blockers": blockers });
    anyhow::ensure!(
        blockers.is_empty(),
        "the shared certificate is still needed: {}",
        blockers.join("; ")
    );
    if dry_run {
        return Ok(a);
    }
    let stmts = [
        Stmt::new("delete from tls_certs", vec![]),
        Stmt::new("delete from tls_domain_certs", vec![]),
    ];
    ctl.client.transaction(&stmts).await?;
    if let Some(w) = ctl.log_done("ctl", "cert-retire-shared", None).await {
        a.warnings.push(w);
    }
    a.finish(json!({ "retired": true }));
    Ok(a)
}

/// One extra domain's certificate in `cert status`.
#[derive(Debug, Clone, Serialize)]
pub struct DomainStatus {
    pub domain: String,
    pub names: Vec<String>,
    pub blocks: Vec<CertState>,
}

pub async fn status_doc(cfg: &CtlConfig, env: &str, ctl: &Ctl) -> anyhow::Result<StatusDoc> {
    let (blocks, rows) = current(ctl).await?;
    let domain = cfg.domain(env);
    let nodes = current_nodes(ctl).await?;
    let own = own_domains(ctl).await?;
    // a status shows what it can: a DNS provider that cannot be picked counts as not configured
    let failover = match super::providers::failover_zone(cfg, env).ok().flatten() {
        Some(_) => {
            let fdomain = super::providers::failover_domain(cfg, env);
            let rows = current_domain(ctl, &fdomain).await?;
            let served = served_by_own(&nodes, &own, &fdomain, now());
            Some(DomainStatus {
                names: cert_names(&fdomain),
                blocks: states(&blocks, &rows, &served, now()),
                domain: fdomain,
            })
        }
        None => None,
    };
    let served = served_by_own(&nodes, &own, &domain, now());
    #[expect(
        clippy::disallowed_methods,
        reason = "ARCH30-3 C display only: `cert status` says whether the daily renewal is installed; a stat that fails reads as 'not installed (`azctl cert schedule`)', which only installs it again"
    )]
    let schedule = crate::ctx::var("HOME")
        .ok()
        .map(|home| schedule_state(&home, env, cfg!(target_os = "macos"), Path::exists));
    Ok(StatusDoc {
        names: cert_names(&domain),
        domain,
        blocks: states(&blocks, &rows, &served, now()),
        failover,
        schedule,
        nodes,
    })
}

impl StatusDoc {
    /// Whether nothing is due: the main certificate and the failover domain's.
    pub fn all_fresh(&self) -> bool {
        let fresh = |b: &[CertState]| b.iter().all(|s| !s.due);
        fresh(&self.blocks)
            && self.failover.as_ref().is_none_or(|f| fresh(&f.blocks))
            && self.nodes.iter().all(|n| !n.failing)
    }
}

pub fn status_text(d: &StatusDoc) -> String {
    let mut out = format!("certificate for {}\n", d.names.join(", "));
    block_lines(&mut out, &d.blocks, "`azctl cert issue`");
    if let Some(f) = &d.failover {
        out.push_str(&format!(
            "failover certificate (D36) for {}\n",
            f.names.join(", ")
        ));
        block_lines(&mut out, &f.blocks, "`azctl cert issue --failover`");
    }
    if !d.nodes.is_empty() {
        out.push_str("the nodes' own certificates (the token server renews them)\n");
        out.push_str(&node_lines(&d.nodes));
    }
    if let Some(s) = &d.schedule {
        if s.installed {
            out.push_str(&format!("daily renewal: installed ({})\n", s.file));
        } else {
            out.push_str("daily renewal: not installed (`azctl cert schedule`)\n");
        }
    }
    out
}

fn block_lines(out: &mut String, blocks: &[CertState], issue: &str) {
    const OWN: &str = "not needed: every node serves its own";
    for b in blocks {
        let line = match (b.not_after, b.days_left) {
            (Some(na), Some(days)) => format!(
                "  {:<8} valid until {} ({days} days){}\n",
                b.block,
                azlin_proto::time::rfc3339(na),
                if b.own {
                    format!(", {OWN}")
                } else if b.due {
                    ", renewal due".to_string()
                } else {
                    String::new()
                }
            ),
            _ if b.own => format!("  {:<8} none, {OWN}\n", b.block),
            _ => format!("  {:<8} none: {issue}\n", b.block),
        };
        out.push_str(&line);
    }
    if blocks.is_empty() {
        out.push_str("  no blocks yet\n");
    }
}

/// `cert issue` and `cert renew`.
#[derive(Debug, Clone, Default)]
pub struct IssueOpts {
    /// Let's Encrypt's staging CA (its root is not public: nodes need `[tls] extra_roots`).
    pub staging: bool,
    /// Another ACME directory (overrides `staging`).
    pub directory: Option<String>,
    /// `renew`: only when a block's certificate is due (or missing).
    pub only_when_due: bool,
    pub dry_run: bool,
    /// The failover domain's certificate (D36: DNS-01 at the failover domain's DNS provider,
    /// `tls_domain_certs`) instead of the main one.
    pub failover: bool,
}

/// The ACME directory `o` names.
fn directory_of(o: &IssueOpts) -> String {
    o.directory.clone().unwrap_or_else(|| {
        if o.staging {
            acme::LETS_ENCRYPT_STAGING.to_string()
        } else {
            acme::LETS_ENCRYPT.to_string()
        }
    })
}

/// The Cloudflare zone of the environment's domain (`cloudflare.zone_id`, else `cloudflare_zone`).
fn zone(cfg: &CtlConfig, env: &str) -> Option<String> {
    secrets::provider(cfg, env, "cloudflare", "zone_id")
        .or_else(|| cfg.env_config(env).cloudflare_zone)
        .filter(|z| !z.is_empty())
}

/// The keychain's ACME account key (`<env>/acme-account`), made on the first issue.
///
/// Made only where the keychain says it holds none (X-DELTA-OPS-CMD-25): `cert schedule` runs this
/// unattended from a timer, and a key store that could not be read must not make a second account
/// whose URL the CAA record (`accounturi`) does not name - every issue is then refused by the CA.
pub(super) fn account(env: &str) -> anyhow::Result<acme::AccountKey> {
    let name = secret_name(env, "acme-account");
    let (b64, made) = keychain::kept_or_made(&name, "the ACME account key", || {
        Ok(azlin_proto::b64(acme::AccountKey::generate()?.pkcs8()))
    })?;
    let pkcs8 =
        azlin_proto::b64_decode(&b64).ok_or_else(|| anyhow::anyhow!("{name}: not base64"))?;
    if made {
        say!("ACME account key made and stored in the keychain as {name}");
    }
    acme::AccountKey::from_pkcs8(&pkcs8)
}

pub async fn issue(cfg: &CtlConfig, env: &str, ctl: &Ctl, o: IssueOpts) -> anyhow::Result<Action> {
    if o.failover {
        return issue_failover(cfg, env, ctl, o).await;
    }
    let domain = cfg.domain(env);
    let names = cert_names(&domain);
    let (blocks, rows) = current(ctl).await?;
    let st = states(&blocks, &rows, &served(ctl, &domain).await?, now());
    let mut due: Vec<String> = st
        .iter()
        .filter(|s| s.due)
        .map(|s| s.block.clone())
        .collect();
    let directory = directory_of(&o);
    let name = if o.only_when_due {
        "cert renew"
    } else {
        "cert issue"
    };
    let block_names: Vec<String> = blocks.iter().map(|b| b.name.clone()).collect();
    let mut a = Action::new(
        name,
        o.dry_run,
        format!(
            "Issue a certificate for {} and seal it into tls_certs",
            names.join(", ")
        ),
    );
    // a new block gets the certificate the others have: no new order for it
    let mut spread: Vec<String> = Vec::new();
    if let (true, Some((source, targets))) = (o.only_when_due, spread_plan(&st)) {
        let src = &blocks[source];
        let to: Vec<Signed<Block>> = targets.iter().map(|i| blocks[*i].clone()).collect();
        spread = to.iter().map(|b| b.name.clone()).collect();
        a.steps.push(format!(
            "{}'s certificate to {} (its key resealed; no new order)",
            src.name,
            spread.join(", ")
        ));
        if !o.dry_run {
            let rows = ctl
                .rows(
                    "select cert_pem, key_sealed, not_after from tls_certs where block_id = ?",
                    args![src.id],
                )
                .await?;
            let row = rows
                .first()
                .ok_or_else(|| anyhow::anyhow!("{}: its tls_certs row is gone", src.name))?;
            let field = |k: &str| row.get(k).cloned().unwrap_or_default();
            let not_after: i64 = field("not_after").parse().unwrap_or(0);
            let key = ctl.block_key(&src.name)?;
            for b in &to {
                ctl.check_sealing_key(b).await?;
            }
            let signer = CertSigner::read(ctl).await?;
            let stmts = reseal_rows(
                &signer,
                &field("cert_pem"),
                &field("key_sealed"),
                &key,
                not_after,
                &to,
            )?;
            store_rows(ctl, &stmts).await?;
            let detail = format!("{} -> {}", src.name, spread.join(", "));
            if let Some(w) = ctl.log_done("ctl", "cert-spread", Some(&detail)).await {
                a.warnings.push(w);
            }
        }
        due.retain(|b| !spread.contains(b));
    }
    if o.only_when_due && due.is_empty() {
        let next = st.iter().filter_map(|s| s.days_left).min();
        a.summary = if spread.is_empty() {
            "Nothing to renew: every block's certificate is in its first two thirds".into()
        } else {
            format!(
                "Gave {} the certificate; nothing to renew",
                spread.join(", ")
            )
        };
        a.details = json!({ "names": names, "blocks": st, "due": due, "spread_to": spread });
        if o.dry_run {
            return Ok(a);
        }
        a.finish(json!({ "issued": false, "days_left": next, "spread_to": spread }));
        return Ok(a);
    }
    let zone = zone(cfg, env);
    a.steps.push(format!(
        "ACME account at {directory} (key in the keychain as {})",
        secret_name(env, "acme-account")
    ));
    a.steps.push(format!(
        "new order for {}; two TXT records {} at Cloudflare zone {}",
        names.join(", "),
        acme::challenge_name(&domain),
        zone.as_deref().unwrap_or("(not configured)")
    ));
    a.steps.push("answer the dns-01 challenges, remove the TXT records, send the CSR of a fresh P-384 key, download the chain".into());
    a.steps.push(format!(
        "tls_certs for {}: the chain, the key sealed to each block; nodes serve it at their next poll",
        if block_names.is_empty() { "no block yet".to_string() } else { block_names.join(", ") }
    ));
    if o.staging {
        a.warnings.push("Let's Encrypt staging: clients do not trust its root, and nodes refuse it without [tls] extra_roots".into());
    }
    a.warnings
        .push("Let's Encrypt issues at most 5 certificates for the same names per week".into());
    if blocks.is_empty() {
        a.warnings.push(
            "no block exists: nothing is written to tls_certs (`azctl block create` first)".into(),
        );
    }
    a.details = json!({
        "names": names,
        "directory": directory,
        "zone": zone,
        "blocks": st,
        "due": due,
    });
    if o.dry_run {
        return Ok(a);
    }
    let zone = zone.ok_or_else(|| {
        out::err(
            out::NOT_CONFIGURED,
            format!("no Cloudflare zone: `azctl secrets set {env}/cloudflare.zone_id <id>`"),
        )
    })?;
    // the key goes only to box keys the keychain knows or a master signed, checked before an
    // order is spent (RCONTROL17 RC1)
    for b in &blocks {
        ctl.check_sealing_key(b).await?;
    }
    let account = account(env)?;
    let api = Api::new(cfg.clone(), env.to_string(), false);
    let dns = acme::CloudflareDns { api: &api, zone };
    let http = acme::ca_http(&directory)?;
    let issued = acme::issue(
        &http,
        &dns,
        &account,
        &directory,
        &names,
        &Default::default(),
    )
    .await?;
    // the certificate exists from here: a signer that cannot be read keeps it for `cert import`
    let signer = match CertSigner::read(ctl).await {
        Ok(signer) => signer,
        Err(e) => {
            return store_issued_failed(e, &names, &domain, &issued);
        }
    };
    let stmts = seal_rows(
        &signer,
        &blocks,
        &issued.chain_pem,
        issued.key_pem.expose(),
        issued.not_after,
    )?;
    let until = azlin_proto::time::rfc3339(issued.not_after);
    store_issued(ctl, &stmts, &names, &domain, &issued).await?;
    let detail = format!("{}: until {until}", names.join(", "));
    if let Some(w) = ctl.log_done("ctl", "cert-issue", Some(&detail)).await {
        a.warnings.push(w);
    }
    a.finish(json!({
        "issued": true,
        "not_before": issued.not_before,
        "not_after": issued.not_after,
        "blocks": block_names,
        "dns_calls": api.calls().len(),
    }));
    Ok(a)
}

/// `cert issue --failover` and `cert renew --failover` (D36, §7.12): `*.<failover domain>` and the
/// domain, DNS-01 in its zone at its DNS provider (the provider's `zone_id`), sealed into
/// `tls_domain_certs` for every block; the nodes serve it to a handshake for `n<ID>.<failover
/// domain>`. One certificate per domain: the failover domain's renews when Cloudflare is down, and
/// the main one when the failover domain's DNS provider is. Not configured: nothing to do (not an
/// error, so a scheduled renew runs it everywhere).
async fn issue_failover(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    o: IssueOpts,
) -> anyhow::Result<Action> {
    let fdomain = super::providers::failover_domain(cfg, env);
    let names = cert_names(&fdomain);
    let name = if o.only_when_due {
        "cert renew"
    } else {
        "cert issue"
    };
    let mut a = Action::new(
        name,
        o.dry_run,
        format!(
            "Issue the failover domain's certificate for {} and seal it into tls_domain_certs",
            names.join(", ")
        ),
    );
    let Some((provider, zone_id)) = super::providers::failover_zone(cfg, env)? else {
        a.summary = format!(
            "The failover domain is not configured (no DNS provider in {env} with a zone_id): \
             nothing to issue"
        );
        a.details = json!({ "names": names, "configured": false });
        if o.dry_run {
            return Ok(a);
        }
        a.finish(json!({ "issued": false, "configured": false }));
        return Ok(a);
    };
    let blocks = ctl.blocks().await?;
    let rows = current_domain(ctl, &fdomain).await?;
    let st = states(&blocks, &rows, &served(ctl, &fdomain).await?, now());
    let due: Vec<String> = st
        .iter()
        .filter(|s| s.due)
        .map(|s| s.block.clone())
        .collect();
    if o.only_when_due && due.is_empty() {
        let next = st.iter().filter_map(|s| s.days_left).min();
        a.summary = "Nothing to renew: every block's failover certificate is in its first two \
                     thirds"
            .into();
        a.details = json!({ "names": names, "blocks": st, "due": due });
        if o.dry_run {
            return Ok(a);
        }
        a.finish(json!({ "issued": false, "days_left": next }));
        return Ok(a);
    }
    let directory = directory_of(&o);
    a.steps.push(format!(
        "ACME account at {directory} (key in the keychain as {})",
        secret_name(env, "acme-account")
    ));
    a.steps.push(format!(
        "new order for {}; two TXT records {} at {} zone {zone_id}",
        names.join(", "),
        acme::challenge_name(&fdomain),
        provider.name
    ));
    a.steps.push("answer the dns-01 challenges, remove the TXT records, send the CSR of a fresh P-384 key, download the chain".into());
    a.steps.push(format!(
        "tls_domain_certs for {} under {fdomain}: nodes serve it for n<ID>.{fdomain} at their next poll",
        if blocks.is_empty() {
            "no block yet".to_string()
        } else {
            blocks.iter().map(|b| b.name.clone()).collect::<Vec<_>>().join(", ")
        }
    ));
    a.warnings
        .push("Let's Encrypt issues at most 5 certificates for the same names per week".into());
    a.details = json!({
        "names": names,
        "directory": directory,
        "zone": zone_id,
        "blocks": st,
        "due": due,
    });
    if o.dry_run {
        return Ok(a);
    }
    let account = account(env)?;
    let api = Api::new(cfg.clone(), env.to_string(), false);
    let dns = acme::ZoneDns {
        zone: super::providers::zone_of(&api, &provider, &zone_id)?,
        zone_name: fdomain.clone(),
    };
    for b in &blocks {
        ctl.check_sealing_key(b).await?;
    }
    let http = acme::ca_http(&directory)?;
    let issued = acme::issue(
        &http,
        &dns,
        &account,
        &directory,
        &names,
        &Default::default(),
    )
    .await?;
    let signer = match CertSigner::read(ctl).await {
        Ok(signer) => signer,
        Err(e) => {
            return store_issued_failed(e, &names, &fdomain, &issued);
        }
    };
    let stmts = seal_domain_rows(
        &signer,
        &blocks,
        &fdomain,
        &issued.chain_pem,
        issued.key_pem.expose(),
        issued.not_after,
    )?;
    store_issued(ctl, &stmts, &names, &fdomain, &issued).await?;
    let until = azlin_proto::time::rfc3339(issued.not_after);
    let detail = format!("{}: until {until}", names.join(", "));
    if let Some(w) = ctl.log_done("ctl", "cert-issue", Some(&detail)).await {
        a.warnings.push(w);
    }
    a.finish(json!({
        "issued": true,
        "domain": fdomain,
        "not_before": issued.not_before,
        "not_after": issued.not_after,
        "blocks": blocks.iter().map(|b| b.name.clone()).collect::<Vec<_>>(),
        "dns_calls": api.calls().len(),
    }));
    Ok(a)
}

/// The files `cert schedule` writes: the job runs `cert renew` and `cert renew --failover` every
/// day (each does nothing until a certificate is two thirds through its life).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScheduleFiles {
    /// `(file name, contents)` in `~/Library/LaunchAgents` (macOS).
    pub launchd: (String, String),
    /// `(file name, contents)` of the service and the timer in `~/.config/systemd/user` (Linux).
    pub systemd_service: (String, String),
    pub systemd_timer: (String, String),
}

/// The launchd label of `env`'s renewal job (its plist is `<label>.plist`).
fn schedule_label(env: &str) -> String {
    format!("io.azlin.cert-renew.{env}")
}

/// The systemd timer of `env`'s renewal job.
fn schedule_timer(env: &str) -> String {
    format!("azlin-cert-renew-{env}.timer")
}

/// Whether `cert schedule`'s daily renewal job is installed: its file where `cert schedule`
/// writes it (`~/Library/LaunchAgents` on macOS, `~/.config/systemd/user` elsewhere).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ScheduleState {
    pub installed: bool,
    pub file: String,
}

/// [`ScheduleState`] for `env` under `home`; `exists` looks at the file.
pub fn schedule_state(
    home: &str,
    env: &str,
    mac: bool,
    exists: impl Fn(&Path) -> bool,
) -> ScheduleState {
    let file = if mac {
        format!("{home}/Library/LaunchAgents/{}.plist", schedule_label(env))
    } else {
        format!("{home}/.config/systemd/user/{}", schedule_timer(env))
    };
    ScheduleState {
        installed: exists(Path::new(&file)),
        file,
    }
}

/// The scheduled renewal for `env`, running azctl as `azctl` says (its program, and `--cli` when
/// that is AzCtl), its output in `log_dir`.
pub fn schedule_files(azctl: &[String], env: &str, log_dir: &str) -> anyhow::Result<ScheduleFiles> {
    anyhow::ensure!(
        !env.is_empty()
            && env
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "{env:?}: an environment is a plain name"
    );
    let sh = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let xml = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let program = azctl
        .iter()
        .map(|w| sh(w.as_str()))
        .collect::<Vec<_>>()
        .join(" ");
    let main = format!("{program} cert renew --env {env} --yes");
    let failover = format!("{program} cert renew --failover --env {env} --yes");
    let label = schedule_label(env);
    let log = format!(
        "{}/azlin-cert-renew-{env}.log",
        log_dir.trim_end_matches('/')
    );
    // both run whatever the first does: the failover domain's renews while Cloudflare is down
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{label}</string>
  <key>ProgramArguments</key>
  <array>
    <string>/bin/sh</string>
    <string>-c</string>
    <string>{cmd}</string>
  </array>
  <key>StartCalendarInterval</key>
  <dict>
    <key>Hour</key>
    <integer>4</integer>
    <key>Minute</key>
    <integer>17</integer>
  </dict>
  <key>StandardOutPath</key>
  <string>{log}</string>
  <key>StandardErrorPath</key>
  <string>{log}</string>
</dict>
</plist>
"#,
        cmd = xml(&format!("{main}; {failover}")),
        log = xml(&log),
    );
    // `-`: a failed first renewal does not stop the second (systemd runs them in order)
    let service = format!(
        "[Unit]\nDescription=Azlin: renew the {env} certificates (azctl cert renew)\n\
         Wants=network-online.target\nAfter=network-online.target\n\n\
         [Service]\nType=oneshot\nExecStart=-{main}\nExecStart={failover}\n"
    );
    let timer = format!(
        "[Unit]\nDescription=Azlin: renew the {env} certificates every day\n\n\
         [Timer]\nOnCalendar=daily\nRandomizedDelaySec=1h\nPersistent=true\n\n\
         [Install]\nWantedBy=timers.target\n"
    );
    Ok(ScheduleFiles {
        launchd: (format!("{label}.plist"), plist),
        systemd_service: (format!("azlin-cert-renew-{env}.service"), service),
        systemd_timer: (schedule_timer(env), timer),
    })
}

/// `cert schedule`: [`schedule_files`] for this machine (a launchd agent on macOS, a systemd user
/// timer elsewhere), written to the user's agent directory; the plan names the files and the one
/// command that loads them.
pub fn schedule(env: &str, dry_run: bool) -> anyhow::Result<Action> {
    let azctl = crate::ctx::self_program().words();
    let home = crate::ctx::var("HOME").map_err(|_| anyhow::anyhow!("no HOME"))?;
    let mac = cfg!(target_os = "macos");
    let log_dir = if mac {
        format!("{home}/Library/Logs")
    } else {
        format!("{home}/.local/state/azlin")
    };
    let files = schedule_files(&azctl, env, &log_dir)?;
    let (dir, written, load) = if mac {
        let dir = format!("{home}/Library/LaunchAgents");
        let load = format!("launchctl bootstrap gui/$(id -u) {dir}/{}", files.launchd.0);
        (dir, vec![files.launchd.clone()], load)
    } else {
        let dir = format!("{home}/.config/systemd/user");
        let load = format!(
            "systemctl --user daemon-reload && systemctl --user enable --now {}",
            files.systemd_timer.0
        );
        let units = vec![files.systemd_service.clone(), files.systemd_timer.clone()];
        (dir, units, load)
    };
    let mut a = Action::new(
        "cert schedule",
        dry_run,
        format!("Renew the {env} certificates every day (cert renew, cert renew --failover)"),
    );
    for (name, _) in &written {
        a.steps.push(format!("write {dir}/{name}"));
    }
    a.steps.push(format!("load it: {load}"));
    a.details = json!({ "files": files, "dir": dir, "load": load, "log_dir": log_dir });
    if dry_run {
        return Ok(a);
    }
    std::fs::create_dir_all(&dir)?;
    std::fs::create_dir_all(&log_dir)?;
    let mut paths = Vec::new();
    for (name, body) in &written {
        let path = format!("{dir}/{name}");
        std::fs::write(&path, body)?;
        paths.push(path);
    }
    a.finish(json!({ "written": paths, "load": load }));
    Ok(a)
}

/// `cert import --cert chain.pem --key key.pem`: a certificate from elsewhere (certbot, another ACME
/// client), checked (the key is the certificate's; a warning when the public roots do not trust it
/// or it does not cover the domain) and sealed into `tls_certs` like an issued one.
pub async fn import(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    cert: &Path,
    key: &Path,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let chain_pem =
        std::fs::read_to_string(cert).map_err(|e| anyhow::anyhow!("{}: {e}", cert.display()))?;
    let key_pem =
        std::fs::read_to_string(key).map_err(|e| anyhow::anyhow!("{}: {e}", key.display()))?;
    let domain = cfg.domain(env);
    let der = first_der(&chain_pem)
        .ok_or_else(|| out::err(out::REFUSED, format!("{}: no certificate", cert.display())))?;
    let (not_before, not_after) = azinit::s3d::tls::validity(&der)
        .ok_or_else(|| out::err(out::REFUSED, "the certificate has no validity"))?;
    let probe = vec![format!("b1.{domain}"), domain.clone()];
    let public = azinit::s3d::tls::roots(&[]);
    let checked = azinit::s3d::tls::check(&chain_pem, key_pem.as_bytes(), &probe, &public, now());
    if let Err(e) = &checked {
        if e.contains("the key is not the certificate's") || e.contains("key PEM") {
            return Err(out::err(out::REFUSED, e.clone()));
        }
    }
    let blocks = ctl.blocks().await?;
    let mut a = Action::new(
        "cert import",
        dry_run,
        format!(
            "Seal {} into tls_certs for {} block(s)",
            cert.display(),
            blocks.len()
        ),
    );
    if let Err(e) = checked {
        a.warnings.push(format!(
            "nodes refuse it unless [tls] extra_roots names its root: {e}"
        ));
    }
    for b in &blocks {
        a.steps.push(format!(
            "tls_certs row for {}, the key sealed to it",
            b.name
        ));
    }
    a.details = json!({ "not_before": not_before, "not_after": not_after, "domain": domain });
    if dry_run {
        return Ok(a);
    }
    for b in &blocks {
        ctl.check_sealing_key(b).await?;
    }
    let signer = CertSigner::read(ctl).await?;
    let stmts = seal_rows(&signer, &blocks, &chain_pem, &key_pem, not_after)?;
    store_rows(ctl, &stmts).await?;
    let detail = cert.display().to_string();
    if let Some(w) = ctl.log_done("ctl", "cert-import", Some(&detail)).await {
        a.warnings.push(w);
    }
    a.finish(json!({ "blocks": blocks.len(), "not_after": not_after }));
    Ok(a)
}

#[cfg(test)]
mod tests {
    use azlin_proto::hrana::Value;
    use azlin_proto::keys::BoxKey;

    use super::*;

    fn block(id: i64, key: &BoxKey) -> Signed<Block> {
        Signed::for_test(Block {
            id,
            name: format!("b{id}"),
            endpoint: format!("https://b{id}.s3-trial.azlin.io"),
            box_pubkey: key.public_b64(),
            k: 1,
            m: 0,
            created_at: 0,
            backend: "local".into(),
        })
    }

    fn text(v: &Value) -> String {
        match v {
            Value::Text(s) => s.clone(),
            other => panic!("not text: {other:?}"),
        }
    }

    /// A signer with a fresh master and no stored rows (RC25).
    fn signer() -> CertSigner {
        CertSigner {
            master: azlin_proto::master::MasterKey::generate(1),
            now: 1_000,
            versions: std::collections::BTreeMap::new(),
        }
    }

    #[test]
    fn the_certificate_covers_the_domain_and_its_wildcard() {
        assert_eq!(
            cert_names("s3-trial.azlin.io"),
            vec![
                "*.s3-trial.azlin.io".to_string(),
                "s3-trial.azlin.io".to_string()
            ]
        );
    }

    #[test]
    fn every_block_gets_the_certificate_with_the_key_sealed_to_that_block_alone() {
        let (k1, k2) = (BoxKey::generate(), BoxKey::generate());
        let blocks = vec![block(1, &k1), block(2, &k2)];
        let key_pem = "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n";
        let stmts = seal_rows(&signer(), &blocks, "CHAIN", key_pem, 1_798_588_800).unwrap();
        assert_eq!(stmts.len(), 2);
        for (stmt, key) in stmts.iter().zip([&k1, &k2]) {
            assert!(stmt.sql.contains("tls_certs"), "{}", stmt.sql);
            let sealed = text(&stmt.args[2]);
            assert_eq!(key.unseal_b64(&sealed).unwrap(), key_pem.as_bytes());
            assert_eq!(text(&stmt.args[1]), "CHAIN");
        }
        let other = text(&stmts[1].args[2]);
        assert!(
            k1.unseal_b64(&other).is_err(),
            "block 1 cannot open block 2's key"
        );
    }

    #[test]
    fn the_failover_domain_s_certificate_goes_to_every_block_under_its_domain() {
        let (k1, k2) = (BoxKey::generate(), BoxKey::generate());
        let blocks = vec![block(1, &k1), block(2, &k2)];
        let key_pem = "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n";
        let stmts = seal_domain_rows(
            &signer(),
            &blocks,
            "azlin-dns-failover.com",
            "CHAIN",
            key_pem,
            1_798_588_800,
        )
        .unwrap();
        assert_eq!(stmts.len(), 2);
        for (stmt, key) in stmts.iter().zip([&k1, &k2]) {
            assert!(stmt.sql.contains("tls_domain_certs"), "{}", stmt.sql);
            assert_eq!(text(&stmt.args[1]), "azlin-dns-failover.com");
            assert_eq!(text(&stmt.args[2]), "CHAIN");
            assert_eq!(
                key.unseal_b64(&text(&stmt.args[3])).unwrap(),
                key_pem.as_bytes()
            );
        }
        assert_eq!(
            cert_names("azlin-dns-failover.com"),
            vec![
                "*.azlin-dns-failover.com".to_string(),
                "azlin-dns-failover.com".to_string()
            ],
            "the node names n<ID>.<failover domain>; no block names there (b<N> is a Cloudflare \
             load balancer)"
        );
    }

    #[test]
    fn the_scheduled_renewal_runs_both_certificates_every_day_for_its_environment() {
        let f = schedule_files(
            &["/opt/azlin bin/azctl".to_string()],
            "trial",
            "/Users/op/Library/Logs",
        )
        .unwrap();
        let (name, plist) = &f.launchd;
        assert_eq!(name, "io.azlin.cert-renew.trial.plist");
        assert!(
            plist.contains("<string>io.azlin.cert-renew.trial</string>"),
            "{plist}"
        );
        assert!(
            plist.contains("<key>StartCalendarInterval</key>"),
            "{plist}"
        );
        assert!(
            plist.contains("'/opt/azlin bin/azctl' cert renew --env trial --yes"),
            "the path quoted for the shell: {plist}"
        );
        assert!(
            plist.contains("cert renew --failover --env trial --yes"),
            "{plist}"
        );
        assert!(plist.contains("/Users/op/Library/Logs/azlin-cert-renew-trial.log"));
        let (sname, service) = &f.systemd_service;
        let (tname, timer) = &f.systemd_timer;
        assert_eq!(sname, "azlin-cert-renew-trial.service");
        assert_eq!(tname, "azlin-cert-renew-trial.timer");
        assert_eq!(
            service.matches("ExecStart=").count(),
            2,
            "both certificates: {service}"
        );
        assert!(service.contains("Type=oneshot"), "{service}");
        assert!(
            timer.contains("OnCalendar=daily") && timer.contains("Persistent=true"),
            "{timer}"
        );
        assert!(
            schedule_files(&["/usr/bin/azctl".to_string()], "trial; rm -rf ~", "/tmp").is_err(),
            "an environment is a plain name"
        );
    }

    fn state(block: &str, not_after: Option<i64>, due: bool) -> CertState {
        CertState {
            block: block.into(),
            not_before: not_after.map(|t| t - 90 * 86_400),
            not_after,
            days_left: not_after.map(|_| 50),
            due,
            own: false,
        }
    }

    #[test]
    fn a_new_block_gets_the_certificate_the_others_have_without_a_new_order() {
        let st = vec![
            state("b1", Some(1_798_588_800), false),
            state("b2", None, true),
            state("b3", Some(1_799_000_000), false),
            state("b4", None, true),
        ];
        assert_eq!(
            spread_plan(&st),
            Some((2, vec![1, 3])),
            "the one ending last"
        );
        let all_have = vec![state("b1", Some(1), false), state("b2", Some(2), false)];
        assert_eq!(spread_plan(&all_have), None);
        let only_stale = vec![state("b1", Some(1), true), state("b2", None, true)];
        assert_eq!(
            spread_plan(&only_stale),
            None,
            "a due certificate is renewed, not copied"
        );
        let (k1, k2) = (BoxKey::generate(), BoxKey::generate());
        let key_pem = "-----BEGIN PRIVATE KEY-----\nBBBB\n-----END PRIVATE KEY-----\n";
        let sealed = azlin_proto::keys::seal_to_b64(&k1.public_b64(), key_pem.as_bytes()).unwrap();
        let stmts = reseal_rows(&signer(), "CHAIN", &sealed, &k1, 7, &[block(2, &k2)]).unwrap();
        assert_eq!(stmts.len(), 1);
        let resealed = text(&stmts[0].args[2]);
        assert_eq!(k2.unseal_b64(&resealed).unwrap(), key_pem.as_bytes());
        let wrong = reseal_rows(&signer(), "CHAIN", &sealed, &k2, 7, &[block(2, &k2)]);
        assert!(wrong.is_err(), "the source's key opens it, no other");
    }

    #[test]
    fn a_block_without_a_certificate_or_two_thirds_into_its_life_is_due() {
        let (k1, k2) = (BoxKey::generate(), BoxKey::generate());
        let blocks = vec![block(1, &k1), block(2, &k2)];
        let key = rcgen::KeyPair::generate().unwrap();
        let mut p = rcgen::CertificateParams::new(vec!["*.s3-trial.azlin.io".to_string()]).unwrap();
        p.not_before = rcgen::date_time_ymd(2026, 10, 1);
        p.not_after = rcgen::date_time_ymd(2026, 12, 30);
        let pem = p.self_signed(&key).unwrap().pem();
        let day = 86_400;
        let (nb, na) = (1_790_812_800, 1_798_588_800);
        let early = states(&blocks, &[(1, pem.clone())], &[], nb + 10 * day);
        assert_eq!(early[0].not_after, Some(na));
        assert_eq!(early[0].not_before, Some(nb));
        assert_eq!(early[0].days_left, Some(80));
        assert!(!early[0].due);
        assert!(early[1].due && early[1].not_after.is_none(), "b2 has none");
        let late = states(&blocks, &[(1, pem)], &[], nb + 61 * day);
        assert!(late[0].due, "60 of 90 days are over");
    }

    fn node_row(id: i64, name: &str) -> Signed<azlin_proto::control::Node> {
        Signed::for_test(azlin_proto::control::Node {
            id,
            block_id: 1,
            slot: 0,
            name: name.into(),
            sign_pubkey: String::new(),
            mesh_id: String::new(),
            box_pubkey: String::new(),
            cluster_addr: String::new(),
            public_url: String::new(),
            desired_release: None,
            created_at: 0,
            ipv4: None,
            ipv6: None,
            site: None,
            profile: None,
            datacenter: None,
        })
    }

    #[test]
    fn a_block_whose_nodes_all_serve_their_own_certificate_needs_no_shared_one() {
        let day = 86_400;
        let now = 1_790_000_000;
        let domain = "s3-trial.azlin.io";
        let domains = vec![domain.to_string()];
        let (k1, k2, k3) = (BoxKey::generate(), BoxKey::generate(), BoxKey::generate());
        let blocks = vec![block(1, &k1), block(2, &k2), block(3, &k3)];
        // b1's two nodes serve their own for two months, n3 of b2 has none yet, b3 has no node
        let third = Node {
            block_id: 2,
            ..(*node_row(3, "n3")).clone()
        };
        let nodes = vec![
            node_row(1, "n1"),
            node_row(2, "n2"),
            Signed::for_test(third),
        ];
        let certs = vec![(1, now + 60 * day), (2, now + 60 * day)];
        let own = node_states(&nodes, &certs, &[], now);
        let served = served_by_own(&own, &domains, domain, now);
        assert_eq!(served, vec![1]);
        let st = states(&blocks, &[], &served, now);
        assert!(
            st[0].own && !st[0].due,
            "b1 needs no shared one: {:?}",
            st[0]
        );
        assert!(!st[1].own && st[1].due, "n3 still needs the shared one");
        assert!(
            !st[2].own && st[2].due,
            "a block without nodes shows nothing"
        );
        // the nodes have certificates in the domains they get them in, no other
        assert!(served_by_own(&own, &domains, "azlin-dns-failover.com", now).is_empty());
        // a node whose own certificate ends within two weeks, or whose renewal fails, needs the
        // shared one again
        let ending = node_states(
            &nodes[..2],
            &[(1, now + 60 * day), (2, now + 5 * day)],
            &[],
            now,
        );
        assert!(served_by_own(&ending, &domains, domain, now).is_empty());
        let failing = node_states(&nodes[..2], &certs, &[(2, "failed".into(), 0, None)], now);
        assert!(served_by_own(&failing, &domains, domain, now).is_empty());
        // nor is an old shared certificate of b1 renewed
        let key = rcgen::KeyPair::generate().unwrap();
        let mut p = rcgen::CertificateParams::new(vec![format!("*.{domain}")]).unwrap();
        p.not_before = rcgen::date_time_ymd(2026, 10, 1);
        p.not_after = rcgen::date_time_ymd(2026, 12, 30);
        let pem = p.self_signed(&key).unwrap().pem();
        let old = states(&blocks, &[(1, pem)], &served, 1_790_812_800 + 61 * day);
        assert!(old[0].not_after.is_some() && !old[0].due, "{:?}", old[0]);
        // the daily renewal does not copy one to it either: after `cert retire-shared` the shared
        // certificate stays gone
        let renewal = vec![
            state("b1", Some(1_799_000_000), false),
            CertState {
                own: true,
                ..state("b2", None, false)
            },
            state("b3", None, true),
        ];
        assert_eq!(spread_plan(&renewal), Some((0, vec![2])));
        // `cert status` says why and exits 0
        let doc = StatusDoc {
            domain: domain.into(),
            names: cert_names(domain),
            blocks: st[..1].to_vec(),
            failover: None,
            schedule: None,
            nodes: own,
        };
        assert!(doc.all_fresh());
        let text = status_text(&doc);
        assert!(text.contains("every node serves its own"), "{text}");
    }

    #[test]
    fn every_nodes_own_certificate_and_its_renewal_show_in_cert_status() {
        let day = 86_400;
        let now = 1_790_000_000;
        let nodes = vec![node_row(1, "n1"), node_row(2, "n2"), node_row(3, "n3")];
        let certs = vec![(1, now + 60 * day), (2, now + 5 * day)];
        let orders = vec![
            (
                2,
                "failed".to_string(),
                0,
                Some("Incorrect TXT record".to_string()),
            ),
            (3, "validate".to_string(), 7, None),
        ];
        let st = node_states(&nodes, &certs, &orders, now);
        assert_eq!(st.len(), 3);
        assert_eq!(st[0].days_left, Some(60));
        assert!(!st[0].failing);
        assert!(st[1].failing, "a failed order");
        assert_eq!(st[1].error.as_deref(), Some("Incorrect TXT record"));
        assert!(st[2].failing, "seven ticks without the CA");
        assert_eq!(st[2].not_after, None);
        let text = node_lines(&st);
        assert!(text.contains("n1") && text.contains("60 days"), "{text}");
        assert!(text.contains("Incorrect TXT record"), "{text}");
        // the shared certificate goes only once every node has its own for two weeks more
        let blockers = retire_blockers(&st, now);
        assert_eq!(blockers.len(), 2, "{blockers:?}");
        assert!(blockers.iter().any(|b| b.contains("n2")));
        assert!(blockers.iter().any(|b| b.contains("n3")));
        let ready = node_states(&nodes[..1], &certs, &[], now);
        assert!(retire_blockers(&ready, now).is_empty());
        assert!(
            !retire_blockers(&[], now).is_empty(),
            "no node: nothing proves anything"
        );
    }
}

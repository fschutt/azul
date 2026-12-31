//! The token server renews the nodes' certificates from its cron, one ACME step per tick, so no
//! tick waits on the CA. Each node publishes a CSR in `tls_requests`, signed with its node key. An
//! order starts when the request counts (a signed nodes row, the node's own names) and the node's
//! certificate is missing, for another key or other names, or two thirds through its life. The
//! order's state lives in `acme_orders` between ticks; once done, the chain goes into
//! `tls_node_certs`, where the node picks it up at its poll. A refused request and a failed order
//! are recorded as `tls_renew` errors, which the watcher pages on.
//!
//! The secrets belong to the host: the ACME account key signs through [`Es256`] (WebCrypto in the
//! Worker, aws-lc-rs natively) and the challenge-zone token writes the TXT records. Neither is in
//! Turso, and neither can touch the main zone.

use std::collections::BTreeMap;

use azlin_proto::acme::csr::Csr;
use azlin_proto::acme::node::{
    node_cert_upsert, node_names, parse_domains, TlsRequest, TLS_DOMAINS_KEY,
};
use azlin_proto::acme::order::{Ctx, OrderState, Phase, Timing};
use azlin_proto::acme::{renewal_due, x509, AcmeHttp, ChallengeZone, Es256};
use azlin_proto::args;
use azlin_proto::control::rows;
use azlin_proto::control::{Block, Node};
use azlin_proto::hrana::{HttpPost, Rows, Stmt};
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig::{self, RowSig};

use crate::{db_err, error_code, log_err, Problem, Response, Service};

/// The `node_events` kind of a renewal the cron could not do.
pub const EVENT_RENEW: &str = "tls_renew";
/// The most orders stepped in one tick. A step is a handful of requests, and a Worker's tick has
/// 10,000 subrequests on the Paid plan (the Free plan's 50 cannot run a tick at all), the
/// database's included.
pub const MAX_STEPS_PER_TICK: usize = 4;
/// Transient failures in a row (the CA or the DNS API not answering) before an order fails: an
/// hour of 5-minute ticks.
pub const MAX_ATTEMPTS: i64 = 12;
/// After a failed order the next one for the same request waits this long: Let's Encrypt allows
/// five failed validations per name an hour, and a person should look first.
pub const RETRY_AFTER_FAILURE_SECS: azlin_proto::units::Secs =
    azlin_proto::units::Secs::new(6 * 3600);
/// The most requests read in one tick (one per node).
pub const MAX_REQUESTS: i64 = 500;

/// Let's Encrypt's staging CA: an override a trial may take (its certificates are not trusted,
/// so a live server on it shows a certificate error, never a key in other hands).
pub const LETS_ENCRYPT_STAGING: &str = "https://acme-staging-v02.api.letsencrypt.org/directory";

/// The CA and the DNS API the renewal talks to, from the overrides (`ACME_DIRECTORY`,
/// `CHALLENGE_DNS_API`; the native server's `--acme-directory`, `--challenge-api`; none or empty:
/// Let's Encrypt and Cloudflare). The overrides point the renewal at stand-ins (the local stack's
/// mock CA and DNS API) and are taken by a dev server only (`dev_server`: DEV on a loopback
/// address, [`crate::dev_allowed`]). Elsewhere a DNS API other than Cloudflare's is refused: the
/// challenge zone's token would go to whatever it names; a CA other than Let's Encrypt's (or its
/// staging) is refused too (ENV27 leftover: they worked in any environment, live included).
///
/// # Errors
/// An override outside a dev server, named.
pub fn renewal_endpoints(
    directory: Option<&str>,
    dns_api: Option<&str>,
    dev_server: bool,
) -> Result<(String, String), String> {
    let given = |v: Option<&str>| v.map(str::trim).filter(|v| !v.is_empty()).map(String::from);
    let directory = given(directory);
    let dns_api = given(dns_api);
    if !dev_server {
        if let Some(d) = directory
            .as_deref()
            .filter(|d| *d != azlin_proto::acme::LETS_ENCRYPT && *d != LETS_ENCRYPT_STAGING)
        {
            return Err(format!(
                "ACME_DIRECTORY {d} is a stand-in CA: only a dev server takes one (Let's Encrypt or its staging elsewhere)"
            ));
        }
        if let Some(a) = dns_api
            .as_deref()
            .filter(|a| *a != azlin_proto::acme::CLOUDFLARE_API)
        {
            return Err(format!(
                "CHALLENGE_DNS_API {a} is a stand-in DNS API: only a dev server takes one (the challenge zone's token goes to Cloudflare's API alone)"
            ));
        }
    }
    Ok((
        directory.unwrap_or_else(|| azlin_proto::acme::LETS_ENCRYPT.to_string()),
        dns_api.unwrap_or_else(|| azlin_proto::acme::CLOUDFLARE_API.to_string()),
    ))
}

/// Where the token server orders from, and its two secrets.
pub struct Renewer {
    /// To the CA and to Cloudflare's API (`fetch` in the Worker).
    pub http: Box<dyn AcmeHttp>,
    /// The ACME account key (`ACME_ACCOUNT_KEY`): the same account `azctl cert` uses, so one CAA
    /// `accounturi` covers both.
    pub key: Box<dyn Es256>,
    /// The ACME directory (Let's Encrypt's; the local stack's mock).
    pub directory: String,
    /// Cloudflare's API base (the mock's in the local stack).
    pub dns_api: String,
    /// The challenge zone at Cloudflare: its id and its name.
    pub zone_id: String,
    pub zone_name: String,
    /// A token with DNS edit on the challenge zone only (`CHALLENGE_ZONE_TOKEN`). A `Secret`.
    pub zone_token: azlin_proto::Secret<String>,
    /// How long an order waits between its steps ([`Timing::CRON`]; shorter against the local
    /// stack's mock CA).
    pub timing: Timing,
}

/// A node's `tls_node_certs` row as the plan needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertView {
    pub key_sha256: String,
    pub names: String,
    pub not_before: i64,
    pub not_after: i64,
    /// SHA-256 (hex) of the row's certificate (the first of `cert_pem`): which certificate it holds.
    pub cert_sha256: String,
}

/// A node's `acme_orders` row as the plan needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderView {
    /// The request the order is for: its key and its names.
    pub key_sha256: String,
    pub names: String,
    pub phase: Phase,
    pub next_at: i64,
    pub attempts: i64,
    pub updated_at: i64,
    pub error: Option<String>,
    /// A done order's chain ends then.
    pub issued_until: Option<i64>,
    /// SHA-256 (hex) of a done order's certificate: a row holding another, older one means the
    /// order's write was lost.
    pub issued_sha256: Option<String>,
}

/// What the cron does for a node this tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    Nothing,
    /// A new order (any older one is replaced).
    Start,
    /// The next step of the running order.
    Step,
    /// The done order's chain into `tls_node_certs` (its write was lost).
    Write,
}

/// The plan for a node whose request has key `key` and names `names` (module docs).
pub fn plan(
    key: &str,
    names: &str,
    cert: Option<&CertView>,
    order: Option<&OrderView>,
    now: i64,
) -> Plan {
    let current = cert.filter(|c| c.key_sha256 == key && c.names == names);
    let fresh = current.is_some_and(|c| {
        !renewal_due(
            c.not_before,
            c.not_after,
            azlin_proto::units::UnixSecs::new(now),
        )
    });
    match order.filter(|o| o.key_sha256 == key && o.names == names) {
        Some(o) if !o.phase.finished() => {
            if now >= o.next_at {
                Plan::Step
            } else {
                Plan::Nothing
            }
        }
        Some(o) if o.phase == Phase::Done => {
            // the write was lost when the row holds another certificate than the order issued,
            // one that ends sooner; the row's own dates alone cannot tell (a row whose dates
            // were moved still holds the order's certificate)
            let newer = match (current, o.issued_until) {
                (None, _) => true,
                (Some(c), Some(until)) => {
                    o.issued_sha256.as_deref() != Some(c.cert_sha256.as_str())
                        && until > c.not_after
                }
                (Some(_), None) => false,
            };
            if newer {
                Plan::Write
            } else if fresh {
                Plan::Nothing
            } else {
                Plan::Start
            }
        }
        Some(o) => {
            if fresh
                || now
                    < o.updated_at
                        .saturating_add(RETRY_AFTER_FAILURE_SECS.to_i64())
            {
                Plan::Nothing
            } else {
                Plan::Start
            }
        }
        None if fresh => Plan::Nothing,
        None => Plan::Start,
    }
}

/// The request's CSR, when the request counts: the node's row exists, a master this server holds
/// signed it, the row's signature verifies under that node's
/// key, and the CSR asks for exactly the node's names ([`node_names`]; the block's only from a
/// signed block row).
pub fn check_request(
    req: &TlsRequest,
    node: Option<&(Node, RowSig)>,
    block: Option<&(Block, RowSig)>,
    domains: &[String],
    signers: &[MasterKey],
) -> Result<Csr, String> {
    let Some((n, sig)) = node else {
        return Err(format!("node {} has no nodes row", req.node_id));
    };
    if n.id != req.node_id {
        return Err(format!("the nodes row is node {}'s", n.id));
    }
    if !rowsig::node_signed(signers, n, sig) {
        return Err(format!(
            "node {}'s nodes row is not signed by a master this server holds",
            n.id
        ));
    }
    let block_name = block
        .filter(|entry| {
            entry.0.id == n.block_id && rowsig::block_signed(signers, &entry.0, &entry.1)
        })
        .map(|entry| entry.0.name.as_str());
    let expected = node_names(&n.name, block_name, domains);
    if expected.is_empty() {
        return Err(format!("node {} has no names in {TLS_DOMAINS_KEY}", n.id));
    }
    let csr = req.verify(&n.sign_pubkey)?;
    csr.check(&expected)?;
    Ok(csr)
}

/// An `acme_orders` row as read.
struct OrderRow {
    view: OrderView,
    state: String,
    created_at: i64,
}

/// One node's work this tick.
struct Work {
    req: TlsRequest,
    csr: Csr,
    plan: Plan,
    /// Lower goes first: lost writes, then running orders by their time, then new ones, the
    /// certificate that ends soonest first.
    rank: (u8, i64),
}

/// A `node_config` value: none when the row is missing, and none unless a generation that counts signed it, so a Turso
/// writer cannot set a knob the server acts on.
async fn signed_config<H: HttpPost>(
    svc: &Service<H>,
    key: &str,
    signers: &[MasterKey],
) -> Result<Option<String>, Response> {
    // a database without the table is behind the code (503), not one without the setting (REVIEW28 X-AR3-N6)
    let rows = svc
        .dbs
        .ctl
        .query(
            "select value, version, sig from node_config where key = ?",
            args![key],
        )
        .await
        .map_err(db_err)?;
    let Some(r) = rows.first() else {
        return Ok(None);
    };
    let value = r.str("value");
    let sig = rows::row_sig(r);
    let msg = rowsig::config_msg(key, &value, sig.version);
    if !rowsig::signed_by_any(signers, &msg, sig.sig.as_deref()) {
        crate::log_err(&format!(
            "node_config {key} is not signed by a master this server holds: ignored"
        ));
        return Ok(None);
    }
    Ok(Some(value))
}

/// The cron's renewal (module docs): at most [`MAX_STEPS_PER_TICK`] orders stepped. What it could
/// not do comes back as problems; [`Service::tick`] records them.
pub async fn renew<H: HttpPost>(svc: &Service<H>, now: i64) -> Vec<Problem> {
    let mut problems = Vec::new();
    let Some(r) = svc.renewer.as_ref() else {
        return problems;
    };
    let mut fail = |what: String| problems.push(Problem::new(EVENT_RENEW, what));
    let signers = match svc.signers(now).await {
        Ok(s) => s,
        Err(e) => {
            fail(format!("tls: no generations: {}", error_code(&e)));
            return problems;
        }
    };
    let domains = match signed_config(svc, TLS_DOMAINS_KEY, &signers).await {
        Ok(Some(v)) => parse_domains(&v),
        // not set: per-node certificates are off, the shared one serves
        Ok(None) => return problems,
        Err(e) => {
            fail(format!("tls: {TLS_DOMAINS_KEY}: {}", error_code(&e)));
            return problems;
        }
    };
    if domains.is_empty() {
        return problems;
    }
    let reads = [
        Stmt::new(
            "select * from tls_requests order by node_id limit ?",
            args![MAX_REQUESTS],
        ),
        Stmt::new("select * from nodes", vec![]),
        Stmt::new(
            "select node_id, key_sha256, names, not_before, not_after, cert_pem from tls_node_certs",
            vec![],
        ),
        Stmt::new("select * from acme_orders", vec![]),
    ];
    let res = match svc.dbs.ctl.execute_many(&reads).await {
        Ok(res) => res,
        // the tables missing: the database is behind the code - a problem of the tick, which pages,
        // not a line in a log (REVIEW28 X-AR3-N6; the statements are a pipeline, so the error is a
        // `Partial` that `is_schema_gap` sees through)
        Err(e) if e.is_schema_gap() => {
            fail(format!(
                "tls: the renewal's tables are missing ({e}): `azctl schema apply`"
            ));
            return problems;
        }
        Err(e) => {
            fail(format!("tls: the requests could not be read: {e}"));
            return problems;
        }
    };
    // blocks on their own: a cluster without the table has node names only
    let blocks: BTreeMap<i64, (Block, RowSig)> =
        match svc.dbs.ctl.query("select * from blocks", vec![]).await {
            Ok(rows) => rows
                .iter()
                .map(|r| {
                    let b = rows::row_block(r);
                    (b.id, (b, rows::row_sig(r)))
                })
                .collect(),
            Err(e) => {
                log_err(&format!("tls: blocks: {e}"));
                BTreeMap::new()
            }
        };
    let none = Rows::default();
    let at = |i: usize| res.get(i).unwrap_or(&none);
    let nodes: BTreeMap<i64, (Node, RowSig)> = at(1)
        .iter()
        .map(|r| {
            let n = rows::row_node(r);
            (n.id, (n, rows::row_sig(r)))
        })
        .collect();
    let certs: BTreeMap<i64, CertView> = at(2)
        .iter()
        .map(|r| {
            let c = CertView {
                key_sha256: r.str("key_sha256"),
                names: r.str("names"),
                not_before: r.i64("not_before"),
                not_after: r.i64("not_after"),
                cert_sha256: first_cert_sha256(&r.str("cert_pem")).unwrap_or_default(),
            };
            (r.i64("node_id"), c)
        })
        .collect();
    let orders: BTreeMap<i64, OrderRow> = at(3)
        .iter()
        .filter_map(|r| {
            let phase = phase_of(&r.str("phase"))?;
            let state = r.str("state");
            let issued = (phase == Phase::Done)
                .then(|| issued_cert(&state))
                .flatten();
            let view = OrderView {
                key_sha256: r.str("key_sha256"),
                names: r.str("names"),
                phase,
                next_at: r.i64("next_at"),
                attempts: r.i64("attempts"),
                updated_at: r.i64("updated_at"),
                error: r.opt_str("error"),
                issued_until: issued.as_ref().map(|(until, _)| *until),
                issued_sha256: issued.map(|(_, sha)| sha),
            };
            Some((
                r.i64("node_id"),
                OrderRow {
                    view,
                    state,
                    created_at: r.i64("created_at"),
                },
            ))
        })
        .collect();
    let mut work: Vec<Work> = Vec::new();
    for row in at(0).iter() {
        let req = TlsRequest {
            node_id: row.i64("node_id"),
            csr_pem: row.str("csr_pem"),
            key_sha256: row.str("key_sha256"),
            names: row.str("names"),
            created_at: row.i64("created_at"),
            sig: row.str("sig"),
        };
        let node = nodes.get(&req.node_id);
        let block = node.and_then(|(n, _)| blocks.get(&n.block_id));
        let order = orders.get(&req.node_id);
        match check_request(&req, node, block, &domains, &signers) {
            Err(why) => {
                if let Some(p) = refuse(svc, r, &req, order, &why, now).await {
                    fail(p);
                }
            }
            Ok(csr) => {
                let cert = certs.get(&req.node_id);
                let p = plan(
                    &req.key_sha256,
                    &req.names,
                    cert,
                    order.map(|o| &o.view),
                    now,
                );
                let rank = match p {
                    Plan::Nothing => continue,
                    Plan::Write => (0, 0),
                    Plan::Step => (1, order.map_or(0, |o| o.view.next_at)),
                    Plan::Start => (2, cert.map_or(0, |c| c.not_after)),
                };
                work.push(Work {
                    req,
                    csr,
                    plan: p,
                    rank,
                });
            }
        }
    }
    work.sort_by_key(|w| w.rank);
    work.truncate(MAX_STEPS_PER_TICK);
    for w in work {
        let order = orders.get(&w.req.node_id);
        if let Some(p) = run(svc, r, &w, order, now).await {
            fail(p);
        }
    }
    problems
}

fn phase_of(s: &str) -> Option<Phase> {
    serde_json::from_value(serde_json::Value::String(s.to_string())).ok()
}

/// When a done order's certificate ends, and its SHA-256 (hex), from the order's state.
fn issued_cert(state: &str) -> Option<(i64, String)> {
    let st: OrderState = serde_json::from_str(state).ok()?;
    let chain = st.chain_pem?;
    let first = azlin_proto::der::pem_blocks(&chain, "CERTIFICATE")?
        .into_iter()
        .next()?;
    let until = x509::validity(&first).map(|(_, until)| until)?;
    Some((until, azlin_proto::hex(&azlin_proto::sha256(&first))))
}

/// SHA-256 (hex) of the first certificate in `pem`.
fn first_cert_sha256(pem: &str) -> Option<String> {
    let first = azlin_proto::der::pem_blocks(pem, "CERTIFICATE")?
        .into_iter()
        .next()?;
    Some(azlin_proto::hex(&azlin_proto::sha256(&first)))
}

/// The challenge zone the renewer writes into.
fn zone(r: &Renewer) -> ChallengeZone<'_> {
    ChallengeZone {
        http: r.http.as_ref(),
        api: r.dns_api.clone(),
        zone_id: r.zone_id.clone(),
        zone_name: r.zone_name.clone(),
        token: r.zone_token.clone(),
    }
}

/// A request that does not count: a failed order row that says why, written (and reported) only
/// when it is not already there, so a broken request is said once and not every tick.
async fn refuse<H: HttpPost>(
    svc: &Service<H>,
    r: &Renewer,
    req: &TlsRequest,
    order: Option<&OrderRow>,
    why: &str,
    now: i64,
) -> Option<String> {
    let error = format!("the request is refused: {why}");
    let said = order.is_some_and(|o| {
        o.view.phase == Phase::Failed
            && o.view.key_sha256 == req.key_sha256
            && o.view.names == req.names
            && o.view.error.as_deref() == Some(error.as_str())
    });
    if said {
        return None;
    }
    let dns = zone(r);
    // an order still running for an earlier request leaves no TXT record behind
    if let Some(o) = order.filter(|o| !o.view.phase.finished()) {
        if let Ok(mut old) = serde_json::from_str::<OrderState>(&o.state) {
            old.cleanup(&dns).await;
            for n in old.notes.drain(..) {
                log_err(&format!("tls: node {}: {n}", req.node_id));
            }
        }
    }
    let mut st = OrderState::new(&r.directory, &req.name_list());
    st.phase = Phase::Failed;
    st.error = Some(error.clone());
    let guard = order.map_or(-1, |o| o.view.updated_at);
    if let Err(e) = persist(svc, req, &st, 0, now, now, guard).await {
        log_err(&format!("tls: node {}: acme_orders: {e}", req.node_id));
    }
    Some(format!("tls: node {}: {error}", req.node_id))
}

/// One node's work: a new order's first step, the next step, or a lost write. Answers the problem
/// to report when the order failed this tick.
async fn run<H: HttpPost>(
    svc: &Service<H>,
    r: &Renewer,
    w: &Work,
    order: Option<&OrderRow>,
    now: i64,
) -> Option<String> {
    let id = w.req.node_id;
    let dns = zone(r);
    let cx = Ctx {
        http: r.http.as_ref(),
        key: r.key.as_ref(),
        dns: &dns,
        csr_der: &w.csr.der,
        timing: r.timing,
    };
    let carried = order.and_then(|o| {
        serde_json::from_str::<OrderState>(&o.state)
            .ok()
            .map(|st| (st, o.view.attempts, o.created_at))
    });
    let (mut st, mut attempts, created_at) = match (w.plan, carried) {
        (Plan::Step | Plan::Write, Some(x)) => x,
        _ => {
            // a new order; one still running for an earlier request leaves no TXT record behind
            if let Some(o) = order.filter(|o| !o.view.phase.finished()) {
                if let Ok(mut old) = serde_json::from_str::<OrderState>(&o.state) {
                    old.cleanup(&dns).await;
                    for n in old.notes.drain(..) {
                        log_err(&format!("tls: node {id}: {n}"));
                    }
                }
            }
            (OrderState::new(&r.directory, &w.req.name_list()), 0, now)
        }
    };
    let was_failed = st.phase == Phase::Failed;
    if w.plan != Plan::Write {
        match st.step(&cx, now).await {
            Ok(()) => attempts = 0,
            Err(e) => {
                attempts = attempts.saturating_add(1);
                if attempts >= MAX_ATTEMPTS {
                    let why = format!("{attempts} tries in a row failed, the last: {e}");
                    st.fail(&dns, why).await;
                } else {
                    log_err(&format!(
                        "tls: node {id}: {e}; tried again at the next tick"
                    ));
                }
            }
        }
    }
    for n in st.notes.drain(..) {
        log_err(&format!("tls: node {id}: {n}"));
    }
    if st.phase == Phase::Done {
        let chain = st.chain_pem.clone().unwrap_or_default();
        match write_cert(svc, &w.req, &w.csr, &chain, now).await {
            Ok(until) => log_err(&format!(
                "tls: node {id}'s certificate for {} is renewed until {}",
                w.req.names,
                azlin_proto::time::rfc3339(until)
            )),
            // the order stays done: the next tick writes it again
            Err(Written::Lost(e)) => log_err(&format!("tls: node {id}: tls_node_certs: {e}")),
            Err(Written::Refused(e)) => {
                st.phase = Phase::Failed;
                st.error = Some(e);
            }
        }
    }
    let guard = order.map_or(-1, |o| o.view.updated_at);
    if let Err(e) = persist(svc, &w.req, &st, attempts, created_at, now, guard).await {
        log_err(&format!("tls: node {id}: acme_orders: {e}"));
    }
    if st.phase == Phase::Failed && !was_failed {
        let why = st.error.as_deref().unwrap_or("no reason given");
        return Some(format!("tls: node {id}: the renewal failed: {why}"));
    }
    None
}

/// Why a done order's chain did not reach `tls_node_certs`.
enum Written {
    /// The database did not take it: tried again at the next tick.
    Lost(String),
    /// The chain is not what was asked for: the order fails.
    Refused(String),
}

/// The chain into `tls_node_certs`, once it certifies the request's key and has not ended; its
/// end.
async fn write_cert<H: HttpPost>(
    svc: &Service<H>,
    req: &TlsRequest,
    csr: &Csr,
    chain: &str,
    now: i64,
) -> Result<i64, Written> {
    let first = azlin_proto::der::pem_blocks(chain, "CERTIFICATE")
        .and_then(|b| b.into_iter().next())
        .ok_or_else(|| Written::Refused("the CA's chain holds no certificate".into()))?;
    if x509::spki(&first).as_deref() != Some(csr.spki.as_slice()) {
        return Err(Written::Refused(
            "the CA certified another key than the node's".into(),
        ));
    }
    let (not_before, not_after) = x509::validity(&first)
        .ok_or_else(|| Written::Refused("the certificate has no validity".into()))?;
    if not_after <= now {
        return Err(Written::Refused("the certificate has already ended".into()));
    }
    let st = node_cert_upsert(
        req.node_id,
        chain,
        &req.key_sha256,
        &req.names,
        not_before,
        not_after,
        now,
    );
    svc.dbs
        .ctl
        .execute_many(&[st])
        .await
        .map_err(|e| Written::Lost(e.to_string()))?;
    Ok(not_after)
}

/// The node's `acme_orders` row, replaced whole unless another tick changed it since it was read
/// (`guard`: the `updated_at` read, -1 for none).
async fn persist<H: HttpPost>(
    svc: &Service<H>,
    req: &TlsRequest,
    st: &OrderState,
    attempts: i64,
    created_at: i64,
    now: i64,
    guard: i64,
) -> Result<(), String> {
    let state = serde_json::to_string(st).map_err(|e| e.to_string())?;
    let stmt = Stmt::new(
        "insert into acme_orders(node_id, key_sha256, names, phase, state, attempts, next_at, error, created_at, updated_at) values(?,?,?,?,?,?,?,?,?,?) on conflict(node_id) do update set key_sha256 = excluded.key_sha256, names = excluded.names, phase = excluded.phase, state = excluded.state, attempts = excluded.attempts, next_at = excluded.next_at, error = excluded.error, created_at = excluded.created_at, updated_at = excluded.updated_at where acme_orders.updated_at = ?",
        args![
            req.node_id,
            req.key_sha256.as_str(),
            req.names.as_str(),
            st.phase.as_str(),
            state,
            attempts,
            st.next_at,
            st.error.clone(),
            created_at,
            now,
            guard
        ],
    );
    svc.dbs
        .ctl
        .execute_many(&[stmt])
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

//! The operator's view (§7.8): `azctl status / logs / report / disks / repair / capacity / reports /
//! trace / watch`, all from the laptop, reading Turso and the nodes' admin endpoints. Every command
//! builds its document first (iso/docs/AZCTL-JSON.md) and renders the text from it; the pure
//! builders (`node_row`, `block_status`, `capacity_block`, ...) take rows and are tested without
//! Turso.

use std::collections::BTreeMap;
use std::time::Duration;

use azlin_proto::alerts::{Alert, Class, Notice};
use azlin_proto::args;
use azlin_proto::control::{
    rows, Block, Node, NodeStatus, CAPACITY_ORDER, CAPACITY_STOP_PLACING, CAPACITY_WARN,
    FILL_TARGET,
};
use azlin_proto::paging::{self, BlockVerdict, HEARTBEAT_DOWN_SECS};
use azlin_proto::rowsig;
use azlin_proto::time::{parse_duration_secs, rfc3339, ymd};
use azlin_proto::watcher;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::config::{secret_name, CtlConfig};
use super::control::Ctl;
use super::out::{self, Action};
use super::target::{Target, TargetKind, Targets};
use super::{dev, keychain};
use azinit::util::{human_bytes, human_secs, now};

const DAY: i64 = 86_400;

/// The most events one `logs` query returns: with each message at most
/// [`azlin_proto::stmts::EVENT_MESSAGE_MAX`], a page stays under sqld's 10 MB answer.
const EVENTS_LIMIT: usize = 1000;

pub struct Ops {
    pub ctl: Ctl,
    pub env: String,
    pub cfg: CtlConfig,
    pub http: reqwest::Client,
    /// Heartbeat age that counts as down (the dev environment heartbeats every 10 s).
    pub down_secs: azlin_proto::units::Secs,
}

/// A node's admin port as azctl reaches it (ENTERPRISE27 B01): its `https://` URL and a TLS client
/// that takes only a certificate with the key of the node's `nodes` row (`sign_pubkey`, the node's
/// identity; no CA). Plain HTTP is never spoken to it.
#[derive(Clone)]
pub struct AdminEndpoint {
    pub url: String,
    /// Takes only the certificate with the node's key.
    client: reqwest::Client,
}

/// What a node's admin port answered.
#[derive(Debug, Clone)]
pub struct AdminAnswer {
    pub status: u16,
    pub body: String,
    /// The token's start and end, from an accepted request's headers.
    pub lifetime: Option<(i64, i64)>,
    /// The node refused the token, and why: expired, or wrong (X-AR3-NA4: one reading of the 401).
    pub refusal: Option<azlin_proto::admin_token::Refusal>,
}

impl AdminEndpoint {
    /// The endpoint at `url` for the node whose key is `sign_pubkey` (base64, as the row has it).
    pub fn new(url: String, sign_pubkey: &str) -> Result<AdminEndpoint, String> {
        let key = azlin_proto::keys::ed::verifying_key_from_b64(sign_pubkey)
            .map_err(|e| format!("{url}: the node's key in its nodes row: {e}"))?
            .to_bytes();
        AdminEndpoint::for_key(url, key)
    }

    /// The endpoint at `url` whose certificate must carry `key`.
    pub fn for_key(url: String, key: [u8; 32]) -> Result<AdminEndpoint, String> {
        if !url.starts_with("https://") {
            return Err(format!("{url}: the admin port speaks TLS only (https://)"));
        }
        let tls = azinit::s3d::cluster::tls::admin_client_config(key)?;
        let client = super::http::builder(super::http::DEFAULT_TIMEOUT)
            .use_preconfigured_tls(tls)
            .build()
            .map_err(|e| format!("the admin port's TLS client: {e}"))?;
        Ok(AdminEndpoint { url, client })
    }

    /// The pinned client.
    pub fn client(&self) -> &reqwest::Client {
        &self.client
    }

    pub fn get(&self, path: &str) -> reqwest::RequestBuilder {
        self.client.get(format!("{}{path}", self.url))
    }

    pub fn post(&self, path: &str) -> reqwest::RequestBuilder {
        self.client.post(format!("{}{path}", self.url))
    }

    /// One request with `bearer`; the answer with the token's life when the node said it.
    pub async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&Value>,
        bearer: Option<&str>,
        timeout: Duration,
    ) -> Result<AdminAnswer, String> {
        let mut r = self
            .client
            .request(method, format!("{}{path}", self.url))
            .timeout(timeout);
        if let Some(b) = body {
            r = r.json(b);
        }
        if let Some(t) = bearer {
            r = r.bearer_auth(t);
        }
        let resp = r.send().await.map_err(|e| admin_error(&self.url, &e))?;
        let status = resp.status().as_u16();
        let header = |h: &str| {
            resp.headers()
                .get(h)
                .and_then(|v| v.to_str().ok())
                .map(String::from)
        };
        use azlin_proto::admin_token as at;
        let lifetime = at::lifetime_of(
            header(at::HEADER_SET_AT).as_deref(),
            header(at::HEADER_EXPIRES_AT).as_deref(),
        );
        let refusal = at::refusal(status, header(at::HEADER_STATE).as_deref());
        let body = azinit::util::http::text_capped(resp, azinit::util::http::ANSWER_MAX)
            .await
            .unwrap_or_default();
        Ok(AdminAnswer {
            status,
            body,
            lifetime,
            refusal,
        })
    }
}

/// The admin endpoint of a node of the local stack (`dev up`): its port on 127.0.0.1 and the key
/// of the seed in the node.toml the stack wrote beside it (`<dir>/node.toml`).
pub fn dev_admin(nd: &super::dev::DevNode) -> Result<AdminEndpoint, String> {
    let path = std::path::Path::new(&nd.dir).join("node.toml");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let toml = azlin_proto::node_toml::NodeToml::parse(&text)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let key = toml.seed.identity().verifying_key().to_bytes();
    AdminEndpoint::for_key(format!("https://127.0.0.1:{}", nd.admin), key)
}

/// Waits up to `timeout` until a local node's admin port answers `/health`: with 200 (`healthy`),
/// or at all (a node that runs but is not ready yet).
pub async fn dev_admin_wait(nd: &super::dev::DevNode, timeout: Duration, healthy: bool) -> bool {
    let Ok(ep) = dev_admin(nd) else {
        return false;
    };
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let probe = ep.get("/health").timeout(Duration::from_secs(2));
        if let Ok(r) = probe.send().await {
            if !healthy || r.status().is_success() {
                return true;
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// A failed admin request with its cause (a TLS refusal says so: the certificate is not the
/// node's key).
fn admin_error(url: &str, e: &reqwest::Error) -> String {
    let mut chain = e.to_string();
    let mut src = std::error::Error::source(e);
    while let Some(s) = src {
        chain.push_str(&format!(": {s}"));
        src = std::error::Error::source(s);
    }
    format!("{url}: {chain}")
}

fn col(r: &BTreeMap<String, String>, c: &str) -> String {
    r.get(c).cloned().unwrap_or_default()
}

fn int(r: &BTreeMap<String, String>, c: &str) -> i64 {
    r.get(c).and_then(|x| x.parse().ok()).unwrap_or(0)
}

fn opt_int(r: &BTreeMap<String, String>, c: &str) -> Option<i64> {
    r.get(c).and_then(|x| x.parse().ok())
}

fn opt_str(r: &BTreeMap<String, String>, c: &str) -> Option<String> {
    r.get(c).filter(|x| !x.is_empty()).cloned()
}

impl Ops {
    pub fn new(cfg: CtlConfig, env: String) -> anyhow::Result<Ops> {
        let ctl = if super::env::Env::of(&env).is_dev() {
            dev::dev_ctl(&dev::load_dev()?)
        } else {
            Ctl::connect(&cfg, &env)?
        };
        let down_secs = if super::env::Env::of(&env).is_dev() {
            azlin_proto::units::Secs::new(30)
        } else {
            HEARTBEAT_DOWN_SECS
        };
        Ok(Ops {
            ctl,
            env,
            cfg,
            http: super::testing::http_client(),
            down_secs,
        })
    }

    /// The admin endpoint of a node: the dev environment knows its ports; elsewhere `<host>:9100`.
    /// Always `https://`: the admin port speaks TLS only (ENTERPRISE27 B01).
    pub fn admin_url(&self, n: &Node) -> String {
        if super::env::Env::of(&self.env).is_dev() {
            if let Ok(d) = dev::load_dev() {
                if let Some(dn) = d.nodes.iter().find(|x| x.name == n.name) {
                    return format!("https://127.0.0.1:{}", dn.admin);
                }
            }
        }
        let host = n
            .public_url
            .split("://")
            .nth(1)
            .unwrap_or(&n.public_url)
            .split([':', '/'])
            .next()
            .unwrap_or("");
        let port = self
            .cfg
            .envs
            .get(&self.env)
            .and_then(|e| e.admin_port)
            .unwrap_or(9100);
        format!("https://{host}:{port}")
    }

    /// The admin endpoint for a request that carries the admin token (AZLINSEC17 F10, B01):
    /// outside dev the node's `nodes` row must carry the signature of the keychain's generation (or
    /// of the one an unfinished rotation keeps in `-next`), so a Turso writer who changed its
    /// address or key does not collect the token. The address and the key the TLS connection must
    /// meet are the row's as read and checked here. Any row while Turso has no generation yet.
    pub async fn checked_admin(&self, n: &Node) -> Result<AdminEndpoint, String> {
        if super::env::Env::of(&self.env).is_dev() {
            return AdminEndpoint::new(self.admin_url(n), &n.sign_pubkey);
        }
        let sql = "select * from nodes where id = ?";
        let found = self.ctl.client.query(sql, args![n.id]).await;
        let found = found.map_err(|e| e.to_string())?;
        let r = found
            .first()
            .ok_or_else(|| format!("{}: no nodes row", n.name))?;
        let (row, sig) = (rows::row_node(r), rows::row_sig(r));
        let gens = self.ctl.generations().await.map_err(|e| e.to_string())?;
        admin_row_check(&self.ctl, !gens.is_empty(), &row, &sig)
            .map_err(|why| format!("{}: {why}", n.name))?;
        AdminEndpoint::new(self.admin_url(&row), &row.sign_pubkey)
    }

    pub fn admin_token(&self, n: &Node) -> Option<String> {
        if super::env::Env::of(&self.env).is_dev() {
            if let Ok(d) = dev::load_dev() {
                return d
                    .nodes
                    .iter()
                    .find(|x| x.name == n.name)
                    .map(|x| x.admin_token.expose_owned());
            }
        }
        self.ctl.node_admin_token(&n.name)
    }

    pub async fn admin_get(&self, n: &Node, path: &str) -> Result<String, String> {
        let get = reqwest::Method::GET;
        let (st, text) = self
            .admin_send(n, get, path, None, Duration::from_secs(5))
            .await?;
        if (200..300).contains(&st) {
            Ok(text)
        } else {
            Err(format!("{st}: {}", text.trim()))
        }
    }

    /// [`Ops::admin_get`] read as the node's document type `T` (azlin_proto::admin_doc): an
    /// error when the node does not answer or its answer is not a `T`, never a default.
    pub async fn admin_doc<T: serde::de::DeserializeOwned>(
        &self,
        n: &Node,
        path: &str,
    ) -> Result<T, String> {
        let text = self.admin_get(n, path).await?;
        serde_json::from_str(&text).map_err(|e| format!("{} {path}: {e}", n.name))
    }

    /// Node `n`'s `GET /admin/status`.
    pub async fn node_status(
        &self,
        n: &Node,
    ) -> Result<azlin_proto::admin_doc::NodeAdminStatus, String> {
        self.admin_doc(n, "/admin/status").await
    }

    /// One admin request to `n` with its token, `(status, body)`. Its token's life is looked after
    /// on the way (B01): a token past a third of its life is rotated after the answer, an expired
    /// one is renewed through the token master and the request sent once more, and the pending
    /// token of an interrupted `secrets rotate node-admin` is tried when the current one is
    /// refused.
    pub async fn admin_send(
        &self,
        n: &Node,
        method: reqwest::Method,
        path: &str,
        body: Option<&Value>,
        timeout: Duration,
    ) -> Result<(u16, String), String> {
        let ep = self.checked_admin(n).await?;
        let token = self.admin_token(n);
        let send = |token: Option<String>| {
            let (ep, method) = (&ep, method.clone());
            async move { ep.send(method, path, body, token.as_deref(), timeout).await }
        };
        let mut answer = send(token).await?;
        if answer.refusal == Some(azlin_proto::admin_token::Refusal::Expired) {
            super::node_admin::renew_expired(self, n)
                .await
                .map_err(|e| {
                    format!(
                        "{}: the admin token expired and was not renewed: {e:#}",
                        n.name
                    )
                })?;
            say!(
                "{}: the expired admin token was renewed through the token master",
                n.name
            );
            answer = send(self.admin_token(n)).await?;
        } else if answer.refusal.is_some() {
            // an interrupted `secrets rotate node-admin`: the node may take the pending token already
            if let Some(p) = super::node_admin::pending_token(&self.env, &n.name) {
                answer = send(Some(p)).await?;
            }
        }
        let due = answer
            .lifetime
            .is_some_and(|(set, end)| azlin_proto::admin_token::renewal_due(set, end, now()));
        if due {
            if let Err(e) = super::node_admin::renew_due(self, n).await {
                say!("{}: the admin token is due for its rotation, which did not go through now: {e:#}", n.name);
            }
        }
        Ok((answer.status, answer.body))
    }

    pub async fn fleet(&self) -> anyhow::Result<(Vec<Block>, Vec<Node>, Vec<NodeStatus>)> {
        Ok((
            self.ctl.blocks().await?,
            self.ctl.nodes(None).await?,
            self.ctl.statuses().await?,
        ))
    }

    // ---- status -----------------------------------------------------------------------------------

    /// `status [<block>]`: every block's health and nodes; with a block, each node's live figures
    /// from its `/admin/status`.
    pub async fn status_report(&self, block: Option<&str>) -> anyhow::Result<StatusDoc> {
        let (blocks, nodes, statuses) = self.fleet().await?;
        if let Some(name) = block {
            if !blocks.iter().any(|b| b.name == name) {
                return Err(out::err(out::NOT_FOUND, format!("no block named {name}")));
            }
        }
        let t = now();
        let health = watcher::health(&self.ctl.client, t).await?;
        let mut doc = StatusDoc {
            control_url: self.ctl.url.clone(),
            blocks: Vec::new(),
            open_pages: Vec::new(),
        };
        for b in blocks
            .iter()
            .filter(|b| block.map(|x| x == b.name).unwrap_or(true))
        {
            let verdict = health
                .iter()
                .find(|h| h.block_id == b.id)
                .map(|h| paging::assess_with(h, self.down_secs));
            let mut bs = block_status(b, &nodes, &statuses, verdict.as_ref(), t, self.down_secs);
            if block.is_some() {
                for row in bs.nodes.iter_mut() {
                    let Some(n) = nodes.iter().find(|n| n.id == row.id) else {
                        continue;
                    };
                    match self.node_status(n).await {
                        Ok(v) => row.live = Some(live_from(&v)),
                        Err(e) => row.live_error = Some(e),
                    }
                }
            }
            doc.blocks.push(bs);
        }
        let open = self
            .ctl
            .rows(
                "select kind, message, sent_at from pages where resolved_at is null",
                vec![],
            )
            .await?;
        doc.open_pages = open
            .iter()
            .map(|p| OpenPage {
                kind: col(p, "kind"),
                message: col(p, "message"),
                sent_at: int(p, "sent_at"),
            })
            .collect();
        Ok(doc)
    }

    // ---- logs -------------------------------------------------------------------------------------

    /// `logs` without `--follow`: the rollups (past the 3 days of raw events), the archives
    /// (`--raw`), the events, and with `--node` the node's live ring.
    pub async fn logs_doc(
        &self,
        node: Option<&str>,
        level: Option<&str>,
        since: &str,
        raw: bool,
    ) -> anyhow::Result<LogsDoc> {
        let secs = parse_duration_secs(since)
            .map(azlin_proto::units::Secs::to_i64)
            .ok_or_else(|| out::err(out::USAGE, format!("bad --since {since}")))?;
        let t = now();
        let nodes = self.ctl.nodes(None).await?;
        let node_id = node_id_of(&nodes, node)?;
        let mut doc = LogsDoc {
            since_secs: secs,
            node: node.map(String::from),
            level: level.map(String::from),
            rollups: Vec::new(),
            events: Vec::new(),
            ring: None,
            truncated: false,
        };
        if secs > 3 * DAY {
            doc.rollups = self.rollups(&nodes, t - secs, level, node_id).await?;
            if raw {
                doc.events.extend(
                    self.archive_events(t - secs, level, node_id, &nodes)
                        .await?,
                );
            }
        }
        let (events, _, truncated) = self
            .events_after(&nodes, t - secs, 0, level, node_id)
            .await?;
        doc.events.extend(events);
        doc.truncated = truncated;
        if let Some(n) = node {
            let nd = nodes
                .iter()
                .find(|x| x.name == n)
                .ok_or_else(|| out::err(out::NOT_FOUND, format!("no node {n}")))?;
            doc.ring = Some(match self.admin_get(nd, "/admin/logs").await {
                Ok(ring) => LogRing {
                    node: n.to_string(),
                    lines: last_lines(&ring, 200),
                    error: None,
                },
                Err(e) => LogRing {
                    node: n.to_string(),
                    lines: Vec::new(),
                    error: Some(e),
                },
            });
        }
        Ok(doc)
    }

    /// `logs --follow`: the events as they arrive, every 2 s (text lines, or JSON lines).
    pub async fn logs_follow(
        &self,
        node: Option<&str>,
        level: Option<&str>,
        since: &str,
    ) -> anyhow::Result<()> {
        let secs = parse_duration_secs(since)
            .map(azlin_proto::units::Secs::to_i64)
            .ok_or_else(|| out::err(out::USAGE, format!("bad --since {since}")))?;
        let t = now();
        let nodes = self.ctl.nodes(None).await?;
        let node_id = node_id_of(&nodes, node)?;
        if secs > 3 * DAY {
            let rollups = self.rollups(&nodes, t - secs, level, node_id).await?;
            if out::json() {
                for r in &rollups {
                    out::line(&RollupLine {
                        kind_tag: "rollup",
                        rollup: r,
                    })?;
                }
            } else {
                out_text!("{}", rollups_text(&rollups));
            }
        }
        let mut last_id = 0;
        let mut failures = 0u32;
        loop {
            let read = self
                .events_after(&nodes, t - secs, last_id, level, node_id)
                .await;
            let (events, max_id, _) = match read {
                Ok(r) => {
                    failures = 0;
                    r
                }
                Err(e) => {
                    // a Turso blip does not end the follow (M7)
                    failures += 1;
                    let wait = out::loop_failed("logs", failures, e)?;
                    if crate::ctx::sleep(wait).await {
                        return Ok(());
                    }
                    continue;
                }
            };
            last_id = last_id.max(max_id);
            for e in &events {
                if out::json() {
                    out::line(&EventLine::of(e))?;
                } else {
                    outln!("{}", event_text(e));
                }
            }
            // a cancelled follow ends between rounds, with the events it showed
            if crate::ctx::sleep(Duration::from_secs(2)).await {
                return Ok(());
            }
        }
    }

    async fn rollups(
        &self,
        nodes: &[Node],
        since: i64,
        level: Option<&str>,
        node_id: Option<i64>,
    ) -> anyhow::Result<Vec<LogRollup>> {
        let rows = self.ctl.rows("select day, node_id, level, kind, count, first_at, last_at, sample from event_rollups where day >= ? order by day, node_id, level, kind", args![ymd(since)]).await?;
        Ok(rows
            .iter()
            .filter(|r| {
                level_ok(level, &col(r, "level"))
                    && node_id
                        .map(|id| opt_int(r, "node_id") == Some(id))
                        .unwrap_or(true)
            })
            .map(|r| LogRollup {
                day: col(r, "day"),
                node: name_of(nodes, int(r, "node_id")),
                level: col(r, "level"),
                kind: col(r, "kind"),
                count: int(r, "count"),
                sample: col(r, "sample"),
            })
            .collect())
    }

    /// The raw events after `last_id` (oldest first, at most [`EVENTS_LIMIT`]), the largest id seen,
    /// and whether the limit cut the answer.
    async fn events_after(
        &self,
        nodes: &[Node],
        since: i64,
        last_id: i64,
        level: Option<&str>,
        node_id: Option<i64>,
    ) -> anyhow::Result<(Vec<LogEvent>, i64, bool)> {
        let seen = azlin_proto::watcher::SEEN_AT;
        let rows = self.ctl.rows(&format!("select id, node_id, at, level, kind, message, count from node_events where {seen} >= ? and id > ? order by {seen}, id limit {EVENTS_LIMIT}"), args![since, last_id]).await?;
        let truncated = rows.len() >= EVENTS_LIMIT;
        let mut max_id = last_id;
        let mut events = Vec::new();
        for r in rows {
            let id = int(&r, "id");
            max_id = max_id.max(id);
            let nid = int(&r, "node_id");
            if !level_ok(level, &col(&r, "level")) || node_id.map(|x| x != nid).unwrap_or(false) {
                continue;
            }
            events.push(LogEvent {
                id: Some(id),
                at: int(&r, "at"),
                node: name_of(nodes, nid),
                level: col(&r, "level"),
                kind: col(&r, "kind"),
                message: col(&r, "message"),
                count: opt_int(&r, "count").unwrap_or(1),
                source: "events".into(),
            });
        }
        Ok((events, max_id, truncated))
    }

    /// The events of the brotli NDJSON archives in the ops bucket since `since` (`--raw`).
    async fn archive_events(
        &self,
        since: i64,
        level: Option<&str>,
        node_id: Option<i64>,
        nodes: &[Node],
    ) -> anyhow::Result<Vec<LogEvent>> {
        let rows = self
            .ctl
            .rows(
                "select block_id, day, object_key from event_archives where day >= ? order by day",
                args![ymd(since)],
            )
            .await?;
        let blocks = self.ctl.blocks().await?;
        let mut events = Vec::new();
        let Some(master) = self.ctl.token_master().ok() else {
            if !rows.is_empty() {
                say!("(archives need the token master to mint credentials; `azctl secrets pull`)");
            }
            return Ok(events);
        };
        let bucket = self
            .ctl
            .rows(
                "select value from node_config where key = 'ops_bucket'",
                vec![],
            )
            .await?
            .first()
            .and_then(|r| r.get("value").cloned())
            .unwrap_or_else(|| "azlin-ops".into());
        for r in rows {
            let bid = int(&r, "block_id");
            let Some(b) = blocks.iter().find(|b| b.id == bid) else {
                continue;
            };
            let creds = self.ctl.issue_creds(
                &master,
                bid as u32,
                &bucket,
                "d_ops",
                azlin_proto::creds::Perms::Ro,
                Some("ctl".into()),
            );
            let c = azlin_proto::s3req::S3Client::new(&b.endpoint, &bucket, &creds);
            let key = col(&r, "object_key");
            let (st, _, body) =
                super::testing::send(&self.http, c.get_object(now(), &key, None, vec![])).await?;
            if st != 200 {
                say!("--- archive {key}: {st} ---");
                continue;
            }
            let mut text = Vec::new();
            std::io::Read::read_to_end(&mut brotli::Decompressor::new(&body[..], 4096), &mut text)?;
            for line in String::from_utf8_lossy(&text).lines() {
                let Ok(v) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                let nid = v["node_id"].as_i64().unwrap_or(0);
                let lv = v["level"].as_str().unwrap_or("");
                if !level_ok(level, lv) || node_id.map(|x| x != nid).unwrap_or(false) {
                    continue;
                }
                events.push(LogEvent {
                    id: None,
                    at: v["at"].as_i64().unwrap_or(0),
                    node: name_of(nodes, nid),
                    level: lv.to_string(),
                    kind: v["kind"].as_str().unwrap_or("").to_string(),
                    message: v["message"].as_str().unwrap_or("").to_string(),
                    count: v["count"].as_i64().unwrap_or(1),
                    source: "archive".into(),
                });
            }
        }
        Ok(events)
    }

    // ---- the daily report -------------------------------------------------------------------------

    pub async fn report_doc(&self) -> anyhow::Result<ReportDoc> {
        let t = now();
        let (blocks, nodes, statuses) = self.fleet().await?;
        let yesterday = ymd(t - DAY);
        // uptime per block yesterday: hours with block stats (the leader writes them every 5 min)
        let mut uptime = Vec::new();
        for b in &blocks {
            let hours = self.ctl.rows("select count(*) as n from stats_rollups where block_id = ? and period = 'hour' and at >= ? and at < ?", args![b.id, t - 2 * DAY + (t % DAY), t - DAY + (t % DAY)]).await?;
            let n = hours.first().map(|r| int(r, "n")).unwrap_or(0);
            let raw = self.ctl.rows("select count(distinct at / 3600) as n from block_stats where block_id = ? and at >= ? and at < ?", args![b.id, t - 2 * DAY + (t % DAY), t - DAY + (t % DAY)]).await?;
            let n2 = raw.first().map(|r| int(r, "n")).unwrap_or(0);
            let hours = (n + n2).min(24);
            uptime.push(Uptime {
                block: b.name.clone(),
                hours,
                percent: hours as f64 / 24.0 * 100.0,
            });
        }
        // nodes down now
        let nodes_down: Vec<NodeDown> = nodes
            .iter()
            .filter_map(|n| {
                // the heartbeat's age on the control database's clock (ARCH27 K8 PATTERN)
                let age = statuses
                    .iter()
                    .find(|s| s.node_id == n.id)
                    .and_then(|s| s.age_at(t));
                let down = age.map(|a| a > self.down_secs.to_i64()).unwrap_or(true);
                down.then(|| NodeDown {
                    name: n.name.clone(),
                    last_heartbeat_age_secs: age,
                    over_a_day: age.map(|a| a > DAY).unwrap_or(true),
                })
            })
            .collect();
        // errors by kind (yesterday's rollups + raw)
        let rows = self.ctl.rows("select level, kind, sum(count) as n from event_rollups where day = ? and level in ('error','warn') group by level, kind order by n desc", args![yesterday.clone()]).await?;
        let seen = azlin_proto::watcher::SEEN_AT;
        let raw = self.ctl.rows(&format!("select level, kind, sum(count) as n from node_events where {seen} >= ? and {seen} < ? and level in ('error','warn') group by level, kind order by n desc"), args![t - DAY - (t % DAY), t - (t % DAY)]).await?;
        let mut by_kind: BTreeMap<(String, String), i64> = BTreeMap::new();
        for r in rows.iter().chain(raw.iter()) {
            *by_kind
                .entry((col(r, "level"), col(r, "kind")))
                .or_default() += int(r, "n");
        }
        let errors = by_kind
            .into_iter()
            .map(|((level, kind), count)| ErrorCount { level, kind, count })
            .collect();
        // repairs done
        let repairs = self
            .ctl
            .rows(
                &format!("select count(*) as n from node_events where kind = 'repair_finished' and {seen} >= ?"),
                args![t - DAY],
            )
            .await?;
        let rr = self.ctl.rows("select sum(count) as n from event_rollups where kind = 'repair_finished' and day = ?", args![yesterday.clone()]).await?;
        let repairs_finished = repairs.first().map(|r| int(r, "n")).unwrap_or(0)
            + rr.first().map(|r| int(r, "n")).unwrap_or(0);
        let repairs_running = statuses
            .iter()
            // a node whose repair counts are unknown is not listed as repairing: it is not known to be
            // (the Overview shows the count it could not read; X-AR3-N9)
            .filter(|s| s.repair_left().known().is_some_and(|n| n > 0))
            .map(|s| RepairRunning {
                node: name_of(&nodes, s.node_id),
                missing_pieces: s.missing_pieces.unwrap_or(0),
                pg_short_groups: s.pg_short_groups.unwrap_or(0),
                eta_secs: s.repair_eta.unwrap_or(0),
            })
            .collect();
        let disks_worsening = self.worsening_disks().await?;
        let disks_failed = statuses
            .iter()
            .filter_map(|s| {
                let disks = split_list(s.failed_disks.as_deref());
                (!disks.is_empty()).then(|| FailedDisks {
                    node: name_of(&nodes, s.node_id),
                    disks,
                })
            })
            .collect();
        let capacity = self.capacity_doc().await?;
        // signups (paid checkouts approved since yesterday 00:00 UTC: the payment side keeps the
        // day only, D37) and cancellations; drives of the pool (not handed out) and the ones it
        // retired are no customers
        let since = azlin_proto::time::day_start(t) - DAY;
        let s = self.ctl.rows("select (select count(*) from checkouts where status in ('approved', 'reversed') and approved_at >= ?) as signups, sum(case when deleted_at >= ? and status != 'retired' then 1 else 0 end) as cancellations, sum(case when status not in ('pool', 'retired') then 1 else 0 end) as total from drives", args![since, since]).await?;
        let drives = s
            .first()
            .map(|r| DriveCounts {
                signups_24h: int(r, "signups"),
                cancellations_24h: int(r, "cancellations"),
                total: int(r, "total"),
            })
            .unwrap_or_default();
        let reports = self.ctl.rows("select id, category, received_at from reports where status = 'open' order by received_at", vec![]).await?;
        let open_reports = reports
            .iter()
            .map(|r| OpenReport {
                id: int(r, "id"),
                category: col(r, "category"),
                received_at: int(r, "received_at"),
            })
            .collect();
        // expiries: long-lived keys and block secrets
        let keys = self.ctl.rows("select id, bucket, expires_at from access_keys where revoked_at is null and expires_at < ? order by expires_at", args![t + 14 * DAY]).await?;
        let expiring_keys = keys
            .iter()
            .map(|k| ExpiringKey {
                id: col(k, "id"),
                bucket: col(k, "bucket"),
                expires_at: int(k, "expires_at"),
            })
            .collect();
        let mut block_secrets = Vec::new();
        for b in &blocks {
            let last = self
                .ctl
                .rows(
                    "select max(not_after) as until from block_secrets where block_id = ?",
                    args![b.id],
                )
                .await?;
            let until = last.first().map(|r| int(r, "until")).unwrap_or(0);
            if until - t < 14 * DAY {
                block_secrets.push(SealedUntil {
                    block: b.name.clone(),
                    sealed_until: until,
                });
            }
        }
        // pending releases
        let releases = self
            .ctl
            .rows(
                "select distinct version from releases order by created_at desc limit 5",
                vec![],
            )
            .await?;
        let running: Vec<String> = statuses.iter().filter_map(|s| s.release.clone()).collect();
        let pending_releases = releases
            .iter()
            .filter_map(|r| r.get("version").cloned())
            .filter(|v| !running.contains(v))
            .collect();
        let pages = self
            .ctl
            .rows(
                "select kind, message from pages where sent_at >= ?",
                args![t - DAY],
            )
            .await?;
        let pages_24h = pages
            .iter()
            .map(|p| PageLine {
                kind: col(p, "kind"),
                message: col(p, "message"),
            })
            .collect();
        Ok(ReportDoc {
            date: ymd(t),
            env: self.env.clone(),
            uptime,
            nodes_down,
            errors,
            repairs_finished,
            repairs_running,
            disks_worsening,
            disks_failed,
            capacity,
            drives,
            open_reports,
            expiring_keys,
            block_secrets,
            pending_releases,
            pages_24h,
            discord: Discord {
                posted: false,
                note: None,
            },
        })
    }

    async fn worsening_disks(&self) -> anyhow::Result<Vec<WorseningDisk>> {
        let rows = self.ctl.rows("select node_id, disk, day, pending, reallocated, healthy from disk_health_daily where day >= ? order by node_id, disk, day", args![ymd(now() - 7 * DAY)]).await?;
        // in the order the control database received the rows, not the node's own stamps: a node
        // whose clock steps back would show its counters falling (X-DELTA-SCHEMA-MONEY2-22)
        let seen = azlin_proto::watcher::SEEN_AT;
        let raw = self.ctl.rows(&format!("select node_id, disk, at, pending, reallocated, healthy from disk_health order by node_id, disk, {seen}"), vec![]).await?;
        let nodes = self.ctl.nodes(None).await?;
        let mut series: BTreeMap<(i64, String), Vec<(i64, i64, bool)>> = BTreeMap::new();
        for r in rows.iter().chain(raw.iter()) {
            series
                .entry((int(r, "node_id"), col(r, "disk")))
                .or_default()
                .push((
                    int(r, "pending"),
                    int(r, "reallocated"),
                    r.get("healthy")
                        .map(|h| h == "1" || h == "true")
                        .unwrap_or(true),
                ));
        }
        let mut out = Vec::new();
        for ((nid, disk), s) in series {
            // a series holds at least the row that made it
            let (Some(first), Some(last)) = (s.first(), s.last()) else {
                continue;
            };
            if last.0 > first.0 || last.1 > first.1 || !last.2 || last.0 > 0 {
                out.push(WorseningDisk {
                    node: name_of(&nodes, nid),
                    disk,
                    pending_from: first.0,
                    pending_to: last.0,
                    reallocated_from: first.1,
                    reallocated_to: last.1,
                    healthy: last.2,
                });
            }
        }
        Ok(out)
    }

    /// The daily report; `discord` tells the alert channels that it is ready. The report itself
    /// stays here: it holds names, figures and customers' counts that no third party gets.
    pub async fn report(&self, discord: bool) -> anyhow::Result<ReportDoc> {
        let mut doc = self.report_doc().await?;
        if discord {
            let ch = super::alerts::Channels::for_env(&self.cfg, &self.env);
            let n = Notice::opening(None, &Alert::plain(Class::DailyReport));
            if ch.is_empty() {
                let note = format!(
                    "no alert channel for env {}; `azctl secrets set {}/watcher.discord_webhook <url>`",
                    self.env, self.env
                );
                say!("({note})");
                doc.discord.note = Some(note);
            } else if super::alerts::send(&self.http, &ch, &n).await {
                doc.discord.posted = true;
            } else {
                doc.discord.note = Some("no alert channel took the notice".to_string());
            }
        }
        Ok(doc)
    }

    /// The operator's moderation key (`<env>/moderation-key`, made on first use): reported link
    /// keys are sealed to it (RCONTROL17 RC14); only this keychain opens them.
    ///
    /// Made only where the keychain says it holds none (X-DELTA-OPS-CMD-25): a key store that
    /// could not be read stops the run, since a key made beside the old one leaves every link key
    /// sealed to the old one unopenable (its public half is published nowhere).
    pub fn moderation_key(&self) -> anyhow::Result<azlin_proto::keys::BoxKey> {
        let name = secret_name(&self.env, "moderation-key");
        let (s, _) = keychain::kept_or_made(&name, "the moderation key", || {
            Ok(azlin_proto::keys::BoxKey::generate().to_b64())
        })?;
        azlin_proto::keys::BoxKey::from_b64(&s).map_err(|e| anyhow::anyhow!("{name}: {e}"))
    }

    // ---- disks, repair, capacity ------------------------------------------------------------------

    /// `disks`: the latest SMART row of every disk, worst first.
    pub async fn disks_doc(&self) -> anyhow::Result<DisksDoc> {
        let nodes = self.ctl.nodes(None).await?;
        let statuses = self.ctl.statuses().await?;
        // the newest row of a disk is the one the control database received last, not the one its
        // node stamped latest (a node whose clock is hours off shows a stale or future row)
        let seen = azlin_proto::watcher::SEEN_AT;
        let rows = self.ctl.rows(&format!("select d.node_id, d.disk, d.at, d.healthy, d.reallocated, d.pending, d.temp_c, d.power_on_hours, d.io_errors from (select *, {seen} as seen from disk_health) d join (select node_id, disk, max({seen}) as seen from disk_health group by node_id, disk) m on d.node_id = m.node_id and d.disk = m.disk and d.seen = m.seen"), vec![]).await?;
        let mut disks: Vec<DiskRow> = rows
            .iter()
            .map(|r| disk_row(r, &nodes, &statuses))
            .collect();
        sort_disks(&mut disks);
        Ok(DisksDoc { disks })
    }

    /// `repair <block>`: repair progress and ETA per node.
    pub async fn repair_doc(&self, block: &str) -> anyhow::Result<RepairDoc> {
        let b = self.ctl.block_by_name(block).await?;
        let nodes = self.ctl.nodes(Some(b.id)).await?;
        let statuses = self.ctl.statuses().await?;
        Ok(RepairDoc {
            block: b.name.clone(),
            k: b.k,
            m: b.m,
            nodes: nodes
                .iter()
                .map(|n| {
                    let st = statuses.iter().find(|s| s.node_id == n.id);
                    let missing = st.and_then(|s| s.missing_pieces).unwrap_or(0);
                    let left = st.and_then(|s| s.repair_left().known()).unwrap_or(0);
                    RepairNode {
                        name: n.name.clone(),
                        missing_pieces: missing,
                        pg_short_groups: st.and_then(|s| s.pg_short_groups).unwrap_or(0),
                        bytes_left: st.and_then(|s| s.repair_bytes_left).unwrap_or(0),
                        rate_bytes_per_sec: st.and_then(|s| s.repair_rate).unwrap_or(0),
                        eta_secs: if left > 0 {
                            st.and_then(|s| s.repair_eta)
                        } else {
                            None
                        },
                        last_scrub_at: st.and_then(|s| s.last_scrub_at).filter(|t| *t > 0),
                    }
                })
                .collect(),
        })
    }

    /// The buckets of the drive pool's drives (made ahead of any purchase, not sold yet). A database
    /// without `drives` (or a column of it) refuses ([`pooled_from`]).
    async fn pooled_buckets(&self) -> anyhow::Result<std::collections::HashSet<String>> {
        let sql = "select bucket from drives where status = 'pool'";
        pooled_from(self.ctl.client.query(sql, vec![]).await)
    }

    /// `capacity`: fill per block against the thresholds, the order date, what to do.
    pub async fn capacity_doc(&self) -> anyhow::Result<CapacityDoc> {
        let (blocks, nodes, statuses) = self.fleet().await?;
        let t = now();
        let pooled = self.pooled_buckets().await?;
        let mut out = Vec::new();
        for b in &blocks {
            let bnodes: Vec<&Node> = nodes.iter().filter(|n| n.block_id == b.id).collect();
            let (used, total): (i64, i64) = bnodes
                .iter()
                .filter_map(|n| statuses.iter().find(|s| s.node_id == n.id))
                .map(|s| (s.disk_used.unwrap_or(0), s.disk_total.unwrap_or(0)))
                .fold((0, 0), |a, x| (a.0 + x.0, a.1 + x.1));
            // quota sold: the drives of the pool are not sold yet (D37, azlin-token pool.rs)
            let quota: i64 = self
                .ctl
                .buckets(Some(b.id))
                .await?
                .iter()
                .filter(|x| x.deleted_at.is_none() && !pooled.contains(&x.name))
                .map(|x| x.quota_bytes.to_i64())
                .sum();
            // growth from the daily rollups of the last 14 days
            let growth = self.ctl.rows("select at, stored_bytes from stats_rollups where block_id = ? and period = 'day' and at >= ? order by at", args![b.id, t - 14 * DAY]).await?;
            let point = |r: &BTreeMap<String, String>| {
                (
                    r.get("at").and_then(|x| x.parse().ok()).unwrap_or(0.0),
                    r.get("stored_bytes")
                        .and_then(|x| x.parse().ok())
                        .unwrap_or(0.0),
                )
            };
            let per_day = growth_per_day(growth.first().map(point), growth.last().map(point));
            out.push(capacity_block(
                b,
                bnodes.len(),
                used,
                total,
                quota,
                per_day,
                t,
            ));
        }
        // a database from before the cold archive shows none
        let cold_rows = self
            .ctl
            .client
            .query(
                "select block_id, count(*) as bundles, sum(bytes) as bytes, sum(case when uploaded_at is null then 1 else 0 end) as pending, max(uploaded_at) as last_upload from cold_bundles group by block_id",
                vec![],
            )
            .await
            .unwrap_or_default();
        let names: Vec<(i64, String)> = blocks.iter().map(|b| (b.id, b.name.clone())).collect();
        Ok(CapacityDoc {
            thresholds: thresholds(),
            suggestions: capacity_suggestions(&out),
            blocks: out,
            cold: cold_of(&cold_rows, &names),
        })
    }

    // ---- content reports and traces ---------------------------------------------------------------

    /// `reports` (the open ones, oldest first) or `reports all` (the last 200, newest first).
    pub async fn reports_doc(&self, all: bool) -> anyhow::Result<ReportsDoc> {
        let rows = self
            .ctl
            .rows(
                if all {
                    "select * from reports order by received_at desc limit 200"
                } else {
                    "select * from reports where status = 'open' order by received_at"
                },
                vec![],
            )
            .await?;
        Ok(ReportsDoc {
            all,
            reports: rows.iter().map(report_row).collect(),
        })
    }

    /// `reports show <id>`: one report, the public link it names, the blocks on that link.
    pub async fn report_show(&self, id: i64) -> anyhow::Result<ReportShowDoc> {
        let r = self
            .ctl
            .rows("select * from reports where id = ?", args![id])
            .await?;
        let r = r
            .first()
            .ok_or_else(|| out::err(out::NOT_FOUND, format!("no report {id}")))?;
        let row = report_row(r);
        let link = self
            .ctl
            .rows(
                "select id, bucket, object_key, expires_at, downloads, created_at, revoked_at from public_links where id = ?",
                args![row.link_id.clone()],
            )
            .await
            .unwrap_or_default();
        let blocks = self
            .ctl
            .rows(
                "select id, reason, created_at, lifted_at from link_blocks where link_id = ? or report_id = ? order by created_at desc",
                args![row.link_id.clone(), id],
            )
            .await?;
        let key_material = r.get("key_material").filter(|k| !k.is_empty());
        // opened only with this keychain's moderation key (RCONTROL17 RC14); never made here
        // gate:keychain::get_lenient( allow: a display: without the moderation key the report shows no link key, and the key is never made here [X-DELTA-STRUCT-KIT-9]
        let moderation = keychain::get_lenient(&secret_name(&self.env, "moderation-key"))
            .and_then(|s| azlin_proto::keys::BoxKey::from_b64(&s).ok());
        let link_key = match (key_material, &moderation) {
            (Some(k), Some(m)) => open_link_key(m, k).map(Into::into),
            _ => None,
        };
        Ok(ReportShowDoc {
            report: ReportDetail {
                has_key_material: key_material.is_some(),
                link_key,
                row,
            },
            link: link.first().map(|l| LinkRow {
                id: col(l, "id"),
                bucket: col(l, "bucket"),
                object_key: col(l, "object_key"),
                expires_at: opt_int(l, "expires_at"),
                downloads: int(l, "downloads"),
                created_at: int(l, "created_at"),
                revoked_at: opt_int(l, "revoked_at"),
            }),
            link_blocks: blocks
                .iter()
                .map(|b| LinkBlockRow {
                    id: int(b, "id"),
                    reason: col(b, "reason"),
                    created_at: int(b, "created_at"),
                    lifted_at: opt_int(b, "lifted_at"),
                })
                .collect(),
        })
    }

    /// `reports add`: a notice received by mail (the report form's stand-in), as an open report.
    pub async fn report_add(&self, n: &NewReport) -> anyhow::Result<Action> {
        let t = n.received_at.unwrap_or_else(now);
        // the link's key never reaches Turso in the clear: the URL is stored without its
        // fragment, the fragment sealed to the moderation key (RCONTROL17 RC14)
        let (url, fragment) = split_link_key(&n.url);
        let key_material = match &fragment {
            Some(f) => Some(seal_link_key(&self.moderation_key()?.public_b64(), f)?),
            None => None,
        };
        self.ctl
            .client
            .execute(
                "insert into reports(received_at, url, reason, category, reporter_name, reporter_email, key_material, status) values(?,?,?,?,?,?,?,'open')",
                args![t, url.clone(), n.reason.clone(), n.category.clone(), n.reporter_name.clone(), n.reporter_email.clone(), key_material],
            )
            .await?;
        let id = self
            .ctl
            .rows(
                "select max(id) as id from reports where url = ? and received_at = ?",
                args![url.clone(), t],
            )
            .await?
            .first()
            .map(|r| int(r, "id"))
            .unwrap_or(0);
        self.ctl
            .log_done(
                "ctl",
                "report-add",
                Some(&format!("#{id} {} {url}", n.category)),
            )
            .await;
        let mut a = Action::new(
            "reports add",
            false,
            format!("Record content report #{id} ({}) for {url}", n.category),
        );
        a.details =
            json!({"url": url, "category": n.category, "link_key_sealed": fragment.is_some()});
        a.finish(json!({ "id": id }));
        Ok(a)
    }

    /// `reports decide <id> <decision> [--block]`: the plan (`dry_run`), or the decision recorded and,
    /// with `block_link`, the reported link blocked for every node.
    pub async fn report_decide(
        &self,
        id: i64,
        decision: &str,
        block_link: bool,
        dry_run: bool,
    ) -> anyhow::Result<Action> {
        let r = self
            .ctl
            .rows("select url from reports where id = ?", args![id])
            .await?;
        let url = r
            .first()
            .and_then(|r| r.get("url").cloned())
            .ok_or_else(|| out::err(out::NOT_FOUND, format!("no report {id}")))?;
        let status = if block_link { "actioned" } else { "rejected" };
        let link_id = link_id_of(&url);
        let link = self
            .ctl
            .rows(
                "select bucket, object_key from public_links where id = ?",
                args![link_id.clone()],
            )
            .await?;
        let (bucket, key) = link
            .first()
            .map(|l| (col(l, "bucket"), l.get("object_key").cloned()))
            .unwrap_or_default();
        let blocked = block_link.then(|| {
            let words = format!("the public link {link_id} on every node");
            Targets::one(if link.is_empty() {
                Target::new(TargetKind::Link, words)
            } else {
                Target::own(TargetKind::Link, words)
            })
        });
        let mut a = Action::destroying(
            "reports decide",
            dry_run,
            if block_link {
                format!("Decide report #{id} ({status}) and block link {link_id} for every node")
            } else {
                format!("Decide report #{id} ({status}): the link stays reachable")
            },
            blocked,
        );
        a.steps.push(format!(
            "record the decision on report #{id}: {status}, \"{decision}\""
        ));
        if block_link {
            a.steps.push(format!(
                "block link {link_id} (bucket {}, object {}); the nodes refuse it on their next poll",
                if bucket.is_empty() {
                    "?".to_string()
                } else {
                    bucket.clone()
                },
                key.clone().unwrap_or_else(|| "-".into())
            ));
            if link.is_empty() {
                a.warnings.push(format!(
                    "no public link {link_id} in Turso: the block names the link only"
                ));
            }
        }
        a.steps
            .push("send the statement of reasons (DSA Art. 17) to the reporter yourself".into());
        a.details = json!({
            "id": id, "url": url, "link_id": link_id, "decision": decision, "status": status,
            "block_link": block_link,
            "link": if link.is_empty() { Value::Null } else { json!({"bucket": bucket, "object_key": key}) },
        });
        if dry_run {
            return Ok(a);
        }
        let t = now();
        let decided = azlin_proto::hrana::Stmt::new(
            "update reports set status = ?, decided_at = ?, decision = ? where id = ?",
            args![status, t, decision, id],
        );
        if block_link {
            // the block (signed, AZLINSEC17 fix 5) and the decision are one write: the decision
            // alone dropped the report out of the open list with its link still reachable when
            // the block then failed (the token master unreadable, a Turso blip; REVIEW28 C1-9).
            // The signing key is read first, before anything is written.
            let master = self.ctl.token_master()?;
            let blocked = rowsig::link_block_insert(
                &master,
                &azlin_proto::control::LinkBlock {
                    id: 0,
                    bucket: bucket.clone(),
                    link_id: Some(link_id.clone()),
                    object_key: key,
                    reason: decision.to_string(),
                    report_id: Some(id),
                    created_at: t,
                    lifted_at: None,
                },
            );
            self.ctl.client.transaction(&[blocked, decided]).await?;
        } else {
            self.ctl.client.execute(&decided.sql, decided.args).await?;
        }
        self.ctl
            .log_done(
                "ctl",
                "report-decide",
                Some(&format!("#{id} {status}: {decision}")),
            )
            .await;
        a.finish(json!({ "status": status }));
        Ok(a)
    }

    /// `ctl trace <request id>`: the node's events and live ring lines that mention it (§6).
    pub async fn trace_doc(&self, request_id: &str) -> anyhow::Result<TraceDoc> {
        let nodes = self.ctl.nodes(None).await?;
        let node_name = request_id.split('-').next().unwrap_or("");
        let seen = azlin_proto::watcher::SEEN_AT;
        let rows = self.ctl.rows(&format!("select node_id, at, level, kind, message from node_events where message like ? order by {seen}, id"), args![format!("%{request_id}%")]).await?;
        let events = rows
            .iter()
            .map(|r| TraceEvent {
                at: int(r, "at"),
                node: nodes
                    .iter()
                    .find(|n| n.id == int(r, "node_id"))
                    .map(|n| n.name.clone())
                    .unwrap_or_default(),
                level: col(r, "level"),
                kind: col(r, "kind"),
                message: col(r, "message"),
            })
            .collect();
        let mut ring = Vec::new();
        if let Some(n) = nodes.iter().find(|n| n.name == node_name) {
            if let Ok(lines) = self.admin_get(n, "/admin/logs").await {
                for line in lines.lines().filter(|l| l.contains(request_id)) {
                    ring.push(RingLine {
                        node: node_name.to_string(),
                        line: line.to_string(),
                    });
                }
            }
        }
        Ok(TraceDoc {
            request_id: request_id.to_string(),
            events,
            ring,
        })
    }

    // ---- the watcher, natively --------------------------------------------------------------------

    /// One watcher run: pages opened and resolved, the due notices sent through this machine's
    /// channels unless `dry_run`. A notice no channel took stays due for the next run.
    pub async fn watch_once(&self, dry_run: bool) -> anyhow::Result<watcher::Outcome> {
        let out = watcher::run_once(&self.ctl.client, now(), Some(self.down_secs)).await?;
        for p in &out.problems {
            say!("watcher: {}: {p}", p.kind);
        }
        for a in &out.opened {
            say!("opened {}", a.key());
        }
        for k in &out.resolved {
            say!("resolved {k}");
        }
        if dry_run {
            for n in &out.notices {
                say!("(dry run, not sent) {}", n.text);
            }
            return Ok(out);
        }
        let ch = super::alerts::Channels::for_env(&self.cfg, &self.env);
        if ch.is_empty() && !out.notices.is_empty() {
            say!(
                "(no alert channel for env {}: {} notice(s) wait; `azctl secrets set {}/watcher.discord_webhook <url>`)",
                self.env,
                out.notices.len(),
                self.env
            );
        }
        let mut sent = Vec::new();
        if !ch.is_empty() {
            for n in &out.notices {
                if super::alerts::send(&self.http, &ch, n).await {
                    say!("sent: {}", n.text);
                    sent.push(n.clone());
                }
            }
        }
        watcher::mark_sent(&self.ctl.client, &sent, now()).await?;
        super::alerts::ping(&self.http, &ch, out.healthy(sent.len())).await;
        Ok(out)
    }
}

/// The document of one `azctl watch --json` run: the pages, the notices due, and the run's problems with their kind and
/// `healthy`: no problem is blind, the dead-man switch would hear "fine" for them (a notice no channel took fails the ping
/// too: `notices` and the status line show it). A script or the GUI can tell which line made the watcher ping `/fail`
/// (X-DELTA-NODE8-8).
pub fn watch_doc(o: &watcher::Outcome) -> Value {
    json!({
        "open": o.open.iter().map(|a| a.key()).collect::<Vec<_>>(),
        "opened": o.opened.iter().map(|a| json!({"key": a.key(), "message": a.text()})).collect::<Vec<_>>(),
        "resolved": o.resolved,
        "notices": o.notices.iter().map(|n| n.text.clone()).collect::<Vec<_>>(),
        "held": o.held,
        "problems": o.problems.iter().map(|p| json!({"kind": p.kind.to_string(), "text": p.text})).collect::<Vec<_>>(),
        "healthy": !o.problems.iter().any(azlin_proto::alerts::Problem::is_blind),
        "status": o.status,
    })
}

/// Fill as a share of the sellable capacity: raw usage over `total * k / (k + m) * FILL_TARGET`.
pub fn fill_ratio(used: i64, total: i64, k: u32, m: u32) -> f64 {
    if total <= 0 {
        return 0.0;
    }
    let sellable = total as f64 * k as f64 / (k + m) as f64 * FILL_TARGET;
    (used as f64 * k as f64 / (k + m) as f64) / sellable
}

fn name_of(nodes: &[Node], id: i64) -> String {
    nodes
        .iter()
        .find(|n| n.id == id)
        .map(|n| n.name.clone())
        .unwrap_or_else(|| format!("#{id}"))
}

fn node_id_of(nodes: &[Node], node: Option<&str>) -> anyhow::Result<Option<i64>> {
    match node {
        Some(n) => Ok(Some(
            nodes
                .iter()
                .find(|x| x.name == n)
                .ok_or_else(|| out::err(out::NOT_FOUND, format!("no node {n}")))?
                .id,
        )),
        None => Ok(None),
    }
}

/// Whether an event of `level` passes the `--level` filter.
fn level_ok(filter: Option<&str>, level: &str) -> bool {
    match filter {
        None => true,
        Some("error") => level == "error",
        Some("warn") => level == "error" || level == "warn",
        Some(_) => true,
    }
}

/// A comma-separated list (`failed_disks`) as its entries.
fn split_list(s: Option<&str>) -> Vec<String> {
    s.map(|f| {
        f.split(',')
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(String::from)
            .collect()
    })
    .unwrap_or_default()
}

/// The last `n` lines of `text`, in order.
fn last_lines(text: &str, n: usize) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..]
        .iter()
        .map(|l| l.to_string())
        .collect()
}

// ---- status: the document and its builders ------------------------------------------------------------
//
// `status` and `status <block>`: the CLI prints these as JSON, and the AzCtl GUI gets them typed
// from the library (`azctl::api::status`). Missing fields read as their default, so a document
// of another azctl still reads.

/// `status`: every block with its nodes, and the pages open now.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct StatusDoc {
    /// The Turso URL this run read (never its token).
    pub control_url: String,
    pub blocks: Vec<BlockStatus>,
    pub open_pages: Vec<OpenPage>,
}

/// One block: its shape, its health, its fill, its nodes.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BlockStatus {
    pub name: String,
    pub id: i64,
    pub k: u32,
    pub m: u32,
    pub endpoint: String,
    pub backend: String,
    /// `healthy` | `degraded` | `cannot_serve` | `unknown`.
    pub health: String,
    pub page: Option<String>,
    pub fill: f64,
    pub used_bytes: i64,
    pub total_bytes: i64,
    pub nodes: Vec<NodeRow>,
}

/// One node of a block: its state, Raft role, release, disks and repair.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct NodeRow {
    pub name: String,
    pub id: i64,
    pub slot: u32,
    /// `up` | `down` | `not_ready`.
    pub state: String,
    pub role: Option<String>,
    pub term: Option<i64>,
    pub applied_index: Option<i64>,
    pub release: Option<String>,
    pub desired_release: Option<String>,
    pub heartbeat_age_secs: Option<i64>,
    pub disk_used: i64,
    pub disk_total: i64,
    /// Pieces repair can rebuild (a lost chunk's are not among them).
    pub missing_pieces: i64,
    /// Placement groups short of shards (ARCH27 K1-10: their own count).
    pub pg_short_groups: i64,
    pub repair_bytes_left: i64,
    pub repair_rate: i64,
    pub repair_eta_secs: Option<i64>,
    pub failed_disks: Vec<String>,
    pub live: Option<LiveStatus>,
    /// Why `live` is missing when its `/admin/status` was asked for (`status <block>`): the node
    /// did not answer, or its answer did not read.
    pub live_error: Option<String>,
}

/// A node's own figures from its `/admin/status` (`status <block>`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LiveStatus {
    pub uptime_secs: i64,
    pub objects: i64,
    pub stored_bytes: u64,
    pub garbage_bytes: u64,
    pub tombstones: i64,
    pub requests: i64,
    pub errors: i64,
    pub control_fresh: bool,
    /// Open S3 connections; `None` from a release without the counter.
    pub s3_connections: Option<i64>,
}

/// A page the watcher has open.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct OpenPage {
    pub kind: String,
    pub message: String,
    pub sent_at: i64,
}

/// One node's row: its state by its heartbeat (`down_secs` without one is down), its Raft role and
/// release, its disks and repair.
pub fn node_row(
    n: &Node,
    st: Option<&NodeStatus>,
    now: i64,
    down_secs: azlin_proto::units::Secs,
) -> NodeRow {
    let age = st.and_then(|s| s.age_at(now));
    let down = age.map(|a| a > down_secs.to_i64()).unwrap_or(true);
    let state = match (down, st.map(|s| s.ready).unwrap_or(false)) {
        (true, _) => "down",
        (false, false) => "not_ready",
        (false, true) => "up",
    };
    let missing = st.and_then(|s| s.missing_pieces).unwrap_or(0);
    let left = st.and_then(|s| s.repair_left().known()).unwrap_or(0);
    NodeRow {
        name: n.name.clone(),
        id: n.id,
        slot: n.slot,
        state: state.to_string(),
        role: st.and_then(|s| s.role.clone()),
        term: st.and_then(|s| s.term),
        applied_index: st.and_then(|s| s.applied_index),
        release: st.and_then(|s| s.release.clone()),
        desired_release: n.desired_release.clone(),
        heartbeat_age_secs: age,
        disk_used: st.and_then(|s| s.disk_used).unwrap_or(0),
        disk_total: st.and_then(|s| s.disk_total).unwrap_or(0),
        missing_pieces: missing,
        pg_short_groups: st.and_then(|s| s.pg_short_groups).unwrap_or(0),
        repair_bytes_left: st.and_then(|s| s.repair_bytes_left).unwrap_or(0),
        repair_rate: st.and_then(|s| s.repair_rate).unwrap_or(0),
        repair_eta_secs: if left > 0 {
            st.and_then(|s| s.repair_eta)
        } else {
            None
        },
        failed_disks: split_list(st.and_then(|s| s.failed_disks.as_deref())),
        live: None,
        live_error: None,
    }
}

/// The paging verdict of a block in one word.
pub fn block_health(v: Option<&BlockVerdict>) -> &'static str {
    match v {
        Some(v) if !v.can_serve => "cannot_serve",
        Some(v) if v.degraded => "degraded",
        Some(_) => "healthy",
        None => "unknown",
    }
}

/// One block's status from the fleet's rows.
pub fn block_status(
    b: &Block,
    nodes: &[Node],
    statuses: &[NodeStatus],
    verdict: Option<&BlockVerdict>,
    now: i64,
    down_secs: azlin_proto::units::Secs,
) -> BlockStatus {
    let bnodes: Vec<&Node> = nodes.iter().filter(|n| n.block_id == b.id).collect();
    let status_of = |n: &Node| statuses.iter().find(|s| s.node_id == n.id);
    let (used, total) = bnodes
        .iter()
        .filter_map(|&n| status_of(n))
        .map(|s| (s.disk_used.unwrap_or(0), s.disk_total.unwrap_or(0)))
        .fold((0i64, 0i64), |a, x| (a.0 + x.0, a.1 + x.1));
    BlockStatus {
        name: b.name.clone(),
        id: b.id,
        k: b.k,
        m: b.m,
        endpoint: b.endpoint.clone(),
        backend: b.backend.clone(),
        health: block_health(verdict).to_string(),
        page: verdict
            .and_then(|v| v.page.as_ref())
            .map(|p| p.message.clone()),
        fill: fill_ratio(used, total, b.k, b.m),
        used_bytes: used,
        total_bytes: total,
        nodes: bnodes
            .iter()
            .map(|&n| node_row(n, status_of(n), now, down_secs))
            .collect(),
    }
}

/// The live figures of a node's `/admin/status` answer.
pub fn live_from(v: &azlin_proto::admin_doc::NodeAdminStatus) -> LiveStatus {
    let i = |x: u64| i64::try_from(x).unwrap_or(i64::MAX);
    LiveStatus {
        uptime_secs: v.uptime_secs.to_i64(),
        objects: i(v.objects.unwrap_or_default()),
        stored_bytes: v.stored_bytes.unwrap_or_default().get(),
        garbage_bytes: v.garbage_bytes.unwrap_or_default().get(),
        tombstones: v.tombstones.unwrap_or_default(),
        requests: i(v.requests),
        errors: i(v.errors),
        control_fresh: v.control_fresh,
        s3_connections: Some(i(v.s3_connections)),
    }
}

pub fn status_text(doc: &StatusDoc) -> String {
    let mut out = String::new();
    for b in &doc.blocks {
        out.push_str(&format!(
            "block {:<4} {}+{}  {}  {} nodes  fill {:.1}% of target  {}{}\n",
            b.name,
            b.k,
            b.m,
            b.endpoint,
            b.nodes.len(),
            b.fill * 100.0,
            match b.health.as_str() {
                "cannot_serve" => "CANNOT SERVE",
                "degraded" => "degraded",
                _ => "healthy",
            },
            b.page
                .as_ref()
                .map(|p| format!("  PAGE: {p}"))
                .unwrap_or_default()
        ));
        for n in &b.nodes {
            let repair =
                if azlin_proto::control::repair_left(n.missing_pieces, n.pg_short_groups) > 0 {
                    format!(
                        "  repairing {} pieces, {} group(s), {} left, {}/s, eta {}",
                        n.missing_pieces,
                        n.pg_short_groups,
                        human_bytes(n.repair_bytes_left.max(0) as u64),
                        human_bytes(n.repair_rate.max(0) as u64),
                        human_secs(n.repair_eta_secs.unwrap_or(0))
                    )
                } else {
                    String::new()
                };
            let failed = if n.failed_disks.is_empty() {
                String::new()
            } else {
                format!("  FAILED DISKS {}", n.failed_disks.join(","))
            };
            out.push_str(&format!(
                "  {:<4} slot {}  {:<9} {:<8} term {:<4} applied {:<8} release {:<10} heartbeat {}  disk {}/{}{}{}\n",
                n.name,
                n.slot,
                match n.state.as_str() {
                    "down" => "DOWN",
                    "not_ready" => "not ready",
                    _ => "up",
                },
                n.role.clone().unwrap_or_else(|| "-".into()),
                n.term.unwrap_or(0),
                n.applied_index.unwrap_or(0),
                n.release.clone().unwrap_or_else(|| "-".into()),
                n.heartbeat_age_secs
                    .map(|a| format!("{a}s ago"))
                    .unwrap_or_else(|| "never".into()),
                human_bytes(n.disk_used.max(0) as u64),
                human_bytes(n.disk_total.max(0) as u64),
                repair,
                failed
            ));
            if let Some(v) = &n.live {
                out.push_str(&format!(
                    "        live: uptime {}  objects {}  stored {}  garbage {}  tombstones {}  requests {}  errors {}  control fresh {}{}\n",
                    human_secs(v.uptime_secs),
                    v.objects,
                    human_bytes(v.stored_bytes),
                    human_bytes(v.garbage_bytes),
                    v.tombstones,
                    v.requests,
                    v.errors,
                    v.control_fresh,
                    v.s3_connections
                        .map(|c| format!("  s3 connections {c}"))
                        .unwrap_or_default()
                ));
            }
        }
    }
    for p in &doc.open_pages {
        out.push_str(&format!(
            "open page: {} ({}) since {}\n",
            p.kind,
            p.message,
            rfc3339(p.sent_at)
        ));
    }
    out
}

// ---- logs -------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct LogsDoc {
    pub since_secs: i64,
    pub node: Option<String>,
    pub level: Option<String>,
    pub rollups: Vec<LogRollup>,
    pub events: Vec<LogEvent>,
    pub ring: Option<LogRing>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogEvent {
    pub id: Option<i64>,
    pub at: i64,
    pub node: String,
    pub level: String,
    pub kind: String,
    pub message: String,
    pub count: i64,
    /// `events` (Turso) | `archive` (the ops bucket, `--raw`).
    pub source: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogRollup {
    pub day: String,
    pub node: String,
    pub level: String,
    pub kind: String,
    pub count: i64,
    pub sample: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogRing {
    pub node: String,
    pub lines: Vec<String>,
    pub error: Option<String>,
}

/// One event of `logs --follow --json` (the envelope's `at` is the line's time, `event_at` the
/// event's).
#[derive(Serialize)]
struct EventLine<'a> {
    #[serde(rename = "type")]
    kind_tag: &'static str,
    id: Option<i64>,
    event_at: i64,
    node: &'a str,
    level: &'a str,
    kind: &'a str,
    message: &'a str,
    count: i64,
    source: &'a str,
}

impl<'a> EventLine<'a> {
    fn of(e: &'a LogEvent) -> EventLine<'a> {
        EventLine {
            kind_tag: "event",
            id: e.id,
            event_at: e.at,
            node: &e.node,
            level: &e.level,
            kind: &e.kind,
            message: &e.message,
            count: e.count,
            source: &e.source,
        }
    }
}

#[derive(Serialize)]
struct RollupLine<'a> {
    #[serde(rename = "type")]
    kind_tag: &'static str,
    #[serde(flatten)]
    rollup: &'a LogRollup,
}

fn event_text(e: &LogEvent) -> String {
    format!(
        "{} {:<5} {:<5} {:<18} {}{}",
        rfc3339(e.at),
        e.node,
        e.level,
        e.kind,
        e.message,
        if e.count != 1 {
            format!("  (x{})", e.count)
        } else {
            String::new()
        }
    )
}

fn rollups_text(rollups: &[LogRollup]) -> String {
    let mut out = format!(
        "{:<10} {:<5} {:<6} {:<18} {:>6}  sample\n",
        "day", "node", "level", "kind", "count"
    );
    for r in rollups {
        out.push_str(&format!(
            "{:<10} {:<5} {:<6} {:<18} {:>6}  {}\n",
            r.day,
            r.node,
            r.level,
            r.kind,
            r.count,
            super::testing::truncate(&r.sample, 80)
        ));
    }
    out
}

pub fn logs_text(doc: &LogsDoc) -> String {
    let mut out = String::new();
    if doc.since_secs > 3 * DAY {
        out.push_str(&rollups_text(&doc.rollups));
    }
    for e in &doc.events {
        out.push_str(&event_text(e));
        out.push('\n');
    }
    if let Some(r) = &doc.ring {
        match &r.error {
            None => {
                out.push_str(&format!("--- live log ring of {} ---\n", r.node));
                for l in &r.lines {
                    out.push_str(l);
                    out.push('\n');
                }
            }
            Some(e) => out.push_str(&format!("--- {}: live ring unavailable: {e} ---\n", r.node)),
        }
    }
    if doc.truncated {
        out.push_str(&format!(
            "(the first {EVENTS_LIMIT} events; `--since` a shorter time for the rest)\n"
        ));
    }
    out
}

// ---- the daily report ---------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct ReportDoc {
    pub date: String,
    #[serde(skip)]
    pub env: String,
    pub uptime: Vec<Uptime>,
    pub nodes_down: Vec<NodeDown>,
    pub errors: Vec<ErrorCount>,
    pub repairs_finished: i64,
    pub repairs_running: Vec<RepairRunning>,
    pub disks_worsening: Vec<WorseningDisk>,
    pub disks_failed: Vec<FailedDisks>,
    pub capacity: CapacityDoc,
    pub drives: DriveCounts,
    pub open_reports: Vec<OpenReport>,
    pub expiring_keys: Vec<ExpiringKey>,
    pub block_secrets: Vec<SealedUntil>,
    pub pending_releases: Vec<String>,
    pub pages_24h: Vec<PageLine>,
    pub discord: Discord,
}

#[derive(Debug, Clone, Serialize)]
pub struct Uptime {
    pub block: String,
    pub hours: i64,
    pub percent: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct NodeDown {
    pub name: String,
    pub last_heartbeat_age_secs: Option<i64>,
    pub over_a_day: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ErrorCount {
    pub level: String,
    pub kind: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RepairRunning {
    pub node: String,
    pub missing_pieces: i64,
    /// Placement groups short of shards (ARCH27 K1-10).
    pub pg_short_groups: i64,
    pub eta_secs: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorseningDisk {
    pub node: String,
    pub disk: String,
    pub pending_from: i64,
    pub pending_to: i64,
    pub reallocated_from: i64,
    pub reallocated_to: i64,
    pub healthy: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct FailedDisks {
    pub node: String,
    pub disks: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct DriveCounts {
    pub signups_24h: i64,
    pub cancellations_24h: i64,
    pub total: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct OpenReport {
    pub id: i64,
    pub category: String,
    pub received_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExpiringKey {
    pub id: String,
    pub bucket: String,
    pub expires_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SealedUntil {
    pub block: String,
    pub sealed_until: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PageLine {
    pub kind: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Discord {
    pub posted: bool,
    pub note: Option<String>,
}

pub fn report_text(d: &ReportDoc) -> String {
    let mut out = format!("Azlin daily report, {} ({})\n\n", d.date, d.env);
    out.push_str("Uptime yesterday\n");
    for u in &d.uptime {
        out.push_str(&format!(
            "  {:<4} {:>5.1} %  ({} of 24 hours with a leader reporting)\n",
            u.block, u.percent, u.hours
        ));
    }
    if !d.nodes_down.is_empty() {
        out.push_str(&format!(
            "\nNODES DOWN NOW: {}\n",
            d.nodes_down
                .iter()
                .map(|n| n.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
        for n in &d.nodes_down {
            out.push_str(&format!(
                "  {} ({}){}\n",
                n.name,
                n.last_heartbeat_age_secs
                    .map(|a| format!("last heartbeat {}", human_secs(a)))
                    .unwrap_or_else(|| "never reported".into()),
                if n.over_a_day {
                    "  <-- down for more than 24 h: look this week"
                } else {
                    ""
                }
            ));
        }
    }
    out.push_str("\nErrors and warnings yesterday\n");
    if d.errors.is_empty() {
        out.push_str("  none\n");
    }
    for e in &d.errors {
        out.push_str(&format!("  {:<5} {:<20} {}\n", e.level, e.kind, e.count));
    }
    out.push_str(&format!("\nRepairs finished: {}\n", d.repairs_finished));
    if !d.repairs_running.is_empty() {
        out.push_str(&format!(
            "Repairs running: {}\n",
            d.repairs_running
                .iter()
                .map(|r| format!(
                    "{} ({} pieces, {} group(s), eta {})",
                    r.node,
                    r.missing_pieces,
                    r.pg_short_groups,
                    human_secs(r.eta_secs)
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    out.push_str("\nDisks\n");
    if d.disks_worsening.is_empty() {
        out.push_str("  no worsening SMART values\n");
    }
    for w in &d.disks_worsening {
        out.push_str(&format!(
            "  {}/{}: pending {} -> {}, reallocated {} -> {}{}  <-- request a replacement while the data still has redundancy\n",
            w.node,
            w.disk,
            w.pending_from,
            w.pending_to,
            w.reallocated_from,
            w.reallocated_to,
            if w.healthy { "" } else { ", UNHEALTHY" }
        ));
    }
    if !d.disks_failed.is_empty() {
        out.push_str(&format!(
            "  FAILED: {}\n",
            d.disks_failed
                .iter()
                .map(|f| format!("{}: {}", f.node, f.disks.join(",")))
                .collect::<Vec<_>>()
                .join("; ")
        ));
    }
    out.push_str("\nCapacity\n");
    out.push_str(&capacity_text(&d.capacity));
    out.push_str(&format!(
        "\nDrives: {} signups, {} cancellations since yesterday 00:00 UTC; {} total\n",
        d.drives.signups_24h, d.drives.cancellations_24h, d.drives.total
    ));
    out.push_str(&format!(
        "\nOpen content reports: {}\n",
        d.open_reports.len()
    ));
    for r in &d.open_reports {
        out.push_str(&format!(
            "  #{} {} received {}\n",
            r.id,
            r.category,
            rfc3339(r.received_at)
        ));
    }
    out.push_str("\nExpiry\n");
    for k in &d.expiring_keys {
        out.push_str(&format!(
            "  key {} ({}) expires {}\n",
            k.id,
            k.bucket,
            rfc3339(k.expires_at)
        ));
    }
    for b in &d.block_secrets {
        out.push_str(&format!(
            "  block {} secrets sealed until {} <-- `azctl block secret-rotate {}`\n",
            b.block,
            rfc3339(b.sealed_until),
            b.block
        ));
    }
    if d.expiring_keys.is_empty() {
        out.push_str("  nothing within 14 days\n");
    }
    out.push_str(&format!(
        "\nPending releases: {}\n",
        if d.pending_releases.is_empty() {
            "none".to_string()
        } else {
            d.pending_releases.join(", ")
        }
    ));
    out.push_str(&format!("Pages in 24 h: {}\n", d.pages_24h.len()));
    for p in &d.pages_24h {
        out.push_str(&format!("  {}: {}\n", p.kind, p.message));
    }
    out
}

// ---- disks and repair -----------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct DisksDoc {
    pub disks: Vec<DiskRow>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DiskRow {
    pub node: String,
    pub node_id: i64,
    pub disk: String,
    /// `failed` (the node says so) | `unhealthy` (SMART) | `ok`.
    pub state: String,
    /// SMART 197 and 5; none when the row does not hold them (unknown, never 0: K5).
    pub pending: Option<i64>,
    pub reallocated: Option<i64>,
    pub temp_c: Option<i64>,
    pub power_on_hours: Option<i64>,
    pub io_errors: i64,
    pub at: i64,
    pub score: i64,
}

/// One `disk_health` row as `disks` shows it. A SMART count the row does not hold (the disk did
/// not report it, or its reading did not read) is unknown, never 0 (K5: a disk whose SMART did
/// not read looked clean).
pub fn disk_row(
    r: &BTreeMap<String, String>,
    nodes: &[Node],
    statuses: &[azlin_proto::control::NodeStatus],
) -> DiskRow {
    let nid = int(r, "node_id");
    let disk = col(r, "disk");
    let failed = statuses
        .iter()
        .find(|s| s.node_id == nid)
        .map(|s| split_list(s.failed_disks.as_deref()).contains(&disk))
        .unwrap_or(false);
    let pending = opt_int(r, "pending");
    let reallocated = opt_int(r, "reallocated");
    let healthy = r
        .get("healthy")
        .map(|h| h == "1" || h == "true")
        .unwrap_or(false);
    DiskRow {
        node: name_of(nodes, nid),
        node_id: nid,
        disk,
        state: if failed {
            "failed"
        } else if healthy {
            "ok"
        } else {
            "unhealthy"
        }
        .into(),
        pending,
        reallocated,
        temp_c: opt_int(r, "temp_c"),
        power_on_hours: opt_int(r, "power_on_hours"),
        io_errors: int(r, "io_errors"),
        at: int(r, "at"),
        score: disk_score(failed, healthy, pending, reallocated),
    }
}

/// How bad a disk is: failed before unhealthy before pending and reallocated sectors. An unknown
/// count orders as none (the order only: the row shows it as unknown).
pub fn disk_score(
    failed: bool,
    healthy: bool,
    pending: Option<i64>,
    reallocated: Option<i64>,
) -> i64 {
    let failed = if failed { 1_000_000 } else { 0 };
    let unhealthy = if healthy { 0 } else { 100_000 };
    failed + unhealthy + pending.unwrap_or(0) * 100 + reallocated.unwrap_or(0)
}

/// Worst first; equal scores by node name.
pub fn sort_disks(rows: &mut [DiskRow]) {
    rows.sort_by(|a, b| b.score.cmp(&a.score).then(a.node.cmp(&b.node)));
}

pub fn disks_text(doc: &DisksDoc) -> String {
    let mut out = String::new();
    for d in &doc.disks {
        out.push_str(&format!(
            "{:<5} {:<14} {:<8} pending {:<6} realloc {:<6} temp {:<4} hours {:<7} io errors {:<5} at {}\n",
            d.node,
            d.disk,
            match d.state.as_str() {
                "failed" => "FAILED",
                "unhealthy" => "UNHEALTHY",
                _ => "ok",
            },
            d.pending
                .map(|t| t.to_string())
                .unwrap_or_else(|| "-".into()),
            d.reallocated
                .map(|t| t.to_string())
                .unwrap_or_else(|| "-".into()),
            d.temp_c
                .map(|t| t.to_string())
                .unwrap_or_else(|| "-".into()),
            d.power_on_hours
                .map(|t| t.to_string())
                .unwrap_or_else(|| "-".into()),
            d.io_errors,
            rfc3339(d.at)
        ));
    }
    if out.is_empty() {
        out.push_str("no disk health rows yet (nodes report hourly)\n");
    }
    out
}

#[derive(Debug, Clone, Serialize)]
pub struct RepairDoc {
    pub block: String,
    pub k: u32,
    pub m: u32,
    pub nodes: Vec<RepairNode>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RepairNode {
    pub name: String,
    /// Pieces repair can rebuild (a lost chunk's are not among them).
    pub missing_pieces: i64,
    /// Placement groups short of shards (ARCH27 K1-10: their own count).
    pub pg_short_groups: i64,
    pub bytes_left: i64,
    pub rate_bytes_per_sec: i64,
    pub eta_secs: Option<i64>,
    pub last_scrub_at: Option<i64>,
}

pub fn repair_text(doc: &RepairDoc) -> String {
    let mut out = format!("block {} ({}+{})\n", doc.block, doc.k, doc.m);
    for n in &doc.nodes {
        out.push_str(&format!(
            "  {:<4} missing {:<8} short groups {:<6} left {:<10} rate {:<10} eta {:<10} last scrub {}\n",
            n.name,
            n.missing_pieces,
            n.pg_short_groups,
            human_bytes(n.bytes_left.max(0) as u64),
            format!("{}/s", human_bytes(n.rate_bytes_per_sec.max(0) as u64)),
            n.eta_secs.map(human_secs).unwrap_or_else(|| "-".into()),
            n.last_scrub_at
                .map(rfc3339)
                .unwrap_or_else(|| "never".into())
        ));
    }
    out
}

// ---- capacity -------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct CapacityDoc {
    pub thresholds: Thresholds,
    pub blocks: Vec<CapacityBlock>,
    pub suggestions: Vec<Suggestion>,
    /// The cold archive per block (D58): bundles sent, their bytes, uploads still pending.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cold: Vec<ColdBlock>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ColdBlock {
    pub block: String,
    pub bundles: i64,
    pub bytes: i64,
    /// Bundles made and not uploaded yet (their bodies wait in `cold_bundle_bodies`).
    pub pending: i64,
    pub last_upload_at: Option<i64>,
}

/// The cold archive of `select block_id, count(*) as bundles, sum(bytes) as bytes, sum(case when
/// uploaded_at is null then 1 else 0 end) as pending, max(uploaded_at) as last_upload from
/// cold_bundles group by block_id`, with the blocks' names.
pub fn cold_of(rows: &azlin_proto::hrana::Rows, blocks: &[(i64, String)]) -> Vec<ColdBlock> {
    rows.iter()
        .map(|r| {
            let id = r.i64("block_id");
            ColdBlock {
                block: blocks
                    .iter()
                    .find(|(b, _)| *b == id)
                    .map(|(_, n)| n.clone())
                    .unwrap_or_else(|| format!("block {id}")),
                bundles: r.i64("bundles"),
                bytes: r.i64("bytes"),
                pending: r.i64("pending"),
                last_upload_at: r.opt_i64("last_upload"),
            }
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Thresholds {
    pub fill_target: f64,
    pub warn: f64,
    pub order: f64,
    pub stop_placing: f64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct CapacityBlock {
    pub name: String,
    pub id: i64,
    pub k: u32,
    pub m: u32,
    pub backend: String,
    pub nodes: usize,
    pub fill: f64,
    pub used_bytes: i64,
    pub total_bytes: i64,
    pub sellable_bytes: i64,
    pub quota_sold_bytes: i64,
    pub growth_bytes_per_day: f64,
    /// `YYYY-MM-DD`, `now`, or `None` without growth data.
    pub order_by: Option<String>,
    /// `ok` | `warn` | `order` | `stop_placing`.
    pub level: String,
    pub flag: String,
}

/// What to do about a block, with the azctl arguments that do it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Suggestion {
    pub block: String,
    pub level: String,
    pub message: String,
    pub command: Vec<String>,
}

pub fn thresholds() -> Thresholds {
    Thresholds {
        fill_target: FILL_TARGET,
        warn: CAPACITY_WARN,
        order: CAPACITY_ORDER,
        stop_placing: CAPACITY_STOP_PLACING,
    }
}

/// The level of a fill (a share of the sellable capacity) and the text's words for it.
pub fn capacity_level(fill: f64) -> (&'static str, &'static str) {
    if fill >= CAPACITY_STOP_PLACING {
        ("stop_placing", "STOP PLACING NEW BUCKETS (85 %)")
    } else if fill >= CAPACITY_ORDER {
        ("order", "ORDER THE NEXT BLOCK (50 %)")
    } else if fill >= CAPACITY_WARN {
        ("warn", "warning (40 %)")
    } else {
        ("ok", "ok")
    }
}

/// Stored bytes a day between the first and the last daily rollup (`(at, stored_bytes)`); never
/// negative, 0 without two points.
pub fn growth_per_day(first: Option<(f64, f64)>, last: Option<(f64, f64)>) -> f64 {
    match (first, last) {
        (Some((fa, fb)), Some((la, lb))) if la != fa => {
            ((lb - fb) / ((la - fa) / DAY as f64)).max(0.0)
        }
        _ => 0.0,
    }
}

/// How far ahead a day to order by is dated: a block that grows by a fraction of a byte a day has
/// no date, and the sum would overflow (`now` plus a century of seconds does not).
const ORDER_HORIZON: i64 = 36_525 * DAY;

/// The day `days` days after `now`, when that is within [`ORDER_HORIZON`]; none past it, or for a
/// number that is no time (REVIEW28 C1-13: an idle cluster's growth of a byte over 14 days gave
/// about 1e15 days, `now + i64::MAX` wrapped, and `capacity` printed an "order by" date in 1677).
fn order_day(now: i64, days: f64) -> Option<String> {
    let secs = days * DAY as f64;
    (secs.is_finite() && (0.0..=ORDER_HORIZON as f64).contains(&secs))
        .then(|| ymd(now.saturating_add(secs as i64)))
}

/// One block's capacity: `used` / `total` raw bytes of its nodes, `quota` sold, `per_day` stored
/// bytes of growth a day, at `now`.
pub fn capacity_block(
    b: &Block,
    nodes: usize,
    used: i64,
    total: i64,
    quota: i64,
    per_day: f64,
    now: i64,
) -> CapacityBlock {
    let share = b.k as f64 / (b.k + b.m) as f64;
    let fill = fill_ratio(used, total, b.k, b.m);
    let sellable = total as f64 * share * FILL_TARGET;
    let order_at = sellable * CAPACITY_ORDER;
    let used_f = used as f64 * share;
    let eta = if per_day > 0.0 && used_f < order_at {
        Some((order_at - used_f) / per_day)
    } else {
        None
    };
    let (level, flag) = capacity_level(fill);
    CapacityBlock {
        name: b.name.clone(),
        id: b.id,
        k: b.k,
        m: b.m,
        backend: b.backend.clone(),
        nodes,
        fill,
        used_bytes: used,
        total_bytes: total,
        sellable_bytes: sellable as i64,
        quota_sold_bytes: quota,
        growth_bytes_per_day: per_day,
        order_by: match eta {
            Some(d) => order_day(now, d),
            None if fill >= CAPACITY_ORDER => Some("now".into()),
            None => None,
        },
        level: level.into(),
        flag: flag.into(),
    }
}

/// What to do: at the order threshold, order the servers of a block of the same layout; at the
/// stop threshold, also the overflow block. Only the storage blocks (`local`) count.
pub fn capacity_suggestions(blocks: &[CapacityBlock]) -> Vec<Suggestion> {
    let mut out = Vec::new();
    for b in blocks.iter().filter(|b| b.backend == "local") {
        if b.level == "order" || b.level == "stop_placing" {
            out.push(Suggestion {
                block: b.name.clone(),
                level: b.level.clone(),
                message: b.flag.clone(),
                // the server type is the operator's choice: no product is a default
                command: vec![
                    "block".into(),
                    "order".into(),
                    "--count".into(),
                    (b.k + b.m).to_string(),
                ],
            });
        }
        if b.level == "stop_placing" {
            out.push(Suggestion {
                block: b.name.clone(),
                level: b.level.clone(),
                message: format!(
                    "{} is past 85 %: new buckets go to the overflow block until the next block is up",
                    b.name
                ),
                command: vec!["overflow".into(), "up".into()],
            });
        }
    }
    out
}

pub fn capacity_text(doc: &CapacityDoc) -> String {
    let mut out = String::new();
    for b in &doc.blocks {
        out.push_str(&format!(
            "  {:<4} fill {:>5.1} % of the {:.0} % target  used {} of {} raw  sellable {}  quota sold {}  growth {}/day  order by {}  {}\n",
            b.name,
            b.fill * 100.0,
            FILL_TARGET * 100.0,
            human_bytes(b.used_bytes.max(0) as u64),
            human_bytes(b.total_bytes.max(0) as u64),
            human_bytes(b.sellable_bytes.max(0) as u64),
            human_bytes(b.quota_sold_bytes.max(0) as u64),
            human_bytes(b.growth_bytes_per_day.max(0.0) as u64),
            b.order_by
                .clone()
                .unwrap_or_else(|| "n/a (no growth data)".into()),
            b.flag
        ));
    }
    for s in &doc.suggestions {
        out.push_str(&format!(
            "  -> {}: `azctl {} --dry-run`\n",
            s.message,
            s.command.join(" ")
        ));
    }
    for c in &doc.cold {
        out.push_str(&format!(
            "cold archive {}: {} bundle(s), {}, {} waiting for their upload{}\n",
            c.block,
            c.bundles,
            azinit::util::human_bytes(c.bytes.max(0) as u64),
            c.pending,
            c.last_upload_at
                .map(|t| format!(", the last uploaded {}", rfc3339(t)))
                .unwrap_or_default()
        ));
    }
    out
}

// ---- content reports and traces ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct ReportsDoc {
    pub all: bool,
    pub reports: Vec<ReportRow>,
}

/// A content report as the lists show it (never the link key a reporter may have sent).
#[derive(Debug, Clone, Serialize)]
pub struct ReportRow {
    pub id: i64,
    pub received_at: i64,
    pub url: String,
    pub link_id: String,
    pub reason: String,
    pub category: String,
    pub reporter_name: Option<String>,
    pub reporter_email: Option<String>,
    pub status: String,
    pub decided_at: Option<i64>,
    pub decision: Option<String>,
    pub statement_sent_at: Option<i64>,
    pub appeal_at: Option<i64>,
    pub appeal_decision: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReportShowDoc {
    pub report: ReportDetail,
    pub link: Option<LinkRow>,
    pub link_blocks: Vec<LinkBlockRow>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReportDetail {
    #[serde(flatten)]
    pub row: ReportRow,
    pub has_key_material: bool,
    /// The reported link's key (its fragment), opened with this keychain's moderation key; none
    /// without it (RCONTROL17 RC14). It opens the shared files: a `Secret`, in the document only
    /// (TESTREVIEW27 report 4).
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "azlin_proto::secret::exposed"
    )]
    pub link_key: Option<azlin_proto::Secret<String>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LinkRow {
    pub id: String,
    pub bucket: String,
    pub object_key: String,
    pub expires_at: Option<i64>,
    pub downloads: i64,
    pub created_at: i64,
    pub revoked_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LinkBlockRow {
    pub id: i64,
    pub reason: String,
    pub created_at: i64,
    pub lifted_at: Option<i64>,
}

/// What `reports add` records.
pub struct NewReport {
    pub url: String,
    pub reason: String,
    pub category: String,
    pub reporter_name: Option<String>,
    pub reporter_email: Option<String>,
    pub received_at: Option<i64>,
}

/// A reported URL without its fragment, and the fragment (`#k=<share key>`, `#m=...&k=...`):
/// the key to the reported content, which is never stored in the clear (RCONTROL17 RC14).
pub fn split_link_key(url: &str) -> (String, Option<String>) {
    match url.split_once('#') {
        Some((base, frag)) if !frag.is_empty() => (base.to_string(), Some(format!("#{frag}"))),
        Some((base, _)) => (base.to_string(), None),
        None => (url.to_string(), None),
    }
}

/// The fragment sealed to the operator's moderation key (`<env>/moderation-key`), for
/// `reports.key_material`: a Turso reader learns nothing of it (RC14).
pub fn seal_link_key(moderation_pubkey: &str, fragment: &str) -> anyhow::Result<String> {
    azlin_proto::keys::seal_to_b64(moderation_pubkey, fragment.as_bytes())
        .map_err(|e| anyhow::anyhow!("sealing the link key: {e}"))
}

/// The fragment [`seal_link_key`] sealed, with the moderation key.
pub fn open_link_key(moderation: &azlin_proto::keys::BoxKey, sealed: &str) -> Option<String> {
    let plain = moderation.unseal_b64(sealed).ok()?;
    String::from_utf8(plain).ok()
}

/// The public link a reported URL names: its last path segment.
pub fn link_id_of(url: &str) -> String {
    url.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_string()
}

fn report_row(r: &BTreeMap<String, String>) -> ReportRow {
    let url = col(r, "url");
    ReportRow {
        id: int(r, "id"),
        received_at: int(r, "received_at"),
        link_id: link_id_of(&url),
        url,
        reason: col(r, "reason"),
        category: col(r, "category"),
        reporter_name: opt_str(r, "reporter_name"),
        reporter_email: opt_str(r, "reporter_email"),
        status: col(r, "status"),
        decided_at: opt_int(r, "decided_at"),
        decision: opt_str(r, "decision"),
        statement_sent_at: opt_int(r, "statement_sent_at"),
        appeal_at: opt_int(r, "appeal_at"),
        appeal_decision: opt_str(r, "appeal_decision"),
    }
}

pub fn reports_text(doc: &ReportsDoc) -> String {
    let mut out = String::new();
    for r in &doc.reports {
        out.push_str(&format!(
            "#{:<5} {:<10} {:<9} {} {} {}\n",
            r.id,
            r.category,
            r.status,
            rfc3339(r.received_at),
            r.url,
            super::testing::truncate(&r.reason, 60)
        ));
    }
    if doc.reports.is_empty() {
        out.push_str("no open reports\n");
    }
    out
}

pub fn report_show_text(doc: &ReportShowDoc) -> String {
    let r = &doc.report.row;
    let mut out = format!(
        "report #{} ({}, {}) received {}\n  url {}\n  reason {}\n",
        r.id,
        r.category,
        r.status,
        rfc3339(r.received_at),
        r.url,
        r.reason
    );
    if let Some(name) = &r.reporter_name {
        out.push_str(&format!("  reporter {name}\n"));
    }
    if let Some(mail) = &r.reporter_email {
        out.push_str(&format!("  reporter mail {mail}\n"));
    }
    if let Some(d) = &r.decision {
        out.push_str(&format!(
            "  decided {}: {d}\n",
            r.decided_at.map(rfc3339).unwrap_or_default()
        ));
    }
    match (&doc.report.link_key, doc.report.has_key_material) {
        (Some(k), _) => out.push_str(&format!(
            "  the link's key (sealed in Turso to this machine's moderation key): {}\n",
            k.expose()
        )),
        (None, true) => out.push_str(
            "  the reporter sent the link key (sealed in Turso; this keychain has no moderation key to open it)\n",
        ),
        (None, false) => {}
    }
    match &doc.link {
        Some(l) => out.push_str(&format!(
            "  link {}: bucket {} object {} ({} downloads)\n",
            l.id, l.bucket, l.object_key, l.downloads
        )),
        None => out.push_str(&format!("  no public link {} in Turso\n", r.link_id)),
    }
    for b in &doc.link_blocks {
        out.push_str(&format!(
            "  block #{} {}: {}{}\n",
            b.id,
            rfc3339(b.created_at),
            b.reason,
            b.lifted_at
                .map(|t| format!(" (lifted {})", rfc3339(t)))
                .unwrap_or_default()
        ));
    }
    out
}

#[derive(Debug, Clone, Serialize)]
pub struct TraceDoc {
    pub request_id: String,
    pub events: Vec<TraceEvent>,
    pub ring: Vec<RingLine>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TraceEvent {
    pub at: i64,
    pub node: String,
    pub level: String,
    pub kind: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RingLine {
    pub node: String,
    pub line: String,
}

pub fn trace_text(doc: &TraceDoc) -> String {
    let mut out = String::new();
    for e in &doc.events {
        out.push_str(&format!(
            "{} {:<5} {:<5} {:<18} {}\n",
            rfc3339(e.at),
            e.node,
            e.level,
            e.kind,
            e.message
        ));
    }
    for r in &doc.ring {
        out.push_str(&format!("{} ring: {}\n", r.node, r.line));
    }
    if out.is_empty() {
        out.push_str(&format!("nothing mentions {} (events are kept raw for 3 days; `azctl logs --since 30d --raw`)\n", doc.request_id));
    }
    out
}

/// Whether the admin token may go to a node whose `nodes` row is `row`, signed `sig`
/// (AZLINSEC17 F10, RCONTROL17 RC22): the row must carry a signature of the keychain's token
/// master (`pins`: its newest generation and an unfinished rotation's `-next`). Any row only on a
/// fresh install, where neither the keychain holds a master nor Turso a generation. An emptied
/// `master_generations` table does not switch the check off while the keychain holds a master
/// (TESTREVIEW27 report 2: a Turso writer only had to delete those rows to collect the token).
pub fn admin_row_trusted(
    pins: &[azlin_proto::master::Pin],
    generations_in_turso: bool,
    row: &Node,
    sig: &rowsig::RowSig,
) -> Result<(), String> {
    if pins.is_empty() && !generations_in_turso {
        return Ok(());
    }
    if rowsig::node_signed_by_pins(pins, row, sig) {
        return Ok(());
    }
    Err("its nodes row carries no signature of this keychain's token master (it may have been changed in Turso); the admin token is not sent there (`azctl secrets status`; RUNBOOKS.md \"Hard reset of a node\")".into())
}

/// The admin row check as `checked_admin` runs it: the keychain's token-master pins (the public
/// halves: reading a node's state unlocks no master), then [`admin_row_trusted`]. A keychain that
/// could not be read refuses: it is no fresh install, and an emptied `master_generations` with it
/// must not let the token go anywhere (TESTREVIEW27 report 5).
pub fn admin_row_check(
    ctl: &Ctl,
    generations_in_turso: bool,
    row: &Node,
    sig: &rowsig::RowSig,
) -> Result<(), String> {
    let (newest, next) = ctl.master_pins_checked().map_err(|e| {
        format!("the keychain did not read ({e}); the admin token is not sent without its token master to check the row against")
    })?;
    let pins: Vec<_> = newest.into_iter().chain(next).collect();
    admin_row_trusted(&pins, generations_in_turso, row, sig)
}

/// The pooled buckets from the read of `drives`. A read that does not work is an error and no pool
/// (K5: it read as no pool, and the pool's unsold quota counted as sold), and a database that lacks
/// the table - or a column of it - is the same, with the way out (`azctl schema apply`, X-AR3-N6,
/// class A): `drives` is every customer's drive, so a database without it is not whole, and the
/// capacity plan over it would count the whole pool as sold quota.
fn pooled_from(
    rows: Result<azlin_proto::hrana::Rows, azlin_proto::hrana::HranaError>,
) -> anyhow::Result<std::collections::HashSet<String>> {
    match rows {
        Ok(rows) => Ok(rows.iter().map(|r| r.str("bucket")).collect()),
        Err(e) if e.is_schema_gap() => Err(super::schema::hint(e, "the drive pool cannot be read")),
        Err(e) => Err(anyhow::Error::new(e).context("the drive pool does not read")),
    }
}

#[cfg(test)]
mod pooled_tests {
    use super::*;

    /// K5 (ARCH27 PATTERN ops.rs pooled_buckets): a `drives` read that fails was no pool, and
    /// the capacity plan counted the pool's unsold quota as sold. X-AR3-N6: a database without the
    /// table or a column of it is no pool either (it was, by the table's name); the production
    /// path is `x_ar3_n6_capacity_on_a_database_without_its_drives_refuses` (schema_gap_tests).
    #[test]
    fn k5_a_drive_pool_that_does_not_read_is_an_error_not_no_pool() {
        use azlin_proto::hrana::{HranaError, Rows};
        let read = Rows {
            cols: vec!["bucket".to_string()],
            rows: vec![azlin_proto::args!["d-1"]],
            ..Default::default()
        };
        let got = pooled_from(Ok(read)).unwrap();
        assert!(got.contains("d-1"), "setup: a read pool");
        for msg in ["no such table: drives", "no such column: bucket"] {
            let gap = HranaError::Stmt(msg.into(), String::new());
            let said = pooled_from(Err(gap)).expect_err(msg);
            assert!(
                format!("{said:#}").contains("azctl schema apply"),
                "{msg}: the way out is named: {said:#}"
            );
        }
        let down = HranaError::Transport("connection refused".into());
        assert!(
            pooled_from(Err(down)).is_err(),
            "K5: a failed read of the pool read as no pool"
        );
    }
}

#[cfg(test)]
mod admin_row_tests {
    use super::*;
    use azlin_proto::master::{MasterKey, Pin};

    fn node() -> Node {
        Node {
            id: 3,
            block_id: 1,
            slot: 2,
            name: "n3".into(),
            sign_pubkey: "sign3".into(),
            mesh_id: String::new(),
            box_pubkey: "box3".into(),
            cluster_addr: "10.0.0.3:7000".into(),
            public_url: "http://10.0.0.3:9000".into(),
            desired_release: None,
            created_at: 1,
            ipv4: None,
            ipv6: None,
            site: None,
            profile: None,
            datacenter: None,
        }
    }

    fn signed(m: &MasterKey, n: &Node) -> rowsig::RowSig {
        rowsig::RowSig {
            sig: Some(m.sign_row(&rowsig::node_msg(n, 4))),
            version: 4,
        }
    }

    /// TESTREVIEW27 (report 2, K12): with no generation in Turso (the table emptied, or gone)
    /// azctl skipped the row check and sent the admin token to whatever address and key the row
    /// named, although the keychain held the token master. An unsigned or foreign-signed row is
    /// refused now whenever the keychain holds a master; only a fresh install takes any row.
    #[test]
    fn an_emptied_generations_table_does_not_switch_off_the_row_check() {
        let master = MasterKey::generate(1);
        let pins = vec![Pin::parse_anchor(&master.anchor()).unwrap()];
        let row = node();
        let unsigned = rowsig::RowSig::default();
        let foreign = signed(&MasterKey::generate(1), &row);
        assert!(
            admin_row_trusted(&pins, false, &row, &unsigned).is_err(),
            "an unsigned row with the generations gone"
        );
        assert!(admin_row_trusted(&pins, false, &row, &foreign).is_err());
        assert!(admin_row_trusted(&pins, true, &row, &unsigned).is_err());
        assert!(admin_row_trusted(&pins, false, &row, &signed(&master, &row)).is_ok());
        assert!(
            admin_row_trusted(&[], false, &row, &unsigned).is_ok(),
            "a fresh install"
        );
        assert!(
            admin_row_trusted(&[], true, &row, &signed(&master, &row)).is_err(),
            "generations in Turso and no master here: nothing to check against"
        );
    }

    /// A key store that holds nothing and cannot be read.
    struct Unreadable;

    impl crate::ctl::keychain::KeyStore for Unreadable {
        fn get(&self, _name: &str) -> Option<String> {
            None
        }
        fn read(&self, _name: &str) -> Result<Option<String>, String> {
            Err("the keychain is locked".into())
        }
        fn set(&self, _name: &str, _value: &str) -> Result<(), String> {
            Err("the keychain is locked".into())
        }
        fn delete(&self, _name: &str) -> Result<(), String> {
            Err("the keychain is locked".into())
        }
        fn confirm(&self, _reason: &str) -> Result<(), String> {
            Err("the keychain is locked".into())
        }
    }

    /// An empty key store that reads: a fresh install's.
    struct Empty;

    impl crate::ctl::keychain::KeyStore for Empty {
        fn get(&self, _name: &str) -> Option<String> {
            None
        }
        fn set(&self, _name: &str, _value: &str) -> Result<(), String> {
            Ok(())
        }
        fn delete(&self, _name: &str) -> Result<(), String> {
            Ok(())
        }
        fn confirm(&self, _reason: &str) -> Result<(), String> {
            Ok(())
        }
    }

    /// A key store holding trial's token-master public half (`g1:<key>` anchors) and nothing else.
    struct Holding(String);

    impl crate::ctl::keychain::KeyStore for Holding {
        fn get(&self, name: &str) -> Option<String> {
            (name == "trial/token-master.pub").then(|| self.0.clone())
        }
        fn set(&self, _name: &str, _value: &str) -> Result<(), String> {
            Ok(())
        }
        fn delete(&self, _name: &str) -> Result<(), String> {
            Ok(())
        }
        fn confirm(&self, _reason: &str) -> Result<(), String> {
            Ok(())
        }
    }

    /// The admin row check as `checked_admin` runs it, over `store` and no generation in Turso.
    fn check_with(
        store: std::sync::Arc<dyn crate::ctl::keychain::KeyStore>,
        sig: &rowsig::RowSig,
    ) -> Result<(), String> {
        let ring = std::sync::Arc::new(crate::ctl::keychain::Keyring::new(store));
        let io = crate::Io::new(std::io::sink(), std::io::sink()).with_keyring(ring);
        let (_run, _entered) = crate::ctx::begin(io);
        azinit::util::install_crypto_provider();
        let ctl = Ctl::with_token("http://127.0.0.1:9", None, "trial");
        admin_row_check(&ctl, false, &node(), sig)
    }

    /// TESTREVIEW27 (report 5, P3): `admin_row_trusted` was tested with literal pins, and the pins
    /// `checked_admin` reads came through a keychain read that turned a failure into "none": an
    /// unreadable keychain with `master_generations` emptied looked like a fresh install, and
    /// any row got the admin token. Through the check `checked_admin` runs, a keychain that cannot
    /// be read refuses an unsigned row; an empty one that reads (a fresh install) takes it.
    #[test]
    fn an_unreadable_keychain_with_the_generations_deleted_sends_no_token() {
        let unsigned = rowsig::RowSig::default();
        let r = check_with(std::sync::Arc::new(Unreadable), &unsigned);
        assert!(r.is_err(), "an unreadable keychain read as a fresh install");
        assert!(
            check_with(std::sync::Arc::new(Empty), &unsigned).is_ok(),
            "a fresh install"
        );
        // the pins come from the keychain through the same read: one holding the master's
        // public half refuses the unsigned row and takes the row that master signed
        let master = MasterKey::generate(1);
        let holding = || std::sync::Arc::new(Holding(master.anchor()));
        assert!(check_with(holding(), &unsigned).is_err());
        assert!(check_with(holding(), &signed(&master, &node())).is_ok());
    }

    /// A row an unfinished rotation's next master signed counts (the keychain's `-next`).
    #[test]
    fn a_row_signed_by_token_master_next_is_accepted() {
        let (old, next) = (MasterKey::generate(1), MasterKey::generate(2));
        let pins = vec![
            Pin::parse_anchor(&old.anchor()).unwrap(),
            Pin::parse_anchor(&next.anchor()).unwrap(),
        ];
        let row = node();
        assert!(admin_row_trusted(&pins, true, &row, &signed(&next, &row)).is_ok());
        let only_old = &pins[..1];
        assert!(admin_row_trusted(only_old, true, &row, &signed(&next, &row)).is_err());
    }
}

#[cfg(test)]
#[path = "ops_reports_tests.rs"]
mod report_decision_tests;

#[cfg(test)]
#[path = "ops_seen_tests.rs"]
mod seen_tests;

#[cfg(test)]
mod report_key_tests {
    use super::*;

    #[test]
    fn a_reported_links_key_is_split_off_and_sealed_to_the_moderation_key_only() {
        let (url, key) = split_link_key("https://share.example/s/0123abcd#k=00ff");
        assert_eq!(url, "https://share.example/s/0123abcd");
        assert_eq!(key.as_deref(), Some("#k=00ff"));
        assert_eq!(
            link_id_of(&url),
            "0123abcd",
            "the stored URL names its link"
        );
        let viewer = "https://view.example/#m=https%3A%2F%2Fb1%2Fx&k=ab";
        let (url, key) = split_link_key(viewer);
        assert_eq!(url, "https://view.example/");
        assert_eq!(key.as_deref(), Some("#m=https%3A%2F%2Fb1%2Fx&k=ab"));
        assert_eq!(
            split_link_key("https://x.example/a?b=c"),
            ("https://x.example/a?b=c".into(), None)
        );
        assert_eq!(
            split_link_key("https://x.example/a#").1,
            None,
            "an empty fragment is none"
        );
        let moderation = azlin_proto::keys::BoxKey::generate();
        let sealed = seal_link_key(&moderation.public_b64(), "#k=00ff").unwrap();
        assert!(!sealed.contains("00ff"), "{sealed}");
        assert_eq!(
            open_link_key(&moderation, &sealed).as_deref(),
            Some("#k=00ff")
        );
        let other = azlin_proto::keys::BoxKey::generate();
        assert_eq!(open_link_key(&other, &sealed), None);
    }
}

//! Upkeep nobody has to remember (§4.9 "Rotation schedule"). It runs in the token server's periodic
//! work (`Service::tick`: the Worker's cron, `azctl token` natively) and in `azctl node token
//! renew`:
//! - **block secrets:** the current and the next epoch of the minting generation, sealed to every
//!   block and signed (insert or ignore). The same rows `ctl block secret-rotate` writes, so either
//!   may run first; without it credentials stop verifying once the sealed epochs are over.
//! - **node Turso tokens:** a node whose newest token ends within [`RENEW_BEFORE_SECS`] (or that has
//!   none on record) gets a fresh one from Turso's Platform API, sealed to the node's box key in
//!   `node_tokens`. The node takes it at its next look (`azinit::s3d::node_token`).
//!
//! The token server holds the token master already (it mints credentials from it), so sealing the
//! epochs ahead adds no secret to it. The Platform API token is one more: scope it to the
//! environment's group and `db:mint-token` alone.
//!
//! A node token reaches only the tables a node uses (M10, Turso's fine-grained permissions): the
//! tables [`azlin_proto::authority::TABLES`] gives the node role, read-only or with all four verbs
//! ([`node_permissions`]), and never the payment side, the tax books, the drives' tokens or the
//! schema.

use azlin_proto::control::{Block, Node};
use azlin_proto::hrana::{Check, Client, HttpPost, Stmt, Tx, TxError};
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig::RowSig;
use azlin_proto::units::Days;
use serde::{Deserialize, Serialize};

/// A node's token is renewed this long before it ends: from its third day on, with four days for
/// an upkeep that stopped to come back (`token-server-stalled` pages after 3 hours).
pub const RENEW_BEFORE_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(4 * 86_400);
/// How long a node token minted here lives. Turso revokes no single token, so a fenced node's
/// token reaches the nodes' tables until it ends (ARCH27 C17): a week, not a month.
pub const NODE_TOKEN_DAYS: Days = Days::new(7);
/// How long the daily export's read-only token of the whole database lives (B10). It reads every
/// table, so a compromised export node keeps that for at most this long (ARCH27 C19).
pub const EXPORT_TOKEN_DAYS: Days = Days::new(2);
/// An export token is renewed this long before it ends: every day.
pub const EXPORT_RENEW_BEFORE_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::hours(24);
/// Turso's Platform API.
pub const PLATFORM_API: &str = "https://api.turso.tech";

/// Where node tokens are minted: Turso's Platform API with a token that may mint for the
/// environment's database (the secrets repo's `<env>/token-server.turso_*`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TursoPlatform {
    /// A Platform API token that may mint for the database: a [`Secret`](azlin_proto::Secret).
    #[serde(serialize_with = "azlin_proto::secret::exposed")]
    pub api_token: azlin_proto::Secret<String>,
    /// The organization's slug.
    pub org: String,
    /// The database's name (`azlin-trial`).
    pub database: String,
    /// Another base URL than [`PLATFORM_API`] (a local stand-in).
    #[serde(default)]
    pub base: Option<String>,
}

/// The body of a node token's mint: Turso's fine-grained permissions (`turso db tokens create
/// -p <tables>:<actions>`, the Platform API's `fine_grained_permissions`), generated from the write
/// authority matrix ([`azlin_proto::authority`]): the tables the node role may read - its poll
/// (blocks, nodes, keys, secrets, buckets, the signed rows it trusts), the release images it upgrades
/// to, the cluster map, its TLS rows and its own renewed tokens - and the tables it may write: its
/// heartbeat and reports, its logs, and what a block's leader keeps (rollups, compaction, quota,
/// restore and cold-export queues). Nothing else and no schema action; a statement of the node on
/// another table is refused by Turso. A pin (ARCH27 RF12): `rf12_pin_node_token_tables` reads the
/// tables from the node's SQL and fails until the matrix grants exactly them (RF19 step 2: the hand
/// lists `NODE_READS` and `NODE_WRITES` this came from are gone; the matrix is edited by hand, where a
/// human reads it).
pub fn node_permissions() -> serde_json::Value {
    azlin_proto::authority::node_permissions()
}

/// `POST .../databases/{db}/auth/tokens?expiration=<days>d`, the permissions in the body
/// ([`node_permissions`]).
pub fn mint_url(p: &TursoPlatform, life: Days) -> String {
    let days = life.get();
    let base = p
        .base
        .as_deref()
        .unwrap_or(PLATFORM_API)
        .trim_end_matches('/');
    format!(
        "{base}/v1/organizations/{}/databases/{}/auth/tokens?expiration={days}d",
        p.org, p.database
    )
}

/// A fresh database token for a node, `life` long, scoped to the node's tables.
pub async fn mint<P: HttpPost>(http: &P, p: &TursoPlatform, life: Days) -> Result<String, String> {
    let url = mint_url(p, life);
    let body = node_permissions().to_string().into_bytes();
    let (status, body) = http
        .post_json(&url, Some(p.api_token.expose().as_str()), body)
        .await
        .map_err(|e| format!("Turso Platform API: {e}"))?;
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
    if status != 200 {
        let why = v["error"]
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| String::from_utf8_lossy(&body).chars().take(200).collect());
        return Err(format!("Turso Platform API {status}: {why}"));
    }
    v["jwt"]
        .as_str()
        .map(String::from)
        .ok_or_else(|| "Turso Platform API: no jwt in the answer".to_string())
}

const INSERT_TOKEN: &str =
    "insert or replace into node_tokens(node_id, not_after, sealed, created_at) values(?,?,?,?)";

// ---- the export token (B10) ----------------------------------------------------------------------

/// node_config's key naming the nodes that export the control database every day
/// (`azinit::s3d::turso_export`): node ids, comma-separated. Each gets an export token.
pub const EXPORT_NODES_KEY: &str = azlin_proto::watcher::EXPORT_NODES_KEY;

/// The node ids `value` (node_config's [`EXPORT_NODES_KEY`]) names; what does not read as one is
/// left out.
pub fn export_nodes(value: &str) -> Vec<i64> {
    value
        .split(',')
        .filter_map(|v| v.trim().parse::<i64>().ok())
        .filter(|id| *id > 0)
        .collect()
}

/// `POST .../databases/{db}/auth/tokens?expiration=<days>d&authorization=read-only`: a token that
/// reads every table and writes none, for the daily export.
pub fn export_mint_url(p: &TursoPlatform, life: Days) -> String {
    format!("{}&authorization=read-only", mint_url(p, life))
}

/// A fresh read-only token of the whole database, `life` long: the export node reads every table
/// with it (its own node token reaches only the nodes' tables, M10).
pub async fn mint_export<P: HttpPost>(
    http: &P,
    p: &TursoPlatform,
    life: Days,
) -> Result<String, String> {
    let url = export_mint_url(p, life);
    let (status, body) = http
        .post_json(&url, Some(p.api_token.expose().as_str()), b"{}".to_vec())
        .await
        .map_err(|e| format!("Turso Platform API: {e}"))?;
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
    if status != 200 {
        let why = v["error"]
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| String::from_utf8_lossy(&body).chars().take(200).collect());
        return Err(format!("Turso Platform API {status}: {why}"));
    }
    v["jwt"]
        .as_str()
        .map(String::from)
        .ok_or_else(|| "Turso Platform API: no jwt in the answer".to_string())
}

/// The `export_tokens` row of `jwt` for a node: sealed to its box key, ending when the token ends.
pub(crate) fn export_token_row(
    node_id: i64,
    box_pubkey: &str,
    jwt: &str,
    now: i64,
) -> Result<Stmt, String> {
    let not_after = azlin_proto::hrana::jwt_exp(jwt)
        .unwrap_or(now.saturating_add(EXPORT_TOKEN_DAYS.secs().to_i64()));
    let sealed = azlin_proto::keys::seal_to_b64(box_pubkey, jwt.as_bytes())
        .map_err(|e| format!("node {node_id}: {e}"))?;
    Ok(Stmt::new(
        "insert or replace into export_tokens(node_id, not_after, sealed, created_at) values(?,?,?,?)",
        azlin_proto::args![node_id, not_after, sealed, now],
    ))
}

/// The `node_tokens` row of `jwt` for a node: sealed to its box key, ending when the token ends
/// (its `exp`; without one `now` + [`NODE_TOKEN_DAYS`]). Written through [`node_token_tx`] only.
pub(crate) fn node_token_row(
    node_id: i64,
    box_pubkey: &str,
    jwt: &str,
    now: i64,
) -> Result<Stmt, String> {
    let not_after = azlin_proto::hrana::jwt_exp(jwt)
        .unwrap_or(now.saturating_add(NODE_TOKEN_DAYS.secs().to_i64()));
    let sealed = azlin_proto::keys::seal_to_b64(box_pubkey, jwt.as_bytes())
        .map_err(|e| format!("node {node_id}: {e}"))?;
    Ok(Stmt::new(
        INSERT_TOKEN,
        azlin_proto::args![node_id, not_after, sealed, now],
    ))
}

/// Why a token's row is not written: the node it is sealed to was removed (a fence) or got
/// another box key after it was read.
pub const NODE_GONE: &str = "the node was removed or got another key meanwhile";

/// `row`, a secret sealed to node `node_id`'s box key `box_pubkey`, as a transaction that holds
/// only while the node is still there with that key (ARCH27 K2-11): a node fenced while its token
/// was minted gets no row, and the token reaches nothing.
pub fn sealed_to_node(row: Stmt, node_id: i64, box_pubkey: &str) -> Tx {
    let mut tx = Tx::new();
    tx.push(row).check(
        Check::Exists(
            "select 1 from nodes where id = ? and box_pubkey = ?".into(),
            azlin_proto::args![node_id, box_pubkey],
        ),
        NODE_GONE,
    );
    tx
}

/// The `node_tokens` row of `jwt` for a node ([`node_token_row`]), written only while the node is
/// still there with its key ([`sealed_to_node`]).
pub fn node_token_tx(node_id: i64, box_pubkey: &str, jwt: &str, now: i64) -> Result<Tx, String> {
    let row = node_token_row(node_id, box_pubkey, jwt, now)?;
    Ok(sealed_to_node(row, node_id, box_pubkey))
}

/// Writes `tx` ([`sealed_to_node`]): `Ok(false)` when the node was gone.
async fn write_sealed<H: HttpPost>(db: &Client<H>, tx: &Tx) -> Result<bool, String> {
    match db.commit(tx).await {
        Ok(_) => Ok(true),
        Err(TxError::Refused(_)) => Ok(false),
        Err(TxError::Failed(e)) => Err(e.to_string()),
    }
}

/// The nodes (`(id, box_pubkey)`) whose newest token (`newest`: node -> its `not_after`) ends
/// within `renew_before` seconds of `now` ([`RENEW_BEFORE_SECS`], [`EXPORT_RENEW_BEFORE_SECS`]),
/// or that have none on record.
pub fn due_nodes(
    nodes: &[(i64, String)],
    newest: &[(i64, i64)],
    now: i64,
    renew_before: i64,
) -> Vec<i64> {
    nodes
        .iter()
        .filter(|(id, _)| {
            let ends = newest
                .iter()
                .filter(|(n, _)| n == id)
                .map(|(_, t)| *t)
                .max();
            ends.is_none_or(|t| t - now < renew_before)
        })
        .map(|(id, _)| *id)
        .collect()
}

const INSERT_SECRET: &str = "insert or ignore into block_secrets(block_id, epoch, sealed, not_before, not_after, sig) values(?,?,?,?,?,?)";

/// The `block_secrets` rows missing at `now` for `blocks` (`(id, box_pubkey)`): the current and
/// the next epoch of `master`, unless `existing` (`(block, epoch word)`) has them.
pub fn missing_epochs(
    blocks: &[(i64, String)],
    existing: &[(i64, i64)],
    master: &MasterKey,
    now: i64,
) -> Result<Vec<Stmt>, String> {
    use azlin_proto::creds::epoch_of;
    use azlin_proto::master::BlockSecretRow;
    let current = epoch_of(now);
    let mut out = Vec::new();
    for (id, box_pubkey) in blocks {
        for epoch in [current, current + 1] {
            let word = master.word(epoch);
            if existing.contains(&(*id, word as i64)) {
                continue;
            }
            let row = BlockSecretRow::new(master, *id as u32, box_pubkey, epoch)
                .map_err(|e| format!("block {id}: {e}"))?;
            out.push(Stmt::new(INSERT_SECRET, row.args()));
        }
    }
    Ok(out)
}

/// The blocks a secret may be sealed to (RCONTROL17 RC1): `(id, box_pubkey)` of each row of
/// `rows` one of `signers` signed, and the ids of the others. `signers`: the generations that
/// count now; none for a database before generations, where no row is signed yet and every row
/// counts (as on the nodes).
pub fn sealable_blocks(
    rows: &[(Block, RowSig)],
    signers: Option<&[MasterKey]>,
) -> (Vec<(i64, String)>, Vec<i64>) {
    let (mut ok, mut refused) = (Vec::new(), Vec::new());
    for (b, sig) in rows {
        match signers {
            Some(masters) if !azlin_proto::rowsig::block_signed(masters, b, sig) => {
                refused.push(b.id)
            }
            _ => ok.push((b.id, b.box_pubkey.clone())),
        }
    }
    (ok, refused)
}

/// The nodes a Turso token may be sealed to (RCONTROL17 RC2): `(id, box_pubkey)` of each row of
/// `rows` one of `signers` signed, in one of `blocks` (the blocks [`sealable_blocks`] took), and
/// the ids of the others. `signers` as there.
pub fn sealable_nodes(
    rows: &[(Node, RowSig)],
    blocks: &[i64],
    signers: Option<&[MasterKey]>,
) -> (Vec<(i64, String)>, Vec<i64>) {
    let (mut ok, mut refused) = (Vec::new(), Vec::new());
    for (n, sig) in rows {
        let counts = match signers {
            Some(masters) => {
                blocks.contains(&n.block_id) && azlin_proto::rowsig::node_signed(masters, n, sig)
            }
            None => true,
        };
        if counts {
            ok.push((n.id, n.box_pubkey.clone()));
        } else {
            refused.push(n.id);
        }
    }
    (ok, refused)
}

/// Every `blocks` row with its signature.
async fn blocks_signed<H: HttpPost>(db: &Client<H>) -> Result<Vec<(Block, RowSig)>, String> {
    use azlin_proto::control::rows::{row_block, row_sig};
    let rows = db
        .query("select * from blocks order by id", vec![])
        .await
        .map_err(|e| e.to_string())?;
    Ok(rows.iter().map(|r| (row_block(r), row_sig(r))).collect())
}

/// Seals what [`missing_epochs`] finds for the blocks [`sealable_blocks`] takes: how many rows
/// it wrote, and the blocks it refused (their rows no master in `signers` signed: a Turso
/// writer's, or a block `azctl` has not signed yet).
pub async fn seal_epochs<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    signers: Option<&[MasterKey]>,
    now: i64,
) -> Result<(usize, Vec<i64>), String> {
    let (blocks, refused) = sealable_blocks(&blocks_signed(db).await?, signers);
    let existing: Vec<(i64, i64)> = db
        .query(
            "select block_id, epoch from block_secrets where not_after > ?",
            azlin_proto::args![now],
        )
        .await
        .map_err(|e| e.to_string())?
        .iter()
        .map(|r| (r.i64("block_id"), r.i64("epoch")))
        .collect();
    let stmts = missing_epochs(&blocks, &existing, master, now)?;
    if !stmts.is_empty() {
        db.execute_many(&stmts).await.map_err(|e| e.to_string())?;
    }
    Ok((stmts.len(), refused))
}

/// What [`renew_node_tokens`] did: the nodes renewed, the node rows refused (no master signed
/// them, RCONTROL17 RC2), the nodes whose mint or write failed (each on its own, RC19).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Renewal {
    pub renewed: Vec<i64>,
    pub refused: Vec<i64>,
    pub failed: Vec<(i64, String)>,
}

/// Mints and seals a token for every node [`due_nodes`] names. `signers`: the generations that
/// count (see [`sealable_blocks`]).
pub async fn renew_node_tokens<H: HttpPost, P: HttpPost>(
    db: &Client<H>,
    http: &P,
    p: &TursoPlatform,
    signers: Option<&[MasterKey]>,
    now: i64,
) -> Result<Renewal, String> {
    use azlin_proto::control::rows::{row_node, row_sig};
    let (blocks, _) = sealable_blocks(&blocks_signed(db).await?, signers);
    let block_ids: Vec<i64> = blocks.iter().map(|(id, _)| *id).collect();
    let rows: Vec<(Node, RowSig)> = db
        .query("select * from nodes order by id", vec![])
        .await
        .map_err(|e| e.to_string())?
        .iter()
        .map(|r| (row_node(r), row_sig(r)))
        .collect();
    let (nodes, refused) = sealable_nodes(&rows, &block_ids, signers);
    let newest: Vec<(i64, i64)> = db
        .query(
            "select node_id, max(not_after) as not_after from node_tokens group by node_id",
            vec![],
        )
        .await
        .map_err(|e| e.to_string())?
        .iter()
        .map(|r| (r.i64("node_id"), r.i64("not_after")))
        .collect();
    let due = due_nodes(&nodes, &newest, now, RENEW_BEFORE_SECS.to_i64());
    let mut out = Renewal {
        refused,
        ..Renewal::default()
    };
    for id in due {
        let Some((_, key)) = nodes.iter().find(|(n, _)| *n == id) else {
            continue;
        };
        // each node on its own: one failure leaves the others renewed (RC19); a node fenced
        // while its token was minted gets no row (K2-11)
        let done = match mint(http, p, NODE_TOKEN_DAYS).await {
            Ok(jwt) => match node_token_tx(id, key, &jwt, now) {
                Ok(tx) => write_sealed(db, &tx).await,
                Err(e) => Err(e),
            },
            Err(e) => Err(e),
        };
        match done {
            Ok(true) => out.renewed.push(id),
            Ok(false) => out.refused.push(id),
            Err(e) => out.failed.push((id, e)),
        }
    }
    // what ended a day ago is no use to anyone
    let old = "delete from node_tokens where not_after < ?";
    if let Err(e) = db.execute(old, azlin_proto::args![now - 86_400]).await {
        out.failed
            .push((0, format!("forgetting ended tokens: {e}")));
    }
    Ok(out)
}

/// The export tokens (B10): every node node_config's [`EXPORT_NODES_KEY`] names (and whose row a
/// master signed) whose newest export token ends within [`EXPORT_RENEW_BEFORE_SECS`], or that has none,
/// gets a read-only token of the whole database, sealed to it in `export_tokens`. A node no longer
/// named loses its rows (its token itself runs to its end: Turso revokes no single token).
pub async fn renew_export_tokens<H: HttpPost, P: HttpPost>(
    db: &Client<H>,
    http: &P,
    p: &TursoPlatform,
    signers: Option<&[MasterKey]>,
    now: i64,
) -> Result<Renewal, String> {
    use azlin_proto::control::rows::{row_node, row_sig};
    let named: Vec<i64> = db
        .query(
            "select value from node_config where key = ?",
            azlin_proto::args![EXPORT_NODES_KEY],
        )
        .await
        .map_err(|e| e.to_string())?
        .first()
        .map(|r| export_nodes(&r.str("value")))
        .unwrap_or_default();
    db.execute_many(&[
        Stmt::new(crate::schema_table("export_tokens"), vec![]),
        Stmt::new(
            format!(
                "delete from export_tokens where node_id not in ({})",
                if named.is_empty() {
                    "0".to_string()
                } else {
                    named
                        .iter()
                        .map(i64::to_string)
                        .collect::<Vec<_>>()
                        .join(",")
                }
            ),
            vec![],
        ),
    ])
    .await
    .map_err(|e| e.to_string())?;
    if named.is_empty() {
        return Ok(Renewal::default());
    }
    let (blocks, _) = sealable_blocks(&blocks_signed(db).await?, signers);
    let block_ids: Vec<i64> = blocks.iter().map(|(id, _)| *id).collect();
    let rows: Vec<(Node, RowSig)> = db
        .query("select * from nodes order by id", vec![])
        .await
        .map_err(|e| e.to_string())?
        .iter()
        .map(|r| (row_node(r), row_sig(r)))
        .collect();
    let (nodes, refused) = sealable_nodes(&rows, &block_ids, signers);
    let nodes: Vec<(i64, String)> = nodes
        .into_iter()
        .filter(|(id, _)| named.contains(id))
        .collect();
    let newest: Vec<(i64, i64)> = db
        .query(
            "select node_id, max(not_after) as not_after from export_tokens group by node_id",
            vec![],
        )
        .await
        .map_err(|e| e.to_string())?
        .iter()
        .map(|r| (r.i64("node_id"), r.i64("not_after")))
        .collect();
    let mut out = Renewal {
        refused: refused
            .into_iter()
            .filter(|id| named.contains(id))
            .collect(),
        ..Renewal::default()
    };
    for id in due_nodes(&nodes, &newest, now, EXPORT_RENEW_BEFORE_SECS.to_i64()) {
        let Some((_, key)) = nodes.iter().find(|(n, _)| *n == id) else {
            continue;
        };
        // a node fenced while its token was minted gets no row (K2-11): this token reads all
        let done = match mint_export(http, p, EXPORT_TOKEN_DAYS).await {
            Ok(jwt) => match export_token_row(id, key, &jwt, now) {
                Ok(row) => write_sealed(db, &sealed_to_node(row, id, key)).await,
                Err(e) => Err(e),
            },
            Err(e) => Err(e),
        };
        match done {
            Ok(true) => out.renewed.push(id),
            Ok(false) => out.refused.push(id),
            Err(e) => out.failed.push((id, e)),
        }
    }
    let old = "delete from export_tokens where not_after < ?";
    if let Err(e) = db.execute(old, azlin_proto::args![now - 86_400]).await {
        out.failed
            .push((0, format!("forgetting ended export tokens: {e}")));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Mutex;

    use azlin_proto::creds::{self, EPOCH_LEAD_SECS, EPOCH_SECS};
    use azlin_proto::hrana::Value;
    use azlin_proto::keys::{ed, BoxKey};

    use super::*;

    fn ready<F: Future>(f: F) -> F::Output {
        let mut f = std::pin::pin!(f);
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        loop {
            if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut cx) {
                return v;
            }
        }
    }

    /// Turso's Platform API as recorded in `iso/fixtures/turso/`, and what was asked of it.
    struct Platform {
        answer: &'static str,
        status: u16,
        asked: Mutex<Vec<(String, Option<String>)>>,
        bodies: Mutex<Vec<Vec<u8>>>,
    }

    impl Platform {
        fn new(fixture: &'static str, status: u16) -> Platform {
            Platform {
                answer: fixture,
                status,
                asked: Mutex::new(Vec::new()),
                bodies: Mutex::new(Vec::new()),
            }
        }
    }

    fn fixture(name: &str) -> Vec<u8> {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/turso")
            .join(name);
        std::fs::read(p).unwrap()
    }

    #[cfg(not(target_family = "wasm"))]
    impl HttpPost for Platform {
        fn post_json<'a>(
            &'a self,
            url: &'a str,
            bearer: Option<&'a str>,
            body: Vec<u8>,
        ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
            let asked = (url.to_string(), bearer.map(String::from));
            self.asked.lock().unwrap().push(asked);
            self.bodies.lock().unwrap().push(body);
            let (status, body) = (self.status, fixture(self.answer));
            Box::pin(async move { Ok((status, body)) })
        }
    }

    fn platform() -> TursoPlatform {
        TursoPlatform {
            api_token: "platform-token".into(),
            org: "azlin".into(),
            database: "azlin-trial".into(),
            base: None,
        }
    }

    const MINTED: &str = "POST v1_organizations_azlin_databases_azlin-trial_auth_tokens.json";
    const REFUSED: &str = "POST v1_organizations_azlin_databases_azlin-trial_auth_tokens 401.json";

    fn text(v: &Value) -> String {
        match v {
            Value::Text(s) => s.clone(),
            other => panic!("not text: {other:?}"),
        }
    }

    fn int(v: &Value) -> i64 {
        v.as_i64().unwrap()
    }

    #[test]
    fn turso_is_asked_for_a_thirty_day_token_of_the_nodes_tables_with_the_platform_token() {
        assert_eq!(
            mint_url(&platform(), Days::new(30)),
            "https://api.turso.tech/v1/organizations/azlin/databases/azlin-trial/auth/tokens?expiration=30d"
        );
        let api = Platform::new(MINTED, 200);
        let jwt = ready(mint(&api, &platform(), Days::new(30))).unwrap();
        assert!(jwt.starts_with("eyJ"), "{jwt}");
        let asked = api.asked.lock().unwrap().clone();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].1.as_deref(), Some("platform-token"));
        // M10: the node's tables only, as `turso db tokens create -p` sends them
        let body: serde_json::Value =
            serde_json::from_slice(&api.bodies.lock().unwrap()[0]).unwrap();
        let rules = body["fine_grained_permissions"].as_array().unwrap();
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0]["a"], serde_json::json!(["data_read"]));
        assert!(rules[0]["t"]
            .as_array()
            .unwrap()
            .contains(&"block_secrets".into()));
        assert!(rules[1]["t"]
            .as_array()
            .unwrap()
            .contains(&"node_status".into()));
        // sealed for the node, ending when the token does
        let node_key = BoxKey::generate();
        let row = node_token_row(7, &node_key.public_b64(), &jwt, 1_791_590_400).unwrap();
        assert!(row.sql.contains("node_tokens"), "{}", row.sql);
        assert_eq!(int(&row.args[0]), 7);
        assert_eq!(int(&row.args[1]), 1_794_182_400, "the token's exp");
        let sealed = text(&row.args[2]);
        assert_eq!(node_key.unseal_b64(&sealed).unwrap(), jwt.as_bytes());
    }

    #[test]
    fn a_node_token_names_only_tables_of_the_schema_and_none_of_the_payment_side() {
        let tables: std::collections::BTreeSet<String> =
            azlin_proto::hrana::schema_columns(crate::SCHEMA_SQL)
                .into_iter()
                .map(|(t, _, _)| t)
                .collect();
        use azlin_proto::authority::{tables_with, Role, Verb};
        let reads = tables_with(Role::Node, Verb::READ);
        let writes = tables_with(Role::Node, Verb::ALL);
        for t in reads.iter().chain(&writes) {
            assert!(tables.contains(*t), "{t} is no table of control.sql");
        }
        assert!(!reads.iter().any(|t| writes.contains(t)), "each table once");
        for kept_away in [
            "checkouts",
            "payment_events",
            "drives",
            "drive_tokens",
            "recovery_keys",
            "rollout_log",
            "operator_keys",
            "schema_meta",
            "operator_inventory",
            "reports",
        ] {
            assert!(
                !reads.contains(&kept_away) && !writes.contains(&kept_away),
                "{kept_away}"
            );
        }
    }

    /// The tables the node's SQL names (ARCH27 RF12, K9-11, C04's list half), read from the
    /// node's shipped code: every string literal of azinit's modules (as the compiler walks them
    /// from lib.rs and main.rs, `#[cfg(test)]` items left out) that starts like a statement, and
    /// those of the azlin-proto items the node calls - a function or constant it names by its
    /// module (`image::read_artifact`) or imports, a method it calls of a type it imports
    /// (`TlsRequest`'s `.upsert()`). A table counts when control.sql has it.
    mod node_sql {
        use std::collections::{BTreeMap, BTreeSet};
        use std::path::PathBuf;

        use azlin_proto::pins::source::{self, Tok};

        /// Statements of the node its token need not cover, and why: `(table, the statement's
        /// start, why)`. Each one is still in the code (a stale line fails).
        pub const NOT_THE_TOKENS: &[(&str, &str, &str)] = &[
            (
                "buckets",
                "insert or replace into buckets(",
                "s3-tests' CreateBucket hook: dev builds only (auth::test_hooks), whose stacks give the nodes a full token",
            ),
            (
                "buckets",
                "update buckets set deleted_at = ? where name = ?",
                "s3-tests' DeleteBucket hook: the same",
            ),
        ];

        pub fn iso() -> PathBuf {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
        }

        /// control.sql's tables.
        pub fn known() -> BTreeSet<String> {
            azlin_proto::hrana::schema_columns(crate::SCHEMA_SQL)
                .into_iter()
                .map(|(t, _, _)| t)
                .collect()
        }

        /// `(reads, writes)` of one statement: `into` / `update` / `delete from` a known table
        /// write it, `from` / `join` read it. Not a statement (no select, insert, update, delete,
        /// replace or with first): nothing.
        pub fn tables_of(stmt: &str, known: &BTreeSet<String>) -> (Vec<String>, Vec<String>) {
            let low = stmt.trim().to_ascii_lowercase();
            let first = low.split_whitespace().next().unwrap_or("");
            if !["select", "insert", "update", "delete", "replace", "with"].contains(&first)
                || low.split_whitespace().nth(1).is_none()
            {
                return (Vec::new(), Vec::new());
            }
            let words: Vec<&str> = low
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .filter(|w| !w.is_empty())
                .collect();
            let (mut reads, mut writes) = (Vec::new(), Vec::new());
            let table = |k: usize| {
                words
                    .get(k)
                    .filter(|w| known.contains(**w))
                    .map(|w| w.to_string())
            };
            let mut k = 0;
            while k < words.len() {
                match words[k] {
                    "into" | "update" => writes.extend(table(k + 1)),
                    "delete" if words.get(k + 1) == Some(&"from") => {
                        writes.extend(table(k + 2));
                        k += 2;
                        continue;
                    }
                    "from" | "join" => reads.extend(table(k + 1)),
                    _ => {}
                }
                k += 1;
            }
            (reads, writes)
        }

        /// The node's statements: `(the statement, where it is)`.
        pub fn statements() -> Vec<(String, String)> {
            let iso = iso();
            let azinit = iso.join("crates/azinit/src");
            let mut node = source::modules(&azinit.join("lib.rs"));
            node.extend(source::modules(&azinit.join("main.rs")));
            // the module trees of azinit's targets (a declared file it cannot read fails the walk)
            assert!(node.len() >= 100, "azinit's modules: {}", node.len());
            let mut out = Vec::new();
            let mut all: Vec<Tok> = Vec::new();
            for m in &node {
                let at = m
                    .file
                    .strip_prefix(&iso)
                    .unwrap_or(&m.file)
                    .display()
                    .to_string();
                for t in &m.toks {
                    if let Tok::Str(s) = t {
                        out.push((s.clone(), at.clone()));
                    }
                }
                all.extend(m.toks.iter().cloned());
            }
            let known = known();
            let is_sql = |s: &str| {
                let (r, w) = tables_of(s, &known);
                !r.is_empty() || !w.is_empty()
            };
            let uses: Vec<Vec<String>> = source::uses(&all)
                .into_iter()
                .filter(|u| u.first().is_some_and(|f| f == "azlin_proto"))
                .collect();
            let imported = |module: &[String], name: &str| {
                uses.iter().any(|u| {
                    module.iter().all(|seg| u.contains(seg)) && u.iter().any(|x| x == name)
                })
            };
            for m in source::modules(&iso.join("crates/azlin-proto/src/lib.rs")) {
                if m.path.first().is_some_and(|p| p == "pins") {
                    continue;
                }
                let last = m.path.last().map(String::as_str).unwrap_or("azlin_proto");
                for item in source::items(&m.toks) {
                    if !item.strings().any(&is_sql) {
                        continue;
                    }
                    let called = match &item.owner {
                        None => {
                            source::has_path(&all, last, &item.name)
                                || imported(&m.path, &item.name)
                        }
                        Some(ty) => {
                            (imported(&m.path, ty) || source::has_path(&all, last, ty))
                                && (source::calls_method(&all, &item.name)
                                    || source::has_path(&all, ty, &item.name))
                        }
                    };
                    if called {
                        let at = format!(
                            "azlin-proto {}::{}{}",
                            m.path.join("::"),
                            item.owner
                                .as_ref()
                                .map(|o| format!("{o}::"))
                                .unwrap_or_default(),
                            item.name
                        );
                        out.extend(item.strings().map(|s| (s.to_string(), at.clone())));
                    }
                }
            }
            out
        }

        /// What the node reads (and does not write) and what it writes, each table with where;
        /// the statements of [`NOT_THE_TOKENS`] left out, and those found.
        #[allow(clippy::type_complexity)]
        pub fn node_tables() -> (
            BTreeMap<String, BTreeSet<String>>,
            BTreeMap<String, BTreeSet<String>>,
            BTreeSet<usize>,
        ) {
            let known = known();
            let (mut reads, mut writes) = (BTreeMap::new(), BTreeMap::new());
            let mut exempted = BTreeSet::new();
            for (stmt, at) in statements() {
                let (r, w) = tables_of(&stmt, &known);
                let low = stmt.trim().to_ascii_lowercase();
                for t in w {
                    if let Some(i) = NOT_THE_TOKENS
                        .iter()
                        .position(|(table, start, _)| *table == t && low.starts_with(start))
                    {
                        exempted.insert(i);
                        continue;
                    }
                    writes
                        .entry(t)
                        .or_insert_with(BTreeSet::new)
                        .insert(at.clone());
                }
                for t in r {
                    reads
                        .entry(t)
                        .or_insert_with(BTreeSet::new)
                        .insert(at.clone());
                }
            }
            reads.retain(|t, _| !writes.contains_key(t));
            (reads, writes, exempted)
        }
    }

    /// ARCH27 M41: the block leader's canary writes `canary_runs` with the node's own token; the
    /// scan of the node's code finds the statement, and the token's writes cover it.
    #[test]
    fn m41_the_leaders_canary_writes_canary_runs_on_the_node_token() {
        let (_, writes, _) = node_sql::node_tables();
        let at = writes
            .get("canary_runs")
            .expect("the node writes canary_runs");
        assert!(at.iter().any(|w| w.contains("canary")), "{at:?}");
        assert!(azlin_proto::authority::tables_with(
            azlin_proto::authority::Role::Node,
            azlin_proto::authority::Verb::ALL
        )
        .contains(&"canary_runs"));
        let p = node_permissions();
        let rules = p["fine_grained_permissions"].as_array().unwrap();
        assert!(rules.iter().any(|r| r["t"]
            .as_array()
            .is_some_and(|t| t.iter().any(|t| t == "canary_runs"))
            && r["a"]
                .as_array()
                .is_some_and(|a| a.iter().any(|a| a == "data_delete"))));
    }

    /// What the matrix grants the node role: the tables it only reads, the tables it writes.
    fn granted() -> (
        std::collections::BTreeSet<String>,
        std::collections::BTreeSet<String>,
    ) {
        use azlin_proto::authority::{Role, Verb, TABLES};
        let by = |keep: fn(Verb) -> bool| -> std::collections::BTreeSet<String> {
            TABLES
                .iter()
                .filter(|t| keep(t.verbs(Role::Node)))
                .map(|t| t.name.to_string())
                .collect()
        };
        (by(|v| v == Verb::READ), by(Verb::writes))
    }

    /// The pin (ARCH27 RF12, K9-11, C04): the tables the matrix ([`azlin_proto::authority`]) grants
    /// the node role are exactly the tables the node's SQL reads and writes. A statement on a table
    /// the token does not grant is refused by Turso in production only (the local stack's node tokens
    /// are full ones), and a grant no statement uses is access the node does not need. Since RF19
    /// step 2 the matrix is the policy and is edited by hand, where a human reads it: this test never
    /// writes it (it wrote the lists `NODE_READS` and `NODE_WRITES` under `UPDATE_PINS=1`).
    #[test]
    fn rf12_pin_node_token_tables() {
        use std::collections::BTreeSet;
        // UPDATE_PINS where CI runs fails here, whether or not the pin holds
        let updating = azlin_proto::pins::updating();
        let (reads, writes, exempted) = node_sql::node_tables();
        // the scan found the node's own statements (an empty scan passes nothing)
        assert!(
            writes.contains_key("node_status")
                && writes.contains_key("node_events")
                && reads.contains_key("block_secrets"),
            "the scan of the node's code found no statements: {reads:?} {writes:?}"
        );
        assert_eq!(
            exempted.len(),
            node_sql::NOT_THE_TOKENS.len(),
            "every line of NOT_THE_TOKENS is still a statement of the node: {exempted:?}"
        );
        let want_reads: BTreeSet<String> = reads.keys().cloned().collect();
        let want_writes: BTreeSet<String> = writes.keys().cloned().collect();
        let (have_reads, have_writes) = granted();
        if (&have_reads, &have_writes) == (&want_reads, &want_writes) {
            return;
        }
        let mut why = Vec::new();
        for (t, at) in &writes {
            if !have_writes.contains(t) {
                why.push(format!(
                    "the node writes {t} ({at:?}): authority::TABLES gives the node role no write on it"
                ));
            }
        }
        for (t, at) in &reads {
            if !have_reads.contains(t) {
                why.push(format!(
                    "the node reads {t} ({at:?}): authority::TABLES gives the node role no read on it"
                ));
            }
        }
        for t in have_reads.difference(&want_reads) {
            why.push(format!(
                "authority::TABLES lets the node read {t}, which no statement of the node reads only"
            ));
        }
        for t in have_writes.difference(&want_writes) {
            why.push(format!(
                "authority::TABLES lets the node write {t}, which no statement of the node writes"
            ));
        }
        panic!(
            "the node token's tables (authority::TABLES, edited by hand{}) are not the node's SQL's:\n{}",
            if updating {
                "; UPDATE_PINS=1 does not write the matrix"
            } else {
                ""
            },
            why.join("\n")
        );
    }

    /// REVIEW28 X-AR2-A3: the node needs `restore_requests` to read and to update (the leader's
    /// loop: the queued rows, then the status of one it ran or refused). It never adds a row and never
    /// deletes one - that is the token server's and the operator's - so the grant of all four verbs is
    /// wider than the code, and narrowing it is safe for the node the moment Turso is shown to enforce
    /// the narrower grant (`authority::C04_RUN`; the experiment is `azctl`'s
    /// `c04_turso_refuses_the_verbs_a_token_does_not_hold`, which needs the owner's Turso account). This
    /// holds the first half now: no statement of the node inserts into, replaces in or deletes from the
    /// table, and it does update it.
    #[test]
    fn x_ar2_a3_the_node_never_adds_or_deletes_restore_requests() {
        let known = node_sql::known();
        let mut updates = 0;
        let mut wide = Vec::new();
        for (stmt, at) in node_sql::statements() {
            let (_, written) = node_sql::tables_of(&stmt, &known);
            if !written.iter().any(|t| t == "restore_requests") {
                continue;
            }
            let low = stmt.trim().to_ascii_lowercase();
            if low.starts_with("update") {
                updates += 1;
            } else {
                wide.push(format!("{at}: {}", &stmt[..stmt.len().min(80)]));
            }
        }
        assert!(
            updates >= 2,
            "the leader updates a request's status where it ran it and where it refused it: {updates}"
        );
        assert!(
            wide.is_empty(),
            "the node adds to or deletes from restore_requests, so its grant cannot be narrowed to read and update: {wide:#?}"
        );
    }

    /// X-AR2-A3 / Q38: until the experiment has been run, the matrix grants the node all four verbs
    /// on `restore_requests`: a narrowing nobody has seen enforced would state more than Turso does.
    /// Once `C04_RUN` is set, the grant is read and update, the minted body says so, and nothing else
    /// moves.
    #[test]
    fn x_ar2_a3_the_narrowing_follows_the_experiment_and_nothing_else() {
        use azlin_proto::authority::{table, Role, Verb, C04_RUN, TABLES};
        let want = if C04_RUN {
            Verb::READ.with(Verb::UPDATE)
        } else {
            Verb::ALL
        };
        assert_eq!(
            table("restore_requests").unwrap().verbs(Role::Node),
            want,
            "the node's grant on restore_requests"
        );
        // no other table's node grant depends on the experiment: only this row can be narrowed
        let narrow: Vec<&str> = TABLES
            .iter()
            .filter(|t| {
                let v = t.verbs(Role::Node);
                v != Verb::NONE && v != Verb::READ && v != Verb::ALL
            })
            .map(|t| t.name)
            .collect();
        assert_eq!(
            narrow,
            if C04_RUN {
                vec!["restore_requests"]
            } else {
                vec![]
            }
        );
        let body = node_permissions();
        let rules = body["fine_grained_permissions"].as_array().unwrap();
        assert_eq!(rules.len(), if C04_RUN { 3 } else { 2 });
    }

    /// K9-11: a table the node's SQL writes is one its token may write. `buckets` is written by
    /// the s3-tests hooks alone (dev builds), named in `NOT_THE_TOKENS`; any other write of a
    /// read-only table fails here. The statement parser: writes, reads, and not a statement.
    #[test]
    fn k9_11_the_node_writes_only_tables_its_token_may_write() {
        let known = node_sql::known();
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(
            node_sql::tables_of(
                "insert into node_events(node_id) select id from nodes where id = ?",
                &known
            ),
            (s(&["nodes"]), s(&["node_events"]))
        );
        assert_eq!(
            node_sql::tables_of(
                "insert into tls_requests(node_id) values(?) on conflict(node_id) do update set names = excluded.names",
                &known
            ),
            (s(&[]), s(&["tls_requests"])),
            "an upsert's `do update set` names no table"
        );
        assert_eq!(
            node_sql::tables_of("delete from node_logs where at < ?", &known),
            (s(&[]), s(&["node_logs"])),
            "a delete's table is a write, not a read"
        );
        assert_eq!(
            node_sql::tables_of("select the newest from nodes for the page", &known).1,
            s(&[])
        );
        assert_eq!(
            node_sql::tables_of("updated from nodes", &known),
            (s(&[]), s(&[])),
            "not a statement"
        );
        let (_, writes, _) = node_sql::node_tables();
        let (_, may_write) = granted();
        let refused: Vec<&String> = writes.keys().filter(|t| !may_write.contains(*t)).collect();
        assert!(
            refused.is_empty(),
            "the node writes tables its token may not: {refused:?} ({writes:?})"
        );
        assert!(
            !writes.contains_key("buckets"),
            "the node writes buckets outside the dev hooks: {:?}",
            writes.get("buckets")
        );
    }

    #[test]
    fn a_refused_mint_says_what_turso_said() {
        let api = Platform::new(REFUSED, 401);
        let err = ready(mint(&api, &platform(), Days::new(30))).unwrap_err();
        assert!(
            err.contains("401") && err.contains("db:mint-token"),
            "{err}"
        );
    }

    /// ARCH27 C17/C19: Turso revokes no single token, so a fenced node keeps its token to its
    /// end. A node's token lives a week and is renewed from its third day; the export token,
    /// which reads every table, lives two days and is renewed every day.
    #[test]
    fn c17_a_node_token_lives_a_week_and_is_renewed_four_days_before_it_ends() {
        let now = 1_791_590_400;
        let day = 86_400;
        assert_eq!(
            NODE_TOKEN_DAYS.get(),
            7,
            "a fenced node's token reaches its tables a week at most"
        );
        assert!(
            NODE_TOKEN_DAYS.secs().to_i64() > RENEW_BEFORE_SECS.to_i64() + 2 * day,
            "renewed well after it was minted, not at every hourly tick"
        );
        let nodes: Vec<(i64, String)> = (1..=5).map(|i| (i, format!("key{i}"))).collect();
        // a fresh one, one minted 2 days ago, one with 3 days left, an ended one, none at all
        let newest = vec![
            (1, now + 7 * day),
            (2, now + 5 * day),
            (3, now + 3 * day),
            (4, now - day),
        ];
        assert_eq!(
            due_nodes(&nodes, &newest, now, RENEW_BEFORE_SECS.to_i64()),
            vec![3, 4, 5]
        );
        // a node's newest token counts, not an older one beside it
        let both = vec![(3, now + day), (3, now + 6 * day)];
        assert!(due_nodes(&nodes[2..3], &both, now, RENEW_BEFORE_SECS.to_i64()).is_empty());
    }

    #[test]
    fn c19_the_export_token_lives_two_days_and_is_renewed_every_day() {
        let now = 1_791_590_400;
        let day = 86_400;
        assert_eq!(
            EXPORT_TOKEN_DAYS.get(),
            2,
            "the whole database, two days at most"
        );
        let nodes: Vec<(i64, String)> = (1..=3).map(|i| (i, format!("key{i}"))).collect();
        let newest = vec![(1, now + 2 * day), (2, now + day - 1)];
        assert_eq!(
            due_nodes(&nodes, &newest, now, EXPORT_RENEW_BEFORE_SECS.to_i64()),
            vec![2, 3]
        );
        assert!(
            export_mint_url(&platform(), EXPORT_TOKEN_DAYS)
                .contains("expiration=2d&authorization=read-only"),
            "{}",
            export_mint_url(&platform(), EXPORT_TOKEN_DAYS)
        );
    }

    #[test]
    fn the_current_and_the_next_epoch_are_sealed_for_every_block_and_nothing_twice() {
        let master = MasterKey::new(1, [3; 32]);
        let (k1, k2) = (BoxKey::generate(), BoxKey::generate());
        let blocks = vec![(1, k1.public_b64()), (2, k2.public_b64())];
        let now = 1_791_590_400;
        let current = creds::epoch_of(now);
        let existing = vec![(1, master.word(current) as i64)];
        let stmts = missing_epochs(&blocks, &existing, &master, now).unwrap();
        let rows: Vec<(i64, u32)> = stmts
            .iter()
            .map(|s| (int(&s.args[0]), int(&s.args[1]) as u32))
            .collect();
        assert_eq!(
            rows,
            vec![
                (1, master.word(current + 1)),
                (2, master.word(current)),
                (2, master.word(current + 1))
            ]
        );
        for s in &stmts {
            assert!(
                s.sql.starts_with("insert or ignore into block_secrets"),
                "{}",
                s.sql
            );
            let (block, word) = (int(&s.args[0]) as u32, int(&s.args[1]) as u32);
            let epoch = creds::word_epoch(word);
            let key = if block == 1 { &k1 } else { &k2 };
            let secret: [u8; 32] = key
                .unseal_b64(&text(&s.args[2]))
                .unwrap()
                .try_into()
                .unwrap();
            assert_eq!(secret, master.block_secret(block, epoch));
            let (start, end) = creds::epoch_window(epoch);
            let (nb, na) = (int(&s.args[3]), int(&s.args[4]));
            assert_eq!(
                (nb, na),
                (start - EPOCH_LEAD_SECS.to_i64(), end + EPOCH_SECS.to_i64()),
                "as ctl seals"
            );
            let msg = azlin_proto::master::block_secret_message(block, word, nb, na, &secret);
            assert!(ed::verify_b64(&master.public_b64(), &msg, &text(&s.args[5])).is_ok());
        }
        let all: Vec<(i64, i64)> = rows
            .iter()
            .map(|(b, w)| (*b, *w as i64))
            .chain(existing)
            .collect();
        assert!(missing_epochs(&blocks, &all, &master, now)
            .unwrap()
            .is_empty());
    }

    fn signed_block(id: i64, key: &str, by: Option<&MasterKey>) -> (Block, RowSig) {
        let b = Block {
            id,
            name: format!("b{id}"),
            endpoint: format!("https://b{id}.s3.example"),
            box_pubkey: key.to_string(),
            k: 2,
            m: 1,
            backend: "local".into(),
            created_at: 1_790_000_000,
        };
        let sig = by.map(|m| m.sign_row(&azlin_proto::rowsig::block_msg(&b)));
        (b, RowSig { sig, version: 0 })
    }

    fn signed_node(id: i64, block_id: i64, key: &str, by: Option<&MasterKey>) -> (Node, RowSig) {
        let n = Node {
            id,
            block_id,
            slot: 0,
            name: format!("n{id}"),
            sign_pubkey: format!("sign{id}"),
            mesh_id: String::new(),
            box_pubkey: key.to_string(),
            cluster_addr: format!("10.0.0.{id}:7000"),
            public_url: format!("https://n{id}.s3.example"),
            desired_release: None,
            created_at: 1_790_000_000,
            ipv4: None,
            ipv6: None,
            site: None,
            profile: None,
            datacenter: None,
        };
        let sig = by.map(|m| m.sign_row(&azlin_proto::rowsig::node_msg(&n, 2)));
        (n, RowSig { sig, version: 2 })
    }

    #[test]
    fn a_block_row_no_master_signed_gets_no_secret_sealed_to_it() {
        let (ours, theirs) = (MasterKey::new(0, [3; 32]), MasterKey::new(0, [4; 32]));
        let mut swapped = signed_block(4, "real", Some(&ours));
        swapped.0.box_pubkey = "a writer's key".into();
        let rows = vec![
            signed_block(1, "k1", Some(&ours)),
            signed_block(2, "k2", None),
            signed_block(3, "k3", Some(&theirs)),
            swapped,
        ];
        let (ok, refused) = sealable_blocks(&rows, Some(std::slice::from_ref(&ours)));
        assert_eq!(ok, vec![(1, "k1".to_string())]);
        assert_eq!(
            refused,
            vec![2, 3, 4],
            "unsigned, another master's, its key swapped"
        );
        let (all, none) = sealable_blocks(&rows, None);
        assert_eq!(
            all.len(),
            4,
            "before generations every row counts, as on the nodes"
        );
        assert!(none.is_empty());
    }

    #[test]
    fn a_node_row_no_master_signed_gets_no_turso_token() {
        let (ours, theirs) = (MasterKey::new(0, [3; 32]), MasterKey::new(0, [4; 32]));
        let mut swapped = signed_node(4, 1, "real", Some(&ours));
        swapped.0.box_pubkey = "a writer's key".into();
        let rows = vec![
            signed_node(1, 1, "k1", Some(&ours)),
            signed_node(2, 1, "k2", None),
            signed_node(3, 1, "k3", Some(&theirs)),
            swapped,
            signed_node(5, 2, "k5", Some(&ours)),
        ];
        let (ok, refused) = sealable_nodes(&rows, &[1], Some(std::slice::from_ref(&ours)));
        assert_eq!(ok, vec![(1, "k1".to_string())]);
        assert_eq!(
            refused,
            vec![2, 3, 4, 5],
            "node 5's block is not one that counts"
        );
        let (all, _) = sealable_nodes(&rows, &[], None);
        assert_eq!(all.len(), 5, "before generations every row counts");
    }

    /// A database answering from `answers`, and every statement it was sent.
    fn database(
        answers: Vec<(&'static str, Vec<crate::tests::Row>)>,
    ) -> (
        Client<crate::tests::Scripted>,
        std::sync::Arc<Mutex<Vec<serde_json::Value>>>,
    ) {
        let db = crate::tests::Scripted::new(answers);
        let sent = db.sent.clone();
        (Client::new(db, "http://127.0.0.1:1", None), sent)
    }

    fn node_json(n: &(Node, RowSig)) -> crate::tests::Row {
        use serde_json::json;
        let (n, sig) = n;
        vec![
            ("id", json!(n.id)),
            ("block_id", json!(n.block_id)),
            ("slot", json!(n.slot)),
            ("name", json!(n.name)),
            ("sign_pubkey", json!(n.sign_pubkey)),
            ("box_pubkey", json!(n.box_pubkey)),
            ("cluster_addr", json!(n.cluster_addr)),
            ("public_url", json!(n.public_url)),
            ("created_at", json!(n.created_at)),
            ("version", json!(sig.version)),
            ("sig", json!(sig.sig)),
        ]
    }

    fn block_json(b: &(Block, RowSig)) -> crate::tests::Row {
        use serde_json::json;
        let (b, sig) = b;
        vec![
            ("id", json!(b.id)),
            ("name", json!(b.name)),
            ("endpoint", json!(b.endpoint)),
            ("box_pubkey", json!(b.box_pubkey)),
            ("k", json!(b.k)),
            ("m", json!(b.m)),
            ("created_at", json!(b.created_at)),
            ("backend", json!(b.backend)),
            ("sig", json!(sig.sig)),
        ]
    }

    #[test]
    fn the_upkeep_mints_turso_tokens_only_for_node_rows_a_master_signed() {
        let m = MasterKey::new(0, [7; 32]);
        let (k1, k2) = (BoxKey::generate(), BoxKey::generate());
        let block = signed_block(1, &BoxKey::generate().public_b64(), Some(&m));
        let ours = signed_node(1, 1, &k1.public_b64(), Some(&m));
        let planted = signed_node(2, 1, &k2.public_b64(), None);
        let (db, sent) = database(vec![
            ("from blocks", vec![block_json(&block)]),
            ("from nodes", vec![node_json(&ours), node_json(&planted)]),
        ]);
        let api = Platform::new(MINTED, 200);
        let now = 1_791_590_400;
        let done = ready(renew_node_tokens(&db, &api, &platform(), Some(&[m]), now)).unwrap();
        assert_eq!(done.renewed, vec![1]);
        assert_eq!(done.refused, vec![2], "the planted row gets nothing");
        assert_eq!(api.asked.lock().unwrap().len(), 1, "one mint, for node 1");
        let sent = sent.lock().unwrap();
        let sealed_for: Vec<String> = sent
            .iter()
            .filter(|s| s["sql"].as_str().unwrap_or("").contains("into node_tokens"))
            .map(|s| s["args"][0]["value"].as_str().unwrap_or("").to_string())
            .collect();
        assert_eq!(sealed_for, vec!["1".to_string()]);
    }

    /// TESTREVIEW27 (upkeep.rs:901) on Turso's SQL: the node fenced - its row deleted - between
    /// the renewal's read and its token row's write gets no row: the guard runs as the database
    /// runs it, not as a script answers it. The control, the node still there, gets its token row.
    #[test]
    fn k2_11_a_node_fenced_while_its_token_was_minted_gets_no_token_row_on_turso_s_sql() {
        let m = MasterKey::new(0, [7; 32]);
        let run = |fenced: bool| {
            let db = crate::sqlite_db::Sqlite::new();
            let client = Client::new(db.clone(), "http://127.0.0.1:1", None);
            let block = azlin_proto::control::Block {
                id: 1,
                name: "b1".into(),
                endpoint: "http://127.0.0.1:9000".into(),
                box_pubkey: BoxKey::generate().public_b64(),
                k: 2,
                m: 1,
                backend: "local".into(),
                created_at: 1,
            };
            db.exec(&format!(
                "insert into blocks(id, name, endpoint, box_pubkey, k, m, backend, created_at) values(1, 'b1', 'http://127.0.0.1:9000', '{}', 2, 1, 'local', 1)",
                block.box_pubkey
            ));
            ready(azlin_proto::rowsig::sign_block(&client, &m, &block)).unwrap();
            db.exec(&format!(
                "insert into nodes(id, block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at) values(1, 1, 0, 'n1', 'c2lnbg==', '{}', '10.0.0.1:7000', 'http://n1.test', 1)",
                BoxKey::generate().public_b64()
            ));
            let first = azlin_proto::rowsig::Signer {
                master: &m,
                counts: None,
            };
            ready(azlin_proto::rowsig::update_node(&client, first, 1, 1, |_| {})).unwrap();
            if fenced {
                db.interleave("into node_tokens", "delete from nodes where id = 1");
            }
            let api = Platform::new(MINTED, 200);
            let now = 1_791_590_400;
            let done = ready(renew_node_tokens(
                &client,
                &api,
                &platform(),
                Some(std::slice::from_ref(&m)),
                now,
            ))
            .unwrap();
            assert_eq!(api.asked.lock().unwrap().len(), 1, "the token was minted");
            (done, db.count("from node_tokens"))
        };
        let (done, rows) = run(true);
        assert!(done.renewed.is_empty(), "{done:?}");
        assert_eq!(done.refused, vec![1], "{done:?}");
        assert_eq!(rows, 0, "no token row for the fenced node");
        let (done, rows) = run(false);
        assert_eq!(done.renewed, vec![1], "{done:?}");
        assert_eq!(rows, 1, "the node still there gets its row");
    }

    #[test]
    fn one_failed_mint_does_not_starve_the_other_nodes() {
        let m = MasterKey::new(0, [7; 32]);
        let block = signed_block(1, &BoxKey::generate().public_b64(), Some(&m));
        let a = signed_node(1, 1, "not a key", Some(&m));
        let b = signed_node(2, 1, &BoxKey::generate().public_b64(), Some(&m));
        let (db, _) = database(vec![
            ("from blocks", vec![block_json(&block)]),
            ("from nodes", vec![node_json(&a), node_json(&b)]),
        ]);
        let api = Platform::new(MINTED, 200);
        let now = 1_791_590_400;
        let done = ready(renew_node_tokens(&db, &api, &platform(), Some(&[m]), now)).unwrap();
        assert_eq!(done.renewed, vec![2], "node 2 renewed after node 1 failed");
        assert_eq!(done.failed.len(), 1, "{:?}", done.failed);
        assert_eq!(done.failed[0].0, 1);
    }
}

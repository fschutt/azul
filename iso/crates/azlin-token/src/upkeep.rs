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

use azlin_proto::hrana::{Client, HttpPost, Stmt};
use azlin_proto::master::MasterKey;
use serde::{Deserialize, Serialize};

/// A node's token is renewed this long before it ends.
pub const RENEW_BEFORE_SECS: i64 = 10 * 86_400;
/// How long a node token minted here lives.
pub const NODE_TOKEN_DAYS: u32 = 30;
/// Turso's Platform API.
pub const PLATFORM_API: &str = "https://api.turso.tech";

/// Where node tokens are minted: Turso's Platform API with a token that may mint for the
/// environment's database (the secrets repo's `<env>/token-server.turso_*`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TursoPlatform {
    pub api_token: String,
    /// The organization's slug.
    pub org: String,
    /// The database's name (`azlin-trial`).
    pub database: String,
    /// Another base URL than [`PLATFORM_API`] (a local stand-in).
    #[serde(default)]
    pub base: Option<String>,
}

/// `POST .../databases/{db}/auth/tokens?expiration=<days>d&authorization=full-access`.
pub fn mint_url(p: &TursoPlatform, days: u32) -> String {
    let base = p
        .base
        .as_deref()
        .unwrap_or(PLATFORM_API)
        .trim_end_matches('/');
    format!(
        "{base}/v1/organizations/{}/databases/{}/auth/tokens?expiration={days}d&authorization=full-access",
        p.org, p.database
    )
}

/// A fresh database token for the nodes, `days` long.
pub async fn mint<P: HttpPost>(http: &P, p: &TursoPlatform, days: u32) -> Result<String, String> {
    let url = mint_url(p, days);
    let (status, body) = http
        .post_json(&url, Some(p.api_token.as_str()), b"{}".to_vec())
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

/// The `node_tokens` row of `jwt` for a node: sealed to its box key, ending when the token ends
/// (its `exp`; without one `now` + [`NODE_TOKEN_DAYS`]).
pub fn node_token_row(node_id: i64, box_pubkey: &str, jwt: &str, now: i64) -> Result<Stmt, String> {
    let not_after =
        azlin_proto::hrana::jwt_exp(jwt).unwrap_or(now + NODE_TOKEN_DAYS as i64 * 86_400);
    let sealed = azlin_proto::keys::seal_to_b64(box_pubkey, jwt.as_bytes())
        .map_err(|e| format!("node {node_id}: {e}"))?;
    Ok(Stmt::new(
        INSERT_TOKEN,
        azlin_proto::args![node_id, not_after, sealed, now],
    ))
}

/// The nodes (`(id, box_pubkey)`) whose newest token (`newest`: node -> its `not_after`) ends
/// within [`RENEW_BEFORE_SECS`] of `now`, or that have none on record.
pub fn due_nodes(nodes: &[(i64, String)], newest: &[(i64, i64)], now: i64) -> Vec<i64> {
    nodes
        .iter()
        .filter(|(id, _)| {
            let ends = newest
                .iter()
                .filter(|(n, _)| n == id)
                .map(|(_, t)| *t)
                .max();
            ends.is_none_or(|t| t - now < RENEW_BEFORE_SECS)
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
    use azlin_proto::creds::{epoch_of, epoch_window, EPOCH_LEAD_SECS, EPOCH_SECS};
    let current = epoch_of(now);
    let mut out = Vec::new();
    for (id, box_pubkey) in blocks {
        for epoch in [current, current + 1] {
            let word = master.word(epoch);
            if existing.contains(&(*id, word as i64)) {
                continue;
            }
            let block = *id as u32;
            let (start, end) = epoch_window(epoch);
            let (nb, na) = (start - EPOCH_LEAD_SECS, end + EPOCH_SECS);
            let secret = master.block_secret(block, epoch);
            let sealed = azlin_proto::keys::seal_to_b64(box_pubkey, &secret)
                .map_err(|e| format!("block {id}: {e}"))?;
            let sig = master.sign_block_secret(block, word, nb, na, &secret);
            let args = azlin_proto::args![*id, word as i64, sealed, nb, na, sig];
            out.push(Stmt::new(INSERT_SECRET, args));
        }
    }
    Ok(out)
}

/// Seals what [`missing_epochs`] finds; how many rows it wrote.
pub async fn seal_epochs<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    now: i64,
) -> Result<usize, String> {
    let blocks: Vec<(i64, String)> = db
        .query("select id, box_pubkey from blocks", vec![])
        .await
        .map_err(|e| e.to_string())?
        .iter()
        .map(|r| (r.i64("id"), r.str("box_pubkey")))
        .collect();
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
    Ok(stmts.len())
}

/// Mints and seals a token for every node [`due_nodes`] names; the nodes it renewed.
pub async fn renew_node_tokens<H: HttpPost, P: HttpPost>(
    db: &Client<H>,
    http: &P,
    p: &TursoPlatform,
    now: i64,
) -> Result<Vec<i64>, String> {
    let nodes: Vec<(i64, String)> = db
        .query("select id, box_pubkey from nodes", vec![])
        .await
        .map_err(|e| e.to_string())?
        .iter()
        .map(|r| (r.i64("id"), r.str("box_pubkey")))
        .collect();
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
    let due = due_nodes(&nodes, &newest, now);
    let mut renewed = Vec::new();
    for id in due {
        let Some((_, key)) = nodes.iter().find(|(n, _)| *n == id) else {
            continue;
        };
        let jwt = mint(http, p, NODE_TOKEN_DAYS).await?;
        let row = node_token_row(id, key, &jwt, now)?;
        db.execute_many(&[row]).await.map_err(|e| e.to_string())?;
        renewed.push(id);
    }
    // what ended a day ago is no use to anyone
    let old = "delete from node_tokens where not_after < ?";
    let _ = db.execute(old, azlin_proto::args![now - 86_400]).await;
    Ok(renewed)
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
    }

    impl Platform {
        fn new(fixture: &'static str, status: u16) -> Platform {
            Platform {
                answer: fixture,
                status,
                asked: Mutex::new(Vec::new()),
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
            _body: Vec<u8>,
        ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
            let asked = (url.to_string(), bearer.map(String::from));
            self.asked.lock().unwrap().push(asked);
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
    fn turso_is_asked_for_a_thirty_day_full_access_token_with_the_platform_token() {
        assert_eq!(
            mint_url(&platform(), 30),
            "https://api.turso.tech/v1/organizations/azlin/databases/azlin-trial/auth/tokens?expiration=30d&authorization=full-access"
        );
        let api = Platform::new(MINTED, 200);
        let jwt = ready(mint(&api, &platform(), 30)).unwrap();
        assert!(jwt.starts_with("eyJ"), "{jwt}");
        let asked = api.asked.lock().unwrap().clone();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].1.as_deref(), Some("platform-token"));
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
    fn a_refused_mint_says_what_turso_said() {
        let api = Platform::new(REFUSED, 401);
        let err = ready(mint(&api, &platform(), 30)).unwrap_err();
        assert!(
            err.contains("401") && err.contains("db:mint-token"),
            "{err}"
        );
    }

    #[test]
    fn a_node_token_is_renewed_ten_days_before_it_ends_and_a_node_without_one_gets_one() {
        let now = 1_791_590_400;
        let day = 86_400;
        let nodes: Vec<(i64, String)> = (1..=4).map(|i| (i, format!("key{i}"))).collect();
        let newest = vec![(1, now + 20 * day), (2, now + 9 * day), (3, now - day)];
        assert_eq!(due_nodes(&nodes, &newest, now), vec![2, 3, 4]);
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
                (start - EPOCH_LEAD_SECS, end + EPOCH_SECS),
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
}

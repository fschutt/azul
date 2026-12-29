//! `azctl audit`: the operator's actions (`rollout_log`), every one of a window, newest first
//! (REVIEW-AZCTL-2026-10 "Coverage"): who did what and when, beside the logs of the nodes.
//!
//! M13: each row names its operator (`ctl:<login>`) and is signed with that operator's audit key
//! (one per machine and environment, made on first use and kept in its keychain, its public half
//! in `operator_keys`), and chained to the row before it by hash. The table is append-only
//! (triggers), so a row that was changed, removed or slipped in breaks the chain `audit` checks.

use std::collections::BTreeMap;

use azlin_proto::args;
use azlin_proto::hrana::{Rows, Stmt};
use azlin_proto::keys::{ed, Seed};
use serde::Serialize;

use super::control::Ctl;

/// The keychain entry of this machine's audit key (`<env>/audit-key`): a seed, read without
/// asking (it signs only audit rows).
pub const AUDIT_KEY: &str = "audit-key";

/// This machine's audit key for one environment.
pub struct AuditKey {
    pub id: String,
    pub pubkey: String,
    seed: Seed,
}

impl AuditKey {
    /// The key of `seed`.
    pub fn of(seed: Seed) -> AuditKey {
        let pubkey = seed.public_keys().0;
        AuditKey {
            id: key_id(&pubkey),
            pubkey,
            seed,
        }
    }

    /// The key itself, for the backups this computer makes: the daily one runs without a person, and
    /// this is the one key it may use unasked.
    #[must_use]
    pub fn signing_key(&self) -> ed25519_dalek::SigningKey {
        self.seed.identity()
    }

    /// `hash` signed, base64.
    pub fn sign(&self, hash: &str) -> String {
        ed::sign_b64(&self.seed.identity(), hash.as_bytes())
    }
}

/// The id of an audit key: the first 8 bytes of SHA-256 of its public half (base64), hex.
pub fn key_id(pubkey_b64: &str) -> String {
    azlin_proto::hex(&azlin_proto::sha256(pubkey_b64.as_bytes())[..8])
}

/// This machine's audit key for `env`, made and kept in the keychain on first use.
///
/// Made only where the keychain says it holds none: a key store that could not be read stops the
/// run, since a new key beside the old one signs rows the trail's checks cannot tie to this
/// machine's earlier ones (X-DELTA-OPS-CMD-25).
pub fn audit_key(env: &str) -> anyhow::Result<AuditKey> {
    let name = super::config::secret_name(env, AUDIT_KEY);
    let (s, _) =
        super::keychain::kept_or_made(&name, "the audit key", || Ok(Seed::generate().to_b64()))?;
    let seed = Seed::from_b64(s.trim()).map_err(|e| anyhow::anyhow!("{name}: {e}"))?;
    Ok(AuditKey::of(seed))
}

/// This machine's audit key for `env` when the keychain holds one: for a check, which makes no key.
///
/// # Errors
/// The keychain could not be read, or what it holds is no key.
pub fn audit_key_held(env: &str) -> anyhow::Result<Option<AuditKey>> {
    use super::keychain::{not_read, read, Read};
    let name = super::config::secret_name(env, AUDIT_KEY);
    match read(&name) {
        Read::Found(s) => Seed::from_b64(s.trim())
            .map(|seed| Some(AuditKey::of(seed)))
            .map_err(|e| anyhow::anyhow!("{name}: {e}")),
        Read::Absent => Ok(None),
        Read::Failed(why) => Err(not_read("the audit key", &why)),
    }
}

/// The hash of a rollout_log row: SHA-256 over the row before it (`prev`) and its fields, as one
/// JSON array (no field runs into the next), hex.
pub fn entry_hash(
    prev: &str,
    at: i64,
    actor: &str,
    action: &str,
    detail: Option<&str>,
    key_id: &str,
) -> String {
    let body = serde_json::json!(["azlin-audit-v1", prev, at, actor, action, detail, key_id]);
    azlin_proto::hex(&azlin_proto::sha256(body.to_string().as_bytes()))
}

/// The statements that append one signed row after `prev` (the newest row's hash, '' for the
/// first), the key's public half registered beside them.
pub fn append_stmts(
    key: &AuditKey,
    login: &str,
    prev: &str,
    at: i64,
    actor: &str,
    action: &str,
    detail: Option<&str>,
) -> Vec<Stmt> {
    let hash = entry_hash(prev, at, actor, action, detail, &key.id);
    let sig = key.sign(&hash);
    vec![
        Stmt::new(
            "insert or ignore into operator_keys(key_id, pubkey, name, added_at) values(?,?,?,?)",
            args![key.id.clone(), key.pubkey.clone(), login, at],
        ),
        Stmt::new(
            "insert into rollout_log(at, actor, action, detail, key_id, prev_hash, hash, sig) values(?,?,?,?,?,?,?,?)",
            args![at, actor, action, detail, key.id.clone(), prev, hash, sig],
        ),
    ]
}

/// The hash of the newest chained row: what the next row follows ('' before the first).
pub const NEWEST_HASH: &str =
    "select hash from rollout_log where hash is not null order by id desc limit 1";

/// What the `prev` of a chain's first row starts with when it commits to the unsigned rows
/// from before the chain ([`pre_chain_digest`]).
pub const PRE_CHAIN: &str = "pre:";

/// The rows from before the chain, at its start (no chained row yet): every row, in id order.
pub const PRE_CHAIN_ROWS: &str = "select id, at, actor, action, detail, key_id, prev_hash, hash, sig from rollout_log where hash is null order by id";

/// The rows a chain's start commits to and the start itself: the unsigned rows below the first
/// row whose `prev` is a [`PRE_CHAIN`] digest, and that row (none for a chain begun before it).
pub const CHAIN_START_ROWS: &str = "select id, at, actor, action, detail, key_id, prev_hash, hash, sig from rollout_log where id <= (select min(id) from rollout_log where prev_hash like 'pre:%') order by id";

/// What the first row of a chain follows: `pre:` and the SHA-256 of the unsigned rows from
/// before it (id, time, actor, action, detail; in id order). A row slipped in among them later -
/// with a low id and stamped before the chain, which the database writer controls - or one
/// changed or removed, no longer matches (TESTREVIEW27 audit_tests.rs:149).
pub fn pre_chain_digest(rows: &[ChainRow]) -> String {
    let mut unsigned: Vec<&ChainRow> = rows.iter().filter(|r| r.hash.is_none()).collect();
    unsigned.sort_by_key(|r| r.id);
    let body: Vec<serde_json::Value> = unsigned
        .iter()
        .map(|r| serde_json::json!([r.id, r.at, r.actor, r.action, r.detail]))
        .collect();
    let text = serde_json::json!(["azlin-audit-pre-v1", body]).to_string();
    format!(
        "{PRE_CHAIN}{}",
        azlin_proto::hex(&azlin_proto::sha256(text.as_bytes()))
    )
}

/// Checks the start of the chain in `rows` (the unsigned rows below its first row and that row,
/// [`CHAIN_START_ROWS`]): the first row's `pre:` digest is that of the unsigned rows below it. A
/// chain begun before the digest (its first `prev` empty) has nothing to check.
pub fn check_pre_chain(rows: &[ChainRow]) -> Result<(), String> {
    let starts: Vec<&ChainRow> = rows
        .iter()
        .filter(|r| {
            r.prev_hash
                .as_deref()
                .is_some_and(|p| p.starts_with(PRE_CHAIN))
        })
        .collect();
    let Some(first) = starts.iter().min_by_key(|r| r.id) else {
        return Ok(());
    };
    if starts.len() > 1 {
        return Err(format!(
            "rows {:?} each start a chain: one was added outside azctl",
            starts.iter().map(|r| r.id).collect::<Vec<_>>()
        ));
    }
    let below: Vec<ChainRow> = rows.iter().filter(|r| r.id < first.id).cloned().collect();
    if below.iter().any(|r| r.hash.is_some()) {
        return Err(format!(
            "row {} starts the chain after chained rows: added outside azctl",
            first.id
        ));
    }
    if first.prev_hash.as_deref() != Some(pre_chain_digest(&below).as_str()) {
        return Err(format!(
            "row {} does not commit to the rows from before the chain: one was added, changed or removed outside azctl",
            first.id
        ));
    }
    Ok(())
}

/// One row as the chain check reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainRow {
    pub id: i64,
    pub at: i64,
    pub actor: String,
    pub action: String,
    pub detail: Option<String>,
    pub key_id: Option<String>,
    pub prev_hash: Option<String>,
    pub hash: Option<String>,
    pub sig: Option<String>,
}

/// Checks `rows` (any order; a window of the log) against `keys` (key id -> public half): every
/// chained row hashes to its hash, is signed by its key and follows the chained row before it in
/// the window; no unchained row comes after the first chained one. The first problem, by row id.
pub fn check_chain(rows: &[ChainRow], keys: &BTreeMap<String, String>) -> Result<(), String> {
    let mut sorted: Vec<&ChainRow> = rows.iter().collect();
    sorted.sort_by_key(|r| r.id);
    // when the chain began: an unsigned row is from before it only if it is not newer (one
    // inserted with a low id but stamped later was added outside azctl, TESTREVIEW27
    // audit_tests.rs:125)
    let signed = |r: &ChainRow| {
        r.key_id.is_some() && r.prev_hash.is_some() && r.hash.is_some() && r.sig.is_some()
    };
    let began = sorted.iter().filter(|r| signed(r)).map(|r| r.at).min();
    let mut before: Option<&str> = None;
    for r in sorted {
        let (Some(key_id), Some(prev), Some(hash), Some(sig)) =
            (&r.key_id, &r.prev_hash, &r.hash, &r.sig)
        else {
            if before.is_some() {
                return Err(format!(
                    "row {} is not signed, after signed rows: added outside azctl",
                    r.id
                ));
            }
            if began.is_some_and(|t| r.at > t) {
                return Err(format!(
                    "row {} is not signed and newer than the first signed row: added outside azctl",
                    r.id
                ));
            }
            continue;
        };
        if let Some(b) = before {
            if prev != b {
                return Err(format!(
                    "row {} does not follow the row before it: a row was removed or slipped in",
                    r.id
                ));
            }
        }
        let want = entry_hash(prev, r.at, &r.actor, &r.action, r.detail.as_deref(), key_id);
        if &want != hash {
            return Err(format!("row {} was changed after it was written", r.id));
        }
        let pubkey = keys
            .get(key_id)
            .ok_or_else(|| format!("row {}: its key {key_id} is not in operator_keys", r.id))?;
        if ed::verify_b64(pubkey, hash.as_bytes(), sig).is_err() {
            return Err(format!(
                "row {}: the signature of key {key_id} does not verify",
                r.id
            ));
        }
        before = Some(hash.as_str());
    }
    Ok(())
}

/// The entries one answer carries at most (the newest).
pub const AUDIT_CAP: usize = 1000;

/// `audit [--days N] [--action <prefix>]`.
#[derive(Debug, Clone, Serialize)]
pub struct AuditDoc {
    pub days: azlin_proto::units::Days,
    pub action: Option<String>,
    pub entries: Vec<AuditEntry>,
    /// More entries than [`AUDIT_CAP`] fall in the window: the oldest are left out.
    pub truncated: bool,
    /// The window's chain ([`check_chain`]): `ok`, else where it breaks.
    pub chain: String,
}

/// One `rollout_log` row.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AuditEntry {
    pub at: i64,
    pub actor: String,
    pub action: String,
    pub detail: Option<String>,
    /// The operator's audit key that signed it; none: a row from before M13.
    pub key_id: Option<String>,
}

/// `value` for a `like ... escape '\'` that matches it literally.
fn like_literal(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        if matches!(c, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// What [`audit_query`] reads of a row.
const COLUMNS: &str = "id, at, actor, action, detail, key_id, prev_hash, hash, sig";

/// The query of the last `days` days (one more row than [`AUDIT_CAP`], to know it was cut),
/// only actions starting with `action` when given.
pub fn audit_query(days: azlin_proto::units::Days, action: Option<&str>, now: i64) -> Stmt {
    let since = now.saturating_sub(days.secs().to_i64());
    let limit = AUDIT_CAP + 1;
    match action.map(str::trim).filter(|a| !a.is_empty()) {
        Some(prefix) => Stmt::new(
            format!("select {COLUMNS} from rollout_log where at >= ? and action like ? escape '\\' order by at desc, id desc limit {limit}"),
            args![since, format!("{}%", like_literal(prefix))],
        ),
        None => Stmt::new(
            format!("select {COLUMNS} from rollout_log where at >= ? order by at desc, id desc limit {limit}"),
            args![since],
        ),
    }
}

/// The document of the rows [`audit_query`] answered, their chain checked with `keys`
/// (`operator_keys`: key id -> public half). A window narrowed to some actions checks only that
/// each of its rows hashes and verifies, not that they follow each other.
pub fn audit_doc(
    rows: &Rows,
    days: azlin_proto::units::Days,
    action: Option<&str>,
    keys: &BTreeMap<String, String>,
) -> AuditDoc {
    let read: Vec<ChainRow> = rows
        .iter()
        .take(AUDIT_CAP)
        .map(|r| ChainRow {
            id: r.i64("id"),
            at: r.i64("at"),
            actor: r.str("actor"),
            action: r.str("action"),
            detail: r.opt_str("detail"),
            key_id: r.opt_str("key_id"),
            prev_hash: r.opt_str("prev_hash"),
            hash: r.opt_str("hash"),
            sig: r.opt_str("sig"),
        })
        .collect();
    let chain = if action.is_some() {
        read.iter()
            .try_for_each(|r| check_chain(std::slice::from_ref(r), keys))
    } else {
        check_chain(&read, keys)
    };
    AuditDoc {
        days,
        action: action.map(String::from),
        truncated: rows.len() > AUDIT_CAP,
        chain: chain.err().unwrap_or_else(|| "ok".to_string()),
        entries: read
            .into_iter()
            .map(|r| AuditEntry {
                at: r.at,
                actor: r.actor,
                action: r.action,
                detail: r.detail,
                key_id: r.key_id,
            })
            .collect(),
    }
}

/// `azctl audit`: the window's rows and their chain, and the chain's start checked against the
/// rows from before it ([`check_pre_chain`]), whatever the window.
pub async fn audit(
    ctl: &Ctl,
    days: azlin_proto::units::Days,
    action: Option<&str>,
) -> anyhow::Result<AuditDoc> {
    let q = audit_query(days, action, azinit::util::now());
    let k = Stmt::new("select key_id, pubkey from operator_keys", vec![]);
    let start = Stmt::new(CHAIN_START_ROWS, vec![]);
    let mut r = ctl.client.execute_many(&[q, k, start]).await?;
    let start = chain_rows(&r.pop().unwrap_or_default());
    let keys: BTreeMap<String, String> = r
        .pop()
        .unwrap_or_default()
        .iter()
        .map(|row| (row.str("key_id"), row.str("pubkey")))
        .collect();
    let rows = r.pop().unwrap_or_default();
    let mut doc = audit_doc(&rows, days, action, &keys);
    if let (true, Err(e)) = (doc.chain == "ok", check_pre_chain(&start)) {
        doc.chain = e;
    }
    Ok(doc)
}

/// The rows of a `rollout_log` query as the chain check reads them.
pub fn chain_rows(rows: &Rows) -> Vec<ChainRow> {
    rows.iter()
        .map(|r| ChainRow {
            id: r.i64("id"),
            at: r.i64("at"),
            actor: r.str("actor"),
            action: r.str("action"),
            detail: r.opt_str("detail"),
            key_id: r.opt_str("key_id"),
            prev_hash: r.opt_str("prev_hash"),
            hash: r.opt_str("hash"),
            sig: r.opt_str("sig"),
        })
        .collect()
}

pub fn audit_text(d: &AuditDoc) -> String {
    let mut out = format!(
        "{} operator action(s) in the last {} day(s){}\n",
        d.entries.len(),
        d.days.get(),
        d.action
            .as_deref()
            .map(|a| format!(" starting with {a}"))
            .unwrap_or_default()
    );
    for e in &d.entries {
        out.push_str(&format!(
            "  {}  {:<6} {:<16} {:<24} {}\n",
            azlin_proto::time::rfc3339(e.at),
            e.actor,
            e.key_id.as_deref().unwrap_or("-"),
            e.action,
            e.detail.as_deref().unwrap_or("")
        ));
    }
    if d.chain != "ok" {
        out.push_str(&format!("  CHAIN BROKEN: {}\n", d.chain));
    }
    if d.truncated {
        out.push_str(&format!(
            "  (the newest {AUDIT_CAP}; --days or --action narrows it)\n"
        ));
    }
    out
}

#[cfg(test)]
#[path = "audit_tests.rs"]
mod tests;

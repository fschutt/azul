//! `azctl secrets rotate box-keys`: the keys that secrets in the control database are sealed to, each
//! changed once from X25519 to the strong form ([`azlin_proto::keys`]).
//!
//! In this order, because each step stands on the one before it:
//!
//! 1. Every node names its strong key in `/admin/status`, over the connection that proves the node's
//!    identity. A node that names none runs a release that cannot open the strong form: the run
//!    stops there and nothing is changed.
//! 2. Each node's row names that key. The node opens what is sealed to either of its keys, so
//!    nothing it holds is lost.
//! 3. Each block gets a new strong key (`block rekey`), sealed to its nodes, with everything that was
//!    sealed to the old one sealed again.
//! 4. The operator's inventory key and moderation key become strong. The older half stays with them
//!    in the keychain for what a node sealed a moment before; the rows are sealed again.
//!
//! A run that stopped is finished by the same command: every step looks at what is there and does
//! what is left. Run again when all is done, it changes nothing.

use azlin_proto::args;
use azlin_proto::control::{Block, Node};
use azlin_proto::keys::{self, BoxKey};
use serde_json::json;

use super::config::{self, secret_name, CtlConfig};
use super::control::Ctl;
use super::keychain;
use super::ops::Ops;
use super::out::{self, Action};
use super::signed::Signed;

/// The columns sealed to the operator's own keys: the leaf of the key in the keychain, the table,
/// its id and the sealed column. Constants, never input.
const SEALED: [(&str, &str, &str, &str); 3] = [
    ("inventory-key", "operator_inventory", "id", "sealed"),
    ("inventory-key", "assets", "id", "sealed"),
    ("moderation-key", "reports", "id", "key_material"),
];

/// What a node answered when it was asked for its strong key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Says {
    /// Its row names a strong key already.
    Done,
    /// The key it names.
    Key(String),
    /// It answered and names none: its release is older.
    Older,
    /// It named a key that is none.
    NoKey(String),
    /// It did not answer.
    Silent(String),
}

/// What there is to do.
#[derive(Debug, Clone, Default)]
pub struct Left {
    pub nodes: Vec<(Signed<Node>, String)>,
    pub blocks: Vec<Signed<Block>>,
    /// The operator's keys that are still X25519, by their leaf.
    pub own: Vec<&'static str>,
    /// The nodes that cannot be changed now, and why.
    pub stuck: Vec<String>,
}

impl Left {
    fn nothing(&self) -> bool {
        self.nodes.is_empty() && self.blocks.is_empty() && self.own.is_empty()
    }
}

/// What a node says itself (`status`) of its strong key.
fn says(n: &Node, status: Result<azlin_proto::admin_doc::NodeAdminStatus, String>) -> Says {
    if keys::is_strong(&n.box_pubkey) {
        return Says::Done;
    }
    match status {
        Err(e) => Says::Silent(e),
        Ok(s) if s.strong_box_pubkey.is_empty() => Says::Older,
        Ok(s) => match keys::check_strong(&s.strong_box_pubkey) {
            Ok(()) => Says::Key(s.strong_box_pubkey),
            Err(e) => Says::NoKey(e.to_string()),
        },
    }
}

/// The work left, from the rows, the keychain and what each node said.
fn left(
    nodes: Vec<(Signed<Node>, Says)>,
    blocks: Vec<Signed<Block>>,
    own: Vec<&'static str>,
) -> Left {
    let mut l = Left {
        blocks: blocks
            .into_iter()
            .filter(|b| !keys::is_strong(&b.box_pubkey))
            .collect(),
        own,
        ..Left::default()
    };
    for (n, says) in nodes {
        let name = &n.name;
        match says {
            Says::Done => {}
            Says::Key(k) => l.nodes.push((n, k)),
            Says::Older => l.stuck.push(format!(
                "{name} runs a release that knows no strong key: `azctl rollout start` first"
            )),
            Says::NoKey(e) => l
                .stuck
                .push(format!("{name} named a key that is none: {e}")),
            Says::Silent(e) => l.stuck.push(format!("{name} did not answer: {e}")),
        }
    }
    l
}

/// The operator's keys that are kept and still X25519, and the strong ones of a run that was cut: not announced yet, or
/// with a row that opens and is still sealed in the older form. A key that was never made is made strong.
async fn own_older(ctl: &Ctl, env: &str) -> anyhow::Result<Vec<&'static str>> {
    let mut older = Vec::new();
    for leaf in ["inventory-key", "moderation-key"] {
        match keychain::read(&secret_name(env, leaf)) {
            keychain::Read::Found(s) => {
                let key = BoxKey::from_b64(&s).map_err(|e| anyhow::anyhow!("{leaf}: {e}"))?;
                if !key.is_strong() || !finished(ctl, leaf, &key).await? {
                    older.push(leaf);
                }
            }
            keychain::Read::Absent => {}
            keychain::Read::Failed(why) => return Err(keychain::not_read(leaf, &why)),
        }
    }
    Ok(older)
}

/// Whether the strong key `key` is announced and nothing that it opens is sealed in the older form.
async fn finished(ctl: &Ctl, leaf: &str, key: &BoxKey) -> anyhow::Result<bool> {
    if leaf == "inventory-key" {
        let sql = "select value from node_config where key = 'inventory_pubkey'";
        let said = ctl.client.query(sql, vec![]).await?;
        // none announced: the first use announces it
        if said
            .first()
            .is_some_and(|r| !keys::is_strong(&r.str("value")))
        {
            return Ok(false);
        }
    }
    for (_, table, id, column) in SEALED.iter().filter(|(k, ..)| *k == leaf) {
        let rows = in_older_form(ctl, table, id, column).await?;
        if rows
            .iter()
            .any(|r| key.unseal_b64(&r.str("sealed")).is_ok())
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The rows of `table` whose `column` is still sealed in the older form: `id` and `sealed`.
async fn in_older_form(
    ctl: &Ctl,
    table: &str,
    id: &str,
    column: &str,
) -> anyhow::Result<azlin_proto::hrana::Rows> {
    let sql = format!("select {id} as id, {column} as sealed from {table} where {column} is not null and {column} <> '' and {column} not like 's3:%'");
    Ok(ctl.client.query(&sql, vec![]).await?)
}

/// `secrets rotate box-keys [--dry-run]`.
pub async fn rotate(
    cfg: &CtlConfig,
    env: &str,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let ops = Ops::new(cfg.clone(), env.to_string())?;
    let mut asked = Vec::new();
    for n in ops.ctl.nodes(None).await? {
        let status = ops.node_status(&n).await.map_err(|e| format!("{e:#}"));
        asked.push((n.clone(), says(&n, status)));
    }
    let l = left(
        asked,
        ops.ctl.blocks().await?,
        own_older(&ops.ctl, env).await?,
    );
    let a = plan(env, &l, dry_run);
    if dry_run {
        return Ok(a);
    }
    if !l.stuck.is_empty() {
        return Err(out::err(
            out::REFUSED,
            format!("{}; nothing changed", l.stuck.join("; ")),
        ));
    }
    if !l.nothing() {
        let question = format!("change the box keys of {env}?");
        anyhow::ensure!(config::confirm(&question, yes)?, "cancelled");
    }
    run(&ops.ctl, env, &l, a).await
}

/// The plan: what is left, step by step.
fn plan(env: &str, l: &Left, dry_run: bool) -> Action {
    let summary = if l.nothing() && l.stuck.is_empty() {
        format!("The box keys of {env} are strong already")
    } else {
        format!("Change the box keys of {env} to P-384 with ML-KEM-1024")
    };
    let mut a = Action::new("secrets rotate", dry_run, summary);
    for (n, _) in &l.nodes {
        a.steps
            .push(format!("{}: its row names its strong key", n.name));
    }
    for b in &l.blocks {
        a.steps.push(format!(
            "block {}: a new strong key, sealed to its nodes, its secrets sealed again (`block rekey`)",
            b.name
        ));
    }
    for leaf in &l.own {
        a.steps.push(format!(
            "{leaf}: a strong key in the keychain beside the older one, its rows sealed again"
        ));
    }
    a.warnings.extend(l.stuck.iter().cloned());
    if !l.blocks.is_empty() {
        a.warnings.push(
            "after this no node can run a release that does not know strong keys: take the release they run now as the floor of the next one (`release prepare --floor`)"
                .into(),
        );
    }
    a.details = json!({
        "name": "box-keys",
        "nodes": l.nodes.iter().map(|(n, _)| n.name.clone()).collect::<Vec<_>>(),
        "blocks": l.blocks.iter().map(|b| b.name.clone()).collect::<Vec<_>>(),
        "own": l.own,
        "stuck": l.stuck,
    });
    a
}

/// The change itself, on what is left.
pub(super) async fn run(ctl: &Ctl, env: &str, l: &Left, mut a: Action) -> anyhow::Result<Action> {
    for (n, key) in &l.nodes {
        // only the key this run saw is replaced: a row changed meanwhile keeps its key
        ctl.node_change(n.id, |row| {
            if row.sign_pubkey == n.sign_pubkey && row.box_pubkey == n.box_pubkey {
                row.box_pubkey = key.clone();
            }
        })
        .await?;
        say!("{}: its row names its strong key", n.name);
    }
    for b in &l.blocks {
        let r = ctl.block_rekey(b).await?;
        let now = ctl.block_by_name(&b.name).await?;
        // the rekey takes the strong form only when every holder has it
        if !keys::is_strong(&now.box_pubkey) {
            return Err(out::err(
                out::REFUSED,
                format!(
                    "block {}: its new key is X25519, because a server that holds it has no strong key yet; run `azctl secrets rotate box-keys` again",
                    b.name
                ),
            ));
        }
        say!(
            "block {}: a strong key, sealed to {} nodes, {} secrets sealed again",
            b.name,
            r.nodes,
            r.epochs + r.access_keys + r.certs + r.config
        );
    }
    let mut rows = 0;
    for leaf in &l.own {
        rows += own_key(ctl, env, leaf).await?;
    }
    ctl.log_done("ctl", "secrets-rotate", Some("box-keys"))
        .await;
    a.finish(json!({
        "nodes": l.nodes.len(),
        "blocks": l.blocks.len(),
        "own": l.own,
        "rows": rows,
    }));
    Ok(a)
}

/// One of the operator's keys made strong: kept first, then announced, then its rows sealed again.
/// How many rows.
async fn own_key(ctl: &Ctl, env: &str, leaf: &str) -> anyhow::Result<usize> {
    let name = secret_name(env, leaf);
    let held = match keychain::seen(&name, leaf)? {
        keychain::Seen::Found(s, _) => {
            BoxKey::from_b64(&s).map_err(|e| anyhow::anyhow!("{leaf}: {e}"))?
        }
        // never made: the first use makes a strong one
        keychain::Seen::Absent(_) => return Ok(0),
    };
    let key = if held.is_strong() {
        held
    } else {
        let key = held.made_strong();
        keychain::put(&name, leaf, &key.to_b64())?;
        key
    };
    if leaf == "inventory-key" {
        ctl.node_config_set("inventory_pubkey", &key.public_b64())
            .await?;
    }
    let mut again = 0;
    for (_, table, id, column) in SEALED.iter().filter(|(k, ..)| *k == leaf) {
        again += reseal(ctl, &key, table, id, column).await?;
    }
    Ok(again)
}

/// The rows of `table` whose `column` is still sealed in the older form, sealed again to `key`. A
/// row that does not open is left as it is and named.
async fn reseal(
    ctl: &Ctl,
    key: &BoxKey,
    table: &str,
    id: &str,
    column: &str,
) -> anyhow::Result<usize> {
    let public = key.public_b64();
    let found = in_older_form(ctl, table, id, column).await?;
    let mut again = 0;
    for r in found.iter() {
        let (row, sealed) = (r.str("id"), r.str("sealed"));
        let Ok(plain) = key.unseal_b64(&sealed) else {
            say!("{table} {row}: does not open with the key in this keychain; left as it is");
            continue;
        };
        let new = keys::seal_to_b64(&public, &plain)?;
        // a row written meanwhile keeps what it holds
        ctl.client
            .execute(
                &format!("update {table} set {column} = ? where {id} = ? and {column} = ?"),
                args![new, row, sealed],
            )
            .await?;
        again += 1;
    }
    Ok(again)
}

#[cfg(test)]
#[path = "box_keys_tests.rs"]
mod tests;

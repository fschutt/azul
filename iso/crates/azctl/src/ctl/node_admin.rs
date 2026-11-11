//! `azctl secrets rotate node-admin <node>|--all` and `azctl secrets anchor <node>|--all` (iso/STATUS.md
//! §4.4, X26): changes a node accepts only through its admin endpoint and its CURRENT
//! admin token, never through Turso.
//!
//! The rotation never loses both tokens: the new one waits in the keychain beside the current one
//! (`<env>/node/<name>/admin-token-next`; dev: dev.json) before the node is asked; the node persists
//! the new hash in node.toml first and answers; azctl checks that the new token works, and only then
//! replaces the keychain entry. Whatever leaves the outcome open keeps both, and the next run asks
//! the node which one it takes. One rotation at a time per node and computer (a lock file in the
//! configuration folder: the GUI's polls and a CLI run share one keychain), and a pending token
//! the keychain cannot read stops the run instead of being made over (WO-8).

use std::time::Duration;

use azlin_proto::admin_doc::MasterTrustStatus;
use azlin_proto::control::Node;
use azlin_proto::master::TrustMode;
use azlin_proto::units::UnixSecs;
use serde_json::json;

use super::config::{self, secret_name, CtlConfig};
use super::dev;
use super::file_lock::{FileLock, NotTaken};
use super::keychain;
use super::ops::Ops;
use super::out::{self, Action};
use super::target::{Target, TargetKind, Targets};

/// What to do after the node answered `POST /admin/admin-token`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AfterPost {
    /// The node took the new token: check it, then replace the keychain entry.
    Promote,
    /// The node did not take it (a bad request, a wrong current token, a release without the
    /// endpoint, node.toml unchanged): drop the new token, keep the current one.
    DiscardNext(String),
    /// The outcome is open (no answer, a server error, init too slow): keep both; the next run asks.
    KeepBoth(String),
}

/// Which of the two tokens a node takes (an interrupted rotation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resume {
    Current,
    Pending,
    Neither,
}

/// `status`: the node's HTTP status (none: no answer); `body`: what it said.
pub fn after_post(status: Option<u16>, body: &str) -> AfterPost {
    let said = body.trim();
    match status {
        Some(200..=299) => AfterPost::Promote,
        // K6: a 409 says node.toml could not be changed, but a write to several ESPs that failed
        // after the first left the booted one holding the new hash (K3-7), and init may answer
        // too late: the outcome is open. Both tokens stay; the next run asks the node which one
        // it takes (discarded, the node booted with a token stored nowhere).
        Some(409) => AfterPost::KeepBoth(format!("the node's answer leaves it open: {said}")),
        // refused before anything was written
        Some(s @ (400 | 401 | 403 | 404 | 405)) => {
            AfterPost::DiscardNext(format!("the node refused ({s}): {said}"))
        }
        Some(s) => AfterPost::KeepBoth(format!("the node answered {s}: {said}")),
        None => AfterPost::KeepBoth(format!("the node did not answer: {said}")),
    }
}

/// Which token to keep, from whether the node takes the current and the pending one.
pub fn resume(current_ok: bool, pending_ok: bool) -> Resume {
    match (current_ok, pending_ok) {
        (true, _) => Resume::Current,
        (false, true) => Resume::Pending,
        (false, false) => Resume::Neither,
    }
}

/// A new admin token: 24 random bytes, base64url (as `node add` makes them).
pub fn new_token() -> String {
    azlin_proto::b64url(&azlin_proto::random_vec(24))
}

fn current_name(env: &str, node: &str) -> String {
    secret_name(env, &format!("node/{node}/admin-token"))
}

fn next_name(env: &str, node: &str) -> String {
    secret_name(env, &format!("node/{node}/admin-token-next"))
}

/// The dev environment keeps its admin tokens in dev.json (its keychain file is bound to the
/// passphrase `dev up` ran with); `change` edits the node's entry and writes it back.
fn edit_dev_node(node: &str, change: impl FnOnce(&mut dev::DevNode)) -> anyhow::Result<()> {
    let mut d = dev::load_dev()?;
    let nd = d
        .nodes
        .iter_mut()
        .find(|n| n.name == node)
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("no node {node} in dev.json")))?;
    change(nd);
    super::config::write_private(&dev::dev_json_path(), &serde_json::to_vec_pretty(&d)?)
}

/// A second token an unfinished rotation left for `node`, read three ways (WO-8): `Ok(None)` when
/// there is none, `Err` when the store could not be read. A rotation that took a store it could
/// not read for "no pending token" would mint a new one and keep it over the stored one - the
/// token the node may already take - and the node would be reachable by neither.
pub fn pending_token_read(env: &str, node: &str) -> anyhow::Result<Option<String>> {
    if super::env::Env::of(env).is_dev() {
        let d = dev::load_dev()?;
        return Ok(d
            .nodes
            .into_iter()
            .find(|n| n.name == node)
            .and_then(|nd| nd.admin_token_next)
            .filter(|t| !t.is_empty())
            .map(|t| t.expose_owned()));
    }
    match keychain::read(&next_name(env, node)) {
        keychain::Read::Found(t) => Ok(Some(t)),
        keychain::Read::Absent => Ok(None),
        keychain::Read::Failed(why) => Err(keychain::not_read("the pending admin token", &why)),
    }
}

/// [`pending_token_read`] for a display and for a try that costs one request: none when there is
/// none OR when it could not be read. A step that decides, or makes a token over it, reads
/// [`pending_token_read`].
pub fn pending_token(env: &str, node: &str) -> Option<String> {
    pending_token_read(env, node).ok().flatten()
}

/// The lock that lets one azctl at a time on this computer rotate `node`'s admin token (WO-8,
/// RF25). The contenders are the GUI's polls (every admin request may renew a token past a third
/// of its life) and a `secrets rotate node-admin` of the CLI: they share one keychain and one
/// pending token, and two rotations at once each mint a token and keep it over the other's. A
/// file lock, not a Turso lease: the admin port must stay reachable when Turso is down.
fn rotation_lock(env: &str, node: &str) -> anyhow::Result<FileLock> {
    FileLock::try_named(&format!("node-admin-{env}-{node}")).map_err(|e| match e {
        NotTaken::Held => out::err(
            out::REFUSED,
            format!(
                "{node}: another azctl on this computer is rotating its admin token; try again in a moment"
            ),
        ),
        NotTaken::Failed(e) => anyhow::anyhow!("{node}: the rotation lock could not be taken: {e}"),
    })
}

/// Keeps `token` as `node`'s pending token (none: drops it).
pub fn set_pending(env: &str, node: &str, token: Option<&str>) -> anyhow::Result<()> {
    if super::env::Env::of(env).is_dev() {
        let token = token.map(azlin_proto::Secret::from);
        return edit_dev_node(node, |n| n.admin_token_next = token);
    }
    let name = next_name(env, node);
    let what = format!("the pending admin token of {node}");
    match token {
        Some(t) => keychain::put(&name, &what, t).map(|_| ()),
        // a removal names what it removes: the pending token is read first
        None => match keychain::seen(&name, &what)? {
            keychain::Seen::Found(_, kept) => {
                keychain::remove(&kept).map_err(|e| anyhow::anyhow!("keychain: {e}"))
            }
            keychain::Seen::Absent(_) => Ok(()),
        },
    }
}

/// `token` becomes `node`'s admin token; the pending one goes. Outside dev the operator's copy of
/// node.toml (`~/.config/azlin/nodes/<node>.toml`, what `node move` writes back) keeps the hash in
/// step.
pub fn promote(env: &str, node: &str, token: &str) -> anyhow::Result<()> {
    if super::env::Env::of(env).is_dev() {
        let token = azlin_proto::Secret::from(token);
        return edit_dev_node(node, |n| {
            n.admin_token = token;
            n.admin_token_next = None;
        });
    }
    keychain::put(
        &current_name(env, node),
        &format!("the admin token of {node}"),
        token,
    )?;
    // the pending one goes; a keychain that cannot say, or will not take the removal, leaves it
    // (said): the next rotation replaces it
    match keychain::seen(
        &next_name(env, node),
        &format!("the pending admin token of {node}"),
    ) {
        Ok(keychain::Seen::Found(_, kept)) => {
            if let Err(e) = keychain::remove(&kept) {
                say!("{node}: its pending admin token stays in the keychain ({e})");
            }
        }
        Ok(keychain::Seen::Absent(_)) => {}
        Err(e) => say!("{node}: its pending admin token stays in the keychain ({e:#})"),
    }
    let hash = azinit::util::sha256_hex(token.as_bytes());
    copy_set(node, "admin_token_sha256", toml::Value::String(hash))?;
    let set_at = toml::Value::Integer(azinit::util::now());
    copy_set(node, "admin_token_set_at", set_at)
}

/// The operator's copy of a node's node.toml with `key` set (none there: nothing to do).
pub fn copy_set(node: &str, key: &str, value: toml::Value) -> anyhow::Result<()> {
    let path = config::config_dir()
        .join("nodes")
        .join(format!("{node}.toml"));
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(());
    };
    let out = azlin_proto::node_toml::set_key(&text, key, value)
        .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    // it holds the node's seed: replaced whole, never rewritten in place (K3)
    super::config::write_private(&path, out.as_bytes())
}

/// Whether the node takes `token` (`/admin/status` answers 200 with it); none when it does not
/// answer either way. An expired token is not taken.
async fn takes(ops: &Ops, n: &Node, token: &str) -> Option<bool> {
    let r = ops
        .checked_admin(n)
        .await
        .ok()?
        .get("/admin/status")
        .bearer_auth(token)
        .timeout(Duration::from_secs(5))
        .send()
        .await
        .ok()?;
    match r.status().as_u16() {
        200 => Some(true),
        401 | 403 => Some(false),
        _ => None,
    }
}

/// A token past a third of its life (B01): rotated as `secrets rotate node-admin` does, without
/// asking, from any command that reached the node with it.
pub async fn renew_due(ops: &Ops, n: &Node) -> anyhow::Result<()> {
    rotate_one(ops, &ops.env, n).await.map(|_| ())
}

/// An expired admin token (B01): a new one, its hash sent with a renewal the keychain's token
/// master signs for this node (the node takes no request with the old token any more). Kept
/// pending until the node confirmed it, as a rotation.
///
/// One renewal at a time per node and computer ([`rotation_lock`]); a keychain that cannot say
/// whether a token is pending stops it before a new one is made over that one.
pub async fn renew_expired(ops: &Ops, n: &Node) -> anyhow::Result<()> {
    use azlin_proto::admin_token::{renewal_message, Renewal};
    let name = &n.name;
    let _one_at_a_time = rotation_lock(&ops.env, name)?;
    pending_token_read(&ops.env, name)?;
    let master = ops.ctl.token_master()?;
    let new = new_token();
    set_pending(&ops.env, name, Some(&new))?;
    let hash = azinit::util::sha256_hex(new.as_bytes());
    let at = azinit::util::now();
    let node_id = u64::try_from(n.id).map_err(|_| anyhow::anyhow!("{name}: node id {}", n.id))?;
    let renewal = Renewal {
        at,
        sig: master.sign_row(&renewal_message(node_id, &hash, at)),
    };
    let ep = ops.checked_admin(n).await.map_err(|e| anyhow::anyhow!(e))?;
    let body = json!({ "sha256": hash, "renewal": renewal });
    let answer = ep
        .post("/admin/admin-token")
        .json(&body)
        .timeout(Duration::from_secs(60))
        .send()
        .await;
    let (status, text) = match answer {
        Ok(r) => {
            let st = r.status().as_u16();
            (
                Some(st),
                azinit::util::http::text_capped(r, azinit::util::http::ANSWER_MAX)
                    .await
                    .unwrap_or_default(),
            )
        }
        Err(e) => (None, e.to_string()),
    };
    match after_post(status, &text) {
        AfterPost::Promote => {}
        AfterPost::DiscardNext(why) => {
            set_pending(&ops.env, name, None)?;
            anyhow::bail!("{why}; the old token stays");
        }
        AfterPost::KeepBoth(why) => {
            anyhow::bail!("{why}; both tokens stay stored and the next run finishes it")
        }
    }
    if takes(ops, n, &new).await != Some(true) {
        anyhow::bail!(
            "{name} confirmed the renewal but does not take the new token; both stay stored"
        );
    }
    promote(&ops.env, name, &new)
}

/// The nodes a command names: one, or `--all`.
async fn pick_nodes(ops: &Ops, node: Option<&str>, all: bool) -> anyhow::Result<Vec<Node>> {
    match (node, all) {
        (Some(_), true) | (None, false) => Err(out::err(out::USAGE, "name one node, or --all")),
        (Some(name), false) => Ok(vec![ops.ctl.node_by_name(name).await?]),
        (None, true) => Ok(ops.ctl.nodes(None).await?),
    }
}

fn names_of(nodes: &[Node]) -> String {
    let names: Vec<&str> = nodes.iter().map(|n| n.name.as_str()).collect();
    names.join(", ")
}

/// `secrets rotate node-admin <node>|--all`. A node that was not rotated is a finding: the result
/// says which and why (`rotated` false), the command exits 1.
pub async fn rotate(
    cfg: &CtlConfig,
    env: &str,
    node: Option<&str>,
    all: bool,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let ops = Ops::new(cfg.clone(), env.to_string())?;
    let nodes = pick_nodes(&ops, node, all).await?;
    let names = names_of(&nodes);
    let in_dev = super::env::Env::of(env).is_dev();
    let summary = format!("Rotate the admin token of {names} ({env})");
    let mut a = Action::destroying(
        "secrets rotate",
        dry_run,
        summary,
        Targets::of(nodes.iter().map(|n| {
            Target::own(
                TargetKind::Node,
                format!("node {}: its admin token is replaced", n.name),
            )
        })),
    );
    let kept = if in_dev {
        "dev.json"
    } else {
        "the keychain (.../admin-token-next)"
    };
    let mut planned = Vec::new();
    for n in &nodes {
        let present = ops.admin_token(n).is_some();
        let pending = pending_token(env, &n.name).is_some();
        let url = ops.admin_url(n);
        let name = &n.name;
        let mint = format!("{name}: a new admin token, kept in {kept} beside the current one");
        a.steps.push(mint);
        let post = format!(
            "{name}: POST {url}/admin/admin-token with the current token; the node writes the new hash into its node.toml (the ESP; dev: its file) and from its answer on takes only the new token"
        );
        a.steps.push(post);
        let check = format!(
            "{name}: check that the new token answers /admin/status and the old one no longer does, then replace the stored token{}",
            if in_dev {
                ""
            } else {
                " and the hash in ~/.config/azlin/nodes/ (node move writes that copy back)"
            }
        );
        a.steps.push(check);
        if !present {
            a.warnings.push(format!(
                "{name} has no admin token here, so it cannot be rotated from this machine; the hard reset is `azctl node move {name} <its server> --keep-data`"
            ));
        }
        if pending {
            a.warnings.push(format!(
                "{name}: an unfinished rotation left a second token; the run first asks the node which one it takes"
            ));
        }
        let token = if present { "present" } else { "missing" };
        planned.push(json!({"node": name, "admin_url": url, "token": token, "pending": pending}));
    }
    a.warnings
        .push("a node that does not confirm keeps its old token, and so does the keychain".into());
    a.details = json!({"name": "node-admin", "nodes": planned});
    if dry_run {
        return Ok(a);
    }
    let question = format!("rotate the admin token of {names}?");
    anyhow::ensure!(config::confirm(&question, yes)?, "cancelled");
    let mut results = Vec::new();
    for n in &nodes {
        let outcome = rotate_one(&ops, env, n).await;
        let (rotated, verified, error) = match outcome {
            Ok(verified) => (true, verified, None),
            Err(e) => (false, false, Some(format!("{e:#}"))),
        };
        if let Some(e) = &error {
            say!("{}: not rotated: {e}", n.name);
        }
        let row = json!({"node": n.name, "rotated": rotated, "verified": verified, "error": error});
        results.push(row);
    }
    let detail = format!("node-admin {names}");
    ops.ctl
        .log_done("ctl", "secrets-rotate", Some(&detail))
        .await;
    a.finish(json!({ "nodes": results }));
    Ok(a)
}

/// Whether every node of a `rotate` / `anchor` result went through (else the command exits 1).
pub fn all_done(a: &Action, flag: &str) -> bool {
    let nodes = a.result["nodes"].as_array();
    nodes.is_some_and(|n| n.iter().all(|x| x[flag] == true))
}

/// One node: finish an interrupted rotation, else mint, ask the node, check, promote. `Ok(true)`
/// when the old token is refused afterwards (`verified`).
///
/// One rotation at a time per node and computer ([`rotation_lock`], taken before anything is
/// read), and a pending token the keychain could not read is no "none" (WO-8): the run stops with
/// the keychain's reason instead of minting a token over the one the node may take.
async fn rotate_one(ops: &Ops, env: &str, n: &Node) -> anyhow::Result<bool> {
    let name = &n.name;
    let _one_at_a_time = rotation_lock(env, name)?;
    if let Some(pending) = pending_token_read(env, name)? {
        let current_ok = match ops.admin_token(n) {
            Some(c) => takes(ops, n, &c).await == Some(true),
            None => false,
        };
        let pending_ok = takes(ops, n, &pending).await == Some(true);
        match resume(current_ok, pending_ok) {
            Resume::Current => set_pending(env, name, None)?,
            Resume::Pending => {
                promote(env, name, &pending)?;
                say!("{name}: finished an interrupted rotation");
            }
            Resume::Neither => anyhow::bail!(
                "{name} takes neither stored admin token (or does not answer); the hard reset is `azctl node move {name} <its server> --keep-data`"
            ),
        }
    }
    let current = ops.admin_token(n).ok_or_else(|| {
        out::err(
            out::NOT_CONFIGURED,
            format!("no admin token for {name} on this machine"),
        )
    })?;
    let new = new_token();
    set_pending(env, name, Some(&new))?;
    let hash = azinit::util::sha256_hex(new.as_bytes());
    let ep = ops.checked_admin(n).await.map_err(|e| anyhow::anyhow!(e))?;
    let answer = ep
        .post("/admin/admin-token")
        .bearer_auth(&current)
        .json(&json!({ "sha256": hash }))
        .timeout(Duration::from_secs(60))
        .send()
        .await;
    let (status, body) = match answer {
        Ok(r) => {
            let st = r.status().as_u16();
            (
                Some(st),
                azinit::util::http::text_capped(r, azinit::util::http::ANSWER_MAX)
                    .await
                    .unwrap_or_default(),
            )
        }
        Err(e) => (None, e.to_string()),
    };
    match after_post(status, &body) {
        AfterPost::Promote => {}
        AfterPost::DiscardNext(why) => {
            set_pending(env, name, None)?;
            anyhow::bail!("{why}; the old token stays");
        }
        AfterPost::KeepBoth(why) => {
            anyhow::bail!("{why}; both tokens stay stored and the next run finishes it")
        }
    }
    // the node switched: the new token must work before the old one is forgotten
    if takes(ops, n, &new).await != Some(true) {
        anyhow::bail!("{name} confirmed but does not take the new token; both stay stored");
    }
    let old_refused = takes(ops, n, &current).await == Some(false);
    promote(env, name, &new)?;
    if !old_refused {
        say!("{name}: warning: the old admin token still answers");
    }
    Ok(old_refused)
}

/// `secrets anchor <node>|--all`: the keychain's token-master generation as each node's anchor
/// (node.toml `master_keys`, through `POST /admin/master-keys` and the node's admin token); the node
/// drops its pinned trust and follows the chain from there (§4.9).
pub async fn anchor(
    cfg: &CtlConfig,
    env: &str,
    node: Option<&str>,
    all: bool,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let ops = Ops::new(cfg.clone(), env.to_string())?;
    let nodes = pick_nodes(&ops, node, all).await?;
    let names = names_of(&nodes);
    let master = ops.ctl.token_master()?;
    let key_id = azlin_proto::master::key_id(&master.public_b64());
    let gen = master.gen;
    let summary = format!("Anchor {names} to token-master generation {gen} (key {key_id})");
    let mut a = Action::destroying(
        "secrets anchor",
        dry_run,
        summary,
        Targets::of(nodes.iter().map(|n| {
            Target::own(
                TargetKind::Node,
                format!(
                    "node {}: anchored to token-master generation {gen}, its pinned trust goes",
                    n.name
                ),
            )
        })),
    );
    let mut planned = Vec::new();
    for n in &nodes {
        let url = ops.admin_url(n);
        let present = ops.admin_token(n).is_some();
        let name = &n.name;
        a.steps.push(format!(
            "{name}: POST {url}/admin/master-keys with its admin token: node.toml's master_keys = [generation {gen}], its pinned trust file goes; it trusts generation {gen} and what that vouches for"
        ));
        if !present {
            a.warnings.push(format!(
                "{name} has no admin token here: it cannot be anchored from this machine"
            ));
        }
        let token = if present { "present" } else { "missing" };
        planned.push(json!({"node": name, "admin_url": url, "token": token}));
    }
    if !super::env::Env::of(env).is_dev() {
        let copies = "update the copies in ~/.config/azlin/nodes/ (node move writes them back)";
        a.steps.push(copies.into());
    }
    let first = format!(
        "every row the nodes act on (blocks, nodes, buckets, node_config, revocations, revoked keys, link blocks, queued restores) signed by generation {gen}"
    );
    a.steps.insert(0, first);
    a.warnings.push(format!(
        "an anchored node drops every generation older than {gen} at once: credentials still minted with one stop working there"
    ));
    a.details = json!({"generation": gen, "key_id": key_id, "nodes": planned});
    if dry_run {
        return Ok(a);
    }
    let question = format!("anchor {names} to generation {gen}?");
    anyhow::ensure!(config::confirm(&question, yes)?, "cancelled");
    // the rows the nodes act on, signed by this generation first (AZLINSEC17 fix 5): an anchored
    // node refuses a row that grants and is not signed; Turso's newest generation must be this one
    if let Some(note) = ops.ctl.ensure_generations(&master).await? {
        say!("{note}");
    }
    let signed = ops.ctl.resign().await?;
    say!("{} rows signed by generation {gen}", signed.total());
    let anchor = master.anchor();
    let mut results = Vec::new();
    for n in &nodes {
        let outcome = anchor_one(&ops, env, n, &anchor).await;
        let error = outcome.err().map(|e| format!("{e:#}"));
        let row = json!({"node": n.name, "anchored": error.is_none(), "error": error});
        results.push(row);
    }
    let token_rows = &signed.token_rows;
    a.finish(json!({
        "nodes": results,
        "rows_signed": signed.total(),
        "rows_left": signed.left,
        "token_rows": token_rows,
    }));
    Ok(a)
}

/// What the rollout does about a node that runs the new release (AZLINSEC17 fix 6: no node on trial
/// or live is left to trust on first use).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnchorDecision {
    /// Anchored to the keychain's generation already: nothing to do.
    Skip,
    /// Not anchored to it (trust on first use, pinned, legacy, unanchored, another key): anchor it.
    Anchor,
    /// It trusts the keychain's generation through its chain, but an anchor now would drop an older
    /// generation still in its overlap there (credentials minted with it would stop working): later,
    /// with `secrets anchor`.
    Later(String),
}

/// The decision from a node's `/admin/status` `master_trust` and the keychain's master.
pub fn anchor_decision(
    master_trust: &MasterTrustStatus,
    master: &azlin_proto::master::MasterKey,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::OperatorClock>,
) -> AnchorDecision {
    let now = now.get();
    let ours = azlin_proto::master::key_id(&master.public_b64());
    let gen = master.gen;
    let keys = &master_trust.keys;
    if !keys.iter().any(|k| k.gen == gen && k.key_id == ours) {
        return AnchorDecision::Anchor;
    }
    if master_trust.mode == TrustMode::Anchored {
        return AnchorDecision::Skip;
    }
    let live = |t: Option<i64>| t.is_some_and(|t| t > now);
    match keys
        .iter()
        .find(|k| k.gen < gen && live(k.retires_at.map(UnixSecs::get)))
    {
        Some(k) => AnchorDecision::Later(format!(
            "generation {} is in its overlap until {}",
            k.gen,
            k.retires_at.unwrap_or_default().get()
        )),
        None => AnchorDecision::Anchor,
    }
}

/// After an upgrade (the rollout, AZLINSEC17 fix 6): anchors `n` to the keychain's generation when
/// [`anchor_decision`] says so; what happened, for the rollout's report.
pub async fn anchor_after_upgrade(ops: &Ops, n: &Node) -> Result<String, String> {
    let master = ops.ctl.token_master().map_err(|e| e.to_string())?;
    // a status that does not answer or read is no decision: anchoring blind would cut a node's
    // older generation off in its overlap (it was read as null, and null anchors)
    let status = ops.node_status(n).await?;
    match anchor_decision(
        &status.master_trust,
        &master,
        azlin_proto::units::UnixSecs::new(azinit::util::now()),
    ) {
        AnchorDecision::Skip => Ok(format!("anchored to generation {} already", master.gen)),
        AnchorDecision::Later(why) => Ok(format!("not anchored now: {why} (secrets anchor later)")),
        AnchorDecision::Anchor => {
            let anchor = master.anchor();
            let done = anchor_one(ops, &ops.env, n, &anchor).await;
            done.map_err(|e| format!("{e:#}"))?;
            Ok(format!("anchored to generation {}", master.gen))
        }
    }
}

async fn anchor_one(ops: &Ops, env: &str, n: &Node, anchor: &str) -> anyhow::Result<()> {
    let token = ops
        .admin_token(n)
        .ok_or_else(|| anyhow::anyhow!("no admin token for {} on this machine", n.name))?;
    let ep = ops.checked_admin(n).await.map_err(|e| anyhow::anyhow!(e))?;
    let r = ep
        .post("/admin/master-keys")
        .bearer_auth(token)
        .json(&json!({ "keys": [anchor] }))
        .timeout(Duration::from_secs(60))
        .send()
        .await?;
    let status = r.status();
    let text = azinit::util::http::text_capped(r, azinit::util::http::ANSWER_MAX).await?;
    if !status.is_success() {
        // the node's refusal names why; any other body is shown as it came
        let why = serde_json::from_str::<azlin_proto::admin_doc::AdminRefusal>(&text)
            .map(|r| r.error)
            .unwrap_or(text);
        anyhow::bail!("{status}: {}", why.trim());
    }
    if !super::env::Env::of(env).is_dev() {
        let keys = toml::Value::Array(vec![toml::Value::String(anchor.to_string())]);
        copy_set(&n.name, "master_keys", keys)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use azlin_proto::master::{key_id, MasterKey};

    const NOW: i64 = 1_791_255_600;

    fn trust(mode: TrustMode, keys: &[(u32, &str, Option<i64>)]) -> MasterTrustStatus {
        MasterTrustStatus {
            mode,
            keys: keys
                .iter()
                .map(|(gen, kid, retires)| azlin_proto::admin_doc::TrustedKey {
                    gen: *gen,
                    key_id: kid.to_string(),
                    activated_at: UnixSecs::new(0),
                    retires_at: retires.map(UnixSecs::new),
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn the_rollout_anchors_every_node_not_anchored_to_the_keychains_generation() {
        let m1 = MasterKey::new(1, [5; 32]);
        let ours = key_id(&m1.public_b64());
        let ours = ours.as_str();
        let decide =
            |v: &MasterTrustStatus| anchor_decision(v, &m1, azlin_proto::units::UnixSecs::new(NOW));
        let retired = Some(NOW - 10);
        let done = trust(
            TrustMode::Anchored,
            &[(0, "aaaaaaaa", retired), (1, ours, None)],
        );
        assert_eq!(decide(&done), AnchorDecision::Skip);
        let other = trust(TrustMode::Anchored, &[(1, "bbbbbbbb", None)]);
        assert_eq!(decide(&other), AnchorDecision::Anchor, "another key");
        let first_use = trust(TrustMode::Tofu, &[(1, ours, None)]);
        assert_eq!(decide(&first_use), AnchorDecision::Anchor);
        let pinned = trust(TrustMode::Pinned, &[(1, ours, None)]);
        assert_eq!(decide(&pinned), AnchorDecision::Anchor);
        let nothing = trust(TrustMode::Unanchored, &[]);
        assert_eq!(decide(&nothing), AnchorDecision::Anchor);
        let legacy = trust(TrustMode::Legacy, &[]);
        assert_eq!(decide(&legacy), AnchorDecision::Anchor);
    }

    #[test]
    fn an_anchor_waits_while_it_would_cut_an_older_generation_off_in_its_overlap() {
        let m1 = MasterKey::new(1, [5; 32]);
        let ours = key_id(&m1.public_b64());
        let ours = ours.as_str();
        let decide =
            |v: &MasterTrustStatus| anchor_decision(v, &m1, azlin_proto::units::UnixSecs::new(NOW));
        let live = Some(NOW + 3600);
        let overlap = trust(TrustMode::Pinned, &[(0, "aaaaaaaa", live), (1, ours, None)]);
        let later = decide(&overlap);
        assert!(matches!(later, AnchorDecision::Later(_)), "{later:?}");
        let over = trust(
            TrustMode::Pinned,
            &[(0, "aaaaaaaa", Some(NOW - 1)), (1, ours, None)],
        );
        assert_eq!(decide(&over), AnchorDecision::Anchor);
        // a node that does not trust our generation at all gets its anchor at once
        let behind = trust(TrustMode::Tofu, &[(0, "aaaaaaaa", live)]);
        assert_eq!(decide(&behind), AnchorDecision::Anchor);
    }
}

#[cfg(test)]
#[path = "node_admin_tests.rs"]
mod node_admin_tests;

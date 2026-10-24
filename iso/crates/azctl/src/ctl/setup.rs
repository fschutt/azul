//! What a new environment has set up, read in one go for AzCtl's Setup page, and the steps it
//! takes from a window: connecting the control database (or making it at Turso first), storing a
//! secret in the secrets store, replacing the cluster-map key. Each reads and writes what the
//! CLI's own commands do (`init`, `secrets set`, `map key rotate`); a secret a form hands over
//! comes as a run's variable ([`SECRET_VAR`]), never as an argument.

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::config::{secret_name, CtlConfig};
use super::control::Ctl;
use super::keychain;
use super::out::{self, Action};

/// The run's variable a window hands a secret in (a database token, a Platform API token, a
/// secret's value): never an argument, so no command line or log line carries it.
pub const SECRET_VAR: &str = "AZLIN_SETUP_SECRET";

/// The secrets the Setup page asks for, as `file.key` of the environment's folder in the secrets
/// store: the DNS provider, the off-site copy, the node tokens' Turso Platform API, the alert
/// channels, the provider's API.
pub const KNOWN_SECRETS: [&str; 16] = [
    "cloudflare.token",
    "cloudflare.zone_id",
    "cloudflare.account_id",
    "offsite.url",
    "offsite.user",
    "offsite.password",
    "token-server.turso_api_token",
    "token-server.turso_org",
    "token-server.turso_database",
    "watcher.discord_webhook",
    "watcher.alert_webhook",
    "watcher.healthchecks_ping",
    "hetzner.robot_user",
    "hetzner.robot_password",
    "hetzner.cloud_token",
    "hetzner.dns_token",
];

/// What the Setup page reads of an environment.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SetupDoc {
    /// The environment it describes.
    pub env: String,
    pub control: ControlState,
    pub secrets: SecretsState,
    pub keys: KeysState,
    /// What is encrypted, one row each ([`encryption_rows`]).
    pub encryption: Vec<EncryptionRow>,
}

/// The control database as this computer knows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ControlState {
    /// Its address, when one is configured.
    pub url: Option<String>,
    /// A token for it is in this computer's key store (or the local database's seed makes one).
    pub token: bool,
    /// It is this computer's own database (the local environment's), not Turso.
    pub local: bool,
    /// It answered a query; none when there is nothing to ask yet.
    pub reachable: Option<bool>,
    /// The tables a fleet needs first are there; none when it could not be asked.
    pub tables: Option<bool>,
    /// Why it could not be asked, or did not answer.
    pub problem: Option<String>,
}

/// The secrets store as this computer knows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SecretsState {
    /// Where it is (a git address or a folder), when one is configured.
    pub repo: Option<String>,
    /// This computer holds a key that opens it.
    pub identity: bool,
    /// How many keys its files are encrypted to.
    pub recipients: usize,
    /// The [`KNOWN_SECRETS`] that have a value for the environment.
    pub set: Vec<String>,
    /// Why it could not be read.
    pub problem: Option<String>,
}

/// The environment's own keys in this computer's key store.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeysState {
    /// The master key the token server signs access with.
    pub token_master: bool,
    /// The cluster-map key's generation, when there is one.
    pub map_key: Option<u32>,
}

/// One thing that should be encrypted, and whether it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EncryptionRow {
    /// `secrets-store`, `key-store`, `control-token`, `token-master`, `offsite`, `backups`,
    /// `client` (a window says each in its own words).
    pub id: String,
    pub ok: bool,
}

/// The query that tells a control database with the first tables from an empty one.
const TABLES_SQL: &str = "select count(*) as n from sqlite_master where type = 'table' and name in ('blocks', 'nodes', 'cluster_maps')";

/// What `env` has set up, read without changing anything: the control database (asked once),
/// the secrets store (each file opened once), the keys in this computer's key store.
pub async fn status(cfg: &CtlConfig, env: &str) -> SetupDoc {
    let control = control_state(cfg, env).await;
    let secrets = secrets_state(cfg, env);
    let keys = KeysState {
        token_master: keychain::get(&secret_name(env, "token-master")).is_some(),
        map_key: super::map::map_key(env).map(|k| k.gen),
    };
    let encryption = encryption_rows(&control, &secrets, &keys);
    SetupDoc {
        env: env.to_string(),
        control,
        secrets,
        keys,
        encryption,
    }
}

async fn control_state(cfg: &CtlConfig, env: &str) -> ControlState {
    let configured = cfg.turso_url(env);
    let mut c = ControlState {
        local: super::fleet::local_sqld(configured.as_deref()) || super::dev::is_dev(env),
        token: cfg.turso_token(env).is_some(),
        url: configured,
        ..ControlState::default()
    };
    let ctl = match super::ctl_for(cfg, env) {
        Ok(ctl) => ctl,
        Err(e) => {
            c.problem = Some(e.to_string());
            return c;
        }
    };
    c.url = Some(ctl.url.clone());
    // a local database takes the token its seed makes
    c.token = c.token || c.local;
    match ctl.client.query(TABLES_SQL, Vec::new()).await {
        Ok(rows) => {
            c.reachable = Some(true);
            c.tables = Some(rows.first().is_some_and(|r| r.i64("n") >= 3));
        }
        Err(e) => {
            c.reachable = Some(false);
            c.problem = Some(e.to_string());
        }
    }
    c
}

fn secrets_state(cfg: &CtlConfig, env: &str) -> SecretsState {
    let mut s = SecretsState {
        repo: cfg.secrets.repo.clone(),
        identity: keychain::get(super::secrets::IDENTITY_SECRET).is_some(),
        ..SecretsState::default()
    };
    if s.repo.is_none() && crate::ctx::var_os("AZLIN_SECRETS_REPO").is_none() {
        return s;
    }
    let repo = match super::secrets::repo(cfg, false) {
        Ok(r) => r,
        Err(e) => {
            s.problem = Some(e.to_string());
            return s;
        }
    };
    s.recipients = std::fs::read_to_string(repo.join(".age-recipients"))
        .map(|t| t.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')).count())
        .unwrap_or(0);
    // each file opened once: the keys asked for are few files' fields
    let mut opened: Vec<(String, Option<String>)> = Vec::new();
    for known in KNOWN_SECRETS {
        let Some((file, key)) = known.split_once('.') else { continue };
        if !opened.iter().any(|(f, _)| f == file) {
            let path = repo.join(env).join(format!("{file}.yaml.age"));
            let plain = std::fs::read(&path)
                .ok()
                .and_then(|data| super::secrets::decrypt(&data).ok())
                .map(|p| String::from_utf8_lossy(&p).to_string());
            opened.push((file.to_string(), plain));
        }
        let has = opened
            .iter()
            .find(|(f, _)| f == file)
            .and_then(|(_, text)| text.as_deref())
            .and_then(|text| super::secrets::yaml_get(text, key))
            .is_some_and(|v| !v.trim().is_empty());
        if has {
            s.set.push((*known).to_string());
        }
    }
    s
}

/// Whether each thing that should be encrypted is: the secrets store (to at least one key, and
/// this computer holds one), this computer's key store (always: the OS key store or an encrypted
/// file), the control database's token (in the key store, not in a file), the master key (in the
/// key store), the off-site copy (set up: the servers copy only encrypted chunks there), the
/// control database's backups (encrypted to the secrets store's keys), and the customers' files
/// (encrypted on their devices by the apps, by design).
#[must_use]
pub fn encryption_rows(c: &ControlState, s: &SecretsState, k: &KeysState) -> Vec<EncryptionRow> {
    let row = |id: &str, ok: bool| EncryptionRow {
        id: id.to_string(),
        ok,
    };
    let store = s.repo.is_some() && s.identity && s.recipients > 0;
    let offsite = ["offsite.url", "offsite.user", "offsite.password"]
        .iter()
        .all(|k| s.set.iter().any(|x| x == k));
    vec![
        row("secrets-store", store),
        row("key-store", true),
        row("control-token", c.token),
        row("token-master", k.token_master),
        row("offsite", offsite),
        row("backups", store),
        row("client", true),
    ]
}

// ---- the control database ------------------------------------------------------------------------

/// Whether `url` can be a control database's address: Turso's (`libsql://`), or a database over
/// HTTP(S).
#[must_use]
pub fn control_url_ok(url: &str) -> bool {
    let u = url.trim();
    ["libsql://", "https://", "http://"]
        .iter()
        .any(|p| u.strip_prefix(p).is_some_and(|rest| !rest.is_empty() && !rest.contains(char::is_whitespace)))
}

/// Connects `env` to the control database at `url`: the address in azctl's configuration, the
/// `token` (when given) in this computer's key store, and the keys a first connection makes
/// (the master key, a local database's seed), as `azctl init` does at a terminal.
///
/// # Errors
/// An address that is none, the key store or the configuration file refusing the write.
pub fn connect(cfg: &mut CtlConfig, env: &str, url: &str, token: Option<&str>) -> anyhow::Result<Action> {
    let url = url.trim();
    if !control_url_ok(url) {
        return Err(out::err(
            out::USAGE,
            format!("{url:?} is no database address (libsql://, https://)"),
        ));
    }
    let mut a = Action::new("setup connect", false, format!("the control database of {env} is {url}"));
    cfg.set(&format!("envs.{env}.turso_url"), url)?;
    a.steps.push(format!("the address of {env}'s control database: {url}"));
    if let Some(t) = token.map(str::trim).filter(|t| !t.is_empty()) {
        keychain::set(&secret_name(env, "turso-token"), t).map_err(|m| anyhow::anyhow!(m))?;
        a.steps.push("its token, in this computer's key store".to_string());
    }
    if super::fleet::local_sqld(Some(url)) && keychain::get(&secret_name(env, "jwt-seed")).is_none() {
        let seed = azlin_proto::keys::Seed::generate();
        keychain::set(&secret_name(env, "jwt-seed"), &seed.to_b64()).map_err(|m| anyhow::anyhow!(m))?;
        a.steps.push("a seed for the local database's tokens".to_string());
    }
    if keychain::get(&secret_name(env, "token-master")).is_none() {
        keychain::set(
            &secret_name(env, "token-master"),
            &azlin_proto::b64(&azlin_proto::random_vec(32)),
        )
        .map_err(|m| anyhow::anyhow!(m))?;
        a.steps.push("a new master key, in this computer's key store".to_string());
    }
    cfg.save()?;
    a.finish(json!({ "env": env, "url": url }));
    Ok(a)
}

/// Turso's answer to a database made: its host name.
#[must_use]
pub fn created_host(body: &serde_json::Value) -> Option<String> {
    let db = &body["database"];
    db["Hostname"]
        .as_str()
        .or_else(|| db["hostname"].as_str())
        .map(str::to_string)
}

/// `POST .../organizations/{org}/databases`.
#[must_use]
pub fn create_url(p: &azlin_token::upkeep::TursoPlatform) -> String {
    let base = p
        .base
        .as_deref()
        .unwrap_or(azlin_token::upkeep::PLATFORM_API)
        .trim_end_matches('/');
    format!("{base}/v1/organizations/{}/databases", p.org)
}

/// `POST .../databases/{db}/auth/tokens?authorization=full-access`: azctl's own token, which does
/// not end (the nodes get short ones of their own).
#[must_use]
pub fn ctl_token_url(p: &azlin_token::upkeep::TursoPlatform) -> String {
    let base = p
        .base
        .as_deref()
        .unwrap_or(azlin_token::upkeep::PLATFORM_API)
        .trim_end_matches('/');
    format!(
        "{base}/v1/organizations/{}/databases/{}/auth/tokens?authorization=full-access",
        p.org, p.database
    )
}

/// The steps of making `env`'s control database at Turso, as its plan names them.
fn turso_steps(p: &azlin_token::upkeep::TursoPlatform, group: &str, env: &str, store: bool) -> Vec<String> {
    let mut steps = vec![
        format!("make the database {} in the group {group} of the organisation {} at Turso", p.database, p.org),
        "make a token for azctl that may read and write it".to_string(),
        format!("connect {env} to it: its address in the configuration, the token in this computer's key store"),
    ];
    if store {
        steps.push("keep the Platform API token, the organisation and the database in the secrets store, for the servers' own tokens".to_string());
    }
    steps
}

/// Makes `env`'s control database at Turso through its Platform API (`p`: the token, the
/// organisation and the new database's name; `group`: Turso's group it goes into), connects the
/// environment to it and keeps the Platform API's facts in the secrets store for the servers'
/// tokens. The plan (`dry_run`) changes nothing.
///
/// # Errors
/// Turso refusing (a name taken, a token without the right), the key store or the configuration.
pub async fn turso_create(
    cfg: &mut CtlConfig,
    env: &str,
    p: &azlin_token::upkeep::TursoPlatform,
    group: &str,
    dry_run: bool,
) -> anyhow::Result<Action> {
    use azlin_proto::hrana::HttpPost;
    let store = cfg.secrets.repo.is_some();
    let mut a = Action::new(
        "setup turso-create",
        dry_run,
        format!("make {env}'s control database {} at Turso", p.database),
    );
    a.steps = turso_steps(p, group, env, store);
    a.costs_money = true;
    if !store {
        a.warnings.push("the secrets store is not set up yet: enter the Platform API token on Secrets once it is".to_string());
    }
    if dry_run {
        a.finish(serde_json::Value::Null);
        return Ok(a);
    }
    let http = azinit::util::http::Reqwest::turso_platform(std::time::Duration::from_secs(30));
    let body = serde_json::to_vec(&json!({ "name": p.database, "group": group }))?;
    let (status, answer) = http
        .post_json(&create_url(p), Some(p.api_token.as_str()), body)
        .await
        .map_err(|e| anyhow::anyhow!("Turso Platform API: {e}"))?;
    let v: serde_json::Value = serde_json::from_slice(&answer).unwrap_or_default();
    if status == 409 {
        return Err(out::err(
            out::REFUSED,
            format!("a database {} exists already in {}: connect it instead", p.database, p.org),
        ));
    }
    if !(200..300).contains(&status) {
        let why = v["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("status {status}"));
        return Err(out::err(out::REFUSED, format!("Turso refused the database: {why}")));
    }
    let host = created_host(&v).ok_or_else(|| anyhow::anyhow!("Turso named no host for the new database"))?;
    let (status, answer) = http
        .post_json(&ctl_token_url(p), Some(p.api_token.as_str()), b"{}".to_vec())
        .await
        .map_err(|e| anyhow::anyhow!("Turso Platform API: {e}"))?;
    let t: serde_json::Value = serde_json::from_slice(&answer).unwrap_or_default();
    let token = match (status, t["jwt"].as_str()) {
        (200..=299, Some(jwt)) => jwt.to_string(),
        _ => {
            let why = t["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("status {status}"));
            return Err(out::err(out::REFUSED, format!("Turso made the database but no token: {why}")));
        }
    };
    let url = format!("libsql://{host}");
    connect(cfg, env, &url, Some(&token))?;
    if store {
        for (key, value) in [
            ("turso_api_token", p.api_token.as_str()),
            ("turso_org", p.org.as_str()),
            ("turso_database", p.database.as_str()),
        ] {
            super::secrets::set(cfg, &format!("{env}/token-server.{key}"), value)?;
        }
    }
    a.finish(json!({ "env": env, "url": url, "database": p.database }));
    Ok(a)
}

// ---- the secrets store ------------------------------------------------------------------------------

/// Whether `key` names a secret as the Setup page stores them: `file.key`, each a word of
/// letters, digits, `-` and `_`.
#[must_use]
pub fn secret_key_ok(key: &str) -> bool {
    let word = |w: &str| !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    key.split_once('.').is_some_and(|(f, k)| word(f) && word(k))
}

/// Stores `value` as the secret `key` (`file.key`) of `env` in the secrets store: encrypted to its
/// keys, committed and pushed as `azctl secrets set` does. The answer never names the value.
///
/// # Errors
/// A key that is none, an empty value, no secrets store.
pub fn secret_set(cfg: &CtlConfig, env: &str, key: &str, value: &str) -> anyhow::Result<Action> {
    if !secret_key_ok(key) {
        return Err(out::err(out::USAGE, format!("{key:?} is no secret's name (file.key)")));
    }
    if value.trim().is_empty() {
        return Err(out::err(out::USAGE, "the secret's value is empty"));
    }
    super::secrets::set(cfg, &format!("{env}/{key}"), value.trim())?;
    let mut a = Action::new("setup secret-set", false, format!("{key} of {env} is stored, encrypted"));
    a.finish(json!({ "env": env, "key": key }));
    Ok(a)
}

// ---- the cluster-map key -------------------------------------------------------------------------

/// Replaces `env`'s cluster-map key with its next generation, vouched for by the current one, and
/// signs the published map of `cluster` again with it as the next epoch (`map key rotate`). The
/// plan (`dry_run`) changes nothing.
///
/// # Errors
/// No map key on this computer, the control database refusing.
pub async fn map_key_rotate(ctl: &Ctl, env: &str, cluster: &str, dry_run: bool) -> anyhow::Result<Action> {
    let current = super::map::map_key(env).ok_or_else(|| {
        out::err(out::NOT_CONFIGURED, "this computer holds no cluster-map key for the environment")
    })?;
    let mut a = Action::new(
        "setup map-key-rotate",
        dry_run,
        format!("replace the cluster-map key of {env} (generation {} to {})", current.gen, current.gen + 1),
    );
    a.destructive = true;
    a.steps = vec![
        format!("make generation {}, vouched for by generation {}", current.gen + 1, current.gen),
        "keep the old key in this computer's key store, beside the new one".to_string(),
        format!("sign the published map of {cluster} again with the new key, as its next version"),
    ];
    a.warnings.push("servers pinned to the old key's generation take the new one from the vouch; copy the new key to every computer that publishes maps".to_string());
    if dry_run {
        a.finish(serde_json::Value::Null);
        return Ok(a);
    }
    let published = super::map::published(ctl, env, cluster).await?;
    let k = super::map::key_rotate(ctl, env).await?;
    let epoch = match published {
        Some((_, m)) => {
            let next = m.successor(azinit::util::now());
            let row = k.sign(&next).map_err(|err| out::err(out::REFUSED, err.to_string()))?;
            super::map::publish(ctl, &row).await?;
            Some(row.epoch)
        }
        None => None,
    };
    a.finish(json!({ "gen": k.gen, "resigned_epoch": epoch }));
    Ok(a)
}

#[cfg(test)]
#[path = "setup_tests.rs"]
mod tests;

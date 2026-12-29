//! What a new environment has set up, read in one go for AzCtl's Setup page, and the steps it
//! takes from a window: connecting the control database (or making it at Turso first), creating
//! its tables, storing a secret in the secrets store, making or replacing the cluster-map key,
//! checking what is encrypted, changing a setting, and starting the image build in CI. Each reads
//! and writes what the CLI's own commands do (`init`, `schema apply`, `secrets set`, `map key`,
//! `config set`); a secret a form hands over comes as a run's variable ([`SECRET_VAR`]), never as
//! an argument. Reading never unlocks a signing key: the token master and the map key are seen
//! through the public halves the key store keeps beside them.

use azlin_proto::placement::sign::{MapKeyCard, PublicKeys};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::config::{secret_name, CtlConfig};
use super::control::Ctl;
use super::keychain::{self, Read};
use super::map::Root;
use super::out::{self, Action};
use super::target::{Target, TargetKind, Targets};

/// The run's variable a window hands a secret in (a database token, a Platform API token, a
/// secret's value): never an argument, so no command line or log line carries it.
pub const SECRET_VAR: &str = "AZLIN_SETUP_SECRET";

/// The secrets the Setup page asks for, as `file.key` of the environment's folder in the secrets
/// store: the DNS provider, the off-site copy, the node tokens' Turso Platform API, the Workers'
/// access to the control database (the token server's and the watcher's address and token), the
/// alert channels. The secret fields of the environment's providers come on top
/// ([`provider_secrets`]).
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
    "token-server.control_url",
    "token-server.control_token",
    "watcher.control_url",
    "watcher.control_token",
    "watcher.discord_webhook",
    "watcher.alert_webhook",
    "watcher.healthchecks_ping",
];

/// The secret fields of `env`'s providers as `file.key` of its folder in the secrets store
/// (`provider-<name>.<field>`).
pub fn provider_secrets(cfg: &CtlConfig, env: &str) -> Vec<String> {
    super::providers::configured::of_env(cfg, env)
        .iter()
        .flat_map(|p| {
            p.kind
                .fields
                .iter()
                .filter(|f| f.kind == super::providers::schema::FieldKind::Secret)
                .map(|f| {
                    format!(
                        "{}.{}",
                        super::providers::configured::secrets_file(&p.name),
                        f.name
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The workflow that builds the release images, when the configuration names none.
pub const DEFAULT_WORKFLOW: &str = "iso-image.yml";

/// What the Setup page reads of an environment.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SetupDoc {
    /// The environment it describes.
    pub env: String,
    pub control: ControlState,
    pub secrets: SecretsState,
    pub keys: KeysState,
    /// The image build in CI: where, and whether this computer may start it.
    pub ci: CiState,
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
    /// Every table and column the schema names is there; none when it could not be asked.
    pub tables: Option<bool>,
    /// The tables the schema names that the database lacks.
    pub missing_tables: Vec<String>,
    /// The columns (`table.column`) the next schema apply adds to tables that are there.
    pub missing_columns: Vec<String>,
    /// Why it could not be asked, or did not answer.
    pub problem: Option<String>,
}

/// The secrets store as this computer knows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SecretsState {
    /// Where it is (a git address or a folder), when one is configured.
    pub repo: Option<String>,
    /// This computer holds a key that opens it. False when the key store could not say too: then
    /// `problem` has the reason, and the page shows the key as unread, not as missing.
    pub identity: bool,
    /// How many keys its files are encrypted to.
    pub recipients: usize,
    /// The [`KNOWN_SECRETS`] and the providers' secrets ([`provider_secrets`]) that have a value
    /// for the environment.
    pub set: Vec<String>,
    /// Why it could not be read: the store, or the key that opens it.
    pub problem: Option<String>,
}

/// The environment's own keys, as their public halves in this computer's key store say.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeysState {
    /// The master key the token server signs access with.
    pub token_master: bool,
    /// Why this computer's key store could not say whether it holds the master, when it could
    /// not: `token_master` is false then, and that does not mean "missing".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// The cluster-map key's generation on this computer, when there is one.
    pub map_key: Option<u32>,
    /// The newest map-key generation the control database knows; none when it has none or could
    /// not be asked. A generation there and none here: another computer made the key.
    pub map_key_db: Option<u32>,
    /// Whether the database's row of this computer's generation holds this computer's public
    /// half: false when it names another key (a key of that generation made elsewhere, or a row
    /// changed); none when either is not there (TESTREVIEW27 setup_mapkey_tests.rs:34).
    pub map_key_same: Option<bool>,
}

/// The image build in CI as this computer can start it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CiState {
    /// A GitHub token is in this computer's key store (`github::TOKEN_SECRET`).
    pub token: bool,
    /// Why the key store could not say whether it holds the token, when it could not: `token` is
    /// false then, and that does not mean "missing".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// The repository the build runs in (`owner/name`): the configuration's, else the system's
    /// source folder's GitHub remote.
    pub repo: Option<String>,
    /// The workflow that builds the images.
    pub workflow: String,
    /// The system's source folder on this computer, where a release is prepared; none without.
    pub source: Option<String>,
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

/// The map-key generations in the control database (`map_keys`) and their public halves.
const MAP_KEYS_SQL: &str = "select gen, pubkey from map_keys order by gen";

/// Every table and its columns, as the database has them.
const COLUMNS_SQL: &str = "select m.name as t, p.name as c from sqlite_master m join pragma_table_info(m.name) p where m.type = 'table'";

/// What `env` has set up, read without changing anything and without unlocking a key: the
/// control database (asked once), the secrets store (each file opened once), the keys' public
/// halves in this computer's key store, where the image build runs.
pub async fn status(cfg: &CtlConfig, env: &str) -> SetupDoc {
    let (control, map_keys) = control_state(cfg, env).await;
    let secrets = secrets_state(cfg, env);
    let card = super::map::own_card(env);
    let master = keychain::read_public(&secret_name(env, "token-master"));
    let keys = KeysState {
        token_master: matches!(master, Read::Found(_)),
        problem: master.failure().map(unread_key_store),
        map_key: card.as_ref().map(|k| k.gen),
        map_key_db: map_keys.iter().map(|(g, _)| *g).max(),
        map_key_same: map_key_same(card.as_ref(), &map_keys),
    };
    let encryption = encryption_rows(&control, &secrets, &keys);
    SetupDoc {
        env: env.to_string(),
        control,
        secrets,
        keys,
        ci: ci_state(cfg),
        encryption,
    }
}

/// Whether `map_keys` (generation, public key) holds this computer's map key, whose open half is
/// `card`; none without a key here or without that generation's row.
pub fn map_key_same(card: Option<&MapKeyCard>, map_keys: &[(u32, String)]) -> Option<bool> {
    let card = card?;
    let (_, pubkey) = map_keys.iter().find(|(g, _)| *g == card.gen)?;
    Some(PublicKeys::parse(pubkey.trim()).is_ok_and(|k| k.map_key_id() == card.key))
}

async fn control_state(cfg: &CtlConfig, env: &str) -> (ControlState, Vec<(u32, String)>) {
    let configured = cfg.turso_url(env);
    let mut c = ControlState {
        local: super::fleet::local_sqld(configured.as_deref()) || super::env::Env::of(env).is_dev(),
        token: cfg.turso_token(env).is_some(),
        url: configured,
        ..ControlState::default()
    };
    let ctl = match super::ctl_for(cfg, env).await {
        Ok(ctl) => ctl,
        Err(e) => {
            c.problem = Some(e.to_string());
            return (c, Vec::new());
        }
    };
    c.url = Some(ctl.url.clone());
    // a local database takes the token its seed makes
    c.token = c.token || c.local;
    let have = match ctl.rows(COLUMNS_SQL, Vec::new()).await {
        Ok(rows) => rows
            .iter()
            .filter_map(|r| Some((r.get("t")?.clone(), r.get("c")?.clone())))
            .collect::<Vec<_>>(),
        Err(e) => {
            c.reachable = Some(false);
            c.problem = Some(e.to_string());
            return (c, Vec::new());
        }
    };
    c.reachable = Some(true);
    let (tables, columns) = schema_gap(&have);
    c.tables = Some(tables.is_empty() && columns.is_empty());
    c.missing_tables = tables;
    c.missing_columns = columns;
    let map_keys = if have.iter().any(|(t, _)| t == "map_keys") {
        ctl.client
            .query(MAP_KEYS_SQL, Vec::new())
            .await
            .map(|rows| {
                rows.iter()
                    .filter_map(|r| {
                        let g = u32::try_from(r.opt_i64("gen")?).ok()?;
                        Some((g, r.opt_str("pubkey").unwrap_or_default()))
                    })
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    (c, map_keys)
}

/// What the schema names that a database with the columns `have` (`(table, column)`) lacks: the
/// tables, and the columns a migration adds to tables that are there (`table.column`). A missing
/// table is made whole by the schema itself, so none of its columns is listed.
#[must_use]
pub fn schema_gap(have: &[(String, String)]) -> (Vec<String>, Vec<String>) {
    let wanted = azlin_proto::hrana::schema_columns(super::control::SCHEMA_SQL);
    let has_table = |t: &str| have.iter().any(|(x, _)| x.as_str() == t);
    let has_column =
        |t: &str, c: &str| have.iter().any(|(x, y)| x.as_str() == t && y.as_str() == c);
    let mut tables: Vec<String> = Vec::new();
    for (t, _, _) in &wanted {
        if !has_table(t.as_str()) && !tables.contains(t) {
            tables.push(t.clone());
        }
    }
    let mut columns = Vec::new();
    for &(t, c, _) in super::control::MIGRATIONS {
        if has_table(t) && !has_column(t, c) {
            columns.push(format!("{t}.{c}"));
        }
    }
    (tables, columns)
}

/// What the Setup page says when this computer's key store could not be read.
fn unread_key_store(why: &str) -> String {
    format!("this computer's key store could not be read ({why}): what it holds is not known")
}

fn secrets_state(cfg: &CtlConfig, env: &str) -> SecretsState {
    // not held and not read are two states of the page (N-3): a key store that could not be read
    // shows the reason, not "missing", which is what invites `secrets init`
    let identity = keychain::read(super::secrets::IDENTITY_SECRET);
    let mut s = SecretsState {
        repo: cfg.secrets.repo.clone(),
        identity: matches!(identity, Read::Found(_)),
        problem: identity.failure().map(unread_key_store),
        ..SecretsState::default()
    };
    if s.repo.is_none() && crate::ctx::var_os(super::secrets::REPO_ENV).is_none() {
        return s;
    }
    let repo = match super::secrets::repo(cfg, false) {
        Ok(r) => r,
        Err(e) => {
            super::workers::add_problem(&mut s.problem, e.to_string());
            return s;
        }
    };
    // the local environment's own repo is found through the run's variable, never the setting
    if s.repo.is_none() {
        s.repo = Some(repo.display().to_string());
    }
    match super::sealed_to::Listed::read(&repo) {
        Ok(list) => s.recipients = list.count(),
        Err(e) => super::workers::add_problem(&mut s.problem, format!("{e:#}")),
    }
    // each file opened once: the keys asked for are few files' fields
    let mut opened: Vec<(String, Option<String>)> = Vec::new();
    let known: Vec<String> = KNOWN_SECRETS
        .iter()
        .map(|k| k.to_string())
        .chain(provider_secrets(cfg, env))
        .collect();
    for known in &known {
        let Some((file, key)) = known.split_once('.') else {
            continue;
        };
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
            s.set.push(known.clone());
        }
    }
    s
}

fn ci_state(cfg: &CtlConfig) -> CiState {
    let source = super::build::iso_dir().ok();
    // no signing key: reading it asks nobody
    let token = keychain::read(super::github::TOKEN_SECRET);
    CiState {
        token: matches!(&token, Read::Found(t) if !t.trim().is_empty()),
        problem: token.failure().map(unread_key_store),
        repo: ci_repo(cfg, source.as_deref()),
        workflow: ci_workflow(cfg),
        source: source.map(|p| p.display().to_string()),
    }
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
    vec![
        row("secrets-store", store),
        row("key-store", true),
        row("control-token", c.token),
        row("token-master", k.token_master),
        row("offsite", offsite_set(s)),
        row("backups", store),
        row("client", true),
    ]
}

/// The off-site copy's address and login are in the secrets store.
fn offsite_set(s: &SecretsState) -> bool {
    ["offsite.url", "offsite.user", "offsite.password"]
        .iter()
        .all(|k| s.set.iter().any(|x| x == k))
}

// ---- the control database ------------------------------------------------------------------------

/// Whether `url` can be a control database's address: Turso's (`libsql://`), or a database over
/// HTTP(S).
#[must_use]
pub fn control_url_ok(url: &str) -> bool {
    let u = url.trim();
    ["libsql://", "https://", "http://"].iter().any(|p| {
        u.strip_prefix(p)
            .is_some_and(|rest| !rest.is_empty() && !rest.contains(char::is_whitespace))
    })
}

/// Connects `env` to the control database at `url`: the address in azctl's configuration, the
/// `token` (when given) in this computer's key store, and the keys a first connection makes
/// (the master key, a local database's seed), as `azctl init` does at a terminal. The plan
/// (`dry_run`) changes nothing and says which address it replaces.
///
/// # Errors
/// An address that is none, the key store or the configuration file refusing the write.
pub fn connect(
    cfg: &mut CtlConfig,
    env: &str,
    url: &str,
    token: Option<&str>,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let url = url.trim();
    if !control_url_ok(url) {
        return Err(out::err(
            out::USAGE,
            format!("{url:?} is no database address (libsql://, https://)"),
        ));
    }
    // the address goes to ctl.toml, a plain file, and into the plan: never with its token (K11)
    if super::config::url_carries_secret(url) {
        return Err(out::err(
            out::USAGE,
            "the database address carries its token: give the address without it, and the token \
             apart (it goes to this computer's key store)",
        ));
    }
    let token = token.map(str::trim).filter(|t| !t.is_empty());
    let mut a = Action::new(
        "setup connect",
        dry_run,
        format!("the control database of {env} is {url}"),
    );
    a.steps.push(match cfg.env_config(env).turso_url {
        Some(old) if old != url => {
            format!("the address of {env}'s control database: {url}, in place of {old}")
        }
        _ => format!("the address of {env}'s control database: {url}"),
    });
    if token.is_some() {
        a.steps
            .push("its token, in this computer's key store".to_string());
    } else if cfg.turso_token(env).is_none() && !super::fleet::local_sqld(Some(url)) {
        a.warnings
            .push("no token given: the database refuses AzCtl until one is stored".to_string());
    }
    // existence checks read the public halves: planning or connecting unlocks no signing key. A
    // key store that could not be read stops the step: it is no key store without a seed or a
    // master, and a new one over the stored would orphan what was made under it (N-3)
    let seed = super::fleet::local_sqld(Some(url))
        && keychain::holds_none(
            "the JWT seed",
            keychain::read_public(&secret_name(env, "jwt-seed")),
        )?;
    if seed {
        a.steps
            .push("a seed for the local database's tokens".to_string());
    }
    let master = keychain::holds_none(
        "the token master",
        keychain::read_public(&secret_name(env, "token-master")),
    )?;
    if master {
        a.steps
            .push("a new master key, in this computer's key store".to_string());
    }
    if dry_run {
        a.finish(serde_json::Value::Null);
        return Ok(a);
    }
    cfg.set(&format!("envs.{env}.turso_url"), url)?;
    if let Some(t) = token {
        keychain::put(&secret_name(env, "turso-token"), "the Turso token", t)?;
    }
    // each key is read again where it is made (the public half: nobody is asked to unlock it): one
    // another run made since the plan stays, and a key store that cannot say stops the step
    if seed {
        let name = secret_name(env, "jwt-seed");
        if let keychain::Seen::Absent(none) = keychain::seen_public(&name, "the JWT seed")? {
            let seed = azlin_proto::keys::Seed::generate();
            keychain::create(none, &name, &seed.to_b64()).map_err(|m| anyhow::anyhow!(m))?;
        }
    }
    if master {
        let name = secret_name(env, "token-master");
        if let keychain::Seen::Absent(none) = keychain::seen_public(&name, "the token master")? {
            keychain::create(none, &name, &azlin_proto::b64(&azlin_proto::random_vec(32)))
                .map_err(|m| anyhow::anyhow!(m))?;
        }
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

/// `POST .../databases/{db}/auth/tokens` with the watcher's tables in the body
/// ([`azlin_proto::watcher::watcher_permissions`]): the watcher's own token, which does not end
/// and reaches only what its rules read and the pages it writes (ARCH27 C41; it got azctl's
/// full-access token before).
#[must_use]
pub fn watcher_token_request(p: &azlin_token::upkeep::TursoPlatform) -> (String, Vec<u8>) {
    let base = p
        .base
        .as_deref()
        .unwrap_or(azlin_token::upkeep::PLATFORM_API)
        .trim_end_matches('/');
    (
        format!(
            "{base}/v1/organizations/{}/databases/{}/auth/tokens",
            p.org, p.database
        ),
        azlin_proto::watcher::watcher_permissions()
            .to_string()
            .into_bytes(),
    )
}

/// The steps of making `env`'s control database at Turso, as its plan names them.
fn turso_steps(
    p: &azlin_token::upkeep::TursoPlatform,
    group: &str,
    env: &str,
    store: bool,
) -> Vec<String> {
    let mut steps = vec![
        format!("make the database {} in the group {group} of the organisation {} at Turso (one of that name that exists already is used as it is, unless an environment is connected to it: a run that stopped is finished by running it again)", p.database, p.org),
        "make a token for azctl that may read and write it (one an earlier run kept is kept)".to_string(),
        format!("connect {env} to it: its address in the configuration, the token in this computer's key store"),
    ];
    if store {
        steps.push("keep the Platform API token, the organisation and the database in the secrets store, for the servers' own tokens".to_string());
        steps.push("keep the database's address and token in the secrets store for the token server, and a token of its own that reads what the alerts read for the watcher".to_string());
    }
    steps
}

/// `GET .../databases/{db}`: the database as the Platform API describes it.
#[must_use]
pub fn database_url(p: &azlin_token::upkeep::TursoPlatform) -> String {
    format!("{}/{}", create_url(p), p.database)
}

/// What a stopped [`turso_create`] says finishes it. There is no command for it (the window's
/// "Make the control database at Turso" is the only caller), so it names the job.
const TURSO_CREATE_AGAIN: &str = "make the control database at Turso again with the same organisation, database and group: the database that exists is used as it is, and the steps not done are done";

/// The Platform API's answer to `GET url` (the status and the JSON body, none when it is none),
/// through the client that trusts the control plane's roots only, as the POSTs do.
async fn platform_get(
    p: &azlin_token::upkeep::TursoPlatform,
    url: &str,
) -> anyhow::Result<(u16, serde_json::Value)> {
    let said = |e: &dyn std::fmt::Display| anyhow::anyhow!("Turso Platform API: {e}");
    let client = azinit::util::http::try_build_client_trusting(
        std::time::Duration::from_secs(30),
        None,
        &azinit::util::http::turso_platform_policy(),
    )
    .map_err(|e| said(&e))?;
    let resp = client
        .get(url)
        .bearer_auth(p.api_token.expose().as_str())
        .send()
        .await
        .map_err(|e| said(&e))?;
    let status = resp.status().as_u16();
    let body = azinit::util::http::bytes_capped(resp, azinit::util::http::ANSWER_MAX)
        .await
        .map_err(|e| said(&e))?;
    Ok((status, serde_json::from_slice(&body).unwrap_or_default()))
}

/// What Turso says about the database `p.database` of `p.org` now.
enum Described {
    /// It exists, at this host.
    Exists(String),
    /// Turso knows no database of that name (404).
    Absent,
}

/// `GET .../databases/{db}`, read as [`Described`]: 2xx with its host, 404, else an error (a
/// token without the right, Turso not well): the plan and the run both ask it before they decide
/// anything about the name (X-DELTA-OPS-CMD-22).
///
/// # Errors
/// Turso not answering, or answering anything but a description or a 404 (`refused`).
async fn describe(p: &azlin_token::upkeep::TursoPlatform) -> anyhow::Result<Described> {
    let (status, body) = platform_get(p, &database_url(p)).await?;
    match (status, created_host(&body)) {
        (200..=299, Some(host)) => Ok(Described::Exists(host)),
        (404, _) => Ok(Described::Absent),
        _ => Err(out::err(
            out::REFUSED,
            format!(
                "Turso does not describe the database {} of {} (status {status}): nothing was changed",
                p.database, p.org
            ),
        )),
    }
}

/// The environment, other than `env`, that is connected to `url`: the database is its control
/// database, and `env` must not write its tokens and secrets next to it.
fn connected_elsewhere(cfg: &CtlConfig, env: &str, url: &str) -> Option<String> {
    cfg.envs
        .iter()
        .find(|(name, e)| name.as_str() != env && e.turso_url.as_deref() == Some(url))
        .map(|(name, _)| name.clone())
}

/// Whether `env` may be given the database `described` says: not when `env` is connected to
/// another one (a new database, or one of that name, would replace the connection and the secrets
/// kept for it), and not when another environment is connected to this one (it is that
/// environment's control database; `env` would share it). Only a database `env` is connected to
/// already, or that no environment uses, is used as it is.
fn may_take(
    cfg: &CtlConfig,
    env: &str,
    p: &azlin_token::upkeep::TursoPlatform,
    described: &Described,
) -> anyhow::Result<()> {
    let connected = cfg
        .env_config(env)
        .turso_url
        .filter(|u| !u.trim().is_empty());
    match (described, connected) {
        (Described::Exists(host), connected) => {
            let there = format!("libsql://{host}");
            if let Some(other) = connected.filter(|c| *c != there) {
                return Err(out::err(
                    out::REFUSED,
                    format!(
                        "a database {} exists already in {}, and {env} is connected to {other}: connect it instead",
                        p.database, p.org
                    ),
                ));
            }
            if let Some(owner) = connected_elsewhere(cfg, env, &there) {
                return Err(out::err(
                    out::REFUSED,
                    format!(
                        "the database {} in {} is {owner}'s control database ({owner} is connected to {there}): {env} would share it, with its own tokens and secrets written next to {owner}'s. Connect it instead, if that is what you mean",
                        p.database, p.org
                    ),
                ));
            }
            Ok(())
        }
        (Described::Absent, Some(other)) => Err(out::err(
            out::REFUSED,
            format!(
                "{env} is connected to {other} already: a new database {} would replace that connection and the secrets kept for it. Connect {env} to the new database yourself if that is what you mean",
                p.database
            ),
        )),
        (Described::Absent, None) => Ok(()),
    }
}

/// The host name of the database `p.database` that exists already (Turso answered 409 to making
/// it): what the next steps connect to.
///
/// # Errors
/// Turso not answering, or not telling the address (`refused`: connect it by hand).
async fn existing_host(p: &azlin_token::upkeep::TursoPlatform) -> anyhow::Result<String> {
    let (status, body) = platform_get(p, &database_url(p)).await?;
    created_host(&body)
        .filter(|_| (200..300).contains(&status))
        .ok_or_else(|| {
            out::err(
                out::REFUSED,
                format!(
                    "a database {} exists already in {}, and Turso does not tell its address (status {status}): connect it instead",
                    p.database, p.org
                ),
            )
        })
}

/// A token of the Platform API's answer, or why there is none (`<what>: <Turso's reason>`).
fn minted(status: u16, answer: &[u8], what: &str) -> anyhow::Result<String> {
    let t: serde_json::Value = serde_json::from_slice(answer).unwrap_or_default();
    match (status, t["jwt"].as_str()) {
        (200..=299, Some(jwt)) => Ok(jwt.to_string()),
        _ => {
            let why = t["error"]
                .as_str()
                .map_or_else(|| format!("status {status}"), str::to_string);
            Err(out::err(out::REFUSED, format!("{what}: {why}")))
        }
    }
}

/// Makes `env`'s control database at Turso through its Platform API (`p`: the token, the
/// organisation and the new database's name; `group`: Turso's group it goes into), connects the
/// environment to it and keeps the Platform API's facts in the secrets store for the servers'
/// tokens. The plan (`dry_run`) changes nothing.
///
/// A run that stopped halfway is finished by running it again with the same names (REVIEW28
/// C2-18): the database that exists is used as it is (unless `env` is connected to another one,
/// or another environment is connected to this one: X-DELTA-OPS-CMD-22),
/// azctl's token an earlier run kept is kept, and the secrets are kept before the watcher's token
/// is asked, so a refusal of that one leaves the rest done. The error of a run that stopped lists
/// what it had done and says what to run.
///
/// # Errors
/// Turso refusing (a token without the right), the key store or the configuration.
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
    // the plan asks Turso for the name too: it says whether the database is made or taken as it is,
    // and refuses what the run would refuse (X-DELTA-OPS-CMD-22: it asked Turso nothing, and an
    // environment not connected to the live database's name adopted it, with a warning after)
    if dry_run {
        let described = describe(p).await?;
        may_take(cfg, env, p, &described)?;
        if let Described::Exists(_) = described {
            a.warnings.push(format!(
                "the database {} exists already in {}: it is used as it is (no environment other than {env} is connected to it)",
                p.database, p.org
            ));
        }
        a.finish(serde_json::Value::Null);
        return Ok(a);
    }
    // an environment that is connected already is told apart from a stopped run before anything is
    // made: a database made for it now would replace the connection
    if cfg
        .env_config(env)
        .turso_url
        .is_some_and(|u| !u.trim().is_empty())
    {
        may_take(cfg, env, p, &describe(p).await?)?;
    }
    let http = azinit::util::http::Reqwest::turso_platform(std::time::Duration::from_secs(30));
    let api = p.api_token.expose().as_str();
    let platform = |e: String| anyhow::anyhow!("Turso Platform API: {e}");
    let mut progress = out::Progress::new();
    progress.next(TURSO_CREATE_AGAIN);
    let body = serde_json::to_vec(&json!({ "name": p.database, "group": group }))?;
    let (status, answer) = http
        .post_json(&create_url(p), Some(api), body)
        .await
        .map_err(platform)?;
    let v: serde_json::Value = serde_json::from_slice(&answer).unwrap_or_default();
    let host = if status == 409 {
        // the database is there: a run of this command that stopped after making it, or one made
        // by hand. It is used as it is, unless this environment is connected to another database
        // (then the name is somebody else's, and connecting is the operator's call)
        let host = existing_host(p).await?;
        may_take(cfg, env, p, &Described::Exists(host.clone()))?;
        a.warnings.push(format!(
            "the database {} existed already in {}: it was used as it is",
            p.database, p.org
        ));
        host
    } else if !(200..300).contains(&status) {
        let why = v["error"]
            .as_str()
            .map_or_else(|| format!("status {status}"), str::to_string);
        return Err(out::err(
            out::REFUSED,
            format!("Turso refused the database: {why}"),
        ));
    } else {
        progress.did(format!(
            "Turso made the database {} in the organisation {}",
            p.database, p.org
        ));
        created_host(&v).ok_or_else(|| {
            progress.fail(anyhow::anyhow!("Turso named no host for the new database"))
        })?
    };
    let url = format!("libsql://{host}");
    // azctl's own token is made once: a run that stopped after `connect` kept it
    // (read three ways: a keychain that could not be read stops the run here, where it used to
    // make another token that never ends - X-DELTA-OPS-CMD-22)
    let kept = if cfg.env_config(env).turso_url.as_deref() == Some(url.as_str()) {
        match keychain::read(&secret_name(env, "turso-token")) {
            keychain::Read::Found(t) => Some(t).filter(|t| !t.trim().is_empty()),
            keychain::Read::Absent => None,
            keychain::Read::Failed(why) => {
                return Err(
                    progress.fail(keychain::not_read("azctl's token for the database", &why))
                )
            }
        }
    } else {
        None
    };
    let token = if let Some(t) = kept {
        t
    } else {
        let (status, answer) = http
            .post_json(&ctl_token_url(p), Some(api), b"{}".to_vec())
            .await
            .map_err(|e| progress.fail(platform(e)))?;
        minted(status, &answer, "Turso gave no token for the database")
            .map_err(|e| progress.fail(e))?
    };
    progress.check(connect(cfg, env, &url, Some(&token), false))?;
    progress.did(format!(
        "connected {env} to {url}: its address in the configuration, the token in this computer's key store"
    ));
    if store {
        for (key, value) in [
            ("token-server.turso_api_token", api),
            ("token-server.turso_org", p.org.as_str()),
            ("token-server.turso_database", p.database.as_str()),
            // the Workers reach the control database with its address and the token just made
            ("token-server.control_url", url.as_str()),
            ("token-server.control_token", token.as_str()),
            ("watcher.control_url", url.as_str()),
        ] {
            progress.check(super::secrets::set(cfg, &format!("{env}/{key}"), value))?;
        }
        progress.did("kept the Platform API's token, the organisation, the database, its address and azctl's token in the secrets store, for the token server and the watcher");
        // the watcher's own token: its tables only (C41); asked once the rest is kept
        let (wurl, body) = watcher_token_request(p);
        let (status, answer) = http
            .post_json(&wurl, Some(api), body)
            .await
            .map_err(|e| progress.fail(platform(e)))?;
        let watcher_token = minted(status, &answer, "Turso gave no token for the watcher")
            .map_err(|e| progress.fail(e))?;
        progress.check(super::secrets::set(
            cfg,
            &format!("{env}/watcher.control_token"),
            &watcher_token,
        ))?;
        progress.did("kept the watcher's own token in the secrets store");
    }
    a.finish(json!({ "env": env, "url": url, "database": p.database }));
    Ok(a)
}

/// Creates the tables the schema names and adds the columns newer versions need (`schema
/// apply`). Safe to repeat: what is there stays. The plan (`dry_run`) lists what is missing.
///
/// # Errors
/// The database refusing or not answering.
pub async fn schema_apply(ctl: &Ctl, dry_run: bool) -> anyhow::Result<Action> {
    let have: Vec<(String, String)> = ctl
        .rows(COLUMNS_SQL, Vec::new())
        .await?
        .iter()
        .filter_map(|r| Some((r.get("t")?.clone(), r.get("c")?.clone())))
        .collect();
    let (tables, columns) = schema_gap(&have);
    let mut a = Action::new(
        "setup schema-apply",
        dry_run,
        format!(
            "create the missing tables of the control database {}",
            ctl.url
        ),
    );
    if tables.is_empty() && columns.is_empty() {
        a.steps
            .push("nothing is missing: every table and column is there".to_string());
    }
    if !tables.is_empty() {
        a.steps.push(format!(
            "create {} tables: {}",
            tables.len(),
            tables.join(", ")
        ));
    }
    if !columns.is_empty() {
        a.steps.push(format!(
            "add {} columns: {}",
            columns.len(),
            columns.join(", ")
        ));
    }
    if dry_run {
        a.finish(serde_json::Value::Null);
        return Ok(a);
    }
    let n = ctl.apply_schema().await?;
    let m = ctl.apply_migrations().await?;
    a.finish(json!({ "statements": n, "column_additions": m }));
    Ok(a)
}

// ---- the secrets store ------------------------------------------------------------------------------

/// Whether `key` names a secret as the Setup page stores them: `file.key`, each a word of
/// letters, digits, `-` and `_`.
#[must_use]
pub fn secret_key_ok(key: &str) -> bool {
    let word = |w: &str| {
        !w.is_empty()
            && w.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    };
    key.split_once('.').is_some_and(|(f, k)| word(f) && word(k))
}

/// Stores `value` as the secret `key` (`file.key`) of `env` in the secrets store: encrypted to its
/// keys, committed and pushed as `azctl secrets set` does. The answer never names the value.
///
/// # Errors
/// A key that is none, an empty value, no secrets store.
pub fn secret_set(cfg: &CtlConfig, env: &str, key: &str, value: &str) -> anyhow::Result<Action> {
    if !secret_key_ok(key) {
        return Err(out::err(
            out::USAGE,
            format!("{key:?} is no secret's name (file.key)"),
        ));
    }
    if value.trim().is_empty() {
        return Err(out::err(out::USAGE, "the secret's value is empty"));
    }
    super::secrets::set(cfg, &format!("{env}/{key}"), value.trim())?;
    let mut a = Action::new(
        "setup secret-set",
        false,
        format!("{key} of {env} is stored, encrypted"),
    );
    a.finish(json!({ "env": env, "key": key }));
    Ok(a)
}

/// Stores several secrets of `env` in one run, one after the other (one file's keys never race
/// two runs): `values` is a JSON object of `file.key` to value, as a window hands it over in
/// [`SECRET_VAR`]. The answer names the keys, never a value.
///
/// # Errors
/// No object, a key that is none or a value that is empty (before anything is stored), no
/// secrets store.
pub fn secrets_set(cfg: &CtlConfig, env: &str, values: &str) -> anyhow::Result<Action> {
    let map: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(values).map_err(|_| {
            out::err(
                out::USAGE,
                "the secrets come as an object of names and values",
            )
        })?;
    let mut pairs = Vec::new();
    for (key, v) in &map {
        let value = v.as_str().unwrap_or_default().trim();
        if !secret_key_ok(key) {
            return Err(out::err(
                out::USAGE,
                format!("{key:?} is no secret's name (file.key)"),
            ));
        }
        if value.is_empty() {
            return Err(out::err(out::USAGE, format!("the value of {key} is empty")));
        }
        pairs.push((key.clone(), value.to_string()));
    }
    if pairs.is_empty() {
        return Err(out::err(out::USAGE, "no secret to store"));
    }
    for (key, value) in &pairs {
        super::secrets::set(cfg, &format!("{env}/{key}"), value)?;
    }
    let keys: Vec<&str> = pairs.iter().map(|(k, _)| k.as_str()).collect();
    let mut a = Action::new(
        "setup secrets-set",
        false,
        format!("{} of {env} are stored, encrypted", keys.join(", ")),
    );
    a.finish(json!({ "env": env, "keys": keys }));
    Ok(a)
}

// ---- the cluster-map key -------------------------------------------------------------------------

/// [`map_key_init_with`] for the setup window, which names no root key.
///
/// # Errors
/// As [`map_key_init_with`].
pub async fn map_key_init(ctl: &Ctl, env: &str, dry_run: bool) -> anyhow::Result<Action> {
    map_key_init_with(ctl, env, Root::NotNamed, dry_run).await
}

/// Makes `env`'s first cluster-map key (generation 0) in this computer's key store and puts the root
/// key's word for it into the control database (`map key init`). A key this computer has stays. The
/// plan (`dry_run`) reads only public halves and the database.
///
/// # Errors
/// The database knows a key this computer does not have (another computer made it), or refuses; or the
/// root key is needed, and nobody named it: the plan says so already.
pub async fn map_key_init_with(
    ctl: &Ctl,
    env: &str,
    root: Root<'_>,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let here = super::map::own_card_checked(env)?;
    let rows = super::map::key_rows(ctl).await?;
    let mut a = Action::new(
        "setup map-key-init",
        dry_run,
        format!("the cluster-map key of {env}"),
    );
    match (&here, rows.first()) {
        (None, Some(r)) => {
            return Err(out::err(
                out::REFUSED,
                format!(
                    "the control database has map-key generation {} already, but this computer has no map key: \
                     the computer that made it holds it",
                    r.gen
                ),
            ))
        }
        (None, None) => {
            root.named(env, super::map::keys::INIT)?;
            a.steps.push("make the root key of the cluster, or open the one that is there".to_string());
            a.steps.push("make a new cluster-map key (generation 0) in this computer's key store".to_string());
            a.steps.push("write its public half into the control database, with the root key's word for it, where the servers find it".to_string());
        }
        (Some(k), _) if !rows.iter().any(|r| r.gen == k.gen) => {
            a.steps.push(format!("write the public half of generation {} into the control database", k.gen));
        }
        (Some(k), _) => a.steps.push(format!("nothing to do: generation {} is here and in the database", k.gen)),
    }
    if dry_run {
        a.finish(serde_json::Value::Null);
        return Ok(a);
    }
    let (k, made) = super::map::key_init_with(ctl, env, root).await?;
    a.finish(json!({ "gen": k.gen, "made": made }));
    Ok(a)
}

/// [`map_key_rotate_with`] for the setup window, which names no root key.
///
/// # Errors
/// As [`map_key_rotate_with`].
pub async fn map_key_rotate(
    ctl: &Ctl,
    env: &str,
    cluster: &str,
    dry_run: bool,
) -> anyhow::Result<Action> {
    map_key_rotate_with(ctl, env, cluster, Root::NotNamed, dry_run).await
}

/// Replaces `env`'s cluster-map key with its next generation, which the root key vouches for, and
/// signs the published map of `cluster` again with it as the next epoch (`map key rotate`). The
/// plan (`dry_run`) changes nothing and unlocks no key.
///
/// # Errors
/// No map key on this computer, no root key named, the control database refusing.
pub async fn map_key_rotate_with(
    ctl: &Ctl,
    env: &str,
    cluster: &str,
    root: Root<'_>,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let current = super::map::own_card_checked(env)?.ok_or_else(|| {
        out::err(
            out::NOT_CONFIGURED,
            "this computer holds no cluster-map key for the environment",
        )
    })?;
    root.named(env, super::map::keys::ROTATE)?;
    let mut a = Action::destructive(
        "setup map-key-rotate",
        dry_run,
        format!(
            "replace the cluster-map key of {env} (generation {} to {})",
            current.gen,
            current.gen + 1
        ),
        Targets::one(Target::own(
            TargetKind::Key,
            format!("the cluster-map key of {env}, generation {}", current.gen),
        )),
    );
    a.steps = vec![
        format!(
            "make generation {}, which the root key vouches for",
            current.gen + 1
        ),
        "keep the old key in this computer's key store, beside the new one".to_string(),
        format!("sign the published map of {cluster} again with the new key, as its next version"),
    ];
    a.warnings.push(format!("the servers take generation {} for one more day, and then the new one alone: copy the new key to every computer that publishes maps", current.gen));
    if dry_run {
        a.finish(serde_json::Value::Null);
        return Ok(a);
    }
    let r = super::map::rotate_and_resign(ctl, env, cluster, root).await?;
    a.warnings.extend(r.warning);
    a.finish(json!({ "gen": r.key.gen, "resigned_epoch": r.epoch }));
    Ok(a)
}

// ---- what is encrypted ---------------------------------------------------------------------------

/// How one thing that should be encrypted stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Seal {
    /// It is encrypted (every one of them).
    Encrypted,
    /// It is not, or not all of it: what to do is the window's words for its id.
    Open,
    /// It could not be checked (the control database did not answer).
    #[default]
    Unknown,
    /// There is none of it yet (no server, no block).
    NoneYet,
    /// The design makes it so: nothing here can be other than encrypted.
    ByDesign,
}

/// One check of what is encrypted: its id, how it stands, and how many of how many when it
/// counts (files, servers, blocks).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EncryptionCheck {
    /// `secrets-store`, `key-store`, `control-token`, `token-master`, `node-tokens`, `block-keys`,
    /// `block-secrets`, `offsite`, `backups`, `client`.
    pub id: String,
    pub state: Seal,
    pub have: u64,
    pub of: u64,
}

/// What is encrypted in an environment.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EncryptionDoc {
    pub env: String,
    pub checks: Vec<EncryptionCheck>,
}

/// What the encryption checks read: counts as `(encrypted, of)`; none when the control database
/// could not tell.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SealFacts {
    /// The environment's files in the secrets store that are encrypted, of its files.
    pub store_files: (u64, u64),
    pub recipients: usize,
    pub identity: bool,
    pub control_token: bool,
    pub token_master: bool,
    pub offsite: bool,
    /// Servers with a sealed next Turso token, of the servers.
    pub node_tokens: Option<(u64, u64)>,
    /// Sealed block keys, of the servers that need one.
    pub block_keys: Option<(u64, u64)>,
    /// Blocks with a sealed secret for the coming month, of the blocks.
    pub block_secrets: Option<(u64, u64)>,
    /// The local environment: its own database takes tokens made from the stack's seed, and its
    /// servers get no Turso tokens.
    pub local: bool,
    /// The ids of the checks whose input the key store (or the secrets store) could not say:
    /// each is `Unknown`, not `Open`.
    pub unread: Vec<&'static str>,
}

/// The checks of what is encrypted, from `f`.
#[must_use]
pub fn encryption_checks(f: &SealFacts) -> Vec<EncryptionCheck> {
    let yes_no = |ok: bool| if ok { Seal::Encrypted } else { Seal::Open };
    let one = |id: &str, state: Seal| EncryptionCheck {
        id: id.to_string(),
        state,
        have: 0,
        of: 0,
    };
    let counted = |id: &str, n: Option<(u64, u64)>| match n {
        None => one(id, Seal::Unknown),
        Some((_, 0)) => one(id, Seal::NoneYet),
        Some((have, of)) => EncryptionCheck {
            id: id.to_string(),
            state: yes_no(have >= of),
            have,
            of,
        },
    };
    let (sealed, files) = f.store_files;
    let store_ok = f.identity && f.recipients > 0 && files > 0 && sealed == files;
    // what the key store could not say is not yet "not encrypted"
    let known = |c: EncryptionCheck| {
        if f.unread.iter().any(|u| *u == c.id) {
            one(&c.id, Seal::Unknown)
        } else {
            c
        }
    };
    // the local environment's own database: no stored token, no Turso tokens, nothing to seal
    let (control_token, node_tokens) = if f.local {
        (
            one("control-token", Seal::ByDesign),
            one("node-tokens", Seal::ByDesign),
        )
    } else {
        (
            one("control-token", yes_no(f.control_token)),
            counted("node-tokens", f.node_tokens),
        )
    };
    vec![
        known(EncryptionCheck {
            id: "secrets-store".to_string(),
            state: yes_no(store_ok),
            have: sealed,
            of: files,
        }),
        one("key-store", Seal::ByDesign),
        control_token,
        known(one("token-master", yes_no(f.token_master))),
        node_tokens,
        counted("block-keys", f.block_keys),
        counted("block-secrets", f.block_secrets),
        one("offsite", yes_no(f.offsite)),
        one("backups", yes_no(f.recipients > 0)),
        one("client", Seal::ByDesign),
    ]
}

/// The first line of a sealed file, and the age format's, binary or ASCII-armored: every encrypted
/// file of the secrets store starts with one of them (`secrets::encrypt`).
const SEALED_HEADERS: [&[u8]; 3] = [
    azlin_proto::sealed_file::MAGIC.as_bytes(),
    b"age-encryption.org/v1",
    b"-----BEGIN AGE ENCRYPTED FILE-----",
];

/// Whether the file `data` is encrypted.
fn file_sealed(data: &[u8]) -> bool {
    SEALED_HEADERS.into_iter().any(|h| data.starts_with(h))
}

/// The environment's files in the secrets store: how many are encrypted, of how many.
#[expect(
    clippy::disallowed_methods,
    reason = "ARCH30-3 C display only: the Setup page's count of sealed files of the secrets store"
)]
fn store_files(cfg: &CtlConfig, env: &str) -> (u64, u64) {
    let Ok(repo) = super::secrets::repo(cfg, false) else {
        return (0, 0);
    };
    let Ok(dir) = std::fs::read_dir(repo.join(env)) else {
        return (0, 0);
    };
    let mut sealed = 0;
    let mut all = 0;
    for e in dir.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || !e.path().is_file() {
            continue;
        }
        all += 1;
        let head = std::fs::read(e.path())
            .map(|b| file_sealed(&b))
            .unwrap_or(false);
        if head {
            sealed += 1;
        }
    }
    (sealed, all)
}

/// The counts of the sealed rows: node tokens, block keys (each node's of its own block; the keys
/// of its cluster's other blocks come on top, REVIEW27 R03), block secrets of the coming month.
const SEALED_SQL: &str = "select (select count(*) from nodes) as nodes, \
    (select count(distinct node_id) from node_tokens where not_after > ?) as tokens, \
    (select count(*) from block_keys join nodes on nodes.id = block_keys.node_id \
     and nodes.block_id = block_keys.block_id) as block_keys, \
    (select count(*) from blocks) as blocks, \
    (select count(distinct block_id) from block_secrets where not_after > ?) as secrets";

/// What is encrypted in `env`: the secrets store's files and keys, this computer's key store,
/// the tokens and keys the servers get sealed (from the control database), the off-site copy, the
/// database's backups, the customers' files. Changes nothing, unlocks nothing.
pub async fn encryption_status(cfg: &CtlConfig, env: &str) -> EncryptionDoc {
    let secrets = secrets_state(cfg, env);
    let master = keychain::read_public(&secret_name(env, "token-master"));
    let now = azinit::util::now();
    let month = now + 30 * 86_400;
    let counts = match super::ctl_for(cfg, env).await {
        Ok(ctl) => ctl
            .client
            .query(SEALED_SQL, azlin_proto::args![now, month])
            .await
            .ok()
            .and_then(|r| {
                let r = r.first()?;
                let n = |k: &str| u64::try_from(r.i64(k)).unwrap_or(0);
                Some((
                    n("nodes"),
                    n("tokens"),
                    n("block_keys"),
                    n("blocks"),
                    n("secrets"),
                ))
            }),
        Err(_) => None,
    };
    let facts = SealFacts {
        store_files: store_files(cfg, env),
        recipients: secrets.recipients,
        identity: secrets.identity,
        control_token: cfg.turso_token(env).is_some()
            || super::fleet::local_sqld(cfg.turso_url(env).as_deref()),
        token_master: matches!(master, Read::Found(_)),
        offsite: offsite_set(&secrets),
        node_tokens: counts.map(|(nodes, tokens, _, _, _)| (tokens, nodes)),
        block_keys: counts.map(|(nodes, _, keys, _, _)| (keys, nodes)),
        block_secrets: counts.map(|(_, _, _, blocks, secrets)| (secrets, blocks)),
        local: super::env::Env::of(env).is_dev(),
        // the secrets store is unread when its key (or the store) could not be read, the master
        // when its public half could not
        unread: [
            ("secrets-store", secrets.problem.is_some()),
            ("token-master", master.is_failed()),
        ]
        .into_iter()
        .filter_map(|(id, unread)| unread.then_some(id))
        .collect(),
    };
    EncryptionDoc {
        env: env.to_string(),
        checks: encryption_checks(&facts),
    }
}

// ---- settings ------------------------------------------------------------------------------------

/// Changes the setting `key` of azctl's configuration to `value` in `cfg` (not saved): checked
/// as `config set` checks it, and a repository for CI must be `owner/name`.
///
/// # Errors
/// An unknown key, a value the key does not take.
pub fn config_change(cfg: &mut CtlConfig, key: &str, value: &str) -> anyhow::Result<Action> {
    let value = value.trim();
    if key == "ci.repo" && !value.is_empty() && !super::github::repo_name_ok(value) {
        return Err(out::err(
            out::USAGE,
            format!("{value:?} is no GitHub repository (owner/name)"),
        ));
    }
    cfg.set(key, value)
        .map_err(|e| out::err(out::USAGE, e.to_string()))?;
    let mut a = Action::new(
        "setup config-set",
        false,
        format!("the setting {key} is {value:?}"),
    );
    a.finish(json!({ "key": key }));
    Ok(a)
}

/// [`config_change`] kept in the configuration file.
///
/// # Errors
/// As [`config_change`]; the file refusing the write.
pub fn config_set(cfg: &mut CtlConfig, key: &str, value: &str) -> anyhow::Result<Action> {
    let a = config_change(cfg, key, value)?;
    cfg.save()?;
    Ok(a)
}

// ---- the image build in CI -----------------------------------------------------------------------

/// The repository the image build runs in: the configuration's `ci.repo`, else the GitHub
/// remote of the source folder (`github::repository`, read through gix: no git program runs for
/// a status); none for a `ci.repo` that is no repository.
fn ci_repo(cfg: &CtlConfig, source: Option<&std::path::Path>) -> Option<String> {
    super::github::repository(cfg, source).ok().flatten()
}

fn ci_workflow(cfg: &CtlConfig) -> String {
    cfg.ci
        .workflow
        .clone()
        .filter(|w| !w.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_WORKFLOW.to_string())
}

/// Keeps `token` as this computer's GitHub token for the image build (`github::TOKEN_SECRET`, the
/// token the Images page's import from CI reads too).
///
/// # Errors
/// An empty token, the key store refusing.
pub fn ci_token_set(token: &str) -> anyhow::Result<Action> {
    let token = token.trim();
    if token.is_empty() {
        return Err(out::err(out::USAGE, "the GitHub token is empty"));
    }
    keychain::put(super::github::TOKEN_SECRET, "the GitHub token", token)?;
    let mut a = Action::new(
        "setup ci-token",
        false,
        "the GitHub token is in this computer's key store",
    );
    a.finish(json!({}));
    Ok(a)
}

/// Starts the image build of the release `tag` in CI (`profile`: a hardware type's slug, or
/// none for every type that is not a draft): the tag goes up to the repository from the source
/// folder, then GitHub starts the workflow with it. The plan (`dry_run`) changes nothing.
///
/// # Errors
/// No token, no repository, no source folder; git or GitHub refusing.
pub async fn ci_build(
    cfg: &CtlConfig,
    tag: &str,
    profile: Option<&str>,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let tag = tag.trim();
    if azlin_proto::release::version_key(tag).is_none() {
        return Err(out::err(
            out::USAGE,
            format!("{tag:?} is no release version (v1, v1.2, v1.2.3)"),
        ));
    }
    let source = super::build::iso_dir().map_err(|_| {
        out::err(
            out::NOT_CONFIGURED,
            "the system's source folder is not on this computer",
        )
    })?;
    let repo = ci_repo(cfg, Some(&source)).ok_or_else(|| {
        out::err(
            out::NOT_CONFIGURED,
            "no GitHub repository for the image build is set",
        )
    })?;
    let workflow = ci_workflow(cfg);
    let profile = profile
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .unwrap_or("all non-draft");
    let mut a = Action::new(
        "setup ci-build",
        dry_run,
        format!("build the images of {tag} in CI at {repo}"),
    );
    a.steps = vec![
        format!("send the release {tag} from the source folder to {repo}"),
        format!("start the workflow {workflow} for {tag} ({profile})"),
    ];
    a.warnings.push("CI builds the images unsigned; import, check and sign them on the Images page when it is done".to_string());
    if dry_run {
        a.finish(serde_json::Value::Null);
        return Ok(a);
    }
    let gh = super::github::GitHub::from_config(cfg, Some(&source))?;
    // a remote push: the one git operation that still runs git (ctl/git.rs)
    super::git::run(
        Some(&source),
        &["push", "-q", "origin", tag],
        &format!("send the release {tag} to GitHub"),
    )?;
    gh.start_build(&workflow, tag, profile).await?;
    a.finish(json!({ "tag": tag, "repo": repo, "workflow": workflow }));
    Ok(a)
}

// ---- the release keys and the approvers ---------------------------------------------------------

/// The release keys and the approvers as the Setup page shows them. Read from files, the
/// compiled-in keys and the control database: nothing is unlocked.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReleaseKeysDoc {
    /// The sealed development key's id (phase A), when one was made on this computer.
    pub dev_key: Option<String>,
    /// This azctl can make and use the development key (a development build).
    pub dev_build: bool,
    /// The production keys this version trusts (their ids): the current one and the next.
    pub current: Option<String>,
    pub next: Option<String>,
    /// The production key's signer (the key store behind Touch ID) is part of this version.
    pub keychain: bool,
    /// The ids of every key this azctl trusts as a release key: the compiled ones, and in a dev
    /// build only, the local dev key and the run key (TESTREVIEW27 release.rs:1014).
    pub trusted: Vec<String>,
    /// The newest approver list in the control database, when there is one.
    pub approvers: Option<ApproverList>,
    /// Why the approver lists could not be read.
    pub problem: Option<String>,
}

/// An approver list: the paired phones that approve releases.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApproverList {
    pub seq: u64,
    pub approvers: Vec<ApproverRow>,
    /// The servers accept it: it chains back to a first list both release keys signed, each
    /// change signed by two groups.
    pub valid: bool,
    /// Why they do not, when they do not.
    pub problem: Option<String>,
}

/// One approver of a list.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApproverRow {
    pub device_id: String,
    pub name: String,
    /// When it was added (unix seconds).
    pub added: i64,
}

/// The newest list of `rows` and whether the servers accept it (`trusted`: the release keys).
#[must_use]
pub fn approver_list(
    rows: &[azlin_proto::approval::ListRow],
    trusted: &[String],
) -> Option<ApproverList> {
    let newest = rows.iter().max_by_key(|r| r.seq)?;
    let parsed = azlin_proto::approval::ApproverSet::parse(&newest.doc);
    let walked = azlin_proto::approval::walk_chain(
        None,
        &super::release::approver_anchors(),
        rows,
        trusted,
        0,
    );
    let (valid, problem) = match &walked {
        Ok(set) if set.seq == newest.seq => (true, None),
        Ok(set) => (false, Some(format!("the servers stop at list {}", set.seq))),
        Err(e) => (false, Some(e.clone())),
    };
    Some(ApproverList {
        seq: newest.seq,
        approvers: parsed
            .map(|set| {
                set.approvers
                    .iter()
                    .map(|a| ApproverRow {
                        device_id: a.device_id.clone(),
                        name: a.name.clone(),
                        added: a.added,
                    })
                    .collect()
            })
            .unwrap_or_default(),
        valid,
        problem,
    })
}

/// The release keys of this computer and this version, and the approvers `env`'s database holds.
pub async fn release_keys(cfg: &CtlConfig, env: &str) -> ReleaseKeysDoc {
    let state = super::dev::state_dir();
    let compiled: Vec<String> = super::release::RELEASE_PUBKEYS
        .map(|s| {
            s.split(',')
                .map(|k| k.trim().to_string())
                .filter(|k| !k.is_empty())
                .collect()
        })
        .unwrap_or_default();
    #[expect(
        clippy::disallowed_methods,
        reason = "ARCH30-3 C display only: the dev key's id on the release-keys page is shown only when its sealed file is there"
    )]
    let mut d = ReleaseKeysDoc {
        dev_key: super::relkey::dev_public_key(&state)
            .filter(|_| state.join(super::relkey::DEV_SEALED).exists())
            .map(|p| azlin_proto::release::key_id(&p)),
        dev_build: cfg!(feature = "dev"),
        current: compiled.first().map(|k| azlin_proto::release::key_id(k)),
        next: compiled.get(1).map(|k| azlin_proto::release::key_id(k)),
        keychain: super::relkey::KEYCHAIN_SIGNER,
        trusted: super::release::trusted_pubkeys()
            .iter()
            .map(|k| azlin_proto::release::key_id(k))
            .collect(),
        ..ReleaseKeysDoc::default()
    };
    match super::ctl_for(cfg, env).await {
        Ok(ctl) => match super::image::approver_lists(&ctl).await {
            Ok(rows) => d.approvers = approver_list(&rows, &super::release::trusted_pubkeys()),
            Err(e) => d.problem = Some(e.to_string()),
        },
        Err(e) => d.problem = Some(e.to_string()),
    }
    d
}

/// The development key's passphrase and share B's, as a window hands them over in
/// [`SECRET_VAR`]: `{"key": .., "share": ..}`, both set and different.
///
/// # Errors
/// Not that object, a passphrase missing, both the same.
pub fn dev_passes(
    values: &str,
) -> anyhow::Result<(zeroize::Zeroizing<String>, zeroize::Zeroizing<String>)> {
    let v: serde_json::Value = serde_json::from_str(values).map_err(|_| {
        out::err(
            out::USAGE,
            "the passphrases come as an object of key and share",
        )
    })?;
    let get = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    let (key, share) = (
        zeroize::Zeroizing::new(get("key")),
        zeroize::Zeroizing::new(get("share")),
    );
    if key.is_empty() || share.is_empty() {
        return Err(out::err(
            out::USAGE,
            "the key's passphrase and share B's are both needed",
        ));
    }
    if *key == *share {
        return Err(out::err(
            out::USAGE,
            "share B needs a passphrase of its own, not the key's",
        ));
    }
    Ok((key, share))
}

/// Makes the development release key with its shares (`release key new --dev`): share B sealed
/// into `share_b`, share C's text into `share_c` for printing; the passphrases from `values`
/// ([`dev_passes`]; the plan needs none). The plan (`dry_run`) changes nothing.
///
/// # Errors
/// A release build, the passphrases, the files.
pub fn release_key_new(
    share_b: &str,
    share_c: &str,
    values: Option<&str>,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let passphrases = match (dry_run, values) {
        (true, _) => None,
        (false, Some(v)) => {
            let (key, share) = dev_passes(v)?;
            Some((key.as_str().into(), share.as_str().into()))
        }
        (false, None) => return Err(out::err(out::USAGE, "the passphrases are missing")),
    };
    let mut a = super::relkey::key_new(
        &super::dev::state_dir(),
        super::relkey::NewOpts {
            dev: true,
            share_b: std::path::PathBuf::from(share_b.trim()),
            share_c: Some(std::path::PathBuf::from(share_c.trim())),
            offline_export: None,
            pass: super::relkey::Passphrase::Stdin,
            passphrases,
            dry_run,
        },
    )?;
    a.action = "setup release-key-new".to_string();
    Ok(a)
}

#[cfg(test)]
#[path = "setup_tests.rs"]
mod tests;

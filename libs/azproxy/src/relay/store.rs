//! On-disk persistence for a site's SQL relay under `sites/<host>/relay/` (mode `0700` dir, `0600` files)
//! and atomic secret file writes under `secrets/<host>/<name>` (mode `0600`).
//!
//! - `config.toml`: engine, mode (`handles` | `text`), address, secret names, write policy, and of the other settings the ones that the owner has set.
//! - `statements.json`: the approved statements: the handle-only manifest and the SQL templates by id, both in one file, so that a stop
//!   between two writes never leaves the manifest of one push with the templates of another. `statements.json.old` is the pair before.
//!   The templates are never packaged into `.sdt`. A folder of the first form has `statements.toml` and `statements.text.toml`.
//! - `disabled.txt`: deny-listed statement IDs (one per line).
//! - `audit.jsonl`: append-only hash-chained audit log.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use azdrive_cli::tools::{
    exit::Failure,
    perm,
};
use azlin_sdt::tomlite::{self, Table, Value as TomlValue};
use serde_json::{json, Value as Json};
use zeroize::Zeroizing;

use crate::sqlgate::{
    allowlist::{manifest_toml, statement_id, text_store_toml, toml_string, Allowlist, Entry, Kind, Rule, DEFAULT_MAX_ENTRIES, HARD_MAX_ENTRIES},
    classify::hard_rule,
    normalize::{normalize, Dialect, Limits as NormLimits, Value as SqlValue},
    gives::{lists, Gives},
    settings::{private, private_with_rules},
};

use super::backend::{parse_backend_url, BackendConfig, BackendKind, DbAddress, TlsMode, DEFAULT_ROW_CAP, HARD_ROW_CAP};

/// Maximum config/manifest/text-store file size read from disk.
const MAX_STORE_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// Maximum secret value bytes written by [`secret_write`].
pub const MAX_SECRET_BYTES: u64 = 64 * 1024;

/// How a site's relay checks incoming statements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayMode {
    Handles,
    Text,
}

impl RelayMode {
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            RelayMode::Handles => "handles",
            RelayMode::Text => "text",
        }
    }

    #[must_use]
    pub fn from_word(word: &str) -> Option<RelayMode> {
        match word.trim().to_ascii_lowercase().as_str() {
            "handles" => Some(RelayMode::Handles),
            "text" => Some(RelayMode::Text),
            _ => None,
        }
    }
}

/// Who may issue write statements through the relay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WritePolicy {
    /// Any request (when `allow_write` is enabled).
    Any,
    /// Only requests carrying a visitor token (`token` present).
    Authenticated,
    /// Only requests whose visitor token carries a matching role/write claim.
    Claim,
    /// Writes are disabled completely (read-only relay).
    ReadOnly,
}

impl WritePolicy {
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            WritePolicy::Any => "any",
            WritePolicy::Authenticated => "authenticated",
            WritePolicy::Claim => "claim",
            WritePolicy::ReadOnly => "read-only",
        }
    }

    #[must_use]
    pub fn from_word(word: &str) -> Option<WritePolicy> {
        match word.trim().to_ascii_lowercase().as_str() {
            "any" => Some(WritePolicy::Any),
            "authenticated" | "token" => Some(WritePolicy::Authenticated),
            "claim" | "role" => Some(WritePolicy::Claim),
            "read-only" | "readonly" | "none" => Some(WritePolicy::ReadOnly),
            _ => None,
        }
    }
}

/// What a visitor's browser may do through the public route `/_azl/sql`: only approved statements, whatever this says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserAccess {
    /// The route answers 404.
    Off,
    /// Approved statements that read.
    Read,
    /// Approved statements that write too, under the rule of `who_may_write`.
    Write,
}

impl BrowserAccess {
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            BrowserAccess::Off => "off",
            BrowserAccess::Read => "read",
            BrowserAccess::Write => "write",
        }
    }

    #[must_use]
    pub fn from_word(word: &str) -> Option<BrowserAccess> {
        [BrowserAccess::Off, BrowserAccess::Read, BrowserAccess::Write].into_iter().find(|access| access.word() == word.trim())
    }
}

/// The connection a configuration names, with the secret from `secrets_dir/HOST/`.
///
/// # Errors
///
/// A sentence without the secret: a secret that is not set or not text, an address that cannot be read.
pub fn backend_of(cfg: &RelayConfig, secrets_dir: &Path, host: &str) -> Result<BackendConfig, String> {
    let text = |name: &str| -> Result<Zeroizing<String>, String> {
        let path = secrets_dir.join(host).join(name);
        if !path.is_file() {
            return Err(format!("the secret {name} of {host} is not set"));
        }
        let bytes = Zeroizing::new(secret_read(secrets_dir, host, name).map_err(|failure| failure.message)?);
        std::str::from_utf8(&bytes).map(|text| Zeroizing::new(text.trim_end_matches(['\r', '\n']).to_string())).map_err(|_| format!("the secret {name} of {host} is not text"))
    };
    let wait = Duration::from_secs(cfg.backend_timeout_s);
    let secret = text(&cfg.secret_name)?;
    if let Some(address) = &cfg.address {
        let address = DbAddress::parse(cfg.engine, address).map_err(|error| error.to_string())?;
        return Ok(address.with_secret(secret, cfg.tls.clone(), wait));
    }
    let token = cfg.token_secret_name.as_deref().map(text).transpose()?;
    let mut parsed = parse_backend_url(secret.trim(), token, Some(cfg.tls.clone())).map_err(|error| error.to_string())?;
    if let BackendConfig::LibSql { timeout, .. } | BackendConfig::MySql { timeout, .. } = &mut parsed {
        *timeout = wait;
    }
    if parsed.kind() != cfg.engine {
        return Err(format!("the secret {} of {host} is an address of {}, and the relay is set to {}", cfg.secret_name, parsed.kind().word(), cfg.engine.word()));
    }
    Ok(parsed)
}

/// Per-site relay configuration persisted at `sites/<host>/relay/config.toml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayConfig {
    pub site: String,
    pub alias: String,
    pub engine: BackendKind,
    pub mode: RelayMode,
    /// The address of the database without its password ([`super::backend::DbAddress`]). `None` in a configuration of the first form,
    /// whose secret holds the whole URL.
    pub address: Option<String>,
    /// Name of the mode-0600 secret file holding the password or the token (without an `address`: the whole URL).
    pub secret_name: String,
    /// Optional name of the mode-0600 secret file holding a separate bearer token (libSQL).
    pub token_secret_name: Option<String>,
    pub row_cap: usize,
    pub max_running: usize,
    pub max_read_queue: usize,
    pub max_write_queue: usize,
    pub queue_deadline_ms: u64,
    pub cache_enabled: bool,
    /// How long an answer is kept, and so how old one can be that a view, a trigger or another proxy changed: a write through this proxy
    /// drops the answers of its tables at once.
    pub cache_ttl_s: u64,
    pub cache_max_mb: usize,
    pub stmts_per_10s: u64,
    pub conns_per_token: usize,
    pub handles_cap: usize,
    pub session_life_s: u64,
    pub who_may_write: WritePolicy,
    pub write_claim: String,
    pub secret_columns: Vec<String>,
    pub tls: TlsMode,
    pub backend_timeout_s: u64,
    /// The most connections to the database at the same time. How many there are follows from what the app uses and what the database takes
    /// ([`super::places`]).
    pub pool_max: usize,
    pub audit_max_mb: u64,
    /// What a visitor's browser may do through `/_azl/sql` and the line.
    pub browser: BrowserAccess,
    /// Whether PHP in the browser may name an approved statement by its text as well (`/_azl/line` only). Such a text is looked up and never
    /// run, but whoever tries can find out whether a text is one of the approved ones.
    pub browser_text: bool,
    /// Nobody writes to the database but the apps of this network: it is not asked whether somebody else did.
    pub only_our_writes: bool,
    /// The settings of [`OWNERS`] that the owner has set. They stay as he said, also where the program does the same by itself today.
    pub set: BTreeSet<&'static str>,
}

/// A setting that the file has only when the owner has set it: its name there, and its value as it is written.
type OwnersSetting = (&'static str, fn(&RelayConfig) -> String);

/// What follows the program as long as the owner says nothing, so that a better value of a new version reaches every site by itself.
static OWNERS: [OwnersSetting; 21] = [
    ("browser", |cfg| toml_string(cfg.browser.word())),
    ("browser_text", |cfg| cfg.browser_text.to_string()),
    ("only_our_writes", |cfg| cfg.only_our_writes.to_string()),
    ("row_cap", |cfg| cfg.row_cap.clamp(1, HARD_ROW_CAP).to_string()),
    ("max_running", |cfg| cfg.max_running.clamp(1, 256).to_string()),
    ("max_read_queue", |cfg| cfg.max_read_queue.min(16_384).to_string()),
    ("max_write_queue", |cfg| cfg.max_write_queue.min(4_096).to_string()),
    ("queue_deadline_ms", |cfg| cfg.queue_deadline_ms.min(60_000).to_string()),
    ("cache_enabled", |cfg| cfg.cache_enabled.to_string()),
    ("cache_ttl_s", |cfg| cfg.cache_ttl_s.min(3_600).to_string()),
    ("cache_max_mb", |cfg| cfg.cache_max_mb.min(256).to_string()),
    ("stmts_per_10s", |cfg| cfg.stmts_per_10s.max(1).to_string()),
    ("conns_per_token", |cfg| cfg.conns_per_token.clamp(1, 128).to_string()),
    ("handles_cap", |cfg| cfg.handles_cap.clamp(1, HARD_MAX_ENTRIES).to_string()),
    ("session_life_s", |cfg| cfg.session_life_s.clamp(1, 86_400).to_string()),
    ("write_claim", |cfg| toml_string(&cfg.write_claim)),
    ("secret_columns", |cfg| format!("[{}]", cfg.secret_columns.iter().map(|column| toml_string(column)).collect::<Vec<_>>().join(", "))),
    ("tls", |cfg| toml_string(&cfg.tls.word())),
    ("backend_timeout_s", |cfg| cfg.backend_timeout_s.clamp(1, 120).to_string()),
    ("pool_max", |cfg| cfg.pool_max.clamp(1, 64).to_string()),
    ("audit_max_mb", |cfg| cfg.audit_max_mb.clamp(1, 1024).to_string()),
];

impl Default for RelayConfig {
    fn default() -> RelayConfig {
        RelayConfig {
            site: String::new(),
            alias: "main".to_string(),
            engine: BackendKind::LibSql,
            mode: RelayMode::Handles,
            address: None,
            secret_name: "DB_URL".to_string(),
            token_secret_name: None,
            row_cap: DEFAULT_ROW_CAP,
            max_running: 8,
            max_read_queue: 256,
            max_write_queue: 64,
            queue_deadline_ms: 5_000,
            cache_enabled: true,
            cache_ttl_s: 2,
            cache_max_mb: 8,
            stmts_per_10s: 200,
            conns_per_token: 4,
            handles_cap: DEFAULT_MAX_ENTRIES,
            session_life_s: 3_600,
            who_may_write: WritePolicy::Any,
            write_claim: "can_write".to_string(),
            secret_columns: vec!["password".to_string(), "password_hash".to_string(), "user_pass".to_string(), "user_activation_key".to_string(), "session_tokens".to_string(), "pass_hash".to_string(), "api_key".to_string(), "secret".to_string()],
            tls: TlsMode::VerifySystem,
            backend_timeout_s: 10,
            pool_max: super::places::MOST,
            audit_max_mb: 16,
            browser: BrowserAccess::Read,
            browser_text: false,
            only_our_writes: false,
            set: BTreeSet::new(),
        }
    }
}

impl RelayConfig {
    /// Serializes this configuration to TOML compatible with `azlin_sdt::tomlite`: what the site is, and what its owner has set.
    #[must_use]
    pub fn to_toml(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("site = {}\n", toml_string(&self.site)));
        out.push_str(&format!("alias = {}\n", toml_string(&self.alias)));
        out.push_str(&format!("engine = {}\n", toml_string(self.engine.word())));
        out.push_str(&format!("mode = {}\n", toml_string(self.mode.word())));
        out.push_str(&format!("secret_name = {}\n", toml_string(&self.secret_name)));
        if let Some(address) = &self.address {
            out.push_str(&format!("address = {}\n", toml_string(address)));
        }
        if let Some(tok) = &self.token_secret_name {
            out.push_str(&format!("token_secret_name = {}\n", toml_string(tok)));
        }
        let usual = RelayConfig::default();
        for (name, value) in &OWNERS {
            let text = value(self);
            if self.set.contains(name) || text != value(&usual) {
                out.push_str(&format!("{name} = {text}\n"));
            }
        }
        // The last one, for a file without it is refused: a file that was cut has none, and what the owner had set is not taken for never said.
        out.push_str(&format!("who_may_write = {}\n", toml_string(self.who_may_write.word())));
        out
    }

    /// Parses `config.toml` text into a [`RelayConfig`].
    ///
    /// # Errors
    ///
    /// Returns a readable sentence on syntax or value errors.
    pub fn from_toml(text: &str) -> Result<RelayConfig, String> {
        let table = tomlite::parse(text).map_err(|e| format!("config.toml line {}: {}", e.line, e.what))?;
        // `bind` writes them always. An empty or cut file is damaged: with the defaults in their place the app of the site would be taken
        // for one that does not use this database, and the name of its password would not be known.
        if let Some(missing) = ["engine", "mode", "secret_name", "who_may_write"].iter().find(|key| get_str(&table, key).is_none()) {
            return Err(format!("config.toml has no {missing}: the file is damaged or cut off"));
        }
        let mut cfg = RelayConfig { set: OWNERS.iter().map(|(name, _)| *name).filter(|name| table.get(name).is_some()).collect(), ..RelayConfig::default() };
        if let Some(s) = get_str(&table, "site") {
            cfg.site = s.to_string();
        }
        if let Some(s) = get_str(&table, "alias") {
            cfg.alias = s.to_string();
        }
        if let Some(s) = get_str(&table, "engine") {
            cfg.engine = BackendKind::from_word(s).ok_or_else(|| format!("unknown relay engine {s:?}"))?;
        }
        if let Some(s) = get_str(&table, "mode") {
            cfg.mode = RelayMode::from_word(s).ok_or_else(|| format!("unknown relay mode {s:?}"))?;
        }
        if let Some(s) = get_str(&table, "secret_name") {
            if !valid_secret_name(s) {
                return Err(format!("invalid secret_name {s:?}"));
            }
            cfg.secret_name = s.to_string();
        }
        if let Some(s) = get_str(&table, "address") {
            DbAddress::parse(cfg.engine, s).map_err(|error| error.to_string())?;
            cfg.address = Some(s.to_string());
        }
        if let Some(s) = get_str(&table, "browser") {
            cfg.browser = BrowserAccess::from_word(s).ok_or_else(|| format!("unknown browser access {s:?} (off, read or write)"))?;
        }
        if let Some(b) = get_bool(&table, "browser_text") {
            cfg.browser_text = b;
        }
        if let Some(b) = get_bool(&table, "only_our_writes") {
            cfg.only_our_writes = b;
        }
        if let Some(s) = get_str(&table, "token_secret_name") {
            if !valid_secret_name(s) {
                return Err(format!("invalid token_secret_name {s:?}"));
            }
            cfg.token_secret_name = Some(s.to_string());
        }
        if let Some(n) = get_u64(&table, "row_cap") {
            cfg.row_cap = (n as usize).clamp(1, HARD_ROW_CAP);
        }
        if let Some(n) = get_u64(&table, "max_running") {
            cfg.max_running = (n as usize).clamp(1, 256);
        }
        if let Some(n) = get_u64(&table, "max_read_queue") {
            cfg.max_read_queue = (n as usize).min(16_384);
        }
        if let Some(n) = get_u64(&table, "max_write_queue") {
            cfg.max_write_queue = (n as usize).min(4_096);
        }
        if let Some(n) = get_u64(&table, "queue_deadline_ms") {
            cfg.queue_deadline_ms = n.min(60_000);
        }
        if let Some(b) = get_bool(&table, "cache_enabled") {
            cfg.cache_enabled = b;
        }
        if let Some(n) = get_u64(&table, "cache_ttl_s") {
            cfg.cache_ttl_s = n.min(3_600);
        }
        if let Some(n) = get_u64(&table, "cache_max_mb") {
            cfg.cache_max_mb = (n as usize).min(256);
        }
        if let Some(n) = get_u64(&table, "stmts_per_10s") {
            cfg.stmts_per_10s = n.max(1);
        }
        if let Some(n) = get_u64(&table, "conns_per_token") {
            cfg.conns_per_token = (n as usize).clamp(1, 128);
        }
        if let Some(n) = get_u64(&table, "handles_cap") {
            cfg.handles_cap = (n as usize).clamp(1, HARD_MAX_ENTRIES);
        }
        if let Some(n) = get_u64(&table, "session_life_s") {
            cfg.session_life_s = n.clamp(1, 86_400);
        }
        if let Some(s) = get_str(&table, "who_may_write") {
            cfg.who_may_write = WritePolicy::from_word(s).ok_or_else(|| format!("unknown who_may_write {s:?}"))?;
        }
        if let Some(s) = get_str(&table, "write_claim") {
            cfg.write_claim = s.to_string();
        }
        if let Some(TomlValue::Arr(items)) = table.get("secret_columns") {
            cfg.secret_columns = items
                .iter()
                .filter_map(|v| match v {
                    TomlValue::Str(s) => Some(s.clone()),
                    _ => None,
                })
                .collect();
        }
        if let Some(s) = get_str(&table, "tls") {
            cfg.tls = TlsMode::parse(s).map_err(|e| e.to_string())?;
        }
        if let Some(n) = get_u64(&table, "backend_timeout_s") {
            cfg.backend_timeout_s = n.clamp(1, 120);
        }
        if let Some(n) = get_u64(&table, "pool_max") {
            cfg.pool_max = (n as usize).clamp(1, 64);
        }
        if let Some(n) = get_u64(&table, "audit_max_mb") {
            cfg.audit_max_mb = n.clamp(1, 1024);
        }
        Ok(cfg)
    }
}

fn get_str<'a>(table: &'a Table, key: &str) -> Option<&'a str> {
    match table.get(key) {
        Some(TomlValue::Str(s)) => Some(s.as_str()),
        _ => None,
    }
}

fn get_u64(table: &Table, key: &str) -> Option<u64> {
    match table.get(key) {
        Some(TomlValue::Int(n)) if *n >= 0 => Some(*n as u64),
        _ => None,
    }
}

fn get_bool(table: &Table, key: &str) -> Option<bool> {
    match table.get(key) {
        Some(TomlValue::Bool(b)) => Some(*b),
        _ => None,
    }
}

/// Validates a secret name (prevents path traversal and control characters).
#[must_use]
pub fn valid_secret_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Path helper: `sites/<host>/relay`.
#[must_use]
pub fn relay_dir_for(proxy_root: &Path, host: &str) -> PathBuf {
    proxy_root.join("sites").join(host).join("relay")
}

/// Validates `host` and `name`, then atomically writes `bytes` with mode `0600` under `secrets_dir/<host>/<name>`.
///
/// # Errors
///
/// Returns a [`Failure`] for invalid host/secret name, oversized secret, or disk error.
pub fn secret_write(secrets_dir: &Path, host: &str, name: &str, bytes: &[u8]) -> Result<PathBuf, Failure> {
    if !crate::store::valid_site_name(host) {
        return Err(Failure::usage(format!("{host:?} is not a valid site host name")));
    }
    if !valid_secret_name(name) {
        return Err(Failure::usage(format!("{name:?} is not a valid secret name (1..64 ASCII letters, digits, _ or -)")));
    }
    if bytes.len() as u64 > MAX_SECRET_BYTES {
        return Err(Failure::usage(format!("secret {name} exceeds {MAX_SECRET_BYTES} bytes")));
    }
    perm::make_private_dir(secrets_dir)?;
    let site_dir = secrets_dir.join(host);
    perm::make_private_dir(&site_dir)?;
    let target = site_dir.join(name);
    perm::write_file(&target, bytes, 0o600, true)?;
    Ok(target)
}

/// Reads a private mode-0600 secret file after validating `host`, `name`, and file permissions.
///
/// # Errors
///
/// Returns a [`Failure`] if names are invalid, permissions are too open, or the file cannot be read.
pub fn secret_read(secrets_dir: &Path, host: &str, name: &str) -> Result<Vec<u8>, Failure> {
    if !crate::store::valid_site_name(host) {
        return Err(Failure::usage(format!("{host:?} is not a valid site host name")));
    }
    if !valid_secret_name(name) {
        return Err(Failure::usage(format!("{name:?} is not a valid secret name")));
    }
    let path = secrets_dir.join(host).join(name);
    perm::check_private(&path, "secret files must be private (mode 0600)")?;
    perm::read_capped(&path, MAX_SECRET_BYTES)
}

/// Saves `config.toml` atomically with mode `0600`.
///
/// # Errors
///
/// Returns a readable sentence on I/O failure.
pub fn save_config(relay_dir: &Path, cfg: &RelayConfig) -> Result<(), String> {
    perm::make_private_dir(relay_dir).map_err(|f| f.message)?;
    perm::write_file(&relay_dir.join("config.toml"), cfg.to_toml().as_bytes(), 0o600, true).map_err(|f| f.message)
}

/// Loads `config.toml` from `relay_dir`.
///
/// # Errors
///
/// Returns a readable sentence if missing, unreadable, or invalid.
pub fn load_config(relay_dir: &Path) -> Result<RelayConfig, String> {
    let path = relay_dir.join("config.toml");
    let bytes = perm::read_capped(&path, MAX_STORE_FILE_BYTES).map_err(|f| f.message)?;
    let text = std::str::from_utf8(&bytes).map_err(|_| format!("{}: not valid UTF-8", path.display()))?;
    RelayConfig::from_toml(text)
}

/// Loads deny-listed statement IDs from `disabled.txt`. Only a file that is not there means that nothing is disabled.
///
/// # Errors
///
/// Returns a readable sentence for a file that cannot be read: a statement that was disabled must not run because of it.
pub fn load_disabled(relay_dir: &Path) -> Result<BTreeSet<String>, String> {
    let path = relay_dir.join("disabled.txt");
    match std::fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        Err(error) => return Err(format!("{}: {error}", path.display())),
        Ok(_) => {}
    }
    let bytes = perm::read_capped(&path, MAX_STORE_FILE_BYTES).map_err(|failure| failure.message)?;
    let text = std::str::from_utf8(&bytes).map_err(|_| format!("{} is not text", path.display()))?;
    Ok(text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#')).map(str::to_string).collect())
}

/// Saves deny-listed statement IDs atomically to `disabled.txt` (mode `0600`).
///
/// # Errors
///
/// Returns a readable sentence on I/O failure.
pub fn save_disabled(relay_dir: &Path, ids: &BTreeSet<String>) -> Result<(), String> {
    perm::make_private_dir(relay_dir).map_err(|f| f.message)?;
    let mut text = String::new();
    for id in ids {
        text.push_str(id);
        text.push('\n');
    }
    perm::write_file(&relay_dir.join("disabled.txt"), text.as_bytes(), 0o600, true).map_err(|f| f.message)
}

/// Adds a statement ID to `disabled.txt`.
///
/// # Errors
///
/// Returns a readable sentence if the ID is empty/invalid or disk write fails.
pub fn disable_statement(relay_dir: &Path, id: &str) -> Result<(), String> {
    let trimmed = id.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err("statement id must be non-empty without control characters".to_string());
    }
    let mut ids = load_disabled(relay_dir)?;
    ids.insert(trimmed.to_string());
    save_disabled(relay_dir, &ids)
}

/// Removes a statement ID from `disabled.txt`. Returns whether it was present.
///
/// # Errors
///
/// Returns a readable sentence on disk write failure.
pub fn enable_statement(relay_dir: &Path, id: &str) -> Result<bool, String> {
    let mut ids = load_disabled(relay_dir)?;
    let removed = ids.remove(id.trim());
    if removed {
        save_disabled(relay_dir, &ids)?;
    }
    Ok(removed)
}

/// The name of the file that holds both halves of the approved statements.
static PAIR_FILE: &str = "statements.json";

/// The dialect in which the texts of an engine are read.
#[must_use]
pub fn dialect_of(engine: BackendKind) -> Dialect {
    match engine {
        BackendKind::LibSql => Dialect::SQLITE,
        BackendKind::MySql | BackendKind::Mock => Dialect::default(),
    }
}

/// The manifest and the templates of `relay_dir`; `None` when nothing was approved yet.
fn read_pair(relay_dir: &Path, name: &str) -> Result<Option<(String, String)>, String> {
    let read = |file: &str| -> Result<Option<String>, String> {
        let path = relay_dir.join(file);
        if !path.exists() {
            return Ok(None);
        }
        let bytes = perm::read_capped(&path, 2 * MAX_STORE_FILE_BYTES).map_err(|f| f.message)?;
        String::from_utf8(bytes).map(Some).map_err(|_| format!("{file} is not valid UTF-8"))
    };
    if let Some(text) = read(name)? {
        let value: Json = serde_json::from_str(&text).map_err(|_| format!("{name} is damaged"))?;
        return match (value["manifest"].as_str(), value["text"].as_str()) {
            (Some(manifest), Some(text)) => Ok(Some((manifest.to_string(), text.to_string()))),
            _ => Err(format!("{name} is damaged")),
        };
    }
    Ok(read("statements.toml")?.zip(read("statements.text.toml")?))
}

/// Writes the approved statements when every one of them can run, and leaves the ones before in place otherwise: both halves are read as the
/// relay of the site reads them. The pair before is kept.
///
/// # Errors
///
/// Returns a readable sentence that names each statement which cannot run, or says what failed on the disk.
pub fn push_statements(relay_dir: &Path, manifest_bytes: &[u8], text_store_bytes: &[u8]) -> Result<usize, String> {
    push_keeping(relay_dir, manifest_bytes, text_store_bytes, &HashSet::new()).map(|(count, _)| count)
}

/// [`push_statements`] that keeps the statements of `keep` (handles) which the new list does not have: a version that is still on the server
/// asks for them until the next one is live, and after a rollback. Returns how many statements there are, and how many of them were kept.
///
/// # Errors
///
/// As [`push_statements`].
pub fn push_keeping(relay_dir: &Path, manifest_bytes: &[u8], text_store_bytes: &[u8], keep: &HashSet<String>) -> Result<(usize, usize), String> {
    let mut manifest = std::str::from_utf8(manifest_bytes).map_err(|_| "statements.toml is not valid UTF-8".to_string())?.to_string();
    let mut text = std::str::from_utf8(text_store_bytes).map_err(|_| "statements.text.toml is not valid UTF-8".to_string())?.to_string();
    let config = load_config(relay_dir).ok();
    let engine = config.as_ref().map(|cfg| cfg.engine);
    let mut entries = parse_entries(&manifest, &text, engine)?;
    let before = read_pair(relay_dir, PAIR_FILE).ok().flatten();
    let mut kept = 0;
    if let Some((old_manifest, old_text)) = before.as_ref().filter(|(old, _)| dialect_word(old) == dialect_word(&manifest)) {
        let (old, _) = sort_entries(old_manifest, old_text, engine)?;
        let old: Vec<Entry> = old.into_iter().filter(|old| keep.contains(&old.handle) && !entries.iter().any(|new| new.handle == old.handle || new.id == old.id)).collect();
        let handles: HashSet<&str> = old.iter().map(|old| old.handle.as_str()).collect();
        let is_kept = |row: &Table| get_str(row, "handle").is_some_and(|handle| handles.contains(handle));
        manifest.push_str(&rows_of(old_manifest, &is_kept));
        text.push_str(&rows_of(old_text, &is_kept));
        kept = old.len();
        entries.extend(old);
    }
    let (list, left_out) = list_of(entries, false, config.map_or(DEFAULT_MAX_ENTRIES, |cfg| cfg.handles_cap));
    none_left_out(&left_out)?;
    perm::make_private_dir(relay_dir).map_err(|f| f.message)?;
    if let Some((old_manifest, old_text)) = before {
        let old = json!({ "manifest": old_manifest, "text": old_text }).to_string();
        perm::write_file(&relay_dir.join(format!("{PAIR_FILE}.old")), old.as_bytes(), 0o600, true).map_err(|f| f.message)?;
    }
    perm::write_file(&relay_dir.join(PAIR_FILE), json!({ "manifest": manifest, "text": text }).to_string().as_bytes(), 0o600, true).map_err(|f| f.message)?;
    for first_form in ["statements.toml", "statements.text.toml"] {
        let _ = std::fs::remove_file(relay_dir.join(first_form));
    }
    Ok((list.len(), kept))
}

/// The database a list says it was made for.
fn dialect_word(manifest: &str) -> String {
    tomlite::parse(manifest).ok().and_then(|table| get_str(&table, "dialect").map(str::to_string)).unwrap_or_else(|| "mysql".to_string())
}

/// The `[[stmt]]` rows of a list, or of its texts, that `keep` wants, as they are written.
fn rows_of(text: &str, keep: &dyn Fn(&Table) -> bool) -> String {
    let mut rows: Vec<String> = Vec::new();
    for line in text.lines() {
        if line.trim_start().starts_with("[[stmt]]") {
            rows.push(String::new());
        }
        if let Some(row) = rows.last_mut() {
            row.push_str(line);
            row.push('\n');
        }
    }
    let wanted = |row: &str| match tomlite::parse(row).ok().as_ref().and_then(|table| table.get("stmt")) {
        Some(TomlValue::Arr(rows)) => matches!(rows.first(), Some(TomlValue::Table(row)) if keep(row)),
        _ => false,
    };
    rows.iter().filter(|row| wanted(row)).map(|row| format!("\n{}\n", row.trim_end())).collect()
}

/// A statement of a list that does not run, and why. The others of the list do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftOut {
    pub handle: String,
    pub name: String,
    pub why: String,
}

/// The statements of a list that can run, and the ones that cannot.
pub type Sorted = (Vec<Entry>, Vec<LeftOut>);

/// One sentence for the statements that are left out, when there are any.
fn none_left_out(left_out: &[LeftOut]) -> Result<(), String> {
    const NAMED: usize = 8;
    if left_out.is_empty() {
        return Ok(());
    }
    let mut lines: Vec<String> = left_out.iter().take(NAMED).map(|one| format!("the statement {} ({}) {}", if one.name.is_empty() { "without a name" } else { &one.name }, one.handle, one.why)).collect();
    if left_out.len() > NAMED {
        lines.push(format!("and {} more", left_out.len() - NAMED));
    }
    Err(lines.join("; "))
}

/// The approved entries of a site and the ones that cannot run. The pair before (`statements.json.old`) is for a person: it may hold a
/// statement that was taken away, so it never takes the place of a damaged one by itself.
///
/// # Errors
///
/// Returns a readable sentence when the list cannot be read.
pub fn load_sorted(relay_dir: &Path) -> Result<Sorted, String> {
    let engine = load_config(relay_dir).ok().map(|cfg| cfg.engine);
    let pair = read_pair(relay_dir, PAIR_FILE).map_err(|why| format!("{why}: push the statements again (azproxy relay push-statements)"))?;
    pair.map_or_else(|| Ok(Sorted::default()), |(manifest, text)| sort_entries(&manifest, &text, engine))
}

/// The approved entries of a site that can run ([`load_sorted`]).
///
/// # Errors
///
/// As [`load_sorted`].
pub fn load_entries(relay_dir: &Path) -> Result<Vec<Entry>, String> {
    load_sorted(relay_dir).map(|(entries, _)| entries)
}

/// Puts entries into an [`Allowlist`]; the ones it does not take (a text or a handle that is there already, more than the site may have)
/// are left out.
fn list_of(entries: Vec<Entry>, allow_text: bool, max_entries: usize) -> (Allowlist, Vec<LeftOut>) {
    let mut list = Allowlist::new(allow_text, max_entries);
    let mut left_out = Vec::new();
    for entry in entries {
        let (handle, name) = (entry.handle.clone(), entry.name.clone());
        if let Err(why) = list.insert(entry) {
            left_out.push(LeftOut { handle, name, why: format!("is not taken: {why}") });
        }
    }
    (list, left_out)
}

/// Loads the approved statements that can run and `disabled.txt` into an [`Allowlist`], and names the ones that cannot.
///
/// # Errors
///
/// Returns a readable sentence if a file cannot be read at all.
pub fn load_allowlist(relay_dir: &Path, allow_text: bool, max_entries: usize) -> Result<(Allowlist, Vec<LeftOut>), String> {
    let disabled = load_disabled(relay_dir)?;
    let (entries, mut left_out) = load_sorted(relay_dir)?;
    let (mut list, more) = list_of(entries, allow_text, max_entries);
    left_out.extend(more);
    for id in disabled {
        list.disable(&id);
    }
    Ok((list, left_out))
}

/// [`sort_entries`] for a list of which every statement has to run.
///
/// # Errors
///
/// As [`sort_entries`], and a sentence that names each statement which cannot run.
pub fn parse_entries(manifest: &str, text_store: &str, engine: Option<BackendKind>) -> Result<Vec<Entry>, String> {
    let (entries, left_out) = sort_entries(manifest, text_store, engine)?;
    none_left_out(&left_out).map(|()| entries)
}

/// One row of the text store: the digest, the template and the values that are written in it.
struct Stored {
    id: String,
    template: String,
    /// [`Rule::Fixed`] and [`Rule::FixedList`].
    fixed: BTreeMap<usize, Rule>,
    one_of: BTreeMap<usize, Vec<SqlValue>>,
    gives: Option<String>,
}

/// Joins `statements.toml` (manifest) and `statements.text.toml` (templates) into verified [`Entry`] items. A statement that is damaged, or
/// that no visitor may run, is left out by itself and never takes the others with it. `engine` is the one of the site; without it the
/// list says how its texts are read.
///
/// # Errors
///
/// Returns a readable sentence if a file is no TOML, or for texts that were read for another database than the one of the site.
pub fn sort_entries(manifest_toml_str: &str, text_store_toml_str: &str, engine: Option<BackendKind>) -> Result<Sorted, String> {
    let manifest = tomlite::parse(manifest_toml_str).map_err(|e| format!("statements.toml line {}: {}", e.line, e.what))?;
    let store = tomlite::parse(text_store_toml_str).map_err(|e| format!("statements.text.toml line {}: {}", e.line, e.what))?;
    let sqlite = match get_str(&manifest, "dialect") {
        None | Some("mysql") => false,
        Some("sqlite") => true,
        Some(other) => return Err(format!("statements.toml: unknown dialect {other:?}")),
    };
    let rows = |table: &Table| match table.get("stmt") {
        Some(TomlValue::Arr(rows)) => rows.clone(),
        _ => Vec::new(),
    };
    let (listed, texts) = (rows(&manifest), rows(&store));
    // The same text is two statements in two databases: what is a comment or a name in one is part of the statement in the other.
    if let Some(engine) = engine.filter(|engine| !listed.is_empty() && sqlite != (*engine == BackendKind::LibSql)) {
        let said = if sqlite { "libsql" } else { "mysql" };
        return Err(format!("the statements were made for {said} and the database of the site is {}: make them again with --engine {}", engine.word(), engine.word()));
    }
    let dialect = dialect_of(if sqlite { BackendKind::LibSql } else { BackendKind::MySql });
    let mut templates: BTreeMap<String, Result<Stored, String>> = BTreeMap::new();
    for row in &texts {
        let TomlValue::Table(row) = row else { continue };
        let Some(handle) = get_str(row, "handle") else { continue };
        let stored = if templates.contains_key(handle) { Err("has two texts".to_string()) } else { stored_of(row) };
        templates.insert(handle.to_string(), stored);
    }
    let (mut out, mut left_out) = (Vec::new(), Vec::new());
    for row in &listed {
        let TomlValue::Table(row) = row else {
            left_out.push(LeftOut { handle: "-".to_string(), name: String::new(), why: "is no table".to_string() });
            continue;
        };
        let (handle, name) = (get_str(row, "handle").unwrap_or("-").to_string(), get_str(row, "name").unwrap_or("").to_string());
        let entry = match templates.get(&handle) {
            Some(Ok(stored)) => entry_of(row, &handle, stored, dialect),
            Some(Err(why)) => Err(why.clone()),
            None => Err("has no text in statements.text.toml".to_string()),
        };
        match entry {
            Ok(entry) => out.push(entry),
            Err(why) => left_out.push(LeftOut { handle, name, why }),
        }
    }
    Ok((out, left_out))
}

/// The numbers of slots, from 1, before the `=` of an inline table; one that is named twice or is no number is an error.
fn by_slot<T>(table: &Table, what: &str, read: impl Fn(usize, &TomlValue) -> Result<T, String>) -> Result<BTreeMap<usize, T>, String> {
    let mut out = BTreeMap::new();
    for entry in &table.entries {
        let slot = entry.key.parse::<usize>().ok().filter(|slot| *slot > 0).ok_or_else(|| format!("has a {what} for {:?}, which is no number of a value", entry.key))?;
        if out.insert(slot, read(slot, &entry.value)?).is_some() {
            return Err(format!("has two of {what} for the value {slot}"));
        }
    }
    Ok(out)
}

fn stored_of(row: &Table) -> Result<Stored, String> {
    let id = get_str(row, "id").ok_or("has no id in statements.text.toml")?.to_string();
    let template = get_str(row, "template").ok_or("has no template in statements.text.toml")?.to_string();
    if statement_id(&template) != id {
        return Err("does not have the digest of its text".to_string());
    }
    let fixed = match row.get("fixed") {
        None => BTreeMap::new(),
        Some(TomlValue::Table(table)) => by_slot(table, "fixed", |slot, value| match value {
            TomlValue::Arr(all) => values_of(slot, all).map(Rule::FixedList),
            one => value_of(slot, one).map(Rule::Fixed),
        })?,
        Some(_) => return Err("has fixed values that are no table".to_string()),
    };
    let one_of = match row.get("one_of") {
        None => BTreeMap::new(),
        Some(TomlValue::Table(table)) => by_slot(table, "one_of", |slot, value| match value {
            TomlValue::Arr(all) => values_of(slot, all),
            _ => Err(format!("has a one_of {slot} that is no list")),
        })?,
        Some(_) => return Err("has a one_of that is no table".to_string()),
    };
    let gives = match row.get("gives") {
        None => None,
        Some(TomlValue::Str(source)) => Some(source.clone()),
        Some(_) => return Err("has rules for its rows that are no text".to_string()),
    };
    Ok(Stored { id, template, fixed, one_of, gives })
}

/// A value of a slot, as `text_store_toml` writes it.
fn value_of(slot: usize, value: &TomlValue) -> Result<SqlValue, String> {
    Ok(match value {
        TomlValue::Int(n) => SqlValue::Int(*n),
        TomlValue::Str(s) => SqlValue::Bytes(s.as_bytes().to_vec()),
        TomlValue::Table(named) => match (get_str(named, "number"), get_str(named, "hex")) {
            (Some(number), None) => SqlValue::Number(number.to_string()),
            (None, Some(digits)) => SqlValue::Bytes(unhex_bytes(digits).ok_or_else(|| format!("has a fixed value {slot} that is no hexadecimal text"))?),
            _ => return Err(format!("has a fixed value {slot} that is not understood")),
        },
        _ => return Err(format!("has a fixed value {slot} that is not understood")),
    })
}

fn values_of(slot: usize, all: &[TomlValue]) -> Result<Vec<SqlValue>, String> {
    if all.is_empty() {
        return Err(format!("has an empty list for the value {slot}"));
    }
    all.iter().map(|one| value_of(slot, one)).collect()
}

/// One statement of the manifest with its stored text, when it is what it says and may run.
fn entry_of(row: &Table, handle: &str, stored: &Stored, dialect: Dialect) -> Result<Entry, String> {
    let kind = match get_str(row, "kind") {
        Some("read") => Kind::Read,
        Some("write") => Kind::Write,
        Some("session") => Kind::Session,
        Some(other) => return Err(format!("has the unknown kind {other:?}")),
        None => return Err("has no kind".to_string()),
    };
    if get_str(row, "id").is_some_and(|id| id != stored.id) {
        return Err("has another id than its text".to_string());
    }
    let binds = match row.get("bind") {
        None => BTreeMap::new(),
        Some(TomlValue::Table(table)) => by_slot(table, "bind", |slot, value| {
            let TomlValue::Str(spec) = value else { return Err(format!("has a bind {slot} that is no text")) };
            let claim = |prefix: &str| spec.strip_prefix(prefix).filter(|claim| !claim.is_empty()).map(str::to_string);
            claim("set:").map(Rule::Set).or_else(|| claim("check:").map(Rule::Check)).ok_or_else(|| format!("has a bind {slot} that is neither set:CLAIM nor check:CLAIM"))
        })?,
        Some(_) => return Err("has a bind that is no table".to_string()),
    };
    // What the rules read has to be what the database gets. A stored text that is not in the form of the normalizer (a comment in it, a
    // value) can say one thing to the rules and another to the database.
    let normalized = normalize(&stored.template, dialect, NormLimits::default()).map_err(|why| format!("cannot be read: {why}"))?;
    if normalized.template != stored.template {
        return Err("has a text that is not in the form of an approved one: approve it again".to_string());
    }
    let known = Kind::guess(&stored.template);
    if kind == Kind::Read && known != Kind::Read {
        return Err(format!("is called a read and its text is a {}", known.word()));
    }
    if let Some((_, what)) = hard_rule(&stored.template) {
        return Err(format!("is one that no visitor may run: {what}"));
    }
    if stored.gives.is_some() && known != Kind::Read {
        return Err("has rules for its rows and is no read".to_string());
    }
    let gives = stored.gives.as_ref().map(|source| Gives::read(source, &stored.template, dialect)).transpose()?.map(Arc::new);
    if let Some(what) = if gives.is_some() { private_with_rules(&stored.template) } else { private(&stored.template) } {
        return Err(format!("is one that no visitor may run: {what}"));
    }
    let slots = normalized.slots.len();
    // A rule for a value that is not there was meant for another one, which the client would then choose.
    if let Some(slot) = binds.keys().chain(stored.fixed.keys()).chain(stored.one_of.keys()).find(|slot| **slot > slots) {
        return Err(format!("has a rule for the value {slot}, and its text has {slots}"));
    }
    if let Some(slot) = binds.keys().find(|slot| stored.fixed.contains_key(*slot) || stored.one_of.contains_key(*slot)).or_else(|| stored.one_of.keys().find(|slot| stored.fixed.contains_key(*slot))) {
        return Err(format!("has two rules for the value {slot}"));
    }
    let lists = lists(&stored.template);
    let rule_of = |slot: usize| {
        let is_list = lists.get(slot - 1) == Some(&true);
        let rule = match (binds.get(&slot).or_else(|| stored.fixed.get(&slot)), stored.one_of.get(&slot)) {
            (Some(rule), _) => rule.clone(),
            (None, Some(values)) if is_list => Rule::ListOf(values.clone()),
            (None, Some(values)) => Rule::OneOf(values.clone()),
            (None, None) if is_list => Rule::List,
            (None, None) => Rule::Client,
        };
        match rule {
            Rule::FixedList(_) | Rule::List | Rule::ListOf(_) if !is_list => Err(format!("has a list for the value {slot}, and its text takes one value there")),
            Rule::Fixed(_) | Rule::Set(_) | Rule::Check(_) if is_list => Err(format!("has one value for the list {slot}")),
            rule => Ok(rule),
        }
    };
    let rules = (1..=slots).map(rule_of).collect::<Result<Vec<Rule>, String>>()?;
    let entry = Entry {
        id: stored.id.clone(),
        handle: handle.to_string(),
        name: get_str(row, "name").unwrap_or("").to_string(),
        alias: get_str(row, "alias").unwrap_or("main").to_string(),
        kind,
        template: stored.template.clone(),
        rules,
        gives,
        origin: get_str(row, "origin").unwrap_or("manifest").to_string(),
    };
    if get_u64(row, "params").is_some_and(|params| params != entry.call_arity() as u64) {
        return Err(format!("says it takes {} values, and it takes {}", get_u64(row, "params").unwrap_or(0), entry.call_arity()));
    }
    Ok(entry)
}

fn unhex_bytes(digits: &str) -> Option<Vec<u8>> {
    let bytes = digits.as_bytes();
    if bytes.len() % 2 != 0 || !bytes.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    bytes.chunks_exact(2).map(|pair| std::str::from_utf8(pair).ok().and_then(|pair| u8::from_str_radix(pair, 16).ok())).collect()
}

/// The two halves of `entries` as [`push_statements`] and [`parse_entries`] read them.
#[must_use]
pub fn halves_of(entries: &[Entry], engine: BackendKind) -> (String, String) {
    let mut manifest = manifest_toml(entries, false);
    if engine == BackendKind::LibSql {
        manifest = manifest.replacen("version = 1\n", "version = 1\ndialect = \"sqlite\"\n", 1);
    }
    (manifest, text_store_toml(entries))
}

/// Approves one new statement and writes the list with it.
///
/// # Errors
///
/// Returns a readable sentence if the SQL cannot be normalized, is one that no visitor may run, is there already, or disk write fails.
pub fn approve_statement(relay_dir: &Path, sql: &str, name: &str, alias: &str, engine: BackendKind, site_key: &[u8]) -> Result<Entry, String> {
    let (mut entries, left_out) = load_sorted(relay_dir)?;
    // The list is written new: one that is left out would be gone.
    none_left_out(&left_out)?;
    let norm = normalize(sql, dialect_of(engine), NormLimits::default()).map_err(|e| e.to_string())?;
    let entry = Entry::from_source(&norm, name, alias, "approved", site_key)?;
    if entries.iter().any(|e| e.id == entry.id) {
        return Err(format!("statement is already approved (handle {})", entry.handle));
    }
    entries.push(entry.clone());
    let (manifest, text) = halves_of(&entries, engine);
    // What is written has to read back as it was: a value that does not is refused here and not at the next start.
    if parse_entries(&manifest, &text, Some(engine))? != entries {
        return Err("the statement has a value that cannot be kept as it is".to_string());
    }
    push_statements(relay_dir, manifest.as_bytes(), text.as_bytes())?;
    Ok(entry)
}

/// The handles that a manifest names; nothing for a text that is none.
#[must_use]
pub fn handles_in(manifest: &str) -> Vec<String> {
    let Ok(table) = tomlite::parse(manifest) else { return Vec::new() };
    let Some(TomlValue::Arr(rows)) = table.get("stmt") else { return Vec::new() };
    rows.iter().filter_map(|row| match row {
        TomlValue::Table(row) => get_str(row, "handle").map(str::to_string),
        _ => None,
    }).collect()
}

/// The names of the secrets that a configuration reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SecretsNamed {
    pub names: Vec<String>,
    /// The file is damaged and names a secret that cannot be read: there may be one that is not in `names`.
    pub unsure: bool,
}

/// The names of the secrets that the configuration of `relay_dir` reads; none without one. A damaged file is read line by line, so that a
/// secret is not left behind, or handed out, because another line of the file is wrong.
#[must_use]
pub fn secrets_named(relay_dir: &Path) -> SecretsNamed {
    if fs_missing(&relay_dir.join("config.toml")) {
        return SecretsNamed::default();
    }
    if let Ok(cfg) = load_config(relay_dir) {
        let (names, others): (Vec<String>, Vec<String>) = std::iter::once(cfg.secret_name).chain(cfg.token_secret_name).partition(|name| valid_secret_name(name));
        return SecretsNamed { names, unsure: !others.is_empty() };
    }
    let Ok(bytes) = perm::read_capped(&relay_dir.join("config.toml"), MAX_STORE_FILE_BYTES) else { return SecretsNamed { names: Vec::new(), unsure: true } };
    let text = String::from_utf8_lossy(&bytes);
    let mut found = SecretsNamed::default();
    let mut said = false;
    for (key, value) in text.lines().filter_map(|line| line.split_once('=')).filter(|(key, _)| matches!(key.trim().trim_matches(['"', '\'']), "secret_name" | "token_secret_name")) {
        said |= key.contains("secret_name") && !key.contains("token");
        let value = value.trim();
        let name = match value.chars().next() {
            Some(quote @ ('"' | '\'')) => value[1..].split(quote).next().unwrap_or(""),
            _ => value.split('#').next().unwrap_or("").trim(),
        };
        if valid_secret_name(name) {
            found.names.push(name.to_string());
        } else {
            found.unsure = true;
        }
    }
    if !said {
        found.names.push(RelayConfig::default().secret_name);
        found.unsure = true;
    }
    found
}

/// Whether there is no file at `path`. A folder that cannot be entered, or any other failure, does not say so.
#[must_use]
pub fn fs_missing(path: &Path) -> bool {
    matches!(std::fs::symlink_metadata(path), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
}

/// The name of the database in the address of a configuration.
#[must_use]
pub fn database_of(relay_dir: &Path) -> Option<String> {
    let cfg = load_config(relay_dir).ok()?;
    DbAddress::parse(cfg.engine, cfg.address.as_deref()?).ok().map(|address| address.database)
}

/// Approves one statement in the folder of a site: `statements.toml` and `statements.text.toml` beside its `azproxy.json`. The rows that cannot run
/// stay as they are written, for these files are the only copy of their SQL, and are named.
///
/// # Errors
///
/// As [`approve_statement`].
pub fn add_to_folder(folder: &Path, sql: &str, name: &str, engine: BackendKind, site_key: &[u8]) -> Result<(Entry, Vec<LeftOut>), String> {
    let norm = normalize(sql.trim(), dialect_of(engine), NormLimits::default()).map_err(|e| e.to_string())?;
    let entry = Entry::from_source(&norm, name, "main", "added", site_key)?;
    let left_out = add_entries_to_folder(folder, std::slice::from_ref(&entry), engine)?;
    Ok((entry, left_out))
}

/// [`add_to_folder`] for statements that are made already; all of them or none.
///
/// # Errors
///
/// As [`approve_statement`].
pub fn add_entries_to_folder(folder: &Path, new: &[Entry], engine: BackendKind) -> Result<Vec<LeftOut>, String> {
    let (list, texts) = (folder.join(azlin_sdt::statements::FILE), folder.join(azlin_sdt::statements::TEXT_FILE));
    let read = |path: &Path| std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()));
    let (old_manifest, old_text) = if list.exists() || texts.exists() { (read(&list)?, read(&texts)?) } else { (String::new(), String::new()) };
    let (mut entries, mut left_out) = if old_manifest.is_empty() { Sorted::default() } else { sort_entries(&old_manifest, &old_text, Some(engine))? };
    let is_named_again = |name: &str| new.iter().any(|entry| entry.name == name);
    // The same name again is a new text for it.
    let mut gone: HashSet<String> = entries.iter().map(|one| one.handle.clone()).chain(left_out.iter().filter(|one| is_named_again(&one.name)).map(|one| one.handle.clone())).collect();
    gone.extend(new.iter().map(|entry| entry.handle.clone()));
    left_out.retain(|one| !gone.contains(&one.handle));
    entries.retain(|one| !is_named_again(&one.name));
    for entry in new {
        if entries.iter().any(|one| one.id == entry.id) {
            return Err(format!("the statement is there already (handle {})", entry.handle));
        }
        entries.push(entry.clone());
    }
    let (mut manifest, mut text) = halves_of(&entries, engine);
    if parse_entries(&manifest, &text, Some(engine))? != entries {
        return Err("a statement has a value that cannot be kept as it is".to_string());
    }
    let stays = |row: &Table| !get_str(row, "handle").is_some_and(|handle| gone.contains(handle));
    manifest.push_str(&rows_of(&old_manifest, &stays));
    text.push_str(&rows_of(&old_text, &stays));
    perm::write_file(&texts, text.as_bytes(), 0o600, true).map_err(|f| f.message)?;
    perm::write_file(&list, manifest.as_bytes(), 0o644, true).map_err(|f| f.message)?;
    Ok(left_out)
}

/// Safe metadata view of one statement (never contains raw SQL template text).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatementSummary {
    /// Empty for one that is left out.
    pub id: String,
    pub handle: String,
    pub name: String,
    pub alias: String,
    pub kind: String,
    pub params: usize,
    pub disabled: bool,
    /// Why it cannot run, for one that is left out.
    pub left_out: Option<String>,
}

/// Lists approved statements (metadata only, never SQL templates) for CLI / AzWorkspace, the ones that cannot run at the end.
///
/// # Errors
///
/// Returns a readable sentence if the stored files are corrupt.
pub fn list_statements(relay_dir: &Path) -> Result<Vec<StatementSummary>, String> {
    let most = load_config(relay_dir).map_or(HARD_MAX_ENTRIES, |cfg| cfg.handles_cap);
    let (list, left_out) = load_allowlist(relay_dir, false, most)?;
    let disabled = load_disabled(relay_dir)?;
    let mut rows: Vec<StatementSummary> = list
        .entries()
        .iter()
        .map(|entry| StatementSummary {
            id: entry.id.clone(),
            handle: entry.handle.clone(),
            name: entry.name.clone(),
            alias: entry.alias.clone(),
            kind: entry.kind.word().to_string(),
            params: entry.call_arity(),
            disabled: disabled.contains(&entry.id),
            left_out: None,
        })
        .collect();
    rows.extend(left_out.into_iter().map(|one| StatementSummary { handle: one.handle, name: one.name, left_out: Some(one.why), ..StatementSummary::default() }));
    Ok(rows)
}

/// Returns a redacted JSON summary of a site's relay configuration and statement counts (no secrets or SQL text).
#[must_use]
pub fn relay_config_summary(relay_dir: &Path) -> Json {
    let cfg = match load_config(relay_dir) {
        Ok(cfg) => cfg,
        Err(_) => return json!({ "configured": false }),
    };
    let statements = list_statements(relay_dir).unwrap_or_default();
    let disabled_count = statements.iter().filter(|s| s.disabled).count();
    json!({
        "configured": true,
        "site": cfg.site,
        "alias": cfg.alias,
        "engine": cfg.engine.word(),
        "mode": cfg.mode.word(),
        "secret_name": cfg.secret_name,
        "has_token_secret": cfg.token_secret_name.is_some(),
        "row_cap": cfg.row_cap,
        "max_running": cfg.max_running,
        "max_read_queue": cfg.max_read_queue,
        "max_write_queue": cfg.max_write_queue,
        "cache_enabled": cfg.cache_enabled,
        "cache_ttl_s": cfg.cache_ttl_s,
        "cache_max_mb": cfg.cache_max_mb,
        "stmts_per_10s": cfg.stmts_per_10s,
        "conns_per_token": cfg.conns_per_token,
        "handles_cap": cfg.handles_cap,
        "session_life_s": cfg.session_life_s,
        "who_may_write": cfg.who_may_write.word(),
        "tls": cfg.tls.word(),
        "statements_total": statements.len(),
        "statements_disabled": disabled_count,
    })
}

/// The list of statements in the package of a version, as text; empty for one that cannot be read, `None` for a package without one.
pub(crate) fn list_in(site: &crate::site::Site) -> Option<String> {
    let file = site.get("_azl/statements.toml")?;
    let mut text = String::new();
    let read = site.open(file).and_then(|file| std::io::Read::read_to_string(&mut std::io::Read::take(file, 1024 * 1024), &mut text));
    Some(if read.is_ok() { text } else { String::new() })
}

/// A secret of the proxy itself for a site, made once and kept, so that an app that runs goes on when the proxy starts again.
pub(crate) fn made_secret(root: &Path, host: &str, name: &str) -> Result<Zeroizing<String>, String> {
    let secrets = root.join("secrets");
    if secrets.join(host).join(name).is_file() {
        let bytes = Zeroizing::new(secret_read(&secrets, host, name).map_err(|failure| failure.message)?);
        if let Some(text) = std::str::from_utf8(&bytes).ok().map(str::trim).filter(|text| text.len() >= 32) {
            return Ok(Zeroizing::new(text.to_string()));
        }
    }
    let fresh = Zeroizing::new(crate::random::hex_token(&mut azul_crypto::rng::OsRng, 32).map_err(|failure| failure.message)?);
    secret_write(&secrets, host, name, fresh.as_bytes()).map_err(|failure| failure.message)?;
    Ok(fresh)
}

//! On-disk persistence for a site's SQL relay under `sites/<host>/relay/` (mode `0700` dir, `0600` files)
//! and atomic secret file writes under `secrets/<host>/<name>` (mode `0600`).
//!
//! - `config.toml`: engine, mode (`handles` | `text`), limits, burst/cache settings, secret names, secret columns, write policy, TLS mode.
//! - `statements.toml`: handle-only manifest (`with_ids = false`, zero SQL text).
//! - `statements.text.toml`: SQL templates by id (server-side only; never packaged into `.sdt`).
//! - `disabled.txt`: deny-listed statement IDs (one per line).
//! - `audit.jsonl`: append-only hash-chained audit log.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use azdrive_cli::tools::{
    exit::Failure,
    perm,
};
use azlin_sdt::tomlite::{self, Table, Value as TomlValue};
use serde_json::{json, Value as Json};

use crate::sqlgate::{
    allowlist::{handle_of, manifest_toml, statement_id, text_store_toml, toml_string, Allowlist, Entry, Kind, Rule, DEFAULT_MAX_ENTRIES, HARD_MAX_ENTRIES},
    normalize::{normalize, Dialect, Limits as NormLimits, Value as SqlValue},
};

use super::backend::{BackendKind, TlsMode, DEFAULT_ROW_CAP, HARD_ROW_CAP};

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

/// Per-site relay configuration persisted at `sites/<host>/relay/config.toml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayConfig {
    pub site: String,
    pub alias: String,
    pub engine: BackendKind,
    pub mode: RelayMode,
    /// Name of the mode-0600 secret file holding the DB URL (never the URL itself).
    pub secret_name: String,
    /// Optional name of the mode-0600 secret file holding a separate bearer token (libSQL).
    pub token_secret_name: Option<String>,
    pub row_cap: usize,
    pub max_running: usize,
    pub max_read_queue: usize,
    pub max_write_queue: usize,
    pub queue_deadline_ms: u64,
    pub cache_enabled: bool,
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
    pub pool_max: usize,
    pub audit_max_mb: u64,
}

impl Default for RelayConfig {
    fn default() -> RelayConfig {
        RelayConfig {
            site: String::new(),
            alias: "main".to_string(),
            engine: BackendKind::LibSql,
            mode: RelayMode::Handles,
            secret_name: "DB_URL".to_string(),
            token_secret_name: None,
            row_cap: DEFAULT_ROW_CAP,
            max_running: 8,
            max_read_queue: 256,
            max_write_queue: 64,
            queue_deadline_ms: 5_000,
            cache_enabled: true,
            cache_ttl_s: 10,
            cache_max_mb: 8,
            stmts_per_10s: 200,
            conns_per_token: 4,
            handles_cap: DEFAULT_MAX_ENTRIES,
            session_life_s: 3_600,
            who_may_write: WritePolicy::Any,
            write_claim: "can_write".to_string(),
            secret_columns: vec!["password".to_string(), "password_hash".to_string(), "pass_hash".to_string(), "api_key".to_string(), "secret".to_string()],
            tls: TlsMode::VerifySystem,
            backend_timeout_s: 10,
            pool_max: 8,
            audit_max_mb: 16,
        }
    }
}

impl RelayConfig {
    /// Serializes this configuration to TOML compatible with `azlin_sdt::tomlite`.
    #[must_use]
    pub fn to_toml(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("site = {}\n", toml_string(&self.site)));
        out.push_str(&format!("alias = {}\n", toml_string(&self.alias)));
        out.push_str(&format!("engine = {}\n", toml_string(self.engine.word())));
        out.push_str(&format!("mode = {}\n", toml_string(self.mode.word())));
        out.push_str(&format!("secret_name = {}\n", toml_string(&self.secret_name)));
        if let Some(tok) = &self.token_secret_name {
            out.push_str(&format!("token_secret_name = {}\n", toml_string(tok)));
        }
        out.push_str(&format!("row_cap = {}\n", self.row_cap.clamp(1, HARD_ROW_CAP)));
        out.push_str(&format!("max_running = {}\n", self.max_running.clamp(1, 256)));
        out.push_str(&format!("max_read_queue = {}\n", self.max_read_queue.min(16_384)));
        out.push_str(&format!("max_write_queue = {}\n", self.max_write_queue.min(4_096)));
        out.push_str(&format!("queue_deadline_ms = {}\n", self.queue_deadline_ms.min(60_000)));
        out.push_str(&format!("cache_enabled = {}\n", self.cache_enabled));
        out.push_str(&format!("cache_ttl_s = {}\n", self.cache_ttl_s.min(3_600)));
        out.push_str(&format!("cache_max_mb = {}\n", self.cache_max_mb.min(256)));
        out.push_str(&format!("stmts_per_10s = {}\n", self.stmts_per_10s.max(1)));
        out.push_str(&format!("conns_per_token = {}\n", self.conns_per_token.clamp(1, 128)));
        out.push_str(&format!("handles_cap = {}\n", self.handles_cap.clamp(1, HARD_MAX_ENTRIES)));
        out.push_str(&format!("session_life_s = {}\n", self.session_life_s.clamp(1, 86_400)));
        out.push_str(&format!("who_may_write = {}\n", toml_string(self.who_may_write.word())));
        out.push_str(&format!("write_claim = {}\n", toml_string(&self.write_claim)));
        let cols: Vec<String> = self.secret_columns.iter().map(|c| toml_string(c)).collect();
        out.push_str(&format!("secret_columns = [{}]\n", cols.join(", ")));
        out.push_str(&format!("tls = {}\n", toml_string(&self.tls.word())));
        out.push_str(&format!("backend_timeout_s = {}\n", self.backend_timeout_s.clamp(1, 120)));
        out.push_str(&format!("pool_max = {}\n", self.pool_max.clamp(1, 64)));
        out.push_str(&format!("audit_max_mb = {}\n", self.audit_max_mb.clamp(1, 1024)));
        out
    }

    /// Parses `config.toml` text into a [`RelayConfig`].
    ///
    /// # Errors
    ///
    /// Returns a readable sentence on syntax or value errors.
    pub fn from_toml(text: &str) -> Result<RelayConfig, String> {
        let table = tomlite::parse(text).map_err(|e| format!("config.toml line {}: {}", e.line, e.what))?;
        let mut cfg = RelayConfig::default();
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

/// Loads deny-listed statement IDs from `disabled.txt`.
#[must_use]
pub fn load_disabled(relay_dir: &Path) -> BTreeSet<String> {
    let path = relay_dir.join("disabled.txt");
    let Ok(bytes) = perm::read_capped(&path, MAX_STORE_FILE_BYTES) else {
        return BTreeSet::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect()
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
    let mut ids = load_disabled(relay_dir);
    ids.insert(trimmed.to_string());
    save_disabled(relay_dir, &ids)
}

/// Removes a statement ID from `disabled.txt`. Returns whether it was present.
///
/// # Errors
///
/// Returns a readable sentence on disk write failure.
pub fn enable_statement(relay_dir: &Path, id: &str) -> Result<bool, String> {
    let mut ids = load_disabled(relay_dir);
    let removed = ids.remove(id.trim());
    if removed {
        save_disabled(relay_dir, &ids)?;
    }
    Ok(removed)
}

/// Writes `statements.toml` and `statements.text.toml` atomically (mode `0600`) after validating both parse cleanly.
///
/// # Errors
///
/// Returns a readable sentence if validation or disk write fails.
pub fn push_statements(relay_dir: &Path, manifest_bytes: &[u8], text_store_bytes: &[u8]) -> Result<usize, String> {
    let manifest_str = std::str::from_utf8(manifest_bytes).map_err(|_| "statements.toml is not valid UTF-8".to_string())?;
    let text_str = std::str::from_utf8(text_store_bytes).map_err(|_| "statements.text.toml is not valid UTF-8".to_string())?;
    let entries = parse_entries(manifest_str, text_str)?;
    let count = entries.len();
    perm::make_private_dir(relay_dir).map_err(|f| f.message)?;
    perm::write_file(&relay_dir.join("statements.toml"), manifest_bytes, 0o600, true).map_err(|f| f.message)?;
    perm::write_file(&relay_dir.join("statements.text.toml"), text_store_bytes, 0o600, true).map_err(|f| f.message)?;
    Ok(count)
}

/// Loads `statements.toml`, `statements.text.toml`, and `disabled.txt` into an [`Allowlist`].
///
/// # Errors
///
/// Returns a readable sentence if files are corrupt or digest verification fails.
pub fn load_allowlist(relay_dir: &Path, allow_text: bool, max_entries: usize) -> Result<Allowlist, String> {
    let mut list = Allowlist::new(allow_text, max_entries);
    let manifest_path = relay_dir.join("statements.toml");
    let text_path = relay_dir.join("statements.text.toml");
    if !manifest_path.exists() || !text_path.exists() {
        return Ok(list);
    }
    let manifest_bytes = perm::read_capped(&manifest_path, MAX_STORE_FILE_BYTES).map_err(|f| f.message)?;
    let text_bytes = perm::read_capped(&text_path, MAX_STORE_FILE_BYTES).map_err(|f| f.message)?;
    let manifest_str = std::str::from_utf8(&manifest_bytes).map_err(|_| "statements.toml is not valid UTF-8".to_string())?;
    let text_str = std::str::from_utf8(&text_bytes).map_err(|_| "statements.text.toml is not valid UTF-8".to_string())?;
    let entries = parse_entries(manifest_str, text_str)?;
    for entry in entries {
        list.insert(entry)?;
    }
    for id in load_disabled(relay_dir) {
        list.disable(&id);
    }
    Ok(list)
}

/// Joins `statements.toml` (manifest) and `statements.text.toml` (templates) into verified [`Entry`] items.
///
/// # Errors
///
/// Returns a readable sentence if TOML syntax is invalid, a handle has no template, or an id digest mismatches.
pub fn parse_entries(manifest_toml_str: &str, text_store_toml_str: &str) -> Result<Vec<Entry>, String> {
    let manifest = tomlite::parse(manifest_toml_str).map_err(|e| format!("statements.toml line {}: {}", e.line, e.what))?;
    let store = tomlite::parse(text_store_toml_str).map_err(|e| format!("statements.text.toml line {}: {}", e.line, e.what))?;
    let mut templates: BTreeMap<String, (String, String, BTreeMap<usize, SqlValue>)> = BTreeMap::new();
    if let Some(TomlValue::Arr(rows)) = store.get("stmt") {
        for row in rows {
            let TomlValue::Table(t) = row else { continue };
            let id = get_str(t, "id").ok_or("statements.text.toml entry is missing id")?.to_string();
            let handle = get_str(t, "handle").ok_or("statements.text.toml entry is missing handle")?.to_string();
            let template = get_str(t, "template").ok_or("statements.text.toml entry is missing template")?.to_string();
            if statement_id(&template) != id {
                return Err(format!("statement digest mismatch for handle {handle}"));
            }
            let mut fixed = BTreeMap::new();
            if let Some(TomlValue::Table(ft)) = t.get("fixed") {
                for entry in &ft.entries {
                    let slot_1 = entry.key.parse::<usize>().map_err(|_| format!("invalid fixed slot {:?}", entry.key))?;
                    let value = match &entry.value {
                        TomlValue::Int(n) => SqlValue::Int(*n),
                        TomlValue::Str(s) => SqlValue::Bytes(s.as_bytes().to_vec()),
                        _ => return Err(format!("unsupported fixed value type for slot {slot_1}")),
                    };
                    fixed.insert(slot_1, value);
                }
            }
            templates.insert(handle, (id, template, fixed));
        }
    }
    let mut out = Vec::new();
    if let Some(TomlValue::Arr(rows)) = manifest.get("stmt") {
        for row in rows {
            let TomlValue::Table(t) = row else { continue };
            let handle = get_str(t, "handle").ok_or("statements.toml entry is missing handle")?.to_string();
            let name = get_str(t, "name").unwrap_or("").to_string();
            let alias = get_str(t, "alias").unwrap_or("main").to_string();
            let kind = match get_str(t, "kind") {
                Some("read") => Kind::Read,
                Some("write") => Kind::Write,
                Some("session") => Kind::Session,
                Some(other) => return Err(format!("unknown statement kind {other:?}")),
                None => Kind::Read,
            };
            let origin = get_str(t, "origin").unwrap_or("manifest").to_string();
            let (id, template, fixed) = templates
                .get(&handle)
                .ok_or_else(|| format!("statement handle {handle} has no template in statements.text.toml"))?
                .clone();
            if let Some(manifest_id) = get_str(t, "id") {
                if manifest_id != id {
                    return Err(format!("statement id mismatch for handle {handle}"));
                }
            }
            let mut binds: BTreeMap<usize, Rule> = BTreeMap::new();
            if let Some(TomlValue::Table(bt)) = t.get("bind") {
                for entry in &bt.entries {
                    let slot_1 = entry.key.parse::<usize>().map_err(|_| format!("invalid bind slot {:?}", entry.key))?;
                    let TomlValue::Str(spec) = &entry.value else {
                        return Err(format!("bind rule for slot {slot_1} must be a string"));
                    };
                    let rule = if let Some(claim) = spec.strip_prefix("set:") {
                        Rule::Set(claim.to_string())
                    } else if let Some(claim) = spec.strip_prefix("check:") {
                        Rule::Check(claim.to_string())
                    } else {
                        return Err(format!("bind rule for slot {slot_1} must start with set: or check:"));
                    };
                    binds.insert(slot_1, rule);
                }
            }
            let norm = normalize(&template, Dialect::default(), NormLimits::default()).map_err(|e| format!("stored template for {handle} cannot be normalized: {e}"))?;
            let mut rules = Vec::with_capacity(norm.slots.len());
            for slot_idx in 0..norm.slots.len() {
                let slot_1 = slot_idx + 1;
                if let Some(rule) = binds.get(&slot_1) {
                    rules.push(rule.clone());
                } else if let Some(value) = fixed.get(&slot_1) {
                    rules.push(Rule::Fixed(value.clone()));
                } else {
                    rules.push(Rule::Client);
                }
            }
            out.push(Entry { id, handle, name, alias, kind, template, rules, origin });
        }
    }
    Ok(out)
}

/// Approves and appends one new statement into `statements.toml` and `statements.text.toml`.
///
/// # Errors
///
/// Returns a readable sentence if the SQL cannot be normalized, is duplicated, or disk write fails.
pub fn approve_statement(relay_dir: &Path, sql: &str, name: &str, alias: &str, site_key: &[u8]) -> Result<Entry, String> {
    let manifest_path = relay_dir.join("statements.toml");
    let text_path = relay_dir.join("statements.text.toml");
    let mut entries = if manifest_path.exists() && text_path.exists() {
        let m = perm::read_capped(&manifest_path, MAX_STORE_FILE_BYTES).map_err(|f| f.message)?;
        let t = perm::read_capped(&text_path, MAX_STORE_FILE_BYTES).map_err(|f| f.message)?;
        let m_str = std::str::from_utf8(&m).map_err(|_| "statements.toml is not valid UTF-8".to_string())?;
        let t_str = std::str::from_utf8(&t).map_err(|_| "statements.text.toml is not valid UTF-8".to_string())?;
        parse_entries(m_str, t_str)?
    } else {
        Vec::new()
    };
    let norm = normalize(sql, Dialect::default(), NormLimits::default()).map_err(|e| e.to_string())?;
    let entry = Entry::from_source(&norm, name, alias, "approved", site_key)?;
    if entries.iter().any(|e| e.id == entry.id) {
        return Err(format!("statement is already approved (handle {})", entry.handle));
    }
    // Re-check handle uniqueness just in case.
    let _ = handle_of(site_key, &entry.id)?;
    entries.push(entry.clone());
    let manifest = manifest_toml(&entries, false);
    let text_store = text_store_toml(&entries);
    perm::make_private_dir(relay_dir).map_err(|f| f.message)?;
    perm::write_file(&manifest_path, manifest.as_bytes(), 0o600, true).map_err(|f| f.message)?;
    perm::write_file(&text_path, text_store.as_bytes(), 0o600, true).map_err(|f| f.message)?;
    Ok(entry)
}

/// Safe metadata view of one statement (never contains raw SQL template text).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatementSummary {
    pub id: String,
    pub handle: String,
    pub name: String,
    pub alias: String,
    pub kind: String,
    pub params: usize,
    pub disabled: bool,
}

/// Lists approved statements (metadata only, never SQL templates) for CLI / AzWorkspace.
///
/// # Errors
///
/// Returns a readable sentence if the stored files are corrupt.
pub fn list_statements(relay_dir: &Path) -> Result<Vec<StatementSummary>, String> {
    let list = load_allowlist(relay_dir, false, HARD_MAX_ENTRIES)?;
    let disabled = load_disabled(relay_dir);
    Ok(list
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
        })
        .collect())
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

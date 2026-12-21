//! Backend trait, configuration, value types, URL parsing, and bounded connection pool for the SQL relay.
//!
//! No secret, password, token, or raw SQL text is ever formatted into [`RelayError`] or `Debug` output.

use std::{
    collections::VecDeque,
    fmt,
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, PoisonError},
    time::{Duration, Instant},
};

use serde_json::{json, Value as Json};
use zeroize::Zeroizing;

use crate::sqlgate::normalize::Value as SqlValue;

/// Default maximum rows returned by one statement.
pub const DEFAULT_ROW_CAP: usize = 1_000;
/// Hard ceiling on rows returned by one statement.
pub const HARD_ROW_CAP: usize = 100_000;
/// Default maximum concurrent backend connections in a [`DbPool`].
pub const DEFAULT_POOL_MAX: usize = 8;
/// Default backend I/O timeout.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

/// Which database wire engine a relay alias talks to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackendKind {
    LibSql,
    MySql,
    Mock,
}

impl BackendKind {
    /// Canonical lowercase name.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            BackendKind::LibSql => "libsql",
            BackendKind::MySql => "mysql",
            BackendKind::Mock => "mock",
        }
    }

    /// Parses a backend kind word (case-insensitive).
    #[must_use]
    pub fn from_word(word: &str) -> Option<BackendKind> {
        match word.trim().to_ascii_lowercase().as_str() {
            "libsql" | "turso" | "hrana" => Some(BackendKind::LibSql),
            "mysql" | "mariadb" => Some(BackendKind::MySql),
            "mock" => Some(BackendKind::Mock),
            _ => None,
        }
    }
}

/// TLS verification mode for database connections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TlsMode {
    /// Plaintext TCP (intended for loopback/local test servers only).
    Disabled,
    /// Require TLS with system root certificates (fail closed if none are found).
    VerifySystem,
    /// Require TLS verifying the server certificate against the given CA PEM file.
    VerifyCa(PathBuf),
}

impl Default for TlsMode {
    fn default() -> TlsMode {
        TlsMode::VerifySystem
    }
}

impl TlsMode {
    /// Canonical text for config files.
    #[must_use]
    pub fn word(&self) -> String {
        match self {
            TlsMode::Disabled => "disabled".to_string(),
            TlsMode::VerifySystem => "verify-system".to_string(),
            TlsMode::VerifyCa(path) => format!("verify-ca:{}", path.display()),
        }
    }

    /// Parses a TLS mode word from config.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::BadConfig`] for an unknown mode or empty CA path.
    pub fn parse(word: &str) -> Result<TlsMode, RelayError> {
        let trimmed = word.trim();
        match trimmed.to_ascii_lowercase().as_str() {
            "disabled" | "off" | "none" => Ok(TlsMode::Disabled),
            "required" | "verify-system" | "verify_full" | "verify-full" | "verify_identity" | "system" => Ok(TlsMode::VerifySystem),
            _ => {
                if let Some(path) = trimmed.strip_prefix("verify-ca:").or_else(|| trimmed.strip_prefix("verify_ca:")) {
                    if path.trim().is_empty() {
                        return Err(RelayError::BadConfig("verify-ca requires a CA certificate path".to_string()));
                    }
                    Ok(TlsMode::VerifyCa(PathBuf::from(path.trim())))
                } else {
                    Err(RelayError::BadConfig("tls mode must be disabled, verify-system, or verify-ca:PATH".to_string()))
                }
            }
        }
    }
}

/// One typed parameter or result cell value.
#[derive(Clone, Debug, PartialEq)]
pub enum BindValue {
    Null,
    Int(i64),
    Float(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl BindValue {
    /// Converts a literal value extracted by `sqlgate::normalize` into a [`BindValue`].
    #[must_use]
    pub fn from_sqlgate_value(value: &SqlValue) -> BindValue {
        match value {
            SqlValue::Int(n) => BindValue::Int(*n),
            SqlValue::Number(raw) => {
                if let Ok(i) = raw.parse::<i64>() {
                    BindValue::Int(i)
                } else if let Ok(f) = raw.parse::<f64>() {
                    BindValue::Float(f)
                } else {
                    BindValue::Text(raw.clone())
                }
            }
            SqlValue::Bytes(bytes) => match std::str::from_utf8(bytes) {
                Ok(text) => BindValue::Text(text.to_string()),
                Err(_) => BindValue::Blob(bytes.clone()),
            },
        }
    }

    /// Parses one JSON bind argument (`null`, bool, number, string, or `{"blob_b64":"..."}`).
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::BadRequest`] for unsupported JSON shapes or invalid base64.
    pub fn from_json(value: &Json) -> Result<BindValue, RelayError> {
        match value {
            Json::Null => Ok(BindValue::Null),
            Json::Bool(flag) => Ok(BindValue::Int(i64::from(*flag))),
            Json::Number(number) => {
                if let Some(i) = number.as_i64() {
                    Ok(BindValue::Int(i))
                } else if let Some(f) = number.as_f64() {
                    if !f.is_finite() {
                        return Err(RelayError::BadRequest("non-finite float argument is not allowed".to_string()));
                    }
                    Ok(BindValue::Float(f))
                } else {
                    Err(RelayError::BadRequest("numeric argument is out of range".to_string()))
                }
            }
            Json::String(text) => Ok(BindValue::Text(text.clone())),
            Json::Object(map) => {
                if let Some(b64) = map.get("blob_b64").and_then(Json::as_str) {
                    if map.len() != 1 {
                        return Err(RelayError::BadRequest("blob argument object may only contain blob_b64".to_string()));
                    }
                    let bytes = base64_decode(b64).map_err(|_| RelayError::BadRequest("blob_b64 is not valid base64".to_string()))?;
                    Ok(BindValue::Blob(bytes))
                } else {
                    Err(RelayError::BadRequest("object argument must be {\"blob_b64\": ...}".to_string()))
                }
            }
            Json::Array(_) => Err(RelayError::BadRequest("array argument is not supported".to_string())),
        }
    }

    /// Encodes this value for JSON relay responses.
    #[must_use]
    pub fn to_json(&self) -> Json {
        match self {
            BindValue::Null => Json::Null,
            BindValue::Int(n) => json!(n),
            BindValue::Float(f) => serde_json::Number::from_f64(*f).map_or(Json::Null, Json::Number),
            BindValue::Text(text) => Json::String(text.clone()),
            BindValue::Blob(bytes) => json!({ "blob_b64": base64_encode(bytes) }),
        }
    }

    /// Type-tagged byte encoding used for deterministic result cache keys.
    #[must_use]
    pub fn cache_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            BindValue::Null => out.push(0),
            BindValue::Int(n) => {
                out.push(1);
                out.extend_from_slice(&n.to_le_bytes());
            }
            BindValue::Float(f) => {
                out.push(2);
                let bits = if *f == 0.0 { 0u64 } else { f.to_bits() };
                out.extend_from_slice(&bits.to_le_bytes());
            }
            BindValue::Text(text) => {
                out.push(3);
                out.extend_from_slice(text.as_bytes());
            }
            BindValue::Blob(bytes) => {
                out.push(4);
                out.extend_from_slice(bytes);
            }
        }
        out
    }

    /// Checks whether this runtime bind argument equals a required `sqlgate::normalize::Value` claim.
    #[must_use]
    pub fn matches_sqlgate_value(&self, expected: &SqlValue) -> bool {
        match (self, expected) {
            (BindValue::Int(a), SqlValue::Int(b)) => a == b,
            (BindValue::Int(a), SqlValue::Number(raw)) => raw.parse::<i64>().is_ok_and(|b| *a == b),
            (BindValue::Float(a), SqlValue::Number(raw)) => raw.parse::<f64>().is_ok_and(|b| *a == b),
            (BindValue::Text(a), SqlValue::Bytes(b)) => a.as_bytes() == b.as_slice(),
            (BindValue::Blob(a), SqlValue::Bytes(b)) => a.as_slice() == b.as_slice(),
            _ => false,
        }
    }
}

/// Column metadata returned by a query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub sql_type: String,
}

/// Normalized result of executing one statement.
#[derive(Clone, Debug, PartialEq)]
pub struct QueryResult {
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<BindValue>>,
    pub affected: u64,
    pub last_insert_id: Option<u64>,
    pub truncated: bool,
}

impl QueryResult {
    /// Result for a write/command that returned no rows.
    #[must_use]
    pub fn empty_ok(affected: u64, last_insert_id: Option<u64>) -> QueryResult {
        QueryResult { columns: Vec::new(), rows: Vec::new(), affected, last_insert_id, truncated: false }
    }

    /// Enforces the per-statement row cap.
    pub fn apply_row_cap(&mut self, cap: usize) {
        let cap = cap.min(HARD_ROW_CAP);
        if self.rows.len() > cap {
            self.rows.truncate(cap);
            self.truncated = true;
        }
    }

    /// Removes any column whose name matches `secret_columns` (case-insensitive) from both metadata and rows.
    pub fn strip_secret_columns(&mut self, secret_columns: &[String]) {
        if secret_columns.is_empty() || self.columns.is_empty() {
            return;
        }
        let keep: Vec<bool> = self
            .columns
            .iter()
            .map(|col| !secret_columns.iter().any(|secret| col.name.eq_ignore_ascii_case(secret)))
            .collect();
        if keep.iter().all(|k| *k) {
            return;
        }
        let mut idx = 0;
        self.columns.retain(|_| {
            let k = keep[idx];
            idx += 1;
            k
        });
        for row in &mut self.rows {
            let mut cidx = 0;
            row.retain(|_| {
                let k = keep.get(cidx).copied().unwrap_or(false);
                cidx += 1;
                k
            });
        }
    }

    /// Encodes the result as JSON for `/_azl/sql` and the Unix socket protocol.
    #[must_use]
    pub fn to_json(&self, cached: bool) -> Json {
        let columns: Vec<Json> = self.columns.iter().map(|col| json!({ "name": col.name, "type": col.sql_type })).collect();
        let rows: Vec<Json> = self.rows.iter().map(|row| Json::Array(row.iter().map(BindValue::to_json).collect())).collect();
        let mut obj = json!({
            "columns": columns,
            "rows": rows,
            "affected": self.affected,
        });
        if let Some(id) = self.last_insert_id {
            obj["last_insert_id"] = json!(id);
        }
        if self.truncated {
            obj["truncated"] = json!(true);
        }
        if cached {
            obj["cached"] = json!(true);
        }
        obj
    }

    /// Decodes a JSON response previously produced by [`QueryResult::to_json`] (used by the result cache).
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::Backend`] if the cached JSON is malformed.
    pub fn from_json(value: &Json) -> Result<QueryResult, RelayError> {
        let obj = value.as_object().ok_or_else(|| RelayError::Backend("cached result is not an object".to_string()))?;
        let mut columns = Vec::new();
        if let Some(cols) = obj.get("columns").and_then(Json::as_array) {
            for col in cols {
                let name = col.get("name").and_then(Json::as_str).unwrap_or("").to_string();
                let sql_type = col.get("type").and_then(Json::as_str).unwrap_or("").to_string();
                columns.push(Column { name, sql_type });
            }
        }
        let mut rows = Vec::new();
        if let Some(raw_rows) = obj.get("rows").and_then(Json::as_array) {
            for raw_row in raw_rows {
                let cells = raw_row.as_array().ok_or_else(|| RelayError::Backend("cached row is not an array".to_string()))?;
                let mut row = Vec::with_capacity(cells.len());
                for cell in cells {
                    row.push(BindValue::from_json(cell)?);
                }
                rows.push(row);
            }
        }
        let affected = obj.get("affected").and_then(Json::as_u64).unwrap_or(0);
        let last_insert_id = obj.get("last_insert_id").and_then(Json::as_u64);
        let truncated = obj.get("truncated").and_then(Json::as_bool).unwrap_or(false);
        Ok(QueryResult { columns, rows, affected, last_insert_id, truncated })
    }
}

/// Errors produced by the SQL relay and its backends.
/// Messages never contain secrets, auth tokens, passwords, or raw SQL text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RelayError {
    BadConfig(String),
    BadRequest(String),
    Denied { code: &'static str, message: String },
    RateLimited { retry_after_s: u64 },
    Busy { retry_after_s: u64 },
    Auth(String),
    Tls(String),
    Timeout(String),
    Io(String),
    Backend(String),
}

impl RelayError {
    /// HTTP status code matching this error.
    #[must_use]
    pub fn http_status(&self) -> u16 {
        match self {
            RelayError::BadRequest(_) => 400,
            RelayError::Denied { .. } | RelayError::Auth(_) => 403,
            RelayError::RateLimited { .. } => 429,
            RelayError::Busy { .. } => 503,
            RelayError::BadConfig(_) | RelayError::Tls(_) | RelayError::Timeout(_) | RelayError::Io(_) | RelayError::Backend(_) => 502,
        }
    }

    /// Stable reason code for audit and JSON error payloads.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            RelayError::BadConfig(_) => "AZ_BAD_CONFIG",
            RelayError::BadRequest(_) => "AZ_BAD_REQUEST",
            RelayError::Denied { code, .. } => code,
            RelayError::RateLimited { .. } => "AZ_RATE_LIMITED",
            RelayError::Busy { .. } => "AZ_BUSY",
            RelayError::Auth(_) => "AZ_BACKEND_AUTH",
            RelayError::Tls(_) => "AZ_BACKEND_TLS",
            RelayError::Timeout(_) => "AZ_BACKEND_TIMEOUT",
            RelayError::Io(_) => "AZ_BACKEND_IO",
            RelayError::Backend(_) => "AZ_BACKEND_ERROR",
        }
    }

    /// Optional `Retry-After` header value in seconds.
    #[must_use]
    pub fn retry_after_s(&self) -> Option<u64> {
        match self {
            RelayError::RateLimited { retry_after_s } | RelayError::Busy { retry_after_s } => Some((*retry_after_s).max(1)),
            _ => None,
        }
    }

    /// True if the underlying connection may be corrupted or dropped and should not be returned to the pool.
    #[must_use]
    pub fn is_connection_error(&self) -> bool {
        matches!(self, RelayError::Tls(_) | RelayError::Timeout(_) | RelayError::Io(_))
    }
}

impl fmt::Display for RelayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RelayError::BadConfig(msg) | RelayError::BadRequest(msg) | RelayError::Auth(msg) | RelayError::Tls(msg) | RelayError::Timeout(msg) | RelayError::Io(msg) | RelayError::Backend(msg) => f.write_str(msg),
            RelayError::Denied { code, message } => write!(f, "{code}: {message}"),
            RelayError::RateLimited { retry_after_s } => write!(f, "rate limited: retry after {retry_after_s}s"),
            RelayError::Busy { retry_after_s } => write!(f, "relay busy: retry after {retry_after_s}s"),
        }
    }
}

impl std::error::Error for RelayError {}

/// Parsed runtime backend configuration (built from a mode-0600 secret URL and optional token).
#[derive(Clone)]
pub enum BackendConfig {
    LibSql { url: String, auth_token: Option<Zeroizing<String>>, allow_private: bool, timeout: Duration },
    MySql { host: String, port: u16, user: String, password: Zeroizing<String>, database: Option<String>, tls: TlsMode, timeout: Duration },
    Mock,
}

impl fmt::Debug for BackendConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BackendConfig::LibSql { url, auth_token, allow_private, timeout } => f
                .debug_struct("LibSql")
                .field("url", &azul_storage::scrub::scrub_url(url))
                .field("has_token", &auth_token.is_some())
                .field("allow_private", allow_private)
                .field("timeout", timeout)
                .finish(),
            BackendConfig::MySql { host, port, user, database, tls, timeout, .. } => f
                .debug_struct("MySql")
                .field("host", host)
                .field("port", port)
                .field("user", user)
                .field("password", &"<hidden>")
                .field("database", database)
                .field("tls", tls)
                .field("timeout", timeout)
                .finish(),
            BackendConfig::Mock => f.write_str("Mock"),
        }
    }
}

impl BackendConfig {
    #[must_use]
    pub fn kind(&self) -> BackendKind {
        match self {
            BackendConfig::LibSql { .. } => BackendKind::LibSql,
            BackendConfig::MySql { .. } => BackendKind::MySql,
            BackendConfig::Mock => BackendKind::Mock,
        }
    }
}

/// Checks whether a host refers to loopback (`localhost`, `127.x.x.x`, `::1`).
#[must_use]
pub fn is_loopback_host(host: &str) -> bool {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if bare.eq_ignore_ascii_case("localhost") {
        return true;
    }
    bare.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn percent_decode(input: &str) -> Result<String, RelayError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(RelayError::BadConfig("truncated percent-escape in backend URL".to_string()));
            }
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            match (hi, lo) {
                (Some(h), Some(l)) => {
                    out.push((h * 16 + l) as u8);
                    i += 3;
                }
                _ => return Err(RelayError::BadConfig("invalid percent-escape in backend URL".to_string())),
            }
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| RelayError::BadConfig("backend URL component is not valid UTF-8".to_string()))
}

fn split_host_port(authority: &str, default_port: Option<u16>) -> Result<(String, Option<u16>), RelayError> {
    if authority.is_empty() {
        return Err(RelayError::BadConfig("backend URL has an empty host".to_string()));
    }
    if let Some(rest) = authority.strip_prefix('[') {
        let (host, after) = rest.split_once(']').ok_or_else(|| RelayError::BadConfig("unclosed IPv6 host in backend URL".to_string()))?;
        if host.is_empty() {
            return Err(RelayError::BadConfig("empty IPv6 host in backend URL".to_string()));
        }
        let port = if after.is_empty() {
            default_port
        } else if let Some(p) = after.strip_prefix(':') {
            Some(p.parse::<u16>().map_err(|_| RelayError::BadConfig("invalid port in backend URL".to_string()))?)
        } else {
            return Err(RelayError::BadConfig("unexpected characters after IPv6 host in backend URL".to_string()));
        };
        return Ok((host.to_string(), port));
    }
    if let Some((host, port_str)) = authority.rsplit_once(':') {
        if host.is_empty() {
            return Err(RelayError::BadConfig("backend URL has an empty host".to_string()));
        }
        let port = port_str.parse::<u16>().map_err(|_| RelayError::BadConfig("invalid port in backend URL".to_string()))?;
        Ok((host.to_string(), Some(port)))
    } else {
        Ok((authority.to_string(), default_port))
    }
}

/// Parses a runtime backend URL read from a mode-0600 secret file.
///
/// Supported schemes:
/// - `libsql://host[:port][/path]`, `https://host[:port][/path]`, `http://host[:port][/path]` (loopback or explicit `TlsMode::Disabled`)
/// - `mysql://user[:password]@host[:port][/database][?ssl-mode=...&ssl-ca=...]`
/// - `mock://local`
///
/// # Errors
///
/// Returns [`RelayError::BadConfig`] without echoing passwords, tokens, or the raw URL.
pub fn parse_backend_url(url: &str, auth_token: Option<Zeroizing<String>>, tls_override: Option<TlsMode>) -> Result<BackendConfig, RelayError> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(RelayError::BadConfig("backend URL is empty or contains control characters".to_string()));
    }
    let (scheme, rest) = trimmed.split_once("://").ok_or_else(|| RelayError::BadConfig("backend URL is missing a scheme (libsql://, https://, mysql://)".to_string()))?;
    let scheme_lower = scheme.to_ascii_lowercase();
    match scheme_lower.as_str() {
        "mock" => Ok(BackendConfig::Mock),
        "libsql" | "https" | "http" => {
            if rest.contains('@') {
                return Err(RelayError::BadConfig("libSQL URL must not embed credentials; store the token in a separate secret".to_string()));
            }
            let (without_frag, _) = rest.split_once('#').unwrap_or((rest, ""));
            let (without_query, _) = without_frag.split_once('?').unwrap_or((without_frag, ""));
            let (authority, path) = match without_query.split_once('/') {
                Some((a, p)) => (a, p),
                None => (without_query, ""),
            };
            let (host, port) = split_host_port(authority, None)?;
            let is_plain_http = scheme_lower == "http";
            let loopback = is_loopback_host(&host);
            if is_plain_http && !loopback && tls_override != Some(TlsMode::Disabled) {
                return Err(RelayError::BadConfig("plain http:// libSQL URL is only allowed for loopback hosts unless TLS is explicitly disabled".to_string()));
            }
            let http_scheme = if is_plain_http { "http" } else { "https" };
            let formatted_host = if host.contains(':') { format!("[{host}]") } else { host };
            let authority_out = match port {
                Some(p) => format!("{formatted_host}:{p}"),
                None => formatted_host,
            };
            let clean_path = path.trim_matches('/');
            let clean_path = clean_path.strip_suffix("v2/pipeline").map(|p| p.trim_end_matches('/')).unwrap_or(clean_path);
            let normalized = if clean_path.is_empty() {
                format!("{http_scheme}://{authority_out}")
            } else {
                format!("{http_scheme}://{authority_out}/{clean_path}")
            };
            let allow_private = loopback || tls_override == Some(TlsMode::Disabled);
            Ok(BackendConfig::LibSql { url: normalized, auth_token, allow_private, timeout: DEFAULT_TIMEOUT })
        }
        "mysql" => {
            let (without_frag, _) = rest.split_once('#').unwrap_or((rest, ""));
            let (before_query, query) = without_frag.split_once('?').unwrap_or((without_frag, ""));
            let (authority_all, raw_db) = match before_query.split_once('/') {
                Some((a, d)) => (a, d),
                None => (before_query, ""),
            };
            let (user_info, host_part) = authority_all.rsplit_once('@').ok_or_else(|| RelayError::BadConfig("mysql:// URL must include user@host".to_string()))?;
            let (raw_user, raw_pass) = match user_info.split_once(':') {
                Some((u, p)) => (u, p),
                None => (user_info, ""),
            };
            let user = percent_decode(raw_user)?;
            if user.is_empty() {
                return Err(RelayError::BadConfig("mysql:// URL has an empty user name".to_string()));
            }
            let password = Zeroizing::new(percent_decode(raw_pass)?);
            let (host, port) = split_host_port(host_part, Some(3306))?;
            let port = port.unwrap_or(3306);
            let database = if raw_db.is_empty() { None } else { Some(percent_decode(raw_db)?) };
            let mut url_ssl_mode: Option<String> = None;
            let mut url_ssl_ca: Option<PathBuf> = None;
            for pair in query.split('&').filter(|p| !p.is_empty()) {
                let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                match k.to_ascii_lowercase().as_str() {
                    "ssl-mode" | "sslmode" => url_ssl_mode = Some(percent_decode(v)?),
                    "ssl-ca" | "sslca" => {
                        let ca = percent_decode(v)?;
                        if !ca.is_empty() {
                            url_ssl_ca = Some(PathBuf::from(ca));
                        }
                    }
                    _ => {}
                }
            }
            let tls = if let Some(mode) = tls_override {
                mode
            } else if let Some(ca) = url_ssl_ca {
                TlsMode::VerifyCa(ca)
            } else if let Some(mode) = url_ssl_mode {
                TlsMode::parse(&mode)?
            } else {
                TlsMode::VerifySystem
            };
            Ok(BackendConfig::MySql { host, port, user, password, database, tls, timeout: DEFAULT_TIMEOUT })
        }
        _ => Err(RelayError::BadConfig("unsupported backend URL scheme (expected libsql://, https://, or mysql://)".to_string())),
    }
}

/// One database execution backend.
pub trait SqlBackend: Send + Sync {
    /// Engine kind.
    fn kind(&self) -> BackendKind;

    /// Lightweight health/connectivity check (`SELECT 1` or `COM_PING`).
    ///
    /// # Errors
    ///
    /// Returns a redacted [`RelayError`] if unreachable or authentication fails.
    fn check(&self) -> Result<(), RelayError>;

    /// Executes one parameterized statement with structured `args` (never string-interpolated).
    ///
    /// # Errors
    ///
    /// Returns a redacted [`RelayError`].
    fn execute(&self, sql: &str, args: &[BindValue], row_cap: usize) -> Result<QueryResult, RelayError>;
}

/// Factory creating a fresh connection/client for [`DbPool`].
pub type BackendFactory = Box<dyn Fn() -> Result<Box<dyn SqlBackend>, RelayError> + Send + Sync>;

struct PoolState {
    idle: VecDeque<Box<dyn SqlBackend>>,
    in_use: usize,
}

/// Bounded connection pool over any [`SqlBackend`] factory.
pub struct DbPool {
    kind: BackendKind,
    max_size: usize,
    acquire_timeout: Duration,
    factory: BackendFactory,
    state: Mutex<PoolState>,
    available: Condvar,
}

impl fmt::Debug for DbPool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        f.debug_struct("DbPool")
            .field("kind", &self.kind)
            .field("max_size", &self.max_size)
            .field("idle", &state.idle.len())
            .field("in_use", &state.in_use)
            .finish()
    }
}

struct Pooled<'a> {
    pool: &'a DbPool,
    conn: Option<Box<dyn SqlBackend>>,
    healthy: bool,
}

impl Drop for Pooled<'_> {
    fn drop(&mut self) {
        let mut state = self.pool.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.in_use = state.in_use.saturating_sub(1);
        if self.healthy {
            if let Some(conn) = self.conn.take() {
                state.idle.push_back(conn);
            }
        }
        drop(state);
        self.pool.available.notify_one();
    }
}

impl DbPool {
    /// Creates a new bounded pool (`max_size` clamped to `1..=64`).
    #[must_use]
    pub fn new(kind: BackendKind, max_size: usize, acquire_timeout: Duration, factory: BackendFactory) -> DbPool {
        DbPool {
            kind,
            max_size: max_size.clamp(1, 64),
            acquire_timeout,
            factory,
            state: Mutex::new(PoolState { idle: VecDeque::new(), in_use: 0 }),
            available: Condvar::new(),
        }
    }

    fn acquire(&self) -> Result<Pooled<'_>, RelayError> {
        let deadline = Instant::now() + self.acquire_timeout;
        loop {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(conn) = state.idle.pop_front() {
                state.in_use += 1;
                return Ok(Pooled { pool: self, conn: Some(conn), healthy: true });
            }
            if state.in_use < self.max_size {
                state.in_use += 1;
                drop(state);
                match (self.factory)() {
                    Ok(conn) => return Ok(Pooled { pool: self, conn: Some(conn), healthy: true }),
                    Err(err) => {
                        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                        st.in_use = st.in_use.saturating_sub(1);
                        drop(st);
                        self.available.notify_one();
                        return Err(err);
                    }
                }
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()) else {
                return Err(RelayError::Busy { retry_after_s: 1 });
            };
            let _ = self.available.wait_timeout(state, left).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

impl SqlBackend for DbPool {
    fn kind(&self) -> BackendKind {
        self.kind
    }

    fn check(&self) -> Result<(), RelayError> {
        let mut pooled = self.acquire()?;
        let res = pooled.conn.as_ref().ok_or_else(|| RelayError::Backend("empty pool slot".to_string()))?.check();
        if let Err(err) = &res {
            if err.is_connection_error() {
                pooled.healthy = false;
            }
        }
        res
    }

    fn execute(&self, sql: &str, args: &[BindValue], row_cap: usize) -> Result<QueryResult, RelayError> {
        let mut pooled = self.acquire()?;
        let res = pooled.conn.as_ref().ok_or_else(|| RelayError::Backend("empty pool slot".to_string()))?.execute(sql, args, row_cap);
        if let Err(err) = &res {
            if err.is_connection_error() {
                pooled.healthy = false;
            }
        }
        res
    }
}

/// Standard base64 encoder (RFC 4648 with `=` padding) for binary blobs.
#[must_use]
pub fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(chunk.get(1).copied().unwrap_or(0));
        let b2 = u32::from(chunk.get(2).copied().unwrap_or(0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(TABLE[((n >> 18) & 63) as usize]));
        out.push(char::from(TABLE[((n >> 12) & 63) as usize]));
        if chunk.len() > 1 {
            out.push(char::from(TABLE[((n >> 6) & 63) as usize]));
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(char::from(TABLE[(n & 63) as usize]));
        } else {
            out.push('=');
        }
    }
    out
}

/// Standard base64 decoder (RFC 4648). Rejects invalid alphabet bytes and malformed lengths.
///
/// # Errors
///
/// Returns `Err(())` for invalid base64 text.
pub fn base64_decode(input: &str) -> Result<Vec<u8>, ()> {
    let cleaned: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if cleaned.is_empty() {
        return Ok(Vec::new());
    }
    if cleaned.len() % 4 != 0 {
        return Err(());
    }
    let val = |b: u8| -> Result<u32, ()> {
        match b {
            b'A'..=b'Z' => Ok(u32::from(b - b'A')),
            b'a'..=b'z' => Ok(u32::from(b - b'a' + 26)),
            b'0'..=b'9' => Ok(u32::from(b - b'0' + 52)),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err(()),
        }
    };
    let mut out = Vec::with_capacity((cleaned.len() / 4) * 3);
    let chunks_len = cleaned.len() / 4;
    for (ci, chunk) in cleaned.chunks_exact(4).enumerate() {
        let is_last = ci + 1 == chunks_len;
        let pad_eq2 = chunk[2] == b'=';
        let pad_eq3 = chunk[3] == b'=';
        if (pad_eq2 || pad_eq3) && !is_last {
            return Err(());
        }
        if pad_eq2 && !pad_eq3 {
            return Err(());
        }
        let n0 = val(chunk[0])?;
        let n1 = val(chunk[1])?;
        let n2 = if pad_eq2 { 0 } else { val(chunk[2])? };
        let n3 = if pad_eq3 { 0 } else { val(chunk[3])? };
        let n = (n0 << 18) | (n1 << 12) | (n2 << 6) | n3;
        out.push((n >> 16) as u8);
        if !pad_eq2 {
            out.push((n >> 8) as u8);
        }
        if !pad_eq3 {
            out.push(n as u8);
        }
    }
    Ok(out)
}

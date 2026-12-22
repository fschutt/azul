//! libSQL Hrana v2 HTTP/HTTPS backend (`/v2/pipeline`) over `azul_storage::Transport`.
//!
//! Arguments are always sent in the structured Hrana `args` array — SQL text is never string-interpolated.

use std::{
    collections::HashSet,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use azdrive_cli::transport::UreqTransport;
use azul_storage::{
    transport::{CallLimits, ExpectedBody, HttpCall, Method, RequestTimeout, Transport},
};
use serde_json::{json, Value as Json};
use zeroize::Zeroizing;

use super::backend::{base64_decode, base64_encode, BackendKind, BindValue, Column, ExecCtx, QueryResult, RelayError, SqlBackend};
use crate::sqlgate::allowlist::Kind;

/// Maximum JSON response body accepted from `/v2/pipeline` (16 MiB).
pub const MAX_RESPONSE_BYTES: u64 = 16 * 1024 * 1024;

/// Sanitize a brief server-provided message: strip control chars, cap length, never echo SQL or tokens.
fn sanitize_msg(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(160));
    for ch in raw.chars() {
        if out.len() + ch.len_utf8() > 160 {
            break;
        }
        out.push(if ch.is_control() { ' ' } else { ch });
    }
    out.trim().to_string()
}

/// Encodes one [`BindValue`] as a Hrana v2 JSON value object.
fn encode_arg(arg: &BindValue) -> Result<Json, RelayError> {
    match arg {
        BindValue::Null => Ok(json!({ "type": "null" })),
        BindValue::Int(n) => Ok(json!({ "type": "integer", "value": n.to_string() })),
        BindValue::Float(f) => {
            if !f.is_finite() {
                return Err(RelayError::BadRequest("non-finite float argument is not allowed".to_string()));
            }
            Ok(json!({ "type": "float", "value": *f }))
        }
        // SQLite has no number that holds it: a decimal that a double gives back unchanged is one, any other is text.
        BindValue::Decimal(text) => Ok(match text.parse::<f64>().ok().filter(|value| value.is_finite() && value.to_string() == *text) {
            Some(value) => json!({ "type": "float", "value": value }),
            None => json!({ "type": "text", "value": text }),
        }),
        BindValue::Text(text) => Ok(json!({ "type": "text", "value": text })),
        BindValue::Blob(bytes) => Ok(json!({ "type": "blob", "base64": base64_encode(bytes) })),
    }
}

/// Decodes one Hrana v2 JSON cell into a [`BindValue`].
fn decode_cell(cell: &Json) -> Result<BindValue, RelayError> {
    let kind = cell.get("type").and_then(Json::as_str).unwrap_or("null");
    match kind {
        "null" => Ok(BindValue::Null),
        "integer" => {
            if let Some(s) = cell.get("value").and_then(Json::as_str) {
                let n = s.parse::<i64>().map_err(|_| RelayError::Backend("invalid integer value in libSQL response".to_string()))?;
                Ok(BindValue::Int(n))
            } else if let Some(n) = cell.get("value").and_then(Json::as_i64) {
                Ok(BindValue::Int(n))
            } else {
                Err(RelayError::Backend("malformed integer value in libSQL response".to_string()))
            }
        }
        "float" => {
            let f = cell
                .get("value")
                .and_then(Json::as_f64)
                .ok_or_else(|| RelayError::Backend("malformed float value in libSQL response".to_string()))?;
            Ok(BindValue::Float(f))
        }
        "text" => {
            let s = cell.get("value").and_then(Json::as_str).unwrap_or("");
            Ok(BindValue::Text(s.to_string()))
        }
        "blob" => {
            let b64 = cell.get("base64").and_then(Json::as_str).unwrap_or("");
            let bytes = base64_decode(b64).map_err(|_| RelayError::Backend("malformed base64 blob in libSQL response".to_string()))?;
            Ok(BindValue::Blob(bytes))
        }
        _ => Err(RelayError::Backend("unknown column value type in libSQL response".to_string())),
    }
}

/// The error of a result that is one.
fn statement_error(result: &Json) -> RelayError {
    let message = result.get("error").and_then(|e| e.get("message")).and_then(Json::as_str).map(sanitize_msg).filter(|s| !s.is_empty()).unwrap_or_else(|| "statement failed".to_string());
    RelayError::Backend(format!("libSQL error: {message}"))
}

/// Parses one Hrana v2 `/v2/pipeline` JSON body and applies `row_cap`.
fn parse_pipeline_response(body: &[u8], row_cap: usize) -> Result<QueryResult, RelayError> {
    let parsed: Json = serde_json::from_slice(body).map_err(|_| RelayError::Backend("libSQL server returned invalid JSON".to_string()))?;
    let results = parsed
        .get("results")
        .and_then(Json::as_array)
        .ok_or_else(|| RelayError::Backend("libSQL response is missing results array".to_string()))?;
    let first = results
        .first()
        .ok_or_else(|| RelayError::Backend("libSQL response returned no statement results".to_string()))?;
    if first.get("type").and_then(Json::as_str) == Some("error") {
        return Err(statement_error(first));
    }
    let result = first
        .get("response")
        .and_then(|r| r.get("result"))
        .ok_or_else(|| RelayError::Backend("libSQL response is missing response.result".to_string()))?;
    let mut columns = Vec::new();
    if let Some(cols) = result.get("cols").and_then(Json::as_array) {
        for col in cols {
            let name = col.get("name").and_then(Json::as_str).unwrap_or("").to_string();
            let sql_type = col.get("decltype").and_then(Json::as_str).unwrap_or("").to_string();
            columns.push(Column { name, org_name: String::new(), sql_type });
        }
    }
    let mut rows = Vec::new();
    let mut truncated = false;
    if let Some(raw_rows) = result.get("rows").and_then(Json::as_array) {
        for raw_row in raw_rows {
            if rows.len() >= row_cap {
                truncated = true;
                break;
            }
            let cells = raw_row
                .as_array()
                .ok_or_else(|| RelayError::Backend("libSQL row is not an array".to_string()))?;
            let mut row = Vec::with_capacity(cells.len());
            for cell in cells {
                row.push(decode_cell(cell)?);
            }
            rows.push(row);
        }
    }
    let affected = result.get("affected_row_count").and_then(Json::as_u64).unwrap_or(0);
    let last_insert_id = match result.get("last_insert_rowid") {
        Some(Json::String(s)) => s.parse::<u64>().ok(),
        Some(Json::Number(n)) => n.as_u64(),
        _ => None,
    };
    Ok(QueryResult { columns, rows, affected, last_insert_id, truncated, found: None })
}

/// The statements of which the server said that they change nothing. The approved ones only, so the list bounds it.
pub type KnownReads = Arc<Mutex<HashSet<String>>>;

/// Client for libSQL / Turso Hrana v2 `/v2/pipeline`.
///
/// libSQL has no session that is read only, so the server itself is asked once for each approved read whether it is one. The second wall
/// is a token that may only read (`turso db tokens create --read-only`), where visitors do not write.
pub struct LibSqlBackend {
    endpoint: String,
    auth_token: Option<Zeroizing<String>>,
    transport: Arc<dyn Transport>,
    timeout: Duration,
    reads: KnownReads,
}

impl std::fmt::Debug for LibSqlBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LibSqlBackend")
            .field("endpoint", &azul_storage::scrub::scrub_url(&self.endpoint))
            .field("has_token", &self.auth_token.is_some())
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl LibSqlBackend {
    /// Creates a client using the caller-provided `Transport` (production or test mock).
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::BadConfig`] if `base_url` is empty or invalid.
    pub fn new(base_url: &str, auth_token: Option<Zeroizing<String>>, transport: Arc<dyn Transport>, timeout: Duration) -> Result<LibSqlBackend, RelayError> {
        let base = base_url.trim().trim_end_matches('/');
        if base.is_empty() || base.chars().any(char::is_control) {
            return Err(RelayError::BadConfig("libSQL endpoint URL is empty or invalid".to_string()));
        }
        let endpoint = if base.ends_with("/v2/pipeline") {
            base.to_string()
        } else {
            format!("{base}/v2/pipeline")
        };
        Ok(LibSqlBackend { endpoint, auth_token, transport, timeout, reads: KnownReads::default() })
    }

    /// Creates a client using `azdrive_cli::transport::UreqTransport`.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::BadConfig`] if `base_url` is empty or invalid.
    pub fn connect(base_url: &str, auth_token: Option<Zeroizing<String>>, allow_private: bool, timeout: Duration) -> Result<LibSqlBackend, RelayError> {
        let transport: Arc<dyn Transport> = Arc::new(UreqTransport::for_links(allow_private));
        LibSqlBackend::new(base_url, auth_token, transport, timeout)
    }

    /// The same client with the known reads of a pool, so that each statement is asked about once and not once for each connection.
    #[must_use]
    pub fn sharing(mut self, reads: KnownReads) -> LibSqlBackend {
        self.reads = reads;
        self
    }

    /// Asks the server what `sql` is: whether it changes nothing.
    fn describe(&self, sql: &str) -> Result<bool, RelayError> {
        let body = self.pipeline(&json!({ "type": "describe", "sql": sql }))?;
        let parsed: Json = serde_json::from_slice(&body).map_err(|_| RelayError::Backend("libSQL server returned invalid JSON".to_string()))?;
        let first = &parsed["results"][0];
        if first["type"] == "error" {
            return Err(statement_error(first));
        }
        first["response"]["result"]["is_readonly"].as_bool().ok_or_else(|| RelayError::Backend("the libSQL server does not say what a statement does".to_string()))
    }

    /// Sends one request and the end of the stream; the body of the answer.
    fn pipeline(&self, request: &Json) -> Result<Vec<u8>, RelayError> {
        let payload = json!({ "requests": [request, { "type": "close" }] });
        let body = serde_json::to_vec(&payload).map_err(|_| RelayError::Backend("failed to encode libSQL request".to_string()))?;
        let mut headers = Vec::with_capacity(2);
        headers.push(("Accept".to_string(), "application/json".to_string()));
        if let Some(token) = &self.auth_token {
            headers.push(("Authorization".to_string(), format!("Bearer {}", token.as_str())));
        }
        let call = HttpCall {
            method: Method::Post,
            url: self.endpoint.clone(),
            headers,
            body,
            content_type: "application/json".to_string(),
            limits: CallLimits {
                timeout: RequestTimeout::Overall(self.timeout),
                answer: ExpectedBody::Json { max: MAX_RESPONSE_BYTES },
            },
        };
        let reply = self.transport.send(&call).map_err(|why| {
            let lower = why.to_ascii_lowercase();
            if lower.contains("timeout") || lower.contains("timed out") {
                RelayError::Timeout("libSQL request timed out".to_string())
            } else if lower.contains("tls") || lower.contains("cert") || lower.contains("ssl") {
                RelayError::Tls("libSQL TLS verification failed".to_string())
            } else {
                RelayError::Io(format!("libSQL server unreachable: {}", sanitize_msg(&why)))
            }
        })?;
        match reply.status {
            200..=299 => Ok(reply.body),
            401 | 403 => Err(RelayError::Auth("libSQL rejected credentials".to_string())),
            429 => Err(RelayError::Busy { retry_after_s: 1 }),
            status => Err(RelayError::Backend(format!("libSQL server returned HTTP {status}"))),
        }
    }
}

impl SqlBackend for LibSqlBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::LibSql
    }

    fn check(&self) -> Result<(), RelayError> {
        let _ = self.execute("SELECT 1", &[], 1)?;
        Ok(())
    }

    fn execute(&self, sql: &str, args: &[BindValue], row_cap: usize) -> Result<QueryResult, RelayError> {
        let encoded_args: Vec<Json> = args.iter().map(encode_arg).collect::<Result<_, _>>()?;
        let body = self.pipeline(&json!({ "type": "execute", "stmt": { "sql": sql, "args": encoded_args } }))?;
        parse_pipeline_response(&body, row_cap.max(1))
    }

    fn prepare(&self, sql: &str) -> Result<(), RelayError> {
        self.describe(sql).map(|_| ())
    }

    fn execute_in(&self, ctx: &ExecCtx<'_>, sql: &str, args: &[BindValue], row_cap: usize) -> Result<QueryResult, RelayError> {
        if ctx.kind != Kind::Write && !self.reads.lock().unwrap_or_else(PoisonError::into_inner).contains(sql) {
            if !self.describe(sql)? {
                return Err(RelayError::Denied { code: "AZ_DENIED_WRITE", message: "the statement is approved as a read, and the database says that it writes".to_string() });
            }
            self.reads.lock().unwrap_or_else(PoisonError::into_inner).insert(sql.to_string());
        }
        self.execute(sql, args, row_cap)
    }
}

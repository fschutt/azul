//! Porkbun: the DNS records of a domain, with the API key and the secret key the user made.
//!
//! Written from the public documentation (`porkbun.com/api/json/v3/documentation`, its OpenAPI
//! text at `porkbun.com/api/json/v3/spec`, and the DNS page `porkbun.com/llms/dns`):
//!
//! - The keys go in the headers `X-API-Key` and `X-Secret-API-Key`, never in the body or the address.
//! - `POST /dns/retrieve/{domain}` lists the records (the SOA and the default name servers of
//!   Porkbun are not in it). A record has `id` (a text), `name` (the whole name), `type`,
//!   `content`, `ttl` and `prio` (texts), and `notes`.
//! - `POST /dns/create/{domain}` takes `name` (the part before the domain, empty for the domain
//!   itself), `type`, `content`, `ttl` (at least the account's own minimum, usually 600) and `prio`.
//!   It answers with the `id` as a number, and `warnings` when the names of the domain are not
//!   Porkbun's own: the record is saved, but nothing resolves from it.
//! - `POST /dns/delete/{domain}/{id}` deletes one record.
//! - A refusal is `status: "ERROR"` with a `code`: `INVALID_API_KEYS_001` and `API_KEY_REQUIRED`
//!   for a key that is not good, `INVALID_DOMAIN` for a domain that is not in the account,
//!   `DUPLICATE_RECORD` for a record that is there already.
//!
//! Where the real service may differ: Porkbun switches the API on for each domain in its
//! settings ("API access"), and a domain that has it off answers `INVALID_DOMAIN`; the words say
//! so in the hint. The text of a TXT record is sent as it is, without quotes.

use std::sync::Mutex;

use azul_storage::transport::Method;
use serde_json::{json, Value};

use crate::{
    dns_records::Expected,
    providers::{common_message, number_of, parts_of, safe_segment, whole_name, Link, ProviderApi, ProviderId, ProviderRecord, Rules, SavedKey},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

fn message(value: &Value) -> String {
    let text = common_message(value);
    let code = value.get("code").and_then(Value::as_str).unwrap_or_default();
    if text.is_empty() {
        code.to_string()
    } else {
        text
    }
}

fn denied(value: &Value) -> bool {
    matches!(value.get("code").and_then(Value::as_str), Some(code) if code.starts_with("INVALID_API_KEY") || code == "API_KEY_REQUIRED")
}

static RULES: Rules = Rules { message, denied };

/// The client: a link and the two keys.
pub struct Porkbun<'a> {
    link: Link<'a>,
    key: Secret,
    secret: Secret,
    notes: Mutex<Vec<Words>>,
}

impl<'a> Porkbun<'a> {
    /// A client for the keys in `saved`.
    ///
    /// # Errors
    ///
    /// The saved key has no `api_key` or `secret_key`.
    pub fn new(link: Link<'a>, saved: &SavedKey) -> Outcome<Porkbun<'a>> {
        Ok(Porkbun { link, key: saved.secret("api_key")?, secret: saved.secret("secret_key")?, notes: Mutex::new(Vec::new()) })
    }

    fn headers(&self) -> [(&'static str, String); 2] {
        [("X-API-Key", self.key.expose().to_string()), ("X-Secret-API-Key", self.secret.expose().to_string())]
    }

    /// One call; `Err` for a reply that is not "SUCCESS". `Ok(None)` when `tolerate` names the code of
    /// the refusal (a record that is there already).
    fn call(&self, path: &str, body: &Value, tolerate: Option<&str>) -> Outcome<Option<Value>> {
        let reply = self.link.send(Method::Post, path, &[], &self.headers(), Some(body))?;
        let value = match self.link.expect(&reply, &RULES) {
            Ok(value) => value,
            Err(error) => {
                // an error of the provider has its code in the body: the one that is tolerated is not an error
                let body: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
                if tolerate.is_some() && body.get("code").and_then(Value::as_str) == tolerate {
                    return Ok(None);
                }
                return Err(error);
            }
        };
        if value.get("status").and_then(Value::as_str) == Some("ERROR") {
            if tolerate.is_some() && value.get("code").and_then(Value::as_str) == tolerate {
                return Ok(None);
            }
            if denied(&value) {
                return Err(Words::new("azworkspace-prov-key-denied").arg("provider", ProviderId::Porkbun.name()));
            }
            let text = self.link.redact(&message(&value));
            return Err(Words::new("azworkspace-prov-error").arg("provider", ProviderId::Porkbun.name()).arg("status", 200).arg("message", text));
        }
        Ok(Some(value))
    }
}

impl ProviderApi for Porkbun<'_> {
    fn id(&self) -> ProviderId {
        ProviderId::Porkbun
    }

    fn check(&self, zone: &str) -> Outcome<()> {
        let path = format!("/dns/retrieve/{}", safe_segment(zone)?);
        let reply = self.link.send(Method::Post, &path, &[], &self.headers(), Some(&json!({})))?;
        match self.link.expect(&reply, &RULES) {
            Ok(value) if value.get("status").and_then(Value::as_str) != Some("ERROR") => Ok(()),
            Ok(value) if denied(&value) => Err(Words::new("azworkspace-prov-key-denied").arg("provider", ProviderId::Porkbun.name())),
            other => {
                let body: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
                let code = body.get("code").and_then(Value::as_str).unwrap_or_default();
                if matches!(code, "INVALID_DOMAIN" | "DOMAIN_NOT_FOUND") {
                    Err(Words::new("azworkspace-prov-no-zone").arg("provider", ProviderId::Porkbun.name()).arg("domain", zone))
                } else {
                    other.and(Err(Words::new("azworkspace-prov-error").arg("provider", ProviderId::Porkbun.name()).arg("status", reply.status).arg("message", code)))
                }
            }
        }
    }

    fn records(&self, zone: &str) -> Outcome<Vec<ProviderRecord>> {
        let path = format!("/dns/retrieve/{}", safe_segment(zone)?);
        let value = self.call(&path, &json!({}), None)?.unwrap_or(Value::Null);
        let items = value.get("records").and_then(Value::as_array).cloned().unwrap_or_default();
        let cap = self.link.limits().dns_records_per_answer.saturating_mul(32);
        Ok(items
            .iter()
            .take(cap)
            .filter_map(|item| {
                let kind = item.get("type")?.as_str()?.to_ascii_uppercase();
                let name = whole_name(item.get("name")?.as_str()?, zone);
                let content = item.get("content").and_then(Value::as_str).unwrap_or_default().to_string();
                let priority = item.get("prio").and_then(number_of).and_then(|p| u16::try_from(p).ok());
                let content = match kind.as_str() {
                    "MX" | "CNAME" | "NS" | "PTR" => content.trim_end_matches('.').to_ascii_lowercase(),
                    "SRV" => srv_content(&content),
                    _ => content,
                };
                Some(ProviderRecord {
                    id: match item.get("id")? {
                        Value::String(text) => text.clone(),
                        other => other.to_string(),
                    },
                    kind,
                    name,
                    content,
                    ttl: item.get("ttl").and_then(number_of).and_then(|t| u32::try_from(t).ok()).unwrap_or(0),
                    priority,
                })
            })
            .collect())
    }

    fn add(&self, zone: &str, record: &Expected) -> Outcome<()> {
        let parts = parts_of(record, zone, ProviderId::Porkbun.min_ttl());
        let name = if parts.name == "@" { String::new() } else { parts.name.clone() };
        let mut body = json!({ "name": name, "type": parts.kind, "content": parts.content, "ttl": parts.ttl });
        if let Some(priority) = parts.priority {
            body["prio"] = json!(priority);
        }
        let path = format!("/dns/create/{}", safe_segment(zone)?);
        let answer = self.call(&path, &body, Some("DUPLICATE_RECORD"))?;
        let warned = answer.as_ref().and_then(|a| a.get("warnings")).and_then(Value::as_array).is_some_and(|w| !w.is_empty());
        if warned {
            if let Ok(mut notes) = self.notes.lock() {
                if notes.is_empty() {
                    notes.push(Words::new("azworkspace-prov-delegated").arg("provider", ProviderId::Porkbun.name()).arg("domain", zone));
                }
            }
        }
        Ok(())
    }

    fn remove(&self, zone: &str, record: &ProviderRecord) -> Outcome<()> {
        let path = format!("/dns/delete/{}/{}", safe_segment(zone)?, safe_segment(&record.id)?);
        self.call(&path, &json!({}), None).map(|_| ())
    }

    fn notes(&self) -> Vec<Words> {
        self.notes.lock().map(|mut n| std::mem::take(&mut *n)).unwrap_or_default()
    }
}

/// The content of a service record as Porkbun shows it, `weight port target`, with the target without a final dot.
fn srv_content(content: &str) -> String {
    let words: Vec<&str> = content.split_whitespace().collect();
    match words.as_slice() {
        [weight, port, target] => format!("{weight} {port} {}", target.trim_end_matches('.').to_ascii_lowercase()),
        _ => content.to_string(),
    }
}

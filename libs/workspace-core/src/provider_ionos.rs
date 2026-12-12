//! IONOS DNS (the hosting API), with the API key the user made in the developer portal.
//!
//! Written from the public descriptions of the service (the developer portal at
//! `developer.hosting.ionos.com/docs/dns`, whose text is behind a login, and the open clients that
//! speak it: the Go SDK `ionos-developer/dns-sdk-go`, `libdns/ionos` and `acme.sh`; read 2026-12-09):
//!
//! - The key goes in the header `X-API-Key`, in the form `prefix.secret`. A wrong key, and a zone
//!   id that the account does not own, both answer `401`.
//! - `GET /zones` lists `{ id, name, type }`. The zone is found by its name, and its id is used.
//! - `GET /zones/{id}` has the records: `id`, `name` (the whole name), `rootName`, `type`,
//!   `content`, `ttl`, `prio`, `disabled`, `changeDate`.
//! - `POST /zones/{id}/records` takes a list of `{ name, type, content, ttl, prio, disabled }` and
//!   answers `201`. `DELETE /zones/{id}/records/{recordId}` answers `200`.
//! - The least TTL is 60 and the default 3600. `prio` is its own field for MX and SRV records.
//!
//! Where the real service may differ: the spelling of a value is not in the open clients. The
//! client sends a TXT value without quotes (as `acme.sh` does; the service shows it in quotes) and
//! cuts one of more than 255 bytes into quoted strings; a host name goes without the final dot; a
//! service value is `weight port target` with the priority apart. It reads both spellings. If the
//! service refuses a value, the words show its own message.

use std::sync::Mutex;

use azul_storage::transport::{HttpReply, Method};
use serde_json::{json, Value};

use crate::{
    dns_records::Expected,
    providers::{number_of, parts_of, safe_segment, txt_quoted, whole_name, Link, ProviderApi, ProviderId, ProviderRecord, Rules, SavedKey},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// The first text in an error: an object, or a list of objects.
fn message(value: &Value) -> String {
    match value {
        Value::Array(items) => items.iter().map(crate::providers::common_message).find(|m| !m.is_empty()).unwrap_or_default(),
        other => crate::providers::common_message(other),
    }
}

static RULES: Rules = Rules { message, denied: |_| false };

/// The client: a link, the key and the id of the zone once it is found.
pub struct Ionos<'a> {
    link: Link<'a>,
    key: Secret,
    zone_id: Mutex<Option<(String, String)>>,
}

impl<'a> Ionos<'a> {
    /// A client for the key in `saved`.
    ///
    /// # Errors
    ///
    /// The saved key has no `api_key`.
    pub fn new(link: Link<'a>, saved: &SavedKey) -> Outcome<Ionos<'a>> {
        Ok(Ionos { link, key: saved.secret("api_key")?, zone_id: Mutex::new(None) })
    }

    fn send(&self, method: Method, path: &str, body: Option<&Value>) -> Outcome<HttpReply> {
        self.link.send(method, path, &[], &[("X-API-Key", self.key.expose().to_string())], body)
    }

    fn no_zone(zone: &str) -> Words {
        Words::new("azworkspace-prov-no-zone").arg("provider", ProviderId::Ionos.name()).arg("domain", zone)
    }

    /// The id of the zone named `zone`.
    fn id_of(&self, zone: &str) -> Outcome<String> {
        safe_segment(zone)?;
        if let Ok(known) = self.zone_id.lock() {
            if let Some((name, id)) = known.as_ref() {
                if name == zone {
                    return Ok(id.clone());
                }
            }
        }
        let reply = self.send(Method::Get, "/zones", None)?;
        let value = self.link.expect(&reply, &RULES)?;
        let cap = self.link.limits().dns_records_per_answer.saturating_mul(32);
        let found = value.as_array().into_iter().flatten().take(cap).find(|z| z.get("name").and_then(Value::as_str).is_some_and(|n| n.trim_end_matches('.').eq_ignore_ascii_case(zone)));
        let id = found.and_then(|z| z.get("id")).and_then(Value::as_str).map(str::to_string).ok_or_else(|| Self::no_zone(zone))?;
        safe_segment(&id)?;
        if let Ok(mut known) = self.zone_id.lock() {
            *known = Some((zone.to_string(), id.clone()));
        }
        Ok(id)
    }
}

impl ProviderApi for Ionos<'_> {
    fn id(&self) -> ProviderId {
        ProviderId::Ionos
    }

    fn check(&self, zone: &str) -> Outcome<()> {
        self.id_of(zone).map(|_| ())
    }

    fn records(&self, zone: &str) -> Outcome<Vec<ProviderRecord>> {
        let id = self.id_of(zone)?;
        let reply = self.send(Method::Get, &format!("/zones/{id}"), None)?;
        let value = self.link.expect(&reply, &RULES)?;
        let cap = self.link.limits().dns_records_per_answer.saturating_mul(32);
        let host = |text: &str| text.trim().trim_end_matches('.').to_ascii_lowercase();
        Ok(value
            .get("records")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(cap)
            .filter(|r| r.get("disabled").and_then(Value::as_bool) != Some(true))
            .filter_map(|r| {
                let kind = r.get("type")?.as_str()?.to_ascii_uppercase();
                let name = whole_name(r.get("name")?.as_str()?, zone);
                let content = r.get("content").and_then(Value::as_str).unwrap_or_default();
                let priority = r.get("prio").and_then(number_of).and_then(|p| u16::try_from(p).ok());
                let content = match kind.as_str() {
                    "MX" | "CNAME" | "NS" | "PTR" => host(content),
                    "SRV" => match content.split_whitespace().collect::<Vec<_>>().as_slice() {
                        [weight, port, target] => format!("{weight} {port} {}", host(target)),
                        _ => content.to_string(),
                    },
                    "TXT" => crate::cloudflare::txt_text(content),
                    _ => content.trim().to_string(),
                };
                Some(ProviderRecord {
                    id: r.get("id").map(|i| i.as_str().map_or_else(|| i.to_string(), str::to_string)).unwrap_or_default(),
                    kind,
                    name,
                    content,
                    ttl: r.get("ttl").and_then(number_of).and_then(|t| u32::try_from(t).ok()).unwrap_or(0),
                    priority,
                })
            })
            .collect())
    }

    fn add(&self, zone: &str, record: &Expected) -> Outcome<()> {
        let id = self.id_of(zone)?;
        let parts = parts_of(record, zone, ProviderId::Ionos.min_ttl());
        let content = match parts.kind {
            "TXT" if parts.content.len() > 255 => txt_quoted(&parts.content),
            _ => parts.content.clone(),
        };
        let name = if parts.name == "@" { zone.to_string() } else { format!("{}.{zone}", parts.name) };
        let body = json!([{ "name": name, "type": parts.kind, "content": content, "ttl": parts.ttl, "prio": parts.priority.unwrap_or(0), "disabled": false }]);
        let reply = self.send(Method::Post, &format!("/zones/{id}/records"), Some(&body))?;
        self.link.expect(&reply, &RULES).map(|_| ())
    }

    fn remove(&self, zone: &str, record: &ProviderRecord) -> Outcome<()> {
        let id = self.id_of(zone)?;
        let reply = self.send(Method::Delete, &format!("/zones/{id}/records/{}", safe_segment(&record.id)?), None)?;
        if reply.status == 404 {
            return Ok(());
        }
        self.link.expect(&reply, &RULES).map(|_| ())
    }
}

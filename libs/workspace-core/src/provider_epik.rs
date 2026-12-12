//! Epik: the DNS host records of a domain, with the API key the user made in their Epik account.
//!
//! Written from the public OpenAPI text of the v2 API (`usersapiv2.epik.com/v2`, the file
//! `openapi.json` behind the reference page; read 2026-12-09):
//!
//! - The key goes in `Authorization: Bearer xxxx-xxxx-xxxx-xxxx`. The old `SIGNATURE` query
//!   parameter puts the key into an address and stops working on 2027-04-27: it is never used.
//! - `GET /domains/{DOMAIN}/records` answers `data.records`, a list of `{ id, name, type, data, aux,
//!   ttl }` without the name server records. A registry error comes inside a `200`: `data.code` and
//!   `data.description`, and no `records`.
//! - `POST /domains/{DOMAIN}/records` takes `{ "create_host_records_payload": { HOST, TYPE, DATA, AUX,
//!   TTL } }` and adds ONE record (`HOST` is `@` or empty for the domain). `DELETE` takes the `ID`
//!   of the record.
//! - `PUT /domains/{DOMAIN}/records` REPLACES THE WHOLE ZONE. This client never calls it: a zone
//!   with the records of the user in it would lose them.
//! - A failed call answers `{ "errors": [{ code, message, description }] }`: `401` with code 1 (the
//!   key), `400` with code 2 (a parameter), 3 (the call cannot be done: "You are not owner of this
//!   domain") or 4 (a registry error). A domain on the old Intrust name servers answers `422`.
//! - `aux` is the priority of an MX or SRV record.
//!
//! Where the real service may differ: the OpenAPI text names no limit on the rate (the quota is
//! on the key and is told in the old PDF: 30 changes a minute), no spelling for a TXT value and no
//! format for a service value. The client sends a TXT value as it is, a host name without the final
//! dot (the service adds it), and a service value as `weight port target` with the priority in
//! `aux`. It reads the quotes and the dots away. What the service does with a text of more than 255
//! bytes is not said: the check that reads the zone back from its name servers shows it.

use azul_storage::transport::{HttpReply, Method};
use serde_json::{json, Value};

use crate::{
    dns_records::Expected,
    providers::{number_of, parts_of, safe_segment, whole_name, Link, ProviderApi, ProviderId, ProviderRecord, Rules, SavedKey},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// The first text of an error list, or of the error object.
fn message(value: &Value) -> String {
    if let Some(first) = value.get("errors").and_then(Value::as_array).and_then(|e| e.first()) {
        let description = first.get("description").and_then(Value::as_str).unwrap_or_default();
        let message = first.get("message").and_then(Value::as_str).unwrap_or_default();
        return if description.is_empty() { message.to_string() } else { description.to_string() };
    }
    crate::providers::common_message(value)
}

/// How an answer of Epik is read (the registrar reads its answers the same way).
pub(crate) static EPIK_RULES: Rules = Rules { message, denied: |_| false };

/// The client: a link and the key.
pub struct Epik<'a> {
    link: Link<'a>,
    key: Secret,
}

impl<'a> Epik<'a> {
    /// A client for the key in `saved`.
    ///
    /// # Errors
    ///
    /// The saved key has no `api_key`.
    pub fn new(link: Link<'a>, saved: &SavedKey) -> Outcome<Epik<'a>> {
        Ok(Epik { link, key: saved.secret("api_key")? })
    }

    fn send(&self, method: Method, path: &str, query: &[(&str, String)], body: Option<&Value>) -> Outcome<HttpReply> {
        self.link.send(method, path, query, &[("Authorization", format!("Bearer {}", self.key.expose()))], body)
    }

    fn no_zone(zone: &str) -> Words {
        Words::new("azworkspace-prov-no-zone").arg("provider", ProviderId::Epik.name()).arg("domain", zone)
    }

    /// The records answer of `zone`; the words for a domain that is not the user's.
    fn read(&self, zone: &str) -> Outcome<Value> {
        let reply = self.send(Method::Get, &format!("/domains/{}/records", safe_segment(zone)?), &[], None)?;
        if reply.status == 400 || reply.status == 422 {
            let body: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
            let code = body.get("errors").and_then(Value::as_array).and_then(|e| e.first()).and_then(|e| e.get("code")).and_then(number_of);
            if reply.status == 422 || code == Some(3) {
                return Err(Self::no_zone(zone));
            }
        }
        let value = self.link.expect(&reply, &EPIK_RULES)?;
        let data = value.get("data").cloned().unwrap_or(Value::Null);
        if data.get("records").is_none() {
            // a registry error inside a good answer
            let reason = data.get("description").and_then(Value::as_str).unwrap_or("no records in the answer");
            let (reason, _) = crate::limits::cap_text(&self.link.redact(reason), 160, "azworkspace-limit-name");
            return Err(Words::new("azworkspace-prov-error").arg("provider", ProviderId::Epik.name()).arg("status", reply.status).arg("message", reason));
        }
        Ok(data)
    }
}

impl ProviderApi for Epik<'_> {
    fn id(&self) -> ProviderId {
        ProviderId::Epik
    }

    fn check(&self, zone: &str) -> Outcome<()> {
        self.read(zone).map(|_| ())
    }

    fn records(&self, zone: &str) -> Outcome<Vec<ProviderRecord>> {
        let data = self.read(zone)?;
        let cap = self.link.limits().dns_records_per_answer.saturating_mul(32);
        let host = |text: &str| text.trim().trim_end_matches('.').to_ascii_lowercase();
        Ok(data
            .get("records")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(cap)
            .filter_map(|r| {
                let kind = r.get("type")?.as_str()?.to_ascii_uppercase();
                let name = whole_name(r.get("name").and_then(Value::as_str).unwrap_or("@"), zone);
                let content = r.get("data").and_then(Value::as_str).unwrap_or_default();
                let priority = r.get("aux").and_then(number_of).and_then(|p| u16::try_from(p).ok());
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
        let parts = parts_of(record, zone, ProviderId::Epik.min_ttl());
        let body = json!({ "create_host_records_payload": { "HOST": parts.name, "TYPE": parts.kind, "DATA": parts.content, "AUX": parts.priority.unwrap_or(0), "TTL": parts.ttl } });
        let reply = self.send(Method::Post, &format!("/domains/{}/records", safe_segment(zone)?), &[], Some(&body))?;
        self.link.expect(&reply, &EPIK_RULES).map(|_| ())
    }

    fn remove(&self, zone: &str, record: &ProviderRecord) -> Outcome<()> {
        let reply = self.send(Method::Delete, &format!("/domains/{}/records", safe_segment(zone)?), &[("ID", safe_segment(&record.id)?.to_string())], None)?;
        // a failed delete may answer the bare text `Error API`, which is no JSON and so no error to `expect`
        if String::from_utf8_lossy(&reply.body).contains("Error API") {
            return Err(Words::new("azworkspace-prov-error").arg("provider", ProviderId::Epik.name()).arg("status", reply.status).arg("message", "Error API"));
        }
        self.link.expect(&reply, &EPIK_RULES).map(|_| ())
    }
}

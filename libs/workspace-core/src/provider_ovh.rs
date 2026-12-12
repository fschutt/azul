//! OVHcloud: the DNS records of a zone, with an application and a consumer key the user made.
//!
//! Written from the public API description (`eu.api.ovh.com/1.0/domain.json`, the zone and record
//! calls, and the page "First steps with the OVHcloud APIs"; read 2026-12-09):
//!
//! - Every call carries `X-Ovh-Application` (the application key), `X-Ovh-Consumer` (the consumer
//!   key), `X-Ovh-Timestamp` and `X-Ovh-Signature`. The signature is `$1$` and the hex of the SHA-1
//!   of `application_secret+consumer_key+METHOD+URL+BODY+timestamp`, made by
//!   [`azul_crypto::compat::ovh_request_signature`] (OVHcloud fixes SHA-1). The timestamp is the
//!   server's clock: `GET /auth/time` is asked once, and the difference to the local clock is kept.
//! - `GET /domain/zone/{zone}` is the zone (`404`: it is not in the account).
//! - `GET /domain/zone/{zone}/record` lists the ids of the records, one `GET .../record/{id}` reads
//!   one: `{ id, zone, fieldType, subDomain, target, ttl }`. `POST .../record` takes `{ fieldType,
//!   subDomain, target, ttl }`; `DELETE .../record/{id}` takes one away.
//! - A change shows in the API at once but is served only after `POST /domain/zone/{zone}/refresh`.
//!   The client refreshes once after the last change of a write ([`ProviderApi::finish`]).
//! - `subDomain` is empty for the zone itself. The region is one of three addresses: `eu`, `ca`, `us`.
//! - An error is `{ "class", "message" }`.
//!
//! Where the real service may differ: the text names no spelling for a value. The client writes the
//! zone-file spelling (a host name with the final dot, an MX target `priority host.`, a service
//! target `priority weight port host.`), a TXT value as it is (as ACME clients do), and one of more
//! than 255 bytes as quoted strings. It reads both spellings. A zone with more than 500 records is
//! refused with words, because every record is one call.

use std::sync::Mutex;

use azul_crypto::compat::ovh_request_signature;
use azul_storage::transport::{HttpReply, Method};
use serde_json::{json, Value};

use crate::{
    dns_records::Expected,
    providers::{common_message, number_of, parts_of, safe_segment, txt_quoted, whole_name, zone_plain, zone_value, Link, ProviderApi, ProviderId, ProviderRecord, Rules, SavedKey},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// The most records that are read (one call each).
pub const MAX_RECORDS: usize = 500;

static RULES: Rules = Rules { message: common_message, denied: |_| false };

/// The client: a link, the three values of the key and the difference between the clocks.
pub struct Ovh<'a> {
    link: Link<'a>,
    application: String,
    application_secret: Secret,
    consumer: Secret,
    /// The server's time minus the local time, once it is known.
    delta: Mutex<Option<i64>>,
}

impl<'a> Ovh<'a> {
    /// A client for the key in `saved`.
    ///
    /// # Errors
    ///
    /// The saved key lacks `app_key`, `app_secret` or `consumer_key`.
    pub fn new(link: Link<'a>, saved: &SavedKey) -> Outcome<Ovh<'a>> {
        let region = saved.get("region").unwrap_or("eu").to_string();
        let application = saved.get("app_key").ok_or_else(|| Words::new("azworkspace-prov-key-missing").arg("field", "app_key"))?.to_string();
        Ok(Ovh { link: link.in_region(&region), application, application_secret: saved.secret("app_secret")?, consumer: saved.secret("consumer_key")?, delta: Mutex::new(None) })
    }

    /// The time the server will check the signature against.
    fn timestamp(&self) -> Outcome<i64> {
        let known = self.delta.lock().map(|d| *d).unwrap_or(None);
        let delta = match known {
            Some(delta) => delta,
            None => {
                let reply = self.link.send(Method::Get, "/auth/time", &[], &[], None)?;
                let value = self.link.expect(&reply, &RULES)?;
                let server = value.as_i64().ok_or_else(|| Words::new("azworkspace-prov-error").arg("provider", ProviderId::Ovh.name()).arg("status", reply.status).arg("message", "no time"))?;
                let delta = server.saturating_sub(self.link.pace().now());
                if let Ok(mut slot) = self.delta.lock() {
                    *slot = Some(delta);
                }
                delta
            }
        };
        Ok(self.link.pace().now().saturating_add(delta))
    }

    fn send(&self, method: Method, path: &str, query: &[(&str, String)], body: Option<&Value>) -> Outcome<HttpReply> {
        let timestamp = self.timestamp()?;
        let url = self.link.url(path, query);
        let text = body.map(ToString::to_string).unwrap_or_default();
        let name = match method {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            _ => "DELETE",
        };
        let signature = ovh_request_signature(self.application_secret.expose(), self.consumer.expose(), name, &url, &text, timestamp);
        let headers = [
            ("X-Ovh-Application", self.application.clone()),
            ("X-Ovh-Consumer", self.consumer.expose().to_string()),
            ("X-Ovh-Timestamp", timestamp.to_string()),
            ("X-Ovh-Signature", signature),
        ];
        self.link.send(method, path, query, &headers, body)
    }

    fn no_zone(zone: &str) -> Words {
        Words::new("azworkspace-prov-no-zone").arg("provider", ProviderId::Ovh.name()).arg("domain", zone)
    }
}

impl ProviderApi for Ovh<'_> {
    fn id(&self) -> ProviderId {
        ProviderId::Ovh
    }

    fn check(&self, zone: &str) -> Outcome<()> {
        let reply = self.send(Method::Get, &format!("/domain/zone/{}", safe_segment(zone)?), &[], None)?;
        if reply.status == 404 {
            return Err(Self::no_zone(zone));
        }
        self.link.expect(&reply, &RULES).map(|_| ())
    }

    fn records(&self, zone: &str) -> Outcome<Vec<ProviderRecord>> {
        let base = format!("/domain/zone/{}/record", safe_segment(zone)?);
        let reply = self.send(Method::Get, &base, &[], None)?;
        if reply.status == 404 {
            return Err(Self::no_zone(zone));
        }
        let ids = self.link.expect(&reply, &RULES)?;
        let ids: Vec<u64> = ids.as_array().into_iter().flatten().filter_map(number_of).collect();
        if ids.len() > MAX_RECORDS {
            return Err(Words::new("azworkspace-prov-too-many").arg("provider", ProviderId::Ovh.name()).arg("count", ids.len()).arg("max", MAX_RECORDS));
        }
        let mut out = Vec::new();
        for id in ids {
            let reply = self.send(Method::Get, &format!("{base}/{id}"), &[], None)?;
            if reply.status == 404 {
                // taken away while it was read
                continue;
            }
            let value = self.link.expect(&reply, &RULES)?;
            let (Some(kind), Some(target)) = (value.get("fieldType").and_then(Value::as_str), value.get("target").and_then(Value::as_str)) else { continue };
            let kind = kind.to_ascii_uppercase();
            let (content, priority) = zone_plain(&kind, target);
            out.push(ProviderRecord {
                id: id.to_string(),
                name: whole_name(value.get("subDomain").and_then(Value::as_str).unwrap_or_default(), zone),
                kind,
                content,
                ttl: value.get("ttl").and_then(number_of).and_then(|t| u32::try_from(t).ok()).unwrap_or(0),
                priority,
            });
        }
        Ok(out)
    }

    fn add(&self, zone: &str, record: &Expected) -> Outcome<()> {
        let parts = parts_of(record, zone, ProviderId::Ovh.min_ttl());
        let target = match parts.kind {
            "TXT" if parts.content.len() > 255 => txt_quoted(&parts.content),
            "TXT" => parts.content.clone(),
            _ => zone_value(&parts),
        };
        let sub = if parts.name == "@" { String::new() } else { parts.name.clone() };
        let body = json!({ "fieldType": parts.kind, "subDomain": sub, "target": target, "ttl": parts.ttl });
        let reply = self.send(Method::Post, &format!("/domain/zone/{}/record", safe_segment(zone)?), &[], Some(&body))?;
        self.link.expect(&reply, &RULES).map(|_| ())
    }

    fn remove(&self, zone: &str, record: &ProviderRecord) -> Outcome<()> {
        let reply = self.send(Method::Delete, &format!("/domain/zone/{}/record/{}", safe_segment(zone)?, safe_segment(&record.id)?), &[], None)?;
        if reply.status == 404 {
            return Ok(());
        }
        self.link.expect(&reply, &RULES).map(|_| ())
    }

    fn finish(&self, zone: &str) -> Outcome<()> {
        let reply = self.send(Method::Post, &format!("/domain/zone/{}/refresh", safe_segment(zone)?), &[], None)?;
        self.link.expect(&reply, &RULES).map(|_| ())
    }
}

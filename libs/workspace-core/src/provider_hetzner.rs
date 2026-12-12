//! Hetzner DNS, which lives in the Hetzner Console and is reached through the Cloud API, with a
//! read and write token of the project that holds the zone.
//!
//! The old DNS Console (`dns.hetzner.com`) was shut down in May 2026 and its tokens do not work
//! here. Written from the public reference (`docs.hetzner.cloud`, the zones and RRSets sections):
//!
//! - The token goes in `Authorization: Bearer <token>`.
//! - `GET /zones?name={zone}` finds a zone. The zone can then be named in the paths by its name.
//! - `GET /zones/{zone}/rrsets` lists the sets, with `page` and `per_page` and the answer's
//!   `meta.pagination`. A set has `name` (`@` for the zone), `type`, `ttl` and `records`, a list
//!   of `{ value, comment }`.
//! - `POST /zones/{zone}/rrsets/{name}/{type}/actions/add_records` and `.../remove_records` add
//!   and remove values; the set is made when it is not there. If the set has a TTL already, the TTL
//!   sent must be the same, so it is sent only when the set is new. The smallest TTL is 60.
//! - A change is an action: the answer is `201` with `action.id` and `action.status`
//!   (`running`, `success`, `error`). The change is done when `GET /zones/{zone}/actions/{id}`
//!   says `success`. It is asked up to 30 times, a second apart.
//! - A TXT value is in quotes, a host name has the final dot.
//! - An error is `{ "error": { "code", "message", "details" } }`.

use azul_storage::transport::{HttpReply, Method};
use serde_json::{json, Value};

use crate::{
    dns_records::Expected,
    providers::{common_message, number_of, parts_of, safe_segment, whole_name, zone_plain, zone_value, Link, ProviderApi, ProviderId, ProviderRecord, Rules, SavedKey},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// Sets of one page.
pub const PAGE_SIZE: usize = 50;
/// Pages that are read.
pub const MAX_PAGES: u32 = 40;
/// How often an action is asked for.
pub const ACTION_POLLS: u32 = 30;

static RULES: Rules = Rules { message: common_message, denied: |_| false };

/// The client: a link and the token.
pub struct Hetzner<'a> {
    link: Link<'a>,
    token: Secret,
}

impl<'a> Hetzner<'a> {
    /// A client for the token in `saved`.
    ///
    /// # Errors
    ///
    /// The saved key has no `token`.
    pub fn new(link: Link<'a>, saved: &SavedKey) -> Outcome<Hetzner<'a>> {
        Ok(Hetzner { link, token: saved.secret("token")? })
    }

    fn send(&self, method: Method, path: &str, query: &[(&str, String)], body: Option<&Value>) -> Outcome<HttpReply> {
        self.link.send(method, path, query, &[("Authorization", format!("Bearer {}", self.token.expose()))], body)
    }

    /// Waits for an action that a change started.
    fn finish(&self, zone: &str, answer: &Value) -> Outcome<()> {
        let Some(id) = answer.get("action").and_then(|a| a.get("id")).and_then(number_of) else { return Ok(()) };
        let mut status = answer.get("action").and_then(|a| a.get("status")).and_then(Value::as_str).unwrap_or("running").to_string();
        for _ in 0..ACTION_POLLS {
            if status == "success" {
                return Ok(());
            }
            if status == "error" {
                break;
            }
            self.link.pace().sleep(1);
            let reply = self.send(Method::Get, &format!("/zones/{}/actions/{id}", safe_segment(zone)?), &[], None)?;
            let value = self.link.expect(&reply, &RULES)?;
            status = value.get("action").and_then(|a| a.get("status")).and_then(Value::as_str).unwrap_or("running").to_string();
            if status == "error" {
                let text = value.get("action").and_then(|a| a.get("error")).map(common_message).unwrap_or_default();
                return Err(Words::new("azworkspace-prov-error").arg("provider", ProviderId::Hetzner.name()).arg("status", 200).arg("message", self.link.redact(&text)));
            }
        }
        if status == "success" {
            Ok(())
        } else {
            Err(Words::new("azworkspace-prov-error").arg("provider", ProviderId::Hetzner.name()).arg("status", 200).arg("message", status))
        }
    }

    fn action(&self, zone: &str, name: &str, kind: &str, verb: &str, body: &Value) -> Outcome<()> {
        let path = format!("/zones/{}/rrsets/{}/{}/actions/{verb}", safe_segment(zone)?, safe_segment(name)?, safe_segment(kind)?);
        let reply = self.send(Method::Post, &path, &[], Some(body))?;
        let value = self.link.expect(&reply, &RULES)?;
        self.finish(zone, &value)
    }
}

impl ProviderApi for Hetzner<'_> {
    fn id(&self) -> ProviderId {
        ProviderId::Hetzner
    }

    fn check(&self, zone: &str) -> Outcome<()> {
        let reply = self.send(Method::Get, "/zones", &[("name", safe_segment(zone)?.to_string())], None)?;
        let value = self.link.expect(&reply, &RULES)?;
        let found = value.get("zones").and_then(Value::as_array).is_some_and(|zones| zones.iter().any(|z| z.get("name").and_then(Value::as_str).is_some_and(|n| n.eq_ignore_ascii_case(zone))));
        if found {
            Ok(())
        } else {
            Err(Words::new("azworkspace-prov-no-zone").arg("provider", ProviderId::Hetzner.name()).arg("domain", zone))
        }
    }

    fn records(&self, zone: &str) -> Outcome<Vec<ProviderRecord>> {
        let mut out = Vec::new();
        for page in 1..=MAX_PAGES {
            let path = format!("/zones/{}/rrsets", safe_segment(zone)?);
            let reply = self.send(Method::Get, &path, &[("per_page", PAGE_SIZE.to_string()), ("page", page.to_string())], None)?;
            let value = self.link.expect(&reply, &RULES)?;
            for set in value.get("rrsets").and_then(Value::as_array).into_iter().flatten() {
                let (Some(name), Some(kind)) = (set.get("name").and_then(Value::as_str), set.get("type").and_then(Value::as_str)) else { continue };
                let ttl = set.get("ttl").and_then(number_of).and_then(|t| u32::try_from(t).ok()).unwrap_or(0);
                for text in set.get("records").and_then(Value::as_array).into_iter().flatten().filter_map(|r| r.get("value")).filter_map(Value::as_str) {
                    let (content, priority) = zone_plain(kind, text);
                    out.push(ProviderRecord { id: format!("{name}/{kind}"), kind: kind.to_ascii_uppercase(), name: whole_name(name, zone), content, ttl, priority });
                }
            }
            let next = value.get("meta").and_then(|m| m.get("pagination")).and_then(|p| p.get("next_page")).and_then(number_of);
            if next.is_none() {
                return Ok(out);
            }
        }
        Err(Words::new("azworkspace-prov-too-many").arg("provider", ProviderId::Hetzner.name()).arg("count", PAGE_SIZE * MAX_PAGES as usize).arg("max", PAGE_SIZE * MAX_PAGES as usize))
    }

    fn add(&self, zone: &str, record: &Expected) -> Outcome<()> {
        let parts = parts_of(record, zone, ProviderId::Hetzner.min_ttl());
        let path = format!("/zones/{}/rrsets/{}/{}", safe_segment(zone)?, safe_segment(&parts.name)?, safe_segment(parts.kind)?);
        let existing = self.send(Method::Get, &path, &[], None)?;
        let mut body = json!({ "records": [{ "value": zone_value(&parts) }] });
        if existing.status == 404 {
            body["ttl"] = json!(parts.ttl);
        } else {
            self.link.expect(&existing, &RULES)?;
        }
        self.action(zone, &parts.name, parts.kind, "add_records", &body)
    }

    fn remove(&self, zone: &str, record: &ProviderRecord) -> Outcome<()> {
        let name = record.id.rsplit_once('/').map_or(record.name.as_str(), |(name, _)| name);
        // the value as the set holds it: read it back, so that the spelling is the provider's own
        let path = format!("/zones/{}/rrsets/{}/{}", safe_segment(zone)?, safe_segment(name)?, safe_segment(&record.kind)?);
        let reply = self.send(Method::Get, &path, &[], None)?;
        if reply.status == 404 {
            return Ok(());
        }
        let value = self.link.expect(&reply, &RULES)?;
        let held: Vec<String> = value
            .get("rrset")
            .and_then(|s| s.get("records"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|r| r.get("value").and_then(Value::as_str))
            .filter(|v| zone_plain(&record.kind, v) == (record.content.clone(), record.priority))
            .map(str::to_string)
            .collect();
        if held.is_empty() {
            return Ok(());
        }
        let records: Vec<Value> = held.iter().map(|v| json!({ "value": v })).collect();
        self.action(zone, name, &record.kind, "remove_records", &json!({ "records": records }))
    }
}

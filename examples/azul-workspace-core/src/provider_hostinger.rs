//! Hostinger DNS, with an API token the user made in the account.
//!
//! Written from the public OpenAPI text (`developers.hostinger.com`, the DNS section, fetched
//! 2026-12-09):
//!
//! - The token goes in `Authorization: Bearer <token>`.
//! - `GET /zones/{domain}` lists the record SETS: `name` (`@` for the domain), `type`, `ttl` and
//!   `records`, a list of `{ content, is_disabled }`.
//! - `PUT /zones/{domain}` takes `{ overwrite, zone: [{ name, ttl, type, records: [{ content }] }] }`.
//!   With `overwrite: false` the values are appended to the set and the set's TTL is updated; with
//!   `overwrite: true` the set is replaced by the values sent.
//! - `DELETE /zones/{domain}` takes `{ filters: [{ name, type }] }` and deletes every value of each
//!   set named. A single value is taken out by putting the set back without it.
//! - `POST /zones/{domain}/validate` takes the body of the `PUT` and answers `200`, or `422` with the
//!   reason. It changes nothing. The client asks it before every change.
//! - An error is `{ "message", "correlation_id" }`, a `422` also has `errors`.
//!
//! A set has no ids for its values, so the id of a record here is `name/TYPE`, as at Gandi.
//!
//! Where the real service may differ: the OpenAPI text does not say how a TXT or an MX value is
//! spelled. The client writes the zone-file spelling that the examples show (a host name with the
//! final dot, a TXT value in quotes, an MX value `priority host.`) and reads both spellings. If
//! the service wants another spelling, the `validate` call refuses it before anything is changed,
//! and the words show the provider's own message.

use azul_storage::transport::{HttpReply, Method};
use serde_json::{json, Value};

use crate::{
    dns_records::Expected,
    providers::{common_message, number_of, parts_of, safe_segment, whole_name, zone_plain, zone_value, Link, ProviderApi, ProviderId, ProviderRecord, Rules, SavedKey},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

static RULES: Rules = Rules { message: common_message, denied: |_| false };

/// One set as the provider shows it.
struct Set {
    name: String,
    kind: String,
    ttl: u32,
    values: Vec<String>,
}

/// The client: a link and the token.
pub struct Hostinger<'a> {
    link: Link<'a>,
    token: Secret,
}

impl<'a> Hostinger<'a> {
    /// A client for the token in `saved`.
    ///
    /// # Errors
    ///
    /// The saved key has no `token`.
    pub fn new(link: Link<'a>, saved: &SavedKey) -> Outcome<Hostinger<'a>> {
        Ok(Hostinger { link, token: saved.secret("token")? })
    }

    fn send(&self, method: Method, path: &str, body: Option<&Value>) -> Outcome<HttpReply> {
        self.link.send(method, path, &[], &[("Authorization", format!("Bearer {}", self.token.expose()))], body)
    }

    fn no_zone(zone: &str) -> Words {
        Words::new("azworkspace-prov-no-zone").arg("provider", ProviderId::Hostinger.name()).arg("domain", zone)
    }

    /// Every set of the zone.
    fn sets(&self, zone: &str) -> Outcome<Vec<Set>> {
        let reply = self.send(Method::Get, &format!("/zones/{}", safe_segment(zone)?), None)?;
        if reply.status == 404 {
            return Err(Self::no_zone(zone));
        }
        let value = self.link.expect(&reply, &RULES)?;
        let cap = self.link.limits().dns_records_per_answer.saturating_mul(32);
        let mut out = Vec::new();
        for item in value.as_array().into_iter().flatten().take(cap) {
            let (Some(name), Some(kind)) = (item.get("name").and_then(Value::as_str), item.get("type").and_then(Value::as_str)) else { continue };
            let ttl = item.get("ttl").and_then(number_of).and_then(|t| u32::try_from(t).ok()).unwrap_or(0);
            let values: Vec<String> = item
                .get("records")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|r| r.get("is_disabled").and_then(Value::as_bool) != Some(true))
                .filter_map(|r| r.get("content").and_then(Value::as_str))
                .map(str::to_string)
                .collect();
            if !values.is_empty() {
                out.push(Set { name: name.to_string(), kind: kind.to_ascii_uppercase(), ttl, values });
            }
        }
        Ok(out)
    }

    fn body(overwrite: bool, name: &str, kind: &str, ttl: u32, values: &[String]) -> Value {
        let records: Vec<Value> = values.iter().map(|v| json!({ "content": v })).collect();
        json!({ "overwrite": overwrite, "zone": [{ "name": name, "ttl": ttl, "type": kind, "records": records }] })
    }

    /// Asks the provider whether the body is good, then puts it in.
    fn put(&self, zone: &str, body: &Value) -> Outcome<()> {
        let path = format!("/zones/{}", safe_segment(zone)?);
        let checked = self.send(Method::Post, &format!("{path}/validate"), Some(body))?;
        self.link.expect(&checked, &RULES)?;
        let reply = self.send(Method::Put, &path, Some(body))?;
        self.link.expect(&reply, &RULES).map(|_| ())
    }
}

impl ProviderApi for Hostinger<'_> {
    fn id(&self) -> ProviderId {
        ProviderId::Hostinger
    }

    fn check(&self, zone: &str) -> Outcome<()> {
        self.sets(zone).map(|_| ())
    }

    fn records(&self, zone: &str) -> Outcome<Vec<ProviderRecord>> {
        let mut out = Vec::new();
        for set in self.sets(zone)? {
            for value in &set.values {
                let (content, priority) = zone_plain(&set.kind, value);
                out.push(ProviderRecord { id: format!("{}/{}", set.name, set.kind), kind: set.kind.clone(), name: whole_name(&set.name, zone), content, ttl: set.ttl, priority });
            }
        }
        Ok(out)
    }

    fn add(&self, zone: &str, record: &Expected) -> Outcome<()> {
        let parts = parts_of(record, zone, ProviderId::Hostinger.min_ttl());
        let value = zone_value(&parts);
        let sets = self.sets(zone)?;
        let held = sets.iter().find(|s| s.name == parts.name && s.kind == parts.kind);
        // a set keeps the TTL it has: the append would change it for the values of the user too
        let ttl = held.map_or(parts.ttl, |s| if s.ttl == 0 { parts.ttl } else { s.ttl });
        if held.is_some_and(|s| s.values.contains(&value)) {
            return Ok(());
        }
        self.put(zone, &Self::body(false, &parts.name, parts.kind, ttl, &[value]))
    }

    fn remove(&self, zone: &str, record: &ProviderRecord) -> Outcome<()> {
        let name = record.id.rsplit_once('/').map_or(record.name.as_str(), |(name, _)| name);
        let sets = self.sets(zone)?;
        let Some(set) = sets.iter().find(|s| s.name == name && s.kind == record.kind) else { return Ok(()) };
        let keep: Vec<String> = set.values.iter().filter(|v| zone_plain(&record.kind, v) != (record.content.clone(), record.priority)).cloned().collect();
        if keep.len() == set.values.len() {
            return Ok(());
        }
        if keep.is_empty() {
            let body = json!({ "filters": [{ "name": name, "type": record.kind }] });
            let reply = self.send(Method::Delete, &format!("/zones/{}", safe_segment(zone)?), Some(&body))?;
            self.link.expect(&reply, &RULES).map(|_| ())
        } else {
            self.put(zone, &Self::body(true, name, &record.kind, set.ttl, &keep))
        }
    }
}

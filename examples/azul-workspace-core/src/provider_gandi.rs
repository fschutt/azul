//! Gandi LiveDNS: the records of a domain, with a Personal Access Token the user made.
//!
//! Written from the public documentation (`api.gandi.net/docs/livedns`):
//!
//! - The token goes in `Authorization: Bearer <token>`. (The older `Apikey` header is
//!   deprecated and is not used.)
//! - `GET /livedns/domains/{fqdn}` is the domain (404: it is not in the account).
//! - `GET /livedns/domains/{fqdn}/records` lists the record SETS: `rrset_name` (`@` for the
//!   domain), `rrset_type`, `rrset_ttl` and `rrset_values`, a list of texts. It takes `page` and
//!   `per_page`.
//! - `GET`, `PUT` and `DELETE /livedns/domains/{fqdn}/records/{rrset_name}/{rrset_type}` read,
//!   replace and delete one set. `POST /records` creates one (409 when the set is there with
//!   other values). The smallest TTL is 300.
//! - The values are zone file text: a TXT value in quotes (cut into strings of 255 bytes), a host
//!   name with the final dot, an MX value `10 mail.example.org.`, a service value
//!   `priority weight port target.`.
//! - An error is `{ "cause", "code", "message", "object" }`.
//!
//! A record set has no ids for its values, so the id of a record here is `name/TYPE`, and a record
//! is added by putting its value into the set, and removed by putting the set back without it.

use azul_storage::transport::Method;
use serde_json::{json, Value};

use crate::{
    dns_records::Expected,
    providers::{common_message, number_of, parts_of, safe_segment, whole_name, zone_plain, zone_value, Link, ProviderApi, ProviderId, ProviderRecord, Rules, SavedKey},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// Record sets of one page.
pub const PAGE_SIZE: usize = 100;
/// Pages that are read: 20, so a zone with more than 2000 sets is refused.
pub const MAX_PAGES: u32 = 20;

static RULES: Rules = Rules { message: common_message, denied: |_| false };

/// The client: a link and the token.
pub struct Gandi<'a> {
    link: Link<'a>,
    token: Secret,
}

impl<'a> Gandi<'a> {
    /// A client for the token in `saved`.
    ///
    /// # Errors
    ///
    /// The saved key has no `token`.
    pub fn new(link: Link<'a>, saved: &SavedKey) -> Outcome<Gandi<'a>> {
        Ok(Gandi { link, token: saved.secret("token")? })
    }

    fn headers(&self) -> [(&'static str, String); 1] {
        [("Authorization", format!("Bearer {}", self.token.expose()))]
    }

    fn send(&self, method: Method, path: &str, query: &[(&str, String)], body: Option<&Value>) -> Outcome<azul_storage::transport::HttpReply> {
        self.link.send(method, path, query, &self.headers(), body)
    }

    /// The set `name/kind`: its TTL and values, or `None` when it is not there.
    fn set(&self, zone: &str, name: &str, kind: &str) -> Outcome<Option<(u32, Vec<String>)>> {
        let path = format!("/domains/{}/records/{}/{}", safe_segment(zone)?, safe_segment(name)?, safe_segment(kind)?);
        let reply = self.send(Method::Get, &path, &[], None)?;
        if reply.status == 404 {
            return Ok(None);
        }
        let value = self.link.expect(&reply, &RULES)?;
        let ttl = value.get("rrset_ttl").and_then(number_of).and_then(|t| u32::try_from(t).ok()).unwrap_or(0);
        let values = value.get("rrset_values").and_then(Value::as_array).map(|v| v.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
        Ok(Some((ttl, values)))
    }

    fn put(&self, zone: &str, name: &str, kind: &str, ttl: u32, values: &[String]) -> Outcome<()> {
        let path = format!("/domains/{}/records/{}/{}", safe_segment(zone)?, safe_segment(name)?, safe_segment(kind)?);
        let reply = self.send(Method::Put, &path, &[], Some(&json!({ "rrset_ttl": ttl, "rrset_values": values })))?;
        self.link.expect(&reply, &RULES).map(|_| ())
    }
}

impl ProviderApi for Gandi<'_> {
    fn id(&self) -> ProviderId {
        ProviderId::Gandi
    }

    fn check(&self, zone: &str) -> Outcome<()> {
        let reply = self.send(Method::Get, &format!("/domains/{}", safe_segment(zone)?), &[], None)?;
        if reply.status == 404 {
            return Err(Words::new("azworkspace-prov-no-zone").arg("provider", ProviderId::Gandi.name()).arg("domain", zone));
        }
        self.link.expect(&reply, &RULES).map(|_| ())
    }

    fn records(&self, zone: &str) -> Outcome<Vec<ProviderRecord>> {
        let mut out = Vec::new();
        for page in 1..=MAX_PAGES {
            let path = format!("/domains/{}/records", safe_segment(zone)?);
            let reply = self.send(Method::Get, &path, &[("per_page", PAGE_SIZE.to_string()), ("page", page.to_string())], None)?;
            let value = self.link.expect(&reply, &RULES)?;
            let sets = value.as_array().cloned().unwrap_or_default();
            for set in &sets {
                let (Some(name), Some(kind)) = (set.get("rrset_name").and_then(Value::as_str), set.get("rrset_type").and_then(Value::as_str)) else { continue };
                let kind = kind.to_ascii_uppercase();
                let ttl = set.get("rrset_ttl").and_then(number_of).and_then(|t| u32::try_from(t).ok()).unwrap_or(0);
                for text in set.get("rrset_values").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                    let (content, priority) = zone_plain(&kind, text);
                    out.push(ProviderRecord { id: format!("{name}/{kind}"), kind: kind.clone(), name: whole_name(name, zone), content, ttl, priority });
                }
            }
            if sets.len() < PAGE_SIZE {
                return Ok(out);
            }
        }
        Err(Words::new("azworkspace-prov-too-many").arg("provider", ProviderId::Gandi.name()).arg("count", PAGE_SIZE * MAX_PAGES as usize).arg("max", PAGE_SIZE * MAX_PAGES as usize))
    }

    fn add(&self, zone: &str, record: &Expected) -> Outcome<()> {
        let parts = parts_of(record, zone, ProviderId::Gandi.min_ttl());
        let value = zone_value(&parts);
        match self.set(zone, &parts.name, parts.kind)? {
            None => {
                let body = json!({ "rrset_name": parts.name, "rrset_type": parts.kind, "rrset_ttl": parts.ttl, "rrset_values": [value] });
                let reply = self.send(Method::Post, &format!("/domains/{}/records", safe_segment(zone)?), &[], Some(&body))?;
                self.link.expect(&reply, &RULES).map(|_| ())
            }
            Some((ttl, mut values)) => {
                if !values.contains(&value) {
                    values.push(value);
                }
                self.put(zone, &parts.name, parts.kind, if ttl == 0 { parts.ttl } else { ttl }, &values)
            }
        }
    }

    fn remove(&self, zone: &str, record: &ProviderRecord) -> Outcome<()> {
        let name = record.id.rsplit_once('/').map_or(record.name.as_str(), |(name, _)| name);
        let Some((ttl, values)) = self.set(zone, name, &record.kind)? else { return Ok(()) };
        let keep: Vec<String> = values.into_iter().filter(|v| zone_plain(&record.kind, v) != (record.content.clone(), record.priority)).collect();
        if keep.is_empty() {
            let path = format!("/domains/{}/records/{}/{}", safe_segment(zone)?, safe_segment(name)?, safe_segment(&record.kind)?);
            let reply = self.send(Method::Delete, &path, &[], None)?;
            self.link.expect(&reply, &RULES).map(|_| ())
        } else {
            self.put(zone, name, &record.kind, ttl, &keep)
        }
    }
}

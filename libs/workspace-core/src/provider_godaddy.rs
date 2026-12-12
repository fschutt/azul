//! GoDaddy Domains API v3: the DNS records of a domain, with a Personal Access Token the user made
//! in the developer dashboard.
//!
//! Written from the public OpenAPI text (`developer.godaddy.com/openapi/domains-v3.json`):
//!
//! - The token goes in `Authorization: Bearer <token>`. (The `sso-key` form of the older v1 API
//!   is not used.)
//! - `GET /zones/{zone}/dns-records` lists the records, `page` and `pageSize` and, with
//!   `totalRequired=true`, `totalItems` and `totalPages`. The answer is `{ items, links }`.
//! - A record has `recordId` (read only), `name` (relative to the zone, `@` for the zone), `type`,
//!   `data`, `ttl` (600 to 86400), `priority` (MX and SRV), and for a service record `service`,
//!   `protocol`, `port` and `weight`; `data` is then the target.
//! - `POST /zones/{zone}/dns-records` creates one (`201`), `PUT .../{recordId}` replaces one,
//!   `DELETE .../{recordId}` deletes one (`204`). Changes are made at once, no polling.
//! - SOA and NS records of GoDaddy cannot be changed (`409`).
//! - An error is `{ "name", "message", "correlationId", "details": [...] }`.
//!
//! Where the real service may differ: GoDaddy gives some keys no right to DNS; that answers `403`
//! and the words say to look at the key's rights.

use azul_storage::transport::{HttpReply, Method};
use serde_json::{json, Value};

use crate::{
    dns_records::Expected,
    providers::{common_message, number_of, parts_of, safe_segment, whole_name, Link, ProviderApi, ProviderId, ProviderRecord, Rules, SavedKey},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// Records of one page.
pub const PAGE_SIZE: usize = 100;
/// Pages that are read.
pub const MAX_PAGES: u32 = 40;

static RULES: Rules = Rules { message: common_message, denied: |_| false };

/// The client: a link and the token.
pub struct GoDaddy<'a> {
    link: Link<'a>,
    token: Secret,
}

impl<'a> GoDaddy<'a> {
    /// A client for the token in `saved`.
    ///
    /// # Errors
    ///
    /// The saved key has no `token`.
    pub fn new(link: Link<'a>, saved: &SavedKey) -> Outcome<GoDaddy<'a>> {
        Ok(GoDaddy { link, token: saved.secret("token")? })
    }

    fn send(&self, method: Method, path: &str, query: &[(&str, String)], body: Option<&Value>) -> Outcome<HttpReply> {
        self.link.send(method, path, query, &[("Authorization", format!("Bearer {}", self.token.expose()))], body)
    }
}

impl ProviderApi for GoDaddy<'_> {
    fn id(&self) -> ProviderId {
        ProviderId::GoDaddy
    }

    fn check(&self, zone: &str) -> Outcome<()> {
        let reply = self.send(Method::Get, &format!("/zones/{}/dns-records", safe_segment(zone)?), &[("pageSize", "1".to_string())], None)?;
        if reply.status == 404 {
            return Err(Words::new("azworkspace-prov-no-zone").arg("provider", ProviderId::GoDaddy.name()).arg("domain", zone));
        }
        self.link.expect(&reply, &RULES).map(|_| ())
    }

    fn records(&self, zone: &str) -> Outcome<Vec<ProviderRecord>> {
        let mut out = Vec::new();
        for page in 1..=MAX_PAGES {
            let path = format!("/zones/{}/dns-records", safe_segment(zone)?);
            let reply = self.send(Method::Get, &path, &[("pageSize", PAGE_SIZE.to_string()), ("page", page.to_string())], None)?;
            let value = self.link.expect(&reply, &RULES)?;
            let items = value.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
            for item in &items {
                let (Some(name), Some(kind)) = (item.get("name").and_then(Value::as_str), item.get("type").and_then(Value::as_str)) else { continue };
                let kind = kind.to_ascii_uppercase();
                let data = item.get("data").and_then(Value::as_str).unwrap_or_default();
                let priority = item.get("priority").and_then(number_of).and_then(|p| u16::try_from(p).ok());
                let host = |text: &str| text.trim().trim_end_matches('.').to_ascii_lowercase();
                let (whole, content) = match kind.as_str() {
                    "SRV" => {
                        let service = item.get("service").and_then(Value::as_str).unwrap_or_default();
                        let protocol = item.get("protocol").and_then(Value::as_str).unwrap_or_default();
                        let relative = if name == "@" { format!("{service}.{protocol}") } else { format!("{service}.{protocol}.{name}") };
                        let weight = item.get("weight").and_then(number_of).unwrap_or(0);
                        let port = item.get("port").and_then(number_of).unwrap_or(0);
                        (whole_name(&relative, zone), format!("{weight} {port} {}", host(data)))
                    }
                    "MX" | "CNAME" | "NS" | "PTR" => (whole_name(name, zone), host(data)),
                    _ => (whole_name(name, zone), data.to_string()),
                };
                out.push(ProviderRecord {
                    id: item.get("recordId").map(|id| id.as_str().map_or_else(|| id.to_string(), str::to_string)).unwrap_or_default(),
                    kind,
                    name: whole,
                    content,
                    ttl: item.get("ttl").and_then(number_of).and_then(|t| u32::try_from(t).ok()).unwrap_or(0),
                    priority,
                });
            }
            if items.len() < PAGE_SIZE {
                return Ok(out);
            }
        }
        Err(Words::new("azworkspace-prov-too-many").arg("provider", ProviderId::GoDaddy.name()).arg("count", PAGE_SIZE * MAX_PAGES as usize).arg("max", PAGE_SIZE * MAX_PAGES as usize))
    }

    fn add(&self, zone: &str, record: &Expected) -> Outcome<()> {
        let parts = parts_of(record, zone, ProviderId::GoDaddy.min_ttl());
        let ttl = parts.ttl.min(86_400);
        let body = match (parts.kind, &parts.service) {
            ("SRV", Some((weight, port, target))) => {
                // `_imaps._tcp.example.org` is the service `_imaps`, the protocol `_tcp` and the name `@`
                let labels: Vec<&str> = parts.name.split('.').collect();
                let (service, protocol, name) = match labels.as_slice() {
                    [service, protocol, rest @ ..] => ((*service).to_string(), (*protocol).to_string(), if rest.is_empty() { "@".to_string() } else { rest.join(".") }),
                    _ => (String::new(), String::new(), parts.name.clone()),
                };
                json!({ "name": name, "type": "SRV", "data": target, "ttl": ttl, "priority": parts.priority.unwrap_or(0), "service": service, "protocol": protocol, "port": port, "weight": weight })
            }
            ("MX", _) => json!({ "name": parts.name, "type": "MX", "data": parts.content, "ttl": ttl, "priority": parts.priority.unwrap_or(10) }),
            _ => json!({ "name": parts.name, "type": parts.kind, "data": parts.content, "ttl": ttl }),
        };
        let reply = self.send(Method::Post, &format!("/zones/{}/dns-records", safe_segment(zone)?), &[], Some(&body))?;
        self.link.expect(&reply, &RULES).map(|_| ())
    }

    fn remove(&self, zone: &str, record: &ProviderRecord) -> Outcome<()> {
        let path = format!("/zones/{}/dns-records/{}", safe_segment(zone)?, safe_segment(&record.id)?);
        let reply = self.send(Method::Delete, &path, &[], None)?;
        if reply.status == 404 {
            return Ok(());
        }
        self.link.expect(&reply, &RULES).map(|_| ())
    }
}

//! DigitalOcean: the API at `api.digitalocean.com/v2`, a token with custom scopes.
//!
//! What this file does, from the public API reference read on 2026-12-09 (see
//! `docs/digitalocean-vm.md` of the testbeds):
//!
//! - the catalog is `GET /sizes` and `GET /regions`; a size lists its places, and a place lists the
//!   sizes it can make now (that is the stock);
//! - a key is registered first (`POST /account/keys`), the Droplet names its id (`POST /droplets`);
//! - the answer is 202 with the Droplet, whose address is empty until it is made;
//! - there is no call for the reverse name: the name of a Droplet that is a full host name is its
//!   reverse name, so setting it is renaming the Droplet (the call is UNVERIFIED);
//! - an error is `{"id":"unprocessable_entity","message":"..."}`.
//!
//! DigitalOcean blocks the SMTP ports 25, 465 and 587 on every Droplet, with no way to lift it on
//! the official page. The picker says so before the order ([`super::facts`]).

use azul_storage::transport::{HttpReply, Method, Transport};
use serde_json::{json, Value};

use super::{
    api::{id_text, money_json, path_id, plain_text, public_v4, public_v6, retry_after, reverse_name, same_key, text_at, Api, ApiError, CreateStep, Endpoint, ErrorKind, Lost, MAX_PAGES},
    model::{Arch, CreateRequest, Deleted, ImageWish, Offer, Price, ProviderId, Rdns, Region, ServerState, ServerView, SizeInfo, Stock, Tax, TokenState, MAX_OFFERS},
    provider::{Created, VmProvider},
};
use crate::{
    limits::Limits,
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// The address of the API.
pub static DIGITALOCEAN_BASE: &str = "https://api.digitalocean.com/v2";

/// The tag every Droplet of the app carries: how a lost order is found again.
pub static APP_TAG: &str = "azworkspace";

/// The places of DigitalOcean: slug, city, country. The API does not give the country.
pub static PLACES: [(&str, &str, &str); 12] = [
    ("nyc1", "New York", "US"),
    ("nyc3", "New York", "US"),
    ("sfo2", "San Francisco", "US"),
    ("sfo3", "San Francisco", "US"),
    ("atl1", "Atlanta", "US"),
    ("tor1", "Toronto", "CA"),
    ("ams3", "Amsterdam", "NL"),
    ("fra1", "Frankfurt", "DE"),
    ("lon1", "London", "GB"),
    ("sgp1", "Singapore", "SG"),
    ("blr1", "Bangalore", "IN"),
    ("syd1", "Sydney", "AU"),
];

/// The failure of a DigitalOcean answer: `{"id":"unprocessable_entity","message":"..."}`.
fn failure(reply: &HttpReply) -> ApiError {
    let value: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
    let code = text_at(&value, &[&["id"]]).unwrap_or_default();
    let message = text_at(&value, &[&["message"]]).unwrap_or_default();
    ApiError::classify(reply.status, code, message, retry_after(reply))
}

/// The image slug of a system.
fn image_slug(image: ImageWish) -> &'static str {
    match image {
        ImageWish::Debian12 => "debian-12-x64",
        ImageWish::Ubuntu2404 => "ubuntu-24-04-x64",
    }
}

/// The public address of a kind (`v4` or `v6`) in `networks`.
fn public_address(value: &Value, kind: &str) -> Option<String> {
    value.get("networks")?.get(kind)?.as_array()?.iter().find(|n| n.get("type").and_then(Value::as_str) == Some("public")).and_then(|n| n.get("ip_address")).and_then(Value::as_str).map(str::to_string)
}

fn server_of(value: &Value) -> Option<ServerView> {
    let id = id_text(value.get("id")?)?;
    let name = plain_text(value.get("name")?.as_str()?, 63);
    let state = match value.get("status").and_then(Value::as_str)? {
        "new" => ServerState::Creating,
        "active" => ServerState::Running,
        "off" => ServerState::Stopped,
        other => ServerState::Broken(plain_text(other, 32)),
    };
    let ipv4 = public_address(value, "v4").as_deref().and_then(public_v4);
    let ipv6 = public_address(value, "v6").as_deref().and_then(public_v6);
    Some(ServerView { id, name, state, ipv4, ipv6 })
}

fn created_server(value: &Value) -> Option<ServerView> {
    server_of(value.get("droplet")?)
}

/// What registering the key came to.
enum KeyStep {
    Ready { id: Value, id_text: String, ours: bool },
    Stop(Words),
}

/// The DigitalOcean client.
pub struct DigitalOcean<'a> {
    api: Api<'a>,
}

impl<'a> DigitalOcean<'a> {
    /// A client at `endpoint`: the real service, or a simulator in a test.
    #[must_use]
    pub fn new(transport: &'a dyn Transport, token: Secret, endpoint: Endpoint, limits: Limits) -> DigitalOcean<'a> {
        DigitalOcean { api: Api::new(ProviderId::DigitalOcean, transport, token, endpoint, limits) }
    }

    /// A client of the real service.
    #[must_use]
    pub fn production(transport: &'a dyn Transport, token: Secret, limits: Limits) -> DigitalOcean<'a> {
        DigitalOcean::new(transport, token, Endpoint::production(DIGITALOCEAN_BASE), limits)
    }

    fn get(&self, path: &str, query: &[(&str, String)]) -> Outcome<Value> {
        self.api.call(Method::Get, path, query, None, failure)
    }

    /// Every page of a list: `links.pages.next` says whether there is another.
    fn list(&self, path: &str, key: &str, query: &[(&str, String)]) -> Outcome<Vec<Value>> {
        let mut items = Vec::new();
        for page in 1..=MAX_PAGES {
            let mut q: Vec<(&str, String)> = query.to_vec();
            q.push(("per_page", "200".to_string()));
            q.push(("page", page.to_string()));
            let value = self.get(path, &q)?;
            items.extend(value.get(key).and_then(Value::as_array).cloned().unwrap_or_default());
            let more = value.get("links").and_then(|l| l.get("pages")).and_then(|p| p.get("next")).and_then(Value::as_str).is_some_and(|next| !next.is_empty());
            if !more {
                break;
            }
        }
        Ok(items)
    }

    fn register_key(&self, request: &CreateRequest) -> KeyStep {
        let body = json!({ "name": request.name, "public_key": request.ssh_public_key });
        let reply = match self.api.send(Method::Post, "/account/keys", &[], Some(&body), &[]) {
            Ok(reply) => reply,
            Err(lost) => return KeyStep::Stop(lost.words()),
        };
        if reply.is_success() {
            let id = serde_json::from_slice::<Value>(&reply.body).ok().and_then(|v| v.get("ssh_key").and_then(|k| k.get("id")).cloned());
            return match id.as_ref().and_then(id_text) {
                Some(text) => KeyStep::Ready { id: id.unwrap_or(Value::Null), id_text: text, ours: true },
                None => KeyStep::Stop(Words::new("azworkspace-vm-answer-unreadable").arg("provider", ProviderId::DigitalOcean.display()).arg("status", reply.status)),
            };
        }
        let error = failure(&reply);
        if matches!(error.kind, ErrorKind::Duplicate | ErrorKind::Invalid) {
            // the same key is in the account already (an earlier Droplet): use it
            if let Ok(keys) = self.list("/account/keys", "ssh_keys", &[]) {
                let found = keys.iter().find(|k| k.get("public_key").and_then(Value::as_str).is_some_and(|text| same_key(text, &request.ssh_public_key)));
                if let Some(id) = found.and_then(|k| k.get("id")).cloned() {
                    if let Some(text) = id_text(&id) {
                        return KeyStep::Ready { id, id_text: text, ours: false };
                    }
                }
            }
        }
        KeyStep::Stop(self.api.failure_words(error))
    }

    fn drop_key(&self, id: &str) {
        if let Ok(id) = path_id(id) {
            let _ = self.api.send(Method::Delete, &format!("/account/keys/{id}"), &[], None, &[]);
        }
    }
}

/// The place of a slug: from the table, or the name the API gave with no country.
fn region_of(slug: &str, name: &str) -> Region {
    match PLACES.iter().find(|(id, _, _)| *id == slug) {
        Some((id, city, country)) => Region { id: (*id).to_string(), city: (*city).to_string(), country: (*country).to_string() },
        None => Region { id: plain_text(slug, 16), city: plain_text(name.trim_end_matches(|c: char| c.is_ascii_digit() || c == ' '), 48), country: String::new() },
    }
}

impl VmProvider for DigitalOcean<'_> {
    fn id(&self) -> ProviderId {
        ProviderId::DigitalOcean
    }

    fn verify_token(&self) -> Outcome<TokenState> {
        self.get("/droplets", &[("per_page", "1".to_string())])?;
        // a harmless write: a key with no content is refused by the validation of a token that may
        // write (422), and by the permission check of a token that may not (403)
        let probe = json!({ "name": "azl-probe", "public_key": "" });
        match self.api.send(Method::Post, "/account/keys", &[], Some(&probe), &[]) {
            Ok(reply) if reply.status == 403 => Ok(TokenState::ReadOnly),
            Ok(reply) if reply.status == 401 => Err(self.api.failure_words(failure(&reply))),
            Ok(_) => Ok(TokenState::Works),
            Err(lost) => Err(lost.words()),
        }
    }

    fn catalog(&self) -> Outcome<Vec<Offer>> {
        let regions = self.list("/regions", "regions", &[])?;
        let sizes = self.list("/sizes", "sizes", &[])?;
        let mut offers = Vec::new();
        for size in &sizes {
            let (Some(slug), Some(memory), Some(cpus), Some(disk)) = (size.get("slug").and_then(Value::as_str), size.get("memory").and_then(Value::as_u64), size.get("vcpus").and_then(Value::as_u64), size.get("disk").and_then(Value::as_u64)) else {
                continue;
            };
            // the basic shared sizes only: the dedicated and the memory-heavy ones are not a small mail server
            if !slug.starts_with("s-") {
                continue;
            }
            let info = SizeInfo { id: plain_text(slug, 32), cpus: u32::try_from(cpus).unwrap_or(0), memory_mb: u32::try_from(memory).unwrap_or(0), disk_gb: u32::try_from(disk).unwrap_or(0), arch: Arch::X86 };
            let Some(monthly) = size.get("price_monthly").and_then(money_json) else { continue };
            if !info.fits_mail() {
                continue;
            }
            let hourly = size.get("price_hourly").and_then(money_json);
            let size_available = size.get("available").and_then(Value::as_bool).unwrap_or(true);
            for place in size.get("regions").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                let Some(region) = regions.iter().find(|r| r.get("slug").and_then(Value::as_str) == Some(place)) else { continue };
                let region_available = region.get("available").and_then(Value::as_bool).unwrap_or(true);
                let lists_size = region.get("sizes").and_then(Value::as_array).is_some_and(|l| l.iter().any(|s| s.as_str() == Some(slug)));
                let stock = if size_available && region_available && lists_size { Stock::InStock } else { Stock::OutOfStock };
                let name = region.get("name").and_then(Value::as_str).unwrap_or(place);
                offers.push(Offer { provider: ProviderId::DigitalOcean, region: region_of(place, name), size: info.clone(), price: Price { monthly, currency: "USD".to_string(), hourly, tax: Tax::Excluded }, stock, ipv4_included: true });
            }
        }
        offers.sort_by(|a, b| a.price.monthly.cmp(&b.price.monthly).then_with(|| a.region.id.cmp(&b.region.id)).then_with(|| a.size.id.cmp(&b.size.id)));
        offers.truncate(MAX_OFFERS);
        Ok(offers)
    }

    fn takes_user_data(&self) -> bool {
        true
    }

    fn create(&self, request: &CreateRequest) -> Created {
        let (key, key_text, ours) = match self.register_key(request) {
            KeyStep::Ready { id, id_text, ours } => (id, id_text, ours),
            KeyStep::Stop(words) => return Created::Refused(words),
        };
        let mut body = json!({
            "name": request.name,
            "region": request.region,
            "size": request.size,
            "image": image_slug(request.image),
            "ssh_keys": [key],
            "ipv6": true,
            "monitoring": false,
            "backups": false,
            "tags": [APP_TAG],
        });
        if let Some(data) = &request.user_data {
            body["user_data"] = json!(data.expose());
        }
        // the one billed call: it is sent once and never again
        let sent = self.api.send(Method::Post, "/droplets", &[], Some(&body), &[]);
        match self.api.create_step(sent, failure, created_server) {
            CreateStep::Accepted(server) => Created::Accepted { server, key_id: ours.then_some(key_text) },
            CreateStep::Refused(words) => {
                if ours {
                    self.drop_key(&key_text);
                }
                Created::Refused(words)
            }
            CreateStep::Unknown(words) => Created::Unknown(words),
        }
    }

    fn view(&self, id: &str) -> Outcome<Option<ServerView>> {
        let id = path_id(id)?;
        let value = self.api.call_opt(Method::Get, &format!("/droplets/{id}"), &[], None, failure)?;
        Ok(value.and_then(|v| created_server(&v)))
    }

    fn find(&self, name: &str) -> Outcome<Option<ServerView>> {
        let list = self.list("/droplets", "droplets", &[("tag_name", APP_TAG.to_string())])?;
        Ok(list.iter().filter_map(server_of).find(|s| s.name == name))
    }

    fn set_rdns(&self, server: &ServerView, name: &str) -> Outcome<Rdns> {
        let name = reverse_name(name)?;
        let id = path_id(&server.id)?;
        // the reverse name of a Droplet is its name when that is a full host name
        let body = json!({ "type": "rename", "name": name });
        self.api.call(Method::Post, &format!("/droplets/{id}/actions"), &[], Some(&body), failure)?;
        Ok(Rdns::Set)
    }

    fn delete(&self, id: &str, key_id: Option<&str>) -> Outcome<Deleted> {
        let id = path_id(id)?;
        let reply = self.api.send(Method::Delete, &format!("/droplets/{id}"), &[], None, &[]).map_err(|lost: Lost| lost.words())?;
        let deleted = if reply.status == 404 {
            Deleted::AlreadyGone
        } else if reply.is_success() {
            Deleted::Done
        } else {
            return Err(self.api.failure_words(failure(&reply)));
        };
        if let Some(key) = key_id {
            self.drop_key(key);
        }
        Ok(deleted)
    }
}

#[cfg(test)]
#[path = "digitalocean_test.rs"]
mod digitalocean_test;

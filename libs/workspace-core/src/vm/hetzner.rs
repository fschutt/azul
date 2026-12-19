//! Hetzner Cloud: the API at `api.hetzner.cloud/v1`, a token of one project with Read & Write.
//!
//! What this file does, from the public API description read on 2026-12-09
//! (`docs.hetzner.cloud/cloud.spec.json`, see `docs/hetzner-cloud-vm.md` of the testbeds):
//!
//! - the catalog is `GET /server_types`, `GET /locations` and `GET /pricing` (the currency);
//! - a key is registered first (`POST /ssh_keys`), the server names its id (`POST /servers`):
//!   there is no inline key and no password is made;
//! - the answer is 201 with the server and an action; the state is read from `GET /servers/{id}`;
//! - the reverse name is the action `change_dns_ptr`;
//! - an error is `{"error":{"code","message"}}`: 412 `resource_unavailable` is "no stock".
//!
//! Prices are the net monthly price in the account's currency (the listed price has no VAT).
//! The token is in the `Authorization` header and nowhere else.

use azul_storage::transport::{HttpReply, Method, Transport};
use serde_json::{json, Value};

use super::{
    api::{
        id_text, money_json, path_id, plain_text, public_v4, public_v6, retry_after, reverse_name, same_key, text_at, Api, ApiError, CreateStep, Endpoint, ErrorKind, Lost, MAX_PAGES,
    },
    model::{Arch, CreateRequest, Deleted, ImageWish, Offer, Price, ProviderId, Rdns, Region, ServerState, ServerView, SizeInfo, Stock, Tax, TokenState, MAX_OFFERS},
    provider::{Created, VmProvider},
};
use crate::{
    limits::Limits,
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// The address of the API.
pub static HETZNER_BASE: &str = "https://api.hetzner.cloud/v1";

/// The failure of a Hetzner answer: `{"error":{"code":"resource_unavailable","message":"..."}}`.
fn failure(reply: &HttpReply) -> ApiError {
    let value: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
    let code = text_at(&value, &[&["error", "code"]]).unwrap_or_default();
    let message = text_at(&value, &[&["error", "message"]]).unwrap_or_default();
    ApiError::classify(reply.status, code, message, retry_after(reply))
}

/// The image name of a system.
fn image_name(image: ImageWish) -> &'static str {
    match image {
        ImageWish::Debian12 => "debian-12",
        ImageWish::Ubuntu2404 => "ubuntu-24.04",
    }
}

/// The server of a Hetzner JSON object.
fn server_of(value: &Value) -> Option<ServerView> {
    let id = id_text(value.get("id")?)?;
    let name = plain_text(value.get("name")?.as_str()?, 63);
    let state = match value.get("status").and_then(Value::as_str) {
        Some("initializing" | "starting" | "migrating" | "rebuilding") => ServerState::Creating,
        Some("running") => ServerState::Running,
        Some("off" | "stopping") => ServerState::Stopped,
        Some("deleting") => ServerState::Deleting,
        Some(other) => ServerState::Broken(plain_text(other, 32)),
        None => return None,
    };
    let net = value.get("public_net");
    let ipv4 = net.and_then(|n| n.get("ipv4")).and_then(|n| n.get("ip")).and_then(Value::as_str).and_then(public_v4);
    let ipv6 = net.and_then(|n| n.get("ipv6")).and_then(|n| n.get("ip")).and_then(Value::as_str).and_then(public_v6);
    Some(ServerView { id, name, state, ipv4, ipv6 })
}

/// The first server of a `{"server": {...}}` answer.
fn created_server(value: &Value) -> Option<ServerView> {
    server_of(value.get("server")?)
}

/// What registering the key came to.
enum KeyStep {
    /// The key is in the project under this id; `ours` is true when the app registered it just now.
    Ready { id: Value, id_text: String, ours: bool },
    /// Stop: nothing was ordered.
    Stop(Words),
}

/// The Hetzner Cloud client.
pub struct Hetzner<'a> {
    api: Api<'a>,
}

impl<'a> Hetzner<'a> {
    /// A client at `endpoint`: the real service, or a simulator in a test.
    #[must_use]
    pub fn new(transport: &'a dyn Transport, token: Secret, endpoint: Endpoint, limits: Limits) -> Hetzner<'a> {
        Hetzner { api: Api::new(ProviderId::Hetzner, transport, token, endpoint, limits) }
    }

    /// A client of the real service.
    #[must_use]
    pub fn production(transport: &'a dyn Transport, token: Secret, limits: Limits) -> Hetzner<'a> {
        Hetzner::new(transport, token, Endpoint::production(HETZNER_BASE), limits)
    }

    fn get(&self, path: &str, query: &[(&str, String)]) -> Outcome<Value> {
        self.api.call(Method::Get, path, query, None, failure)
    }

    /// The currency the account is billed in.
    fn currency(&self) -> Outcome<String> {
        let value = self.get("/pricing", &[])?;
        let currency = value.get("pricing").and_then(|p| p.get("currency")).and_then(Value::as_str).unwrap_or_default();
        if currency.len() == 3 && currency.bytes().all(|b| b.is_ascii_uppercase()) {
            Ok(currency.to_string())
        } else {
            Err(Words::new("azworkspace-vm-answer-unreadable").arg("provider", ProviderId::Hetzner.display()).arg("status", 200))
        }
    }

    fn locations(&self) -> Outcome<Vec<Region>> {
        let value = self.get("/locations", &[])?;
        let list = value.get("locations").and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(list
            .iter()
            .filter_map(|l| {
                let id = l.get("name")?.as_str()?;
                Some(Region { id: plain_text(id, 32), city: plain_text(l.get("city").and_then(Value::as_str).unwrap_or(id), 48), country: plain_text(l.get("country").and_then(Value::as_str).unwrap_or_default(), 2).to_ascii_uppercase() })
            })
            .collect())
    }

    /// The offers of one server type: one per place it has a price for.
    fn offers_of(kind: &Value, regions: &[Region], currency: &str) -> Vec<Offer> {
        let (Some(name), Some(cores), Some(memory), Some(disk)) = (kind.get("name").and_then(Value::as_str), kind.get("cores").and_then(Value::as_u64), kind.get("memory").and_then(Value::as_f64), kind.get("disk").and_then(Value::as_u64)) else {
            return Vec::new();
        };
        if kind.get("deprecated").and_then(Value::as_bool).unwrap_or(false) {
            return Vec::new();
        }
        let arch = match kind.get("architecture").and_then(Value::as_str) {
            Some("x86") => Arch::X86,
            Some("arm") => Arch::Arm,
            _ => Arch::Unknown,
        };
        let size = SizeInfo { id: plain_text(name, 32), cpus: u32::try_from(cores).unwrap_or(0), memory_mb: (memory * 1024.0).round() as u32, disk_gb: u32::try_from(disk).unwrap_or(0), arch };
        if !size.fits_mail() {
            return Vec::new();
        }
        let places = kind.get("locations").and_then(Value::as_array);
        let mut out = Vec::new();
        for price in kind.get("prices").and_then(Value::as_array).into_iter().flatten() {
            let Some(place) = price.get("location").and_then(Value::as_str) else { continue };
            let Some(region) = regions.iter().find(|r| r.id == place) else { continue };
            let Some(monthly) = price.get("price_monthly").and_then(|p| p.get("net")).and_then(money_json) else { continue };
            let hourly = price.get("price_hourly").and_then(|p| p.get("net")).and_then(money_json);
            let stock = match places.and_then(|l| l.iter().find(|x| x.get("name").and_then(Value::as_str) == Some(place))) {
                Some(entry) => match entry.get("available").and_then(Value::as_bool) {
                    Some(true) => Stock::InStock,
                    Some(false) => Stock::OutOfStock,
                    None => Stock::Unknown,
                },
                // a list of places that exists and does not name this one: not sold there
                None if places.is_some() => Stock::OutOfStock,
                None => Stock::Unknown,
            };
            out.push(Offer { provider: ProviderId::Hetzner, region: region.clone(), size: size.clone(), price: Price { monthly, currency: currency.to_string(), hourly, tax: Tax::Excluded }, stock, ipv4_included: true });
        }
        out
    }

    /// Puts the key into the project, or finds it there when it is there already.
    fn register_key(&self, request: &CreateRequest) -> KeyStep {
        let body = json!({ "name": request.name, "public_key": request.ssh_public_key, "labels": { "managed-by": "azworkspace" } });
        let sent = self.api.send(Method::Post, "/ssh_keys", &[], Some(&body), &[]);
        let reply = match sent {
            Ok(reply) => reply,
            Err(lost) => return KeyStep::Stop(lost.words()),
        };
        if reply.is_success() {
            let id = serde_json::from_slice::<Value>(&reply.body).ok().and_then(|v| v.get("ssh_key").and_then(|k| k.get("id")).cloned());
            return match id.as_ref().and_then(id_text) {
                Some(text) => KeyStep::Ready { id: id.unwrap_or(Value::Null), id_text: text, ours: true },
                None => KeyStep::Stop(Words::new("azworkspace-vm-answer-unreadable").arg("provider", ProviderId::Hetzner.display()).arg("status", reply.status)),
            };
        }
        let error = failure(&reply);
        if error.kind == ErrorKind::Duplicate {
            // the same key is in the project already (an earlier server): use it, and do not delete it later
            if let Some(found) = self.find_key(&request.ssh_public_key) {
                return found;
            }
        }
        KeyStep::Stop(self.api.failure_words(error))
    }

    fn find_key(&self, line: &str) -> Option<KeyStep> {
        for page in 1..=MAX_PAGES {
            let value = self.get("/ssh_keys", &[("per_page", "50".to_string()), ("page", page.to_string())]).ok()?;
            for key in value.get("ssh_keys").and_then(Value::as_array).into_iter().flatten() {
                if key.get("public_key").and_then(Value::as_str).is_some_and(|k| same_key(k, line)) {
                    let id = key.get("id")?.clone();
                    let text = id_text(&id)?;
                    return Some(KeyStep::Ready { id, id_text: text, ours: false });
                }
            }
            value.get("meta").and_then(|m| m.get("pagination")).and_then(|p| p.get("next_page")).and_then(Value::as_u64)?;
        }
        None
    }

    /// Takes back a key the app registered when the order was refused: nothing uses it.
    fn drop_key(&self, id: &str) {
        if let Ok(id) = path_id(id) {
            let _ = self.api.send(Method::Delete, &format!("/ssh_keys/{id}"), &[], None, &[]);
        }
    }
}

impl VmProvider for Hetzner<'_> {
    fn id(&self) -> ProviderId {
        ProviderId::Hetzner
    }

    fn verify_token(&self) -> Outcome<TokenState> {
        self.get("/servers", &[("per_page", "1".to_string())])?;
        // a harmless write: a key with no content is refused by the validation of a token that may
        // write (422), and by the permission check of a token that may only read (403)
        let probe = json!({ "name": "azl-probe", "public_key": "" });
        match self.api.send(Method::Post, "/ssh_keys", &[], Some(&probe), &[]) {
            Ok(reply) if reply.status == 403 => Ok(TokenState::ReadOnly),
            Ok(reply) if reply.status == 401 => Err(self.api.failure_words(failure(&reply))),
            Ok(_) => Ok(TokenState::Works),
            Err(lost) => Err(lost.words()),
        }
    }

    fn catalog(&self) -> Outcome<Vec<Offer>> {
        let currency = self.currency()?;
        let regions = self.locations()?;
        let mut offers = Vec::new();
        let mut page = 1u64;
        for _ in 0..MAX_PAGES {
            let value = self.get("/server_types", &[("per_page", "50".to_string()), ("page", page.to_string())])?;
            for kind in value.get("server_types").and_then(Value::as_array).into_iter().flatten() {
                offers.extend(Hetzner::offers_of(kind, &regions, &currency));
            }
            match value.get("meta").and_then(|m| m.get("pagination")).and_then(|p| p.get("next_page")).and_then(Value::as_u64) {
                Some(next) if next > page => page = next,
                _ => break,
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
            "server_type": request.size,
            "location": request.region,
            "image": image_name(request.image),
            "ssh_keys": [key],
            "start_after_create": true,
            "public_net": { "enable_ipv4": true, "enable_ipv6": true },
            "labels": { "managed-by": "azworkspace" },
        });
        if let Some(data) = &request.user_data {
            body["user_data"] = json!(data.expose());
        }
        // the one billed call: it is sent once and never again
        let sent = self.api.send(Method::Post, "/servers", &[], Some(&body), &[]);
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
        let value = self.api.call_opt(Method::Get, &format!("/servers/{id}"), &[], None, failure)?;
        Ok(value.and_then(|v| created_server(&v)))
    }

    fn find(&self, name: &str) -> Outcome<Option<ServerView>> {
        let value = self.get("/servers", &[("name", name.to_string()), ("per_page", "50".to_string())])?;
        Ok(value.get("servers").and_then(Value::as_array).into_iter().flatten().filter_map(server_of).find(|s| s.name == name))
    }

    fn set_rdns(&self, server: &ServerView, name: &str) -> Outcome<Rdns> {
        let name = reverse_name(name)?;
        let id = path_id(&server.id)?;
        let Some(address) = server.ipv4 else { return Err(Words::new("azworkspace-vm-rdns-no-server")) };
        let body = json!({ "ip": address.to_string(), "dns_ptr": name });
        self.api.call(Method::Post, &format!("/servers/{id}/actions/change_dns_ptr"), &[], Some(&body), failure)?;
        Ok(Rdns::Set)
    }

    fn delete(&self, id: &str, key_id: Option<&str>) -> Outcome<Deleted> {
        let id = path_id(id)?;
        let reply = self.api.send(Method::Delete, &format!("/servers/{id}"), &[], None, &[]).map_err(|lost: Lost| lost.words())?;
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
#[path = "hetzner_test.rs"]
mod hetzner_test;

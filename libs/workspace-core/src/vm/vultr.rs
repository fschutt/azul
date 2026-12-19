//! Vultr: the API at `api.vultr.com/v2`, a key of the user's account (Vultr has no permission
//! finer than "the user's rights", so the app says so before the key is pasted).
//!
//! The documentation pages of Vultr answered 403 to the reading tool on 2026-12-09. What this file
//! does comes from a mirror of Vultr's OpenAPI description and the `govultr` client source (see
//! `docs/vultr-vm.md` of the testbeds), and the parts that were not confirmed are marked
//! UNVERIFIED there:
//!
//! - the catalog is `GET /plans?type=vc2` and `GET /regions`; a plan lists its places;
//! - the system is found by name in `GET /os` (the ids are not written into the app);
//! - a key is registered first (`POST /ssh-keys`), the instance names its id (`POST /instances`);
//! - the answer is 202 with the instance, whose address is `0.0.0.0` until it is made;
//! - the reverse name is `POST /instances/{id}/ipv4/reverse`;
//! - an error is `{"error":"text","status":401}`.

use azul_storage::transport::{HttpReply, Method, Transport};
use base64::Engine as _;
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
pub static VULTR_BASE: &str = "https://api.vultr.com/v2";

/// The failure of a Vultr answer: `{"error":"Invalid API token.","status":401}`.
fn failure(reply: &HttpReply) -> ApiError {
    let value: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
    let message = text_at(&value, &[&["error"], &["error", "message"]]).unwrap_or_default();
    ApiError::classify(reply.status, "", message, retry_after(reply))
}

/// The server of a Vultr instance object.
fn server_of(value: &Value) -> Option<ServerView> {
    let id = id_text(value.get("id")?)?;
    let name = plain_text(value.get("label").and_then(Value::as_str).unwrap_or_default(), 63);
    let status = value.get("status").and_then(Value::as_str)?;
    let power = value.get("power_status").and_then(Value::as_str).unwrap_or_default();
    let server = value.get("server_status").and_then(Value::as_str).unwrap_or_default();
    let state = match status {
        "pending" | "resizing" => ServerState::Creating,
        "active" if power == "stopped" => ServerState::Stopped,
        "active" if power == "running" && (server == "ok" || server.is_empty()) => ServerState::Running,
        "active" => ServerState::Creating,
        other => ServerState::Broken(plain_text(other, 32)),
    };
    let ipv4 = value.get("main_ip").and_then(Value::as_str).and_then(public_v4);
    let ipv6 = value.get("v6_main_ip").and_then(Value::as_str).and_then(public_v6);
    Some(ServerView { id, name, state, ipv4, ipv6 })
}

fn created_server(value: &Value) -> Option<ServerView> {
    server_of(value.get("instance")?)
}

/// What registering the key came to.
enum KeyStep {
    Ready { id: String, ours: bool },
    Stop(Words),
}

/// The Vultr client.
pub struct Vultr<'a> {
    api: Api<'a>,
}

impl<'a> Vultr<'a> {
    /// A client at `endpoint`: the real service, or a simulator in a test.
    #[must_use]
    pub fn new(transport: &'a dyn Transport, token: Secret, endpoint: Endpoint, limits: Limits) -> Vultr<'a> {
        Vultr { api: Api::new(ProviderId::Vultr, transport, token, endpoint, limits) }
    }

    /// A client of the real service.
    #[must_use]
    pub fn production(transport: &'a dyn Transport, token: Secret, limits: Limits) -> Vultr<'a> {
        Vultr::new(transport, token, Endpoint::production(VULTR_BASE), limits)
    }

    fn get(&self, path: &str, query: &[(&str, String)]) -> Outcome<Value> {
        self.api.call(Method::Get, path, query, None, failure)
    }

    /// Every page of a list, by the cursor in `meta.links.next`.
    fn list(&self, path: &str, key: &str, query: &[(&str, String)]) -> Outcome<Vec<Value>> {
        let mut items = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let mut q: Vec<(&str, String)> = query.to_vec();
            q.push(("per_page", "500".to_string()));
            if let Some(c) = &cursor {
                q.push(("cursor", c.clone()));
            }
            let value = self.get(path, &q)?;
            items.extend(value.get(key).and_then(Value::as_array).cloned().unwrap_or_default());
            cursor = value.get("meta").and_then(|m| m.get("links")).and_then(|l| l.get("next")).and_then(Value::as_str).filter(|c| !c.is_empty()).map(str::to_string);
            if cursor.is_none() {
                break;
            }
        }
        Ok(items)
    }

    fn regions(&self) -> Outcome<Vec<Region>> {
        Ok(self
            .list("/regions", "regions", &[])?
            .iter()
            .filter_map(|r| {
                let id = r.get("id")?.as_str()?;
                Some(Region { id: plain_text(id, 16), city: plain_text(r.get("city").and_then(Value::as_str).unwrap_or(id), 48), country: plain_text(r.get("country").and_then(Value::as_str).unwrap_or_default(), 2).to_ascii_uppercase() })
            })
            .collect())
    }

    /// The id of the operating system for `image`, found by name in the public list.
    fn os_id(&self, image: ImageWish) -> Outcome<u64> {
        let wanted = match image {
            ImageWish::Debian12 => "debian 12",
            ImageWish::Ubuntu2404 => "ubuntu 24.04",
        };
        for system in self.list("/os", "os", &[])? {
            let name = system.get("name").and_then(Value::as_str).unwrap_or_default().to_ascii_lowercase();
            let arch = system.get("arch").and_then(Value::as_str).unwrap_or("x64");
            if name.contains(wanted) && arch == "x64" {
                if let Some(id) = system.get("id").and_then(Value::as_u64) {
                    return Ok(id);
                }
            }
        }
        Err(Words::new("azworkspace-vm-image-missing").arg("provider", ProviderId::Vultr.display()).arg("image", image.display()))
    }

    fn register_key(&self, request: &CreateRequest) -> KeyStep {
        let body = json!({ "name": request.name, "ssh_key": request.ssh_public_key });
        let reply = match self.api.send(Method::Post, "/ssh-keys", &[], Some(&body), &[]) {
            Ok(reply) => reply,
            Err(lost) => return KeyStep::Stop(lost.words()),
        };
        if reply.is_success() {
            let id = serde_json::from_slice::<Value>(&reply.body).ok().and_then(|v| v.get("ssh_key").and_then(|k| k.get("id")).and_then(id_text));
            return match id {
                Some(id) => KeyStep::Ready { id, ours: true },
                None => KeyStep::Stop(Words::new("azworkspace-vm-answer-unreadable").arg("provider", ProviderId::Vultr.display()).arg("status", reply.status)),
            };
        }
        let error = failure(&reply);
        if matches!(error.kind, ErrorKind::Duplicate | ErrorKind::Invalid) {
            // the same key may be in the account already (an earlier server): use it
            if let Ok(keys) = self.list("/ssh-keys", "ssh_keys", &[]) {
                let found = keys.iter().find(|k| k.get("ssh_key").and_then(Value::as_str).is_some_and(|text| same_key(text, &request.ssh_public_key)));
                if let Some(id) = found.and_then(|k| k.get("id")).and_then(id_text) {
                    return KeyStep::Ready { id, ours: false };
                }
            }
        }
        KeyStep::Stop(self.api.failure_words(error))
    }

    fn drop_key(&self, id: &str) {
        if let Ok(id) = path_id(id) {
            let _ = self.api.send(Method::Delete, &format!("/ssh-keys/{id}"), &[], None, &[]);
        }
    }
}

impl VmProvider for Vultr<'_> {
    fn id(&self) -> ProviderId {
        ProviderId::Vultr
    }

    fn verify_token(&self) -> Outcome<TokenState> {
        // the key carries the rights of its user: there is no read-only key to tell apart
        self.get("/account", &[])?;
        Ok(TokenState::Works)
    }

    fn catalog(&self) -> Outcome<Vec<Offer>> {
        let regions = self.regions()?;
        let mut offers = Vec::new();
        for plan in self.list("/plans", "plans", &[("type", "vc2".to_string())])? {
            let (Some(id), Some(cpus), Some(ram), Some(disk)) = (plan.get("id").and_then(Value::as_str), plan.get("vcpu_count").and_then(Value::as_u64), plan.get("ram").and_then(Value::as_u64), plan.get("disk").and_then(Value::as_u64)) else {
                continue;
            };
            let size = SizeInfo { id: plain_text(id, 32), cpus: u32::try_from(cpus).unwrap_or(0), memory_mb: u32::try_from(ram).unwrap_or(0), disk_gb: u32::try_from(disk).unwrap_or(0), arch: Arch::X86 };
            let Some(monthly) = plan.get("monthly_cost").and_then(money_json) else { continue };
            if !size.fits_mail() {
                continue;
            }
            let hourly = plan.get("hourly_cost").and_then(money_json);
            // the plan of 2.50 USD has no IPv4 address; from 3.50 USD one is included
            let ipv4_included = monthly.micros() >= 3_500_000;
            for place in plan.get("locations").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                if let Some(region) = regions.iter().find(|r| r.id == place) {
                    offers.push(Offer { provider: ProviderId::Vultr, region: region.clone(), size: size.clone(), price: Price { monthly, currency: "USD".to_string(), hourly, tax: Tax::Excluded }, stock: Stock::Unknown, ipv4_included });
                }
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
        // everything that can be asked is asked before anything is made
        let os_id = match self.os_id(request.image) {
            Ok(id) => id,
            Err(words) => return Created::Refused(words),
        };
        let (key, ours) = match self.register_key(request) {
            KeyStep::Ready { id, ours } => (id, ours),
            KeyStep::Stop(words) => return Created::Refused(words),
        };
        let mut body = json!({
            "region": request.region,
            "plan": request.size,
            "os_id": os_id,
            "label": request.name,
            "hostname": request.name,
            "sshkey_id": [key],
            "enable_ipv6": true,
            "backups": "disabled",
        });
        if let Some(data) = &request.user_data {
            // Vultr takes the user data in base64
            body["user_data"] = json!(base64::engine::general_purpose::STANDARD.encode(data.expose()));
        }
        // the one billed call: it is sent once and never again
        let sent = self.api.send(Method::Post, "/instances", &[], Some(&body), &[]);
        match self.api.create_step(sent, failure, created_server) {
            CreateStep::Accepted(server) => Created::Accepted { server, key_id: ours.then_some(key) },
            CreateStep::Refused(words) => {
                if ours {
                    self.drop_key(&key);
                }
                Created::Refused(words)
            }
            CreateStep::Unknown(words) => Created::Unknown(words),
        }
    }

    fn view(&self, id: &str) -> Outcome<Option<ServerView>> {
        let id = path_id(id)?;
        let value = self.api.call_opt(Method::Get, &format!("/instances/{id}"), &[], None, failure)?;
        Ok(value.and_then(|v| created_server(&v)))
    }

    fn find(&self, name: &str) -> Outcome<Option<ServerView>> {
        let list = self.list("/instances", "instances", &[("label", name.to_string())])?;
        Ok(list.iter().filter_map(server_of).find(|s| s.name == name))
    }

    fn set_rdns(&self, server: &ServerView, name: &str) -> Outcome<Rdns> {
        let name = reverse_name(name)?;
        let id = path_id(&server.id)?;
        let Some(address) = server.ipv4 else { return Err(Words::new("azworkspace-vm-rdns-no-server")) };
        let body = json!({ "ip": address.to_string(), "reverse": name });
        self.api.call(Method::Post, &format!("/instances/{id}/ipv4/reverse"), &[], Some(&body), failure)?;
        Ok(Rdns::Set)
    }

    fn delete(&self, id: &str, key_id: Option<&str>) -> Outcome<Deleted> {
        let id = path_id(id)?;
        let reply = self.api.send(Method::Delete, &format!("/instances/{id}"), &[], None, &[]).map_err(|lost: Lost| lost.words())?;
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
#[path = "vultr_test.rs"]
mod vultr_test;

//! Linode (Akamai Cloud): the API at `api.linode.com/v4`, a personal access token with read and
//! write for Linodes and IPs.
//!
//! What this file does, from the public API reference read on 2026-12-09 (see
//! `docs/linode-vm.md` of the testbeds):
//!
//! - the catalog is `GET /linode/types` and `GET /regions`; a type may have its own price in a place;
//! - the key goes into the create call itself (`authorized_keys`): no registration step, no
//!   password, so there is no key to take back;
//! - the answer is 200 (not 201) with the Linode; the address is in `ipv4`;
//! - the reverse name is `PUT /networking/ips/{address}` and needs the address record first;
//! - an error is `{"errors":[{"field":"label","reason":"..."}]}`;
//! - creating a Linode is limited to 20 calls in 15 seconds.

use azul_storage::transport::{HttpReply, Method, Transport};
use serde_json::{json, Value};

use super::{
    api::{id_text, money_json, path_id, plain_text, public_v4, public_v6, retry_after, reverse_name, Api, ApiError, CreateStep, Endpoint, Lost, MAX_PAGES},
    model::{Arch, CreateRequest, Deleted, ImageWish, Offer, Price, ProviderId, Rdns, Region, ServerState, ServerView, SizeInfo, Stock, Tax, TokenState, MAX_OFFERS},
    provider::{Created, VmProvider},
};
use crate::{
    limits::Limits,
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// The address of the API.
pub static LINODE_BASE: &str = "https://api.linode.com/v4";

/// The tag every Linode of the app carries.
pub static APP_TAG: &str = "azworkspace";

/// The failure of a Linode answer: `{"errors":[{"field":"label","reason":"..."}]}`.
fn failure(reply: &HttpReply) -> ApiError {
    let value: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
    let first = value.get("errors").and_then(Value::as_array).and_then(|e| e.first());
    let field = first.and_then(|e| e.get("field")).and_then(Value::as_str).unwrap_or_default();
    let reason = first.and_then(|e| e.get("reason")).and_then(Value::as_str).unwrap_or_default();
    ApiError::classify(reply.status, field, reason, retry_after(reply))
}

/// The image id of a system.
fn image_id(image: ImageWish) -> &'static str {
    match image {
        ImageWish::Debian12 => "linode/debian12",
        ImageWish::Ubuntu2404 => "linode/ubuntu24.04",
    }
}

fn server_of(value: &Value) -> Option<ServerView> {
    let id = id_text(value.get("id")?)?;
    let name = plain_text(value.get("label").and_then(Value::as_str).unwrap_or_default(), 63);
    let state = match value.get("status").and_then(Value::as_str)? {
        "provisioning" | "booting" | "rebooting" | "busy" | "migrating" | "rebuilding" | "cloning" | "restoring" => ServerState::Creating,
        "running" => ServerState::Running,
        "offline" | "stopped" | "shutting_down" => ServerState::Stopped,
        "deleting" => ServerState::Deleting,
        other => ServerState::Broken(plain_text(other, 32)),
    };
    let ipv4 = value.get("ipv4").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).find_map(public_v4);
    let ipv6 = value.get("ipv6").and_then(Value::as_str).and_then(public_v6);
    Some(ServerView { id, name, state, ipv4, ipv6 })
}

/// The Linode of a create answer: the object itself.
fn created_server(value: &Value) -> Option<ServerView> {
    server_of(value)
}

/// The Linode client.
pub struct Linode<'a> {
    api: Api<'a>,
}

impl<'a> Linode<'a> {
    /// A client at `endpoint`: the real service, or a simulator in a test.
    #[must_use]
    pub fn new(transport: &'a dyn Transport, token: Secret, endpoint: Endpoint, limits: Limits) -> Linode<'a> {
        Linode { api: Api::new(ProviderId::Linode, transport, token, endpoint, limits) }
    }

    /// A client of the real service.
    #[must_use]
    pub fn production(transport: &'a dyn Transport, token: Secret, limits: Limits) -> Linode<'a> {
        Linode::new(transport, token, Endpoint::production(LINODE_BASE), limits)
    }

    fn get(&self, path: &str, query: &[(&str, String)]) -> Outcome<Value> {
        self.api.call(Method::Get, path, query, None, failure)
    }

    /// Every page of a list: `pages` says how many there are.
    fn list(&self, path: &str) -> Outcome<Vec<Value>> {
        let mut items = Vec::new();
        for page in 1..=MAX_PAGES {
            let value = self.get(path, &[("page_size", "100".to_string()), ("page", page.to_string())])?;
            items.extend(value.get("data").and_then(Value::as_array).cloned().unwrap_or_default());
            let pages = value.get("pages").and_then(Value::as_u64).unwrap_or(1);
            if (page as u64) >= pages {
                break;
            }
        }
        Ok(items)
    }
}

impl VmProvider for Linode<'_> {
    fn id(&self) -> ProviderId {
        ProviderId::Linode
    }

    fn verify_token(&self) -> Outcome<TokenState> {
        // a token with no write right is told on the first call that needs it: the 403 of the
        // order says which right is missing
        self.get("/linode/instances", &[("page_size", "25".to_string())])?;
        Ok(TokenState::Works)
    }

    fn catalog(&self) -> Outcome<Vec<Offer>> {
        let regions = self.list("/regions")?;
        let types = self.list("/linode/types")?;
        let mut offers = Vec::new();
        for kind in &types {
            let class = kind.get("class").and_then(Value::as_str).unwrap_or_default();
            if !matches!(class, "nanode" | "standard") {
                continue;
            }
            let (Some(id), Some(memory), Some(cpus), Some(disk)) = (kind.get("id").and_then(Value::as_str), kind.get("memory").and_then(Value::as_u64), kind.get("vcpus").and_then(Value::as_u64), kind.get("disk").and_then(Value::as_u64)) else {
                continue;
            };
            // the disk is given in MB
            let size = SizeInfo { id: plain_text(id, 32), cpus: u32::try_from(cpus).unwrap_or(0), memory_mb: u32::try_from(memory).unwrap_or(0), disk_gb: u32::try_from(disk / 1024).unwrap_or(0), arch: Arch::X86 };
            if !size.fits_mail() {
                continue;
            }
            let base = kind.get("price").and_then(|p| p.get("monthly")).and_then(money_json);
            let base_hourly = kind.get("price").and_then(|p| p.get("hourly")).and_then(money_json);
            for region in &regions {
                let Some(place) = region.get("id").and_then(Value::as_str) else { continue };
                let has_linodes = region.get("capabilities").and_then(Value::as_array).is_some_and(|c| c.iter().any(|x| x.as_str() == Some("Linodes")));
                if !has_linodes {
                    continue;
                }
                // a place may have its own price for the type
                let own = kind.get("region_prices").and_then(Value::as_array).and_then(|l| l.iter().find(|p| p.get("id").and_then(Value::as_str) == Some(place)));
                let monthly = own.and_then(|p| p.get("monthly")).and_then(money_json).or(base);
                let hourly = own.and_then(|p| p.get("hourly")).and_then(money_json).or(base_hourly);
                let Some(monthly) = monthly else { continue };
                let label = region.get("label").and_then(Value::as_str).unwrap_or(place);
                let city = label.split(',').next().unwrap_or(label).trim();
                let country = region.get("country").and_then(Value::as_str).unwrap_or_default();
                let up = region.get("status").and_then(Value::as_str) == Some("ok");
                offers.push(Offer {
                    provider: ProviderId::Linode,
                    region: Region { id: plain_text(place, 24), city: plain_text(city, 48), country: plain_text(country, 2).to_ascii_uppercase() },
                    size: size.clone(),
                    price: Price { monthly, currency: "USD".to_string(), hourly, tax: Tax::Excluded },
                    // Linode has no stock list: a place that is up can be ordered from, and the order says when it cannot
                    stock: if up { Stock::Unknown } else { Stock::OutOfStock },
                    ipv4_included: true,
                });
            }
        }
        offers.sort_by(|a, b| a.price.monthly.cmp(&b.price.monthly).then_with(|| a.region.id.cmp(&b.region.id)).then_with(|| a.size.id.cmp(&b.size.id)));
        offers.truncate(MAX_OFFERS);
        Ok(offers)
    }

    fn create(&self, request: &CreateRequest) -> Created {
        let body = json!({
            "label": request.name,
            "region": request.region,
            "type": request.size,
            "image": image_id(request.image),
            "authorized_keys": [request.ssh_public_key],
            "booted": true,
            "backups_enabled": false,
            "tags": [APP_TAG],
        });
        // the one billed call: it is sent once and never again
        let sent = self.api.send(Method::Post, "/linode/instances", &[], Some(&body), &[]);
        match self.api.create_step(sent, failure, created_server) {
            CreateStep::Accepted(server) => Created::Accepted { server, key_id: None },
            CreateStep::Refused(words) => Created::Refused(words),
            CreateStep::Unknown(words) => Created::Unknown(words),
        }
    }

    fn view(&self, id: &str) -> Outcome<Option<ServerView>> {
        let id = path_id(id)?;
        let value = self.api.call_opt(Method::Get, &format!("/linode/instances/{id}"), &[], None, failure)?;
        Ok(value.and_then(|v| created_server(&v)))
    }

    fn find(&self, name: &str) -> Outcome<Option<ServerView>> {
        let filter = json!({ "label": name }).to_string();
        let reply = self.api.send(Method::Get, "/linode/instances", &[("page_size", "100".to_string())], None, &[("X-Filter", filter.as_str())]).map_err(|lost: Lost| lost.words())?;
        let value = self.api.read(&reply, failure)?;
        Ok(value.get("data").and_then(Value::as_array).into_iter().flatten().filter_map(server_of).find(|s| s.name == name))
    }

    fn set_rdns(&self, server: &ServerView, name: &str) -> Outcome<Rdns> {
        let name = reverse_name(name)?;
        let Some(address) = server.ipv4 else { return Err(Words::new("azworkspace-vm-rdns-no-server")) };
        let body = json!({ "rdns": name });
        let reply = self.api.send(Method::Put, &format!("/networking/ips/{address}"), &[], Some(&body), &[]).map_err(|lost: Lost| lost.words())?;
        if reply.is_success() {
            return Ok(Rdns::Set);
        }
        let error = failure(&reply);
        let wanted = format!("{} {}", error.code, error.message).to_ascii_lowercase();
        // the documentation: "Forward DNS must already be set up for reverse DNS to be applied"
        if reply.status == 400 && (wanted.contains("forward") || wanted.contains("resolve")) {
            return Ok(Rdns::NeedsForwardRecord);
        }
        Err(self.api.failure_words(error))
    }

    fn delete(&self, id: &str, _key_id: Option<&str>) -> Outcome<Deleted> {
        let id = path_id(id)?;
        let reply = self.api.send(Method::Delete, &format!("/linode/instances/{id}"), &[], None, &[]).map_err(|lost: Lost| lost.words())?;
        if reply.status == 404 {
            Ok(Deleted::AlreadyGone)
        } else if reply.is_success() {
            Ok(Deleted::Done)
        } else {
            Err(self.api.failure_words(failure(&reply)))
        }
    }
}

#[cfg(test)]
#[path = "linode_test.rs"]
mod linode_test;

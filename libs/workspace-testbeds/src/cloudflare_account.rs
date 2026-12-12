//! One Cloudflare account on the virtual network: the DNS API of [`CloudflareSim`] and the
//! Registrar of [`RegistrarSim`] behind ONE host (`api.cloudflare.com`), with one set of tokens that
//! each carry their own rights. A test that buys a name and then writes its records talks to this.
//!
//! Routing: `/client/v4/accounts...` is the account and its Registrar, everything else is the DNS
//! API. The simulators keep their own state; this type only routes and checks the token.

use std::sync::{Arc, Mutex};

use azul_storage::transport::{HttpCall, HttpReply, Method};
use serde_json::json;

use crate::{
    cloudflare_sim::{CloudflareSim, Token},
    move_dns_sim::ZoneDesk,
    net::{json_reply, Site, VirtualNet},
    registrar_sim::RegistrarSim,
};

/// What a token may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rights {
    /// Read zones and records.
    pub dns_read: bool,
    /// Change records.
    pub dns_edit: bool,
    /// Use the Registrar (check and register).
    pub registrar: bool,
}

impl Rights {
    /// Everything.
    pub const ALL: Rights = Rights { dns_read: true, dns_edit: true, registrar: true };
    /// The DNS only: "This key can change DNS only".
    pub const DNS_ONLY: Rights = Rights { dns_read: true, dns_edit: true, registrar: false };
}

/// The account.
#[derive(Clone)]
pub struct CloudflareAccount {
    /// The DNS API: zones and records.
    pub dns: CloudflareSim,
    /// The Registrar.
    pub registrar: RegistrarSim,
    /// The zone calls of the move: make a zone, activation check, import.
    pub desk: ZoneDesk,
    tokens: Arc<Mutex<Vec<(String, Rights)>>>,
}

impl Default for CloudflareAccount {
    fn default() -> CloudflareAccount {
        CloudflareAccount::new()
    }
}

impl CloudflareAccount {
    /// An account with nothing in it.
    #[must_use]
    pub fn new() -> CloudflareAccount {
        let dns = CloudflareSim::new();
        let registrar = RegistrarSim::new();
        let desk = ZoneDesk::new(dns.clone(), &registrar.account_id());
        CloudflareAccount { dns, registrar, desk, tokens: Arc::new(Mutex::new(Vec::new())) }
    }

    /// A token with these rights.
    pub fn add_token(&self, value: &str, rights: Rights) {
        self.dns.add_token_with(Token { value: value.to_string(), status: "active".to_string(), can_read: rights.dns_read, can_edit: rights.dns_edit });
        self.tokens.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((value.to_string(), rights));
    }

    /// Puts the account on `net` as `api.cloudflare.com`.
    pub fn install(&self, net: &VirtualNet) {
        net.add("api.cloudflare.com", Arc::new(self.clone()));
    }

    fn rights_of(&self, call: &HttpCall) -> Option<Rights> {
        let bearer = call.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("authorization")).and_then(|(_, v)| v.strip_prefix("Bearer ")).unwrap_or_default().trim().to_string();
        self.tokens.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().find(|(t, _)| *t == bearer).map(|(_, r)| *r)
    }
}

impl CloudflareAccount {
    /// The calls of the move (make a zone, read one, the activation check, the import). `None` for
    /// every other call.
    fn zone_call(&self, call: &HttpCall, segments: &[&str]) -> Option<HttpReply> {
        let needs = |edit: bool| -> Option<HttpReply> {
            match self.rights_of(call) {
                None => Some(failure(401, 1000, "Invalid API Token.")),
                Some(rights) if (edit && !rights.dns_edit) || (!edit && !rights.dns_read) => Some(failure(403, 10_000, "Authentication error.")),
                Some(_) => None,
            }
        };
        match (call.method, segments) {
            (Method::Post, ["zones"]) => Some(needs(true).unwrap_or_else(|| self.desk.create(&call.body))),
            (Method::Get, ["zones", id]) => Some(needs(false).unwrap_or_else(|| self.desk.get(id))),
            (Method::Put, ["zones", id, "activation_check"]) => Some(needs(true).unwrap_or_else(|| self.desk.activation_check(id))),
            (Method::Post, ["zones", id, "dns_records", "import"]) => Some(needs(true).unwrap_or_else(|| self.desk.import(id, &call.content_type, &call.body))),
            _ => None,
        }
    }
}

fn failure(status: u16, code: u64, message: &str) -> HttpReply {
    json_reply(status, &json!({ "success": false, "errors": [{ "code": code, "message": message }], "messages": [], "result": null }))
}

impl Site for CloudflareAccount {
    fn handle(&self, call: &HttpCall, path: &str, query: &str) -> HttpReply {
        let Some(rest) = path.strip_prefix("/client/v4") else { return self.dns.handle(call, path, query) };
        let segments: Vec<&str> = rest.trim_matches('/').split('/').collect();
        if let Some(reply) = self.zone_call(call, &segments) {
            return reply;
        }
        if segments.first() != Some(&"accounts") {
            return self.dns.handle(call, path, query);
        }
        let Some(rights) = self.rights_of(call) else { return failure(401, 1000, "Invalid API Token.") };
        match (call.method, segments.as_slice()) {
            (Method::Get, ["accounts"]) => json_reply(200, &json!({ "success": true, "errors": [], "messages": [], "result": self.registrar.accounts_body() })),
            (_, ["accounts", id, "registrar", tail @ ..]) => {
                if *id != self.registrar.account_id() {
                    return failure(404, 7003, "Could not route to the account.");
                }
                if !rights.registrar {
                    return failure(403, 10_000, "Authentication error.");
                }
                self.registrar.handle(call, tail)
            }
            _ => failure(404, 7000, "No route for that URI."),
        }
    }
}

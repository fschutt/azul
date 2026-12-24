//! The one call the app makes at a provider of servers, at Hetzner Cloud, Vultr, DigitalOcean and Linode: it deletes a server, and the
//! key that was registered for it. One simulator with four dialects, written from the public API descriptions read on 2026-12-09 (the
//! sources are in `docs/server-delete.md`).
//!
//! An account starts empty. A test puts servers into it ([`VmSim::place`]): no call of the app makes one, and a call the simulator does
//! not know is a 404 that stands in [`VmSim::calls`].

use std::sync::{Arc, Mutex, PoisonError};

use azul_storage::transport::{HttpCall, HttpReply, Method};
use serde_json::json;

use crate::net::{json_reply, Site};

/// Which provider the simulator speaks like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    Hetzner,
    Vultr,
    DigitalOcean,
    Linode,
}

impl Dialect {
    /// The host the real service is at: register the simulator at this name.
    #[must_use]
    pub const fn host(self) -> &'static str {
        match self {
            Dialect::Hetzner => "api.hetzner.cloud",
            Dialect::Vultr => "api.vultr.com",
            Dialect::DigitalOcean => "api.digitalocean.com",
            Dialect::Linode => "api.linode.com",
        }
    }

    /// All four.
    #[must_use]
    pub const fn all() -> [Dialect; 4] {
        [Dialect::Hetzner, Dialect::Vultr, Dialect::DigitalOcean, Dialect::Linode]
    }

    /// The path of a server, without its id.
    #[must_use]
    pub const fn servers_path(self) -> &'static str {
        match self {
            Dialect::Hetzner => "/v1/servers/",
            Dialect::Vultr => "/v2/instances/",
            Dialect::DigitalOcean => "/v2/droplets/",
            Dialect::Linode => "/v4/linode/instances/",
        }
    }

    /// The path of a key, without its id. Linode has the key in the server itself.
    #[must_use]
    pub const fn keys_path(self) -> Option<&'static str> {
        match self {
            Dialect::Hetzner => Some("/v1/ssh_keys/"),
            Dialect::Vultr => Some("/v2/ssh-keys/"),
            Dialect::DigitalOcean => Some("/v2/account/keys/"),
            Dialect::Linode => None,
        }
    }

    /// A deleted server: Hetzner and Linode answer 200, the others 204.
    const fn deleted(self) -> u16 {
        match self {
            Dialect::Hetzner | Dialect::Linode => 200,
            Dialect::Vultr | Dialect::DigitalOcean => 204,
        }
    }
}

/// A server of the account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimServer {
    pub id: String,
    pub name: String,
}

/// What the next delete of a server comes to instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The provider says no with this status and does nothing.
    Refuses(u16),
    /// The provider deletes the server and answers with a failure on its side.
    FailsAfterwards,
}

struct State {
    dialect: Dialect,
    token: String,
    servers: Vec<SimServer>,
    keys: Vec<String>,
    next_id: u64,
    trouble: Option<Trouble>,
    calls: Vec<(Method, String)>,
}

/// The simulator of one provider's account. Clones share the same state.
#[derive(Clone)]
pub struct VmSim {
    state: Arc<Mutex<State>>,
}

/// The token a new simulator accepts.
pub const TOKEN: &str = "sim-token-0123456789abcdef";

impl VmSim {
    /// An empty account of `dialect` with the token [`TOKEN`].
    #[must_use]
    pub fn new(dialect: Dialect) -> VmSim {
        VmSim { state: Arc::new(Mutex::new(State { dialect, token: TOKEN.to_string(), servers: Vec::new(), keys: Vec::new(), next_id: 1, trouble: None, calls: Vec::new() })) }
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.state.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The dialect.
    #[must_use]
    pub fn dialect(&self) -> Dialect {
        self.with(|state| state.dialect)
    }

    /// Puts a server into the account; its id.
    #[must_use]
    pub fn place(&self, name: &str) -> String {
        self.with(|state| {
            let id = state.new_id();
            state.servers.push(SimServer { id: id.clone(), name: name.to_string() });
            id
        })
    }

    /// Puts a key into the account; its id. `None` at Linode, which has no list of keys.
    #[must_use]
    pub fn place_key(&self) -> Option<String> {
        self.with(|state| {
            state.dialect.keys_path()?;
            let id = state.new_id();
            state.keys.push(id.clone());
            Some(id)
        })
    }

    /// The account takes this token from now on and no other.
    pub fn set_token(&self, token: &str) {
        self.with(|state| state.token = token.to_string());
    }

    /// The next delete of a server comes to `trouble`.
    pub fn trouble_next(&self, trouble: Trouble) {
        self.with(|state| state.trouble = Some(trouble));
    }

    /// The servers that exist (and cost money).
    #[must_use]
    pub fn servers(&self) -> Vec<SimServer> {
        self.with(|state| state.servers.clone())
    }

    /// The ids of the keys of the account.
    #[must_use]
    pub fn keys(&self) -> Vec<String> {
        self.with(|state| state.keys.clone())
    }

    /// Every call so far, oldest first.
    #[must_use]
    pub fn calls(&self) -> Vec<(Method, String)> {
        self.with(|state| state.calls.clone())
    }
}

impl Site for VmSim {
    fn handle(&self, call: &HttpCall, path: &str, _query: &str) -> HttpReply {
        self.with(|state| state.handle(call, path))
    }
}

/// An error in the dialect of the provider.
fn error_reply(dialect: Dialect, status: u16, code: &str, message: &str) -> HttpReply {
    let body = match dialect {
        Dialect::Hetzner => json!({ "error": { "code": code, "message": message } }),
        Dialect::Vultr => json!({ "error": message, "status": status }),
        Dialect::DigitalOcean => json!({ "id": code, "message": message }),
        Dialect::Linode => json!({ "errors": [{ "reason": message }] }),
    };
    json_reply(status, &body)
}

fn empty(status: u16) -> HttpReply {
    HttpReply { status, headers: Vec::new(), body: Vec::new() }
}

fn bearer(call: &HttpCall) -> Option<&str> {
    call.headers.iter().find(|(name, _)| name.eq_ignore_ascii_case("authorization")).and_then(|(_, value)| value.strip_prefix("Bearer "))
}

impl State {
    fn new_id(&mut self) -> String {
        let n = self.next_id;
        self.next_id += 1;
        match self.dialect {
            Dialect::Vultr => format!("563d1a6b-e5ad-4d17-9d0e-{n:012x}"),
            Dialect::Hetzner | Dialect::DigitalOcean | Dialect::Linode => (4000 + n).to_string(),
        }
    }

    fn not_found(&self) -> HttpReply {
        error_reply(self.dialect, 404, "not_found", "The resource you requested could not be found.")
    }

    fn handle(&mut self, call: &HttpCall, path: &str) -> HttpReply {
        self.calls.push((call.method, path.to_string()));
        if bearer(call) != Some(self.token.as_str()) {
            return error_reply(self.dialect, 401, "unauthorized", "Unable to authenticate you");
        }
        if call.method != Method::Delete {
            return self.not_found();
        }
        if let Some(id) = path.strip_prefix(self.dialect.servers_path()) {
            return self.delete_server(id);
        }
        match self.dialect.keys_path().and_then(|keys| path.strip_prefix(keys)) {
            Some(id) if self.keys.iter().any(|key| key == id) => {
                self.keys.retain(|key| key != id);
                empty(204)
            }
            Some(_) | None => self.not_found(),
        }
    }

    fn delete_server(&mut self, id: &str) -> HttpReply {
        let trouble = self.trouble.take();
        if let Some(Trouble::Refuses(status)) = trouble {
            return error_reply(self.dialect, status, "locked", "the server is locked");
        }
        let Some(at) = self.servers.iter().position(|server| server.id == id) else { return self.not_found() };
        self.servers.remove(at);
        match trouble {
            Some(Trouble::FailsAfterwards) => error_reply(self.dialect, 503, "unavailable", "the service had a problem"),
            Some(Trouble::Refuses(_)) | None => empty(self.dialect.deleted()),
        }
    }
}

#[cfg(test)]
#[path = "vm_sim_test.rs"]
mod vm_sim_test;

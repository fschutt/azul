//! The server-ordering APIs of Hetzner Cloud, Vultr, DigitalOcean and Linode as one simulator
//! with four dialects, written from the public API descriptions read on 2026-12-09 (the sources
//! are in `docs/vm-providers.md`). It keeps a catalog (sizes, places, stock), the keys of the
//! account, the servers, and a LEDGER of what it bills. **Only this simulator ever "bills"**: no
//! test of the app talks to a real provider, and the ledger is how a test proves that one order
//! made one server.
//!
//! A simulator proves our code against the documented behaviour. It does not prove how the real
//! provider behaves. Where the simulator differs from the documentation, or where the
//! documentation says nothing and the simulator had to invent, the README lists it:
//!
//! - The simulator checks the token on every call, also on the lists that are public at Vultr and
//!   Linode.
//! - The error bodies for "no stock", "quota" and "duplicate key" are documented at Hetzner
//!   (`resource_unavailable`, `resource_limit_exceeded`, `uniqueness_error`) and invented at the
//!   others: Vultr's error bodies were not readable (the pages answered 403), DigitalOcean's
//!   texts for an unavailable size and a duplicate key come from a search summary, Linode's
//!   out-of-capacity body is not documented. The app matches words and falls back to the status.
//! - A server becomes ready after a number of polls ([`VmSim::slow_provisioning`]); there is no
//!   wall clock. The real services need seconds to minutes.
//! - The address of a server is the next one of the documentation range 203.0.113.0/24, and the
//!   IPv6 address is a made-up one of 2001:db8::/32.
//! - Billing is one ledger line per server that exists: no hourly meter, no tax, no invoice.
//! - Rate limits are a number of calls to refuse ([`VmSim::rate_limit_next`]), not the real
//!   windows (Hetzner 3600 an hour, Vultr 30 a second, DigitalOcean 250 a minute, Linode 20
//!   creates in 15 seconds).
//! - DigitalOcean's rename action (how the reverse name is set) is not documented as a way to set
//!   the PTR record: the simulator sets the PTR to the new name when it is a full host name,
//!   which is what DigitalOcean's page on DNS says about droplet names.

use std::sync::{Arc, Mutex};

use azul_storage::transport::{HttpCall, HttpReply, Method};
use base64::Engine as _;
use serde_json::{json, Value};

use crate::net::{json_reply, query_value, Site};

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

    /// The address of the API, as the app is configured with it.
    #[must_use]
    pub const fn base(self) -> &'static str {
        match self {
            Dialect::Hetzner => "https://api.hetzner.cloud/v1",
            Dialect::Vultr => "https://api.vultr.com/v2",
            Dialect::DigitalOcean => "https://api.digitalocean.com/v2",
            Dialect::Linode => "https://api.linode.com/v4",
        }
    }

    /// The currency the prices are in.
    #[must_use]
    pub const fn currency(self) -> &'static str {
        match self {
            Dialect::Hetzner => "EUR",
            _ => "USD",
        }
    }

    /// All four.
    #[must_use]
    pub const fn all() -> [Dialect; 4] {
        [Dialect::Hetzner, Dialect::Vultr, Dialect::DigitalOcean, Dialect::Linode]
    }

    /// The path of the call that makes (and bills) a server, with the version prefix.
    #[must_use]
    pub const fn create_path(self) -> &'static str {
        match self {
            Dialect::Hetzner => "/v1/servers",
            Dialect::Vultr => "/v2/instances",
            Dialect::DigitalOcean => "/v2/droplets",
            Dialect::Linode => "/v4/linode/instances",
        }
    }

    fn prefix(self) -> &'static str {
        match self {
            Dialect::Hetzner => "/v1",
            Dialect::Vultr | Dialect::DigitalOcean => "/v2",
            Dialect::Linode => "/v4",
        }
    }
}

/// A place the simulator sells in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimPlace {
    pub id: String,
    pub city: String,
    pub country: String,
}

/// A size the simulator sells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimSize {
    pub id: String,
    pub cpus: u32,
    pub memory_mb: u32,
    pub disk_gb: u32,
    /// The monthly price as a decimal text.
    pub monthly: String,
    pub hourly: String,
    /// The places it is sold in, with whether there is stock.
    pub places: Vec<(String, bool)>,
}

/// A key in the account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimKey {
    pub id: String,
    pub name: String,
    pub public_key: String,
}

/// A server of the account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimServer {
    pub id: String,
    pub name: String,
    pub size: String,
    pub place: String,
    pub image: String,
    /// The ids of the keys it was made with (at Linode: the public key lines, which it takes inside the call).
    pub key_ids: Vec<String>,
    /// How many more polls say "being made".
    pub polls_left: u32,
    pub ipv4: String,
    pub ipv6: String,
    pub rdns: Option<String>,
    pub tags: Vec<String>,
    /// The create call asked for a password, which the app never does.
    pub password_asked: bool,
    /// The public line of the host key the create call's cloud-config gave the server
    /// (`ed25519_public`), as cloud-init would install it. `None`: no user data.
    pub host_key: Option<String>,
}

/// One server the simulator billed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Charge {
    pub name: String,
    pub size: String,
    pub place: String,
    pub monthly: String,
    pub currency: String,
    /// The server was deleted: the bill stopped.
    pub ended: bool,
}

/// What a scripted failure does.
#[derive(Clone, Debug)]
enum Scripted {
    /// Answers `status` with this body and does nothing.
    Reply(u16, Value),
    /// Does the work and answers `status` with a failure on its side: the call was handled.
    FailAfterWork(u16),
    /// Answers with this trouble in the dialect of the provider, and does nothing.
    Trouble(Trouble),
}

#[derive(Clone, Debug)]
struct Script {
    method: Method,
    ends_with: String,
    times: u32,
    what: Scripted,
}

/// The kinds of trouble the simulator can answer, each in the dialect of the provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    Unauthorized,
    Forbidden,
    NotFound,
    Invalid(String),
    DuplicateName,
    DuplicateKey,
    Quota,
    Unavailable,
}

/// What a call that makes a server asks for, once the dialect has read its own body.
struct NewServer<'a> {
    name: &'a str,
    size_id: &'a str,
    place_id: &'a str,
    image: &'a str,
    key_ids: Vec<String>,
    tags: Vec<String>,
    password_asked: bool,
    /// The user data of the call, as text (Vultr's base64 already read).
    user_data: Option<String>,
}

/// The `ed25519_public` line of a cloud-config: the host key cloud-init would give the server.
#[must_use]
pub fn cloud_config_host_key(user_data: &str) -> Option<String> {
    user_data.lines().find_map(|line| line.strip_prefix("  ed25519_public: ")).map(|key| key.trim().to_string())
}

struct State {
    dialect: Dialect,
    token: String,
    read_only: Vec<String>,
    places: Vec<SimPlace>,
    sizes: Vec<SimSize>,
    keys: Vec<SimKey>,
    servers: Vec<SimServer>,
    ledger: Vec<Charge>,
    next_id: u64,
    polls_until_running: u32,
    quota: Option<usize>,
    forward_dns: Vec<String>,
    scripts: Vec<Script>,
    rate_limited: (u32, u64),
    calls: Vec<(Method, String)>,
}

/// The simulator of one provider's account. Clones share the same state.
#[derive(Clone)]
pub struct VmSim {
    state: Arc<Mutex<State>>,
}

/// The token a new simulator accepts.
pub const TOKEN: &str = "sim-token-0123456789abcdef";

fn place(id: &str, city: &str, country: &str) -> SimPlace {
    SimPlace { id: id.to_string(), city: city.to_string(), country: country.to_string() }
}

fn size(id: &str, cpus: u32, memory_mb: u32, disk_gb: u32, monthly: &str, hourly: &str, places: &[(&str, bool)]) -> SimSize {
    SimSize { id: id.to_string(), cpus, memory_mb, disk_gb, monthly: monthly.to_string(), hourly: hourly.to_string(), places: places.iter().map(|(p, s)| ((*p).to_string(), *s)).collect() }
}

fn catalog_of(dialect: Dialect) -> (Vec<SimPlace>, Vec<SimSize>) {
    match dialect {
        Dialect::Hetzner => (
            vec![place("fsn1", "Falkenstein", "DE"), place("hel1", "Helsinki", "FI")],
            vec![
                size("cpx12", 1, 2048, 40, "5.49", "0.0087", &[("fsn1", true), ("hel1", true)]),
                size("cx23", 2, 4096, 40, "3.79", "0.0061", &[("fsn1", true), ("hel1", false)]),
                size("cx11", 1, 512, 10, "2.00", "0.003", &[("fsn1", true)]),
                size("ccx63", 48, 196_608, 960, "300.00", "0.48", &[("fsn1", true)]),
            ],
        ),
        Dialect::Vultr => (
            vec![place("ams", "Amsterdam", "NL"), place("ewr", "New Jersey", "US"), place("fra", "Frankfurt", "DE")],
            vec![
                size("vc2-1c-1gb", 1, 1024, 25, "5.00", "0.007", &[("ams", true), ("ewr", true), ("fra", true)]),
                size("vc2-1c-2gb", 1, 2048, 55, "10.00", "0.015", &[("ams", true), ("ewr", true), ("fra", false)]),
                size("vc2-1c-0.5gb-v6", 1, 512, 10, "2.50", "0.004", &[("ams", true)]),
            ],
        ),
        Dialect::DigitalOcean => (
            vec![place("fra1", "Frankfurt", "DE"), place("ams3", "Amsterdam", "NL"), place("nyc3", "New York", "US")],
            vec![
                size("s-1vcpu-1gb", 1, 1024, 25, "6.00", "0.00893", &[("fra1", true), ("ams3", true), ("nyc3", true)]),
                size("s-2vcpu-2gb", 2, 2048, 60, "18.00", "0.02679", &[("fra1", true), ("ams3", false)]),
                size("s-1vcpu-512mb-10gb", 1, 512, 10, "4.00", "0.006", &[("fra1", true)]),
            ],
        ),
        Dialect::Linode => (
            vec![place("de-fra-2", "Frankfurt", "DE"), place("nl-ams", "Amsterdam", "NL"), place("us-east", "Newark", "US")],
            vec![
                size("g6-nanode-1", 1, 1024, 25, "5.00", "0.0075", &[("de-fra-2", true), ("nl-ams", true), ("us-east", true)]),
                size("g6-standard-1", 1, 2048, 50, "12.00", "0.018", &[("de-fra-2", true), ("nl-ams", true), ("us-east", true)]),
            ],
        ),
    }
}

impl VmSim {
    /// A simulator of `dialect` with its default catalog and the token [`TOKEN`].
    #[must_use]
    pub fn new(dialect: Dialect) -> VmSim {
        let (places, sizes) = catalog_of(dialect);
        VmSim {
            state: Arc::new(Mutex::new(State {
                dialect,
                token: TOKEN.to_string(),
                read_only: Vec::new(),
                places,
                sizes,
                keys: Vec::new(),
                servers: Vec::new(),
                ledger: Vec::new(),
                next_id: 1,
                polls_until_running: 2,
                quota: None,
                forward_dns: Vec::new(),
                scripts: Vec::new(),
                rate_limited: (0, 0),
                calls: Vec::new(),
            })),
        }
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        let mut guard = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut guard)
    }

    /// The dialect.
    #[must_use]
    pub fn dialect(&self) -> Dialect {
        self.with(|s| s.dialect)
    }

    /// The token the account accepts for reads and writes.
    pub fn set_token(&self, token: &str) {
        self.with(|s| s.token = token.to_string());
    }

    /// A token that may only read: writes answer 403.
    pub fn add_read_only_token(&self, token: &str) {
        self.with(|s| s.read_only.push(token.to_string()));
    }

    /// A server needs this many polls before it says it is up.
    pub fn slow_provisioning(&self, polls: u32) {
        self.with(|s| s.polls_until_running = polls);
    }

    /// The account may hold at most `n` servers.
    pub fn limit_servers(&self, n: usize) {
        self.with(|s| s.quota = Some(n));
    }

    /// The stock of `size` at `place` changes.
    pub fn set_stock(&self, size: &str, place: &str, in_stock: bool) {
        self.with(|s| {
            for item in s.sizes.iter_mut().filter(|x| x.id == size) {
                for (p, stock) in &mut item.places {
                    if p == place {
                        *stock = in_stock;
                    }
                }
            }
        });
    }

    /// The price of `size` changes (the same everywhere).
    pub fn reprice(&self, size: &str, monthly: &str) {
        self.with(|s| {
            for item in s.sizes.iter_mut().filter(|x| x.id == size) {
                item.monthly = monthly.to_string();
            }
        });
    }

    /// An address record of `name` exists, which Linode wants before it sets a reverse name.
    pub fn add_forward_record(&self, name: &str) {
        self.with(|s| s.forward_dns.push(name.to_ascii_lowercase()));
    }

    /// Puts a key in the account, as if the user had made it there (a key of an earlier server).
    pub fn add_key(&self, name: &str, public_key: &str) -> String {
        self.with(|s| s.make_key(name, public_key))
    }

    /// The next `times` calls `method` ... `ends_with` are answered `status` with `body`, and
    /// nothing is done.
    pub fn reject_next(&self, method: Method, ends_with: &str, times: u32, status: u16, body: &Value) {
        self.with(|s| s.scripts.push(Script { method, ends_with: ends_with.to_string(), times, what: Scripted::Reply(status, body.clone()) }));
    }

    /// The next `times` calls `method` ... `ends_with` are answered with `trouble` in the dialect
    /// of the provider, and nothing is done.
    pub fn reject_next_with(&self, method: Method, ends_with: &str, times: u32, trouble: Trouble) {
        self.with(|s| s.scripts.push(Script { method, ends_with: ends_with.to_string(), times, what: Scripted::Trouble(trouble) }));
    }

    /// A server somebody else made (not through the app), billed like the others. Returns its id.
    pub fn add_foreign_server(&self, name: &str) -> String {
        self.with(|s| {
            let (size, place) = {
                let size = s.sizes.iter().find(|z| z.places.iter().any(|(_, stock)| *stock)).cloned();
                match size {
                    Some(z) => (z.id.clone(), z.places.iter().find(|(_, stock)| *stock).map(|(p, _)| p.clone()).unwrap_or_default()),
                    None => (String::new(), String::new()),
                }
            };
            match s.make_server(NewServer { name, size_id: &size, place_id: &place, image: "debian-12", key_ids: Vec::new(), tags: Vec::new(), password_asked: false, user_data: None }) {
                Ok(at) => s.servers[at].id.clone(),
                Err(_) => String::new(),
            }
        })
    }

    /// The next `times` calls `method` ... `ends_with` do their work, and the answer is a failure
    /// on the provider's side (`status`, 5xx): the server exists and is billed.
    pub fn fail_after_work(&self, method: Method, ends_with: &str, times: u32, status: u16) {
        self.with(|s| s.scripts.push(Script { method, ends_with: ends_with.to_string(), times, what: Scripted::FailAfterWork(status) }));
    }

    /// The next `times` calls of any kind are answered 429 with `Retry-After: retry_after`.
    pub fn rate_limit_next(&self, times: u32, retry_after: u64) {
        self.with(|s| s.rate_limited = (times, retry_after));
    }

    /// The servers that exist now.
    #[must_use]
    pub fn servers(&self) -> Vec<SimServer> {
        self.with(|s| s.servers.clone())
    }

    /// The keys in the account.
    #[must_use]
    pub fn keys(&self) -> Vec<SimKey> {
        self.with(|s| s.keys.clone())
    }

    /// Every server the simulator billed, with whether it was deleted since.
    #[must_use]
    pub fn ledger(&self) -> Vec<Charge> {
        self.with(|s| s.ledger.clone())
    }

    /// How many billed servers were made in all (deleted ones too).
    #[must_use]
    pub fn servers_made(&self) -> usize {
        self.with(|s| s.ledger.len())
    }

    /// The calls so far (method and path), in order.
    #[must_use]
    pub fn calls(&self) -> Vec<(Method, String)> {
        self.with(|s| s.calls.clone())
    }

    /// How many calls had this method and this path.
    #[must_use]
    pub fn count(&self, method: Method, path: &str) -> usize {
        self.with(|s| s.calls.iter().filter(|(m, p)| *m == method && p == path).count())
    }
}

fn text_of(value: &Value) -> Option<String> {
    match value {
        Value::String(t) => Some(t.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn blob_of(line: &str) -> String {
    line.split_whitespace().nth(1).unwrap_or_default().to_string()
}

/// `5.49` as `5.4900000000`, the way Hetzner writes prices.
fn ten_decimals(price: &str) -> String {
    let (whole, fraction) = price.split_once('.').unwrap_or((price, ""));
    format!("{whole}.{fraction:0<10}")
}

fn number(price: &str) -> Value {
    json!(price.parse::<f64>().unwrap_or(0.0))
}

impl State {
    fn make_key(&mut self, name: &str, public_key: &str) -> String {
        let n = self.next_id;
        self.next_id += 1;
        let id = match self.dialect {
            Dialect::Vultr => format!("563d1a6b-e5ad-4d17-9d0e-{n:012x}"),
            _ => (4000 + n).to_string(),
        };
        self.keys.push(SimKey { id: id.clone(), name: name.to_string(), public_key: public_key.to_string() });
        id
    }

    fn has_key(&self, id: &str) -> bool {
        self.keys.iter().any(|k| k.id == id)
    }

    fn live_servers(&self) -> usize {
        self.servers.len()
    }

    /// The error of a kind, in the dialect.
    fn fail(&self, kind: &Trouble) -> HttpReply {
        let (status, code, message): (u16, &str, String) = match (self.dialect, kind) {
            (_, Trouble::Unauthorized) => (401, "unauthorized", "Unable to authenticate you".to_string()),
            (_, Trouble::Forbidden) => (403, "forbidden", "insufficient permissions".to_string()),
            (_, Trouble::NotFound) => (404, "not_found", "The resource you requested could not be found.".to_string()),
            (Dialect::Hetzner, Trouble::Invalid(m)) | (Dialect::DigitalOcean, Trouble::Invalid(m)) => (422, if self.dialect == Dialect::Hetzner { "invalid_input" } else { "unprocessable_entity" }, m.clone()),
            (_, Trouble::Invalid(m)) => (400, "invalid", m.clone()),
            (Dialect::Hetzner, Trouble::DuplicateName) => (409, "uniqueness_error", "server name is already used".to_string()),
            (_, Trouble::DuplicateName) => (400, "label", "Label must be unique among your Linodes".to_string()),
            (Dialect::Hetzner, Trouble::DuplicateKey) => (409, "uniqueness_error", "SSH key with the same fingerprint already exists".to_string()),
            (Dialect::Vultr, Trouble::DuplicateKey) => (400, "ssh_key", "SSH key already exists".to_string()),
            (_, Trouble::DuplicateKey) => (422, "unprocessable_entity", "SSH Key is already in use on your account".to_string()),
            (Dialect::Hetzner, Trouble::Quota) => (403, "resource_limit_exceeded", "server limit reached".to_string()),
            (Dialect::Vultr, Trouble::Quota) => (400, "plan", "Server add failed: account server limit reached".to_string()),
            (Dialect::DigitalOcean, Trouble::Quota) => (422, "unprocessable_entity", "creating this/these droplet(s) will exceed your droplet limit".to_string()),
            (Dialect::Linode, Trouble::Quota) => (400, "", "Account Limit reached. Please open a support ticket.".to_string()),
            (Dialect::Hetzner, Trouble::Unavailable) => (412, "resource_unavailable", "server type is unavailable in this location".to_string()),
            (Dialect::Vultr, Trouble::Unavailable) => (400, "plan", "Server add failed: this plan is not available in that region".to_string()),
            (Dialect::DigitalOcean, Trouble::Unavailable) => (422, "unprocessable_entity", "Size is not available in this region.".to_string()),
            (Dialect::Linode, Trouble::Unavailable) => (400, "region", "Region is not available for this type".to_string()),
        };
        error_reply(self.dialect, status, code, &message)
    }

    fn size_of(&self, id: &str) -> Option<&SimSize> {
        self.sizes.iter().find(|s| s.id == id)
    }

    fn place_of(&self, id: &str) -> Option<&SimPlace> {
        self.places.iter().find(|p| p.id == id)
    }

    /// Makes a server and bills it, or says why not.
    fn make_server(&mut self, new: NewServer<'_>) -> Result<usize, Trouble> {
        let NewServer { name, size_id, place_id, image, key_ids, tags, password_asked, user_data } = new;
        let Some(size) = self.size_of(size_id).cloned() else { return Err(Trouble::Invalid(format!("unknown size {size_id}"))) };
        if self.place_of(place_id).is_none() {
            return Err(Trouble::Invalid(format!("unknown location {place_id}")));
        }
        if self.dialect != Dialect::Linode {
            for key in &key_ids {
                if !self.has_key(key) {
                    return Err(Trouble::Invalid(format!("ssh key {key} not found")));
                }
            }
        }
        match size.places.iter().find(|(p, _)| p == place_id) {
            None => return Err(Trouble::Invalid(format!("{size_id} is not sold in {place_id}"))),
            Some((_, false)) => return Err(Trouble::Unavailable),
            Some((_, true)) => {}
        }
        if matches!(self.dialect, Dialect::Hetzner | Dialect::Linode) && self.servers.iter().any(|s| s.name == name) {
            return Err(Trouble::DuplicateName);
        }
        if self.quota.is_some_and(|q| self.live_servers() >= q) {
            return Err(Trouble::Quota);
        }
        let n = self.next_id;
        self.next_id += 1;
        let id = match self.dialect {
            Dialect::Hetzner => (1000 + n).to_string(),
            Dialect::Vultr => format!("cb676a46-66fd-4dfb-b839-{n:012x}"),
            Dialect::DigitalOcean => (3_000_000 + n).to_string(),
            Dialect::Linode => (123_000 + n).to_string(),
        };
        let host = u8::try_from(10 + n % 200).unwrap_or(10);
        self.servers.push(SimServer {
            id,
            name: name.to_string(),
            size: size_id.to_string(),
            place: place_id.to_string(),
            image: image.to_string(),
            key_ids,
            polls_left: self.polls_until_running,
            ipv4: format!("203.0.113.{host}"),
            ipv6: format!("2001:db8:{n:x}::1"),
            rdns: None,
            tags,
            password_asked,
            host_key: user_data.as_deref().and_then(cloud_config_host_key),
        });
        self.ledger.push(Charge { name: name.to_string(), size: size_id.to_string(), place: place_id.to_string(), monthly: size.monthly.clone(), currency: self.dialect.currency().to_string(), ended: false });
        Ok(self.servers.len() - 1)
    }

    fn delete_server(&mut self, id: &str) -> bool {
        let Some(at) = self.servers.iter().position(|s| s.id == id) else { return false };
        let gone = self.servers.remove(at);
        if let Some(line) = self.ledger.iter_mut().find(|c| c.name == gone.name && !c.ended) {
            line.ended = true;
        }
        true
    }

    /// The server as the dialect writes it now; a read moves a server that is being made one poll on.
    fn render(&mut self, at: usize, reading: bool) -> Value {
        let server = self.servers[at].clone();
        let ready = server.polls_left == 0;
        if reading && !ready {
            self.servers[at].polls_left -= 1;
        }
        match self.dialect {
            Dialect::Hetzner => json!({
                "id": server.id.parse::<u64>().unwrap_or(0), "name": server.name, "status": if ready { "running" } else { "initializing" },
                "public_net": { "ipv4": { "ip": server.ipv4 }, "ipv6": { "ip": format!("{}::/64", server.ipv6.trim_end_matches("::1")) } },
                "server_type": { "name": server.size }, "datacenter": { "location": { "name": server.place } }, "labels": { "managed-by": "azworkspace" },
            }),
            Dialect::Vultr => json!({
                "id": server.id, "label": server.name, "hostname": server.name, "region": server.place, "plan": server.size,
                "status": if ready { "active" } else { "pending" }, "power_status": "running", "server_status": if ready { "ok" } else { "none" },
                "main_ip": if ready { server.ipv4.clone() } else { "0.0.0.0".to_string() }, "v6_main_ip": if ready { server.ipv6.clone() } else { String::new() },
            }),
            Dialect::DigitalOcean => json!({
                "id": server.id.parse::<u64>().unwrap_or(0), "name": server.name, "status": if ready { "active" } else { "new" }, "tags": server.tags,
                "size_slug": server.size, "region": { "slug": server.place },
                "networks": if ready { json!({ "v4": [{ "ip_address": "10.128.192.124", "type": "private" }, { "ip_address": server.ipv4, "type": "public" }], "v6": [{ "ip_address": server.ipv6, "type": "public" }] }) } else { json!({ "v4": [], "v6": [] }) },
            }),
            Dialect::Linode => json!({
                "id": server.id.parse::<u64>().unwrap_or(0), "label": server.name, "status": if ready { "running" } else { "provisioning" }, "region": server.place, "type": server.size, "tags": server.tags,
                "ipv4": [server.ipv4], "ipv6": format!("{}/128", server.ipv6),
            }),
        }
    }
}

/// An error in the dialect of the provider.
fn error_reply(dialect: Dialect, status: u16, code: &str, message: &str) -> HttpReply {
    let body = match dialect {
        Dialect::Hetzner => json!({ "error": { "code": code, "message": message } }),
        Dialect::Vultr => json!({ "error": message, "status": status }),
        Dialect::DigitalOcean => json!({ "id": code, "message": message }),
        Dialect::Linode if code.is_empty() => json!({ "errors": [{ "reason": message }] }),
        Dialect::Linode => json!({ "errors": [{ "field": code, "reason": message }] }),
    };
    json_reply(status, &body)
}

fn empty(status: u16) -> HttpReply {
    HttpReply { status, headers: Vec::new(), body: Vec::new() }
}

fn bearer(call: &HttpCall) -> String {
    call.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("authorization")).and_then(|(_, v)| v.strip_prefix("Bearer ")).unwrap_or_default().to_string()
}

fn body_of(call: &HttpCall) -> Value {
    serde_json::from_slice(&call.body).unwrap_or(Value::Null)
}

fn header_of(call: &HttpCall, name: &str) -> Option<String> {
    call.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone())
}

impl Site for VmSim {
    fn handle(&self, call: &HttpCall, path: &str, query: &str) -> HttpReply {
        self.with(|s| s.handle(call, path, query))
    }
}

impl State {
    fn handle(&mut self, call: &HttpCall, path: &str, query: &str) -> HttpReply {
        self.calls.push((call.method, path.to_string()));
        if self.rate_limited.0 > 0 {
            self.rate_limited.0 -= 1;
            let mut reply = error_reply(self.dialect, 429, "rate_limit_exceeded", "Too many requests");
            reply.headers.push(("Retry-After".to_string(), self.rate_limited.1.to_string()));
            return reply;
        }
        let token = bearer(call);
        let writes = !matches!(call.method, Method::Get | Method::Head);
        if token != self.token && !self.read_only.contains(&token) {
            return self.fail(&Trouble::Unauthorized);
        }
        if writes && self.read_only.contains(&token) {
            return self.fail(&Trouble::Forbidden);
        }
        let scripted = self.scripts.iter().position(|sc| sc.times > 0 && sc.method == call.method && path.ends_with(&sc.ends_with));
        let mut after_work = None;
        if let Some(at) = scripted {
            self.scripts[at].times -= 1;
            match self.scripts[at].what.clone() {
                Scripted::Reply(status, body) => return json_reply(status, &body),
                Scripted::Trouble(trouble) => return self.fail(&trouble),
                Scripted::FailAfterWork(status) => after_work = Some(status),
            }
        }
        let Some(rest) = path.strip_prefix(self.dialect.prefix()) else { return self.fail(&Trouble::NotFound) };
        let segments: Vec<&str> = rest.split('/').filter(|x| !x.is_empty()).collect();
        let body = body_of(call);
        let reply = match self.dialect {
            Dialect::Hetzner => self.hetzner(call.method, &segments, query, &body),
            Dialect::Vultr => self.vultr(call.method, &segments, query, &body),
            Dialect::DigitalOcean => self.digitalocean(call.method, &segments, query, &body),
            Dialect::Linode => self.linode(call.method, &segments, call, &body),
        };
        match after_work {
            Some(status) => error_reply(self.dialect, status, "unavailable", "the service had a problem"),
            None => reply,
        }
    }

    fn by_id(&self, id: &str) -> Option<usize> {
        self.servers.iter().position(|s| s.id == id)
    }

    fn key_exists(&self, line: &str) -> bool {
        self.keys.iter().any(|k| blob_of(&k.public_key) == blob_of(line))
    }

    // ---- Hetzner Cloud -------------------------------------------------------------------

    fn hetzner(&mut self, method: Method, segments: &[&str], query: &str, body: &Value) -> HttpReply {
        let paged = |key: &str, items: Vec<Value>| json_reply(200, &json!({ key: items, "meta": { "pagination": { "page": 1, "per_page": 50, "next_page": null, "last_page": 1, "total_entries": 0 } } }));
        match (method, segments) {
            (Method::Get, ["pricing"]) => json_reply(200, &json!({ "pricing": { "currency": "EUR", "vat_rate": "19.00" } })),
            (Method::Get, ["locations"]) => json_reply(200, &json!({ "locations": self.places.iter().enumerate().map(|(i, p)| json!({ "id": i + 1, "name": p.id, "city": p.city, "country": p.country })).collect::<Vec<_>>() })),
            (Method::Get, ["server_types"]) => {
                let types: Vec<Value> = self
                    .sizes
                    .iter()
                    .map(|z| {
                        json!({
                            "id": 1, "name": z.id, "cores": z.cpus, "memory": f64::from(z.memory_mb) / 1024.0, "disk": z.disk_gb, "architecture": "x86", "deprecated": false,
                            "prices": z.places.iter().map(|(p, _)| json!({ "location": p, "price_hourly": { "net": ten_decimals(&z.hourly), "gross": "0" }, "price_monthly": { "net": ten_decimals(&z.monthly), "gross": "0" } })).collect::<Vec<_>>(),
                            "locations": z.places.iter().map(|(p, stock)| json!({ "id": 1, "name": p, "available": stock })).collect::<Vec<_>>(),
                        })
                    })
                    .collect();
                paged("server_types", types)
            }
            (Method::Get, ["servers"]) => {
                let wanted = query_value(query, "name");
                let mut out = Vec::new();
                for at in 0..self.servers.len() {
                    if wanted.as_ref().is_none_or(|n| *n == self.servers[at].name) {
                        out.push(self.render(at, true));
                    }
                }
                paged("servers", out)
            }
            (Method::Get, ["servers", id]) => match self.by_id(id) {
                Some(at) => json_reply(200, &json!({ "server": self.render(at, true) })),
                None => self.fail(&Trouble::NotFound),
            },
            (Method::Post, ["servers"]) => {
                let keys: Vec<String> = body["ssh_keys"].as_array().into_iter().flatten().filter_map(text_of).collect();
                let name = body["name"].as_str().unwrap_or_default().to_string();
                let image = body["image"].as_str().unwrap_or_default();
                if !matches!(image, "debian-12" | "ubuntu-24.04") {
                    return self.fail(&Trouble::Invalid(format!("image {image} not found")));
                }
                let tags = Vec::new();
                match self.make_server(NewServer { name: &name, size_id: body["server_type"].as_str().unwrap_or_default(), place_id: body["location"].as_str().unwrap_or_default(), image, key_ids: keys.clone(), tags, password_asked: false, user_data: body["user_data"].as_str().map(str::to_string) }) {
                    Ok(at) => {
                        let server = self.render(at, false);
                        let root_password = if keys.is_empty() { json!("generated-password") } else { Value::Null };
                        json_reply(201, &json!({ "server": server, "action": { "id": 1, "status": "running" }, "next_actions": [], "root_password": root_password }))
                    }
                    Err(kind) => self.fail(&kind),
                }
            }
            (Method::Delete, ["servers", id]) => {
                if self.delete_server(id) {
                    json_reply(200, &json!({ "action": { "id": 2, "status": "running" } }))
                } else {
                    self.fail(&Trouble::NotFound)
                }
            }
            (Method::Post, ["servers", id, "actions", "change_dns_ptr"]) => match self.by_id(id) {
                Some(at) if body["ip"].as_str() == Some(self.servers[at].ipv4.as_str()) => {
                    self.servers[at].rdns = body["dns_ptr"].as_str().map(str::to_string);
                    json_reply(201, &json!({ "action": { "id": 3, "status": "running" } }))
                }
                Some(_) => self.fail(&Trouble::Invalid("ip not owned by server".to_string())),
                None => self.fail(&Trouble::NotFound),
            },
            (Method::Get, ["ssh_keys"]) => paged("ssh_keys", self.keys.iter().map(|k| json!({ "id": k.id.parse::<u64>().unwrap_or(0), "name": k.name, "public_key": k.public_key })).collect()),
            (Method::Post, ["ssh_keys"]) => {
                let line = body["public_key"].as_str().unwrap_or_default();
                if line.trim().is_empty() || body["name"].as_str().unwrap_or_default().is_empty() && line.is_empty() {
                    return self.fail(&Trouble::Invalid("public_key is required".to_string()));
                }
                let name = body["name"].as_str().unwrap_or_default();
                if self.key_exists(line) || self.keys.iter().any(|k| k.name == name) {
                    return self.fail(&Trouble::DuplicateKey);
                }
                let id = self.make_key(name, line);
                json_reply(201, &json!({ "ssh_key": { "id": id.parse::<u64>().unwrap_or(0), "name": name, "public_key": line } }))
            }
            (Method::Delete, ["ssh_keys", id]) => {
                self.keys.retain(|k| k.id != *id);
                empty(204)
            }
            _ => self.fail(&Trouble::NotFound),
        }
    }

    // ---- Vultr -----------------------------------------------------------------------------

    fn vultr(&mut self, method: Method, segments: &[&str], query: &str, body: &Value) -> HttpReply {
        let listed = |key: &str, items: Vec<Value>| json_reply(200, &json!({ key: items, "meta": { "total": 0, "links": { "next": "", "prev": "" } } }));
        match (method, segments) {
            (Method::Get, ["account"]) => json_reply(200, &json!({ "account": { "name": "Acme", "acls": ["subscriptions"] } })),
            (Method::Get, ["regions"]) => listed("regions", self.places.iter().map(|p| json!({ "id": p.id, "city": p.city, "country": p.country })).collect()),
            (Method::Get, ["plans"]) => listed(
                "plans",
                self.sizes.iter().map(|z| json!({ "id": z.id, "vcpu_count": z.cpus, "ram": z.memory_mb, "disk": z.disk_gb, "monthly_cost": number(&z.monthly), "hourly_cost": number(&z.hourly), "type": "vc2", "locations": z.places.iter().filter(|(_, stock)| *stock).map(|(p, _)| p).collect::<Vec<_>>() })).collect(),
            ),
            (Method::Get, ["os"]) => listed("os", vec![json!({ "id": 2136, "name": "Debian 12 x64 (bookworm)", "arch": "x64", "family": "debian" }), json!({ "id": 2284, "name": "Ubuntu 24.04 LTS x64", "arch": "x64", "family": "ubuntu" }), json!({ "id": 999, "name": "Debian 12 i386", "arch": "i386", "family": "debian" })]),
            (Method::Get, ["ssh-keys"]) => listed("ssh_keys", self.keys.iter().map(|k| json!({ "id": k.id, "name": k.name, "ssh_key": k.public_key })).collect()),
            (Method::Post, ["ssh-keys"]) => {
                let line = body["ssh_key"].as_str().unwrap_or_default();
                if line.trim().is_empty() {
                    return self.fail(&Trouble::Invalid("ssh_key is required".to_string()));
                }
                if self.key_exists(line) {
                    return self.fail(&Trouble::DuplicateKey);
                }
                let id = self.make_key(body["name"].as_str().unwrap_or_default(), line);
                json_reply(201, &json!({ "ssh_key": { "id": id, "name": body["name"], "ssh_key": line } }))
            }
            (Method::Delete, ["ssh-keys", id]) => {
                self.keys.retain(|k| k.id != *id);
                empty(204)
            }
            (Method::Get, ["instances"]) => {
                let wanted = query_value(query, "label");
                let mut out = Vec::new();
                for at in 0..self.servers.len() {
                    if wanted.as_ref().is_none_or(|n| *n == self.servers[at].name) {
                        out.push(self.render(at, true));
                    }
                }
                listed("instances", out)
            }
            (Method::Get, ["instances", id]) => match self.by_id(id) {
                Some(at) => json_reply(200, &json!({ "instance": self.render(at, true) })),
                None => self.fail(&Trouble::NotFound),
            },
            (Method::Post, ["instances"]) => {
                let image = match body["os_id"].as_u64() {
                    Some(2136) => "debian-12",
                    Some(2284) => "ubuntu-24.04",
                    _ => return self.fail(&Trouble::Invalid("os_id is not valid".to_string())),
                };
                let keys: Vec<String> = body["sshkey_id"].as_array().into_iter().flatten().filter_map(text_of).collect();
                let password_asked = body.get("password").is_some();
                // Vultr takes the user data in base64
                let user_data = body["user_data"].as_str().and_then(|text| base64::engine::general_purpose::STANDARD.decode(text).ok()).map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
                match self.make_server(NewServer { name: body["label"].as_str().unwrap_or_default(), size_id: body["plan"].as_str().unwrap_or_default(), place_id: body["region"].as_str().unwrap_or_default(), image, key_ids: keys, tags: Vec::new(), password_asked, user_data }) {
                    Ok(at) => json_reply(202, &json!({ "instance": self.render(at, false) })),
                    Err(kind) => self.fail(&kind),
                }
            }
            (Method::Delete, ["instances", id]) => {
                if self.delete_server(id) {
                    empty(204)
                } else {
                    self.fail(&Trouble::NotFound)
                }
            }
            (Method::Post, ["instances", id, "ipv4", "reverse"]) => match self.by_id(id) {
                Some(at) if body["ip"].as_str() == Some(self.servers[at].ipv4.as_str()) => {
                    self.servers[at].rdns = body["reverse"].as_str().map(str::to_string);
                    empty(204)
                }
                Some(_) => self.fail(&Trouble::Invalid("ip not owned by instance".to_string())),
                None => self.fail(&Trouble::NotFound),
            },
            _ => self.fail(&Trouble::NotFound),
        }
    }

    // ---- DigitalOcean ----------------------------------------------------------------------

    fn digitalocean(&mut self, method: Method, segments: &[&str], query: &str, body: &Value) -> HttpReply {
        let listed = |key: &str, items: Vec<Value>| json_reply(200, &json!({ key: items, "links": {}, "meta": { "total": 0 } }));
        match (method, segments) {
            (Method::Get, ["regions"]) => listed(
                "regions",
                self.places.iter().map(|p| json!({ "slug": p.id, "name": format!("{} 1", p.city), "available": true, "sizes": self.sizes.iter().filter(|z| z.places.iter().any(|(id, stock)| *id == p.id && *stock)).map(|z| z.id.clone()).collect::<Vec<_>>() })).collect(),
            ),
            (Method::Get, ["sizes"]) => listed(
                "sizes",
                self.sizes.iter().map(|z| json!({ "slug": z.id, "memory": z.memory_mb, "vcpus": z.cpus, "disk": z.disk_gb, "price_monthly": number(&z.monthly), "price_hourly": number(&z.hourly), "regions": z.places.iter().map(|(p, _)| p).collect::<Vec<_>>(), "available": true })).collect(),
            ),
            (Method::Get, ["account", "keys"]) => listed("ssh_keys", self.keys.iter().map(|k| json!({ "id": k.id.parse::<u64>().unwrap_or(0), "name": k.name, "public_key": k.public_key, "fingerprint": "aa:bb" })).collect()),
            (Method::Post, ["account", "keys"]) => {
                let line = body["public_key"].as_str().unwrap_or_default();
                if line.trim().is_empty() {
                    return self.fail(&Trouble::Invalid("SSH Key is invalid".to_string()));
                }
                if self.key_exists(line) {
                    return self.fail(&Trouble::DuplicateKey);
                }
                let id = self.make_key(body["name"].as_str().unwrap_or_default(), line);
                json_reply(201, &json!({ "ssh_key": { "id": id.parse::<u64>().unwrap_or(0), "fingerprint": "aa:bb", "public_key": line, "name": body["name"] } }))
            }
            (Method::Delete, ["account", "keys", id]) => {
                self.keys.retain(|k| k.id != *id);
                empty(204)
            }
            (Method::Get, ["droplets"]) => {
                let tag = query_value(query, "tag_name");
                let mut out = Vec::new();
                for at in 0..self.servers.len() {
                    if tag.as_ref().is_none_or(|t| self.servers[at].tags.contains(t)) {
                        out.push(self.render(at, true));
                    }
                }
                listed("droplets", out)
            }
            (Method::Get, ["droplets", id]) => match self.by_id(id) {
                Some(at) => json_reply(200, &json!({ "droplet": self.render(at, true) })),
                None => self.fail(&Trouble::NotFound),
            },
            (Method::Post, ["droplets"]) => {
                let image = body["image"].as_str().unwrap_or_default();
                if !matches!(image, "debian-12-x64" | "ubuntu-24-04-x64") {
                    return self.fail(&Trouble::Invalid(format!("image {image} is not valid")));
                }
                let keys: Vec<String> = body["ssh_keys"].as_array().into_iter().flatten().filter_map(text_of).collect();
                let tags: Vec<String> = body["tags"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(str::to_string)).collect();
                // the sim keeps the system by the one name every dialect shares
                let image = if image == "debian-12-x64" { "debian-12" } else { "ubuntu-24.04" };
                match self.make_server(NewServer { name: body["name"].as_str().unwrap_or_default(), size_id: body["size"].as_str().unwrap_or_default(), place_id: body["region"].as_str().unwrap_or_default(), image, key_ids: keys, tags, password_asked: false, user_data: body["user_data"].as_str().map(str::to_string) }) {
                    Ok(at) => json_reply(202, &json!({ "droplet": self.render(at, false), "links": { "actions": [{ "id": 1, "rel": "create" }] } })),
                    Err(kind) => self.fail(&kind),
                }
            }
            (Method::Delete, ["droplets", id]) => {
                if self.delete_server(id) {
                    empty(204)
                } else {
                    self.fail(&Trouble::NotFound)
                }
            }
            (Method::Post, ["droplets", id, "actions"]) => match (self.by_id(id), body["type"].as_str()) {
                (Some(at), Some("rename")) => {
                    let name = body["name"].as_str().unwrap_or_default().to_string();
                    self.servers[at].name = name.clone();
                    if name.contains('.') {
                        self.servers[at].rdns = Some(name);
                    }
                    json_reply(201, &json!({ "action": { "id": 9, "status": "in-progress", "type": "rename" } }))
                }
                (Some(_), _) => self.fail(&Trouble::Invalid("unknown action type".to_string())),
                (None, _) => self.fail(&Trouble::NotFound),
            },
            _ => self.fail(&Trouble::NotFound),
        }
    }

    // ---- Linode ------------------------------------------------------------------------------

    fn linode(&mut self, method: Method, segments: &[&str], call: &HttpCall, body: &Value) -> HttpReply {
        let listed = |items: Vec<Value>| json_reply(200, &json!({ "data": items, "page": 1, "pages": 1, "results": 0 }));
        match (method, segments) {
            (Method::Get, ["regions"]) => listed(self.places.iter().map(|p| json!({ "id": p.id, "label": format!("{}, {}", p.city, p.country), "country": p.country.to_ascii_lowercase(), "capabilities": ["Linodes"], "status": "ok" })).collect()),
            (Method::Get, ["linode", "types"]) => listed(
                self.sizes
                    .iter()
                    .map(|z| json!({ "id": z.id, "label": z.id, "class": if z.cpus == 1 && z.memory_mb == 1024 { "nanode" } else { "standard" }, "memory": z.memory_mb, "vcpus": z.cpus, "disk": z.disk_gb * 1024, "price": { "monthly": number(&z.monthly), "hourly": number(&z.hourly) } }))
                    .collect(),
            ),
            (Method::Get, ["linode", "instances"]) => {
                let filter: Value = header_of(call, "X-Filter").and_then(|f| serde_json::from_str(&f).ok()).unwrap_or(Value::Null);
                let wanted = filter["label"].as_str().map(str::to_string);
                let mut out = Vec::new();
                for at in 0..self.servers.len() {
                    if wanted.as_ref().is_none_or(|n| *n == self.servers[at].name) {
                        out.push(self.render(at, true));
                    }
                }
                listed(out)
            }
            (Method::Get, ["linode", "instances", id]) => match self.by_id(id) {
                Some(at) => json_reply(200, &self.render(at, true)),
                None => self.fail(&Trouble::NotFound),
            },
            (Method::Post, ["linode", "instances"]) => {
                let image = match body["image"].as_str() {
                    Some("linode/debian12") => "debian-12",
                    Some("linode/ubuntu24.04") => "ubuntu-24.04",
                    _ => return self.fail(&Trouble::Invalid("image is not valid".to_string())),
                };
                let keys = body["authorized_keys"].as_array().cloned().unwrap_or_default();
                let password_asked = body.get("root_pass").is_some();
                if keys.is_empty() && !password_asked {
                    return error_reply(Dialect::Linode, 400, "root_pass", "root_pass is required when authorized_keys and authorized_users are not given");
                }
                // a Linode takes the key inside the call and has no list of keys: the server keeps the lines
                let lines: Vec<String> = keys.iter().filter_map(Value::as_str).map(str::to_string).collect();
                match self.make_server(NewServer { name: body["label"].as_str().unwrap_or_default(), size_id: body["type"].as_str().unwrap_or_default(), place_id: body["region"].as_str().unwrap_or_default(), image, key_ids: lines, tags: body["tags"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(str::to_string)).collect(), password_asked, user_data: None }) {
                    Ok(at) => json_reply(200, &self.render(at, false)),
                    Err(kind) => self.fail(&kind),
                }
            }
            (Method::Delete, ["linode", "instances", id]) => {
                if self.delete_server(id) {
                    json_reply(200, &json!({}))
                } else {
                    self.fail(&Trouble::NotFound)
                }
            }
            (Method::Put, ["networking", "ips", address]) => match self.servers.iter().position(|s| s.ipv4 == *address) {
                Some(at) => {
                    let name = body["rdns"].as_str().unwrap_or_default().to_ascii_lowercase();
                    if !self.forward_dns.contains(&name) {
                        return error_reply(Dialect::Linode, 400, "rdns", "Forward DNS must already be set up for reverse DNS to be applied");
                    }
                    self.servers[at].rdns = Some(name.clone());
                    json_reply(200, &json!({ "address": address, "rdns": name }))
                }
                None => self.fail(&Trouble::NotFound),
            },
            _ => self.fail(&Trouble::NotFound),
        }
    }
}

#[cfg(test)]
#[path = "vm_sim_test.rs"]
pub(crate) mod vm_sim_test;

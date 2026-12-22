//! What azctl asks of a provider's API, whichever provider it is: the [`Adapter`] a provider type
//! with an API implements (`adapters/`), and the shapes its answers come in. A call a type cannot
//! make answers [`unsupported`]; the type's capabilities ([`super::schema::Capability`]) say
//! beforehand which ones it makes.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::configured::Configured;
use super::Api;
use crate::ctl::firewall::Inputs;
use crate::ctl::out;

/// What kind of machine a server is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServerKind {
    /// A machine of its own (bare metal): its boot disk is named at provisioning, its address is
    /// static.
    #[default]
    Dedicated,
    /// A virtual machine: one root disk (`/dev/sda`), its address from DHCP.
    Virtual,
}

/// A server as its provider lists it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RentedServer {
    /// The provider's id for it (a server number, a virtual server's id): what its calls take.
    pub id: String,
    pub kind: ServerKind,
    /// The provider's name for it (empty: none).
    pub name: String,
    /// Its public IPv4 (empty: none): how it is matched to a node.
    pub ip: String,
    /// The product or server type it is.
    pub product: String,
    /// Where it stands, as the provider names the place.
    pub location: String,
    /// The building (the failure domain of `block placement`), when the provider names one.
    pub datacenter: Option<String>,
    pub status: String,
    /// Cancelled at the provider (it goes at the end of its term).
    pub cancelled: bool,
}

/// A server product the provider sells through its API.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Product {
    pub id: String,
    pub name: String,
    /// The monthly net price, as the provider writes it (`104.00`).
    pub price_monthly_net: Option<String>,
    /// The one-time setup fee, net.
    pub price_setup_net: Option<String>,
    /// Where it is sold (the provider's location codes).
    pub locations: Vec<String>,
}

/// One order of a server.
#[derive(Debug, Clone, Copy)]
pub struct OrderRequest<'a> {
    pub product: &'a Product,
    pub location: &'a str,
    /// An SSH public key the rescue system lets in.
    pub ssh_key: Option<&'a str>,
    /// With a 10 Gbit/s uplink.
    pub uplink_10g: bool,
}

/// A server booted into its provider's rescue system.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rescue {
    /// The rescue system's one-time root password; empty when the key alone lets in. Never in a
    /// progress line (ARCH27 K11-2): `node rescue` hands it over in its document.
    pub password: azlin_proto::Secret<String>,
    /// The rescue system's SSH host keys (`<type> <base64>`) as the provider's API names them, over
    /// its authenticated connection: the only keys the provisioning's SSH session takes
    /// (`fleet::flash`, ENTERPRISE27 n10). Empty when the provider names none.
    pub host_keys: Vec<String>,
}

/// `s` as a known_hosts key (`<type> <base64>`) when it is one: its blob decodes and begins with
/// the type it is said to be (the SSH wire format's length-prefixed name).
pub fn host_key_line(s: &str) -> Option<String> {
    let mut words = s.split_whitespace();
    let (kind, b64) = (words.next()?, words.next()?);
    let blob = azlin_proto::b64_decode(b64)?;
    let len: [u8; 4] = blob.get(..4)?.try_into().ok()?;
    let name = blob.get(4..4 + u32::from_be_bytes(len) as usize)?;
    (name == kind.as_bytes()).then(|| format!("{kind} {b64}"))
}

/// The SSH host keys a provider's answer names (`host_key`: key lines, or objects holding one as
/// `data`, also under `key`); an entry that is no key (a bare fingerprint) is left out.
pub fn named_host_keys(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            e.as_str()
                .or_else(|| e["data"].as_str())
                .or_else(|| e["key"]["data"].as_str())
                .and_then(host_key_line)
        })
        .collect()
}

/// An order the provider took: its id and its status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ordered {
    pub id: String,
    pub status: String,
}

/// One server as a monthly cost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerCost {
    pub name: String,
    pub monthly_cents: Option<i64>,
    /// Why there is no price.
    pub note: Option<String>,
}

/// A node behind a provider's firewall: its name, its server there and what its firewall lets in.
#[derive(Debug, Clone)]
pub struct FirewallNode {
    pub node: String,
    pub server: RentedServer,
    pub inputs: Inputs,
}

/// One change of a provider's firewall: what the plan says, its warnings, and what
/// [`Adapter::firewall_apply`] sends (`method` and `path` name it in the plan's details).
#[derive(Debug, Clone, PartialEq)]
pub struct FirewallChange {
    pub step: String,
    pub warnings: Vec<String>,
    pub method: String,
    pub path: String,
    pub body: Value,
}

// ---- DNS ---------------------------------------------------------------------------------------

/// One name and type of a zone with its values (records of the same name and type folded
/// together).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordSet {
    /// Relative to the zone (`n1`, `_acme-challenge`, `@`).
    pub name: String,
    /// The record type (`A`, `TXT`); with the name the key a sync compares by.
    pub typ: String,
    /// The values, TXT values without their quotes.
    pub values: Vec<String>,
    /// The provider's record ids, one per value in the same order; empty when it has none.
    pub ids: Vec<String>,
}

/// A zone at a DNS provider.
#[async_trait::async_trait]
pub trait Zone: Send + Sync {
    /// Every name and type of the zone.
    async fn record_sets(&self) -> anyhow::Result<Vec<RecordSet>>;
    /// `name` / `typ` holds exactly `value` afterwards: created with `ttl`, or its values replaced
    /// (`existing`: what [`Zone::record_sets`] said it holds now).
    async fn set_one(
        &self,
        name: &str,
        typ: &str,
        value: &str,
        ttl: u32,
        existing: Option<&RecordSet>,
    ) -> anyhow::Result<()>;
    /// A TXT value at `name` next to any other there (DNS-01: the wildcard's and the apex's at the
    /// same name); the handle [`Zone::remove_txt`] takes.
    async fn add_txt(&self, name: &str, value: &str, ttl: u32) -> anyhow::Result<String>;
    /// Removes the one TXT value [`Zone::add_txt`] added.
    async fn remove_txt(&self, handle: &str) -> anyhow::Result<()>;
}

/// The sets of `sets` by `(name, type)`.
pub fn by_key(sets: &[RecordSet]) -> BTreeMap<(String, String), &RecordSet> {
    sets.iter()
        .map(|s| ((s.name.clone(), s.typ.clone()), s))
        .collect()
}

/// What one of a DNS provider's APIs said to the configured token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Answer {
    /// 200: the API serves this token; `zones` it sees, `zone_found` whether the failover zone is
    /// among them (none: no failover zone configured).
    Answered {
        zones: u64,
        zone_found: Option<bool>,
    },
    /// 401 / 403: the token is not one of this API's.
    Denied,
    /// 404 / 410 / a redirect: the API (or this path of it) is gone.
    Gone { status: u16 },
    /// Any other status.
    Error { status: u16 },
    /// No answer (DNS, TLS, a timeout) or no token to send.
    Unreachable { error: String },
}

impl Answer {
    /// The API serves the token (and the zone, when `zone` is asked for).
    pub fn serves(&self, zone: bool) -> bool {
        match self {
            Answer::Answered { zone_found, .. } => !zone || *zone_found == Some(true),
            _ => false,
        }
    }

    pub fn words(&self) -> String {
        match self {
            Answer::Answered { zones, zone_found } => format!(
                "answers: {zones} zone(s){}",
                match zone_found {
                    Some(true) => ", the failover zone among them",
                    Some(false) => ", the failover zone NOT among them",
                    None => "",
                }
            ),
            Answer::Denied => "refuses the token (401/403)".into(),
            Answer::Gone { status } => format!("gone ({status})"),
            Answer::Error { status } => format!("answered {status}"),
            Answer::Unreachable { error } => format!("no answer: {error}"),
        }
    }
}

/// One API's line of `dns check`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApiCheck {
    /// Which API was asked: a value of the provider's choice field.
    pub api: String,
    /// The URL asked.
    pub url: String,
    /// What it said; the verdict and the GUI read it.
    pub answer: Answer,
}

/// `azctl dns check --json`: which of the DNS provider's APIs answers its token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DnsCheckDoc {
    /// The DNS provider of the failover domain (its name in the environment).
    pub provider: String,
    /// Its type.
    #[serde(rename = "type")]
    pub kind: String,
    /// The provider's field that picks the API (`azctl providers set <provider> --set
    /// <field>=<api>`); empty when its type has one API.
    pub field: String,
    /// The API the field picks now.
    pub configured: String,
    /// The failover zone (none: the failover domain is not configured).
    pub zone_id: Option<String>,
    /// The failover domain's name (a zone may be named by it).
    pub domain: String,
    /// Each API's answer.
    pub apis: Vec<ApiCheck>,
    /// The API to configure (none: none answers the token).
    pub recommended: Option<String>,
    /// The configured API answers and sees the zone (when one is configured).
    pub ok: bool,
    /// What to do, in a sentence.
    pub advice: String,
}

/// `dns check` as text.
pub fn check_text(d: &DnsCheckDoc) -> String {
    let mut out = format!(
        "{} ({}){} (failover zone {}, {})\n",
        d.provider,
        d.kind,
        if d.field.is_empty() {
            String::new()
        } else {
            format!(": {} = {}", d.field, d.configured)
        },
        d.zone_id.as_deref().unwrap_or("not configured"),
        d.domain
    );
    for a in &d.apis {
        out.push_str(&format!("  {:<7} {}: {}\n", a.api, a.url, a.answer.words()));
    }
    out.push_str(&format!("{}\n", d.advice));
    out
}

/// The error of a call the provider's type does not make.
pub fn unsupported(p: &Configured, what: &str) -> anyhow::Error {
    out::err(
        out::REFUSED,
        format!(
            "provider {} is of type {}, which cannot {what}",
            p.name, p.kind.id
        ),
    )
}

/// The calls of a provider type's API. Every method has an answer for a type that cannot make the
/// call ([`unsupported`], nothing, or `None`); a type implements what its capabilities say.
#[async_trait::async_trait]
pub trait Adapter: Send + Sync {
    /// The servers of the provider's account (capability `servers`).
    async fn servers(&self, _api: &Api, p: &Configured) -> anyhow::Result<Vec<RentedServer>> {
        Err(unsupported(p, "list servers"))
    }

    /// The products matching `server_type` sold in one of `locations` (none: anywhere), cheapest
    /// match first as the provider lists them (capability `order`).
    async fn products(
        &self,
        _api: &Api,
        p: &Configured,
        _server_type: &str,
        _locations: &[String],
    ) -> anyhow::Result<Vec<Product>> {
        Err(unsupported(p, "order servers"))
    }

    /// One server ordered: a POST, never tried twice (capability `order`).
    async fn order(
        &self,
        _api: &Api,
        p: &Configured,
        _o: &OrderRequest<'_>,
    ) -> anyhow::Result<Ordered> {
        Err(unsupported(p, "order servers"))
    }

    /// A virtual server created (capability `create`): `server_type` and `location` as given, else
    /// the provider's own fields of that name.
    async fn create(
        &self,
        _api: &Api,
        p: &Configured,
        _name: &str,
        _server_type: Option<&str>,
        _location: Option<&str>,
    ) -> anyhow::Result<RentedServer> {
        Err(unsupported(p, "create virtual servers"))
    }

    /// The server type and location a [`Adapter::create`] takes: the given ones, else the
    /// provider's own; why not when one is missing.
    fn create_spec(
        &self,
        p: &Configured,
        _server_type: Option<&str>,
        _location: Option<&str>,
    ) -> Result<(String, String), String> {
        Err(format!(
            "provider {} is of type {}, which cannot create virtual servers",
            p.name, p.kind.id
        ))
    }

    /// The server booted into the provider's rescue system (a reset included): its one-time
    /// password and the host keys the provider names for it.
    async fn rescue(
        &self,
        _api: &Api,
        p: &Configured,
        _s: &RentedServer,
        _ssh_key: Option<&str>,
    ) -> anyhow::Result<Rescue> {
        Err(unsupported(p, "boot a server into a rescue system"))
    }

    /// A reset: software, or `hard` (power).
    async fn reset(
        &self,
        _api: &Api,
        p: &Configured,
        _s: &RentedServer,
        _hard: bool,
    ) -> anyhow::Result<()> {
        Err(unsupported(p, "reset a server"))
    }

    /// The server cancelled at `date` (`now`: the next possible date).
    async fn cancel(
        &self,
        _api: &Api,
        p: &Configured,
        _s: &RentedServer,
        _date: &str,
    ) -> anyhow::Result<()> {
        Err(unsupported(p, "cancel a server"))
    }

    /// The PTR record of `ip` (capability `reverse-dns`).
    async fn set_rdns(
        &self,
        _api: &Api,
        p: &Configured,
        _ip: &str,
        _ptr: &str,
    ) -> anyhow::Result<()> {
        Err(unsupported(p, "set reverse DNS"))
    }

    /// The IPv4 gateway of a dedicated server's `ip` as the provider names it (none: unknown).
    async fn gateway(&self, _api: &Api, _p: &Configured, _ip: &str) -> Option<String> {
        None
    }

    /// The account's servers as monthly costs (capability `costs`); `prices` are the operator's
    /// monthly net prices by server type, for types the provider lists none for.
    async fn costs(
        &self,
        _api: &Api,
        p: &Configured,
        _prices: &BTreeMap<String, i64>,
    ) -> anyhow::Result<Vec<ServerCost>> {
        Err(unsupported(p, "price its servers"))
    }

    /// The changes that put the provider's firewall in front of `nodes` of block `block`
    /// (capability `firewall`); `all` is the block's inputs with every node as a peer. `Err`:
    /// why the firewall cannot take the block (refused, nothing sent).
    fn firewall_plan(
        &self,
        p: &Configured,
        _env: &str,
        _block: &str,
        _nodes: &[FirewallNode],
        _all: &Inputs,
    ) -> Result<Vec<FirewallChange>, String> {
        Err(format!(
            "provider {} is of type {}, which has no firewall azctl sets",
            p.name, p.kind.id
        ))
    }

    /// Sends one change of [`Adapter::firewall_plan`].
    async fn firewall_apply(
        &self,
        _api: &Api,
        p: &Configured,
        _change: &FirewallChange,
    ) -> anyhow::Result<()> {
        Err(unsupported(p, "set a firewall"))
    }

    /// The state of the provider's firewall in front of `s` (a node of `block`), in words, and
    /// whether it is in force (none: not known). Read-only.
    async fn firewall_state(
        &self,
        _api: &Api,
        _p: &Configured,
        _env: &str,
        _block: &str,
        _s: &RentedServer,
    ) -> (String, Option<bool>) {
        ("none".to_string(), Some(false))
    }

    /// The zone `zone_id` (capability `dns`).
    fn zone<'a>(
        &self,
        _api: &'a Api,
        _p: &Configured,
        _zone_id: &str,
    ) -> Option<Box<dyn Zone + 'a>> {
        None
    }

    /// `dns check`: which of the provider's DNS APIs answers its token, read-only (none: the type
    /// has nothing to check).
    async fn dns_check(
        &self,
        _api: &Api,
        _p: &Configured,
        _zone_id: Option<&str>,
        _domain: &str,
    ) -> Option<DnsCheckDoc> {
        None
    }
}

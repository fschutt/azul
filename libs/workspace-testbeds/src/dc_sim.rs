//! A Domain Connect provider on the virtual network, written from the specification
//! (`github.com/Domain-Connect/spec`, `Domain Connect Spec Draft.adoc`, the synchronous flow) and
//! from what the pages of Cloudflare and GoDaddy say about it. One simulator, three flavours:
//! [`Flavour::Cloudflare`], [`Flavour::GoDaddy`] and [`Flavour::Other`] (a provider that follows
//! the specification and nothing more).
//!
//! What it does, in the order a real provider does it:
//!
//! 1. `GET <api>/v2/<domain>/settings` answers the provider's settings (`providerId`,
//!    `providerName`, `urlAPI`, `urlSyncUX`) for a domain it hosts, and 404 for any other.
//! 2. `GET <api>/v2/domainTemplates/providers/<providerId>/services/<serviceId>` answers 200 when
//!    the provider has turned the template on ([`Config::onboarded`]) and 404 when it has not.
//! 3. `GET <ux>/v2/domainTemplates/providers/<providerId>/services/<serviceId>/apply?...` is the
//!    page the user's browser opens. The provider checks the link: the domain is its own, the
//!    template is on, every variable is there, the redirect address is allowed, and (the template
//!    names a `syncPubKeyDomain`) the signature is valid for the public key that the TXT records
//!    at `<key>.<syncPubKeyDomain>` hold. A link that fails shows an error page and writes nothing.
//!    A link that passes shows what will change and two buttons.
//! 4. Approve: the provider writes the records of the template into the zone behind the test DNS
//!    server and sends the browser to the redirect address; cancel: it sends the browser there
//!    with `error=access_denied` and writes nothing. A redirect proves nothing about the records:
//!    the app reads the DNS.
//!
//! The signature check uses `azworkspace_signer::dnskey::parse` and `rs256`, the same code that
//! a provider's library does in spirit: RSA PKCS#1 v1.5 with SHA-256 over the query string
//! without `sig` and `key`, as it was sent. The compatibility case is named in the README.
//!
//! Where it differs from the real providers (the README repeats this list):
//! - the page is a plain HTML list with two forms, not the provider's design, and the sign-in the
//!   real page asks for is not there;
//! - a record type the templates of this project do not use (`SRV`, `NS`, `REDIR301`, ...) is
//!   refused;
//! - Cloudflare's page says that it ignores `txtConflictMatchingMode`, `essential`, `warnPhishing`
//!   and `syncRedirectDomain`; the simulator does the same in that flavour, so an old DMARC record
//!   stays and two stand side by side. What Cloudflare really does for `A`, `MX` and `CNAME`
//!   at a name that has a record is not on its page; the simulator replaces them in every flavour;
//! - which parameter name Cloudflare reads for the signature (`sig` of the specification or
//!   `signature` of its page) is not known; the simulator reads `sig` and `key`;
//! - whether Cloudflare or GoDaddy accept an RSA key of 3072 or 4096 bits is not known; the
//!   simulator accepts 2048 to 4096;
//! - the public key is read from the zone object directly, not through DNS packets (the DNS
//!   client against the DNS server is tested in `dns_adapter_tests`).

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{Ipv4Addr, Ipv6Addr},
    sync::{Arc, Mutex},
};

use azul_storage::transport::{HttpCall, HttpReply, Method};
use azworkspace_core::domain_connect::{percent_encode, Service};
use azworkspace_signer::{dnskey, rs256::base64_decode};
use serde_json::{json, Value};

use crate::{
    dns_server::{Rdata, Zone},
    net::{decode, json_reply, split_url, Site, VirtualNet},
};

/// The three providers the simulator can be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flavour {
    Cloudflare,
    GoDaddy,
    /// A provider that follows the specification and nothing more.
    Other,
}

/// Where the public key of a signer is read from: the TXT records at a name.
pub trait KeyDirectory: Send + Sync {
    /// The TXT records of `name` (the text of each), or why they could not be read.
    ///
    /// # Errors
    ///
    /// The directory cannot be asked.
    fn txt(&self, name: &str) -> Result<Vec<String>, String>;
}

/// The key records live in the zone behind the test DNS server.
pub struct ZoneKeys(pub Zone);

impl KeyDirectory for ZoneKeys {
    fn txt(&self, name: &str) -> Result<Vec<String>, String> {
        Ok(self.0.texts(name, 16))
    }
}

/// What a provider is, and how it behaves.
#[derive(Clone, Debug)]
pub struct Config {
    pub flavour: Flavour,
    pub provider_id: String,
    pub provider_name: String,
    pub display_name: Option<String>,
    /// The host of the settings and the template probe (`api.cloudflare.com`).
    pub api_host: String,
    /// The path in front of `/v2/...` on that host (`/client/v4/dns/domainconnect`, or empty).
    pub api_path: String,
    /// The host of the page the browser opens (`dash.cloudflare.com`).
    pub ux_host: String,
    /// The path in front of `/v2/...` on that host (`/domainconnect`).
    pub ux_path: String,
    /// The service ids this provider has turned on.
    pub onboarded: Vec<String>,
    /// The signature must be the last parameter of the link (Cloudflare's page says so).
    pub signature_last: bool,
    /// The provider honours `txtConflictMatchingMode`, `essential` and `syncRedirectDomain`.
    pub honours_template_rules: bool,
}

impl Config {
    /// What the pages of Cloudflare and the live answers of its API say: the API under
    /// `api.cloudflare.com/client/v4/dns/domainconnect`, the page at `dash.cloudflare.com`, the
    /// signature last, and the template rules ignored.
    #[must_use]
    pub fn cloudflare() -> Config {
        Config {
            flavour: Flavour::Cloudflare,
            provider_id: "cloudflare.com".to_string(),
            provider_name: "Cloudflare".to_string(),
            display_name: Some("Cloudflare".to_string()),
            api_host: "api.cloudflare.com".to_string(),
            api_path: "/client/v4/dns/domainconnect".to_string(),
            ux_host: "dash.cloudflare.com".to_string(),
            ux_path: "/domainconnect".to_string(),
            onboarded: all_services(),
            signature_last: true,
            honours_template_rules: false,
        }
    }

    /// GoDaddy: `domainconnect.api.godaddy.com` and `dcc.godaddy.com`; it follows the template rules.
    #[must_use]
    pub fn godaddy() -> Config {
        Config {
            flavour: Flavour::GoDaddy,
            provider_id: "godaddy.com".to_string(),
            provider_name: "GoDaddy".to_string(),
            display_name: None,
            api_host: "domainconnect.api.godaddy.com".to_string(),
            api_path: String::new(),
            ux_host: "dcc.godaddy.com".to_string(),
            ux_path: "/manage/dnstemplate".to_string(),
            onboarded: all_services(),
            signature_last: false,
            honours_template_rules: true,
        }
    }

    /// Another provider: it follows the specification (and so the template rules).
    #[must_use]
    pub fn other() -> Config {
        Config {
            flavour: Flavour::Other,
            provider_id: "dns-example.net".to_string(),
            provider_name: "ExampleDNS".to_string(),
            display_name: None,
            api_host: "domainconnect.dns-example.net".to_string(),
            api_path: String::new(),
            ux_host: "dc.dns-example.net".to_string(),
            ux_path: "/sync".to_string(),
            onboarded: all_services(),
            signature_last: false,
            honours_template_rules: true,
        }
    }

    /// The value of the `_domainconnect` TXT record of a zone at this provider: the host, and the path.
    #[must_use]
    pub fn discovery_value(&self) -> String {
        format!("{}{}", self.api_host, self.api_path)
    }

    /// `urlSyncUX`: where the app builds its link.
    #[must_use]
    pub fn url_sync_ux(&self) -> String {
        format!("https://{}{}", self.ux_host, self.ux_path)
    }
}

fn all_services() -> Vec<String> {
    [Service::MailStalwart, Service::PagesProxy, Service::PagesProxyTwo].iter().map(|s| s.id().to_string()).collect()
}

/// How the provider misbehaves, for the cases a real one brings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Behaviour {
    #[default]
    Normal,
    /// The settings call answers this status (a provider that is having a bad day).
    SettingsStatus(u16),
    /// The template probe answers this status (not 404, not 200).
    ProbeStatus(u16),
    /// The page of the link answers 500 with an HTML error page.
    ApplyErrorPage,
}

/// Why a link was refused. The code is a fixed word for the tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rejection {
    UnknownProvider,
    UnknownTemplate,
    MissingParameter(&'static str),
    UnknownDomain,
    MissingVariable(String),
    SignatureRequired,
    SignatureNotLast,
    KeyNotFound,
    KeyUnreadable,
    DirectoryDown,
    BadSignature,
    RedirectNotAllowed,
}

impl Rejection {
    /// A fixed word.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Rejection::UnknownProvider => "unknown-provider",
            Rejection::UnknownTemplate => "unknown-template",
            Rejection::MissingParameter(_) => "missing-parameter",
            Rejection::UnknownDomain => "unknown-domain",
            Rejection::MissingVariable(_) => "missing-variable",
            Rejection::SignatureRequired => "signature-required",
            Rejection::SignatureNotLast => "signature-not-last",
            Rejection::KeyNotFound => "key-not-found",
            Rejection::KeyUnreadable => "key-unreadable",
            Rejection::DirectoryDown => "directory-down",
            Rejection::BadSignature => "bad-signature",
            Rejection::RedirectNotAllowed => "redirect-not-allowed",
        }
    }

    fn text(&self) -> String {
        match self {
            Rejection::UnknownProvider => "This service provider is not known.".to_string(),
            Rejection::UnknownTemplate => "This template is not available.".to_string(),
            Rejection::MissingParameter(name) => format!("The parameter {name} is missing."),
            Rejection::UnknownDomain => "This domain is not managed here.".to_string(),
            Rejection::MissingVariable(name) => format!("The variable {name} is missing."),
            Rejection::SignatureRequired => "This request must be signed.".to_string(),
            Rejection::SignatureNotLast => "The signature must be the last parameter.".to_string(),
            Rejection::KeyNotFound => "The public key of the service provider was not found.".to_string(),
            Rejection::KeyUnreadable => "The public key of the service provider cannot be read.".to_string(),
            Rejection::DirectoryDown => "The public key of the service provider could not be looked up.".to_string(),
            Rejection::BadSignature => "The signature is not valid.".to_string(),
            Rejection::RedirectNotAllowed => "The redirect address is not allowed.".to_string(),
        }
    }
}

/// What happened, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Settings(String),
    Probe { service: String, status: u16 },
    Opened { session: u64 },
    Rejected(&'static str),
    Approved { session: u64, changes: Vec<String> },
    Cancelled(u64),
    Failed { session: u64, why: String },
}

/// A link that passed and waits for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub id: u64,
    pub domain: String,
    pub host: Option<String>,
    pub service: String,
    pub variables: BTreeMap<String, String>,
    pub groups: Option<Vec<String>>,
    pub state: Option<String>,
    pub redirect_uri: String,
    pub done: bool,
    /// What the page lists.
    pub rows: Vec<String>,
}

/// What an approval did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Approval {
    /// Where the browser is sent.
    pub redirect: String,
    /// One line per change.
    pub changes: Vec<String>,
}

struct TplRecord {
    group: Option<String>,
    kind: String,
    host: String,
    points_to: Option<String>,
    data: Option<String>,
    priority: Option<u16>,
    /// A service record: the service (`_imaps`), the protocol (`_tcp`), the weight and the port.
    service: Option<String>,
    protocol: Option<String>,
    weight: Option<u16>,
    port: Option<u16>,
    spf_rules: Option<String>,
    conflict_mode: Option<String>,
    conflict_prefix: Option<String>,
    essential: bool,
}

struct Template {
    id: String,
    sync_pub_key_domain: Option<String>,
    sync_redirect_domain: Option<String>,
    records: Vec<TplRecord>,
    variables: BTreeSet<String>,
}

fn variables_in(text: &str, into: &mut BTreeSet<String>) {
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else { break };
        let name = &after[..end];
        if !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') && !matches!(name, "fqdn" | "domain" | "host") {
            into.insert(name.to_string());
        }
        rest = &after[end + 1..];
    }
}

fn read_template(service: Service) -> Option<Template> {
    let json: Value = serde_json::from_str(service.template()).ok()?;
    let text = |v: &Value, name: &str| v.get(name).and_then(Value::as_str).map(str::to_string);
    let mut variables = BTreeSet::new();
    let mut records = Vec::new();
    for record in json.get("records")?.as_array()? {
        for value in record.as_object()?.values() {
            if let Some(t) = value.as_str() {
                variables_in(t, &mut variables);
            }
        }
        records.push(TplRecord {
            group: text(record, "groupId"),
            kind: text(record, "type")?,
            // a service record names its host part `name`, the others `host`
            host: text(record, "host").or_else(|| text(record, "name")).unwrap_or_else(|| "@".to_string()),
            points_to: text(record, "pointsTo").or_else(|| text(record, "target")),
            data: text(record, "data"),
            priority: record.get("priority").and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok()),
            service: text(record, "service"),
            protocol: text(record, "protocol"),
            weight: record.get("weight").and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok()),
            port: record.get("port").and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok()),
            spf_rules: text(record, "spfRules"),
            conflict_mode: text(record, "txtConflictMatchingMode"),
            conflict_prefix: text(record, "txtConflictMatchingPrefix"),
            essential: text(record, "essential").as_deref() == Some("OnApply"),
        });
    }
    Some(Template { id: text(&json, "serviceId")?, sync_pub_key_domain: text(&json, "syncPubKeyDomain"), sync_redirect_domain: text(&json, "syncRedirectDomain"), records, variables })
}

struct Managed {
    domain: String,
    zone: Zone,
}

struct State {
    behaviour: Behaviour,
    /// The service ids the provider has turned on.
    onboarded: BTreeSet<String>,
    managed: Vec<Managed>,
    sessions: Vec<Session>,
    events: Vec<Event>,
}

struct Shared {
    config: Config,
    keys: Arc<dyn KeyDirectory>,
    templates: Vec<Template>,
    state: Mutex<State>,
}

/// The provider. Clones share the same state.
#[derive(Clone)]
pub struct DcProvider {
    shared: Arc<Shared>,
}

/// The raw pairs of a query: `(raw text of the pair, decoded name, decoded value)`.
fn raw_pairs(query: &str) -> Vec<(String, String, String)> {
    query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (pair.to_string(), decode(name), decode(value))
        })
        .collect()
}

fn html_reply(status: u16, body: &str) -> HttpReply {
    HttpReply { status, headers: vec![("Content-Type".to_string(), "text/html; charset=utf-8".to_string())], body: body.as_bytes().to_vec() }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

impl DcProvider {
    /// A provider with this behaviour, whose public keys are read from `keys`.
    #[must_use]
    pub fn new(config: Config, keys: Arc<dyn KeyDirectory>) -> DcProvider {
        let templates = [Service::MailStalwart, Service::PagesProxy, Service::PagesProxyTwo].iter().filter_map(|s| read_template(*s)).collect();
        let onboarded = config.onboarded.iter().cloned().collect();
        let state = State { behaviour: Behaviour::Normal, onboarded, managed: Vec::new(), sessions: Vec::new(), events: Vec::new() };
        DcProvider { shared: Arc::new(Shared { config, keys, templates, state: Mutex::new(state) }) }
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        let mut guard = self.shared.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut guard)
    }

    /// The configuration.
    #[must_use]
    pub fn config(&self) -> &Config {
        &self.shared.config
    }

    /// Registers the API host and the page host on the network.
    pub fn install(&self, net: &VirtualNet) {
        net.add(&self.shared.config.api_host, Arc::new(self.clone()));
        net.add(&self.shared.config.ux_host, Arc::new(self.clone()));
    }

    /// The provider hosts `domain`: its records are written into `zone`.
    pub fn host_domain(&self, domain: &str, zone: Zone) {
        self.with(|s| s.managed.push(Managed { domain: domain.to_ascii_lowercase(), zone }));
    }

    /// Changes how the provider behaves from now on.
    pub fn set_behaviour(&self, behaviour: Behaviour) {
        self.with(|s| s.behaviour = behaviour);
    }

    /// Turns a template on or off (a provider that has not onboarded it answers 404).
    pub fn set_onboarded(&self, service: &str, on: bool) {
        self.with(|s| {
            if on {
                s.onboarded.insert(service.to_string());
            } else {
                s.onboarded.remove(service);
            }
        });
    }

    fn onboarded_set(&self) -> BTreeSet<String> {
        self.with(|s| s.onboarded.clone())
    }

    /// Everything that happened so far.
    #[must_use]
    pub fn events(&self) -> Vec<Event> {
        self.with(|s| s.events.clone())
    }

    /// The links that passed and wait for the user.
    #[must_use]
    pub fn pending(&self) -> Vec<Session> {
        self.with(|s| s.sessions.iter().filter(|x| !x.done).cloned().collect())
    }

    /// One session.
    #[must_use]
    pub fn session(&self, id: u64) -> Option<Session> {
        self.with(|s| s.sessions.iter().find(|x| x.id == id).cloned())
    }

    fn rejected(&self, why: &Rejection) -> HttpReply {
        self.with(|s| s.events.push(Event::Rejected(why.code())));
        html_reply(400, &format!("<html><body><h1>Something went wrong</h1><p>{}</p></body></html>", escape(&why.text())))
    }

    fn template(&self, service: &str) -> Option<&Template> {
        self.shared.templates.iter().find(|t| t.id == service)
    }

    fn handle_api(&self, path: &str) -> HttpReply {
        let behaviour = self.with(|s| s.behaviour);
        if let Some(rest) = path.strip_prefix("/v2/domainTemplates/providers/") {
            let parts: Vec<&str> = rest.split('/').collect();
            let [provider, "services", service] = parts.as_slice() else { return json_reply(404, &json!({})) };
            let known = *provider == "azlin.io" && self.template(service).is_some() && self.onboarded_set().contains(*service);
            let status = match behaviour {
                Behaviour::ProbeStatus(code) => code,
                _ if known => 200,
                _ => 404,
            };
            self.with(|s| s.events.push(Event::Probe { service: (*service).to_string(), status }));
            return if status == 200 { json_reply(200, &json!({ "version": 1 })) } else { json_reply(status, &json!({})) };
        }
        let Some(domain) = path.strip_prefix("/v2/").and_then(|r| r.strip_suffix("/settings")) else { return json_reply(404, &json!({})) };
        let domain = domain.to_ascii_lowercase();
        self.with(|s| s.events.push(Event::Settings(domain.clone())));
        if let Behaviour::SettingsStatus(code) = behaviour {
            return json_reply(code, &json!({}));
        }
        if !self.with(|s| s.managed.iter().any(|m| m.domain == domain)) {
            return json_reply(404, &json!({ "code": "DomainNotFound" }));
        }
        let config = &self.shared.config;
        let mut settings = json!({
            "providerId": config.provider_id,
            "providerName": config.provider_name,
            "urlSyncUX": config.url_sync_ux(),
            "urlAPI": format!("https://{}{}", config.api_host, config.api_path),
        });
        if let Some(name) = &config.display_name {
            settings["providerDisplayName"] = json!(name);
        }
        if config.flavour != Flavour::Cloudflare {
            settings["width"] = json!(750);
            settings["height"] = json!(750);
        }
        json_reply(200, &settings)
    }

    /// The link of the browser. `Ok(session id)` when it passed.
    fn open(&self, provider: &str, service: &str, query: &str) -> Result<u64, Rejection> {
        if provider != "azlin.io" {
            return Err(Rejection::UnknownProvider);
        }
        let Some(template) = self.template(service) else { return Err(Rejection::UnknownTemplate) };
        if !self.onboarded_set().contains(service) {
            return Err(Rejection::UnknownTemplate);
        }
        let pairs = raw_pairs(query);
        let value = |name: &str| pairs.iter().find(|(_, n, _)| n == name).map(|(_, _, v)| v.clone());
        let domain = value("domain").ok_or(Rejection::MissingParameter("domain"))?.to_ascii_lowercase();
        if !self.with(|s| s.managed.iter().any(|m| m.domain == domain)) {
            return Err(Rejection::UnknownDomain);
        }
        let redirect_uri = value("redirect_uri").ok_or(Rejection::MissingParameter("redirect_uri"))?;
        let mut variables = BTreeMap::new();
        for name in &template.variables {
            variables.insert(name.clone(), value(name).ok_or_else(|| Rejection::MissingVariable(name.clone()))?);
        }

        let config = &self.shared.config;
        if let Some(key_domain) = &template.sync_pub_key_domain {
            let sig = value("sig").ok_or(Rejection::SignatureRequired)?;
            let key = value("key").ok_or(Rejection::SignatureRequired)?;
            if config.signature_last && pairs.last().map(|(_, n, _)| n.as_str()) != Some("sig") {
                return Err(Rejection::SignatureNotLast);
            }
            if key.is_empty() || key.len() > 64 || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
                return Err(Rejection::KeyUnreadable);
            }
            let records = self.shared.keys.txt(&format!("{key}.{key_domain}")).map_err(|_| Rejection::DirectoryDown)?;
            if records.is_empty() {
                return Err(Rejection::KeyNotFound);
            }
            let (public, _) = dnskey::parse(&records).map_err(|_| Rejection::KeyUnreadable)?;
            let message = pairs.iter().filter(|(_, n, _)| n != "sig" && n != "key").map(|(raw, _, _)| raw.as_str()).collect::<Vec<_>>().join("&");
            let signature = base64_decode(&sig).ok_or(Rejection::BadSignature)?;
            if !public.verify(message.as_bytes(), &signature) {
                return Err(Rejection::BadSignature);
            }
        }
        if config.honours_template_rules {
            if let Some(allowed) = &template.sync_redirect_domain {
                let host = redirect_uri.strip_prefix("https://").map(|r| r.split(['/', '?', '#']).next().unwrap_or_default()).unwrap_or_default();
                if host != allowed && !host.ends_with(&format!(".{allowed}")) {
                    return Err(Rejection::RedirectNotAllowed);
                }
            }
        }
        let groups = value("groupId").map(|g| g.split(',').map(str::to_string).collect::<Vec<_>>());
        let host = value("host").filter(|h| !h.is_empty());
        let id = self.with(|s| {
            let id = s.sessions.len() as u64 + 1;
            let rows = Vec::new();
            s.sessions.push(Session { id, domain, host, service: service.to_string(), variables, groups, state: value("state"), redirect_uri, done: false, rows });
            s.events.push(Event::Opened { session: id });
            id
        });
        let rows = self.plan_rows(id);
        self.with(|s| {
            if let Some(session) = s.sessions.iter_mut().find(|x| x.id == id) {
                session.rows = rows;
            }
        });
        Ok(id)
    }

    fn consent_page(&self, id: u64) -> HttpReply {
        let Some(session) = self.session(id) else { return html_reply(404, "<html><body>not found</body></html>") };
        let config = &self.shared.config;
        let rows: String = session.rows.iter().map(|r| format!("<li>{}</li>", escape(r))).collect();
        let base = &config.ux_path;
        html_reply(
            200,
            &format!(
                "<html><body><h1>{} wants to change the DNS of {}</h1><ul>{rows}</ul>\
                 <form method=\"post\" action=\"{base}/session/{id}/approve\"><button>Approve</button></form>\
                 <form method=\"post\" action=\"{base}/session/{id}/cancel\"><button>Cancel</button></form></body></html>",
                escape(&config.provider_name),
                escape(&session.domain)
            ),
        )
    }

    fn handle_ux(&self, call: &HttpCall, path: &str, query: &str) -> HttpReply {
        if self.with(|s| s.behaviour) == Behaviour::ApplyErrorPage && path.contains("/apply") {
            return html_reply(500, "<html><body><h1>Internal Server Error</h1></body></html>");
        }
        if let Some(rest) = path.strip_prefix("/v2/domainTemplates/providers/") {
            let parts: Vec<&str> = rest.split('/').collect();
            let [provider, "services", service, "apply"] = parts.as_slice() else { return html_reply(404, "<html><body>not found</body></html>") };
            return match self.open(provider, service, query) {
                Ok(id) => self.consent_page(id),
                Err(why) => self.rejected(&why),
            };
        }
        let Some(rest) = path.strip_prefix("/session/") else { return html_reply(404, "<html><body>not found</body></html>") };
        let parts: Vec<&str> = rest.split('/').collect();
        let [id, action] = parts.as_slice() else { return html_reply(404, "<html><body>not found</body></html>") };
        let Ok(id) = id.parse::<u64>() else { return html_reply(404, "<html><body>not found</body></html>") };
        if call.method != Method::Post {
            return html_reply(405, "<html><body>use the buttons</body></html>");
        }
        let outcome = match *action {
            "approve" => self.approve(id).map(|a| a.redirect),
            "cancel" => self.cancel(id),
            _ => return html_reply(404, "<html><body>not found</body></html>"),
        };
        match outcome {
            Ok(location) => HttpReply { status: 302, headers: vec![("Location".to_string(), location)], body: Vec::new() },
            Err(why) => html_reply(400, &format!("<html><body><h1>Something went wrong</h1><p>{}</p></body></html>", escape(&why))),
        }
    }

    fn redirect_url(session: &Session, error: Option<&str>) -> String {
        let mut parts = Vec::new();
        if let Some(state) = &session.state {
            parts.push(format!("state={}", percent_encode(state)));
        }
        if let Some(error) = error {
            parts.push(format!("error={error}"));
        }
        if parts.is_empty() {
            return session.redirect_uri.clone();
        }
        let sep = if session.redirect_uri.contains('?') { '&' } else { '?' };
        format!("{}{sep}{}", session.redirect_uri, parts.join("&"))
    }

    /// The user presses Cancel: nothing is written. The address the browser is sent to.
    ///
    /// # Errors
    ///
    /// The session does not exist or is done.
    pub fn cancel(&self, id: u64) -> Result<String, String> {
        let session = self.with(|s| s.sessions.iter_mut().find(|x| x.id == id && !x.done).map(|x| {
            x.done = true;
            x.clone()
        }));
        let session = session.ok_or_else(|| "no such session".to_string())?;
        self.with(|s| s.events.push(Event::Cancelled(id)));
        Ok(Self::redirect_url(&session, Some("access_denied")))
    }

    /// The user presses Approve: the records go into the zone.
    ///
    /// # Errors
    ///
    /// The session does not exist or is done, or a record could not be written.
    pub fn approve(&self, id: u64) -> Result<Approval, String> {
        let session = self.with(|s| s.sessions.iter_mut().find(|x| x.id == id && !x.done).map(|x| {
            x.done = true;
            x.clone()
        }));
        let session = session.ok_or_else(|| "no such session".to_string())?;
        let zone = self.with(|s| s.managed.iter().find(|m| m.domain == session.domain).map(|m| m.zone.clone())).ok_or_else(|| "the domain is gone".to_string())?;
        match self.write(&session, &zone) {
            Ok(changes) => {
                self.with(|s| s.events.push(Event::Approved { session: id, changes: changes.clone() }));
                Ok(Approval { redirect: Self::redirect_url(&session, None), changes })
            }
            Err(why) => {
                self.with(|s| s.events.push(Event::Failed { session: id, why: why.clone() }));
                Err(why)
            }
        }
    }

    fn base_name(session: &Session) -> String {
        match &session.host {
            Some(host) => format!("{host}.{}", session.domain),
            None => session.domain.clone(),
        }
    }

    fn substitute(text: &str, session: &Session) -> String {
        let mut out = text.replace("%fqdn%", &Self::base_name(session)).replace("%domain%", &session.domain).replace("%host%", session.host.as_deref().unwrap_or(""));
        for (name, value) in &session.variables {
            out = out.replace(&format!("%{name}%"), value);
        }
        out
    }

    fn name_of(rel: &str, session: &Session) -> String {
        let base = Self::base_name(session);
        let rel = Self::substitute(rel, session);
        if rel == "@" {
            base
        } else {
            format!("{rel}.{base}")
        }
    }

    fn records_for<'a>(&'a self, session: &Session) -> Vec<&'a TplRecord> {
        let Some(template) = self.template(&session.service) else { return Vec::new() };
        template.records.iter().filter(|r| session.groups.as_ref().is_none_or(|groups| r.group.as_ref().is_some_and(|g| groups.contains(g)))).collect()
    }

    fn plan_rows(&self, id: u64) -> Vec<String> {
        let Some(session) = self.session(id) else { return Vec::new() };
        self.records_for(&session)
            .iter()
            .map(|r| {
                let name = Self::name_of(&r.host, &session);
                let value = r.points_to.as_deref().or(r.data.as_deref()).or(r.spf_rules.as_deref()).map(|v| Self::substitute(v, &session)).unwrap_or_default();
                format!("{} {name} {value}", r.kind)
            })
            .collect()
    }

    fn write(&self, session: &Session, zone: &Zone) -> Result<Vec<String>, String> {
        let honours = self.shared.config.honours_template_rules;
        let mut changes = Vec::new();
        let mut cleared: BTreeSet<(String, &'static str)> = BTreeSet::new();
        let mut clear = |zone: &Zone, name: &str, family: &'static str, codes: &[u16], changes: &mut Vec<String>| {
            if cleared.insert((name.to_string(), family)) {
                let gone: usize = codes.iter().map(|c| zone.remove(name, *c)).sum();
                if gone > 0 {
                    changes.push(format!("replace {family} {name} ({gone} old)"));
                }
            }
        };
        for record in self.records_for(session) {
            let name = Self::name_of(&record.host, session);
            let target = record.points_to.as_deref().map(|t| Self::substitute(t, session));
            let data = record.data.as_deref().map(|t| Self::substitute(t, session));
            match record.kind.as_str() {
                "A" => {
                    let ip: Ipv4Addr = target.as_deref().and_then(|t| t.parse().ok()).ok_or_else(|| format!("A {name}: not an IPv4 address"))?;
                    clear(zone, &name, "address", &[1, 28, 5], &mut changes);
                    zone.add(&name, Rdata::A(ip));
                    changes.push(format!("add A {name} {ip}"));
                }
                "AAAA" => {
                    let ip: Ipv6Addr = target.as_deref().and_then(|t| t.parse().ok()).ok_or_else(|| format!("AAAA {name}: not an IPv6 address"))?;
                    clear(zone, &name, "address", &[1, 28, 5], &mut changes);
                    zone.add(&name, Rdata::Aaaa(ip));
                    changes.push(format!("add AAAA {name} {ip}"));
                }
                "CNAME" => {
                    let to = target.ok_or_else(|| format!("CNAME {name}: no target"))?;
                    clear(zone, &name, "address", &[1, 28, 5], &mut changes);
                    zone.add(&name, Rdata::Cname(to.clone()));
                    changes.push(format!("add CNAME {name} {to}"));
                }
                "SRV" => {
                    let to = target.ok_or_else(|| format!("SRV {name}: no target"))?;
                    let (Some(service), Some(protocol), Some(port)) = (record.service.as_deref(), record.protocol.as_deref(), record.port) else {
                        return Err(format!("SRV {name}: service, protocol or port is missing"));
                    };
                    let owner = format!("{service}.{protocol}.{name}");
                    clear(zone, &owner, "SRV", &[33], &mut changes);
                    zone.add(&owner, Rdata::Srv(record.priority.unwrap_or(0), record.weight.unwrap_or(0), port, to.clone()));
                    changes.push(format!("add SRV {owner} {port} {to}"));
                }
                "MX" => {
                    let to = target.ok_or_else(|| format!("MX {name}: no target"))?;
                    clear(zone, &name, "MX", &[15], &mut changes);
                    zone.add(&name, Rdata::Mx(record.priority.unwrap_or(10), to.clone()));
                    changes.push(format!("add MX {name} {} {to}", record.priority.unwrap_or(10)));
                }
                "TXT" => {
                    let text = data.ok_or_else(|| format!("TXT {name}: no data"))?;
                    if honours {
                        let old = zone.texts(&name, 16);
                        let drop_old = |t: &str| match record.conflict_mode.as_deref() {
                            Some("All") => true,
                            Some("Prefix") => record.conflict_prefix.as_deref().is_some_and(|p| t.starts_with(p)),
                            _ => false,
                        };
                        if old.iter().any(|t| drop_old(t)) {
                            zone.remove(&name, 16);
                            for t in old.iter().filter(|t| !drop_old(t)) {
                                zone.add_txt(&name, t);
                            }
                            changes.push(format!("replace TXT {name}"));
                        }
                    }
                    if !zone.texts(&name, 16).contains(&text) {
                        zone.add_txt(&name, &text);
                    }
                    changes.push(format!("add TXT {name}"));
                }
                "SPFM" => {
                    let rules = record.spf_rules.as_deref().unwrap_or_default();
                    let old = zone.texts(&name, 16);
                    let merged = merge_spf(old.iter().find(|t| t.starts_with("v=spf1")).map(String::as_str), rules);
                    zone.remove(&name, 16);
                    for t in old.iter().filter(|t| !t.starts_with("v=spf1")) {
                        zone.add_txt(&name, t);
                    }
                    zone.add_txt(&name, &merged);
                    changes.push(format!("merge SPF {name}"));
                }
                other => {
                    if honours && record.essential {
                        return Err(format!("{other} is not supported and the template says that it is essential"));
                    }
                }
            }
        }
        Ok(changes)
    }
}

/// Merges the mechanisms in `rules` into an SPF record: they go before the closing `all` term,
/// the ones that are there already are not added twice. Without a record there is a new one.
fn merge_spf(existing: Option<&str>, rules: &str) -> String {
    let wanted: Vec<&str> = rules.split_whitespace().collect();
    let Some(existing) = existing else { return format!("v=spf1 {} ~all", wanted.join(" ")) };
    let mut terms: Vec<&str> = existing.split_whitespace().skip(1).collect();
    let all = terms.iter().position(|t| t.trim_start_matches(['+', '-', '~', '?']) == "all").map(|at| terms.remove(at));
    for rule in wanted {
        if !terms.contains(&rule) {
            terms.push(rule);
        }
    }
    format!("v=spf1 {} {}", terms.join(" "), all.unwrap_or("~all")).replace("v=spf1  ", "v=spf1 ")
}

impl Site for DcProvider {
    fn handle(&self, call: &HttpCall, path: &str, query: &str) -> HttpReply {
        let host = split_url(&call.url).map(|(_, h, _, _)| h).unwrap_or_default();
        let config = &self.shared.config;
        if host == config.api_host {
            if let Some(rest) = path.strip_prefix(config.api_path.as_str()) {
                return self.handle_api(rest);
            }
        }
        if host == config.ux_host {
            if let Some(rest) = path.strip_prefix(config.ux_path.as_str()) {
                return self.handle_ux(call, rest, query);
            }
        }
        json_reply(404, &json!({}))
    }
}

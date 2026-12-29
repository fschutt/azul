//! Domain Connect (the synchronous flow): the DNS provider adds the records after the user
//! approves them on the provider's own page.
//!
//! What this module does, in the order the app does it:
//!
//! 1. [`discover`]: finds the zone of the domain, reads the TXT record `_domainconnect.<zone>`
//!    (or, when there is none, takes the provider from the name servers: [`KNOWN_PROVIDERS`]),
//!    asks the provider's settings and asks whether our template is onboarded there.
//! 2. [`Discovery::route`]: `Automatic`, or the checklist (the records to copy, with the reason).
//! 3. [`apply_url`]: the link the user opens in the browser. Our templates name a
//!    `syncPubKeyDomain`, so the provider insists on a signed link: the [`UrlSigner`] signs it,
//!    and the private key is never in this app.
//! 4. The check that the records are there is [`crate::dns_records::verify`]: a redirect back
//!    proves nothing, and the app sends no loopback redirect.
//!
//! The asynchronous (OAuth) flow is not here: it needs a client secret that cannot be in a
//! program the user downloads. Cloudflare has no such flow.

use std::time::Duration;

use azul_storage::transport::{CallLimits, ExpectedBody, HttpCall, Method, RequestTimeout, Transport};
use serde::{Deserialize, Serialize};

use crate::{
    dns::{self, DnsLookup, Kind},
    dns_records::{mail_today, DkimAlgorithm, Expected, MailMove, MailSpec, MailToday, Role, State},
    limits::Limits,
    words::{Outcome, Words},
};

/// Our provider id in the Domain Connect template repository.
pub const PROVIDER_ID: &str = "azlin.io";

/// Where the provider sends the browser back to when the user is done: a static page of ours.
pub const REDIRECT_URI: &str = "https://workspace.azlin.io/domainconnect/done";

/// The templates of this app: one service each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Service {
    /// The mail host, MX, SPF, DKIM, DMARC and TLS reports.
    MailStalwart,
    /// One address record for a page on one Pages server.
    PagesProxy,
    /// Two address records for a page on two Pages servers.
    PagesProxyTwo,
}

impl Service {
    /// The `serviceId` of the template.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Service::MailStalwart => "mail-stalwart",
            Service::PagesProxy => "pages-proxy",
            Service::PagesProxyTwo => "pages-proxy-2",
        }
    }

    /// The template file as it goes into the public template repository.
    #[must_use]
    pub const fn template(self) -> &'static str {
        match self {
            Service::MailStalwart => include_str!("../templates/azlin.io.mail-stalwart.json"),
            Service::PagesProxy => include_str!("../templates/azlin.io.pages-proxy.json"),
            Service::PagesProxyTwo => include_str!("../templates/azlin.io.pages-proxy-2.json"),
        }
    }
}

/// A DNS provider the name servers give away, for a zone that has no `_domainconnect` record.
#[derive(Clone, Copy, Debug)]
pub struct KnownProvider {
    pub name: &'static str,
    /// A name server ends with one of these.
    pub name_server_suffixes: &'static [&'static str],
    /// The host (and path) of its Domain Connect settings, as the TXT record names it.
    pub endpoint: &'static str,
    /// The hosts of the page on which its customer signs in and approves the lines.
    pub page_hosts: &'static [&'static str],
}

/// The providers whose endpoint was read from their live records.
pub static KNOWN_PROVIDERS: [KnownProvider; 2] = [
    KnownProvider {
        name: "GoDaddy",
        name_server_suffixes: &["domaincontrol.com"],
        endpoint: "domainconnect.api.godaddy.com",
        page_hosts: &["dcc.godaddy.com"],
    },
    KnownProvider {
        name: "Cloudflare",
        name_server_suffixes: &["ns.cloudflare.com"],
        endpoint: "api.cloudflare.com/client/v4/dns/domainconnect",
        page_hosts: &["dash.cloudflare.com"],
    },
];

/// Whose page a link leads to. Which service a domain has is asked in the DNS, and nobody signed the answer: in a foreign network it can name a page that
/// looks like the one of the company and takes the password. What the page and its settings call themselves is no proof, their host is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageSite {
    /// A page of this company, which this program knows ([`KNOWN_PROVIDERS`]). It may open by itself and inside the window.
    Known(&'static str),
    /// A page on this host. It opens in the browser only, after a press of the person who has read the host.
    Other(String),
}

/// Whose page `link` is.
#[must_use]
pub fn site_of(link: &str) -> PageSite {
    let link = https_url(link).unwrap_or_default();
    let host = link.trim_start_matches("https://").split(['/', '?', '#']).next().unwrap_or_default().to_ascii_lowercase();
    let known = KNOWN_PROVIDERS.iter().find(|provider| provider.page_hosts.contains(&host.as_str()));
    known.map_or(PageSite::Other(host), |provider| PageSite::Known(provider.name))
}

/// The most characters of the name that an unknown company gives itself.
const CLAIMED_NAME_CHARS: usize = 40;

/// What `GET https://<endpoint>/v2/<zone>/settings` answers (the fields this app reads).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderSettings {
    #[serde(rename = "providerId", default)]
    pub provider_id: String,
    #[serde(rename = "providerName", default)]
    pub provider_name: String,
    #[serde(rename = "providerDisplayName", default)]
    pub provider_display_name: Option<String>,
    #[serde(rename = "urlAPI", default)]
    pub url_api: String,
    #[serde(rename = "urlSyncUX", default)]
    pub url_sync_ux: Option<String>,
    #[serde(rename = "urlAsyncUX", default)]
    pub url_async_ux: Option<String>,
}

impl ProviderSettings {
    /// What an unknown company is called: the name that it gives itself with the host beside it, or the host alone when it calls itself like a
    /// company that this program knows.
    fn claimed_name(&self, host: &str) -> String {
        let plain = |name: &str| name.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
        let names = [self.provider_display_name.as_deref().unwrap_or_default(), self.provider_name.as_str()];
        let name: String = names.into_iter().map(str::trim).find(|name| !name.is_empty()).unwrap_or_default().chars().filter(|c| !c.is_control()).take(CLAIMED_NAME_CHARS).collect();
        if name.is_empty() || KNOWN_PROVIDERS.iter().any(|known| plain(&name).contains(&plain(known.name))) {
            return host.to_string();
        }
        format!("{name} ({host})")
    }
}

/// How the provider was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FoundBy {
    /// The TXT record `_domainconnect.<zone>`.
    Txt,
    /// The name servers, matched against [`KNOWN_PROVIDERS`].
    NameServer,
}

/// Whether the provider knows our template.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TemplateState {
    /// The provider answered 2xx for it.
    Known,
    /// The provider answered 404: it has not onboarded the template.
    NotOnboarded,
    /// The provider could not be asked.
    NotChecked,
}

/// What was found out about a domain.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Discovery {
    /// What the user typed, cleaned.
    pub input: String,
    /// The zone the records go into (the registered domain: the first name up the tree that has name servers).
    pub zone: String,
    /// What lies left of the zone in `input` (`mail` for `mail.example.org`), if anything.
    pub host: Option<String>,
    pub name_servers: Vec<String>,
    /// The host (and path) of the provider's Domain Connect service.
    pub endpoint: Option<String>,
    pub found_by: Option<FoundBy>,
    pub settings: Option<ProviderSettings>,
    pub template: TemplateState,
    /// What went wrong on the way, for the details line.
    pub problems: Vec<Words>,
}

/// What the app does next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    /// The provider adds the records after the user approves them.
    Automatic,
    /// The user copies the records; the app checks them. `why` says why not automatic.
    Checklist { why: Words },
}

impl Discovery {
    /// The provider's name for the user, when it is known. A company that this program does not know stands there with its host ([`PageSite`]).
    #[must_use]
    pub fn provider_name(&self) -> Option<String> {
        let endpoint = self.endpoint.as_deref()?;
        let by_endpoint = KNOWN_PROVIDERS.iter().find(|p| endpoint == p.endpoint).map(|p| p.name.to_string());
        let Some(settings) = &self.settings else { return by_endpoint };
        match settings.url_sync_ux.as_deref().filter(|page| !page.trim().is_empty()).map(site_of) {
            Some(PageSite::Known(name)) => Some(name.to_string()),
            Some(PageSite::Other(host)) => Some(settings.claimed_name(&host)),
            None => by_endpoint.or_else(|| Some(settings.claimed_name(endpoint.split('/').next().unwrap_or(endpoint)))),
        }
    }

    /// Automatic when the provider takes our template and a signature is available.
    #[must_use]
    pub fn route(&self, can_sign: bool) -> Route {
        let why = |key: &str| Route::Checklist { why: Words::new(key) };
        let Some(settings) = &self.settings else {
            return why(if self.endpoint.is_some() { "azworkspace-dc-why-unreadable" } else { "azworkspace-dc-why-no-provider" });
        };
        if settings.url_sync_ux.as_deref().is_none_or(|u| u.trim().is_empty()) {
            return why("azworkspace-dc-why-no-sync");
        }
        match self.template {
            TemplateState::NotOnboarded => why("azworkspace-dc-why-no-template"),
            TemplateState::NotChecked => why("azworkspace-dc-why-unchecked"),
            TemplateState::Known if !can_sign => why("azworkspace-dc-why-no-signer"),
            TemplateState::Known => Route::Automatic,
        }
    }
}

fn web_call(url: &str, limits: &Limits) -> HttpCall {
    HttpCall {
        method: Method::Get,
        url: url.to_string(),
        headers: vec![("Accept".to_string(), "application/json".to_string())],
        body: Vec::new(),
        content_type: String::new(),
        limits: CallLimits {
            timeout: RequestTimeout::Overall(Duration::from_secs(15)),
            answer: ExpectedBody::Json { max: limits.web_answer_bytes as u64 },
        },
    }
}

/// The host and path of a Domain Connect endpoint as a TXT record gives it: letters, digits, dots,
/// hyphens, underscores and slashes only (no scheme, no space, no credentials, no query).
fn valid_endpoint(value: &str) -> Option<String> {
    let cleaned = value.trim().trim_end_matches('/');
    let fine = !cleaned.is_empty()
        && cleaned.len() <= 253
        && cleaned.contains('.')
        && !cleaned.starts_with(['.', '/'])
        && !cleaned.contains("..")
        && !cleaned.contains("//")
        && cleaned.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'/'));
    fine.then(|| cleaned.to_ascii_lowercase())
}

/// A link a program may open: `https://` and a host, nothing else.
fn https_url(value: &str) -> Option<String> {
    let trimmed = value.trim();
    let rest = trimmed.strip_prefix("https://")?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let fine = !host.is_empty()
        && !host.contains('@')
        && host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'))
        && trimmed.bytes().all(|b| b.is_ascii_graphic());
    fine.then(|| trimmed.trim_end_matches('/').to_string())
}

/// The zone of `name`: the name itself or the nearest name up the tree that has name servers.
/// `Ok(None)` when no name of two labels or more has any.
pub(crate) fn find_zone(dns: &dyn DnsLookup, name: &str) -> Outcome<Option<(String, Vec<String>)>> {
    let labels: Vec<&str> = name.split('.').collect();
    for start in 0..labels.len().saturating_sub(1).min(12) {
        let candidate = labels[start..].join(".");
        let servers = dns.lookup(&candidate, Kind::Ns)?;
        if !servers.is_empty() {
            return Ok(Some((candidate, servers)));
        }
    }
    Ok(None)
}

/// What a Domain Connect check found for a Pages host: the discovery (with `template` set to
/// [`Service::PagesProxy`]'s state) and the state of both Pages templates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PagesDiscovery {
    pub discovery: Discovery,
    /// State of [`Service::PagesProxy`] (one server).
    pub one_server: TemplateState,
    /// State of [`Service::PagesProxyTwo`] (two servers).
    pub two_servers: TemplateState,
}

impl PagesDiscovery {
    /// The template state for `service` ([`Service::PagesProxy`] or [`Service::PagesProxyTwo`]).
    #[must_use]
    pub fn template_for(&self, service: Service) -> TemplateState {
        match service {
            Service::PagesProxy => self.one_server,
            Service::PagesProxyTwo => self.two_servers,
            Service::MailStalwart => self.discovery.template,
        }
    }

    /// Whether the provider exposes a synchronous UX page and has at least one Pages template onboarded.
    #[must_use]
    pub fn offered(&self) -> bool {
        let has_sync = self.discovery.settings.as_ref().and_then(|s| s.url_sync_ux.as_deref()).is_some_and(|u| !u.trim().is_empty());
        has_sync && (self.one_server == TemplateState::Known || self.two_servers == TemplateState::Known)
    }
}

/// Asks the provider's API whether `service`'s template is onboarded.
pub fn probe_template(http: &dyn Transport, api: &str, service: Service, limits: &Limits, problems: &mut Vec<Words>) -> TemplateState {
    let api = api.trim_end_matches('/');
    let probe = format!("{api}/v2/domainTemplates/providers/{PROVIDER_ID}/services/{}", service.id());
    match http.send(&web_call(&probe, limits)) {
        Ok(reply) if reply.is_success() => TemplateState::Known,
        Ok(reply) if reply.status == 404 => TemplateState::NotOnboarded,
        Ok(reply) => {
            problems.push(Words::new("azworkspace-dc-probe-status").arg("status", reply.status));
            TemplateState::NotChecked
        }
        Err(_) => TemplateState::NotChecked,
    }
}

/// Finds the zone, the provider and its `/v2/<zone>/settings`, without probing any template.
fn discover_settings(dns: &dyn DnsLookup, http: &dyn Transport, input: &str, limits: &Limits) -> Outcome<Discovery> {
    let name = dns::normalize_name(input, limits)?;
    if !name.contains('.') {
        return Err(Words::new("azworkspace-dns-name-invalid").arg("name", name));
    }
    // a name with a dot is no bare ending: nobody has it, it is mistyped, or it has no name servers yet
    let Some((zone, name_servers)) = find_zone(dns, &name)? else {
        return Err(Words::new("azworkspace-dc-no-servers").arg("name", name));
    };
    let host = name.strip_suffix(&format!(".{zone}")).map(str::to_string).filter(|h| !h.is_empty());
    let mut found = Discovery {
        input: name.clone(),
        zone: zone.clone(),
        host,
        name_servers,
        endpoint: None,
        found_by: None,
        settings: None,
        template: TemplateState::NotChecked,
        problems: Vec::new(),
    };

    match dns.lookup(&format!("_domainconnect.{zone}"), Kind::Txt) {
        Ok(values) => {
            if let Some(endpoint) = values.iter().find_map(|v| valid_endpoint(v)) {
                found.endpoint = Some(endpoint);
                found.found_by = Some(FoundBy::Txt);
            } else if !values.is_empty() {
                found.problems.push(Words::new("azworkspace-dc-endpoint-invalid"));
            }
        }
        Err(why) => found.problems.push(why),
    }
    if found.endpoint.is_none() {
        let by_name_server = KNOWN_PROVIDERS.iter().find(|p| {
            found.name_servers.iter().any(|ns| {
                p.name_server_suffixes.iter().any(|suffix| ns == suffix || ns.ends_with(&format!(".{suffix}")))
            })
        });
        if let Some(provider) = by_name_server {
            found.endpoint = Some(provider.endpoint.to_string());
            found.found_by = Some(FoundBy::NameServer);
        }
    }
    let Some(endpoint) = found.endpoint.clone() else {
        return Ok(found);
    };

    let settings_url = format!("https://{endpoint}/v2/{zone}/settings");
    match http.send(&web_call(&settings_url, limits)) {
        Ok(reply) if reply.is_success() => match serde_json::from_slice::<ProviderSettings>(&reply.body) {
            Ok(mut settings) => {
                settings.url_sync_ux = settings.url_sync_ux.as_deref().and_then(https_url);
                settings.url_async_ux = settings.url_async_ux.as_deref().and_then(https_url);
                match https_url(&settings.url_api) {
                    Some(api) => settings.url_api = api,
                    None => {
                        found.problems.push(Words::new("azworkspace-dc-url-not-https"));
                        settings.url_api = String::new();
                    }
                }
                found.settings = Some(settings);
            }
            Err(_) => found.problems.push(Words::new("azworkspace-dc-settings-unreadable")),
        },
        Ok(reply) => found.problems.push(Words::new("azworkspace-dc-settings-status").arg("status", reply.status)),
        Err(_) => found.problems.push(Words::new("azworkspace-dc-settings-unreachable").arg("host", endpoint)),
    }

    Ok(found)
}

/// Finds the zone, the provider and whether it takes the template of `service`.
///
/// # Errors
///
/// The name is no domain name; DNS could not be asked at all; no zone was found.
pub fn discover(
    dns: &dyn DnsLookup,
    http: &dyn Transport,
    input: &str,
    service: Service,
    limits: &Limits,
) -> Outcome<Discovery> {
    let mut found = discover_settings(dns, http, input, limits)?;
    if let Some(api) = found.settings.as_ref().map(|s| s.url_api.clone()).filter(|a| !a.is_empty()) {
        found.template = probe_template(http, &api, service, limits, &mut found.problems);
    }
    Ok(found)
}

/// Finds the zone, fetches `/v2/<zone>/settings` once, and probes both [`Service::PagesProxy`]
/// and [`Service::PagesProxyTwo`].
///
/// # Errors
///
/// The name is no domain name; DNS could not be asked at all; no zone was found.
pub fn discover_pages(
    dns: &dyn DnsLookup,
    http: &dyn Transport,
    input: &str,
    limits: &Limits,
) -> Outcome<PagesDiscovery> {
    let mut discovery = discover_settings(dns, http, input, limits)?;
    let (one_server, two_servers) = match discovery.settings.as_ref().map(|s| s.url_api.clone()).filter(|a| !a.is_empty()) {
        Some(api) => (
            probe_template(http, &api, Service::PagesProxy, limits, &mut discovery.problems),
            probe_template(http, &api, Service::PagesProxyTwo, limits, &mut discovery.problems),
        ),
        None => (TemplateState::NotChecked, TemplateState::NotChecked),
    };
    discovery.template = one_server;
    Ok(PagesDiscovery { discovery, one_server, two_servers })
}

/// The signature algorithms an apply link may carry. Providers verify RSA with SHA-256 only (the
/// Domain Connect specification names nothing else); a signer may answer with other algorithms
/// too, and the app takes the first one of this list.
pub static SIGNATURE_ALGORITHMS: [&str; 1] = ["rsa-sha256"];

/// A signature of the query string of an apply link, and the name of the TXT record (under the
/// template's `syncPubKeyDomain`) that holds the public key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signed {
    /// The algorithm of the signature (one of [`SIGNATURE_ALGORITHMS`]): `rsa-sha256`, the
    /// PKCS#1 v1.5 padding over the SHA-256 of the query string.
    pub algorithm: String,
    /// The signature, base64.
    pub signature: String,
    /// The `key` parameter: the host name of the public key's TXT record, e.g. `_dcpubkeyv1`.
    pub key: String,
}

/// Signs the query string of an apply link. The private key lives behind this trait: in a service
/// of ours, never in the app the user downloads.
pub trait UrlSigner: Send + Sync {
    /// The signatures of `query`: the bytes of the query string exactly as they are sent, without
    /// `sig` and `key`. A list, so that a second key (another algorithm, or the next key name when
    /// one is rotated) can be added to the service without a change in the app.
    ///
    /// # Errors
    ///
    /// When the signer cannot sign now.
    fn sign(&self, query: &str) -> Outcome<Vec<Signed>>;
}

/// `value` as Python's `urllib.parse.quote_plus` writes it, which is what the providers' libraries
/// sign: letters, digits and `-._~` stay, a space is `+`, every other byte becomes `%XX`.
#[must_use]
pub fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else if byte == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Which of `key` and `sig` comes last in the link. Cloudflare's page says the signature must be
/// the last parameter; the specification does not say. The default is the order of its examples.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SignatureOrder {
    /// `...&key=_dcpubkeyv1&sig=...`
    #[default]
    KeyThenSig,
    /// `...&sig=...&key=_dcpubkeyv1`
    SigThenKey,
}

/// What an apply link is for.
#[derive(Clone, Debug)]
pub struct ApplyRequest<'a> {
    pub settings: &'a ProviderSettings,
    pub service: Service,
    /// The zone (`example.org`).
    pub zone: &'a str,
    /// A name inside the zone the template applies to (`docs`); `None`: the zone itself.
    pub host: Option<&'a str>,
    /// The template's variables.
    pub variables: &'a [(String, String)],
    /// Only these groups of the template's records (`server,mail`); `None`: every group.
    pub groups: Option<&'a str>,
    /// Echoed back on the redirect; the provider may ignore it.
    pub state: Option<&'a str>,
    pub order: SignatureOrder,
}

/// The query string of an apply link: every parameter sorted by name and encoded like
/// `urllib.parse.urlencode` does, so that what is signed is what is sent.
#[must_use]
pub fn apply_query(request: &ApplyRequest<'_>) -> String {
    let mut params: Vec<(String, String)> = vec![("domain".to_string(), request.zone.to_string())];
    if let Some(host) = request.host.filter(|h| !h.is_empty() && *h != "@") {
        params.push(("host".to_string(), host.to_string()));
    }
    params.extend(request.variables.iter().cloned());
    params.push(("redirect_uri".to_string(), REDIRECT_URI.to_string()));
    if let Some(state) = request.state {
        params.push(("state".to_string(), state.to_string()));
    }
    if let Some(groups) = request.groups.filter(|g| !g.is_empty()) {
        params.push(("groupId".to_string(), groups.to_string()));
    }
    params.sort();
    params.iter().map(|(name, value)| format!("{}={}", percent_encode(name), percent_encode(value))).collect::<Vec<_>>().join("&")
}

/// The link to open in the user's browser: the provider shows what will change, and the user
/// approves. The query is signed (`sig`, `key`); the redirect goes to [`REDIRECT_URI`].
///
/// # Errors
///
/// The provider has no synchronous page; there is no signer; the signer failed or answered with an
/// algorithm no provider verifies (`azworkspace-dc-signature-algorithm`).
pub fn apply_url(request: &ApplyRequest<'_>, signer: Option<&dyn UrlSigner>) -> Outcome<String> {
    let page = request
        .settings
        .url_sync_ux
        .as_deref()
        .and_then(https_url)
        .ok_or_else(|| Words::new("azworkspace-dc-no-sync"))?;
    let signer = signer.ok_or_else(|| Words::new("azworkspace-dc-no-signer"))?;
    let query = apply_query(request);
    let answers = signer.sign(&query)?;
    let signed = answers.iter().find(|s| SIGNATURE_ALGORITHMS.contains(&s.algorithm.as_str())).ok_or_else(|| {
        let offered: Vec<&str> = answers.iter().map(|s| s.algorithm.as_str()).collect();
        Words::new("azworkspace-dc-signature-algorithm").arg("algorithm", if offered.is_empty() { "none".to_string() } else { offered.join(", ") })
    })?;
    let key = format!("key={}", percent_encode(&signed.key));
    let sig = format!("sig={}", percent_encode(&signed.signature));
    let tail = match request.order {
        SignatureOrder::KeyThenSig => format!("{key}&{sig}"),
        SignatureOrder::SigThenKey => format!("{sig}&{key}"),
    };
    Ok(format!("{page}/v2/domainTemplates/providers/{PROVIDER_ID}/services/{}/apply?{query}&{tail}", request.service.id()))
}

/// The variables of the mail template, in its order: `ip`, `dkimselector`, `dkimrsakey`,
/// `dkimedselector`, `dkimedkey`, `dmarcpolicy`.
///
/// # Errors
///
/// `azworkspace-dc-variables-missing` with the name of what is not known yet (the server's
/// address, the RSA key or the Ed25519 key of the mail server).
pub fn mail_variables(spec: &MailSpec) -> Outcome<Vec<(String, String)>> {
    let missing = |what: &str| Words::new("azworkspace-dc-variables-missing").arg("what", what);
    let ip = spec.server_ip.as_deref().map(str::trim).filter(|ip| !ip.is_empty()).ok_or_else(|| missing("ip"))?;
    let key_of = |algorithm: DkimAlgorithm, what: &str| {
        spec.dkim.iter().find(|k| k.algorithm == algorithm).ok_or_else(|| missing(what))
    };
    let rsa = key_of(DkimAlgorithm::Rsa, "dkimrsakey")?;
    let ed = key_of(DkimAlgorithm::Ed25519, "dkimedkey")?;
    Ok(vec![
        ("ip".to_string(), ip.to_string()),
        ("dkimselector".to_string(), rsa.selector.clone()),
        ("dkimrsakey".to_string(), rsa.public_key.clone()),
        ("dkimedselector".to_string(), ed.selector.clone()),
        ("dkimedkey".to_string(), ed.public_key.clone()),
        ("dmarcpolicy".to_string(), spec.dmarc.tag().to_string()),
    ])
}

/// The groups of the mail template that the company may add now; `None`: all of them. While the mail of the domain arrives at somebody else, or
/// DNS did not say where, only those that leave it there: the page of a company replaces the old mail exchanger without saying what that means.
#[must_use]
pub fn mail_groups(records: &[Expected], mail: MailMove) -> Option<&'static str> {
    let host_is_used = records.iter().any(|record| record.role == Role::Address && matches!(record.state, State::Wrong(_)));
    match (mail_today(records), mail) {
        (_, MailMove::Now) | (MailToday::Nowhere | MailToday::Here, MailMove::NotYet) => None,
        (MailToday::NotKnown | MailToday::Elsewhere(_), MailMove::NotYet) if host_is_used => Some("dkim,reports"),
        (MailToday::NotKnown | MailToday::Elsewhere(_), MailMove::NotYet) => Some("server,dkim,reports"),
    }
}

/// The template and the variables for a page on one or two Pages servers (IPv4 addresses).
///
/// # Errors
///
/// No server, more than two, or an address that is not IPv4: the checklist is the way then.
pub fn page_variables(ips: &[String]) -> Outcome<(Service, Vec<(String, String)>)> {
    let fine: Vec<&str> = ips.iter().map(|ip| ip.trim()).filter(|ip| ip.parse::<std::net::Ipv4Addr>().is_ok()).collect();
    match fine.as_slice() {
        [one] if ips.len() == 1 => Ok((Service::PagesProxy, vec![("ip".to_string(), (*one).to_string())])),
        [one, two] if ips.len() == 2 => Ok((
            Service::PagesProxyTwo,
            vec![("ip".to_string(), (*one).to_string()), ("ip2".to_string(), (*two).to_string())],
        )),
        _ => Err(Words::new("azworkspace-dc-variables-missing").arg("what", "ip")),
    }
}

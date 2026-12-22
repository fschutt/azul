//! From a mail address and a password to the address books and calendars of an account (RFC 6764).
//!
//! Where the server is, in this order: the address the person typed; the providers known by heart; the
//! domain's SRV records (`_carddavs._tcp`, `_caldavs._tcp`, with their TXT `path`); the domain's
//! `/.well-known/carddav` and `/.well-known/caldav`; the domain itself. There: who the account is
//! (`current-user-principal`), where its collections are (the home sets), and what each one says of itself.
//!
//! The password is somebody's key, and DNS is a stranger. So:
//!
//! - Every place is asked without the password first; it is sent only where a sign-in is asked for.
//! - It goes to the host the person typed, a provider known here, the domain of the address, and names below it
//!   that the domain itself leads to. For any other host, and for every one only the DNS names, the person is asked
//!   ([`DiscoverError::OtherHost`]) and the search is done again with that host approved; not when the domain
//!   itself has what is looked for.

use std::{collections::BTreeSet, sync::Arc};

use azul_pim::mail_address::{email_domain, is_email, parse_mailbox};

use crate::{
    client::{about_of, is_host_allowed, About, Client, DavError, Kind, Login, ABOUT_PROPS},
    http::{Http, NetError},
    limits::COLLECTIONS_MAX,
    url::{Url, UrlError},
    xml::{self, CAL, CARD, DAV},
};

/// The service records of a domain.
pub trait Names: Send + Sync {
    /// The targets of the SRV records at `name`, the first to try first: host and port.
    fn srv(&self, name: &str) -> Vec<(String, u16)>;
    /// The TXT records at `name`.
    fn txt(&self, name: &str) -> Vec<String>;
}

/// A provider whose servers are known, or are known not to be there.
struct Provider {
    name: &'static str,
    domains: &'static [&'static str],
    contacts: &'static str,
    events: &'static str,
    host: &'static str,
}

static PROVIDERS: [Provider; 6] = [
    Provider {
        name: "iCloud",
        domains: &["icloud.com", "me.com", "mac.com"],
        contacts: "https://contacts.icloud.com/",
        events: "https://caldav.icloud.com/",
        host: "*.icloud.com",
    },
    Provider {
        name: "Fastmail",
        domains: &["fastmail.com", "fastmail.fm", "fastmail.de"],
        contacts: "https://carddav.fastmail.com/",
        events: "https://caldav.fastmail.com/",
        host: "*.fastmail.com",
    },
    Provider {
        name: "mailbox.org",
        domains: &["mailbox.org"],
        contacts: "https://dav.mailbox.org/",
        events: "https://dav.mailbox.org/",
        host: "dav.mailbox.org",
    },
    Provider {
        name: "GMX",
        domains: &["gmx.de", "gmx.net", "gmx.at", "gmx.ch"],
        contacts: "https://carddav.gmx.net/",
        events: "https://caldav.gmx.net/",
        host: "*.gmx.net",
    },
    Provider {
        name: "WEB.DE",
        domains: &["web.de"],
        contacts: "https://carddav.web.de/",
        events: "https://caldav.web.de/",
        host: "*.web.de",
    },
    Provider {
        name: "Posteo",
        domains: &["posteo.de", "posteo.net", "posteo.org"],
        contacts: "https://posteo.de:8443/",
        events: "https://posteo.de:8443/",
        host: "posteo.de",
    },
];

/// Providers that take no password for contacts and calendars, or have no such server.
static WITHOUT: [(&str, &[&str]); 2] = [
    ("Google", &["gmail.com", "googlemail.com"]),
    ("Microsoft", &["outlook.com", "outlook.de", "hotmail.com", "hotmail.de", "live.com", "live.de", "msn.com"]),
];

/// The provider of an address that wants a password made for this app and not the account's own: its name.
#[must_use]
pub fn wants_app_password(address: &str) -> Option<&'static str> {
    let domain = email_domain(address)?;
    PROVIDERS
        .iter()
        .find(|p| matches!(p.name, "iCloud" | "Fastmail") && p.domains.contains(&domain.as_str()))
        .map(|p| p.name)
}

/// Why no account was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscoverError {
    /// The text is no mail address and no server is named.
    NotAnAddress,
    /// The server address the person typed.
    BadServer(UrlError),
    /// This provider has no contacts and calendars for other apps with a password.
    NotOffered(&'static str),
    /// The way leads to this host: may the password go there?
    OtherHost(String),
    /// The server has no address book and no calendar for this account.
    Nothing,
    /// No server was found for the domain.
    NoServer(String),
    /// The server was found, and this happened there.
    Dav(DavError),
}

impl std::fmt::Display for DiscoverError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DiscoverError::NotAnAddress => f.write_str("this is not a mail address"),
            DiscoverError::BadServer(e) => e.fmt(f),
            DiscoverError::NotOffered(who) => write!(f, "{who} does not offer contacts and calendars to other apps this way"),
            DiscoverError::OtherHost(host) => write!(f, "the server is {host}"),
            DiscoverError::Nothing => f.write_str("the account has no address book and no calendar"),
            DiscoverError::NoServer(domain) => write!(f, "no server for contacts and calendars was found for {domain}"),
            DiscoverError::Dav(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for DiscoverError {}

impl std::fmt::Debug for Question {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Question")
            .field("address", &self.address)
            .field("server", &self.server)
            .field("approved", &self.approved)
            .finish_non_exhaustive()
    }
}

/// What is known when the search starts.
#[derive(Clone, Default)]
pub struct Question {
    /// What the person typed as the address: a mail address, or a name with a server.
    pub address: String,
    pub password: String,
    /// The server the person typed (`cloud.example.org`, `https://cloud.example.org/remote.php/dav/`).
    pub server: Option<String>,
    /// The hosts the person approved.
    pub approved: Vec<String>,
}

/// An account that was found.
#[derive(Debug, Clone, Default)]
pub struct Found {
    /// The name it signs in with.
    pub user: String,
    /// The hosts its password goes to.
    pub hosts: Vec<String>,
    /// The mail addresses the server knows it by.
    pub emails: Vec<String>,
    /// Where its collections are listed.
    pub homes: Vec<(Kind, Url)>,
    pub collections: Vec<(Kind, About)>,
}

/// The server a person typed: with `https://` when it has none.
fn typed_server(text: &str) -> Result<Url, UrlError> {
    let text = text.trim();
    if text.contains("://") {
        Url::parse(text)
    } else {
        Url::parse(&format!("https://{text}"))
    }
}

/// The places to ask for `kind`, in order; those of a domain whose host only the DNS names come first. The DNS is
/// answered by whoever runs the network, so such a host needs a word of the person ([`discover`]).
fn places(kind: Kind, domain: Option<&str>, server: Option<&Url>, provider: Option<&Provider>, names: &dyn Names) -> Vec<Url> {
    let (service, record) = match kind {
        Kind::Contacts => ("carddav", "_carddavs._tcp"),
        Kind::Events => ("caldav", "_caldavs._tcp"),
    };
    let well_known = format!("/.well-known/{service}");
    let mut out: Vec<Url> = Vec::new();
    let mut add = |url: Result<Url, UrlError>| {
        if let Ok(url) = url {
            if !out.contains(&url) {
                out.push(url);
            }
        }
    };
    if let Some(server) = server {
        if server.path() != "/" {
            add(Ok(server.clone()));
        }
        add(server.join(&well_known));
        add(server.join("/"));
        add(server.join("/remote.php/dav/")); // Nextcloud behind a server without the well-known address
        return out;
    }
    if let Some(provider) = provider {
        let at = Url::parse(if kind == Kind::Contacts { provider.contacts } else { provider.events });
        add(at.clone().and_then(|url| url.join(&well_known)));
        add(at);
        return out;
    }
    if let Some(domain) = domain {
        let name = format!("{record}.{domain}");
        for (host, port) in names.srv(&name).into_iter().take(3) {
            let base = Url::parse(&format!("https://{host}:{port}/"));
            // a path, and no address of another host
            let path = names.txt(&name).iter().find_map(|t| t.trim().strip_prefix("path=").filter(|p| p.starts_with('/') && !p.starts_with("//")).map(str::to_string));
            if let (Ok(base), Some(path)) = (&base, path) {
                add(base.join(&path));
            }
            add(base.clone().and_then(|b| b.join(&well_known)));
            add(base);
        }
        let base = Url::parse(&format!("https://{domain}/"));
        add(base.clone().and_then(|b| b.join(&well_known)));
        add(base);
    }
    out
}

/// What says most about why nothing was found: a wrong password before a server that is not there.
fn weight(e: &DiscoverError) -> u8 {
    match e {
        DiscoverError::Dav(DavError::Login) => 6,
        DiscoverError::OtherHost(_) => 5,
        DiscoverError::Dav(DavError::LoginKind(_) | DavError::Net(NetError::OldEncryption(_) | NetError::Certificate(_))) => 4,
        DiscoverError::Nothing => 3,
        DiscoverError::Dav(DavError::Busy(_) | DavError::Server(_)) => 2,
        DiscoverError::Dav(DavError::Net(_)) => 1,
        _ => 0,
    }
}

/// What one service of an account has.
struct Service {
    homes: Vec<Url>,
    collections: Vec<About>,
    emails: Vec<String>,
}

/// The collections of `kind` in the home at `home`.
///
/// # Errors
///
/// As every request.
pub fn collections_in(client: &Client, home: &Url, kind: Kind) -> Result<Vec<About>, DavError> {
    let (at, multi) = client.ask("PROPFIND", &home.as_folder(), "1", xml::request("d:propfind", ABOUT_PROPS))?;
    let mut out: Vec<About> = Vec::new();
    for said in &multi.said {
        if said.status.is_some_and(|s| s >= 300) {
            continue;
        }
        let Ok(url) = at.join(&said.href) else { continue };
        if !url.same_origin(&at) {
            continue;
        }
        if let Some((found, about)) = about_of(said, url.as_folder()) {
            let twice = out.iter().any(|a| a.url.as_ref().map(Url::key) == Some(url.key()));
            if found == kind && !twice && out.len() < COLLECTIONS_MAX {
                out.push(about);
            }
        }
    }
    Ok(out)
}

/// The account at `at`: its collections of `kind`.
fn service(client: &Client, at: &Url, kind: Kind) -> Result<Service, DavError> {
    let (at, said) = client.props(at, ABOUT_PROPS)?;
    // The address of one book or calendar was typed.
    if let Some((found, about)) = about_of(&said, at.as_folder()) {
        if found == kind {
            return Ok(Service { homes: Vec::new(), collections: vec![about], emails: Vec::new() });
        }
    }
    let principal = said
        .prop(DAV, "current-user-principal")
        .and_then(|p| p.hrefs().into_iter().next())
        .and_then(|href| at.join(&href).ok());
    let mut out = Service { homes: Vec::new(), collections: Vec::new(), emails: Vec::new() };
    if let Some(principal) = principal {
        let asked = "<d:prop><b:addressbook-home-set/><c:calendar-home-set/><c:calendar-user-address-set/></d:prop>";
        let (at, said) = client.props(&principal, asked)?;
        let set = match kind {
            Kind::Contacts => said.prop(CARD, "addressbook-home-set"),
            Kind::Events => said.prop(CAL, "calendar-home-set"),
        };
        out.homes = set.map(|s| s.hrefs()).unwrap_or_default().iter().filter_map(|h| at.join(h).ok()).map(|u| u.as_folder()).collect();
        let addresses = said.prop(CAL, "calendar-user-address-set").map(|s| s.hrefs()).unwrap_or_default();
        out.emails = addresses
            .iter()
            .filter_map(|a| a.get(..7).filter(|s| s.eq_ignore_ascii_case("mailto:")).map(|_| a[7..].to_string()))
            .filter(|a| is_email(a))
            .collect();
    } else {
        // No principal: the folder of the collections may have been typed.
        out.homes = vec![at.as_folder()];
    }
    for home in &out.homes {
        out.collections.extend(collections_in(client, home, kind)?);
    }
    Ok(out)
}

/// Finds the account of `question`, its address books and its calendars.
///
/// # Errors
///
/// Why there is none, the most useful reason of all that happened.
pub fn discover(question: &Question, http: &Arc<dyn Http>, names: &dyn Names) -> Result<Found, DiscoverError> {
    let address = parse_mailbox(&question.address).address;
    let domain = if is_email(&address) { email_domain(&address) } else { None };
    let server = match question.server.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(typed) => Some(typed_server(typed).map_err(DiscoverError::BadServer)?),
        None => None,
    };
    let user = if domain.is_some() { address.clone() } else { question.address.trim().to_string() };
    if user.is_empty() || (domain.is_none() && server.is_none()) || user.contains(':') || user.chars().any(char::is_control) {
        return Err(DiscoverError::NotAnAddress);
    }
    let of_domain = |domains: &[&str]| domain.as_deref().is_some_and(|d| domains.contains(&d));
    if server.is_none() {
        if let Some((who, _)) = WITHOUT.iter().find(|(_, domains)| of_domain(domains)) {
            return Err(DiscoverError::NotOffered(who));
        }
    }
    let provider = PROVIDERS.iter().find(|p| server.is_none() && of_domain(p.domains));
    let mut allowed: Vec<String> = question.approved.iter().map(|h| h.trim().to_ascii_lowercase()).collect();
    match (&server, provider, &domain) {
        (Some(server), _, _) => allowed.push(server.host().to_string()),
        (_, Some(provider), _) => allowed.push(provider.host.to_string()),
        (_, _, Some(domain)) => allowed.extend([domain.clone(), format!("*.{domain}")]),
        _ => {}
    }
    let login = Login { user: user.clone(), password: question.password.clone() };
    let client = Client::new(http.clone(), Some(login), allowed.clone());
    let mut found = Found { user, ..Found::default() };
    let mut hosts: BTreeSet<String> = BTreeSet::new();
    let mut why: Option<DiscoverError> = None;
    let mut any_service = false;
    for kind in [Kind::Contacts, Kind::Events] {
        // why not, for this service; forgotten when it is found at a later place
        let mut not_here: Option<DiscoverError> = None;
        let mut is_found = false;
        for place in places(kind, domain.as_deref(), server.as_ref(), provider, names) {
            let host = place.host();
            let by_dns = server.is_none() && provider.is_none() && domain.as_deref() != Some(host) && !question.approved.iter().any(|h| h.trim().eq_ignore_ascii_case(host));
            let answer = if by_dns {
                Err(DavError::OtherHost(host.to_string()))
            } else {
                client.leads_to(&place).and_then(|at| service(&client, &at, kind).map(|s| (at, s)))
            };
            match answer {
                Ok((at, service)) if !service.collections.is_empty() => {
                    hosts.insert(at.host().to_string());
                    hosts.extend(service.homes.iter().map(|u| u.host().to_string()));
                    found.homes.extend(service.homes.into_iter().map(|u| (kind, u)));
                    found.collections.extend(service.collections.into_iter().map(|a| (kind, a)));
                    for email in service.emails {
                        if !found.emails.iter().any(|e| e.eq_ignore_ascii_case(&email)) {
                            found.emails.push(email);
                        }
                    }
                    is_found = true;
                    break;
                }
                other => {
                    let e = match other {
                        Ok(_) => DiscoverError::Nothing,
                        Err(DavError::OtherHost(host)) => DiscoverError::OtherHost(host),
                        Err(e) => DiscoverError::Dav(e),
                    };
                    // A wrong password is not tried at every door: accounts are locked for that.
                    if e == DiscoverError::Dav(DavError::Login) {
                        return Err(e);
                    }
                    if not_here.as_ref().is_none_or(|w| weight(&e) > weight(w)) {
                        not_here = Some(e);
                    }
                }
            }
        }
        any_service |= is_found;
        if let Some(e) = not_here.filter(|e| !is_found && why.as_ref().is_none_or(|w| weight(e) > weight(w))) {
            why = Some(e);
        }
    }
    if !any_service {
        return Err(match why {
            Some(e) if weight(&e) > 0 => e,
            _ => match (&server, domain) {
                (Some(server), _) => DiscoverError::NoServer(server.host().to_string()),
                (_, Some(domain)) => DiscoverError::NoServer(domain),
                _ => DiscoverError::NotAnAddress,
            },
        });
    }
    // one service was found, and the other one is behind a host that needs a word of the person
    if let Some(DiscoverError::OtherHost(host)) = why {
        return Err(DiscoverError::OtherHost(host));
    }
    if domain.is_some() && !found.emails.iter().any(|e| e.eq_ignore_ascii_case(&address)) {
        found.emails.push(address);
    }
    // the patterns that were needed stay patterns (iCloud moves an account from host to host)
    found.hosts = hosts
        .into_iter()
        .map(|host| provider.filter(|p| is_host_allowed(p.host, &host)).map_or(host, |p| p.host.to_string()))
        .collect::<BTreeSet<String>>()
        .into_iter()
        .collect();
    Ok(found)
}

/// The DNS of this device.
#[cfg(feature = "net")]
#[derive(Debug)]
pub struct SystemNames(azlin_dns::Dns);

#[cfg(feature = "net")]
impl SystemNames {
    /// `network`: the handle of the network an Android device is on (`NetworkState::android_handle` of the engine). With 0
    /// nothing is asked there; the other systems do not look at it.
    #[must_use]
    pub fn on_network(network: u64) -> SystemNames {
        SystemNames(azlin_dns::Dns::of_this_computer(azlin_dns::Network::from_handle(network)))
    }
}

#[cfg(feature = "net")]
impl Names for SystemNames {
    fn srv(&self, name: &str) -> Vec<(String, u16)> {
        let found = self.0.srv(name).unwrap_or_default();
        found.into_iter().filter(|r| !r.target.is_empty() && r.port > 0).map(|r| (r.target, r.port)).collect()
    }

    fn txt(&self, name: &str) -> Vec<String> {
        self.0.txt(name).unwrap_or_default()
    }
}

#[cfg(test)]
#[path = "discover_test.rs"]
mod discover_test;

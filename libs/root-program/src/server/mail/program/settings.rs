//! The settings that the mail server keeps itself, and that it is asked for and told over its administration.
//!
//! What its web address answers to others is one of them. The mail server serves its administration, the pages for a browser and a sign-in for programs
//! at the same address as calendars and contacts. Nothing of ours needs these from outside: this program asks on the server itself, and mail programs use
//! IMAP and SMTP. So it answers 404 to everything that is not in [`FOR_PROGRAMS`]. Port 80 answers the check of a certificate and nothing else, because a
//! password sent there could be read on the way. The rule never counts for a caller on the server itself.

use std::collections::BTreeMap;

use azlin_orders::server::Place;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::super::{
    relays::{create, NotMade},
    Administered, Changed, MailServer,
};
use crate::{
    mail::{
        program::{Certificate, Difference, Domain, Is, KeyKind, Listener, No as ProgramNo, Part, PublicKey},
        Address, No,
    },
    names::DnsName,
};

/// The address to which other mail servers send their reports about a domain. A group has an address and no password, and the mail server reads the
/// reports that come in there.
const POSTMASTER: &str = "postmaster";
const LETS_ENCRYPT: &str = "https://acme-v02.api.letsencrypt.org/directory";
/// The keys and names of a server with more domains than this do not fit an answer.
const DOMAINS_MOST: usize = 256;

/// How the mail server listens.
struct Door {
    listener: Listener,
    name: &'static str,
    protocol: &'static str,
    bind: &'static str,
    tls: Tls,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tls {
    FromTheStart,
    Later,
}

static LISTENERS: [Door; 7] = [
    Door { listener: Listener::Smtp, name: "smtp", protocol: "smtp", bind: "[::]:25", tls: Tls::Later },
    Door { listener: Listener::Submission, name: "submission", protocol: "smtp", bind: "[::]:587", tls: Tls::Later },
    Door { listener: Listener::Submissions, name: "submissions", protocol: "smtp", bind: "[::]:465", tls: Tls::FromTheStart },
    Door { listener: Listener::Imaps, name: "imaps", protocol: "imap", bind: "[::]:993", tls: Tls::FromTheStart },
    Door { listener: Listener::Http, name: "http", protocol: "http", bind: "[::]:80", tls: Tls::Later },
    Door { listener: Listener::Https, name: "https", protocol: "http", bind: "[::]:443", tls: Tls::FromTheStart },
    Door { listener: Listener::Admin, name: "admin", protocol: "http", bind: "127.0.0.1:8080", tls: Tls::Later },
];

/// The paths for mail programs, by their first part in small letters.
const FOR_PROGRAMS: &str =
    "contains(['.well-known', 'dav', 'mail', 'autodiscover', 'ews', 'microsoft-server-activesync', 'mapi', 'oab', 'robots.txt'], to_lowercase(split(path, '/')[1]))";
const CLOSED: &str = "404";
/// In their order. Everything that none of them is about is [`CLOSED`].
static DOORS: [(&str, &str); 4] = [
    ("!is_tls && starts_with(path, '/.well-known/acme-challenge/')", "200"),
    ("!is_tls", CLOSED),
    // these lead to the sign-in for programs and to the administration
    ("starts_with(path, '/.well-known/oauth') || starts_with(path, '/.well-known/openid') || starts_with(path, '/.well-known/jmap')", CLOSED),
    (FOR_PROGRAMS, "200"),
];

fn doors() -> Value {
    let rules: Map<String, Value> = DOORS.iter().enumerate().map(|(at, (is, then))| (at.to_string(), json!({ "if": is, "then": then }))).collect();
    json!({ "match": rules, "else": CLOSED })
}

/// Whether a stored rule lets everybody at everything: it is the one of a new mail server. Another one that is not ours is a choice of the owner.
fn is_open(rule: &Value) -> bool {
    let no_rules = match &rule["match"] {
        Value::Object(rules) => rules.is_empty(),
        Value::Array(rules) => rules.is_empty(),
        Value::Null => true,
        Value::Bool(_) | Value::Number(_) | Value::String(_) => false,
    };
    no_rules && rule["else"] == "200"
}

#[derive(Deserialize)]
struct Named {
    id: String,
    name: String,
}

#[derive(Deserialize)]
struct Names {
    #[serde(rename = "defaultHostname")]
    host: Option<String>,
}

#[derive(Deserialize)]
struct Holder {
    #[serde(rename = "domainId")]
    domain: String,
    name: String,
}

#[derive(Deserialize)]
struct Web {
    #[serde(rename = "allowedEndpoints")]
    doors: Value,
}

#[derive(Deserialize)]
struct Key {
    #[serde(rename = "@type")]
    kind: String,
    selector: String,
    #[serde(rename = "publicKey")]
    key: String,
    stage: String,
    #[serde(rename = "domainId")]
    domain: String,
}

#[derive(Deserialize)]
struct Shows {
    /// `{"mail.example.org": true}`
    #[serde(rename = "subjectAlternativeNames")]
    names: BTreeMap<String, bool>,
    #[serde(rename = "notValidAfter")]
    ends: String,
}

/// The settings that this program knows about.
pub struct Settings {
    domains: Vec<Named>,
    names: Option<Names>,
    listeners: Vec<Named>,
    postmasters: Vec<Holder>,
    doors: Value,
    keys: Vec<Key>,
    certificates: Vec<Shows>,
}

pub fn read(server: &dyn MailServer, place: &Place) -> Result<Settings, No> {
    let mut answers = Administered::new(server, place)?.ask(&json!([
        ["x:Domain/get", { "ids": null, "properties": ["name"] }, "d"],
        ["x:SystemSettings/get", { "ids": ["singleton"], "properties": ["defaultHostname"] }, "n"],
        ["x:NetworkListener/get", { "ids": null, "properties": ["name"] }, "l"],
        ["x:Account/query", { "filter": { "name": POSTMASTER } }, "q"],
        ["x:Account/get", {
            "#ids": { "resultOf": "q", "name": "x:Account/query", "path": "/ids" },
            "properties": ["name", "domainId"],
        }, "p"],
        ["x:Http/get", { "ids": ["singleton"], "properties": ["allowedEndpoints"] }, "w"],
        ["x:DkimSignature/get", { "ids": null, "properties": ["@type", "selector", "publicKey", "stage", "domainId"] }, "k"],
        ["x:Certificate/get", { "ids": null, "properties": ["subjectAlternativeNames", "notValidAfter"] }, "c"],
    ]))?;
    let web: Vec<Web> = answers.list("x:Http/get", "w")?;
    let [Web { doors }] = <[Web; 1]>::try_from(web).map_err(|_| No::Answer)?;
    Ok(Settings {
        domains: answers.list("x:Domain/get", "d")?,
        // a mail server without any settings has no such object
        names: answers.list::<Names>("x:SystemSettings/get", "n")?.pop(),
        listeners: answers.list("x:NetworkListener/get", "l")?,
        postmasters: answers.list("x:Account/get", "p")?,
        doors,
        keys: answers.list("x:DkimSignature/get", "k")?,
        certificates: answers.list("x:Certificate/get", "c")?,
    })
}

/// Whether a name of a certificate is about this host. `*.example.org` is about `mail.example.org` and not about `a.b.example.org`.
fn is_for(name: &str, host: &DnsName) -> bool {
    match name.strip_prefix("*.") {
        Some(above) => host.as_str().split_once('.').is_some_and(|(_, rest)| rest.eq_ignore_ascii_case(above)),
        None => name.eq_ignore_ascii_case(host.as_str()),
    }
}

impl Settings {
    fn id_of(&self, domain: &DnsName) -> Option<&str> {
        self.domains.iter().find(|found| found.name.eq_ignore_ascii_case(domain.as_str())).map(|found| found.id.as_str())
    }

    fn has_postmaster(&self, domain: &str) -> bool {
        self.postmasters.iter().any(|holder| holder.domain == domain && holder.name.eq_ignore_ascii_case(POSTMASTER))
    }

    /// A key that signs now, or will in a moment. The ones that are on their way out stay in the DNS and are no news for it.
    fn keys_of<'a>(&'a self, domain: &'a str) -> impl Iterator<Item = &'a Key> {
        self.keys.iter().filter(move |key| key.domain == domain && ["active", "pending"].contains(&key.stage.as_str()))
    }

    pub fn has_keys(&self, domain: &DnsName) -> bool {
        self.id_of(domain).is_some_and(|id| self.keys_of(id).next().is_some())
    }

    pub fn differs(&self, domain: &DnsName, host: &DnsName) -> Vec<Difference> {
        let id = self.id_of(domain);
        let name = self.names.as_ref().and_then(|names| names.host.as_deref());
        let mut differs = Vec::new();
        let mut find = |part, is, found: bool| {
            if !found {
                differs.push(Difference { part, is });
            }
        };
        find(Part::Domain, Is::Missing, id.is_some());
        find(Part::Names, if name.is_none() { Is::Missing } else { Is::Different }, name.is_some_and(|name| name.eq_ignore_ascii_case(host.as_str())));
        for door in &LISTENERS {
            find(Part::Listener(door.listener), Is::Missing, self.listeners.iter().any(|listener| listener.name == door.name));
        }
        find(Part::Postmaster, Is::Missing, id.is_some_and(|id| self.has_postmaster(id)));
        find(Part::Doors, Is::Missing, !is_open(&self.doors));
        find(Part::Keys, Is::Missing, id.is_some_and(|id| self.keys_of(id).next().is_some()));
        differs
    }

    pub fn certificate(&self, host: &DnsName) -> Certificate {
        // the one that lasts longest is the newest. Its time is written with the year first, so the text sorts as the time does
        let last = self.certificates.iter().filter(|one| one.names.iter().any(|(name, is)| *is && is_for(name, host))).map(|one| &one.ends).max();
        last.map_or(Certificate::Own, |ends| Certificate::Authority { ends: ends.clone().into() })
    }

    /// The domains with their public keys, for the DNS.
    pub fn domains(&self) -> Vec<Domain> {
        let key = |key: &Key| {
            let kind = match key.kind.as_str() {
                "Dkim1Ed25519Sha256" => KeyKind::Ed25519,
                "Dkim1RsaSha256" => KeyKind::Rsa,
                // DKIM2 is a draft, and its keys stand elsewhere
                _ => return None,
            };
            let is_base64 = key.key.len() <= 1024 && key.key.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"+/=".contains(&byte));
            is_base64.then(|| PublicKey { selector: key.selector.clone().into(), kind, key: key.key.clone() })
        };
        let domain = |found: &Named| Domain { name: found.name.clone().into(), keys: self.keys_of(&found.id).filter_map(key).collect() };
        self.domains.iter().take(DOMAINS_MOST).map(domain).collect()
    }
}

/// Whether the mail server has other settings now. It works with some of them only after a start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Did {
    Nothing,
    Something,
}

/// Why the settings are not as they should be.
pub enum Stop {
    No(No),
    /// The answer about a change was lost.
    NotSeen,
}

/// A mail server that starts for the first time, or one that somebody already uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    First,
    Later,
}

struct Told<'a> {
    mail: &'a Administered<'a>,
    did: &'a mut Did,
}

impl Told<'_> {
    fn make(&mut self, part: Part, of: &'static str, what: Value) -> Result<String, Stop> {
        match self.mail.make(of, what) {
            Ok(made) => {
                *self.did = Did::Something;
                Ok(made.id)
            }
            Err(NotMade::No(No::Refused)) => Err(Stop::No(No::Program(ProgramNo::Setting(part)))),
            Err(NotMade::No(no)) => Err(Stop::No(no)),
            Err(NotMade::NotKnown) => Err(Stop::NotSeen),
        }
    }

    fn change(&mut self, part: Part, call: &str, id: &str, what: &Value) -> Result<(), Stop> {
        match self.mail.set(call, id, json!({ "update": { id: what } })) {
            Changed::Made => {
                *self.did = Did::Something;
                Ok(())
            }
            Changed::No(No::Refused) => Err(Stop::No(No::Program(ProgramNo::Setting(part)))),
            Changed::No(no) => Err(Stop::No(no)),
            Changed::NotKnown => Err(Stop::NotSeen),
        }
    }
}

/// Makes the settings that are missing. `did` says also after an error whether something was changed.
pub fn settle(server: &dyn MailServer, place: &Place, domain: &DnsName, host: &DnsName, start: Start, did: &mut Did) -> Result<(), Stop> {
    let mail = Administered::new(server, place).map_err(Stop::No)?;
    let found = read(server, place).map_err(Stop::No)?;
    let mut told = Told { mail: &mail, did };
    match start {
        // before everything else: also when a later part does not work, the mail server starts as a service afterwards
        Start::First => without_its_pages(&mut told)?,
        Start::Later => {}
    }
    let id = match found.id_of(domain) {
        Some(id) => id.to_string(),
        None => {
            // the mail server makes the keys of the domain itself, and the app writes the DNS
            let new = json!({ "name": domain.as_str(), "certificateManagement": { "@type": "Manual" }, "dkimManagement": { "@type": "Automatic" }, "dnsManagement": { "@type": "Manual" } });
            told.make(Part::Domain, "x:Domain", new)?
        }
    };
    for Difference { part, is: _ } in found.differs(domain, host) {
        match part {
            Part::Names => told.change(part, "x:SystemSettings/set", "singleton", &json!({ "defaultDomainId": id, "defaultHostname": host.as_str() }))?,
            Part::Listener(missing) => {
                for door in LISTENERS.iter().filter(|door| door.listener == missing) {
                    let new = json!({ "name": door.name, "protocol": door.protocol, "bind": { door.bind: true }, "implicitTls": door.tls == Tls::FromTheStart });
                    told.make(part, "x:NetworkListener", new)?;
                }
            }
            Part::Postmaster => match told.make(part, "x:Account", json!({ "@type": "Group", "name": POSTMASTER, "domainId": id })) {
                // it is another name of a mailbox, so the reports arrive there
                Ok(_) | Err(Stop::No(No::AddressTaken)) => {}
                Err(stop) => return Err(stop),
            },
            Part::Doors => told.change(part, "x:Http/set", "singleton", &json!({ "allowedEndpoints": doors() }))?,
            // the first is made above, the second by the mail server, and the others are files
            Part::Domain | Part::Keys | Part::Account | Part::Settings | Part::Environment | Part::Administrator | Part::Service => {}
        }
    }
    Ok(())
}

/// The mail server would fetch the pages of its administration from the internet when it starts, without a look at who made them. Nobody reaches them
/// from outside, and this program does not need them. An owner who switches them on later keeps them.
fn without_its_pages(told: &mut Told<'_>) -> Result<(), Stop> {
    #[derive(Deserialize)]
    struct Pages {
        id: String,
        enable: bool,
    }
    let pages = told.mail.ask(&json!([["x:Application/get", { "ids": null, "properties": ["enable"] }, "a"]]));
    let pages: Vec<Pages> = pages.and_then(|mut answers| answers.list("x:Application/get", "a")).map_err(Stop::No)?;
    for page in pages.iter().filter(|page| page.enable) {
        told.change(Part::Doors, "x:Application/set", &page.id, &json!({ "enable": false }))?;
    }
    Ok(())
}

/// Lets the mail server get a certificate for the domain by itself.
pub fn get_certificate(server: &dyn MailServer, place: &Place, domain: &DnsName, contact: &Address, did: &mut Did) -> Result<(), Stop> {
    #[derive(Deserialize)]
    struct Authority {
        id: String,
        directory: String,
    }
    let mail = Administered::new(server, place).map_err(Stop::No)?;
    let mut answers = mail
        .ask(&json!([
            ["x:Domain/get", { "ids": null, "properties": ["name"] }, "d"],
            ["x:AcmeProvider/get", { "ids": null, "properties": ["directory"] }, "a"],
        ]))
        .map_err(Stop::No)?;
    let domains: Vec<Named> = answers.list("x:Domain/get", "d").map_err(Stop::No)?;
    let authorities: Vec<Authority> = answers.list("x:AcmeProvider/get", "a").map_err(Stop::No)?;
    let domain = domains.iter().find(|found| found.name.eq_ignore_ascii_case(domain.as_str())).ok_or(Stop::No(No::Program(ProgramNo::NoDomain)))?;
    let mut told = Told { mail: &mail, did };
    let authority = match authorities.into_iter().find(|authority| authority.directory == LETS_ENCRYPT) {
        Some(authority) => authority.id,
        None => told.make(
            Part::Domain,
            "x:AcmeProvider",
            json!({
                "description": "Certificates for the mail server",
                "directory": LETS_ENCRYPT,
                // over the port of https. The check of the name needs nothing in the DNS and no other port
                "challengeType": "TlsAlpn01",
                "contact": { contact.to_string(): true },
                "renewBefore": "R23",
                "reuseKey": false,
            }),
        )?,
    };
    told.change(Part::Domain, "x:Domain/set", &domain.id, &json!({ "certificateManagement": { "@type": "Automatic", "acmeProviderId": authority } }))?;
    // the running mail server takes up what is stored when it is told to
    match mail.set("x:Action/set", "new", create(json!({ "@type": "ReloadSettings" }))) {
        Changed::Made => Ok(()),
        Changed::No(_) | Changed::NotKnown => Err(Stop::No(No::NotReloaded)),
    }
}

#[cfg(test)]
#[path = "settings_test.rs"]
mod settings_test;

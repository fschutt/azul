//! `azproxy cert HOST --acme` on the computer of the person who manages the servers: what is sent to a server, and what is said about
//! what came back. This computer does not talk to the certificate authority for the proof `http-01`: it makes (once for a network, and
//! keeps in its own folder) the account key, writes it with the settings to every server over ssh, and every server asks for its own
//! certificate and renews it by itself ([`crate::acme_serve`]).
//!
//! **Before anything is sent** every server is asked (`acme-check`, which sends nothing to the authority) whether it can answer the
//! authority: HTTPS is on, the redirect listener is on port 80 (the authority asks only there), and port 80 is taken by this
//! program and by no other. The command stops with one sentence for each server that cannot, with the command that fixes it.
//!
//! **What is sent.** The account key, over the standard input of `sh -s` (never an argument, never printed, never logged), into a
//! folder of the server that only the service user can read: `<state>/acme/account-ID-AUTHORITY.key` (the id of the network), mode 0600, owner the service user, folder 0700.
//! The thumbprint of that key (public text) beside it. The settings of the site (`sites/HOST/acme.txt`): the authority's directory, the
//! contact address when the person typed one, the terms the person agreed to.
//!
//! **One server orders for a network.** Let's Encrypt gives five certificates for one set of names in seven days, so a network of more
//! servers must not have each of them ask. [`crate::orderer`] names one server of the network for the host (rendezvous hashing of the
//! member names), and the command asks that server for the certificate. Every server gets the account key and the settings, so every
//! one answers the authority (the answer for `http-01` needs only the key); the others are told which server orders
//! (`sites/HOST/acme-orderer`), and when the certificate is in place on the one that orders, this computer reads it over ssh and puts it
//! on the others as a certificate that is theirs. A server that did not get one by itself asks, as before, when the hold runs out, and
//! a week before the end of the one it holds. Run the command again to bring a renewed certificate to the others.
//!
//! **The proof over DNS.** With `--dns-01 cloudflare` the token of the zone goes the way of the account key to
//! `sites/HOST/acme-dns.txt` of every server (mode 0600), and the servers write the record and renew by themselves; nothing is asked of
//! port 80. This computer keeps no copy of the token.
//!
//! **What was set up before is read from the servers** ([`Step::Look`]), first of all and from every one of them, never from this
//! computer: another computer, or the same one for another scope, has set it up perhaps. The proof over DNS and the further names stay
//! when the command does not say them again, `--name` adds to them, and `acme off` is the way to start afresh.
//!
//! **A certificate is ordered** when there is none, with `--renew`, and when what was asked for is not what is there ([`acme_site::Wanted`]):
//! other names, another proof, another authority or another token than before, a file that no authority gave, or a last try that failed.
//! The same request again orders nothing: an authority gives five certificates for the same names in a week.
//!
//! `azproxy acme off HOST` ([`run_off`]) takes a site off ACME on every server; the certificate in place serves until it ends.
//!
//! Which servers get the key: the ones the command is given (a network, or one proxy). A server that is taken out of a network still holds
//! the key; `azproxy remove` deletes it with the folder, and a person who only forgets a server makes a new account
//! (`cert HOST --acme --new-account`) so that the key it holds is good for nothing.

use std::io::Write;

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azul_crypto::{compat::Es256Key, Rng};
use azul_storage::Transport;
use zeroize::Zeroizing;

use crate::{
    acme::{self, Client},
    acme_dns, acme_serve,
    acme_site::{self, Wanted, Way},
    home::Home,
    store::Store,
};

/// The seconds a command waits for the servers to report a try, when the person gives no other number: a first certificate takes a few
/// seconds to a minute.
pub const WAIT_DEFAULT: u64 = 150;
/// The most seconds `--wait` takes.
pub const WAIT_MAX: u64 = 900;

/// What the person gave and what was made of it.
#[derive(Clone)]
pub struct Plan {
    pub host: String,
    pub settings: acme_site::Settings,
    /// The account of the network, or of the one proxy, that the site is kept with.
    pub account: acme::AccountName,
    pub key_pem: Zeroizing<String>,
    pub thumbprint: String,
    /// Ask the authority now, whatever the certificate in place has left.
    pub renew: bool,
    pub wait_seconds: u64,
    /// The server of the network that orders the certificate, when this plan is for another server that takes it; `None` for the server
    /// that orders (and for a proxy that is on its own).
    pub orderer: Option<String>,
    /// What writes the record of the proof over DNS. `None` with [`Way::Dns`] in the settings is a server that keeps what it has.
    pub dns: Option<acme_dns::Config>,
    /// The network whose account it is; `None` for the account of one proxy. A server gets the key of a network when it holds the newest list of it.
    pub network: Option<String>,
}

impl Plan {
    /// # Errors
    ///
    /// A usage failure (64) for a host that is no name for a certificate, and for a `scope` (the network or the proxy of the account) that is
    /// no name.
    pub fn new(host: &str, scope: &str, settings: acme_site::Settings, account: &Es256Key, renew: bool, wait_seconds: u64) -> Result<Plan, Failure> {
        if !acme::valid_name(host) {
            return Err(Failure::usage(format!("{host:?} is not a host name for a certificate: lower case letters, digits, - and . with at least one dot")));
        }
        let name = acme::AccountName::of(scope, &settings.directory)?;
        Ok(Plan { host: host.to_string(), settings, account: name, key_pem: acme::key_pem(account), thumbprint: acme::thumbprint(account), renew, wait_seconds, orderer: None, dns: None, network: None })
    }

    /// The plan for a server that takes the certificate of the server `orderer` and does not ask the authority for it: the same key and
    /// settings, and no request to ask now.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for a name that is no name of a server.
    pub fn taking_from(&self, orderer: &str) -> Result<Plan, Failure> {
        if orderer.is_empty() || orderer.len() > 64 || !orderer.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
            return Err(Failure::usage(format!("{orderer:?} is not the name of a server: letters, digits, - _ and .")));
        }
        Ok(Plan { orderer: Some(orderer.to_string()), renew: false, ..self.clone() })
    }
}

/// The directory of an authority: a word for the two that are known, an address for any other.
///
/// # Errors
///
/// A usage failure (64) for `--staging` together with another directory.
pub fn directory_of(named: Option<&str>, staging: bool) -> Result<String, Failure> {
    match (named, staging) {
        (Some(_), true) => Err(Failure::usage("cert: --staging is the staging service of Let's Encrypt; give it or --acme-directory, not both")),
        (None, true) | (Some("letsencrypt-staging"), false) => Ok(acme::LETS_ENCRYPT_STAGING.to_string()),
        (None | Some("letsencrypt"), false) => Ok(acme::LETS_ENCRYPT.to_string()),
        (Some(url), false) => Ok(url.to_string()),
    }
}

/// What a server says about whether it can answer the authority.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    pub https: bool,
    /// The port of the redirect listener; `None` when there is none.
    pub redirect: Option<u16>,
    pub port80: Port80,
    /// The thumbprint the server made of the key it was given: the owner's computer compares it with its own.
    pub thumbprint: String,
}

/// Who listens on port 80 of the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Port80 {
    /// This program.
    Ours,
    /// Nobody.
    Free,
    /// Another program: its name and process number as `ss` prints them.
    Taken(String),
    /// The server has no `ss` to ask.
    Unknown,
}

impl Facts {
    /// Reads the lines `AZ-ACME-HTTPS`, `AZ-ACME-REDIRECT`, `AZ-ACME-PORT80` and `AZ-ACME-THUMBPRINT` of a script's answer.
    #[must_use]
    pub fn read(stdout: &str) -> Option<Facts> {
        let line = |name: &str| stdout.lines().find_map(|line| line.strip_prefix(name).and_then(|rest| rest.strip_prefix('='))).map(str::trim);
        let https = match line("AZ-ACME-HTTPS")? {
            "on" => true,
            "off" => false,
            _ => return None,
        };
        let redirect = match line("AZ-ACME-REDIRECT")? {
            "none" => None,
            port => Some(port.parse::<u16>().ok()?),
        };
        let port80 = match line("AZ-ACME-PORT80")? {
            "ours" => Port80::Ours,
            "free" => Port80::Free,
            "unknown" => Port80::Unknown,
            other => Port80::Taken(other.strip_prefix("taken:").unwrap_or(other).chars().filter(|c| !c.is_control()).take(80).collect()),
        };
        let thumbprint: String = line("AZ-ACME-THUMBPRINT")?.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(64).collect();
        Some(Facts { https, redirect, port80, thumbprint })
    }

    /// One sentence for a server that cannot answer the authority, with the command that fixes it; `None` for one that can (or that
    /// cannot tell). The proof over DNS asks nothing of port 80.
    #[must_use]
    pub fn problem(&self, name: &str, way: Way) -> Option<String> {
        if !self.https {
            let why = if way == Way::Http { ", so nothing answers the authority on port 80" } else { ", so it serves no certificate" };
            return Some(format!("{name}: HTTPS is off on this server{why}. Turn it on: azproxy install --server {name} --public"));
        }
        if way == Way::Dns {
            return None;
        }
        match (self.redirect, &self.port80) {
            (None, _) => Some(format!("{name}: the server has no listener on port 80 (the redirect is off), and the authority asks only there. Turn it on: azproxy install --server {name} --public")),
            (Some(port), _) if port != 80 => Some(format!("{name}: the redirect listener is on port {port} and the authority asks only on port 80. Move it: azproxy install --server {name} --public --redirect-port 80")),
            (_, Port80::Taken(who)) => Some(format!("{name}: port 80 is taken by {who}, so azproxy cannot listen there. Stop that program or move it to another port, then run this command again")),
            (_, Port80::Free) => Some(format!("{name}: nothing listens on port 80: is the service running? See: azproxy status --proxy {name}")),
            (_, Port80::Ours | Port80::Unknown) => None,
        }
    }
}

/// What a server said after the settings were put in place and it tried.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reported {
    /// `issued`, `failed`, `limit` or `never` (nothing was tried in the time that was waited).
    pub outcome: String,
    /// The line `certificate` of the status of the server.
    pub certificate: String,
    /// The sentence of the status about the renewal.
    pub note: String,
    /// Whether the certificate in place is the one that was asked for: of the authority, with all the names, and the last try did not fail. A
    /// server of an earlier version does not say.
    pub done: Option<bool>,
    /// Whether there was a try in the time that was waited, or nothing to wait for. A server of an earlier version does not say.
    pub tried: Option<bool>,
}

impl Reported {
    /// Reads the lines `AZ-ACME-OUTCOME`, `AZ-ACME-CERT`, `AZ-ACME-NOTE`, `AZ-ACME-DONE` and `AZ-ACME-TRIED` of a script's answer
    /// (a line of at most 900 characters).
    #[must_use]
    pub fn read(stdout: &str) -> Reported {
        let line = |name: &str| stdout.lines().find_map(|line| line.strip_prefix(name).and_then(|rest| rest.strip_prefix('='))).map(|text| text.chars().filter(|c| !c.is_control()).take(900).collect::<String>()).unwrap_or_default();
        let done = match line("AZ-ACME-DONE").as_str() {
            "" => None,
            word => Some(word == Wanted::Nothing.word()),
        };
        let tried = match line("AZ-ACME-TRIED").as_str() {
            "yes" => Some(true),
            "no" => Some(false),
            _ => None,
        };
        Reported { outcome: line("AZ-ACME-OUTCOME"), certificate: line("AZ-ACME-CERT"), note: line("AZ-ACME-NOTE"), done, tried }
    }

    /// The words of one server for the person.
    #[must_use]
    pub fn words(&self, name: &str) -> String {
        // What the server has to say is about an earlier try, or about the certificate that is to be replaced.
        if self.done == Some(false) && self.tried == Some(false) {
            return self.not_yet(name);
        }
        match self.outcome.as_str() {
            "issued" if self.done == Some(false) => self.not_yet(name),
            "issued" => format!("{name}: {}", if self.note.is_empty() { &self.certificate } else { &self.note }),
            "limit" | "failed" => format!("{name}: {}", self.note),
            _ if self.done != Some(false) && self.certificate.starts_with("serving") => format!("{name}: {}", if self.note.is_empty() { &self.certificate } else { &self.note }),
            _ => self.not_yet(name),
        }
    }

    fn not_yet(&self, name: &str) -> String {
        format!("{name}: the certificate that was asked for did not come in the time that was waited. The request stays on the server, which goes on with it as long as its service runs. See: azproxy status --proxy {name}")
    }

    /// Whether the server has the certificate that was asked for. Nothing else is good: a file that serves and is another one, and a wait for
    /// the limit of the authority without it, are named and are a status that is not 0. A server that does not say (an earlier version) is good when
    /// its try gave a certificate, when it waits for a limit, or when it had one before and was not asked to try.
    #[must_use]
    pub fn good(&self) -> bool {
        self.done.unwrap_or_else(|| match self.outcome.as_str() {
            "issued" | "limit" => true,
            "failed" => false,
            _ => self.certificate.starts_with("serving"),
        })
    }

    /// The exit status for a server that is not good: a limit is waited out, so the same command works later.
    #[cfg(feature = "install")]
    fn status(&self) -> i32 {
        if self.outcome == "limit" {
            exit::TRY_LATER
        } else {
            exit::FAILED
        }
    }
}

/// The files of a server of this computer (`--root`): what a script does on a server, done here as the user the proxy runs as. Nothing
/// is checked of port 80. Whether the authority will be asked for a certificate now.
///
/// # Errors
///
/// An IO failure (74).
pub fn install_local(proxy: &Store, plan: &Plan, now: u64) -> Result<bool, Failure> {
    let missing = acme_site::unanswered(proxy, &plan.settings);
    if !missing.is_empty() {
        return Err(no_site_for(&missing));
    }
    perm::make_private_dir(proxy.root())?;
    let site = proxy.ensure_site(&plan.host)?;
    let same_token = |dns: &acme_dns::Config| acme_dns::Config::load(&site).is_ok_and(|before| before.same_writer(dns));
    let wanted = match &plan.dns {
        Some(dns) if !same_token(dns) => Wanted::Changed,
        _ => Wanted::of(&site, &plan.host, &plan.settings, &crate::limits::Limits::default(), now),
    };
    if plan.dns.is_none() && plan.settings.way == Way::Dns {
        acme_dns::Config::load(&site)?;
    }
    wanted.leave(&site)?;
    match (&plan.dns, plan.settings.way) {
        (Some(dns), _) => dns.save(&site)?,
        (None, Way::Dns) => {}
        (None, Way::Http) => {
            let _ = std::fs::remove_file(acme_dns::file(&site));
        }
    }
    acme_site::keep_account(proxy, &plan.account, &plan.key_pem, &plan.thumbprint)?;
    acme_site::use_account(&site, &plan.account)?;
    perm::write_file(&site.acme_file(), plan.settings.to_text().as_bytes(), 0o600, true)?;
    if plan.renew {
        perm::write_file(&site.acme_now_file(), b"", 0o600, true)?;
    }
    Ok(plan.renew || wanted != Wanted::Nothing)
}

/// The refusal for further names that no site of a server stands for.
#[must_use]
pub fn no_site_for(names: &[String]) -> Failure {
    let list = names.join(", ");
    Failure::new(exit::REFUSED, "acme-names", format!("this server has no site {list}, so it does not answer the authority for that name: deploy the site first, or prove the names over DNS (--dns-01 cloudflare --token -)"))
}

/// The sentence about the terms: what a person must have read before the account is made.
#[must_use]
pub fn terms_sentence(directory: &str, terms: &str) -> String {
    format!("{} has terms of service: {terms}. Read them, and if you agree add --accept-terms", acme::host_name(directory))
}

/// What `--staging` says: a certificate that no browser trusts.
pub fn say_staging(out: &mut dyn Write) {
    let _ = writeln!(out, "staging: this is the test service of Let's Encrypt. Its certificates are for trying; no browser trusts them. Run the command again without --staging for a real one");
}

/// The sentence for a failure of the transport to the authority, as a refusal with the code.
#[must_use]
pub fn no_transport(why: &str) -> Failure {
    Failure::new(exit::REFUSED, "acme-transport", format!("cert: {why}"))
}

/// A transport to the authority at a directory (the time is the one of the command): a function, so that a test hands in a fake authority.
pub type Connect<'a> = &'a dyn Fn(&str) -> Result<Box<dyn Transport>, String>;

/// The servers a certificate is for.
#[derive(Clone, Copy, Debug)]
pub enum Scope<'a> {
    /// Every server of the network.
    Network(&'a str),
    /// One server.
    Proxy(&'a str),
}

impl Scope<'_> {
    /// The name of the network or of the proxy.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Scope::Network(name) | Scope::Proxy(name) => name,
        }
    }

    /// The flag that names it on a command line.
    #[must_use]
    pub fn flag(&self) -> String {
        match self {
            Scope::Network(name) => format!("--network {name}"),
            Scope::Proxy(name) => format!("--proxy {name}"),
        }
    }
}

/// What the person asked for with `cert HOST --acme`.
#[derive(Clone, Debug)]
pub struct Ask<'a> {
    pub host: &'a str,
    /// The further names of the certificate (`--name`).
    pub names: Vec<String>,
    /// What writes the record, when the person chose the proof over DNS.
    pub dns: Option<acme_dns::Config>,
    pub staging: bool,
    /// `letsencrypt`, `letsencrypt-staging` or an address; `None` is Let's Encrypt.
    pub directory: Option<&'a str>,
    pub accept_terms: bool,
    /// The contact address the person typed: never read from a file or a setting.
    pub email: Option<&'a str>,
    pub new_account: bool,
    pub renew: bool,
    pub wait_seconds: u64,
    /// Seconds since 1970 now: the certificate that the server which orders got is looked at in this time before it goes to the others.
    pub now: u64,
}

/// The terms of service of the authority at `directory`: its address when it has terms, and a refusal (2, `terms-not-accepted`) with
/// the address when the person has not said `--accept-terms`. Nothing is made or written before this.
///
/// # Errors
///
/// The refusal above; the failures of the question for the directory (the authority cannot be reached).
#[allow(clippy::too_many_arguments)]
pub fn check_terms(connect: Connect<'_>, directory: &str, email: Option<&str>, accepted: bool, rng: &mut dyn Rng, sleep: &dyn Fn(u64), err: &mut dyn Write) -> Result<Option<String>, Failure> {
    let settings = acme::Settings { directory: directory.to_string(), email: email.map(str::to_string), agree_terms: false, dns_wait: 0 };
    settings.check()?;
    let transport = connect(directory).map_err(|why| no_transport(&why))?;
    let probe = Es256Key::generate(rng).map_err(|_| Failure::new(exit::FAILED, "entropy", "the random source of this computer did not answer"))?;
    let terms = Client::new(&*transport, &probe, settings, sleep)?.terms()?;
    if let Some(url) = &terms {
        if !accepted {
            return Err(Failure::new(exit::REFUSED, "terms-not-accepted", format!("cert: {}", terms_sentence(directory, url))));
        }
        let _ = writeln!(err, "you agreed to the terms of service of {}: {url}", acme::host_name(directory));
    }
    Ok(terms)
}

/// The proof and the further names of a request: what the person said, and what the servers had before (`before`) for what was not said. A
/// name that a server has stays: `--name` adds one, and nothing drops one but `acme off`, because the site of a name that is dropped keeps
/// its certificate for weeks and then has none. One line for what is taken over.
fn way_and_names(ask: &Ask<'_>, before: &[Before], err: &mut dyn Write) -> (Way, Vec<String>) {
    let host = ask.host;
    let mut names: Vec<String> = Vec::new();
    let mut held: Vec<String> = Vec::new();
    for name in before.iter().flat_map(|one| &one.settings.names) {
        if name != host && !names.contains(name) {
            names.push(name.clone());
            if !ask.names.contains(name) {
                held.push(name.clone());
            }
        }
    }
    for name in &ask.names {
        if name != host && !names.contains(name) {
            names.push(name.clone());
        }
    }
    let mut kept = Vec::new();
    if !held.is_empty() {
        kept.push(format!("the names {}", held.join(", ")));
    }
    let way = if ask.dns.is_some() {
        Way::Dns
    } else if before.iter().any(|one| one.settings.way == Way::Dns) {
        let who = over_dns(before);
        kept.push(format!("the proof over DNS with the token that the servers have{}", if who.is_empty() { String::new() } else { format!(" (says {who})") }));
        Way::Dns
    } else {
        Way::Http
    };
    if !kept.is_empty() {
        let _ = writeln!(err, "{host}: as before, {} (azproxy acme off {host} starts afresh)", kept.join(" and "));
    }
    (way, names)
}

/// The servers that say they prove the host over DNS.
fn over_dns(before: &[Before]) -> String {
    before.iter().filter(|one| one.settings.way == Way::Dns && !one.server.is_empty()).map(|one| one.server.as_str()).collect::<Vec<_>>().join(", ")
}

/// What a server has for a host before the command changes anything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Before {
    /// The name of the server; empty for the proxy of `--root`.
    pub server: String,
    pub settings: acme_site::Settings,
    /// The seconds it waits between its DNS record and the authority's look, when it writes the record itself.
    pub dns_wait: Option<u64>,
}

/// How the refusal `acme-names-differ` begins, after `cert: `. AzWorkspace tells it from a proof that did not work: another proof, and
/// the token it needs, would change nothing about it.
pub static NAMES_DIFFER: &str = "the servers do not agree about";

/// The refusal for further names that only some of the `count` servers of a network (`flag`) say they have, and that the person did not type. A
/// certificate goes with its key to every server, whichever of them proved the names: one that was broken into could name a site of another
/// server and so come to the key of that. Two servers that say the same, with no other that has settings and says otherwise, are believed.
/// With a token on the command line nothing is gained in this way: every server gets the token, and with it any name of the zone.
#[cfg(any(feature = "install", test))]
fn unconfirmed(ask: &Ask<'_>, before: &[Before], count: usize, flag: &str) -> Option<Failure> {
    if count < 2 || ask.dns.is_some() {
        return None;
    }
    let mut odd: Vec<(&String, Vec<&str>)> = Vec::new();
    for name in before.iter().flat_map(|one| &one.settings.names) {
        let who: Vec<&str> = before.iter().filter(|one| one.settings.names.contains(name)).map(|one| one.server.as_str()).collect();
        if name != ask.host && !ask.names.contains(name) && (who.len() < 2 || who.len() < before.len()) && !odd.iter().any(|(have, _)| *have == name) {
            odd.push((name, who));
        }
    }
    if odd.is_empty() {
        return None;
    }
    let host = ask.host;
    let said = odd.iter().map(|(name, who)| format!("{name} is in its certificate only on {}", who.join(", "))).collect::<Vec<_>>().join("; ");
    // A shell takes the star of a wildcard for a pattern: every name stands in quotes.
    let flags = ask.names.iter().chain(odd.iter().map(|(name, _)| *name)).map(|name| format!("--name \"{name}\"")).collect::<Vec<_>>().join(" ");
    let authority = if ask.staging { " --staging".to_string() } else { ask.directory.map_or_else(String::new, |directory| format!(" --acme-directory {directory}")) };
    let mut typed = String::new();
    if let Some(email) = ask.email {
        typed.push_str(&format!(" --email \"{email}\""));
    }
    for (given, word) in [(ask.new_account, " --new-account"), (ask.renew, " --renew")] {
        if given {
            typed.push_str(word);
        }
    }
    Some(Failure::new(exit::REFUSED, "acme-names-differ", format!("cert: {NAMES_DIFFER} {host}: {said}. Nothing was changed. When these names are yours: azproxy cert {host} --acme {flag}{authority}{typed} --accept-terms {flags}. When they are not, look at that server, and azproxy acme off {host} --proxy NAME takes its settings away")))
}

/// The authority of a request and its terms, which the person has read and accepted.
pub struct Agreed {
    pub directory: String,
    pub terms: Option<String>,
}

/// The first step of a request: the words that can be checked here, and the terms of the authority. Nothing is made or written, and no server
/// is asked.
///
/// # Errors
///
/// A usage failure (64) for words that cannot be used; a refusal (2, `terms-not-accepted`) for terms that were not accepted; the failures of
/// the question for the directory.
pub fn agree(ask: &Ask<'_>, connect: Connect<'_>, rng: &mut dyn Rng, sleep: &dyn Fn(u64), err: &mut dyn Write) -> Result<Agreed, Failure> {
    let directory = directory_of(ask.directory, ask.staging)?;
    if ask.staging {
        say_staging(err);
    }
    if ask.wait_seconds == 0 || ask.wait_seconds > WAIT_MAX {
        return Err(Failure::usage(format!("cert: --wait is from 1 to {WAIT_MAX} seconds")));
    }
    acme::names_of(ask.host, &ask.names)?;
    let terms = check_terms(connect, &directory, ask.email, ask.accept_terms, rng, sleep, err)?;
    Ok(Agreed { directory, terms })
}

/// The settings and the account key for a request, before anything is put on a server: the account key of `holder` is
/// made when there is none. `before` are the settings that the servers have for the host.
///
/// # Errors
///
/// A usage failure (64) for names that cannot be proven the way that was asked for; an IO failure (74).
#[allow(clippy::too_many_arguments)]
pub fn prepare(home: &Home, holder: &acme::Holder, ask: &Ask<'_>, before: &[Before], agreed: Agreed, rng: &mut dyn Rng, out: &mut dyn Write, err: &mut dyn Write) -> Result<Plan, Failure> {
    let (way, names) = way_and_names(ask, before, err);
    acme::names_of(ask.host, &names)?;
    let settings = acme_site::Settings { directory: agreed.directory, contact: ask.email.map(str::to_string), terms: agreed.terms, way, names };
    settings.check_names()?;
    let directory = settings.directory.clone();
    let (account, created) = acme::account_key(home, &holder.scope, &directory, rng, ask.new_account)?;
    if created {
        let _ = writeln!(err, "a new account key for {} is in {} (mode 0600): it goes to every server of {}, and nowhere else", acme::host_name(&directory), acme::account_file(home, &holder.scope, &directory)?.display(), holder.name);
    }
    // The server waits after it wrote the record, before the authority looks: that time comes on top. Without a word about it here it is the
    // longest that a server has.
    let kept = || before.iter().filter_map(|one| one.dns_wait).max().unwrap_or(acme::DNS_WAIT_DEFAULT).min(acme::DNS_WAIT_MAX);
    let dns_wait = if way == Way::Dns { ask.dns.as_ref().map_or_else(kept, |dns| dns.wait) } else { 0 };
    let plan = Plan { dns: ask.dns.clone(), ..Plan::new(ask.host, &holder.scope, settings, &account, ask.renew, ask.wait_seconds + dns_wait)? };
    let _ = writeln!(out, "account of {} at {}: key {}", holder.name, acme::host_name(&plan.settings.directory), plan.thumbprint);
    Ok(plan)
}

/// `cert HOST --acme --root DIR`: the same, for a proxy that runs on this computer, in this state folder.
///
/// # Errors
///
/// The failures of [`agree`], [`prepare`] and [`install_local`]; a config failure (78) for settings of the site that cannot be read.
#[allow(clippy::too_many_arguments)]
pub fn run_local(home: &Home, proxy: &Store, ask: &Ask<'_>, connect: Connect<'_>, rng: &mut dyn Rng, sleep: &dyn Fn(u64), out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let site = proxy.site(ask.host)?;
    let before = if site.acme_file().is_file() { vec![Before { server: String::new(), settings: acme_site::Settings::load(&site)?, dns_wait: acme_dns::Config::load(&site).ok().map(|dns| dns.wait) }] } else { Vec::new() };
    // The words that cannot work are refused before the authority is asked for its terms.
    let (way, names) = way_and_names(ask, &before, &mut std::io::sink());
    acme_site::Settings { directory: String::new(), contact: None, terms: None, way, names }.check_names()?;
    let agreed = agree(ask, connect, rng, sleep, err)?;
    let plan = prepare(home, &acme::Holder::proxy("root"), ask, &before, agreed, rng, out, err)?;
    let host = ask.host;
    if install_local(proxy, &plan, ask.now)? {
        let _ = writeln!(out, "in place for {host}: the account key and the settings. The proxy asks {} for the certificate at its next pass (about {} seconds) and renews it by itself", acme::host_name(&plan.settings.directory), acme_serve::PASS_SECONDS);
    } else {
        let left = acme_site::held_of_site(&site, host, &crate::limits::Limits::default(), ask.now).map_or(0, |held| held.not_after.saturating_sub(ask.now) / acme_site::DAY);
        let _ = writeln!(out, "in place for {host} already: a certificate with these names, {left} days left. The proxy renews it by itself; --renew asks for a new one now");
    }
    let _ = writeln!(out, "Next: azproxy status --root {}   (the line cert note says what came of it)", proxy.base_root().display());
    Ok(exit::OK)
}

/// What `acme off` says about one server: `was` is whether the site was kept by ACME there, `certificate` the line of its status.
fn off_words(name: &str, host: &str, was: bool, certificate: &str) -> String {
    let now = if was { "is off ACME" } else { "was not kept by ACME" };
    let left = if certificate.is_empty() { String::new() } else { format!("; certificate {certificate}") };
    format!("{name}: {host} {now}{left}")
}

fn off_next(host: &str, flag: &str) -> String {
    format!("Next: azproxy cert {host} --acme {flag}   (to be renewed again; a certificate of your own goes to each server before this one ends: azproxy cert --proxy NAME --site {host} --cert FILE --key FILE)")
}

/// `acme off HOST --root DIR`: a proxy that runs on this computer.
///
/// # Errors
///
/// A failure (2) for a proxy that has no such site, an IO failure (74).
pub fn off_local(proxy: &Store, host: &str, now: u64, out: &mut dyn Write) -> Result<i32, Failure> {
    let site = proxy.site(host)?;
    if !site.root().is_dir() {
        return Err(Failure::new(exit::REFUSED, "unknown-site", format!("acme off: this proxy has no site {host}")));
    }
    let was = acme_site::leave(&site)?;
    let root = proxy.base_root().display().to_string();
    let certificate = acme_site::held_of_site(&site, host, &crate::limits::Limits::default(), now).map_or_else(|| "none: the self-signed pair answers".to_string(), |held| format!("serving until {}", crate::der::utc_text(held.not_after)));
    let _ = writeln!(out, "{}", off_words(&root, host, was, &certificate));
    let _ = writeln!(out, "{}", off_next(host, &format!("--root {root}")));
    Ok(exit::OK)
}

#[cfg(feature = "install")]
pub use remote::{bundle_of, keys_on, off_script, only_one_account, run_off, run_on, run_remote, script, Reply, Step};

#[cfg(feature = "install")]
mod remote {
    use azul_crypto::Rng;
    use azworkspace_core::ssh::{SshTransport, Target};

    use super::{agree, off_next, off_words, over_dns, prepare, unconfirmed, Ask, Before, Connect, Facts, Plan, Reported, Scope};
    use crate::{
        acme,
        acme_site::{self, Way},
        certs,
        home::{split_login, Home},
        limits::Limits,
        networks, orderer,
        random::hex_token,
        remote::{pick, site_fragment, trust_host, Remote, FILE_FUNCTIONS, SCRIPT_SECONDS},
        tls::Policy,
        unit::Instance,
    };
    use azdrive_cli::tools::exit::{self, Failure};
    use std::io::Write;

    /// What a script does on a server.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Step {
        /// Reads the settings that the server has for the site, before anything is decided. Nothing is written, and it works with a program of any
        /// version.
        Look,
        /// Asks the server whether it can answer the authority. Nothing is written, nothing is asked of the authority.
        Check,
        /// Puts the account key, its thumbprint and the settings in place, behind the file that holds the first try back.
        Arm,
        /// Takes the hold away, asks for the first try when the site has no certificate (or `renew` is set), waits until the server reports it.
        Go,
        /// Reads the certificate (the chain and its key) that the server holds for the site, so that this computer can put it on the other
        /// servers of the network. The text goes to this computer over ssh and nowhere else.
        Take,
    }

    /// The script of a step.
    ///
    /// The key and the settings arrive in the text itself (the standard input of `sh -s`, never an argument), inside here-documents whose
    /// end marker is a random word that is not in the text. The step [`Step::Go`] carries neither.
    ///
    /// # Errors
    ///
    /// A failure (1) when the random source does not answer, a usage failure (64) for a host that is no name.
    pub fn script(plan: &Plan, instance: &Instance, step: Step, rng: &mut dyn Rng) -> Result<String, Failure> {
        let key = plan.key_pem.as_str();
        let settings = plan.settings.to_text();
        let dns = plan.dns.as_ref().map(crate::acme_dns::Config::to_text);
        let marker = loop {
            let word = format!("AZPROXY_END_{}", hex_token(rng, 8)?.to_ascii_uppercase());
            if !key.contains(&word) && !settings.contains(&word) && !dns.as_ref().is_some_and(|dns| dns.contains(&word)) {
                break word;
            }
        };
        let tries = plan.wait_seconds / 2;
        let mut text = String::from(PRELUDE);
        match step {
            Step::Look => return plain_script(LOOK, &plan.host, instance),
            Step::Check => text.push_str(CHECK),
            Step::Arm => {
                text.push_str(CHECK);
                text.push_str(ARM);
            }
            Step::Go => text.push_str(GO),
            Step::Take => text.push_str(TAKE),
        }
        let orderer_lines = match &plan.orderer {
            Some(name) => format!("printf '%s\\n' '{name}' > \"$TMP/orderer\"\naz_put 0600 \"$ROOM/sites/$SITE/acme-orderer\" < \"$TMP/orderer\"\n"),
            None => "az_rm \"$ROOM/sites/$SITE/acme-orderer\"\n".to_string(),
        };
        let newline = |text: &str| if text.ends_with('\n') { "" } else { "\n" };
        // Whether the authority is asked: what the server compared, and here the token, which the check does not carry. The request is written
        // before the token and the settings: a command that ends in between has asked, and the next one does not take it for done.
        let site_dir = "$ROOM/sites/$SITE";
        // Another number of seconds to wait is no other token.
        let token = if dns.is_some() { format!("if [ \"$($AS sed '/^wait /d' \"{site_dir}/acme-dns.txt\" 2> /dev/null)\" != \"$(sed '/^wait /d' \"$TMP/dns\")\" ]; then ORDER=changed; fi\n") } else { String::new() };
        let ask_now = match &plan.orderer {
            None => format!(": > \"$TMP/empty\"\nif [ \"$ORDER\" != no ]; then az_put 0600 \"{site_dir}/state/acme-now\" < \"$TMP/empty\"; fi\n"),
            // A server that takes the certificate asks for none, whatever an earlier command left there.
            Some(_) => format!("az_rm \"{site_dir}/state/acme-now\" \"{site_dir}/state/acme-open\"\n"),
        };
        let order_lines = format!("{token}if [ \"$ORDER\" = changed ]; then az_rm \"{site_dir}/state/acme.txt\"; fi\n{ask_now}");
        let dns_file = "\"$ROOM/sites/$SITE/acme-dns.txt\"";
        let dns_lines = match (&dns, plan.settings.way) {
            (Some(dns), _) => format!("cat > \"$TMP/dns\" <<'{marker}'\n{}{marker}\n{order_lines}az_put 0600 {dns_file} < \"$TMP/dns\"\n", dns.as_str()),
            (None, Way::Dns) => order_lines,
            (None, Way::Http) => format!("{order_lines}az_rm {dns_file}\n"),
        };
        let has_dns = if dns.is_none() && plan.settings.way == Way::Dns { format!("if ! $AS test -f {dns_file}; then echo 'AZ-ERROR=no-dns-token' >&2; exit 47; fi\n") } else { String::new() };
        // The words of the person come last: no placeholder of this program is looked for in them. What writes the record is put between
        // two halves that were filled before, so that no other word can bring it to another place.
        let site = site_fragment(Some(&plan.host))?;
        let fill = |text: &str| text
            .replace("@ROOT@", &instance.root())
            .replace("@BIN@", &instance.binary())
            .replace("@PRIVILEGE@", &instance.privilege())
            .replace("@FUNCTIONS@", FILE_FUNCTIONS)
            .replace("@CONFIG@", &instance.config_flag())
            .replace("@SITE@", &site)
            .replace("@HASDNS@", &has_dns)
            .replace("@ORDERER@", &orderer_lines)
            .replace("@MARKER@", &marker)
            .replace("@RENEW@", if plan.renew { "1" } else { "0" })
            .replace("@TRIES@", &tries.to_string())
            .replace("@ACCOUNT@", plan.account.as_str())
            .replace("@KEY@", &format!("{key}{}", newline(key)))
            .replace("@SETTINGS@", &format!("{settings}{}", newline(&settings)));
        Ok(match text.split_once("@DNS@") {
            Some((before, after)) => format!("{}{dns_lines}{}", fill(before), fill(after)),
            None => fill(&text),
        })
    }

    const PRELUDE: &str = r##"set -eu
@PRIVILEGE@ROOT=@ROOT@
BIN=@BIN@
if [ ! -x "$BIN" ] || [ ! -d "$ROOT" ]; then echo 'AZ-ERROR=not-installed' >&2; exit 40; fi
@SITE@@FUNCTIONS@START=$(date +%s)
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
chmod 0700 "$TMP"
"##;

    const CHECK: &str = r##"@HASDNS@cat > "$TMP/key" <<'@MARKER@'
@KEY@@MARKER@
chmod 0600 "$TMP/key"
cat > "$TMP/settings" <<'@MARKER@'
@SETTINGS@@MARKER@
# The program follows the link to the folder of the network, so it runs as the user that can change this link, and reads files of its own.
OWN=$($AS mktemp -d)
trap '$AS rm -rf "$OWN"; rm -rf "$TMP"' EXIT
az_put 0600 "$OWN/key" < "$TMP/key"
az_put 0600 "$OWN/settings" < "$TMP/settings"
if ! $AS "$BIN" acme-check@CONFIG@ --root "$ROOT" --site "$SITE" --key-file "$OWN/key" --settings-file "$OWN/settings" > "$TMP/check" 2> "$TMP/why"; then echo "AZ-ERROR=$(head -c 400 "$TMP/why" | tr '\n' ' ')" >&2; exit 43; fi
cat "$TMP/check"
if command -v ss > /dev/null 2>&1; then
  P80=$($SUDO ss -H -ltnp 'sport = :80' 2> /dev/null | head -n 1) || P80=''
  case "$P80" in
    '') echo 'AZ-ACME-PORT80=free' ;;
    *'"azproxy"'*) echo 'AZ-ACME-PORT80=ours' ;;
    *) echo "AZ-ACME-PORT80=taken:$(printf '%s' "$P80" | sed -n 's/.*users:(("\([^"]*\)",pid=\([0-9]*\).*/\1 (pid \2)/p' | head -n 1)" ;;
  esac
else
  echo 'AZ-ACME-PORT80=unknown'
fi
"##;

    const ARM: &str = r##"az_dir "$ROOM/sites" "$ROOM/sites/$SITE" "$ROOM/sites/$SITE/state" "$ROOM/sites/$SITE/tls" "$ROOM/acme"
printf '%s\n' "$START" > "$TMP/hold"
az_put 0600 "$ROOM/sites/$SITE/state/acme-hold" < "$TMP/hold"
cat > "$TMP/account" <<'@MARKER@'
@ACCOUNT@
@MARKER@
ACCOUNT=$(cat "$TMP/account")
az_put 0600 "$ROOM/acme/$ACCOUNT.key" < "$TMP/key"
sed -n 's/^AZ-ACME-THUMBPRINT=//p' "$TMP/check" > "$TMP/thumb"
az_put 0600 "$ROOM/acme/$ACCOUNT.thumbprint" < "$TMP/thumb"
az_put 0600 "$ROOM/sites/$SITE/acme-account" < "$TMP/account"
ORDER=$(sed -n 's/^AZ-ACME-ORDER=//p' "$TMP/check")
if [ -z "$ORDER" ]; then
  if [ "$($AS cat "$ROOM/sites/$SITE/acme.txt" 2> /dev/null)" = "$(cat "$TMP/settings")" ]; then ORDER=no; else ORDER=changed; fi
fi
@DNS@az_put 0600 "$ROOM/sites/$SITE/acme.txt" < "$TMP/settings"
@ORDERER@az_stays
echo "AZ-SITE=$SITE"
echo 'AZ-STATE=armed'
"##;

    /// A file that is there and cannot be read ends the script (`set -e`): it is never taken for no file.
    const LOOK: &str = r##"$AS true
echo 'AZ-SETTINGS-BEGIN'
if $AS test -e "$ROOM/sites/$SITE/acme.txt"; then $AS cat "$ROOM/sites/$SITE/acme.txt"; fi
echo 'AZ-SETTINGS-END'
echo "AZ-DNS-WAIT=$($AS sed -n 's/^wait //p' "$ROOM/sites/$SITE/acme-dns.txt" 2> /dev/null | head -n 1)"
echo "AZ-SITE=$SITE"
"##;

    const TAKE: &str = r##"if ! $AS test -f "$ROOM/sites/$SITE/tls/bundle.pem"; then echo 'AZ-ERROR=no-certificate' >&2; exit 44; fi
echo 'AZ-BUNDLE-BEGIN'
$AS cat "$ROOM/sites/$SITE/tls/bundle.pem"
echo 'AZ-BUNDLE-END'
echo "AZ-SITE=$SITE"
"##;

    const GO: &str = r##"NEED=1
TRY=yes
open() { $AS test -f "$ROOM/sites/$SITE/state/acme-now" || $AS test -f "$ROOM/sites/$SITE/state/acme-open"; }
ACCOUNT=$($AS cat "$ROOM/sites/$SITE/acme-account")
order() { $AS "$BIN" acme-check@CONFIG@ --root "$ROOT" --site "$SITE" --key-file "$ROOM/acme/$ACCOUNT.key" --settings-file "$ROOM/sites/$SITE/acme.txt" 2> /dev/null | sed -n 's/^AZ-ACME-ORDER=//p' | head -n 1; }
# A program that compares also keeps a request until it is fulfilled; one of an earlier version takes it away before it asks.
KEEPS=$(order) || KEEPS=''
if [ @RENEW@ = 0 ] && $AS test -f "$ROOM/sites/$SITE/tls/bundle.pem" && ! open; then NEED=0; fi
if [ @RENEW@ = 1 ]; then
  : > "$TMP/empty"
  az_put 0600 "$ROOM/sites/$SITE/state/acme-now" < "$TMP/empty"
fi
az_rm "$ROOM/sites/$SITE/state/acme-hold"
if [ "$NEED" = 1 ]; then
  TRY=no
  for _ in $(seq 1 @TRIES@); do
    TRIED=$($AS sed -n 's/^tried //p' "$ROOM/sites/$SITE/state/acme.txt" 2> /dev/null | head -n 1) || TRIED=0
    case "$TRIED" in ''|*[!0-9]*) TRIED=0 ;; esac
    if [ "$TRIED" -ge "$START" ]; then TRY=yes; break; fi
    # An order that ran already when this command came has fulfilled it.
    if [ -n "$KEEPS" ] && ! open; then TRY=yes; break; fi
    # A limit of the authority that is still on is waited out by the server, for longer than this command waits.
    NEXT=$($AS sed -n '/^outcome limit$/,$s/^next //p' "$ROOM/sites/$SITE/state/acme.txt" 2> /dev/null | head -n 1) || NEXT=0
    case "$NEXT" in ''|*[!0-9]*) NEXT=0 ;; esac
    if [ "$NEXT" -gt "$(date +%s)" ]; then TRY=yes; break; fi
    sleep 2
  done
  sleep 3
fi
OUT=$($AS "$BIN" status@CONFIG@ --root "$ROOT" --site "$SITE" 2> /dev/null) || OUT=''
az_stays
echo "AZ-ACME-CERT=$(printf '%s\n' "$OUT" | sed -n 's/^certificate  *//p' | head -n 1)"
echo "AZ-ACME-NOTE=$(printf '%s\n' "$OUT" | sed -n 's/^cert note  *//p' | head -n 1)"
echo "AZ-ACME-DONE=$(order)"
echo "AZ-ACME-TRIED=$TRY"
echo "AZ-ACME-OUTCOME=$($AS sed -n 's/^outcome //p' "$ROOM/sites/$SITE/state/acme.txt" 2> /dev/null | head -n 1)"
echo "AZ-SITE=$SITE"
echo 'AZ-STATE=changed'
"##;

    /// Takes a site off ACME: the settings go first, so that a pass of the renewer that comes between finds a site that is not kept by it.
    const OFF: &str = r##"WAS=no
if $AS test -f "$ROOM/sites/$SITE/acme.txt"; then WAS=yes; fi
az_rm "$ROOM/sites/$SITE/acme.txt" "$ROOM/sites/$SITE/acme-dns.txt" "$ROOM/sites/$SITE/acme-account" "$ROOM/sites/$SITE/acme-orderer" "$ROOM/sites/$SITE/state/acme-now" "$ROOM/sites/$SITE/state/acme-open" "$ROOM/sites/$SITE/state/acme-hold" "$ROOM/sites/$SITE/state/acme.txt"
OUT=$($AS "$BIN" status@CONFIG@ --root "$ROOT" --site "$SITE" 2> /dev/null) || OUT=''
az_stays
echo "AZ-ACME-WAS=$WAS"
echo "AZ-ACME-CERT=$(printf '%s\n' "$OUT" | sed -n 's/^certificate  *//p' | head -n 1)"
echo "AZ-SITE=$SITE"
echo 'AZ-STATE=changed'
"##;

    /// A script about one site that carries nothing of this computer.
    fn plain_script(body: &str, host: &str, instance: &Instance) -> Result<String, Failure> {
        Ok(format!("{PRELUDE}{body}")
            .replace("@ROOT@", &instance.root())
            .replace("@BIN@", &instance.binary())
            .replace("@PRIVILEGE@", &instance.privilege())
            .replace("@FUNCTIONS@", FILE_FUNCTIONS)
            .replace("@CONFIG@", &instance.config_flag())
            .replace("@SITE@", &site_fragment(Some(host))?))
    }

    /// The script of `acme off HOST`.
    ///
    /// # Errors
    ///
    /// A failure for a host that is no name.
    pub fn off_script(host: &str, instance: &Instance) -> Result<String, Failure> {
        plain_script(OFF, host, instance)
    }

    /// The connection to the proxy `name`, whose host key is the one that was confirmed, and the instance it is.
    fn reach<'a>(ssh: &'a dyn SshTransport, home: &Home, name: &str) -> Result<(Remote<'a>, Instance), Failure> {
        let record = home.record(name)?;
        let (user, host) = split_login(&record.login)?;
        let target = Target { host: host.to_string(), port: record.ssh_port, user: user.to_string(), key_path: record.key.clone(), known_hosts: home.known_hosts() };
        let remote = Remote::new(ssh, target);
        remote.validate()?;
        let mut never = |_: &azworkspace_core::ssh::HostKey| false;
        trust_host(ssh, home, host, record.ssh_port, None, &mut never)?;
        let instance = record.server()?;
        Ok((remote, instance))
    }

    /// The accounts that `server` has in the network that it is in now, each with the thumbprint of its key.
    fn accounts_on(ssh: &dyn SshTransport, home: &Home, server: &str) -> Result<Vec<(acme::AccountName, String)>, Failure> {
        let unread = || Failure::new(exit::TRY_LATER, "answer-unread", format!("{server} did not say which ACME accounts it has"));
        let answer = crate::relay::remote::ask(ssh, home, server, &["acme", "accounts", "--json"], None)?;
        let one = |one: &serde_json::Value| -> Option<(acme::AccountName, String)> {
            let thumbprint = one["thumbprint"].as_str().filter(|word| crate::acme_change::is_thumbprint(word))?;
            Some((acme::AccountName::parse(one["name"].as_str()?).ok()?, thumbprint.to_string()))
        };
        answer["accounts"].as_array().ok_or_else(unread)?.iter().map(|account| one(account).ok_or_else(unread)).collect()
    }

    /// The thumbprints of the accounts of the network `scope` on `server`. `None` when it did not say them, and for a server that this computer has no login for.
    pub fn keys_on(ssh: &dyn SshTransport, home: &Home, server: &str, scope: &str) -> Option<Vec<String>> {
        let all = accounts_on(ssh, home, server).ok()?;
        Some(all.into_iter().filter(|(account, _)| account.network() == Some(scope)).map(|(_, key)| key).collect())
    }

    /// A network has one account at an authority. When this computer has no key of it, another computer of the owner may have made it. A second one would take the place
    /// of the first on every server, and nobody would end the first. So this is refused, unless the owner says with `--new-account` that the other computer is gone.
    ///
    /// # Errors
    ///
    /// (2, `account-elsewhere`) when a server has an account of it; (75) when a server does not answer, so that nobody knows.
    pub fn only_one_account(ssh: &dyn SshTransport, home: &Home, network: &str, directory: &str, is_new: bool, err: &mut dyn Write) -> Result<(), Failure> {
        let holder = holder_of(home, Scope::Network(network))?;
        if acme::account_file(home, &holder.scope, directory)?.exists() {
            return Ok(());
        }
        let account = acme::AccountName::of(&holder.scope, directory)?;
        for server in servers_of(home, Scope::Network(network))? {
            let has_it = match accounts_on(ssh, home, &server) {
                Ok(all) => all.iter().any(|(name, _)| *name == account),
                Err(_) if is_new => false,
                Err(failure) => return Err(Failure::new(exit::TRY_LATER, "account-not-known", format!("cert: whether another computer of yours made the ACME account of {network} is not known: {}. Nothing was changed. Next: the same command when {server} answers", failure.message))),
            };
            match (has_it, is_new) {
                (false, _) => {}
                (true, false) => {
                    return Err(Failure::new(
                        exit::REFUSED,
                        "account-elsewhere",
                        format!("cert: another computer of yours made the ACME account of {network}, and this one does not have its key. Nothing was changed. Run this command on that computer. When that computer is gone: the same command here with --new-account"),
                    ));
                }
                (true, true) => {
                    // drop: a reader that went away ends no command that is under way
                    let _ = writeln!(err, "azproxy: {network} gets an ACME account of this computer. The old one is not ended, because its key is on another computer of yours: a server that was taken out before can order certificates for your websites with it until the authority forgets the proofs (30 days at Let's Encrypt). To end it at once, on that computer: azproxy acme new-account --network {network}");
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    fn holder_of(home: &Home, scope: Scope<'_>) -> Result<crate::acme::Holder, Failure> {
        match scope {
            Scope::Network(network) => crate::serverlist::origin_of(home, network).map(|origin| crate::acme::Holder::network(network, &origin)),
            Scope::Proxy(name) => Ok(crate::acme::Holder::proxy(name)),
        }
    }

    fn servers_of(home: &Home, scope: Scope<'_>) -> Result<Vec<String>, Failure> {
        match scope {
            Scope::Network(network) => Ok(networks::members_of(home, network)?.members),
            Scope::Proxy(name) => home.record(name).map(|_| vec![name.to_string()]),
        }
    }

    /// `acme off HOST`: on every server of the network, or on one. A server that does not answer keeps the site on ACME and is named;
    /// the others are done.
    ///
    /// # Errors
    ///
    /// A failure for an unknown network or proxy (2), or a host that is no name (64); a server that failed is in the exit status.
    pub fn run_off(ssh: &dyn SshTransport, home: &Home, scope: Scope<'_>, host: &str, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
        let mut status = exit::OK;
        for name in servers_of(home, scope)? {
            let done = reach(ssh, home, &name).and_then(|(remote, instance)| remote.run_ok(&off_script(host, &instance)?, SCRIPT_SECONDS, "acme off"));
            match done {
                Ok(output) => {
                    let was = pick(&output, "AZ-ACME-WAS").is_some_and(|word| word == "yes");
                    let _ = writeln!(out, "{}", off_words(&name, host, was, &Reported::read(&output.stdout).certificate));
                }
                Err(failure) => {
                    let _ = writeln!(err, "azproxy: {name}: {host} is still on ACME: {}", failure.message);
                    if status == exit::OK {
                        status = failure.exit;
                    }
                }
            }
        }
        if status == exit::OK {
            let _ = writeln!(out, "{}", off_next(host, &scope.flag()));
        } else {
            let _ = writeln!(out, "Next: azproxy acme off {host} {}   (again, for the servers that did not answer)", scope.flag());
        }
        Ok(status)
    }

    /// What a server answered.
    pub struct Reply {
        /// The facts of [`Step::Check`] and [`Step::Arm`].
        pub facts: Option<Facts>,
        /// The report of [`Step::Go`].
        pub result: Option<Reported>,
        /// The certificate and its key that [`Step::Take`] read.
        pub bundle: Option<Vec<u8>>,
    }

    /// The text between the lines `AZ-BUNDLE-BEGIN` and `AZ-BUNDLE-END` of the answer of [`Step::Take`], at most `cap` bytes; `None` for
    /// an answer that has no such text.
    #[must_use]
    pub fn bundle_of(stdout: &str, cap: usize) -> Option<Vec<u8>> {
        between(stdout, "AZ-BUNDLE-BEGIN", "AZ-BUNDLE-END", cap).filter(|text| !text.is_empty()).map(String::into_bytes)
    }

    /// The lines between the lines `begin` and `end`, at most `cap` bytes; `None` for an answer without the two.
    fn between(stdout: &str, begin: &str, end: &str, cap: usize) -> Option<String> {
        let mut lines = stdout.lines().skip_while(|line| *line != begin).skip(1);
        let mut text = String::new();
        loop {
            let line = lines.next()?;
            if line == end {
                return Some(text);
            }
            text.push_str(line);
            text.push('\n');
            if text.len() > cap {
                return None;
            }
        }
    }

    /// The settings that a server has for the site: `None` when the site is not kept by ACME there.
    fn settings_on(ssh: &dyn SshTransport, home: &Home, name: &str, host: &str) -> Result<Option<Before>, Failure> {
        let (remote, instance) = reach(ssh, home, name)?;
        let output = remote.run_ok(&plain_script(LOOK, host, &instance)?, SCRIPT_SECONDS, "certificate authority")?;
        let text = between(&output.stdout, "AZ-SETTINGS-BEGIN", "AZ-SETTINGS-END", crate::strict::MAX_BYTES).ok_or_else(|| Failure::new(exit::FAILED, "script", "the answer of the server has no settings in it"))?;
        if text.is_empty() {
            return Ok(None);
        }
        let dns_wait = pick(&output, "AZ-DNS-WAIT").and_then(|seconds| seconds.parse().ok());
        acme_site::Settings::parse(&text).map(|settings| Some(Before { server: name.to_string(), settings, dns_wait })).map_err(|failure| Failure::new(failure.exit, "acme-settings", format!("the settings it has for {host} cannot be read, so they are not replaced: {} (azproxy acme off {host} takes them away)", failure.message)))
    }

    /// The failure of a command that stops before anything was changed: a line for each server that is in the way.
    fn not_ready(problems: &[String], count: usize, err: &mut dyn Write) -> Failure {
        for problem in problems {
            let _ = writeln!(err, "azproxy: {problem}");
        }
        // The last line of the error output is all that a window has room for: with one problem it is the problem.
        let what = match problems {
            [one] => one.clone(),
            _ => "Fix what is said above and run the command again".to_string(),
        };
        Failure::new(exit::REFUSED, "acme-not-ready", format!("cert: {} of {count} server{} cannot take the request; nothing was changed on any of them. {what}", problems.len(), if count == 1 { "" } else { "s" }))
    }

    /// What a server said about the check, for a server whose program does not know what this command asks of it.
    fn older(said: &str) -> &'static str {
        if said.contains("the challenge is http-01") || said.contains("is one this program does not know") {
            ". The program on this server is older than this command: update it first (azproxy update)"
        } else {
            ""
        }
    }

    /// Runs one step on the proxy `name`.
    ///
    /// # Errors
    ///
    /// A failure for an unknown proxy (2), a connection that does not work, a host key that is not the one that was confirmed (77), a
    /// proxy that is not installed, or an answer that has no facts.
    #[allow(clippy::too_many_arguments)]
    pub fn run_on(ssh: &dyn SshTransport, home: &Home, name: &str, plan: &Plan, step: Step, rng: &mut dyn Rng, err: &mut dyn Write) -> Result<Reply, Failure> {
        let (remote, instance) = reach(ssh, home, name)?;
        // These two carry the key of the account.
        let has_key = match step {
            Step::Check | Step::Arm => true,
            Step::Look | Step::Go | Step::Take => false,
        };
        if let Some(network) = plan.network.as_ref().filter(|_| has_key) {
            crate::serverlist::bring_newest(ssh, home, network, name)?;
        }
        let text = script(plan, &instance, step, rng)?;
        let words = match step {
            Step::Check if plan.settings.way == Way::Dns => "is HTTPS on?",
            Step::Check => "can it answer the authority on port 80?",
            Step::Arm => "putting the account key and the settings in place",
            Step::Go => "asking for the certificate and waiting for the report",
            Step::Take => "reading the certificate that it got",
            Step::Look => "reading what it has",
        };
        let _ = writeln!(err, "{name}: {words}");
        let wait = if step == Step::Go { plan.wait_seconds } else { 0 };
        let output = remote.run_ok(&text, SCRIPT_SECONDS + wait, "certificate authority")?;
        let facts = if matches!(step, Step::Go | Step::Take | Step::Look) {
            None
        } else {
            Some(Facts::read(&output.stdout).ok_or_else(|| Failure::new(exit::FAILED, "script", format!("{name}: the server's answer has no facts about port 80")))?)
        };
        let bundle = if step == Step::Take { bundle_of(&output.stdout, certs::bundle_cap(&Limits::default())) } else { None };
        Ok(Reply { facts, result: (step == Step::Go).then(|| Reported::read(&output.stdout)), bundle })
    }

    /// `cert HOST --acme` for the servers of a network or one server: the terms and the account key ([`prepare`]), the check of every
    /// server (it stops here, with one sentence for each server that cannot answer the authority, before anything is written), the
    /// account key and the settings on every server (the servers answer the authority from this moment, none asks yet), and then each
    /// server is let go and its first try is waited for.
    ///
    /// # Errors
    ///
    /// The failures of [`prepare`]; a refusal (2, `acme-not-ready`) when a server cannot answer the authority; a failure (1) when a
    /// server's first try failed (it tries again by itself, with the authority's words in the status).
    #[allow(clippy::too_many_arguments)]
    pub fn run_remote(ssh: &dyn SshTransport, home: &Home, scope: Scope<'_>, ask: &Ask<'_>, connect: Connect<'_>, rng: &mut dyn Rng, sleep: &dyn Fn(u64), out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
        let names = servers_of(home, scope)?;
        // Before anybody is asked: without the list of the network nobody can say whose account it is.
        let holder = holder_of(home, scope)?;
        let agreed = agree(ask, connect, rng, sleep, err)?;
        let count = names.len();
        let _ = writeln!(err, "reading what {count} server{} {} for {}", if count == 1 { "" } else { "s" }, if count == 1 { "has" } else { "have" }, ask.host);
        let (mut before, mut problems) = (Vec::new(), Vec::new());
        for name in &names {
            match settings_on(ssh, home, name, ask.host) {
                Ok(settings) => before.extend(settings),
                Err(failure) => problems.push(format!("{name}: {}", failure.message)),
            }
        }
        if !problems.is_empty() {
            return Err(not_ready(&problems, count, err));
        }
        if let Some(failure) = unconfirmed(ask, &before, count, &scope.flag()) {
            return Err(failure);
        }
        let network = match scope {
            Scope::Network(network) => Some(network.to_string()),
            Scope::Proxy(_) => None,
        };
        if let Some(network) = &network {
            only_one_account(ssh, home, network, &agreed.directory, ask.new_account, err)?;
        }
        let plan = Plan { network, ..prepare(home, &holder, ask, &before, agreed, rng, out, err)? };
        let ordering: Option<String> = if count > 1 { orderer::orderer(&names, &plan.host).map(str::to_string) } else { None };
        let steps = if ordering.is_some() { 4 } else { 3 };
        let way = plan.settings.way;
        let looks = if way == Way::Dns { "HTTPS on" } else { "HTTPS on, the redirect on port 80, port 80 ours" };
        let _ = writeln!(err, "[1/{steps}] checking {count} server{}: {looks}", if count == 1 { "" } else { "s" });
        for name in &names {
            match run_on(ssh, home, name, &plan, Step::Check, rng, err) {
                Ok(Reply { facts: Some(facts), .. }) => match facts.problem(name, way) {
                    Some(problem) => problems.push(problem),
                    None if facts.thumbprint != plan.thumbprint => problems.push(format!("{name}: the server made another thumbprint of the account key than this computer did: this program on the server is not the same version. Install it again: azproxy install --server {name}")),
                    None => {
                        let _ = writeln!(out, "{name}: {}", if way == Way::Dns { "writes the DNS record itself" } else { "can answer the authority on port 80" });
                    }
                },
                Ok(_) => problems.push(format!("{name}: the server's answer has no facts")),
                // One server that was broken into could say it: the token of the zone must not go to it for that.
                Err(failure) if failure.code == "no-dns-token" => problems.push(format!("{name}: {}. That {} is proven over DNS is the word of {}: when you never set that up, give no token and look at that server first", failure.message, plan.host, over_dns(&before))),
                Err(failure) => problems.push(format!("{name}: {}{}", failure.message, older(&failure.message))),
            }
        }
        if !problems.is_empty() {
            return Err(not_ready(&problems, count, err));
        }
        let _ = writeln!(err, "[2/{steps}] putting the account key{} and the settings on {count} server{}", if plan.dns.is_some() { ", what writes the DNS record" } else { "" }, if count == 1 { "" } else { "s" });
        for (done, name) in names.iter().enumerate() {
            let own = match &ordering {
                Some(first) if first != name => plan.taking_from(first)?,
                _ => plan.clone(),
            };
            run_on(ssh, home, name, &own, Step::Arm, rng, err).map_err(|failure| {
                Failure::new(
                    failure.exit,
                    "acme-arm",
                    format!("cert: {name}: {}{}. Run the command again: the servers that have the settings keep them", failure.message, if done == 0 { String::new() } else { format!(" ({done} server{} before it ha{} them)", if done == 1 { "" } else { "s" }, if done == 1 { "s" } else { "ve" }) })
                )
            })?;
        }
        let mut tally = Tally::default();
        if let Some(first) = &ordering {
            let _ = writeln!(err, "[3/4] {first} orders the certificate of {} for the {count} servers; asking for it, up to {} seconds", plan.host, plan.wait_seconds);
            let ordered = tally.report(first, run_on(ssh, home, first, &plan, Step::Go, rng, err), out, err);
            // A server of an earlier version that waits for the weekly limit is good and has no certificate.
            let (has_certificate, counted) = match &ordered {
                Some(reported) => (reported.done.unwrap_or(reported.outcome == "issued" || reported.certificate.starts_with("serving")), !reported.good()),
                None => (false, true),
            };
            let others: Vec<&String> = names.iter().filter(|name| *name != first).collect();
            if has_certificate {
                let _ = writeln!(err, "[4/4] putting the certificate of {first} on the other {} server{}", others.len(), if others.len() == 1 { "" } else { "s" });
                match take_from(ssh, home, first, &plan, ask.now, rng, err) {
                    Ok((bundle, loaded)) => {
                        for name in others {
                            let result = plan.taking_from(first).and_then(|taking| {
                                certs::cert_remote(ssh, home, name, Some(&plan.host), &bundle, &loaded, ask.now, rng, &mut std::io::sink(), &mut std::io::sink())?;
                                run_on(ssh, home, name, &taking, Step::Go, rng, &mut std::io::sink())
                            });
                            tally.report(name, result, out, err);
                        }
                    }
                    Err(failure) => {
                        tally.failed(failure.exit, format!("{first}: {}", failure.message));
                        tally.bad += others.len() - 1;
                    }
                }
            } else {
                let _ = writeln!(err, "[4/4] {first} does not have it yet, so there is none to put on the other {} server{}: run this command again when it has (one that has no certificate at all asks for itself when the hold has run out)", others.len(), if others.len() == 1 { "" } else { "s" });
                tally.bad += others.len() + usize::from(!counted);
            }
        } else {
            let _ = writeln!(err, "[3/3] every server has the settings now; asking for the certificates, up to {} seconds for each", plan.wait_seconds);
            for name in &names {
                tally.report(name, run_on(ssh, home, name, &plan, Step::Go, rng, err), out, err);
            }
        }
        if count > 1 {
            let _ = writeln!(out, "{}: {} of {count} servers have their certificate{}", scope.name(), count - tally.bad, if tally.bad == 0 { String::new() } else { "; the others try again by themselves (the line cert note of their status says when)".to_string() });
        } else if tally.bad > 0 {
            let _ = writeln!(out, "the server tries again by itself (the line cert note of its status says when)");
        }
        if !plan.settings.names.is_empty() {
            let _ = writeln!(out, "the names of the certificate: {}", crate::acme::names_of(&plan.host, &plan.settings.names)?.join(", "));
        }
        let _ = writeln!(out, "Next: azproxy status {}", scope.flag());
        // The reason of the exit status is the last line of the error output: what a window shows of this command.
        if let Some(trouble) = &tally.trouble {
            let _ = writeln!(err, "azproxy: {trouble}");
        }
        Ok(tally.status)
    }

    /// What the servers of a run came to: how many are not good, and the status and the words of the first of them.
    #[derive(Default)]
    struct Tally {
        bad: usize,
        status: i32,
        trouble: Option<String>,
    }

    impl Tally {
        fn failed(&mut self, status: i32, words: String) {
            self.bad += 1;
            if self.status == exit::OK {
                self.status = status;
            }
            self.trouble.get_or_insert(words);
        }

        /// What one server reported, in words for the person.
        fn report(&mut self, name: &str, result: Result<Reply, Failure>, out: &mut dyn Write, err: &mut dyn Write) -> Option<Reported> {
            match result {
                Ok(Reply { result: Some(reported), .. }) => {
                    let words = reported.words(name);
                    let _ = writeln!(out, "{words}");
                    if !reported.good() {
                        self.failed(reported.status(), words);
                    }
                    Some(reported)
                }
                Ok(_) => {
                    self.failed(exit::FAILED, format!("{name}: no report"));
                    None
                }
                Err(failure) => {
                    let _ = writeln!(err, "azproxy: {name}: {}", failure.message);
                    self.failed(failure.exit, format!("{name}: {}", failure.message));
                    None
                }
            }
        }
    }

    /// The certificate that the server `first` holds for the host of `plan`, read over ssh and looked at here (it must serve the host at
    /// `now`), so that it can go to the other servers.
    fn take_from(ssh: &dyn SshTransport, home: &Home, first: &str, plan: &Plan, now: u64, rng: &mut dyn Rng, err: &mut dyn Write) -> Result<(Vec<u8>, crate::tls::Loaded), Failure> {
        let reply = run_on(ssh, home, first, plan, Step::Take, rng, err)?;
        let bundle = reply.bundle.ok_or_else(|| Failure::new(exit::FAILED, "script", "the answer of the server has no certificate in it"))?;
        let loaded = certs::check(&bundle, &Limits::default(), Policy::Hybrid, now, Some(&plan.host)).map_err(|failure| Failure::new(failure.exit, "acme-bundle", format!("the certificate it holds does not serve {}: {}", plan.host, failure.message)))?;
        // A certificate that is not the one that was asked for (a file made by hand, one without the new names) stays where it is.
        let names = crate::acme::names_of(&plan.host, &plan.settings.names)?;
        if loaded.facts.self_issued || names.iter().any(|name| !loaded.facts.names.contains(name)) {
            return Err(Failure::new(exit::FAILED, "acme-bundle", format!("the certificate it holds is not one of the authority for {}: the other servers keep what they have", names.join(", "))));
        }
        Ok((bundle, loaded))
    }
}

#[cfg(test)]
#[path = "acme_owner_test.rs"]
mod tests;

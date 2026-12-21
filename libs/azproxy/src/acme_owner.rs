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
//! folder of the server that only the service user can read: `<state>/acme/account.key`, mode 0600, owner the service user, folder 0700.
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
//! port 80. This computer keeps no copy of the token. What it keeps is `<home>/acme/site-SCOPE-HOST.txt`: the settings of the last
//! run (the proof and the names, no secret), so that the command that is run again without those flags asks for the same certificate.
//!
//! `azproxy acme off HOST` ([`run_off`]) takes a site off ACME on every server; the certificate in place serves until it ends.
//!
//! Which servers get the key: the ones the command is given (a network, or one proxy). A server that is taken out of a network still holds
//! the key; `azproxy remove --uninstall` deletes it with the folder, and a person who removes a server without that makes a new account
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
    acme_site::{self, Way},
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
}

impl Plan {
    /// # Errors
    ///
    /// A usage failure (64) for a host that is no name for a certificate.
    pub fn new(host: &str, settings: acme_site::Settings, account: &Es256Key, renew: bool, wait_seconds: u64) -> Result<Plan, Failure> {
        if !acme::valid_name(host) {
            return Err(Failure::usage(format!("{host:?} is not a host name for a certificate: lower case letters, digits, - and . with at least one dot")));
        }
        Ok(Plan { host: host.to_string(), settings, key_pem: acme::key_pem(account), thumbprint: acme::thumbprint(account), renew, wait_seconds, orderer: None, dns: None })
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
}

impl Reported {
    /// Reads the lines `AZ-ACME-OUTCOME`, `AZ-ACME-CERT` and `AZ-ACME-NOTE` of a script's answer (a line of at most 900 characters).
    #[must_use]
    pub fn read(stdout: &str) -> Reported {
        let line = |name: &str| stdout.lines().find_map(|line| line.strip_prefix(name).and_then(|rest| rest.strip_prefix('='))).map(|text| text.chars().filter(|c| !c.is_control()).take(900).collect::<String>()).unwrap_or_default();
        Reported { outcome: line("AZ-ACME-OUTCOME"), certificate: line("AZ-ACME-CERT"), note: line("AZ-ACME-NOTE") }
    }

    /// The words of one server for the person.
    #[must_use]
    pub fn words(&self, name: &str) -> String {
        match self.outcome.as_str() {
            "issued" => format!("{name}: {}", if self.note.is_empty() { &self.certificate } else { &self.note }),
            "limit" | "failed" => format!("{name}: {}", self.note),
            _ if self.certificate.starts_with("serving") => format!("{name}: {}", if self.note.is_empty() { &self.certificate } else { &self.note }),
            _ => format!("{name}: no try yet in the time that was waited; the server tries within seconds of its next pass. See: azproxy status --proxy {name}"),
        }
    }

    /// Whether the server has a certificate from its first try, or had one before and was not asked to try, or has asked and waits for a
    /// limit, which is not a failure. A try that failed is not good, whatever the server serves.
    #[must_use]
    pub fn good(&self) -> bool {
        match self.outcome.as_str() {
            "issued" | "limit" => true,
            "failed" => false,
            _ => self.certificate.starts_with("serving"),
        }
    }
}

/// The files of a server of this computer (`--root`): what a script does on a server, done here as the user the proxy runs as. Nothing
/// is checked of port 80.
///
/// # Errors
///
/// An IO failure (74).
pub fn install_local(proxy: &Store, plan: &Plan) -> Result<(), Failure> {
    let missing = acme_site::unanswered(proxy, &plan.settings);
    if !missing.is_empty() {
        return Err(no_site_for(&missing));
    }
    perm::make_private_dir(proxy.root())?;
    let site = proxy.ensure_site(&plan.host)?;
    match (&plan.dns, plan.settings.way) {
        (Some(dns), _) => dns.save(&site)?,
        (None, Way::Dns) => acme_dns::Config::load(&site).map(|_| ())?,
        (None, Way::Http) => {
            let _ = std::fs::remove_file(acme_dns::file(&site));
        }
    }
    perm::make_private_dir(&proxy.acme_dir())?;
    perm::write_file(&proxy.acme_account_file(), plan.key_pem.as_bytes(), 0o600, true)?;
    perm::write_file(&proxy.acme_thumbprint_file(), format!("{}\n", plan.thumbprint).as_bytes(), 0o600, true)?;
    perm::write_file(&site.acme_file(), plan.settings.to_text().as_bytes(), 0o600, true)?;
    if plan.renew {
        perm::write_file(&site.acme_now_file(), b"", 0o600, true)?;
    }
    Ok(())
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
    /// The name of the network or of the proxy: it names the account key.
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

/// The file of the settings of the last run for a host of `scope` on this computer: the proof and the names, no secret.
fn settings_file(home: &Home, scope: &str, host: &str) -> std::path::PathBuf {
    acme::acme_dir(home).join(format!("site-{scope}-{host}.txt"))
}

/// The settings of the last run for `host` on the servers of `scope`, from this computer; `None` when there was none (or the file is
/// damaged: the run then says everything anew).
#[must_use]
pub fn remembered(home: &Home, scope: &str, host: &str) -> Option<acme_site::Settings> {
    acme_site::Settings::parse(&Store::read_text(&settings_file(home, scope, host)).ok()?).ok()
}

/// Keeps the settings of a run, or forgets them.
#[cfg(feature = "install")]
fn remember(home: &Home, scope: &str, host: &str, settings: Option<&acme_site::Settings>) -> Result<(), Failure> {
    let path = settings_file(home, scope, host);
    match settings {
        Some(settings) => {
            perm::make_private_dir(&acme::acme_dir(home))?;
            perm::write_file(&path, settings.to_text().as_bytes(), 0o600, true)
        }
        None => {
            let _ = std::fs::remove_file(path);
            Ok(())
        }
    }
}

/// The proof and the further names of a request: what the person said, and what was said the last time (`before`) for what was not. A
/// line for each thing that is taken over.
fn way_and_names(ask: &Ask<'_>, before: Option<&acme_site::Settings>, err: &mut dyn Write) -> (Way, Vec<String>) {
    let mut names: Vec<String> = Vec::new();
    for name in &ask.names {
        if name != ask.host && !names.contains(name) {
            names.push(name.clone());
        }
    }
    let host = ask.host;
    let mut kept = Vec::new();
    if let Some(before) = before.filter(|before| names.is_empty() && !before.names.is_empty()) {
        names.clone_from(&before.names);
        kept.push(format!("the names {}", names.join(", ")));
    }
    let way = match (&ask.dns, before) {
        (Some(_), _) => Way::Dns,
        (None, Some(before)) if before.way == Way::Dns => {
            kept.push("the proof over DNS with the token that the servers have".to_string());
            Way::Dns
        }
        _ => Way::Http,
    };
    if !kept.is_empty() {
        let _ = writeln!(err, "{host}: as before, {} (azproxy acme off {host} starts afresh)", kept.join(" and "));
    }
    (way, names)
}

/// The settings and the account key for a request, before anything is put on a server: the terms of the authority are read and must be
/// accepted, and the account key of `scope` (a network or a proxy) is made when there is none. `before` are the settings of the last run.
///
/// # Errors
///
/// A usage failure (64) for words that cannot be used; a refusal (2, `terms-not-accepted`) for terms that were not accepted; the failures
/// of the question for the directory; an IO failure (74).
#[allow(clippy::too_many_arguments)]
pub fn prepare(home: &Home, scope: &str, ask: &Ask<'_>, before: Option<&acme_site::Settings>, connect: Connect<'_>, rng: &mut dyn Rng, sleep: &dyn Fn(u64), out: &mut dyn Write, err: &mut dyn Write) -> Result<Plan, Failure> {
    let directory = directory_of(ask.directory, ask.staging)?;
    if ask.staging {
        say_staging(err);
    }
    if ask.wait_seconds == 0 || ask.wait_seconds > WAIT_MAX {
        return Err(Failure::usage(format!("cert: --wait is from 1 to {WAIT_MAX} seconds")));
    }
    let (way, names) = way_and_names(ask, before, err);
    acme::names_of(ask.host, &names)?;
    let mut settings = acme_site::Settings { directory: directory.clone(), contact: ask.email.map(str::to_string), terms: None, way, names };
    settings.check_names()?;
    settings.terms = check_terms(connect, &directory, ask.email, ask.accept_terms, rng, sleep, err)?;
    let (account, created) = acme::account_key(home, scope, &directory, rng, ask.new_account)?;
    if created {
        let _ = writeln!(err, "a new account key for {} is in {} (mode 0600): it goes to every server of {scope}, and nowhere else", acme::host_name(&directory), acme::account_file(home, scope, &directory)?.display());
    }
    // The server waits after it wrote the record, before the authority looks: that time comes on top.
    let dns_wait = if way == Way::Dns { ask.dns.as_ref().map_or(acme::DNS_WAIT_DEFAULT, |dns| dns.wait) } else { 0 };
    let plan = Plan { dns: ask.dns.clone(), ..Plan::new(ask.host, settings, &account, ask.renew, ask.wait_seconds + dns_wait)? };
    let _ = writeln!(out, "account of {scope} at {}: key {}", acme::host_name(&plan.settings.directory), plan.thumbprint);
    Ok(plan)
}

/// `cert HOST --acme --root DIR`: the same, for a proxy that runs on this computer, in this state folder.
///
/// # Errors
///
/// The failures of [`prepare`] and [`install_local`].
#[allow(clippy::too_many_arguments)]
pub fn run_local(home: &Home, proxy: &Store, ask: &Ask<'_>, connect: Connect<'_>, rng: &mut dyn Rng, sleep: &dyn Fn(u64), out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let before = proxy.site(ask.host).ok().and_then(|site| acme_site::Settings::load(&site).ok());
    let plan = prepare(home, "root", ask, before.as_ref(), connect, rng, sleep, out, err)?;
    install_local(proxy, &plan)?;
    let _ = writeln!(out, "in place for {}: the account key and the settings. The proxy asks {} for the certificate at its next pass (about {} seconds) and renews it by itself", ask.host, acme::host_name(&plan.settings.directory), acme_serve::PASS_SECONDS);
    let _ = writeln!(out, "Next: azproxy status --root {}   (the line cert note says what came of it)", proxy.root().display());
    Ok(exit::OK)
}

/// What `acme off` says about one server: `was` is whether the site was kept by ACME there, `certificate` the line of its status.
fn off_words(name: &str, host: &str, was: bool, certificate: &str) -> String {
    let now = if was { "is off ACME" } else { "was not kept by ACME" };
    let left = if certificate.is_empty() { String::new() } else { format!("; certificate {certificate}") };
    format!("{name}: {host} {now}{left}")
}

fn off_next(host: &str, flag: &str) -> String {
    format!("Next: azproxy cert {flag} --site {host} --cert FILE --key FILE   (before the certificate in place ends, or azproxy cert {host} --acme {flag} to be renewed again)")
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
    let root = proxy.root().display().to_string();
    let certificate = acme_site::held_of_site(&site, host, &crate::limits::Limits::default(), now).map_or_else(|| "none: the self-signed pair answers".to_string(), |held| format!("serving until {}", crate::der::utc_text(held.not_after)));
    let _ = writeln!(out, "{}", off_words(&root, host, was, &certificate));
    let _ = writeln!(out, "{}", off_next(host, &format!("--root {root}")));
    Ok(exit::OK)
}

#[cfg(feature = "install")]
pub use remote::{bundle_of, run_off, run_on, run_remote, script, Reply, Step};

#[cfg(feature = "install")]
mod remote {
    use azul_crypto::Rng;
    use azworkspace_core::ssh::{SshTransport, Target};

    use super::{off_next, off_words, prepare, remember, remembered, Ask, Connect, Facts, Plan, Reported, Scope};
    use crate::{
        acme_site::Way,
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
            Step::Check => text.push_str(CHECK),
            Step::Arm => {
                text.push_str(CHECK);
                text.push_str(ARM);
            }
            Step::Go => text.push_str(GO),
            Step::Take => text.push_str(TAKE),
        }
        let orderer_lines = match &plan.orderer {
            Some(name) => format!("printf '%s\\n' '{name}' > \"$TMP/orderer\"\naz_put 0600 \"$ROOT/sites/$SITE/acme-orderer\" < \"$TMP/orderer\"\n"),
            None => "az_rm \"$ROOT/sites/$SITE/acme-orderer\"\n".to_string(),
        };
        let newline = |text: &str| if text.ends_with('\n') { "" } else { "\n" };
        let dns_file = "\"$ROOT/sites/$SITE/acme-dns.txt\"";
        let dns_lines = match (&dns, plan.settings.way) {
            (Some(dns), _) => format!("cat > \"$TMP/dns\" <<'{marker}'\n{}{marker}\naz_put 0600 {dns_file} < \"$TMP/dns\"\n", dns.as_str()),
            (None, Way::Dns) => String::new(),
            (None, Way::Http) => format!("az_rm {dns_file}\n"),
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
if ! $SUDO "$BIN" acme-check@CONFIG@ --root "$ROOT" --site "$SITE" --key-file "$TMP/key" --settings-file "$TMP/settings" > "$TMP/check" 2> "$TMP/why"; then echo "AZ-ERROR=$(head -c 400 "$TMP/why" | tr '\n' ' ')" >&2; exit 43; fi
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

    const ARM: &str = r##"az_dir "$ROOT/sites" "$ROOT/sites/$SITE" "$ROOT/sites/$SITE/state" "$ROOT/sites/$SITE/tls" "$ROOT/acme"
printf '%s\n' "$START" > "$TMP/hold"
az_put 0600 "$ROOT/sites/$SITE/state/acme-hold" < "$TMP/hold"
az_put 0600 "$ROOT/acme/account.key" < "$TMP/key"
sed -n 's/^AZ-ACME-THUMBPRINT=//p' "$TMP/check" > "$TMP/thumb"
az_put 0600 "$ROOT/acme/account.thumbprint" < "$TMP/thumb"
@DNS@az_put 0600 "$ROOT/sites/$SITE/acme.txt" < "$TMP/settings"
@ORDERER@echo "AZ-SITE=$SITE"
echo 'AZ-STATE=armed'
"##;

    const TAKE: &str = r##"if ! $AS test -f "$ROOT/sites/$SITE/tls/bundle.pem"; then echo 'AZ-ERROR=no-certificate' >&2; exit 44; fi
echo 'AZ-BUNDLE-BEGIN'
$AS cat "$ROOT/sites/$SITE/tls/bundle.pem"
echo 'AZ-BUNDLE-END'
echo "AZ-SITE=$SITE"
"##;

    const GO: &str = r##"NEED=1
if [ @RENEW@ = 0 ] && [ -f "$ROOT/sites/$SITE/tls/bundle.pem" ]; then NEED=0; fi
if [ @RENEW@ = 1 ]; then
  : > "$TMP/empty"
  az_put 0600 "$ROOT/sites/$SITE/state/acme-now" < "$TMP/empty"
fi
az_rm "$ROOT/sites/$SITE/state/acme-hold"
if [ "$NEED" = 1 ]; then
  for _ in $(seq 1 @TRIES@); do
    TRIED=$($AS sed -n 's/^tried //p' "$ROOT/sites/$SITE/state/acme.txt" 2> /dev/null | head -n 1) || TRIED=0
    case "$TRIED" in ''|*[!0-9]*) TRIED=0 ;; esac
    if [ "$TRIED" -ge "$START" ]; then break; fi
    sleep 2
  done
  sleep 3
fi
OUT=$($AS "$BIN" status@CONFIG@ --root "$ROOT" --site "$SITE" 2> /dev/null) || OUT=''
echo "AZ-ACME-CERT=$(printf '%s\n' "$OUT" | sed -n 's/^certificate  *//p' | head -n 1)"
echo "AZ-ACME-NOTE=$(printf '%s\n' "$OUT" | sed -n 's/^cert note  *//p' | head -n 1)"
echo "AZ-ACME-OUTCOME=$($AS sed -n 's/^outcome //p' "$ROOT/sites/$SITE/state/acme.txt" 2> /dev/null | head -n 1)"
echo "AZ-SITE=$SITE"
echo 'AZ-STATE=changed'
"##;

    /// Takes a site off ACME: the settings go first, so that a pass of the renewer that comes between finds a site that is not kept by it.
    const OFF: &str = r##"WAS=no
if $AS test -f "$ROOT/sites/$SITE/acme.txt"; then WAS=yes; fi
az_rm "$ROOT/sites/$SITE/acme.txt" "$ROOT/sites/$SITE/acme-dns.txt" "$ROOT/sites/$SITE/acme-orderer" "$ROOT/sites/$SITE/state/acme-now" "$ROOT/sites/$SITE/state/acme-hold" "$ROOT/sites/$SITE/state/acme.txt"
OUT=$($AS "$BIN" status@CONFIG@ --root "$ROOT" --site "$SITE" 2> /dev/null) || OUT=''
echo "AZ-ACME-WAS=$WAS"
echo "AZ-ACME-CERT=$(printf '%s\n' "$OUT" | sed -n 's/^certificate  *//p' | head -n 1)"
echo "AZ-SITE=$SITE"
echo 'AZ-STATE=changed'
"##;

    fn off_script(host: &str, instance: &Instance) -> Result<String, Failure> {
        Ok(format!("{PRELUDE}{OFF}")
            .replace("@ROOT@", &instance.root())
            .replace("@BIN@", &instance.binary())
            .replace("@PRIVILEGE@", &instance.privilege())
            .replace("@FUNCTIONS@", FILE_FUNCTIONS)
            .replace("@CONFIG@", &instance.config_flag())
            .replace("@SITE@", &site_fragment(Some(host))?))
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
            remember(home, scope.name(), host, None)?;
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
        let mut lines = stdout.lines().skip_while(|line| *line != "AZ-BUNDLE-BEGIN").skip(1);
        let mut text = String::new();
        loop {
            let line = lines.next()?;
            if line == "AZ-BUNDLE-END" {
                break;
            }
            text.push_str(line);
            text.push('\n');
            if text.len() > cap {
                return None;
            }
        }
        (!text.is_empty()).then(|| text.into_bytes())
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
        let text = script(plan, &instance, step, rng)?;
        let words = match step {
            Step::Check if plan.settings.way == Way::Dns => "is HTTPS on?",
            Step::Check => "can it answer the authority on port 80?",
            Step::Arm => "putting the account key and the settings in place",
            Step::Go => "asking for the first certificate and waiting for the report",
            Step::Take => "reading the certificate that it got",
        };
        let _ = writeln!(err, "{name}: {words}");
        let wait = if step == Step::Go { plan.wait_seconds } else { 0 };
        let output = remote.run_ok(&text, SCRIPT_SECONDS + wait, "certificate authority")?;
        let facts = if matches!(step, Step::Go | Step::Take) {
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
        let before = remembered(home, scope.name(), ask.host);
        let plan = prepare(home, scope.name(), ask, before.as_ref(), connect, rng, sleep, out, err)?;
        let count = names.len();
        let ordering: Option<String> = if count > 1 { orderer::orderer(&names, &plan.host).map(str::to_string) } else { None };
        let steps = if ordering.is_some() { 4 } else { 3 };
        let way = plan.settings.way;
        let looks = if way == Way::Dns { "HTTPS on" } else { "HTTPS on, the redirect on port 80, port 80 ours" };
        let _ = writeln!(err, "[1/{steps}] checking {count} server{}: {looks}", if count == 1 { "" } else { "s" });
        let mut problems = Vec::new();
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
                Err(failure) => problems.push(format!("{name}: {}", failure.message)),
            }
        }
        if !problems.is_empty() {
            for problem in &problems {
                let _ = writeln!(err, "azproxy: {problem}");
            }
            return Err(Failure::new(
                exit::REFUSED,
                "acme-not-ready",
                format!("cert: {} of {count} server{} cannot answer the authority; nothing was changed on any of them. Fix what is said above and run the command again", problems.len(), if count == 1 { "" } else { "s" }),
            ));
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
        // What the next run takes over when it is not said again: the proof and the names.
        remember(home, scope.name(), &plan.host, Some(&plan.settings))?;
        let mut bad = 0;
        let mut first_failure = exit::OK;
        if let Some(first) = &ordering {
            let _ = writeln!(err, "[3/4] {first} orders the certificate of {} for the {count} servers; asking for it, up to {} seconds", plan.host, plan.wait_seconds);
            let ordered = report(first, run_on(ssh, home, first, &plan, Step::Go, rng, err), &mut bad, &mut first_failure, out, err);
            // `report` has counted the server in `bad` when it failed; a server that waits for the weekly limit did not fail and has no certificate.
            let (has_certificate, counted) = match &ordered {
                Some(reported) => (reported.outcome == "issued" || reported.certificate.starts_with("serving"), !reported.good()),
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
                            report(name, result, &mut bad, &mut first_failure, out, err);
                        }
                    }
                    Err(failure) => {
                        let _ = writeln!(err, "azproxy: {first}: {}", failure.message);
                        bad += others.len();
                        if first_failure == exit::OK {
                            first_failure = failure.exit;
                        }
                    }
                }
            } else {
                let _ = writeln!(err, "[4/4] {first} has no certificate yet, so there is none to put on the other {} server{}: run this command again when it has one (the others ask for themselves when the hold has run out)", others.len(), if others.len() == 1 { "" } else { "s" });
                bad += others.len() + usize::from(!counted);
            }
        } else {
            let _ = writeln!(err, "[3/3] every server has the settings now; asking for the certificates, up to {} seconds for each", plan.wait_seconds);
            for name in &names {
                report(name, run_on(ssh, home, name, &plan, Step::Go, rng, err), &mut bad, &mut first_failure, out, err);
            }
        }
        if count > 1 {
            let _ = writeln!(out, "{}: {} of {count} servers have their certificate{}", scope.name(), count - bad, if bad == 0 { String::new() } else { "; the others try again by themselves (the line cert note of their status says when)".to_string() });
        } else if bad > 0 {
            let _ = writeln!(out, "the server tries again by itself (the line cert note of its status says when)");
        }
        let _ = writeln!(out, "Next: azproxy status {}", scope.flag());
        Ok(first_failure)
    }

    /// What one server reported, in words for the person; counts the server in `bad` and keeps the first failure when it is not good.
    fn report(name: &str, result: Result<Reply, Failure>, bad: &mut usize, first_failure: &mut i32, out: &mut dyn Write, err: &mut dyn Write) -> Option<Reported> {
        let mut failed = |code: i32| {
            *bad += 1;
            if *first_failure == exit::OK {
                *first_failure = code;
            }
        };
        match result {
            Ok(Reply { result: Some(reported), .. }) => {
                let _ = writeln!(out, "{}", reported.words(name));
                if !reported.good() {
                    failed(exit::FAILED);
                }
                Some(reported)
            }
            Ok(_) => {
                let _ = writeln!(out, "{name}: no report");
                failed(exit::FAILED);
                None
            }
            Err(failure) => {
                let _ = writeln!(err, "azproxy: {name}: {}", failure.message);
                failed(failure.exit);
                None
            }
        }
    }

    /// The certificate that the server `first` holds for the host of `plan`, read over ssh and looked at here (it must serve the host at
    /// `now`), so that it can go to the other servers.
    fn take_from(ssh: &dyn SshTransport, home: &Home, first: &str, plan: &Plan, now: u64, rng: &mut dyn Rng, err: &mut dyn Write) -> Result<(Vec<u8>, crate::tls::Loaded), Failure> {
        let reply = run_on(ssh, home, first, plan, Step::Take, rng, err)?;
        let bundle = reply.bundle.ok_or_else(|| Failure::new(exit::FAILED, "script", "the answer of the server has no certificate in it"))?;
        let loaded = certs::check(&bundle, &Limits::default(), Policy::Hybrid, now, Some(&plan.host)).map_err(|failure| Failure::new(failure.exit, "acme-bundle", format!("the certificate it holds does not serve {}: {}", plan.host, failure.message)))?;
        Ok((bundle, loaded))
    }
}

#[cfg(test)]
#[path = "acme_owner_test.rs"]
mod tests;

//! What a server keeps for a certificate from an ACME authority, what it answers to the authority, and when it asks for a new
//! certificate. The client of the protocol is in `acme.rs`; the loop that runs it is in `acme_serve.rs`.
//!
//! **The files.** `<state>/acme/account-ID-AUTHORITY.key` (mode 0600, folder 0700): the account key of the network with this id, the same on every
//! server, written by `azproxy cert HOST --acme` from the owner's computer; the same name with `.thumbprint`: its thumbprint, public text.
//! `sites/HOST/acme-account`: the name of the account that the site is kept with.
//! `sites/HOST/acme.txt`: the settings of the site (the authority's directory, the contact the person typed or `-`, the terms the person
//! agreed to, the proof, further names of the certificate). A site that has this file is kept by ACME: the proxy asks for its certificate
//! and renews it, until `azproxy acme off HOST` takes the file away ([`leave`]). `sites/HOST/acme-dns.txt`: what writes the record of the
//! proof over DNS ([`crate::acme_dns`]). `sites/OTHER/tls/from`: the certificate of this site is the one of the host named there
//! ([`Origin`]). `sites/HOST/state/acme.txt`:
//! what the last tries found, in the words of the authority. `sites/HOST/state/acme-now`: a request for a certificate now, and
//! `sites/HOST/state/acme-open`: the request that the proxy has taken and that is not fulfilled yet ([`Request`]).
//!
//! **The answer to the authority (`http-01`).** The authority asks `http://HOST/.well-known/acme-challenge/TOKEN` and may ask any server
//! of the network, not the one that ordered the certificate. So every server answers every token with `TOKEN.THUMBPRINT`: the
//! thumbprint is the hash of the PUBLIC account key, the same for all servers, and an answer is only good for the account whose
//! thumbprint it holds. Nothing is stored for a token. The answer is given for GET on that path only, for a host that is a site of this
//! proxy with an `acme.txt` or is named in the one of another site, for a token of at most [`acme::TOKEN_MAX`] characters of `A-Z a-z 0-9 - _`; any other token on that path is a
//! 404. It holds nothing of the request.
//!
//! **When a server asks.** A server asks for a certificate when it has none, when it has one that has run out, when the person said so
//! (`acme-now`), or when the certificate has come to its renewal point. The point is the time the authority suggests (renewal
//! information, RFC 9773) when it offers one, else a third of the certificate's own lifetime before its end (Let's Encrypt writes: renew
//! at about two thirds of the lifetime; 90 days now, 64 days from 2027-02-10, 45 days from 2028-02-16), and the setting `renew-days`
//! when the person gave one. The FIRST try of each server is spread over the renewal window by a hash of its own key: up to
//! [`SPREAD_DAYS`] days, and never later than [`RETRY_DAYS`] days before the end, so that a failure still has a week of retries and so
//! that servers do not ask in the same hour. Each server asks for its own certificate for the same names, and Let's Encrypt gives five
//! certificates for one exact set of names in seven days: a sixth is answered with a rate limit, and that is a wait, not a failure. A
//! failed try waits 1 h, 2 h, 4 h, 8 h, 16 h, then 24 h.
//!
//! **One server orders for the network.** `azproxy cert HOST --acme --network NAME` names one server of the network (by rendezvous
//! hashing of the member names and the host, see [`crate::orderer`]) that asks the authority, and puts the certificate it got on the
//! others. The others have the file `sites/HOST/acme-orderer` (the name of that server) and *take* the certificate: they ask the
//! authority themselves only when they have none (after the hold has run out) and, when the one they have is not replaced in time,
//! [`RETRY_DAYS`] days before its end. The server that orders renews at its place in the window as before, and the command puts the new
//! certificate on the others.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use azdrive_cli::tools::{exit::{self, Failure}, perm};
use azlin_sdt::text::{hex, unhex};
use azul_crypto::compat::sha256;

use crate::{
    acme::{self, AccountName},
    acme_change::Had,
    certs, der,
    limits::Limits,
    store::Store,
    strict::Lines,
    tls::{self, Policy},
};

/// The first line of `sites/HOST/acme.txt`.
pub const SETTINGS_HEADER: &str = "azproxy-acme 1";
/// The first line of `sites/HOST/state/acme.txt`.
pub const STATE_HEADER: &str = "azproxy-acme-state 1";
/// The path an authority asks for, up to the token.
pub static PATH_PREFIX: &str = "/.well-known/acme-challenge/";

/// Seconds in a day.
pub const DAY: u64 = 86_400;
/// The days over which the first tries of the servers are spread, at most.
pub const SPREAD_DAYS: u64 = 14;
/// The days before the end of a certificate by which the first try is made, so that a failure has this long to be tried again.
pub const RETRY_DAYS: u64 = 7;
/// The wait after the first failed try, and the longest wait after any.
pub const BACKOFF_FIRST: u64 = 3600;
pub const BACKOFF_MAX: u64 = DAY;
/// The least and the most wait after a rate limit, whatever the authority says.
pub const LIMIT_WAIT_MIN: u64 = 3600;
pub const LIMIT_WAIT_MAX: u64 = 7 * DAY;
/// The most bytes of the words of the authority that are kept.
pub const SAID_MAX: usize = 200;

fn broken(what: &str, why: impl Into<String>) -> Failure {
    Failure::config("file-line", format!("{what}: {}", why.into()))
}

/// How a name is shown to be the person's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Way {
    /// The servers answer the authority on port 80 (`http-01`).
    #[default]
    Http,
    /// The server writes a text record in the zone (`dns-01`, [`crate::acme_dns`]).
    Dns,
}

impl Way {
    /// The word of the settings file and of the protocol.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Way::Http => "http-01",
            Way::Dns => "dns-01",
        }
    }
}

/// What a person says about the authority: written by `azproxy cert --acme`, read at every pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// The directory of the authority.
    pub directory: String,
    /// The address the person typed for the authority to write to, when they typed one.
    pub contact: Option<String>,
    /// The terms of service the person agreed to (their address), when the authority has some.
    pub terms: Option<String>,
    pub way: Way,
    /// The names of the certificate besides the host of the site: other hosts, or a wildcard (`*.example.org`, with [`Way::Dns`] only).
    pub names: Vec<String>,
}

impl Settings {
    /// The file's text.
    #[must_use]
    pub fn to_text(&self) -> String {
        let names = if self.names.is_empty() { String::new() } else { format!("names {}\n", self.names.join(",")) };
        format!("{SETTINGS_HEADER}\ndirectory {}\ncontact {}\nterms {}\nchallenge {}\n{names}", self.directory, self.contact.as_deref().unwrap_or("-"), self.terms.as_deref().unwrap_or("-"), self.way.word())
    }

    /// Reads the file's text.
    ///
    /// # Errors
    ///
    /// A config failure (78) for text that is not the file: another version, a line out of order, an address that is not one.
    pub fn parse(text: &str) -> Result<Settings, Failure> {
        let what = "the ACME settings of the site (acme.txt)";
        let mut lines = Lines::new("the ACME settings of the site", text, SETTINGS_HEADER)?;
        let directory = lines.line("directory")?.to_string();
        let optional = |value: &str| (value != "-").then(|| value.to_string());
        let contact = optional(lines.line("contact")?);
        let terms = optional(lines.line("terms")?);
        let word = lines.line("challenge")?;
        let way = [Way::Http, Way::Dns].into_iter().find(|way| way.word() == word).ok_or_else(|| broken(what, "the challenge is http-01 or dns-01"))?;
        let names: Vec<String> = lines.optional("names")?.map(|names| names.split(',').map(str::to_string).collect()).unwrap_or_default();
        lines.end()?;
        let settings = Settings { directory, contact, terms, way, names };
        settings.to_client(0).check().map_err(|failure| broken(what, failure.message))?;
        settings.check_names().map_err(|failure| broken(what, failure.message))?;
        Ok(settings)
    }

    /// Whether the further names can be in a certificate, and proven the way the settings say.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for a name that is none, too many names, or a wildcard without the proof over DNS.
    pub fn check_names(&self) -> Result<(), Failure> {
        let Some(first) = self.names.first() else { return Ok(()) };
        acme::names_of(first, &self.names)?;
        match self.names.iter().find(|name| self.way == Way::Http && name.starts_with("*.")) {
            Some(name) => Err(acme::wildcard_needs_dns(name)),
            None => Ok(()),
        }
    }

    /// The settings of the client; `dns_wait` are the seconds between the record and the authority's look.
    #[must_use]
    pub fn to_client(&self, dns_wait: u64) -> acme::Settings {
        acme::Settings { directory: self.directory.clone(), email: self.contact.clone(), agree_terms: self.terms.is_some(), dns_wait }
    }

    /// Whether the authority is the staging service of Let's Encrypt: its certificates are good for nothing a browser trusts.
    #[must_use]
    pub fn staging(&self) -> bool {
        self.directory == acme::LETS_ENCRYPT_STAGING
    }

    /// # Errors
    ///
    /// A failure (2) for a site that has no such file, (78) for one that is not the file.
    pub fn load(site: &Store) -> Result<Settings, Failure> {
        Settings::parse(&Store::read_text(&site.acme_file())?)
    }
}

/// What the last tries found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing has been tried yet.
    Never,
    /// The last try gave a certificate.
    Issued,
    /// The last try failed (the words are in `said`).
    Failed,
    /// The authority answered with a rate limit: a wait, not a failure.
    Limit,
}

impl Outcome {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Outcome::Never => "never",
            Outcome::Issued => "issued",
            Outcome::Failed => "failed",
            Outcome::Limit => "limit",
        }
    }

    fn from_word(word: &str) -> Option<Outcome> {
        [Outcome::Never, Outcome::Issued, Outcome::Failed, Outcome::Limit].into_iter().find(|outcome| outcome.word() == word)
    }
}

/// The wait after `failures` failed tries in a row (at least one): one hour, doubling, up to a day.
#[must_use]
pub fn backoff(failures: u32) -> u64 {
    (BACKOFF_FIRST << failures.saturating_sub(1).min(5)).min(BACKOFF_MAX)
}

/// The words of an authority for the file: control characters and the marks that turn text around made into spaces, at most [`SAID_MAX`]
/// bytes, never empty (`-`).
fn clean(text: &str) -> String {
    let line = azlin_sdt::text::plain_words(text, SAID_MAX);
    if line.is_empty() {
        "-".to_string()
    } else {
        line
    }
}

/// `sites/HOST/state/acme.txt`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub outcome: Outcome,
    /// When the last try was made.
    pub tried: u64,
    /// When the certificate was issued, 0 when none was.
    pub issued: u64,
    /// The tries that failed in a row since the last certificate, and the time of the first of them.
    pub failures: u32,
    pub since: u64,
    /// The time of the next try, when a failure or a limit holds it back.
    pub next: u64,
    /// The words of the authority for the last failure or limit; `-` when there are none.
    pub said: String,
    /// The window the authority suggested for the certificate in use (RFC 9773), and when to ask again; 0 when it gave none.
    pub window_start: u64,
    pub window_end: u64,
    pub window_next: u64,
}

impl State {
    #[must_use]
    pub fn never() -> State {
        State { outcome: Outcome::Never, tried: 0, issued: 0, failures: 0, since: 0, next: 0, said: "-".to_string(), window_start: 0, window_end: 0, window_next: 0 }
    }

    #[must_use]
    pub fn to_text(&self) -> String {
        format!(
            "{STATE_HEADER}\noutcome {}\ntried {}\nissued {}\nfailures {}\nsince {}\nnext {}\nwindow {} {} {}\nsaid {}\n",
            self.outcome.word(),
            self.tried,
            self.issued,
            self.failures,
            self.since,
            self.next,
            self.window_start,
            self.window_end,
            self.window_next,
            clean(&self.said)
        )
    }

    /// # Errors
    ///
    /// A config failure (78) for text that is not the file.
    pub fn parse(text: &str) -> Result<State, Failure> {
        let mut lines = Lines::new("the ACME state of the site", text, STATE_HEADER)?;
        let bad = || Failure::config("file-line", "the ACME state of the site has a value that is not what its line holds");
        let outcome = Outcome::from_word(lines.line("outcome")?).ok_or_else(bad)?;
        let number = |value: &str| value.parse::<u64>().map_err(|_| bad());
        let tried = number(lines.line("tried")?)?;
        let issued = number(lines.line("issued")?)?;
        let failures = u32::try_from(number(lines.line("failures")?)?).map_err(|_| bad())?;
        let since = number(lines.line("since")?)?;
        let next = number(lines.line("next")?)?;
        let window: Vec<&str> = lines.line("window")?.split(' ').collect();
        let [start, end, again] = window.as_slice() else { return Err(bad()) };
        let (window_start, window_end, window_next) = (number(start)?, number(end)?, number(again)?);
        let said = lines.line("said")?.to_string();
        lines.end()?;
        Ok(State { outcome, tried, issued, failures, since, next, said, window_start, window_end, window_next })
    }

    /// The file of the site, or the state of a site that has never tried: a file that is damaged is a state of never trying too (the next
    /// pass writes it again).
    #[must_use]
    pub fn load(site: &Store) -> State {
        std::fs::read(site.acme_state_file()).ok().and_then(|bytes| String::from_utf8(bytes).ok()).and_then(|text| State::parse(&text).ok()).unwrap_or_else(State::never)
    }

    /// The file of the site as a pass of the renewer reads it: `Ok(None)` for a site with no file (it has never tried), the state, or the
    /// sentence for a file that cannot be read or is damaged.
    ///
    /// # Errors
    ///
    /// The sentence that names the file and what is wrong with it.
    pub fn read(site: &Store) -> Result<Option<State>, String> {
        let path = site.acme_state_file();
        match std::fs::read(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("{} cannot be read: {error}", path.display())),
            Ok(bytes) => String::from_utf8(bytes).map_err(|_| format!("{} is not text", path.display())).and_then(|text| State::parse(&text).map(Some).map_err(|failure| format!("{} is damaged: {}", path.display(), failure.message))),
        }
    }

    /// The state of a site whose file cannot be read: a try that failed at `now` (the authority limits the failed orders for one host in an
    /// hour, so a state that is lost must not make the next pass order again at once).
    #[must_use]
    pub fn unreadable(now: u64, why: &str) -> State {
        let mut state = State::never();
        state.failed(now, why);
        state
    }

    /// # Errors
    ///
    /// An IO failure (74).
    pub fn save(&self, site: &Store) -> Result<(), Failure> {
        perm::make_private_dir(&site.state_dir())?;
        perm::write_file(&site.acme_state_file(), self.to_text().as_bytes(), 0o600, true)
    }

    /// A try gave a certificate.
    pub fn succeeded(&mut self, now: u64) {
        *self = State { outcome: Outcome::Issued, tried: now, issued: now, ..State::never() };
    }

    /// A try failed: the wait before the next one grows.
    pub fn failed(&mut self, now: u64, said: &str) {
        if self.failures == 0 {
            self.since = now;
        }
        self.failures = self.failures.saturating_add(1);
        self.outcome = Outcome::Failed;
        self.tried = now;
        self.next = now + backoff(self.failures);
        self.said = clean(said);
    }

    /// Moves the next try of a server to a place of its own, up to a quarter of the wait later, so that servers whose tries failed at one
    /// moment do not meet again at the next.
    pub fn apart(&mut self, seed: &[u8]) {
        let seed = [seed, &self.failures.to_be_bytes()[..]].concat();
        self.next += spread(&seed, backoff(self.failures.max(1)) / 4);
    }

    /// The authority gave a rate limit: wait as long as it says (between an hour and a week; a day when it says nothing). That is not a
    /// failure, and the count of failures stays.
    pub fn limited(&mut self, now: u64, retry_after: Option<u64>, said: &str) {
        self.outcome = Outcome::Limit;
        self.tried = now;
        self.next = now + retry_after.unwrap_or(DAY).clamp(LIMIT_WAIT_MIN, LIMIT_WAIT_MAX);
        self.said = clean(said);
    }

    /// The window of the authority for the certificate in use, and when to ask again.
    pub fn windowed(&mut self, start: u64, end: u64, next: u64) {
        self.window_start = start;
        self.window_end = end;
        self.window_next = next;
    }
}

/// What this program reads of the certificate in use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    pub not_before: u64,
    pub not_after: u64,
    /// The serial and the authority's key identifier: the name of the certificate for the renewal information.
    pub serial: Vec<u8>,
    pub authority_key: Option<Vec<u8>>,
    /// The certificate is its own issuer (`openssl req -x509`): no authority gave it.
    pub self_issued: bool,
}

impl Held {
    #[must_use]
    pub fn of(facts: &der::Facts) -> Held {
        Held { not_before: facts.not_before, not_after: facts.not_after, serial: facts.serial.clone(), authority_key: facts.authority_key.clone(), self_issued: facts.self_issued }
    }

    /// The name for the renewal information, when the certificate has an authority key identifier.
    #[must_use]
    pub fn id(&self) -> Option<String> {
        self.authority_key.as_deref().map(|key| acme::certificate_id(key, &self.serial))
    }

    fn lifetime(&self) -> u64 {
        self.not_after.saturating_sub(self.not_before)
    }
}

/// The seconds before the end of the certificate at which the renewal starts: `renew-days` when the person gave it, else a third of the
/// lifetime of the certificate. For the certificate of a person it is the day from which the status asks for a new one.
#[must_use]
pub fn renew_point(limits: &Limits, held: &Held) -> u64 {
    if limits.renew_days > 0 {
        limits.renew_days * DAY
    } else {
        held.lifetime() / 3
    }
}

/// A number from 0 to `span` (not included) that the same `seed` always gives: the place of a server in the window.
pub(crate) fn spread(seed: &[u8], span: u64) -> u64 {
    if span == 0 {
        return 0;
    }
    let hash = sha256(seed);
    u64::from_be_bytes([hash[0], hash[1], hash[2], hash[3], hash[4], hash[5], hash[6], hash[7]]) % span
}

/// The time at which this server makes its first try for the certificate in use. `seed` says which server it is (its own key and the
/// host): the same server always has the same place, and servers with other seeds have other places.
#[must_use]
pub fn first_try(seed: &[u8], limits: &Limits, held: &Held, state: &State) -> u64 {
    let latest = last_chance(held);
    let window = limits.renew_days == 0 && state.window_end > 0 && state.window_end >= state.window_start;
    let due = if window {
        state.window_start + spread(seed, state.window_end - state.window_start + 1)
    } else {
        // With a `renew-days` longer than the certificate lives, each new one would be due at once and ordered at every pass.
        let point = renew_point(limits, held).min(held.lifetime() / 3 * 2);
        let room = point.saturating_sub(RETRY_DAYS * DAY).min(SPREAD_DAYS * DAY);
        held.not_after.saturating_sub(point) + spread(seed, room)
    };
    due.min(latest)
}

/// The time at which a server that takes the certificate from another one asks by itself, when no newer one came: [`last_chance`] and, after
/// it, a place of its own within a day (less for a short certificate). The servers of a network have one account and ask for the same
/// names, so two that asked at the same moment would be given the same proof and take each other's DNS record away.
#[must_use]
pub fn taking_due(seed: &[u8], held: &Held) -> u64 {
    last_chance(held) + spread(seed, DAY.min(held.lifetime() / 60))
}

/// The time of the last try that still leaves [`RETRY_DAYS`] days of tries before the end of a certificate, or a third of its lifetime for one
/// that lives for less than three times that: a certificate of six days that was due from its first second would be ordered at every pass.
#[must_use]
pub fn last_chance(held: &Held) -> u64 {
    held.not_after.saturating_sub((RETRY_DAYS * DAY).min(held.lifetime() / 3))
}

/// The further names of `settings` that no site of `proxy` stands for: with [`Way::Http`] the authority asks `http://NAME/`, and a server
/// answers for its sites only.
#[must_use]
pub fn unanswered(proxy: &Store, settings: &Settings) -> Vec<String> {
    let sites = proxy.site_names();
    settings.names.iter().filter(|name| settings.way == Way::Http && !sites.contains(name)).cloned().collect()
}

/// Takes a site off ACME: the settings, the server that orders, what writes the DNS record, a request that waits and what the last tries
/// found go; the certificate in place stays and serves until it ends. Whether the site was kept by ACME.
///
/// # Errors
///
/// An IO failure (74).
pub fn leave(site: &Store) -> Result<bool, Failure> {
    let was = site.acme_file().is_file();
    // The settings go first: a pass of the renewer that comes between finds a site that is not kept by ACME.
    for path in [site.acme_file(), crate::acme_dns::file(site), site.acme_account_name_file(), site.acme_orderer_file(), site.acme_now_file(), Request::open_file(site), site.acme_hold_file(), site.acme_state_file()] {
        match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(Failure::io(&path.display().to_string(), &error)),
            _ => {}
        }
    }
    Ok(was)
}

/// Whose certificate a site has, when it came from another site of the proxy: `sites/HOST/tls/from`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    /// The host whose certificate names this site too.
    pub host: String,
    /// The SHA-256 of the bundles that came from there: the one that is put in place now and the one before it. The file is written before
    /// the bundle, so a proxy that ends between the two still knows both. A bundle that is none of them was put there by a person.
    pub bundles: Vec<[u8; 32]>,
}

impl Origin {
    /// The file of a site.
    #[must_use]
    pub fn file(site: &Store) -> PathBuf {
        site.tls_dir().join("from")
    }

    #[must_use]
    pub fn to_text(&self) -> String {
        let hashes: String = self.bundles.iter().map(|sha| format!("{}\n", hex(sha))).collect();
        format!("{}\n{hashes}", self.host)
    }

    /// The origin of the bundle that the site has; `None` for a site that has no such file, and for one whose bundle did not come from there.
    #[must_use]
    pub fn of(site: &Store, limits: &Limits) -> Option<Origin> {
        let text = Store::read_text(&Origin::file(site)).ok()?;
        let mut lines = text.lines();
        let host = lines.next().filter(|host| crate::store::valid_site_name(host))?.to_string();
        let bundles: Vec<[u8; 32]> = lines.take(2).map_while(unhex::<32>).collect();
        let bundle = perm::read_capped(&site.bundle_file(), certs::bundle_cap(limits) as u64).ok()?;
        bundles.contains(&sha256(&bundle)).then_some(Origin { host, bundles })
    }
}

/// The host whose certificate this site has, with the store of that site: when the bundle came from there, that site is kept by ACME, and its
/// settings name this host still. A site whose name was dropped has a certificate that nothing renews, and must not say otherwise.
#[must_use]
pub fn provider_of(site: &Store, limits: &Limits) -> Option<(String, Store)> {
    let own = site.site_name()?;
    let origin = Origin::of(site, limits)?;
    let provider = site.proxy().site(&origin.host).ok()?;
    let settings = Settings::load(&provider).ok()?;
    tls::names_host(&settings.names, &own).then_some((origin.host, provider))
}

/// A certificate that a person asked for. The command leaves `state/acme-now`; the proxy makes `state/acme-open` of it when it asks the
/// authority, and takes that away only when it has put the certificate in place that belongs to the settings that are there then. So a request
/// whose first try fails, meets a limit or is cut off by a restart is tried again after the waits, whatever the certificate in place still has
/// left, and as long as one of the two files is there nobody is told that it is done.
pub struct Request;

impl Request {
    /// The request that was taken.
    #[must_use]
    pub fn open_file(site: &Store) -> PathBuf {
        site.state_dir().join("acme-open")
    }

    /// Whether the site waits for a certificate that was asked for.
    #[must_use]
    pub fn is_open(site: &Store) -> bool {
        site.acme_now_file().is_file() || Request::open_file(site).is_file()
    }

    /// The proxy asks the authority now: the new request is the one that is open.
    ///
    /// # Errors
    ///
    /// An IO failure (74). The authority must not be asked then: the same request would be new again at the next pass, ten seconds later.
    pub fn take(site: &Store) -> Result<(), Failure> {
        let now = site.acme_now_file();
        std::fs::rename(&now, Request::open_file(site)).map_err(|error| Failure::io(&now.display().to_string(), &error))
    }

    /// Whether the request that is open can be taken away when its certificate is there: another file is made beside it and taken away, which
    /// needs the same right. The request itself is left alone, because a command may withdraw it at this moment.
    ///
    /// # Errors
    ///
    /// An IO failure (74). The authority must not be asked then: the request would stay open, and each pass would order one more certificate.
    pub fn can_end(site: &Store) -> Result<(), Failure> {
        let beside = Request::open_file(site).with_extension("try");
        // no folder is made: a site that was removed meanwhile stays removed
        std::fs::File::create(&beside).and_then(|_| std::fs::remove_file(&beside)).map_err(|error| Failure::io(&beside.display().to_string(), &error))
    }

    /// The certificate of an order is in place. `made_for` is what [`Request::settings`] gave when the order was made: when something else is
    /// asked for by now (other names, another token), both requests stay and the next pass orders again. A request that came in the meantime
    /// is fulfilled when it asks for the same; while a command is still writing (its hold is there) it stays, because what it asks for may
    /// not be there yet.
    pub fn fulfilled(site: &Store, made_for: &[u8; 32]) {
        if Request::settings(site) != *made_for {
            return;
        }
        let _ = std::fs::remove_file(Request::open_file(site));
        if !site.acme_hold_file().is_file() {
            let _ = std::fs::remove_file(site.acme_now_file());
        }
    }

    /// Nobody waits for it any more: the person put a certificate there, or another server orders.
    pub fn withdraw(site: &Store) {
        for path in [site.acme_now_file(), Request::open_file(site)] {
            let _ = std::fs::remove_file(path);
        }
    }

    /// The hash of everything that says which certificate is asked for: the settings of the site and what writes the DNS record.
    #[must_use]
    pub fn settings(site: &Store) -> [u8; 32] {
        let read = |path: PathBuf| perm::read_capped(&path, crate::strict::MAX_BYTES as u64).unwrap_or_default();
        let (settings, dns) = (read(site.acme_file()), zeroize::Zeroizing::new(read(crate::acme_dns::file(site))));
        sha256(&[&sha256(&settings)[..], &sha256(&dns)[..]].concat())
    }
}

/// What a request for a certificate means for a site that has one or none already.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    /// The certificate in place is what was asked for, and it is renewed the way that was asked for.
    Nothing,
    /// The same request again, and it is not fulfilled: there is no certificate, the last try failed, the request before this one is still
    /// open, or the one in place is not one of the authority for these names.
    Again,
    /// Another authority, another proof or other names than before (or the site was not kept by ACME): what the last tries found is about
    /// something else.
    Changed,
}

impl Wanted {
    /// The word of `AZ-ACME-ORDER`.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Wanted::Nothing => "no",
            Wanted::Again => "again",
            Wanted::Changed => "changed",
        }
    }

    /// Compares `settings`, which were asked for just now, with what the site has. Nothing is written.
    #[must_use]
    pub fn of(site: &Store, host: &str, settings: &Settings, limits: &Limits, now: u64) -> Wanted {
        let same = |before: &Settings| before.directory == settings.directory && before.way == settings.way && before.names.len() == settings.names.len() && before.names.iter().all(|name| settings.names.contains(name));
        if !Settings::load(site).is_ok_and(|before| same(&before)) {
            return Wanted::Changed;
        }
        let names = acme::names_of(host, &settings.names).unwrap_or_default();
        let fulfilled = loaded_of_site(site, host, limits, now).is_some_and(|loaded| !loaded.facts.self_issued && names.iter().all(|name| loaded.facts.names.contains(name)));
        if fulfilled && State::load(site).outcome != Outcome::Failed && !Request::is_open(site) {
            Wanted::Nothing
        } else {
            Wanted::Again
        }
    }

    /// Leaves the request for the renewer: `acme-now`, and for a changed one the state of the tries before it goes away with its wait. To be
    /// written before the settings: a command that ends between the two is then a request that was made, and not one that looks fulfilled.
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn leave(self, site: &Store) -> Result<(), Failure> {
        if self == Wanted::Changed {
            let _ = std::fs::remove_file(site.acme_state_file());
        }
        if self == Wanted::Nothing {
            Ok(())
        } else {
            perm::write_file(&site.acme_now_file(), b"", 0o600, true)
        }
    }
}

/// The account that a site is kept with. A server that keeps websites of the network it was in before answers and orders for those with the account of that network.
///
/// # Errors
///
/// A failure (2, `acme-account`) for a site that has none, (74) for a file that cannot be read, (78) for a text that is no name.
pub fn account_of_site(site: &Store) -> Result<AccountName, Failure> {
    match Store::read_text(&site.acme_account_name_file()) {
        Ok(name) => AccountName::parse(name.trim()),
        Err(failure) if failure.code == "file-missing" => Err(Failure::new(exit::REFUSED, "acme-account", "this server has no account at the authority for this website")),
        Err(failure) => Err(failure),
    }
}

/// The key of the account that a site is kept with.
///
/// # Errors
///
/// The failures of [`account_of_site`] and [`acme::read_key`].
pub fn account_key_of_site(site: &Store) -> Result<azul_crypto::compat::Es256Key, Failure> {
    acme::read_key(&site.acme_account_file(&account_of_site(site)?), "the account key")
}

/// Keeps the key of an account and its thumbprint on this server.
///
/// # Errors
///
/// An IO failure (74).
pub fn keep_account(proxy: &Store, account: &AccountName, key_pem: &str, thumbprint: &str) -> Result<(), Failure> {
    perm::make_private_dir(&proxy.acme_dir())?;
    perm::write_file(&proxy.acme_account_file(account), key_pem.as_bytes(), 0o600, true)?;
    keep_thumbprint(proxy, account, thumbprint)
}

/// Keeps the thumbprint alone: with it this server answers the authority for the others, and without the key it orders nothing.
///
/// # Errors
///
/// An IO failure (74).
pub fn keep_thumbprint(proxy: &Store, account: &AccountName, thumbprint: &str) -> Result<(), Failure> {
    perm::make_private_dir(&proxy.acme_dir())?;
    perm::write_file(&proxy.acme_thumbprint_file(account), format!("{thumbprint}\n").as_bytes(), 0o600, true)
}

/// Puts the key of `account` on this server, for every site that is kept with it, and says which one was there. The folders of the networks that it was in before
/// keep the old one: it is good for nothing, and their copies order no certificate.
///
/// # Errors
///
/// A failure (65) for text that is no key, (2, `acme-network`) for the account of a network that this server is not in, (78) for a server list that cannot be read,
/// an IO failure (74).
pub fn change_account(proxy: &Store, account: &AccountName, key_pem: &str) -> Result<Had, Failure> {
    let thumbprint = acme::thumbprint(&acme::key_from_pem(key_pem, "the new key")?);
    if let Some(network) = account.network() {
        if crate::serverlist::mine(proxy)?.is_none_or(|list| list.id() != network) {
            return Err(Failure::new(exit::REFUSED, "acme-network", "this server is not in the network of this account"));
        }
    }
    let file = proxy.acme_account_file(account);
    let had = if file.exists() { acme::read_key(&file, "the account key").map_or(Had::Unread, |old| Had::Key(acme::thumbprint(&old))) } else { Had::None };
    keep_account(proxy, account, key_pem, &thumbprint)?;
    Ok(had)
}

/// The thumbprint of `account` on this server. One that got the settings from another server has it without the key. `None` for files that cannot be read.
#[must_use]
pub fn thumbprint_of(proxy: &Store, account: &AccountName) -> Option<String> {
    let of_key = acme::read_key(&proxy.acme_account_file(account), "the account key").ok().map(|key| acme::thumbprint(&key));
    of_key.or_else(|| Store::read_text(&proxy.acme_thumbprint_file(account)).ok().map(|text| text.trim().to_string()))
}

/// The accounts that this server has a key of, or the thumbprint alone, in the network that it is in now.
///
/// # Errors
///
/// An IO failure (74) for a folder that cannot be read.
pub fn accounts(proxy: &Store) -> Result<Vec<AccountName>, Failure> {
    let folder = proxy.acme_dir();
    let read = match std::fs::read_dir(&folder) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        read => read.and_then(Iterator::collect::<std::io::Result<Vec<_>>>).map_err(|error| Failure::io(&folder.display().to_string(), &error))?,
    };
    let mut found: Vec<AccountName> = read
        .iter()
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            AccountName::parse(name.strip_suffix(crate::acme::KEY_ENDING).or_else(|| name.strip_suffix(".thumbprint"))?).ok()
        })
        .collect();
    found.sort_by(|one, other| one.as_str().cmp(other.as_str()));
    found.dedup();
    Ok(found)
}

/// Says with which account a site is kept from now on.
///
/// # Errors
///
/// An IO failure (74).
pub fn use_account(site: &Store, account: &AccountName) -> Result<(), Failure> {
    perm::write_file(&site.acme_account_name_file(), format!("{}\n", account.as_str()).as_bytes(), 0o600, true)
}

/// The name of the server that orders the certificate of this site, when it is not this server: the text of `sites/HOST/acme-orderer`.
/// `None` for a site that has no such file (this server orders for itself), and for a file that is not a name.
#[must_use]
pub fn orderer_of_site(site: &Store) -> Option<String> {
    let text = Store::read_text(&site.acme_orderer_file()).ok()?;
    let name = text.trim();
    (!name.is_empty() && name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))).then(|| name.to_string())
}

/// Why a server asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// There is no certificate.
    First,
    /// The certificate has run out.
    Expired,
    /// The person asked (`acme-now`).
    Asked,
    /// The person asked, and the tries so far gave none.
    Open,
    /// The certificate has come to its renewal point.
    Renewal,
    /// A server that was taken out of the network has its key ([`crate::cert_out`]).
    KeyIsOut,
}

impl Why {
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Why::First => "there is no certificate yet",
            Why::Expired => "the certificate has run out",
            Why::Asked => "it was asked for",
            Why::Open => "it was asked for and is not there yet",
            Why::Renewal => "the certificate has come to its renewal point",
            Why::KeyIsOut => "a server that was taken out of the network has the key of the certificate",
        }
    }
}

/// What a pass does for a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Ask the authority now.
    Order(Why),
    /// Nothing before this time (seconds since 1970).
    Wait(u64),
}

/// Whether to ask the authority now, and if not, until when not. `asked` is the file `acme-now`. The server orders for itself.
#[must_use]
pub fn decide(seed: &[u8], now: u64, held: Option<&Held>, state: &State, limits: &Limits, asked: bool) -> Decision {
    decide_taking(seed, now, held, state, limits, asked, false)
}

/// [`decide`] for a server that may take the certificate from another one (`takes`, see [`orderer_of_site`]): with a certificate that is
/// good it waits until [`RETRY_DAYS`] days before its end, the last day it can ask and still have days of tries ([`taking_due`]), instead of
/// its place in the window; with none, or one that has run out, it asks as any server does.
#[must_use]
pub fn decide_taking(seed: &[u8], now: u64, held: Option<&Held>, state: &State, limits: &Limits, asked: bool, takes: bool) -> Decision {
    let held_off = matches!(state.outcome, Outcome::Failed | Outcome::Limit) && state.next > now;
    if asked {
        // A person's request is not held back by a failure, but it is by the authority's limit: asking again would only be refused again.
        return if state.outcome == Outcome::Limit && held_off { Decision::Wait(state.next) } else { Decision::Order(Why::Asked) };
    }
    let order = |why: Why| if held_off { Decision::Wait(state.next) } else { Decision::Order(why) };
    match held {
        None => order(Why::First),
        Some(held) if now >= held.not_after => order(Why::Expired),
        Some(held) => {
            let due = if takes { taking_due(seed, held) } else { first_try(seed, limits, held, state) };
            if now < due {
                Decision::Wait(due)
            } else {
                order(Why::Renewal)
            }
        }
    }
}

/// Whether to ask the authority now for a request that was tried already ([`Request::open_file`]): when the wait after the last try is over,
/// whatever the certificate in place has left. A request with no try on record was cut off, and is made at once.
#[must_use]
pub fn decide_open(now: u64, state: &State) -> Decision {
    if matches!(state.outcome, Outcome::Failed | Outcome::Limit) && state.next > now {
        Decision::Wait(state.next)
    } else {
        Decision::Order(Why::Open)
    }
}

/// The time `then` from `now` in words: `in 4 h`.
fn when(now: u64, then: u64) -> String {
    let seconds = then.saturating_sub(now);
    match seconds {
        0..=59 => "now".to_string(),
        60..=3599 => format!("in {} min", seconds / 60),
        3600..=172_799 => format!("in {} h", seconds / 3600),
        _ => format!("in {} d", seconds / DAY),
    }
}

fn days(count: u64) -> String {
    if count == 1 {
        "1 day".to_string()
    } else {
        format!("{count} days")
    }
}

/// The sentence of `azproxy status` for a site that is kept by ACME: how many days the certificate has, whether the proxy renews it by
/// itself and from when, and, when tries failed, how many, since when, what the authority said, and when the next one is. The sentence
/// starts with `WARNING` when a renewal failed, `URGENT` when it failed and a sixth of the lifetime or less is left (and when there is
/// no certificate), and says `has run out` at the end.
#[must_use]
pub fn note(seed: &[u8], now: u64, held: Option<&Held>, state: &State, settings: &Settings, limits: &Limits) -> String {
    note_with(seed, now, held, state, settings, limits, None)
}

/// [`note`] for a server whose certificate is ordered by the server `orderer` (see [`orderer_of_site`]): where the note says when this
/// server renews by itself, it says that `orderer` orders and when this server asks if no new certificate came.
#[must_use]
pub fn note_with(seed: &[u8], now: u64, held: Option<&Held>, state: &State, settings: &Settings, limits: &Limits, orderer: Option<&str>) -> String {
    let said = if state.said == "-" { String::new() } else { format!("; last: \"{}\"", state.said) };
    let tail = if settings.staging() { " This is a staging certificate: no browser trusts it." } else { "" };
    let next = when(now, state.next);
    let text = match held {
        None => match state.outcome {
            Outcome::Failed => format!("URGENT: no certificate. The authority did not give one {} since {}{said}. Next try {next}.", times(state.failures), der::utc_text(state.since)),
            Outcome::Limit => format!("no certificate yet: waiting for the CA's weekly limit{said}. Next try {next}."),
            Outcome::Never | Outcome::Issued => "no certificate yet: this proxy asks the authority for one now.".to_string(),
        },
        Some(held) if now >= held.not_after => format!("URGENT: the certificate has run out ({}). Renewal failed {} since {}{said}. Next try {next}.", der::utc_text(held.not_after), times(state.failures.max(1)), der::utc_text(if state.since == 0 { held.not_after } else { state.since })),
        Some(held) => {
            let left = held.not_after.saturating_sub(now);
            let count = days(left / DAY);
            match state.outcome {
                Outcome::Failed => {
                    let level = if left <= held.lifetime() / 6 { "URGENT" } else { "WARNING" };
                    format!("{level}: {count} left, serving. Renewal failed {} since {}{said}. Next try {next}.", times(state.failures), der::utc_text(state.since))
                }
                Outcome::Limit => format!("{count} left, serving; waiting for the CA's weekly limit{said}. Next try {next}."),
                Outcome::Never | Outcome::Issued if orderer.is_some() => {
                    let due = taking_due(seed, held);
                    let who = orderer.unwrap_or_default();
                    if now >= due {
                        format!("{count} left, serving. The certificate of {who} did not come in time: this proxy asks the authority now.")
                    } else {
                        format!("{count} left, serving. {who} orders this certificate and the computer that manages the proxies puts it here; if no new one came, this proxy asks the authority itself from {}.", der::utc_text(due))
                    }
                }
                Outcome::Never | Outcome::Issued => {
                    let due = first_try(seed, limits, held, state);
                    if now >= due {
                        format!("{count} left, serving. Renewal is due: this proxy asks the authority now.")
                    } else {
                        let how = if limits.renew_days == 0 && state.window_end > 0 { "in the window the authority suggests" } else if limits.renew_days == 0 { "at a third of its lifetime" } else { "by renew-days" };
                        format!("{count} left, serving. This proxy renews it by itself, {how}, from {}.", der::utc_text(due))
                    }
                }
            }
        }
    };
    format!("{text}{tail}")
}

fn times(count: u32) -> String {
    if count == 1 {
        "1 time".to_string()
    } else {
        format!("{count} times")
    }
}

/// The path of an authority's request, read: is it one for a token?
#[derive(Debug, PartialEq, Eq)]
pub enum Challenge<'a> {
    /// A path that is none of ours.
    NotOne,
    /// The path of a challenge with a token that is not a token: it is answered with a 404.
    Bad,
    /// A token.
    Token(&'a str),
}

/// Reads a path: `/.well-known/acme-challenge/` and a token of 1 to [`acme::TOKEN_MAX`] characters of `A-Z a-z 0-9 - _`, nothing more.
#[must_use]
pub fn challenge(path: &str) -> Challenge<'_> {
    let Some(token) = path.strip_prefix(PATH_PREFIX) else { return Challenge::NotOne };
    if token.is_empty() || token.len() > acme::TOKEN_MAX || !token.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_') {
        return Challenge::Bad;
    }
    Challenge::Token(token)
}

/// What a server answers to an authority.
#[derive(Debug)]
pub struct Responder {
    proxy: Store,
    named: Mutex<Named>,
}

/// The further names in the settings of all sites, with the site of each.
#[derive(Debug, Default)]
struct Named {
    read: Option<Instant>,
    sites: BTreeMap<String, String>,
}

/// The settings of all sites are read for a further name once in this time. The path of a challenge is public, so anybody can ask for such a name a
/// thousand times a second. The authority itself asks seconds after the settings were written.
const NAMED_EVERY: Duration = Duration::from_secs(1);

/// The longest thumbprint file that is read, and the length of a thumbprint (SHA-256 in base64url).
const THUMBPRINT_FILE_MAX: u64 = 128;
const THUMBPRINT_LEN: usize = 43;
/// The most site folders that are looked at for a further name (a proxy has 256 sites at most).
const NAMED_SITES_MAX: usize = 512;

impl Responder {
    #[must_use]
    pub fn new(proxy: &Store) -> Responder {
        Responder { proxy: proxy.clone(), named: Mutex::default() }
    }

    /// The site whose settings stand for `host`: the one of that name, or another one that has it as a further name of its certificate (the
    /// caller asks for hosts that are sites only, so a stranger cannot make a server read these files with names that he makes up). A copy from a
    /// network before orders no certificate ([`crate::store::served`]), so nobody asks for it.
    fn kept_by(&self, host: &str) -> Option<Store> {
        let proxy = &self.proxy;
        let own = proxy.site(host).ok()?;
        if own.acme_file().is_file() {
            return Some(own);
        }
        let mut named = self.named.lock().unwrap_or_else(PoisonError::into_inner);
        if named.read.is_none_or(|read| read.elapsed() >= NAMED_EVERY) {
            *named = Named { read: Some(Instant::now()), sites: self.further_names() };
        }
        proxy.site(named.sites.get(host)?).ok()
    }

    fn further_names(&self) -> BTreeMap<String, String> {
        let mut sites = BTreeMap::new();
        for entry in std::fs::read_dir(self.proxy.sites_dir()).into_iter().flatten().flatten().take(NAMED_SITES_MAX) {
            let Some(name) = entry.file_name().to_str().map(str::to_string) else { continue };
            let Some(settings) = self.proxy.site(&name).ok().and_then(|site| Settings::load(&site).ok()).filter(|settings| settings.way == Way::Http) else { continue };
            for further in settings.names {
                sites.entry(further).or_insert_with(|| name.clone());
            }
        }
        sites
    }

    /// `TOKEN.THUMBPRINT` for a host that is a site of this proxy with an `acme.txt`, or a name in the one of another site; `None` for any
    /// other host, and when the proxy does not have the account of that site (no thumbprint file). The thumbprint is the one of the account
    /// that the site is kept with, never of another one on this server. The token is not stored and not looked at beyond its characters.
    #[must_use]
    pub fn answer(&self, host: &str, token: &str) -> Option<String> {
        let site = self.kept_by(host)?;
        let path = format!("{PATH_PREFIX}{token}");
        let Challenge::Token(token) = challenge(&path) else { return None };
        let bytes = perm::read_capped(&site.acme_thumbprint_file(&account_of_site(&site).ok()?), THUMBPRINT_FILE_MAX).ok()?;
        let thumbprint = std::str::from_utf8(&bytes).ok()?.trim_end_matches('\n');
        let ok = thumbprint.len() == THUMBPRINT_LEN && thumbprint.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_');
        ok.then(|| format!("{token}.{thumbprint}"))
    }
}

/// The seed of a server in the window: its own key (the public key of the proxy) and the host. A proxy whose key cannot be read has the
/// folder it runs in.
#[must_use]
pub fn seed_of(proxy: &Store, host: &str) -> Vec<u8> {
    let mut seed = proxy.bridge_public().unwrap_or_else(|_| proxy.root().to_string_lossy().as_bytes().to_vec());
    seed.extend_from_slice(host.as_bytes());
    seed
}

/// The certificate in use as the file of the site holds it: `None` when there is none, or it does not serve (it ran out, the pair does not
/// match, the file is damaged).
#[must_use]
pub fn held_of_site(site: &Store, host: &str, limits: &Limits, now: u64) -> Option<Held> {
    loaded_of_site(site, host, limits, now).map(|loaded| Held::of(&loaded.facts))
}

/// The SHA-256 of the certificate that [`held_of_site`] reads.
#[must_use]
pub fn leaf_of_site(site: &Store, host: &str, limits: &Limits, now: u64) -> Option<[u8; 32]> {
    loaded_of_site(site, host, limits, now).map(|loaded| loaded.leaf_sha256)
}

fn loaded_of_site(site: &Store, host: &str, limits: &Limits, now: u64) -> Option<tls::Loaded> {
    let bytes = perm::read_capped(&site.bundle_file(), certs::bundle_cap(limits) as u64 + 1).ok()?;
    certs::check(&bytes, limits, Policy::Hybrid, now, Some(host)).ok()
}

/// The certificate of a site that is kept by ACME, as the renewer counts it: a file that is its own issuer (made by hand before the site was
/// put on ACME) serves, and is none that the authority gave, so the first one is still to be asked for.
#[must_use]
pub fn held_from_authority(held: Option<Held>) -> Option<Held> {
    held.filter(|held| !held.self_issued)
}

/// A few words for one row of `azproxy status --network` and `site list`, and whether the renewal is failing (a row to look at): `None`
/// for a site that is not kept by ACME.
#[must_use]
pub fn short_of_site(site: &Store, now: u64) -> Option<(String, bool)> {
    let host = site.site_name()?;
    let limits = Limits::default();
    if !site.acme_file().is_file() {
        let (provider, store) = provider_of(site, &limits)?;
        let (words, failing) = short_of_site(&store, now)?;
        // Whatever keeps the renewed one from coming here (a pass brings it within seconds), the row says so.
        let theirs = held_of_site(&store, &provider, &limits, now).map_or(0, |held| held.not_after);
        let late = held_of_site(site, &host, &limits, now).is_none_or(|held| held.not_after < theirs && State::load(&store).issued.saturating_add(3600) < now);
        let more = if failing { format!(" ({words})") } else if late { " (URGENT: the renewed one did not come)".to_string() } else { String::new() };
        return Some((format!("comes with {provider}{more}"), failing || late));
    }
    Settings::load(site).ok()?;
    let state = State::load(site);
    let held = held_from_authority(held_of_site(site, &host, &limits, now));
    let (words, failing) = short(now, held.as_ref(), &state);
    match orderer_of_site(site) {
        Some(orderer) if words == "renews by itself" => Some((format!("takes the certificate of {orderer}"), false)),
        _ => Some((words, failing)),
    }
}

/// The words of [`short_of_site`].
#[must_use]
pub fn short(now: u64, held: Option<&Held>, state: &State) -> (String, bool) {
    match (state.outcome, held) {
        (Outcome::Failed, Some(held)) => {
            let level = if held.not_after.saturating_sub(now) <= held.lifetime() / 6 { "URGENT" } else { "WARNING" };
            (format!("{level}: renewal failed {}", times(state.failures)), true)
        }
        (Outcome::Failed, None) => (format!("URGENT: no certificate, {} failed", times(state.failures)), true),
        (Outcome::Limit, _) => ("waiting for the CA's weekly limit".to_string(), false),
        (_, None) => ("asking for the first certificate".to_string(), false),
        (_, Some(_)) => ("renews by itself".to_string(), false),
    }
}

/// The sentence of the note for a site, when the site is kept by ACME and has a certificate in use or none, or has the certificate of
/// another site that is: `None` for every other site. This is what `azproxy status` shows on the line `cert note`.
#[must_use]
pub fn note_of_site(site: &Store, limits: &Limits, now: u64, held: Option<&Held>) -> Option<String> {
    let host = site.site_name()?;
    let is_out = held.and_then(|_| crate::cert_out::words(site, &host));
    if !site.acme_file().is_file() {
        let Some((provider, _)) = provider_of(site, limits) else { return is_out };
        let held = held.filter(|held| now < held.not_after)?;
        return Some(format!("{} left, serving. It is the certificate of {provider}, which names this host too and is renewed there.", days(held.not_after.saturating_sub(now) / DAY)));
    }
    let settings = Settings::load(site).ok()?;
    let state = State::load(site);
    let held = held.filter(|held| !held.self_issued);
    let note = note_with(&seed_of(site, &host), now, held, &state, &settings, limits, orderer_of_site(site).as_deref());
    // The note of a try that failed says when the next one is; without one the open request is said here.
    let open = held.is_some() && Request::is_open(site) && !matches!(state.outcome, Outcome::Failed | Outcome::Limit);
    let is_out = is_out.map_or_else(String::new, |words| format!(" {words}"));
    Some(format!("{note}{}{is_out}", if open { " Another one was asked for and is not there yet." } else { "" }))
}

#[cfg(test)]
#[path = "acme_site_test.rs"]
mod tests;

//! What the app of a site reaches outside of its sandbox, beside its database. The runner and its apps have no network but the loopback, so
//! there is a door for each thing that an app needs: a unix socket of the proxy ([`crate::door`]) that the runner passes a port of the
//! loopback on to, as it does for the database ([`crate::relay::front`]).
//!
//! - [`smtp`]: the mail of the app. The proxy hands it to the mail server that the owner set ([`settings`]); the app never sees that login.
//!
//! All apps of a server share the loopback of the runner, so a door asks for the password that only the app of its site was given. It is
//! made of a key that stays with the proxy and of the number of the version, so the proxy knows which version asks.
//!
//! What became of each mail is an [`outcome::Outcome`], and one line in the log of the site, with the domains of its recipients.

pub mod command;
pub mod outcome;
pub mod settings;
pub mod smtp;

use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, PoisonError, RwLock,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use azlin_sdt::Suite;
use azrun::outside::{DoorLink, Outside};
use zeroize::Zeroizing;

use self::{
    outcome::{Kind, Limit, No, Outcome},
    smtp::{Desk, Over},
};
use crate::{
    app,
    door::{Door, Most},
    line::counts::{Counts, Rate, Who},
    relay::{
        audit::{self, AuditEvent, AuditLog, Decision},
        service::made_secret,
    },
    server::Shared,
    store::Store,
    visitor::{
        access::Mail,
        mail::{Fault, Handing, Step},
        mail_tls,
    },
};

/// The secret from which the passwords of the doors are made; it never leaves the proxy.
static KEY: &str = "AZL_DOORS";
/// The apps of one site speak to the mail door on so many connections at once.
const MOST_MAIL: Most = Most { connections: 16, full: b"421 4.3.2 Too many connections\r\n" };
/// The log of the mails of a site: the bytes of one file, and the files that are kept.
const LOG_BYTES: u64 = 2 * 1024 * 1024;
const LOG_FILES: usize = 4;
/// A version that is not on the site any more may use the doors for so many seconds: its last requests end.
const STAYS: u64 = 3_600;
/// A mail server that was not reached is not tried again for this time.
const STAYS_AWAY: Duration = Duration::from_secs(60);
/// The lines that are read to know the mails of the last hour.
const MOST_LATELY: usize = 20_000;
/// The lines of the log in one hour for mails that were not sent.
const LINES: Rate = smtp::hour_of(2_000);

/// The user name with which version `version` signs in at a door.
fn user_of(version: u64) -> String {
    format!("v{version}")
}

/// The password of a version for the door `door`.
fn password_of(key: &str, door: &str, host: &str, version: u64) -> String {
    azlin_sdt::text::hex(&Suite::DEFAULT.digest(&[b"azl-door\0", key.as_bytes(), b"\0", door.as_bytes(), b"\0", host.as_bytes(), b"\0", version.to_string().as_bytes()]))
}

/// The version that signs in with this pair; `None` for one that no version of this site was given.
fn version_of(key: &str, door: &str, host: &str, user: &str, password: &str) -> Option<u64> {
    let version = user.strip_prefix('v')?.parse::<u64>().ok()?;
    (user == user_of(version) && smtp::same(password, &password_of(key, door, host, version))).then_some(version)
}

/// The ways out that the runner is told for a version of the site.
///
/// # Errors
///
/// A sentence when the key of the doors cannot be made.
pub(crate) fn link(store: &Store, host: &str, version: u64) -> Result<Outside, String> {
    let key = made_secret(store.proxy_root(), host, KEY)?;
    Ok(Outside { mail: DoorLink { socket: store.mail_socket(host), user: user_of(version), password: password_of(&key, "mail", host, version), port: None } })
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX))
}

/// The words of a mail server without the addresses in them: they are kept in a log.
fn without_addresses(words: &str) -> String {
    words.split(' ').map(|word| if word.contains('@') { "(an address)" } else { word }).collect::<Vec<_>>().join(" ")
}

/// How the log of a site says what became of a mail.
fn event_of(host: &str, over: &Over) -> AuditEvent {
    let decision = match &over.outcome {
        Outcome::Sent { .. } => Decision::Allow,
        Outcome::Refused(No::Door(_)) | Outcome::NotSetUp | Outcome::LimitReached(Limit::Recipients | Limit::Size) => Decision::Deny,
        Outcome::LimitReached(Limit::Hour) => Decision::Busy,
        Outcome::Refused(No::Server { .. }) | Outcome::Away { .. } | Outcome::Unreadable { .. } | Outcome::Unknown { .. } | Outcome::GivenUp => Decision::Error,
    };
    let detail = without_addresses(&over.outcome.detail());
    AuditEvent {
        site: host.to_string(),
        alias: "mail".to_string(),
        stmt: over.domains.join(" "),
        kind: over.outcome.kind().word().to_string(),
        decision,
        reason: detail,
        count: over.recipients as u64,
        // The recipients that were not taken.
        rows: over.refused as u64,
    }
}

/// The line for the log of the service.
fn line_of(host: &str, over: &Over) -> String {
    let to = if over.domains.is_empty() { "nobody".to_string() } else { format!("{} at {}", over.recipients, over.domains.join(", ")) };
    let detail = without_addresses(&over.outcome.detail());
    let to = if over.refused == 0 { to } else { format!("{to}, {} refused", over.refused) };
    format!("{host}: mail of version {} to {to}: {}{}{detail}", over.version, over.outcome.kind().word(), if detail.is_empty() { "" } else { ": " })
}

/// The versions whose app may use the doors.
#[derive(Clone, Default)]
struct Versions {
    /// When each of them was on the site last.
    seen: Arc<RwLock<BTreeMap<u64, u64>>>,
    /// The one that the runner has live ([`Shared::answering`]): it answers for the site, whatever the proxy wants to show.
    answering: Arc<AtomicU64>,
}

impl Versions {
    fn is_on(&self, version: u64) -> bool {
        (version != 0 && self.answering.load(Ordering::Relaxed) == version) || self.seen.read().unwrap_or_else(PoisonError::into_inner).contains_key(&version)
    }

    /// The versions that are on the site now. The others stay for a while.
    fn note(&self, shown: &[u64], now: u64) {
        let mut seen = self.seen.write().unwrap_or_else(PoisonError::into_inner);
        let answering = Some(self.answering.load(Ordering::Relaxed)).filter(|version| *version != 0);
        seen.extend(shown.iter().copied().chain(answering).map(|version| (version, now)));
        seen.retain(|_, last| now.saturating_sub(*last) <= STAYS);
    }
}

/// The doors of the app of one site, held by its loop.
#[derive(Default)]
pub struct Service {
    host: String,
    /// The key that the doors were opened with.
    key: Zeroizing<String>,
    versions: Versions,
    mail: Option<Door>,
    /// What was said last, so that a fault that stays is said once.
    said: String,
}

impl Service {
    /// One look, before the one at the app: the doors are open while the site has an app.
    pub fn look(&mut self, store: &Store, shared: &Shared, group: Option<u32>, now: u64, log: &mut dyn FnMut(&str)) {
        let shown = app::shown(shared, now);
        let Some(host) = shown.first().and_then(|site| app::host_of(site)) else {
            // A site that is still being loaded has no version yet: nothing is taken away from it.
            if shared.get().is_some() {
                *self = Service::default();
            }
            return;
        };
        if self.host != host {
            *self = Service { host, ..Service::default() };
        }
        match made_secret(store.proxy_root(), &self.host, KEY) {
            Ok(key) if self.key == key => {}
            // Another key, with which the apps are started again: the doors before close first.
            Ok(key) => *self = Service { host: std::mem::take(&mut self.host), key, ..Service::default() },
            // The doors that are open stay so.
            Err(why) => self.say(format!("the key of the doors is not there: {why}"), log),
        }
        if self.key.is_empty() {
            return;
        }
        self.versions.answering = Arc::clone(&shared.answering);
        self.versions.note(&shown.iter().map(|site| site.version).collect::<Vec<_>>(), now);
        if self.mail.as_ref().is_some_and(Door::in_place) {
            return;
        }
        // The one before closes first: it may be the same socket.
        self.mail = None;
        match self.open_mail(store, group) {
            Ok(door) => {
                self.mail = Some(door);
                self.said.clear();
            }
            Err(why) => self.say(format!("mail: the door for the app is not open: {why}"), log),
        }
    }

    fn say(&mut self, text: String, log: &mut dyn FnMut(&str)) {
        if text != self.said {
            log(&text);
            self.said = text;
        }
    }

    /// Who signs in at a door: a version of this site that is on it.
    fn login(&self, door: &'static str) -> smtp::Login {
        let (key, host, versions, said) = (self.key.clone(), self.host.clone(), self.versions.clone(), Counts::default());
        Arc::new(move |user, password| {
            let version = version_of(&key, door, &host, user, password)?;
            let is_on = versions.is_on(version);
            // Said once in an hour: its app runs, and nobody knows why it has no way out.
            if !is_on && said.spend(user, 1, &[(Who::Site, smtp::hour_of(1))], now_ms()).is_ok() {
                eprintln!("azproxy: {host}: {door}: version {version} is not on the site any more and is not let in");
            }
            is_on.then_some(version)
        })
    }

    /// Opens the mail door of the site.
    fn open_mail(&self, store: &Store, group: Option<u32>) -> Result<Door, String> {
        let journal = AuditLog::open(store.mail_log_file(), LOG_BYTES, LOG_FILES)?;
        let counts = Arc::new(Counts::default());
        // What went out in this hour before a new start of the proxy counts, too.
        for (at, recipients) in sent_lately(store, crate::clock::now()) {
            counts.add("mail", recipients, &[(Who::Site, smtp::hour_of(u64::MAX))], at.saturating_mul(1_000));
        }
        let (root, of_stand, of_over, lines) = (store.proxy_root().to_path_buf(), self.host.clone(), self.host.clone(), Arc::clone(&counts));
        let away = Arc::new(Mutex::new(None));
        let known_away = Arc::clone(&away);
        let desk = Desk {
            site: self.host.clone(),
            login: self.login("mail"),
            stand: Arc::new(move || settings::stand(&root, &of_stand)),
            away: Arc::new(move |server| away_lately(&known_away, server, Instant::now())),
            open: Arc::new(move |server| noted(&away, server, Handing::open(server, &|| mail_tls(&server.host)))),
            over: Arc::new(move |over| {
                if !is_written(&of_over, &lines, &over.outcome, now_ms()) {
                    return;
                }
                eprintln!("azproxy: {}", line_of(&of_over, over));
                if let Err(why) = journal.append(&event_of(&of_over, over), crate::clock::now()) {
                    eprintln!("azproxy: {of_over}: the log of the mails: {why}");
                }
            }),
            counts,
            now_ms: Arc::new(now_ms),
        };
        open_with(&store.mail_socket(&self.host), group, desk)
    }
}

/// Whether a mail gets its line in the log. One that somebody may have got always does, and the hour of the site is its limit. The others
/// have a limit of their own, so that an app that tries without an end fills no disk.
fn is_written(host: &str, lines: &Counts, outcome: &Outcome, now_ms: u64) -> bool {
    match outcome {
        Outcome::Sent { .. } | Outcome::Unknown { .. } => true,
        Outcome::Refused(_) | Outcome::Away { .. } | Outcome::NotSetUp | Outcome::Unreadable { .. } | Outcome::LimitReached(_) | Outcome::GivenUp => {
            let fits = lines.spend("line", 1, &[(Who::Site, LINES)], now_ms).is_ok();
            if !fits && lines.spend("left out", 1, &[(Who::Site, smtp::hour_of(1))], now_ms).is_ok() {
                eprintln!("azproxy: {host}: more than {} mails were not sent in this hour: the others of them have no line", LINES.most);
            }
            fits
        }
    }
}

/// The recipients of this hour and of the one before, from the log: when, and how many. The oldest come first, as they were counted.
fn sent_lately(store: &Store, now: u64) -> Vec<(u64, u64)> {
    let file = store.mail_log_file();
    if !file.is_file() {
        return Vec::new();
    }
    match audit::newest(&file, MOST_LATELY) {
        Ok(lines) => lines.iter().rev().filter(|line| now.saturating_sub(line.ts) < 7_200 && matches!(Kind::of_word(&line.kind), Some(Kind::Sent | Kind::Unknown))).map(|line| (line.ts.min(now), line.count)).collect(),
        Err(why) => {
            eprintln!("azproxy: the mails of the last hour are not known: {why}");
            Vec::new()
        }
    }
}

/// A mail server that was not reached a moment ago.
struct Away {
    at: Instant,
    host: String,
    port: u16,
    why: String,
}

/// Whether the mail server was not reached a moment ago. Nobody tries it then: each app that waits for it holds one of the places of its
/// site.
fn away_lately(away: &Mutex<Option<Away>>, server: &Mail, now: Instant) -> Option<Fault> {
    let lately = away.lock().unwrap_or_else(PoisonError::into_inner);
    let one = lately.as_ref().filter(|one| one.host == server.host && one.port == server.port && now.saturating_duration_since(one.at) < STAYS_AWAY)?;
    Some(Fault::Away { step: Step::Connect, why: one.why.clone() })
}

/// Notes a mail server that was not reached.
fn noted<T>(away: &Mutex<Option<Away>>, server: &Mail, opened: Result<T, Fault>) -> Result<T, Fault> {
    if let Err(Fault::Away { step: Step::Connect, why }) = &opened {
        *away.lock().unwrap_or_else(PoisonError::into_inner) = Some(Away { at: Instant::now(), host: server.host.clone(), port: server.port, why: why.clone() });
    }
    opened
}

fn open_with(socket: &Path, group: Option<u32>, desk: Desk) -> Result<Door, String> {
    Door::open(socket, group, "azl-mail", MOST_MAIL, Arc::new(move |stream, guest| smtp::serve(&stream, guest, &desk)))
}

#[cfg(test)]
#[path = "outside_test.rs"]
mod tests;

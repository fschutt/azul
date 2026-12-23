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
    path::Path,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use azlin_sdt::Suite;
use azrun::outside::{DoorLink, Outside};

use self::{
    outcome::{Limit, No, Outcome},
    smtp::{Desk, Over},
};
use crate::{
    app,
    door::{Door, Most},
    line::counts::{Counts, Rate, Who},
    relay::{
        audit::{AuditEvent, AuditLog, Decision},
        service::made_secret,
    },
    server::Shared,
    store::Store,
    visitor::{mail::Handing, mail_tls},
};

/// The secret from which the passwords of the doors are made; it never leaves the proxy.
static KEY: &str = "AZL_DOORS";
/// The apps of one site speak to the mail door on so many connections at once.
const MOST_MAIL: Most = Most { connections: 16, full: b"421 4.3.2 Too many connections\r\n" };
/// The log of the mails of a site: the bytes of one file, and the files that are kept.
const LOG_BYTES: u64 = 2 * 1024 * 1024;
const LOG_FILES: usize = 4;
/// The lines of the log in one hour. An app that tries without an end fills no disk with them.
const LINES: Rate = Rate::new(2_000, 3_600);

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
        rows: 0,
    }
}

/// The line for the log of the service.
fn line_of(host: &str, over: &Over) -> String {
    let to = if over.domains.is_empty() { "nobody".to_string() } else { format!("{} at {}", over.recipients, over.domains.join(", ")) };
    let detail = without_addresses(&over.outcome.detail());
    format!("{host}: mail of version {} to {to}: {}{}{detail}", over.version, over.outcome.kind().word(), if detail.is_empty() { "" } else { ": " })
}

/// The doors of the app of one site, held by its loop.
#[derive(Default)]
pub struct Service {
    host: String,
    mail: Option<Door>,
    /// What was said last, so that a fault that stays is said once.
    said: String,
}

impl Service {
    /// One look, before the one at the app: the doors are open while the site has an app.
    pub fn look(&mut self, store: &Store, shared: &Shared, group: Option<u32>, now: u64, log: &mut dyn FnMut(&str)) {
        // A site that is still being loaded has no version yet: nothing is taken away from it.
        if shared.get().is_none() {
            return;
        }
        let Some(host) = app::shown(shared, now).first().and_then(|site| app::host_of(site)) else {
            *self = Service::default();
            return;
        };
        if self.host == host && self.mail.as_ref().is_some_and(Door::in_place) {
            return;
        }
        // The one before closes first: it may be the same socket.
        self.mail = None;
        self.host.clone_from(&host);
        match open_mail(store, &host, group) {
            Ok(door) => {
                self.mail = Some(door);
                self.said.clear();
            }
            Err(why) if why != self.said => {
                log(&format!("mail: the door for the app is not open: {why}"));
                self.said = why;
            }
            Err(_) => {}
        }
    }
}

/// Opens the mail door of a site.
fn open_mail(store: &Store, host: &str, group: Option<u32>) -> Result<Door, String> {
    let key = made_secret(store.proxy_root(), host, KEY)?;
    let journal = AuditLog::open(store.mail_log_file(), LOG_BYTES, LOG_FILES)?;
    let (root, site, counts) = (store.proxy_root().to_path_buf(), host.to_string(), Arc::new(Counts::default()));
    let lines = Arc::clone(&counts);
    let (of_login, of_stand, of_over) = (site.clone(), site.clone(), site.clone());
    let desk = Desk {
        site,
        login: Arc::new(move |user, password| version_of(&key, "mail", &of_login, user, password)),
        stand: Arc::new(move || settings::stand(&root, &of_stand)),
        open: Arc::new(|server| Handing::open(server, &|| mail_tls(&server.host))),
        over: Arc::new(move |over| {
            if lines.spend("line", 1, &[(Who::Site, LINES)], now_ms()).is_err() {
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
    open_with(&store.mail_socket(host), group, desk)
}

fn open_with(socket: &Path, group: Option<u32>, desk: Desk) -> Result<Door, String> {
    Door::open(socket, group, "azl-mail", MOST_MAIL, Arc::new(move |stream| smtp::serve(&stream, &desk)))
}

#[cfg(test)]
#[path = "outside_test.rs"]
mod tests;

//! What the app of a site reaches outside of its sandbox, beside its database. The runner and its apps have no network but the loopback, so
//! there is a door for each thing that an app needs: a unix socket of the proxy ([`crate::door`]) that the runner passes a port of the
//! loopback on to, as it does for the database ([`crate::relay::front`]).
//!
//! - [`smtp`]: the mail of the app. The proxy hands it to the mail server that the owner set ([`settings`]); the app never sees that login.
//! - [`hosts`]: the hosts that the version names in `run.reach`, which the owner let on the site with the version. It is open while a version
//!   that is on the site names one.
//!
//! All apps of a server share the loopback of the runner, so a door asks for the password that only the app of its site was given. It is
//! made of a key that stays with the proxy, of the number of the version and of what it was started as, for the site or as a preview
//! ([`Caller`]), so the proxy knows whose process asks.
//!
//! The mails of a preview go nowhere, unless the owner wants them to ([`settings::Previews`], [`held`]). The process of a preview never becomes
//! the one of the site: a version that changes its place starts again with the login of the new one ([`crate::app`]), and until then a mail of
//! which nobody can say whose it is gets a refusal that says so ([`Whose::NotKnown`]).
//!
//! What became of each mail is an [`outcome::Outcome`], and one line in the log of the site, with the domains of its recipients.

pub mod command;
mod held;
pub mod hosts;
pub mod hosts_command;
pub mod outcome;
pub mod settings;
pub mod smtp;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, PoisonError, RwLock,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use azlin_sdt::Suite;
use azrun::outside::{DoorLink, Hosts, Outside};
use zeroize::Zeroizing;

use self::{
    hosts::Listed,
    outcome::{Kind, Limit, No, Outcome},
    smtp::{Desk, Over},
};
use crate::{
    app,
    door::{Door, Most},
    edge::Rate,
    functions::reach::connect_public,
    line::counts::{Counts, Who},
    relay::{
        audit::{self, AuditEvent, AuditLog, Decision},
        store::made_secret,
    },
    server::{OnShow, Shared, Stands},
    site::Site,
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
/// The apps of one site have so many connections to hosts at once.
const MOST_HOSTS: Most = Most { connections: 32, full: b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n" };
/// A host that was refused is written down once in this time, and no more than so many of them for one version.
const REFUSED_EVERY: u64 = 3_600;
const MOST_REFUSED: usize = 64;
/// The log of the mails of a site, and the one of its hosts: the bytes of one file, and the files that are kept.
const LOG_BYTES: u64 = 2 * 1024 * 1024;
const LOG_FILES: usize = 4;
/// A version that is not on the site any more may use the doors for so many seconds: its last requests end.
const STAYS: u64 = 3_600;
/// So many seconds after a version left the site, its preview may still have a request of a visitor of the site: longer than the runner takes to
/// end a process.
const SETTLES: u64 = 60;
/// So many seconds after a version left the site, the last request of a visitor of the site is over (`drain_seconds` goes up to it).
const DRAINS: u64 = 600;
/// A mail server that was not reached is not tried again for this time.
const STAYS_AWAY: Duration = Duration::from_secs(60);
/// The lines that are read to know the mails of the last hour.
const MOST_LATELY: usize = 20_000;
/// The lines of the log in one hour for mails that were not sent.
const LINES: Rate = smtp::hour_of(2_000);

/// The app that signs in at a door: a version, and what its process was started as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caller {
    pub(crate) version: u64,
    pub(crate) started: Stands,
}

/// Whose mail it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub(crate) enum Whose {
    Site,
    Preview,
    /// Of a preview whose version is on the site, or was a moment ago: it may be the mail of a visitor of the site or of somebody who tries it.
    NotKnown,
}

impl Caller {
    /// The user name with which it signs in.
    fn user(self) -> String {
        match self.started {
            Stands::OnSite => format!("v{}", self.version),
            Stands::Preview => format!("p{}", self.version),
        }
    }

    /// The one that has this user name, whatever its password is.
    fn of_user(user: &str) -> Option<Caller> {
        let (started, number) = match user.split_at_checked(1)? {
            ("v", number) => (Stands::OnSite, number),
            ("p", number) => (Stands::Preview, number),
            _ => return None,
        };
        Some(Caller { version: number.parse().ok()?, started }).filter(|caller| caller.user() == user)
    }

    /// Its password for the door `door`.
    fn password(self, key: &str, door: &str, host: &str) -> String {
        azlin_sdt::text::hex(&Suite::DEFAULT.digest(&[b"azl-door\0", key.as_bytes(), b"\0", door.as_bytes(), b"\0", host.as_bytes(), b"\0", self.user().as_bytes()]))
    }

    /// The one that signs in with this pair; `None` for a pair that no app of this site was given.
    fn of(key: &str, door: &str, host: &str, user: &str, password: &str) -> Option<Caller> {
        Caller::of_user(user).filter(|caller| smtp::same(password, &caller.password(key, door, host)))
    }
}

/// The hosts that the signed file of a version names.
pub(crate) fn hosts_of(site: &Site) -> &[String] {
    site.meta.as_ref().and_then(|meta| meta.run.as_ref()).map_or(&[], |run| run.reach.as_slice())
}

/// The hosts of a version that this program holds no more, from its folder. Two folders with one number (a preview had it before) are no answer.
fn hosts_on_disk(store: &Store, version: u64) -> Vec<String> {
    let mut folders = store.versions().into_iter().filter(|name| name.split('-').next().and_then(|number| number.parse().ok()) == Some(version));
    let (Some(name), None) = (folders.next(), folders.next()) else { return Vec::new() };
    match crate::site::meta_in(&store.versions_dir().join(&name)) {
        Ok(meta) => meta.run.map(|run| run.reach).unwrap_or_default(),
        Err(why) => {
            eprintln!("azproxy: the hosts of version {version} are not known: {}", why.message);
            Vec::new()
        }
    }
}

/// The ways out that the runner is told for a version of the site that starts as `started` and names these hosts.
///
/// # Errors
///
/// A sentence when the key of the doors cannot be made.
pub(crate) fn link(store: &Store, host: &str, version: u64, started: Stands, names: &[String]) -> Result<Outside, String> {
    let key = made_secret(store.proxy_root(), host, KEY)?;
    let caller = Caller { version, started };
    let door = |word: &str, socket| DoorLink { socket, user: caller.user(), password: caller.password(&key, word, host), port: None };
    let hosts = (!names.is_empty()).then(|| Hosts { door: door("hosts", store.hosts_socket(host)), names: names.to_vec() });
    Ok(Outside { mail: door("mail", store.mail_socket(host)), hosts })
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
        Outcome::Held { .. } | Outcome::Refused(No::Door(_)) | Outcome::NotSetUp | Outcome::LimitReached(Limit::Recipients | Limit::Size) => Decision::Deny,
        Outcome::LimitReached(Limit::Hour) => Decision::Busy,
        Outcome::Refused(No::Server { .. }) | Outcome::Changing | Outcome::Away { .. } | Outcome::Unreadable { .. } | Outcome::Unknown { .. } | Outcome::GivenUp => Decision::Error,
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

/// Whether visitors have something, by the looks of the loop. Two looks may be a day apart (`poll-seconds`), so no time counts from a look that
/// found it there: it may have been there until a moment ago.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    Never,
    /// At the last look.
    Now,
    /// Not any more since the look at this time.
    Until(u64),
}

impl Shown {
    /// What a look at `now` makes of it that finds it no more.
    fn gone(self, now: u64) -> Shown {
        match self {
            Shown::Now => Shown::Until(now),
            before @ (Shown::Never | Shown::Until(_)) => before,
        }
    }

    /// Whether they had it at `now` or at most so many seconds before.
    fn within(self, seconds: u64, now: u64) -> bool {
        match self {
            Shown::Never => false,
            Shown::Now => true,
            Shown::Until(at) => now.saturating_sub(at) <= seconds,
        }
    }
}

/// A version whose app may use the doors.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Version {
    /// To anybody.
    shown: Shown,
    /// To all visitors; [`Shown::Never`] for one that was a preview only.
    on_site: Shown,
    /// The hosts that its app reaches.
    hosts: Vec<String>,
}

/// The versions whose app may use the doors.
#[derive(Clone, Default)]
struct Versions {
    seen: Arc<RwLock<BTreeMap<u64, Version>>>,
    /// The one that the runner has live ([`Shared::answering`]): it answers for the site, whatever the proxy wants to show.
    answering: Arc<AtomicU64>,
    on_show: OnShow,
}

impl Versions {
    /// Whether the runner has this version live.
    fn answers(&self, version: u64) -> bool {
        version != 0 && self.answering.load(Ordering::Relaxed) == version
    }

    /// How it stands on the site by the last look.
    fn on_site(&self, version: u64) -> Shown {
        self.seen.read().unwrap_or_else(PoisonError::into_inner).get(&version).map_or(Shown::Never, |one| one.on_site)
    }

    /// Whether visitors of the site get this version at `now`, whatever the last look saw.
    fn is_on_site(&self, version: u64, now: u64) -> bool {
        self.answers(version) || self.on_show.stands(version, now) == Some(Stands::OnSite)
    }

    /// Whether an app that signs in is one that visitors are shown, or were until a moment ago.
    fn lets_in(&self, caller: Caller, now: u64) -> bool {
        match caller.started {
            Stands::OnSite => self.is_on_site(caller.version, now) || self.on_site(caller.version).within(STAYS, now),
            Stands::Preview => self.answers(caller.version) || self.seen.read().unwrap_or_else(PoisonError::into_inner).contains_key(&caller.version),
        }
    }

    /// Whose mail an app hands over. A process that was started for the site has the requests of its visitors, also the last ones after the
    /// version has left it; when it still runs after them, the ones that it gets are of a preview. The process of a preview has no visitor of the
    /// site, except while its version changes its place.
    fn whose(&self, caller: Caller, now: u64) -> Whose {
        let (is_on, on_site) = (self.is_on_site(caller.version, now), self.on_site(caller.version));
        match caller.started {
            Stands::OnSite if is_on || on_site.within(DRAINS, now) || self.on_show.stands(caller.version, now) != Some(Stands::Preview) => Whose::Site,
            Stands::Preview if !is_on && !on_site.within(SETTLES, now) => Whose::Preview,
            Stands::OnSite | Stands::Preview => Whose::NotKnown,
        }
    }

    /// The versions that visitors have now. The others stay for a while.
    /// `hosts` gives the ones of a version that is in none of the pictures: after a new start only its folder has them.
    fn note(&self, shown: &[(u64, Stands, Vec<String>)], now: u64, hosts: &dyn Fn(u64) -> Vec<String>) {
        let mut seen = self.seen.write().unwrap_or_else(PoisonError::into_inner);
        for one in seen.values_mut() {
            (one.shown, one.on_site) = (one.shown.gone(now), one.on_site.gone(now));
        }
        for (version, stands, hosts) in shown {
            let on_site = match stands {
                Stands::OnSite => Shown::Now,
                Stands::Preview => seen.get(version).map_or(Shown::Never, |one| one.on_site),
            };
            seen.insert(*version, Version { shown: Shown::Now, on_site, hosts: hosts.clone() });
        }
        match self.answering.load(Ordering::Relaxed) {
            0 => {}
            version => {
                let one = seen.entry(version).or_insert_with(|| Version { shown: Shown::Now, on_site: Shown::Now, hosts: hosts(version) });
                (one.shown, one.on_site) = (Shown::Now, Shown::Now);
            }
        }
        seen.retain(|_, version| version.shown.within(STAYS, now));
    }

    /// Whether a version names this host.
    fn listed(&self, version: u64, name: &str) -> Listed {
        match self.seen.read().unwrap_or_else(PoisonError::into_inner).get(&version) {
            None => Listed::OldVersion,
            Some(version) if version.hosts.iter().any(|one| one == name) => Listed::Yes,
            Some(_) => Listed::No,
        }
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
    hosts: Option<Door>,
    /// The lists that are written down since this program runs; `None` when none are.
    noted: Option<BTreeMap<u64, Vec<String>>>,
    /// What was said last, so that a fault that stays is said once.
    said: String,
}

impl Service {
    /// One look, before the one at the app: the doors are open while the site has an app.
    pub fn look(&mut self, store: &Store, shared: &Shared, group: Option<u32>, now: u64, log: &mut dyn FnMut(&str)) {
        let shown = app::standing(shared, now);
        let Some(host) = shown.first().and_then(|(site, _)| app::host_of(site)) else {
            // A site that is still being loaded has no version yet: nothing is taken away from it.
            if shared.get().is_some() {
                // The list of the owner may be the one of an app that was here before.
                *self = Service { host: std::mem::take(&mut self.host), noted: self.noted.take(), said: std::mem::take(&mut self.said), ..Service::default() };
                match self.note(store) {
                    Ok(()) => self.said.clear(),
                    Err(why) => self.say(why, log),
                }
            }
            return;
        };
        if self.host != host {
            *self = Service { host, ..Service::default() };
        }
        let mut why = Vec::new();
        match made_secret(store.proxy_root(), &self.host, KEY) {
            Ok(key) if self.key == key => {}
            // Another key, with which the apps are started again: the doors before close first.
            Ok(key) => *self = Service { host: std::mem::take(&mut self.host), key, ..Service::default() },
            // The doors that are open stay so.
            Err(text) => why.push(format!("the key of the doors is not there: {text}")),
        }
        if self.key.is_empty() {
            self.say(why.join("; "), log);
            return;
        }
        (self.versions.answering, self.versions.on_show) = (Arc::clone(&shared.answering), shared.on_show());
        self.versions.note(&shown.iter().map(|(site, stands)| (site.version, *stands, hosts_of(site).to_vec())).collect::<Vec<_>>(), now, &|version| hosts_on_disk(store, version));
        why.extend(self.note(store).err());
        if !self.mail.as_ref().is_some_and(Door::in_place) {
            // The one before closes first: it may be the same socket.
            self.mail = None;
            self.mail = self.open_mail(store, group).map_err(|text| why.push(format!("mail: the door for the app is not open: {text}"))).ok();
        }
        if self.lists().is_empty() {
            self.hosts = None;
        } else if !self.hosts.as_ref().is_some_and(Door::in_place) {
            self.hosts = None;
            self.hosts = self.open_hosts(store, group).map_err(|text| why.push(format!("hosts: the door for the app is not open: {text}"))).ok();
        }
        if why.is_empty() {
            self.said.clear();
        } else {
            self.say(why.join("; "), log);
        }
    }

    /// The versions that reach a host, and their hosts.
    fn lists(&self) -> BTreeMap<u64, Vec<String>> {
        self.versions.seen.read().unwrap_or_else(PoisonError::into_inner).iter().filter(|(_, version)| !version.hosts.is_empty()).map(|(number, version)| (*number, version.hosts.clone())).collect()
    }

    /// Writes down which hosts each version reaches, for the owner who asks ([`hosts_command`]). The door does not read it.
    /// One that could not be written is tried again at the next look.
    fn note(&mut self, store: &Store) -> Result<(), String> {
        let lists = self.lists();
        if self.noted.as_ref() == Some(&lists) {
            return Ok(());
        }
        self.noted = None;
        hosts_command::note(store, &lists).map_err(|why| format!("hosts: the list for the owner is not written: {}", why.message))?;
        self.noted = Some(lists);
        Ok(())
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
            let caller = Caller::of(&key, door, &host, user, password)?;
            let is_on = versions.lets_in(caller, crate::clock::now());
            // Said once in an hour: its app runs, and nobody knows why it has no way out.
            if !is_on && said.spend(user, 1, &[(Who::Site, smtp::hour_of(1))], now_ms()).is_ok() {
                eprintln!("azproxy: {host}: {door}: version {} is not on the site any more and is not let in", caller.version);
            }
            is_on.then_some(caller)
        })
    }

    /// Opens the mail door of the site.
    fn open_mail(&self, store: &Store, group: Option<u32>) -> Result<Door, String> {
        let journal = Journal { host: self.host.clone(), of: "mails", file: store.mail_log_file(), log: Mutex::default() };
        let counts = Arc::new(Counts::default());
        // What went out in this hour before a new start of the proxy counts, too.
        for (at, recipients) in sent_lately(store, crate::clock::now()) {
            counts.add("mail", recipients, &[(Who::Site, smtp::hour_of(u64::MAX))], at.saturating_mul(1_000));
        }
        let (root, of_stand, of_over, lines) = (store.proxy_root().to_path_buf(), self.host.clone(), self.host.clone(), Arc::clone(&counts));
        let away = Arc::new(Mutex::new(None));
        let known_away = Arc::clone(&away);
        let (versions, held_in, counting) = (self.versions.clone(), store.clone(), Mutex::new(()));
        let desk = Desk {
            site: self.host.clone(),
            login: self.login("mail"),
            stand: Arc::new(move || settings::stand(&root, &of_stand)),
            whose: Arc::new(move |caller| versions.whose(caller, crate::clock::now())),
            away: Arc::new(move |server| away_lately(&known_away, server, Instant::now())),
            open: Arc::new(move |server| noted(&away, server, Handing::open(server, &|| mail_tls(&server.host)))),
            over: Arc::new(move |over| {
                if let Outcome::Held { to } = &over.outcome {
                    let _one = counting.lock().unwrap_or_else(PoisonError::into_inner);
                    if let Err(why) = held::add(&held_in, over.version, to, crate::clock::now()) {
                        eprintln!("azproxy: {of_over}: a mail of a preview is not counted: {}", why.message);
                    }
                }
                if !is_written(&of_over, &lines, &over.outcome, now_ms()) {
                    return;
                }
                eprintln!("azproxy: {}", line_of(&of_over, over));
                journal.append(&event_of(&of_over, over), crate::clock::now());
            }),
            counts,
            now_ms: Arc::new(now_ms),
        };
        open_with(&store.mail_socket(&self.host), group, desk)
    }
}

impl Service {
    /// Opens the host door of the site.
    fn open_hosts(&self, store: &Store, group: Option<u32>) -> Result<Door, String> {
        let journal = Journal { host: self.host.clone(), of: "hosts", file: store.hosts_log_file(), log: Mutex::default() };
        let (site, versions, lately) = (self.host.clone(), self.versions.clone(), Mutex::new(Lately::default()));
        let desk = hosts::Desk {
            login: self.login("hosts"),
            listed: Arc::new(move |version, name| versions.listed(version, name)),
            connect: Arc::new(|name: &str, port: u16, wait: Duration| connect_public(name, port, wait)),
            refused: Arc::new(move |refused| {
                // An app that asks for its own pages is no news for the owner.
                if refused.host == site && refused.no == hosts::No::NotListed {
                    return;
                }
                let now = crate::clock::now();
                match lately.lock().unwrap_or_else(PoisonError::into_inner).look(refused, now) {
                    Seen::First => {}
                    Seen::Before | Seen::LeftOut => return,
                    Seen::FirstLeftOut => {
                        eprintln!("azproxy: {site}: version {} asked for more than {MOST_REFUSED} hosts in this hour that it does not get to: the others of them have no line", refused.version);
                        return;
                    }
                }
                eprintln!("azproxy: {site}: version {} asked for {:?}: {}", refused.version, refused.host, refused.no);
                let event = AuditEvent { site: site.clone(), alias: "hosts".to_string(), stmt: refused.host.clone(), kind: refused.no.kind().word().to_string(), decision: Decision::Deny, reason: refused.no.to_string(), count: 1, rows: 0 };
                journal.append(&event, now);
            }),
        };
        Door::open(&store.hosts_socket(&self.host), group, "azl-hosts", MOST_HOSTS, Arc::new(move |stream, guest| hosts::serve(&stream, guest, &desk)))
    }
}

/// The log of a door, for the owner. A damaged one keeps no app from its mail or its hosts: each line stands in the log of the proxy as well.
struct Journal {
    host: String,
    of: &'static str,
    file: PathBuf,
    /// Opened with its first line, and again after a fault, so that one that is mended goes on by itself.
    log: Mutex<Option<AuditLog>>,
}

impl Journal {
    fn append(&self, event: &AuditEvent, now: u64) {
        let mut held = self.log.lock().unwrap_or_else(PoisonError::into_inner);
        let opened = held.take().map_or_else(|| AuditLog::open(self.file.clone(), LOG_BYTES, LOG_FILES), Ok);
        match opened.and_then(|log| log.append(event, now).map(|_| log)) {
            Ok(log) => *held = Some(log),
            Err(why) => eprintln!("azproxy: {}: the log of the {} is not written: {why}", self.host, self.of),
        }
    }
}

/// What was refused lately, so that an app that asks again and again writes one line.
#[derive(Default)]
struct Lately {
    since: u64,
    /// The hosts of each version, so that a preview uses up no line of the live one.
    told: BTreeMap<u64, Told>,
}

#[derive(Default)]
struct Told {
    hosts: BTreeSet<(String, hosts::Kind)>,
    has_left_out: bool,
}

/// How often a host was refused in this hour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
enum Seen {
    First,
    Before,
    /// There is no room for more of them: the first time, and every other one.
    FirstLeftOut,
    LeftOut,
}

impl Lately {
    fn look(&mut self, refused: &hosts::Refused, now: u64) -> Seen {
        if now.saturating_sub(self.since) >= REFUSED_EVERY {
            (self.since, self.told) = (now, BTreeMap::new());
        }
        let told = self.told.entry(refused.version).or_default();
        let one = (refused.host.clone(), refused.no.kind());
        if told.hosts.contains(&one) {
            return Seen::Before;
        }
        if told.hosts.len() < MOST_REFUSED {
            told.hosts.insert(one);
            return Seen::First;
        }
        if std::mem::replace(&mut told.has_left_out, true) { Seen::LeftOut } else { Seen::FirstLeftOut }
    }
}

/// Whether a mail gets its line in the log. One that somebody may have got always does, and the hour of the site is its limit. The others
/// have a limit of their own, so that an app that tries without an end fills no disk, and the ones of the previews have another one, so that a
/// preview uses up no line of the site.
fn is_written(host: &str, lines: &Counts, outcome: &Outcome, now_ms: u64) -> bool {
    let (line, left_out, what) = match outcome {
        Outcome::Sent { .. } | Outcome::Unknown { .. } => return true,
        Outcome::Held { .. } => ("held line", "held left out", "mails of previews were held"),
        Outcome::Refused(_) | Outcome::Changing | Outcome::Away { .. } | Outcome::NotSetUp | Outcome::Unreadable { .. } | Outcome::LimitReached(_) | Outcome::GivenUp => ("line", "left out", "mails were not sent"),
    };
    let fits = lines.spend(line, 1, &[(Who::Site, LINES)], now_ms).is_ok();
    if !fits && lines.spend(left_out, 1, &[(Who::Site, smtp::hour_of(1))], now_ms).is_ok() {
        eprintln!("azproxy: {host}: more than {} {what} in this hour: the others of them have no line", LINES.most);
    }
    fits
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

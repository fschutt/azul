//! The relay of a site while the proxy runs: made from the configuration in `sites/HOST/relay/`, made again when a file of it changes,
//! ended when the configuration goes. The loop of the site calls [`Service::look`] with each look, before it looks at the app, so the door
//! of the relay is open before an app is announced that needs it.
//!
//! A relay that has a configuration and no working database is there all the same: the app is told why by its driver, `state/relay.txt`
//! says it to the owner, and a database that comes back is found within seconds without a restart of anything.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, PoisonError, Weak,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};

use azrun::plan::RelayLink;
use zeroize::Zeroizing;

use super::{
    audit::AuditLog,
    backend::{BackendConfig, BackendKind},
    build_pool_with,
    command::{write_secret, APP_SECRET, CA_FILE},
    front::{Front, Target, APP_USER},
    mysql::Dialer,
    store::{self, BrowserAccess, RelayConfig, RelayMode, WritePolicy},
    visitor_rules, PackageLimits, Relay,
};
use crate::{
    answers::{Answers, OwnersWord},
    config::NetworkPages,
    kept::{Rests, RESTS_IN_TURN_SECONDS, RESTS_SECONDS},
    peers::told::Hears,
    server::Shared,
    service_state::{ServiceState, Word},
    site::Site,
    sqlgate::allowlist::Allowlist,
    store::Store,
    traffic::Timed,
};

/// How often a database that answers is asked, and one that does not.
const CHECK_EVERY: Duration = Duration::from_secs(30);
const CHECK_AGAIN: Duration = Duration::from_secs(5);
/// How often the numbers of the kept answers are written down.
const COUNT_EVERY: Duration = Duration::from_secs(15);
/// A site has visitors when somebody got a page in this time.
const VISITED_SECONDS: u64 = 900;
/// How often what the audit log sums up is brought to the disk.
const FLUSH_EVERY: Duration = Duration::from_secs(10);

/// How long the relay waits before it tries again what failed for a reason outside its files (a full disk, a socket in use), and the most
/// this grows to: each try costs time and lines in the log.
const TRY_AGAIN: Duration = Duration::from_secs(2);
const TRY_AGAIN_MOST: Duration = Duration::from_secs(30);

/// How the app of a site gets to the database that the site has.
#[derive(Clone, Debug)]
pub enum AppWay {
    /// Through the door of the relay.
    Door(RelayLink),
    /// Not at all: libSQL, and a relay for handles only, are for the visitors.
    Apart,
    /// It should, and cannot, and why. An app that runs is left alone then, and none is started: it would run on whatever it finds, a new
    /// and empty file of SQLite, or the contents from before the site had a database.
    Shut(String),
}

/// The relay of a site as the listener and the loop of the app see it.
pub struct SiteRelay {
    /// The way of the visitors; `None` while the configuration cannot be used.
    visitors: Option<Arc<Relay>>,
    app: AppWay,
}

impl SiteRelay {
    /// The relay of a site whose app does not use it.
    #[cfg(test)]
    pub(crate) fn for_visitors(relay: Arc<Relay>) -> SiteRelay {
        SiteRelay { visitors: Some(relay), app: AppWay::Apart }
    }

    /// The relay of a site whose database cannot be used and whose door is not open.
    #[cfg(test)]
    pub(crate) fn nobody() -> SiteRelay {
        SiteRelay { visitors: None, app: AppWay::Shut("a test".to_string()) }
    }

    /// The relay of a site whose app has this way.
    #[cfg(test)]
    pub(crate) fn with_app(link: RelayLink) -> SiteRelay {
        SiteRelay { visitors: None, app: AppWay::Door(link) }
    }

    /// How the app gets to the database.
    #[must_use]
    pub fn way(&self) -> &AppWay {
        &self.app
    }

    #[must_use]
    pub fn visitors(&self) -> Option<&Arc<Relay>> {
        self.visitors.as_ref()
    }

    /// The answers that are kept for the pages of the app.
    #[must_use]
    pub fn answers(&self) -> Option<Arc<Answers>> {
        self.visitors.as_ref()?.answers().cloned()
    }

    #[must_use]
    pub fn app(&self) -> Option<&RelayLink> {
        match &self.app {
            AppWay::Door(link) => Some(link),
            _ => None,
        }
    }
}

impl std::fmt::Debug for SiteRelay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SiteRelay").field("visitors", &self.visitors.is_some()).field("app", &self.app).finish()
    }
}

/// The files that a relay is made from, with their dates and sizes.
type Stamp = Vec<(PathBuf, Option<(SystemTime, u64)>)>;

fn stamp(files: &[PathBuf]) -> Stamp {
    files.iter().map(|path| (path.clone(), std::fs::metadata(path).ok().and_then(|meta| Some((meta.modified().ok()?, meta.len()))))).collect()
}

/// What the thread of a relay finds out: whether the database answers.
#[derive(Default)]
struct Found {
    /// `None` before the first answer.
    health: Mutex<Option<Result<(), String>>>,
    /// Why no statement of a visitor runs with the user of the database.
    against: Mutex<Option<String>>,
}

/// The thread that asks the database now and then, closes connections that nobody needs, and brings the audit log to the disk.
struct Keeper {
    stop: Arc<AtomicBool>,
    found: Arc<Found>,
    thread: Option<JoinHandle<()>>,
}

impl Keeper {
    fn start(relay: &Arc<Relay>, target: Option<Arc<Target>>, visitors: bool) -> Result<Keeper, String> {
        let (stop, found) = (Arc::new(AtomicBool::new(false)), Arc::new(Found::default()));
        let thread = thread::Builder::new()
            .name("azl-relay-keeper".to_string())
            .spawn({
                let (relay, stop, found) = (Arc::clone(relay), Arc::clone(&stop), Arc::clone(&found));
                move || {
                    let (mut next_check, mut next_flush) = (Instant::now(), Instant::now() + FLUSH_EVERY);
                    // A database that answered is not asked while nobody visits the site: who comes, comes with questions of his own.
                    let mut is_quiet = false;
                    while !stop.load(Ordering::SeqCst) {
                        if target.as_ref().is_some_and(|target| target.take_failed()) {
                            next_check = next_check.min(Instant::now());
                            is_quiet = false;
                        }
                        if is_quiet && Instant::now() >= next_check {
                            next_check = Instant::now() + CHECK_EVERY;
                            is_quiet = relay.answers().is_some_and(|answers| !answers.is_visited());
                        } else if Instant::now() >= next_check {
                            let check = || target.as_ref().map_or_else(|| relay.check_backend(), Target::check);
                            // A connection that rested ends when the server starts again: a new one says whether it is there.
                            let answer = check().or_else(|error| if matches!(error, super::backend::RelayError::Io(_)) { check() } else { Err(error) }).map_err(|error| error.to_string());
                            // What the check itself met is said already.
                            let _ = target.as_ref().is_some_and(|target| target.take_failed());
                            next_check = Instant::now() + if answer.is_ok() { CHECK_EVERY } else { CHECK_AGAIN };
                            if let Some(target) = target.as_ref().filter(|_| visitors && answer.is_ok()) {
                                *found.against.lock().unwrap_or_else(PoisonError::into_inner) = target.against_visitors();
                            }
                            // Only for a database that the app itself uses. Every server asks for itself: this is about the way from here.
                            if let Some(answers) = relay.answers().filter(|_| target.is_some()) {
                                answers.set_down(answer.is_err());
                            }
                            is_quiet = answer.is_ok() && target.is_some() && relay.answers().is_some_and(|answers| !answers.is_visited());
                            *found.health.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer);
                        }
                        if Instant::now() >= next_flush {
                            next_flush = Instant::now() + FLUSH_EVERY;
                            relay.tidy_audit();
                            if let Some(target) = &target {
                                target.tidy();
                            }
                        }
                        thread::park_timeout(Duration::from_millis(500));
                    }
                }
            })
            .map_err(|error| format!("no thread for the relay: {error}"))?;
        Ok(Keeper { stop, found, thread: Some(thread) })
    }

    fn against(&self) -> Option<String> {
        self.found.against.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn health(&self) -> Option<Result<(), String>> {
        self.found.health.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        // It ends by itself after the check that may be on: the loop of the site does not wait for a database that is silent.
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
        }
    }
}

/// The relay of one site, held by the loop of the site.
#[derive(Default)]
pub struct Service {
    stamp: Stamp,
    front: Option<Front>,
    keeper: Option<Keeper>,
    audit: Option<Arc<AuditLog>>,
    /// Why the relay is not what its files ask for.
    trouble: Option<String>,
    /// What is wrong for the visitors alone; the app of the site has its database.
    visitors: Option<Note>,
    /// When to try again what failed for a reason outside the files.
    retry: Option<Instant>,
    /// How many times in a row that was needed.
    tries: u32,
    about: String,
    /// What the log said last: the state and its sentence, without a number that counts up.
    said: String,
    /// The versions whose statements are offered.
    offered: Vec<[u8; 32]>,
    /// What the kept answers counted, and when.
    counted: Option<(Instant, Option<String>)>,
}

/// What is wrong with the statements of visitors.
#[derive(Clone)]
struct Note {
    /// None of them runs.
    all: bool,
    text: String,
}

/// What a configuration gives.
struct Made {
    relay: Arc<Relay>,
    target: Option<Arc<Target>>,
    about: String,
    visitors: Option<Note>,
    /// Visitors may ask, and there are statements for them.
    offers: bool,
}

/// The files a relay is made from. The names of the secrets come from the configuration, so a changed one is read with it.
fn files_of(store: &Store, host: &str) -> Vec<PathBuf> {
    let dir = store.relay_dir();
    let secrets = store.proxy_root().join("secrets").join(host);
    let mut files: Vec<PathBuf> = ["config.toml", CA_FILE, "statements.json", "statements.toml", "statements.text.toml", "disabled.txt"].iter().map(|name| dir.join(name)).collect();
    if let Ok(cfg) = store::load_config(&dir) {
        files.extend(std::iter::once(cfg.secret_name).chain(cfg.token_secret_name).map(|name| secrets.join(name)));
    }
    files
}

/// Makes a new relay from the files. The audit log is one for all of them: it has one end.
fn make(store: &Store, host: &str, mut cfg: RelayConfig, audit: Result<Arc<AuditLog>, String>, shared: &Shared) -> Result<Made, String> {
    let (dir, secrets) = (store.relay_dir(), store.proxy_root().join("secrets"));
    let said = |error: super::backend::RelayError| error.to_string();
    let backend = store::backend_of(&cfg, &secrets, host)?;
    // The list is for the visitors alone: whatever is wrong with it, the app of the site keeps its database.
    let (list, note) = match store::load_allowlist(&dir, cfg.browser_text, cfg.handles_cap) {
        Ok((list, left_out)) if left_out.is_empty() => (list, None),
        Ok((list, left_out)) => (list, Some(Note { all: false, text: format!("{} statements of visitors cannot run (azproxy relay statements says why)", left_out.len()) })),
        Err(why) => (Allowlist::new(false, 1), Some(Note { all: true, text: format!("no statement of visitors runs: {why}") })),
    };
    let (audit, note) = match audit {
        Ok(audit) => (Some(audit), note),
        Err(why) => {
            cfg.browser = BrowserAccess::Off;
            (None, Some(Note { all: true, text: format!("no statement of visitors runs, because the audit log cannot be opened: {why}") }))
        }
    };
    let about = match &backend {
        BackendConfig::MySql { host, port, database, tls, .. } => format!("mysql {host}:{port}/{}, TLS {}", database.as_deref().unwrap_or(""), tls.word().split(':').next().unwrap_or("")),
        _ => cfg.address.clone().unwrap_or_else(|| cfg.engine.word().to_string()),
    };
    let pool = Arc::new(Timed::new(build_pool_with(&backend, cfg.pool_max, visitor_rules(&cfg)).map_err(said)?, Arc::clone(&shared.traffic)));
    let offers = cfg.browser != BrowserAccess::Off && list.len() > 0;
    let (read_only, most, mode) = (cfg.who_may_write == WritePolicy::ReadOnly, cfg.pool_max, cfg.mode);
    let answers = Arc::new(Answers::new(crate::answers::cap(crate::answers::server_memory(), Store::new(store.proxy_root()).site_names().len())));
    if cfg.only_our_writes {
        answers.set_word(OwnersWord::OnlyOurs);
    }
    let relay = Arc::new(Relay::new(cfg, list, pool, audit).beside(Arc::clone(&answers)));
    let target = if backend.kind() == BackendKind::MySql && mode == RelayMode::Text {
        let dialer = Dialer::of(&backend).map_err(said)?;
        if dialer.database().is_none() {
            return Err("the address names no database".to_string());
        }
        let (wrote, traffic) = (Arc::clone(&relay), Arc::clone(&shared.traffic));
        let (hub, name) = (shared.hub().map(Arc::downgrade), host.to_string());
        let (kept, pages) = (Arc::clone(&answers), Arc::clone(&shared.kept));
        let said = move |sql: &str| {
            wrote.app_wrote(sql);
            kept.ran(sql);
            if let Some(hub) = hub.as_ref().and_then(Weak::upgrade) {
                hub.app_ran(&name, sql);
            }
        };
        let target = Target::new(dialer, read_only, most, Duration::from_secs(10), Box::new(said));
        let target = Arc::new(target.counting(Box::new(move |took| traffic.database(took))).answering(answers).noticing(Box::new(move || pages.ran_by_itself(crate::refresh::SOMETHING))));
        super::everybody::attend(&target);
        Some(target)
    } else {
        None
    };
    Ok(Made { relay, target, about, visitors: note, offers })
}

/// The password of the app of the site at the door of its database.
fn app_password(root: &Path, host: &str) -> Result<Zeroizing<String>, String> {
    made_secret(root, host, APP_SECRET)
}

/// A secret of the proxy itself for a site, made once and kept, so that an app that runs goes on when the proxy starts again.
pub(crate) fn made_secret(root: &Path, host: &str, name: &str) -> Result<Zeroizing<String>, String> {
    let secrets = root.join("secrets");
    if secrets.join(host).join(name).is_file() {
        let bytes = Zeroizing::new(store::secret_read(&secrets, host, name).map_err(|failure| failure.message)?);
        if let Some(text) = std::str::from_utf8(&bytes).ok().map(str::trim).filter(|text| text.len() >= 32) {
            return Ok(Zeroizing::new(text.to_string()));
        }
    }
    let fresh = Zeroizing::new(crate::random::hex_token(&mut azul_crypto::rng::OsRng, 32).map_err(|failure| failure.message)?);
    write_secret(root, host, name, fresh.as_bytes()).map_err(|failure| failure.message)?;
    Ok(fresh)
}

fn pause(tries: u32) -> Duration {
    TRY_AGAIN.saturating_mul(1 << tries.min(4)).min(TRY_AGAIN_MOST)
}

/// The handles that the signed packages of the versions carry. `None`, which offers every approved statement, when one that visitors are
/// shown (`live`) carries no list; a preview without one takes nothing away from the others.
fn offered_by(live: &[Arc<Site>], previews: &[Arc<Site>]) -> Option<HashSet<String>> {
    let (mut found, mut any) = (HashSet::new(), false);
    for (site, shown) in live.iter().map(|site| (site, true)).chain(previews.iter().map(|site| (site, false))) {
        match list_in(site) {
            // A list that cannot be read offers nothing: refusing is the safe side.
            Some(text) => {
                any = true;
                found.extend(store::handles_in(&text));
            }
            None if shown => return None,
            None => {}
        }
    }
    any.then_some(found)
}

/// The list of statements in the package of a version, as text; empty for one that cannot be read, `None` for a package without one.
pub(super) fn list_in(site: &Site) -> Option<String> {
    let file = site.get("_azl/statements.toml")?;
    let mut text = String::new();
    let read = site.open(file).and_then(|file| std::io::Read::read_to_string(&mut std::io::Read::take(file, 1024 * 1024), &mut text));
    Some(if read.is_ok() { text } else { String::new() })
}

impl Service {
    /// One look at the relay of the site: makes it, changes it or ends it as its files say, and writes how it stands to `state/relay.txt`.
    /// `group` is the group of the app runner, for the socket.
    pub fn look(&mut self, store: &Store, shared: &Shared, group: Option<u32>, now: u64, log: &mut dyn FnMut(&str)) {
        let Some(host) = store.site_name() else { return };
        // Only a file that is not there says that the site has no database: one that cannot be read says nothing.
        if store::fs_missing(&store.relay_dir().join("config.toml")) {
            if self.keeper.is_some() || self.front.is_some() || shared.relay().is_some() {
                // The log has one end: the relay that goes may still write what it summed up, and the next one goes on behind it.
                let audit = self.audit.take();
                *self = Service { audit, ..Service::default() };
                shared.set_relay(None);
                shared.kept.set_rests(Rests::No);
                log("relay: the site has no database any more");
            }
            let _ = std::fs::remove_file(store.relay_state_file());
            // It may show the app of another site, whose database is the one that counts.
            shared.kept.set_down(crate::app::is_away(shared)).into_iter().for_each(log);
            return;
        }
        let stamp = stamp(&files_of(store, &host));
        let gone = self.front.as_ref().is_some_and(|front| !front.in_place());
        if stamp != self.stamp || (self.trouble.is_none() && self.audit.is_some() && matches!(self.keeper.as_ref().and_then(Keeper::health), Some(Ok(())))) {
            self.tries = 0;
        }
        let again = self.retry.is_some_and(|at| at <= Instant::now());
        if stamp != self.stamp || gone || again || shared.relay().is_none() {
            self.stamp = stamp;
            if gone {
                self.front = None;
            }
            self.make(store, &host, shared, group);
            self.offered.clear();
        }
        self.offer(shared);
        if let Some(answers) = shared.relay().and_then(|relay| relay.answers()) {
            let name = || shared.app_name().unwrap_or_else(|| shared.kept.host().to_string());
            answers.set_hears(shared.hub().map_or(Hears::All, |hub| hub.hears_everyone(&name())));
            if let Some(target) = self.target() {
                target.places.set_servers(shared.hub().map_or(1, |hub| hub.sharers(&name())));
            }
        }
        shared.kept.set_rests(rests(shared, now));
        shared.kept.set_down(crate::app::is_away(shared)).into_iter().for_each(&mut *log);
        let (mut state, key) = self.state(shared, now);
        if self.counted.as_ref().is_none_or(|(at, _)| at.elapsed() >= COUNT_EVERY) {
            if let Some(relay) = shared.relay() {
                relay.answers().into_iter().for_each(|answers| answers.set_visited(shared.kept.is_visited_since(now.saturating_sub(VISITED_SECONDS))));
            }
            let answers = shared.relay().and_then(|relay| relay.answers()).and_then(|answers| answers.counts().words(answers.ahead.counts()));
            let places = self.target().and_then(|target| target.places.words());
            let words: Vec<String> = answers.into_iter().chain(places).collect();
            self.counted = Some((Instant::now(), (!words.is_empty()).then(|| words.join("; "))));
        }
        if let Some((_, Some(words))) = self.counted.as_ref().filter(|_| state.word == Word::Ready) {
            state.note = format!("{}; {words}", state.note);
        }
        if key != self.said {
            log(&format!("relay: {}: {}", state.word.text(), state.note));
            self.said = key;
        }
        if let Some(target) = self.target() {
            target.troubles.news(Instant::now()).iter().for_each(|line| log(&format!("relay: {line}")));
        }
        // A disk that is full is said by the audit log.
        let _ = state.note_in(&store.relay_state_file());
    }

    /// The database behind the door of the app, when it has one.
    fn target(&self) -> Option<Arc<Target>> {
        self.front.as_ref().and_then(|front| front.target().ok())
    }

    /// Plans the next try, once for each: after 2, 4, 8, 16 and then every 30 seconds.
    fn later(&mut self) {
        if self.retry.is_none() {
            self.retry = Some(Instant::now() + pause(self.tries));
            self.tries = self.tries.saturating_add(1);
        }
    }

    fn make(&mut self, store: &Store, host: &str, shared: &Shared, group: Option<u32>) {
        self.retry = None;
        let cfg = match store::load_config(&store.relay_dir()) {
            Ok(cfg) => cfg,
            Err(why) => return self.unread(shared, &why),
        };
        let audit = match self.audit.take() {
            Some(audit) => Ok(audit),
            None => AuditLog::open(store.relay_dir().join("audit.jsonl"), cfg.audit_max_mb.saturating_mul(1024 * 1024), 5).map(Arc::new),
        };
        self.audit = audit.as_ref().ok().cloned();
        if audit.is_err() {
            self.later();
        }
        // Known before anything can fail: whether the app has to do with this database at all.
        let uses_it = cfg.engine == BackendKind::MySql && cfg.mode == RelayMode::Text;
        let made = make(store, host, cfg, audit, shared);
        self.keeper = None;
        self.trouble = made.as_ref().err().cloned();
        if self.trouble.is_some() {
            self.later();
        }
        self.visitors = made.as_ref().ok().and_then(|made| made.visitors.clone());
        let app = if uses_it {
            let target = match &made {
                Ok(Made { target: Some(target), .. }) => Ok(Arc::clone(target)),
                Ok(_) => Err("this site has no database for its app".to_string()),
                Err(why) => Err(why.clone()),
            };
            self.door(store, host, group, target).map_or_else(
                |why| {
                    self.later();
                    self.trouble = Some(why.clone());
                    AppWay::Shut(why)
                },
                AppWay::Door,
            )
        } else {
            self.front = None;
            AppWay::Apart
        };
        let visitors = match made {
            Ok(made) => {
                self.about.clone_from(&made.about);
                match Keeper::start(&made.relay, made.target, made.offers) {
                    Ok(keeper) => self.keeper = Some(keeper),
                    Err(why) => {
                        self.later();
                        self.trouble = Some(why);
                    }
                }
                Some(made.relay)
            }
            Err(_) => None,
        };
        shared.set_relay(Some(Arc::new(SiteRelay { visitors, app })));
    }

    /// The configuration is there and cannot be read (a word that is not known, a folder that cannot be entered). The app goes on with the
    /// database it has; visitors do not, because what the file may forbid them is not known.
    fn unread(&mut self, shared: &Shared, why: &str) {
        let before = shared.relay().map(|relay| relay.way().clone());
        let (app, trouble) = match before {
            Some(AppWay::Door(link)) => (AppWay::Door(link), format!("the configuration cannot be read, and the app goes on with the database it has: {why}")),
            _ => {
                let why = format!("the configuration cannot be read: {why}");
                (AppWay::Shut(why.clone()), why)
            }
        };
        self.trouble = Some(trouble);
        self.later();
        shared.set_relay(Some(Arc::new(SiteRelay { visitors: None, app })));
    }

    /// Opens the door for the app, or puts another database behind the one that is open.
    fn door(&mut self, store: &Store, host: &str, group: Option<u32>, target: Result<Arc<Target>, String>) -> Result<RelayLink, String> {
        // Without a target the name is the one of the address, so that an app that starts now has the right one later.
        let database = target.as_ref().map(|target| target.database().to_string()).ok().or_else(|| store::database_of(&store.relay_dir())).filter(|name| !name.is_empty());
        let database = database.ok_or_else(|| target.as_ref().err().cloned().unwrap_or_else(|| "the address names no database".to_string()))?;
        let front = match self.front.take() {
            Some(front) => {
                front.set_target(target);
                front
            }
            None => Front::open(&store.relay_socket(host), group, app_password(store.proxy_root(), host)?, target)?,
        };
        let link = RelayLink { socket: store.relay_socket(host), user: APP_USER.to_string(), password: front.password().to_string(), database, port: None, client: Some(super::client::path()) };
        self.front = Some(front);
        Ok(link)
    }

    /// Names the statements of the versions that visitors can be shown to the relay, when these versions changed.
    fn offer(&mut self, shared: &Shared) {
        let mut sites: Vec<Arc<Site>> = shared.get().into_iter().collect();
        let picture = shared.picture();
        if let Some(split) = &picture.split {
            sites.extend([Arc::clone(&split.old), Arc::clone(&split.new)]);
        }
        let previews: Vec<Arc<Site>> = picture.previews.iter().map(|preview| Arc::clone(&preview.site)).collect();
        // The limits are the ones of all visitors: a preview that a deploy key made does not lower them for the live site. Its own are never above
        // what the owner let.
        let own: Vec<Arc<Site>> = picture.previews.iter().filter(|preview| !preview.of_key).map(|preview| Arc::clone(&preview.site)).collect();
        let roots: Vec<[u8; 32]> = sites.iter().chain(&previews).map(|site| site.root).collect();
        if roots.is_empty() || roots == self.offered {
            return;
        }
        if let Some(relay) = shared.relay().as_ref().and_then(|relay| relay.visitors()) {
            relay.set_offered(offered_by(&sites, &previews));
            relay.set_package_limits(sites.iter().chain(&own).filter_map(|site| site.meta.as_ref()?.relay.as_ref()).fold(PackageLimits::NONE, |most, relay| most.and(PackageLimits::of(relay))));
        }
        self.offered = roots;
    }

    /// How the relay stands, and what of it is news for the log.
    fn state(&self, shared: &Shared, now: u64) -> (ServiceState, String) {
        let told = |word: Word, text: String| {
            let key = format!("{} {text}", word.text());
            (ServiceState::new(now, word, 0, &text), key)
        };
        if let Some(why) = &self.trouble {
            return told(Word::Failed, why.clone());
        }
        let lost = shared.relay().as_ref().and_then(|relay| relay.visitors()).and_then(|relay| relay.audit_trouble());
        if let Some(lost) = lost {
            let (state, _) = told(Word::Failed, format!("the audit log cannot be written ({lost} entries lost), and visitors cannot write until it can: is the disk full?"));
            // The number goes up with each entry, and a line for each would fill the disk further.
            return (state, "the audit log cannot be written".to_string());
        }
        let (word, text) = match self.keeper.as_ref().and_then(Keeper::health) {
            None => (Word::Starting, self.about.clone()),
            Some(Ok(())) => (Word::Ready, self.about.clone()),
            Some(Err(why)) => (Word::Failed, why),
        };
        let against = self.keeper.as_ref().and_then(Keeper::against).map(|why| Note { all: true, text: format!("no statement of visitors runs: {why}") });
        match against.as_ref().or(self.visitors.as_ref()) {
            Some(note) => told(if note.all { Word::Failed } else { word }, format!("{text}; {}", note.text)),
            None => told(word, text),
        }
    }

    /// What the app channel counted.
    #[must_use]
    pub fn app_counts(&self) -> Option<super::front::AppCounts> {
        self.front.as_ref().map(Front::counts)
    }
}

/// How the pages of a site rest now, `now` in seconds since 1970.
fn rests(shared: &Shared, now: u64) -> Rests {
    let Some(relay) = shared.relay().filter(|relay| relay.app().is_some()) else { return Rests::No };
    let Some(answers) = relay.answers() else { return Rests::No };
    let hears = match shared.hub() {
        // While a server is silent, nobody here knows what it writes.
        Some(hub) if hub.network_pages() == NetworkPages::Shared => hub.hears(&shared.app_name().unwrap_or_else(|| shared.kept.host().to_string())),
        // Whatever it missed is told by the count of the writes when the other one answers again.
        Some(_) | None => Hears::All,
    };
    if hears == Hears::NotAll {
        return Rests::No;
    }
    let others_write = !answers.is_only_ours();
    // The seconds are cut on both sides: one more, and the write was before it for sure.
    Rests::Known { after: now.saturating_sub(answers.quiet_for().as_secs()).saturating_add(1), seconds: if answers.is_visited() && others_write { RESTS_IN_TURN_SECONDS } else { RESTS_SECONDS } }
}

#[cfg(test)]
#[path = "service_test.rs"]
mod tests;

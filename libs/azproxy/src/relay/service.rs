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
        Arc, Mutex, PoisonError,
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
    store::{self, RelayConfig, RelayMode, WritePolicy},
    visitor_rules, Relay,
};
use crate::{
    server::Shared,
    service_state::{ServiceState, Word},
    site::Site,
    store::Store,
};

/// How often a database that answers is asked, and one that does not.
const CHECK_EVERY: Duration = Duration::from_secs(30);
const CHECK_AGAIN: Duration = Duration::from_secs(5);
/// How often what the audit log sums up is brought to the disk.
const FLUSH_EVERY: Duration = Duration::from_secs(10);

/// The relay of a site as the listener and the loop of the app see it.
pub struct SiteRelay {
    /// The way of the visitors; `None` while the configuration cannot be used.
    visitors: Option<Arc<Relay>>,
    /// What the app of the site needs to reach its database; `None` for a database the app does not reach through the relay.
    app: Option<RelayLink>,
}

impl SiteRelay {
    /// The relay of a site whose app does not use it.
    #[cfg(test)]
    pub(crate) fn for_visitors(relay: Arc<Relay>) -> SiteRelay {
        SiteRelay { visitors: Some(relay), app: None }
    }

    #[must_use]
    pub fn visitors(&self) -> Option<&Arc<Relay>> {
        self.visitors.as_ref()
    }

    #[must_use]
    pub fn app(&self) -> Option<&RelayLink> {
        self.app.as_ref()
    }
}

impl std::fmt::Debug for SiteRelay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SiteRelay").field("visitors", &self.visitors.is_some()).field("app", &self.app.is_some()).finish()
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
}

/// The thread that asks the database now and then, closes connections that nobody needs, and brings the audit log to the disk.
struct Keeper {
    stop: Arc<AtomicBool>,
    found: Arc<Found>,
    thread: Option<JoinHandle<()>>,
}

impl Keeper {
    fn start(relay: &Arc<Relay>, target: Option<Arc<Target>>) -> Result<Keeper, String> {
        let (stop, found) = (Arc::new(AtomicBool::new(false)), Arc::new(Found::default()));
        let thread = thread::Builder::new()
            .name("azl-relay-keeper".to_string())
            .spawn({
                let (relay, stop, found) = (Arc::clone(relay), Arc::clone(&stop), Arc::clone(&found));
                move || {
                    let (mut next_check, mut next_flush) = (Instant::now(), Instant::now() + FLUSH_EVERY);
                    while !stop.load(Ordering::SeqCst) {
                        if target.as_ref().is_some_and(|target| target.take_failed()) {
                            next_check = next_check.min(Instant::now());
                        }
                        if Instant::now() >= next_check {
                            let answer = target.as_ref().map_or_else(|| relay.check_backend(), Target::check).map_err(|error| error.to_string());
                            // What the check itself met is said already.
                            let _ = target.as_ref().is_some_and(|target| target.take_failed());
                            next_check = Instant::now() + if answer.is_ok() { CHECK_EVERY } else { CHECK_AGAIN };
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
    about: String,
    said: String,
    /// The versions whose statements are offered.
    offered: Vec<[u8; 32]>,
}

/// What a configuration gives.
struct Made {
    relay: Arc<Relay>,
    target: Option<Arc<Target>>,
    about: String,
}

/// The files a relay is made from. The names of the secrets come from the configuration, so a changed one is read with it.
fn files_of(store: &Store, host: &str) -> Vec<PathBuf> {
    let dir = store.relay_dir();
    let secrets = store.proxy_root().join("secrets").join(host);
    let mut files: Vec<PathBuf> = ["config.toml", CA_FILE, "statements.json", "statements.toml", "statements.text.toml", "disabled.txt", "topology.toml"].iter().map(|name| dir.join(name)).collect();
    if let Ok(cfg) = store::load_config(&dir) {
        files.extend(std::iter::once(cfg.secret_name).chain(cfg.token_secret_name).map(|name| secrets.join(name)));
    }
    files
}

/// Makes a new relay from the files. The audit log is one for all of them: it has one end.
fn make(store: &Store, host: &str, cfg: RelayConfig, audit: Arc<AuditLog>) -> Result<Made, String> {
    let dir = store.relay_dir();
    let backend = store::backend_of(&cfg, &store.proxy_root().join("secrets"), host)?;
    let list = store::load_allowlist(&dir, false, cfg.handles_cap)?;
    let about = match &backend {
        BackendConfig::MySql { host, port, database, tls, .. } => format!("mysql {host}:{port}/{}, TLS {}", database.as_deref().unwrap_or(""), tls.word().split(':').next().unwrap_or("")),
        _ => cfg.address.clone().unwrap_or_else(|| cfg.engine.word().to_string()),
    };
    let pool = build_pool_with(&backend, cfg.pool_max, visitor_rules(&cfg)).map_err(|error| error.to_string())?;
    let (read_only, most, mode) = (cfg.who_may_write == WritePolicy::ReadOnly, cfg.pool_max, cfg.mode);
    let relay = Arc::new(Relay::new(cfg, list, pool, Some(audit)));
    let target = if backend.kind() == BackendKind::MySql && mode == RelayMode::Text {
        let dialer = Dialer::of(&backend).map_err(|error| error.to_string())?;
        if dialer.database().is_none() {
            return Err("the address names no database".to_string());
        }
        let wrote = Arc::clone(&relay);
        Some(Arc::new(Target::new(dialer, read_only, most, Duration::from_secs(10), Box::new(move |sql| wrote.app_wrote(sql)))))
    } else {
        None
    };
    Ok(Made { relay, target, about })
}

/// The password of the app of the site, made once and kept, so that an app that runs goes on when the proxy starts again.
fn app_password(root: &Path, host: &str) -> Result<Zeroizing<String>, String> {
    let secrets = root.join("secrets");
    if secrets.join(host).join(APP_SECRET).is_file() {
        let bytes = Zeroizing::new(store::secret_read(&secrets, host, APP_SECRET).map_err(|failure| failure.message)?);
        if let Some(text) = std::str::from_utf8(&bytes).ok().map(str::trim).filter(|text| text.len() >= 32) {
            return Ok(Zeroizing::new(text.to_string()));
        }
    }
    let fresh = Zeroizing::new(crate::random::hex_token(&mut azul_crypto::rng::OsRng, 32).map_err(|failure| failure.message)?);
    write_secret(root, host, APP_SECRET, fresh.as_bytes()).map_err(|failure| failure.message)?;
    Ok(fresh)
}

/// The handles that the signed packages of `sites` carry; `None` when none of them carries a list of statements.
fn offered_by(sites: &[Arc<Site>]) -> Option<HashSet<String>> {
    let mut found: Option<HashSet<String>> = None;
    for site in sites {
        let Some(file) = site.get("_azl/statements.toml") else { continue };
        let mut text = String::new();
        let read = site.open(file).and_then(|file| std::io::Read::read_to_string(&mut std::io::Read::take(file, 1024 * 1024), &mut text));
        let handles = found.get_or_insert_with(HashSet::new);
        // A list that cannot be read offers nothing: refusing is the safe side.
        if read.is_ok() {
            handles.extend(store::handles_in(&text));
        }
    }
    found
}

impl Service {
    /// One look at the relay of the site: makes it, changes it or ends it as its files say, and writes how it stands to `state/relay.txt`.
    /// `group` is the group of the app runner, for the socket.
    pub fn look(&mut self, store: &Store, shared: &Shared, group: Option<u32>, now: u64, log: &mut dyn FnMut(&str)) {
        let Some(host) = store.site_name() else { return };
        if !store.relay_dir().join("config.toml").exists() {
            if self.keeper.is_some() || self.front.is_some() || shared.relay().is_some() {
                *self = Service::default();
                shared.set_relay(None);
                log("relay: the site has no database any more");
            }
            let _ = std::fs::remove_file(store.relay_state_file());
            return;
        }
        let stamp = stamp(&files_of(store, &host));
        let gone = self.front.as_ref().is_some_and(|front| !front.in_place());
        // What failed for a reason outside the files (a full disk, a socket in use) is tried again at each look.
        let again = self.trouble.is_some() && self.front.is_none();
        if stamp != self.stamp || gone || again || shared.relay().is_none() {
            self.stamp = stamp;
            if gone {
                self.front = None;
            }
            self.make(store, &host, shared, group);
            self.offered.clear();
        }
        self.offer(shared);
        let state = self.state(shared, now);
        if state.note != self.said {
            log(&format!("relay: {}: {}", state.word.text(), state.note));
            self.said.clone_from(&state.note);
        }
        // A disk that is full is said by the audit log.
        let _ = state.note_in(&store.relay_state_file());
    }

    fn make(&mut self, store: &Store, host: &str, shared: &Shared, group: Option<u32>) {
        let made = store::load_config(&store.relay_dir()).and_then(|cfg| {
            if self.audit.is_none() {
                self.audit = Some(Arc::new(AuditLog::open(store.relay_dir().join("audit.jsonl"), cfg.audit_max_mb.saturating_mul(1024 * 1024), 5)?));
            }
            let audit = self.audit.clone().ok_or("no audit log")?;
            let wants_door = cfg.engine == BackendKind::MySql && cfg.mode == RelayMode::Text;
            Ok((wants_door, make(store, host, cfg, audit)))
        });
        let (wants_door, made) = match made {
            Ok((wants_door, made)) => (wants_door, made),
            // The configuration itself cannot be read: the door stays as it is, and the app is told why.
            Err(why) => (self.front.is_some(), Err(why)),
        };
        self.keeper = None;
        self.trouble = made.as_ref().err().cloned();
        let target = match &made {
            Ok(Made { target: Some(target), .. }) => Ok(Arc::clone(target)),
            Ok(_) => Err("this site has no database for its app".to_string()),
            Err(why) => Err(why.clone()),
        };
        let mut app = None;
        if wants_door {
            let opened = match &self.front {
                Some(front) => {
                    front.set_target(target.clone());
                    Ok(())
                }
                None => app_password(store.proxy_root(), host).and_then(|password| Front::open(&store.relay_socket(host), group, password, target.clone())).map(|front| self.front = Some(front)),
            };
            match opened.and_then(|()| app_password(store.proxy_root(), host)) {
                Ok(password) => {
                    // Without a target the name is the one of the address, so that an app that starts now has the right one later.
                    let database = target.as_ref().map(|target| target.database().to_string()).ok().or_else(|| store::database_of(&store.relay_dir())).unwrap_or_default();
                    app = Some(RelayLink { socket: store.relay_socket(host), user: APP_USER.to_string(), password: password.to_string(), database, port: None, client: Some(super::client::path()) });
                }
                Err(why) => self.trouble = Some(why),
            }
        } else {
            self.front = None;
        }
        let visitors = match made {
            Ok(made) => {
                self.about.clone_from(&made.about);
                match Keeper::start(&made.relay, made.target) {
                    Ok(keeper) => self.keeper = Some(keeper),
                    Err(why) => self.trouble = Some(why),
                }
                Some(made.relay)
            }
            Err(_) => None,
        };
        shared.set_relay(Some(Arc::new(SiteRelay { visitors, app })));
    }

    /// Names the statements of the versions that visitors can be shown to the relay, when these versions changed.
    fn offer(&mut self, shared: &Shared) {
        let mut sites: Vec<Arc<Site>> = shared.get().into_iter().collect();
        let picture = shared.picture();
        if let Some(split) = &picture.split {
            sites.extend([Arc::clone(&split.old), Arc::clone(&split.new)]);
        }
        sites.extend(picture.previews.iter().map(|preview| Arc::clone(&preview.site)));
        let roots: Vec<[u8; 32]> = sites.iter().map(|site| site.root).collect();
        if roots.is_empty() || roots == self.offered {
            return;
        }
        if let Some(relay) = shared.relay().as_ref().and_then(|relay| relay.visitors()) {
            relay.set_offered(offered_by(&sites));
        }
        self.offered = roots;
    }

    fn state(&self, shared: &Shared, now: u64) -> ServiceState {
        if let Some(why) = &self.trouble {
            return ServiceState::new(now, Word::Failed, 0, why);
        }
        let lost = shared.relay().as_ref().and_then(|relay| relay.visitors()).and_then(|relay| relay.audit_trouble());
        if let Some(lost) = lost {
            return ServiceState::new(now, Word::Failed, 0, &format!("the audit log cannot be written ({lost} entries lost), and visitors cannot write until it can: is the disk full?"));
        }
        match self.keeper.as_ref().and_then(Keeper::health) {
            None => ServiceState::new(now, Word::Starting, 0, &self.about),
            Some(Ok(())) => ServiceState::new(now, Word::Ready, 0, &self.about),
            Some(Err(why)) => ServiceState::new(now, Word::Failed, 0, &why),
        }
    }

    /// What the app channel counted.
    #[must_use]
    pub fn app_counts(&self) -> Option<super::front::AppCounts> {
        self.front.as_ref().map(Front::counts)
    }
}

#[cfg(test)]
#[path = "service_test.rs"]
mod tests;

//! The app runner behind the proxy. A site of the kind wasix is a site with an app: its requests are passed to `azrun`, the runner of the
//! apps, over a unix socket, and the files of the version that its `[[routes.static]]` name are still answered by the proxy itself.
//!
//! The pieces, each called from one place of the proxy:
//!
//! - [`missing_runner`]: a file of the kind wasix is taken only on a proxy that has a runner (the check of `accept` and `deploy`).
//! - [`sync`]: once in each look of the loop of a site, the versions that the proxy shows to visitors (the live one, the two of a share, the
//!   previews) are laid out as a tree, announced to the runner, switched to when the live one is ready, and stopped when none shows them.
//! - [`claims`] and [`serve`]: a request for a site with an app is read to its end from the wire and passed to the runner; the answer goes
//!   back on the same wire.
//!
//! The runner is a service of its own (`azrun`, unit written by `azproxy install --runner`). Its socket is where the names of the instance
//! put it; a proxy with another state folder (a test, a trial) has it at `ROOT/azrun.sock`. `ROOT` is always the folder of the proxy
//! itself ([`Store::proxy_root`]), never the folder of one of its sites (`ROOT/sites/HOST`).

use std::{
    cell::RefCell,
    collections::BTreeSet,
    fs,
    io::{self, BufReader, Cursor, Read, Write},
    net::{IpAddr, Ipv4Addr},
    os::unix::fs::{chown, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use azdrive_cli::tools::perm;
use azrun::{
    bridge::{self, Link, Visit as Passed},
    forward::runs_as_code,
    http as raw,
    plan::{Announce, Mode as AppMode},
    unit::Names,
};

use crate::{
    appcache::{self, Look},
    config::DEFAULT_ROOT,
    http,
    rollout::{self, Chosen, Visit},
    server::{Mode, Shared, Wire},
    service_state::{ServiceState, Word},
    site::{Route as FileRoute, Site},
    sites::{Route, Sites},
    store::Store,
    traffic::{Fault, Way},
};

/// The names of the runner that goes with the proxy whose state folder is `root`: the default one, or the instance of the folder
/// `/var/lib/azproxy-NAME`. `None` for any other folder.
fn names_of(root: &Path) -> Option<Names> {
    let default = Path::new(DEFAULT_ROOT);
    if root == default {
        return Names::new(None).ok();
    }
    let instance = root.file_name()?.to_str()?.strip_prefix("azproxy-")?;
    if root.parent() != default.parent() {
        return None;
    }
    Names::new(Some(instance)).ok()
}

/// Where the runner of the proxy with the state folder `root` listens.
#[must_use]
pub fn socket_for(root: &Path) -> PathBuf {
    names_of(root).map_or_else(|| root.join("azrun.sock"), |names| PathBuf::from(names.socket()))
}

/// The sentence for a proxy that has no runner, or has one that this user cannot reach; `None` when the socket of the runner can be
/// seen. `root` is the folder of the proxy ([`Store::proxy_root`]).
#[must_use]
pub fn missing_runner(root: &Path) -> Option<String> {
    let socket = socket_for(root);
    match fs::metadata(&socket) {
        Ok(_) => None,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            let group = names_of(root).map_or_else(|| "azrun".to_string(), |names| names.user());
            Some(format!("the app runner is there, and this user cannot reach its socket at {}: add the user of the proxy to the group {group} (azproxy install --runner does it), then try again (sdt-kind-wasix)", socket.display()))
        }
        Err(_) => Some(format!("kind wasix needs the app runner, and this proxy has none (there is no socket at {}): put it on the server with azproxy install --runner (sdt-kind-wasix)", socket.display())),
    }
}

/// The host whose folder holds the version (`sites/HOST/versions/N`): the name the runner knows the app by, and the one its secrets and its
/// relay go by. The hosts in `sdt.toml` are the words of the publisher, so they never choose whose secrets an app gets. A version that lies
/// in no such folder (a proxy of one site, a trial) goes by its first host.
fn host_of(site: &Site) -> Option<String> {
    let versions = site.dir().parent()?;
    let folder = versions.parent()?;
    let in_sites = versions.file_name().is_some_and(|name| name == "versions") && folder.parent().and_then(Path::file_name).is_some_and(|name| name == "sites");
    if in_sites {
        return folder.file_name()?.to_str().map(str::to_string);
    }
    site.meta.as_ref()?.site.hosts.first().cloned()
}

/// The site whose app answers for the site of `store`: its own, or the one of the first host of `sdt.toml` when that is a site of the same
/// publisher on this proxy (`www.example.org` beside `example.org`: one app, one database).
fn name_for(store: &Store, site: &Site) -> Option<String> {
    let own = host_of(site)?;
    let first = site.meta.as_ref()?.site.hosts.first()?;
    if *first == own || store.site_name().is_none() {
        return Some(own);
    }
    let main = Store::new(store.proxy_root()).site(first).ok()?;
    let same = crate::adopt::publisher_of(store).is_some_and(|key| crate::adopt::publisher_of(&main) == Some(key));
    Some(if same && crate::catchup::live_of(&main).is_some() { first.clone() } else { own })
}

fn has_app(site: &Site) -> bool {
    site.meta.as_ref().is_some_and(|meta| meta.run.is_some())
}

/// The versions of the site that visitors can be shown now, each with the way the runner starts it: the live one, both versions of a share,
/// and the versions that a preview names.
fn wanted(shared: &Shared, now: u64) -> Vec<(Arc<Site>, AppMode)> {
    let mut list: Vec<(Arc<Site>, AppMode)> = Vec::new();
    let mut add = |site: &Arc<Site>, mode: AppMode| {
        if has_app(site) && !list.iter().any(|(have, _)| have.version == site.version) {
            list.push((Arc::clone(site), mode));
        }
    };
    if let Some(live) = shared.get() {
        add(&live, AppMode::Live);
    }
    let picture = shared.picture();
    if let Some(split) = &picture.split {
        add(&split.old, AppMode::Candidate);
        add(&split.new, AppMode::Candidate);
    }
    for preview in picture.previews.iter().filter(|preview| preview.until > now) {
        add(&preview.site, AppMode::Preview);
    }
    list
}

/// External DB credentials/URLs are never auto-generated; they must be configured via `azproxy set --site HOST --secret NAME`.
fn is_external_db_secret(name: &str) -> bool {
    matches!(name, "DB_URL" | "DB_TOKEN" | "DB_PASSWORD" | "MYSQL_PASSWORD" | "DATABASE_URL") || name.starts_with("DB_")
}

/// The value of each secret that the app names, from the files of the proxy (`ROOT/secrets/HOST/NAME`, mode 0600, in folders of mode 0700
/// that the runner cannot enter). A non-DB secret that has no file yet, or whose file is empty, is made from the random source of the system and
/// kept, so a site that names `WP_SECRET` has one from its first start. `root` is the folder of the proxy ([`Store::proxy_root`]).
fn secrets_of(root: &Path, host: &str, names: &[String]) -> Result<Vec<(String, String)>, String> {
    let folder = root.join("secrets").join(host);
    perm::make_private_dir(&root.join("secrets")).map_err(|failure| failure.message)?;
    perm::make_private_dir(&folder).map_err(|failure| failure.message)?;
    let mut out = Vec::new();
    for name in names {
        if name.is_empty() || name.contains(['/', '\\', '\0']) || name.starts_with('.') {
            return Err(format!("the secret {name:?} is no name of a file"));
        }
        let file = folder.join(name);
        let kept = match fs::read_to_string(&file) {
            Ok(text) => text.trim().to_string(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(format!("{}: {error}", file.display())),
        };
        if !kept.is_empty() {
            out.push((name.clone(), kept));
            continue;
        }
        if is_external_db_secret(name) {
            return Err(format!("the secret {name} is not set for {host}: set it with `azproxy set --site {host} --secret {name}`"));
        }
        // A file that is not there, or that a look that was cut short left empty: a new value is written whole under a temporary name and
        // renamed in place, so no look sees half of it.
        let fresh = crate::random::hex_token(&mut azul_crypto::rng::OsRng, 32).map_err(|failure| failure.message)?;
        perm::write_file(&file, fresh.as_bytes(), 0o600, true).map_err(|failure| failure.message)?;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).map_err(|error| format!("{}: {error}", file.display()))?;
        out.push((name.clone(), fresh));
    }
    Ok(out)
}

/// How long a version that the runner gave up (its state is `failed`) is left alone before it is announced again. The runner itself has
/// tried five starts by then; what was in the way (a full disk, a database that was down) may be gone.
const FAILED_AGAIN_SECONDS: u64 = 300;

/// A version that the runner has for a site.
struct Known {
    version: u64,
    state: String,
    /// The seconds it is in this state.
    seconds: u64,
    /// Why it failed, for a version that did.
    reason: String,
    /// Whether it works on folders that are thrown away with it (a preview beside a live version). `None` for an app that keeps no files, and
    /// from a runner of an earlier version.
    own_folders: Option<bool>,
}

/// What the runner has for a site.
#[derive(Default)]
struct Has {
    versions: Vec<Known>,
    live: Option<u64>,
    /// The version that goes live by itself as soon as it is ready.
    next: Option<u64>,
}

/// Asks the runner what it has for `host`.
fn known(link: &Link, host: &str) -> Result<Has, String> {
    let value = match link.state(Some(host)) {
        Ok(value) => value,
        Err(note) if note.contains("answered 404") => return Ok(Has::default()),
        Err(note) => return Err(format!("app runner: {note}")),
    };
    let site = &value["sites"][host];
    let read = |entry: &serde_json::Value| {
        Some(Known {
            version: entry["version"].as_u64()?,
            state: entry["state"].as_str()?.to_string(),
            seconds: entry["seconds_in_state"].as_u64().unwrap_or(0),
            reason: entry["reason"].as_str().unwrap_or("the runner gave it up").to_string(),
            own_folders: entry["own_folders"].as_bool(),
        })
    };
    let versions: Vec<Known> = site["versions"].as_array().map(|list| list.iter().filter_map(read).collect()).unwrap_or_default();
    Ok(Has { versions, live: site["live"].as_u64(), next: site["wanted_live"].as_u64() })
}

/// Lets the group of the runner walk from the folder of the proxy down to the folder of the versions that holds `version_dir`: the folder
/// of the proxy, `sites`, the folder of the site and its `versions` (mode 0710 in the group of the runner: it enters, it does not list).
/// That is the way to the files that the runner reads; the folders of the other sites and the secrets stay closed (mode 0700). A folder
/// that is as wanted is left alone, and the folder of the version itself is opened where its tree is laid out ([`bridge::materialize`]).
fn open_the_way(root: &Path, version_dir: &Path, group: u32) -> Result<(), String> {
    let mut way: Vec<PathBuf> = Vec::new();
    let mut at = version_dir.parent();
    while let Some(folder) = at {
        way.push(folder.to_path_buf());
        if folder == root {
            break;
        }
        at = folder.parent();
    }
    if way.last().map(PathBuf::as_path) != Some(root) {
        return Err(format!("{}: the folder of the version is not inside the folder of the proxy {}", version_dir.display(), root.display()));
    }
    for folder in way.iter().rev() {
        let meta = fs::metadata(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
        if meta.permissions().mode() & 0o777 == 0o710 && meta.gid() == group {
            continue;
        }
        chown(folder, None, Some(group)).map_err(|error| format!("{}: the group of the runner cannot be set: {error}", folder.display()))?;
        fs::set_permissions(folder, fs::Permissions::from_mode(0o710)).map_err(|error| format!("{}: {error}", folder.display()))?;
    }
    Ok(())
}

/// What one look at the apps of a site did: the lines for the log, and whether a version is still starting (the runner takes up to
/// `start_seconds` for it), which the loop looks at again within a second.
struct Done {
    lines: Vec<String>,
    starting: bool,
    /// The version that is ready and live in the runner after this look, when the picture asks for one.
    live_ready: Option<u64>,
    /// The live version that the runner gave up, and why.
    failed: Option<(u64, String)>,
    /// The versions that were announced in this look: their apps start.
    started: Vec<u64>,
}

impl Done {
    fn new() -> Done {
        Done { lines: Vec::new(), starting: false, live_ready: None, failed: None, started: Vec::new() }
    }
}

fn pass(store: &Store, link: &Link, wanted: &[(Arc<Site>, AppMode)]) -> Result<Done, String> {
    let mut done = Done::new();
    let Some(host) = wanted.first().and_then(|(site, _)| host_of(site)) else { return Ok(done) };
    let Has { versions: running, live, next } = known(link, &host)?;
    let group = names_of(store.proxy_root()).and_then(|names| bridge::group_id(&names.user()));
    if let (Some(group), Some((first, _))) = (group, wanted.first()) {
        open_the_way(store.proxy_root(), first.dir(), group)?;
    }
    for (site, mode) in wanted {
        let version = site.version;
        let have = running.iter().find(|known| known.version == version);
        // A preview that goes live or gets a share worked on a copy, and a version that is a preview again worked on the folders of the site:
        // announced again, it starts anew on the folders that go with what it is now.
        let beside_live = wanted.iter().any(|(other, mode)| *mode == AppMode::Live && other.version != version);
        let moves = match have.and_then(|known| known.own_folders) {
            Some(true) => *mode != AppMode::Preview,
            Some(false) => *mode == AppMode::Preview && beside_live,
            None => false,
        };
        // It was called live, and before it was ready the owner took that back: announced again, it does not go live by itself.
        let moves = moves || (*mode != AppMode::Live && next == Some(version));
        match have.filter(|known| !(moves && matches!(known.state.as_str(), "starting" | "ready"))).map(|known| known.state.as_str()) {
            Some("starting") => {
                done.starting = true;
                continue;
            }
            Some("draining") => continue,
            Some("failed") if have.is_some_and(|known| known.seconds < FAILED_AGAIN_SECONDS) => {
                if *mode == AppMode::Live {
                    done.failed = have.map(|known| (version, known.reason.clone()));
                }
                continue;
            }
            Some("ready") => {
                if *mode == AppMode::Live {
                    if live != Some(version) {
                        link.switch(&host, version).map_err(|note| format!("app runner: {note}"))?;
                        done.lines.push(format!("app: version {version} of {host} is live in the runner"));
                    }
                    done.live_ready = Some(version);
                }
                continue;
            }
            _ => {}
        }
        bridge::materialize_tree(site.dir(), env!("CARGO_PKG_VERSION"), group).map_err(|note| format!("app: the files of version {version} of {host} cannot be laid out for the runner: {note}"))?;
        let names = site.meta.as_ref().and_then(|meta| meta.run.as_ref()).map(|run| run.secrets.clone()).unwrap_or_default();
        let secrets = secrets_of(store.proxy_root(), &host, &names)?;
        let relay_socket = {
            let candidate = store.relay_socket(&host);
            candidate.exists().then_some(candidate)
        };
        let call = Announce { site: host.clone(), version, dir: site.dir().to_path_buf(), mode: *mode, secrets, relay_socket };
        link.announce(&call).map_err(|note| format!("app runner: {note}"))?;
        done.starting = true;
        done.started.push(version);
        done.lines.push(format!("app: version {version} of {host} announced to the runner as {}", mode.word()));
    }
    let mut shown: BTreeSet<u64> = wanted.iter().map(|(site, _)| site.version).collect();
    // The version that is live in the runner answers for the site until the wanted one is ready.
    if done.live_ready.is_none() && wanted.iter().any(|(_, mode)| *mode == AppMode::Live) {
        shown.extend(live);
    }
    stop_unshown(link, &host, &running, &shown, &mut done.lines)?;
    Ok(done)
}

/// Stops the versions of `host` that the runner starts or runs and that no visitor is shown (`shown` holds the versions that are).
fn stop_unshown(link: &Link, host: &str, running: &[Known], shown: &BTreeSet<u64>, lines: &mut Vec<String>) -> Result<(), String> {
    for Known { version: number, state, .. } in running {
        if !shown.contains(number) && matches!(state.as_str(), "starting" | "ready") {
            link.stop(host, *number).map_err(|note| format!("app runner: {note}"))?;
            lines.push(format!("app: version {number} of {host} is shown to no visitor and is stopped"));
        }
    }
    Ok(())
}

/// A site whose live version has no app (it was one with an app before): the versions that the runner still has for it are stopped. A
/// proxy that has no runner socket, or a site that was never there, has no work here.
fn release(store: &Store, shared: &Shared) -> Result<Done, String> {
    let mut done = Done::new();
    let Some(host) = shared.get().and_then(|live| host_of(&live)) else { return Ok(done) };
    let socket = socket_for(store.proxy_root());
    if fs::metadata(&socket).is_err() {
        return Ok(done);
    }
    let running = known(&Link::new(socket.clone()), &host)?.versions;
    stop_unshown(&Link::new(socket), &host, &running, &BTreeSet::new(), &mut done.lines)?;
    Ok(done)
}

/// One look of the loop of a site at its apps: lays out, announces, switches and stops what the picture of the site asks for. A failure
/// is said once in the log (`last` holds the sentence that was said), stands in `state/app.txt` for `azproxy status`, and is tried again.
/// Returns whether the loop is to look again soon: a version is still starting, or the look failed (the runner may come up after the
/// proxy when the machine starts).
pub fn sync(store: &Store, shared: &Shared, now: u64, last: &mut String, log: &mut dyn FnMut(&str)) -> bool {
    let mut list = wanted(shared, now);
    let live = shared.get().map_or(0, |site| site.version);
    if let Some((site, _)) = list.first() {
        let name = name_for(store, site);
        // The app of another site of the same publisher answers for this one: nothing is started twice.
        let elsewhere = name.is_some() && name != host_of(site);
        shared.set_app_name(name);
        if elsewhere {
            list.clear();
        }
    }
    let result = if list.is_empty() { release(store, shared) } else { pass(store, &Link::new(socket_for(store.proxy_root())), &list) };
    let state = match &result {
        Ok(_) if list.is_empty() => None,
        Ok(Done { failed: Some((version, why)), .. }) => Some(ServiceState::new(now, Word::Failed, *version, why)),
        Ok(Done { live_ready: Some(version), .. }) => Some(ServiceState::new(now, Word::Ready, *version, "")),
        Ok(_) => Some(ServiceState::new(now, Word::Starting, live, "")),
        Err(why) => Some(ServiceState::new(now, Word::Failed, live, why)),
    };
    let written = match &state {
        Some(state) => state.note_in(&store.app_state_file()).map_err(|failure| failure.message),
        // A site that is still loading has no live version: what was written before stands until it has one.
        None if live == 0 => Ok(()),
        None => match fs::remove_file(store.app_state_file()) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        },
    };
    let starting = match result {
        Ok(done) => {
            last.clear();
            for line in done.lines {
                log(&line);
            }
            for version in &done.started {
                shared.traffic.starts(*version);
            }
            if let Some(version) = done.live_ready {
                warm(store, shared, version, now);
            }
            done.starting
        }
        Err(note) => {
            if *last != note {
                log(&note);
                last.clone_from(&note);
            }
            true
        }
    };
    if let (Err(why), true) = (&written, last.is_empty()) {
        // A disk that is full is no reason to stop the app; the state is written again at the next look.
        log(&format!("app: the state could not be written: {why}"));
        last.clone_from(why);
    }
    for note in shared.app_cache.take_notes() {
        log(&note);
    }
    starting
}

/// The headers that the proxy adds to a page that it may keep: the ones every answer of the site has, and HSTS over https.
fn kept_headers(site: &Site, secure: bool) -> Vec<(String, String)> {
    let mut added: Vec<(String, String)> = site.always().to_vec();
    if secure && crate::certs::vouched(site.dir()) {
        added.push(("Strict-Transport-Security".to_string(), format!("max-age={}", http::HSTS_SECONDS)));
    }
    added
}

/// How long the proxy waits for one answer of the app of `site`.
fn wait_of(site: &Site) -> Duration {
    site.meta.as_ref().and_then(|meta| meta.run.as_ref()).map_or(Duration::from_secs(65), |run| Duration::from_secs(run.limits.request_seconds.saturating_add(5)))
}

/// After `version` went live for everybody in the runner (no share is on): fetches each path of `[app_cache] warm` once, one after the
/// other, in a thread of its own, as a visitor without cookies asks for it, so that the first visitor finds the page kept. The rollout does
/// not wait for it, and a path that fails is named in its one line of the log ([`appcache::Cache::take_notes`]). The fetch stops when
/// another version goes live. The key has the scheme of the visitors: https for a site that has a certificate.
fn warm(store: &Store, shared: &Shared, version: u64, now: u64) {
    if shared.picture().split.is_some() {
        return;
    }
    shared.app_cache.live(version);
    let Some(site) = shared.get().filter(|live| live.version == version) else { return };
    let Some(rule) = site.meta.as_ref().and_then(|meta| meta.app_cache.as_ref()).filter(|rule| !rule.warm.is_empty()).cloned() else { return };
    let Some(host) = host_of(&site) else { return };
    if !shared.app_cache.claim_warm(version) {
        return;
    }
    let cache = Arc::clone(&shared.app_cache);
    let socket = socket_for(store.proxy_root());
    let secure = store.bundle_file().is_file();
    let started = Instant::now();
    let failed_spawn = format!("app cache: version {version} of {host}: no thread for the warm paths");
    let spawned = std::thread::Builder::new().name("app-cache-warm".to_string()).spawn({
        let cache = Arc::clone(&cache);
        move || {
            let note = warm_paths(&cache, &socket, &site, &host, &rule, secure, &|| now.saturating_add(started.elapsed().as_secs()));
            cache.warm_done(note);
        }
    });
    if spawned.is_err() {
        cache.warm_done(failed_spawn);
    }
}

/// Fetches the `warm` paths of `rule` for the live version `site`, one at a time; returns the line for the log.
fn warm_paths(cache: &appcache::Cache, socket: &Path, site: &Site, host: &str, rule: &azlin_sdt::sitemeta_run::AppCache, secure: bool, clock: &dyn Fn() -> u64) -> String {
    let version = site.version;
    let added = kept_headers(site, secure);
    let cap = usize::try_from(rule.max_entry_kb.saturating_mul(1024)).unwrap_or(usize::MAX);
    let (mut kept, mut failed) = (0usize, Vec::new());
    for path in rule.warm.iter().take(azlin_sdt::sitemeta_run::MAX_WARM) {
        if !cache.is_live(version) {
            failed.push(format!("stopped before {path}: another version is live"));
            break;
        }
        let head = format!("GET {path} HTTP/1.1\r\nHost: {host}");
        let (Ok(request), Ok(probe)) = (raw::read_request(&mut Cursor::new(format!("{head}\r\n\r\n")), head.len().saturating_add(4)), http::parse(head.as_bytes())) else {
            failed.push(format!("{path} is no request"));
            continue;
        };
        if !for_the_app(site, &probe, true, || false) {
            failed.push(format!("{path} is no page of the app"));
            continue;
        }
        let Some(key) = appcache::key(rule, &request, version, secure) else {
            failed.push(format!("{path} is never kept (bypass)"));
            continue;
        };
        let passed = Passed { site: host, version: None, peer: IpAddr::V4(Ipv4Addr::LOCALHOST), https: secure, body_cap: 0, wait: wait_of(site), add_headers: &added, error_page: None };
        let mut keep = appcache::Keep::new(None, cap);
        let relayed = bridge::relay(&Link::new(socket.to_path_buf()), &request, &mut io::empty(), &mut keep, &passed);
        if relayed.status == 200 && !relayed.refused && !keep.over && is_of(&relayed, version) && cache.store_live(rule, &key, keep.copy, clock()) {
            kept += 1;
        } else {
            failed.push(format!("{path} answered {} and was not kept", relayed.status));
        }
    }
    let total = rule.warm.len().min(azlin_sdt::sitemeta_run::MAX_WARM);
    let tail = if failed.is_empty() { String::new() } else { format!("; {}", failed.join("; ")) };
    format!("app cache: version {version} of {host}: kept {kept} of {total} warm paths{tail}")
}

/// A request that goes to an app.
pub struct Claim {
    shared: Arc<Shared>,
    /// The socket of the runner of this proxy.
    socket: PathBuf,
    request: raw::Request,
    /// The request as the gate of the sign-in reads it, and the headers it looks at.
    probe: http::Request,
    extras: http::Extras,
    /// The version this visitor is given (the live one, the new one of a share, the one of a preview link), the `Set-Cookie` lines that go
    /// with it, and whether the answer is private to the visitor.
    site: Arc<Site>,
    cookies: Vec<String>,
    between: bool,
}

/// Whether the request in `head` is for the app of a site: the site is the one the host (or, over TLS, the name of the handshake) names,
/// it has an app, and the path is no file that the proxy gives itself (`[[routes.static]]` from the tree, or a path that is denied or
/// redirected; a path of `preview_only` is one for a visitor with a preview link only). `None` for everything else, which the proxy
/// answers as it always did.
#[must_use]
pub fn claims(head: &[u8], mode: &Mode, sites: &Sites, server_name: Option<&str>, address: Option<IpAddr>, now: u64) -> Option<Claim> {
    if matches!(mode, Mode::Redirect { .. }) {
        return None;
    }
    // The head that the listener keeps ends before its blank line. The reader of azrun reads up to that line, so it is put back.
    let mut text = head.to_vec();
    text.extend_from_slice(b"\r\n\r\n");
    let mut request = raw::read_request(&mut Cursor::new(text), head.len().saturating_add(4)).ok()?;
    // The address is judged up to a `#`, which no browser sends, so nothing behind one is passed on: a router may read it as part of the path.
    let hash = request.target.find('#');
    if let Some(at) = hash {
        request.target.truncate(at);
    }
    // The path is judged with one slash at its start, so it is passed on with one: a router that takes the address apart reads `//x/members`
    // as the host x.
    let doubled = request.target.starts_with("//");
    if doubled {
        request.target = format!("/{}", request.target.trim_start_matches('/'));
    }
    let host = request.header("Host")?.split(':').next()?.to_ascii_lowercase();
    let shared = match mode {
        Mode::Tls { .. } => {
            let name = server_name?;
            if host != name {
                return None;
            }
            sites.get(name)?
        }
        _ => match sites.route_plain(Some(host.as_str())) {
            Route::Site(shared) => shared,
            _ => return None,
        },
    };
    // The path as the proxy reads it for a file, decoded and made plain: the request is asked as a GET for that (a head, as `read_head`
    // keeps it, ends before its blank line).
    let mut probe = http::parse(format!("GET {} HTTP/1.1\r\nHost: {host}", request.target).as_bytes()).ok()?;
    if doubled {
        // The gate of the sign-in is asked about the path as the visitor sent it.
        probe.sent.insert(0, '/');
    }
    if hash.is_some() {
        probe.sent.push('#');
    }
    // The version comes first, as `serve` answers with it: a share or a preview may have an app while the live version is plain pages, and rules
    // of its own.
    let extras = http::extras(head);
    let visit = Visit { address, extras: &extras, secure: mode.is_tls() };
    let Chosen::Serve { site: Some(site), cookies, between, .. } = rollout::choose(&shared, &probe, &visit, now) else { return None };
    site.meta.as_ref()?.run.as_ref()?;
    let file_method = matches!(request.method.as_str(), "GET" | "HEAD");
    // The cookies are read as `choose` reads them: all headers together.
    if !for_the_app(&site, &probe, file_method, || rollout::holds_preview(&shared, extras.cookie.as_deref(), now)) {
        return None;
    }
    // The session is between the visitor and the proxy: the app does not get it.
    crate::visitor::front::without_own_cookies(&mut request.headers);
    let socket = sites.runner().map_or_else(|| socket_for(Path::new(DEFAULT_ROOT)), Path::to_path_buf);
    Some(Claim { shared, socket, request, probe, extras, site, cookies, between })
}

/// Whether `probe` goes to the app of `live`: no path that is denied or redirected, and for a `GET` or `HEAD` (`file_method`) no file that
/// the proxy gives itself ([`Site::gives`]). A path of `preview_only` goes to the app for a visitor who holds a preview
/// link that is still on (`preview`); everybody else gets the 403.
fn for_the_app(live: &Site, probe: &http::Request, file_method: bool, preview: impl FnOnce() -> bool) -> bool {
    if live.meta.is_none() {
        return false;
    }
    match live.route(&probe.path, probe.query.as_deref()) {
        FileRoute::Denied(_) => live.preview_only(&probe.path) && preview(),
        FileRoute::Redirect { .. } => false,
        FileRoute::File { file, .. } if file_method && live.gives(&probe.path, file) => false,
        _ => true,
    }
}

/// The wire seen from the two sides of the relay, one after the other: the reader and the writer both borrow it for the length of one call.
struct WireReader<'a, 'b> {
    wire: &'a RefCell<&'b mut Wire>,
    seconds: u64,
}

impl Read for WireReader<'_, '_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.wire.borrow_mut().read_by(buf, Instant::now() + Duration::from_secs(self.seconds))
    }
}

struct WireWriter<'a, 'b> {
    wire: &'a RefCell<&'b mut Wire>,
}

impl Write for WireWriter<'_, '_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.wire.borrow_mut().write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.wire.borrow_mut().flush()
    }
}

/// The page that the site shows when its app cannot answer (`error_503` of its routes), when the version keeps it in memory.
fn error_page(site: &Site) -> Option<Arc<[u8]>> {
    let meta = site.meta.as_ref()?;
    let file = site.get(meta.routes.error_503.as_deref()?.trim_start_matches('/')).filter(|file| !runs_as_code(&file.path))?;
    site.pinned(file).identity.clone()
}

/// Whether the answer comes from `version`. While a new version starts, the one before answers for the live site, and its page is not kept as one of
/// the new version. A runner of an earlier version does not say.
fn is_of(relayed: &bridge::Relayed, version: u64) -> bool {
    relayed.version.is_none_or(|from| from == version)
}

/// Whose failure an answer of the runner is. A request whose body did not come to its end was broken off by the visitor, or never reached
/// the runner: no version is at fault.
fn fault_of(relayed: &bridge::Relayed) -> Fault {
    match (relayed.status >= 500, relayed.body_read, relayed.refused) {
        (_, true, true) => Fault::Runner,
        (true, true, false) => Fault::Version,
        _ => Fault::None,
    }
}

/// Passes the request of a claim to the runner and writes the answer. `rest` is what the client sent after the head (the start of its body),
/// `read_seconds` how long the proxy waits for the client for each part of the body. The version that answers is the one of the claim.
pub(crate) fn serve(claim: &Claim, rest: Vec<u8>, wire: &mut Wire, address: Option<IpAddr>, secure: bool, read_seconds: u64, now: u64) {
    claim.shared.touch(now);
    let started = Instant::now();
    // Who may see it is asked here, where the request is passed on, about the very request that the app gets.
    let private = match crate::visitor::front::guard(&claim.shared, &claim.probe, &claim.request.method, &claim.extras, now) {
        crate::visitor::front::Guard::Open => false,
        crate::visitor::front::Guard::Private => true,
        crate::visitor::front::Guard::Refused(mut response) => {
            if secure && claim.shared.get().is_some_and(|live| crate::certs::vouched(live.dir())) {
                http::add_hsts(&mut response);
            }
            let _ = http::write_response(wire, &response, None);
            return;
        }
    };
    // [`claims`] chose the version and asked its rules, so nothing here chooses again: a share that moves between the two is no way round them.
    let (site, cookies, between) = (Arc::clone(&claim.site), claim.cookies.clone(), claim.between);
    let Some(run) = site.meta.as_ref().and_then(|meta| meta.run.as_ref()) else { return };
    let Some(host) = claim.shared.app_name().or_else(|| host_of(&site)) else { return };
    let count = |version: u64, status: u16, way: Way, fault: Fault| claim.shared.traffic.count(version, status, started.elapsed(), way, fault, address);
    let live = claim.shared.get().map(|live| live.version);
    // A page that the proxy keeps answers at once; a stale one starts one request in the background for a new one.
    let rule = site.meta.as_ref().and_then(|meta| meta.app_cache.as_ref()).filter(|_| !between && !private && cookies.is_empty());
    let kept = rule.and_then(|rule| appcache::key(rule, &claim.request, site.version, secure).map(|key| (rule, key)));
    if let Some((rule, key)) = &kept {
        let cache = &claim.shared.app_cache;
        match cache.look(rule, key, now) {
            Look::Fresh { bytes, age } => {
                count(site.version, 200, Way::Cache, Fault::None);
                let _ = wire.write_all(&appcache::with_age(&bytes, age));
                return;
            }
            Look::Stale { bytes, age, refresh } => {
                count(site.version, 200, Way::Cache, Fault::None);
                if refresh {
                    refresh_in_background(claim, &site, &host, (*rule).clone(), key.clone(), address, secure, live, now);
                }
                let _ = wire.write_all(&appcache::with_age(&bytes, age));
                return;
            }
            Look::Miss => {}
        }
    }
    let mut added: Vec<(String, String)> = site.always().to_vec();
    added.extend(cookies.into_iter().map(|cookie| ("Set-Cookie".to_string(), cookie)));
    if between || private {
        added.push(("Vary".to_string(), "Cookie".to_string()));
    }
    if private {
        added.push(("Cache-Control".to_string(), "private, no-cache".to_string()));
    }
    if secure && crate::certs::vouched(site.dir()) {
        added.push(("Strict-Transport-Security".to_string(), format!("max-age={}", http::HSTS_SECONDS)));
    }
    let page = error_page(&site);
    let passed = Passed {
        site: &host,
        version: (live != Some(site.version)).then_some(site.version),
        peer: address.unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        https: secure,
        body_cap: run.limits.body_mb.saturating_mul(1024 * 1024),
        wait: Duration::from_secs(run.limits.request_seconds.saturating_add(5)),
        add_headers: &added,
        error_page: page.as_deref(),
    };
    let cell = RefCell::new(&mut *wire);
    let mut reader = BufReader::new(Cursor::new(rest).chain(WireReader { wire: &cell, seconds: read_seconds }));
    let mut writer = WireWriter { wire: &cell };
    let link = Link::new(claim.socket.clone());
    let cap = kept.as_ref().map_or(0, |(rule, _)| usize::try_from(rule.max_entry_kb.saturating_mul(1024)).unwrap_or(usize::MAX));
    let mut keep = appcache::Keep::new(Some(&mut writer as &mut dyn Write), cap);
    let relayed = bridge::relay(&link, &claim.request, &mut reader, &mut keep, &passed);
    // What the proxy refused by itself (a body that is too large, an app that starts) is no answer of the app.
    let way = if relayed.refused { Way::File } else { Way::App { asked: kept.is_some() } };
    count(relayed.version.unwrap_or(site.version), relayed.status, way, fault_of(&relayed));
    if let Some((rule, key)) = &kept {
        if relayed.status == 200 && !relayed.refused && !keep.over && is_of(&relayed, site.version) {
            let copy = std::mem::take(&mut keep.copy);
            claim.shared.app_cache.store(rule, key, copy, now);
        } else {
            claim.shared.app_cache.release(key);
        }
    } else if appcache::changes(&claim.request.method) && relayed.status < 400 && !relayed.refused {
        claim.shared.app_cache.purge();
    }
}

/// Asks the app for a new page of `key` in a thread of its own, with the request of this visitor and no body, and keeps the answer when it
/// may be kept. At most one runs for a key at a time ([`Look::Stale`] says which request starts it).
#[allow(clippy::too_many_arguments)]
fn refresh_in_background(claim: &Claim, site: &Site, host: &str, rule: azlin_sdt::sitemeta_run::AppCache, key: appcache::Key, address: Option<IpAddr>, secure: bool, live: Option<u64>, now: u64) {
    let shared = Arc::clone(&claim.shared);
    let request = claim.request.clone();
    let socket = claim.socket.clone();
    let host = host.to_string();
    let version = (live != Some(site.version)).then_some(site.version);
    let wait = wait_of(site);
    let added = kept_headers(site, secure);
    let (kept_key, wanted) = (key.clone(), site.version);
    let spawned = std::thread::Builder::new().name("app-cache-refresh".to_string()).spawn(move || {
        let passed = Passed { site: &host, version, peer: address.unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST)), https: secure, body_cap: 0, wait, add_headers: &added, error_page: None };
        let cap = usize::try_from(rule.max_entry_kb.saturating_mul(1024)).unwrap_or(usize::MAX);
        let mut keep = appcache::Keep::new(None, cap);
        let relayed = bridge::relay(&Link::new(socket), &request, &mut io::empty(), &mut keep, &passed);
        if relayed.status == 200 && !relayed.refused && !keep.over && is_of(&relayed, wanted) {
            shared.app_cache.store(&rule, &key, keep.copy, now);
        } else {
            shared.app_cache.release(&key);
        }
    });
    if spawned.is_err() {
        claim.shared.app_cache.release(&kept_key);
    }
}

#[cfg(test)]
#[path = "app_test.rs"]
mod tests;

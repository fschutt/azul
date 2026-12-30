//! Keeps the app runner in step with the server functions of a site: the versions that visitors can be shown are announced with their
//! functions, their secrets and the way to the database, and the ones that nobody uses any more are stopped. The loop of the site calls
//! [`Service::look`] with each look, after the one at the app.
//!
//! A version that was replaced keeps its functions for a while: a page that a visitor opened before the deploy still calls the functions of
//! its own version, with the code that belongs to it.

use std::{collections::BTreeMap, path::Path, sync::Arc};

use azlin_sdt::{
    pack::FUNCTIONS_MODULE,
    sitemeta::SiteMeta,
    sitemeta_run::{MountSource, Program},
    sitemeta_web::{Code, CodeProgram, ServerFunction},
};
use azrun::{
    bridge::{self, Link},
    functions::{
        set::{self, FunctionSet, Runtime},
        GUEST_TREE,
    },
};

use super::{
    reach::{self, connect_public},
    Functions, Version,
};
use crate::{
    app::{self, NoSecrets},
    door::Door,
    peers::secrets::Secret,
    relay::audit::AuditLog,
    runner_says::{missing_runner, socket_for},
    server::Shared,
    service_state::{ServiceState, Word},
    site::Site,
    store::Store,
};

/// How long the functions of a version that was replaced stay for the pages that are open.
const GRACE_SECONDS: u64 = 600;
/// The bytes of the audit log in one file, and the files that are kept.
const AUDIT_BYTES: u64 = 16 * 1024 * 1024;
const AUDIT_FILES: usize = 5;

/// How the functions of a site stand after a look.
struct Told {
    /// A sandbox stands by for the live version, or one of its calls was answered.
    ready: bool,
    /// Why another version than the live one has no functions, for example a preview that waits for a secret. Empty when they all have them.
    beside: String,
}

struct Shown {
    site: Arc<Site>,
    /// When its functions go, for a version that visitors are no longer shown.
    until: Option<u64>,
}

/// What one look at a site has for all its versions.
struct To<'a> {
    store: &'a Store,
    shared: &'a Shared,
    host: &'a str,
    relay: Option<&'a azrun::plan::RelayLink>,
    group: Option<u32>,
    link: &'a Link,
}

/// The functions of one site, held by its loop.
#[derive(Default)]
pub struct Service {
    desk: Option<Arc<Functions>>,
    door: Option<Door>,
    shown: Vec<Shown>,
    /// What the runner was told, by version: the digest of the announcement and whether it is the live one.
    told: BTreeMap<u64, (String, bool)>,
    /// The versions whose files are laid out, each with its root: a number may come again with other files.
    laid: BTreeMap<u64, [u8; 32]>,
    said: String,
}

fn functions_of(site: &Site) -> &[ServerFunction] {
    site.meta.as_ref().map_or(&[], |meta| meta.web.functions.as_slice())
}

/// The secrets that the functions of a version may see: all of `[run]` for PHP, and for a program of the site the ones that its functions name.
fn secret_names(meta: &SiteMeta) -> Vec<String> {
    match meta.web.program() {
        None => Vec::new(),
        Some(CodeProgram::Php) => meta.run.as_ref().map(|run| run.secrets.clone()).unwrap_or_default(),
        Some(CodeProgram::Module(_)) => meta.web.secrets(),
    }
}

/// The values of the secrets that the functions of a version may see.
///
/// PHP shares them with the app of the site, and there the proxy makes a value for a name that nobody has set: `WP_SECRET` has one from the first
/// start. The program of a site mostly asks for the key of another service. A value that was made here would look like a wrong key there, so the version
/// waits, and the status of the site names what to set.
fn secrets_for(store: &Store, shared: &Shared, host: &str, meta: &SiteMeta, relay: Option<&azrun::plan::RelayLink>) -> Result<Vec<(String, String)>, NoSecrets> {
    let (root, names) = (store.proxy_root(), secret_names(meta));
    match meta.web.program() {
        None | Some(CodeProgram::Php) => {}
        Some(CodeProgram::Module(_)) => {
            // The password for the relay is made here for each site, and nobody sets it.
            let is_there = |name: &str| (relay.is_some() && name == "DB_PASSWORD") || Secret::read(root, host, name).is_some();
            let unset: Vec<String> = names.iter().filter(|name| !is_there(name)).cloned().collect();
            if !unset.is_empty() {
                return Err(NoSecrets::Unset(unset));
            }
        }
    }
    app::secrets_of(root, host, &names, relay, shared.hub().map(Arc::as_ref))
}

/// What runs the functions of a version, the folder in which they find its files, and the variables that all of them share.
fn runtime_of(meta: &SiteMeta, tree: &Path) -> Result<(Runtime, String, Vec<(String, String)>), String> {
    match meta.web.program() {
        None => Err("this version has no server functions".to_string()),
        Some(CodeProgram::Php) => {
            let run = meta.run.as_ref().ok_or("the site has no run in azproxy.json, which names the PHP for its functions")?;
            let Program::Package { sha256, .. } = &run.program else { return Err("run.runtime of azproxy.json names the PHP for the functions of the site".to_string()) };
            if !tree.join(set::BOOT_FILE).is_file() {
                return Err("this version was packaged without the file that loads its functions: package it again with this azproxy".to_string());
            }
            let guest = run.mounts.iter().find(|mount| mount.source == MountSource::Tree).map_or_else(|| GUEST_TREE.to_string(), |mount| mount.guest.clone());
            Ok((Runtime::FromTools { sha256: sha256.clone(), program: "php".to_string(), command: Vec::new() }, guest, run.env.clone()))
        }
        Some(CodeProgram::Module(file)) => {
            // The packager puts it into the folder of the proxy. A package that has it only at its own path gives it to every visitor.
            let module = FUNCTIONS_MODULE.trim_start_matches('/');
            if !tree.join(module).is_file() {
                return Err(format!("this version has the program of its functions, {file}, where everybody can download it, or not at all: package it again with this azproxy"));
            }
            let called = file.strip_prefix("files/").unwrap_or(file).to_string();
            Ok((Runtime::OfTheSite { module: module.to_string(), called }, GUEST_TREE.to_string(), Vec::new()))
        }
    }
}

/// A function as the runner is told of it.
fn announced(function: &ServerFunction) -> set::Function {
    set::Function {
        name: function.name.clone(),
        code: match &function.code {
            Code::Method { class, method } => set::Code::Method { class: class.clone(), method: method.clone() },
            Code::Function(name) => set::Code::Function(name.clone()),
            Code::Module { function, .. } => set::Code::Module(function.clone()),
        },
        hook: function.hook.is_some(),
        reach: function.reach.iter().map(|reach| (reach.host.clone(), reach.port)).collect(),
        time_ms: function.limits.time_ms,
        memory_bytes: function.limits.memory_bytes,
        output_bytes: usize::try_from(function.limits.output_bytes).unwrap_or(usize::MAX),
        env: function.env.clone(),
    }
}

/// The announcement of a version.
fn set_of(site: &Site, host: &str, live: bool, secrets: Vec<(String, String)>, relay: Option<azrun::plan::RelayLink>, reach_socket: Option<&Path>) -> Result<FunctionSet, String> {
    let meta = site.meta.as_ref().ok_or("this version has no azproxy.json")?;
    let tree = site.dir().join("tree");
    let (runtime, guest, env) = runtime_of(meta, &tree)?;
    let functions = functions_of(site).iter().map(announced).collect();
    Ok(FunctionSet {
        site: host.to_string(),
        version: site.version,
        tree,
        guest,
        runtime,
        env,
        secrets,
        relay,
        reach_socket: reach_socket.map(Path::to_path_buf),
        functions,
        live,
    })
}

impl Service {
    /// The versions whose functions are kept now: the ones visitors are shown, and for a while the ones before.
    fn versions(&mut self, shared: &Shared, now: u64) {
        let current: Vec<Arc<Site>> = app::shown_with(shared, now, &|site| !functions_of(site).is_empty());
        for shown in &mut self.shown {
            let here = current.iter().any(|site| site.root == shown.site.root);
            shown.until = if here { None } else { shown.until.or(Some(now + GRACE_SECONDS)) };
        }
        self.shown.retain(|shown| shown.until.is_none_or(|until| until > now));
        for site in current {
            if !self.shown.iter().any(|shown| shown.site.root == site.root) {
                self.shown.push(Shown { site, until: None });
            }
        }
    }

    /// One look. Returns whether the loop is to look again soon.
    pub fn look(&mut self, store: &Store, shared: &Shared, now: u64, log: &mut dyn FnMut(&str)) -> bool {
        // A site that is still being loaded has no version yet: nothing is taken away from it.
        if shared.get().is_none() {
            return false;
        }
        self.versions(shared, now);
        let state_file = store.functions_state_file();
        let Some(host) = self.shown.first().and_then(|shown| app::host_of(&shown.site)) else {
            if self.desk.is_some() {
                let link = Link::new(socket_for(store.proxy_root()));
                if let Some(desk) = &self.desk {
                    for version in self.told.keys() {
                        let _ = link.stop_functions(desk.host(), *version);
                    }
                }
                *self = Service::default();
                shared.set_functions(None);
                log("functions: the site has no server functions any more");
            }
            let _ = std::fs::remove_file(state_file);
            return false;
        };
        let live = shared.get().map(|site| site.root);
        let result = self.tell(store, shared, &host, live);
        let (word, note, again) = match &result {
            Ok(told) => (if told.ready { Word::Ready } else { Word::Starting }, told.beside.clone(), !told.ready || !told.beside.is_empty()),
            Err(why) => (Word::Failed, why.clone(), true),
        };
        if note != self.said {
            if !note.is_empty() {
                log(&format!("functions: {note}"));
            }
            self.said.clone_from(&note);
        }
        let _ = ServiceState::new(now, word, shared.get().map_or(0, |site| site.version), &note).note_in(&state_file);
        if let Some(desk) = &self.desk {
            desk.tidy(now);
        }
        again
    }

    fn desk(&mut self, store: &Store, shared: &Shared, host: &str) -> Arc<Functions> {
        if let Some(desk) = &self.desk {
            return Arc::clone(desk);
        }
        let audit = AuditLog::open(store.functions_audit_file(), AUDIT_BYTES, AUDIT_FILES).ok();
        let say: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(|line: &str| eprintln!("azproxy: {line}"));
        let desk = Arc::new(Functions::new(host, Arc::new(Link::new(socket_for(store.proxy_root()))), audit, say).counted_in(Arc::clone(&shared.numbers)));
        shared.set_functions(Some(Arc::clone(&desk)));
        self.desk = Some(Arc::clone(&desk));
        desk
    }

    /// Lays out the files of a version and announces it, when that is still to do.
    fn tell_version(&mut self, to: &To<'_>, site: &Arc<Site>, is_live: bool) -> Result<(), String> {
        let root = to.store.proxy_root();
        // Before the files: a version that waits for a secret would have them laid out again at every look.
        let secrets = site.meta.as_deref().map_or_else(|| Ok(Vec::new()), |meta| secrets_for(to.store, to.shared, to.host, meta, to.relay)).map_err(|why| why.words(to.host))?;
        // Once for each version: this looks at every file of it.
        if !self.told.contains_key(&site.version) || self.laid.get(&site.version) != Some(&site.root) {
            if let Some(group) = to.group {
                app::open_the_way(root, site.dir(), group)?;
            }
            bridge::materialize_tree(site.dir(), env!("CARGO_PKG_VERSION"), to.group).map_err(|note| format!("the files of version {} cannot be laid out: {note}", site.version))?;
            self.laid.insert(site.version, site.root);
        }
        // After the files: it looks whether the program of the functions is among them.
        let set = set_of(site, to.host, is_live, secrets, to.relay.cloned(), self.door.as_ref().map(Door::socket))?;
        let told = (set.id(), is_live);
        if self.told.get(&site.version) != Some(&told) {
            to.link.announce_functions(&set).map_err(|note| format!("app runner: {note}"))?;
            self.told.insert(site.version, told);
        }
        Ok(())
    }

    /// Announces what the runner does not know yet and stops what is over. The error is why the live version has no functions.
    fn tell(&mut self, store: &Store, shared: &Shared, host: &str, live: Option<[u8; 32]>) -> Result<Told, String> {
        let desk = self.desk(store, shared, host);
        desk.set_versions(
            self.shown.iter().map(|shown| Version { root: shown.site.root, number: shown.site.version, live: Some(shown.site.root) == live, list: Arc::new(functions_of(&shown.site).to_vec()) }).collect(),
        );
        if let Some(why) = missing_runner(store.proxy_root()) {
            return Err(why);
        }
        let group = app::runner_group(store);
        let relay = app::relay_for(store, shared)?;
        if self.shown.iter().any(|shown| functions_of(&shown.site).iter().any(|function| !function.reach.is_empty())) && self.door.is_none() {
            let (may, line) = (Arc::clone(&desk), Arc::new(|line: &str| eprintln!("azproxy: {line}")));
            self.door = Some(reach::open(&store.reach_socket(host), group, Arc::new(move |asked| may.may_reach(asked)), Arc::new(connect_public), line)?);
        }
        let link = Link::new(socket_for(store.proxy_root()));
        let state = link.state(None).map_err(|note| format!("app runner: {note}"))?;
        if state["server_functions"].as_bool() != Some(true) {
            return Err(state["no_functions"].as_str().unwrap_or("the app runner of this server runs no server functions: update it (azproxy update)").to_string());
        }
        let known: Vec<serde_json::Value> = state["functions"]["sites"][host]["versions"].as_array().cloned().unwrap_or_default();
        // A runner that was started again knows nothing.
        self.told.retain(|version, _| known.iter().any(|one| one["version"] == *version));
        // A preview that made room for a version of the owner has no files any more.
        self.shown.retain(|shown| Some(shown.site.root) == live || shown.site.dir().is_dir());
        // Why a version has no functions, each in a sentence: it waits for a secret, its files cannot be laid out, or the runner does not take it. The others go on.
        let (mut live_waits, mut beside) = (None, Vec::new());
        let to = To { store, shared, host, relay: relay.as_ref(), group, link: &link };
        for site in self.shown.iter().map(|shown| Arc::clone(&shown.site)).collect::<Vec<_>>() {
            let is_live = Some(site.root) == live;
            match self.tell_version(&to, &site, is_live) {
                Ok(()) => {}
                Err(why) if is_live => live_waits = Some(why),
                Err(why) => beside.push(format!("version {} waits: {why}", site.version)),
            }
        }
        for version in known.iter().filter_map(|one| one["version"].as_u64()).filter(|version| !self.shown.iter().any(|shown| shown.site.version == *version)) {
            let _ = link.stop_functions(host, version);
            self.told.remove(&version);
            self.laid.remove(&version);
        }
        if let Some(why) = live_waits {
            return Err(why);
        }
        let beside = beside.join("; ");
        let state = link.state(None).map_err(|note| format!("app runner: {note}"))?;
        let number = self.shown.iter().find(|shown| Some(shown.site.root) == live).map(|shown| shown.site.version);
        let Some(number) = number else { return Ok(Told { ready: true, beside }) };
        let one = state["functions"]["sites"][host]["versions"].as_array().and_then(|list| list.iter().find(|one| one["version"] == number)).cloned().unwrap_or_default();
        match one["trouble"].as_str() {
            Some(why) => Err(why.to_string()),
            None => Ok(Told { ready: one["ready"].as_u64().unwrap_or(0) > 0 || one["ok"].as_u64().unwrap_or(0) > 0, beside }),
        }
    }
}

#[cfg(test)]
#[path = "service_test.rs"]
mod tests;

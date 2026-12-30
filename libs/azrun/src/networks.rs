//! The networks of one runner, each with a [`Runner`] of its own.
//!
//! A server that goes from one network to another serves the sites of both until each site is published in the new one. The same host is then there
//! twice: another version of its files, other secrets, other uploads. Nothing of the one may be read by the other, so every network has its own home
//! (`HOME/networks/NAME`), its own list of sites and its own logs. What belongs to the machine is there once for all: the ports, the memory caps,
//! the compiled runtimes, and the number of versions that run.
//!
//! The uploads of a site come along on one call only, [`Networks::bring`]: the owner has said in the signed text of the site that this copy goes on
//! where the old one ends.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
};

use azlin_contain::Wall;
use azlin_sdt::sitemeta::Mode as SdtMode;
use serde_json::{json, Value};

use crate::{
    bring::{self, Brings},
    instance::Context,
    limits::Limits,
    mounts,
    network::{Network, FOLDER},
    plan::host_ok,
    runner::{ApiError, Runner},
};

/// The networks that one run of this program keeps. A server is in one at a time, and serves the sites of earlier ones until they are published anew.
const MOST: usize = 64;

struct Table {
    runners: BTreeMap<Network, Arc<Runner>>,
    /// The program ends: no network begins any more.
    over: bool,
}

/// Every network that this runner has sites of.
pub struct Networks {
    /// What all networks share; its `home` is the one of the whole runner.
    ctx: Context,
    sdt_mode: SdtMode,
    table: Mutex<Table>,
    /// The sites whose files are being copied, or were not, by the network they come to.
    bringing: Mutex<BTreeMap<(Network, String), Brings>>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Networks {
    /// `ctx.home` is the home of the whole runner. How `sdt_mode` counts is said at [`Runner::start`].
    #[must_use]
    pub fn new(ctx: Context, sdt_mode: SdtMode) -> Arc<Networks> {
        Arc::new(Networks { ctx, sdt_mode, table: Mutex::new(Table { runners: BTreeMap::new(), over: false }), bringing: Mutex::default() })
    }

    #[must_use]
    pub fn limits(&self) -> &Limits {
        &self.ctx.limits
    }

    fn home_of(&self, network: &Network) -> PathBuf {
        self.ctx.home.join(FOLDER).join(network.as_str())
    }

    /// The runner of one network; it begins with the first call that names the network.
    ///
    /// # Errors
    ///
    /// 429 for one network more than [`MOST`], 503 while the program ends or when the system has no thread left, 500 when its folder cannot be made.
    pub fn of(&self, network: &Network) -> Result<Arc<Runner>, ApiError> {
        let mut table = locked(&self.table);
        if let Some(runner) = table.runners.get(network) {
            return Ok(Arc::clone(runner));
        }
        if table.over {
            return Err(ApiError::new(503, "this runner ends: ask the next one in a moment"));
        }
        if table.runners.len() >= MOST {
            return Err(ApiError::new(429, format!("this runner has sites of {MOST} networks already: start it again, and it forgets the ones that are over")));
        }
        let home = self.home_of(network);
        mounts::make_private_dir(&home).map_err(|error| ApiError::new(500, format!("{}: {error}", home.display())))?;
        let runner = Runner::start(Arc::new(self.ctx.in_the_home(home)), self.sdt_mode)?;
        table.runners.insert(network.clone(), Arc::clone(&runner));
        Ok(runner)
    }

    /// Whether a call has named this network before, so that its runner is there.
    #[must_use]
    pub fn knows(&self, network: &Network) -> bool {
        locked(&self.table).runners.contains_key(network)
    }

    /// Deletes a piece of what waits to be deleted in the networks that nobody has named since this program began ([`crate::gone`]). The runner of a
    /// network does that for its own, and a network that the server left has none.
    pub fn empty_the_others(&self) {
        for home in std::fs::read_dir(self.ctx.home.join(FOLDER)).into_iter().flatten().flatten() {
            let network = home.file_name().to_str().and_then(Network::parse);
            if network.is_some_and(|network| !self.knows(&network)) {
                crate::gone::empty(&home.path());
            }
        }
    }

    fn all(&self) -> Vec<(Network, Arc<Runner>)> {
        locked(&self.table).runners.iter().map(|(network, runner)| (network.clone(), Arc::clone(runner))).collect()
    }

    /// The state of every network. The watchdog asks for it, so an answer says that no lock of any of them hangs.
    ///
    /// # Errors
    ///
    /// As [`Runner::state`].
    pub fn state(&self) -> Result<Value, ApiError> {
        let mut networks = serde_json::Map::new();
        for (network, runner) in self.all() {
            networks.insert(network.to_string(), runner.state(None)?);
        }
        Ok(json!({ "program": "azrun", "version": crate::VERSION, "networks": networks }))
    }

    /// Takes over the files that the apps of `site` wrote in the network `from`: its app there ends, and a copy of its folders becomes the ones of the site
    /// in `to`. What lies in `from` stays as it is. The answer comes at once, and the copy goes on behind it: the caller asks again until it is done.
    /// A copy that failed says so once, and the call after that begins it anew.
    ///
    /// # Errors
    ///
    /// 400 for a site that is no host name or for one network twice, 500 for a folder that cannot be read; otherwise as [`Networks::of`].
    pub fn bring(self: &Arc<Self>, to: &Network, from: &Network, site: &str) -> Result<Brings, ApiError> {
        if !host_ok(site) {
            return Err(ApiError::new(400, format!("site {site:?} is a host name of lower-case letters, digits, - and .")));
        }
        if to == from {
            return Err(ApiError::new(400, format!("the files of {site} are in {to} already")));
        }
        let (new, old) = (self.of(to)?, self.of(from)?);
        let key = (to.clone(), site.to_string());
        let mut bringing = locked(&self.bringing);
        match bringing.get(&key) {
            Some(Brings::Copying) => return Ok(Brings::Copying),
            // It is said once: whoever asks again wants another try.
            Some(Brings::Failed { .. }) => return Ok(bringing.remove(&key).unwrap_or(Brings::Copying)),
            // The disk says these two, also to a runner that began since.
            Some(Brings::Done { .. } | Brings::Refused { .. }) | None => {}
        }
        if let Some(stands) = bring::stands(&new.context().home, from, site).map_err(|why| ApiError::new(500, why))? {
            return Ok(stands);
        }
        bringing.insert(key.clone(), Brings::Copying);
        drop(bringing);
        let (networks, from, name, of) = (Arc::clone(self), from.clone(), site.to_string(), key.clone());
        let started = thread::Builder::new().name("azrun-bring".to_string()).spawn(move || {
            let mut ended = Brings::Failed { why: "a fault of the runner ended the copy, and its log says where".to_string() };
            crate::fault::hold("azrun", &Wall::new(), format_args!("the copy of the files of {name}"), || ended = bring::bring(&old, &new, &from, &name));
            new.stays(&name);
            // A fault after the last step changes nothing about the files: they are here.
            if let Ok(Some(done @ Brings::Done { .. })) = bring::stands(&new.context().home, &from, &name) {
                ended = done;
            }
            if !matches!(ended, Brings::Done { .. }) {
                // The site goes on where it was.
                old.stays(&name);
            }
            locked(&networks.bringing).insert(of, ended);
        });
        if let Err(error) = started {
            locked(&self.bringing).remove(&key);
            return Err(ApiError::new(500, format!("the system gave no thread for the copy: {error}")));
        }
        Ok(Brings::Copying)
    }

    /// Stops every version of every network and waits for the processes.
    pub fn shutdown(&self) {
        locked(&self.table).over = true;
        let all = self.all();
        // All at once: each may take the time that an app has to end.
        thread::scope(|scope| {
            for (_, runner) in &all {
                if thread::Builder::new().name("azrun-ending".to_string()).spawn_scoped(scope, || runner.shutdown()).is_err() {
                    runner.shutdown();
                }
            }
        });
    }
}

#[cfg(test)]
#[path = "networks_test.rs"]
mod tests;

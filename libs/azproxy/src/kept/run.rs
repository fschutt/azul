//! The thread that keeps the pages of all sites up to date: four times a second it looks what is due, and starts the renders, so many at once
//! for a site as its app takes, and so many for the proxy as the machine has cores. No request of a visitor waits for it.

use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};

use super::{
    ask::Door,
    deploy::{self, Setup},
    disk, fixed,
    render::{self, App, Haste},
    Due, Kept, Reason,
};
use crate::{
    clock::Clock,
    server::Shared,
    site::Site,
    sites::Sites,
};

/// The time between two looks.
const STEP: Duration = Duration::from_millis(250);
/// The most renders of one site at the same moment, whatever its app takes.
const MOST_OF_A_SITE: usize = 4;
/// The most copies that one look brings to the disk.
const MOST_TO_DISK: usize = 16;

/// What the renderer needs to know of a site that is not in [`Shared`].
pub trait Around: Send + Sync {
    /// Who asks the app of the site; `None` for a site whose app cannot be asked (yet).
    fn app(&self, host: &str, shared: &Arc<Shared>) -> Option<Arc<dyn App>>;
    /// The folder of the site (`sites/HOST`); `None` when nothing is kept on the disk.
    fn folder(&self, host: &str) -> Option<PathBuf>;
    /// Whether visitors come over HTTPS, and to which port.
    fn door(&self, host: &str) -> (bool, u16);
}

/// The renderer of the proxy.
pub struct Renderer {
    sites: Arc<Sites>,
    around: Arc<dyn Around>,
    clock: Clock,
    /// The renders that are on, of all sites.
    on: Arc<AtomicUsize>,
    most: usize,
    pool: Arc<crate::pool::Pool>,
    /// What was seen of each site: the version whose pages were read from the disk, and the last trouble with the disk.
    seen: BTreeMap<String, Seen>,
}

#[derive(Default)]
struct Seen {
    root: Option<[u8; 32]>,
    /// The live version as it was when its files were made ready.
    site: Option<Arc<Site>>,
    trouble: bool,
}

/// Counts a render while it is on.
struct On(Arc<AtomicUsize>);

impl On {
    fn new(count: &Arc<AtomicUsize>) -> On {
        count.fetch_add(1, Ordering::SeqCst);
        On(Arc::clone(count))
    }
}

impl Drop for On {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The renders of one site at the same moment: what its app takes at once, less one for the visitors when it takes more than one.
fn hands(site: &Site) -> usize {
    let places = site.meta.as_ref().and_then(|meta| meta.run.as_ref()).map_or(1, |run| run.limits.concurrency);
    usize::try_from(places).unwrap_or(1).saturating_sub(1).clamp(1, MOST_OF_A_SITE)
}

impl Renderer {
    #[must_use]
    pub fn new(sites: Arc<Sites>, around: Arc<dyn Around>, clock: Clock) -> Renderer {
        let cores = thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
        Renderer { sites, around, clock, on: Arc::default(), most: cores.clamp(2, 8), pool: crate::pool::Pool::new("azproxy-render", Duration::from_secs(30)), seen: BTreeMap::new() }
    }

    /// Looks until `stop` is set.
    pub fn run(&mut self, stop: &AtomicBool) {
        while !stop.load(Ordering::SeqCst) {
            self.look();
            thread::sleep(STEP);
        }
        // What was made last is not lost.
        self.look_at_disks(usize::MAX);
    }

    /// One look at every site. Returns the renders that were started.
    pub fn look(&mut self) -> usize {
        let hosts = self.sites.hosts();
        self.seen.retain(|host, _| hosts.contains(host));
        let mut started = 0;
        for host in hosts {
            let Some(shared) = self.sites.get(&host) else { continue };
            started += self.look_at(&host, &shared);
        }
        self.look_at_disks(MOST_TO_DISK);
        started
    }

    /// How many renders are on.
    #[must_use]
    pub fn is_on(&self) -> usize {
        self.on.load(Ordering::SeqCst)
    }

    fn look_at(&mut self, host: &str, shared: &Arc<Shared>) -> usize {
        let kept = &shared.kept;
        kept.set_host(host);
        let now = (self.clock)();
        shared.show_kept(now);
        let Some(live) = shared.get() else { return 0 };
        let seen = self.seen.entry(host.to_string()).or_default();
        let folder = self.around.folder(host);
        if seen.root != Some(live.root) {
            seen.root = Some(live.root);
            if let Some(folder) = &folder {
                let count = disk::load(kept, folder, &live.root, now);
                if count > 0 {
                    kept.note(format!("pages: {count} of version {} are back from the disk", live.version));
                }
                let mut shown = vec![live.root];
                shown.extend(kept.next().map(|(next, _)| next.root));
                disk::clean(folder, &shown);
            }
        }
        // The files: when the version or the bodies it has in memory are others, and when a page loads one more.
        let other = seen.site.as_ref().is_none_or(|site| !Arc::ptr_eq(site, &live));
        if let Some(loads) = kept.new_loads(&live.root, other) {
            kept.set_files(&live.root, fixed::files_of(&live, &loads, self.sites.pins()));
            seen.site = Some(Arc::clone(&live));
        }
        let Some(app) = self.around.app(host, shared) else { return 0 };
        let mut started = 0;
        if let Some(site) = kept.claim_pages() {
            self.prepare(host, shared, &app, site, folder);
            started += 1;
        }
        let room = hands(&live).saturating_sub(kept.flights().count()).min(self.most.saturating_sub(self.is_on()));
        let now_ms = kept.times(now).now_ms;
        kept.read_links(now, now_ms);
        for due in kept.due(now, now_ms, room) {
            self.start(shared, &app, due);
            started += 1;
        }
        started
    }

    fn start(&self, shared: &Arc<Shared>, app: &Arc<dyn App>, due: Due) {
        let on = On::new(&self.on);
        let (shared, app, clock) = (Arc::clone(shared), Arc::clone(app), Arc::clone(&self.clock));
        let idle = due.reason.is_idle();
        let again = Arc::clone(&shared);
        let ran = self.pool.run(Box::new(move || {
            let _on = on;
            let kept: &Kept = &shared.kept;
            let mut took_ms = 0;
            // Somebody else may have begun it since the look.
            if let Some(lead) = kept.flights().begin(&due.id) {
                let rendered = render::page(kept, app.as_ref(), &due.id, due.class, Haste::Nobody, kept.times(clock()));
                took_ms = rendered.took_ms;
                if due.reason == Reason::Ahead {
                    kept.went_ahead(&due.id, &rendered.end);
                }
                lead.end(rendered.end);
            }
            if idle {
                kept.rested(took_ms, kept.times(0).now_ms);
            }
        }));
        if ran.is_err() && idle {
            // No thread to be had: the next look tries again.
            again.kept.rested(0, 0);
        }
    }

    fn prepare(&self, host: &str, shared: &Arc<Shared>, app: &Arc<dyn App>, site: Arc<Site>, folder: Option<PathBuf>) {
        let (secure, port) = self.around.door(host);
        let on = On::new(&self.on);
        let (shared, app, clock) = (Arc::clone(shared), Arc::clone(app), Arc::clone(&self.clock));
        let (root, again) = (site.root, Arc::clone(&shared));
        let ran = self.pool.run(Box::new(move || {
            let _on = on;
            let setup = Setup { app: app.as_ref(), door: shared.kept.ports().door(secure, port).unwrap_or(Door { secure, port }), hands: hands(&site), clock: &|| shared.kept.times(clock()) };
            let report = deploy::prepare(&shared.kept, &site, &setup);
            if let Some(Err(why)) = folder.filter(|folder| folder.is_dir()).map(|folder| report.save(&folder.join("state").join("pages.json"))) {
                shared.kept.note(format!("pages: the report cannot be written: {why}"));
            }
        }));
        if ran.is_err() {
            // The version goes live without its pages.
            again.kept.give_up_pages(&root);
        }
    }

    fn look_at_disks(&mut self, most: usize) {
        let mut done: HashMap<String, Result<(), String>> = HashMap::new();
        for host in self.sites.hosts() {
            let Some(shared) = self.sites.get(&host) else { continue };
            let folder = shared.of_before().map(|old| old.site().root().to_path_buf()).or_else(|| self.around.folder(&host));
            if let Some(folder) = folder {
                done.insert(host, disk::write(&shared.kept, &folder, most));
            }
        }
        for (host, result) in done {
            let Some(seen) = self.seen.get_mut(&host) else { continue };
            let was = std::mem::replace(&mut seen.trouble, result.is_err());
            // Said once, until it works again.
            if let (Err(why), false, Some(shared)) = (&result, was, self.sites.get(&host)) {
                shared.kept.note(format!("pages: they stay in memory only, the disk takes none: {why}"));
            }
        }
    }
}

#[cfg(test)]
#[path = "run_test.rs"]
mod tests;

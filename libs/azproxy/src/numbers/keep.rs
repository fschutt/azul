//! The thread that keeps the numbers of all sites: it puts them together once a second, writes them once a minute, and writes them once
//! more when the proxy ends. A crash loses at most a minute.

use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use azlin_metrics::tally::{
    book::Book,
    cell::{day_of, hour_of, ServerId},
    shelf::Shelf,
};
use azul_crypto::{rng::OsRng, Rng};

use super::key::{Keys, Seed, SiteKey};
use crate::{
    clock::Clock,
    serve::Trouble,
    server::Shared,
    serverlist,
    sites::Sites,
    store::Store,
};

/// The seconds between two writes of a site with visitors, and of one with none.
const EVERY: u64 = 60;
const EVERY_IDLE: u64 = 600;
/// How long a server of a network waits for the key of today from another one before it makes its own.
const WAIT_FOR_KEY: Duration = Duration::from_secs(30);

/// A site whose numbers are kept.
struct Kept {
    shared: Arc<Shared>,
    written: u64,
    requests: u64,
    /// The day the folder was last put in order.
    tidied: u32,
    /// The key of the site for the seed it was made of.
    key: Option<(Seed, SiteKey)>,
}

/// The numbers of all sites of a proxy.
pub struct Keeper<'a> {
    proxy: &'a Store,
    sites: &'a Sites,
    server: ServerId,
    keys: &'a Keys,
    kept: BTreeMap<String, Kept>,
}

fn random() -> [u8; 8] {
    let mut out = [0u8; 8];
    // Without a random source the id of a folder is the time: it only has to be another one than before.
    if OsRng.fill(&mut out).is_err() {
        out = crate::clock::now().to_be_bytes();
    }
    out
}

/// The id of the server of `proxy` in the numbers: the start of the fingerprint of its key.
#[must_use]
pub fn server_id(proxy: &Store) -> Option<ServerId> {
    ServerId::parse(&crate::control::proxy_fingerprint(proxy).ok()?)
}

/// The name the server has in the signed list of its network, and since when.
fn name_of(proxy: &Store, server: ServerId) -> Option<(u64, String)> {
    let list = serverlist::mine(proxy).ok().flatten()?;
    list.members.iter().find(|member| ServerId::parse(&member.id) == Some(server)).map(|member| (list.serial, member.name.clone()))
}

impl<'a> Keeper<'a> {
    #[must_use]
    pub fn new(proxy: &'a Store, sites: &'a Sites, keys: &'a Keys, server: ServerId) -> Keeper<'a> {
        Keeper { proxy, sites, server, keys, kept: BTreeMap::new() }
    }

    fn folder(&self, host: &str, shared: &Shared) -> Option<std::path::PathBuf> {
        // The visitors of a copy of before are counted in its own folder.
        let site = shared.of_before().map(|old| old.site().clone()).or_else(|| self.proxy.site(host).ok())?;
        // A site that was removed a moment ago gets no folder from here.
        site.state_dir().is_dir().then(|| site.numbers_dir())
    }

    fn open(&self, host: &str, shared: &Shared) -> Result<Option<Shelf>, String> {
        let Some(dir) = self.folder(host, shared) else { return Ok(None) };
        // Not with its parents: the site may be removed at this moment.
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        match builder.create(&dir) {
            Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => return Err(format!("{}: {error}", dir.display())),
            _ => {}
        }
        Shelf::open(&dir, random()).map(Some).map_err(|refusal| format!("{}: {refusal}", dir.display()))
    }

    /// Adds the sites that are new and lets go of the ones that went.
    fn look(&mut self, now: u64) {
        let hosts = self.sites.hosts();
        self.kept.retain(|host, _| hosts.contains(host));
        for (at, host) in (0u64..).zip(hosts) {
            let Some(shared) = self.sites.get(&host) else { continue };
            let known = self.kept.get(&host).is_some_and(|kept| Arc::ptr_eq(&kept.shared, &shared));
            if known {
                continue;
            }
            *shared.numbers.shelf() = self.open(&host, &shared).ok().flatten();
            Self::resume(&shared, self.server, now);
            // The writes of many sites are spread over the minute.
            self.kept.insert(host, Kept { shared, written: now.saturating_sub(at * 7 % EVERY), requests: 0, tidied: 0, key: None });
        }
    }

    fn resume(shared: &Shared, server: ServerId, now: u64) {
        let day = day_of(hour_of(now));
        let book = shared.numbers.shelf().as_ref().and_then(|shelf| shelf.read(day, day.saturating_add(24)).ok()).unwrap_or_default();
        shared.numbers.resume(&book, server, now);
    }

    /// Puts the numbers together. `passed` are the seconds since the last time. `make` lets this server make a key when it has none.
    pub fn fold(&mut self, now: u64, passed: u64, make: bool) {
        self.look(now);
        let seed = self.keys.today(now, make, &mut OsRng);
        for (host, kept) in &mut self.kept {
            if kept.shared.numbers.is_ahead(now) {
                Self::resume(&kept.shared, self.server, now);
            }
            if kept.key.as_ref().map(|(made_of, _)| made_of) != seed.as_ref() {
                kept.key = seed.as_ref().and_then(|seed| Some((seed.clone(), seed.site_key(host)?)));
            }
            kept.shared.numbers.fold(now, passed, kept.key.as_ref().map(|(_, key)| key));
        }
    }

    /// Writes the sites whose turn it is; with `all` every one.
    ///
    /// # Errors
    ///
    /// The first site that could not be written, with the reason. The others are written, and this one is tried again.
    pub fn save(&mut self, now: u64, all: bool) -> Result<(), String> {
        // Read from the disk when the first site is due, and not every second.
        let mut name = None;
        let hour = hour_of(now);
        let mut result = Ok(());
        let hosts: Vec<String> = self.kept.keys().cloned().collect();
        for host in hosts {
            let Some(shared) = self.kept.get(&host).map(|kept| Arc::clone(&kept.shared)) else { continue };
            let opened = if shared.numbers.shelf().is_none() { self.open(&host, &shared) } else { Ok(None) };
            let is_there = self.folder(&host, &shared).is_some();
            let Some(kept) = self.kept.get_mut(&host) else { continue };
            let (requests, waits) = kept.shared.numbers.state();
            let every = if requests == kept.requests && !waits { EVERY_IDLE } else { EVERY };
            // A clock that was set back writes at once.
            if !is_there || !(all || now < kept.written || now - kept.written >= every) {
                continue;
            }
            kept.written = now;
            kept.shared.numbers.forget();
            let written = (|| {
                let mut book: Book = kept.shared.numbers.book(self.server);
                let mut place = kept.shared.numbers.shelf();
                if let Some(shelf) = opened? {
                    *place = Some(shelf);
                }
                let shelf = place.as_mut().ok_or("its folder cannot be opened")?;
                if let Some((since, name)) = name.get_or_insert_with(|| name_of(self.proxy, self.server)) {
                    book.name(self.server, *since, name);
                }
                shelf.put(&book, hour).map_err(|refusal| refusal.to_string())?;
                kept.shared.numbers.written(hour);
                kept.requests = requests;
                if kept.tidied != day_of(hour) {
                    shelf.tidy(hour).map_err(|refusal| refusal.to_string())?;
                    kept.tidied = day_of(hour);
                }
                Ok::<(), String>(())
            })();
            if let Err(why) = written {
                result = result.and(Err(format!("{host}: {why}")));
            }
        }
        result
    }
}

/// Keeps the numbers until `stop`. `runtime` is the folder in memory that the service manager made for the program.
pub fn run(proxy: &Store, sites: &Sites, runtime: Option<&Path>, clock: &Clock, stop: &AtomicBool, log: &mut dyn FnMut(&str)) {
    let Some(server) = server_id(proxy) else {
        log("no numbers of the visitors are kept: the proxy has no key that names this server");
        return;
    };
    let keys = Arc::new(Keys::open(runtime));
    sites.set_count_keys(Arc::clone(&keys));
    let begun = Instant::now();
    let mut keeper = Keeper::new(proxy, sites, &keys, server);
    let mut trouble = Trouble::new("the numbers of the sites");
    let mut last = Instant::now();
    // In a network the others may have the key of today: this server waits for it a while. Requests are counted meanwhile.
    let is_alone = || sites.hub().is_none_or(|hub| hub.peers().is_empty());
    // At once and not after the first second: a site without the key of the day counts requests and no visitors.
    keeper.fold(clock(), 0, is_alone());
    loop {
        let ends = stop.load(Ordering::SeqCst);
        let passed = last.elapsed().as_secs();
        if passed >= 1 || ends {
            last += Duration::from_secs(passed);
            keeper.fold(clock(), passed, is_alone() || begun.elapsed() >= WAIT_FOR_KEY);
            if let Some(line) = trouble.note(keeper.save(clock(), ends)) {
                log(&line);
            }
        }
        if ends {
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
#[path = "keep_test.rs"]
mod tests;

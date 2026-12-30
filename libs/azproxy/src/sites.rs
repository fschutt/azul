//! The sites of a running proxy: which host is which site, and what is live for it.
//!
//! One proxy serves many sites, each by its host (its own folder `sites/<host>/`, its own follower, versions and
//! certificate). The listeners ask this table for the live version of a request, and the thread that supervises the
//! folders adds and takes out the entries as the folders come and go.
//!
//! Which entry answers a request:
//!
//! * On HTTPS the entry that the name of the handshake (SNI) names, and only that one: the `Host` of the request must be
//!   that name too, so a certificate of site A never carries a request for site B.
//! * On the plain listener of this computer the entry that the `Host` names. A request that names none gets the only
//!   site when there is just one, so that `curl http://127.0.0.1:8080/` works on a proxy with one site. With more than
//!   one site such a request is a 421.
//! * On the redirect port the entry that the `Host` names, and a 421 for every other host.

use std::{
    collections::BTreeMap,
    net::IpAddr,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, OnceLock, RwLock, RwLockReadGuard, Weak,
    },
};

use azrun::{bridge::Link, network::Network};

use crate::{http::HostSaid, kept::{ask::Ports, fixed::Pins}, memory::MemoryPool, peers::hub::Hub, runner_says, server::Shared, store::served::OldApp};

/// The sites by host.
pub(crate) type Table = RwLock<BTreeMap<String, Arc<Shared>>>;

/// The table of the sites that run, by host.
#[derive(Debug, Default)]
pub struct Sites {
    map: Arc<Table>,
    /// The socket of the app runner of this proxy: the same for all of its sites.
    runner: Option<Link>,
    /// Proxy-wide memory accounting and LRU eviction pool.
    memory: Arc<MemoryPool>,
    /// The bodies of files that several sites share.
    pins: Pins,
    /// Goes up when a site comes or goes.
    turn: AtomicU64,
    /// Whether any site is paused: the question that nearly every request ends with.
    paused: std::sync::atomic::AtomicBool,
    ports: Arc<Ports>,
    /// The other servers of the networks of this proxy, once `azproxy serve` has started them.
    hub: OnceLock<Arc<Hub>>,
    /// The WebSockets of the pages of all sites.
    line: Arc<crate::line::Line>,
    http2: Arc<crate::http2::Switch>,
    /// The key the visitors of today are counted with, once `azproxy serve` counts ([`crate::numbers`]).
    count_keys: OnceLock<Arc<crate::numbers::key::Keys>>,
    /// The way in of the deploy keys.
    uploads: Arc<crate::deploykey::door::Uploads>,
    /// How many request bodies each address is sending now, counted over all listeners.
    bodies: Arc<crate::server::AddressCounts>,
    /// Set while this process is `azproxy preview` and no server.
    preview: OnceLock<Arc<crate::preview::Preview>>,
}

/// The table as the other servers of the network see it: without the copies of before ([`crate::store::served`]), which are no sites of this network.
#[derive(Clone, Debug)]
pub struct NetworkSites(Weak<Sites>);

impl NetworkSites {
    #[must_use]
    pub fn new(sites: &Arc<Sites>) -> NetworkSites {
        NetworkSites(Arc::downgrade(sites))
    }

    /// The table, as long as the server runs.
    #[must_use]
    pub fn upgrade(&self) -> Option<SitesOfNetwork> {
        self.0.upgrade().map(SitesOfNetwork)
    }
}

/// See [`NetworkSites`].
#[derive(Clone, Debug)]
pub struct SitesOfNetwork(Arc<Sites>);

impl SitesOfNetwork {
    #[must_use]
    pub fn get(&self, host: &str) -> Option<Arc<Shared>> {
        self.0.get(host).filter(|shared| shared.of_before().is_none())
    }

    #[must_use]
    pub fn hosts(&self) -> Vec<String> {
        self.0.read().iter().filter(|(_, shared)| shared.of_before().is_none()).map(|(host, _)| host.clone()).collect()
    }

    /// The whole table, for the numbers of the visitors: they ask [`crate::peers::hub::Hub::site_for_others`] about each site.
    pub(crate) fn table(&self) -> &Sites {
        &self.0
    }

    #[must_use]
    pub fn count_keys(&self) -> Option<&Arc<crate::numbers::key::Keys>> {
        self.0.count_keys()
    }

    /// The apps whose jobs on a clock wait: the ones of the sites that are paused, and the ones of copies of before that another server may run. For the app of a
    /// copy of before its network stands beside the name.
    #[must_use]
    pub fn apps_without_jobs(&self) -> Vec<(String, Option<Network>)> {
        let waits = |shared: &Arc<Shared>, name: &str| shared.is_paused() || shared.of_before().is_some_and(|old| old.app(name) != OldApp::Runs { jobs: true });
        self.0.read().values().filter_map(|shared| shared.app_name().filter(|name| waits(shared, name)).map(|name| (name, shared.of_before().map(|old| runner_says::network_of(old.site()))))).collect()
    }

    /// Whether the app `name` is the one of a copy of before.
    #[must_use]
    pub fn is_of_before(&self, name: &str) -> bool {
        self.0.get(name).is_some_and(|shared| shared.of_before().is_some())
    }
}

/// Where a link leads that an app builds from the `Host` header of a request ([`Sites::leads`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leads {
    /// To a site on this server: a site runs under this name, or the signed file of a site lists it.
    KnownName,
    /// To the public address of this server at which the request arrived.
    OwnAddress,
    /// To this computer or its local network: `localhost`, `box.lan`, `192.168.1.5`.
    NearHere,
    /// Anywhere else: `evil.example`, `203.0.113.7`.
    Stranger,
}

/// Whether a visitor is in the local network of this server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caller {
    /// On this computer or in its network.
    Near,
    /// On the internet, or at an address that this server does not know.
    Far,
}

impl Caller {
    /// `address` is the address of the connection, or the one that a balancer listed in `proxy-from` reports. A request that went through another proxy
    /// counts as far: with a tunnel program on this computer, every visitor arrives from 127.0.0.1.
    #[must_use]
    pub fn of(address: Option<IpAddr>, head: &[u8]) -> Caller {
        if address.is_some_and(is_near) && !crate::http::is_passed_on(head) { Caller::Near } else { Caller::Far }
    }
}

/// What the plain listener does with a request.
#[derive(Debug)]
pub enum Route {
    /// The site that answers.
    Site(Arc<Shared>),
    /// There is no site at all yet: the answer is the one for a site with no live version.
    Nobody,
    /// The host is none of the sites, and there is more than one site to choose from.
    Foreign,
}

impl Sites {
    #[must_use]
    pub fn new() -> Sites {
        Sites::default()
    }

    /// The sites of a proxy whose app runner is reached by `runner`.
    #[must_use]
    pub fn with_runner(runner: Link) -> Sites {
        Sites { runner: Some(runner), ..Sites::default() }
    }

    /// The sites of a proxy with its app runner and a shared memory pool.
    #[must_use]
    pub fn with_memory(runner: Link, memory: Arc<MemoryPool>) -> Sites {
        Sites { runner: Some(runner), memory, ..Sites::default() }
    }

    /// Whether any site is paused.
    #[must_use]
    pub fn has_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    /// Says whether any site is paused: before the first one is, and after the last one went on.
    pub fn set_has_paused(&self, any: bool) {
        self.paused.store(any, Ordering::SeqCst);
    }

    /// Hands the other servers in; the first call counts.
    pub fn set_hub(&self, hub: Arc<Hub>) {
        let _ = self.hub.set(hub);
    }

    #[must_use]
    pub fn hub(&self) -> Option<&Arc<Hub>> {
        self.hub.get()
    }

    /// Hands in the key of the visitors; the first call counts.
    pub fn set_count_keys(&self, keys: Arc<crate::numbers::key::Keys>) {
        let _ = self.count_keys.set(keys);
    }

    #[must_use]
    pub fn count_keys(&self) -> Option<&Arc<crate::numbers::key::Keys>> {
        self.count_keys.get()
    }

    /// The proxy-wide memory accounting pool.
    #[must_use]
    pub fn memory(&self) -> &Arc<MemoryPool> {
        &self.memory
    }

    /// The bodies of files that several sites share.
    #[must_use]
    pub fn pins(&self) -> &Pins {
        &self.pins
    }

    /// The ports of the listeners that answer for these sites.
    #[must_use]
    pub fn ports(&self) -> &Ports {
        &self.ports
    }

    /// A number that is another one after a site came or went.
    #[must_use]
    pub fn turn(&self) -> u64 {
        self.turn.load(Ordering::Acquire)
    }

    /// The app runner of this proxy for the network that the server is in, when it was told ([`Sites::with_runner`]).
    #[must_use]
    pub fn runner(&self) -> Option<&Link> {
        self.runner.as_ref()
    }

    /// Which sites are offered with HTTP/2.
    #[must_use]
    pub fn http2(&self) -> &Arc<crate::http2::Switch> {
        &self.http2
    }

    /// The way in of the deploy keys of all sites.
    #[must_use]
    pub fn uploads(&self) -> &Arc<crate::deploykey::door::Uploads> {
        &self.uploads
    }

    /// Says that these sites are a preview on the own computer ([`crate::preview`]); the first call counts.
    pub fn set_preview(&self, preview: Arc<crate::preview::Preview>) {
        // drop: a process has one preview, and the first one that is set stays
        let _ = self.preview.set(preview);
    }

    #[must_use]
    pub fn preview(&self) -> Option<&Arc<crate::preview::Preview>> {
        self.preview.get()
    }

    /// The bodies of requests that are on their way, for each address.
    #[must_use]
    pub fn bodies(&self) -> &Arc<crate::server::AddressCounts> {
        &self.bodies
    }

    /// The WebSockets of the pages of all sites.
    #[must_use]
    pub fn line(&self) -> &Arc<crate::line::Line> {
        &self.line
    }

    /// The same sites with another way to keep WebSockets (a test has its own limits).
    #[must_use]
    pub fn with_line(mut self, line: Arc<crate::line::Line>) -> Sites {
        self.line = line;
        self
    }

    fn read(&self) -> RwLockReadGuard<'_, BTreeMap<String, Arc<Shared>>> {
        self.map.read().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The site of a host.
    #[must_use]
    pub fn get(&self, host: &str) -> Option<Arc<Shared>> {
        self.read().get(host).cloned()
    }

    /// Puts a site in the table (replaces the one of the same host). From here on requests reach it, so its memory asks the sign-in from here on
    /// what everybody may see.
    pub fn add(&self, host: &str, shared: Arc<Shared>) {
        // So that the gate of one host of a site can ask the other ones.
        let _ = shared.table.set(Arc::downgrade(&self.map));
        let of = Arc::downgrade(&shared);
        shared.kept.set_gate(Some(Arc::new(move |path| of.upgrade().is_some_and(|shared| crate::visitor::front::is_for_everybody(&shared, path)))));
        shared.kept.set_host(host);
        shared.kept.set_ports(Arc::clone(&self.ports));
        shared.look_beside();
        self.map.write().unwrap_or_else(std::sync::PoisonError::into_inner).insert(host.to_string(), shared);
        self.turn.fetch_add(1, Ordering::Release);
    }

    /// Takes a site out: its host is answered with a 421 from now on.
    pub fn remove(&self, host: &str) {
        self.map.write().unwrap_or_else(std::sync::PoisonError::into_inner).remove(host);
        self.turn.fetch_add(1, Ordering::Release);
        self.line.forget(host);
    }

    /// The hosts, sorted.
    #[must_use]
    pub fn hosts(&self) -> Vec<String> {
        self.read().keys().cloned().collect()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.read().len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.read().is_empty()
    }

    /// The site for a request on the plain listener of this computer.
    #[must_use]
    pub fn route_plain(&self, host: Option<&str>) -> Route {
        let map = self.read();
        if let Some(shared) = host.and_then(|host| map.get(host)) {
            return Route::Site(Arc::clone(shared));
        }
        let mut all = map.values();
        match (all.next(), all.next()) {
            (None, _) => Route::Nobody,
            (Some(only), None) => Route::Site(Arc::clone(only)),
            _ => Route::Foreign,
        }
    }

    /// Where a link to `host` leads, for a request that arrived at the address `local`. Many apps build links from the `Host` header, also the one in
    /// the mail for a new password. If somebody asks for that mail with `Host: evil.example`, the person who clicks sends the secret of the link there.
    #[must_use]
    pub fn leads(&self, host: &HostSaid, local: Option<IpAddr>) -> Leads {
        static NEAR: [&str; 5] = [".local", ".localhost", ".lan", ".internal", ".home.arpa"];
        match host {
            HostSaid::Name(name) => {
                let listed = |shared: &Arc<Shared>| shared.get().and_then(|site| site.meta.as_ref().map(|meta| meta.site.hosts.contains(name))) == Some(true);
                if self.get(name).is_some() || self.read().values().any(listed) {
                    Leads::KnownName
                } else if !name.contains('.') || NEAR.iter().any(|end| name.ends_with(end)) {
                    Leads::NearHere
                } else {
                    Leads::Stranger
                }
            }
            HostSaid::Address(address) => {
                // The listener for both kinds has an IPv4 address in the form of IPv6.
                let address = address.to_canonical();
                // First whether it is near: behind a router the own address is one of a private network, and for a visitor from outside it is
                // a machine in his.
                if is_near(address) {
                    Leads::NearHere
                } else if local.is_some_and(|local| local.to_canonical() == address) {
                    Leads::OwnAddress
                } else {
                    Leads::Stranger
                }
            }
        }
    }

    /// Whether the app of the only site on the plain listener gets a request with this `host`. A local name counts for visitors of the local network:
    /// for somebody on the internet, a link to `192.168.1.5` opens a device in his own home.
    #[must_use]
    pub fn asks_app(&self, host: &HostSaid, local: Option<IpAddr>, caller: Caller) -> bool {
        match self.leads(host, local) {
            Leads::KnownName | Leads::OwnAddress => true,
            Leads::NearHere => caller == Caller::Near,
            Leads::Stranger => false,
        }
    }
}

/// Whether an address is a local one: loopback, private or link-local, such as `127.0.0.1`, `192.168.1.5` or `fe80::1`.
fn is_near(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local(),
    }
}

#[cfg(test)]
#[path = "sites_test.rs"]
mod tests;

//! The listener. At most [`Limits::connections`] connections are open at the same moment; one more is answered with a 503 and dropped.
//! On Linux the ones that wait are held by a few threads, which answer from memory what is there ([`crate::hot`]), and a request that needs
//! more has a thread of its own for as long as it takes. Elsewhere, and behind a balancer until the address of the visitor is known, a
//! connection has its thread from the start. A client that is slow to send its head, or that sends a head that is too long, is dropped.
//! The live version is [`Shared`]: a request takes the version that is live when it starts and keeps it to
//! its end, so a switch to a newer version never cuts an answer in two.
//!
//! A response has a time of its own: [`Limits::write_seconds`] and one more second for each 64 KiB of the body, counted from the
//! first byte, and the slot of the connection is free again when it has run out, whatever the client does with the bytes it takes.
//! One address (an IPv6 address by its /64) has at most [`Limits::per_address`] connections at the same moment.
//!
//! A listener has one of three modes ([`Mode`]): plain HTTP (on this computer's own address only), HTTPS
//! (the handshake runs under the same time cap as the head of the request, and every answer says
//! `Strict-Transport-Security`), or the redirect (plain HTTP on a public address, which answers every request with
//! a 308 to the same address on HTTPS, for the hosts of the sites and for no other; it also answers the challenge of a certificate
//! authority, GET `/.well-known/acme-challenge/TOKEN`, for the hosts that have asked for a certificate by ACME).
//!
//! Which site answers is the table [`Sites`]: see its page for the rules by mode. A host that is no site is a 421, and
//! a certificate of one site is never shown for another: the name of the handshake picks the certificate, and the
//! `Host` of the request must be that same name.

use std::{
    collections::HashMap,
    io::{self, Read, Write},
    net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex, OnceLock, RwLock, Weak,
    },
    thread,
    time::{Duration, Instant},
};

use azdrive_cli::tools::exit::Failure;

use crate::{
    acme_site::{self, Challenge, Responder},
    address::{address_key, address_text},
    clock::Clock,
    edge::{self, At},
    http,
    limits::Limits,
    peers::hub::Hub,
    proxy_protocol::{self, Trusted},
    rates::{self, Call, May},
    rollout::{self, Chosen, Picture, Visit},
    site::Site,
    sites::{Caller, Route, Sites},
    tls::{Certificates, TlsConfig, TlsStream},
};

/// The version that is live and the picture of a rollout, shared between the listener and the thread that looks at the place.
#[derive(Debug, Default)]
pub struct Shared {
    site: Arc<RwLock<Option<Arc<Site>>>>,
    /// The version that was live before this one, loaded still: a page that a visitor got from a proxy that was behind names hashed
    /// files of that version, and the visitor's next requests may reach a proxy that has moved on ([`Shared::older`]).
    previous: RwLock<Option<Arc<Site>>>,
    picture: Arc<RwLock<Arc<Picture>>>,
    /// Who may visit the site: its sign-in settings, the sessions and the tokens.
    pub visitor: Arc<crate::visitor::Visitor>,
    /// The pages of the site that are answered from memory.
    pub kept: Arc<crate::kept::Kept>,
    showing: Mutex<()>,
    /// Seconds since 1970 of the last request served for this site (for LRU eviction).
    pub last_hit: AtomicU64,
    /// Whether this site is pinned in memory (static bodies are never evicted).
    pinned: AtomicBool,
    /// The name the runner knows the app of the site by, once the loop of the site has checked it ([`crate::app::name_for`]).
    app_name: RwLock<Option<String>>,
    /// How the app stands, as the last look at it found it.
    app_state: RwLock<Option<crate::service_state::ServiceState>>,
    /// The requests, errors and times of this site ([`crate::traffic`]).
    pub traffic: Arc<crate::traffic::SiteTraffic>,
    /// The visitors, requests and pages of each hour and day ([`crate::numbers`]).
    pub numbers: Arc<crate::numbers::Meter>,
    /// The table of the sites of this proxy that this one is in ([`Sites::add`]), for [`Shared::beside`].
    pub(crate) table: OnceLock<Weak<crate::sites::Table>>,
    /// Whether no version that is held names another host, so that [`Shared::beside`] is empty, and none closes paths by its own `access`, for
    /// whoever has no time to look. `false` says nothing.
    alone: AtomicBool,
    relay: RwLock<Option<Arc<crate::relay::service::SiteRelay>>>,
    /// The other servers, for the loop of the site. A copy of before has none.
    hub: OnceLock<Arc<Hub>>,
    /// Set for the copy of a site in the folder of a network that this server went out of.
    before: OnceLock<Arc<crate::store::served::OldSite>>,
    /// The version of the app that the runner has live, 0 for none: while a new version does not start, the one before goes on answering.
    pub(crate) answering: Arc<AtomicU64>,
    /// Goes up when the loop of the site is to look at once.
    nudges: AtomicU64,
    functions: RwLock<Option<Arc<crate::functions::Functions>>>,
    /// Whether the owner paused the site ([`crate::pause`]).
    paused: AtomicBool,
    /// How often its paths were asked for ([`crate::rates`]).
    rates: Arc<crate::rates::Asked>,
    /// What a browser that keeps the site asks for ([`crate::webclient`]).
    pub desk: crate::webclient::Desk,
    /// Held while the first version of the site is loaded: two may try after a start.
    pub(crate) loads: Mutex<()>,
}

/// What the visitors are shown at this moment, for a part that has to know it between two looks of the loop ([`Shared::on_show`]).
#[derive(Clone, Debug, Default)]
pub(crate) struct OnShow {
    site: Arc<RwLock<Option<Arc<Site>>>>,
    picture: Arc<RwLock<Arc<Picture>>>,
}

impl OnShow {
    /// How a version is shown at `now` (seconds since 1970), in the order of [`crate::app`]: the live one and both versions of a share stand on
    /// the site, also when a preview names them. `None` for a version that no visitor is shown.
    pub(crate) fn stands(&self, version: u64, now: u64) -> Option<Stands> {
        let is_it = |site: &Arc<Site>| site.version == version;
        if self.site.read().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref().is_some_and(is_it) {
            return Some(Stands::OnSite);
        }
        let picture = Arc::clone(&self.picture.read().unwrap_or_else(std::sync::PoisonError::into_inner));
        if picture.split.as_ref().is_some_and(|split| is_it(&split.old) || is_it(&split.new)) {
            return Some(Stands::OnSite);
        }
        picture.previews.iter().any(|preview| preview.until > now && is_it(&preview.site)).then_some(Stands::Preview)
    }
}

/// How a version stands: for all visitors, or for the ones with the link of a preview.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stands {
    OnSite,
    Preview,
}

/// Whose app answers for a site ([`crate::app::name_for`]).
pub(crate) enum WhoseApp {
    Own,
    /// Another site of the same publisher.
    Other(Arc<Shared>),
    /// One that is not loaded here.
    NotHere,
}

impl Shared {
    /// What the visitors are shown, to ask for at any time.
    pub(crate) fn on_show(&self) -> OnShow {
        OnShow { site: Arc::clone(&self.site), picture: Arc::clone(&self.picture) }
    }

    #[must_use]
    pub fn new(site: Option<Site>) -> Shared {
        let shared = Shared {
            site: Arc::new(RwLock::new(site.map(Arc::new))),
            previous: RwLock::new(None),
            picture: Arc::default(),
            visitor: Arc::default(),
            kept: Arc::default(),
            showing: Mutex::default(),
            last_hit: AtomicU64::new(0),
            pinned: AtomicBool::new(false),
            app_name: RwLock::new(None),
            app_state: RwLock::new(None),
            traffic: Arc::default(),
            numbers: Arc::default(),
            table: OnceLock::new(),
            alone: AtomicBool::new(false),
            relay: RwLock::new(None),
            hub: OnceLock::new(),
            before: OnceLock::new(),
            answering: Arc::default(),
            nudges: AtomicU64::new(0),
            functions: RwLock::new(None),
            paused: AtomicBool::new(false),
            rates: Arc::default(),
            desk: crate::webclient::Desk::default(),
            loads: Mutex::default(),
        };
        shared.show_kept(0);
        shared
    }

    /// Whether visitors get the page of a pause.
    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    /// Notes a pause or its end; the memory gives nothing to anybody while it lasts. Answers whether that is news.
    pub fn set_paused(&self, paused: bool) -> bool {
        let was = self.paused.swap(paused, Ordering::SeqCst);
        self.kept.set_paused(paused);
        was != paused
    }

    /// Tells the memory of the pages which versions visitors are shown now: the pages of the live one are given to everybody, except while a
    /// share of two versions or a preview is on (until `now`), when each request is looked at by itself.
    pub fn show_kept(&self, now: u64) {
        // One at a time: what an older look read must not be told after a newer one.
        let _showing = self.showing.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // Until the versions are looked at below: one of them may be the first that names another host.
        self.alone.store(false, Ordering::SeqCst);
        let picture = self.picture();
        let mut shown = Vec::new();
        if let Some(split) = &picture.split {
            for site in [&split.new, &split.old] {
                self.kept.open(site);
                shown.push(site.root);
            }
        }
        self.kept.go_live(self.get().as_ref(), &shown);
        self.kept.set_open(picture.split.is_none() && !picture.previews.iter().any(|preview| preview.until > now));
        self.look_beside();
    }

    /// Notes whether the versions name another host than this one, or close paths themselves.
    pub(crate) fn look_beside(&self) {
        let own = self.kept.host();
        let named = |site: &Arc<Site>| site.meta.as_ref().is_some_and(|meta| meta.site.hosts.iter().any(|host| !host.eq_ignore_ascii_case(&own)));
        self.alone.store(!own.is_empty() && !self.held().iter().any(|site| named(site) || site.closing().is_some()), Ordering::SeqCst);
    }

    /// Whether this site is known to have no other host and no version that closes paths: only its settings say who may see it. After `false`,
    /// [`Shared::beside`] and [`crate::site::Site::closing`] know.
    pub(crate) fn is_alone(&self) -> bool {
        self.alone.load(Ordering::SeqCst)
    }

    /// The other hosts of this site that run on this proxy: the ones that a version of it names beside its own (`hosts` in `sdt.toml`).
    #[must_use]
    pub(crate) fn beside(&self) -> Vec<Arc<Shared>> {
        let mut hosts: Vec<String> = Vec::new();
        for version in self.held() {
            if let Some(meta) = version.meta.as_ref() {
                hosts.extend(meta.site.hosts.iter().map(|host| host.to_ascii_lowercase()));
            }
        }
        if hosts.is_empty() {
            return Vec::new();
        }
        hosts.sort_unstable();
        hosts.dedup();
        let Some(table) = self.table.get().and_then(Weak::upgrade) else { return Vec::new() };
        let table = table.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        hosts.iter().filter_map(|host| table.get(host)).filter(|other| !std::ptr::eq(Arc::as_ptr(other), self) && other.of_before().is_some() == self.of_before().is_some()).cloned().collect()
    }

    /// Notes a request hit at `now` (monotonic max for LRU ordering).
    pub fn touch(&self, now: u64) {
        // All cores come here for each request: they write once a second.
        if self.last_hit.load(Ordering::Relaxed) < now {
            self.last_hit.fetch_max(now, Ordering::Relaxed);
        }
    }

    /// The last request timestamp recorded on this site.
    #[must_use]
    pub fn last_hit(&self) -> u64 {
        self.last_hit.load(Ordering::Relaxed)
    }

    /// Sets whether this site is pinned in memory.
    pub fn set_pinned(&self, pinned: bool) {
        self.pinned.store(pinned, Ordering::Relaxed);
    }

    /// The SQL relay of the site, when it has a database.
    #[must_use]
    pub fn relay(&self) -> Option<Arc<crate::relay::service::SiteRelay>> {
        self.relay.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub fn set_relay(&self, relay: Option<Arc<crate::relay::service::SiteRelay>>) {
        *self.relay.write().unwrap_or_else(std::sync::PoisonError::into_inner) = relay;
    }

    /// Hands the other servers of the network in; the first call counts.
    pub fn set_hub(&self, hub: Arc<Hub>) {
        // The other servers are the ones of the network of now, and a copy of before is none of its sites.
        if self.of_before().is_none() {
            let _ = self.hub.set(hub);
        }
    }

    /// Says that this is a copy of before ([`crate::store::served`]); the first call counts.
    pub fn set_before(&self, before: Arc<crate::store::served::OldSite>) {
        // drop: a site that runs is one copy for all of its time
        let _ = self.before.set(before);
    }

    /// The copy of before that this is, `None` for a site of the network that the server is in.
    #[must_use]
    pub fn of_before(&self) -> Option<&Arc<crate::store::served::OldSite>> {
        self.before.get()
    }

    #[must_use]
    pub fn hub(&self) -> Option<&Arc<Hub>> {
        self.hub.get()
    }

    /// Everything that is kept of the site is old for a reason that no request of the app tells; `mark` marks it here ([`Hub::everything_changed`]).
    pub(crate) fn everything_changed(&self, mark: impl FnOnce()) {
        match self.hub() {
            Some(hub) => hub.everything_changed(&self.app_name().unwrap_or_else(|| self.kept.host().to_string()), mark),
            None => mark(),
        }
    }

    /// Has the loop of the site look at once.
    pub fn nudge(&self) {
        self.nudges.fetch_add(1, Ordering::Relaxed);
    }

    #[must_use]
    pub fn nudges(&self) -> u64 {
        self.nudges.load(Ordering::Relaxed)
    }

    /// The server functions of the site, when it has some.
    #[must_use]
    pub fn functions(&self) -> Option<Arc<crate::functions::Functions>> {
        self.functions.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub fn set_functions(&self, functions: Option<Arc<crate::functions::Functions>>) {
        *self.functions.write().unwrap_or_else(std::sync::PoisonError::into_inner) = functions;
    }

    /// The name the runner knows the app of the site by; `None` until the loop of the site has looked, or when the site may run no app.
    #[must_use]
    pub fn app_name(&self) -> Option<String> {
        self.app_name.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub fn set_app_name(&self, name: Option<String>) {
        *self.app_name.write().unwrap_or_else(std::sync::PoisonError::into_inner) = name;
    }

    /// How the app stands ([`crate::app::sync`]).
    pub(crate) fn app_state(&self) -> Option<crate::service_state::ServiceState> {
        self.app_state.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub(crate) fn set_app_state(&self, state: Option<crate::service_state::ServiceState>) {
        *self.app_state.write().unwrap_or_else(std::sync::PoisonError::into_inner) = state;
    }

    /// Whose app answers for this site.
    pub(crate) fn app_of(&self) -> WhoseApp {
        let Some(name) = self.app_name().filter(|name| **name != *self.kept.host()) else { return WhoseApp::Own };
        let other = self.table.get().and_then(Weak::upgrade).and_then(|table| table.read().unwrap_or_else(std::sync::PoisonError::into_inner).get(&name).cloned());
        // One of the two is a copy of before: its app is not the one of this site.
        other.filter(|other| other.of_before().is_some() == self.of_before().is_some()).map_or(WhoseApp::NotHere, WhoseApp::Other)
    }

    /// The counts for the limits of the site: the ones of its app, for all hosts that the app answers.
    #[must_use]
    pub(crate) fn rates(&self) -> Arc<crate::rates::Asked> {
        match self.app_of() {
            WhoseApp::Other(other) => Arc::clone(&other.rates),
            WhoseApp::Own | WhoseApp::NotHere => Arc::clone(&self.rates),
        }
    }

    /// Whether this site is pinned in memory.
    #[must_use]
    pub fn is_pinned(&self) -> bool {
        self.pinned.load(Ordering::Relaxed)
    }

    /// Every version that is held: the live one, the one before it, the two of a share and the previews.
    pub(crate) fn held(&self) -> Vec<Arc<Site>> {
        let picture = self.picture();
        let mut all: Vec<Arc<Site>> = self.get().into_iter().collect();
        all.extend(self.previous.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone());
        if let Some(split) = &picture.split {
            all.extend([Arc::clone(&split.new), Arc::clone(&split.old)]);
        }
        all.extend(picture.previews.iter().map(|preview| Arc::clone(&preview.site)));
        all.extend(self.kept.next().map(|(next, _)| next));
        all
    }

    /// The versions that everybody may get today: the live one, the one before it, the two of a share.
    pub(crate) fn released(&self) -> Vec<Arc<Site>> {
        let mut all: Vec<Arc<Site>> = self.get().into_iter().collect();
        all.extend(self.previous.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone());
        if let Some(split) = &self.picture().split {
            all.extend([Arc::clone(&split.new), Arc::clone(&split.old)]);
        }
        all
    }

    /// The versions that visitors get today: the released ones and the previews that are on. The one that waits for its hour is not among them.
    pub(crate) fn open_to_visitors(&self, now: u64) -> Vec<Arc<Site>> {
        let mut all = self.released();
        all.extend(self.picture().previews.iter().filter(|preview| preview.until > now).map(|preview| Arc::clone(&preview.site)));
        all
    }

    /// Returns `(index_bytes, body_bytes)` currently held across live, previous, split, and preview versions. A version that is held in
    /// more than one place counts once, with its bodies when any of the places has them.
    #[must_use]
    pub fn memory_usage(&self) -> (u64, u64) {
        let mut seen: Vec<([u8; 32], u64, u64)> = Vec::new();
        for site in self.held() {
            match seen.iter_mut().find(|(root, _, _)| *root == site.root) {
                Some((_, _, bodies)) => *bodies = (*bodies).max(site.pinned_bytes()),
                None => seen.push((site.root, site.memory_bytes(), site.pinned_bytes())),
            }
        }
        seen.iter().fold((0, 0), |(index, bodies), one| (index.saturating_add(one.1), bodies.saturating_add(one.2)))
    }

    /// Drops cached body buffers from `previous` (keeping its index in RAM). Returns bytes reclaimed.
    pub fn drop_previous_bodies(&self) -> u64 {
        let before = self.memory_usage().1;
        swap_without_bodies(&self.previous);
        self.kept.drop_older();
        before.saturating_sub(self.memory_usage().1)
    }

    /// Drops cached body buffers of every version that is held (the index stays in RAM and bodies serve from disk with zero
    /// downtime). Refuses for pinned sites. Returns bytes reclaimed.
    pub fn unpin_bodies(&self) -> u64 {
        if self.is_pinned() {
            return 0;
        }
        self.release_bodies()
    }

    /// [`Shared::unpin_bodies`] for any site: a pinned site makes room for its own next version with it.
    pub fn release_bodies(&self) -> u64 {
        let before = self.memory_usage().1;
        if before == 0 {
            return 0;
        }
        swap_without_bodies(&self.site);
        swap_without_bodies(&self.previous);
        self.kept.drop_older();
        let picture = self.picture();
        if picture.split.is_some() || !picture.previews.is_empty() {
            let mut lean = (*picture).clone();
            // The version that is live is the same table for all: a table copied twice would cost what the bodies give back.
            let live = self.get();
            let strip = |site: &mut Arc<Site>| {
                *site = match &live {
                    Some(live) if live.root == site.root => Arc::clone(live),
                    _ if site.pinned_bytes() == 0 => return,
                    _ => Arc::new(site.without_bodies()),
                }
            };
            if let Some(split) = &mut lean.split {
                strip(&mut split.new);
                strip(&mut split.old);
            }
            lean.previews.iter_mut().for_each(|preview| strip(&mut preview.site));
            let mut now = self.picture.write().unwrap_or_else(std::sync::PoisonError::into_inner);
            // A picture that was made meanwhile stands.
            if Arc::ptr_eq(&now, &picture) {
                *now = Arc::new(lean);
            }
        }
        before.saturating_sub(self.memory_usage().1)
    }

    /// Puts the same version with other bodies in memory in the place of the live one, when that version is live still. Returns whether.
    pub fn refill(&self, site: Site) -> bool {
        let mut live = self.site.write().unwrap_or_else(std::sync::PoisonError::into_inner);
        let same = live.as_ref().is_some_and(|live| live.root == site.root);
        if same {
            *live = Some(Arc::new(site));
        }
        same
    }

    #[must_use]
    pub fn get(&self) -> Option<Arc<Site>> {
        self.site.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub fn set(&self, site: Site) {
        self.set_arc(Arc::new(site));
    }

    /// Makes a version that is loaded already the live one. The one that was live (when it is another version) is kept as the previous one.
    pub fn set_arc(&self, site: Arc<Site>) {
        // It may name other hosts and close paths: until that is looked at, the gate asks for both.
        self.alone.store(false, Ordering::SeqCst);
        let was = self.site.write().unwrap_or_else(std::sync::PoisonError::into_inner).replace(Arc::clone(&site));
        if let Some(was) = was.filter(|was| was.root != site.root) {
            self.desk.was_shown(&was);
            // The budget of a pinned site holds one version: the files of the one before are read from the disk.
            let was = if self.is_pinned() && was.pinned_bytes() > 0 { Arc::new(was.without_bodies()) } else { was };
            *self.previous.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(was);
        }
        self.show_kept(0);
        if self.is_pinned() {
            self.kept.drop_older();
        }
    }

    /// The versions that may still have a file of a hashed name that the live version does not have, the most recent first: the
    /// two of a rollout in progress (the one that is not `live`), and else the version that was live before.
    #[must_use]
    pub fn older(&self, live: Option<&Site>) -> Vec<Arc<Site>> {
        let picture = self.picture();
        let mut found: Vec<Arc<Site>> = Vec::new();
        if let Some(split) = &picture.split {
            found.extend([Arc::clone(&split.new), Arc::clone(&split.old)]);
        }
        if let Some(previous) = self.previous.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {
            found.push(previous);
        }
        found.retain(|site| live.is_none_or(|live| live.root != site.root));
        found.dedup_by(|later, earlier| later.root == earlier.root);
        found
    }

    /// The picture of the plan: the share of a rollout and the previews, with their versions loaded.
    #[must_use]
    pub fn picture(&self) -> Arc<Picture> {
        Arc::clone(&self.picture.read().unwrap_or_else(std::sync::PoisonError::into_inner))
    }

    pub fn set_picture(&self, picture: Picture) {
        // When the share ends, a tab may go on with the version that is taken back.
        if let Some(split) = &self.picture().split {
            [&split.old, &split.new].into_iter().for_each(|site| self.desk.was_shown(site));
        }
        if picture.split.is_some() {
            // The two versions of a rollout are loaded, and a third would not fit the memory of the site: the rollout is the older version.
            *self.previous.write().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        }
        self.alone.store(false, Ordering::SeqCst);
        *self.picture.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::new(picture);
        self.show_kept(0);
    }
}

/// Puts a copy without bodies in the place of a version. The copy of the table is made outside the lock, so no request waits for it, and
/// it is taken only when the version is the same still.
fn swap_without_bodies(place: &RwLock<Option<Arc<Site>>>) {
    let Some(before) = place.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone().filter(|site| site.pinned_bytes() > 0) else { return };
    let lean = Arc::new(before.without_bodies());
    let mut now = place.write().unwrap_or_else(std::sync::PoisonError::into_inner);
    if now.as_ref().is_some_and(|site| Arc::ptr_eq(site, &before)) {
        *now = Some(lean);
    }
}

/// What ends a `run`.
#[derive(Clone, Debug)]
pub struct Stop {
    flag: Arc<AtomicBool>,
    addr: SocketAddr,
}

impl Stop {
    /// Asks the listener to stop; it does after the connection it is waiting for (this one wakes it).
    pub fn stop(&self) {
        self.flag.store(true, Ordering::SeqCst);
        wake(self.addr);
    }
}

/// Connects to a listener once, so that a thread that waits in its `accept` sees the flag of [`Stop`].
fn wake(addr: SocketAddr) {
    let to = if addr.ip().is_unspecified() { SocketAddr::new(if addr.is_ipv4() { IpAddr::from([127, 0, 0, 1]) } else { IpAddr::from([0, 0, 0, 0, 0, 0, 0, 1]) }, addr.port()) } else { addr };
    let _ = TcpStream::connect_timeout(&to, Duration::from_secs(2));
}

/// The threads that accept the connections of one listener at most (each takes the next connection the system hands out; one thread
/// alone tops out at a few ten thousand new connections a second).
pub const MOST_ACCEPTORS: usize = 4;

/// What a listener speaks.
#[derive(Clone)]
pub enum Mode {
    /// Plain HTTP. Only on an address of this computer.
    Plain,
    /// HTTPS, with the certificates in use.
    Tls { config: TlsConfig, certificates: Arc<Certificates> },
    /// Plain HTTP that sends every visitor to HTTPS: to port `https_port` of the same host, if the host is a site that
    /// has a certificate.
    Redirect { https_port: u16, certificates: Arc<Certificates>, acme: Option<Arc<Responder>> },
}

impl Mode {
    pub(crate) fn is_tls(&self) -> bool {
        matches!(self, Mode::Tls { .. })
    }
}

/// A listener that is bound and has not started.
pub struct Server {
    listener: TcpListener,
    mode: Mode,
    sites: Arc<Sites>,
    limits: Limits,
    clock: Clock,
    active: Arc<AtomicUsize>,
    /// The connections that are open, for each address.
    per_address: Arc<AddressCounts>,
    /// The connections of the other servers of the network, for each address.
    server_links: Arc<AddressCounts>,
    /// The addresses of the balancers in front: a connection from one of them starts with a PROXY protocol header.
    trusted: Trusted,
    /// The refused connections whose rest of a request is still being read and thrown away.
    draining: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    /// The threads that answer the connections ([`crate::pool`]).
    pool: Arc<crate::pool::Pool>,
    /// The self-check of the page for a host that no site here serves ([`crate::unknown`]).
    host_check: Arc<crate::unknown::HostCheck>,
}

/// The connections that another server of the network may hold besides the ones that count as visitors.
const MOST_SERVER_LINKS: usize = 256;
/// What the threads of one listener share.
pub(crate) struct Lane {
    mode: Mode,
    sites: Arc<Sites>,
    limits: Limits,
    clock: Clock,
    /// The connections that are open.
    active: Arc<AtomicUsize>,
    /// The requests that have a thread now.
    busy: Arc<AtomicUsize>,
    /// The threads for the requests that need one ([`crate::pool`]).
    pool: Arc<crate::pool::Pool>,
    /// The self-check of the page for a host that no site here serves ([`crate::unknown`]).
    host_check: Arc<crate::unknown::HostCheck>,
    #[cfg(target_os = "linux")]
    hot: std::sync::OnceLock<Arc<crate::hot::Hot>>,
    /// The TLS settings that offer HTTP/2, too: only the threads of [`crate::hot`] speak it, so they are there when those run.
    #[cfg(target_os = "linux")]
    two: std::sync::OnceLock<TlsConfig>,
}

/// Where a connection comes from, and the places it holds until it is dropped.
pub(crate) struct Origin {
    address: Option<IpAddr>,
    local: Option<SocketAddr>,
    /// `None` for a link of another server of the network, which is no visitor, and for a request of HTTP/2, whose connection holds the place.
    _slot: Option<Slot>,
    /// The place of its address, or of the visitor that a balancer names.
    _own: Option<AddressSlot>,
}

/// A connection that is ready for requests.
pub(crate) struct Line {
    pub wire: Wire,
    /// What the client sent after the last request that was answered.
    pub rest: Vec<u8>,
    /// The requests that were answered.
    pub served: usize,
    /// The name of the handshake (SNI).
    pub server_name: Option<String>,
    /// The write timeout the socket has, set again only when it changes.
    set: Option<Duration>,
    origin: Origin,
}

impl Origin {
    pub fn line(self, wire: Wire) -> Line {
        let server_name = match &wire {
            Wire::Tls(stream) => stream.server_name().map(str::to_string),
            Wire::Plain(_) | Wire::Pipe(_) => None,
        };
        Line { wire, rest: Vec::new(), served: 0, server_name, set: None, origin: self }
    }
}

impl Line {
    pub fn socket(&self) -> Option<&TcpStream> {
        self.wire.socket()
    }

    pub fn address(&self) -> Option<IpAddr> {
        self.origin.address
    }
}

/// How many refused connections are read to their end at once.
const MOST_DRAINING: usize = 16;
/// How much of what a refused client sent is read and thrown away.
const DRAIN_BYTES: usize = 64 * 1024;

/// The connections that are open now, for each address: an IPv4 address, or an IPv6 address by its /64 (a block of that size is
/// what one subscriber gets, so a client cannot take every slot by changing the low half of its address).
#[derive(Debug, Default)]
pub struct AddressCounts {
    open: Mutex<HashMap<IpAddr, usize>>,
}

/// One connection of an address; it counts until it is dropped.
#[derive(Debug)]
pub struct AddressSlot {
    counts: Arc<AddressCounts>,
    key: IpAddr,
}

/// What a listener counts, for the proxy to write into `azproxy status`.
#[derive(Clone, Debug)]
pub struct Watch {
    active: Arc<AtomicUsize>,
    per_address: Arc<AddressCounts>,
}

impl Watch {
    /// The connections that are open now.
    #[must_use]
    pub fn open(&self) -> usize {
        self.active.load(Ordering::SeqCst)
    }

    /// The addresses that hold connections, with how many each (an IPv6 address by its /64).
    #[must_use]
    pub fn addresses(&self) -> Vec<(String, usize)> {
        self.per_address.all().into_iter().map(|(ip, held)| (address_text(ip), held)).collect()
    }
}

impl AddressCounts {
    /// Counts one more connection of `ip`, or `None` when it has `most` already.
    pub fn enter(counts: &Arc<AddressCounts>, ip: IpAddr, most: usize) -> Option<AddressSlot> {
        let key = address_key(ip);
        let mut open = counts.open.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let held = open.entry(key).or_insert(0);
        if *held >= most {
            return None;
        }
        *held += 1;
        Some(AddressSlot { counts: Arc::clone(counts), key })
    }

    /// Every address that has a connection open, with how many.
    #[must_use]
    pub fn all(&self) -> Vec<(IpAddr, usize)> {
        self.open.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().map(|(ip, held)| (*ip, *held)).collect()
    }

    /// The connections of `ip` that are open now.
    #[must_use]
    pub fn held(&self, ip: IpAddr) -> usize {
        self.open.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&address_key(ip)).copied().unwrap_or(0)
    }
}

impl Drop for AddressSlot {
    fn drop(&mut self) {
        let mut open = self.counts.open.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(held) = open.get_mut(&self.key) {
            *held = held.saturating_sub(1);
            if *held == 0 {
                open.remove(&self.key);
            }
        }
    }
}

/// How many bytes one write call hands over at most, so that the time of the response is looked at between the pieces.
const PIECE_BYTES: usize = 64 * 1024;
/// The bytes of a body that each added second of the time of a response stands for.
const BYTES_PER_SECOND: u64 = 64 * 1024;

/// A writer that gives up when the time of the whole response has run out, and gives each write the time that is left (at most
/// `write_seconds`).
struct Paced<'a> {
    wire: &'a mut Wire,
    deadline: Instant,
    each: Duration,
    /// The write timeout the socket has now: it is set again only when the time that is left has fallen by a second (a call to the system
    /// for every piece of a large file would be many thousands of them).
    set: Option<Duration>,
}

/// The write timeout to set for a piece, given the `left` of the deadline, the limit of `each` write and the timeout `set` before: `None`
/// when the one that is set is within a second of it (the piece may then take up to a second more than the deadline gives).
fn timeout_to_set(left: Duration, each: Duration, set: Option<Duration>) -> Option<Duration> {
    let wanted = left.min(each);
    match set {
        Some(set) if set.saturating_sub(wanted) < Duration::from_secs(1) => None,
        _ => Some(wanted),
    }
}

impl Write for Paced<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let left = self.deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()).ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut))?;
        if let Some(time) = timeout_to_set(left, self.each, self.set) {
            self.wire.set_write_timeout(time)?;
            self.set = Some(time);
        }
        self.wire.write(&buf[..buf.len().min(PIECE_BYTES)])
    }

    fn flush(&mut self) -> io::Result<()> {
        self.wire.flush()
    }
}

/// The time a response has: `write_seconds` and a second for each 64 KiB of the body.
#[must_use]
pub fn response_seconds(write_seconds: u64, body_bytes: u64) -> u64 {
    write_seconds.saturating_add(body_bytes / BYTES_PER_SECOND)
}

/// Counts one connection while it lives.
pub(crate) struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

enum HeadError {
    TooLarge,
    Gone,
    /// The connection starts with a PROXY protocol header, and its address is not one of `proxy-from`.
    ProxyHeader,
    /// The answer is due before any request is read: the PROXY header of a balancer was bad, or its visitor has too many connections.
    Early(http::Response),
}

/// One connection: [`crate::tls::Wire`], and the requests of HTTP/2, which have none of their own.
pub(crate) enum Wire {
    Plain(TcpStream),
    Tls(Box<TlsStream>),
    /// One request of a connection of HTTP/2 ([`crate::h2`]).
    Pipe(Near),
}

/// The thread's end of a request of HTTP/2. When it is dropped before [`Wire::finish`], the thread ended in the middle of its answer.
pub(crate) struct Near {
    pipe: Arc<crate::h2::pipe::Pipe>,
    wait: Duration,
}

impl Near {
    pub fn new(pipe: Arc<crate::h2::pipe::Pipe>, wait: Duration) -> Near {
        Near { pipe, wait }
    }
}

impl Drop for Near {
    fn drop(&mut self) {
        self.pipe.break_off();
    }
}

impl Wire {
    /// Reads some bytes, at the latest until `deadline`. `Ok(0)` is the end.
    pub(crate) fn read_by(&mut self, buf: &mut [u8], deadline: Instant) -> io::Result<usize> {
        match self {
            Wire::Plain(stream) => {
                let left = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()).ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut))?;
                stream.set_read_timeout(Some(left))?;
                loop {
                    match io::Read::read(stream, buf) {
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                        other => return other,
                    }
                }
            }
            Wire::Tls(stream) => stream.read_by(buf, deadline),
            Wire::Pipe(near) => near.pipe.read_by(buf, deadline),
        }
    }

    /// The socket of the connection; a request of HTTP/2 has none of its own.
    pub(crate) fn socket(&self) -> Option<&TcpStream> {
        match self {
            Wire::Plain(stream) => Some(stream),
            Wire::Tls(stream) => Some(stream.socket()),
            Wire::Pipe(_) => None,
        }
    }

    /// The time one write may take.
    pub(crate) fn set_write_timeout(&mut self, time: Duration) -> io::Result<()> {
        match self {
            Wire::Plain(stream) => stream.set_write_timeout(Some(time)),
            Wire::Tls(stream) => stream.socket().set_write_timeout(Some(time)),
            Wire::Pipe(near) => {
                near.wait = time;
                Ok(())
            }
        }
    }

    /// The end of what is sent: the closing message of TLS, then the end of the stream.
    pub(crate) fn finish(&mut self) {
        match self {
            Wire::Plain(stream) => {
                let _ = stream.shutdown(Shutdown::Write);
            }
            Wire::Tls(stream) => stream.finish(),
            Wire::Pipe(near) => near.pipe.finish(),
        }
    }
}

impl Write for Wire {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Wire::Plain(stream) => stream.write(buf),
            Wire::Tls(stream) => stream.write(buf),
            Wire::Pipe(near) => near.pipe.write(buf, near.wait),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Wire::Plain(stream) => stream.flush(),
            Wire::Tls(stream) => stream.flush(),
            Wire::Pipe(_) => Ok(()),
        }
    }
}

/// The seconds a connection that has a thread of its own waits for the start of its next request.
pub const KEEP_ALIVE_SECONDS: u64 = 5;
/// The requests one connection carries at most when it has a thread of its own; the response to the last one closes it.
pub const MOST_REQUESTS_PER_CONNECTION: usize = 1000;

/// Reads the head of a request within `seconds`. `rest` holds what the client sent after the head before (the next request of a
/// client that sends them one after the other); it is read first, and what comes after this head is put back in it.
fn read_head(wire: &mut Wire, limits: &Limits, rest: &mut Vec<u8>, seconds: u64) -> Result<Vec<u8>, HeadError> {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut buffer: Vec<u8> = std::mem::take(rest);
    buffer.reserve(1024);
    let mut chunk = [0u8; 4096];
    let mut seen = 0usize;
    loop {
        if proxy_protocol::is_header(&buffer) {
            return Err(HeadError::ProxyHeader);
        }
        if let Some((end, body)) = http::head_end_from(&buffer, seen.saturating_sub(3)) {
            if end > limits.header_bytes {
                return Err(HeadError::TooLarge);
            }
            rest.extend_from_slice(&buffer[body..]);
            buffer.truncate(end);
            return Ok(buffer);
        }
        if buffer.len() > limits.header_bytes {
            return Err(HeadError::TooLarge);
        }
        seen = buffer.len();
        match wire.read_by(&mut chunk, deadline) {
            Ok(0) => return Err(HeadError::Gone),
            Ok(count) => buffer.extend_from_slice(&chunk[..count]),
            Err(_) => return Err(HeadError::Gone),
        }
    }
}

/// The answer of the redirect listener to a request that was understood: a 308 for the host of a site that has a
/// certificate that names it, a 503 for a site that has none yet, a 421 for every other host.
fn redirect(sites: &Sites, certificates: &Certificates, https_port: u16, acme: Option<&Responder>, request: &http::Request, nobody: &Nobody<'_>, now: u64) -> http::Response {
    if let (Some(responder), http::Method::Get) = (acme, request.method) {
        match acme_site::challenge(&request.path) {
            Challenge::NotOne => {}
            Challenge::Bad => return http::plain(404, "not found", now),
            Challenge::Token(token) => {
                let answer = request.host.as_deref().filter(|host| sites.get(host).is_some()).and_then(|host| responder.answer(host, token));
                return answer.map_or_else(|| http::plain(404, "not found", now), |text| http::challenge_answer(&text, now));
            }
        }
    }
    let Some(host) = request.host.as_deref().filter(|host| sites.get(host).is_some()) else {
        return nobody.page(request.host.as_deref(), now);
    };
    if certificates.get(host).is_some_and(|loaded| loaded.names_host(host)) {
        http::redirect_to_https(host, https_port, request, now)
    } else {
        let mut response = http::plain(503, "https is not ready yet: the certificate is not in place", now);
        response.headers.push(("Retry-After", http::RETRY_SECONDS.to_string()));
        response
    }
}

/// The answer of a site to a request, and the version it was taken from. The version is the one the rollout picks for this
/// visitor ([`crate::rollout`]); a request keeps the one it was given to its end.
/// The answer of an older version for a file of a hashed name that the version in use does not have ([`crate::kept::fixed::outlives`]). The name carries the hash of the
/// file, so a file of that name is the same file in any version, and a page that names it was made by a version that had it: a visitor
/// who got the page from a proxy that was behind is not sent a 404 for its files by one that has moved on. `None` for a request that
/// is no such miss, or when no older version has the file.
fn older_copy(shared: &Shared, site: Option<&Site>, request: &http::Request, response: &http::Response, private: bool, now: u64) -> Option<(http::Response, Arc<Site>)> {
    let gone = |site: &Site| crate::kept::fixed::outlives(site, &request.path);
    // The page of an app that takes every address is answered in the place of a script that is gone.
    let missing = match response.status {
        206 | 304 | 404 => true,
        200 => response.headers.iter().any(|(name, value)| *name == "Content-Type" && value.starts_with("text/html")),
        _ => false,
    };
    if !missing || !matches!(request.method, http::Method::Get | http::Method::Head) || !site.is_some_and(gone) {
        return None;
    }
    // Only the file of that very name: where the rules of the older version lead to may be closed today.
    let named = |older: &Site| matches!(older.route(&request.path, None), crate::site::Route::File { file, status: 200 } if older.address(file) == request.path);
    // The gate asked the versions of today. What the older one closed stays closed to whoever has not signed in.
    let has = |older: &Site| named(older) && (private || !crate::visitor::front::closed_in(older, &request.path));
    shared.older(site).into_iter().filter(|older| has(older)).find_map(|older| {
        let answer = http::respond(Some(&older), request, now);
        matches!(answer.status, 200 | 206 | 304).then_some((answer, older))
    })
}

fn from_site(shared: &Shared, request: &http::Request, visit: &Visit<'_>, now: u64) -> (http::Response, Option<Arc<Site>>) {
    let started = Instant::now();
    // What a preview of a deploy key gives is stored nowhere: a service worker, or a script in the cache of the browser, would answer for the site
    // itself when the preview and its key are over. What a script writes itself (Cache storage) no header stops: a site whose worker answers from
    // there takes previews of keys that may go live only (deploykey::take).
    let of_key = crate::rollout::holds_preview_of_key(shared, visit.extras.cookie.as_deref(), now);
    let (mut response, site) = if of_key && visit.extras.service_worker { (http::plain(404, "a preview has no service worker", now), None) } else { site_answer(shared, request, visit, now) };
    if of_key {
        http::never_stored(&mut response);
    }
    let fault = if response.status >= 500 { crate::traffic::Fault::Version } else { crate::traffic::Fault::None };
    shared.traffic.count(site.as_ref().map_or(0, |site| site.version), response.status, started.elapsed(), crate::traffic::Way::File, fault, visit.address);
    crate::numbers::of_file(shared, request, visit, &response, started.elapsed());
    (response, site)
}

fn site_answer(shared: &Shared, request: &http::Request, visit: &Visit<'_>, now: u64) -> (http::Response, Option<Arc<Site>>) {
    shared.touch(now);
    // Who may see it is asked here, where the file is chosen, about the very request that is answered.
    if crate::visitor::front::is_behind_sign_in(shared, request) {
        if let Some(response) = crate::webclient::farewell(shared, request, now) {
            return (response, None);
        }
    }
    let private = match crate::visitor::front::guard(shared, request, request.method.word(), visit.extras, now) {
        crate::visitor::front::Guard::Open => false,
        crate::visitor::front::Guard::Private => true,
        crate::visitor::front::Guard::Refused(response) => return (*response, None),
    };
    let too_often = |site: Option<&Site>| match site.map(|site| rates::ask(shared, site, At::Door, &Call { what: edge::Call { method: request.method.word(), instead: None, path: &request.path, query: request.query.as_deref() }, address: visit.address })) {
        Some(May::Wait(wait)) => Some(rates::refuse(shared, wait, visit.extras.accept_language.as_deref(), request.method == http::Method::Head, now)),
        Some(May::Pass(_)) | None => None,
    };
    if let Some((mut response, site)) = crate::webclient::answer(shared, request, visit, now) {
        // A file of the version that the browser names is one of the site, and the limits are those of the live version: whoever names an older
        // one gets no more than the others.
        let live = shared.get();
        if let Some(refusal) = site.as_deref().filter(|_| !crate::webclient::is_own(&request.path)).and_then(|named| too_often(live.as_deref().or(Some(named)))) {
            return (refusal, site);
        }
        if private {
            http::make_personal(&mut response);
        }
        return (response, site);
    }
    // The files of the proxy in a package (the list of statements) are for the proxy. The requests that its own paths take were answered
    // before; one that comes here hid its path or its host.
    if crate::relay::is_own(&request.path) {
        let mut response = http::plain(404, "not found", now);
        response.send_body = request.method == http::Method::Get;
        return (response, None);
    }
    match rollout::choose(shared, request, visit, now) {
        Chosen::Answer(response) => (response, None),
        Chosen::Serve { site, cookies, between, unreleased } => {
            // The version that answers was chosen after the gate was asked, and it may be the first one that closes this path.
            if let Some(site) = site.as_deref().filter(|site| !private && site.closing().is_some()) {
                if let crate::visitor::front::Guard::Refused(response) = crate::visitor::front::guard_for(shared, Some(site), request, request.method.word(), visit.extras, now) {
                    return (*response, None);
                }
            }
            if let Some(refusal) = too_often(site.as_deref()) {
                return (refusal, site);
            }
            let mut response = if site.is_none() && unreleased && request.method != http::Method::Options { http::no_release(request, now) } else { http::respond(site.as_deref(), request, now) };
            let mut site = site;
            if let Some((older, from)) = older_copy(shared, site.as_deref(), request, &response, private, now) {
                (response, site) = (older, Some(from));
            }
            if let Some(site) = site.as_deref() {
                crate::webclient::mark(&mut response, site, request);
            }
            if private {
                http::make_personal(&mut response);
            } else if between {
                http::make_private(&mut response);
            }
            for cookie in cookies {
                response.headers.push(("Set-Cookie", cookie));
            }
            (response, site)
        }
    }
}

/// The answer of the plain listener: the site the `Host` names (or the only site), a 421 otherwise.
fn plain_site(sites: &Sites, request: &http::Request, visit: &Visit<'_>, nobody: &Nobody<'_>, now: u64) -> (http::Response, Option<Arc<Site>>) {
    match sites.route_plain(request.host.as_deref()) {
        // A lone site answers every host, but its app does not ([`Sites::asks_app`]).
        Route::Site(shared) if request.host.as_deref().is_some_and(|host| http::host_said(host).is_none_or(|said| !sites.asks_app(&said, nobody.local.map(|local| local.ip()), nobody.caller))) && shared.get().is_some_and(|site| site.meta.as_ref().is_some_and(|meta| meta.run.is_some())) => (nobody.page(request.host.as_deref(), now), None),
        Route::Site(shared) => from_site(&shared, request, visit, now),
        Route::Nobody => (http::respond(None, request, now), None),
        Route::Foreign => (nobody.page(request.host.as_deref(), now), None),
    }
}

/// What the answer for a host that no site here serves needs: the self-check, the addresses of the connection, how it came in.
struct Nobody<'a> {
    check: &'a crate::unknown::HostCheck,
    local: Option<SocketAddr>,
    client: Option<IpAddr>,
    caller: Caller,
}

impl Nobody<'_> {
    fn asked<'h>(&self, host: Option<&'h str>, reached: crate::unknown::Reached, now: u64) -> crate::unknown::Asked<'h> {
        crate::unknown::Asked { host, reached, local: self.local.map(|address| address.ip()), client: self.client, now }
    }

    /// The page over plain HTTP.
    fn page(&self, host: Option<&str>, now: u64) -> http::Response {
        let port = self.local.map_or(0, |address| address.port());
        crate::unknown::page(self.check, &self.asked(host, crate::unknown::Reached::Plain(port), now))
    }

    /// The 421 over HTTPS.
    fn tls(&self, host: Option<&str>, sni_matched: bool, now: u64) -> http::Response {
        crate::unknown::tls_text(&self.asked(host, crate::unknown::Reached::Tls { sni_matched }, now))
    }
}

/// The answer on HTTPS: the site of the name the handshake used, if the `Host` of the request is that name.
fn tls_site(sites: &Sites, server_name: Option<&str>, request: &http::Request, visit: &Visit<'_>, nobody: &Nobody<'_>, now: u64) -> (http::Response, Option<Arc<Site>>) {
    let Some(name) = server_name else {
        return (nobody.tls(request.host.as_deref(), false, now), None);
    };
    if let Some(host) = request.host.as_deref().filter(|host| *host != name) {
        if sites.get(host).is_some() {
            return (http::plain(421, &format!("{host} is served here, on a connection of its own: this connection was made for {name} (the name of the handshake, SNI), and its certificate is for that name"), now), None);
        }
        return (nobody.tls(Some(host), false, now), None);
    }
    match sites.get(name) {
        Some(shared) => from_site(&shared, request, visit, now),
        None => (nobody.tls(Some(name), true, now), None),
    }
}

/// The first thing a connection from a balancer does: read its PROXY header, take the address in it as the visitor's, and count the
/// connection for that address. `Err` is the answer that is due (it is dropped over HTTPS, where a client cannot read it).
fn behind_balancer(stream: &TcpStream, counts: &Arc<AddressCounts>, limits: &Limits, address: &mut Option<IpAddr>, now: u64) -> Result<Option<AddressSlot>, http::Response> {
    match proxy_protocol::read_header(stream, Instant::now() + Duration::from_secs(limits.read_seconds)) {
        Ok(Some(visitor)) => *address = Some(visitor),
        Ok(None) => {}
        Err(fault) => return Err(http::plain(400, fault.sentence(), now)),
    }
    match *address {
        Some(ip) => match AddressCounts::enter(counts, ip, limits.per_address) {
            Some(held) => Ok(Some(held)),
            None => Err(http::plain(503, &limits.per_address_sentence(), now)),
        },
        None => Ok(None),
    }
}

impl Lane {
    pub(crate) fn is_tls(&self) -> bool {
        self.mode.is_tls()
    }

    pub(crate) fn limits(&self) -> &Limits {
        &self.limits
    }

    pub(crate) fn vouched(&self, server_name: Option<&str>) -> bool {
        crate::certs::vouched_over(&self.mode, server_name)
    }

    pub(crate) fn sites(&self) -> &Sites {
        &self.sites
    }

    pub(crate) fn now(&self) -> u64 {
        (self.clock)()
    }

    pub(crate) fn tls(&self) -> Option<(&TlsConfig, &Certificates)> {
        match &self.mode {
            #[cfg(target_os = "linux")]
            Mode::Tls { config, certificates } => Some((self.two.get().unwrap_or(config), certificates)),
            #[cfg(not(target_os = "linux"))]
            Mode::Tls { config, certificates } => Some((config, certificates)),
            _ => None,
        }
    }

    /// How long a connection may wait for its next request, or for its first one.
    pub(crate) fn wait(&self, served: usize) -> Duration {
        Duration::from_secs(if served == 0 { self.limits.read_seconds } else { self.limits.keep_alive_seconds })
    }

    /// How long a connection that only waits is left alone: less when most places are taken, so that new visitors find one.
    pub(crate) fn patience(&self) -> Duration {
        let (open, most) = (self.active.load(Ordering::Relaxed), self.limits.connections);
        let seconds = if open >= most - most / 10 {
            1
        } else if open >= most - most / 4 {
            KEEP_ALIVE_SECONDS
        } else {
            return Duration::MAX;
        };
        Duration::from_secs(seconds)
    }

    /// A place for one more thread, or `None` when as many have one as may. It is counted at once, so that many who come in the same moment do
    /// not all find the last one free.
    fn place(&self) -> Option<Slot> {
        let before = self.busy.fetch_add(1, Ordering::SeqCst);
        let place = Slot(Arc::clone(&self.busy));
        (before < self.limits.requests).then_some(place)
    }

    /// Takes a new connection. `None` when it needs a thread and there is none: it is given back. `behind` is the count of the addresses of this listener when it comes from a balancer (`proxy-from`): it
    /// starts with a PROXY header, whose address is counted there.
    fn begin(self: &Arc<Lane>, stream: TcpStream, origin: Origin, behind: Option<Arc<AddressCounts>>) -> Result<(), TcpStream> {
        let _ = stream.set_nodelay(true);
        let _ = stream.set_write_timeout(Some(Duration::from_secs(self.limits.write_seconds)));
        #[cfg(target_os = "linux")]
        if let (Some(hot), None) = (self.hot.get(), &behind) {
            if !self.is_tls() {
                hot.park(origin.line(Wire::Plain(stream)));
            } else if stream.set_nonblocking(true).is_ok() {
                hot.shake(crate::hot::Fresh { shake: crate::tls::Shake::new(stream), until: Instant::now() + Duration::from_secs(self.limits.read_seconds), rest: origin });
            }
            return Ok(());
        }
        let Some(place) = self.place() else { return Err(stream) };
        let lane = Arc::clone(self);
        let _ = self.pool.run(Box::new(move || lane.open(stream, origin, behind, Some(place))));
        Ok(())
    }

    /// Takes a connection of another server of the network. It has a thread for as long as it lasts, and takes no place of a visitor.
    fn link(self: &Arc<Lane>, stream: TcpStream, origin: Origin) {
        let _ = stream.set_nodelay(true);
        let _ = stream.set_write_timeout(Some(Duration::from_secs(self.limits.write_seconds)));
        let lane = Arc::clone(self);
        let _ = self.pool.run(Box::new(move || lane.open(stream, origin, None, None)));
    }

    /// The start of a connection that has a thread: the header of the balancer, then the handshake.
    fn open(self: &Arc<Lane>, stream: TcpStream, mut origin: Origin, behind: Option<Arc<AddressCounts>>, place: Option<Slot>) {
        let mut early = None;
        if let Some(counts) = behind {
            match behind_balancer(&stream, &counts, &self.limits, &mut origin.address, self.now()) {
                Ok(slot) => origin._own = slot,
                Err(_) if self.is_tls() => return,
                Err(response) => early = Some(response),
            }
        }
        // Another server of a network opens a link: from here on the connection is one. Nobody else is looked at for that, since a visitor of this port speaks HTTP.
        if let (Mode::Redirect { .. }, None, Some(hub), Some(address)) = (&self.mode, &early, self.sites.hub(), origin.address) {
            if hub.is_server_at(address) && crate::peers::answer::is_link(&stream, Duration::from_secs(self.limits.read_seconds)) {
                return crate::peers::answer::serve(hub, stream, address, &self.limits);
            }
        }
        let wire = match self.tls() {
            Some((config, certificates)) => match TlsStream::accept(config, certificates, stream, Instant::now() + Duration::from_secs(self.limits.read_seconds)) {
                Ok(tls) => {
                    // The handshake used the time that was left of its own; a response gets the full write time.
                    let _ = tls.socket().set_write_timeout(Some(Duration::from_secs(self.limits.write_seconds)));
                    Wire::Tls(Box::new(tls))
                }
                Err(_) => return,
            },
            None => Wire::Plain(stream),
        };
        let line = origin.line(wire);
        if matches!(&line.wire, Wire::Tls(stream) if crate::tls::is_h2(stream)) {
            // Only the threads that hold connections speak it.
            let _ = self.park(line);
            return;
        }
        self.talk(line, early, place);
    }

    /// Gives a request that the memory did not answer to a thread of its own, or a 503 when too many have one.
    #[cfg(target_os = "linux")]
    pub(crate) fn hand_over(self: &Arc<Lane>, mut line: Line) {
        let Some(place) = self.place() else {
            let mut response = http::plain(503, &self.limits.requests_sentence(), self.now());
            response.headers.push(("Retry-After", "1".to_string()));
            // The socket does not wait: the answer goes out as far as there is room for it, which there is for the first one.
            let _ = http::write_response(&mut line.wire, &response, None);
            line.wire.finish();
            return;
        };
        if line.socket().is_none_or(|socket| socket.set_nonblocking(false).is_err()) {
            return;
        }
        let lane = Arc::clone(self);
        let _ = self.pool.run(Box::new(move || lane.talk(line, None, Some(place))));
    }

    /// Gives one request of a connection of HTTP/2 to a thread, over the pipe that `make` makes; `None` when too many have one.
    #[cfg(target_os = "linux")]
    pub(crate) fn hand_over_one(self: &Arc<Lane>, of: &Line, make: impl FnOnce(Slot) -> Arc<crate::h2::pipe::Pipe>) -> Option<Arc<crate::h2::pipe::Pipe>> {
        // The place goes with the pipe: an answer that nobody has taken yet is held in memory after its thread has ended.
        let pipe = make(self.place()?);
        let origin = Origin { address: of.origin.address, local: of.origin.local, _slot: None, _own: None };
        let near = Near::new(Arc::clone(&pipe), Duration::from_secs(self.limits.write_seconds));
        let line = Line { server_name: of.server_name.clone(), ..origin.line(Wire::Pipe(near)) };
        let lane = Arc::clone(self);
        // Without a thread the pipe is dropped, and the client hears that the request failed.
        let _ = self.pool.run(Box::new(move || lane.talk(line, None, None)));
        Some(pipe)
    }

    /// Gives a connection back that waits for its next request; `Some` when there is nobody who holds it.
    fn park(&self, line: Line) -> Option<Line> {
        #[cfg(target_os = "linux")]
        if let Some(hot) = self.hot.get() {
            hot.park(line);
            return None;
        }
        Some(line)
    }

    /// Answers the requests of a connection on this thread: all of them, or this one when the connection can wait elsewhere for the next.
    /// `early` is an answer that is due before any request; the place of the thread is free again when it ends.
    fn talk(&self, line: Line, early: Option<http::Response>, _place: Option<Slot>) {
        let mut line = Some(line);
        let mut early = early;
        while let Some(now) = line.take() {
            line = self.one(now, early.take()).and_then(|mut line| {
                if matches!(line.wire, Wire::Pipe(_)) {
                    // It carries one request and ends, and this answer is whole.
                    line.wire.finish();
                    return None;
                }
                self.park(line)
            });
        }
    }

    /// Answers one request. Gives the connection back when it stays open.
    fn one(&self, line: Line, early: Option<http::Response>) -> Option<Line> {
        let Line { mut wire, mut rest, mut served, server_name, mut set, origin } = line;
        let Lane { mode, sites, limits, clock, host_check: check, .. } = self;
        let (address, local) = (origin.address, origin.local);
        let now = clock();
        // The first request has `read-seconds`; the next one has to start within the keep-alive time, or the connection closes.
        let wait = if served == 0 { limits.read_seconds } else { limits.read_seconds.min(KEEP_ALIVE_SECONDS) };
        let head = match early {
            Some(response) => Err(HeadError::Early(response)),
            None => read_head(&mut wire, limits, &mut rest, wait),
        };
        // On the own computer of the author a preview answers for itself first ([`crate::preview`]).
        let head = head.and_then(|head| sites.preview().and_then(|preview| preview.first(&head, sites, now)).map_or(Ok(head), |answer| Err(HeadError::Early(answer))));
        // Whoever has a preview link that is not open gets a page that says so, and nothing of the live site.
        let head = head.and_then(|head| rollout::turned_away(&head, mode, sites, server_name.as_deref(), now).map_or(Ok(head), |answer| Err(HeadError::Early(answer))));
        // A paused site shows nobody anything but its short page, whatever is asked for.
        // An upload with a deploy key gets to its door, and what the door does not take ends there.
        let mut paused = None;
        let head = head.and_then(|head| match crate::pause::turned_away(&head, mode, sites, server_name.as_deref(), now) {
            None => Ok(head),
            Some(away) if away.may_upload => {
                paused = Some(away.page);
                Ok(head)
            }
            Some(away) => Err(HeadError::Early(away.page)),
        });
        // A WebSocket of a page leaves this thread, and its place among the connections is free again. HTTP/2 has none.
        if !matches!(wire, Wire::Pipe(_)) && paused.is_none() {
            if let Some(line) = head.as_ref().ok().and_then(|head| crate::line::claims(head, mode, sites, server_name.as_deref(), now)) {
                crate::line::take(line, wire, std::mem::take(&mut rest), sites, address, mode.is_tls(), now);
                return None;
            }
        }
        // What is in memory answers first; everything else goes the long way. The pages of a preview get their script on that way.
        if let (Ok(head), false) = (&head, matches!(mode, Mode::Redirect { .. }) || sites.preview().is_some()) {
            let (mut seat, mut memory) = (crate::kept::serve::Seat::default(), Vec::new());
            let asked = Instant::now();
            if let Some(given) = seat.give(sites, head, address, server_name.as_deref(), mode.is_tls(), crate::certs::vouched_over(mode, server_name.as_deref()), now, served + 1 < MOST_REQUESTS_PER_CONNECTION, &mut memory) {
                let len = given.body.map_or(0, |body| body.len());
                let way = if given.copy.kind == crate::kept::copy::Kind::Page { crate::traffic::Way::Cache } else { crate::traffic::Way::File };
                given.shared.traffic.count(given.version, given.status, asked.elapsed(), way, crate::traffic::Fault::None, address);
                crate::numbers::of_memory(crate::numbers::lane_here(), &given, address, asked.elapsed());
                let mut paced = Paced { wire: &mut wire, deadline: Instant::now() + Duration::from_secs(response_seconds(limits.write_seconds, len as u64)), each: Duration::from_secs(limits.write_seconds), set };
                let written = match given.body {
                    Some(body) if len <= http::JOINED_BODY_BYTES => {
                        memory.extend_from_slice(body);
                        paced.write_all(&memory)
                    }
                    Some(body) => paced.write_all(&memory).and_then(|()| paced.write_all(body)),
                    None => paced.write_all(&memory),
                };
                written.and_then(|()| paced.flush()).ok()?;
                set = paced.set;
                if !given.keep {
                    end(wire);
                    return None;
                }
                served += 1;
                return Some(Line { wire, rest, served, server_name, set, origin });
            }
        }
        // Everything from here on may wait for a body. One address has only a part of the threads for that.
        let coming = match crate::coming::Coming::begin(sites.bodies(), head.as_deref().unwrap_or_default(), rest.len(), address, limits) {
            Ok(coming) => coming,
            Err(why) => {
                // The connection closes without reading the rest, so the thread is free at once.
                // drop: a visitor who has gone hears no refusal
                let _ = http::write_response(&mut wire, &crate::coming::refusal(why, limits, now), None);
                wire.finish();
                return None;
            }
        };
        // The sign-in answers its own paths on every site, before the app and the files.
        let mut taken = None;
        if let Ok(head) = &head {
            let door = crate::visitor::front::Door { listener: mode, sites, server_name: server_name.as_deref(), address, port: local.map(|address| address.port()), read_seconds: limits.read_seconds, now };
            taken = crate::visitor::front::own(head, &mut rest, &mut wire, &door);
        }
        if let (Ok(head), None) = (&head, &taken) {
            taken = crate::webclient::cleared(head, mode, sites, server_name.as_deref(), now).map(|response| (response, false));
        }
        // An upload with a deploy key, on every site too. The connection ends after it.
        if let (Ok(head), None) = (&head, &taken) {
            let door = crate::deploykey::door::Door { listener: mode, sites, server_name: server_name.as_deref(), address, limits, now };
            taken = crate::deploykey::door::own(head, &mut rest, &mut wire, &door).map(|response| (response, false));
        }
        if taken.is_none() {
            taken = paused.map(|page| (page, false));
        }
        // Everything else in the folder of the proxy (`/_azl/`) is the relay's, on every site, also before the app and the files.
        if let (Ok(head), None) = (&head, &taken) {
            if let Some(claim) = crate::relay::route::claims(head, mode, sites, server_name.as_deref(), now) {
                if crate::relay::route::serve(&claim, &mut rest, &mut wire, address, mode.is_tls(), limits.read_seconds, served + 1 < MOST_REQUESTS_PER_CONNECTION) {
                    return Some(Line { wire, rest, served: served + 1, server_name, set, origin });
                }
                wire.finish();
                return None;
            }
        }
        // A request for the app of a site goes to the runner, whatever its method; the files of the version are answered below.
        if let (Ok(head), None) = (&head, &taken) {
            if let Some(claim) = crate::app::claims(head, mode, sites, server_name.as_deref(), address, local.map(|local| local.ip()), now) {
                // An answer that broke off ends without the closing message of TLS, so the visitor does not take a part for the whole.
                if crate::app::serve(&claim, head, std::mem::take(&mut rest), &mut wire, address, mode.is_tls(), coming, now) {
                    wire.finish();
                }
                return None;
            }
        }
        let mut keep = false;
        let (mut response, site) = match head {
            // The client closed, or said nothing in time (after a response that kept the connection open, the normal end).
            Err(HeadError::Gone) => return None,
            Err(HeadError::TooLarge) => (http::plain(431, "the request head is too long", now), None),
            Err(HeadError::ProxyHeader) => (http::plain(400, "this connection starts with a PROXY protocol header, and its address is not in proxy-from: list the address of the balancer in proxy-from, or turn the header off at the balancer", now), None),
            Err(HeadError::Early(response)) => (response, None),
            Ok(head) => match http::parse(&head) {
                _ if taken.is_some() => {
                    let (response, more) = taken.take().unwrap_or_else(|| (http::plain(500, "no answer", now), false));
                    keep = more && served + 1 < MOST_REQUESTS_PER_CONNECTION;
                    (response, None)
                }
                Ok(request) => {
                    keep = request.keep_alive && served + 1 < MOST_REQUESTS_PER_CONNECTION;
                    let extras = http::extras(&head);
                    let visit = Visit { address, extras: &extras, secure: mode.is_tls() };
                    let nobody = Nobody { check, local, client: address, caller: Caller::of(address, &head) };
                    match mode {
                        Mode::Redirect { https_port, certificates, acme } => (redirect(sites, certificates, *https_port, acme.as_deref(), &request, &nobody, now), None),
                        Mode::Tls { .. } => tls_site(sites, server_name.as_deref(), &request, &visit, &nobody, now),
                        Mode::Plain => match sites.preview() {
                            None => plain_site(sites, &request, &visit, &nobody, now),
                            Some(preview) => preview.dressed(&request, now, |request| plain_site(sites, request, &visit, &nobody, now)),
                        },
                    }
                }
                Err(refusal) => (http::refuse(&refusal, now), None),
            },
        };
        if crate::certs::vouched_over(mode, server_name.as_deref()) {
            http::add_hsts(&mut response);
        }
        http::set_connection(&mut response, keep);
        let seconds = response_seconds(limits.write_seconds, if response.send_body { response.body.len() } else { 0 });
        let mut paced = Paced { wire: &mut wire, deadline: Instant::now() + Duration::from_secs(seconds), each: Duration::from_secs(limits.write_seconds), set };
        http::write_response(&mut paced, &response, site.as_deref()).and_then(|()| paced.flush()).ok()?;
        set = paced.set;
        if keep {
            return Some(Line { wire, rest, served: served + 1, server_name, set, origin });
        }
        end(wire);
        None
    }
}
/// Ends a connection after its last answer. Whatever else the client sent is read and dropped for a moment, so that closing does not reset
/// the connection under an answer that is still on its way.
fn end(mut wire: Wire) {
    wire.finish();
    let deadline = Instant::now() + Duration::from_secs(1);
    let mut left = 64 * 1024usize;
    let mut sink = [0u8; 4096];
    while left > 0 {
        match wire.read_by(&mut sink, deadline) {
            Ok(0) | Err(_) => break,
            Ok(count) => left = left.saturating_sub(count),
        }
    }
}

impl Server {
    /// Binds `bind:port`.
    ///
    /// # Errors
    ///
    /// A config failure (78) for an address that is none, a refusal (2) for an address that is not this
    /// computer's own (plain HTTP only there: [`crate::config::check_bind`]), an IO failure (74) for a port
    /// that cannot be taken, with what to do about it.
    pub fn bind(bind: &str, port: u16, sites: Arc<Sites>, limits: Limits, clock: Clock) -> Result<Server, Failure> {
        Server::bind_mode(bind, port, Mode::Plain, sites, limits, clock)
    }

    /// Binds `bind:port` for a mode. An address that is not this computer's own needs HTTPS or the redirect: plain
    /// content is never served on it.
    ///
    /// # Errors
    ///
    /// As [`Server::bind`].
    pub fn bind_mode(bind: &str, port: u16, mode: Mode, sites: Arc<Sites>, limits: Limits, clock: Clock) -> Result<Server, Failure> {
        Server::bind_exposed(bind, port, mode, crate::config::Exposure::ThisComputer, sites, limits, clock)
    }

    /// [`Server::bind_mode`] with the exposure the plain listener may have (`azproxy preview --lan`): a listener that is
    /// TLS or a redirect is checked as before.
    ///
    /// # Errors
    ///
    /// As [`Server::bind`], and a refusal (2) for an address the exposure does not allow.
    pub fn bind_exposed(bind: &str, port: u16, mode: Mode, exposure: crate::config::Exposure, sites: Arc<Sites>, limits: Limits, clock: Clock) -> Result<Server, Failure> {
        let ip: IpAddr = bind.parse().map_err(|_| Failure::config("bind", format!("{bind:?} is not an IP address (127.0.0.1 is this computer)")))?;
        if matches!(mode, Mode::Plain) {
            crate::config::check_exposed_bind(bind, exposure)?;
        } else {
            crate::config::check_bind(bind, true)?;
        }
        let listener = TcpListener::bind(SocketAddr::new(ip, port)).map_err(|error| {
            let hint = match error.kind() {
                std::io::ErrorKind::AddrInUse => " (another program listens there: choose another port)",
                std::io::ErrorKind::PermissionDenied => " (a port below 1024 needs the right to bind it: the service unit has it, a plain run does not)",
                _ => "",
            };
            Failure::new(74, "listen", format!("cannot listen on {ip}:{port}: {error}{hint}"))
        })?;
        if let (Ok(address), false) = (listener.local_addr(), matches!(mode, Mode::Redirect { .. })) {
            sites.ports().set(mode.is_tls(), address.port());
        }
        Ok(Server { listener, mode, sites, limits, clock, active: Arc::new(AtomicUsize::new(0)), per_address: Arc::new(AddressCounts::default()), server_links: Arc::default(), trusted: Trusted::default(), draining: Arc::new(AtomicUsize::new(0)), stop: Arc::new(AtomicBool::new(false)), pool: crate::pool::Pool::new("azproxy-connection", Duration::from_secs(crate::pool::IDLE_SECONDS)), host_check: Arc::default() })
    }

    /// Names the addresses of the balancers in front of this listener (`proxy-from`). A connection from one of them starts with a
    /// PROXY protocol v2 header; the address in it is the visitor's, for the cap per address and for the rollout bucket.
    #[must_use]
    pub fn with_trusted(mut self, trusted: Trusted) -> Server {
        self.trusted = trusted;
        self
    }

    /// Shares the self-check of the page for an unknown host with the other listeners of the proxy (one cache, one count per client),
    /// or gives a test its own lookup.
    #[must_use]
    pub fn with_host_check(mut self, check: Arc<crate::unknown::HostCheck>) -> Server {
        self.host_check = check;
        self
    }

    /// The counts of this listener, which stay readable while it runs.
    #[must_use]
    pub fn watch(&self) -> Watch {
        Watch { active: Arc::clone(&self.active), per_address: Arc::clone(&self.per_address) }
    }

    /// The address that is bound (the port that was chosen when `port` was 0).
    ///
    /// # Panics
    ///
    /// Never in practice: a bound listener has an address.
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.listener.local_addr().expect("a bound listener has an address")
    }

    #[must_use]
    pub fn stop_handle(&self) -> Stop {
        Stop { flag: Arc::clone(&self.stop), addr: self.addr() }
    }

    /// Answers a connection over the cap with a 503 and closes it.
    ///
    /// Closing a socket that still has unread data resets the connection, and a reset can throw the answer away before the
    /// client has read it (macOS does, Linux mostly does not): a refused client then sees a broken connection, not the 503.
    /// So the write side is shut down (the answer ends with a FIN), and what the client sent is read and thrown away for at
    /// most a second and 64 KiB, in a thread of its own, so that the accepting thread is never held up. At most
    /// [`MOST_DRAINING`] such threads run at once: past that the connection is closed at once, and a flood gets resets.
    fn refuse(&self, stream: TcpStream, why: &str) {
        let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
        let response = http::plain(503, why, (self.clock)());
        let mut writer = &stream;
        let _ = http::write_response(&mut writer, &response, None);
        let _ = stream.shutdown(Shutdown::Write);
        if self.draining.fetch_add(1, Ordering::SeqCst) >= MOST_DRAINING {
            self.draining.fetch_sub(1, Ordering::SeqCst);
            return;
        }
        let slot = Slot(Arc::clone(&self.draining));
        let _ = thread::Builder::new().name("azproxy-refused".to_string()).spawn(move || {
            // Only reads bytes and counts them, which cannot panic: so it runs without the guard against faults that other threads have.
            let _slot = slot;
            let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
            let (deadline, mut sink, mut total) = (Instant::now() + Duration::from_secs(1), [0u8; 4096], 0usize);
            while Instant::now() < deadline && total < DRAIN_BYTES {
                match (&stream).read(&mut sink) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => total += read,
                }
            }
        });
    }

    /// Answers connections until [`Stop::stop`], with one accepting thread for each CPU up to [`MOST_ACCEPTORS`].
    pub fn run(self) {
        let acceptors = thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get).clamp(1, MOST_ACCEPTORS);
        let lane = Arc::new(Lane {
            mode: self.mode.clone(),
            sites: Arc::clone(&self.sites),
            limits: self.limits.clone(),
            clock: Arc::clone(&self.clock),
            active: Arc::clone(&self.active),
            busy: Arc::default(),
            pool: Arc::clone(&self.pool),
            host_check: Arc::clone(&self.host_check),
            #[cfg(target_os = "linux")]
            hot: std::sync::OnceLock::new(),
            #[cfg(target_os = "linux")]
            two: std::sync::OnceLock::new(),
        });
        // The listener that only redirects has nothing in memory, and a preview answers nothing from it.
        #[cfg(target_os = "linux")]
        if !matches!(self.mode, Mode::Redirect { .. }) && self.sites.preview().is_none() {
            if let Some(hot) = crate::hot::Hot::start(&lane) {
                let _ = lane.hot.set(hot);
                if let Mode::Tls { config, .. } = &self.mode {
                    let switch = Arc::clone(self.sites.http2());
                    let _ = lane.two.set(Arc::new(config.speaking(&[crate::tls::H2, crate::tls::HTTP_1]).or(Arc::new(move |name: Option<&str>| !switch.is_on(name)), Arc::clone(config))));
                }
            }
        }
        thread::scope(|scope| {
            for _ in 1..acceptors {
                let Ok(listener) = self.listener.try_clone() else { break };
                let (server, lane) = (&self, &lane);
                let _ = thread::Builder::new().name("azproxy-accept".to_string()).spawn_scoped(scope, move || server.accept_from(&listener, lane));
            }
            self.accept_from(&self.listener, &lane);
        });
        #[cfg(target_os = "linux")]
        if let Some(hot) = lane.hot.get() {
            hot.stop();
        }
    }

    /// One accepting thread. The one that sees the flag of [`Stop`] wakes the next before it ends.
    fn accept_from(&self, listener: &TcpListener, lane: &Arc<Lane>) {
        let wall = azlin_contain::Wall::new();
        for stream in listener.incoming() {
            if self.stop.load(Ordering::SeqCst) {
                wake(self.addr());
                break;
            }
            let Ok(stream) = stream else {
                thread::sleep(Duration::from_millis(50));
                continue;
            };
            // A connection that this program has a fault with is closed, and the next one is taken.
            crate::fault::hold(&wall, "the arrival of one connection", || self.arrived(stream, lane));
        }
    }

    /// Counts a new connection and hands it on.
    fn arrived(&self, stream: TcpStream, lane: &Arc<Lane>) {
        let peer = stream.peer_addr().ok().map(|peer| peer.ip());
        // The links of the other servers of the network are not visitors: they have a cap of their own, and a flood of visitors on this
        // port does not keep them out. What is over that cap counts as a visitor.
        let of_server = matches!(self.mode, Mode::Redirect { .. }) && peer.is_some_and(|ip| self.sites.hub().is_some_and(|hub| hub.is_server_at(ip)));
        if let Some(held) = peer.filter(|_| of_server).and_then(|ip| AddressCounts::enter(&self.server_links, ip, MOST_SERVER_LINKS)) {
            let origin = Origin { address: peer, local: stream.local_addr().ok(), _slot: None, _own: Some(held) };
            lane.link(stream, origin);
            return;
        }
        let count = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        let slot = Slot(Arc::clone(&self.active));
        if count > self.limits.connections {
            // A TLS client cannot read a plain answer, so over HTTPS the connection is closed without a sentence.
            if !self.mode.is_tls() {
                self.refuse(stream, &self.limits.connections_sentence());
            }
            drop(slot);
            return;
        }
        // A balancer's own address is not a visitor: its connections are counted by the address in their PROXY header, in the thread
        // of the connection (the header has not arrived yet).
        let behind = peer.is_some_and(|ip| self.trusted.contains(ip)).then(|| Arc::clone(&self.per_address));
        let own = match peer {
            Some(ip) if behind.is_none() => match AddressCounts::enter(&self.per_address, ip, self.limits.per_address) {
                Some(held) => Some(held),
                None => {
                    if !self.mode.is_tls() {
                        self.refuse(stream, &self.limits.per_address_sentence());
                    }
                    drop(slot);
                    return;
                }
            },
            _ => None,
        };
        let origin = Origin { address: peer, local: stream.local_addr().ok(), _slot: Some(slot), _own: own };
        if let Err(stream) = lane.begin(stream, origin, behind) {
            if !self.mode.is_tls() {
                self.refuse(stream, &self.limits.requests_sentence());
            }
        }
    }
}

#[cfg(test)]
#[path = "server_test.rs"]
mod tests;

#[cfg(test)]
#[path = "server_bench_test.rs"]
mod edge_bench_tests;

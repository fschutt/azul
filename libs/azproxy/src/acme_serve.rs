//! The loop of a proxy that keeps the certificates of its sites by ACME: `azproxy serve` runs it in one thread for all sites. Every few
//! seconds it looks at the sites that have an `acme.txt` and, for each, decides ([`crate::acme_site::decide`]) whether to ask the
//! authority now. It uses the clock it is given, so a test runs a year in a moment.
//!
//! A try is one order for the names of the site: the account key of the network is read from `<state>/acme/`, the key of the
//! certificate is made new for each order, the authority is shown the `http-01` challenge (the listener of this proxy, and the listeners
//! of the other servers of the network, answer it: see `acme_site.rs`) or the record of `dns-01` that this proxy writes in the zone
//! (`acme_dns.rs`), and the chain it gives is joined with the key, checked as any
//! pair is checked, and put in place as `sites/HOST/tls/bundle.pem` (mode 0600). The loop that follows the place takes the file at its
//! next look, as it takes a file that a person put there. A try that fails is written to `state/acme.txt` with the authority's words and
//! the time of the next try; `azproxy status` shows it. The old certificate keeps serving whatever happens here.
//!
//! When a server was taken out of the network, the certificates whose keys it has are exchanged and taken back at the authority ([`crate::cert_out`]).
//!
//! A certificate with further names goes to the other sites of this proxy that it names ([`Renewer::share`]): to a site that has no
//! certificate that serves, and from then on, with every renewal, to that site again. A site that is kept by ACME itself, or that a
//! person gave a certificate, keeps its own.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, SystemTime},
};

use azdrive_cli::{
    tools::{exit::Failure, perm},
    transport::UreqTransport,
};
use azul_crypto::{
    compat::{sha256, Es256Key},
    Rng,
};
use azul_storage::Transport;

use crate::{
    acme::{self, Client, Proof},
    acme_dns,
    acme_site::{self, Decision, Held, Origin, Request, Settings, State, Way},
    cert_out, certs,
    clock::Clock,
    limits::Limits,
    serverlist::{self, ServerList},
    store::Store,
    tls::{self, Policy},
};

/// The seconds between two passes over the sites.
pub const PASS_SECONDS: u64 = 10;
/// The seconds a first try is held back by `state/acme-hold` (the person's command takes the file away when the settings are on every
/// server; a command that never finished lets the server go on by itself after this time).
pub const HOLD_SECONDS: u64 = 600;

/// How a transport to the authority at a directory is made (at the time `now`), and the one to [`acme_dns::CLOUDFLARE_API`]: a function, so
/// that a test hands in a fake authority.
pub type Connect<'a> = &'a (dyn Fn(&str, u64) -> Result<Box<dyn Transport>, String> + Sync);

/// The file of the roots of a test bed in `dir` (the folder `acme` of a state folder, or of the owner's computer): `Some` in a program built
/// with the feature `acme-test-roots`, `None` in every other. The name of the file is in no other program: a program for a server has no
/// way to be told to trust another root, and `smoke-acme.sh` looks for the name in the release binary.
#[cfg(feature = "acme-test-roots")]
#[must_use]
pub fn test_roots_file(dir: &Path) -> Option<PathBuf> {
    azlin_build_marker::weakened!("acme-test-roots", "it-trusts-the-roots-of-a-test-bed");
    Some(dir.join("test-roots.pem"))
}

/// See the other one: a program without the feature has no file of test roots.
#[cfg(not(feature = "acme-test-roots"))]
#[must_use]
pub fn test_roots_file(_dir: &Path) -> Option<PathBuf> {
    None
}

/// The transport to a real authority: the Mozilla roots without what the person has blocked, a classical key exchange group for the one host of the directory
/// ([`UreqTransport::for_acme`]). The one to the API of the DNS host has the same roots and the hybrid groups only, in every program. In a program built with the feature `acme-test-roots`, a file of roots ([`test_roots_file`]) that is there
/// makes the roots of a test bed the only ones that are trusted; a program for a server has no such feature, and `roots_file` is `None`.
///
/// # Errors
///
/// A sentence for a directory that is no address, or a file of roots that is none.
pub fn connect_real(directory: &str, now: u64, roots_file: Option<&Path>) -> Result<Box<dyn Transport>, String> {
    if directory == acme_dns::CLOUDFLARE_API {
        return Ok(Box::new(UreqTransport::new()));
    }
    #[cfg(feature = "acme-test-roots")]
    if let Some(roots_file) = roots_file.filter(|path| path.is_file()) {
        let pem = std::fs::read(roots_file).map_err(|error| format!("{} cannot be read: {error}", roots_file.display()))?;
        return UreqTransport::for_acme_test_root(&pem, directory, now).map(|transport| Box::new(transport) as Box<dyn Transport>);
    }
    let _ = roots_file;
    UreqTransport::for_acme(directory, now).map(|transport| Box::new(transport) as Box<dyn Transport>)
}

/// Whether the first try of a site is held back: its `acme-hold` was made less than [`HOLD_SECONDS`] ago by the clock of this server. A
/// text that is no time, or a time in the future, holds nothing back.
#[must_use]
pub fn held_back(site: &Store, now: u64) -> bool {
    let Ok(text) = Store::read_text(&site.acme_hold_file()) else { return false };
    text.trim().parse::<u64>().is_ok_and(|made| made <= now && now < made.saturating_add(HOLD_SECONDS))
}

/// What the passes of one run leave for the next one: the state of each site as the last pass saw it, and the sites whose state file could
/// not be written. A state that cannot be written or read is not lost, so the next pass does not order again at once.
#[derive(Debug, Default)]
pub struct Memory {
    states: BTreeMap<String, State>,
    unsaved: BTreeSet<String>,
    /// The network as the list says that was read last, with the stamp of its file.
    network: Option<(Stamp, Network)>,
    /// The certificate of each site and the removals of the network when they were last compared ([`cert_out::look`]).
    noted: BTreeMap<String, (Stamp, cert_out::Removals)>,
    /// For a site that a certificate of another one names: the two files as they were when they were last compared, and the day.
    compared: BTreeMap<String, (Stamp, Stamp, u64)>,
}

/// The network of this server.
#[derive(Clone, Debug)]
struct Network {
    list: ServerList,
    /// How many servers were ever taken out of it.
    removals: cert_out::Removals,
    /// The name of this server in it.
    own: String,
}

/// The date and the length of a file; `None` for one that is not there.
type Stamp = Option<(SystemTime, u64)>;

/// Whether the folder of the certificate of a site takes a file of the size of a bundle: one is written, out to the disk, and taken away.
fn room_for_bundle(site: &Store, limits: &Limits) -> Result<(), Failure> {
    perm::make_private_dir(&site.tls_dir())?;
    let probe = site.tls_dir().join("room");
    let written = perm::write_file(&probe, &vec![b'\n'; certs::bundle_cap(limits).min(ROOM_BYTES)], 0o600, true);
    let _ = std::fs::remove_file(probe);
    written
}

/// The bytes of the file of [`room_for_bundle`]: more than the chains of the authorities that give certificates over ACME.
const ROOM_BYTES: usize = 32 * 1024;

fn stamp_of(path: &Path) -> Stamp {
    std::fs::metadata(path).ok().and_then(|meta| Some((meta.modified().ok()?, meta.len())))
}

/// What a pass needs.
pub struct Renewer<'a> {
    pub proxy: &'a Store,
    pub limits: &'a Limits,
    pub connect: Connect<'a>,
    /// Waits that many seconds (the client's polls); a test counts them.
    pub sleep: &'a (dyn Fn(u64) + Sync),
}

impl Renewer<'_> {
    /// One pass over the sites that have an `acme.txt`, with no memory of the passes before it (a test, or a caller that runs one pass).
    /// A line for the log for each try and each window that was asked for.
    pub fn pass(&self, now: u64, rng: &mut dyn Rng, log: &mut dyn FnMut(&str)) {
        self.pass_with(&|| now, rng, &mut Memory::default(), log);
    }

    /// One pass over the sites that have an `acme.txt`; `memory` is what the passes before it left. The copies from a network before show the certificate that they
    /// have and get no new one: the account that they ordered with ended when the server left that network. The clock is read for each site: an
    /// order over DNS waits for minutes, and a hold or a request that came in that time is not one of the future.
    pub fn pass_with(&self, clock: &dyn Fn() -> u64, rng: &mut dyn Rng, memory: &mut Memory, log: &mut dyn FnMut(&str)) {
        acme_dns::forget_removed(self.proxy, false).iter().for_each(|line| log(line));
        let hosts = self.proxy.site_names();
        let network = self.network(memory, log);
        for host in &hosts {
            let Ok(site) = self.proxy.site(host) else { continue };
            let is_shared = network.as_ref().filter(|network| matches!(crate::netsite::held_in(self.proxy, &network.list, host), Ok(Some(text)) if !text.gone));
            if let Some(network) = is_shared {
                self.keys(host, &site, network, clock(), memory, log);
            }
            if site.acme_file().is_file() {
                let out = is_shared.and_then(|network| {
                    // Each read of a certificate proves its key, which takes time. So it is read only when the note has one that is out.
                    cert_out::shown_out(&site)?;
                    let in_use = acme_site::leaf_of_site(&site, host, self.limits, clock())?;
                    cert_out::order_due(&site, host, &network.list, &network.own, hosts.len(), &in_use)
                });
                self.site(host, &site, out, clock(), rng, memory, log);
                self.share(host, &site, clock(), memory, log);
            }
        }
    }

    /// The network of this server. Its list is read again when the file is another one, because the signature takes time.
    fn network(&self, memory: &mut Memory, log: &mut dyn FnMut(&str)) -> Option<Network> {
        // drop: a folder that cannot be read, or two lists in it, is said by the part that talks with the other servers
        let stamp = serverlist::file_of_mine(self.proxy).ok()?.as_deref().map(stamp_of)?;
        if let Some((_, network)) = memory.network.as_ref().filter(|(seen, _)| *seen == stamp) {
            return Some(network.clone());
        }
        let read = serverlist::mine_with_removals(self.proxy).and_then(|mine| {
            let Some((list, count)) = mine else { return Ok(None) };
            let removals = cert_out::Removals { origin: list.origin, count };
            let id = crate::control::proxy_fingerprint(self.proxy)?;
            Ok(list.member(&id).map(|member| member.name.clone()).map(|own| Network { list, removals, own }))
        });
        match read {
            Ok(network) => {
                memory.network = network.clone().map(|network| (stamp, network));
                network
            }
            Err(failure) => {
                // What was read last still holds, and without any nothing is known to be out.
                if memory.network.is_none() && memory.unsaved.insert("the server list".to_string()) {
                    log(&format!("whether a server was taken out of the network is not known: {}", failure.message));
                }
                memory.network.as_ref().map(|(_, network)| network.clone())
            }
        }
    }

    /// Notes the certificate of `host`, and has the ones taken back whose keys a server has that went.
    fn keys(&self, host: &str, site: &Store, network: &Network, now: u64, memory: &mut Memory, log: &mut dyn FnMut(&str)) {
        let seen = (stamp_of(&site.bundle_file()), network.removals);
        if memory.noted.get(host) != Some(&seen) || cert_out::has_work(site, now) {
            match cert_out::look(site, host, network.removals, self.limits, now) {
                Ok(lines) => {
                    lines.iter().for_each(|line| log(line));
                    memory.noted.insert(host.to_string(), seen);
                }
                Err(failure) => log(&format!("{host}: whose keys are out is not written down: {}", failure.message)),
            }
        }
        match cert_out::revoke_due(site, host, self.limits, self.connect, self.sleep, now) {
            Ok(lines) => lines.iter().for_each(|line| log(line)),
            Err(failure) => log(&format!("{host}: which certificates were taken back is not written down: {}", failure.message)),
        }
    }

    /// Puts the certificate of `host` on the other sites of this proxy that it names, when they have none of their own that serves or had
    /// this one before.
    fn share(&self, host: &str, site: &Store, now: u64, memory: &mut Memory, log: &mut dyn FnMut(&str)) {
        let Ok(settings) = Settings::load(site) else { return };
        let source = stamp_of(&site.bundle_file());
        if settings.names.is_empty() || source.is_none() {
            return;
        }
        let proxy = site.proxy();
        for other in proxy.site_names().into_iter().filter(|other| other != host && tls::names_host(&settings.names, other)) {
            let Ok(target) = proxy.site(&other) else { continue };
            let seen = (source, stamp_of(&target.bundle_file()), now / acme_site::DAY);
            if target.acme_file().is_file() || memory.compared.get(&other) == Some(&seen) {
                continue;
            }
            let had_it = Origin::of(&target, self.limits).is_some_and(|origin| origin.host == host);
            if had_it || acme_site::held_of_site(&target, &other, self.limits, now).is_none() {
                match self.give(host, site, &other, &target, now) {
                    Ok(true) => log(&format!("{other}: takes the certificate of {host}, which names it")),
                    Ok(false) => {}
                    Err(failure) => log(&format!("{other}: the certificate of {host} was not put in place: {}", failure.message)),
                }
            }
            memory.compared.insert(other, (source, stamp_of(&target.bundle_file()), seen.2));
        }
    }

    /// Copies the bundle of `host` into the folder of the site `other`; false when it is there already. The origin is written first, with the
    /// bundle that is there now and the new one, so that a copy that is cut off is made again.
    fn give(&self, host: &str, site: &Store, other: &str, target: &Store, now: u64) -> Result<bool, Failure> {
        let cap = certs::bundle_cap(self.limits) as u64;
        let bundle = perm::read_capped(&site.bundle_file(), cap)?;
        let have = perm::read_capped(&target.bundle_file(), cap).ok();
        if have.as_ref() == Some(&bundle) {
            return Ok(false);
        }
        // A file that was made by hand and waits here for the first certificate of the authority is for this site only.
        if certs::check(&bundle, self.limits, Policy::Hybrid, now, Some(other))?.facts.self_issued {
            return Ok(false);
        }
        perm::make_private_dir(&target.tls_dir())?;
        let bundles = std::iter::once(&bundle).chain(&have).map(|bundle| sha256(bundle)).collect();
        perm::write_file(&Origin::file(target), Origin { host: host.to_string(), bundles }.to_text().as_bytes(), 0o600, true)?;
        perm::write_file(&target.bundle_file(), &bundle, 0o600, true)?;
        Ok(true)
    }

    /// The state of the site as the file and the memory give it, one pass over it, and the state kept again: written to the file (the
    /// refusal of the disk is said once for the host, not at each pass) and held in `memory` for the next pass.
    #[allow(clippy::too_many_arguments)]
    fn site(&self, host: &str, site: &Store, out: Option<u64>, now: u64, rng: &mut dyn Rng, memory: &mut Memory, log: &mut dyn FnMut(&str)) {
        if held_back(site, now) {
            return;
        }
        // The memory is what the passes of this run know. It stands in for a file that cannot be written (the waits are not lost) and for a
        // file that is damaged; a file that was written is the state.
        let file = State::read(site);
        let lost_save = memory.unsaved.contains(host);
        let on_disk = file.clone().ok().flatten().unwrap_or_else(State::never);
        let mut state = match (&file, memory.states.get(host)) {
            (Ok(Some(_)) | Ok(None), Some(kept)) if lost_save => kept.clone(),
            (Err(_), Some(kept)) => kept.clone(),
            (Err(why), None) => {
                log(&format!("{host}: {why}: it is written again, and the next try waits as after a failed one"));
                State::unreadable(now, why)
            }
            _ => on_disk.clone(),
        };
        let damaged = file.is_err();
        self.step(host, site, &mut state, out, now, rng, log);
        // The site was removed, or taken off ACME, while this pass waited for the authority: nothing is written that would bring it back.
        if !site.acme_file().is_file() {
            memory.states.remove(host);
            memory.unsaved.remove(host);
            return;
        }
        if state != on_disk || damaged {
            match state.save(site) {
                Ok(()) => {
                    memory.unsaved.remove(host);
                }
                Err(failure) => {
                    if memory.unsaved.insert(host.to_string()) {
                        log(&format!("{host}: the state of this site cannot be written ({}): the waits are kept in memory while this proxy runs", failure.message));
                    }
                }
            }
        }
        memory.states.insert(host.to_string(), state);
    }

    /// `out`: when this server orders because the key of the certificate is out ([`cert_out::order_due`]).
    #[allow(clippy::too_many_arguments)]
    fn step(&self, host: &str, site: &Store, state: &mut State, out: Option<u64>, now: u64, rng: &mut dyn Rng, log: &mut dyn FnMut(&str)) {
        // Before the settings are read: when they change from here on, the order is not for the new ones.
        let made_for = Request::settings(site);
        let asked = site.acme_now_file().is_file();
        let open = !asked && Request::open_file(site).is_file();
        let settings = match Settings::load(site) {
            Ok(settings) => settings,
            Err(failure) => {
                if !(matches!(state.outcome, acme_site::Outcome::Failed) && state.next > now) {
                    state.failed(now, &failure.message);
                    log(&format!("{host}: the ACME settings are not usable: {}", failure.message));
                }
                return;
            }
        };
        let seed = acme_site::seed_of(site, host);
        let held = acme_site::held_from_authority(acme_site::held_of_site(site, host, self.limits, now));
        let takes = acme_site::orderer_of_site(site).is_some();
        let mut decision = if open { acme_site::decide_open(now, state) } else { acme_site::decide_taking(&seed, now, held.as_ref(), state, self.limits, asked, takes) };
        // The window the authority suggests for this certificate: asked again when its time has come, and only when the person gave no
        // renew-days (that setting is the person's own word on the matter).
        if matches!(decision, Decision::Wait(_)) && self.limits.renew_days == 0 && state.window_next <= now && !takes && !open {
            if let Some(held) = &held {
                self.window(host, site, held, state, now, log);
                decision = acme_site::decide_taking(&seed, now, Some(held), state, self.limits, asked, takes);
            }
        }
        // After a try that failed the waits count here too, and a server without the key of the account cannot order.
        let waits = matches!(state.outcome, acme_site::Outcome::Failed | acme_site::Outcome::Limit) && state.next > now;
        if matches!(decision, Decision::Wait(_)) && out.is_some_and(|due| due <= now) && !waits && acme_site::account_key_of_site(site).is_ok() {
            decision = Decision::Order(acme_site::Why::KeyIsOut);
        }
        let Decision::Order(why) = decision else { return };
        if asked || open {
            if let Err(failure) = if asked { Request::take(site) } else { Request::can_end(site) } {
                // Not the wait of a person's request but of a failure: a folder that cannot be written would make it a new one at every pass.
                if !(state.outcome == acme_site::Outcome::Failed && state.next > now) {
                    state.failed(now, &failure.message);
                    log(&format!("{host}: the authority was not asked, because the request cannot be kept: {}", failure.message));
                }
                return;
            }
        }
        log(&format!("{host}: asking {} for a certificate: {}", acme::host_name(&settings.directory), why.words()));
        if self.order(host, site, &settings, state, now, rng, log) {
            Request::fulfilled(site, &made_for);
        }
    }

    /// Asks the authority for the window of the certificate in use and keeps the answer in the state.
    fn window(&self, host: &str, site: &Store, held: &Held, state: &mut State, now: u64, log: &mut dyn FnMut(&str)) {
        let again = now + acme::RECHECK_MAX;
        let (Some(id), Ok(settings)) = (held.id(), Settings::load(site)) else {
            state.windowed(0, 0, again);
            return;
        };
        let (Ok(account), Ok(transport)) = (acme_site::account_key_of_site(site), (self.connect)(&settings.directory, now)) else {
            state.windowed(0, 0, again);
            return;
        };
        let Ok(mut client) = Client::new(&*transport, &account, settings.to_client(0), self.sleep) else { return };
        match client.renewal_window(&id) {
            Ok(Some(window)) => {
                if state.window_start != window.start || state.window_end != window.end {
                    log(&format!("{host}: the authority suggests renewing between {} and {}", crate::der::utc_text(window.start), crate::der::utc_text(window.end)));
                }
                state.windowed(window.start, window.end, now + window.recheck);
            }
            Ok(None) => state.windowed(0, 0, again),
            Err(failure) => {
                state.windowed(0, 0, now + acme::RECHECK_MIN);
                log(&format!("{host}: the renewal information could not be read: {}", failure.message));
            }
        }
    }

    /// One order. Whether the certificate is in place.
    #[allow(clippy::too_many_arguments)]
    fn order(&self, host: &str, site: &Store, settings: &Settings, state: &mut State, now: u64, rng: &mut dyn Rng, log: &mut dyn FnMut(&str)) -> bool {
        let fail = |state: &mut State, said: &str, log: &mut dyn FnMut(&str)| {
            state.failed(now, said);
            state.apart(&acme_site::seed_of(site, host));
            log(&format!("{host}: no certificate: {said} (try {} since {}; next {})", state.failures, crate::der::utc_text(state.since), crate::der::utc_text(state.next)));
            false
        };
        let account = match acme_site::account_key_of_site(site) {
            Ok(account) => account,
            Err(failure) => return fail(state, &format!("{}. Run azproxy cert {host} --acme from the computer that manages this proxy.", failure.message.trim_end_matches('.')), log),
        };
        // A certificate that cannot be written is lost with its key, and the authority gives five in a week.
        if let Err(failure) = room_for_bundle(site, self.limits) {
            return fail(state, &format!("the authority was not asked, because a certificate could not be kept: {}", failure.message), log);
        }
        let transport = match (self.connect)(&settings.directory, now) {
            Ok(transport) => transport,
            Err(why) => return fail(state, &format!("the connection to the authority cannot be made: {why}"), log),
        };
        let key = match Es256Key::generate(rng) {
            Ok(key) => key,
            Err(_) => return fail(state, "the random source of this computer did not answer", log),
        };
        // What writes the record of the proof over DNS, and its own connection.
        let dns = match settings.way {
            Way::Http => None,
            Way::Dns => match acme_dns::Config::load(site) {
                Ok(config) => Some(config),
                Err(failure) => return fail(state, &format!("{} Give the token again: azproxy cert {host} --acme --dns-01 cloudflare --token - (from the computer that manages this proxy).", failure.message), log),
            },
        };
        let api = match dns.as_ref().and_then(acme_dns::Config::api).map(|api| (self.connect)(api, now)).transpose() {
            Ok(api) => api,
            Err(why) => return fail(state, &format!("the connection to the DNS host cannot be made: {why}"), log),
        };
        let mut hook = match dns.as_ref().map(|dns| dns.hook_over(api.as_deref(), now)).transpose() {
            Ok(hook) => hook,
            Err(failure) => return fail(state, &failure.message, log),
        };
        let names = match acme::names_of(host, &settings.names) {
            Ok(names) => names,
            Err(failure) => return fail(state, &failure.message, log),
        };
        let mut client = match Client::new(&*transport, &account, settings.to_client(dns.as_ref().map_or(0, |dns| dns.wait)), self.sleep) {
            Ok(client) => client,
            Err(failure) => return fail(state, &failure.message, log),
        };
        let mut progress = Vec::new();
        let proof = match hook.as_mut() {
            Some(hook) => Proof::Dns01(&mut **hook),
            None => Proof::Http01,
        };
        let issued = client.issue(&names, &key, proof, &mut progress);
        // The one thing of the progress that a person has to know afterwards: a record that is still in the zone.
        for line in String::from_utf8_lossy(&progress).lines().filter_map(|line| line.strip_prefix("azproxy: ")) {
            log(&format!("{host}: {line}"));
        }
        match issued {
            Ok(_) if !site.acme_file().is_file() => {
                log(&format!("{host}: the site was removed or taken off ACME while the authority was asked: its certificate is not put in place"));
                false
            }
            Ok(chain) => {
                let bundle = certs::join_bundle(&chain, acme::key_pem(&key).as_bytes());
                let put = certs::check(&bundle, self.limits, Policy::Hybrid, now, Some(host)).and_then(|loaded| {
                    perm::make_private_dir(&site.tls_dir())?;
                    perm::write_file(&site.bundle_file(), &bundle, 0o600, true)?;
                    Ok(loaded)
                });
                match put {
                    Ok(loaded) => {
                        state.succeeded(now);
                        log(&format!("{host}: certificate issued: {} days, put in place as {}", loaded.days_left(now), site.bundle_file().display()));
                        true
                    }
                    Err(failure) => fail(state, &format!("the certificate of the authority was not taken: {}", failure.message), log),
                }
            }
            Err(failure) if failure.code == "acme-rate-limited" => {
                state.limited(now, client.retry_after(), &failure.message);
                log(&format!("{host}: the authority's limit: {} (next try {})", failure.message, crate::der::utc_text(state.next)));
                false
            }
            Err(failure) => fail(state, &failure.message, log),
        }
    }

    /// Passes until `stop` is set, [`PASS_SECONDS`] apart.
    pub fn run(&self, clock: &Clock, stop: &AtomicBool, log: &mut dyn FnMut(&str)) {
        let mut rng = azul_crypto::rng::OsRng;
        let mut memory = Memory::default();
        while !stop.load(Ordering::SeqCst) {
            self.pass_with(&|| clock(), &mut rng, &mut memory, log);
            for _ in 0..PASS_SECONDS * 10 {
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

#[cfg(test)]
#[path = "acme_serve_test.rs"]
mod tests;

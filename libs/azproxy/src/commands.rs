//! The commands that run on the server itself: `keygen`, `print-unit`, `probe` and `status`. Each writes its
//! result as lines on `out`; the ones the installer reads end in `AZ-STATE=` or have a `NAME=value` line,
//! the same shape as the scripts of the Workspace app.

use std::{
    io::{Read, Write},
    net::{TcpStream, ToSocketAddrs},
    path::Path,
    time::Duration,
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::{text::hex, BridgeKey, Suite};
use azul_crypto::rng::OsRng;

use crate::{
    certs::{CertStatus, State as CertState},
    config::Config,
    limits::Limits,
    place::Source,
    runner_says::RunnerMemory,
    status::{Status, State},
    store::Store,
    unit,
};

fn say(out: &mut dyn Write, line: &str) -> Result<(), Failure> {
    writeln!(out, "{line}").map_err(|error| Failure::io("the output", &error))
}

/// Makes the two keys of the proxy that are not there yet, and prints their public halves: the one that names it, and the id of the one for its links to the
/// other servers.
///
/// # Errors
///
/// A failure when the folder cannot be made (74), the random source fails (1), or the key file that is
/// there is not one (78).
pub fn keygen(root: &Path, out: &mut dyn Write) -> Result<(), Failure> {
    let store = Store::new(root);
    perm::make_private_dir(root)?;
    let is_new = !store.bridge_key_file().is_file() || !store.link_key_file().is_file();
    let key = if store.bridge_key_file().is_file() {
        store.bridge_key()?
    } else {
        let key = BridgeKey::generate(Suite::DEFAULT, &mut OsRng).map_err(|error| Failure::new(exit::FAILED, "entropy", error.detail))?;
        perm::write_file(&store.bridge_key_file(), key.to_text().as_bytes(), 0o600, false)?;
        key
    };
    let public = key.announced_public().map_err(|error| Failure::config("bridge-key", error.detail))?;
    say(out, &format!("BRIDGE_PUBLIC={}", hex(&public)))?;
    say(out, &format!("LINK_ID={}", azlin_mesh::Id::of(&store.link_key()?.verify_keys())))?;
    say(out, &format!("AZ-STATE={}", if is_new { "changed" } else { "unchanged" }))
}

/// Prints the unit of the instance `instance` of a proxy that keeps its state in `root`.
///
/// # Errors
///
/// A usage failure (64) for a root that does not belong in a unit.
pub fn print_unit(root: &str, instance: &unit::Instance, out: &mut dyn Write) -> Result<(), Failure> {
    let text = unit::unit_text(root, instance)?;
    out.write_all(text.as_bytes()).map_err(|error| Failure::io("the output", &error))
}

/// Asks the server on `host:port` for `path` and prints `AZ-HTTP=<status>` and `AZ-BYTES=<length of the page>`.
///
/// # Errors
///
/// A failure (75) when nothing answers there or the answer is not HTTP.
pub fn probe(host: &str, port: u16, path: &str, out: &mut dyn Write) -> Result<(), Failure> {
    probe_site(host, port, path, None, 5, out)
}

/// The longest wait of [`probe_site`], in seconds.
pub const PROBE_WAIT_MAX: u64 = 120;

/// [`probe`] for one site of the server: the request names `site` as its host, and the answer may take `wait` seconds (an app
/// that starts with the first request needs more than a page).
///
/// # Errors
///
/// As [`probe`], and a usage failure (64) for a site that is no host name.
pub fn probe_site(host: &str, port: u16, path: &str, site: Option<&str>, wait: u64, out: &mut dyn Write) -> Result<(), Failure> {
    let (mut stream, code, head) = asked(host, port, path, site, None, wait)?;
    say(out, &format!("AZ-HTTP={code}"))?;
    let page = head.windows(4).position(|four| four == b"\r\n\r\n").map_or(0, |at| head.len() - at - 4) as u64;
    // a page that breaks off in the middle is as long as what came
    let rest = std::io::copy(&mut (&mut stream).take(PAGE_MOST), &mut std::io::sink()).unwrap_or(0);
    say(out, &format!("AZ-BYTES={}", page + rest))
}

/// The most that [`probe_site`] reads of a page.
const PAGE_MOST: u64 = 16 << 20;
/// How often [`probe_gap`] asks.
const GAP_EVERY: Duration = Duration::from_millis(200);
/// After the restart: so many good answers in a row end it, or so much time.
const GAP_GOOD: u32 = 10;
const GAP_AFTER: Duration = Duration::from_secs(60);
/// It ends whatever happens after this time.
const GAP_MOST: Duration = Duration::from_secs(300);

/// What the visitors of `site` see of a restart: asks for its first page five times a second until `until` is a file and ten answers in a row were good.
/// Prints `AZ-GAP=<asked> <failed> <longest time without a good answer, in ms>`. An error of the server (500 and up) is a failed one.
///
/// # Errors
///
/// A usage failure (64) for a site that is no host name.
pub fn probe_gap(host: &str, port: u16, site: &str, until: &Path, out: &mut dyn Write) -> Result<(), Failure> {
    let good = || match answer_at(host, port, "/", Some(site), 5) {
        Ok((code, _)) => Ok(code < 500),
        Err(failure) if failure.exit == exit::USAGE => Err(failure),
        Err(_) => Ok(false),
    };
    let gap = gap_of(&mut || good(), &|| until.exists(), &mut std::thread::sleep, &mut std::time::Instant::now)?;
    say(out, &format!("AZ-GAP={} {} {}", gap.asked, gap.failed, gap.longest.as_millis()))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Gap {
    asked: u32,
    failed: u32,
    longest: Duration,
}

/// [`probe_gap`] with the question, the sign, the pause and the clock handed in.
fn gap_of(good: &mut dyn FnMut() -> Result<bool, Failure>, restarted: &dyn Fn() -> bool, pause: &mut dyn FnMut(Duration), now: &mut dyn FnMut() -> std::time::Instant) -> Result<Gap, Failure> {
    let mut gap = Gap::default();
    let began = now();
    let (mut row, mut silent, mut signed) = (0, None, None);
    loop {
        // read before the question: only answers from after the restart count for the end
        let is_restarted = restarted();
        let at = now();
        if is_restarted && signed.is_none() {
            (signed, row) = (Some(at), 0);
        }
        gap.asked += 1;
        if good()? {
            row += 1;
            if let Some(since) = silent.take() {
                gap.longest = gap.longest.max(now().duration_since(since));
            }
        } else {
            row = 0;
            gap.failed += 1;
            silent.get_or_insert(at);
        }
        let time = now();
        let is_over = signed.is_some_and(|since| row >= GAP_GOOD || time.duration_since(since) >= GAP_AFTER) || time.duration_since(began) >= GAP_MOST;
        if is_over {
            if let Some(since) = silent {
                gap.longest = gap.longest.max(time.duration_since(since));
            }
            return Ok(gap);
        }
        pause(GAP_EVERY);
    }
}

/// Asks as [`probe_site`] does: the status of the answer, and the first bytes of it.
///
/// # Errors
///
/// As [`probe_site`].
pub fn answer_at(host: &str, port: u16, path: &str, site: Option<&str>, wait: u64) -> Result<(u16, String), Failure> {
    asked(host, port, path, site, None, wait).map(|(_, code, head)| (code, String::from_utf8_lossy(&head).into_owned()))
}

/// A page of `site` from the server on `host:port`, as a browser with this cookie gets it: the status, and at most `most` bytes.
///
/// # Errors
///
/// As [`probe_site`]; a usage failure (64) for a cookie with a control character.
pub fn page_at(host: &str, port: u16, path: &str, site: &str, cookie: Option<&str>, wait: u64, most: u64) -> Result<(u16, Vec<u8>), Failure> {
    if cookie.is_some_and(|cookie| cookie.bytes().any(|b| b.is_ascii_control())) {
        return Err(Failure::usage("a cookie holds no control character"));
    }
    let (stream, code, head) = asked(host, port, path, Some(site), cookie, wait)?;
    let mut page = head.windows(4).position(|four| four == b"\r\n\r\n").map_or_else(Vec::new, |at| head[at + 4..].to_vec());
    stream.take(most).read_to_end(&mut page).map_err(|error| Failure::new(exit::TRY_LATER, "no-answer", format!("the page {path} broke off: {error}")))?;
    Ok((code, page))
}

/// The connection behind its first bytes, the status, and these bytes.
fn asked(host: &str, port: u16, path: &str, site: Option<&str>, cookie: Option<&str>, wait: u64) -> Result<(TcpStream, u16, Vec<u8>), Failure> {
    if site.is_some_and(|name| !crate::store::valid_site_name(name)) {
        return Err(Failure::usage("probe: --site is a host name in lower case letters, digits, - and ."));
    }
    if !path.starts_with('/') || path.bytes().any(|b| b <= b' ' || b == 0x7f) {
        return Err(Failure::usage("probe: the path starts with / and holds no space or control character"));
    }
    let nothing = |why: String| Failure::new(exit::TRY_LATER, "no-answer", format!("nothing answers on {host}:{port}: {why}"));
    let addr = (host, port).to_socket_addrs().map_err(|error| nothing(error.to_string()))?.next().ok_or_else(|| nothing("no address".to_string()))?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(|error| nothing(error.to_string()))?;
    stream.set_read_timeout(Some(Duration::from_secs(wait.clamp(1, PROBE_WAIT_MAX)))).and_then(|()| stream.set_write_timeout(Some(Duration::from_secs(5)))).map_err(|error| nothing(error.to_string()))?;
    stream.write_all(format!("GET {path} HTTP/1.0\r\nHost: {}\r\n{}\r\n", site.unwrap_or("probe"), cookie.map_or_else(String::new, |cookie| format!("Cookie: {cookie}\r\n"))).as_bytes()).map_err(|error| nothing(error.to_string()))?;
    let mut head = Vec::new();
    (&stream).take(4096).read_to_end(&mut head).map_err(|error| nothing(error.to_string()))?;
    let text = String::from_utf8_lossy(&head);
    let code = text.lines().next().and_then(|line| line.strip_prefix("HTTP/1.").and_then(|rest| rest.get(2..5))).and_then(|code| code.parse::<u16>().ok()).ok_or_else(|| nothing("the answer is not HTTP".to_string()))?;
    Ok((stream, code, head))
}

/// Shakes hands with the HTTPS listener on `host:port` for `site`, as a visitor does, and prints `AZ-TLS=trusted` (a certificate that
/// browsers trust), `AZ-TLS=shown` (any other one) or `AZ-TLS=none`. Nothing is asked after the handshake.
///
/// # Errors
///
/// A usage failure (64) for a site that is no host name; a failure (75) when nothing answers there.
pub fn probe_tls(host: &str, port: u16, site: &str, wait: u64, out: &mut dyn Write) -> Result<(), Failure> {
    if !crate::store::valid_site_name(site) {
        return Err(Failure::usage("probe: --site is a host name in lower case letters, digits, - and ."));
    }
    let nothing = |why: String| Failure::new(exit::TRY_LATER, "no-answer", format!("nothing answers on {host}:{port}: {why}"));
    let address = (host, port).to_socket_addrs().map_err(|error| nothing(error.to_string()))?.next().ok_or_else(|| nothing("no address".to_string()))?;
    let shown = crate::certlook::shown(site, address, crate::certlook::browser_roots(), Duration::from_secs(wait.clamp(1, PROBE_WAIT_MAX)))?;
    say(out, &format!("AZ-TLS={}", shown.map_or("none", |shown| if shown.trusted { "trusted" } else { "shown" })))
}

/// The time since `then` in words.
#[must_use]
pub fn ago(now: u64, then: u64) -> String {
    let seconds = now.saturating_sub(then);
    match seconds {
        0..=59 => format!("{seconds} s ago"),
        60..=3599 => format!("{} min ago", seconds / 60),
        3600..=86_399 => format!("{} h ago", seconds / 3600),
        _ => format!("{} d ago", seconds / 86_400),
    }
}

/// The lines about the certificate of a site (when HTTPS is on): the one in use and the days it has left, the handshakes
/// by kind.
fn certificate_lines(store: &Store, config: &Config, limits: &Limits, now: u64, out: &mut dyn Write) -> Result<(), Failure> {
    if config.https.is_none() {
        return Ok(());
    }
    match CertStatus::load(store)? {
        None => say(out, "certificate   not looked at yet: the proxy has not run since HTTPS was turned on"),
        Some(cert) => {
            let names = match cert.names.as_slice() {
                [] => "no host".to_string(),
                [one] => one.clone(),
                [first, rest @ ..] => format!("{first} and {} more", rest.len()),
            };
            let sha = cert.sha256.map_or_else(String::new, |sha| format!(", sha256 {}", &hex(&sha)[..16]));
            let line = match cert.state {
                CertState::None => "none yet: put one in place with azproxy cert".to_string(),
                CertState::SelfSigned => format!("self-signed: made by this server until a certificate is in place, {names}{sha}"),
                CertState::Serving => format!("serving, {} days left (until {}), {names}{sha}", cert.days_left(now), crate::http::http_date(cert.not_after)),
                CertState::Kept => format!("kept: the file holds one that was not taken, the old one serves, {} days left, {names}{sha}", cert.days_left(now)),
            };
            say(out, &format!("certificate   {line}"))?;
            // A site that is kept by ACME says how its renewal stands as of now, not as of the last look at the file.
            let held = crate::acme_site::held_of_site(store, store.site_name().as_deref().unwrap_or(""), limits, now);
            match crate::acme_site::note_of_site(store, limits, now, held.as_ref()) {
                Some(note) => say(out, &format!("cert note     {note}"))?,
                None if !cert.note.is_empty() => say(out, &format!("cert note     {}", cert.note))?,
                None => {}
            }
            let classical = if cert.classical > 0 { ". A client that knows no post-quantum group gets a classical one" } else { "" };
            say(out, &format!("handshakes    {} with a hybrid post-quantum key exchange, {} with a classical one, as of the last look {}{classical}", cert.hybrid, cert.classical, ago(now, cert.checked)))
        }
    }
}

/// The sentence about the controls of a packed app whose code is not in the browser. `None` for any other site, and for an app without one.
pub(crate) fn idle_sentence(site: &Store) -> Option<String> {
    let live = site.current().ok()??;
    let idle = crate::site::Site::load(&live).ok()?.meta?.web.idle_controls;
    match idle {
        0 => None,
        1 => Some("1 control does nothing in the browser yet".to_string()),
        _ => Some(format!("{idle} controls do nothing in the browser yet")),
    }
}

/// The lines about one site: what it follows, its certificate, what its last look found.
fn site_lines(store: &Store, config: &Config, limits: &Limits, host: &str, now: u64, pinned: bool, mem: Option<&crate::status::SiteMemory>, out: &mut dyn Write) -> Result<(), Failure> {
    say(out, &format!("site          {host}"))?;
    if pinned || mem.is_some() {
        let pin_word = if pinned { "yes" } else { "no" };
        if let Some(m) = mem {
            say(
                out,
                &format!(
                    "memory        pinned {pin_word}; index {}, bodies {}, app cache {}",
                    crate::sitelist::bytes_text(m.index_bytes),
                    crate::sitelist::bytes_text(m.body_bytes),
                    crate::sitelist::bytes_text(m.app_cache_bytes)
                ),
            )?;
        } else {
            say(out, &format!("memory        pinned {pin_word}"))?;
        }
    }
    if let Some(report) = crate::traffic::Report::load(store) {
        let day = report.total();
        say(out, &format!("visitors      {} requests in 24 hours, {} failed, half of them in {} ms, 95 of 100 in {} ms", day.requests, day.errors, day.speed_us(50).div_ceil(1_000), day.speed_us(95).div_ceil(1_000)))?;
        say(out, &format!("limits        {} requests refused in the last hour", report.limited_in_an_hour(now)))?;
    }
    // Ten lines are enough here: the list of the site as JSON has the rest.
    for (at, line) in crate::asked::load(&store.asked_file()).iter().flat_map(crate::asked::lines).take(10).enumerate() {
        say(out, &format!("{}{line}", if at == 0 { "asked most    " } else { "              " }))?;
    }
    if let Some(back) = crate::plan::Plan::load(store).ok().and_then(|plan| crate::autoback::Back::load(store, &plan)) {
        say(out, &format!("taken back    {}, {}", back.sentence(), ago(now, back.at)))?;
    }
    certificate_lines(store, config, limits, now, out)?;
    if config.https.is_some() {
        let line = match crate::http2::said(store) {
            crate::http2::Said::On => "on".to_string(),
            crate::http2::Said::Off => format!("off for this site (azproxy http2 on {host} turns it on)"),
            crate::http2::Said::OffForServer => "off for every site of this server (azproxy http2 on turns it on)".to_string(),
        };
        say(out, &format!("http/2        {line}"))?;
    }
    match store.place() {
        Ok(place) => {
            match &place.source {
                Source::Url(link) => say(out, &format!("follows       {} (a public link, asked every {} seconds)", link.endpoint(), config.poll_seconds))?,
                Source::Link(_) => say(out, &format!("connected to  {} on a drive link", place.object))?,
                Source::Folder(_) => say(out, &format!("connected to  {} on a folder", place.object))?,
            }
            if let Some(publisher) = place.publisher {
                say(out, &format!("publisher     {} (from the place file)", hex(&publisher)))?;
            }
        }
        Err(failure) if failure.code == "not-connected" => say(out, &format!("connected to  nothing yet: run azproxy follow LINK --site {host}"))?,
        Err(failure) => say(out, &format!("connected to  the place file is damaged: {}", failure.message))?,
    }
    if let Some(publisher) = crate::status::load_publisher(store)? {
        say(out, &format!("publisher     {} (from the first version)", hex(&publisher)))?;
    }
    match crate::plan::Plan::load(store) {
        Ok(plan) if plan != crate::plan::Plan::default() => {
            for line in plan.describe(store, now) {
                say(out, &line)?;
            }
        }
        Ok(_) => {}
        Err(failure) => say(out, &format!("plan          the plan file is damaged and is not applied: {}", failure.message))?,
    }
    match Status::load(store)? {
        Some(status) => {
            let root = status.root.map_or_else(|| "-".to_string(), |root| hex(&root));
            let state = match status.state {
                State::Serving => "serving",
                State::Waiting => "waiting",
                State::Refused => "refused",
                State::Down => "down",
                State::Expired => "expired",
            };
            say(out, &format!("state         {state}, version {}, looked {}", status.version, ago(now, status.checked)))?;
            say(out, &format!("root          {root}"))?;
            if !status.note.is_empty() {
                say(out, &format!("note          {}", status.note))?;
            }
        }
        None => say(out, "state         no look yet")?,
    }
    if let Some(sentence) = idle_sentence(store) {
        say(out, &format!("controls      {sentence}"))?;
    }
    if let Some(line) = crate::app_database::status_line(store) {
        say(out, &format!("database      {line}"))?;
    }
    let services = crate::service_state::Services::load(store, now);
    for (name, state) in [("app  ", &services.app), ("relay", &services.relay)] {
        if let Some(state) = state {
            let version = if state.version > 0 { format!(", version {}", state.version) } else { String::new() };
            let note = if state.note.is_empty() { String::new() } else { format!(": {}", state.said()) };
            say(out, &format!("{name}         {}{version}, since {}{note}", state.word.text(), ago(now, state.since)))?;
        }
    }
    for job in &services.jobs {
        say(out, &format!("job           {}, since {}: {}", job.name, ago(now, job.since), job.sentence()))?;
    }
    for sentence in &services.site {
        say(out, &format!("problem       {sentence}"))?;
    }
    say(out, &format!("versions      {} on disk", store.versions().len()))
}

/// What this proxy is and what it does now: where it listens, how many sites it serves and the memory each has, then
/// one block for each site (or for `only`, when a site is named). It prints no secret: not the key, not the
/// credentials.
///
/// # Errors
///
/// A config failure (78) for a state file that is damaged, a usage failure (64) for a site that does not exist.
pub fn status(proxy: &Store, config: &Config, limits: &Limits, now: u64, only: Option<&str>, out: &mut dyn Write) -> Result<(), Failure> {
    say(out, &format!("azproxy {}", env!("CARGO_PKG_VERSION")))?;
    say(out, &format!("folder        {}", proxy.root().display()))?;
    say(out, &format!("listens on    {}:{} (plain HTTP, this computer only)", config.bind, config.port))?;
    if let Some(https) = &config.https {
        let redirect = https.redirect_port.map_or_else(String::new, |port| format!(", port {port} sends visitors to https"));
        say(out, &format!("https         {}:{}{redirect}; key exchange {}", https.bind, https.port, https.policy.word()))?;
    } else {
        say(out, "https         off: plain HTTP on this computer only (install --https-bind turns it on)")?;
    }
    say(out, &format!("network pages {}: {} (network-pages in the config file)", config.network_pages.word(), config.network_pages.sentence()))?;
    let names = proxy.site_names();
    say(out, &format!("sites         {} (at most {}, setting sites); memory for the pages {} MiB, {} KiB for each site at most (setting memory-mb)", names.len(), limits.sites, limits.memory_mb, limits.site_memory_bytes() / 1024))?;
    let pinned_list = crate::memory::PinnedList::load(proxy).unwrap_or_default();
    let live_mem = crate::status::MemoryStatus::load_fresh(proxy, now);
    say(
        out,
        &format!(
            "memory        surge headroom {} (setting surge-headroom-mb={}), pin budget {}, pinned sites {}",
            crate::sitelist::bytes_text(limits.effective_headroom_bytes()),
            limits.surge_headroom_mb,
            crate::sitelist::bytes_text(limits.pin_budget_bytes()),
            pinned_list.len()
        ),
    )?;
    if let Some(mem) = &live_mem {
        say(
            out,
            &format!(
                "memory live   pinned {}, unpinned {}, app cache {}, evictions {}",
                crate::sitelist::bytes_text(mem.pinned_used_bytes),
                crate::sitelist::bytes_text(mem.unpinned_used_bytes),
                crate::sitelist::bytes_text(mem.app_cache_used_bytes),
                mem.evictions
            ),
        )?;
    }
    say(out, &format!("disk          {}", crate::deploykey::room::describe(proxy, limits)))?;
    if let Some(walls) = crate::runner_says::Walls::ask(proxy.proxy_root()).line() {
        say(out, &format!("app walls     {walls}"))?;
    }
    if let Some(cap) = crate::runner_says::MemoryCap::ask(proxy.proxy_root()).line() {
        say(out, &format!("memory cap    {cap}"))?;
    }
    match crate::runner_says::memory_of_runner(proxy.proxy_root()) {
        RunnerMemory::Holds { held_mib, most_mib, more_processes } => {
            let more = match more_processes {
                0 => String::new(),
                1 => ", 1 more process at work for the requests of now".to_string(),
                many => format!(", {many} more processes at work for the requests of now"),
            };
            say(out, &format!("app memory    {held_mib} of {most_mib} MiB{more} (another share: azproxy install --runner --runner-memory PERCENT)"))?;
        }
        RunnerMemory::NoLimit => say(out, "app memory    no limit for all apps together: the app runner was not started by its service")?,
        RunnerMemory::NoAnswer => say(out, "app memory    not known: the app runner does not answer")?,
        RunnerMemory::NoRunner => {}
    }
    if let Some(count) = crate::status::Connections::load_fresh(proxy, now) {
        let busiest = count.addresses.first().map_or_else(String::new, |(address, held)| if limits.per_address_is_off() { format!("; the address with the most is {address} with {held} (no cap for one address: setting per-address)") } else { format!("; the address with the most is {address} with {held} (at most {} for one address, setting per-address)", limits.per_address) });
        say(out, &format!("connections   {} open now (at most {} for each listener, setting connections){busiest}", count.open, limits.connections))?;
    }
    if let Some(host) = only {
        if !names.iter().any(|name| name == host) {
            return Err(Failure::usage(format!("this proxy has no site {host}{}", if names.is_empty() { String::new() } else { format!(" (it has: {})", names.join(", ")) })));
        }
    } else if names.is_empty() {
        say(out, "site          none yet: run azproxy follow LINK --site HOST")?;
    }
    if only.is_none() {
        for line in crate::pull::describe(proxy, now) {
            say(out, &line)?;
        }
    }
    for host in names.iter().filter(|name| only.is_none_or(|only| only == name.as_str())) {
        let mem = live_mem.as_ref().and_then(|status| status.sites.iter().find(|site| site.host == *host));
        site_lines(&proxy.site(host)?, config, limits, host, now, pinned_list.contains(host), mem, out)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "commands_test.rs"]
mod tests;

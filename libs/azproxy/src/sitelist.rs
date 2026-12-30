//! `azproxy site list` and `azproxy site show HOST`: what each proxy has for each site, and whether the proxies of a network
//! agree.
//!
//! A proxy says it about its own state folder ([`collect`]): for each site the mode, the live version, the versions that are
//! kept and not live, the rollout, the preview grants, the size of the live version, and when it changed. The owner's computer
//! asks each proxy over ssh (it runs `azproxy site list --root ROOT --json` as the user of the proxy), puts the answers side by
//! side ([`Listing`]) and says in one line either "all 3 proxies agree" or which one differs and how. A proxy that cannot be
//! asked is a row with the reason, and the others are still listed.
//!
//! What is compared is what a visitor would see: the mode, the live version, the kept versions, the rollout and the number of
//! preview grants. The size and the time of the change are shown, not compared (two proxies decode the same file at different
//! seconds).

use serde_json::{json, Value};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::text::hex;

use crate::{
    certs::CertStatus,
    commands::ago,
    former::{self, Former},
    limits::Limits,
    memory::{measure_version_memory, PinnedList},
    plan::{Mode, Plan},
    serving::{self, Gives},
    site::{AppOf, Site},
    status::{MemoryStatus, SiteMemory},
    store::Store,
};

/// The problem of a site whose certificate status cannot be read. Its row has no certificate then, although the server may hold one.
pub const CERTIFICATE_UNREADABLE: &str = "the certificate status is damaged";

/// The number of days left at which a certificate is called near its end: one number for every command and screen.
pub const CERT_WARN_DAYS: u64 = 30;

/// The most steps of the ladder a rollout is offered in: 5, 25, 50, 100.
pub const ROLLOUT_STEPS: [u8; 4] = [5, 25, 50, 100];

/// A version of a site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionRef {
    pub version: u64,
    /// The root, 64 hexadecimal digits: the hash that names the content.
    pub root: String,
}

/// A rollout in force.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RolloutInfo {
    pub percent: u8,
    /// The number of the new version, `None` when it is not on this proxy yet.
    pub new_version: Option<u64>,
    pub new_root: String,
    pub old_version: Option<u64>,
    pub old_root: Option<String>,
}

/// The preview grants of a site.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PreviewInfo {
    /// How many grants the plan holds.
    pub count: usize,
    /// How many of them have not ended.
    pub open: usize,
    /// How many of those the running proxy has loaded, so that their links work. `None` from a proxy that does not say.
    pub loaded: Option<usize>,
    /// When the last one ends, seconds since 1970; 0 for none.
    pub last_end: u64,
    /// The grants that have not ended and name a version this proxy holds: the number of the version and the end. Empty from a
    /// proxy of an earlier version, which does not say.
    pub ends: Vec<(u64, u64)>,
}

/// The word of the state of a site on the self-signed pair of its server ([`crate::certs::State::SelfSigned`]).
const SELF_SIGNED: &str = crate::certs::State::SelfSigned.word();

/// What the last look at the certificate of a site found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CertificateInfo {
    /// `serving`, `none` (there is no certificate yet), `self-signed` (there is none yet and the pair that the server made answers) or
    /// `kept-old` (the file holds one that was not taken).
    pub state: String,
    /// Whole days until the certificate in use ends.
    pub days_left: u64,
    /// Whether it has ended already.
    pub ended: bool,
    /// For a site that is kept by ACME: a few words about the renewal, and whether it is failing. `None` for a site whose certificate a
    /// person puts in place.
    pub renewal: Option<String>,
    pub failing: bool,
    /// The host whose certificate this site has, when it is the one of another site of the server that names this one too.
    pub shares: Option<String>,
}

impl CertificateInfo {
    /// Whether the site waits for its certificate: there is none, or the self-signed pair of the server stands in for it.
    #[must_use]
    pub fn missing(&self) -> bool {
        self.state == "none" || self.state == SELF_SIGNED
    }

    /// The row of `site list --json`. A site on the self-signed pair of the server has the state `none` and the member `self_signed`: a program
    /// of an earlier version takes every other word for a certificate and would order none.
    fn to_json(&self) -> Value {
        let own = self.state == SELF_SIGNED;
        json!({ "state": if own { "none" } else { self.state.as_str() }, "self_signed": own, "days_left": self.days_left, "ended": self.ended, "renewal": self.renewal, "failing": self.failing, "shares": self.shares })
    }

    /// Reads what [`CertificateInfo::to_json`] wrote; what a server of an earlier version does not say is nothing.
    fn from_json(row: &Value) -> Option<CertificateInfo> {
        let own = row.get("self_signed").and_then(Value::as_bool).unwrap_or(false);
        let text = |name: &str| row.get(name).and_then(Value::as_str).map(str::to_string);
        Some(CertificateInfo {
            state: if own { SELF_SIGNED.to_string() } else { text("state")? },
            days_left: row.get("days_left")?.as_u64()?,
            ended: row.get("ended")?.as_bool()?,
            renewal: text("renewal"),
            failing: row.get("failing").and_then(Value::as_bool).unwrap_or(false),
            shares: text("shares").filter(|host| crate::store::valid_site_name(host)),
        })
    }

    /// Whether a certificate is in use: one that is there and has not ended.
    #[must_use]
    pub fn in_use(&self) -> bool {
        !self.missing() && !self.ended
    }

    /// The words of one row: `certificate 61 days`, and what to do when it is near its end.
    #[must_use]
    pub fn words(&self) -> String {
        if self.state == "none" {
            return "no certificate yet".to_string();
        }
        if self.state == SELF_SIGNED {
            return match self.renewal.as_ref().filter(|_| self.failing) {
                Some(renewal) => format!("self-signed, no certificate yet, {renewal}"),
                None => "self-signed, no certificate yet".to_string(),
            };
        }
        if self.ended {
            return "certificate ended: renew it".to_string();
        }
        let days = if self.days_left == 1 { "1 day".to_string() } else { format!("{} days", self.days_left) };
        let kept = if self.state == "kept-old" { " (a newer file was not taken)" } else { "" };
        if let Some(renewal) = &self.renewal {
            format!("certificate {days}{kept}, {renewal}")
        } else if self.days_left <= CERT_WARN_DAYS {
            format!("certificate {days}{kept}: renew it")
        } else {
            format!("certificate {days}{kept}")
        }
    }
}

/// What every server that answered holds for the certificate of one site.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CertificateRound {
    /// The words of the certificate that ends first; `None` when no server that answered has one in use.
    pub words: Option<String>,
    /// The servers that answered and have no certificate in use for the site: a server that has no row for the site is one of them.
    pub lacking: Vec<String>,
}

/// What one proxy has for one site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteInfo {
    pub host: String,
    /// `auto` or `staged`.
    pub mode: String,
    pub live: Option<VersionRef>,
    /// The versions that are kept and are newer than the live one (all of them while nothing is live).
    pub staged: Vec<VersionRef>,
    /// The versions that are kept and are older than the live one: the way back (`rollback`). None of a deploy key that is stopped, and no
    /// preview of one.
    pub older: Vec<VersionRef>,
    /// The highest number that any version here has or had, the previews of deploy keys too: the next one of the owner is above it. 0 from a
    /// server of an earlier version of this program.
    pub highest: u64,
    /// The versions among these whose app has a setup step: one is live for visitors only when its app answers.
    pub with_setup: Vec<u64>,
    pub rollout: Option<RolloutInfo>,
    pub previews: PreviewInfo,
    /// The size of the files of the live version.
    pub bytes: u64,
    /// When the live version was put in place, seconds since 1970; 0 when unknown.
    pub changed: u64,
    /// What the site follows: a public link or an object of a drive.
    pub follows: Option<String>,
    /// The certificate, when the server looks at one (HTTPS is on).
    pub certificate: Option<CertificateInfo>,
    /// Why part of this row is missing (a plan or a version that cannot be read).
    pub problem: Option<String>,
    /// The key of the publisher the site is pinned to, in hexadecimal; `None` before the first version, and from a server of an
    /// earlier version of this program.
    pub publisher: Option<String>,
    /// The build that an admin approved, as [`crate::approval::word_of`] writes it, `damaged` for a file that cannot be read; `None` where
    /// versions need no approval, and from a server of an earlier version of this program.
    pub approval: Option<String>,
    /// Whether this host is pinned in memory (`control/pinned.txt`).
    pub pinned: bool,
    /// Since when the owner has the site paused, seconds since 1970; `None` for one that is shown.
    pub paused: Option<u64>,
    /// Resident index bytes (live telemetry from `memory.txt`, or measured fallback).
    pub memory_index_bytes: u64,
    /// Resident static body bytes (live telemetry from `memory.txt`, or eligible bytes when pinned).
    pub memory_body_bytes: u64,
    /// Resident dynamic app cache bytes (live telemetry from `memory.txt`).
    pub app_cache_bytes: u64,
    /// How the app and the SQL relay of the site stand.
    pub services: crate::service_state::Services,
    pub monitor: Monitor,
}

/// What the running server gives the visitors of a site now, and what they met on it, as [`crate::traffic::Report::to_json`] and [`crate::autoback::Back::to_json`] write it, and whether they are offered
/// HTTP/2. A list that names one site has the 288 steps of the day too. Nothing from a proxy of an earlier version.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Monitor {
    /// What the running server gives the visitors. The files (`live`, `rollout`) say what is wanted.
    pub gives: Runs,
    pub traffic: Option<Value>,
    /// What several visitors ask for now, as [`crate::kept::asked::MostAsked::to_json`] writes it, in a list that names one site.
    pub asked: Option<Value>,
    pub rolled_back: Option<Value>,
    pub http2: crate::http2::Said,
    /// `None` for a site without an app.
    pub app_memory: Option<crate::runner_says::AppMemory>,
}

/// Whether a server runs for a site, and what it gives the visitors then.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Runs {
    Gives(Gives),
    /// No server runs for the site: nobody gets anything.
    NoServer,
    /// The azproxy there is of an earlier version and does not say it, or says it in words that this program does not know.
    #[default]
    NotSaid,
}

impl Runs {
    /// What the visitors get, when that is known.
    #[must_use]
    pub const fn gives(&self) -> Option<&Gives> {
        match self {
            Runs::Gives(gives) => Some(gives),
            Runs::NoServer | Runs::NotSaid => None,
        }
    }

    fn to_json(&self) -> Value {
        match self {
            Runs::Gives(gives) => gives_json(gives),
            Runs::NoServer => Value::Null,
            Runs::NotSaid => json!("not-said"),
        }
    }

    /// Reads what [`Runs::to_json`] wrote. Only `null` says that no server runs.
    fn from_json(value: Option<&Value>) -> Runs {
        match value {
            Some(Value::Null) => Runs::NoServer,
            Some(row) => gives_of(row).map_or(Runs::NotSaid, Runs::Gives),
            None => Runs::NotSaid,
        }
    }
}

/// Live proxy-wide memory accounting reported alongside a proxy's site listing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProxyMemory {
    pub total_bytes: u64,
    pub surge_headroom_bytes: u64,
    pub pin_budget_bytes: u64,
    pub pinned_used_bytes: u64,
    pub app_cache_used_bytes: u64,
    pub unpinned_used_bytes: u64,
    pub evictions: u64,
}

impl ProxyMemory {
    #[must_use]
    pub fn from_status(status: &MemoryStatus) -> ProxyMemory {
        ProxyMemory {
            total_bytes: status.total_bytes,
            surge_headroom_bytes: status.surge_headroom_bytes,
            pin_budget_bytes: status.pin_budget_bytes,
            pinned_used_bytes: status.pinned_used_bytes,
            app_cache_used_bytes: status.app_cache_used_bytes,
            unpinned_used_bytes: status.unpinned_used_bytes,
            evictions: status.evictions,
        }
    }

    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({
            "total_bytes": self.total_bytes,
            "surge_headroom_bytes": self.surge_headroom_bytes,
            "pin_budget_bytes": self.pin_budget_bytes,
            "pinned_used_bytes": self.pinned_used_bytes,
            "app_cache_used_bytes": self.app_cache_used_bytes,
            "unpinned_used_bytes": self.unpinned_used_bytes,
            "evictions": self.evictions,
        })
    }

    #[must_use]
    pub fn from_json(value: &Value) -> Option<ProxyMemory> {
        Some(ProxyMemory {
            total_bytes: value.get("total_bytes")?.as_u64()?,
            surge_headroom_bytes: value.get("surge_headroom_bytes")?.as_u64()?,
            pin_budget_bytes: value.get("pin_budget_bytes")?.as_u64()?,
            pinned_used_bytes: value.get("pinned_used_bytes")?.as_u64()?,
            app_cache_used_bytes: value.get("app_cache_used_bytes")?.as_u64()?,
            unpinned_used_bytes: value.get("unpinned_used_bytes")?.as_u64()?,
            evictions: value.get("evictions").and_then(Value::as_u64).unwrap_or(0),
        })
    }
}

fn version_of_name(name: &str) -> Option<VersionRef> {
    let (number, root) = name.split_once('-')?;
    Some(VersionRef { version: number.parse().ok()?, root: root.to_string() })
}

fn modified(path: &std::path::Path) -> u64 {
    std::fs::metadata(path).and_then(|meta| meta.modified()).ok().and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |time| time.as_secs())
}

/// What the proxy in `proxy` has for each of its sites (the one named, when `only` says so), sorted by host.
///
/// # Errors
///
/// A usage failure (64) for a site the proxy does not have, (78) for a state file that is damaged.
pub fn collect(proxy: &Store, now: u64, only: Option<&str>) -> Result<Vec<SiteInfo>, Failure> {
    let names = proxy.site_names();
    if let Some(host) = only {
        if !names.iter().any(|name| name == host) {
            return Err(Failure::usage(format!("this proxy has no site {host}{}", if names.is_empty() { String::new() } else { format!(" (it has: {})", names.join(", ")) })));
        }
    }
    let pinned = PinnedList::load(proxy).unwrap_or_default();
    let live_mem = MemoryStatus::load_fresh(proxy, now);
    let mut infos = Vec::new();
    // Asked once for all sites, and only on a server that runs an app.
    let mut runner: Option<Option<Value>> = None;
    for host in names.iter().filter(|name| only.is_none_or(|only| only == name.as_str())) {
        let mem = live_mem.as_ref().and_then(|status| status.sites.iter().find(|site| site.host == *host));
        let store = proxy.site(host)?;
        let mut info = collect_site(&store, host, now, pinned.contains(host), mem);
        info.monitor.traffic = crate::traffic::Report::load(&store).map(|report| report.to_json(only.is_some()));
        info.monitor.asked = only.and_then(|_| crate::asked::load(&store.asked_file()));
        if info.services.app.is_some() {
            let state = runner.get_or_insert_with(|| crate::runner_says::state_of_runner(proxy));
            info.monitor.app_memory = Some(crate::runner_says::memory_of_site(state.as_ref(), host));
        }
        infos.push(info);
    }
    Ok(infos)
}

fn collect_site(store: &Store, host: &str, now: u64, pinned: bool, mem: Option<&SiteMemory>) -> SiteInfo {
    let mut problems: Vec<String> = Vec::new();
    let plan = match Plan::load(store) {
        Ok(plan) => plan,
        Err(failure) => {
            problems.push(format!("the plan file is damaged: {}", failure.message));
            Plan::default()
        }
    };
    let live_dir = match store.current() {
        Ok(dir) => dir,
        Err(failure) => {
            problems.push(format!("the current file is damaged: {}", failure.message));
            None
        }
    };
    let mut live = live_dir.as_ref().and_then(|dir| dir.file_name()).and_then(|name| name.to_str()).and_then(version_of_name);
    let bytes = live_dir.as_ref().map_or(0, |dir| match Site::load(dir) {
        Ok(site) => site.files().iter().map(|file| file.size).sum::<u64>(),
        Err(failure) => {
            problems.push(format!("the live version cannot be read: {}", failure.message));
            0
        }
    });
    // Without the previews of the deploy keys and what waits for a person, and without what a key brought that is stopped now: a rollback never
    // leads to one of them.
    let mut kept: Vec<VersionRef> = crate::deploykey::take::versions_of_the_site(store, now).iter().filter_map(|name| version_of_name(name)).collect();
    kept.sort_by_key(|one| one.version);
    // While the server makes the pages of a new version, visitors get the one before: that one is live, and the way back leads to it.
    let held_back = crate::serving::held_back(store).and_then(|(now, next)| {
        let find = |version: u64| kept.iter().find(|one| one.version == version).cloned();
        Some((find(now)?, find(next)?))
    });
    if let Some((now, _)) = &held_back {
        live = Some(now.clone());
    }
    let staged: Vec<VersionRef> = kept.iter().filter(|one| live.as_ref().is_none_or(|live| one.version > live.version)).cloned().collect();
    let older: Vec<VersionRef> = kept.iter().filter(|one| live.as_ref().is_some_and(|live| one.version < live.version)).cloned().collect();
    // One whose head cannot be read counts as one with a step: nobody calls it live unseen.
    let with_setup = kept.iter().filter(|one| azlin_sdt::text::unhex::<32>(&one.root).and_then(|root| store.version_dir(&root)).is_some_and(|dir| matches!(AppOf::read(&dir), Ok(AppOf::WithSetup) | Err(_)))).map(|one| one.version).collect();
    let number = |root: &[u8; 32]| store.version_number(root);
    let rollout = plan.rollout.as_ref().map(|rollout| RolloutInfo { percent: rollout.percent, new_version: number(&rollout.new), new_root: hex(&rollout.new), old_version: rollout.old.as_ref().and_then(number), old_root: rollout.old.as_ref().map(|root| hex(root)) });
    // A way back is held too, until the app of the older version runs. The plan says it already, and a second one leads the same way.
    let goes_back = plan.rollout.as_ref().filter(|rollout| rollout.percent == 0).and_then(|rollout| rollout.old.as_ref()).map(|old| hex(old));
    let rollout = held_back.filter(|(_, next)| goes_back.as_ref() != Some(&next.root)).map(|(now, next)| RolloutInfo { percent: 0, new_version: Some(next.version), new_root: next.root, old_version: Some(now.version), old_root: Some(now.root) }).or(rollout);
    let ends: Vec<(u64, u64)> = plan.grants.iter().filter(|grant| grant.until > now).filter_map(|grant| Some((number(&grant.root)?, grant.until))).collect();
    let rolled_back = crate::autoback::Back::load(store, &plan).map(|back| back.to_json());
    let previews = PreviewInfo { count: plan.grants.len(), open: plan.grants.iter().filter(|grant| grant.until > now).count(), loaded: Some(crate::plan::loaded_previews(store, &plan, now)), last_end: plan.grants.iter().map(|grant| grant.until).max().unwrap_or(0), ends };
    let follows = store.place().ok().map(|place| place.object);
    let certificate = match CertStatus::load(store) {
        Ok(Some(status)) => {
            let renewal = crate::acme_site::short_of_site(store, now);
            Some(CertificateInfo {
                state: status.state.word().to_string(),
                days_left: status.days_left(now),
                ended: status.not_after > 0 && status.not_after <= now,
                failing: renewal.as_ref().is_some_and(|(_, failing)| *failing),
                renewal: renewal.map(|(words, _)| words),
                shares: crate::acme_site::provider_of(store, &crate::limits::Limits::default()).filter(|_| !store.acme_file().is_file()).map(|(host, _)| host),
            })
        }
        Ok(None) => None,
        Err(failure) => {
            problems.push(format!("{CERTIFICATE_UNREADABLE}: {}", failure.message));
            None
        }
    };
    let (memory_index_bytes, memory_body_bytes, app_cache_bytes) = match mem {
        Some(m) => (m.index_bytes, m.body_bytes, m.app_cache_bytes),
        None => {
            let (idx, bodies) = live_dir.as_ref().map_or((0, 0), |dir| measure_version_memory(dir));
            (idx, if pinned { bodies } else { 0 }, 0)
        }
    };
    let approval = match crate::approval::load(&store.proxy(), host) {
        Ok(approval) => approval.map(|approval| crate::approval::word_of(&approval.build)),
        Err(failure) => {
            problems.push(failure.message);
            Some("damaged".to_string())
        }
    };
    let mut services = crate::service_state::Services::load(store, now);
    problems.append(&mut services.site);
    services.site.clone_from(&problems);
    services.database = crate::app_database::Need::of_site(store, now);
    services.databases = crate::app_database::Kinds::of_site(store, now);
    problems.extend(services.problems(host));
    SiteInfo {
        host: host.to_string(),
        mode: match plan.mode {
            Mode::Auto => "auto".to_string(),
            Mode::Staged => "staged".to_string(),
        },
        live,
        staged,
        older,
        highest: crate::deploykey::take::next_version(store).map_or(0, |next| next.saturating_sub(1)),
        with_setup,
        rollout,
        previews,
        bytes,
        changed: if live_dir.is_some() { modified(&store.current_file()) } else { 0 },
        follows,
        certificate,
        problem: if problems.is_empty() { None } else { Some(problems.join("; ")) },
        // as `adopt` decides it: the place first, which names the publisher of a link, then the file of the first version
        publisher: crate::adopt::publisher_of(store).map(|key| azlin_sdt::text::hex(&key)),
        approval,
        pinned,
        paused: store.site_name().and_then(|host| crate::pause::since(store, &host)),
        memory_index_bytes,
        memory_body_bytes,
        app_cache_bytes,
        services,
        monitor: Monitor { gives: serving::given(store).map_or(Runs::NoServer, Runs::Gives), traffic: None, asked: None, rolled_back, http2: crate::http2::said(store), app_memory: None },
    }
}

/// The `ends` of the previews that [`SiteInfo::to_json`] wrote: pairs of whole numbers, at most [`MAX_GRANTS`]; none from a proxy
/// of an earlier version.
fn previews_ends(previews: &Value) -> Vec<(u64, u64)> {
    let Some(rows) = previews.get("ends").and_then(Value::as_array) else { return Vec::new() };
    rows.iter().take(crate::plan::MAX_GRANTS).filter_map(|row| Some((row.get(0)?.as_u64()?, row.get(1)?.as_u64()?))).collect()
}

fn version_json(version: &VersionRef) -> Value {
    json!({ "version": version.version, "root": version.root })
}

fn gives_json(gives: &Gives) -> Value {
    let named = |one: &serving::Named| json!({ "version": one.0, "root": hex(&one.1) });
    json!({ "live": gives.live.as_ref().map(named), "next": gives.next.as_ref().map(named), "share": gives.share.as_ref().map(|(percent, new, old)| json!({ "percent": percent, "new": hex(new), "old": hex(old) })) })
}

/// Reads what [`gives_json`] wrote. A part that does not read makes the whole nothing: half of it would be another state.
fn gives_of(row: &Value) -> Option<Gives> {
    let root = |row: &Value, name: &str| azlin_sdt::text::unhex::<32>(row.get(name)?.as_str()?);
    let part = |name: &str| row.get(name).filter(|part| !part.is_null());
    let named = |name: &str| part(name).map(|one| Some((one.get("version")?.as_u64()?, root(one, "root")?)));
    let share = part("share").map(|one| Some((u8::try_from(one.get("percent")?.as_u64()?).ok()?, root(one, "new")?, root(one, "old")?)));
    row.as_object()?;
    Some(Gives {
        live: named("live").map_or(Some(None), |one| one.map(Some))?,
        next: named("next").map_or(Some(None), |one| one.map(Some))?,
        share: share.map_or(Some(None), |one| one.map(Some))?,
    })
}

impl SiteInfo {
    /// The same as JSON.
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({
            "host": self.host,
            "mode": self.mode,
            "live": self.live.as_ref().map(version_json),
            "staged": self.staged.iter().map(version_json).collect::<Vec<_>>(),
            "older": self.older.iter().map(version_json).collect::<Vec<_>>(),
            "highest": self.highest,
            "with_setup": self.with_setup,
            "rollout": self.rollout.as_ref().map(|rollout| json!({
                "percent": rollout.percent,
                "new_version": rollout.new_version,
                "new_root": rollout.new_root,
                "old_version": rollout.old_version,
                "old_root": rollout.old_root,
            })),
            "previews": { "count": self.previews.count, "open": self.previews.open, "loaded": self.previews.loaded, "last_end": self.previews.last_end, "ends": self.previews.ends.iter().map(|(version, until)| json!([version, until])).collect::<Vec<_>>() },
            "bytes": self.bytes,
            "changed": self.changed,
            "follows": self.follows,
            "certificate": self.certificate.as_ref().map(CertificateInfo::to_json),
            "problem": self.problem,
            "publisher": self.publisher,
            "approval": self.approval,
            "pinned": self.pinned,
            "paused": self.paused,
            "memory_index_bytes": self.memory_index_bytes,
            "memory_body_bytes": self.memory_body_bytes,
            "app_cache_bytes": self.app_cache_bytes,
            "services": self.services.to_json(),
            "gives": self.monitor.gives.to_json(),
            "traffic": self.monitor.traffic,
            "asked": self.monitor.asked,
            "rolled_back": self.monitor.rolled_back,
            "http2": self.monitor.http2.word(),
            "app_memory": self.monitor.app_memory.map(crate::runner_says::AppMemory::to_json),
        })
    }

    /// Reads what [`SiteInfo::to_json`] wrote; `None` for anything else.
    #[must_use]
    pub fn from_json(value: &Value) -> Option<SiteInfo> {
        let version = |value: &Value| Some(VersionRef { version: value.get("version")?.as_u64()?, root: value.get("root")?.as_str()?.to_string() });
        let rollout = match value.get("rollout") {
            Some(row) if row.is_object() => Some(RolloutInfo { percent: u8::try_from(row.get("percent")?.as_u64()?).ok()?, new_version: row.get("new_version").and_then(Value::as_u64), new_root: row.get("new_root")?.as_str()?.to_string(), old_version: row.get("old_version").and_then(Value::as_u64), old_root: row.get("old_root").and_then(Value::as_str).map(str::to_string) }),
            _ => None,
        };
        let previews = value.get("previews")?;
        Some(SiteInfo {
            host: value.get("host")?.as_str()?.to_string(),
            mode: value.get("mode")?.as_str()?.to_string(),
            live: value.get("live").filter(|row| row.is_object()).and_then(version),
            staged: value.get("staged")?.as_array()?.iter().map(version).collect::<Option<Vec<_>>>()?,
            // a server of an earlier version of this program does not say: nothing is known to be kept
            older: value.get("older").and_then(Value::as_array).map(|rows| rows.iter().filter_map(version).collect()).unwrap_or_default(),
            highest: value.get("highest").and_then(Value::as_u64).unwrap_or(0),
            with_setup: value.get("with_setup").and_then(Value::as_array).map(|rows| rows.iter().filter_map(Value::as_u64).collect()).unwrap_or_default(),
            rollout,
            previews: PreviewInfo { count: usize::try_from(previews.get("count")?.as_u64()?).ok()?, open: usize::try_from(previews.get("open")?.as_u64()?).ok()?, loaded: previews.get("loaded").and_then(Value::as_u64).and_then(|count| usize::try_from(count).ok()), last_end: previews.get("last_end")?.as_u64()?, ends: previews_ends(previews) },
            bytes: value.get("bytes")?.as_u64()?,
            changed: value.get("changed")?.as_u64()?,
            follows: value.get("follows").and_then(Value::as_str).map(str::to_string),
            certificate: value.get("certificate").filter(|row| row.is_object()).and_then(CertificateInfo::from_json),
            problem: value.get("problem").and_then(Value::as_str).map(str::to_string),
            publisher: value.get("publisher").and_then(Value::as_str).filter(|text| text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())).map(str::to_string),
            approval: value.get("approval").and_then(Value::as_str).filter(|text| text.len() <= 160 && text.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b' ')).map(str::to_string),
            pinned: value.get("pinned").and_then(Value::as_bool).unwrap_or(false),
            paused: value.get("paused").and_then(Value::as_u64),
            memory_index_bytes: value.get("memory_index_bytes").and_then(Value::as_u64).unwrap_or(0),
            memory_body_bytes: value.get("memory_body_bytes").and_then(Value::as_u64).unwrap_or(0),
            app_cache_bytes: value.get("app_cache_bytes").and_then(Value::as_u64).unwrap_or(0),
            services: crate::service_state::Services::from_json(value.get("services")),
            monitor: Monitor { gives: Runs::from_json(value.get("gives")), traffic: value.get("traffic").filter(|row| row.is_object()).cloned(), asked: value.get("asked").filter(|row| row.is_object()).cloned(), rolled_back: value.get("rolled_back").filter(|row| row.is_object()).cloned(), http2: crate::http2::Said::of_word(value.get("http2").and_then(Value::as_str)), app_memory: value.get("app_memory").filter(|memory| memory.is_object()).map(crate::runner_says::AppMemory::from_json) },
        })
    }

    /// Whether this server holds the version with this root.
    #[must_use]
    pub fn holds(&self, root: &[u8; 32]) -> bool {
        let root = hex(root);
        let of_rollout = self.rollout.as_ref().is_some_and(|rollout| (rollout.new_version.is_some() && rollout.new_root == root) || (rollout.old_version.is_some() && rollout.old_root.as_ref() == Some(&root)));
        of_rollout || self.live.iter().chain(&self.staged).chain(&self.older).any(|one| one.root == root)
    }

    /// The share that says more than the live version: one of 100 percent for the version that is live says the same as none.
    fn share(&self) -> Option<&RolloutInfo> {
        self.rollout.as_ref().filter(|rollout| rollout.percent < 100 || self.live.as_ref().is_none_or(|live| live.root != rollout.new_root))
    }

    /// The state a visitor depends on, as one text: two proxies that serve the same have the same text.
    fn state(&self) -> String {
        format!("{}|{}", self.holding(), u8::from(self.paused.is_some()))
    }

    /// What the server holds, as one text. A pause is no part of it: the versions are there while visitors get the short page.
    fn holding(&self) -> String {
        let roots = |versions: &[VersionRef]| versions.iter().map(|one| one.root.as_str()).collect::<Vec<_>>().join(",");
        let rollout = self.share().map_or_else(String::new, |rollout| format!("{}:{}:{}", rollout.percent, rollout.new_root, rollout.old_root.as_deref().unwrap_or("-")));
        format!("{}|{}|{}|{}|{}|{}", self.mode, self.live.as_ref().map_or("-", |live| live.root.as_str()), roots(&self.staged), rollout, self.previews.open, u8::from(self.pinned))
    }

    /// How this row differs from `other` for the visitors, in words; `None` when it does not.
    #[must_use]
    pub fn differs_from(&self, other: &SiteInfo) -> Option<String> {
        let live = |info: &SiteInfo| info.live.as_ref().map_or_else(|| "nothing live".to_string(), |live| format!("v{} live", live.version));
        if self.live.as_ref().map(|one| &one.root) != other.live.as_ref().map(|one| &one.root) {
            return Some(format!("{} where the others have {}", live(self), live(other)));
        }
        if self.mode != other.mode {
            return Some(format!("mode {} where the others have {}", self.mode, other.mode));
        }
        let numbers = |info: &SiteInfo| if info.staged.is_empty() { "none".to_string() } else { info.staged.iter().map(|one| format!("v{}", one.version)).collect::<Vec<_>>().join(", ") };
        if self.staged != other.staged {
            return Some(format!("staged {} where the others have {}", numbers(self), numbers(other)));
        }
        if self.share() != other.share() {
            return Some(format!("{} where the others have {}", self.rollout_text(), other.rollout_text()));
        }
        if self.previews.open != other.previews.open {
            return Some(format!("{} open preview links where the others have {}", self.previews.open, other.previews.open));
        }
        if self.approval != other.approval {
            return Some(if self.approval.is_some() { "another approval than the others" } else { "no approval where the others have one" }.to_string());
        }
        if self.paused.is_some() != other.paused.is_some() {
            return Some(if self.paused.is_some() { "paused where the others are not" } else { "shown where the others are paused" }.to_string());
        }
        if self.pinned != other.pinned {
            return Some(if self.pinned { "pinned in memory where the others are not" } else { "not pinned in memory where the others are" }.to_string());
        }
        None
    }

    fn rollout_text(&self) -> String {
        let name = |version: Option<u64>, root: &str| version.map_or_else(|| format!("a version that is not here yet ({})", &root[..root.len().min(12)]), |number| format!("v{number}"));
        match &self.rollout {
            None => "no rollout".to_string(),
            Some(rollout) => match &rollout.old_root {
                Some(old) => format!("a rollout of {}% to {} (the rest {})", rollout.percent, name(rollout.new_version, &rollout.new_root), name(rollout.old_version, old)),
                None => format!("a rollout of {}% to {}", rollout.percent, name(rollout.new_version, &rollout.new_root)),
            },
        }
    }

    /// The staged versions in words: `v4 at 5%` for the one a rollout gives to a share of the visitors, `v5` for the others.
    fn staged_words(&self, at_share: &str) -> Vec<String> {
        self.staged
            .iter()
            .map(|one| match &self.rollout {
                Some(rollout) if rollout.new_version == Some(one.version) && rollout.percent > 0 && rollout.percent < 100 => format!("v{} at {}%", one.version, rollout.percent),
                _ => format!("v{}{at_share}", one.version),
            })
            .collect()
    }

    /// The live version in words.
    fn live_words(&self) -> String {
        self.live.as_ref().map_or_else(|| "nothing live".to_string(), |live| format!("live v{}", live.version))
    }

    /// What follows the name of the site in the first line of `site list`: the live version, the staged ones, the previews.
    #[must_use]
    pub fn header_words(&self) -> String {
        let mut parts = vec![self.live_words()];
        let staged = self.staged_words("");
        if !staged.is_empty() {
            parts.push(format!("staged {}", staged.join(", ")));
        }
        if self.previews.open > 0 {
            parts.push(format!("{} preview{} open", self.previews.open, if self.previews.open == 1 { "" } else { "s" }));
        }
        if self.paused.is_some() {
            parts.push("PAUSED".to_string());
        }
        if self.pinned {
            parts.push("pinned".to_string());
        }
        parts.join("   ")
    }

    /// What one server says in its line of `site list`: its versions, its certificate, and what is wrong with it.
    #[must_use]
    pub fn row_words(&self) -> String {
        let mut parts = vec![self.live.as_ref().map_or_else(|| "nothing live".to_string(), |live| format!("v{}", live.version))];
        parts.extend(self.staged_words(" staged"));
        if self.paused.is_some() {
            parts.push("PAUSED".to_string());
        }
        if self.pinned {
            parts.push("pinned".to_string());
        }
        if let Some(certificate) = &self.certificate {
            parts.push(certificate.words());
        }
        if let Some(problem) = &self.problem {
            parts.push(format!("PROBLEM: {problem}"));
        }
        parts.join("   ")
    }
}

/// The two versions of a way back: the one everybody leaves and the one everybody gets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WayBack {
    pub from_root: String,
    pub from_number: Option<u64>,
    pub to_root: String,
    pub to_number: Option<u64>,
}

fn named(number: Option<u64>) -> String {
    number.map_or_else(|| "the other version".to_string(), |number| format!("v{number}"))
}

impl WayBack {
    /// What is true after it: `everybody is back on v3. v4 stays on the servers and nobody sees it.` It takes the proof that every server was seen
    /// to do it.
    #[must_use]
    pub fn words(&self, _proof: &crate::outcome::AllDone, lead: &str) -> String {
        format!("{lead}everybody is back on {}. {} stays on the servers and nobody sees it.", named(self.to_number), named(self.from_number))
    }
}

impl SiteInfo {
    /// Whether a share of the visitors gets a new version now (more than none and fewer than all).
    fn share_is_on(&self) -> Option<&RolloutInfo> {
        self.rollout.as_ref().filter(|rollout| rollout.percent > 0 && rollout.percent < 100)
    }

    /// Whether visitors of the site get this version, whatever link they have: the live one, and both of a share that is on.
    #[must_use]
    pub fn gives_to_visitors(&self, version: u64) -> bool {
        self.live.as_ref().is_some_and(|live| live.version == version) || self.share_is_on().is_some_and(|share| [share.new_version, share.old_version].contains(&Some(version)))
    }

    /// The version a rollout gives to a share when none was named: the one of the share that is on, else the newest of the
    /// staged versions.
    ///
    /// # Errors
    ///
    /// A sentence when nothing is staged.
    pub fn default_new(&self) -> Result<VersionRef, String> {
        if let Some(rollout) = self.share_is_on() {
            return rollout.new_version.map(|version| VersionRef { version, root: rollout.new_root.clone() }).ok_or_else(|| format!("the version that {} gives to a share is not on this server yet: send it again, or name a version with --version N", self.host));
        }
        self.staged.last().cloned().ok_or_else(|| format!("no version is staged for {} on the servers: deploy a new version first (azproxy deploy FOLDER), or name a version with --version N", self.host))
    }

    /// The version the rest of the visitors get when none was named: the old one of the share that is on, else the live one.
    ///
    /// # Errors
    ///
    /// A sentence when nothing is live.
    pub fn default_old(&self) -> Result<VersionRef, String> {
        if let Some(rollout) = self.share_is_on() {
            if let (Some(version), Some(root)) = (rollout.old_version, &rollout.old_root) {
                return Ok(VersionRef { version, root: root.clone() });
            }
        }
        self.live.clone().ok_or_else(|| format!("nothing is live for {} yet: the first version goes live with a share of 100 and no --old", self.host))
    }

    /// Who leaves and who gets what when everybody goes back: the old version of a rollout that is not at 100, else the
    /// kept version just below the live one.
    ///
    /// # Errors
    ///
    /// A sentence when no older version is on the servers.
    pub fn way_back(&self) -> Result<WayBack, String> {
        if let Some(rollout) = self.rollout.as_ref().filter(|rollout| rollout.percent < 100) {
            if let Some(to_root) = &rollout.old_root {
                return Ok(WayBack { from_root: rollout.new_root.clone(), from_number: rollout.new_version, to_root: to_root.clone(), to_number: rollout.old_version });
            }
        }
        let (Some(live), Some(older)) = (&self.live, self.older.last()) else {
            return Err(format!("{} has no older version on the servers to go back to (they keep the last 3 versions). Deploy the one you want again from its folder: azproxy deploy FOLDER", self.host));
        };
        Ok(WayBack { from_root: live.root.clone(), from_number: Some(live.version), to_root: older.root.clone(), to_number: Some(older.version) })
    }
}

/// A size in bytes, as a person reads it.
#[must_use]
pub fn bytes_text(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * 1024;
    match bytes {
        0..KIB => format!("{bytes} B"),
        KIB..MIB => format!("{:.1} KiB", bytes as f64 / KIB as f64),
        _ => format!("{:.1} MiB", bytes as f64 / MIB as f64),
    }
}

/// What one proxy answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxySites {
    /// The name of the proxy on this computer (the folder, for a proxy of this computer).
    pub proxy: String,
    /// The address of its server (empty for a folder of this computer).
    pub address: String,
    /// Its sites, or why it could not be asked.
    pub sites: Result<Vec<SiteInfo>, String>,
    /// Live proxy-wide memory accounting, when reported by the proxy.
    pub memory: Option<ProxyMemory>,
    /// How the proxy sees the other servers of its networks ([`crate::peers::status`]), when it runs and is in one.
    pub peers: Option<Value>,
    /// That its disk is nearly full ([`crate::deploykey::room::problem`]).
    pub disk: Option<String>,
    /// The copies of sites that it has from the networks before, or why it does not know them.
    pub before: Result<Vec<Former>, String>,
}

/// What the proxies answered, side by side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    pub proxies: Vec<ProxySites>,
}

/// The proxies that hold a site, grouped by what they hold.
struct Group<'a> {
    reference: &'a SiteInfo,
    names: Vec<&'a str>,
}

/// `deploy` puts a version on a whole network: of the words that say which servers (` --network main`, ` --proxy web1`,
/// ` --root DIR`) only the network is one it takes.
fn for_deploy(scope: &str) -> &str {
    if scope.starts_with(" --network ") {
        scope
    } else {
        ""
    }
}

impl Listing {
    /// Every host any proxy has, sorted, each once.
    #[must_use]
    pub fn hosts(&self) -> Vec<String> {
        let mut hosts: Vec<String> = self.proxies.iter().filter_map(|proxy| proxy.sites.as_ref().ok()).flatten().map(|info| info.host.clone()).collect();
        hosts.sort();
        hosts.dedup();
        hosts
    }

    /// The proxies that could be asked, and those that could not (name and reason).
    fn answered(&self) -> (Vec<&ProxySites>, Vec<(&str, &str)>) {
        let mut yes = Vec::new();
        let mut no = Vec::new();
        for proxy in &self.proxies {
            match &proxy.sites {
                Ok(_) => yes.push(proxy),
                Err(why) => no.push((proxy.proxy.as_str(), why.as_str())),
            }
        }
        (yes, no)
    }

    /// What `proxy` has for `host`.
    fn row<'a>(proxy: &'a ProxySites, host: &str) -> Option<&'a SiteInfo> {
        proxy.sites.as_ref().ok()?.iter().find(|info| info.host == host)
    }

    /// The proxies of the listing that answered, grouped by the state they hold for `host`; the group with the most proxies
    /// first (the first one asked wins a tie). A proxy that has no such site is in `missing`.
    fn groups<'a>(&'a self, host: &str) -> (Vec<Group<'a>>, Vec<&'a str>) {
        let (answered, _) = self.answered();
        let mut groups: Vec<Group<'a>> = Vec::new();
        let mut missing: Vec<&str> = Vec::new();
        for proxy in answered {
            match Listing::row(proxy, host) {
                None => missing.push(proxy.proxy.as_str()),
                Some(info) => match groups.iter_mut().find(|group| group.reference.state() == info.state()) {
                    Some(group) => group.names.push(proxy.proxy.as_str()),
                    None => groups.push(Group { reference: info, names: vec![proxy.proxy.as_str()] }),
                },
            }
        }
        groups.sort_by_key(|group| std::cmp::Reverse(group.names.len()));
        (groups, missing)
    }

    /// The line that says whether the servers agree about `host`.
    #[must_use]
    pub fn agreement(&self, host: &str) -> String {
        let (answered, failed) = self.answered();
        let (groups, missing) = self.groups(host);
        let total = answered.len();
        let mut line = if groups.len() <= 1 && missing.is_empty() && total > 0 {
            if total == 1 { "one server answered".to_string() } else { format!("all {total} servers agree") }
        } else if groups.is_empty() {
            "no server that answered has this site".to_string()
        } else {
            let main = &groups[0];
            let mut differs: Vec<String> = Vec::new();
            for group in groups.iter().skip(1) {
                differs.push(format!("{} {}", group.names.join(", "), group.reference.differs_from(main.reference).unwrap_or_else(|| "differs".to_string())));
            }
            if !missing.is_empty() {
                differs.push(format!("{} {} no such site", missing.join(", "), if missing.len() == 1 { "has" } else { "have" }));
            }
            format!("the servers do not agree: {}", differs.join("; "))
        };
        if !failed.is_empty() {
            line.push_str(&format!("; {} could not be asked: {}", failed.len(), failed.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ")));
        }
        line
    }

    /// Whether the servers that answered hold the same for `host` (and all of them have it).
    fn agrees(&self, host: &str) -> bool {
        let (groups, missing) = self.groups(host);
        groups.len() <= 1 && missing.is_empty()
    }

    /// Whether a server that answered has no site `host`, and another one has it.
    #[must_use]
    pub fn lacks(&self, host: &str) -> bool {
        let (groups, missing) = self.groups(host);
        !groups.is_empty() && !missing.is_empty()
    }

    /// What to type so that the servers hold the same for `host`. A version that is sent again changes no mode.
    #[must_use]
    pub fn fix(&self, host: &str, scope: &str) -> String {
        let (groups, missing) = self.groups(host);
        let live = |group: &Group<'_>| group.reference.live.as_ref().map(|one| one.root.clone());
        let first = groups.first();
        let same_version = missing.is_empty() && groups.iter().all(|group| Some(live(group)) == first.map(live));
        if same_version && groups.iter().any(|group| Some(&group.reference.mode) != first.map(|main| &main.reference.mode)) {
            return format!("azproxy site mode {host} staged{scope}   (from then on a new version waits on every server for its share)");
        }
        if missing.is_empty() && first.is_some_and(|main| groups.iter().all(|group| group.reference.holding() == main.reference.holding())) {
            return format!("azproxy site go-on {host}{scope}   (or azproxy site pause {host}{scope}; a server that did not hear it does then)");
        }
        format!("azproxy deploy FOLDER --site {host}{}   (the same version again; a server that is behind takes it)", for_deploy(scope))
    }

    /// The state the most servers hold for `host`: what the others are compared with.
    fn main_row(&self, host: &str) -> Option<&SiteInfo> {
        self.groups(host).0.first().map(|group| group.reference)
    }

    /// What most of the servers hold for `host`, and whether all of them that answered hold the same (and all have the site).
    /// A server that is paused holds what the others hold: a rollback does not wait for it to go on.
    #[must_use]
    pub fn held(&self, host: &str) -> Option<(&SiteInfo, bool)> {
        let (groups, missing) = self.groups(host);
        let row = groups.first()?.reference;
        Some((row, missing.is_empty() && groups.iter().all(|group| group.reference.holding() == row.holding())))
    }

    /// Who leaves and who gets what when everybody goes back ([`SiteInfo::way_back`]), to a version that every server that answered has: a server that came
    /// later, or was off, may lack the one just before. Then it is the next older one, with the servers that the nearer one is not on.
    ///
    /// # Errors
    ///
    /// A sentence when there is no older version, or none that all of them have.
    pub fn way_back(&self, host: &str) -> Result<(WayBack, Vec<String>), String> {
        let row = self.main_row(host).ok_or_else(|| format!("no server that answered has a site {host}"))?;
        let nearest = row.way_back()?;
        let without = |root: &str| -> Vec<String> {
            let lacks = |info: &SiteInfo| !info.live.iter().chain(&info.staged).chain(&info.older).any(|one| one.root == root);
            self.proxies.iter().filter(|proxy| Listing::row(proxy, host).is_some_and(&lacks)).map(|proxy| proxy.proxy.clone()).collect()
        };
        let lacking = without(&nearest.to_root);
        if lacking.is_empty() {
            return Ok((nearest, lacking));
        }
        let older = row.older.iter().rev().filter(|one| nearest.to_number.is_none_or(|number| one.version < number));
        match older.into_iter().find(|one| without(&one.root).is_empty()) {
            Some(one) => Ok((WayBack { to_root: one.root.clone(), to_number: Some(one.version), ..nearest }, lacking)),
            None => Err(format!("{} is not on {}, and no older version is on every server. Going back would give the visitors two versions. Deploy the one you want from its folder: azproxy deploy FOLDER --site {host}", named(nearest.to_number), lacking.join(", "))),
        }
    }

    /// The certificate of `host` on every server that answered: the one that ends first, and the servers that have none in use.
    #[must_use]
    pub fn certificate_round(&self, host: &str) -> CertificateRound {
        let (answered, _) = self.answered();
        let mut lacking = Vec::new();
        let mut first_to_end: Option<&CertificateInfo> = None;
        for proxy in answered {
            match Listing::row(proxy, host).and_then(|info| info.certificate.as_ref()).filter(|certificate| certificate.in_use()) {
                Some(certificate) if first_to_end.is_none_or(|have| certificate.days_left < have.days_left) => first_to_end = Some(certificate),
                Some(_) => {}
                None => lacking.push(proxy.proxy.clone()),
            }
        }
        CertificateRound { words: first_to_end.map(CertificateInfo::words), lacking }
    }

    /// The sites that `proxy` serves without a certificate while another server that answered has one in use, each with whether that one renews
    /// itself (ACME). A name in DNS leads to every server of a network, so a part of the visitors gets the warning of the browser.
    fn bare(&self, proxy: &ProxySites) -> Vec<(String, bool)> {
        let Ok(sites) = &proxy.sites else { return Vec::new() };
        let theirs = |host: &str| self.proxies.iter().filter_map(|other| Listing::row(other, host)).filter_map(|info| info.certificate.as_ref()).find(|one| one.in_use());
        sites
            .iter()
            .filter(|info| info.live.is_some() && info.certificate.as_ref().is_some_and(CertificateInfo::missing))
            .filter_map(|info| theirs(&info.host).map(|one| (info.host.clone(), one.renewal.is_some())))
            .collect()
    }

    /// Every version of `host` that a server which answered names (the live one, the kept ones and the two of a rollout), each
    /// number once, the lowest first. A version is named by its number here, and by its root in the records: this is how a
    /// version that this computer did not build (a build of CI, or of another computer) is named.
    ///
    /// # Errors
    ///
    /// A sentence when two servers use one number for two different contents.
    pub fn versions_of(&self, host: &str) -> Result<Vec<VersionRef>, String> {
        let mut found: Vec<VersionRef> = Vec::new();
        let mut add = |one: VersionRef| -> Result<(), String> {
            match found.iter().find(|have| have.version == one.version) {
                Some(have) if have.root != one.root => Err(format!("the servers use the number {} for two different versions of {host}: send the same version to all of them again, then try again", one.version)),
                Some(_) => Ok(()),
                None => {
                    found.push(one);
                    Ok(())
                }
            }
        };
        for proxy in &self.proxies {
            let Some(info) = Listing::row(proxy, host) else { continue };
            for one in info.live.iter().chain(info.staged.iter()).chain(info.older.iter()) {
                add(one.clone())?;
            }
            if let Some(rollout) = &info.rollout {
                if let Some(number) = rollout.new_version {
                    add(VersionRef { version: number, root: rollout.new_root.clone() })?;
                }
                if let (Some(number), Some(root)) = (rollout.old_version, &rollout.old_root) {
                    add(VersionRef { version: number, root: root.clone() })?;
                }
            }
        }
        found.sort_by_key(|one| one.version);
        Ok(found)
    }

    /// The highest number of a version of `host` on any of the servers, whatever the version is.
    #[must_use]
    pub fn highest_of(&self, host: &str) -> u64 {
        self.proxies.iter().filter_map(|proxy| Listing::row(proxy, host)).map(|info| info.highest).max().unwrap_or(0)
    }

    /// The text of `azproxy site list`: for each site its first line, a line for each server, and whether the servers agree.
    /// `network` is the network the servers are in, when there is one that they all share. The last line is `Next:`.
    #[must_use]
    pub fn text(&self, network: Option<&str>, scope: &str) -> String {
        let hosts = self.hosts();
        let mut text = String::new();
        let width = self.proxies.iter().map(|proxy| proxy.proxy.chars().count()).max().unwrap_or(0).min(32);
        if hosts.is_empty() {
            text.push_str("no site on the servers that answered\n");
        }
        for host in &hosts {
            let in_network = network.map_or_else(String::new, |name| format!("   network {name}"));
            let header = self.main_row(host).map_or_else(String::new, |row| format!("   {}", row.header_words()));
            text.push_str(&format!("{host}{in_network}{header}\n"));
            let main = self.main_row(host);
            for proxy in &self.proxies {
                match (&proxy.sites, Listing::row(proxy, host)) {
                    (Err(why), _) => text.push_str(&format!("  {:<width$}   DOWN      {}\n", proxy.proxy, cut(why, 100))),
                    (Ok(_), None) => text.push_str(&format!("  {:<width$}   no site\n", proxy.proxy)),
                    (Ok(_), Some(info)) => {
                        let state = if info.problem.is_some() {
                            "PROBLEM"
                        } else if main.is_some_and(|main| main.state() != info.state()) {
                            "differs"
                        } else {
                            "ok"
                        };
                        text.push_str(&format!("  {:<width$}   {state:<8}  {}\n", proxy.proxy, info.row_words()));
                    }
                }
            }
            text.push_str(&format!("{}\n", self.agreement(host)));
        }
        if hosts.is_empty() {
            for proxy in &self.proxies {
                if let Err(why) = &proxy.sites {
                    text.push_str(&format!("{:<width$}   DOWN      {}\n", proxy.proxy, cut(why, 100)));
                }
            }
        }
        text.push_str(&self.formers_text(None));
        text.push_str(&format!("{}\n", self.next_line(None, scope)));
        text
    }

    /// The text of `azproxy site show HOST`: every server, the versions with their roots, the rollout, the grants.
    ///
    /// # Errors
    ///
    /// A refusal (2) when no server that answered has the site.
    pub fn show_text(&self, host: &str, now: u64, scope: &str) -> Result<String, Failure> {
        if !self.hosts().iter().any(|name| name == host) {
            // Only copies from the network before: they are no sites of the servers, and they are what visitors see.
            if self.formers().iter().any(|(_, former)| former.host == host) {
                return Ok(format!("{host}\n{}Next: azproxy deploy FOLDER --site {host}{}   (publishes it in the network of now)\n", self.formers_text(Some(host)), for_deploy(scope)));
            }
            let known = self.hosts();
            return Err(Failure::new(exit::REFUSED, "unknown-site", format!("no server has a site {host}{}", if known.is_empty() { String::new() } else { format!(" (the sites: {})", known.join(", ")) })));
        }
        let mut text = format!("{host}\n");
        for proxy in &self.proxies {
            text.push_str(&format!("server {}\n", proxy.proxy));
            match (&proxy.sites, Listing::row(proxy, host)) {
                (Err(why), _) => text.push_str(&format!("  could not be asked: {why}\n")),
                (Ok(_), None) => text.push_str("  no such site\n"),
                (Ok(_), Some(info)) => {
                    text.push_str(&format!("  mode       {}\n", info.mode));
                    match &info.live {
                        Some(live) => text.push_str(&format!("  live       v{} (root {})\n", live.version, live.root)),
                        None => text.push_str("  live       nothing\n"),
                    }
                    for one in &info.staged {
                        text.push_str(&format!("  staged     v{} (root {})\n", one.version, one.root));
                    }
                    if info.rollout.is_some() {
                        text.push_str(&format!("  rollout    {}\n", info.rollout_text()));
                    }
                    if info.previews.count > 0 {
                        let ends = if info.previews.last_end > now { format!("the last ends in {} min", (info.previews.last_end - now).div_ceil(60)) } else { "all ended".to_string() };
                        text.push_str(&format!("  previews   {} links, {} open, {ends}\n", info.previews.count, info.previews.open));
                    }
                    if info.live.is_some() {
                        text.push_str(&format!("  size       {}\n", bytes_text(info.bytes)));
                        if info.changed > 0 {
                            text.push_str(&format!("  changed    {}\n", ago(now, info.changed)));
                        }
                    }
                    if info.pinned {
                        text.push_str("  pinned     yes\n");
                    }
                    if info.memory_index_bytes > 0 || info.memory_body_bytes > 0 || info.app_cache_bytes > 0 {
                        text.push_str(&format!(
                            "  memory     index {}, bodies {}, cache {}\n",
                            bytes_text(info.memory_index_bytes),
                            bytes_text(info.memory_body_bytes),
                            bytes_text(info.app_cache_bytes)
                        ));
                    }
                    if let Some(certificate) = &info.certificate {
                        text.push_str(&format!("  certificate {}\n", certificate.words()));
                    }
                    if let Some(follows) = &info.follows {
                        text.push_str(&format!("  follows    {follows}\n"));
                    }
                    if let Some(problem) = &info.problem {
                        text.push_str(&format!("  PROBLEM    {problem}\n"));
                    }
                }
            }
        }
        text.push_str(&self.formers_text(Some(host)));
        text.push_str(&format!("{}\n{}\n", self.agreement(host), self.next_line(Some(host), scope)));
        Ok(text)
    }

    /// The text of `azproxy status`: one line for each server, then one sentence about how it stands. The last line is `Next:`.
    #[must_use]
    pub fn status_text(&self, network: Option<&str>, scope: &str) -> String {
        self.status_text_with(network, scope, "")
    }

    /// [`Listing::status_text`] with `extra` (whole lines: the places of the servers of a network) after the line of each server.
    #[must_use]
    pub fn status_text_with(&self, network: Option<&str>, scope: &str, extra: &str) -> String {
        let hosts = self.hosts();
        let total = self.proxies.len();
        let (_, failed) = self.answered();
        let width = self.proxies.iter().map(|proxy| proxy.proxy.chars().count()).max().unwrap_or(0).min(32);
        let address_width = self.proxies.iter().map(|proxy| proxy.address.chars().count()).max().unwrap_or(0).min(40);
        let count = |number: usize, what: &str| format!("{number} {what}{}", if number == 1 { "" } else { "s" });
        let mut text = format!("{}{}, {}\n", network.map_or_else(String::new, |name| format!("network {name}: ")), count(total, "server"), count(hosts.len(), "site"));
        for proxy in &self.proxies {
            let (state, what) = match &proxy.sites {
                Err(why) => ("DOWN", cut(why, 100)),
                Ok(sites) => {
                    let less = |info: &SiteInfo| if info.monitor.http2 == crate::http2::Said::On { "" } else { " (HTTP/2 off)" };
                    let said: Vec<String> = sites.iter().map(|info| format!("{} {}{}", info.host, info.live.as_ref().map_or_else(|| "(nothing live)".to_string(), |live| format!("v{}", live.version)), less(info))).collect();
                    let state = if sites.iter().any(needs_a_look) || !self.bare(proxy).is_empty() || proxy.disk.is_some() { "PROBLEM" } else { "ok" };
                    (state, if said.is_empty() { "no site yet".to_string() } else { said.join(", ") })
                }
            };
            text.push_str(&format!("  {:<width$}   {:<address_width$}   {state:<7}  {what}\n", proxy.proxy, proxy.address));
        }
        text.push_str(extra);
        let disagree: Vec<&String> = hosts.iter().filter(|host| !self.agrees(host)).collect();
        let hurt: Vec<&str> = self.proxies.iter().filter(|proxy| proxy.disk.is_some() || proxy.sites.as_ref().is_ok_and(|sites| sites.iter().any(needs_a_look))).map(|proxy| proxy.proxy.as_str()).collect();
        let mut closing: Vec<String> = Vec::new();
        if !failed.is_empty() {
            closing.push(format!("{} of {total} servers {} down.", failed.len(), if failed.len() == 1 { "is" } else { "are" }));
            let mut still: Vec<String> = Vec::new();
            for host in &hosts {
                let by: Vec<&str> = self.proxies.iter().filter(|proxy| Listing::row(proxy, host).is_some_and(|info| info.live.is_some())).map(|proxy| proxy.proxy.as_str()).collect();
                if !by.is_empty() {
                    still.push(format!("{host} from {}", by.join(", ")));
                }
            }
            if !still.is_empty() {
                closing.push(format!("Visitors can still load {}.", still.join("; ")));
            }
        }
        for proxy in &self.proxies {
            if let Ok(sites) = &proxy.sites {
                if sites.iter().any(needs_a_look) {
                    closing.push(look_sentence(&proxy.proxy, sites));
                }
            }
            if let Some(disk) = &proxy.disk {
                closing.push(format!("{}: {disk}.", proxy.proxy));
            }
        }
        let mut without: Option<(String, bool)> = None;
        for proxy in &self.proxies {
            let bare = self.bare(proxy);
            if let Some(first) = bare.first() {
                closing.push(format!("{} has no certificate for {}, another server has: visitors get a warning there.", proxy.proxy, bare.iter().take(MOST_REASONS).map(|(host, _)| host.as_str()).collect::<Vec<_>>().join(", ")));
                without.get_or_insert_with(|| first.clone());
            }
        }
        if !disagree.is_empty() {
            closing.push(format!("The servers do not agree about {}.", disagree.iter().map(|host| host.as_str()).collect::<Vec<_>>().join(", ")));
        }
        if closing.is_empty() && total > 0 {
            closing.push(if total == 1 { "The server is ok.".to_string() } else { format!("All {total} servers are ok.") });
        }
        if !closing.is_empty() {
            text.push_str(&format!("{}\n", closing.join(" ")));
        }
        text.push_str(&self.formers_text(None));
        let next = match (failed.first(), hurt.first(), disagree.first(), hosts.first()) {
            (Some((name, _)), _, _, _) => format!("Next: azproxy status --long {name}"),
            (None, Some(name), _, _) => format!("Next: azproxy status --long {name}"),
            (None, None, _, _) if without.is_some() => without.map_or_else(String::new, |(host, renews)| if renews { format!("Next: azproxy cert {host} --acme{scope}") } else { format!("Next: azproxy cert{scope} --site {host} --cert FILE --key FILE") }),
            (None, None, Some(_), _) => "Next: azproxy site list".to_string(),
            (None, None, None, Some(_)) => "Next: azproxy site list".to_string(),
            _ if total == 0 => "Next: azproxy install USER@HOST".to_string(),
            _ => format!("Next: azproxy deploy FOLDER --site HOST{}", for_deploy(scope)),
        };
        text.push_str(&format!("{next}\n"));
        text
    }

    /// What to type next, for `host` (the first site that needs something when none is named). `scope` is what a command that
    /// changes the servers needs to say which ones (` --network main`).
    #[must_use]
    pub fn next_line(&self, host: Option<&str>, scope: &str) -> String {
        let (_, failed) = self.answered();
        if let Some((name, _)) = failed.first() {
            return format!("Next: azproxy status --long {name}");
        }
        let hosts: Vec<String> = host.map_or_else(|| self.hosts(), |host| vec![host.to_string()]);
        for host in &hosts {
            if !self.agrees(host) {
                return format!("Next: {}", self.fix(host, scope));
            }
        }
        for host in &hosts {
            let Some(row) = self.main_row(host) else { continue };
            let live = row.live.as_ref().map(|live| live.version);
            match (&row.rollout, row.staged.last()) {
                (Some(rollout), _) if rollout.percent > 0 && rollout.percent < 100 => {
                    let step = ROLLOUT_STEPS.iter().copied().find(|step| *step > rollout.percent).unwrap_or(100);
                    let (new, old) = (rollout.new_version, rollout.old_version.or(live));
                    return format!("Next: azproxy deploy --percent {step} --site {host} --version {} --old {}{scope}   (to undo: deploy --percent 0)", new.map_or_else(|| "N".to_string(), |new| new.to_string()), old.map_or_else(|| "N".to_string(), |old| old.to_string()));
                }
                (_, Some(staged)) => {
                    let old = live.map_or_else(String::new, |live| format!(" --old {live}"));
                    return format!("Next: azproxy deploy --percent 5 --site {host} --version {}{old}{scope}", staged.version);
                }
                _ => {}
            }
        }
        match hosts.first() {
            Some(host) => format!("Next: azproxy deploy FOLDER --site {host}{}   (a new version)", for_deploy(scope)),
            None => format!("Next: azproxy deploy FOLDER --site HOST{}", for_deploy(scope)),
        }
    }

    /// The listing as JSON: every server with its rows or its reason, and for each host whether the servers agree.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let proxies: Vec<Value> = self
            .proxies
            .iter()
            .map(|proxy| match &proxy.sites {
                Ok(sites) => {
                    let mut obj = json!({ "name": proxy.proxy, "address": proxy.address, "reachable": true, "sites": sites.iter().map(SiteInfo::to_json).collect::<Vec<_>>(), "error": Value::Null });
                    if let Some(memory) = &proxy.memory {
                        obj["memory"] = memory.to_json();
                    }
                    if let Some(peers) = &proxy.peers {
                        obj["mesh"] = peers.clone();
                    }
                    if let Some(disk) = &proxy.disk {
                        obj["disk"] = json!(disk);
                    }
                    obj["before"] = former::written(&proxy.before);
                    obj
                }
                Err(why) => json!({ "name": proxy.proxy, "address": proxy.address, "reachable": false, "sites": Value::Null, "error": why }),
            })
            .collect();
        let sites: Vec<Value> = self.hosts().iter().map(|host| {
            let without: Vec<&str> = self.proxies.iter().filter(|proxy| self.bare(proxy).iter().any(|(bare, _)| bare == host)).map(|proxy| proxy.proxy.as_str()).collect();
            json!({ "host": host, "agree": self.agrees(host), "summary": self.agreement(host), "without_certificate": without })
        }).collect();
        json!({ "proxies": proxies, "sites": sites, "next": self.next_line(None, "") })
    }
}

/// Whether a row says something is wrong: a part that cannot be read, or a certificate near its end (or ended).
fn needs_a_look(info: &SiteInfo) -> bool {
    look_reason(info).is_some()
}

/// What is wrong with a row ([`needs_a_look`]): the part that cannot be read, or the words of the certificate.
fn look_reason(info: &SiteInfo) -> Option<String> {
    if let Some(problem) = &info.problem {
        return Some(problem.clone());
    }
    info.certificate.as_ref().filter(|one| one.state != "none" && (one.ended || one.failing || (one.renewal.is_none() && !one.missing() && one.days_left <= CERT_WARN_DAYS))).map(CertificateInfo::words)
}

/// The most sites that the sentence of a server that needs a look names; the rest are counted.
const MOST_REASONS: usize = 3;

/// `web1 needs a look: pages.example.org certificate 12 days: renew it.` for the sites of one server that need a look.
fn look_sentence(server: &str, sites: &[SiteInfo]) -> String {
    let reasons: Vec<String> = sites.iter().filter_map(|info| look_reason(info).map(|reason| format!("{} {}", info.host, cut(&reason, 240)))).collect();
    let more = reasons.len().saturating_sub(MOST_REASONS);
    let tail = if more > 0 { format!("; {more} more") } else { String::new() };
    format!("{server} needs a look: {}{tail}.", reasons.into_iter().take(MOST_REASONS).collect::<Vec<_>>().join("; "))
}

/// The first `max` characters of `text`, with `...` when it was longer.
fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let head: String = text.chars().take(max).collect();
    format!("{head}...")
}

/// The listing of one state folder on this computer (`azproxy site list --root DIR`). With `only`, that site and the steps of its day; when
/// the proxy does not have it, the listing is empty, and the memory of the proxy is there all the same.
///
/// # Errors
///
/// As [`collect`].
pub fn list_root(proxy: &Store, now: u64, only: Option<&str>) -> Result<Listing, Failure> {
    let label = proxy.base_root().display().to_string();
    let sites = if only.is_some_and(|host| !proxy.site_names().iter().any(|name| name == host)) { Vec::new() } else { collect(proxy, now, only)? };
    let memory = MemoryStatus::load_fresh(proxy, now).map(|status| ProxyMemory::from_status(&status));
    let mut limits = Limits::default();
    // Settings that cannot be read are said where they are applied.
    let _ = crate::control::load_limits(proxy, &mut limits);
    let disk = crate::deploykey::room::problem(proxy, &limits);
    Ok(Listing { proxies: vec![ProxySites { proxy: label, address: String::new(), sites: Ok(sites), memory, peers: crate::peers::status(proxy, now), disk, before: former::collect(proxy, now, only).map_err(|failure| failure.message) }] })
}

/// Reads what `azproxy site list --root DIR --json` printed on a server: the listing of that one proxy, plus its optional memory object.
///
/// # Errors
///
/// A failure (1) for text that is not that, or for a proxy that says it could not list its sites.
pub fn read_server_json_with_memory(text: &str) -> Result<(Vec<SiteInfo>, Option<ProxyMemory>), Failure> {
    read_server_json_whole(text).map(|answer| (answer.sites, answer.memory))
}

/// What one server answers.
#[derive(Clone, Debug)]
pub struct ServerAnswer {
    pub sites: Vec<SiteInfo>,
    pub memory: Option<ProxyMemory>,
    /// How it sees the other servers.
    pub peers: Option<Value>,
    /// That its disk is nearly full.
    pub disk: Option<String>,
    /// As in [`ProxySites`].
    pub before: Result<Vec<Former>, String>,
}

/// [`read_server_json_with_memory`] with how the proxy sees the other servers.
///
/// # Errors
///
/// As [`read_server_json_with_memory`].
pub fn read_server_json_whole(text: &str) -> Result<ServerAnswer, Failure> {
    let bad = |why: &str| Failure::new(exit::FAILED, "site-list", format!("the answer of the proxy is not a list of sites: {why}"));
    let value: Value = serde_json::from_str(text).map_err(|error| bad(&error.to_string()))?;
    let proxy = value.get("proxies").and_then(Value::as_array).and_then(|rows| rows.first()).ok_or_else(|| bad("there is no \"proxies\""))?;
    if let Some(why) = proxy.get("error").and_then(Value::as_str) {
        return Err(Failure::new(exit::FAILED, "site-list", format!("the proxy could not list its sites: {why}")));
    }
    let rows = proxy.get("sites").and_then(Value::as_array).ok_or_else(|| bad("there is no \"sites\""))?;
    let sites = rows.iter().map(|row| SiteInfo::from_json(row).ok_or_else(|| bad("a row is not a site"))).collect::<Result<Vec<_>, _>>()?;
    let memory = proxy.get("memory").filter(|v| v.is_object()).and_then(ProxyMemory::from_json);
    let peers = proxy.get("mesh").filter(|v| v.is_object()).cloned();
    let disk = proxy.get("disk").and_then(Value::as_str).map(|text| azlin_sdt::asks::written(&cut(text, 200)));
    Ok(ServerAnswer { sites, memory, peers, disk, before: former::read(proxy) })
}

/// Reads what `azproxy site list --root DIR --json` printed on a server: the listing of that one proxy.
///
/// # Errors
///
/// A failure (1) for text that is not that, or for a proxy that says it could not list its sites.
pub fn read_server_json(text: &str) -> Result<Vec<SiteInfo>, Failure> {
    read_server_json_with_memory(text).map(|(sites, _)| sites)
}

#[cfg(feature = "install")]
pub use remote_list::{list_script, listing, listing_of, scope_words, Scope};

#[cfg(feature = "install")]
mod remote_list {
    use std::path::PathBuf;

    use azdrive_cli::tools::exit::{self, Failure};
    use azworkspace_core::{
        ssh::{HostKey, SshTransport, Target},
        stalwart_plan::{sh_quote, values},
    };

    use super::ProxySites;
    use crate::{
        home::{split_login, Home},
        networks,
        remote::{pick, trust_host, Remote, SCRIPT_SECONDS},
        store::Store,
        unit::Instance,
    };

    /// Which proxies to ask.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum Scope {
        /// Every proxy installed from this computer.
        All,
        /// Every proxy of a network.
        Network(String),
        /// One proxy installed from this computer.
        Proxy(String),
        /// The state folder of a proxy that runs on this computer.
        Root(PathBuf),
    }

    /// The words that say which servers a command that changes them is for, as the next command would take them (` --network
    /// main`, ` --proxy web1`, or nothing when there is no one way to say it), and the network the servers share, when there is
    /// exactly one.
    #[must_use]
    pub fn scope_words(home: &Home, scope: &Scope, listing: &super::Listing) -> (String, Option<String>) {
        let mut common: Option<Vec<String>> = None;
        for proxy in &listing.proxies {
            let networks = crate::machines::networks_shown(home, &proxy.proxy);
            common = Some(match common {
                None => networks,
                Some(before) => before.into_iter().filter(|name| networks.contains(name)).collect(),
            });
        }
        let shared = common.and_then(|names| if names.len() == 1 { names.into_iter().next() } else { None });
        let flags = match scope {
            Scope::Network(name) => format!(" --network {name}"),
            Scope::Proxy(name) => format!(" --proxy {name}"),
            Scope::Root(root) => format!(" --root {}", root.display()),
            Scope::All => match (&shared, listing.proxies.as_slice()) {
                (Some(name), _) => format!(" --network {name}"),
                (None, [one]) => format!(" --proxy {}", one.proxy),
                _ => String::new(),
            },
        };
        let network = match scope {
            Scope::Network(name) => Some(name.clone()),
            _ => shared,
        };
        (flags, network)
    }

    /// The longest answer read from one proxy.
    pub(super) const ANSWER_MAX: usize = 256 * 1024;

    /// The script that asks the proxy of the instance for its sites, as the user it runs as.
    #[must_use]
    pub fn list_script(instance: &Instance, site: Option<&str>) -> String {
        let asked = site.map_or_else(|| "list".to_string(), |host| format!("show {}", sh_quote(host)));
        format!(
            "set -u\n\
             {as_line}\
             BIN={binary}\nROOT={root}\n\
             if [ ! -x \"$BIN\" ] || [ ! -d \"$ROOT\" ]; then echo 'AZ-ERROR=not-installed' >&2; exit 40; fi\n\
             RC=0\n\
             ERRF=$(mktemp) || ERRF=/dev/null\n\
             OUT=$($AS \"$BIN\" site {asked} --root \"$ROOT\" --json 2>\"$ERRF\") || RC=$?\n\
             echo \"AZ-RC=$RC\"\n\
             printf 'AZ-JSON=%s\\n' \"$(printf '%s' \"$OUT\" | tr -d '\\n')\"\n\
             printf 'AZ-ERR=%s\\n' \"$(head -c 2000 \"$ERRF\" | tr '\\n' ' ')\"\n\
             [ \"$ERRF\" = /dev/null ] || rm -f -- \"$ERRF\"\n",
            root = instance.root_word(),
            as_line = instance.as_line(),
            binary = instance.binary(),
        )
    }

    /// Asks one server; with `site`, for that site alone, with the five-minute steps of its day.
    fn ask(ssh: &dyn SshTransport, home: &Home, name: &str, site: Option<&str>) -> Result<super::ServerAnswer, Failure> {
        let record = home.record(name)?;
        let (user, host) = split_login(&record.login)?;
        let target = Target { host: host.to_string(), port: record.ssh_port, user: user.to_string(), key_path: record.key.clone(), known_hosts: home.known_hosts() };
        let remote = Remote::new(ssh, target);
        remote.validate()?;
        let mut never = |_: &HostKey| false;
        trust_host(ssh, home, host, record.ssh_port, None, &mut never)?;
        let output = remote.run_ok(&list_script(&record.server()?, site), SCRIPT_SECONDS, "listing the sites")?;
        let code = pick(&output, "AZ-RC").and_then(|text| text.parse::<i32>().ok()).unwrap_or(1);
        let json = values(&output.stdout, "AZ-JSON", ANSWER_MAX).into_iter().next().unwrap_or("");
        let said = values(&output.stdout, "AZ-ERR", ANSWER_MAX).into_iter().next().unwrap_or("").trim();
        answer_of_whole(code, json, said)
    }

    pub(crate) fn answer_of_whole(code: i32, json: &str, said: &str) -> Result<super::ServerAnswer, Failure> {
        match code {
            0 => super::read_server_json_whole(json).map_err(|failure| if said.is_empty() { failure } else { Failure::new(failure.exit, &failure.code, format!("{}; the program also said: {said}", failure.message)) }),
            _ => {
                let words = [said, json].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join("; ");
                Err(Failure::new(exit::FAILED, "site-list", format!("the proxy said: {}", if words.is_empty() { "nothing" } else { &words })))
            }
        }
    }

    /// The sites from the answer of [`list_script`]: the JSON on the standard output when the program ended well (a line on its
    /// standard error, such as a warning of the loader, is not part of it and is named only when the JSON does not read), else
    /// the words of its standard error.
    pub(crate) fn answer_of(code: i32, json: &str, said: &str) -> Result<Vec<super::SiteInfo>, Failure> {
        answer_of_whole(code, json, said).map(|answer| answer.sites)
    }

    /// Asks the proxies of `scope` for their sites, one after the other, and puts the answers side by side. A proxy that cannot
    /// be asked is a row with the reason; the call fails only when nothing could be tried.
    ///
    /// # Errors
    ///
    /// A refusal (2) for an unknown proxy or network, a network with no proxy, or a computer with no proxy; (64) for a site
    /// that is no host name.
    pub fn listing(ssh: &dyn SshTransport, home: &Home, scope: &Scope, site: Option<&str>, now: u64) -> Result<super::Listing, Failure> {
        if let Some(host) = site {
            if !crate::store::valid_site_name(host) {
                return Err(Failure::usage(format!("{host:?} is not a host name: use lower case letters, digits, - and . (for example pages.example.org)")));
            }
        }
        let names: Vec<String> = match scope {
            Scope::Root(root) => return super::list_root(&Store::open(root)?, now, site),
            Scope::Proxy(name) => {
                home.record(name)?;
                vec![name.clone()]
            }
            Scope::Network(network) => networks::members_of(home, network)?.members,
            Scope::All => {
                let all = home.names();
                if all.is_empty() {
                    return Err(Failure::new(exit::REFUSED, "no-proxies", "there is no proxy on this computer. Install one: azproxy install USER@HOST"));
                }
                all
            }
        };
        Ok(listing_of(ssh, home, &names, site))
    }

    /// What the servers `names` say, one after the other. One that cannot be asked is a row with the reason.
    #[must_use]
    pub fn listing_of(ssh: &dyn SshTransport, home: &Home, names: &[String], site: Option<&str>) -> super::Listing {
        let proxies = names
            .iter()
            .map(|name| {
                let (sites, memory, peers, disk, before) = match ask(ssh, home, name, site) {
                    Ok(super::ServerAnswer { sites: mut rows, memory, peers, disk, before }) => {
                        // A server that has no such site is a row that says so, not a failure.
                        if let Some(host) = site {
                            rows.retain(|info| info.host == host);
                        }
                        (Ok(rows), memory, peers, disk, before)
                    }
                    Err(failure) => (Err(failure.message.clone()), None, None, None, Err(failure.message)),
                };
                let address = home.record(name).ok().and_then(|record| split_login(&record.login).ok().map(|(_, host)| host.to_string())).unwrap_or_default();
                ProxySites { proxy: name.clone(), address, sites, memory, peers, disk, before }
            })
            .collect();
        super::Listing { proxies }
    }
}

#[cfg(test)]
#[path = "sitelist_test.rs"]
pub(crate) mod tests;

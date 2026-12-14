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
    plan::{Mode, Plan},
    site::Site,
    store::Store,
};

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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PreviewInfo {
    /// How many grants the plan holds.
    pub count: usize,
    /// How many of them have not ended.
    pub open: usize,
    /// When the last one ends, seconds since 1970; 0 for none.
    pub last_end: u64,
}

/// What the last look at the certificate of a site found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CertificateInfo {
    /// `serving`, `none` (there is no certificate yet) or `kept-old` (the file holds one that was not taken).
    pub state: String,
    /// Whole days until the certificate in use ends.
    pub days_left: u64,
    /// Whether it has ended already.
    pub ended: bool,
}

impl CertificateInfo {
    /// The words of one row: `certificate 61 days`, and what to do when it is near its end.
    #[must_use]
    pub fn words(&self) -> String {
        if self.state == "none" {
            return "no certificate yet".to_string();
        }
        if self.ended {
            return "certificate ended: renew it".to_string();
        }
        let days = if self.days_left == 1 { "1 day".to_string() } else { format!("{} days", self.days_left) };
        let kept = if self.state == "kept-old" { " (a newer file was not taken)" } else { "" };
        if self.days_left <= CERT_WARN_DAYS {
            format!("certificate {days}{kept}: renew it")
        } else {
            format!("certificate {days}{kept}")
        }
    }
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
    let mut infos = Vec::new();
    for host in names.iter().filter(|name| only.is_none_or(|only| only == name.as_str())) {
        infos.push(collect_site(&proxy.site(host)?, host, now));
    }
    Ok(infos)
}

fn collect_site(store: &Store, host: &str, now: u64) -> SiteInfo {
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
    let live = live_dir.as_ref().and_then(|dir| dir.file_name()).and_then(|name| name.to_str()).and_then(version_of_name);
    let bytes = live_dir.as_ref().map_or(0, |dir| match Site::load(dir) {
        Ok(site) => site.files().iter().map(|file| file.size).sum::<u64>(),
        Err(failure) => {
            problems.push(format!("the live version cannot be read: {}", failure.message));
            0
        }
    });
    let staged: Vec<VersionRef> = store.versions().iter().filter_map(|name| version_of_name(name)).filter(|one| live.as_ref().is_none_or(|live| one.version > live.version)).collect();
    let number = |root: &[u8; 32]| store.version_number(root);
    let rollout = plan.rollout.as_ref().map(|rollout| RolloutInfo { percent: rollout.percent, new_version: number(&rollout.new), new_root: hex(&rollout.new), old_version: rollout.old.as_ref().and_then(number), old_root: rollout.old.as_ref().map(|root| hex(root)) });
    let previews = PreviewInfo { count: plan.grants.len(), open: plan.grants.iter().filter(|grant| grant.until > now).count(), last_end: plan.grants.iter().map(|grant| grant.until).max().unwrap_or(0) };
    let follows = store.place().ok().map(|place| place.object);
    let certificate = match CertStatus::load(store) {
        Ok(Some(status)) => Some(CertificateInfo { state: status.state.word().to_string(), days_left: status.days_left(now), ended: status.not_after > 0 && status.not_after <= now }),
        Ok(None) => None,
        Err(failure) => {
            problems.push(format!("the certificate status is damaged: {}", failure.message));
            None
        }
    };
    SiteInfo {
        host: host.to_string(),
        mode: match plan.mode {
            Mode::Auto => "auto".to_string(),
            Mode::Staged => "staged".to_string(),
        },
        live,
        staged,
        rollout,
        previews,
        bytes,
        changed: if live_dir.is_some() { modified(&store.current_file()) } else { 0 },
        follows,
        certificate,
        problem: if problems.is_empty() { None } else { Some(problems.join("; ")) },
    }
}

fn version_json(version: &VersionRef) -> Value {
    json!({ "version": version.version, "root": version.root })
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
            "rollout": self.rollout.as_ref().map(|rollout| json!({
                "percent": rollout.percent,
                "new_version": rollout.new_version,
                "new_root": rollout.new_root,
                "old_version": rollout.old_version,
                "old_root": rollout.old_root,
            })),
            "previews": { "count": self.previews.count, "open": self.previews.open, "last_end": self.previews.last_end },
            "bytes": self.bytes,
            "changed": self.changed,
            "follows": self.follows,
            "certificate": self.certificate.as_ref().map(|one| json!({ "state": one.state, "days_left": one.days_left, "ended": one.ended })),
            "problem": self.problem,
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
            rollout,
            previews: PreviewInfo { count: usize::try_from(previews.get("count")?.as_u64()?).ok()?, open: usize::try_from(previews.get("open")?.as_u64()?).ok()?, last_end: previews.get("last_end")?.as_u64()? },
            bytes: value.get("bytes")?.as_u64()?,
            changed: value.get("changed")?.as_u64()?,
            follows: value.get("follows").and_then(Value::as_str).map(str::to_string),
            certificate: value.get("certificate").filter(|row| row.is_object()).and_then(|row| Some(CertificateInfo { state: row.get("state")?.as_str()?.to_string(), days_left: row.get("days_left")?.as_u64()?, ended: row.get("ended")?.as_bool()? })),
            problem: value.get("problem").and_then(Value::as_str).map(str::to_string),
        })
    }

    /// The state a visitor depends on, as one text: two proxies that serve the same have the same text.
    fn state(&self) -> String {
        let roots = |versions: &[VersionRef]| versions.iter().map(|one| one.root.as_str()).collect::<Vec<_>>().join(",");
        let rollout = self.rollout.as_ref().map_or_else(String::new, |rollout| format!("{}:{}:{}", rollout.percent, rollout.new_root, rollout.old_root.as_deref().unwrap_or("-")));
        format!("{}|{}|{}|{}|{}", self.mode, self.live.as_ref().map_or("-", |live| live.root.as_str()), roots(&self.staged), rollout, self.previews.count)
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
        if self.rollout != other.rollout {
            return Some(format!("{} where the others have {}", self.rollout_text(), other.rollout_text()));
        }
        if self.previews.count != other.previews.count {
            return Some(format!("{} preview grants where the others have {}", self.previews.count, other.previews.count));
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
        parts.join("   ")
    }

    /// What one server says in its line of `site list`: its versions, its certificate, and what is wrong with it.
    #[must_use]
    pub fn row_words(&self) -> String {
        let mut parts = vec![self.live.as_ref().map_or_else(|| "nothing live".to_string(), |live| format!("v{}", live.version))];
        parts.extend(self.staged_words(" staged"));
        if let Some(certificate) = &self.certificate {
            parts.push(certificate.words());
        }
        if let Some(problem) = &self.problem {
            parts.push(format!("PROBLEM: {problem}"));
        }
        parts.join("   ")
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

    /// The state the most servers hold for `host`: what the others are compared with.
    fn main_row(&self, host: &str) -> Option<&SiteInfo> {
        self.groups(host).0.first().map(|group| group.reference)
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
        text.push_str(&format!("{}\n{}\n", self.agreement(host), self.next_line(Some(host), scope)));
        Ok(text)
    }

    /// The text of `azproxy status`: one line for each server, then one sentence about how it stands. The last line is `Next:`.
    #[must_use]
    pub fn status_text(&self, network: Option<&str>, scope: &str) -> String {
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
                    let said: Vec<String> = sites.iter().map(|info| format!("{} {}", info.host, info.live.as_ref().map_or_else(|| "(nothing live)".to_string(), |live| format!("v{}", live.version)))).collect();
                    let state = if sites.iter().any(needs_a_look) { "PROBLEM" } else { "ok" };
                    (state, if said.is_empty() { "no site yet".to_string() } else { said.join(", ") })
                }
            };
            text.push_str(&format!("  {:<width$}   {:<address_width$}   {state:<7}  {what}\n", proxy.proxy, proxy.address));
        }
        let disagree: Vec<&String> = hosts.iter().filter(|host| !self.agrees(host)).collect();
        let hurt: Vec<&str> = self.proxies.iter().filter(|proxy| proxy.sites.as_ref().is_ok_and(|sites| sites.iter().any(needs_a_look))).map(|proxy| proxy.proxy.as_str()).collect();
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
        if !hurt.is_empty() {
            closing.push(format!("{} {} a look.", hurt.join(", "), if hurt.len() == 1 { "needs" } else { "need" }));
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
        let next = match (failed.first(), hurt.first(), disagree.first(), hosts.first()) {
            (Some((name, _)), _, _, _) => format!("Next: azproxy status --long {name}"),
            (None, Some(name), _, _) => format!("Next: azproxy status --long {name}"),
            (None, None, Some(_), _) => "Next: azproxy site list".to_string(),
            (None, None, None, Some(_)) => "Next: azproxy site list".to_string(),
            _ if total == 0 => "Next: azproxy install --ssh USER@HOST".to_string(),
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
                return format!("Next: azproxy deploy FOLDER --site {host}{}   (the same version again; a server that is behind takes it)", for_deploy(scope));
            }
        }
        for host in &hosts {
            let Some(row) = self.main_row(host) else { continue };
            let live = row.live.as_ref().map(|live| live.version);
            match (&row.rollout, row.staged.last()) {
                (Some(rollout), _) if rollout.percent > 0 && rollout.percent < 100 => {
                    let step = ROLLOUT_STEPS.iter().copied().find(|step| *step > rollout.percent).unwrap_or(100);
                    let (new, old) = (rollout.new_version, rollout.old_version.or(live));
                    return format!("Next: azproxy rollout {step} --site {host} --version {} --old {}{scope}   (to undo: rollout 0)", new.map_or_else(|| "N".to_string(), |new| new.to_string()), old.map_or_else(|| "N".to_string(), |old| old.to_string()));
                }
                (_, Some(staged)) => {
                    let old = live.map_or_else(String::new, |live| format!(" --old {live}"));
                    return format!("Next: azproxy rollout 5 --site {host} --version {}{old}{scope}", staged.version);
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
                Ok(sites) => json!({ "name": proxy.proxy, "address": proxy.address, "reachable": true, "sites": sites.iter().map(SiteInfo::to_json).collect::<Vec<_>>(), "error": Value::Null }),
                Err(why) => json!({ "name": proxy.proxy, "address": proxy.address, "reachable": false, "sites": Value::Null, "error": why }),
            })
            .collect();
        let sites: Vec<Value> = self.hosts().iter().map(|host| json!({ "host": host, "agree": self.agrees(host), "summary": self.agreement(host) })).collect();
        json!({ "proxies": proxies, "sites": sites, "next": self.next_line(None, "") })
    }
}

/// Whether a row says something is wrong: a part that cannot be read, or a certificate near its end (or ended).
fn needs_a_look(info: &SiteInfo) -> bool {
    info.problem.is_some() || info.certificate.as_ref().is_some_and(|one| one.state != "none" && (one.ended || one.days_left <= CERT_WARN_DAYS))
}

/// The first `max` characters of `text`, with `...` when it was longer.
fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let head: String = text.chars().take(max).collect();
    format!("{head}...")
}

/// The listing of one state folder on this computer (`azproxy site list --root DIR`).
///
/// # Errors
///
/// As [`collect`].
pub fn list_root(proxy: &Store, now: u64, only: Option<&str>) -> Result<Listing, Failure> {
    let label = proxy.root().display().to_string();
    let mut sites = collect(proxy, now, None)?;
    if let Some(host) = only {
        sites.retain(|info| info.host == host);
    }
    Ok(Listing { proxies: vec![ProxySites { proxy: label, address: String::new(), sites: Ok(sites) }] })
}

/// Reads what `azproxy site list --root DIR --json` printed on a server: the listing of that one proxy.
///
/// # Errors
///
/// A failure (1) for text that is not that, or for a proxy that says it could not list its sites.
pub fn read_server_json(text: &str) -> Result<Vec<SiteInfo>, Failure> {
    let bad = |why: &str| Failure::new(exit::FAILED, "site-list", format!("the answer of the proxy is not a list of sites: {why}"));
    let value: Value = serde_json::from_str(text).map_err(|error| bad(&error.to_string()))?;
    let proxy = value.get("proxies").and_then(Value::as_array).and_then(|rows| rows.first()).ok_or_else(|| bad("there is no \"proxies\""))?;
    if let Some(why) = proxy.get("error").and_then(Value::as_str) {
        return Err(Failure::new(exit::FAILED, "site-list", format!("the proxy could not list its sites: {why}")));
    }
    let rows = proxy.get("sites").and_then(Value::as_array).ok_or_else(|| bad("there is no \"sites\""))?;
    rows.iter().map(|row| SiteInfo::from_json(row).ok_or_else(|| bad("a row is not a site"))).collect()
}

#[cfg(feature = "install")]
pub use remote_list::{list_script, listing, scope_words, Scope};

#[cfg(feature = "install")]
mod remote_list {
    use std::path::PathBuf;

    use azdrive_cli::tools::exit::{self, Failure};
    use azworkspace_core::{
        ssh::{HostKey, SshTransport, Target},
        stalwart_plan::{sh_quote, values},
    };

    use super::{read_server_json, ProxySites};
    use crate::{
        home::{split_login, Home},
        networks,
        remote::{pick, trust_host, Remote, SCRIPT_SECONDS},
        store::Store,
        unit::{Instance, BINARY_PATH},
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
            let networks = crate::machines::networks_of(home, &proxy.proxy);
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
    const ANSWER_MAX: usize = 256 * 1024;

    /// The script that asks the proxy of the instance for its sites, as the user it runs as.
    #[must_use]
    pub fn list_script(instance: &Instance, site: Option<&str>) -> String {
        let (root, user) = (instance.root(), instance.user());
        let only = site.map_or_else(String::new, |host| format!(" --site {}", sh_quote(host)));
        format!(
            "set -u\n\
             if [ \"$(id -u)\" = 0 ]; then AS='runuser -u {user} --'; else AS='sudo -n -u {user}'; fi\n\
             BIN={BINARY_PATH}\nROOT={root}\n\
             if [ ! -x \"$BIN\" ] || [ ! -d \"$ROOT\" ]; then echo 'AZ-ERROR=not-installed' >&2; exit 40; fi\n\
             RC=0\n\
             OUT=$($AS \"$BIN\" site list --root \"$ROOT\" --json{only} 2>&1) || RC=$?\n\
             echo \"AZ-RC=$RC\"\n\
             printf 'AZ-JSON=%s\\n' \"$(printf '%s' \"$OUT\" | tr -d '\\n')\"\n",
            root = sh_quote(&root),
        )
    }

    fn ask(ssh: &dyn SshTransport, home: &Home, name: &str) -> Result<Vec<super::SiteInfo>, Failure> {
        let record = home.record(name)?;
        let (user, host) = split_login(&record.login)?;
        let target = Target { host: host.to_string(), port: record.ssh_port, user: user.to_string(), key_path: record.key.clone(), known_hosts: home.known_hosts() };
        let remote = Remote::new(ssh, target);
        remote.validate()?;
        let mut never = |_: &HostKey| false;
        trust_host(ssh, home, host, record.ssh_port, None, &mut never)?;
        let output = remote.run_ok(&list_script(&record.server()?, None), SCRIPT_SECONDS, "listing the sites")?;
        let code = pick(&output, "AZ-RC").and_then(|text| text.parse::<i32>().ok()).unwrap_or(1);
        let json = values(&output.stdout, "AZ-JSON", ANSWER_MAX).into_iter().next().unwrap_or("");
        match code {
            0 => read_server_json(json),
            _ => Err(Failure::new(exit::FAILED, "site-list", format!("the proxy said: {}", if json.is_empty() { "nothing" } else { json }))),
        }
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
            Scope::Root(root) => return super::list_root(&Store::new(std::path::absolute(root).map_err(|error| Failure::io(&root.display().to_string(), &error))?), now, site),
            Scope::Proxy(name) => {
                home.record(name)?;
                vec![name.clone()]
            }
            Scope::Network(network) => networks::members_of(home, network)?.members,
            Scope::All => {
                let all = home.names();
                if all.is_empty() {
                    return Err(Failure::new(exit::REFUSED, "no-proxies", "there is no proxy on this computer. Install one: azproxy install --ssh USER@HOST"));
                }
                all
            }
        };
        let proxies = names
            .into_iter()
            .map(|name| {
                let sites = ask(ssh, home, &name).map(|mut rows| {
                    // A server that has no such site is a row that says so, not a failure.
                    if let Some(host) = site {
                        rows.retain(|info| info.host == host);
                    }
                    rows
                });
                let sites = sites.map_err(|failure| failure.message);
                let address = home.record(&name).ok().and_then(|record| split_login(&record.login).ok().map(|(_, host)| host.to_string())).unwrap_or_default();
                ProxySites { proxy: name, address, sites }
            })
            .collect();
        Ok(super::Listing { proxies })
    }
}

#[cfg(test)]
#[path = "sitelist_test.rs"]
mod tests;

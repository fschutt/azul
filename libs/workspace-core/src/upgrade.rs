//! The upgrade card of the Servers page, read only: which version is installed, which one Azlin
//! approved ([`crate::stalwart_approved`]), whether the installed one has known holes, what the operating system waits for,
//! how long the certificate lasts. The upgrade itself is [`crate::upgrade_run`].
//!
//! The app upgrades to the approved version and to no other. The newest version of the project is asked as well, to say that
//! one is out that Azlin has not checked yet. It comes from the project's public releases (the GitHub releases API for the
//! Stalwart repository), asked from the user's computer with a conditional request (`ETag`), so a
//! repeat costs nothing and nothing about the user is sent. The page asks when it opens and then at
//! most every six hours. **Offline is not an error**: the card shows the last answer in grey with
//! "last checked 3 days ago".
//!
//! "Read the notes first" is set when the release text has the heading "Upgrade instructions",
//! when the words "breaking" or "migration" appear in it, or when the major number changes. That
//! rule is ours and is not checked on more than the latest releases.

use azlin_known::{
    script::{Answers, ASK, NOT_THERE},
    Read, Why,
};
use azul_storage::transport::{CallLimits, ExpectedBody, HttpCall, Method, RequestTimeout, Transport};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{fmt, time::Duration};

use crate::{
    checks::Level,
    cloudflare::Endpoints,
    limits::Limits,
    stalwart_approved::Approved,
    stalwart_holes::Severity,
    words::Words,
};

/// The public release list of the Stalwart repository (the newest one that is no draft and no
/// pre-release).
pub const RELEASES_API: &str = "https://api.github.com/repos/stalwartlabs/stalwart/releases/latest";
/// The page looks again after this many seconds while it stays open.
pub const ASK_EVERY_SECS: i64 = 6 * 3600;
/// The release text that is read, in bytes. A longer one is cut.
pub const MAX_NOTES_BYTES: usize = 64 * 1024;
/// A certificate with fewer days left than this is a warning.
pub const CERT_WARN_DAYS: i64 = 14;

/// A version of three numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// The first `major.minor.patch` in a text: `v1.2.4`, `stalwart 1.2.4`, `azdrive 0.3.1-beta`.
#[must_use]
pub fn parse_version(text: &str) -> Option<Version> {
    text.split(|c: char| !(c.is_ascii_digit() || c == '.')).find_map(|token| {
        let mut numbers = token.split('.').filter(|n| !n.is_empty()).map(|n| if n.len() <= 4 { n.parse::<u32>().ok() } else { None });
        let (major, minor, patch) = (numbers.next()??, numbers.next()??, numbers.next()??);
        Some(Version { major, minor, patch })
    })
}

/// The newest release the project published.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Newest {
    /// The tag (`v1.2.5`).
    pub tag: String,
    pub version: Version,
    /// The date, `2026-12-05`.
    pub published: Option<String>,
    /// The page of the release notes ("What changed").
    pub notes_url: String,
    /// The text says to read it first (heading, or the words breaking or migration).
    pub notes_first: bool,
}

/// What the app keeps of the last answer: the `ETag`, when it was asked, and the answer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseCache {
    pub etag: Option<String>,
    /// Seconds since 1970 of the last successful answer.
    pub checked_at: i64,
    pub newest: Option<Newest>,
}

/// How the last attempt went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefreshState {
    /// A new answer.
    Fresh,
    /// `304`: the answer of the cache is still the newest.
    Unchanged,
    /// Nothing could be asked: the cache stays as it was. Never shown as an error.
    Offline(Words),
}

/// The cache after an attempt, and how the attempt went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refresh {
    pub cache: ReleaseCache,
    pub state: RefreshState,
}

/// Whether the page asks now: it has never asked, or its page has just been opened, or six hours
/// have passed.
#[must_use]
pub fn due(cache: Option<&ReleaseCache>, now: i64, page_just_opened: bool) -> bool {
    match cache {
        None => true,
        Some(_) if page_just_opened => true,
        Some(c) => now.saturating_sub(c.checked_at) >= ASK_EVERY_SECS,
    }
}

/// The date part of `2026-12-05T10:00:00Z`.
fn date_of(text: &str) -> Option<String> {
    let day = text.trim().get(..10)?;
    let bytes = day.as_bytes();
    let shape = bytes.iter().enumerate().all(|(i, b)| if i == 4 || i == 7 { *b == b'-' } else { b.is_ascii_digit() });
    shape.then(|| day.to_string())
}

/// Whether the release text asks to be read before the upgrade.
#[must_use]
pub fn notes_say_read_first(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let heading = lower.lines().any(|line| line.trim_start().starts_with('#') && line.contains("upgrade instructions"));
    heading || lower.contains("breaking") || lower.contains("migration")
}

/// The newest release from the answer of the releases API.
fn read_release(body: &[u8]) -> Option<Newest> {
    let value: Value = serde_json::from_slice(body).ok()?;
    if value.get("draft").and_then(Value::as_bool) == Some(true) || value.get("prerelease").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let tag = value.get("tag_name")?.as_str()?.trim().to_string();
    let version = parse_version(&tag)?;
    if tag.len() > 32 || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')) {
        return None;
    }
    let notes_url = value
        .get("html_url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|u| u.starts_with("https://github.com/") && u.bytes().all(|b| b.is_ascii_graphic()))
        .map_or_else(|| format!("https://github.com/stalwartlabs/stalwart/releases/tag/{tag}"), str::to_string);
    let text = value.get("body").and_then(Value::as_str).unwrap_or_default();
    let (text, _) = crate::limits::cap_bytes(text.as_bytes(), MAX_NOTES_BYTES);
    Some(Newest {
        tag,
        version,
        published: value.get("published_at").and_then(Value::as_str).and_then(date_of),
        notes_url,
        notes_first: notes_say_read_first(&String::from_utf8_lossy(text)),
    })
}

/// Asks for the newest release. A failure never loses the last answer: `previous` stays in the
/// cache and the state says `Offline`.
#[must_use]
pub fn refresh(http: &dyn Transport, endpoints: &Endpoints, url: &str, previous: Option<&ReleaseCache>, now: i64, limits: &Limits) -> Refresh {
    let keep = previous.cloned().unwrap_or_default();
    let offline = |why: Words| Refresh { cache: keep.clone(), state: RefreshState::Offline(why) };
    if !endpoints.allows(url) {
        return offline(Words::new("azworkspace-upgrade-url-refused"));
    }
    let mut headers = vec![
        ("Accept".to_string(), "application/vnd.github+json".to_string()),
        ("X-GitHub-Api-Version".to_string(), "2022-11-28".to_string()),
        ("User-Agent".to_string(), "azlin-workspace".to_string()),
    ];
    if let Some(etag) = previous.and_then(|p| p.etag.as_deref()).filter(|e| !e.is_empty() && e.bytes().all(|b| b.is_ascii_graphic() || b == b' ')) {
        headers.push(("If-None-Match".to_string(), etag.to_string()));
    }
    let call = HttpCall {
        method: Method::Get,
        url: url.to_string(),
        headers,
        body: Vec::new(),
        content_type: String::new(),
        limits: CallLimits { timeout: RequestTimeout::Overall(Duration::from_secs(15)), answer: ExpectedBody::Json { max: limits.web_answer_bytes as u64 } },
    };
    let reply = match http.send(&call) {
        Ok(reply) => reply,
        Err(_) => return offline(Words::new("azworkspace-upgrade-offline")),
    };
    match reply.status {
        304 if previous.is_some() => Refresh { cache: ReleaseCache { checked_at: now, ..keep.clone() }, state: RefreshState::Unchanged },
        200 => match read_release(&reply.body) {
            Some(newest) => {
                let etag = reply.header("etag").map(|e| e.trim().to_string()).filter(|e| !e.is_empty() && e.len() <= 200);
                Refresh { cache: ReleaseCache { etag, checked_at: now, newest: Some(newest) }, state: RefreshState::Fresh }
            }
            None => offline(Words::new("azworkspace-upgrade-unreadable")),
        },
        403 | 429 => offline(Words::new("azworkspace-upgrade-rate-limited")),
        status => offline(Words::new("azworkspace-upgrade-status").arg("status", status)),
    }
}

/// The script that reads what the card needs from the server. It changes nothing and needs no
/// privilege. `None` when `mail_host` is not a host name (it is written into the script).
#[must_use]
pub fn facts_script(mail_host: &str) -> Option<String> {
    let fine = !mail_host.is_empty() && mail_host.len() <= 253 && mail_host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
    if !fine {
        return None;
    }
    Some(format!(
        r#"{ASK}version_of() {{
  [ -e "$1" ] || return {NOT_THERE}
  V=$("$@") || return
  printf '%s\n' "$V" | head -n 1
}}
updates() {{
  command -v apt-get >/dev/null || return {NOT_THERE}
  # with empty package lists apt reports 0 updates and exits with 0, so check that the lists exist
  [ -n "$(find /var/lib/apt/lists -maxdepth 1 -name '*Release')" ] || return 45
  LIST=$(apt list --upgradable) || return
  printf '%s\n' "$LIST" | awk '/\// {{ total++; if (tolower($0) ~ /security/) security++ }} END {{ print total + 0; print security + 0 }}'
}}
restart() {{
  # this file exists only on systems with apt
  command -v apt-get >/dev/null || return {NOT_THERE}
  if [ -f /var/run/reboot-required ]; then echo needed; else echo not-needed; fi
}}
certificate() {{
  SHOWN=$(echo | timeout 10 openssl s_client -connect 127.0.0.1:443 -servername {mail_host}) || return
  printf '%s\n' "$SHOWN" | openssl x509 -noout -enddate
}}
ask stalwart version_of /opt/stalwart/bin/stalwart --version
ask azdrive version_of /usr/local/bin/azdrive version
ask updates updates
ask restart restart
ask certificate certificate
"#
    ))
}

/// The number of packages with an update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Updates {
    pub total: u64,
    pub security: u64,
}

/// Whether the server needs a restart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restart {
    Needed,
    NotNeeded,
}

/// The facts a server reported. Each one can be unknown on its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerFacts {
    pub stalwart: Read<Version>,
    /// `azdrive`, the one program of the mail-to-drive path (both its sides).
    pub drive: Read<Version>,
    /// Packages that can be upgraded. [`Read::NotThere`] on a system without `apt`.
    pub updates: Read<Updates>,
    pub restart: Read<Restart>,
    /// When the certificate on port 443 ends, in seconds since 1970.
    pub cert_end: Read<i64>,
}

/// Parses the output of [`facts_script`].
#[must_use]
pub fn parse_facts(stdout: &str) -> ServerFacts {
    let said = Answers::of(stdout);
    let known = |value: Option<_>| value.map_or(Read::NotKnown(Why::Unreadable), Read::Known);
    let count = |text: &str| text.trim().parse::<u64>().ok();
    ServerFacts {
        stalwart: said.line("stalwart").and_then(|line| known(parse_version(line))),
        drive: said.line("azdrive").and_then(|line| known(parse_version(line))),
        updates: said.lines("updates").and_then(|lines| match lines[..] {
            [total, security] => match (count(total), count(security)) {
                (Some(total), Some(security)) => Read::Known(Updates { total, security }),
                (None, _) | (_, None) => Read::NotKnown(Why::Unreadable),
            },
            _ => Read::NotKnown(Why::Unreadable),
        }),
        restart: said.line("restart").and_then(|line| match line {
            "needed" => Read::Known(Restart::Needed),
            "not-needed" => Read::Known(Restart::NotNeeded),
            _ => Read::NotKnown(Why::Unreadable),
        }),
        cert_end: said.line("certificate").and_then(|line| match line.strip_prefix("notAfter=").and_then(parse_not_after) {
            Some(end) => Read::Known(end),
            None => Read::NotKnown(Why::Unreadable),
        }),
    }
}

/// `Mar  9 10:00:00 2027 GMT` (the `notAfter` of openssl) as seconds since 1970.
#[must_use]
pub fn parse_not_after(text: &str) -> Option<i64> {
    let mut parts = text.split_whitespace();
    let name = parts.next()?.to_ascii_lowercase();
    let month = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"].iter().position(|m| name.starts_with(m))?;
    let day: i64 = parts.next()?.parse().ok()?;
    let mut clock = parts.next()?.split(':');
    let (hour, minute, second): (i64, i64, i64) = (clock.next()?.parse().ok()?, clock.next()?.parse().ok()?, clock.next()?.parse().ok()?);
    let year: i64 = parts.next()?.parse().ok()?;
    if !(1..=31).contains(&day) || !(0..24).contains(&hour) || !(0..60).contains(&minute) || !(0..61).contains(&second) || !(1970..=9999).contains(&year) {
        return None;
    }
    Some(days_from_civil(year, month as i64 + 1, day) * 86_400 + hour * 3600 + minute * 60 + second)
}

/// Days from 1970-01-01 to a civil date (proleptic Gregorian).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = (if year >= 0 { year } else { year - 399 }) / 400;
    let year_of_era = year - era * 400;
    let month_from_march = (month + 9) % 12;
    let day_of_year = (153 * month_from_march + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Where the installed version stands against the newest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpgradeState {
    /// The installed version is the approved one.
    Current,
    /// The approved one is newer.
    Available,
    /// The installed one is newer than the approved one (a build of the owner).
    Ahead,
    /// Not enough is known: nothing installed.
    Unknown,
}

/// One line of the card with its level (green, yellow, red as the page paints it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardLine {
    pub words: Words,
    pub level: Level,
}

/// How fresh the answer about the newest version is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Freshness {
    /// Never asked.
    Never,
    /// Asked just now.
    Current,
    /// The last answer is this old, the last try failed: grey, with "last checked ... ago".
    LastChecked { seconds_ago: i64 },
}

/// The card of one server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpgradeCard {
    pub installed: Option<Version>,
    /// The approved release, the one an upgrade goes to.
    pub newest: Option<Newest>,
    /// "Security update": the installed version has known holes that the approved one has not.
    pub security: Option<CardLine>,
    pub state: UpgradeState,
    /// "Stalwart 1.2.4 installed. 1.2.5 is available."
    pub headline: Words,
    /// "What changed": the notes page.
    pub notes_url: Option<String>,
    /// The date of the release.
    pub released: Option<String>,
    /// The yellow tag "Read the notes first".
    pub notes_first: bool,
    /// A later "Upgrade" button needs a tick "I read the notes".
    pub needs_tick: bool,
    /// "Azlin has tested versions up to 1.3.2. The newest one is not tested yet."
    pub untested: Option<Words>,
    pub freshness: Freshness,
    /// The program of the mail-to-drive path, with its version.
    pub programs: Vec<CardLine>,
    /// Operating system updates, restart, certificate.
    pub system: Vec<CardLine>,
}

/// The approved release as the card shows it: the date and the "read first" mark come from the last answer when that is the same
/// release.
fn approved_release(refresh: &Refresh, approved: &Approved) -> Option<Newest> {
    let tag = &approved.release.stalwart;
    let same = refresh.cache.newest.as_ref().filter(|n| n.tag == *tag);
    Some(Newest {
        tag: tag.clone(),
        version: approved.version()?,
        published: same.and_then(|n| n.published.clone()),
        notes_url: format!("https://github.com/stalwartlabs/stalwart/releases/tag/{tag}"),
        notes_first: same.is_some_and(|n| n.notes_first),
    })
}

/// The line of a version with known holes: how many the approved version closes, red when one of them is serious.
#[must_use]
pub fn security_line(approved: &Approved, installed: Version) -> Option<CardLine> {
    let goal = approved.version().filter(|goal| *goal > installed)?;
    let closed: Vec<_> = approved.holes_of(installed).into_iter().filter(|hole| !hole.is_in(goal)).collect();
    let serious = closed.iter().any(|hole| hole.severity == Severity::Serious);
    let words = Words::new("azworkspace-upgrade-security").arg("installed", installed).arg("newest", goal).arg("count", closed.len());
    (!closed.is_empty()).then_some(CardLine { words, level: if serious { Level::Fail } else { Level::Warn } })
}

/// The card from the last answer about the newest release, the approved release, what the server said, and the clock.
/// `renews_by_itself`: the server asks for its own certificate (the certificate step is done).
#[must_use]
pub fn card(refresh: &Refresh, approved: &Approved, facts: Option<&ServerFacts>, now: i64, renews_by_itself: bool) -> UpgradeCard {
    let installed = facts.and_then(|f| match f.stalwart {
        Read::Known(version) => Some(version),
        Read::NotThere | Read::NotKnown(_) => None,
    });
    let newest = approved_release(refresh, approved);
    let state = match (installed, &newest) {
        (Some(have), Some(n)) if have < n.version => UpgradeState::Available,
        (Some(have), Some(n)) if have > n.version => UpgradeState::Ahead,
        (Some(_), Some(_)) => UpgradeState::Current,
        _ => UpgradeState::Unknown,
    };
    let headline = match (installed, &newest, state) {
        (Some(have), Some(n), UpgradeState::Available) => Words::new("azworkspace-upgrade-available").arg("installed", have).arg("newest", n.version),
        (Some(have), _, UpgradeState::Current) => Words::new("azworkspace-upgrade-current").arg("installed", have),
        (Some(have), _, UpgradeState::Ahead) => Words::new("azworkspace-upgrade-ahead").arg("installed", have),
        (Some(have), None, _) => Words::new("azworkspace-upgrade-newest-unknown").arg("installed", have),
        (None, _, _) => Words::new("azworkspace-upgrade-installed-unknown"),
        (Some(have), Some(_), UpgradeState::Unknown) => Words::new("azworkspace-upgrade-newest-unknown").arg("installed", have),
    };
    let major_changes = matches!((installed, &newest), (Some(have), Some(n)) if n.version.major != have.major);
    let notes_first = state == UpgradeState::Available && (major_changes || newest.as_ref().is_some_and(|n| n.notes_first));
    let untested = match (&refresh.cache.newest, approved.version()) {
        (Some(n), Some(tested)) if n.version > tested => Some(Words::new("azworkspace-upgrade-untested").arg("tested", tested)),
        _ => None,
    };
    let freshness = match (&refresh.state, refresh.cache.checked_at) {
        (RefreshState::Fresh | RefreshState::Unchanged, _) => Freshness::Current,
        (RefreshState::Offline(_), 0) => Freshness::Never,
        (RefreshState::Offline(_), at) => Freshness::LastChecked { seconds_ago: now.saturating_sub(at).max(0) },
    };
    let mut programs = Vec::new();
    if let Some(f) = facts {
        let line = |key: &str, level| CardLine { words: Words::new(key).arg("name", "azdrive"), level };
        programs.push(match f.drive {
            Read::Known(v) => CardLine { words: Words::new("azworkspace-upgrade-program").arg("name", "azdrive").arg("version", v), level: Level::Ok },
            Read::NotThere => line("azworkspace-upgrade-program-missing", Level::Ok),
            Read::NotKnown(_) => line("azworkspace-upgrade-program-unknown", Level::Warn),
        });
    }
    UpgradeCard {
        notes_url: newest.as_ref().map(|n| n.notes_url.clone()),
        released: newest.as_ref().and_then(|n| n.published.clone()),
        needs_tick: notes_first,
        security: installed.and_then(|have| security_line(approved, have)),
        installed,
        newest,
        state,
        headline,
        notes_first,
        untested,
        freshness,
        programs,
        system: facts.map(|f| system_lines(f, now, renews_by_itself)).unwrap_or_default(),
    }
}

/// Operating system updates, the restart, the certificate.
fn system_lines(facts: &ServerFacts, now: i64, renews_by_itself: bool) -> Vec<CardLine> {
    let mut out = Vec::new();
    let line = |key: &str, level| CardLine { words: Words::new(key), level };
    match facts.updates {
        Read::Known(Updates { total: 0, security: _ }) => out.push(line("azworkspace-upgrade-updates-none", Level::Ok)),
        Read::Known(Updates { total, security }) => {
            let level = if security > 0 { Level::Warn } else { Level::Ok };
            out.push(CardLine { words: Words::new("azworkspace-upgrade-updates").arg("total", total).arg("security", security), level });
        }
        Read::NotThere | Read::NotKnown(_) => out.push(line("azworkspace-upgrade-updates-unknown", Level::Warn)),
    }
    match facts.restart {
        Read::Known(Restart::Needed) => out.push(line("azworkspace-upgrade-restart-needed", Level::Warn)),
        // for a system without apt the line above already says that this is unknown
        Read::Known(Restart::NotNeeded) | Read::NotThere => {}
        Read::NotKnown(_) => out.push(line("azworkspace-upgrade-restart-unknown", Level::Warn)),
    }
    let end = match facts.cert_end {
        Read::Known(end) => Some(end),
        Read::NotThere | Read::NotKnown(_) => {
            out.push(line("azworkspace-upgrade-cert-unknown", Level::Warn));
            None
        }
    };
    if let Some(end) = end {
        let days = (end - now).div_euclid(86_400);
        let (key, level) = if end <= now {
            ("azworkspace-upgrade-cert-expired", Level::Fail)
        } else if days < CERT_WARN_DAYS {
            ("azworkspace-upgrade-cert-days", Level::Warn)
        } else {
            ("azworkspace-upgrade-cert-days", Level::Ok)
        };
        let mut words = Words::new(key);
        if end > now {
            words = words.arg("days", days);
        }
        out.push(CardLine { words, level });
        if renews_by_itself && end > now {
            out.push(CardLine { words: Words::new("azworkspace-upgrade-cert-renews"), level: Level::Ok });
        }
    }
    out
}

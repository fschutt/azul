//! What a visitor who has not signed in gets of a site. `azproxy access set` says it of each server: settings can name the wrong path, and only the
//! server that runs knows what it gives to a stranger. It is asked by a request like any other, at the address where the proxy of that server
//! answers. Nothing here concludes it from the settings.

use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    thread::sleep,
    time::{Duration, Instant},
};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{access::Access as Rule, pattern::Pattern};

use super::access::{self, Mode, Settings};
use crate::{
    commands,
    http::encode_path,
    service_state::{ServiceState, Word},
    store::Store,
};

/// The text of a site that nobody gets into.
pub const CLOSED: &str = "this site is closed for the moment";
/// How long the proxy may take until it has read new settings; it looks each second.
const TAKEN_WAIT: Duration = Duration::from_secs(20);
/// The seconds that one answer may take.
const ANSWER_SECONDS: u64 = 10;

/// What the settings and the version that is live say of a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wants {
    /// Only who has signed in gets it.
    SignIn,
    /// Everybody gets it.
    Nothing,
}

/// What the server answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gets {
    /// The sign-in.
    SignIn,
    /// Nothing: the path is closed, and nobody can sign in.
    Closed,
    /// What the site answers there, with this status: nothing held the visitor up.
    Site(u16),
    /// The answer comes before the question who he is, with this status: the site is paused, or it was asked too often.
    Unsaid(u16),
}

impl Gets {
    /// Reads an answer: its status and its first bytes.
    #[must_use]
    pub fn of(status: u16, text: &str) -> Gets {
        match status {
            401 if text.contains("{\"error\":\"sign-in\"}") => Gets::SignIn,
            503 if text.contains(CLOSED) => Gets::Closed,
            429 => Gets::Unsaid(status),
            503 if text.split("\r\n\r\n").next().is_some_and(|head| head.contains(crate::pause::PAUSED_HEADER)) => Gets::Unsaid(status),
            _ => Gets::Site(status),
        }
    }
}

/// One path that a server was asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    pub path: String,
    pub wants: Wants,
    pub gets: Gets,
}

impl Asked {
    /// Whether everybody gets a path that is only for who has signed in.
    #[must_use]
    pub fn is_open(&self) -> bool {
        match (self.wants, self.gets) {
            (Wants::SignIn, Gets::Site(_)) => true,
            (Wants::SignIn, Gets::SignIn | Gets::Closed | Gets::Unsaid(_)) | (Wants::Nothing, Gets::SignIn | Gets::Closed | Gets::Site(_) | Gets::Unsaid(_)) => false,
        }
    }

    /// The line for the owner's computer: `sign-in site 200 /members/`.
    #[must_use]
    pub fn line(&self) -> String {
        let wants = match self.wants {
            Wants::SignIn => "sign-in",
            Wants::Nothing => "nothing",
        };
        match self.gets {
            Gets::SignIn => format!("{wants} sign-in 401 {}", self.path),
            Gets::Closed => format!("{wants} closed 503 {}", self.path),
            Gets::Site(status) => format!("{wants} site {status} {}", self.path),
            Gets::Unsaid(status) => format!("{wants} unsaid {status} {}", self.path),
        }
    }

    /// Reads a line of [`Asked::line`]; `None` for one that this program does not know.
    #[must_use]
    pub fn read(line: &str) -> Option<Asked> {
        let mut words = line.splitn(4, ' ');
        let wants = match words.next()? {
            "sign-in" => Wants::SignIn,
            "nothing" => Wants::Nothing,
            _ => return None,
        };
        let gets = match (words.next()?, words.next()?.parse::<u16>().ok()?) {
            ("sign-in", _) => Gets::SignIn,
            ("closed", _) => Gets::Closed,
            ("site", status) => Gets::Site(status),
            ("unsaid", status) => Gets::Unsaid(status),
            (_, _) => return None,
        };
        words.next().filter(|path| path.starts_with('/')).map(|path| Asked { path: path.to_string(), wants, gets })
    }

    /// The same for a person.
    #[must_use]
    pub fn words(&self) -> String {
        let gets = match self.gets {
            Gets::SignIn => "the sign-in".to_string(),
            Gets::Closed => "nothing, and nobody can sign in (503)".to_string(),
            Gets::Site(status) => format!("what the site answers ({status})"),
            Gets::Unsaid(429) => "not known, the site was asked too often just now (429)".to_string(),
            Gets::Unsaid(status) => format!("not known while the site is paused ({status})"),
        };
        let but = if self.is_open() { ", although it asks for a sign-in" } else { "" };
        format!("a visitor who has not signed in gets at {}: {gets}{but}", self.path)
    }
}

/// A path that `pattern` covers: `/members/` for `/members/*`, `/x.php` for `*.php`.
fn sample(pattern: &str) -> String {
    let filled = pattern.split('/').map(|part| if part.starts_with(':') { "x" } else { part }).collect::<Vec<_>>().join("/");
    filled.strip_prefix('*').map_or_else(|| filled.trim_end_matches('*').to_string(), |end| format!("/x{end}"))
}

/// What to ask for: the front page, and a path of each pattern that needs a sign-in. The statements of the database are no page: a request
/// without one of them says nothing of who may send it.
fn paths(settings: Option<&Settings>, rule: Option<&Rule>) -> Vec<(String, Wants)> {
    let mut patterns: Vec<String> = settings.filter(|settings| settings.mode != Mode::Anonymous).map(|settings| settings.require.patterns()).unwrap_or_default();
    patterns.extend(rule.iter().flat_map(|rule| rule.require.clone()));
    let front = patterns.iter().filter_map(|text| Pattern::parse(text).ok()).any(|pattern| pattern.matches("/").is_some());
    let mut all = vec![("/".to_string(), if front { Wants::SignIn } else { Wants::Nothing })];
    for path in patterns.iter().map(|pattern| sample(pattern)).filter(|path| !path.starts_with("/_azl/")) {
        if !all.iter().any(|(other, _)| *other == path) {
            all.push((path, Wants::SignIn));
        }
    }
    all
}

/// The serial of the settings that the running proxy has in use.
fn taken(folder: &Store) -> u64 {
    ServiceState::load(&folder.access_state_file()).filter(|state| state.word == Word::Ready).map_or(0, |state| state.version)
}

/// Asks the proxy that answers `at` on this server for paths of `site`, as somebody who has not signed in. It is given time to read the settings that
/// lie there.
///
/// # Errors
///
/// `no-answer` when nothing answers there, `access-not-taken` when it goes on with other settings, and the failures of [`access::held`].
pub fn ask(proxy: &Store, site: &str, at: SocketAddr, now: u64) -> Result<Vec<Asked>, Failure> {
    let folder = proxy.site(site)?;
    let held = access::held(&folder, now)?;
    // A proxy that listens everywhere is asked on this computer.
    let host = match at.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => Ipv4Addr::LOCALHOST.to_string(),
        IpAddr::V6(ip) if ip.is_unspecified() => Ipv6Addr::LOCALHOST.to_string(),
        ip => ip.to_string(),
    };
    let answer = |path: &str| commands::answer_at(&host, at.port(), &encode_path(path), Some(site), ANSWER_SECONDS);
    let until = Instant::now() + TAKEN_WAIT;
    while held.as_ref().is_some_and(|held| taken(&folder) < held.serial) {
        // One that is not running takes none, however long somebody waits.
        answer("/")?;
        if Instant::now() >= until {
            return Err(Failure::new(exit::TRY_LATER, "access-not-taken", format!("the proxy of this server goes on with other settings of {site} than the ones it was given")));
        }
        sleep(Duration::from_millis(200));
    }
    let rule = folder.current()?.and_then(|dir| crate::site::meta_of(&dir)).and_then(|meta| meta.access);
    paths(held.as_ref().map(|held| &held.settings), rule.as_ref())
        .into_iter()
        .map(|(path, wants)| answer(&path).map(|(status, text)| Asked { path, wants, gets: Gets::of(status, &text) }))
        .collect()
}

#[cfg(test)]
#[path = "stranger_test.rs"]
mod tests;

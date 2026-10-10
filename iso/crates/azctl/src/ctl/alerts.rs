//! The watcher's delivery from this machine and `azctl alerts`.
//!
//! `azctl watch` and `azctl report --discord` send through [`Channels`]: the Discord webhook and
//! a plain webhook, found in the environment, the keychain or the secrets repo (`<env>/watcher.yaml`,
//! the file `azctl secrets push watcher` installs into the Worker). Every message is a notice of
//! `azlin_proto::alerts`: the text table's words and ids, nothing else.

use azlin_proto::alerts::{self, Class, Mute, Notice, PageRow, SecondMode};
use serde::Serialize;

use super::config::{secret_name, CtlConfig};
use super::{keychain, secrets};

/// The secrets repo file of the watcher Worker's secrets (`<env>/watcher.yaml`).
pub const WATCHER_FILE: &str = "watcher";

/// Where notices go from this machine. A URL here is a secret: it is never printed or logged.
#[derive(Debug, Clone, Default)]
pub struct Channels {
    /// The Discord webhook.
    pub discord: Option<String>,
    /// The plain JSON webhook, the second channel (ntfy, a Matrix hook, a mail relay).
    pub webhook: Option<String>,
    /// When the second channel gets a notice.
    pub second: Option<SecondMode>,
    /// healthchecks.io's ping URL: the dead-man switch `azctl watch --interval` keeps alive.
    pub ping: Option<String>,
}

/// One place a channel's URL can come from, in the order they are asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source<'a> {
    /// An environment variable (scripts, CI).
    Env(&'a str),
    /// A keychain entry of the environment (`<env>/<name>`).
    Keychain(&'a str),
    /// A key of a secrets repo file (`<env>/<file>.<key>`).
    Secret(&'a str, &'a str),
    /// A field of the plain config file, read only for configs written before the keychain.
    Config,
}

/// Where each channel is looked for, first hit wins.
pub const DISCORD_SOURCES: [Source<'static>; 4] = [
    Source::Env("AZLIN_DISCORD_WEBHOOK"),
    Source::Keychain("discord-webhook"),
    Source::Secret(WATCHER_FILE, "discord_webhook"),
    Source::Secret("discord", "webhook"),
];
pub const WEBHOOK_SOURCES: [Source<'static>; 3] = [
    Source::Env("AZLIN_ALERT_WEBHOOK"),
    Source::Keychain("alert-webhook"),
    Source::Secret(WATCHER_FILE, "alert_webhook"),
];
pub const PING_SOURCES: [Source<'static>; 4] = [
    Source::Env("AZLIN_HEALTHCHECKS_PING"),
    Source::Keychain("healthchecks-ping"),
    Source::Secret(WATCHER_FILE, "healthchecks_ping"),
    Source::Config,
];

/// The first non-empty value of `sources`, asked through `get`.
pub fn first_of(sources: &[Source<'_>], get: impl Fn(Source<'_>) -> Option<String>) -> Option<String> {
    sources
        .iter()
        .find_map(|s| get(*s).map(|v| v.trim().to_string()).filter(|v| !v.is_empty()))
}

impl Channels {
    /// The channels of `env` on this machine.
    pub fn for_env(cfg: &CtlConfig, env: &str) -> Channels {
        let get = |s: Source<'_>| match s {
            Source::Env(var) => std::env::var(var).ok(),
            Source::Keychain(name) => keychain::get(&secret_name(env, name)),
            Source::Secret(file, key) => secrets::provider(cfg, env, file, key),
            Source::Config => cfg.envs.get(env).and_then(|e| e.healthchecks_ping.clone()),
        };
        let second = first_of(
            &[
                Source::Env("AZLIN_ALERT_SECOND"),
                Source::Secret(WATCHER_FILE, "alert_second"),
            ],
            get,
        );
        Channels {
            discord: first_of(&DISCORD_SOURCES, get),
            webhook: first_of(&WEBHOOK_SOURCES, get),
            second: Some(SecondMode::parse(second.as_deref())),
            ping: first_of(&PING_SOURCES, get),
        }
    }

    /// No channel to send through.
    pub fn is_empty(&self) -> bool {
        self.discord.is_none() && self.webhook.is_none()
    }
}

/// POSTs `body` to `url`: whether a 2xx came back. What failed is said without the URL.
async fn post(http: &reqwest::Client, what: &str, url: &str, body: &serde_json::Value) -> bool {
    match http.post(url).json(body).send().await {
        Ok(r) if r.status().is_success() => true,
        Ok(r) => {
            say!("({what}: HTTP {}; the notice is tried again next run)", r.status().as_u16());
            false
        }
        Err(e) => {
            say!("({what}: {}; the notice is tried again next run)", e.without_url());
            false
        }
    }
}

/// Sends `n` through `ch`: Discord, then the plain webhook when [`SecondMode`] wants it. Whether
/// any channel took it.
pub async fn send(http: &reqwest::Client, ch: &Channels, n: &Notice) -> bool {
    let discord = match &ch.discord {
        Some(url) => Some(post(http, "discord", url, &alerts::discord_body(n)).await),
        None => None,
    };
    let mut took = discord == Some(true);
    let second = ch.second.unwrap_or(SecondMode::Fallback);
    if second.wants(discord) {
        if let Some(url) = &ch.webhook {
            took |= post(http, "alert webhook", url, &alerts::webhook_body(n)).await;
        }
    }
    took
}

/// Pings the dead-man switch: `ok` when every due notice went out, else its `/fail` (healthchecks.io
/// then notifies through its own channels). Nothing but the ping goes there.
pub async fn ping(http: &reqwest::Client, ch: &Channels, ok: bool) {
    let Some(url) = &ch.ping else { return };
    let url = if ok {
        url.clone()
    } else {
        format!("{}/fail", url.trim_end_matches('/'))
    };
    match http.get(&url).send().await {
        Ok(r) if r.status().is_success() => {}
        Ok(r) => say!("(healthchecks ping: HTTP {})", r.status().as_u16()),
        Err(e) => say!("(healthchecks ping: {})", e.without_url()),
    }
}

// ---- `azctl alerts` ---------------------------------------------------------------------------

/// The most resolved pages `alerts list` shows.
pub const HISTORY_ROWS: usize = 200;
/// The longest mute: a longer silence is a decision for the rules, not a mute.
pub const MAX_MUTE_SECS: i64 = 30 * 86_400;

/// One page as `azctl alerts list` and AzCtl's Alerts page show it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AlertRow {
    pub id: i64,
    pub key: String,
    pub class: String,
    pub severity: String,
    pub node: Option<i64>,
    pub block: Option<i64>,
    /// The notice, from the text table.
    pub text: String,
    /// What to do, from the text table.
    pub todo: String,
    pub opened_at: i64,
    /// When a channel took its notice; none while it waits.
    pub delivered_at: Option<i64>,
    pub resolved_at: Option<i64>,
    /// A mute holds its notice back right now.
    pub muted: bool,
}

/// A mute in force.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct MuteRow {
    pub class: String,
    pub node: Option<i64>,
    pub block: Option<i64>,
    pub until: i64,
}

/// Which channels this machine knows (the Worker has its own copies; `azctl alerts test` checks
/// those).
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct ChannelsDoc {
    pub discord: bool,
    pub webhook: bool,
    pub ping: bool,
}

/// `azctl alerts list`.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct AlertsDoc {
    /// The open pages, the most severe first.
    pub open: Vec<AlertRow>,
    /// The resolved pages of the window, the newest first.
    pub history: Vec<AlertRow>,
    pub mutes: Vec<MuteRow>,
    /// When the watcher last ran (its `service_status` row).
    pub watcher_ran_at: Option<i64>,
    pub channels: ChannelsDoc,
}

/// The document of `pages` (the open ones and the window's resolved ones) and `mutes` at `now`.
/// A page from before the alerts has no class and is left out.
pub fn alerts_doc(
    pages: &[PageRow],
    mutes: &[Mute],
    watcher_ran_at: Option<i64>,
    channels: ChannelsDoc,
    now: i64,
) -> AlertsDoc {
    let _ = (pages, mutes, now);
    AlertsDoc {
        watcher_ran_at,
        channels,
        ..Default::default()
    }
}

/// The text of `alerts list`.
pub fn alerts_text(d: &AlertsDoc) -> String {
    let _ = d;
    String::new()
}

/// One class of the rule table (`azctl alerts rules`).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RuleRow {
    pub class: String,
    pub severity: String,
    /// `node`, `block` or `control plane`.
    pub subject: String,
    pub when: String,
    /// The notice's words; `{node}` and `{block}` stand for the ids.
    pub notice: String,
    pub todo: String,
    pub dedup_secs: i64,
    pub clear_secs: i64,
    pub event: bool,
}

/// The rule table, every class in order.
pub fn rules() -> Vec<RuleRow> {
    Vec::new()
}

pub fn rules_text(rows: &[RuleRow]) -> String {
    let _ = rows;
    String::new()
}

/// When a mute of `duration` (`2h`, `30m`, `1d`) set at `now` ends; at most [`MAX_MUTE_SECS`].
pub fn mute_until(duration: &str, now: i64) -> Result<i64, String> {
    let _ = (duration, now);
    Err(String::new())
}

/// The class named `id`, or why not (with the classes there are).
pub fn parse_class(id: &str) -> Result<Class, String> {
    let _ = id;
    Err(String::new())
}

#[cfg(test)]
#[path = "alerts_tests.rs"]
mod tests;

//! The watcher's delivery from this machine and `azctl alerts`.
//!
//! `azctl watch` and `azctl report --discord` send through [`Channels`]: the Discord webhook and
//! a plain webhook, found in the environment, the keychain or the secrets repo (`<env>/watcher.yaml`,
//! the file `azctl secrets push watcher` installs into the Worker). Every message is a notice of
//! `azlin_proto::alerts`: the text table's words and ids, nothing else.

use azlin_proto::alerts::{self, Alert, Class, Mute, Notice, PageRow, SecondMode};
use azlin_proto::args;
use azlin_proto::hrana::{HranaError, Rows, Value as HValue};
use azlin_proto::watcher;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::config::{secret_name, CtlConfig};
use super::control::Ctl;
use super::out::{self, Action};
use super::{keychain, secrets};

/// The secrets repo file of the watcher Worker's secrets (`<env>/watcher.yaml`).
pub const WATCHER_FILE: &str = "watcher";

/// Where notices go from this machine. A URL here is a secret (its path is the hook's token):
/// each is a [`Secret`](azlin_proto::Secret), never printed or logged (ARCH27 RF10).
#[derive(Debug, Clone, Default)]
pub struct Channels {
    /// The Discord webhook.
    pub discord: Option<azlin_proto::Secret<String>>,
    /// The plain JSON webhook, the second channel (ntfy, a Matrix hook, a mail relay).
    pub webhook: Option<azlin_proto::Secret<String>>,
    /// When the second channel gets a notice.
    pub second: Option<SecondMode>,
    /// healthchecks.io's ping URL: the dead-man switch `azctl watch --interval` keeps alive.
    pub ping: Option<azlin_proto::Secret<String>>,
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
pub fn first_of(
    sources: &[Source<'_>],
    get: impl Fn(Source<'_>) -> Option<String>,
) -> Option<String> {
    sources.iter().find_map(|s| {
        get(*s)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    })
}

impl Channels {
    /// The channels of `env` on this machine.
    pub fn for_env(cfg: &CtlConfig, env: &str) -> Channels {
        let get = |s: Source<'_>| match s {
            // live's channels are its own, never a stand-in from the shell
            Source::Env(var) => super::env::var(super::env::Env::of(env), var),
            // gate:keychain::get_lenient( allow: one source of a chain (env, key store, secrets repo, config): a key store that cannot be read is said by the store and falls through to the next source, and nothing is made or written from it [X-DELTA-STRUCT-KIT-9]
            Source::Keychain(name) => keychain::get_lenient(&secret_name(env, name)),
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
            discord: first_of(&DISCORD_SOURCES, get).map(Into::into),
            webhook: first_of(&WEBHOOK_SOURCES, get).map(Into::into),
            second: Some(SecondMode::parse(second.as_deref())),
            ping: first_of(&PING_SOURCES, get).map(Into::into),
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
            say!(
                "({what}: HTTP {}; the notice is tried again next run)",
                r.status().as_u16()
            );
            false
        }
        Err(e) => {
            say!(
                "({what}: {}; the notice is tried again next run)",
                e.without_url()
            );
            false
        }
    }
}

/// Sends `n` through `ch`: Discord, then the plain webhook when [`SecondMode`] wants it. Whether
/// any channel took it.
pub async fn send(http: &reqwest::Client, ch: &Channels, n: &Notice) -> bool {
    let discord = match &ch.discord {
        Some(url) => Some(post(http, "discord", url.expose(), &alerts::discord_body(n)).await),
        None => None,
    };
    let mut took = discord == Some(true);
    let second = ch.second.unwrap_or(SecondMode::Fallback);
    if second.wants(discord) {
        if let Some(url) = &ch.webhook {
            took |= post(
                http,
                "alert webhook",
                url.expose(),
                &alerts::webhook_body(n),
            )
            .await;
        }
    }
    took
}

/// Pings the dead-man switch: `ok` when every due notice went out, else its `/fail` (healthchecks.io
/// then notifies through its own channels). Nothing but the ping goes there.
pub async fn ping(http: &reqwest::Client, ch: &Channels, ok: bool) {
    let Some(url) = &ch.ping else { return };
    let url = url.expose();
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
pub const MAX_MUTE_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(30 * 86_400);

/// One page as `azctl alerts list` and AzCtl's Alerts page show it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AlertRow {
    /// The page's row id in `pages`.
    pub id: i64,
    /// `node-down:n7`: the class and its subject; AzCtl labels the row and its buttons with it.
    pub key: String,
    /// `node-down`: what a mute of this alert names.
    pub class: String,
    /// `critical`, `warning` or `notice`; the open list sorts by it.
    pub severity: String,
    /// The node it is about (a mute's `--node`).
    pub node: Option<i64>,
    /// The block it is about, or its node's block (a mute's `--block`).
    pub block: Option<i64>,
    /// The notice, from the text table.
    pub text: String,
    /// What to do, from the text table.
    pub todo: String,
    /// When the page opened.
    pub opened_at: i64,
    /// When a channel took its notice; none while it waits.
    pub delivered_at: Option<i64>,
    /// When the page resolved; none while it is open.
    pub resolved_at: Option<i64>,
    /// A mute or a silence holds its notice back right now.
    pub muted: bool,
    /// The silence that holds it back (`alert silence expire <id>`); none when nothing does or
    /// when it is a mute.
    pub silenced_by: Option<i64>,
}

/// A mute in force.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct MuteRow {
    /// The class it silences.
    pub class: String,
    /// Only this node's pages; none for every node.
    pub node: Option<i64>,
    /// Only this block's pages; none for every block.
    pub block: Option<i64>,
    /// When the mute ends by itself.
    pub until: i64,
}

/// A silence in force (`azctl alert silence list`, AzCtl's Alerts page, which gets it typed from
/// `azctl::api::silences`).
#[derive(Debug, Clone, Default, Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SilenceRow {
    /// Its id, for `alert silence expire <id>`.
    pub id: i64,
    /// What it matches, each `label=value`; all must hold.
    pub matchers: Vec<String>,
    /// When it began.
    pub starts_at: i64,
    /// When it ends by itself.
    pub ends_at: i64,
    /// Why, in the operator's words.
    pub reason: String,
    /// Who made it.
    pub author: String,
}

impl SilenceRow {
    fn of(s: &alerts::Silence) -> SilenceRow {
        SilenceRow {
            id: s.id,
            matchers: s.matchers.iter().map(alerts::Matcher::text).collect(),
            starts_at: s.starts_at,
            ends_at: s.ends_at,
            reason: s.reason.clone(),
            author: s.author.clone(),
        }
    }
}

/// `azctl alert silence list`: the silences in force.
#[derive(Debug, Clone, Default, Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SilencesDoc {
    /// The silences in force, the newest first.
    pub silences: Vec<SilenceRow>,
}

/// Which channels this machine knows (the Worker has its own copies; `azctl alerts test` checks
/// those).
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct ChannelsDoc {
    /// A Discord webhook is in the keychain or the secrets repo.
    pub discord: bool,
    /// A second, plain webhook is in the keychain or the secrets repo.
    pub webhook: bool,
    /// A healthchecks.io ping URL is known, so `alerts test --direct` can ping it.
    pub ping: bool,
}

/// `azctl alerts list`.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct AlertsDoc {
    /// The open pages, the most severe first.
    pub open: Vec<AlertRow>,
    /// The resolved pages of the window, the newest first.
    pub history: Vec<AlertRow>,
    /// The mutes in force; ended ones are left out.
    pub mutes: Vec<MuteRow>,
    /// The silences in force; ended ones are left out.
    pub silences: Vec<SilenceRow>,
    /// When the watcher last ran (its `service_status` row).
    pub watcher_ran_at: Option<i64>,
    /// Which channels this machine knows; AzCtl shows them next to "Send a test alert".
    pub channels: ChannelsDoc,
}

/// [`alerts_doc_with`] without silences (the tests' shorthand).
#[cfg(test)]
pub fn alerts_doc(
    pages: &[PageRow],
    mutes: &[Mute],
    watcher_ran_at: Option<i64>,
    channels: ChannelsDoc,
    now: i64,
) -> AlertsDoc {
    alerts_doc_with(
        pages,
        mutes,
        &[],
        &std::collections::BTreeMap::new(),
        watcher_ran_at,
        channels,
        now,
    )
}

/// The document of `pages` (the open ones and the window's resolved ones), `mutes` and
/// `silences` at `now`; `sites` gives each node's site for the `site` matcher. A page from before
/// the alerts has no class and is left out.
pub fn alerts_doc_with(
    pages: &[PageRow],
    mutes: &[Mute],
    silences: &[alerts::Silence],
    sites: &std::collections::BTreeMap<i64, String>,
    watcher_ran_at: Option<i64>,
    channels: ChannelsDoc,
    now: i64,
) -> AlertsDoc {
    let silenced = |p: &PageRow, class: Class| {
        p.resolved_at
            .is_none()
            .then(|| alerts::silenced_by(silences, class, p.node, p.block, sites, now))
            .flatten()
    };
    let row = |p: &PageRow, class: Class| AlertRow {
        id: p.id,
        key: p.key.clone(),
        class: class.id().to_string(),
        severity: class.rule().severity.as_str().to_string(),
        node: p.node,
        block: p.block,
        text: alerts::render(class, p.node, p.block, false),
        todo: alerts::todo(class, p.node, p.block),
        opened_at: p.opened_at,
        delivered_at: p.delivered_at,
        resolved_at: p.resolved_at,
        muted: p.resolved_at.is_none()
            && (mutes.iter().any(|m| m.covers(class, p.node, p.block, now))
                || silenced(p, class).is_some()),
        silenced_by: silenced(p, class),
    };
    let mut open: Vec<(alerts::Severity, AlertRow)> = Vec::new();
    let mut history: Vec<AlertRow> = Vec::new();
    for p in pages {
        let class = match &p.class {
            alerts::PageClass::Known(class) => *class,
            // a page from before the alerts has no class: it is left out, and so is one of a class a release
            // retired (the watcher closes it on its next run)
            alerts::PageClass::Legacy | alerts::PageClass::Retired(_) => continue,
            // a class this AzCtl does not know (X-AR3-ND1): the watcher that opened it is newer. It is
            // listed all the same, by its key and with the words and the severity its row stores, never taken
            // for a page from before the alerts
            alerts::PageClass::Unknown(id) => {
                let row = unknown_class_row(p, id);
                match p.resolved_at {
                    None => open.push((p.severity.unwrap_or(alerts::Severity::Warning), row)),
                    Some(_) => history.push(row),
                }
                continue;
            }
        };
        match p.resolved_at {
            None => open.push((class.rule().severity, row(p, class))),
            Some(_) => history.push(row(p, class)),
        }
    }
    open.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.opened_at.cmp(&b.1.opened_at)));
    history.sort_by_key(|p| std::cmp::Reverse(p.resolved_at));
    history.truncate(HISTORY_ROWS);
    AlertsDoc {
        open: open.into_iter().map(|(_, r)| r).collect(),
        history,
        mutes: mutes
            .iter()
            .filter(|m| m.until > now)
            .map(|m| MuteRow {
                class: m.class.id().to_string(),
                node: m.node,
                block: m.block,
                until: m.until,
            })
            .collect(),
        silences: silences
            .iter()
            .filter(|s| s.starts_at <= now && now < s.ends_at)
            .map(SilenceRow::of)
            .collect(),
        watcher_ran_at,
        channels,
    }
}

/// The row of a page whose class this AzCtl does not know: its key, the severity and the words its row stores (a
/// warning and a sentence when it stores none), and what to do.
fn unknown_class_row(p: &PageRow, class: &str) -> AlertRow {
    let sentence =
        || format!("an alert of the class {class}, which this AzCtl does not know, is open");
    AlertRow {
        id: p.id,
        key: p.key.clone(),
        class: class.to_string(),
        severity: p
            .severity
            .unwrap_or(alerts::Severity::Warning)
            .as_str()
            .to_string(),
        node: p.node,
        block: p.block,
        text: match alerts::foreign_words(p.message.as_deref()) {
            Some(words) => format!("{words} (class {class}, which this AzCtl does not know)"),
            None => sentence(),
        },
        todo: "A newer watcher or azctl wrote this page and this AzCtl has no rule for it. Update AzCtl to that release to see its rule; once its cause is gone, `azctl alerts resolve <key>` closes it.".to_string(),
        opened_at: p.opened_at,
        delivered_at: p.delivered_at,
        resolved_at: p.resolved_at,
        muted: false,
        silenced_by: None,
    }
}

/// `node 7`, `block 2`, or nothing: what a mute is about.
fn subject_text(node: Option<i64>, block: Option<i64>) -> String {
    match (node, block) {
        (Some(n), _) => format!(" (node {n})"),
        (None, Some(b)) => format!(" (block {b})"),
        (None, None) => String::new(),
    }
}

/// The text of `alerts list`.
pub fn alerts_text(d: &AlertsDoc) -> String {
    let at = azlin_proto::time::rfc3339;
    let mut out = String::new();
    if d.open.is_empty() {
        out.push_str("No open alerts.\n");
    } else {
        out.push_str(&format!("Open alerts ({})\n", d.open.len()));
    }
    for r in &d.open {
        let sent = match (r.delivered_at, r.muted) {
            (_, true) => match r.silenced_by {
                Some(id) => format!("silenced by #{id}"),
                None => "muted".to_string(),
            },
            (Some(t), false) => format!("sent {}", at(t)),
            (None, false) => "not sent yet".to_string(),
        };
        out.push_str(&format!(
            "  {:<8} {:<28} since {}  {sent}\n    {}\n    What to do: {}\n",
            r.severity,
            r.key,
            at(r.opened_at),
            r.text,
            r.todo
        ));
    }
    if !d.mutes.is_empty() {
        out.push_str("\nMutes\n");
        for m in &d.mutes {
            out.push_str(&format!(
                "  {}{} muted until {}\n",
                m.class,
                subject_text(m.node, m.block),
                at(m.until)
            ));
        }
    }
    if !d.silences.is_empty() {
        out.push_str("\nSilences\n");
        out.push_str(&silences_text(&SilencesDoc {
            silences: d.silences.clone(),
        }));
    }
    out.push_str(&format!("\nResolved ({})\n", d.history.len()));
    for r in &d.history {
        out.push_str(&format!(
            "  {:<28} {} .. {}\n",
            r.key,
            at(r.opened_at),
            r.resolved_at.map(at).unwrap_or_default()
        ));
    }
    let ran = d
        .watcher_ran_at
        .map(at)
        .unwrap_or_else(|| "never (no service_status row)".to_string());
    let yes = |b: bool| if b { "yes" } else { "no" };
    out.push_str(&format!(
        "\nThe watcher last ran: {ran}\nOn this machine: Discord {}, second webhook {}, healthchecks ping {}\n",
        yes(d.channels.discord),
        yes(d.channels.webhook),
        yes(d.channels.ping)
    ));
    out
}

/// One class of the rule table (`azctl alerts rules`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct RuleRow {
    /// The class's name (`node-down`).
    pub class: String,
    /// `critical`, `warning` or `notice`.
    pub severity: String,
    /// `node`, `block` or `control plane`.
    pub subject: String,
    /// The threshold in words.
    pub when: String,
    /// The notice's words; `{node}` and `{block}` stand for the ids.
    pub notice: String,
    /// What to do in AzCtl when it fires.
    pub todo: String,
    /// The shortest time between two notices of the same alert.
    pub dedup_secs: azlin_proto::units::Secs,
    /// How long the condition must be gone before the alert resolves.
    pub clear_secs: azlin_proto::units::Secs,
    /// An event: it expires after its window and sends no all-clear.
    pub event: bool,
}

/// `azctl alerts rules`: the document wraps the rows (a document is an object).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RulesDoc {
    /// Every class, in the text table's order.
    pub rules: Vec<RuleRow>,
}

/// The rule table, every class in order.
pub fn rules() -> Vec<RuleRow> {
    alerts::RULES
        .iter()
        .map(|r| RuleRow {
            class: r.id.to_string(),
            severity: r.severity.as_str().to_string(),
            subject: match r.subject {
                alerts::SubjectKind::Node => "node",
                alerts::SubjectKind::Block => "block",
                alerts::SubjectKind::None => "control plane",
            }
            .to_string(),
            when: r.when.to_string(),
            notice: r.title.to_string(),
            todo: r.todo.to_string(),
            dedup_secs: r.dedup_secs,
            clear_secs: r.clear_secs,
            event: r.event,
        })
        .collect()
}

pub fn rules_text(rows: &[RuleRow]) -> String {
    let mut out = String::new();
    for r in rows {
        out.push_str(&format!(
            "{:<26} {:<8} {}\n    when: {}\n    notice: {}\n",
            r.class, r.severity, r.subject, r.when, r.notice
        ));
    }
    out
}

/// The text of `alert silence list`.
pub fn silences_text(d: &SilencesDoc) -> String {
    if d.silences.is_empty() {
        return "No silences in force.\n".to_string();
    }
    let at = azlin_proto::time::rfc3339;
    d.silences
        .iter()
        .map(|s| {
            format!(
                "  #{:<4} {}  until {}\n        {} (by {})\n",
                s.id,
                s.matchers.join(" "),
                at(s.ends_at),
                s.reason,
                s.author
            )
        })
        .collect()
}

/// When a silence of `duration` (`2h`, `14d`) set at `now` ends; at most
/// [`alerts::MAX_SILENCE_SECS`] (90 days). A silence always has an end.
pub fn silence_ends_at(duration: &str, now: i64) -> Result<i64, String> {
    let d = duration.trim();
    let secs = (d.len() <= 6)
        .then(|| azlin_proto::time::parse_duration_secs(d))
        .flatten()
        .map(azlin_proto::units::Secs::to_i64)
        .ok_or_else(|| format!("`{d}` is no duration (2h, 14d)"))?;
    if secs <= 0 {
        return Err("a silence needs a duration".to_string());
    }
    if secs > alerts::MAX_SILENCE_SECS.to_i64() {
        return Err(format!(
            "a silence lasts at most {} days",
            alerts::MAX_SILENCE_SECS.to_i64() / 86_400
        ));
    }
    Ok(now.saturating_add(secs))
}

/// Who makes a silence: `--author`, else `AZLIN_OPERATOR`, else the login name.
pub fn silence_author(given: Option<String>) -> String {
    given
        .or_else(|| crate::ctx::var("AZLIN_OPERATOR").ok())
        .or_else(|| crate::ctx::var("USER").ok())
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| "operator".to_string())
}

/// `azctl alert silence add --match label=value ... --for 14d --reason "..."`.
pub async fn silence_add(
    ctl: &Ctl,
    matchers: &[String],
    duration: &str,
    reason: &str,
    author: Option<String>,
) -> anyhow::Result<Action> {
    let now = azinit::util::now();
    let parsed = matchers
        .iter()
        .map(|m| alerts::Matcher::parse(m))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| out::err(out::USAGE, e))?;
    let ends = silence_ends_at(duration, now).map_err(|e| out::err(out::USAGE, e))?;
    let author = silence_author(author);
    // a time in the past is no duration: refused as one of 0 s
    let span = azlin_proto::units::Secs::from_i64(ends - now).unwrap_or_default();
    let s = alerts::Silence::new(0, parsed, now, span, reason, &author)
        .map_err(|e| out::err(out::USAGE, e))?;
    let r = ctl
        .client
        .execute_many(&[watcher::silence_insert_stmt(&s, now)])
        .await
        .map_err(schema_hint)?;
    let id = r
        .first()
        .and_then(|r| r.first())
        .map(|r| r.i64("id"))
        .unwrap_or(0);
    let row = SilenceRow::of(&alerts::Silence { id, ..s });
    let summary = format!(
        "silence #{id} on {} until {}: matching alerts open and show as silenced, nobody is told",
        row.matchers.join(" "),
        azlin_proto::time::rfc3339(row.ends_at)
    );
    let mut a = Action::new("alert silence add", false, summary);
    a.finish(serde_json::to_value(&row)?);
    Ok(a)
}

/// `azctl alert silence list`.
pub async fn silence_list(ctl: &Ctl) -> anyhow::Result<SilencesDoc> {
    let now = azinit::util::now();
    let rows = rows_or_none(ctl, watcher::SILENCES_SQL, args![now]).await?;
    Ok(SilencesDoc {
        silences: watcher::silences_from(&rows)
            .iter()
            .filter(|s| s.starts_at <= now)
            .map(SilenceRow::of)
            .collect(),
    })
}

/// `azctl alert silence expire <id>`: it ends now, and what it held back pages on the watcher's
/// next run.
pub async fn silence_expire(ctl: &Ctl, id: i64) -> anyhow::Result<Action> {
    let now = azinit::util::now();
    let known = silence_list(ctl).await?;
    if !known.silences.iter().any(|s| s.id == id) {
        return Err(out::err(
            out::USAGE,
            format!("no silence #{id} in force (`azctl alert silence list`)"),
        ));
    }
    ctl.client
        .execute_many(&[watcher::silence_expire_stmt(id, now)])
        .await
        .map_err(schema_hint)?;
    let mut a = Action::new(
        "alert silence expire",
        false,
        format!("silence #{id} ended: what it held back pages on the watcher's next run"),
    );
    a.finish(json!({ "id": id, "ended_at": now }));
    Ok(a)
}

/// When a mute of `duration` (`2h`, `30m`, `1d`) set at `now` ends; at most [`MAX_MUTE_SECS`].
pub fn mute_until(duration: &str, now: i64) -> Result<i64, String> {
    let d = duration.trim();
    // a few digits and a unit: longer input would only overflow the parser's multiplication
    let secs = (d.len() <= 6)
        .then(|| azlin_proto::time::parse_duration_secs(d))
        .flatten()
        .map(azlin_proto::units::Secs::to_i64)
        .ok_or_else(|| format!("`{d}` is no duration (2h, 30m, 1d)"))?;
    if secs <= 0 {
        return Err("a mute needs a duration; `azctl alerts unmute` lifts one".to_string());
    }
    if secs > MAX_MUTE_SECS.to_i64() {
        return Err(format!(
            "a mute lasts at most {} days",
            MAX_MUTE_SECS.to_i64() / 86_400
        ));
    }
    Ok(now.saturating_add(secs))
}

/// The class named `id`, or why not (with the classes there are).
pub fn parse_class(id: &str) -> Result<Class, String> {
    match Class::from_id(id) {
        Some(c) if !matches!(c, Class::More | Class::DailyReport) => Ok(c),
        _ => {
            let known: Vec<&str> = Class::ALL
                .iter()
                .filter(|c| !matches!(c, Class::More | Class::DailyReport))
                .map(|c| c.id())
                .collect();
            Err(format!(
                "no alert class `{}`; the classes: {}",
                id.trim(),
                known.join(", ")
            ))
        }
    }
}

// ---- the commands, against Turso ----------------------------------------------------------------

/// The rows of `sql`; none while the table does not exist yet (`azctl schema apply` makes it).
async fn rows_or_none(ctl: &Ctl, sql: &str, args: Vec<HValue>) -> anyhow::Result<Rows> {
    match ctl.client.query(sql, args).await {
        Ok(r) => Ok(r),
        Err(e) if e.is_schema_gap() => Ok(Rows::default()),
        Err(e) => Err(e.into()),
    }
}

/// A Turso error, with the way out when the alert tables or columns are missing.
fn schema_hint(e: HranaError) -> anyhow::Error {
    if !e.is_schema_gap() {
        return e.into();
    }
    // the engine's own words for what is missing, without the statement it ran
    let why = match e.through_partial() {
        HranaError::Stmt(msg, _) => msg.clone(),
        other => other.to_string(),
    };
    out::err(
        out::NOT_CONFIGURED,
        format!("{why}: the alert tables are missing (`azctl schema apply`)"),
    )
}

/// `azctl alerts list [--days N]`.
pub async fn list(ctl: &Ctl, cfg: &CtlConfig, env: &str, days: u32) -> anyhow::Result<AlertsDoc> {
    let now = azinit::util::now();
    let since = now - i64::from(days.max(1)) * 86_400;
    let sql = "select * from pages where resolved_at is null or resolved_at > ? order by sent_at";
    let pages = watcher::page_rows(&ctl.client.query(sql, args![since]).await?);
    let sql = "select class, node_id, block_id, until from alert_mutes where until > ?";
    let mutes = watcher::mutes_from(&rows_or_none(ctl, sql, args![now]).await?);
    let silences =
        watcher::silences_from(&rows_or_none(ctl, watcher::SILENCES_SQL, args![now]).await?);
    let sites =
        watcher::sites_from(&rows_or_none(ctl, "select id, site from nodes", vec![]).await?);
    let sql = "select reported_at from service_status where service = ?";
    let ran = rows_or_none(ctl, sql, args![watcher::SERVICE_WATCHER])
        .await?
        .first()
        .and_then(|r| r.opt_i64("reported_at"));
    let ch = Channels::for_env(cfg, env);
    let channels = ChannelsDoc {
        discord: ch.discord.is_some(),
        webhook: ch.webhook.is_some(),
        ping: ch.ping.is_some(),
    };
    Ok(alerts_doc_with(
        &pages, &mutes, &silences, &sites, ran, channels, now,
    ))
}

/// `azctl alerts test [--direct]`: a test page the watcher sends on its next run through every
/// channel it has (the real path); `direct` also sends it now from this machine.
pub async fn test(
    ctl: &Ctl,
    cfg: &CtlConfig,
    env: &str,
    http: &reqwest::Client,
    direct: bool,
) -> anyhow::Result<Action> {
    let now = azinit::util::now();
    let r = ctl
        .client
        .execute_many(&[watcher::test_stmt(azlin_proto::units::UnixSecs::new(now))])
        .await
        .map_err(schema_hint)?;
    let page = r.first().and_then(|r| r.first()).map(|r| r.i64("id"));
    let mut a = Action::new(
        "alerts test",
        false,
        "test alert recorded: the watcher sends it on its next run (within 5 minutes); `azctl alerts list` shows when it went out",
    );
    let mut sent_here = None;
    if direct {
        let ch = Channels::for_env(cfg, env);
        if ch.is_empty() {
            a.warnings
                .push(format!("no alert channel on this machine for env {env}"));
        } else {
            let n = Notice::opening(None, &Alert::plain(Class::Test));
            let took = send(http, &ch, &n).await;
            if !took {
                a.warnings
                    .push("no channel took the test message from this machine".to_string());
            }
            sent_here = Some(took);
        }
    }
    a.finish(json!({ "page": page, "sent_from_here": sent_here }));
    // asked to send from here and nothing went out: the test did not do what it was asked (the
    // page the watcher sends is recorded either way), REVIEW28 C6-6
    if direct && sent_here != Some(true) {
        a = a.degraded();
    }
    Ok(a)
}

/// `azctl alerts resolve <key> [--dry-run]`: closes the open page `key` by hand (X-DELTA-NODE6-8). Only a page of a class
/// this AzCtl does not know - a newer watcher wrote it, or a release retired its class - is closed this way: nothing
/// else resolves it, and a page of a class it knows is the watcher's, which closes it when its condition is gone. The
/// action writes its audit row.
pub async fn resolve(ctl: &Ctl, key: &str, dry_run: bool) -> anyhow::Result<Action> {
    let now = azinit::util::now();
    let rows = rows_or_none(
        ctl,
        "select * from pages where kind = ? and resolved_at is null order by id",
        args![key],
    )
    .await?;
    let pages = watcher::page_rows(&rows);
    if pages.is_empty() {
        return Err(out::err(
            out::USAGE,
            format!("no open page `{key}` (`azctl alerts list` shows the open ones)"),
        ));
    }
    if let Some(p) = pages.iter().find(|p| !p.class.resolvable_by_hand()) {
        let what = match &p.class {
            alerts::PageClass::Known(c) => format!(
                "of the class `{}`, which this AzCtl knows: its rule closes it when its condition is gone",
                c.id()
            ),
            _ => "from before the alerts: the watcher closes it on its next run".to_string(),
        };
        return Err(out::err(
            out::REFUSED,
            format!(
                "the page `{key}` is {what}; only a page of a class this AzCtl does not know, or one a release retired, is closed by hand"
            ),
        ));
    }
    let class = match pages.first().map(|p| &p.class) {
        Some(alerts::PageClass::Unknown(c) | alerts::PageClass::Retired(c)) => {
            alerts::foreign_class(c)
        }
        _ => "unreadable".to_string(),
    };
    let ids: Vec<i64> = pages.iter().map(|p| p.id).collect();
    let summary =
        format!("Close the page `{key}` (class {class}) by hand: no rule of this build judges it");
    let mut a = Action::new("alerts resolve", dry_run, summary);
    a.steps.push(format!(
        "mark the page resolved now ({} row{}): nobody is told, and a newer watcher that still sees the condition opens a page again",
        ids.len(),
        if ids.len() == 1 { "" } else { "s" }
    ));
    a.details = json!({ "key": key, "class": class, "pages": ids });
    if dry_run {
        return Ok(a);
    }
    // one statement per page, each guarded by `resolved_at is null`: a failure in the middle leaves the rest open and the
    // same command finishes them. No `execute_many`: that is a counted list of the statements that are one request
    for p in &pages {
        let stmt = watcher::resolve_by_hand_stmt(
            p.id,
            azlin_proto::units::UnixSecs::<azlin_proto::units::OperatorClock>::new(now),
        );
        ctl.client
            .execute(&stmt.sql, stmt.args)
            .await
            .map_err(schema_hint)?;
    }
    let detail = format!("{key} ({class})");
    ctl.log_done("ctl", "alerts-resolve", Some(&detail)).await;
    a.finish(json!({ "key": key, "resolved": ids.len() }));
    Ok(a)
}

/// `azctl alerts mute <class> [--for 2h] [--node N | --block B]`.
pub async fn mute(
    ctl: &Ctl,
    class: &str,
    duration: &str,
    node: Option<i64>,
    block: Option<i64>,
) -> anyhow::Result<Action> {
    let class = parse_class(class).map_err(|e| out::err(out::USAGE, e))?;
    let now = azinit::util::now();
    let until = mute_until(duration, now).map_err(|e| out::err(out::USAGE, e))?;
    ctl.client
        .execute_many(&watcher::mute_stmts(class, node, block, until, now))
        .await
        .map_err(schema_hint)?;
    let summary = format!(
        "{}{} muted until {}: its pages open, nobody is told",
        class.id(),
        subject_text(node, block),
        azlin_proto::time::rfc3339(until)
    );
    let mut a = Action::new("alerts mute", false, summary);
    a.finish(json!({ "class": class.id(), "node": node, "block": block, "until": until }));
    Ok(a)
}

/// `azctl alerts unmute <class> [--node N | --block B]`: an open page of the class is told on the
/// watcher's next run.
pub async fn unmute(
    ctl: &Ctl,
    class: &str,
    node: Option<i64>,
    block: Option<i64>,
) -> anyhow::Result<Action> {
    let class = parse_class(class).map_err(|e| out::err(out::USAGE, e))?;
    let now = azinit::util::now();
    ctl.client
        .execute_many(&watcher::mute_stmts(class, node, block, now, now))
        .await
        .map_err(schema_hint)?;
    let summary = format!("{}{} unmuted", class.id(), subject_text(node, block));
    let mut a = Action::new("alerts unmute", false, summary);
    a.finish(json!({ "class": class.id(), "node": node, "block": block }));
    Ok(a)
}

#[cfg(test)]
#[path = "alerts_tests.rs"]
mod tests;

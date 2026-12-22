//! The Alerts page: what the watcher found, in the text table's words, with what to do; the
//! mutes in force with their Unmute; the resolved alerts of the last week; and the delivery: when
//! the watcher last ran, which channels this computer knows, and "Send a test alert", which the
//! watcher sends on its next run through every channel it has. Every change is one azctl
//! command (`alerts test`, `alerts mute`, `alerts unmute`) that needs no confirm: none of them
//! deletes anything, and a mute ends by itself. The silences in force (alerts that open but page
//! nobody until a time) come typed from the library (`azctl::api::silences`), each with its
//! Expire (`alerts silence expire <id>`).

use azul::prelude::*;
use serde::Deserialize;

use crate::{
    forms::Field,
    l10n::{t, t_args, tr, Arg},
    ids,
    model::Body,
    ui::{badge, button, card, card_help, facts, primary, quiet, table, text, vcol, Row, Tone},
    view::{pending, slot},
    Act, AzCtl,
};

// ==== the document ====

/// `alerts list`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AlertsDoc {
    /// The open alerts, the most severe first.
    pub open: Vec<AlertRow>,
    /// The resolved alerts of the window, the newest first.
    pub history: Vec<AlertRow>,
    /// The mutes in force.
    pub mutes: Vec<MuteRow>,
    /// When the watcher last ran (none: it never reported).
    pub watcher_ran_at: Option<i64>,
    /// Which channels this computer knows.
    pub channels: Channels,
}

/// One alert.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AlertRow {
    /// The page's row id.
    pub id: i64,
    /// `node-down:n7`: the row's label and its buttons' ids.
    pub key: String,
    /// `node-down`: what Mute mutes.
    pub class: String,
    /// `critical` | `warning` | `notice`: the badge's tone.
    pub severity: String,
    /// The node it is about (Mute's `--node`).
    pub node: Option<i64>,
    /// The block it is about (Mute's `--block` for a block's alert).
    pub block: Option<i64>,
    /// The notice as it went out.
    pub text: String,
    /// What to do.
    pub todo: String,
    /// When the page opened; the open table and the history show it.
    pub opened_at: i64,
    /// When a channel took its notice; none while it waits.
    pub delivered_at: Option<i64>,
    /// When the page resolved, for the history; none while it is open.
    pub resolved_at: Option<i64>,
    /// A mute holds its notice back.
    pub muted: bool,
}

/// One mute in force.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MuteRow {
    /// The class it silences; Unmute names it.
    pub class: String,
    /// Only this node's pages; none for every node. Unmute passes it as `--node`.
    pub node: Option<i64>,
    /// Only this block's pages; none for every block. Unmute passes it as `--block`.
    pub block: Option<i64>,
    /// When the mute ends by itself.
    pub until: i64,
}

/// The channels `alerts list` found on this computer (the watcher has its own).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Channels {
    /// A Discord webhook is known here.
    pub discord: bool,
    /// A second, plain webhook is known here.
    pub webhook: bool,
    /// A healthchecks.io ping URL is known here.
    pub ping: bool,
}

// ==== what the buttons run ====

/// `--node N` for a node's alert, `--block B` for a block's, nothing for the control plane's.
fn subject_args(node: Option<i64>, block: Option<i64>) -> Vec<String> {
    match (node, block) {
        (Some(n), _) => vec!["--node".into(), n.to_string()],
        (None, Some(b)) => vec!["--block".into(), b.to_string()],
        (None, None) => Vec::new(),
    }
}

/// Mute on an alert: `alerts mute <class> --for <how long>` for its node or block.
#[must_use]
pub fn mute_args(class: &str, node: Option<i64>, block: Option<i64>, how_long: &str) -> Vec<String> {
    let mut args = vec![
        "alerts".to_string(),
        "mute".to_string(),
        class.to_string(),
        "--for".to_string(),
        how_long.to_string(),
    ];
    args.extend(subject_args(node, block));
    args
}

/// "Unmute" on a mute: `alerts unmute <class>` for its node or block.
#[must_use]
pub fn unmute_args(class: &str, node: Option<i64>, block: Option<i64>) -> Vec<String> {
    let mut args = vec!["alerts".to_string(), "unmute".to_string(), class.to_string()];
    args.extend(subject_args(node, block));
    args
}

/// "Send a test alert": `alerts test`.
#[must_use]
pub fn test_args() -> Vec<String> {
    vec!["alerts".to_string(), "test".to_string()]
}

/// A silence's Expire: `alerts silence expire <id>` (what it held back pages on the watcher's
/// next run).
#[must_use]
pub fn expire_args(id: i64) -> Vec<String> {
    vec!["alerts".to_string(), "silence".to_string(), "expire".to_string(), id.to_string()]
}

/// What a silence matches, as its row says it: every `label=value`, all of which must hold.
#[must_use]
pub fn silence_words(s: &azctl::api::SilenceRow) -> String {
    s.matchers.join(", ")
}

/// The sidebar's count: the open alerts, an alert when one is critical.
#[must_use]
pub fn nav_count(d: &AlertsDoc) -> Option<(String, bool)> {
    let critical = d.open.iter().any(|a| a.severity == "critical");
    (!d.open.is_empty()).then(|| (d.open.len().to_string(), critical))
}

fn tone(severity: &str) -> Tone {
    match severity {
        "critical" => Tone::Bad,
        "warning" => Tone::Warn,
        _ => Tone::Muted,
    }
}

/// `node 7`, `block 2` or `everything of the class`: what a mute holds back.
fn subject_words(node: Option<i64>, block: Option<i64>) -> String {
    match (node, block) {
        (Some(n), _) => t_args("azctl-alerts-node-n", &[("n", Arg::from(n))]),
        (None, Some(b)) => t_args("azctl-alerts-block-n", &[("n", Arg::from(b))]),
        (None, None) => t("azctl-alerts-everything"),
    }
}

/// The subject's part of a mute's element id, in English whatever the window's language.
fn subject_id(node: Option<i64>, block: Option<i64>) -> String {
    match (node, block) {
        (Some(n), _) => format!("node {n}"),
        (None, Some(b)) => format!("block {b}"),
        (None, None) => "all".to_string(),
    }
}

// ==== the view ====

/// The element ids of this page (the E2E scripts find them).
pub mod id {
    pub const OPEN: &str = "alerts-open";
    pub const MUTES: &str = "alerts-mutes";
    pub const HISTORY: &str = "alerts-history";
    pub const DELIVERY: &str = "alerts-delivery";
    pub const TEST: &str = "alert-test";
    pub const SILENCES: &str = "alerts-silences";
}

/// How long Mute holds, the choices with their words (`alerts mute --for`).
fn mute_choices() -> Vec<(String, String)> {
    [("30m", "azctl-duration-30m"), ("2h", "azctl-duration-2h"), ("8h", "azctl-duration-8h"), ("1d", "azctl-duration-1d")]
        .into_iter()
        .map(|(v, k)| (v.to_string(), t(k)))
        .collect()
}

fn open_card(col: &mut Dom, s: &AzCtl, d: &AlertsDoc, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    if !d.open.is_empty() {
        body.add_child(crate::ui::form_row(vec![crate::ui::pick(
            "azctl-alerts-mute-for",
            Field::MuteFor,
            &mute_choices(),
            s,
            app,
            "alerts-mute-for",
            160.0,
        )]));
    }
    let mut head = Vec::new();
    if d.open.is_empty() {
        body.add_child(quiet(tr("azctl-alerts-none-open")));
    } else {
        let critical = d.open.iter().filter(|a| a.severity == "critical").count();
        head.push(badge(
            t_args("azctl-alerts-n-open", &[("n", Arg::from(d.open.len()))]),
            if critical > 0 { Tone::Bad } else { Tone::Warn },
        ));
    }
    let rows = d
        .open
        .iter()
        .map(|a| {
            let sent = if a.muted {
                t("azctl-alerts-muted")
            } else {
                a.delivered_at
                    .map_or_else(|| t("azctl-alerts-not-sent"), crate::format::utc)
            };
            let stem = format!("alert-mute-{}", crate::view::slug(&a.key));
            Row {
                label: format!("{} {}", a.severity, a.key),
                cells: vec![
                    badge(crate::plain::severity(&a.severity), tone(&a.severity)),
                    vcol(
                        "min-width: 0px;",
                        vec![
                            text(a.text.clone()),
                            quiet(t_args("azctl-alerts-what-to-do", &[("todo", Arg::from(&a.todo))])),
                        ],
                    ),
                    text(crate::format::utc(a.opened_at)),
                    text(sent),
                    button(
                        "azctl-alerts-mute",
                        &stem,
                        app,
                        Act::AlertMute {
                            class: a.class.clone(),
                            node: a.node,
                            block: a.block,
                        },
                    ),
                ],
                pick: None,
                picked: false,
                values: Vec::new(),
                menu: vec![(
                    t("azctl-alerts-mute"),
                    Act::AlertMute {
                        class: a.class.clone(),
                        node: a.node,
                        block: a.block,
                    },
                )],
            }
        })
        .collect();
    body.add_child(table(
        "alerts-open-table",
        &[
            ("azctl-alerts-col-severity", 10.0),
            ("azctl-alerts-col-alert", 50.0),
            ("azctl-overview-col-since", 15.0),
            ("azctl-alerts-col-sent", 13.0),
            ("", 12.0),
        ],
        rows,
        app,
    ));
    col.add_child(card_help("azctl-alerts-open", "azctl-alerts-open-tip", head, body).with_id(ids::id(id::OPEN)));
}

fn mutes_card(col: &mut Dom, d: &AlertsDoc, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    if d.mutes.is_empty() {
        body.add_child(quiet(tr("azctl-alerts-no-mutes")));
    }
    let rows = d
        .mutes
        .iter()
        .map(|m| {
            let stem = format!(
                "alert-unmute-{}",
                crate::view::slug(&format!("{} {}", m.class, subject_id(m.node, m.block)))
            );
            Row {
                label: format!("{} {}", m.class, subject_words(m.node, m.block)),
                cells: vec![
                    text(m.class.clone()),
                    text(subject_words(m.node, m.block)),
                    text(t_args("azctl-alerts-until", &[("when", Arg::from(crate::format::utc(m.until)))])),
                    button(
                        "azctl-alerts-unmute",
                        &stem,
                        app,
                        Act::AlertUnmute {
                            class: m.class.clone(),
                            node: m.node,
                            block: m.block,
                        },
                    ),
                ],
                pick: None,
                picked: false,
                values: Vec::new(),
                menu: Vec::new(),
            }
        })
        .collect();
    body.add_child(table(
        "alerts-mutes-table",
        &[
            ("azctl-alerts-col-class", 25.0),
            ("azctl-alerts-col-for", 30.0),
            ("azctl-alerts-col-ends", 30.0),
            ("", 15.0),
        ],
        rows,
        app,
    ));
    col.add_child(card_help("azctl-alerts-mutes", "azctl-alerts-mutes-tip", Vec::new(), body).with_id(ids::id(id::MUTES)));
}

/// The silences in force, each with what it matches, until when, why, who, and its Expire.
fn silences_card(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    match slot(s, app, "silences", "azctl-alerts-silences-slot", &mut body).map(|d| &d.body) {
        Some(Body::Silences(d)) => {
            if d.silences.is_empty() {
                body.add_child(quiet(tr("azctl-alerts-no-silences")));
            }
            let rows = d
                .silences
                .iter()
                .map(|x| Row {
                    label: format!("silence {} {}", x.id, silence_words(x)),
                    cells: vec![
                        text(silence_words(x)),
                        text(t_args("azctl-alerts-until", &[("when", Arg::from(crate::format::utc(x.ends_at)))])),
                        text(x.reason.clone()),
                        text(x.author.clone()),
                        button(
                            "azctl-alerts-expire",
                            &format!("silence-expire-{}", x.id),
                            app,
                            Act::SilenceExpire(x.id),
                        ),
                    ],
                    pick: None,
                    picked: false,
                    values: Vec::new(),
                    menu: Vec::new(),
                })
                .collect();
            body.add_child(table(
                "alerts-silences-table",
                &[
                    ("azctl-alerts-col-matches", 30.0),
                    ("azctl-alerts-col-ends", 20.0),
                    ("azctl-alerts-col-why", 25.0),
                    ("azctl-alerts-col-who", 12.0),
                    ("", 13.0),
                ],
                rows,
                app,
            ));
        }
        _ => body.add_child(pending(s, "silences", "azctl-alerts-silences-slot")),
    }
    col.add_child(
        card_help("azctl-alerts-silences", "azctl-alerts-silences-tip", Vec::new(), body)
            .with_id(ids::id(id::SILENCES)),
    );
}

fn history_card(col: &mut Dom, d: &AlertsDoc, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    if d.history.is_empty() {
        body.add_child(quiet(tr("azctl-alerts-nothing-resolved")));
    }
    let rows = d
        .history
        .iter()
        .map(|a| {
            Row::texts(vec![
                crate::plain::severity(&a.severity),
                a.key.clone(),
                crate::format::utc(a.opened_at),
                a.resolved_at.map(crate::format::utc).unwrap_or_default(),
            ])
        })
        .collect();
    body.add_child(table(
        "alerts-history-table",
        &[
            ("azctl-alerts-col-severity", 12.0),
            ("azctl-alerts-col-alert", 40.0),
            ("azctl-alerts-col-opened", 24.0),
            ("azctl-alerts-col-resolved", 24.0),
        ],
        rows,
        app,
    ));
    col.add_child(card("azctl-alerts-resolved", body).with_id(ids::id(id::HISTORY)));
}

fn delivery_card(col: &mut Dom, d: &AlertsDoc, app: &RefAny) {
    let yes = |b: bool| t(if b { "azctl-alerts-set" } else { "azctl-alerts-not-set" });
    let ran = d
        .watcher_ran_at
        .map_or_else(|| t("azctl-alerts-never-reported"), crate::format::utc);
    let mut body = vcol(
        "min-width: 0px;",
        vec![facts(vec![
            ("azctl-alerts-watcher-ran", ran),
            ("azctl-alerts-discord", yes(d.channels.discord)),
            ("azctl-alerts-webhook", yes(d.channels.webhook)),
            ("azctl-alerts-ping", yes(d.channels.ping)),
        ])],
    );
    body.add_child(primary("azctl-alerts-test", id::TEST, app, Act::AlertTest));
    col.add_child(card_help("azctl-alerts-delivery", "azctl-alerts-delivery-tip", Vec::new(), body).with_id(ids::id(id::DELIVERY)));
}

/// The Alerts page.
pub fn view(s: &AzCtl, app: &RefAny) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new());
    match slot(s, app, "alerts", "azctl-alerts-slot", &mut col).map(|d| &d.body) {
        Some(Body::Alerts(d)) => {
            open_card(&mut col, s, d, app);
            mutes_card(&mut col, d, app);
            silences_card(&mut col, s, app);
            delivery_card(&mut col, d, app);
            history_card(&mut col, d, app);
        }
        _ => col.add_child(pending(s, "alerts", "azctl-alerts-slot")),
    }
    col
}

#[cfg(test)]
#[path = "tests/alerts_tests.rs"]
mod tests;

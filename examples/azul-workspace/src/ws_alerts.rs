//! The Alerts tab: what fires now, what was silenced, the rules, and what happened lately.
//!
//! The alerts that fire are also lines of the one check list (`ws_monitor::lines`), so they show on
//! the Overview, on the page of their section, in the dot at the foot and in the badge of the
//! sidebar. This page is where one is acknowledged ("seen": it stays in the list and sends nothing
//! again) or silenced for an hour or a day, where a rule is turned off, and where the history is.
//! Nothing here sends anything outside the window: no mail, no web call.

use azul::{prelude::*, str::String as AzString};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    checks::Level,
    metrics::{
        alerts::{self, Active, Op, Phase, Rule, Severity, What},
        model::{unit_of, words_key},
        Time,
    },
};

use crate::{
    ws_actions::Act,
    ws_graphs::{rule_name, when},
    ws_lines::{fix_label, Line},
    ws_look::{self, button, card, controls, frame_page, heading, line_row, muted, plain},
    ws::Ws,
    ws_monitor::{self, MonitorAct, SILENCES},
    Manager,
};

fn act(a: MonitorAct) -> Act {
    Act::Monitor(a)
}

/// How many changes of the history the page lists.
const HISTORY_SHOWN: usize = 20;

/// The symbol of a comparison; locale-neutral.
fn op_symbol(op: Op) -> &'static str {
    match op {
        Op::Gt => ">",
        Op::Ge => "\u{2265}",
        Op::Lt => "<",
        Op::Le => "\u{2264}",
        Op::Eq => "=",
        Op::Ne => "\u{2260}",
        Op::RisesBy => "+",
    }
}

/// A rule in a sentence: when its metric, compared with its number, for how long.
pub(crate) fn condition(rule: &Rule) -> String {
    let unit = unit_of(&rule.metric);
    let metric = t(&words_key(&rule.metric));
    let value = unit.format(rule.value.get());
    let minutes = rule.for_seconds / 60;
    let base = if rule.op == Op::RisesBy {
        t_args(
            "azworkspace-monitor-rule-rises",
            &[("metric", Arg::from(metric)), ("value", Arg::from(value)), ("minutes", Arg::from(rule.window / 60))],
        )
    } else {
        t_args("azworkspace-monitor-rule-when", &[("metric", Arg::from(metric)), ("op", Arg::from(op_symbol(rule.op))), ("value", Arg::from(value))])
    };
    if minutes == 0 {
        base
    } else {
        format!("{base} {}", t_args("azworkspace-monitor-rule-for", &[("minutes", Arg::from(minutes))]))
    }
}

/// Whether a silence covers the alert.
fn is_silenced(state: &alerts::AlertState, active: &Active, now: Time) -> bool {
    state.silences.iter().any(|s| {
        s.from <= now && now < s.until && s.rule.as_deref().map_or(true, |r| r == active.rule) && s.labels.iter().all(|(k, v)| active.key.label(k) == Some(v.as_str()))
    })
}

fn level_ink(severity: Severity) -> Level {
    severity.level()
}

/// The page of the Alerts view.
pub(crate) fn page(m: &Manager, app: &RefAny, lines: &[Line]) -> Dom {
    let ws = &m.ws;
    let now = ws_monitor::now();
    let state = &ws.monitor.engine.alerts;
    let mut children: Vec<Dom> = Vec::new();

    let firing = lines.iter().filter(|l| l.id.starts_with("alert:")).count();
    let summary = if firing == 0 { t("azworkspace-alerts-none") } else { t_args("azworkspace-alerts-count", &[("count", Arg::from(firing))]) };
    children.push(heading(&summary).with_id(AzString::from("workspace-alerts-summary")));

    // what fires now, and what is silenced
    let name_of = |label: &str, value: &str| if label == "server" { ws.workspace.server(value).map(|s| s.name.clone()) } else { None };
    let mut rows: Vec<Dom> = Vec::new();
    for active in state.active.iter().filter(|a| a.phase != Phase::Pending) {
        let Some(rule) = ws.monitor.engine.rules.iter().find(|r| r.id == active.rule && r.enabled) else { continue };
        let words = alerts::words_of(rule, &active.key, active.value.get(), &name_of);
        let silenced = is_silenced(state, active, now);
        let ago = ws_look::ago_seconds(now.saturating_sub(active.fired_at));
        let mut text = format!("{} {}", ws_look::say(&words), t_args("azworkspace-alerts-since", &[("ago", Arg::from(ago))]));
        if active.acked.is_some() {
            text = format!("{text} {}", t("azworkspace-alerts-seen"));
        }
        if silenced {
            text = format!("{text} {}", t("azworkspace-alerts-silenced"));
        }
        let id = format!("alert:{}:{}", rule.id, alerts::labels_text(&active.key));
        let mut end: Vec<Dom> = Vec::new();
        if !silenced {
            if active.acked.is_none() {
                end.push(button(app, "azworkspace-alerts-ack", &format!("workspace-alert-ack-{}", rule.id), act(MonitorAct::Ack(rule.id.clone(), active.key.clone()))));
            }
            for (i, seconds) in SILENCES.iter().enumerate() {
                let label = if *seconds < 86_400 { "azworkspace-alerts-silence-hour" } else { "azworkspace-alerts-silence-day" };
                end.push(button(app, label, &format!("workspace-alert-silence-{}-{i}", rule.id), act(MonitorAct::Silence(rule.id.clone(), active.key.clone(), *seconds))));
            }
            if let Some(label) = rule.fix.and_then(fix_label) {
                end.push(button(app, label, &format!("workspace-alert-fix-{}", rule.id), Act::Fix(id.clone())));
            }
        }
        let source = active.key.label("server").and_then(|s| name_of("server", s)).unwrap_or_default();
        rows.push(line_row(&format!("workspace-alert-{}", rule.id), level_ink(rule.severity), &source, &text, vec![controls(end)]));
    }
    if rows.is_empty() {
        children.push(card("workspace-alerts-firing", vec![muted(&t("azworkspace-alerts-quiet"))]));
    } else {
        let mut all = vec![heading(&t("azworkspace-alerts-firing"))];
        all.extend(rows);
        children.push(card("workspace-alerts-firing", all));
    }

    // silences
    let live: Vec<(usize, &alerts::Silence)> = state.silences.iter().enumerate().filter(|(_, s)| s.until > now).collect();
    if !live.is_empty() {
        let mut all = vec![heading(&t("azworkspace-alerts-silences"))];
        for (index, silence) in live {
            let what = match &silence.rule {
                Some(rule) => ws.monitor.engine.rules.iter().find(|r| r.id == *rule).map_or_else(|| rule.clone(), rule_name),
                None => t("azworkspace-alerts-every-rule"),
            };
            let labels = silence.labels.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", ");
            let mut text = t_args("azworkspace-alerts-silence-line", &[("rule", Arg::from(what)), ("until", Arg::from(when(silence.until)))]);
            if !labels.is_empty() {
                text = format!("{text} ({labels})");
            }
            all.push(side_by_side(
                ws,
                "gap: 10px; align-items: center; flex-wrap: wrap;",
                vec![
                    pieces::block("flex-grow: 1; min-width: 0px; font-size: 13px;", pieces::text(text)),
                    button(app, "azworkspace-alerts-unsilence", &format!("workspace-alert-unsilence-{index}"), act(MonitorAct::Unsilence(index))),
                ],
            ));
        }
        children.push(card("workspace-alerts-silences", all));
    }

    // the rules
    let mut all = vec![heading(&t("azworkspace-alerts-rules")), muted(&t("azworkspace-alerts-rules-note"))];
    for rule in &ws.monitor.engine.rules {
        let toggle = if rule.enabled {
            button(app, "azworkspace-alerts-turn-off", &format!("workspace-rule-{}", rule.id), act(MonitorAct::RuleOn(rule.id.clone(), false)))
        } else {
            button(app, "azworkspace-alerts-turn-on", &format!("workspace-rule-{}", rule.id), act(MonitorAct::RuleOn(rule.id.clone(), true)))
        };
        let severity = t(if rule.severity == Severity::Broken { "azworkspace-alerts-broken" } else { "azworkspace-alerts-look" });
        let name = rule_name(rule);
        all.push(side_by_side(
            ws,
            "gap: 10px; align-items: center; flex-wrap: wrap; padding: 4px 0px;",
            vec![
                pieces::column(
                    "flex-grow: 1; min-width: 0px; gap: 1px;",
                    vec![
                        pieces::block(if rule.enabled { "font-size: 13px; font-weight: bold;" } else { "font-size: 13px; opacity: 0.6;" }, pieces::text(name)),
                        muted(&format!("{} \u{b7} {severity}", condition(rule))),
                    ],
                ),
                toggle,
            ],
        ));
    }
    children.push(card("workspace-alerts-rules", all));

    // the history
    let mut all = vec![heading(&t("azworkspace-alerts-history"))];
    if state.history.is_empty() {
        all.push(muted(&t("azworkspace-alerts-history-none")));
    }
    for change in state.history.iter().rev().take(HISTORY_SHOWN) {
        let name = ws.monitor.engine.rules.iter().find(|r| r.id == change.rule).map_or_else(|| change.rule.clone(), rule_name);
        let what = t(match change.what {
            What::Fired => "azworkspace-alerts-did-fire",
            What::Resolved => "azworkspace-alerts-did-resolve",
            What::Acked => "azworkspace-alerts-did-ack",
            What::Silenced => "azworkspace-alerts-did-silence",
        });
        let tail = if change.labels.is_empty() { String::new() } else { format!(" ({})", change.labels) };
        all.push(plain(&format!("{}  {name}{tail}: {what}", when(change.t))));
    }
    children.push(card("workspace-alerts-history", all));
    frame_page("workspace-page-alerts", children)
}

/// A text and a button: side by side on a desktop, one below the other on a phone, so every row of the list looks the same.
fn side_by_side(ws: &Ws, row_css: &str, children: Vec<Dom>) -> Dom {
    if ws.phone {
        pieces::column("gap: 6px; padding: 4px 0px; align-items: flex-start;", children)
    } else {
        pieces::flex_row(row_css, children)
    }
}

#[cfg(test)]
#[path = "ws_alerts_test.rs"]
mod ws_alerts_test;

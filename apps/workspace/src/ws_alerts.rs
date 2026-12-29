//! The page of the alerts, in three panes.
//!
//! "Aktiv" is what is wrong now, the worst first: the alerts of the rules, one line for each cause, and what a look at a server or a domain
//! found that no rule watches. It is the list that the bell counts. A line says the thing itself, since when, and where; it can be silenced
//! for a time or until it is mended. What is silenced and what happened is folded below.
//!
//! "Regeln" is what is watched: each rule as a sentence, how bad it is, who is told, and whether it is on. There are only the rules for what
//! the workspace has: without a website no rule about websites.
//!
//! "Verlauf" is what this app did since it was started, but for what was done on one server: that is on the page of the server.

use azul::prelude::*;
use azul_appkit::{
    commands::{Choice, Command, Commands},
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::ServerRole,
    checks::Level,
    metrics::{
        alerts::{About, AlertId, Cause, Change, Covers, Incident, Rule, Severity, Silence, What},
        condition::{Scope, Subject},
        Time,
    },
};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_alert_words::{self as words, condition, moment, sentence, severity_key, since, tell_key, until},
    ws_commands::{bare_switch, choice, page_bar, row_dots, with_menu},
    ws_graphs::rule_name,
    ws_lines::{fix_label, Kind, Line, Place},
    ws_look::{button, card, frame_page, heading, level_colour, line_row, muted, plain, pressable, say},
    ws_monitor::{self, HowLong, MonitorAct, Pane, Part},
    ws_rule_editor::{self, RuleAct},
    Manager,
};

fn act(a: MonitorAct) -> Act {
    Act::Monitor(a)
}

/// How many changes of the history the page lists.
const HISTORY_SHOWN: usize = 30;

/// The parts of the list of rules, in their order.
const SUBJECTS: [Subject; 8] = [Subject::Server, Subject::Mail, Subject::Domain, Subject::Website, Subject::Runner, Subject::Watched, Subject::Storage, Subject::Workspace];

/// A name that can be an id in the window.
pub(crate) fn slug(text: &str) -> String {
    text.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// The page of the Alerts view.
pub(crate) fn page(m: &Manager, app: &RefAny, lines: &[Line]) -> Dom {
    let ws = &m.ws;
    let faults = faults(ws, lines);
    let panes = [
        Choice::new("active", t_args("azworkspace-alerts-active", &[("count", Arg::from(faults.len()))]), act(MonitorAct::Alerts(Pane::Active))),
        Choice::new("rules", "azworkspace-alerts-rules", act(MonitorAct::Alerts(Pane::Rules))),
        Choice::new("history", "azworkspace-view-activity", act(MonitorAct::Alerts(Pane::History))),
    ];
    let chosen = match ws.monitor.alerts.pane {
        Pane::Active => 0,
        Pane::Rules => 1,
        Pane::History => 2,
    };
    let mut head = vec![choice(app, "workspace-alerts-pane", "azworkspace-view-alerts", &panes, Some(chosen))];
    let new = match ws.monitor.alerts.pane {
        Pane::Active | Pane::History => None,
        Pane::Rules => ws_rule_editor::new_command(ws),
    };
    if let Some(new) = new {
        head.push(page_bar(app, &Commands::of("workspace-rules", t("azworkspace-alerts-rules")).main(new)));
    }
    let mut children = vec![pieces::flex_row("gap: 12px; align-items: center; justify-content: space-between; flex-wrap: wrap; flex-shrink: 0;", head)];
    match ws.monitor.alerts.pane {
        Pane::Active => active_pane(ws, app, &faults, &mut children),
        Pane::Rules => rules_pane(ws, app, &mut children),
        Pane::History => history_pane(ws, &mut children),
    }
    frame_page("workspace-page-alerts", children)
}

/// What was done, the newest first.
fn history_pane(ws: &Ws, children: &mut Vec<Dom>) {
    if ws.activity.is_empty() {
        children.push(muted(&t("azworkspace-activity-none")));
    }
    for (i, entry) in ws.activity.iter().enumerate() {
        let level = if entry.words.key == "azworkspace-log-why" { Level::Warn } else { Level::Ok };
        children.push(line_row(&format!("workspace-activity-{i}"), level, &crate::ws_domains::ago(entry.at), &say(&entry.words), Vec::new()));
    }
}

// ---- what is wrong now ----

/// One thing that is wrong.
struct Fault {
    /// `disk-85-srv-1`: its row is `workspace-alert-` and this.
    id: String,
    severity: Severity,
    /// The line of the one list: its words, its repair and its page.
    line: Line,
    /// Since when, if a rule watches it.
    since: Option<Time>,
    about: About,
    covers: Covers,
    /// The others with the same cause.
    more: Vec<String>,
    cause: Cause,
}

/// Everything that is wrong now, the worst first. `lines` is the one list of the window. What was only not finished (`Kind::Begun`) stands on the
/// Overview, under what is left to do.
fn faults(ws: &Ws, lines: &[Line]) -> Vec<Fault> {
    let incidents = ws_monitor::incidents(ws);
    let of_rules = incidents.iter().map(|incident| of_incident(ws, incident));
    let found = lines.iter().filter(|line| !line.id.starts_with("alert:") && line.kind() == Kind::Fault).map(|line| Fault {
        id: slug(&line.id),
        severity: match line.level {
            Level::Ok => Severity::Note,
            Level::Warn => Severity::Warning,
            Level::Fail => Severity::Critical,
        },
        line: line.clone(),
        since: None,
        about: About::Check { id: line.id.clone(), source: line.source.clone(), words: line.words.clone() },
        covers: Covers::Check(line.id.clone()),
        more: Vec::new(),
        cause: Cause::Single,
    });
    let mut all: Vec<Fault> = of_rules.chain(found).collect();
    // each of the two is in its order already
    all.sort_by_key(|fault| std::cmp::Reverse(fault.severity));
    all
}

fn of_incident(ws: &Ws, incident: &Incident) -> Fault {
    let first = &incident.first;
    let place = Subject::of(&first.key.name).label().and_then(|label| first.key.label(label)).unwrap_or_default();
    Fault {
        id: slug(&format!("{}-{place}", first.rule)),
        severity: first.severity,
        line: ws_monitor::line_of(ws, incident),
        since: Some(incident.since),
        about: About::Alert(first.id()),
        covers: incident.covers.clone(),
        more: incident.more.iter().map(|line| say(&line.check.words)).collect(),
        cause: incident.cause,
    }
}

fn active_pane(ws: &Ws, app: &RefAny, faults: &[Fault], children: &mut Vec<Dom>) {
    let now = ws_monitor::now();
    if faults.is_empty() {
        children.push(pieces::block("font-size: 14px; padding: 24px 0px;", pieces::text(t("azworkspace-alerts-none"))).with_id("workspace-alerts-none"));
    } else {
        children.push(pieces::column("gap: 8px; flex-shrink: 0; min-width: 0px;", faults.iter().map(|fault| fault_row(ws, app, fault, now)).collect()).with_id("workspace-alerts-active"));
    }
    children.extend(crate::ws_watch::part(ws, app));
    let state = &ws.monitor.engine.alerts;
    if !state.quiet.is_empty() {
        let rows = || -> Vec<Dom> { state.quiet.iter().map(|silence| quiet_row(ws, app, silence, now)).collect() };
        children.push(folded(ws, app, Part::Quiet, "workspace-alerts-quiet", t_args("azworkspace-alerts-quiet", &[("count", Arg::from(state.quiet.len()))]), rows));
    }
    if !state.log.is_empty() {
        let rows = || -> Vec<Dom> { state.log.iter().rev().take(HISTORY_SHOWN).map(|change| history_row(ws, change, now)).collect() };
        children.push(folded(ws, app, Part::History, "workspace-alerts-history", t("azworkspace-alerts-history"), rows));
    }
}

/// The colour of a severity: a note has none of the warning colours.
const fn colour(severity: Severity) -> &'static str {
    match severity {
        Severity::Note => "#4a7fc1",
        Severity::Warning => level_colour(Level::Warn),
        Severity::Critical => level_colour(Level::Fail),
    }
}

/// The mark of a severity; its word stands beside it.
fn mark(severity: Severity) -> Dom {
    Dom::create_div().with_css(format!("width: 10px; height: 10px; min-width: 10px; border-radius: 5px; background: {};", colour(severity)))
}

/// Words that lead somewhere.
fn link(app: &RefAny, id: &str, text: &str, to: Act) -> Dom {
    pressable(app, pieces::block("font-size: 12px; color: system:link; cursor: pointer; min-width: 0px;", pieces::text(text)), text, to).with_id(id.to_string())
}

/// What stands under a line: the severity, since when, where.
fn below(app: &RefAny, fault: &Fault, now: Time) -> Dom {
    let mut parts = vec![pieces::block("font-size: 12px; font-weight: bold;", pieces::text(t(severity_key(fault.severity))))];
    if let Some(at) = fault.since {
        parts.push(muted(&since(now.saturating_sub(at))));
    }
    match &fault.line.place {
        // it is on this page
        Place::Alerts => {}
        place => {
            if !fault.line.source.is_empty() {
                parts.push(link(app, &format!("workspace-alert-{}-place", fault.id), &fault.line.source, act(MonitorAct::Go(place.clone()))));
            }
        }
    }
    pieces::flex_row("gap: 10px; flex-wrap: wrap; align-items: center; min-width: 0px;", parts)
}

/// "Stumm schalten", with for how long.
fn hush(app: &RefAny, fault: &Fault) -> Dom {
    let options: Vec<Choice<Act>> = HowLong::ALL
        .into_iter()
        .map(|how_long| Choice::new(how_long.id(), how_long.label(), act(MonitorAct::Silence { about: Box::new(fault.about.clone()), covers: fault.covers.clone(), how_long })))
        .collect();
    choice(app, &format!("workspace-alert-{}-silence", fault.id), "azworkspace-alerts-silence-button", &options, None)
}

/// What else can be done with a line.
fn commands(fault: &Fault) -> Commands<Act> {
    let repair = fault.line.fix.and_then(fix_label).map(|label| Command::new("fix", label, "build", Act::Fix(fault.line.id.clone())));
    let place = match &fault.line.place {
        Place::Alerts => None,
        place => Some(Command::new("place", "azworkspace-alerts-open-place", "open_in_new", act(MonitorAct::Go(place.clone())))),
    };
    let rule = match &fault.about {
        About::Alert(alert) => Some(Command::new("rule", "azworkspace-rule-edit-button", "edit", act(MonitorAct::Rule(RuleAct::Open(alert.rule.clone()))))),
        About::Check { .. } => None,
    };
    Commands::of(format!("workspace-alert-{}", fault.id), say(&fault.line.words)).with_some(repair).with_some(place).with_some(rule)
}

fn fault_row(ws: &Ws, app: &RefAny, fault: &Fault, now: Time) -> Dom {
    let list = commands(fault);
    let id = format!("workspace-alert-{}", fault.id);
    let mut said = vec![pieces::block("font-size: 14px; min-width: 0px;", pieces::text(say(&fault.line.words))), below(app, fault, now)];
    if !fault.more.is_empty() {
        let part = Part::More(fault.id.clone());
        let is_open = ws.monitor.alerts.opened.contains(&part);
        let count = &[("count", Arg::from(fault.more.len()))];
        let text = match fault.cause {
            Cause::ServerDown => t_args("azworkspace-alerts-more-follow", count),
            Cause::Single | Cause::Alike => t_args("azworkspace-alerts-more-alike", count),
        };
        said.push(fold_head(app, &format!("{id}-others"), &text, is_open, part, 12));
        if is_open {
            said.extend(fault.more.iter().map(|line| pieces::block("font-size: 12px; padding: 0px 0px 0px 18px; min-width: 0px;", pieces::text(line.clone()))));
        }
    }
    let end = pieces::flex_row("gap: 6px; align-items: center; flex-shrink: 0;", vec![hush(app, fault), row_dots(app, &list)]);
    let said = pieces::column("flex: 1 1 0px; min-width: 0px; gap: 4px;", said);
    let inside = if ws.phone {
        vec![mark(fault.severity).with_css("margin-top: 5px;"), pieces::column("flex: 1 1 0px; min-width: 0px; gap: 8px;", vec![said, end])]
    } else {
        vec![mark(fault.severity).with_css("margin-top: 5px;"), said, end]
    };
    let row = pieces::flex_row(
        "gap: 12px; align-items: flex-start; padding: 10px 12px; border: 1px solid system:separator; border-radius: 8px; min-width: 0px; flex-shrink: 0; @theme(flora) { border-radius: 3px; background: system:window-background; }",
        inside,
    );
    with_menu(row, app, &list).with_id(id)
}

// ---- what is folded ----

/// A line that folds something open.
fn fold_head(app: &RefAny, id: &str, text: &str, is_open: bool, part: Part, size: u32) -> Dom {
    let sign = if is_open { "expand_more" } else { "chevron_right" };
    let face = pieces::flex_row(
        "gap: 4px; align-items: center; cursor: pointer; min-width: 0px;",
        vec![
            Dom::create_icon(sign).with_css("font-size: 16px; width: 16px; flex-shrink: 0; opacity: 0.75;"),
            pieces::block(&format!("font-size: {size}px; min-width: 0px;"), pieces::text(text)),
        ],
    );
    pressable(app, face, text, act(MonitorAct::Fold(part))).with_id(id.to_string())
}

fn folded(ws: &Ws, app: &RefAny, part: Part, id: &str, head: String, rows: impl Fn() -> Vec<Dom>) -> Dom {
    let is_open = ws.monitor.alerts.opened.contains(&part);
    let mut all = vec![fold_head(app, &format!("{id}-head"), &head, is_open, part, 14)];
    if is_open {
        all.push(pieces::column("gap: 6px; padding: 0px 0px 0px 20px; min-width: 0px;", rows()));
    }
    pieces::column("gap: 8px; min-width: 0px; flex-shrink: 0;", all).with_id(id.to_string())
}

/// What `about` was: the words of the alert while it is there, else the name of its rule and where it was.
fn told(ws: &Ws, about: &About) -> String {
    match about {
        About::Alert(id) => {
            let engine = &ws.monitor.engine;
            let rule = engine.rules.iter().find(|rule| rule.id == id.rule);
            let active = engine.alerts.active.iter().find(|active| active.rule == id.rule && active.key == id.key);
            match (rule, active) {
                (Some(rule), Some(active)) => words::line_of(ws, rule, active),
                (rule, _) => named(ws, rule, id),
            }
        }
        About::Check { source, words, .. } => format!("{source}: {}", say(words)),
    }
}

/// The name of a rule and where it held: "Platte wird voll: Mailserver, /".
fn named(ws: &Ws, rule: Option<&Rule>, id: &AlertId) -> String {
    let name = rule.map_or_else(|| t("azworkspace-alerts-gone-rule"), rule_name);
    let place = words::place_of(ws, &id.key);
    if place.is_empty() { name } else { format!("{name}: {place}") }
}

fn quiet_row(ws: &Ws, app: &RefAny, silence: &Silence, now: Time) -> Dom {
    let id = match &silence.covers {
        Covers::Alerts(ids) => ids.first().map(|id| format!("{}-{}", id.rule, words::place_of(ws, &id.key))).unwrap_or_default(),
        Covers::Server(server) => format!("server-{server}"),
        Covers::Check(id) => id.clone(),
    };
    let end = button(app, "azworkspace-alerts-unsilence-button", &format!("workspace-quiet-{}-end", slug(&id)), act(MonitorAct::Unsilence(silence.covers.clone())));
    let said = pieces::column("flex: 1 1 0px; min-width: 0px; gap: 2px;", vec![plain(&told(ws, &silence.about)), muted(&until(silence.end, now))]);
    if ws.phone {
        pieces::column("gap: 6px; align-items: flex-start; min-width: 0px;", vec![said, end])
    } else {
        pieces::flex_row("gap: 10px; min-width: 0px;", vec![said, end])
    }
}

/// One change: when, what it was, and what happened to it.
fn history_row(ws: &Ws, change: &Change, now: Time) -> Dom {
    let about = match &change.about {
        About::Alert(id) => named(ws, ws.monitor.engine.rules.iter().find(|rule| rule.id == id.rule), id),
        About::Check { .. } => told(ws, &change.about),
    };
    let what = match change.what {
        What::Fired => t("azworkspace-alerts-did-fire"),
        What::Silenced(end) => t_args("azworkspace-alerts-did-silence", &[("until", Arg::from(until(end, now)))]),
        What::Returned => t("azworkspace-alerts-did-return"),
        What::Resolved => t("azworkspace-alerts-did-resolve"),
    };
    let at = pieces::block("font-size: 12px; opacity: 0.75; width: 110px; flex-shrink: 0;", pieces::text(moment(change.t, now)));
    let said = pieces::column("flex: 1 1 0px; min-width: 0px; gap: 1px;", vec![plain(&about), muted(&what)]);
    pieces::flex_row("gap: 10px; align-items: flex-start; min-width: 0px;", vec![at, said])
}

// ---- the rules ----

/// Whether the workspace has something that a rule about `subject` can watch.
fn has(ws: &Ws, subject: Subject) -> bool {
    let workspace = &ws.workspace;
    match subject {
        Subject::Server => !workspace.servers.is_empty(),
        Subject::Mail => workspace.servers.iter().any(|server| server.roles.contains(&ServerRole::Mail)),
        Subject::Domain => !workspace.domains.is_empty(),
        Subject::Website => !workspace.pages.list.is_empty(),
        Subject::Runner => !workspace.runner_servers().is_empty(),
        Subject::Watched => workspace.networks.list.iter().any(|network| !network.members.is_empty()),
        Subject::Storage | Subject::Workspace => false,
    }
}

/// What a new rule can be about.
pub(crate) fn subjects_of(ws: &Ws) -> Vec<Subject> {
    SUBJECTS.into_iter().filter(|subject| has(ws, *subject)).collect()
}

/// The rules about `subject` that the page shows: the shipped ones when there is something to watch, one's own always.
fn rules_of(ws: &Ws, subject: Subject) -> Vec<&Rule> {
    let is_there = has(ws, subject);
    ws.monitor.engine.rules.iter().filter(|rule| Subject::of(&rule.metric) == subject && (is_there || rule.name.is_some())).collect()
}

fn rules_pane(ws: &Ws, app: &RefAny, children: &mut Vec<Dom>) {
    let mut is_empty = true;
    for subject in SUBJECTS {
        let rules = rules_of(ws, subject);
        if rules.is_empty() {
            continue;
        }
        is_empty = false;
        let mut rows = vec![heading(&t(words::subject_key(subject)))];
        if !ws.phone {
            rows.push(table_head());
        }
        rows.extend(rules.into_iter().map(|rule| if ws.phone { rule_stack(ws, app, rule) } else { rule_line(ws, app, rule) }));
        children.push(card(&format!("workspace-rules-{}", part_name(subject)), rows));
    }
    if is_empty {
        children.push(pieces::block("font-size: 14px; padding: 24px 0px;", pieces::text(t("azworkspace-alerts-rules-none"))).with_id("workspace-rules-none"));
    }
}

pub(crate) const fn part_name(subject: Subject) -> &'static str {
    match subject {
        Subject::Server => "servers",
        Subject::Mail => "mail",
        Subject::Domain => "domains",
        Subject::Website => "websites",
        Subject::Runner => "runners",
        Subject::Watched => "watch",
        Subject::Storage => "storage",
        Subject::Workspace => "workspace",
    }
}

/// The widths of the columns: the name, the condition, for how long, how bad, who is told.
static COLUMNS: [&str; 5] = ["flex: 3 1 0px;", "flex: 4 1 0px;", "width: 84px; flex-shrink: 0;", "width: 84px; flex-shrink: 0;", "width: 130px; flex-shrink: 0;"];
/// The width of what stands behind the columns: the switch and the "...".
const END: &str = "width: 84px; flex-shrink: 0; gap: 4px; align-items: center; justify-content: flex-end;";

fn cell(column: usize, inside: Dom) -> Dom {
    pieces::block(&format!("{} min-width: 0px; font-size: 13px;", COLUMNS[column]), inside)
}

fn table_head() -> Dom {
    let heads = ["azworkspace-rule-name-label", "azworkspace-rule-condition-label", "azworkspace-rule-lasts-label", "azworkspace-rule-severity-label", "azworkspace-rule-tell-label"];
    let mut cells: Vec<Dom> = heads.iter().enumerate().map(|(at, key)| cell(at, muted(&t(key)))).collect();
    cells.push(pieces::flex_row(END, Vec::new()));
    pieces::flex_row("gap: 12px; padding: 0px 0px 4px 0px; border-bottom: 1px solid system:separator; min-width: 0px;", cells)
}

/// How long a rule waits.
fn lasts(rule: &Rule) -> String {
    if rule.for_seconds == 0 { t("azworkspace-rule-at-once") } else { words::how_long(rule.for_seconds) }
}

/// For which servers a rule holds, when it is not all of them.
fn only_for(ws: &Ws, rule: &Rule) -> Option<String> {
    match &rule.scope {
        Scope::All => None,
        Scope::Only(names) => {
            let label = Subject::of(&rule.metric).label().unwrap_or_default();
            let names: Vec<String> = names.iter().map(|name| words::name_of(ws, label, name).unwrap_or_else(|| name.clone())).collect();
            Some(t_args("azworkspace-rule-only-for", &[("names", Arg::from(names.join(", ")))]))
        }
    }
}

fn rule_switch(app: &RefAny, rule: &Rule) -> Dom {
    bare_switch(app, &format!("workspace-rule-{}", rule.id), &rule_name(rule), rule.enabled, act(MonitorAct::RuleOn(rule.id.clone(), !rule.enabled)))
}

/// The look of a rule that is off.
const fn faded(rule: &Rule) -> &'static str {
    if rule.enabled { "" } else { "opacity: 0.55;" }
}

fn severity_cell(rule: &Rule) -> Dom {
    pieces::flex_row("gap: 6px; align-items: center;", vec![mark(rule.severity), plain(&t(severity_key(rule.severity)))])
}

/// What stands at the end of a rule: the switch and the "...".
fn rule_end(app: &RefAny, rule: &Rule, list: &Commands<Act>) -> Dom {
    pieces::flex_row(END, vec![rule_switch(app, rule), row_dots(app, list)])
}

/// The words of a rule open its form.
fn opens(app: &RefAny, rule: &Rule, said: Dom) -> Dom {
    pressable(app, said, &rule_name(rule), act(MonitorAct::Rule(RuleAct::Open(rule.id.clone())))).with_id(format!("workspace-rule-open-{}", rule.id))
}

/// A rule as one line of the table.
fn rule_line(ws: &Ws, app: &RefAny, rule: &Rule) -> Dom {
    let asks = pieces::column("gap: 1px; min-width: 0px;", std::iter::once(plain(&condition(rule))).chain(only_for(ws, rule).map(|only| muted(&only))).collect());
    let shown = [pieces::block("font-weight: bold;", pieces::text(rule_name(rule))), asks, plain(&lasts(rule)), severity_cell(rule), plain(&t(tell_key(rule.tell)))];
    let cells: Vec<Dom> = shown.into_iter().enumerate().map(|(at, inside)| cell(at, inside)).collect();
    let list = ws_rule_editor::commands(ws, rule);
    let said = opens(app, rule, pieces::flex_row(&format!("flex: 1 1 0px; gap: 12px; padding: 5px 0px; align-items: center; min-width: 0px; cursor: pointer; {}", faded(rule)), cells));
    let row = pieces::flex_row("gap: 12px; align-items: center; min-width: 0px;", vec![said, rule_end(app, rule, &list)]);
    with_menu(row, app, &list).with_id(format!("workspace-rule-row-{}", rule.id))
}

/// A rule on a phone: its name and switch, the whole sentence, and how bad and who is told.
fn rule_stack(ws: &Ws, app: &RefAny, rule: &Rule) -> Dom {
    let mut said = vec![pieces::block("font-size: 14px; font-weight: bold;", pieces::text(rule_name(rule))), plain(&sentence(rule))];
    said.extend(only_for(ws, rule).map(|only| muted(&only)));
    said.push(pieces::flex_row("gap: 10px; align-items: center; flex-wrap: wrap;", vec![severity_cell(rule), muted(&t(tell_key(rule.tell)))]));
    let list = ws_rule_editor::commands(ws, rule);
    let said = opens(app, rule, pieces::column(&format!("flex: 1 1 0px; min-width: 0px; gap: 3px; {}", faded(rule)), said));
    let row = pieces::flex_row("gap: 12px; padding: 8px 0px; align-items: center; min-width: 0px;", vec![said, rule_switch(app, rule), row_dots(app, &list)]);
    with_menu(row, app, &list).with_id(format!("workspace-rule-row-{}", rule.id))
}

#[cfg(test)]
#[path = "ws_alerts_test.rs"]
mod ws_alerts_test;

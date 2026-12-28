//! The form of a rule of the alerts: a new one, one's own, or one that ships with the app.
//!
//! It asks in the order of the sentence that the rule becomes: what, over which limit, for how long, for which servers, how bad, who is told.
//! It offers only what the workspace has and what fits the metric: a state has no limit, a total can only rise. Below stand the sentence and
//! how often the rule would have fired in the numbers that are there. Nothing is kept before "Save".

use std::collections::BTreeSet;

use azul::prelude::*;
use azul_appkit::{
    commands::{Choice, Command, Commands},
    l10n::{decimal, t, t_args, t_label, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::ServerRole,
    metrics::{
        alerts::{Rule, Severity, Tell},
        condition::{faults_of, Condition, Fault, Scope, Subject},
        model::{info, unit_of},
        num::Num,
        own_rules::{self, metrics_of},
        rules, Kind, Unit,
    },
    words::{Outcome, Words},
};

use crate::{
    ws::{Field, Sheet, Ws},
    ws_actions::{Act, Effect},
    ws_alert_words::{self as words, number_of, when_key},
    ws_alerts,
    ws_commands::{choice, switch},
    ws_graphs::rule_name,
    ws_look::{button, controls, field, heading, labelled, muted, plain, primary},
    ws_monitor::{self, MonitorAct},
};

/// What a button of the form, or of the menu of a rule, does.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RuleAct {
    New,
    /// The form of the rule with this id.
    Open(String),
    /// The form of a new rule that starts as this one.
    Copy(String),
    Subject(Subject),
    Metric(&'static str),
    Way(Way),
    Fault(Fault),
    Scale(Scale),
    Within(u64),
    Lasts(u64),
    Reach(Reach),
    /// Takes a server (a domain, a website) in or out.
    Place(String),
    Severity(Severity),
    Tell(Tell),
    Save,
    Cancel,
    /// A rule that ships with the app is as it ships again.
    Reset(String),
    Delete(String),
}

/// A text of the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RuleField {
    Name,
    Limit,
}

/// The four ways a condition asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    Over,
    Under,
    Rises,
    Fault,
}

impl Way {
    /// The ways that fit a metric.
    fn all_of(metric: &str) -> &'static [Way] {
        match info(metric).map(|info| info.kind) {
            Some(Kind::Gauge) => &[Way::Over, Way::Under, Way::Rises],
            Some(Kind::Counter) => &[Way::Rises],
            Some(Kind::State) | None => &[Way::Fault],
        }
    }

    const fn of(when: Condition) -> Way {
        match when {
            Condition::Over(_) => Way::Over,
            Condition::Under(_) => Way::Under,
            Condition::Rises { .. } => Way::Rises,
            Condition::Fault(_) => Way::Fault,
        }
    }

    const fn id(self) -> &'static str {
        match self {
            Way::Over => "over",
            Way::Under => "under",
            Way::Rises => "rises",
            Way::Fault => "fault",
        }
    }

    /// The key of its words. A fault has none: it is the only way of its metric and is not asked for.
    const fn label(self) -> &'static str {
        match self {
            Way::Over => "azworkspace-rule-way-over-label",
            Way::Under => "azworkspace-rule-way-under-label",
            Way::Rises => "azworkspace-rule-way-rises-label",
            Way::Fault => "",
        }
    }
}

/// The unit a limit is typed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scale {
    /// The unit of the metric itself: percent, days, a count.
    Plain,
    Mebi,
    Gibi,
    Minutes,
    Hours,
    Days,
}

impl Scale {
    /// The units that a limit of `unit` can be typed in, the smallest first.
    const fn all_of(unit: Unit) -> &'static [Scale] {
        match unit {
            Unit::Bytes => &[Scale::Mebi, Scale::Gibi],
            Unit::Seconds => &[Scale::Minutes, Scale::Hours, Scale::Days],
            Unit::None | Unit::Percent | Unit::BytesPerSecond | Unit::Milliseconds | Unit::Days | Unit::Count | Unit::Ratio => &[Scale::Plain],
        }
    }

    const fn factor(self) -> f64 {
        match self {
            Scale::Plain => 1.0,
            Scale::Mebi => 1_048_576.0,
            Scale::Gibi => 1_073_741_824.0,
            Scale::Minutes => 60.0,
            Scale::Hours => 3600.0,
            Scale::Days => 86_400.0,
        }
    }

    /// The greatest unit that says `value` whole: 3600 seconds are 1 hour, 5400 are 90 minutes.
    fn of(unit: Unit, value: f64) -> Scale {
        let all = Scale::all_of(unit);
        let whole = all.iter().rev().find(|scale| value >= scale.factor() && (value / scale.factor()).fract() == 0.0);
        whole.or(all.first()).copied().unwrap_or(Scale::Plain)
    }

    const fn id(self) -> &'static str {
        match self {
            Scale::Plain => "plain",
            Scale::Mebi => "mebi",
            Scale::Gibi => "gibi",
            Scale::Minutes => "minutes",
            Scale::Hours => "hours",
            Scale::Days => "days",
        }
    }

    /// Its words: a key of the resources, or the sign of the unit.
    fn label(self, unit: Unit) -> &'static str {
        match self {
            Scale::Plain if unit == Unit::Days => "azworkspace-rule-days-label",
            Scale::Plain => unit.suffix().trim(),
            Scale::Mebi => "MiB",
            Scale::Gibi => "GiB",
            Scale::Minutes => "azworkspace-rule-minutes-label",
            Scale::Hours => "azworkspace-rule-hours-label",
            Scale::Days => "azworkspace-rule-days-label",
        }
    }
}

/// For which of its servers (domains, websites) a rule holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reach {
    All,
    Chosen,
}

/// For how long the condition has to hold, as the form offers it, in seconds.
static LASTS: [u64; 11] = [0, 60, 300, 600, 900, 1800, 3600, 7200, 21_600, 43_200, 86_400];
/// In which time a value rises.
static WITHIN: [u64; 7] = [300, 900, 1800, 3600, 21_600, 43_200, 86_400];
/// The time a rise starts with.
const FIRST_WITHIN: u64 = 3600;

/// The rule that is being made or changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RuleEditor {
    /// The rule as it was, with what a choice has set since. The fields below go before it.
    rule: Rule,
    name: String,
    way: Way,
    /// The limit as it is typed.
    limit: String,
    scale: Scale,
    within: u64,
    reach: Reach,
    chosen: BTreeSet<String>,
}

impl RuleEditor {
    fn of(rule: Rule) -> RuleEditor {
        let unit = unit_of(&rule.metric);
        let value = rule.when.limit().map(Num::get);
        let scale = value.map_or(Scale::Plain, |value| Scale::of(unit, value));
        let (reach, chosen) = match &rule.scope {
            Scope::All => (Reach::All, BTreeSet::new()),
            Scope::Only(names) => (Reach::Chosen, names.iter().cloned().collect()),
        };
        RuleEditor {
            name: if rule.name.is_some() || rules::shipped(&rule.id).is_some() { rule_name(&rule) } else { String::new() },
            way: Way::of(rule.when),
            limit: value.map(|value| decimal(&Num::of(value / scale.factor()).get().to_string())).unwrap_or_default(),
            scale,
            within: match rule.when {
                Condition::Rises { by: _, within } => within,
                Condition::Over(_) | Condition::Under(_) | Condition::Fault(_) => FIRST_WITHIN,
            },
            reach,
            chosen,
            rule,
        }
    }

    /// A new rule about `metric`.
    fn new(metric: &str) -> Option<RuleEditor> {
        own_rules::draft(metric, "").map(|rule| RuleEditor::of(Rule { name: None, ..rule }))
    }

    /// Whether the rule ships with the app: what it is about stays.
    fn is_shipped(&self) -> bool {
        rules::shipped(&self.rule.id).is_some()
    }

    fn is_new(&self) -> bool {
        self.rule.id.is_empty()
    }

    /// Another metric: the condition starts with one that fits it. How bad it is and who is told stay.
    fn pick_metric(&mut self, metric: &str) {
        if metric == self.rule.metric {
            return;
        }
        let Some(first) = RuleEditor::new(metric) else { return };
        let is_same_subject = Subject::of(metric) == Subject::of(&self.rule.metric);
        let (reach, chosen) = if is_same_subject { (self.reach, std::mem::take(&mut self.chosen)) } else { (Reach::All, BTreeSet::new()) };
        let rule = Rule { id: self.rule.id.clone(), severity: self.rule.severity, tell: self.rule.tell, enabled: self.rule.enabled, ..first.rule };
        *self = RuleEditor { rule, name: std::mem::take(&mut self.name), reach, chosen, ..first };
    }

    /// Keeps what is typed.
    pub(crate) fn set(&mut self, field: RuleField, text: &str) {
        match field {
            RuleField::Name => self.name = text.to_string(),
            RuleField::Limit => self.limit = text.to_string(),
        }
    }

    #[cfg(test)]
    pub(crate) fn text(&self, field: RuleField) -> &str {
        match field {
            RuleField::Name => &self.name,
            RuleField::Limit => &self.limit,
        }
    }

    fn typed_limit(&self) -> Outcome<Num> {
        number_of(&self.limit).and_then(|value| Num::new(value * self.scale.factor())).ok_or_else(|| Words::new("azworkspace-monitor-threshold-invalid"))
    }

    /// The name that is kept. A rule without one is called after what it is about; one that ships with the app keeps the words of the app.
    fn kept_name(&self) -> Option<String> {
        let typed = self.name.trim();
        if self.is_shipped() {
            let own = rule_name(&Rule { name: None, ..self.rule.clone() });
            return (!typed.is_empty() && typed != own).then(|| typed.to_string());
        }
        Some(if typed.is_empty() { t(&when_key(&self.rule.metric)) } else { typed.to_string() })
    }

    /// The rule that the form says.
    ///
    /// # Errors
    ///
    /// The words that say what is wrong with it.
    pub(crate) fn build(&self) -> Outcome<Rule> {
        let when = match self.way {
            Way::Over => Condition::Over(self.typed_limit()?),
            Way::Under => Condition::Under(self.typed_limit()?),
            Way::Rises => Condition::Rises { by: self.typed_limit()?, within: self.within },
            Way::Fault => match self.rule.when {
                Condition::Fault(fault) => Condition::Fault(fault),
                Condition::Over(_) | Condition::Under(_) | Condition::Rises { .. } => Condition::Fault(Fault::Any),
            },
        };
        let scope = match self.reach {
            Reach::All => Scope::All,
            Reach::Chosen => Scope::Only(self.chosen.iter().cloned().collect()),
        };
        Ok(Rule { name: self.kept_name(), when, scope, ..self.rule.clone() })
    }
}

/// The rule of the form when it can be saved.
fn fit_rule(ws: &Ws, editor: &RuleEditor) -> Outcome<Rule> {
    let rule = editor.build()?;
    own_rules::check(&rule, &ws.workspace.monitor.settings)?;
    Ok(rule)
}

/// What a rule about `subject` can be for: the value of the label and the name a person reads.
fn places_of(ws: &Ws, subject: Subject, metric: &str) -> Vec<(String, String)> {
    let workspace = &ws.workspace;
    let twice = |name: &String| (name.clone(), name.clone());
    match subject {
        Subject::Server => workspace.servers.iter().map(|server| (server.id.clone(), server.name.clone())).collect(),
        Subject::Mail => workspace.servers.iter().filter(|server| server.roles.contains(&ServerRole::Mail)).map(|server| (server.id.clone(), server.name.clone())).collect(),
        Subject::Domain => workspace.domains.iter().map(|domain| twice(&domain.name)).collect(),
        Subject::Website => workspace.pages.list.iter().map(|page| (page.address.clone(), page.name.clone())).collect(),
        Subject::Runner | Subject::Watched => {
            let label = subject.label().unwrap_or_default();
            let names: BTreeSet<String> = ws.monitor.engine.store().matching(metric, &[]).iter().filter_map(|(key, _)| key.label(label).map(str::to_string)).collect();
            names.iter().map(twice).collect()
        }
        Subject::Storage | Subject::Workspace => Vec::new(),
    }
}

// ---- what a button does ----

fn open(ws: &mut Ws, editor: RuleEditor) {
    ws.monitor.alerts.editor = Some(editor);
    ws.sheet = Sheet::Rule;
}

fn rule_of(ws: &Ws, id: &str) -> Option<Rule> {
    ws.monitor.engine.rules.iter().find(|rule| rule.id == id).cloned()
}

/// Changes the open form.
fn change(ws: &mut Ws, how: impl FnOnce(&mut RuleEditor)) {
    if let Some(editor) = &mut ws.monitor.alerts.editor {
        how(editor);
    }
}

pub(crate) fn reduce(ws: &mut Ws, act: RuleAct, out: &mut Vec<Effect>) {
    match act {
        RuleAct::New => {
            let first = ws_alerts::subjects_of(ws).into_iter().find_map(|subject| metrics_of(subject).into_iter().next());
            if let Some(editor) = first.and_then(RuleEditor::new) {
                open(ws, editor);
            }
        }
        RuleAct::Open(id) => match rule_of(ws, &id) {
            Some(rule) => open(ws, RuleEditor::of(rule)),
            None => ws.notice = Some(Words::new("azworkspace-monitor-no-rule")),
        },
        RuleAct::Copy(id) => {
            if let Some(rule) = rule_of(ws, &id) {
                let name = t_args("azworkspace-graphs-copy-title", &[("name", Arg::from(rule_name(&rule)))]);
                open(ws, RuleEditor::of(Rule { id: String::new(), name: Some(name), enabled: true, ..rule }));
            }
        }
        RuleAct::Subject(subject) => change(ws, |editor| {
            if let Some(metric) = metrics_of(subject).first().filter(|_| subject != Subject::of(&editor.rule.metric)) {
                editor.pick_metric(metric);
            }
        }),
        RuleAct::Metric(metric) => change(ws, |editor| editor.pick_metric(metric)),
        RuleAct::Way(way) => change(ws, |editor| editor.way = way),
        RuleAct::Fault(fault) => change(ws, |editor| editor.rule.when = Condition::Fault(fault)),
        RuleAct::Scale(scale) => change(ws, |editor| editor.scale = scale),
        RuleAct::Within(seconds) => change(ws, |editor| editor.within = seconds),
        RuleAct::Lasts(seconds) => change(ws, |editor| editor.rule.for_seconds = seconds),
        RuleAct::Reach(reach) => change(ws, |editor| editor.reach = reach),
        RuleAct::Place(place) => change(ws, |editor| {
            if !editor.chosen.remove(&place) {
                editor.chosen.insert(place);
            }
        }),
        RuleAct::Severity(severity) => change(ws, |editor| editor.rule.severity = severity),
        RuleAct::Tell(tell) => change(ws, |editor| editor.rule.tell = tell),
        RuleAct::Save => save(ws, out),
        RuleAct::Cancel => ws.close_sheet(),
        RuleAct::Reset(id) => ws_monitor::change_rules(ws, out, |monitor| monitor.reset_rule(&id)),
        RuleAct::Delete(id) => ws_monitor::change_rules(ws, out, |monitor| monitor.delete_rule(&id)),
    }
}

/// The form stays open with its texts when the rule is not fit.
fn save(ws: &mut Ws, out: &mut Vec<Effect>) {
    let Some(editor) = ws.monitor.alerts.editor.clone() else { return };
    let rule = match fit_rule(ws, &editor) {
        Ok(rule) => rule,
        Err(words) => {
            ws.notice = Some(words);
            return;
        }
    };
    let is_new = editor.is_new();
    ws.notice = None;
    ws_monitor::change_rules(ws, out, |monitor| if is_new { monitor.add_rule(rule).map(|_id| ()) } else { monitor.change_rule(rule) });
    // too many rules: the words are on the form
    if ws.notice.is_none() {
        ws.close_sheet();
    }
}

// ---- the form ----

fn act(a: RuleAct) -> Act {
    Act::Monitor(MonitorAct::Rule(a))
}

/// What can be done with a rule.
pub(crate) fn commands(ws: &Ws, rule: &Rule) -> Commands<Act> {
    let id = &rule.id;
    let is_changed = ws.workspace.monitor.is_changed(id);
    let is_own = rules::shipped(id).is_none();
    Commands::of(format!("workspace-rule-{id}"), rule_name(rule))
        .with(Command::new("edit", "azworkspace-rule-edit-button", "edit", act(RuleAct::Open(id.clone()))))
        .with(Command::new("copy", "azworkspace-rule-copy-button", "content_copy", act(RuleAct::Copy(id.clone()))))
        .with_some(is_changed.then(|| Command::new("reset", "azworkspace-rule-reset-button", "restore", act(RuleAct::Reset(id.clone())))))
        .danger_some(is_own.then(|| Command::new("delete", "azworkspace-rule-delete-button", "delete", Act::Ask(Box::new(act(RuleAct::Delete(id.clone())))))))
}

/// "Neue Regel", when there is something to watch.
pub(crate) fn new_command(ws: &Ws) -> Option<Command<Act>> {
    (!ws_alerts::subjects_of(ws).is_empty()).then(|| Command::new("workspace-rule-new", "azworkspace-rule-new-button", "add", act(RuleAct::New)))
}

/// One out of a few, with its label above it.
fn asked<T: PartialEq>(app: &RefAny, id: &str, label: &str, options: Vec<(String, String, T)>, chosen: &T, to: impl Fn(T) -> RuleAct) -> Dom {
    let at = options.iter().position(|(_, _, value)| value == chosen);
    let options: Vec<Choice<Act>> = options.into_iter().map(|(id, words, value)| Choice::new(id, words, act(to(value)))).collect();
    labelled(label, choice(app, id, label, &options, at), "gap: 3px; min-width: 0px;")
}

/// The spans to choose from, with the one that is chosen among them.
fn spans(offered: &[u64], chosen: u64) -> Vec<(String, String, u64)> {
    let all: BTreeSet<u64> = offered.iter().copied().chain([chosen]).collect();
    let words = |seconds: u64| if seconds == 0 { t("azworkspace-rule-at-once") } else { words::how_long(seconds) };
    all.into_iter().map(|seconds| (seconds.to_string(), words(seconds), seconds)).collect()
}

fn row(parts: Vec<Dom>) -> Dom {
    pieces::flex_row("gap: 12px; flex-wrap: wrap; align-items: flex-end; min-width: 0px;", parts)
}

/// What the rule is about: the area and the metric.
fn about(ws: &Ws, app: &RefAny, editor: &RuleEditor) -> Dom {
    let metric = editor.rule.metric.as_str();
    let subject = Subject::of(metric);
    let mut subjects = ws_alerts::subjects_of(ws);
    if !subjects.contains(&subject) {
        subjects.push(subject);
    }
    let areas = subjects.into_iter().map(|one| (ws_alerts::part_name(one).to_string(), words::subject_key(one).to_string(), one)).collect();
    let metrics = metrics_of(subject).into_iter().map(|name| (name.to_string(), when_key(name), name)).collect();
    let chosen = info(metric).map_or("", |info| info.name);
    row(vec![
        asked(app, "workspace-rule-subject", "azworkspace-rule-subject-label", areas, &subject, RuleAct::Subject),
        asked(app, "workspace-rule-metric", "azworkspace-rule-metric-label", metrics, &chosen, RuleAct::Metric),
    ])
}

/// The condition: over or under, the limit, its unit, and for a rise in which time.
fn asks(app: &RefAny, editor: &RuleEditor) -> Option<Dom> {
    let (metric, unit) = (editor.rule.metric.as_str(), unit_of(&editor.rule.metric));
    if editor.way == Way::Fault {
        let faults = faults_of(metric);
        let Condition::Fault(chosen) = editor.rule.when else { return None };
        // with one fault the metric says it all
        return (faults.len() > 1).then(|| {
            let options = faults.iter().map(|fault| match fault {
                Fault::Any => ("any".to_string(), when_key(metric), Fault::Any),
                Fault::Broken => ("broken".to_string(), format!("{}-broken", when_key(metric)), Fault::Broken),
            });
            asked(app, "workspace-rule-fault", "azworkspace-rule-condition-label", options.collect(), &chosen, RuleAct::Fault)
        });
    }
    let ways = Way::all_of(metric).iter().map(|way| (way.id().to_string(), way.label().to_string(), *way)).collect();
    let mut parts = vec![
        asked(app, "workspace-rule-way", "azworkspace-rule-condition-label", ways, &editor.way, RuleAct::Way),
        field(app, Field::Rule(RuleField::Limit), &editor.limit, "azworkspace-rule-limit-label", "azworkspace-rule-limit-placeholder", "workspace-rule-limit", "gap: 3px; min-width: 0px; width: 110px;"),
    ];
    let scales = Scale::all_of(unit);
    if scales.len() > 1 {
        let scales = scales.iter().map(|scale| (scale.id().to_string(), scale.label(unit).to_string(), *scale)).collect();
        parts.push(asked(app, "workspace-rule-scale", "azworkspace-rule-scale-label", scales, &editor.scale, RuleAct::Scale));
    } else {
        let sign = t_label(editor.scale.label(unit));
        if !sign.is_empty() {
            parts.push(pieces::block("font-size: 13px; padding: 0px 0px 7px 0px;", pieces::text(sign)));
        }
    }
    if editor.way == Way::Rises {
        parts.push(asked(app, "workspace-rule-within", "azworkspace-rule-within-label", spans(&WITHIN, editor.within), &editor.within, RuleAct::Within));
    }
    Some(row(parts))
}

/// For which servers. There is nothing to choose while there is one.
fn holds_for(ws: &Ws, app: &RefAny, editor: &RuleEditor) -> Option<Dom> {
    let mut places = places_of(ws, Subject::of(&editor.rule.metric), &editor.rule.metric);
    // one that is gone can be taken out
    for name in &editor.chosen {
        if !places.iter().any(|(value, _)| value == name) {
            places.push((name.clone(), name.clone()));
        }
    }
    if places.len() < 2 && editor.reach == Reach::All {
        return None;
    }
    let options = vec![
        ("all".to_string(), "azworkspace-rule-all-label".to_string(), Reach::All),
        ("chosen".to_string(), "azworkspace-rule-chosen-label".to_string(), Reach::Chosen),
    ];
    let mut parts = vec![asked(app, "workspace-rule-scope", "azworkspace-rule-scope-label", options, &editor.reach, RuleAct::Reach)];
    if editor.reach == Reach::Chosen {
        let rows = places.into_iter().map(|(value, name)| {
            let is_in = editor.chosen.contains(&value);
            switch(app, &format!("workspace-rule-place-{}", ws_alerts::slug(&value)), &name, is_in, act(RuleAct::Place(value)))
        });
        parts.push(pieces::column("gap: 6px; align-items: flex-start; min-width: 0px;", rows.collect()));
    }
    Some(pieces::column("gap: 8px; min-width: 0px;", parts))
}

/// The rule as its sentence, and what it would have done.
fn preview(ws: &Ws, editor: &RuleEditor) -> Option<Dom> {
    let rule = fit_rule(ws, editor).ok()?;
    let now = ws_monitor::now();
    let done = own_rules::rehearse(ws.monitor.engine.store(), &rule, now);
    let told = if done.lines == 0 {
        t("azworkspace-rule-no-values")
    } else {
        t_args("azworkspace-rule-rehearsal", &[("count", Arg::from(done.told)), ("moment", Arg::from(words::moment(done.from, now)))])
    };
    Some(
        pieces::column(
            "gap: 2px; padding: 8px 10px; border: 1px solid system:separator; border-radius: 6px; min-width: 0px; @theme(flora) { border-radius: 3px; }",
            vec![plain(&words::sentence(&rule)).with_id("workspace-rule-sentence"), muted(&told).with_id("workspace-rule-rehearsal")],
        )
        .with_id("workspace-rule-preview"),
    )
}

/// The title (a key) and the content of the sheet.
pub(crate) fn sheet(ws: &Ws, app: &RefAny) -> (&'static str, Dom) {
    let Some(editor) = &ws.monitor.alerts.editor else { return ("azworkspace-rule-edit-button", Dom::create_div()) };
    let title = if editor.is_new() { "azworkspace-rule-new-button" } else { "azworkspace-rule-edit-button" };
    let mut rows = Vec::new();
    // a dialog has the title in its frame
    if ws.phone {
        rows.push(heading(&t(title)));
    }
    // the name it gets when none is typed
    let name = if editor.is_shipped() { format!("azworkspace-alert-{}-name", editor.rule.id) } else { when_key(&editor.rule.metric) };
    rows.push(field(app, Field::Rule(RuleField::Name), &editor.name, "azworkspace-rule-name-label", &name, "workspace-rule-name", "gap: 3px; min-width: 0px;"));
    if !editor.is_shipped() {
        rows.push(about(ws, app, editor));
    }
    rows.extend(asks(app, editor));
    rows.push(asked(app, "workspace-rule-lasts", "azworkspace-rule-lasts-label", spans(&LASTS, editor.rule.for_seconds), &editor.rule.for_seconds, RuleAct::Lasts));
    rows.extend(holds_for(ws, app, editor));
    let severities = Severity::ALL.into_iter().map(|one| (one.code().to_string(), words::severity_key(one).to_string(), one)).collect();
    let tells = vec![("device".to_string(), words::tell_key(Tell::Device).to_string(), Tell::Device), ("nobody".to_string(), words::tell_key(Tell::Nobody).to_string(), Tell::Nobody)];
    rows.push(row(vec![
        asked(app, "workspace-rule-severity", "azworkspace-rule-severity-label", severities, &editor.rule.severity, RuleAct::Severity),
        asked(app, "workspace-rule-tell", "azworkspace-rule-tell-label", tells, &editor.rule.tell, RuleAct::Tell),
    ]));
    rows.extend(preview(ws, editor));
    rows.push(controls(vec![
        button(app, "azworkspace-cancel", "workspace-rule-cancel", act(RuleAct::Cancel)),
        primary(app, "azworkspace-save", "workspace-rule-save", act(RuleAct::Save)),
    ]));
    (title, pieces::column("gap: 12px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

#[cfg(test)]
#[path = "ws_rule_editor_test.rs"]
mod ws_rule_editor_test;

//! The alert rules a person makes or changes, and how long numbers are kept.
//!
//! - [`check`]: whether a rule can fire at all and says something true, field by field.
//! - [`rehearse`]: how often it would have fired in the numbers that are there.
//! - The edits: add, change (a shipped one too), put back, delete, duplicate, on [`Monitor`].
//! - [`Monitor::set_keep`] and [`cost`]: the three keep times, and the bytes they take.

use azlin_metrics::{
    model::{info, Kind, Unit},
    retention::{KEEP_BOUNDS, TIERS},
    store::Cell,
    Filter, Key, Limits, Store, Time,
};

use crate::{
    metrics::{
        alerts::{Covers, Rule, Severity, Tell, CLEAR_AFTER, FLAP_WINDOW},
        condition::{faults_of, Condition, Fault, Scope, Subject},
        num::Num,
        rules,
        saved::{Monitor, Settings, LIMITS},
    },
    words::{Outcome, Words},
};

/// How far back [`rehearse`] looks: a week. Older numbers are kept as days, and a day says nothing about ten minutes.
pub const REHEARSE_SECONDS: u64 = 7 * 86_400;
/// The least a rule that waits for a rise looks back.
const LEAST_WINDOW: u64 = 60;

/// Whether a rule may be saved.
///
/// # Errors
///
/// The words that say which field is wrong.
pub fn check(rule: &Rule, settings: &Settings) -> Outcome<()> {
    let Some(metric) = info(&rule.metric) else { return Err(Words::new("azworkspace-monitor-metric-invalid")) };
    match rule.name.as_deref().map(str::trim) {
        // the words of a shipped rule are the app's
        None if rules::shipped(&rule.id).is_some() => {}
        None | Some("") => return Err(Words::new("azworkspace-monitor-rule-name")),
        Some(name) if name.chars().count() > LIMITS.title_chars => return Err(Words::new("azworkspace-monitor-limit-title").arg("max", LIMITS.title_chars)),
        Some(_) => {}
    }
    if rule.filters.len() > LIMITS.filters {
        return Err(Words::new("azworkspace-monitor-limit-filters").arg("max", LIMITS.filters));
    }
    for filter in &rule.filters {
        let (label, value) = match filter {
            Filter::Eq(label, value) | Filter::Ne(label, value) => (label, value.as_str()),
            Filter::Has(label) => (label, ""),
        };
        if Key::new(&rule.metric, &[(label, value)], &Limits::default()).is_err() {
            return Err(Words::new("azworkspace-monitor-rule-filter"));
        }
    }
    match &rule.scope {
        Scope::All => {}
        Scope::Only(names) if names.is_empty() || names.len() > LIMITS.scope || Subject::of(&rule.metric).label().is_none() => return Err(Words::new("azworkspace-monitor-rule-scope")),
        Scope::Only(_) => {}
    }
    let is_percent = metric.unit == Unit::Percent;
    let is_a_value = |n: Num| n.get() >= 0.0 && (!is_percent || n.get() <= 100.0);
    let fits = match (metric.kind, rule.when) {
        (Kind::State, Condition::Fault(fault)) => faults_of(&rule.metric).contains(&fault),
        // A total only grows: its height says nothing, only by how much it rose.
        (Kind::Counter, Condition::Rises { by, within: _ }) => by.get() >= 0.0,
        // Under 0 never, over 100 % never: such a rule says nothing.
        (Kind::Gauge, Condition::Under(limit)) => is_a_value(limit) && limit.get() > 0.0,
        (Kind::Gauge, Condition::Over(limit) | Condition::Rises { by: limit, within: _ }) => is_a_value(limit) && (!is_percent || limit.get() < 100.0),
        (Kind::State, Condition::Over(_) | Condition::Under(_) | Condition::Rises { .. }) => false,
        (Kind::Counter, Condition::Over(_) | Condition::Under(_) | Condition::Fault(_)) | (Kind::Gauge, Condition::Fault(_)) => false,
    };
    if !fits {
        return Err(Words::new(match metric.kind {
            Kind::State => "azworkspace-monitor-rule-state",
            Kind::Counter => "azworkspace-monitor-rule-counter",
            Kind::Gauge => "azworkspace-monitor-rule-value",
        }));
    }
    if matches!(rule.when, Condition::Rises { by: _, within } if within < LEAST_WINDOW) {
        return Err(Words::new("azworkspace-monitor-rule-window"));
    }
    // The condition is judged on the numbers of each minute: a rule that waits longer than they are kept would never fire.
    let most = settings.retention().0.raw_keep.saturating_sub(3600);
    if reach(rule) > most {
        return Err(Words::new("azworkspace-monitor-rule-long").arg("hours", most / 3600));
    }
    Ok(())
}

/// How far back a rule needs the numbers of each minute.
fn reach(rule: &Rule) -> u64 {
    rule.for_seconds.saturating_add(rule.when.looks_back())
}

/// What a rule would have done.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rehearsal {
    /// How many lines (a disk, a server) the rule looks at. With none it would never fire.
    pub lines: usize,
    /// How often it would have told somebody.
    pub told: u32,
    /// From when to when there are numbers: a rule that fired never in one hour says little.
    pub from: Time,
    pub to: Time,
}

/// Whether the condition of a rule holds in all of a cell, and whether it holds somewhere in it. A cell is one minute, or a quarter of an hour
/// of which the smallest and the greatest value are known.
fn holds(rule: &Rule, cells: &[Cell], at: usize) -> (bool, bool) {
    let cell = &cells[at];
    match rule.when {
        Condition::Over(limit) => (cell.min > limit.get(), cell.max > limit.get()),
        Condition::Under(limit) => (cell.max < limit.get(), cell.min < limit.get()),
        Condition::Fault(fault) => (cell.min >= fault.least(), cell.max >= fault.least()),
        Condition::Rises { by, within } => {
            let before = cell.last_t.saturating_sub(within);
            let known = cells[..=at].partition_point(|one| one.last_t <= before);
            let rises = known > 0 && cell.last - cells[known - 1].last > by.get();
            (rises, rises)
        }
    }
}

/// Runs a rule over the numbers of the last week. The older ones are quarters of an hour: a condition that held for a part of one counts only
/// when the rule does not wait. So the rule may have fired once more than this says, and not once less.
#[must_use]
pub fn rehearse(store: &Store, rule: &Rule, now: Time) -> Rehearsal {
    let from = now.saturating_sub(REHEARSE_SECONDS);
    let mut out = Rehearsal::default();
    for (_, series) in rule.series(store) {
        let cells: Vec<Cell> = series.cells().into_iter().skip(series.long.len()).filter(|cell| cell.t >= from && cell.last_t <= now).collect();
        let (Some(first), Some(last)) = (cells.first(), cells.last()) else { continue };
        out.lines += 1;
        out.from = if out.from == 0 { first.t } else { out.from.min(first.t) };
        out.to = out.to.max(last.last_t);
        out.told = out.told.saturating_add(fired(rule, &cells));
    }
    out
}

/// How often the rule tells about one line: the same steps as `alerts::evaluate`, at each cell.
fn fired(rule: &Rule, cells: &[Cell]) -> u32 {
    let mut told = 0u32;
    let mut last_told: Option<Time> = None;
    // Since when the condition holds; whether the alert is on, and since when it is ending.
    let (mut since, mut is_on, mut ending): (Option<Time>, bool, Option<Time>) = (None, false, None);
    for (at, cell) in cells.iter().enumerate() {
        let (whole, part) = holds(rule, cells, at);
        let holds = if rule.for_seconds == 0 { part } else { whole };
        if holds {
            let began = *since.get_or_insert(cell.t);
            ending = None;
            if !is_on && cell.last_t.saturating_sub(began) >= rule.for_seconds {
                is_on = true;
                if last_told.is_none_or(|before| cell.last_t.saturating_sub(before) >= FLAP_WINDOW) {
                    told += 1;
                    last_told = Some(cell.last_t);
                }
            }
        } else {
            since = None;
            if is_on {
                let began = *ending.get_or_insert(cell.t);
                if cell.last_t.saturating_sub(began) >= CLEAR_AFTER {
                    (is_on, ending) = (false, None);
                }
            }
        }
    }
    told
}

fn no_rule() -> Words {
    Words::new("azworkspace-monitor-no-rule")
}

impl Monitor {
    /// Adds a rule of the person's own. It gets an id of its own.
    ///
    /// # Errors
    ///
    /// The rule is not fit ([`check`]), or there are too many.
    pub fn add_rule(&mut self, rule: Rule) -> Outcome<String> {
        check(&rule, &self.settings)?;
        if self.custom_rules.len() >= LIMITS.rules {
            return Err(Words::new("azworkspace-monitor-limit-rules").arg("max", LIMITS.rules));
        }
        let id = self.next_id("rule");
        self.custom_rules.push(Rule { id: id.clone(), name: clean(rule.name.as_deref()), ..rule });
        Ok(id)
    }

    /// Changes the rule with the id of `rule`, an own one or one that ships with the app. What the alert was says nothing about a new
    /// condition, so it starts anew. A shipped rule that is as it ships again is not kept.
    ///
    /// # Errors
    ///
    /// The rule is not there, or is not fit.
    pub fn change_rule(&mut self, rule: Rule) -> Outcome<()> {
        check(&rule, &self.settings)?;
        let before = self.rules().into_iter().find(|have| have.id == rule.id).ok_or_else(no_rule)?;
        let id = rule.id.clone();
        let rule = Rule { name: clean(rule.name.as_deref()), ..rule };
        let asks_the_same = before.metric == rule.metric && before.filters == rule.filters && before.when == rule.when && before.for_seconds == rule.for_seconds;
        let scope = rule.scope.clone();
        match rules::shipped(&id) {
            Some(shipped) => {
                self.changed.retain(|have| have.id != id);
                // on or off is kept apart, so that a change does not turn a rule on
                let rule = Rule { enabled: true, ..rule };
                if rule != shipped {
                    self.changed.push(rule);
                }
            }
            None => {
                for have in self.custom_rules.iter_mut().filter(|have| have.id == id) {
                    *have = rule.clone();
                }
            }
        }
        self.alerts.active.retain(|active| active.rule != id || (asks_the_same && scope.holds(&active.key.name, &active.key)));
        Ok(())
    }

    /// Whether a rule that ships with the app was changed.
    #[must_use]
    pub fn is_changed(&self, id: &str) -> bool {
        self.changed.iter().any(|have| have.id == id)
    }

    /// Puts a rule that ships with the app back to how it ships.
    ///
    /// # Errors
    ///
    /// No such rule ships with the app.
    pub fn reset_rule(&mut self, id: &str) -> Outcome<()> {
        self.change_rule(rules::shipped(id).ok_or_else(no_rule)?)
    }

    /// Removes an own rule, with its alerts and silences. The history keeps what it did.
    ///
    /// # Errors
    ///
    /// The rule is not there or ships with the app: that one can be turned off.
    pub fn delete_rule(&mut self, id: &str) -> Outcome<()> {
        if !self.custom_rules.iter().any(|have| have.id == id) {
            return Err(no_rule());
        }
        self.custom_rules.retain(|have| have.id != id);
        self.alerts.active.retain(|active| active.rule != id);
        self.alerts.quiet.retain(|silence| match &silence.covers {
            Covers::Alerts(alerts) => alerts.iter().any(|alert| alert.rule != id),
            Covers::Server(_) | Covers::Check(_) => true,
        });
        Ok(())
    }

    /// A copy of a rule under a name of its own, also of one that ships with the app.
    ///
    /// # Errors
    ///
    /// No such rule, a name that is not fit, or too many rules.
    pub fn duplicate_rule(&mut self, id: &str, name: &str) -> Outcome<String> {
        let rule = self.rules().into_iter().find(|have| have.id == id).ok_or_else(no_rule)?;
        self.add_rule(Rule { name: Some(name.to_string()), enabled: true, ..rule })
    }

    /// Sets how long the numbers are kept, in seconds: each minute, each quarter of an hour, each day. A time outside its bounds is moved to
    /// the bound, and the minutes are kept as long as a rule that is on needs them. Returns what is kept now.
    pub fn set_keep(&mut self, minutes: u64, quarters: u64, days: u64) -> [u64; 3] {
        let needed = self.rules().iter().filter(|rule| rule.enabled).map(reach).max().unwrap_or(0).saturating_add(3600);
        self.settings.raw_keep = minutes.max(needed);
        self.settings.mid_keep = quarters;
        self.settings.long_keep = days;
        let kept = self.settings.retention().0;
        (self.settings.raw_keep, self.settings.mid_keep, self.settings.long_keep) = (kept.raw_keep, kept.mid_keep, kept.long_keep);
        [kept.raw_keep, kept.mid_keep, kept.long_keep]
    }
}

fn clean(name: Option<&str>) -> Option<String> {
    name.map(|name| name.trim().chars().filter(|c| !c.is_control()).collect())
}

/// The bytes that `lines` series take in the file with these keep times, for each of the three: a minute is a number and a value, a longer
/// stretch is one record. The names come on top, some kilobytes in all.
#[must_use]
pub fn cost(settings: &Settings, lines: usize) -> [u64; 3] {
    /// A sample in its record, and a record of a stretch (`azlin_metrics::journal`).
    const SAMPLE: u64 = 12;
    const STRETCH: u64 = 66;
    let kept = settings.retention().0;
    let count = |keep: u64, step: u64| keep / step.max(1) * lines as u64;
    [count(kept.raw_keep, kept.raw_step) * SAMPLE, count(kept.mid_keep, kept.mid_step) * STRETCH, count(kept.long_keep, kept.long_step) * STRETCH]
}

/// The keep times a page offers for each of the three, in seconds: all inside the bounds, the shipped one among them.
#[must_use]
pub fn keep_choices(tier: usize) -> Vec<u64> {
    const DAY: u64 = 86_400;
    let offered: &[u64] = match tier {
        0 => &[DAY, 2 * DAY, 4 * DAY, 7 * DAY],
        1 => &[7 * DAY, 30 * DAY, 90 * DAY, 365 * DAY],
        _ => &[365 * DAY, 2 * 365 * DAY, 5 * 365 * DAY, 10 * 365 * DAY],
    };
    let tier = tier.min(TIERS.len() - 1);
    let (least, most) = KEEP_BOUNDS[tier];
    offered.iter().copied().filter(|keep| (least..=most).contains(keep)).collect()
}

/// A rule to start from: the metric with a condition that fits its kind.
#[must_use]
pub fn draft(metric: &str, name: &str) -> Option<Rule> {
    let metric = info(metric)?;
    Some(Rule {
        id: String::new(),
        name: Some(name.to_string()),
        metric: metric.name.to_string(),
        filters: Vec::new(),
        when: first_condition(metric.name, metric.kind, metric.unit),
        for_seconds: 600,
        scope: Scope::All,
        severity: Severity::Warning,
        tell: Tell::Device,
        fix: None,
        group: None,
        enabled: true,
    })
}

/// The condition a new rule about a metric starts with.
fn first_condition(name: &str, kind: Kind, unit: Unit) -> Condition {
    match (kind, unit) {
        (Kind::State, _) => Condition::Fault(faults_of(name).last().copied().unwrap_or(Fault::Any)),
        (Kind::Counter, Unit::Bytes) => Condition::Rises { by: Num::of(1_073_741_824.0), within: 3600 },
        (Kind::Counter, _) => Condition::Rises { by: Num::of(100.0), within: 3600 },
        (Kind::Gauge, Unit::Percent) => Condition::Over(Num::of(80.0)),
        (Kind::Gauge, Unit::Days) => Condition::Under(Num::of(14.0)),
        (Kind::Gauge, Unit::Seconds) => Condition::Over(Num::of(3600.0)),
        (Kind::Gauge, Unit::Bytes | Unit::BytesPerSecond) => Condition::Over(Num::of(1_073_741_824.0)),
        (Kind::Gauge, Unit::Milliseconds) => Condition::Over(Num::of(1000.0)),
        (Kind::Gauge, Unit::None | Unit::Count | Unit::Ratio) => Condition::Over(Num::of(10.0)),
    }
}

/// The metrics a rule can be made about, those of `subject`. The worst record of a domain is not among them: a rule is about the records one by
/// one (`mail.dns.drift`), so that the line can name the one that is wrong.
#[must_use]
pub fn metrics_of(subject: Subject) -> Vec<&'static str> {
    azlin_metrics::model::CATALOG.iter().map(|metric| metric.name).filter(|name| Subject::of(name) == subject && *name != "domain.records.drift").collect()
}

#[cfg(test)]
#[path = "own_rules_test.rs"]
mod tests;

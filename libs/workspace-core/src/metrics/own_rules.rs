//! The alert rules a person makes, and how long numbers are kept.
//!
//! - [`check`]: whether a rule can fire at all and says something true, field by field.
//! - [`rehearse`]: how often it would have fired in the numbers that are there.
//! - The edits: add, change, delete, duplicate, on [`Monitor`].
//! - [`Monitor::set_keep`] and [`cost`]: the three keep times, and the bytes they take.

use azlin_metrics::{
    model::{info, Kind, Unit},
    retention::{KEEP_BOUNDS, TIERS},
    store::Cell,
    Filter, Key, Limits, Store, Time,
};

use crate::{
    metrics::{
        alerts::{Op, Rule, CLEAR_AFTER, FLAP_WINDOW},
        num::Num,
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
    let name = rule.name.as_deref().unwrap_or("").trim();
    if name.is_empty() {
        return Err(Words::new("azworkspace-monitor-title-empty"));
    }
    if name.chars().count() > LIMITS.title_chars {
        return Err(Words::new("azworkspace-monitor-limit-title").arg("max", LIMITS.title_chars));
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
    let value = rule.value.get();
    let fits = match (metric.kind, rule.op) {
        // 0 is fine, 1 and 2 are what a rule can wait for.
        (Kind::State, op) => op == Op::Ge && (value == 1.0 || value == 2.0),
        // A total only grows: its height says nothing, only by how much it rose.
        (Kind::Counter, op) => op == Op::RisesBy && value >= 0.0,
        (Kind::Gauge, op) => {
            let is_percent = metric.unit == Unit::Percent;
            // At or over 0 always, under 0 never, over 100 % never: such a rule says nothing.
            let says_nothing = match op {
                Op::Ge | Op::Lt => value == 0.0,
                Op::Gt | Op::Le | Op::RisesBy => is_percent && value >= 100.0,
                Op::Eq | Op::Ne => false,
            };
            value.is_finite() && value >= 0.0 && (!is_percent || value <= 100.0) && !says_nothing
        }
    };
    if !fits {
        return Err(Words::new(match metric.kind {
            Kind::State => "azworkspace-monitor-rule-state",
            Kind::Counter => "azworkspace-monitor-rule-counter",
            Kind::Gauge => "azworkspace-monitor-rule-value",
        }));
    }
    if rule.op == Op::RisesBy && rule.window < LEAST_WINDOW {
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
    rule.for_seconds.saturating_add(if rule.op == Op::RisesBy { rule.window } else { 0 })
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
    let (cell, n) = (&cells[at], rule.value.get());
    let same = |v: f64| (v - n).abs() < 1e-9;
    match rule.op {
        Op::Gt => (cell.min > n, cell.max > n),
        Op::Ge => (cell.min >= n, cell.max >= n),
        Op::Lt => (cell.max < n, cell.min < n),
        Op::Le => (cell.max <= n, cell.min <= n),
        Op::Eq => (same(cell.min) && same(cell.max), cell.min <= n && cell.max >= n),
        Op::Ne => (!(cell.min <= n && cell.max >= n), !(same(cell.min) && same(cell.max))),
        Op::RisesBy => {
            let before = cell.last_t.saturating_sub(rule.window);
            let known = cells[..=at].partition_point(|one| one.last_t <= before);
            let rises = known > 0 && cell.last - cells[known - 1].last > n;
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
    for (_, series) in store.matching(&rule.metric, &rule.filters) {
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

    /// Changes an own rule: the one with the id of `rule`. What the alert was says nothing about the new condition, so it starts anew.
    ///
    /// # Errors
    ///
    /// The rule is not there or ships with the app, or is not fit.
    pub fn change_rule(&mut self, rule: Rule) -> Outcome<()> {
        check(&rule, &self.settings)?;
        let slot = self.custom_rules.iter_mut().find(|have| have.id == rule.id).ok_or_else(no_rule)?;
        let asks_the_same = slot.metric == rule.metric && slot.filters == rule.filters && slot.op == rule.op && slot.value == rule.value && slot.window == rule.window && slot.for_seconds == rule.for_seconds;
        let id = rule.id.clone();
        *slot = Rule { name: clean(rule.name.as_deref()), ..rule };
        if !asks_the_same {
            self.alerts.active.retain(|active| active.rule != id);
        }
        Ok(())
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
        self.alerts.silences.retain(|silence| silence.rule.as_deref() != Some(id));
        Ok(())
    }

    /// A copy of a rule under a name of its own, also of one that ships with the app: the way to change that one's limit.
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
    let (op, value, window) = match (metric.kind, metric.unit) {
        (Kind::State, _) => (Op::Ge, 2.0, 0),
        (Kind::Counter, _) => (Op::RisesBy, 100.0, 3600),
        (Kind::Gauge, Unit::Percent) => (Op::Gt, 80.0, 0),
        (Kind::Gauge, Unit::Days) => (Op::Lt, 14.0, 0),
        (Kind::Gauge, _) => (Op::Gt, 100.0, 0),
    };
    Some(Rule {
        id: String::new(),
        name: Some(name.to_string()),
        metric: metric.name.to_string(),
        filters: Vec::new(),
        op,
        value: Num::of(value),
        window,
        for_seconds: 600,
        severity: crate::metrics::alerts::Severity::Look,
        fix: None,
        group: None,
        enabled: true,
    })
}

#[cfg(test)]
#[path = "own_rules_test.rs"]
mod tests;

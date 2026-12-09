//! Alerts: rules over the metrics, and what they say right now.
//!
//! A rule is a metric (with label filters), a condition, "for N minutes", a severity and at most one
//! fix the app already offers. [`evaluate`] is a pure function of the store, the rules, the saved
//! alert state and the time: the same four things always give the same answer, so a run can be
//! replayed in a test and the state that is saved is only what the function cannot work out from
//! the store (that an alert was already firing, who acknowledged it, until when it is silenced).
//!
//! The states of one alert: it does not hold (nothing is kept), it holds but not yet for long enough
//! (`Pending`), it has held for long enough (`Firing`), it stopped holding and the clear time has
//! not passed (`Resolving`, still shown as firing). The clear time ([`CLEAR_AFTER`], five minutes)
//! is what keeps a value that wobbles around its limit from flickering. A flap guard
//! ([`FLAP_WINDOW`]) sends one notification for an alert that fires again within half an hour.
//!
//! A series that has no point for [`STALE_AFTER`] is not judged: what the alert was stays. (A
//! server that stopped answering is its own alert, `server-down`; the disk alert of that server
//! must not clear just because the numbers stopped.)
//!
//! Nothing here sends anything anywhere. A firing alert is a line of the check list ([`lines`]); the
//! app decides what to do with an [`Event`] that wants a notification.

use std::collections::HashSet;

use azlin_metrics::{model::unit_of, store::Point, Filter, Key, Store, Time};
use serde::{Deserialize, Serialize};

use crate::{
    checks::{Check, Fix, Level},
    metrics::num::Num,
    words::Words,
};

/// A series with no point for this long is not judged (seconds).
pub const STALE_AFTER: u64 = 15 * 60;
/// An alert that stopped holding is cleared after this long (seconds).
pub const CLEAR_AFTER: u64 = 5 * 60;
/// An alert that fires again within this long does not notify again (seconds).
pub const FLAP_WINDOW: u64 = 30 * 60;
/// The most changes the history keeps.
pub const HISTORY_MAX: usize = 200;
/// The most alerts that are tracked at once.
pub const ACTIVE_MAX: usize = 500;
/// The most silences.
pub const SILENCES_MAX: usize = 50;
/// The most flap records.
pub const NOTIFIED_MAX: usize = 200;
/// The longest a silence may be (seconds): 30 days.
pub const SILENCE_MAX_SECONDS: u64 = 30 * 86_400;

/// How a value is compared with the rule's number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Op {
    Gt,
    Ge,
    Lt,
    Le,
    Eq,
    Ne,
    /// The value is more than the number higher than it was `window` seconds earlier.
    RisesBy,
}

impl Op {
    /// A short stable name.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Op::Gt => "gt",
            Op::Ge => "ge",
            Op::Lt => "lt",
            Op::Le => "le",
            Op::Eq => "eq",
            Op::Ne => "ne",
            Op::RisesBy => "rises",
        }
    }
}

/// How bad a firing rule is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Severity {
    /// Look at it: it works, but it needs a person soon.
    Look,
    /// It is broken.
    Broken,
}

impl Severity {
    /// The level in the check list.
    #[must_use]
    pub const fn level(self) -> Level {
        match self {
            Severity::Look => Level::Warn,
            Severity::Broken => Level::Fail,
        }
    }
}

/// One rule.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    /// A stable name: `disk-95`. The words of a shipped rule are `azworkspace-alert-<id>`.
    pub id: String,
    /// The name of a rule the user made; `None` for a shipped one.
    #[serde(default)]
    pub name: Option<String>,
    pub metric: String,
    #[serde(default)]
    pub filters: Vec<Filter>,
    pub op: Op,
    pub value: Num,
    /// For [`Op::RisesBy`]: how far back the value is compared, in seconds.
    #[serde(default)]
    pub window: u64,
    /// The condition has to hold this long before the alert fires, in seconds.
    #[serde(default)]
    pub for_seconds: u64,
    pub severity: Severity,
    /// The fix the app offers for it. One of the fixes the check list already knows.
    #[serde(default)]
    pub fix: Option<Fix>,
    /// Rules of one group tell the same thing at several severities: the check list shows the worst.
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

/// Where an alert stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    Pending,
    Firing,
    Resolving,
}

/// An alert that is being tracked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Active {
    pub rule: String,
    pub key: Key,
    pub phase: Phase,
    /// When the phase began.
    pub since: Time,
    /// When it fired (0 while it is pending).
    pub fired_at: Time,
    pub acked: Option<Time>,
    /// A notification was wanted when it fired.
    pub notified: bool,
    pub value: Num,
    pub last_seen: Time,
}

/// A silence: no line and no notification for these alerts until `until`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Silence {
    /// The rule, or `None` for every rule.
    pub rule: Option<String>,
    /// Labels the series has to carry (all of them).
    pub labels: Vec<(String, String)>,
    pub from: Time,
    pub until: Time,
}

/// What happened to an alert.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum What {
    Fired,
    Resolved,
    Acked,
    Silenced,
}

/// One line of the history.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub t: Time,
    pub rule: String,
    /// The labels, `server=srv-1,mount=/`.
    pub labels: String,
    pub what: What,
}

/// When an alert last notified, for the flap guard.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notified {
    pub id: String,
    pub at: Time,
}

/// Everything that is saved of the alerts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AlertState {
    pub active: Vec<Active>,
    pub silences: Vec<Silence>,
    pub history: Vec<Change>,
    pub notified: Vec<Notified>,
}

/// What [`evaluate`] says changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    Fired,
    Resolved,
}

/// A change that the app may want to tell the user about.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub kind: EventKind,
    pub rule: String,
    pub key: Key,
    pub level: Level,
    pub value: Num,
    /// The user should be told: not silenced, not a repeat inside the flap window.
    pub notify: bool,
}

/// The labels of a key as text: `server=srv-1,mount=/` (empty for no labels).
#[must_use]
pub fn labels_text(key: &Key) -> String {
    key.labels.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(",")
}

fn cond(rule: &Rule, pts: &[Point], i: usize) -> bool {
    let v = pts[i].v;
    let n = rule.value.get();
    match rule.op {
        Op::Gt => v > n,
        Op::Ge => v >= n,
        Op::Lt => v < n,
        Op::Le => v <= n,
        Op::Eq => (v - n).abs() < 1e-9,
        Op::Ne => (v - n).abs() >= 1e-9,
        Op::RisesBy => {
            let before = pts[i].t.saturating_sub(rule.window);
            let at = pts[..=i].partition_point(|p| p.t <= before);
            at > 0 && v - pts[at - 1].v > n
        }
    }
}

/// Whether the condition holds at the newest point, and when the run of points that hold began.
fn analyse(rule: &Rule, pts: &[Point]) -> (bool, Time) {
    let last = pts.len() - 1;
    if !cond(rule, pts, last) {
        return (false, 0);
    }
    let mut start = last;
    while start > 0 && cond(rule, pts, start - 1) {
        start -= 1;
    }
    (true, pts[start].t)
}

fn silenced(silences: &[Silence], rule: &str, key: &Key, now: Time) -> bool {
    silences.iter().any(|s| {
        s.from <= now && now < s.until && s.rule.as_deref().map_or(true, |r| r == rule) && s.labels.iter().all(|(k, v)| key.label(k) == Some(v.as_str()))
    })
}

fn push_history(state: &mut AlertState, t: Time, rule: &str, key: &Key, what: What) {
    state.history.push(Change { t, rule: rule.to_string(), labels: labels_text(key), what });
    if state.history.len() > HISTORY_MAX {
        let extra = state.history.len() - HISTORY_MAX;
        state.history.drain(..extra);
    }
}

fn flap_id(rule: &str, key: &Key) -> String {
    format!("{rule}|{}", labels_text(key))
}

/// Judges every series of every enabled rule at `now`. Returns the new state and what changed.
#[must_use]
pub fn evaluate(store: &Store, rules: &[Rule], state: &AlertState, now: Time) -> (AlertState, Vec<Event>) {
    let mut next = state.clone();
    let mut events = Vec::new();
    let mut seen: HashSet<(String, Key)> = HashSet::new();
    for rule in rules.iter().filter(|r| r.enabled) {
        let level = rule.severity.level();
        for (key, series) in store.matching(&rule.metric, &rule.filters) {
            let pts = &series.raw;
            let Some(newest) = pts.last().map(|p| p.t) else { continue };
            seen.insert((rule.id.clone(), key.clone()));
            if now.saturating_sub(newest) > STALE_AFTER {
                continue;
            }
            let value = Num::of(pts[pts.len() - 1].v);
            let (holds, since) = analyse(rule, pts);
            let at = next.active.iter().position(|a| a.rule == rule.id && a.key == *key);
            if holds {
                let firing = now.saturating_sub(since) >= rule.for_seconds;
                match at {
                    None => {
                        if next.active.len() >= ACTIVE_MAX {
                            continue;
                        }
                        let mut a = Active { rule: rule.id.clone(), key: key.clone(), phase: Phase::Pending, since, fired_at: 0, acked: None, notified: false, value, last_seen: now };
                        if firing {
                            fire(&mut next, &mut events, &mut a, level, now);
                        }
                        next.active.push(a);
                    }
                    Some(i) => {
                        let mut a = next.active[i].clone();
                        a.value = value;
                        a.last_seen = now;
                        match a.phase {
                            Phase::Pending if firing => fire(&mut next, &mut events, &mut a, level, now),
                            Phase::Resolving => {
                                a.phase = Phase::Firing;
                                a.since = now;
                            }
                            _ => {}
                        }
                        next.active[i] = a;
                    }
                }
            } else if let Some(i) = at {
                match next.active[i].phase {
                    Phase::Pending => {
                        next.active.remove(i);
                    }
                    Phase::Firing => {
                        next.active[i].phase = Phase::Resolving;
                        next.active[i].since = now;
                        next.active[i].value = value;
                    }
                    Phase::Resolving => {
                        if now.saturating_sub(next.active[i].since) >= CLEAR_AFTER {
                            let a = next.active.remove(i);
                            let notify = a.notified && !silenced(&next.silences, &a.rule, &a.key, now);
                            push_history(&mut next, now, &a.rule, &a.key, What::Resolved);
                            events.push(Event { kind: EventKind::Resolved, rule: a.rule, key: a.key, level, value, notify });
                        }
                    }
                }
            }
        }
    }
    // an alert whose rule is off, or whose series is gone, is not tracked any more
    next.active.retain(|a| seen.contains(&(a.rule.clone(), a.key.clone())));
    next.silences.retain(|s| s.until > now);
    next.notified.retain(|n| now.saturating_sub(n.at) < FLAP_WINDOW);
    (next, events)
}

fn fire(state: &mut AlertState, events: &mut Vec<Event>, a: &mut Active, level: Level, now: Time) {
    let id = flap_id(&a.rule, &a.key);
    let repeat = state.notified.iter().any(|n| n.id == id && now.saturating_sub(n.at) < FLAP_WINDOW);
    let notify = !repeat && !silenced(&state.silences, &a.rule, &a.key, now);
    a.phase = Phase::Firing;
    a.fired_at = now;
    a.since = now;
    a.notified = notify;
    if notify {
        state.notified.retain(|n| n.id != id);
        state.notified.push(Notified { id, at: now });
        if state.notified.len() > NOTIFIED_MAX {
            state.notified.remove(0);
        }
    }
    push_history(state, now, &a.rule, &a.key, What::Fired);
    events.push(Event { kind: EventKind::Fired, rule: a.rule.clone(), key: a.key.clone(), level, value: a.value, notify });
}

/// Marks an alert as seen. It stays in the list, and sends nothing again. `false` when no such alert
/// is firing.
pub fn acknowledge(state: &mut AlertState, rule: &str, key: &Key, now: Time) -> bool {
    let Some(a) = state.active.iter_mut().find(|a| a.rule == rule && a.key == *key && a.phase != Phase::Pending) else { return false };
    a.acked = Some(now);
    a.notified = false;
    push_history(state, now, rule, key, What::Acked);
    true
}

/// Silences the alerts of `rule` (or of every rule) whose series carry `labels`, for `seconds`.
///
/// # Errors
///
/// `azworkspace-monitor-limit-silences` when there are too many silences.
pub fn silence(state: &mut AlertState, rule: Option<&str>, labels: &[(String, String)], now: Time, seconds: u64) -> Result<(), Words> {
    state.silences.retain(|s| s.until > now);
    if state.silences.len() >= SILENCES_MAX {
        return Err(Words::new("azworkspace-monitor-limit-silences").arg("max", SILENCES_MAX));
    }
    let seconds = seconds.clamp(60, SILENCE_MAX_SECONDS);
    state.silences.push(Silence { rule: rule.map(str::to_string), labels: labels.to_vec(), from: now, until: now + seconds });
    let text = labels.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(",");
    state.history.push(Change { t: now, rule: rule.unwrap_or("*").to_string(), labels: text, what: What::Silenced });
    if state.history.len() > HISTORY_MAX {
        let extra = state.history.len() - HISTORY_MAX;
        state.history.drain(..extra);
    }
    Ok(())
}

/// Ends the silence at `index` of [`AlertState::silences`].
pub fn unsilence(state: &mut AlertState, index: usize) {
    if index < state.silences.len() {
        state.silences.remove(index);
    }
}

/// A firing alert as a line of the check list.
#[derive(Clone, Debug, PartialEq)]
pub struct AlertLine {
    pub check: Check,
    /// Where the line belongs: `servers`, `mail`, `domains`, `settings` or `overview`.
    pub area: &'static str,
    pub acked: bool,
    pub fired_at: Time,
    pub rule: String,
    pub key: Key,
}

/// The place a metric's alert belongs to, by the first part of its name.
#[must_use]
pub fn area_of(metric: &str) -> &'static str {
    // the names of the mail records are looked after on the Domains page
    if metric == "mail.dns.drift" {
        return "domains";
    }
    match metric.split('.').next().unwrap_or("") {
        "server" | "pages" | "runner" => "servers",
        "mail" | "drive" => "mail",
        "domain" => "domains",
        "storage" => "settings",
        _ => "overview",
    }
}

/// The words of an alert: the key of its rule and one argument per label, the value (in its unit)
/// and the number of the rule. `name_of(label, value)` may give a nicer text for a label value (the
/// name of a server for its id).
#[must_use]
pub fn words_of(rule: &Rule, key: &Key, value: f64, name_of: &dyn Fn(&str, &str) -> Option<String>) -> Words {
    let mut words = match &rule.name {
        Some(name) => Words::new("azworkspace-alert-custom").arg("name", name),
        None => Words::new(&format!("azworkspace-alert-{}", rule.id)),
    };
    for (k, v) in &key.labels {
        words = words.arg(k, name_of(k, v).unwrap_or_else(|| v.clone()));
    }
    words.arg("value", unit_of(&key.name).format(value)).arg("limit", unit_of(&key.name).format(rule.value.get()))
}

/// The lines of the check list for the alerts that are firing now and are not silenced. Of the rules
/// of one group, only the worst is shown for one series.
#[must_use]
pub fn lines(state: &AlertState, rules: &[Rule], now: Time, name_of: &dyn Fn(&str, &str) -> Option<String>) -> Vec<AlertLine> {
    let mut out: Vec<AlertLine> = Vec::new();
    let mut shown: Vec<(String, String, Level)> = Vec::new();
    let mut firing: Vec<(&Active, &Rule)> = state
        .active
        .iter()
        .filter(|a| a.phase != Phase::Pending)
        .filter_map(|a| rules.iter().find(|r| r.id == a.rule && r.enabled).map(|r| (a, r)))
        .filter(|(a, _)| !silenced(&state.silences, &a.rule, &a.key, now))
        .collect();
    // the worst first, so that a lower one of the same group is the one that is left out
    firing.sort_by(|(a, ra), (b, rb)| rb.severity.level().cmp(&ra.severity.level()).then(a.fired_at.cmp(&b.fired_at)));
    for (a, rule) in firing {
        let labels = labels_text(&a.key);
        if let Some(group) = &rule.group {
            if shown.iter().any(|(g, l, _)| g == group && *l == labels) {
                continue;
            }
            shown.push((group.clone(), labels.clone(), rule.severity.level()));
        }
        let mut check = Check::new(&format!("alert:{}:{labels}", rule.id), rule.severity.level(), words_of(rule, &a.key, a.value.get(), name_of));
        check.fix = rule.fix;
        out.push(AlertLine { check, area: area_of(&a.key.name), acked: a.acked.is_some(), fired_at: a.fired_at, rule: rule.id.clone(), key: a.key.clone() });
    }
    out
}

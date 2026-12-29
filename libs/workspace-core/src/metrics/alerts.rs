//! Alerts: rules over the metrics, and what they say right now.
//!
//! A rule is a metric (with label filters), a condition, "for N minutes", for which servers it holds, how bad it is, who is told and at most
//! one fix the app already offers. [`evaluate`] is a pure function of the store, the rules, the saved
//! alert state and the time: the same things always give the same answer, so a run can be
//! replayed in a test and the state that is saved is only what the function cannot work out from
//! the store (that an alert was already firing, until when it is silenced).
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
//! What a person sees are not the alerts but the [`Incident`]s: alerts with one cause are one line and one notification. A server that does
//! not answer takes everything else that is on it into its line; four closed ports of one server are one line. A [`Silence`] is laid over the
//! line and always has an end: a time, or that it is mended. When the time is over and the thing is still wrong, it is told again.
//!
//! Nothing here sends anything anywhere; the app decides what to do with an [`Event`] that wants a notification.

use std::collections::{BTreeMap, HashSet};

use azlin_metrics::{model::unit_of, store::Point, Filter, Key, Store, Time, Unit};
use serde::{Deserialize, Serialize};

use crate::{
    checks::{Check, Fix, Level},
    metrics::{
        condition::{Condition, Scope, Subject},
        num::Num,
    },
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
/// The shortest and the longest a silence with a time may be (seconds): a minute, 30 days.
pub const SILENCE_SECONDS: (u64, u64) = (60, 30 * 86_400);
/// The metric that says that a server does not answer.
pub const SERVER_DOWN: &str = "server.reach.down";

/// How bad a firing rule is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Severity {
    /// Good to know: it can wait.
    Note,
    /// It works, and will not for long.
    Warning,
    /// It is broken.
    Critical,
}

impl Severity {
    /// Every one, the mildest first.
    pub const ALL: [Severity; 3] = [Severity::Note, Severity::Warning, Severity::Critical];

    /// The level in the check list.
    #[must_use]
    pub const fn level(self) -> Level {
        match self {
            Severity::Note | Severity::Warning => Level::Warn,
            Severity::Critical => Level::Fail,
        }
    }

    /// A short stable name.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Severity::Note => "note",
            Severity::Warning => "warning",
            Severity::Critical => "critical",
        }
    }
}

/// Who is told when a rule fires. (Mail and web calls are not built, so there is no name for them.)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Tell {
    /// The person at this device, with a notification of the system.
    #[default]
    Device,
    /// Nobody: it stands in the list.
    Nobody,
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
    pub when: Condition,
    /// The condition has to hold this long before the alert fires, in seconds.
    #[serde(default)]
    pub for_seconds: u64,
    /// For which servers (domains, websites, runners) it holds.
    #[serde(default)]
    pub scope: Scope,
    pub severity: Severity,
    #[serde(default)]
    pub tell: Tell,
    /// The fix the app offers for it. One of the fixes the check list already knows.
    #[serde(default)]
    pub fix: Option<Fix>,
    /// Rules of one group tell the same thing at several severities: the worst is shown.
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

impl Rule {
    /// The series the rule looks at.
    #[must_use]
    pub fn series<'s>(&self, store: &'s Store) -> Vec<(&'s Key, &'s azlin_metrics::Series)> {
        store.matching(&self.metric, &self.filters).into_iter().filter(|(key, _)| self.scope.holds(&self.metric, key)).collect()
    }

    /// What the rule and its milder and worse sisters have in common.
    fn family(&self) -> &str {
        self.group.as_deref().unwrap_or(&self.id)
    }
}

/// Where an alert stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    Pending,
    Firing,
    Resolving,
}

/// Which alert: a rule and the series it holds for.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AlertId {
    pub rule: String,
    pub key: Key,
}

/// What a line, a silence or an entry of the history is about.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum About {
    Alert(AlertId),
    /// Something that a look at a server or a domain found and no rule watches, by the id of its line in the check list, with what it said.
    Check { id: String, source: String, words: Words },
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
    /// A notification was wanted when it fired.
    pub notified: bool,
    pub value: Num,
    pub last_seen: Time,
}

impl Active {
    fn id(&self) -> AlertId {
        AlertId { rule: self.rule.clone(), key: self.key.clone() }
    }

    fn is(&self, id: &AlertId) -> bool {
        self.rule == id.rule && self.key == id.key
    }

    /// Whether it says that the server `server` does not answer.
    fn says_down(&self, server: &str) -> bool {
        self.key.name == SERVER_DOWN && self.key.label("server") == Some(server)
    }
}

/// When a silence ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum End {
    At(Time),
    /// When what it is laid over is mended.
    Mended,
}

/// What a silence is laid over.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Covers {
    /// These alerts. A worse one of the same thing is not among them, and is told.
    Alerts(Vec<AlertId>),
    /// Everything on this server, while it does not answer.
    Server(String),
    /// This line of the check list, which no rule watches. The look that finds it knows when it is mended ([`mend_checks`]).
    Check(String),
}

impl Covers {
    fn holds(&self, active: &Active, places: &Places) -> bool {
        match self {
            Covers::Alerts(ids) => ids.iter().any(|id| active.is(id)),
            Covers::Server(server) => places.servers_of(&active.key) == [server.as_str()],
            Covers::Check(_) => false,
        }
    }

    /// Whether all of it is mended: nothing of it is wrong any more.
    fn is_mended(&self, active: &[Active]) -> bool {
        let is_wrong = |one: &&Active| one.phase != Phase::Pending;
        match self {
            Covers::Alerts(ids) => !active.iter().filter(is_wrong).any(|one| ids.iter().any(|id| one.is(id))),
            Covers::Server(server) => !active.iter().filter(is_wrong).any(|one| one.says_down(server)),
            Covers::Check(_) => false,
        }
    }
}

/// A silence: no line and no notification, until it ends.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Silence {
    /// What the silenced line was about.
    pub about: About,
    pub covers: Covers,
    pub from: Time,
    pub end: End,
}

impl Silence {
    fn is_over(&self, active: &[Active], now: Time) -> bool {
        match self.end {
            End::At(at) => now >= at,
            End::Mended => self.covers.is_mended(active),
        }
    }
}

/// What happened to an alert.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum What {
    Fired,
    /// It was silenced, until then.
    Silenced(End),
    /// The silence is over, and it is still wrong.
    Returned,
    Resolved,
}

/// One line of the history.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub t: Time,
    pub about: About,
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
    pub quiet: Vec<Silence>,
    pub log: Vec<Change>,
    pub notified: Vec<Notified>,
}

/// What [`evaluate`] says changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    Fired,
    /// A silence is over, and it is still wrong.
    Returned,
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
    /// The user should be told: not silenced, not a repeat inside the flap window, not a consequence of something that was told.
    pub notify: bool,
}

/// What stands on which server, as far as the numbers do not say it: a website, a runner. By the name and the value of a label.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Places {
    on: BTreeMap<(String, String), Vec<String>>,
}

impl Places {
    /// Says that what has the label `label` with this value is on these servers.
    pub fn put(&mut self, label: &str, value: &str, servers: Vec<String>) {
        self.on.insert((label.to_string(), value.to_string()), servers);
    }

    /// The servers a series is about.
    fn servers_of(&self, key: &Key) -> Vec<String> {
        if let Some(server) = key.label("server") {
            return vec![server.to_string()];
        }
        key.labels.iter().find_map(|label| self.on.get(label)).cloned().unwrap_or_default()
    }
}

/// The labels of a key as text: `server=srv-1,mount=/` (empty for no labels).
#[must_use]
pub fn labels_text(key: &Key) -> String {
    key.labels.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(",")
}

/// Whether the condition holds at the newest point, and when the run of points that hold began.
fn analyse(rule: &Rule, pts: &[Point]) -> (bool, Time) {
    let last = pts.len() - 1;
    if !rule.when.holds_at(pts, last) {
        return (false, 0);
    }
    let mut start = last;
    while start > 0 && rule.when.holds_at(pts, start - 1) {
        start -= 1;
    }
    (true, pts[start].t)
}

/// Whether a silence that is not over at `now` is laid over the alert.
fn is_silenced(state: &AlertState, active: &Active, places: &Places, now: Time) -> bool {
    state.quiet.iter().any(|silence| !silence.is_over(&state.active, now) && silence.covers.holds(active, places))
}

fn note(state: &mut AlertState, t: Time, about: About, what: What) {
    state.log.push(Change { t, about, what });
    let surplus = state.log.len().saturating_sub(HISTORY_MAX);
    state.log.drain(..surplus);
}

fn flap_id(rule: &str, key: &Key) -> String {
    format!("{rule}|{}", labels_text(key))
}

/// Judges every series of every enabled rule at `now`. Returns the new state and what changed.
#[must_use]
pub fn evaluate(store: &Store, rules: &[Rule], places: &Places, state: &AlertState, now: Time) -> (AlertState, Vec<Event>) {
    let mut next = state.clone();
    let mut events = Vec::new();
    let mut seen: HashSet<AlertId> = HashSet::new();
    for rule in rules.iter().filter(|r| r.enabled) {
        let level = rule.severity.level();
        for (key, series) in rule.series(store) {
            // a point with a time in the future would count as the newest one for years
            let pts = series.raw_until(now);
            let Some(newest) = pts.last().map(|p| p.t) else { continue };
            seen.insert(AlertId { rule: rule.id.clone(), key: key.clone() });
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
                        let mut a = Active { rule: rule.id.clone(), key: key.clone(), phase: Phase::Pending, since, fired_at: 0, notified: false, value, last_seen: now };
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
                            Phase::Pending | Phase::Firing => {}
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
                            let notify = next.active[i].notified && !is_silenced(&next, &next.active[i], places, now);
                            let a = next.active.remove(i);
                            note(&mut next, now, About::Alert(a.id()), What::Resolved);
                            events.push(Event { kind: EventKind::Resolved, rule: a.rule, key: a.key, level, value, notify });
                        }
                    }
                }
            }
        }
    }
    // an alert whose rule is off, or whose series is gone, is not tracked any more
    next.active.retain(|a| seen.contains(&a.id()));
    end_silences(&mut next, &mut events, rules, places, now);
    choose_told(&mut next, &mut events, rules, places, now);
    next.notified.retain(|n| now.saturating_sub(n.at) < FLAP_WINDOW);
    (next, events)
}

/// It has held for long enough. Whether somebody is told is decided when all of this look is known ([`choose_told`]).
fn fire(state: &mut AlertState, events: &mut Vec<Event>, a: &mut Active, level: Level, now: Time) {
    a.phase = Phase::Firing;
    a.fired_at = now;
    a.since = now;
    note(state, now, About::Alert(a.id()), What::Fired);
    events.push(Event { kind: EventKind::Fired, rule: a.rule.clone(), key: a.key.clone(), level, value: a.value, notify: false });
}

/// Takes the silences away that are over. What they hid and is still wrong is back.
fn end_silences(state: &mut AlertState, events: &mut Vec<Event>, rules: &[Rule], places: &Places, now: Time) {
    let (over, live): (Vec<Silence>, Vec<Silence>) = std::mem::take(&mut state.quiet).into_iter().partition(|silence| silence.is_over(&state.active, now));
    state.quiet = live;
    if over.is_empty() {
        return;
    }
    let back: Vec<Active> = state
        .active
        .iter()
        .filter(|a| a.phase == Phase::Firing && a.fired_at < now && over.iter().any(|silence| silence.covers.holds(a, places)) && !is_silenced(state, a, places, now))
        .cloned()
        .collect();
    for a in back {
        let Some(rule) = rules.iter().find(|r| r.id == a.rule) else { continue };
        note(state, now, About::Alert(a.id()), What::Returned);
        events.push(Event { kind: EventKind::Returned, rule: a.rule, key: a.key, level: rule.severity.level(), value: a.value, notify: false });
    }
}

/// Decides which of the changes are told: one for each line that a person sees, and only the cause where one thing brings others with it.
fn choose_told(state: &mut AlertState, events: &mut [Event], rules: &[Rule], places: &Places, now: Time) {
    let is_new = |event: &Event| matches!(event.kind, EventKind::Fired | EventKind::Returned);
    if !events.iter().any(is_new) {
        return;
    }
    let mut told: Vec<(AlertId, EventKind)> = Vec::new();
    for line in groups(state, rules, places, now) {
        let of = |(active, _): &(&Active, &Rule)| events.iter().find(|e| is_new(e) && e.rule == active.rule && e.key == active.key).map(|e| (active.id(), e.kind));
        let tells = |one: &&(&Active, &Rule)| match one.1.tell {
            Tell::Device => true,
            Tell::Nobody => false,
        };
        let found = match line.cause {
            // a server that does not answer was told: what hangs on it is no news
            Cause::ServerDown => line.shown.first().filter(tells).and_then(of),
            Cause::Single | Cause::Alike => line.shown.iter().filter(tells).find_map(of),
        };
        told.extend(found);
    }
    for (id, kind) in told {
        let flap = flap_id(&id.rule, &id.key);
        let is_repeat = kind == EventKind::Fired && state.notified.iter().any(|n| n.id == flap && now.saturating_sub(n.at) < FLAP_WINDOW);
        if is_repeat {
            continue;
        }
        state.notified.retain(|n| n.id != flap);
        state.notified.push(Notified { id: flap, at: now });
        let surplus = state.notified.len().saturating_sub(NOTIFIED_MAX);
        state.notified.drain(..surplus);
        for active in state.active.iter_mut().filter(|a| a.is(&id)) {
            active.notified = true;
        }
        for event in events.iter_mut().filter(|e| e.kind == kind && e.rule == id.rule && e.key == id.key) {
            event.notify = true;
        }
    }
}

// ---- silences ----

/// Lays a silence over `covers`, until `end` (a time is brought into [`SILENCE_SECONDS`]). `about` is what the line was about.
///
/// # Errors
///
/// `azworkspace-monitor-limit-silences` when there are too many silences.
pub fn silence(state: &mut AlertState, about: About, covers: Covers, end: End, now: Time) -> Result<(), Words> {
    // a second silence over the same thing takes the place of the first
    state.quiet.retain(|silence| silence.covers != covers);
    if state.quiet.len() >= SILENCES_MAX {
        return Err(Words::new("azworkspace-monitor-limit-silences").arg("max", SILENCES_MAX));
    }
    let (least, most) = SILENCE_SECONDS;
    let end = match end {
        End::At(at) => End::At(at.clamp(now + least, now + most)),
        End::Mended => End::Mended,
    };
    state.quiet.push(Silence { about: about.clone(), covers, from: now, end });
    note(state, now, about, What::Silenced(end));
    Ok(())
}

/// Ends the silence over `covers`. Who ends it sees the line again, so nobody is told.
pub fn unsilence(state: &mut AlertState, covers: &Covers, now: Time) {
    let Some(index) = state.quiet.iter().position(|silence| silence.covers == *covers) else { return };
    let ended = state.quiet.remove(index);
    let is_wrong = match &ended.about {
        About::Alert(id) => wrong(state).any(|a| a.is(id)),
        About::Check { .. } => true,
    };
    if is_wrong {
        note(state, now, ended.about, What::Returned);
    }
}

/// Whether a silence is laid over the line `id` of the check list.
#[must_use]
pub fn is_check_silenced(state: &AlertState, id: &str, now: Time) -> bool {
    state.quiet.iter().any(|silence| matches!(&silence.covers, Covers::Check(covered) if covered == id) && !silence.is_over(&state.active, now))
}

/// Ends the silences "until it is mended" over lines of the check list that are not there any more.
pub fn mend_checks(state: &mut AlertState, is_there: &dyn Fn(&str) -> bool) {
    state.quiet.retain(|silence| match (&silence.covers, silence.end) {
        (Covers::Check(id), End::Mended) => is_there(id),
        (Covers::Check(_), End::At(_)) | (Covers::Alerts(_) | Covers::Server(_), _) => true,
    });
}

/// Forgets every alert and silence about what has the label `label` with this value: it was taken out. The history keeps what it did.
pub fn forget(state: &mut AlertState, label: &str, value: &str) {
    let is_about = |key: &Key| key.label(label) == Some(value);
    state.active.retain(|a| !is_about(&a.key));
    state.quiet.retain(|silence| match &silence.about {
        About::Alert(id) => !is_about(&id.key),
        About::Check { .. } => true,
    });
}

// ---- the lines ----

/// Why several alerts are one line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// It is one alert.
    Single,
    /// A server does not answer: everything that is on it hangs on that.
    ServerDown,
    /// The same thing several times in one place: four ports of a server, three records of a domain.
    Alike,
}

/// One line before it has words: the alerts it shows, the first is the one it is about, and those that a worse one of the same thing hides.
struct Group<'a> {
    cause: Cause,
    shown: Vec<(&'a Active, &'a Rule)>,
    hidden: Vec<&'a Active>,
}

/// The alerts that are wrong now and not silenced, one group for each cause; the worst first, of those the newest.
fn groups<'a>(state: &'a AlertState, rules: &'a [Rule], places: &Places, now: Time) -> Vec<Group<'a>> {
    let mut wrong: Vec<(&Active, &Rule)> = state
        .active
        .iter()
        .filter(|a| a.phase != Phase::Pending)
        .filter_map(|a| rules.iter().find(|r| r.id == a.rule && r.enabled).map(|r| (a, r)))
        .filter(|(a, _)| !is_silenced(state, a, places, now))
        .collect();
    // in a group: the worst first, of those the one that is wrong the longest
    wrong.sort_by(|(a, ra), (b, rb)| rb.severity.cmp(&ra.severity).then(a.fired_at.cmp(&b.fired_at)));
    let is_down = |a: &Active| a.key.name == SERVER_DOWN;
    let down: Vec<&str> = wrong.iter().filter(|(a, _)| is_down(a)).filter_map(|(a, _)| a.key.label("server")).collect();
    // the server a line hangs on: its own when it does not answer, or one of its servers when none of them answers
    let hangs_on = |a: &Active| -> Option<String> {
        let servers = places.servers_of(&a.key);
        servers.iter().all(|server| down.contains(&server.as_str())).then(|| servers.first().cloned()).flatten()
    };
    // (what the group is about, the group)
    let mut out: Vec<(String, Group<'a>)> = Vec::new();
    for (a, rule) in wrong {
        let server = hangs_on(a);
        let about = match &server {
            Some(server) => format!("down {server}"),
            None => {
                let place = Subject::of(&a.key.name).label().and_then(|label| a.key.label(label)).unwrap_or("");
                format!("rule {} {place}", rule.family())
            }
        };
        let at = out.iter().position(|(have, _)| *have == about).unwrap_or_else(|| {
            out.push((about, Group { cause: Cause::Single, shown: Vec::new(), hidden: Vec::new() }));
            out.len() - 1
        });
        let group = &mut out[at].1;
        if group.shown.iter().any(|(b, other)| other.family() == rule.family() && b.key == a.key) {
            group.hidden.push(a);
        } else if server.is_some() && is_down(a) && !group.shown.first().is_some_and(|(b, _)| is_down(b)) {
            // that the server does not answer is what the line says, however bad the rest is
            group.shown.insert(0, (a, rule));
        } else {
            group.shown.push((a, rule));
        }
        group.cause = match (&server, group.shown.len()) {
            (Some(_), _) => Cause::ServerDown,
            (None, 0 | 1) => Cause::Single,
            (None, _) => Cause::Alike,
        };
    }
    let mut out: Vec<Group<'a>> = out.into_iter().map(|(_, group)| group).collect();
    let rank = |group: &Group| group.shown.first().map(|(a, rule)| (rule.severity, a.fired_at));
    out.sort_by_key(|group| std::cmp::Reverse(rank(group)));
    out
}

/// An alert in words.
#[derive(Clone, Debug, PartialEq)]
pub struct AlertLine {
    pub check: Check,
    /// What it is about, and so the page it belongs to.
    pub subject: Subject,
    pub severity: Severity,
    pub fired_at: Time,
    pub rule: String,
    pub key: Key,
}

impl AlertLine {
    /// Which alert it is.
    #[must_use]
    pub fn id(&self) -> AlertId {
        AlertId { rule: self.rule.clone(), key: self.key.clone() }
    }
}

/// What a person sees as one thing that is wrong.
#[derive(Clone, Debug, PartialEq)]
pub struct Incident {
    pub cause: Cause,
    /// The alert the line is about.
    pub first: AlertLine,
    /// The others with the same cause, the worst first.
    pub more: Vec<AlertLine>,
    /// Since when something of it is wrong.
    pub since: Time,
    /// What a silence of the line is laid over.
    pub covers: Covers,
}

/// How the window says what the numbers do not say themselves.
#[derive(Clone, Copy)]
pub struct Speech<'a> {
    /// A nicer text for the value of a label: the name of a server for its id.
    pub name_of: &'a dyn Fn(&str, &str) -> Option<String>,
    /// A number with its unit, in the language of the window.
    pub amount: &'a dyn Fn(Unit, f64) -> String,
}

impl Speech<'_> {
    /// The values as they are and the units without a language.
    pub const PLAIN: Speech<'static> = Speech { name_of: &|_, _| None, amount: &|unit, value| unit.format(value) };
}

/// Where an alert is, for a line that has only the name of its rule: "Mailserver, /".
#[must_use]
pub fn place_words(key: &Key, speech: Speech<'_>) -> String {
    let main = Subject::of(&key.name).label();
    let said = |(label, value): &(String, String)| (speech.name_of)(label, value).unwrap_or_else(|| value.clone());
    let first = key.labels.iter().filter(|(label, _)| Some(label.as_str()) == main);
    let rest = key.labels.iter().filter(|(label, _)| Some(label.as_str()) != main && label != "from");
    first.chain(rest).map(said).collect::<Vec<_>>().join(", ")
}

/// The words of an alert: the key of its rule and one argument per label, where it is, the value (in its unit) and the number of the rule
/// (empty for a fault, which has none). What has expired says so and not in how many days.
#[must_use]
pub fn words_of(rule: &Rule, key: &Key, value: f64, speech: Speech<'_>) -> Words {
    let unit = unit_of(&key.name);
    let amount = (speech.amount)(unit, value);
    let mut place = place_words(key, speech);
    let has_expired = unit == Unit::Days && value < 0.0 && matches!(rule.when, Condition::Under(_));
    let mut words = match &rule.name {
        _ if has_expired && key.name == "domain.expiry.days" => Words::new("azworkspace-alert-expired-domain"),
        _ if has_expired && key.name.ends_with(".cert.days") => Words::new("azworkspace-alert-expired-certificate"),
        Some(name) if place.is_empty() => {
            // the numbers of the workspace itself are nowhere else
            place.clone_from(&amount);
            Words::new("azworkspace-alert-custom-state").arg("name", name)
        }
        Some(name) => {
            let sentence = match rule.when {
                Condition::Fault(_) => "azworkspace-alert-custom-state",
                Condition::Over(_) | Condition::Under(_) | Condition::Rises { .. } => "azworkspace-alert-custom",
            };
            Words::new(sentence).arg("name", name)
        }
        None => Words::new(&format!("azworkspace-alert-{}", rule.id)),
    };
    for (k, v) in &key.labels {
        words = words.arg(k, (speech.name_of)(k, v).unwrap_or_else(|| v.clone()));
    }
    words.arg("place", place).arg("value", amount).arg("limit", rule.when.limit().map(|limit| (speech.amount)(unit, limit.get())).unwrap_or_default())
}

fn line_of(a: &Active, rule: &Rule, speech: Speech<'_>) -> AlertLine {
    let mut check = Check::new(&format!("alert:{}:{}", rule.id, labels_text(&a.key)), rule.severity.level(), words_of(rule, &a.key, a.value.get(), speech));
    check.fix = rule.fix;
    AlertLine { check, subject: Subject::of(&a.key.name), severity: rule.severity, fired_at: a.fired_at, rule: rule.id.clone(), key: a.key.clone() }
}

/// What is wrong now and not silenced, one line for each cause: the worst first, of those the newest.
#[must_use]
pub fn incidents(state: &AlertState, rules: &[Rule], places: &Places, now: Time, speech: Speech<'_>) -> Vec<Incident> {
    groups(state, rules, places, now)
        .into_iter()
        .filter_map(|group| {
            let since = group.shown.iter().map(|(a, _)| a.fired_at).chain(group.hidden.iter().map(|a| a.fired_at)).min()?;
            let mut lines = group.shown.iter().map(|(a, rule)| line_of(a, rule, speech));
            let first = lines.next()?;
            let covers = match group.cause {
                Cause::ServerDown => Covers::Server(first.key.label("server")?.to_string()),
                Cause::Single | Cause::Alike => Covers::Alerts(group.shown.iter().map(|(a, _)| a.id()).chain(group.hidden.iter().map(|a| a.id())).collect()),
            };
            Some(Incident { cause: group.cause, more: lines.collect(), first, since, covers })
        })
        .collect()
}

/// The alerts that are wrong now, also those that are silenced: which rule, for which series.
pub fn wrong(state: &AlertState) -> impl Iterator<Item = &Active> {
    state.active.iter().filter(|a| a.phase != Phase::Pending)
}

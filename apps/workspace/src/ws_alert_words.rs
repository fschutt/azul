//! The alerts and their rules in the language of the window: a condition as one sentence ("Platte über 85 %, 10 Minuten lang"), a number
//! with its unit, how long, when.
//!
//! A sentence is made for its case and not put together from signs: a metric has the words `azworkspace-when-<metric>` (a thing that has a
//! number, or a state as it is said), the days until an end have a sentence of their own (`-under`), and the worse of two faults too
//! (`-broken`). `words_test.rs` of the core crate looks that every metric has its words.

use azul_appkit::l10n::{decimal, grouped, short_date, t, t_args, Arg};
use azworkspace_core::metrics::{
    alerts::{place_words, words_of, Active, End, Rule, Severity, Speech, Tell},
    condition::{faults_of, Condition, Fault, Subject},
    model::{unit_of, words_key},
    Filter, Key, Time, Unit,
};
use chrono::TimeZone;

use crate::ws::Ws;

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

/// A stretch of time: how many of which unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Span {
    Seconds(u64),
    Minutes(u64),
    Hours(u64),
    Days(u64),
}

impl Span {
    /// The greatest unit that says it whole: 1440 minutes are one day, 90 minutes stay 90 minutes.
    fn exact(seconds: u64) -> Span {
        match seconds {
            0 => Span::Seconds(0),
            s if s % DAY == 0 => Span::Days(s / DAY),
            s if s % HOUR == 0 => Span::Hours(s / HOUR),
            s if s % MINUTE == 0 => Span::Minutes(s / MINUTE),
            s => Span::Seconds(s),
        }
    }

    /// The unit that reads best for something that was measured.
    fn about(seconds: u64) -> Span {
        match seconds {
            s if s < MINUTE => Span::Seconds(s),
            s if s < 90 * MINUTE => Span::Minutes(s / MINUTE),
            s if s < 36 * HOUR => Span::Hours(s / HOUR),
            s => Span::Days(s / DAY),
        }
    }

    /// As it stands alone, and before "lang": "2 Tage".
    fn words(self) -> String {
        match self {
            Span::Seconds(n) => counted("azworkspace-span-seconds", n),
            Span::Minutes(n) => counted("azworkspace-span-minutes", n),
            Span::Hours(n) => counted("azworkspace-span-hours", n),
            Span::Days(n) => counted("azworkspace-span-days", n),
        }
    }

    /// As it stands after "in" and "seit": "2 Tagen".
    fn words_after(self) -> String {
        match self {
            Span::Days(n) => counted("azworkspace-span-in-days", n),
            Span::Seconds(_) | Span::Minutes(_) | Span::Hours(_) => self.words(),
        }
    }
}

fn counted(key: &str, count: u64) -> String {
    t_args(key, &[("count", Arg::from(count))])
}

/// How long, as it was chosen: "10 Minuten", "1 Tag".
pub(crate) fn how_long(seconds: u64) -> String {
    Span::exact(seconds).words()
}

/// Since when, for a line: "seit 2 Stunden".
pub(crate) fn since(seconds: u64) -> String {
    if seconds < MINUTE {
        t("azworkspace-alerts-since-now")
    } else {
        t_args("azworkspace-alerts-since", &[("span", Arg::from(Span::about(seconds).words_after()))])
    }
}

/// A number that is no time, with its unit.
fn plain_amount(unit: Unit, value: f64) -> String {
    match unit {
        Unit::None | Unit::Count if value >= 1000.0 => grouped(value.round() as u64),
        Unit::None | Unit::Count | Unit::Ratio | Unit::Percent | Unit::Bytes | Unit::BytesPerSecond | Unit::Milliseconds | Unit::Seconds | Unit::Days => decimal(&unit.format(value)),
    }
}

fn whole(value: f64) -> u64 {
    value.max(0.0).floor() as u64
}

/// A value that was measured, as the line of an alert says it: "läuft in 12 Tagen ab", "zu 88 % voll".
pub(crate) fn amount(unit: Unit, value: f64) -> String {
    match unit {
        Unit::Seconds => Span::about(whole(value)).words_after(),
        Unit::Days => Span::Days(whole(value)).words_after(),
        Unit::None | Unit::Percent | Unit::Bytes | Unit::BytesPerSecond | Unit::Milliseconds | Unit::Count | Unit::Ratio => plain_amount(unit, value),
    }
}

/// The number of a rule, as it was chosen: "85 %", "1,5".
fn limit(unit: Unit, value: f64) -> String {
    match unit {
        Unit::Seconds => how_long(whole(value)),
        Unit::Days => Span::Days(whole(value)).words(),
        Unit::None | Unit::Count | Unit::Ratio if value < 1000.0 => decimal(&value.to_string()),
        Unit::Percent | Unit::Milliseconds => decimal(&format!("{value}{}", unit.suffix())),
        Unit::None | Unit::Count | Unit::Ratio | Unit::Bytes | Unit::BytesPerSecond => plain_amount(unit, value),
    }
}

/// The key of the words of a metric in a condition.
pub(crate) fn when_key(metric: &str) -> String {
    words_key(metric).replacen("-metric-", "-when-", 1)
}

/// The number a person typed: "85", "1,5", "1.000". The sign that groups thousands in the language is one only where three digits follow it;
/// else it is meant as the decimal sign.
pub(crate) fn number_of(text: &str) -> Option<f64> {
    let text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let (mark, group) = if decimal("1.5") == "1,5" { (',', '.') } else { ('.', ',') };
    let (head, tail) = text.split_once(mark).unwrap_or((text.as_str(), ""));
    let parts: Vec<&str> = head.split(group).collect();
    let is_grouped = parts.len() == 1 || ((1..=3).contains(&parts[0].len()) && parts[1..].iter().all(|part| part.len() == 3));
    let plain = if is_grouped { format!("{}.{tail}", parts.concat()) } else { text.replace(group, ".") };
    plain.trim_end_matches('.').parse().ok().filter(|value: &f64| value.is_finite())
}

/// What a rule asks, without for how long: "Platte über 85 %".
pub(crate) fn condition(rule: &Rule) -> String {
    let (unit, key) = (unit_of(&rule.metric), when_key(&rule.metric));
    let with = |sentence: &str, value: String| t_args(sentence, &[("what", Arg::from(t(&key))), ("value", Arg::from(value))]);
    let said = match rule.when {
        // more than none is one
        Condition::Over(n) if unit == Unit::Count && n.get() < 1.0 => with("azworkspace-condition-any", String::new()),
        Condition::Over(n) => with("azworkspace-condition-over", limit(unit, n.get())),
        Condition::Under(n) if unit == Unit::Days => t_args(&format!("{key}-under"), &[("value", Arg::from(amount(unit, n.get())))]),
        Condition::Under(n) => with("azworkspace-condition-under", limit(unit, n.get())),
        Condition::Rises { by, within } => {
            t_args("azworkspace-condition-rises", &[("what", Arg::from(t(&key))), ("value", Arg::from(limit(unit, by.get()))), ("span", Arg::from(how_long(within)))])
        }
        Condition::Fault(Fault::Broken) if faults_of(&rule.metric).len() > 1 => t(&format!("{key}-broken")),
        Condition::Fault(Fault::Any | Fault::Broken) => t(&key),
    };
    // a port is looked at from two sides
    let seen_from = rule.filters.iter().find_map(|filter| match filter {
        Filter::Eq(label, value) if label == "from" => Some(if value == "app" { "azworkspace-condition-from-here" } else { "azworkspace-condition-from-server" }),
        Filter::Eq(..) | Filter::Ne(..) | Filter::Has(_) => None,
    });
    match seen_from {
        Some(sentence) => t_args(sentence, &[("condition", Arg::from(said))]),
        None => said,
    }
}

/// The whole of what a rule asks: "Platte über 85 %, 10 Minuten lang".
pub(crate) fn sentence(rule: &Rule) -> String {
    if rule.for_seconds == 0 {
        return condition(rule);
    }
    t_args("azworkspace-condition-lasts", &[("condition", Arg::from(condition(rule))), ("span", Arg::from(how_long(rule.for_seconds)))])
}

/// The key of how bad a rule is.
pub(crate) const fn severity_key(severity: Severity) -> &'static str {
    match severity {
        Severity::Note => "azworkspace-severity-note",
        Severity::Warning => "azworkspace-severity-warning",
        Severity::Critical => "azworkspace-severity-critical",
    }
}

/// The key of who is told.
pub(crate) const fn tell_key(tell: Tell) -> &'static str {
    match tell {
        Tell::Device => "azworkspace-tell-device",
        Tell::Nobody => "azworkspace-tell-nobody",
    }
}

/// The key of what a rule is about, as the head of its part of the list.
pub(crate) const fn subject_key(subject: Subject) -> &'static str {
    match subject {
        Subject::Server => "azworkspace-section-servers",
        Subject::Mail => "azworkspace-section-mail",
        Subject::Domain => "azworkspace-section-domains",
        Subject::Website => "azworkspace-section-pages",
        Subject::Runner => "azworkspace-section-runners",
        Subject::Watched => "azworkspace-part-watch",
        Subject::Storage => "azworkspace-part-storage",
        Subject::Workspace => "azworkspace-section-overview",
    }
}

/// A moment on the clock of this device: "14:05", and on another day "23. Dez., 14:05".
pub(crate) fn moment(at: Time, now: Time) -> String {
    let local = |t: Time| i64::try_from(t).ok().and_then(|t| chrono::Local.timestamp_opt(t, 0).single());
    let (Some(at), Some(now)) = (local(at), local(now)) else { return String::new() };
    let clock = at.format("%H:%M").to_string();
    if at.date_naive() == now.date_naive() {
        clock
    } else {
        format!("{}, {clock}", short_date(at.date_naive(), now.date_naive()))
    }
}

/// When a silence ends: "bis 14:05", "bis behoben".
pub(crate) fn until(end: End, now: Time) -> String {
    match end {
        End::At(at) => t_args("azworkspace-alerts-until", &[("moment", Arg::from(moment(at, now)))]),
        End::Mended => t("azworkspace-alerts-until-mended"),
    }
}

/// The name of what a label names: a server by its name, everything else as it is.
pub(crate) fn name_of(ws: &Ws, label: &str, value: &str) -> Option<String> {
    if label == "server" { ws.workspace.server(value).map(|server| server.name.clone()) } else { None }
}

/// Where something is wrong, for a line that has only the name of its rule: "Mailserver, /".
pub(crate) fn place_of(ws: &Ws, key: &Key) -> String {
    with_speech(ws, |speech| place_words(key, speech))
}

/// Says `active` with the words of its rule.
pub(crate) fn line_of(ws: &Ws, rule: &Rule, active: &Active) -> String {
    with_speech(ws, |speech| crate::ws_look::say(&words_of(rule, &active.key, active.value.get(), speech)))
}

/// Runs `f` with the way this window says names and numbers.
pub(crate) fn with_speech<T>(ws: &Ws, f: impl FnOnce(Speech<'_>) -> T) -> T {
    f(Speech { name_of: &|label, value| name_of(ws, label, value), amount: &amount })
}

#[cfg(test)]
#[path = "ws_alert_words_test.rs"]
mod ws_alert_words_test;
